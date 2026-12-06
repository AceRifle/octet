//! Reaching a hub: the connection outward.
//!
//! Encrypted connections use `rustls` with the certificates of
//! `webpki-roots` (the same on every system) and the `ring` provider,
//! named here: more than one provider can be in a program that also
//! holds `reqwest`, and `rustls` then refuses to choose by itself.
//!
//! What goes out before the WebSocket is up is only what a WebSocket must
//! send: `GET <the address's path>` and the headers `Host`, `Connection`,
//! `Upgrade`, `Sec-WebSocket-Version` and `Sec-WebSocket-Key`. Nothing
//! secret is ever in it (a public name's provider can log it): the test
//! `what_goes_out_before_the_socket_is_up` holds that.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::{anyhow, Result};
use rustls::pki_types::ServerName;
use tokio::net::TcpStream;

use crate::keys::Address;
use crate::wire::{self, Inbox, Outbox, Transport};

fn tls() -> Result<Arc<rustls::ClientConfig>> {
    static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    if let Some(config) = CONFIG.get() {
        return Ok(config.clone());
    }
    let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config =
        rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .map_err(|_| anyhow!("This computer cannot make encrypted connections."))?
            .with_root_certificates(roots)
            .with_no_client_auth();
    Ok(CONFIG.get_or_init(|| Arc::new(config)).clone())
}

/// How reaching an address went wrong, before any of Octet's own messages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Failed {
    /// The name was not found.
    NoName,
    /// Found, but nothing took the connection.
    Unreachable,
    /// This computer cannot make encrypted connections at all.
    NoTls,
    /// Not a name an encrypted connection can be made to.
    NotAName,
    /// It answered, but with a certificate Octet does not trust.
    Certificate,
    /// The encrypted connection could not be made.
    Encryption,
    /// It answered in HTTP with this status in place of a WebSocket.
    Status(u16),
    /// It answered, but not with a WebSocket.
    NotConnect,
    /// No answer in time.
    Timeout,
}

impl Failed {
    /// The sentence for it, naming `host`.
    pub(crate) fn sentence(&self, host: &str) -> String {
        match self {
            Failed::NoName | Failed::Unreachable => format!("{host} cannot be reached right now."),
            Failed::NoTls => "This computer cannot make encrypted connections.".to_string(),
            Failed::NotAName => format!("{host} is not a name an encrypted connection can be made to."),
            Failed::Certificate => {
                format!(
                    "{host} answered, but could not show a certificate Octet trusts. Nothing was sent to it."
                )
            }
            Failed::Encryption => format!("An encrypted connection to {host} could not be made."),
            Failed::Status(_) | Failed::NotConnect => format!("{host} answered, but not as Octet Connect."),
            Failed::Timeout => format!("{host} did not answer in time."),
        }
    }
}

/// Connect to the hub at `address` and start the transport. Every way
/// this can fail is a sentence.
pub(crate) async fn dial(
    address: &Address,
    transport: &Transport,
    wait: Duration,
) -> Result<(Outbox, Inbox)> {
    dial_as(address, transport, wait).await.map_err(|failed| anyhow!(failed.sentence(&address.host)))
}

/// [`dial`], saying how it failed.
pub(crate) async fn dial_as(
    address: &Address,
    transport: &Transport,
    wait: Duration,
) -> Result<(Outbox, Inbox), Failed> {
    let host = address.host.as_str();
    let all = async {
        let found: Vec<_> =
            tokio::net::lookup_host((host, address.port)).await.map_err(|_| Failed::NoName)?.collect();
        if found.is_empty() {
            return Err(Failed::NoName);
        }
        let stream = TcpStream::connect(&found[..]).await.map_err(|_| Failed::Unreachable)?;
        let _ = stream.set_nodelay(true);
        let config = Some(wire::socket_config());
        if !address.secure {
            let (socket, _) = tokio_tungstenite::client_async_with_config(address.url(), stream, config)
                .await
                .map_err(refused)?;
            return Ok(wire::start(socket, transport));
        }
        let name = ServerName::try_from(host.to_string()).map_err(|_| Failed::NotAName)?;
        let tls = tls().map_err(|_| Failed::NoTls)?;
        let stream = match tokio_rustls::TlsConnector::from(tls).connect(name, stream).await {
            Ok(stream) => stream,
            Err(err) => {
                let certificate = err
                    .get_ref()
                    .and_then(|inner| inner.downcast_ref::<rustls::Error>())
                    .is_some_and(|inner| matches!(inner, rustls::Error::InvalidCertificate(_)));
                return Err(if certificate { Failed::Certificate } else { Failed::Encryption });
            }
        };
        let (socket, _) = tokio_tungstenite::client_async_with_config(address.url(), stream, config)
            .await
            .map_err(refused)?;
        Ok(wire::start(socket, transport))
    };
    match tokio::time::timeout(wait, all).await {
        Ok(done) => done,
        Err(_) => Err(Failed::Timeout),
    }
}

fn refused(err: tokio_tungstenite::tungstenite::Error) -> Failed {
    match err {
        tokio_tungstenite::tungstenite::Error::Http(response) => Failed::Status(response.status().as_u16()),
        _ => Failed::NotConnect,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// D10 of stage 6: a public name's provider sees (and may log) the
    /// request that opens the WebSocket. It carries the path and the
    /// headers a WebSocket needs, and nothing else: no query string, no
    /// header of Octet's own.
    #[tokio::test]
    async fn what_goes_out_before_the_socket_is_up() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut got = Vec::new();
            let mut buf = [0u8; 1024];
            while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = stream.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                got.extend_from_slice(&buf[..n]);
            }
            // Not a WebSocket: the dial ends there.
            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n").await;
            String::from_utf8(got).unwrap()
        });
        let address = Address::parse(&format!("ws://127.0.0.1:{port}")).unwrap();
        let failed = dial_as(&address, &Transport::default(), Duration::from_secs(10)).await.err();
        assert_eq!(failed, Some(Failed::Status(404)));
        let request = seen.await.unwrap();
        let mut lines = request.split("\r\n");
        assert_eq!(lines.next(), Some("GET / HTTP/1.1"), "{request}");
        assert!(!request.contains('?'), "{request}");
        let allowed = ["host", "connection", "upgrade", "sec-websocket-version", "sec-websocket-key"];
        let mut names = Vec::new();
        for line in lines.filter(|line| !line.is_empty()) {
            let (name, _) = line.split_once(':').unwrap();
            let name = name.trim().to_ascii_lowercase();
            assert!(allowed.contains(&name.as_str()), "a header Octet should not send: {line}");
            names.push(name);
        }
        names.sort();
        assert_eq!(names, {
            let mut all = allowed.to_vec();
            all.sort();
            all
        });
    }

    #[tokio::test]
    async fn how_a_dial_fails_is_told_apart() {
        // Nothing listens there at port 1:
        // the system never hands it out, and nothing listens
        // there. (A port bound and let go again may be another test's
        // by the time it is asked.)
        let address = Address::parse("ws://127.0.0.1:1").unwrap();
        let failed = dial_as(&address, &Transport::default(), Duration::from_secs(10)).await.err();
        assert_eq!(failed, Some(Failed::Unreachable));
        assert_eq!(Failed::NoName.sentence("a.example"), "a.example cannot be reached right now.");
        assert_eq!(
            Failed::Status(530).sentence("a.example"),
            "a.example answered, but not as Octet Connect."
        );
    }
}
