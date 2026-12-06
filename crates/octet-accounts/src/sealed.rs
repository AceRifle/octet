//! Sealing what the person's machines share that is secret: API keys and
//! the entries of their own tool servers.
//!
//! Such an item crosses between the machines through Octet Connect, and is
//! never readable on the way: the engine seals it here before it hands it
//! to anyone (its own link included), and opens it here when one arrives.
//! Everything in between (Octet's own protocol, the link, the hub, its
//! files and logs) only ever holds what [`seal`] gives.
//!
//! The key is the **network key** of the person's machines
//! ([`NetworkKey`]: 32 random bytes and an id), kept in this computer's key
//! store ([`crate::secrets`], the entry `network`). It gets here sealed to
//! this computer's own public key (the link does that); the hub never has
//! it. A machine without it can neither seal nor open, and says so.
//!
//! - **Sealing** is XChaCha20-Poly1305 (the crate `chacha20poly1305`) with
//!   a fresh random nonce each time. The item's kind and name are bound in
//!   as associated data ([`bound`]), so a sealed content cannot be moved to
//!   another item. What is sealed is the content's one fixed writing
//!   (`octet_core::shared::written`). The result is
//!   `{"key": "<key id>", "sealed": "<base64 of nonce and ciphertext>"}`.
//! - **The hash** of a secret item is HMAC-SHA-256 (the crate `hmac`) with
//!   the network key over that same writing: equal on every machine that
//!   has the key exactly when the content is equal, different under
//!   another key, and telling nothing to whoever has no key. It is never a
//!   hash of the sealed bytes (those differ each time) and never a plain
//!   hash of the secret.
//!
//! No error here ever contains a content or a key.

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use hmac::{Hmac, Mac};
use octet_core::paths::Paths;
use octet_core::shared::written;
pub use octet_core::shared::NetworkKey;
use serde_json::{json, Value};
use sha2::Sha256;

/// The entry of the key store that holds the network key.
pub const NETWORK: &str = "network";

/// The length of the nonce in front of the sealed bytes.
const NONCE: usize = 24;

/// This computer's network key, read from the key store now. `None` when
/// it has none (it has not joined, was not handed one yet), or the key
/// store cannot be read just now.
pub fn network_key(paths: &Paths) -> Option<NetworkKey> {
    NetworkKey::from_text(&crate::secrets::connect_key(paths, NETWORK)?)
}

/// Why a sealed content was not opened. Never holds anything of it.
#[derive(Debug, PartialEq, Eq)]
pub enum NotOpened {
    /// It was sealed with another key than the one given: the id of that
    /// key.
    OtherKey(String),
    /// It is not a sealed content at all, was changed on the way, or
    /// belongs to another item.
    Damaged,
}

/// What a kind and a name are bound into a sealed content as: both with
/// their lengths in front, so that no two pairs give the same bytes.
fn bound(kind: &str, name: &str) -> Vec<u8> {
    let mut out = b"octet shared secret 1\0".to_vec();
    for part in [kind, name] {
        out.extend_from_slice(&(part.len() as u64).to_be_bytes());
        out.extend_from_slice(part.as_bytes());
    }
    out
}

fn cipher(key: &NetworkKey) -> XChaCha20Poly1305 {
    XChaCha20Poly1305::new(Key::from_slice(&key.bytes))
}

/// The one place bytes are encrypted: `nonce` must never be used twice
/// with one key ([`seal`] draws a fresh random one each time).
fn encrypt(key: &NetworkKey, nonce: &XNonce, bound: &[u8], plain: &[u8]) -> Option<Vec<u8>> {
    cipher(key).encrypt(nonce, Payload { msg: plain, aad: bound }).ok()
}

/// Seal the content of the item `kind`/`name`. The same content sealed
/// twice gives two different results.
pub fn seal(key: &NetworkKey, kind: &str, name: &str, content: &Value) -> anyhow::Result<Value> {
    let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
    let sealed = encrypt(key, &nonce, &bound(kind, name), &written(content)).ok_or_else(|| {
        anyhow::anyhow!("Octet could not seal the {kind} `{name}` for your other machines.")
    })?;
    let mut bytes = nonce.to_vec();
    bytes.extend_from_slice(&sealed);
    Ok(json!({ "key": key.id, "sealed": BASE64.encode(bytes) }))
}

/// The id of the key a sealed content says it was sealed with; `None`
/// when it is not a sealed content.
pub fn sealed_with(sealed: &Value) -> Option<&str> {
    sealed.get("sealed").and_then(Value::as_str)?;
    sealed.get("key").and_then(Value::as_str)
}

/// Open what [`seal`] gave for exactly this item, with the key it was
/// sealed with.
pub fn open(key: &NetworkKey, kind: &str, name: &str, sealed: &Value) -> Result<Value, NotOpened> {
    let with = sealed_with(sealed).ok_or(NotOpened::Damaged)?;
    if with != key.id {
        return Err(NotOpened::OtherKey(with.to_string()));
    }
    let text = sealed.get("sealed").and_then(Value::as_str).ok_or(NotOpened::Damaged)?;
    let bytes = BASE64.decode(text).map_err(|_| NotOpened::Damaged)?;
    if bytes.len() < NONCE {
        return Err(NotOpened::Damaged);
    }
    let (nonce, sealed) = bytes.split_at(NONCE);
    let plain = cipher(key)
        .decrypt(XNonce::from_slice(nonce), Payload { msg: sealed, aad: &bound(kind, name) })
        .map_err(|_| NotOpened::Damaged)?;
    serde_json::from_slice(&plain).map_err(|_| NotOpened::Damaged)
}

fn mac(key: &[u8], bytes: &[u8]) -> Vec<u8> {
    // (HMAC takes a key of any length; this cannot fail.)
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(key).expect("HMAC takes a key of any length");
    mac.update(bytes);
    mac.finalize().into_bytes().to_vec()
}

/// The hash of a secret item's content, as 64 small hexadecimal
/// characters: the same on every machine that has this key, for the same
/// content.
pub fn hash(key: &NetworkKey, content: &Value) -> String {
    mac(&key.bytes, &written(content)).iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(id: &str, fill: u8) -> NetworkKey {
        NetworkKey { id: id.to_string(), bytes: [fill; 32] }
    }

    fn account() -> Value {
        json!({ "provider": "openai-api", "label": "Work", "base_url": null, "key": "sk-test-0123456789" })
    }

    #[test]
    fn what_is_sealed_opens_for_its_item_and_its_key_only() {
        let (one, other) = (key("k1", 7), key("k2", 9));
        let sealed = seal(&one, "account", "acct-1", &account()).unwrap();
        assert_eq!(sealed["key"], "k1");
        assert_eq!(open(&one, "account", "acct-1", &sealed), Ok(account()));
        // Nothing of the content is readable in it.
        let text = sealed.to_string();
        assert!(!text.contains("sk-test") && !text.contains("openai") && !text.contains("Work"), "{text}");
        let raw = BASE64.decode(sealed["sealed"].as_str().unwrap()).unwrap();
        assert!(!raw.windows(7).any(|window| window == b"sk-test"));

        // Another item's name, another kind: it does not open.
        assert_eq!(open(&one, "account", "acct-2", &sealed), Err(NotOpened::Damaged));
        assert_eq!(open(&one, "tool_server", "acct-1", &sealed), Err(NotOpened::Damaged));
        // (Kind and name cannot be shifted into each other.)
        let shifted = seal(&one, "ab", "c", &json!(1)).unwrap();
        assert_eq!(open(&one, "a", "bc", &shifted), Err(NotOpened::Damaged));
        // Another key: named when it says so, and never opened.
        assert_eq!(open(&other, "account", "acct-1", &sealed), Err(NotOpened::OtherKey("k1".into())));
        let same_id = key("k1", 9);
        assert_eq!(open(&same_id, "account", "acct-1", &sealed), Err(NotOpened::Damaged));
        // One changed byte, anywhere: it does not open.
        for at in [0, NONCE - 1, NONCE, raw.len() / 2, raw.len() - 1] {
            let mut changed = raw.clone();
            changed[at] ^= 1;
            let changed = json!({ "key": "k1", "sealed": BASE64.encode(&changed) });
            assert_eq!(open(&one, "account", "acct-1", &changed), Err(NotOpened::Damaged), "byte {at}");
        }
        // What is no sealed content at all.
        for wrong in [
            json!("text"),
            json!({ "key": "k1" }),
            json!({ "sealed": "AAAA" }),
            json!({ "key": "k1", "sealed": "not base64!" }),
            json!({ "key": "k1", "sealed": "AAAA" }),
            json!({ "key": "k1", "sealed": 5 }),
        ] {
            assert_eq!(open(&one, "account", "acct-1", &wrong), Err(NotOpened::Damaged), "{wrong}");
        }
    }

    #[test]
    fn two_sealings_of_the_same_content_differ() {
        let one = key("k1", 7);
        let first = seal(&one, "account", "a", &account()).unwrap();
        let second = seal(&one, "account", "a", &account()).unwrap();
        assert_ne!(first["sealed"], second["sealed"]);
        // Not only in the nonce: the bytes after it differ too.
        let raw = |sealed: &Value| BASE64.decode(sealed["sealed"].as_str().unwrap()).unwrap();
        assert_ne!(raw(&first)[NONCE..], raw(&second)[NONCE..]);
        assert_eq!(open(&one, "account", "a", &first), open(&one, "account", "a", &second));
    }

    #[test]
    fn the_hash_follows_the_content_and_the_key_and_is_no_plain_hash() {
        let (one, other) = (key("k1", 7), key("k2", 9));
        let content = account();
        // Equal content, however its keys were ordered: one hash.
        let again: Value = serde_json::from_str(
            r#"{"key":"sk-test-0123456789","label":"Work","provider":"openai-api","base_url":null}"#,
        )
        .unwrap();
        assert_eq!(hash(&one, &content), hash(&one, &again));
        assert_eq!(hash(&one, &content).len(), 64);
        let mut changed = content.clone();
        changed["key"] = json!("sk-test-0123456780");
        assert_ne!(hash(&one, &content), hash(&one, &changed));
        // Another key: another hash for the same secret.
        assert_ne!(hash(&one, &content), hash(&other, &content));
        // And it is not the hash anyone could work out without the key.
        assert_ne!(hash(&one, &content), octet_core::shared::hash(&content));
        // Nor a hash of what was sealed (which differs each time).
        let sealed = seal(&one, "account", "a", &content).unwrap();
        assert_ne!(hash(&one, &content), octet_core::shared::hash(&sealed));
    }

    /// The authenticated encryption, against the known answer of the
    /// XChaCha20-Poly1305 draft (draft-arndt-xchacha, appendix A.3.1; the
    /// same vector the crate `chacha20poly1305` is tested with): this
    /// crate's use of the cipher gives exactly those bytes.
    #[test]
    fn the_sealing_is_xchacha20_poly1305_as_published() {
        let key = NetworkKey { id: "v".into(), bytes: core::array::from_fn(|at| 0x80 + at as u8) };
        let nonce: [u8; 24] = core::array::from_fn(|at| 0x40 + at as u8);
        let aad = [0x50, 0x51, 0x52, 0x53, 0xc0, 0xc1, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7];
        let plain = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the \
                      future, sunscreen would be it.";
        let hex = |bytes: &[u8]| bytes.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
        let sealed = encrypt(&key, XNonce::from_slice(&nonce), &aad, plain).unwrap();
        assert_eq!(
            hex(&sealed),
            "bd6d179d3e83d43b9576579493c0e939572a1700252bfaccbed2902c21396cbb731c7f1b0b4aa6440bf3a82f4eda7e39\
             ae64c6708c54c216cb96b72e1213b4522f8c9ba40db5d945b11b69b982c1bb9e3f3fac2bc369488f76b2383565d3fff9\
             21f9664c97637da9768812f615c68b13b52e\
             c0875924c1c798794 7deafd8780acf49"
                .replace(' ', "")
        );
    }

    /// The hash, against RFC 4231's test case 2 for HMAC-SHA-256.
    #[test]
    fn the_hash_is_hmac_sha_256_as_published() {
        let got = mac(b"Jefe", b"what do ya want for nothing?");
        let hex: String = got.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(hex, "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
    }

    #[test]
    fn the_network_key_comes_from_the_key_stores_own_entry() {
        // (Driven through the file store by its switch, as every test is.)
        if !std::env::var("OCTET_SECRET_STORE").is_ok_and(|store| store == "file") && cfg!(windows) {
            // Without the switch this would be the real key store: not here.
            return;
        }
        let root = std::env::temp_dir().join(format!("octet-sealed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let paths = Paths::at(&root);
        assert_eq!(network_key(&paths), None);
        let key = key("k1", 3);
        crate::secrets::set_connect_key(&paths, NETWORK, &key.to_text()).unwrap();
        assert_eq!(network_key(&paths), Some(key));
        crate::secrets::set_connect_key(&paths, NETWORK, "nonsense").unwrap();
        assert_eq!(network_key(&paths), None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
