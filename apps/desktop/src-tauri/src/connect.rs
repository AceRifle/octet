//! The app and Octet Connect: this computer's place in the user's
//! Connect, kept where `octet connect join` keeps it.
//!
//! Everything else of the window's side of Connect (the session, a kept
//! connection per machine, the events `octet:connect`, `octet:remote` and
//! `octet:upload`, files and pictures of a thread on another machine) is
//! `octet-window`, which the phone app uses too. What it is handed here is
//! [`Disk`]: `connect/joined.json`, the key store and the link's status of
//! this computer, through `octet-accounts`, the one piece of code for
//! joining and leaving that the command line uses as well.

use octet_accounts::connect as membership;
use octet_accounts::secrets;
use octet_connect::admin::{self, Question, Reply};
use octet_connect::files::{self, Joined};
use octet_connect::link::{self, LinkStatus};
use octet_connect::PrivateKey;
use octet_core::paths::Paths;
use octet_window::{Gate, Later, Membership};

fn told(err: impl std::fmt::Display) -> String {
    format!("{err:#}")
}

/// This computer's place in its Connect: `connect/joined.json` and the
/// device's key in the key store, under `paths`. It joins as a computer
/// that runs threads for the others (a machine).
pub struct Disk {
    paths: Paths,
}

impl Disk {
    pub fn new(paths: Paths) -> Self {
        Self { paths }
    }
}

impl Membership for Disk {
    fn joined(&self) -> Result<Option<Joined>, String> {
        files::read_joined(&self.paths).map_err(told)
    }

    fn key(&self) -> Option<PrivateKey> {
        membership::stored_key(&self.paths, membership::DEVICE).ok().flatten()
    }

    fn hub_here(&self) -> bool {
        files::hub_file(&self.paths).is_file()
    }

    fn link_status(&self) -> Option<LinkStatus> {
        link::read_status(&self.paths)
    }

    fn join(&self, link: String, name: Option<String>) -> Later<'_, Option<String>> {
        Box::pin(async move {
            membership::join(&self.paths, &link, name, true).await.map(|joined| joined.waiting).map_err(told)
        })
    }

    /// What leaving removes here (`octet-accounts`' `leave` without asking
    /// Connect): `joined.json`, the device key, the network key and the
    /// link's status. The engine stops the link once `joined.json` is gone.
    fn forget(&self) -> Result<(), String> {
        files::clear_joined(&self.paths).map_err(told)?;
        secrets::clear_connect_key(&self.paths, membership::DEVICE).map_err(told)?;
        secrets::clear_connect_key(&self.paths, octet_accounts::sealed::NETWORK).map_err(told)?;
        link::clear_status(&self.paths);
        Ok(())
    }

    /// On the computer Connect runs on, its own line says whether new
    /// devices have to be let in (elsewhere nothing says it).
    fn gate(&self) -> Later<'_, Gate> {
        Box::pin(async move {
            if !files::hub_file(&self.paths).is_file() {
                return Ok(Gate::default());
            }
            match admin::ask(&self.paths, &Question::Status).await.map_err(told)? {
                Reply::Status(status) => {
                    Ok(Gate { approval: Some(status.approval), public: Some(status.public), tries: None })
                }
                _ => Ok(Gate::default()),
            }
        })
    }

    fn may_leave(&self, joined: &Joined) -> Result<(), String> {
        match membership::runs_here(&self.paths, joined).map_err(told)? {
            true => Err(membership::CANNOT_LEAVE_ITSELF.to_string()),
            false => Ok(()),
        }
    }

    fn leave(&self) -> Later<'_, ()> {
        Box::pin(async move { membership::leave(&self.paths).await.map(drop).map_err(told) })
    }
}

#[cfg(test)]
mod tests;
