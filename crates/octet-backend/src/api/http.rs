//! Sending a request to a service and reading its streamed answer.

use std::time::Duration;

use anyhow::{Context, Result};
use futures::StreamExt;

use super::sse::SseParser;
use super::wire::{classify, Decoder, Failure, Outgoing, Piece, Reply};
use crate::provider::Wire;

/// How long a service may take to accept a connection.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a stream may stay silent before it counts as lost. (A model
/// that thinks for minutes still sends keep-alives.)
const SILENCE_TIMEOUT: Duration = Duration::from_secs(600);

/// A client for the service at `base`.
pub fn client(base: &str) -> Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(SILENCE_TIMEOUT)
        .user_agent(concat!("octet/", env!("CARGO_PKG_VERSION")));
    // A service on this computer is never reached through a proxy.
    let host = base.split("://").nth(1).unwrap_or(base);
    if ["127.0.0.1", "localhost", "[::1]"].iter().any(|local| host.starts_with(local)) {
        builder = builder.no_proxy();
    }
    builder.build().context("could not set up the connection")
}

/// A request that never got an answer. The address is left out of the
/// text on purpose; `reqwest` would otherwise print all of it.
pub fn unreachable(service: &str, err: &reqwest::Error) -> Failure {
    let why = if err.is_timeout() {
        "it took too long to answer"
    } else if err.is_connect() {
        "the connection could not be made"
    } else {
        "the connection was lost"
    };
    Failure::Busy { message: format!("Octet could not reach {service}: {why}."), after: None, offline: true }
}

/// A stream that stopped before the service said the answer was complete.
/// When nothing of it was shown yet the request can simply be made again;
/// after that it cannot, the pieces are already on the screen.
fn cut_short(service: &str, shown: bool) -> Failure {
    if shown {
        Failure::Other(format!("The connection to {service} was lost in the middle of the answer."))
    } else {
        Failure::Busy {
            message: format!("Octet could not reach {service}: the connection was lost."),
            after: None,
            offline: true,
        }
    }
}

/// Send one request and collect its streamed answer, handing each piece to
/// `on_piece` as it arrives. An answer counts only when the service said it
/// was complete: half an answer is never taken for a whole one.
pub async fn stream(
    client: &reqwest::Client,
    wire: Wire,
    service: &str,
    outgoing: Outgoing,
    mut on_piece: impl FnMut(Piece),
) -> Result<Reply, Failure> {
    let mut request = client.post(&outgoing.url).body(outgoing.body.to_string());
    for (name, value) in outgoing.headers {
        request = request.header(name, value);
    }
    let response = request.send().await.map_err(|err| unreachable(service, &err))?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        let retry_after =
            response.headers().get("retry-after").and_then(|value| value.to_str().ok()).map(str::to_string);
        let body = response.text().await.unwrap_or_default();
        return Err(classify(status, retry_after.as_deref(), &body, service));
    }

    let mut decoder = Decoder::new(wire);
    let mut parser = SseParser::default();
    let mut bytes = response.bytes_stream();
    let mut shown = false;
    while let Some(chunk) = bytes.next().await {
        let chunk = match chunk {
            Ok(chunk) => chunk,
            Err(err) if !shown => return Err(unreachable(service, &err)),
            Err(_) => return Err(cut_short(service, true)),
        };
        for event in parser.push(&chunk) {
            for piece in decoder.event(&event, service)? {
                shown = true;
                on_piece(piece);
            }
        }
    }
    if let Some(event) = parser.finish() {
        for piece in decoder.event(&event, service)? {
            shown = true;
            on_piece(piece);
        }
    }
    if !decoder.finished() {
        return Err(cut_short(service, shown));
    }
    Ok(decoder.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stream_cut_short_is_tried_again_only_when_nothing_was_shown() {
        assert!(matches!(
            cut_short("OpenAI API", false),
            Failure::Busy { message, after: None, offline: true } if message == "Octet could not reach OpenAI API: the connection was lost."
        ));
        assert!(matches!(
            cut_short("OpenAI API", true),
            Failure::Other(message) if message == "The connection to OpenAI API was lost in the middle of the answer."
        ));
    }
}
