//! Trying a public address from outside, the way a device would.
//!
//! [`check`] reaches the address, sends a `knock` (a fresh number and a
//! fresh key, nothing else) and reads the `challenge`: it works when that
//! is signed by the hub's own key. Nothing more is sent, and the
//! connection is cut there: no device is named, no code is given.

use std::time::{Duration, Instant};

use crate::keys::{self, Address};
use crate::net::{self, Failed};
use crate::wire::{Down, Transport, Up};

/// What came of trying the address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outside {
    /// The hub answered, and proved it holds its key.
    Works,
    /// The name was not found (yet).
    NoName,
    /// The name was found but nothing took the connection.
    Unreachable,
    /// Something answered in HTTP with 530: at Cloudflare that is a name
    /// whose tunnel is not connected.
    NotConnected,
    /// Something answered in HTTP with this status in place of a WebSocket
    /// (at Cloudflare: WebSockets are switched off for the domain).
    Refused(u16),
    /// Something else answered: not a WebSocket, a certificate Octet does
    /// not trust, no challenge, or one not signed by this hub.
    SomethingElse,
    /// No answer in time.
    NoAnswer,
}

impl Outside {
    fn of(failed: Failed) -> Self {
        match failed {
            Failed::NoName => Outside::NoName,
            Failed::Unreachable => Outside::Unreachable,
            Failed::Status(530) => Outside::NotConnected,
            Failed::Status(status) => Outside::Refused(status),
            Failed::Timeout => Outside::NoAnswer,
            Failed::NoTls
            | Failed::NotAName
            | Failed::Certificate
            | Failed::Encryption
            | Failed::NotConnect => Outside::SomethingElse,
        }
    }
}

/// Try `address` once: it works when the hub with the public key `hub_key`
/// answers there. `wait` bounds the whole try.
pub async fn check(address: &str, hub_key: &str, wait: Duration) -> Outside {
    let Ok(address) = Address::parse(address) else { return Outside::SomethingElse };
    let started = Instant::now();
    let transport = Transport::default();
    let (out, mut inbox) = match net::dial_as(&address, &transport, wait).await {
        Ok(connected) => connected,
        Err(failed) => return Outside::of(failed),
    };
    let nonce = keys::nonce();
    let fresh = keys::Fresh::new();
    let seal = fresh.public().to_string();
    out.send(&Up::Knock { nonce: nonce.clone(), seal: seal.clone() });
    let left = wait.saturating_sub(started.elapsed()).max(Duration::from_secs(1));
    let said = tokio::time::timeout(left, inbox.next_known::<Down>()).await;
    out.cut();
    match said {
        Ok(Some(Down::Challenge { nonce: hub_nonce, seal: hub_seal, signature }))
            if keys::is_seal(&hub_seal)
                && keys::verify(
                    hub_key,
                    &keys::hub_text(&nonce, &hub_nonce, &seal, &hub_seal),
                    &signature,
                ) =>
        {
            Outside::Works
        }
        Err(_) => Outside::NoAnswer,
        _ => Outside::SomethingElse,
    }
}

/// [`check`] again and again for up to `total`, `every` apart, until it
/// works; what came of the last try.
pub async fn check_for(address: &str, hub_key: &str, total: Duration, every: Duration) -> Outside {
    let started = Instant::now();
    loop {
        let left = total.saturating_sub(started.elapsed());
        let outcome =
            check(address, hub_key, left.clamp(Duration::from_secs(1), Duration::from_secs(20))).await;
        if outcome == Outside::Works || started.elapsed() + every >= total {
            return outcome;
        }
        tokio::time::sleep(every).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_failure_has_its_outcome() {
        assert_eq!(Outside::of(Failed::NoName), Outside::NoName);
        assert_eq!(Outside::of(Failed::Unreachable), Outside::Unreachable);
        assert_eq!(Outside::of(Failed::Status(530)), Outside::NotConnected);
        assert_eq!(Outside::of(Failed::Status(400)), Outside::Refused(400));
        assert_eq!(Outside::of(Failed::Timeout), Outside::NoAnswer);
        assert_eq!(Outside::of(Failed::Certificate), Outside::SomethingElse);
        assert_eq!(Outside::of(Failed::NotConnect), Outside::SomethingElse);
    }
}
