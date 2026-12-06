//! This computer as a part of an Octet Connect: joining one, leaving it
//! again, and who it is there.
//!
//! The one place for this, used by the command line (`octet connect join`,
//! `leave`) and by the app (Settings → Connect), so that both do exactly
//! the same. The private key goes through [`crate::secrets`] and is handed
//! to `octet-connect` from here; nothing else sees it.
//!
//! Only built with the feature `connect`: the engine and the runners use
//! this crate without it.

use std::time::Duration;

use anyhow::{bail, Result};
use octet_connect::client::{self, JoinedAs};
use octet_connect::files::{self, Joined};
use octet_connect::{link, Ask, Invite, Kind, PrivateKey, Session, SessionOptions, State};
use octet_core::paths::Paths;

use crate::secrets;

/// The name of this computer's own key in the key store.
pub const DEVICE: &str = "device";

/// Why the computer Connect itself runs on cannot leave it.
pub const CANNOT_LEAVE_ITSELF: &str =
    "Connect itself runs on this computer, so this computer cannot leave it. To \
                                       stop Connect: octet connect stop. To take it off this computer: octet \
                                       connect remove";

/// What is said when another computer's engine speaks another protocol
/// number than this build. The sentence lives in `octet-connect`, where
/// windows that do not use this crate find it too; it stays reachable here.
pub use octet_connect::too_far_apart;

/// One of Connect's keys from the key store (`device`, `hub`), when there
/// is one.
pub fn stored_key(paths: &Paths, which: &str) -> Result<Option<PrivateKey>> {
    match secrets::connect_key(paths, which) {
        Some(text) => PrivateKey::from_text(&text).map(Some),
        None => Ok(None),
    }
}

/// Who this computer is in the Connect it joined.
#[derive(Clone, Debug)]
pub struct Identity {
    /// What `joined.json` holds.
    pub joined: Joined,
    /// Its private key. `None` when the key store has none (any more):
    /// the computer then has to leave and join again.
    pub key: Option<PrivateKey>,
}

/// This computer's identity: `joined.json` and its key. `None` when it
/// has not joined a Connect.
pub fn identity(paths: &Paths) -> Result<Option<Identity>> {
    let Some(joined) = files::read_joined(paths)? else { return Ok(None) };
    // (A key that cannot be read is as good as none.)
    let key = stored_key(paths, DEVICE).ok().flatten();
    Ok(Some(Identity { joined, key }))
}

/// Whether Connect itself runs on this computer, and `joined` is this
/// computer's own place in it.
pub fn runs_here(paths: &Paths, joined: &Joined) -> Result<bool> {
    Ok(files::read_hub(paths)?.is_some_and(|hub| hub.public_key == joined.hub_key))
}

/// What this computer calls itself.
pub fn computer_name() -> String {
    let named = ["COMPUTERNAME", "HOSTNAME"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .chain(std::fs::read_to_string("/etc/hostname").ok())
        .map(|name| name.trim().to_string())
        .find(|name| !name.is_empty());
    let named = named.or_else(|| {
        let mut command = std::process::Command::new("hostname");
        command.stdin(std::process::Stdio::null());
        // (The app has no console: none must flash up for this.)
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let output = command.output().ok()?;
        let name = String::from_utf8_lossy(&output.stdout).trim().to_string();
        (!name.is_empty()).then_some(name)
    });
    files::tidy_name(&named.unwrap_or_else(|| "This computer".to_string()))
}

/// Join the Connect a pairing link leads to: make this computer's key,
/// join with the link, and keep the key (in the key store) and what
/// Connect said (`joined.json`). `name`: what this computer is called
/// there; left out, its own name. `machine`: it runs threads for the
/// others (otherwise it only reaches them).
///
/// Refused with a sentence when this computer has joined one already,
/// when the link is not one, and with Connect's own sentence when it says
/// no. Nothing is kept then.
pub async fn join(paths: &Paths, link: &str, name: Option<String>, machine: bool) -> Result<JoinedAs> {
    if let Some(joined) = files::read_joined(paths)? {
        bail!(
            "This computer is already joined to a Connect ({}) as {}. Leave it first with: octet connect leave",
            joined.address,
            joined.name
        );
    }
    let invite = Invite::parse(link.trim())?;
    let name = files::tidy_name(&name.unwrap_or_else(computer_name));
    // The key is kept before it is used: a device the hub knows must never
    // be one whose key was lost.
    let key = PrivateKey::new();
    secrets::set_connect_key(paths, DEVICE, &key.to_text())?;
    let joined_as = match client::join(&invite, &name, machine, &key).await {
        Ok(joined_as) => joined_as,
        Err(err) => {
            let _ = secrets::clear_connect_key(paths, DEVICE);
            return Err(err);
        }
    };
    link::clear_status(paths);
    files::write_joined(paths, &joined_as.record(&invite, machine))?;
    Ok(joined_as)
}

/// What leaving did.
#[derive(Clone, Debug)]
pub struct Left {
    /// Who this computer was there.
    pub joined: Joined,
    /// Whether Connect could be told. When not, it still lists this
    /// computer, and it is to be removed there.
    pub forgotten: bool,
}

/// Take this computer out of its Connect: Connect is asked to forget the
/// device when it can be reached, and `joined.json`, the keys (the device
/// key and the network key) and the link's status are removed. Threads
/// are not touched. `None` when this computer had not joined one.
///
/// Refused with a sentence on the computer Connect itself runs on.
pub async fn leave(paths: &Paths) -> Result<Option<Left>> {
    let Some(joined) = files::read_joined(paths)? else { return Ok(None) };
    if runs_here(paths, &joined)? {
        bail!(CANNOT_LEAVE_ITSELF);
    }
    let forgotten = match stored_key(paths, DEVICE) {
        Ok(Some(key)) => forget_at_hub(&joined, key).await,
        _ => false,
    };
    files::clear_joined(paths)?;
    secrets::clear_connect_key(paths, DEVICE)?;
    // The key the machines of that Connect seal their secrets with is of
    // no use here any more. (What was opened with it stays.)
    secrets::clear_connect_key(paths, crate::sealed::NETWORK)?;
    link::clear_status(paths);
    Ok(Some(Left { joined, forgotten }))
}

/// Ask the hub to forget this device. True when it has (or did not know
/// it any more).
async fn forget_at_hub(joined: &Joined, key: PrivateKey) -> bool {
    let wait = Duration::from_secs(5);
    let Ok(session) = Session::start(SessionOptions::new(joined, key, Kind::Window)) else { return false };
    let forgotten = |session: &Session| matches!(session.now(), State::Stopped { .. });
    match tokio::time::timeout(wait, session.up()).await {
        Ok(Ok(())) => {}
        // The hub does not know this device any more.
        Ok(Err(_)) => return forgotten(&session),
        Err(_) => return false,
    }
    let asked = session.ask(Ask::RemoveDevice { device: joined.device.clone() });
    match tokio::time::timeout(wait, asked).await {
        Ok(Ok(_)) => true,
        // The hub cuts a removed device off before its answer goes out.
        Ok(Err(_)) => {
            let mut state = session.state();
            let stopped = state.wait_for(|state| matches!(state, State::Stopped { .. }));
            tokio::time::timeout(Duration::from_secs(2), stopped).await.is_ok_and(|reached| reached.is_ok())
        }
        Err(_) => false,
    }
}
