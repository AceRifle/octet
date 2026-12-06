//! The hub's line for commands given on the same computer.
//!
//! A local socket (`Paths::hub_socket`, through `octet_core::ipc`), never
//! the network: one JSON question and one JSON answer per connection.
//! Whoever can open it is the user the hub runs as.

use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use chrono::{DateTime, Utc};
use octet_core::ipc;
use octet_core::paths::Paths;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};

use crate::files::TailscaleServe;
use crate::mirror::Size;
use crate::shared::Count;
use crate::tunnel::TunnelState;
use crate::wire::{Asking, Device, Kind, SharedOverview, Tries};

/// What says that no hub runs here.
pub const NOT_RUNNING: &str = "Connect is not running on this computer.";

/// A question to the hub on this computer.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Question {
    Status,
    /// Make a pairing link; `look` for a device that may only read.
    Pair {
        #[serde(default)]
        look: bool,
    },
    Devices,
    /// By id or by name.
    Remove {
        device: String,
    },
    /// Let this computer's own engine in without a pairing link.
    AddMachine {
        name: String,
        public_key: String,
    },
    /// Where devices reach this hub from outside.
    /// `tailscale`: what setup switched on in Tailscale to make that
    /// address work, to be written down beside it. Left out, what is
    /// written down stays as it is.
    SetAddress {
        address: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tailscale: Option<TailscaleServe>,
        /// The address is reachable from the whole internet (`true`), or
        /// not any more (`false`). `true` switches `approval` on in the
        /// same step. Left out, it stays as it is.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        public: Option<bool>,
    },
    Stop,
    /// What the machines have in common: every item's head, and the
    /// versions kept beside one.
    Shared,
    /// Make a kept version (by its id) the item's content.
    SharedUse {
        id: String,
    },
    /// Throw a kept version away.
    SharedDrop {
        id: String,
    },
    /// Whether a new device has to be let in after its pairing link.
    /// Refused while the address is public.
    SetApproval {
        on: bool,
    },
    /// The devices that wait to be let in.
    Asking,
    /// Let in a device that waits (by id or by name).
    LetIn {
        device: String,
    },
    /// Refuse a device that waits (by id or by name).
    Refuse {
        device: String,
    },
    /// Connect is published at Cloudflare as `name`, carried by the tunnel
    /// with the id `tunnel`: in one step `address` becomes `wss://<name>`,
    /// `public` is set (and so `approval`), `cloudflare` is written down in
    /// `hub.json`, and the hub starts the tunnel ([`crate::tunnel`]).
    Publish {
        name: String,
        tunnel: String,
        /// The tunnel's own name at Cloudflare (`octet-…`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tunnel_name: Option<String>,
        /// The address devices use, in place of `wss://<name>` (only a
        /// development build of `octet` gives one: its stand-in's).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        address: Option<String>,
    },
    /// The tunnel is stopped, and `address`, `public` and `cloudflare` are
    /// cleared (`approval` stays as it is).
    Unpublish,
}

/// The hub's answer.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Status(Status),
    Pairing {
        link: String,
        expires: DateTime<Utc>,
    },
    Devices(Vec<Device>),
    /// The id of the device `add_machine` made (or found).
    Added {
        device: String,
    },
    Done,
    Shared(SharedOverview),
    Asking(Vec<Asking>),
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Status {
    /// The port on 127.0.0.1 the hub listens on.
    pub port: u16,
    pub address: Option<String>,
    pub name: String,
    pub version: String,
    /// Every connection there is now.
    pub connected: Vec<Connected>,
    /// How many devices may come in.
    pub devices: usize,
    /// How many conversations of how many machines this Connect keeps a
    /// copy of. `None` from a Connect that keeps none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror: Option<Size>,
    /// How many items the machines have in common, and how many versions
    /// are kept beside one. `None` from a Connect that shares nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<Count>,
    /// New devices have to be let in after their pairing link.
    #[serde(default)]
    pub approval: bool,
    /// The address is reachable from the whole internet (and so
    /// `approval` is on).
    #[serde(default)]
    pub public: bool,
    /// The tries Connect refused. `None` from a Connect of before it
    /// counted them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tries: Option<Tries>,
    /// How many devices wait to be let in.
    #[serde(default)]
    pub waiting: usize,
    /// What is published at Cloudflare, and how its tunnel is. `None`
    /// when nothing is (or from a Connect of before publishing).
    /// (Boxed: it is rarely there, and the answer stays small.)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published: Option<Box<Published>>,
}

/// The public name of a Connect, and its tunnel.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Published {
    pub name: String,
    /// The tunnel's id.
    pub tunnel: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tunnel_name: Option<String>,
    /// How the tunnel is. `None`: this hub runs no tunnel (it was started
    /// without one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<TunnelState>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Connected {
    pub device: String,
    pub name: String,
    pub kind: Kind,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    // (Boxed: an answer is much larger than a refusal.)
    Ok(Box<Reply>),
    Err(String),
}

/// Ask the hub on this computer. An answer that is a refusal comes back
/// as an error carrying the hub's sentence; so does there being no hub
/// ([`NOT_RUNNING`]).
pub async fn ask(paths: &Paths, question: &Question) -> Result<Reply> {
    let mut conn = match ipc::connect(&paths.hub_socket()).await {
        Ok(conn) => conn,
        Err(err) if ipc::is_absent(&err) => bail!(NOT_RUNNING),
        Err(err) => return Err(anyhow!("Connect on this computer cannot be reached: {err}")),
    };
    conn.writer.write(question).await?;
    let answer = tokio::time::timeout(Duration::from_secs(30), conn.reader.read::<Outcome>()).await;
    match answer {
        Ok(Ok(Some(Ok(Outcome::Ok(reply))))) => Ok(*reply),
        Ok(Ok(Some(Ok(Outcome::Err(why))))) => Err(anyhow!(why)),
        _ => bail!("Connect on this computer did not answer."),
    }
}

/// True when a hub answers on this computer.
pub async fn is_running(paths: &Paths) -> bool {
    ask(paths, &Question::Status).await.is_ok()
}

pub(crate) type Asked = (Question, oneshot::Sender<Result<Reply, String>>);

/// Take questions until the hub stops (the task is then dropped).
pub(crate) async fn listen(mut listener: ipc::Listener, hub: mpsc::UnboundedSender<Asked>) {
    loop {
        let conn = match listener.accept().await {
            Ok(conn) => conn,
            Err(_) => {
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let hub = hub.clone();
        tokio::spawn(async move {
            let ipc::Conn { mut reader, mut writer } = conn;
            let asked = tokio::time::timeout(Duration::from_secs(5), reader.read::<Question>()).await;
            let outcome = match asked {
                Ok(Ok(Some(Ok(question)))) => {
                    let (reply, answer) = oneshot::channel();
                    if hub.send((question, reply)).is_err() {
                        return;
                    }
                    match answer.await {
                        Ok(Ok(reply)) => Outcome::Ok(Box::new(reply)),
                        Ok(Err(why)) => Outcome::Err(why),
                        Err(_) => return,
                    }
                }
                Ok(Ok(Some(Err(_)))) => Outcome::Err("Connect did not understand that question.".into()),
                _ => return,
            };
            let _ = writer.write(&outcome).await;
        });
    }
}
