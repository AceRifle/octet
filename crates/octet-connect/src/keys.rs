//! Keys, the texts that are signed, the pairing link, and addresses.
//!
//! Every device has one Ed25519 key pair, and so has the hub. The private
//! half never leaves the computer it was made on; this crate does not keep
//! it either: whoever uses the crate reads it from the key store and hands
//! it in.

use anyhow::{bail, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::wire::Kind;

/// A private key. It can be written as text for the key store and read
/// back; printing it for debugging shows only its public half.
#[derive(Clone)]
pub struct PrivateKey(SigningKey);

impl PrivateKey {
    /// A new key, from the system's randomness.
    pub fn new() -> Self {
        Self(SigningKey::generate(&mut OsRng))
    }

    /// The text for the key store.
    pub fn to_text(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.0.to_bytes())
    }

    pub fn from_text(text: &str) -> Result<Self> {
        let bytes: [u8; 32] = match URL_SAFE_NO_PAD.decode(text.trim()).ok().and_then(|b| b.try_into().ok()) {
            Some(bytes) => bytes,
            None => bail!("The key Octet kept for Connect cannot be read."),
        };
        Ok(Self(SigningKey::from_bytes(&bytes)))
    }

    /// The public half, as text.
    pub fn public(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.0.verifying_key().to_bytes())
    }

    /// The signature of `text`, as text.
    pub fn sign(&self, text: &str) -> String {
        URL_SAFE_NO_PAD.encode(self.0.sign(text.as_bytes()).to_bytes())
    }

    /// Open what [`seal_to`] sealed to this key's public half. `None` when
    /// it was sealed to another key, was changed, or is not a sealed box.
    pub fn unseal(&self, sealed: &str) -> Option<Vec<u8>> {
        let bytes = URL_SAFE_NO_PAD.decode(sealed.trim()).ok()?;
        self.x25519().unseal(&bytes).ok()
    }

    /// The X25519 form of this key, for opening sealed boxes:
    /// `to_scalar_bytes` is, by ed25519-dalek's documentation, the X25519
    /// secret whose public half is the verifying key's `to_montgomery`.
    fn x25519(&self) -> crypto_box::SecretKey {
        crypto_box::SecretKey::from_bytes(self.0.to_scalar_bytes())
    }
}

/// The X25519 form of a device's public half.
fn x25519_public(public: &str) -> Option<crypto_box::PublicKey> {
    Some(crypto_box::PublicKey::from_bytes(public_key(public)?.to_montgomery().to_bytes()))
}

/// Seal `plain` to the device whose public half is `public` (as text): a
/// sealed box (libsodium's `crypto_box_seal`, from the `crypto_box`
/// crate) to the X25519 form of its Ed25519 key. Only the private half of
/// that key opens it ([`PrivateKey::unseal`]); whoever seals cannot open
/// it again. `None` when `public` is not a public half.
///
/// (The device's one key pair both signs and opens these: the plan's
/// choice, so that no second key has to be made, kept and proved. The
/// crate's documentation advises a separate key for encryption where one
/// can; see the report of T5.)
pub fn seal_to(public: &str, plain: &[u8]) -> Option<String> {
    let sealed = x25519_public(public)?.seal(&mut crypto_box::aead::OsRng, plain).ok()?;
    Some(URL_SAFE_NO_PAD.encode(sealed))
}

impl Default for PrivateKey {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for PrivateKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PrivateKey(public: {})", self.public())
    }
}

/// True when `text` is a public half this crate could have written.
pub fn is_public_key(text: &str) -> bool {
    public_key(text).is_some()
}

fn public_key(text: &str) -> Option<VerifyingKey> {
    let bytes: [u8; 32] = URL_SAFE_NO_PAD.decode(text).ok()?.try_into().ok()?;
    VerifyingKey::from_bytes(&bytes).ok()
}

/// True when `signature` is the signature of `text` by the private half
/// of `public`.
pub fn verify(public: &str, text: &str, signature: &str) -> bool {
    let Some(key) = public_key(public) else { return false };
    let Some(bytes) = URL_SAFE_NO_PAD.decode(signature).ok().and_then(|b| <[u8; 64]>::try_from(b).ok())
    else {
        return false;
    };
    key.verify(text.as_bytes(), &Signature::from_bytes(&bytes)).is_ok()
}

fn random() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// A number used once: 32 random bytes, as text.
pub fn nonce() -> String {
    random()
}

/// A pairing code: 32 random bytes, as text.
pub fn pairing_code() -> String {
    random()
}

/// What the hub keeps of a pairing code.
pub fn code_hash(code: &str) -> [u8; 32] {
    Sha256::digest(code.as_bytes()).into()
}

/// A number between 0 and 1, for the random part of a wait.
pub(crate) fn chance() -> f64 {
    f64::from(OsRng.next_u32()) / f64::from(u32::MAX)
}

/// `count` random characters for an id.
pub(crate) fn random_characters(count: usize) -> String {
    const LETTERS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    // 252 is the largest multiple of 36 in a byte: above it a byte is
    // thrown away, so that every character is equally likely.
    let mut out = String::new();
    while out.len() < count {
        let mut byte = [0u8; 1];
        OsRng.fill_bytes(&mut byte);
        if byte[0] < 252 {
            out.push(LETTERS[usize::from(byte[0]) % LETTERS.len()] as char);
        }
    }
    out
}

// ───────────────────────── the greeting ─────────────────────────
//
// Both sides make a fresh X25519 key pair for each connection (`seal`),
// and each signs the other's random number and both `seal`s with its own
// Ed25519 key. From the two fresh keys come the two keys every message
// after the hub's `challenge` is sealed with (`wire.rs`). The texts below
// are the protocol: changing one is a new protocol number.

/// What the hub signs to prove itself (in its `challenge`).
pub fn hub_text(device_nonce: &str, hub_nonce: &str, device_seal: &str, hub_seal: &str) -> String {
    format!("octet-connect hub 2\n{device_nonce}\n{hub_nonce}\n{device_seal}\n{hub_seal}")
}

/// What a known device signs to prove itself (its `proof`).
pub fn device_text(
    hub_nonce: &str,
    device_nonce: &str,
    kind: Kind,
    device: &str,
    device_seal: &str,
    hub_seal: &str,
) -> String {
    format!(
        "octet-connect device 2\n{hub_nonce}\n{device_nonce}\n{}\n{device}\n{device_seal}\n{hub_seal}",
        kind.as_str()
    )
}

/// What a new device signs when it joins (its `join`).
pub fn join_text(
    hub_nonce: &str,
    device_nonce: &str,
    public_key: &str,
    device_seal: &str,
    hub_seal: &str,
) -> String {
    format!("octet-connect join 2\n{hub_nonce}\n{device_nonce}\n{public_key}\n{device_seal}\n{hub_seal}")
}

/// The text whose SHA-256 is the salt of the two keys of a connection.
/// `hub_key` is the hub's public key as text: the hub's own, or the one
/// the device holds.
pub fn seal_salt_text(
    hub_key: &str,
    device_nonce: &str,
    hub_nonce: &str,
    device_seal: &str,
    hub_seal: &str,
) -> String {
    format!("octet-connect seal 2\n{hub_key}\n{device_nonce}\n{hub_nonce}\n{device_seal}\n{hub_seal}")
}

/// What the code shown on both sides while a new device waits to be let
/// in is made from: the hub's and the device's public keys and the two
/// numbers of the `join` (`let_in_code`).
pub fn let_in_text(hub_key: &str, device_key: &str, hub_nonce: &str, device_nonce: &str) -> String {
    format!("octet-connect let-in 1\n{hub_key}\n{device_key}\n{hub_nonce}\n{device_nonce}")
}

/// The letters of a let-in code: digits and capitals without I, L, O and U,
/// so that none is taken for another.
const LET_IN_LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// The code both sides show while a new device waits to be let in
/// (`K7QM-2XFD`): the first 40 bits of the SHA-256 of [`let_in_text`],
/// five bits a letter, as two groups of four. Each side makes it itself
/// from what it holds.
pub fn let_in_code(hub_key: &str, device_key: &str, hub_nonce: &str, device_nonce: &str) -> String {
    let hash = Sha256::digest(let_in_text(hub_key, device_key, hub_nonce, device_nonce).as_bytes());
    let bits = hash[..5].iter().fold(0u64, |bits, byte| (bits << 8) | u64::from(*byte));
    let mut code = String::with_capacity(9);
    for at in 0..8 {
        if at == 4 {
            code.push('-');
        }
        let letter = (bits >> (35 - 5 * at)) & 31;
        code.push(LET_IN_LETTERS[letter as usize] as char);
    }
    code
}

/// What the key for the messages a device sends is made with (HKDF's `info`).
pub const TO_HUB: &str = "octet-connect to hub";
/// What the key for the messages the hub sends is made with.
pub const TO_DEVICE: &str = "octet-connect to device";

/// A `seal` this build can use: 32 bytes, as base64url without padding.
pub fn is_seal(text: &str) -> bool {
    seal_bytes(text).is_some()
}

fn seal_bytes(text: &str) -> Option<[u8; 32]> {
    URL_SAFE_NO_PAD.decode(text).ok()?.try_into().ok()
}

/// One side's fresh X25519 key pair, for one connection. It is used once
/// ([`Fresh::agree`] takes it) and never stored; its private half is
/// wiped when it goes, and cannot be printed.
pub(crate) struct Fresh {
    secret: x25519_dalek::EphemeralSecret,
    public: String,
}

impl Fresh {
    /// A new pair, from the system's randomness.
    pub(crate) fn new() -> Self {
        let secret = x25519_dalek::EphemeralSecret::random_from_rng(OsRng);
        let public = URL_SAFE_NO_PAD.encode(x25519_dalek::PublicKey::from(&secret).as_bytes());
        Self { secret, public }
    }

    /// The public half: what goes into `seal`.
    pub(crate) fn public(&self) -> &str {
        &self.public
    }

    /// The two keys of this connection, from this pair and the other
    /// side's `seal`. `None` when that is not a usable seal, or when the
    /// result is all zero bytes (a seal made so that no secret is shared):
    /// the connection then ends.
    pub(crate) fn agree(self, other: &str, salt_text: &str) -> Option<ConnectionKeys> {
        let other = x25519_dalek::PublicKey::from(seal_bytes(other)?);
        let shared = self.secret.diffie_hellman(&other);
        if !shared.was_contributory() {
            return None;
        }
        Some(ConnectionKeys::derive(shared.as_bytes(), salt_text))
    }
}

impl Default for Fresh {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for Fresh {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Fresh(public: {})", self.public)
    }
}

/// The two keys of one connection: for what the device sends, and for
/// what the hub sends. Wiped when they go; never printed.
pub(crate) struct ConnectionKeys {
    to_hub: zeroize::Zeroizing<[u8; 32]>,
    to_device: zeroize::Zeroizing<[u8; 32]>,
}

impl ConnectionKeys {
    /// HKDF-SHA-256: the shared secret in, the salt the SHA-256 of
    /// `salt_text` ([`seal_salt_text`]), and one key for each way.
    pub(crate) fn derive(shared: &[u8; 32], salt_text: &str) -> Self {
        let salt: [u8; 32] = Sha256::digest(salt_text.as_bytes()).into();
        let hkdf = hkdf::Hkdf::<Sha256>::new(Some(&salt), shared);
        let mut to_hub = zeroize::Zeroizing::new([0u8; 32]);
        let mut to_device = zeroize::Zeroizing::new([0u8; 32]);
        // (32 bytes are always fine for HKDF-SHA-256: it can give 8160.)
        let _ = hkdf.expand(TO_HUB.as_bytes(), to_hub.as_mut_slice());
        let _ = hkdf.expand(TO_DEVICE.as_bytes(), to_device.as_mut_slice());
        Self { to_hub, to_device }
    }

    /// For the device: sealing what it sends, opening what the hub sends.
    pub(crate) fn device_side(&self) -> (crate::wire::Sealer, crate::wire::Opener) {
        (crate::wire::Sealer::new(&self.to_hub), crate::wire::Opener::new(&self.to_device))
    }

    /// For the hub: sealing what it sends, opening what the device sends.
    pub(crate) fn hub_side(&self) -> (crate::wire::Sealer, crate::wire::Opener) {
        (crate::wire::Sealer::new(&self.to_device), crate::wire::Opener::new(&self.to_hub))
    }

    #[cfg(test)]
    pub(crate) fn bytes(&self) -> ([u8; 32], [u8; 32]) {
        (*self.to_hub, *self.to_device)
    }
}

impl std::fmt::Debug for ConnectionKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ConnectionKeys(…)")
    }
}

// ───────────────────────── the pairing link ─────────────────────────

const LINK_START: &str = "octet://join/";
const NOT_A_LINK: &str = "That is not a pairing link from `octet connect pair`.";

/// What a pairing link carries: where the hub is, its public key, and a
/// code that lets one new device in.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub struct Invite {
    #[serde(rename = "a")]
    pub address: String,
    #[serde(rename = "k")]
    pub hub_key: String,
    #[serde(rename = "c")]
    pub code: String,
}

impl std::fmt::Debug for Invite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The code is what lets a device in: never printed.
        write!(f, "Invite(address: {}, hub_key: {})", self.address, self.hub_key)
    }
}

impl Invite {
    /// `octet://join/…`
    pub fn link(&self) -> String {
        let json = serde_json::to_string(self).unwrap_or_default();
        format!("{LINK_START}{}", URL_SAFE_NO_PAD.encode(json))
    }

    /// Read a link. Its address is checked here too, so that nothing is
    /// ever sent to an address Octet would not connect to.
    pub fn parse(link: &str) -> Result<Self> {
        let Some(rest) = link.trim().strip_prefix(LINK_START) else { bail!(NOT_A_LINK) };
        let invite: Invite = match URL_SAFE_NO_PAD
            .decode(rest.trim_end_matches('='))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        {
            Some(invite) => invite,
            None => bail!(NOT_A_LINK),
        };
        if !is_public_key(&invite.hub_key)
            || invite.code.is_empty()
            || Address::parse(&invite.address).is_err()
        {
            bail!(NOT_A_LINK);
        }
        Ok(invite)
    }
}

// ───────────────────────── addresses ─────────────────────────

/// Where a hub is reached: `wss://host[:port][/path]` anywhere, `ws://`
/// only on this computer itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    pub secure: bool,
    /// Without the brackets of an IPv6 address.
    pub host: String,
    pub port: u16,
    /// Begins with `/`.
    pub path: String,
}

impl Address {
    /// Read an address, or say in a sentence why Octet will not connect
    /// to it. `https://` and `http://` mean `wss://` and `ws://`.
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        let (scheme, rest) = match text.split_once("://") {
            Some((scheme, rest)) => (scheme.to_ascii_lowercase(), rest),
            None => bail!(
                "\"{text}\" is not an address for Connect. One looks like wss://my-server.example.ts.net"
            ),
        };
        let secure = match scheme.as_str() {
            "wss" | "https" => true,
            "ws" | "http" => false,
            _ => bail!("An address for Connect begins with wss:// (or https://), not with {scheme}://"),
        };
        let (authority, path) = match rest.find(['/', '?', '#']) {
            Some(at) => (&rest[..at], &rest[at..]),
            None => (rest, "/"),
        };
        let bad = || anyhow::anyhow!("\"{text}\" is not an address Octet can connect to.");
        if authority.contains('@') || !path.starts_with('/') || path.contains(['#', ' ']) {
            return Err(bad());
        }
        let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
            let (host, after) = rest.split_once(']').ok_or_else(bad)?;
            match after.strip_prefix(':') {
                Some(port) => (host, Some(port)),
                None if after.is_empty() => (host, None),
                None => return Err(bad()),
            }
        } else {
            match authority.rsplit_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (authority, None),
            }
        };
        let port = match port {
            Some(port) => port.parse::<u16>().ok().filter(|port| *port != 0).ok_or_else(bad)?,
            None if secure => 443,
            None => 80,
        };
        let host = host.to_ascii_lowercase();
        if host.is_empty()
            || !host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '_'))
            || (host.contains(':') && host.parse::<std::net::Ipv6Addr>().is_err())
        {
            return Err(bad());
        }
        if !secure && !matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1") {
            bail!(
                "Octet only connects without encryption (ws://) to this computer itself. \
                 For {host} the address must begin with wss://"
            );
        }
        Ok(Self { secure, host, port, path: path.to_string() })
    }

    /// The host as it is written in an address.
    fn written_host(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        }
    }

    /// The address in its one spelling: `wss://` or `ws://`, the port only
    /// when it is not the usual one, no `/` at the end.
    pub fn text(&self) -> String {
        let scheme = if self.secure { "wss" } else { "ws" };
        let usual = if self.secure { 443 } else { 80 };
        let port = if self.port == usual { String::new() } else { format!(":{}", self.port) };
        let path = if self.path == "/" { "" } else { self.path.as_str() };
        format!("{scheme}://{}{port}{path}", self.written_host())
    }

    /// What the WebSocket is asked for.
    pub(crate) fn url(&self) -> String {
        let scheme = if self.secure { "wss" } else { "ws" };
        format!("{scheme}://{}:{}{}", self.written_host(), self.port, self.path)
    }
}

impl std::fmt::Display for Address {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_written_and_read_back_and_never_printed() {
        let key = PrivateKey::new();
        let text = key.to_text();
        let again = PrivateKey::from_text(&format!("  {text}\n")).unwrap();
        assert_eq!(again.public(), key.public());
        assert_ne!(key.public(), text);
        let printed = format!("{key:?}");
        assert!(!printed.contains(&text), "{printed}");
        assert!(printed.contains(&key.public()));
        assert!(PrivateKey::from_text("not a key").is_err());
        assert!(PrivateKey::from_text("").is_err());
        assert_ne!(PrivateKey::new().to_text(), text);
    }

    #[test]
    fn a_signature_holds_for_its_text_and_its_key_only() {
        let key = PrivateKey::new();
        let text = hub_text("device", "hub", "ds", "hs");
        let signature = key.sign(&text);
        assert!(verify(&key.public(), &text, &signature));
        assert!(!verify(&key.public(), &hub_text("device", "other", "ds", "hs"), &signature));
        assert!(!verify(&key.public(), &hub_text("device", "hub", "ds", "other"), &signature));
        assert!(!verify(&PrivateKey::new().public(), &text, &signature));
        assert!(!verify(&key.public(), &text, "nonsense"));
        assert!(!verify("nonsense", &text, &signature));
    }

    #[test]
    fn the_signed_texts_are_the_ones_agreed() {
        assert_eq!(hub_text("D", "H", "DS", "HS"), "octet-connect hub 2\nD\nH\nDS\nHS");
        assert_eq!(
            device_text("H", "D", Kind::Machine, "d_1", "DS", "HS"),
            "octet-connect device 2\nH\nD\nmachine\nd_1\nDS\nHS"
        );
        assert_eq!(
            device_text("H", "D", Kind::Window, "d_1", "DS", "HS"),
            "octet-connect device 2\nH\nD\nwindow\nd_1\nDS\nHS"
        );
        assert_eq!(join_text("H", "D", "K", "DS", "HS"), "octet-connect join 2\nH\nD\nK\nDS\nHS");
        assert_eq!(seal_salt_text("K", "D", "H", "DS", "HS"), "octet-connect seal 2\nK\nD\nH\nDS\nHS");
        assert_eq!(TO_HUB, "octet-connect to hub");
        assert_eq!(TO_DEVICE, "octet-connect to device");
        let nonce = nonce();
        assert_eq!(URL_SAFE_NO_PAD.decode(&nonce).unwrap().len(), 32);
        assert_ne!(nonce, super::nonce());
        assert_eq!(random_characters(12).len(), 12);
    }

    #[test]
    fn the_let_in_code_is_made_as_agreed() {
        assert_eq!(
            let_in_text("HUBKEY", "DEVKEY", "HNONCE", "DNONCE"),
            "octet-connect let-in 1\nHUBKEY\nDEVKEY\nHNONCE\nDNONCE"
        );
        // Worked out apart from this code (Python's hashlib): the SHA-256
        // begins 42 6d 80 98 ba, which is 01000 01001 10110 11000 00001 00110
        // 00101 11010 in fives: 8 9 22 24 1 6 5 26.
        assert_eq!(let_in_code("HUBKEY", "DEVKEY", "HNONCE", "DNONCE"), "89PR-165T");
        // Anything else in it, another code.
        assert_ne!(let_in_code("HUBKEY", "DEVKEY", "HNONCE", "DNONCE2"), "89PR-165T");
        assert_ne!(let_in_code("DEVKEY", "HUBKEY", "HNONCE", "DNONCE"), "89PR-165T");
        for _ in 0..200 {
            let code = let_in_code(&nonce(), &nonce(), &nonce(), &nonce());
            assert_eq!(code.len(), 9, "{code}");
            assert_eq!(&code[4..5], "-");
            assert!(
                code.chars().filter(|c| *c != '-').all(|c| LET_IN_LETTERS.contains(&(c as u8))),
                "{code}"
            );
            assert!(!code.contains(['I', 'L', 'O', 'U']), "{code}");
        }
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// The keys of a connection and the first sealed messages, from fixed
    /// inputs, against values written here: a change to the salt's text,
    /// the two `info` strings, HKDF, the nonce's layout or the cipher
    /// cannot go unnoticed.
    #[test]
    fn the_keys_of_a_connection_are_made_as_agreed() {
        let salt = seal_salt_text("HUBKEY", "DEVNONCE", "HUBNONCE", "DEVSEAL", "HUBSEAL");
        let keys = ConnectionKeys::derive(&[0x42; 32], &salt);
        let (to_hub, to_device) = keys.bytes();
        // (These two were also worked out apart from this code, with
        // Python's hashlib and hmac: HKDF-SHA-256 as RFC 5869 has it.)
        assert_eq!(hex(&to_hub), "27fbdf27e49136d8afb3e5142ad2384e0a7514fde62526fc007d30d82c0a8517");
        assert_eq!(hex(&to_device), "3e0753a96b30f25b0f1f186099811d115a4142bf9dbb8a040aa8bdff47a20cbd");
        // The first messages each way: the nonce is 0, then 1; the tag
        // (16 bytes) follows the text.
        let (mut device_sealer, mut device_opener) = keys.device_side();
        let (mut hub_sealer, mut hub_opener) = keys.hub_side();
        let up0 = device_sealer.seal(br#"{"ping":{}}"#).unwrap();
        let up1 = device_sealer.seal(br#"{"ping":{}}"#).unwrap();
        let down0 = hub_sealer.seal(br#"{"pong":{}}"#).unwrap();
        assert_eq!(hex(&up0), "ee5b3fdb8ca67e248112a0d986776d448d8c698b01fbb6b7c64db9");
        assert_eq!(hex(&up1), "2698a234432dd645f76cd251589daef72606a2e0fbb8713cc14926");
        assert_eq!(hex(&down0), "52b7d3365d12b47e917a7a812be0707ec49fd619f5b5c42b72abd9");
        assert_eq!(up0.len(), br#"{"ping":{}}"#.len() + 16);
        // Opened in order only, by the other side only.
        assert_eq!(device_opener.open(&up0), None, "a device does not open its own");
        assert_eq!(hub_opener.open(&up1), None, "out of order");
        let mut hub_opener = keys.hub_side().1;
        assert_eq!(hub_opener.open(&up0).as_deref(), Some(&br#"{"ping":{}}"#[..]));
        assert_eq!(hub_opener.open(&up0), None, "repeated");
        assert_eq!(hub_opener.open(&up1).as_deref(), Some(&br#"{"ping":{}}"#[..]));
        assert_eq!(keys.device_side().1.open(&down0).as_deref(), Some(&br#"{"pong":{}}"#[..]));
        let mut changed = up0.clone();
        changed[3] ^= 1;
        assert_eq!(keys.hub_side().1.open(&changed), None, "changed");
        // Another salt, other keys.
        let other = ConnectionKeys::derive(
            &[0x42; 32],
            &seal_salt_text("X", "DEVNONCE", "HUBNONCE", "DEVSEAL", "HUBSEAL"),
        );
        assert_ne!(other.bytes(), keys.bytes());
        assert_eq!(other.hub_side().1.open(&up0), None, "from another connection");
    }

    /// X25519 as RFC 7748 has it (§6.1), and the fresh pairs of two sides
    /// agree on the same keys; a seal that leaves nothing secret is refused.
    #[test]
    fn two_fresh_pairs_agree_and_a_seal_of_nothing_is_refused() {
        let bytes = |text: &str| -> [u8; 32] {
            (0..32)
                .map(|at| u8::from_str_radix(&text[at * 2..at * 2 + 2], 16).unwrap())
                .collect::<Vec<_>>()
                .try_into()
                .unwrap()
        };
        let alice = bytes("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a");
        let bob_public = bytes("de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f");
        assert_eq!(
            hex(&x25519_dalek::x25519(alice, bob_public)),
            "4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742"
        );
        assert_eq!(
            hex(&x25519_dalek::x25519(alice, x25519_dalek::X25519_BASEPOINT_BYTES)),
            "8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a"
        );

        let (device, hub) = (Fresh::new(), Fresh::new());
        let (device_seal, hub_seal) = (device.public().to_string(), hub.public().to_string());
        assert!(is_seal(&device_seal) && is_seal(&hub_seal));
        assert_ne!(device_seal, hub_seal);
        let salt = seal_salt_text("K", "D", "H", &device_seal, &hub_seal);
        let on_device = device.agree(&hub_seal, &salt).unwrap();
        let on_hub = hub.agree(&device_seal, &salt).unwrap();
        assert_eq!(on_device.bytes(), on_hub.bytes());
        let (to_hub, to_device) = on_device.bytes();
        assert_ne!(to_hub, to_device, "a key for each way");
        assert!(!format!("{on_device:?}").contains(&hex(&to_hub)));
        assert!(!format!("{:?}", Fresh::new()).is_empty());

        // The point of order 1 (all zeros) and of order 2 or 8 give a
        // secret of zeros whatever the private half: refused.
        for small in [[0u8; 32], {
            let mut one = [0u8; 32];
            one[0] = 1;
            one
        }] {
            let seal = URL_SAFE_NO_PAD.encode(small);
            assert!(is_seal(&seal));
            assert!(Fresh::new().agree(&seal, &salt).is_none());
        }
        for odd in ["", "abc", "!!!!", &URL_SAFE_NO_PAD.encode([1u8; 31]), &URL_SAFE_NO_PAD.encode([1u8; 33])]
        {
            assert!(!is_seal(odd), "{odd}");
            assert!(Fresh::new().agree(odd, &salt).is_none());
        }
    }

    #[test]
    fn a_sealed_box_opens_with_the_right_device_key_only() {
        let device = PrivateKey::new();
        let plain = b"k7x2.0123456789abcdef";
        let sealed = seal_to(&device.public(), plain).unwrap();
        assert_eq!(device.unseal(&sealed).as_deref(), Some(&plain[..]));
        // Not with another key, not when changed, not when it is no box.
        assert_eq!(PrivateKey::new().unseal(&sealed), None);
        let mut bytes = URL_SAFE_NO_PAD.decode(&sealed).unwrap();
        for at in [0, 33, bytes.len() - 1] {
            bytes[at] ^= 1;
            assert_eq!(device.unseal(&URL_SAFE_NO_PAD.encode(&bytes)), None, "byte {at}");
            bytes[at] ^= 1;
        }
        assert_eq!(device.unseal(&URL_SAFE_NO_PAD.encode(&bytes)).as_deref(), Some(&plain[..]));
        assert_eq!(device.unseal("nonsense!"), None);
        assert_eq!(device.unseal(""), None);
        // Each sealing is new (a new one-time key each time), and the
        // plain text is not in it.
        let again = seal_to(&device.public(), plain).unwrap();
        assert_ne!(again, sealed);
        assert_eq!(bytes.len(), 32 + 16 + plain.len(), "one-time public key, tag, text");
        assert!(!sealed.contains("k7x2"));
        assert_eq!(seal_to("not a key", plain), None);
    }

    #[test]
    fn the_x25519_form_of_a_device_key_is_the_one_its_public_half_names() {
        // ed25519-dalek: `to_scalar_bytes` is the X25519 secret of
        // `to_montgomery`. Checked here against crypto_box's own sum.
        for _ in 0..8 {
            let device = PrivateKey::new();
            assert_eq!(
                device.x25519().public_key().to_bytes(),
                x25519_public(&device.public()).unwrap().to_bytes()
            );
        }
    }

    /// The known answer from crypto_box's own tests (`tests/lib.rs`,
    /// `seal`), which the crate checks against libsodium: a box sealed by
    /// libsodium opens with this crate's way of opening, and one sealed here
    /// opens there too (checked by opening it with the same key).
    #[test]
    fn a_sealed_box_from_libsodium_opens() {
        const SECRET: [u8; 32] = [
            0x15, 0xb3, 0x6c, 0xb0, 0x02, 0x13, 0x37, 0x3f, 0xb3, 0xfb, 0x03, 0x95, 0x8f, 0xb0, 0xcc, 0x00,
            0x12, 0xec, 0xac, 0xa1, 0x12, 0xfd, 0x24, 0x9d, 0x3c, 0xf0, 0x96, 0x1e, 0x31, 0x1c, 0xaa, 0xc9,
        ];
        const PUBLIC: [u8; 32] = [
            0xfb, 0x4c, 0xb3, 0x4f, 0x74, 0xa9, 0x28, 0xb7, 0x91, 0x23, 0x33, 0x3c, 0x1e, 0x63, 0xd9, 0x91,
            0x06, 0x02, 0x44, 0xcd, 0xa9, 0x8a, 0xff, 0xee, 0x14, 0xc3, 0x39, 0x8c, 0x6d, 0x31, 0x55, 0x74,
        ];
        const PLAIN: &[u8] = b"Lorem ipsum dolor sit amet, consectetur adipiscing elit.";
        const SEALED: &[u8] = &[
            0x95, 0xeb, 0x5b, 0xf0, 0x5a, 0xda, 0x25, 0xee, 0x51, 0xf4, 0x15, 0x82, 0x01, 0xc2, 0x61, 0xa0,
            0x0b, 0xfb, 0x19, 0x55, 0xa9, 0x17, 0x6c, 0x8c, 0x7f, 0x1a, 0x62, 0xf2, 0x99, 0xa3, 0x2e, 0x54,
            0xf6, 0xeb, 0xcc, 0xc8, 0xab, 0x9d, 0x2c, 0xe1, 0xb1, 0xd3, 0x71, 0x0b, 0xa3, 0x7d, 0x8d, 0xb1,
            0x7a, 0xee, 0xec, 0x0b, 0x78, 0xfc, 0x3d, 0x32, 0xb3, 0x9b, 0x79, 0xed, 0x96, 0xf1, 0x89, 0x48,
            0xc5, 0xa5, 0x74, 0xb8, 0xe3, 0xf8, 0xec, 0xcc, 0x2f, 0x13, 0x24, 0x08, 0xc2, 0x16, 0x46, 0xf3,
            0xae, 0xda, 0xe4, 0xa6, 0x7f, 0xde, 0x4f, 0x77, 0x15, 0x3b, 0x54, 0x58, 0xb8, 0xa6, 0xbd, 0x71,
            0x2d, 0xd8, 0x36, 0x55, 0x34, 0xc5, 0x67, 0xec,
        ];
        let secret = crypto_box::SecretKey::from_bytes(SECRET);
        assert_eq!(secret.public_key().to_bytes(), PUBLIC);
        assert_eq!(secret.unseal(SEALED).unwrap(), PLAIN);
        let mut changed = SEALED.to_vec();
        changed[40] ^= 1;
        assert!(secret.unseal(&changed).is_err());
        let ours =
            crypto_box::PublicKey::from_bytes(PUBLIC).seal(&mut crypto_box::aead::OsRng, PLAIN).unwrap();
        assert_eq!(secret.unseal(&ours).unwrap(), PLAIN);
    }

    #[test]
    fn a_pairing_link_is_made_and_read() {
        let invite = Invite {
            address: "wss://server.example.ts.net".into(),
            hub_key: PrivateKey::new().public(),
            code: pairing_code(),
        };
        let link = invite.link();
        assert!(link.starts_with("octet://join/"));
        assert!(!link.contains(&invite.code));
        assert!(Invite::parse(&format!("  {link}\n")).unwrap() == invite);
        assert!(!format!("{invite:?}").contains(&invite.code));

        let not = "That is not a pairing link from `octet connect pair`.";
        for wrong in
            ["", "hello", "https://example.com", "octet://join/", "octet://join/!!!", "octet://join/e30"]
        {
            assert_eq!(Invite::parse(wrong).unwrap_err().to_string(), not, "{wrong}");
        }
        // A link to an address Octet would not connect to is not one either.
        let far = Invite { address: "ws://example.com".into(), ..invite.clone() };
        assert_eq!(Invite::parse(&far.link()).unwrap_err().to_string(), not);
        let keyless = Invite { hub_key: "abc".into(), ..invite };
        assert_eq!(Invite::parse(&keyless.link()).unwrap_err().to_string(), not);
    }

    #[test]
    fn addresses() {
        let read = |text: &str| Address::parse(text).map(|address| address.text());
        assert_eq!(read("wss://server.example.ts.net").unwrap(), "wss://server.example.ts.net");
        assert_eq!(read("https://Server.Example.ts.net/").unwrap(), "wss://server.example.ts.net");
        assert_eq!(read("wss://host:8443/octet").unwrap(), "wss://host:8443/octet");
        assert_eq!(read("wss://host:443").unwrap(), "wss://host");
        assert_eq!(read("ws://127.0.0.1:7300").unwrap(), "ws://127.0.0.1:7300");
        assert_eq!(read("http://localhost:7300").unwrap(), "ws://localhost:7300");
        assert_eq!(read("ws://[::1]:7300").unwrap(), "ws://[::1]:7300");
        assert_eq!(read("wss://[fd7a:115c:a1e0::1]:7300/x").unwrap(), "wss://[fd7a:115c:a1e0::1]:7300/x");
        let address = Address::parse("ws://[::1]:7300").unwrap();
        assert_eq!((address.host.as_str(), address.port, address.secure), ("::1", 7300, false));
        assert_eq!(address.url(), "ws://[::1]:7300/");
        assert_eq!(Address::parse("wss://host").unwrap().port, 443);

        // Without encryption only to this computer itself.
        for far in ["ws://example.com", "http://192.168.1.5:7300", "ws://127.0.0.2:1", "ws://[fd7a::1]:7300"]
        {
            let why = read(far).unwrap_err().to_string();
            assert!(why.contains("without encryption"), "{far}: {why}");
        }
        for wrong in [
            "",
            "example.com",
            "ftp://example.com",
            "wss://",
            "wss://user@host",
            "wss://host:0",
            "wss://host:99999",
            "wss://ho st",
            "wss://[::1",
            "wss://host/a b",
        ] {
            assert!(read(wrong).is_err(), "{wrong}");
        }
    }
}
