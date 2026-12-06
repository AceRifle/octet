//! The network key on its way between the person's machines (grants).
//!
//! The person's machines seal their shared secrets (API keys, tool servers)
//! with one network key: 32 random bytes and a short id
//! ([`octet_core::shared::NetworkKey`]). Each machine keeps it in its own
//! key store; **the hub never has it**. A machine that has it seals it to
//! another machine's public half ([`crate::keys::seal_to`]: a sealed box to
//! the X25519 form of the device's Ed25519 key) and gives that grant to
//! the hub, which only keeps it (`connect/grants.json`: key ids and sealed
//! boxes, nothing else) and hands it to the one machine it is for.
//!
//! - The key is made by the link on the computer Connect runs on, when the
//!   hub says there is none yet (`grants` with `make`).
//! - The hub tells every machine connection of a device that may do
//!   everything which machines have no grant for the current key, with
//!   their public halves (`wanting`); a link that has the key answers with
//!   a grant for each (`Up::Grants`). Its own grant comes as `mine`.
//! - Only machines that may do everything get one: a window-only device or
//!   one that may only look never does, and a device that is removed (or
//!   may only look from then on) loses its grant at the hub.
//! - `octet connect new-key` ([`crate::wire::Ask::NewKey`]) makes a new key
//!   with a new id, granted to every machine that is joined at that moment;
//!   the hub forgets every grant of the key before.
//!
//! This crate never touches a key store: whoever runs the link hands in a
//! [`Keeper`] that reads and keeps the key.

use std::path::{Path, PathBuf};

use anyhow::Result;
use chrono::{DateTime, Utc};
use octet_core::paths::Paths;
use octet_core::shared::NetworkKey;
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};

use crate::keys::{self, PrivateKey};
use crate::wire::{Grant, KeyMachine, GRANT_CHARS};

/// Where this computer keeps the network key: its key store, as the one
/// who runs the link hands it in. Both say what went wrong in a sentence.
pub trait Keeper: Send + Sync {
    /// The key as it was kept (`NetworkKey::to_text`). `Ok(None)`: there is
    /// none; `Err`: the key store could not be read just now.
    fn read(&self) -> Result<Option<String>, String>;
    fn keep(&self, text: &str) -> Result<(), String>;
}

/// A new network key: 32 bytes from the system's randomness, and an id of
/// 12 small letters and digits.
pub fn new_key() -> NetworkKey {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    NetworkKey { id: keys::random_characters(12), bytes }
}

/// The key sealed to one machine. `None` when its public half is not one.
pub fn grant(key: &NetworkKey, machine: &KeyMachine) -> Option<Grant> {
    let sealed = keys::seal_to(&machine.public_key, key.to_text().as_bytes())?;
    Some(Grant { device: machine.device.clone(), sealed })
}

/// Open this device's grant. `None` when it does not open with this key,
/// or what is inside is not a network key with the id the hub named.
pub fn open(device: &PrivateKey, sealed: &str, id: &str) -> Option<NetworkKey> {
    let plain = device.unseal(sealed)?;
    let key = NetworkKey::from_text(std::str::from_utf8(&plain).ok()?)?;
    (key.id == id).then_some(key)
}

/// A grant as Connect keeps it.
pub(crate) fn fits(grant: &Grant) -> bool {
    !grant.sealed.is_empty()
        && grant.sealed.len() <= GRANT_CHARS
        && grant.sealed.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

// ───────────────────────── the hub's side ─────────────────────────

/// One machine's grant of the current key.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub(crate) struct Held {
    pub device: String,
    pub sealed: String,
    /// The device that sealed it.
    pub by: String,
    pub at: DateTime<Utc>,
}

/// `connect/grants.json`: the current key's id and the grants of it.
/// Nothing in it opens without a machine's own private key.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub(crate) struct Grants {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    #[serde(default)]
    pub grants: Vec<Held>,
}

impl Grants {
    pub fn of(&self, device: &str) -> Option<&Held> {
        self.grants.iter().find(|held| held.device == device)
    }
}

/// Where the hub keeps the grants.
pub fn grants_file(paths: &Paths) -> PathBuf {
    paths.connect_dir().join("grants.json")
}

pub(crate) fn read(file: &Path) -> Result<Grants> {
    Ok(crate::files::read::<Grants>(file)?.unwrap_or_default())
}

pub(crate) fn write(file: &Path, grants: &Grants) -> Result<()> {
    crate::files::write(file, grants)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grant_opens_for_its_machine_only_and_with_its_id() {
        let key = new_key();
        assert!(NetworkKey::plain_id(&key.id) && key.id.len() == 12);
        assert_ne!(new_key().bytes, key.bytes);
        let device = PrivateKey::new();
        let machine = KeyMachine {
            device: "d1".into(),
            name: "PC".into(),
            public_key: device.public(),
            granted: false,
        };
        let grant = grant(&key, &machine).unwrap();
        assert_eq!(grant.device, "d1");
        assert!(fits(&grant), "{}", grant.sealed.len());
        assert_eq!(open(&device, &grant.sealed, &key.id), Some(key.clone()));
        // Another machine cannot open it; another id is not this key.
        assert_eq!(open(&PrivateKey::new(), &grant.sealed, &key.id), None);
        assert_eq!(open(&device, &grant.sealed, "other"), None);
        // Neither the key's bytes nor its text are in the grant.
        let hex: String = key.bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        assert!(!grant.sealed.contains(&hex) && !grant.sealed.contains(&key.id));
        let odd = KeyMachine { public_key: "nonsense".into(), ..machine };
        assert_eq!(super::grant(&key, &odd), None);
        assert!(!fits(&Grant { device: "d".into(), sealed: String::new() }));
        assert!(!fits(&Grant { device: "d".into(), sealed: "x".repeat(GRANT_CHARS + 1) }));
        assert!(!fits(&Grant { device: "d".into(), sealed: "a b".into() }));
    }
}
