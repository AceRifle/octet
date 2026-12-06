//! A public name in front of the hub, run beside it.
//!
//! This crate knows nothing of the program that makes the name work (for
//! `octet connect publish`, Cloudflare's own `cloudflared`): the hub is
//! handed a [`Tunnel`] in [`crate::HubOptions::tunnel`] and only says when
//! to start and stop it, and asks how it is. Whoever hands it in runs the
//! program. What was published is written down in `hub.json` as
//! `cloudflare` ([`crate::files::Cloudflare`]); while it is there, the hub
//! starts the tunnel whenever it starts, and stops it when it stops.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

pub use crate::files::Cloudflare;

/// What runs the tunnel for the hub. The work is done elsewhere (never on
/// the hub's loop): `start` and `state` return at once, `stop` as soon as
/// what ran has ended (a moment; a few seconds at most).
pub trait Tunnel: Send + Sync + std::fmt::Debug {
    /// Run the tunnel `published` names in front of the hub's `port`, from
    /// now on until [`Tunnel::stop`] (one that runs already is started
    /// anew).
    fn start(&self, published: &Cloudflare, port: u16);
    /// Stop it, and do not start it again.
    fn stop(&self);
    /// How it is now.
    fn state(&self) -> TunnelState;
}

/// How the tunnel is, as the hub's `status` says it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct TunnelState {
    /// It holds at least one connection to Cloudflare.
    #[serde(default)]
    pub connected: bool,
    /// How many connections to Cloudflare it holds.
    #[serde(default)]
    pub connections: u32,
    /// Since when it is connected, or not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<DateTime<Utc>>,
    /// Why it is not running, in a sentence, when that is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}
