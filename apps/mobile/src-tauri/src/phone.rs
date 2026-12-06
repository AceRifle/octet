//! The phone's place in the user's Connect: `connect/joined.json` under the
//! app's private data folder, and the device's key beside it, sealed with a
//! key that never leaves Android's key store (`device.sealed`).
//!
//! The phone joins as a device that is not a machine: it runs no threads,
//! it only reaches the computers that do.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use octet_connect::files::{self, Joined};
use octet_connect::{client, Ask, Invite, Kind, PrivateKey, Session, SessionOptions, State};
use octet_core::paths::Paths;
use octet_window::{Later, Membership, ThisDevice};

/// What seals and opens the device's key. On Android: an AES key made in
/// `AndroidKeyStore` that cannot be taken out of it (`OctetPlugin.kt`).
/// Every `Err` is a sentence for a person. Blocking: called off the async
/// loop.
pub trait Seal: Send + Sync + 'static {
    fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, String>;
    fn open(&self, sealed: &[u8]) -> Result<Vec<u8>, String>;
}

/// The name a phone has in the Connect when the person gives none.
pub const PHONE: &str = "Phone";

fn told(err: impl std::fmt::Display) -> String {
    format!("{err:#}")
}

pub struct Phone {
    paths: Paths,
    seal: Arc<dyn Seal>,
}

impl Phone {
    /// `root`: the app's private data folder.
    pub fn new(root: PathBuf, seal: Arc<dyn Seal>) -> Self {
        Self { paths: Paths::at(root), seal }
    }

    /// Where the sealed key is kept.
    pub fn sealed_file(&self) -> PathBuf {
        self.paths.connect_dir().join("device.sealed")
    }

    fn keep_key(&self, key: &PrivateKey) -> Result<(), String> {
        let sealed = self.seal.seal(key.to_text().as_bytes())?;
        let file = self.sealed_file();
        std::fs::create_dir_all(self.paths.connect_dir()).map_err(told)?;
        // Written whole beside it first, so a half-written key is never read.
        let part = file.with_extension("part");
        std::fs::write(&part, sealed).map_err(told)?;
        std::fs::rename(&part, &file).map_err(told)
    }

    fn forget_key(&self) -> Result<(), String> {
        match std::fs::remove_file(self.sealed_file()) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(told(err)),
        }
    }

    /// The device's key, opened; `Err` says why it cannot be.
    pub fn opened_key(&self) -> Result<Option<PrivateKey>, String> {
        let sealed = match std::fs::read(self.sealed_file()) {
            Ok(sealed) => sealed,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(told(err)),
        };
        let plain = self.seal.open(&sealed)?;
        let text =
            String::from_utf8(plain).map_err(|_| "The phone's key is not what Octet sealed.".to_string())?;
        PrivateKey::from_text(&text).map(Some).map_err(told)
    }
}

impl Membership for Phone {
    fn joined(&self) -> Result<Option<Joined>, String> {
        files::read_joined(&self.paths).map_err(told)
    }

    fn key(&self) -> Option<PrivateKey> {
        self.opened_key().ok().flatten()
    }

    fn join(&self, link: String, name: Option<String>) -> Later<'_, Option<String>> {
        Box::pin(async move {
            if files::read_joined(&self.paths).map_err(told)?.is_some() {
                return Err(ThisDevice::Phone.already_joined().to_string());
            }
            let invite = Invite::parse(link.trim()).map_err(told)?;
            let name = files::tidy_name(&name.unwrap_or_else(|| PHONE.to_string()));
            // The key is kept before it is used: a device the hub knows must
            // never be one whose key was lost.
            let key = PrivateKey::new();
            self.keep_key(&key)?;
            match client::join(&invite, &name, false, &key).await {
                Ok(joined_as) => {
                    files::write_joined(&self.paths, &joined_as.record(&invite, false)).map_err(told)?;
                    Ok(joined_as.waiting)
                }
                Err(err) => {
                    let _ = self.forget_key();
                    Err(told(err))
                }
            }
        })
    }

    fn leave(&self) -> Later<'_, ()> {
        Box::pin(async move {
            let Some(joined) = files::read_joined(&self.paths).map_err(told)? else { return Ok(()) };
            if let Ok(Some(key)) = self.opened_key() {
                forget_at_hub(&joined, key).await;
            }
            files::clear_joined(&self.paths).map_err(told)?;
            self.forget_key()
        })
    }

    /// What leaving removes, without asking Connect: `joined.json` and the
    /// sealed key.
    fn forget(&self) -> Result<(), String> {
        files::clear_joined(&self.paths).map_err(told)?;
        self.forget_key()
    }
}

/// Ask the hub to forget this device, when it can be reached. (What
/// `octet_accounts::connect::leave` does on a computer; the phone does not
/// have that crate.)
async fn forget_at_hub(joined: &Joined, key: PrivateKey) {
    let wait = Duration::from_secs(5);
    let Ok(session) = Session::start(SessionOptions::new(joined, key, Kind::Window)) else { return };
    if !matches!(tokio::time::timeout(wait, session.up()).await, Ok(Ok(()))) {
        return;
    }
    let asked = session.ask(Ask::RemoveDevice { device: joined.device.clone() });
    // The hub cuts a removed device off before its answer goes out.
    if !matches!(tokio::time::timeout(wait, asked).await, Ok(Ok(_))) {
        let mut state = session.state();
        let stopped = state.wait_for(|state| matches!(state, State::Stopped { .. }));
        let _ = tokio::time::timeout(Duration::from_secs(2), stopped).await;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A stand-in for the key store: not secure, only different from what
    /// it is given.
    pub(crate) struct Flip;

    impl Seal for Flip {
        fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, String> {
            Ok(plain.iter().map(|b| b ^ 0x5a).collect())
        }
        fn open(&self, sealed: &[u8]) -> Result<Vec<u8>, String> {
            self.seal(sealed)
        }
    }

    fn phone() -> (tempdir::Scratch, Phone) {
        let scratch = tempdir::Scratch::new();
        let phone = Phone::new(scratch.0.clone(), Arc::new(Flip));
        (scratch, phone)
    }

    mod tempdir {
        pub struct Scratch(pub std::path::PathBuf);
        impl Scratch {
            pub fn new() -> Self {
                let dir = std::env::temp_dir().join(format!("octet-mobile-{}", uuid()));
                std::fs::create_dir_all(&dir).unwrap();
                Self(dir)
            }
        }
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        /// The process, a number no other folder of this process had, and a
        /// fresh id: tests that start at the same moment (the clock is too
        /// coarse to tell them apart) never share a folder.
        fn uuid() -> String {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            format!("{}-{n}-{}", std::process::id(), octet_core::new_id())
        }
    }

    #[test]
    fn the_key_is_kept_sealed_and_opens_again() {
        let (_scratch, phone) = phone();
        assert!(phone.opened_key().unwrap().is_none());
        let key = PrivateKey::new();
        phone.keep_key(&key).unwrap();
        let on_disk = std::fs::read(phone.sealed_file()).unwrap();
        assert_ne!(on_disk, key.to_text().as_bytes());
        assert_eq!(phone.opened_key().unwrap().unwrap().public(), key.public());
        phone.forget_key().unwrap();
        assert!(phone.key().is_none());
    }

    #[test]
    fn a_link_that_is_not_one_keeps_nothing() {
        let (_scratch, phone) = phone();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let said = runtime.block_on(phone.join("not a link".to_string(), None));
        assert!(said.is_err());
        assert!(phone.joined().unwrap().is_none());
        assert!(!phone.sealed_file().exists());
    }

    #[test]
    fn a_link_to_nowhere_keeps_nothing() {
        let (_scratch, phone) = phone();
        // A real-looking link to a port where nothing listens.
        let invite = Invite {
            address: "ws://127.0.0.1:9".to_string(),
            hub_key: PrivateKey::new().public(),
            code: "x".to_string(),
        };
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let said = runtime.block_on(phone.join(invite.link(), None));
        assert!(said.is_err(), "{said:?}");
        assert!(phone.joined().unwrap().is_none());
        assert!(!phone.sealed_file().exists());
    }
}
