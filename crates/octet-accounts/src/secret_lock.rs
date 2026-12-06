//! The lock of a computer's named secrets, and the forms a secret's value
//! is kept in.
//!
//! **One lock for all secrets of a computer.** A random 32-byte data key
//! seals every value; the data key itself is kept wrapped with a key made
//! from the person's passphrase. Changing the passphrase wraps the same data
//! key anew (the values stay as they are); only the engine ever holds the
//! data key open, in memory.
//!
//! - The key made from the passphrase: Argon2id ([`COSTS`]: 64 MiB, 3
//!   passes, 1 lane; a fresh random 16-byte salt for every wrapping).
//! - Wrapping and sealing: XChaCha20-Poly1305 with a fresh random nonce each
//!   time. A value is sealed with its secret's name bound in as associated
//!   data ([`bound`]), so a value moved under another name does not open;
//!   the lock's text binds its own form, costs and salt the same way.
//!
//! The forms are text, versioned and telling about themselves:
//!
//! - the lock: `octet-secrets-lock/1;argon2id;m=<KiB>;t=<passes>;p=<lanes>;<salt>;<sealed>`
//! - a sealed value: `octet-secret/1;sealed;<sealed>`
//! - a value without a lock (only where the key store is the system's
//!   own): `octet-secret/1;plain;<base64 of the value>`
//!
//! where `<sealed>` is the base64 of the nonce and what was sealed. Base64
//! keeps a value whole through a store that trims what it keeps (the files).
//!
//! No error here ever holds a value, a key or a passphrase, and no type
//! here prints one.

use anyhow::{anyhow, bail, Result};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use chacha20poly1305::aead::rand_core::RngCore;
use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use zeroize::Zeroizing;

/// The lock's form, and the start every form of a later version shares.
pub const LOCK_FORM: &str = "octet-secrets-lock/1";
const LOCK_FAMILY: &str = "octet-secrets-lock/";
/// A value's form, and the start every form of a later version shares.
pub const VALUE_FORM: &str = "octet-secret/1";
const VALUE_FAMILY: &str = "octet-secret/";

/// What a wrong passphrase is told.
pub const WRONG_PASSPHRASE: &str = "That passphrase does not open the secrets.";
const NEWER: &str = "The secrets were kept by a newer Octet. Update Octet to use them.";
const DAMAGED: &str = "A kept secret is damaged.";
const LOCK_DAMAGED: &str = "The secrets' lock is damaged.";

/// The length of a nonce in front of the sealed bytes.
const NONCE: usize = 24;
/// The length of a salt.
const SALT: usize = 16;

/// How slow the key made from a passphrase is to make: Argon2id with
/// `m` KiB of memory, `t` passes and `p` lanes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Costs {
    pub m: u32,
    pub t: u32,
    pub p: u32,
}

/// The costs every new wrapping gets: 64 MiB, 3 passes, 1 lane (the second
/// of RFC 9106's recommended settings, with one lane: the engine opens the
/// lock at most once in 12 hours, so a third of a second there is nothing,
/// and every guess at the passphrase costs an attacker as much).
pub const COSTS: Costs = Costs { m: 64 * 1024, t: 3, p: 1 };

/// The most a lock's text may ask for (a damaged or changed text must not
/// make the engine take a gigabyte): 1 GiB, 10 passes, 8 lanes.
const COSTS_MOST: Costs = Costs { m: 1024 * 1024, t: 10, p: 8 };

/// The data key that seals every value. Wiped when dropped; never printed.
#[derive(Clone)]
pub struct DataKey(Zeroizing<[u8; 32]>);

impl std::fmt::Debug for DataKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DataKey([hidden])")
    }
}

impl DataKey {
    /// A new random data key.
    pub fn new() -> Self {
        let mut bytes = Zeroizing::new([0u8; 32]);
        OsRng.fill_bytes(bytes.as_mut());
        DataKey(bytes)
    }

    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new(Key::from_slice(self.0.as_ref()))
    }
}

impl Default for DataKey {
    fn default() -> Self {
        Self::new()
    }
}

/// What a secret's name is bound into its sealed value as.
fn bound(name: &str) -> Vec<u8> {
    let mut out = b"octet secret 1\0".to_vec();
    out.extend_from_slice(&(name.len() as u64).to_be_bytes());
    out.extend_from_slice(name.as_bytes());
    out
}

/// Seal `plain` under `cipher` with a fresh nonce: nonce and sealed bytes.
fn encrypt(cipher: &XChaCha20Poly1305, aad: &[u8], plain: &[u8]) -> Result<Vec<u8>> {
    let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
    let sealed = cipher
        .encrypt(&nonce, Payload { msg: plain, aad })
        .map_err(|_| anyhow!("Octet could not seal a secret."))?;
    let mut bytes = nonce.to_vec();
    bytes.extend_from_slice(&sealed);
    Ok(bytes)
}

/// Open what [`encrypt`] gave; `None` when it does not open.
fn decrypt(cipher: &XChaCha20Poly1305, aad: &[u8], bytes: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    if bytes.len() < NONCE {
        return None;
    }
    let (nonce, sealed) = bytes.split_at(NONCE);
    cipher.decrypt(XNonce::from_slice(nonce), Payload { msg: sealed, aad }).ok().map(Zeroizing::new)
}

/// The key made from a passphrase with these costs and salt.
fn derived(passphrase: &str, salt: &[u8], costs: Costs) -> Result<Zeroizing<[u8; 32]>> {
    let params =
        argon2::Params::new(costs.m, costs.t, costs.p, Some(32)).map_err(|_| anyhow!(LOCK_DAMAGED))?;
    let argon = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    let mut out = Zeroizing::new([0u8; 32]);
    argon
        .hash_password_into(passphrase.as_bytes(), salt, out.as_mut())
        .map_err(|_| anyhow!("Octet could not make a key from that passphrase."))?;
    Ok(out)
}

/// The part of a lock's text that is bound into its sealed key: its form,
/// costs and salt, each followed by `;`.
fn lock_head(costs: Costs, salt: &str) -> String {
    format!("{LOCK_FORM};argon2id;m={};t={};p={};{salt};", costs.m, costs.t, costs.p)
}

/// Wrap the data key with a key made from `passphrase` ([`COSTS`]): the
/// lock's text, as it is kept.
pub fn lock(key: &DataKey, passphrase: &str) -> Result<String> {
    lock_with(key, passphrase, COSTS)
}

/// [`lock`], with other costs (for the tests, which must not wait).
pub fn lock_with(key: &DataKey, passphrase: &str, costs: Costs) -> Result<String> {
    let mut salt = [0u8; SALT];
    OsRng.fill_bytes(&mut salt);
    let salt = BASE64.encode(salt);
    let head = lock_head(costs, &salt);
    let kek = derived(passphrase, &BASE64.decode(&salt)?, costs)?;
    let wrapping = XChaCha20Poly1305::new(Key::from_slice(kek.as_ref()));
    let sealed = encrypt(&wrapping, head.as_bytes(), key.0.as_ref())?;
    Ok(format!("{head}{}", BASE64.encode(sealed)))
}

/// The lock's text read: its costs, salt and sealed key.
struct LockText {
    head: String,
    costs: Costs,
    salt: Vec<u8>,
    sealed: Vec<u8>,
}

fn read_lock(text: &str) -> Result<LockText> {
    let text = text.trim();
    let fields: Vec<&str> = text.split(';').collect();
    match fields.first() {
        Some(form) if *form == LOCK_FORM => {}
        Some(form) if form.starts_with(LOCK_FAMILY) => bail!(NEWER),
        _ => bail!(LOCK_DAMAGED),
    }
    let [_, kind, m, t, p, salt, sealed] = fields.as_slice() else { bail!(LOCK_DAMAGED) };
    if *kind != "argon2id" {
        bail!(LOCK_DAMAGED);
    }
    let cost = |field: &str, name: &str, most: u32| -> Result<u32> {
        let value: u32 = field
            .strip_prefix(name)
            .and_then(|value| value.parse().ok())
            .ok_or_else(|| anyhow!(LOCK_DAMAGED))?;
        if value == 0 || value > most {
            bail!(LOCK_DAMAGED);
        }
        Ok(value)
    };
    let costs = Costs {
        m: cost(m, "m=", COSTS_MOST.m)?,
        t: cost(t, "t=", COSTS_MOST.t)?,
        p: cost(p, "p=", COSTS_MOST.p)?,
    };
    let salt_bytes = BASE64.decode(salt).map_err(|_| anyhow!(LOCK_DAMAGED))?;
    let sealed = BASE64.decode(sealed).map_err(|_| anyhow!(LOCK_DAMAGED))?;
    if salt_bytes.len() < 8 {
        bail!(LOCK_DAMAGED);
    }
    Ok(LockText { head: lock_head(costs, salt), costs, salt: salt_bytes, sealed })
}

/// The costs a lock's text was made with (what a later version may raise).
pub fn lock_costs(text: &str) -> Result<Costs> {
    Ok(read_lock(text)?.costs)
}

/// Open the lock with a passphrase: the data key. A wrong passphrase (and a
/// lock whose text was changed) is [`WRONG_PASSPHRASE`].
pub fn unlock(text: &str, passphrase: &str) -> Result<DataKey> {
    let read = read_lock(text)?;
    let kek = derived(passphrase, &read.salt, read.costs)?;
    let wrapping = XChaCha20Poly1305::new(Key::from_slice(kek.as_ref()));
    let opened =
        decrypt(&wrapping, read.head.as_bytes(), &read.sealed).ok_or_else(|| anyhow!(WRONG_PASSPHRASE))?;
    let bytes: [u8; 32] = opened.as_slice().try_into().map_err(|_| anyhow!(LOCK_DAMAGED))?;
    Ok(DataKey(Zeroizing::new(bytes)))
}

/// What form a kept value is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// Kept as it is (only where the key store is the system's own).
    Plain,
    /// Sealed with the data key.
    Sealed,
}

/// The form of a kept value, and what follows it.
fn read_value(text: &str) -> Result<(Form, &str)> {
    let text = text.trim();
    let mut fields = text.splitn(3, ';');
    match fields.next() {
        Some(form) if form == VALUE_FORM => {}
        Some(form) if form.starts_with(VALUE_FAMILY) => bail!(NEWER),
        _ => bail!(DAMAGED),
    }
    let form = match fields.next() {
        Some("plain") => Form::Plain,
        Some("sealed") => Form::Sealed,
        _ => bail!(DAMAGED),
    };
    Ok((form, fields.next().ok_or_else(|| anyhow!(DAMAGED))?))
}

/// The form a kept value is in.
pub fn form(text: &str) -> Result<Form> {
    Ok(read_value(text)?.0)
}

/// A value kept without a lock.
pub fn plain(value: &str) -> String {
    format!("{VALUE_FORM};plain;{}", BASE64.encode(value.as_bytes()))
}

/// A value sealed with the data key, its secret's name bound in. The same
/// value sealed twice gives two different texts.
pub fn seal(key: &DataKey, name: &str, value: &str) -> Result<String> {
    let sealed = encrypt(&key.cipher(), &bound(name), value.as_bytes())?;
    Ok(format!("{VALUE_FORM};sealed;{}", BASE64.encode(sealed)))
}

/// A kept value as it was given: a plain one as it is, a sealed one with
/// the data key (`None`: the lock is closed). A value sealed under another
/// name does not open.
pub fn open(key: Option<&DataKey>, name: &str, text: &str) -> Result<Zeroizing<String>> {
    let (form, rest) = read_value(text)?;
    let bytes = match form {
        Form::Plain => Zeroizing::new(BASE64.decode(rest).map_err(|_| anyhow!(DAMAGED))?),
        Form::Sealed => {
            let key = key.ok_or_else(|| anyhow!("The secrets are locked."))?;
            let sealed = BASE64.decode(rest).map_err(|_| anyhow!(DAMAGED))?;
            decrypt(&key.cipher(), &bound(name), &sealed).ok_or_else(|| anyhow!(DAMAGED))?
        }
    };
    let text = std::str::from_utf8(&bytes).map_err(|_| anyhow!(DAMAGED))?;
    Ok(Zeroizing::new(text.to_string()))
}

/// How long a sealed value of `bytes` bytes is, kept (the longest form).
pub fn sealed_len(bytes: usize) -> usize {
    VALUE_FORM.len() + ";sealed;".len() + (NONCE + bytes + 16).div_ceil(3) * 4
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Quick costs: the tests must not wait for the real ones each time.
    const QUICK: Costs = Costs { m: 64, t: 1, p: 1 };

    #[test]
    fn a_lock_opens_with_its_passphrase_only() {
        let key = DataKey::new();
        let text = lock_with(&key, "not-a-real-passphrase-1", QUICK).unwrap();
        assert!(text.starts_with("octet-secrets-lock/1;argon2id;m=64;t=1;p=1;"), "{text}");
        assert_eq!(lock_costs(&text).unwrap(), QUICK);
        let opened = unlock(&text, "not-a-real-passphrase-1").unwrap();
        assert_eq!(opened.0.as_ref(), key.0.as_ref());
        assert_eq!(unlock(&text, "not-a-real-passphrase-2").unwrap_err().to_string(), WRONG_PASSPHRASE);
        // The same key wrapped again (a new passphrase): another text, the same key.
        let again = lock_with(&key, "not-a-real-passphrase-2", QUICK).unwrap();
        assert_ne!(again, text);
        assert_eq!(unlock(&again, "not-a-real-passphrase-2").unwrap().0.as_ref(), key.0.as_ref());
        assert!(unlock(&again, "not-a-real-passphrase-1").is_err());
        // Nothing prints a key.
        assert_eq!(format!("{key:?}"), "DataKey([hidden])");
    }

    /// The real costs, once: what the engine makes opens.
    #[test]
    fn the_real_costs_round_trip() {
        let key = DataKey::new();
        let text = lock(&key, "not-a-real-passphrase").unwrap();
        assert!(text.starts_with("octet-secrets-lock/1;argon2id;m=65536;t=3;p=1;"), "{text}");
        assert_eq!(unlock(&text, "not-a-real-passphrase").unwrap().0.as_ref(), key.0.as_ref());
    }

    #[test]
    fn a_changed_lock_does_not_open() {
        let key = DataKey::new();
        let text = lock_with(&key, "not-a-real-passphrase", QUICK).unwrap();
        // The sealed key changed: refused as a wrong passphrase would be.
        let mut tampered = text.clone().into_bytes();
        let last = tampered.len() - 3;
        tampered[last] = if tampered[last] == b'A' { b'B' } else { b'A' };
        let tampered = String::from_utf8(tampered).unwrap();
        assert!(unlock(&tampered, "not-a-real-passphrase").is_err());
        // Its costs changed (they are bound in): refused too.
        let cheaper = text.replace(";t=1;", ";t=2;");
        assert_ne!(cheaper, text);
        assert_eq!(unlock(&cheaper, "not-a-real-passphrase").unwrap_err().to_string(), WRONG_PASSPHRASE);
        // Costs beyond the most, and texts that are no lock.
        assert_eq!(
            unlock(&text.replace(";m=64;", ";m=99999999;"), "x").unwrap_err().to_string(),
            LOCK_DAMAGED
        );
        assert_eq!(unlock("nonsense", "x").unwrap_err().to_string(), LOCK_DAMAGED);
        assert_eq!(unlock("octet-secrets-lock/1;argon2id;m=64", "x").unwrap_err().to_string(), LOCK_DAMAGED);
    }

    #[test]
    fn a_form_says_its_version() {
        let key = DataKey::new();
        let sealed = seal(&key, "api-token", "not-a-real-secret-value").unwrap();
        assert!(sealed.starts_with("octet-secret/1;sealed;"), "{sealed}");
        assert_eq!(form(&sealed).unwrap(), Form::Sealed);
        let kept = plain("not-a-real-secret-value");
        assert!(kept.starts_with("octet-secret/1;plain;"), "{kept}");
        assert_eq!(form(&kept).unwrap(), Form::Plain);
        // A later version is told apart from damage.
        let later = sealed.replacen("octet-secret/1;", "octet-secret/2;", 1);
        assert_eq!(form(&later).unwrap_err().to_string(), NEWER);
        assert_eq!(open(Some(&key), "api-token", &later).unwrap_err().to_string(), NEWER);
        let text = lock_with(&key, "not-a-real-passphrase", QUICK).unwrap();
        let later = text.replacen("octet-secrets-lock/1;", "octet-secrets-lock/2;", 1);
        assert_eq!(unlock(&later, "not-a-real-passphrase").unwrap_err().to_string(), NEWER);
        assert_eq!(form("something else").unwrap_err().to_string(), DAMAGED);
        assert_eq!(form("octet-secret/1;other;x").unwrap_err().to_string(), DAMAGED);
    }

    #[test]
    fn a_value_opens_under_its_own_name_only() {
        let key = DataKey::new();
        let value = "not-a-real-secret\nwith a second line\r\nand a third  ";
        let sealed = seal(&key, "deploy-key", value).unwrap();
        assert_eq!(open(Some(&key), "deploy-key", &sealed).unwrap().as_str(), value);
        // Moved under another name, it does not open.
        assert_eq!(open(Some(&key), "deploy-kez", &sealed).unwrap_err().to_string(), DAMAGED);
        // Nor under another key, nor without one.
        assert!(open(Some(&DataKey::new()), "deploy-key", &sealed).is_err());
        assert_eq!(open(None, "deploy-key", &sealed).unwrap_err().to_string(), "The secrets are locked.");
        // A plain one needs no key, and keeps every byte (the store's trim
        // cannot reach inside base64).
        let kept = plain(value);
        assert!(!kept.contains("not-a-real-secret"));
        assert_eq!(open(None, "deploy-key", &format!("  {kept}\n")).unwrap().as_str(), value);
    }

    #[test]
    fn two_seals_of_one_value_differ() {
        let key = DataKey::new();
        let one = seal(&key, "token", "not-a-real-secret-value").unwrap();
        let two = seal(&key, "token", "not-a-real-secret-value").unwrap();
        assert_ne!(one, two);
        assert_eq!(open(Some(&key), "token", &one).unwrap(), open(Some(&key), "token", &two).unwrap());
        // Neither shows the value, as it is or in base64.
        for text in [&one, &two] {
            assert!(!text.contains("not-a-real-secret-value"));
            assert!(!text.contains(&BASE64.encode("not-a-real-secret-value")));
        }
        assert_eq!(one.len(), sealed_len("not-a-real-secret-value".len()));
    }
}
