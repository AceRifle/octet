//! A project server's SSH key, where it is made, read, locked and opened.
//!
//! The key is kept in the key store ([`crate::secrets::server_key`]) as
//! OpenSSH's own text: locked with a passphrase (OpenSSH's own form,
//! `aes256-ctr` with `bcrypt-pbkdf`) or not. A locked key is made or read
//! where its passphrase is typed (the terminal command, the window's own
//! program); the engine opens it with the passphrase the person types at
//! this computer, holds the opened key in memory and uses it only itself.
//! Nothing here ever writes a key anywhere but where its caller says (the
//! key store), and nothing here logs.

use anyhow::{anyhow, bail, Result};
use octet_core::proto::ServerKeyInfo;
use ssh_key::{Algorithm, HashAlg, LineEnding, PrivateKey, PublicKey};
/// For a passphrase or a key's text held by a caller: wiped when dropped.
pub use zeroize::Zeroizing;

/// What a files store (Linux, or `OCTET_SECRET_STORE=file`) says to a key
/// that would be kept without a passphrase.
pub const NEEDS_PASSPHRASE: &str =
    "On this computer a server's key must have a passphrase: an AI program could otherwise read it from Octet's own folder.";
/// A passphrase that does not open the key.
pub const WRONG_PASSPHRASE: &str = "That passphrase does not open this key.";
/// An RSA key given to be taken: Octet's SSH client signs with Ed25519 and
/// ECDSA only (no `rsa` crate, which has an open timing advisory).
pub const NO_RSA: &str = "Octet does not use RSA keys. Let Octet make a new key, or use an Ed25519 key.";
/// The shortest passphrase a key is locked with.
pub const PASSPHRASE_MIN: usize = 8;

/// A key as it is to be kept: OpenSSH's text (wiped from memory when
/// dropped), whether it is locked, and its public half.
pub struct Kept {
    pub text: Zeroizing<String>,
    pub locked: bool,
    pub info: ServerKeyInfo,
}

/// The public half of a key, as a server and the person see it.
pub fn info(key: &PrivateKey) -> ServerKeyInfo {
    ServerKeyInfo {
        algorithm: key.algorithm().as_str().to_string(),
        public: key.public_key().to_openssh().unwrap_or_default(),
        fingerprint: key.fingerprint(HashAlg::Sha256).to_string(),
    }
}

/// A passphrase a key may be locked with.
pub fn check_passphrase(passphrase: &str) -> Result<()> {
    if passphrase.chars().count() < PASSPHRASE_MIN {
        bail!("A passphrase needs at least {PASSPHRASE_MIN} characters.");
    }
    Ok(())
}

/// The comment a key Octet makes or takes carries: which server it is for.
fn comment(name: &str) -> String {
    format!("octet-{name}")
}

/// Make a new Ed25519 key for the server `name`, locked with `passphrase`
/// when one is given.
pub fn make(name: &str, passphrase: Option<&str>) -> Result<Kept> {
    let mut key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)
        .map_err(|err| anyhow!("Octet could not make a key: {err}"))?;
    key.set_comment(comment(name));
    keep(key, passphrase)
}

fn keep(key: PrivateKey, passphrase: Option<&str>) -> Result<Kept> {
    let info = info(&key);
    let kept = match passphrase {
        Some(passphrase) => {
            check_passphrase(passphrase)?;
            key.encrypt(&mut rand::rng(), passphrase)
                .map_err(|err| anyhow!("Octet could not lock the key: {err}"))?
        }
        None => key,
    };
    let text =
        kept.to_openssh(LineEnding::LF).map_err(|err| anyhow!("Octet could not write the key: {err}"))?;
    Ok(Kept { text, locked: kept.is_encrypted(), info })
}

/// Read a key file's text (or a kept key), locked or not. Only OpenSSH's
/// own format, and only the kinds a server takes from Octet.
pub fn read(text: &str) -> Result<PrivateKey> {
    let key = PrivateKey::from_openssh(text.trim()).map_err(|_| {
        anyhow!(
            "This is not a private key in OpenSSH's format (a file that begins with \
             -----BEGIN OPENSSH PRIVATE KEY-----)."
        )
    })?;
    match key.algorithm() {
        Algorithm::Ed25519 | Algorithm::Ecdsa { .. } => Ok(key),
        Algorithm::Rsa { .. } => bail!(NO_RSA),
        other => bail!("Octet takes Ed25519 and ECDSA keys; this one is {}.", other.as_str()),
    }
}

/// Whether a key file's text is locked with a passphrase.
pub fn is_locked(text: &str) -> Result<bool> {
    Ok(read(text)?.is_encrypted())
}

/// Open a key: as it is when it is not locked, else with its passphrase. A
/// wrong passphrase is [`WRONG_PASSPHRASE`].
pub fn open(text: &str, passphrase: Option<&str>) -> Result<PrivateKey> {
    let key = read(text)?;
    if !key.is_encrypted() {
        return Ok(key);
    }
    let Some(passphrase) = passphrase else { bail!("This key is locked with a passphrase.") };
    key.decrypt(passphrase).map_err(|_| anyhow!(WRONG_PASSPHRASE))
}

/// Take a key the person has (a file's text): opened with `opened_with`
/// when the file is locked, then kept locked with `lock_with` (a new lock,
/// in OpenSSH's own form) or, without one, kept as it is opened.
pub fn import(name: &str, text: &str, opened_with: Option<&str>, lock_with: Option<&str>) -> Result<Kept> {
    let mut key = open(text, opened_with)?;
    key.set_comment(comment(name));
    keep(key, lock_with)
}

/// Check a kept key against what the window or the terminal command said
/// of it: the same public half, and locked as said. What was said is kept
/// (a locked key's comment, `octet-<name>`, is inside its locked part).
pub fn check_kept(text: &str, said: &ServerKeyInfo, locked: bool) -> Result<ServerKeyInfo> {
    let key = read(text)?;
    let kept = info(&key);
    let public = said.public.trim();
    let said_key = PublicKey::from_openssh(public)
        .ok()
        .filter(|_| !public.contains(['\n', '\r']) && public.len() <= 16 * 1024);
    if kept.fingerprint != said.fingerprint
        || kept.algorithm != said.algorithm
        || said_key.is_none_or(|said_key| said_key.key_data() != key.public_key().key_data())
    {
        bail!("The key in this computer's key store is not the one that was named.");
    }
    if key.is_encrypted() != locked {
        bail!(if locked {
            "The key in this computer's key store is not locked."
        } else {
            "The key in this computer's key store is locked."
        });
    }
    Ok(ServerKeyInfo { public: public.to_string(), ..kept })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_made_key_is_ed25519_and_opens_only_with_its_passphrase() {
        let open_key = make("staging", None).unwrap();
        assert!(!open_key.locked);
        assert_eq!(open_key.info.algorithm, "ssh-ed25519");
        assert!(open_key.info.public.starts_with("ssh-ed25519 AAAA"), "{}", open_key.info.public);
        assert!(open_key.info.public.ends_with(" octet-staging"), "{}", open_key.info.public);
        assert!(open_key.info.fingerprint.starts_with("SHA256:"));
        assert!(!is_locked(&open_key.text).unwrap());
        assert_eq!(info(&open(&open_key.text, None).unwrap()), open_key.info);

        let locked = make("prod", Some("a long passphrase")).unwrap();
        assert!(locked.locked && is_locked(&locked.text).unwrap());
        assert!(!locked.text.contains("a long passphrase"));
        assert_eq!(open(&locked.text, Some("wrong passphrase")).unwrap_err().to_string(), WRONG_PASSPHRASE);
        assert!(open(&locked.text, None).is_err());
        let opened = open(&locked.text, Some("a long passphrase")).unwrap();
        assert_eq!(info(&opened), locked.info);
        // The public half can be read without the passphrase.
        assert_eq!(info(&read(&locked.text).unwrap()).fingerprint, locked.info.fingerprint);
        assert!(make("x", Some("short")).is_err());
        // Kept as said: the public line keeps its comment, which a locked
        // key holds in its locked part.
        assert_eq!(check_kept(&locked.text, &locked.info, true).unwrap(), locked.info);
        assert!(locked.info.public.ends_with(" octet-prod"), "{}", locked.info.public);
        assert!(check_kept(&locked.text, &locked.info, false).is_err());
        assert!(check_kept(&locked.text, &open_key.info, true).is_err());
        // A public line that is not this key's is refused, even with its
        // fingerprint.
        let other = ServerKeyInfo { public: open_key.info.public.clone(), ..locked.info.clone() };
        assert!(check_kept(&locked.text, &other, true).is_err());
        let two_lines = ServerKeyInfo {
            public: format!("{}\nssh-ed25519 AAAA x", locked.info.public),
            ..locked.info.clone()
        };
        assert!(check_kept(&locked.text, &two_lines, true).is_err());
    }

    /// TEST KEY ONLY, never used anywhere: a 2048-bit RSA key made once for
    /// this test with `ssh-key` itself (comment `octet-test-only`), kept as
    /// text because `ssh-key` makes RSA keys only with its `rsa` feature,
    /// which Octet leaves out.
    const RSA_TEST_KEY_ONLY: &str = "-----BEGIN OPENSSH PRIVATE KEY-----
b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAABFwAAAAdzc2gtcn
NhAAAAAwEAAQAAAQEA6GF85cZiBhD0rclXlCvufZeMohh4UiEU3LBoGm1f7cpkeA0eWJZH
I4DMrXlQh46stLdYLKDa5Uo3AQFK/Ux+3fr76E228gGfTr89tTzV81w5aJwY0UXwHelQm8
sgj6z+B2foI0TLafI/5b/qjCL7OXom+lxTXveaFx6U+5m7W/btujic4hrIBKY6P3lahOth
oRO/EN24NvwbtJ7Lv/6jsBg4RvatFiyblaI//NTQRbPoMiV6itb4AThLkTVuS10XnXMWfs
p60lvGJJ/60tPBfyvLAX3KFDvb3Iy4wWW98Z+LFDThcq/iM+pt48DgvCwQMj2QqYb5Bcsh
klXjLoi50wAAA8hHnHJAR5xyQAAAAAdzc2gtcnNhAAABAQDoYXzlxmIGEPStyVeUK+59l4
yiGHhSIRTcsGgabV/tymR4DR5YlkcjgMyteVCHjqy0t1gsoNrlSjcBAUr9TH7d+vvoTbby
AZ9Ovz21PNXzXDlonBjRRfAd6VCbyyCPrP4HZ+gjRMtp8j/lv+qMIvs5eib6XFNe95oXHp
T7mbtb9u26OJziGsgEpjo/eVqE62GhE78Q3bg2/Bu0nsu//qOwGDhG9q0WLJuVoj/81NBF
s+gyJXqK1vgBOEuRNW5LXRedcxZ+ynrSW8Ykn/rS08F/K8sBfcoUO9vcjLjBZb3xn4sUNO
Fyr+Iz6m3jwOC8LBAyPZCphvkFyyGSVeMuiLnTAAAAAwEAAQAAAQAENXfQpZYy6+2ylBn8
+gq4xZzrdqv/ONAq6xsHl4GMSgUl038ANcCWGQgcAD2AJwpjv4peTI+KZZy3bPGRwuftV1
VmsLmminb7MyWH+dEaNkpn5aPhbnXZ5Nbr63Lsh0KWmcAvm1hf095qZ950qVGJiffYwwFT
kAJ/drNWF0O4d6iimbdU4mfvl68Wx9poMO7Gnc90VPrpGi70YLdXcr/PqlMpt2sNu2Txmc
xDcYywWaqs7CfWrB+oyXzhfwTuPWQyIG8/7UrPWvfTuNhIOLYmnrKLDnswCavrYEFMgUEB
bJOUMS88K9wLpzl3yz0/2OCZgCJHpgM688mCNBQ3N2mRAAAAgFNzbx33YQWlnhO94P1dyP
mkz4i80BiwWrcrFrabd2Gp0EDAg9wzfyH7auPr9/KznMQLASKAVJumZTY9pCZvR5tpvzes
mGQoKb+kskrdnJvNo9EqwxFwtscmi+f0AGXOctD10nK4NjuqX2WKAa+YKR/s8FhNAflmUp
0IfcvT9BxoAAAAgQDw1fcDJQWm0dGuxaHcbbTv/LYhVZS4iYYlBiiYBKUxiHvaqFfGMLPZ
8EqAMuDYt4x12s+gDbie+r/lFeOduXA1ObdmCRMASXLBIpVlNRW1LdNpYgutuLW8OpY8BS
Rd0nOCYHkQc7Q6RRmJN+wYEMlqGr1mj5XErxTX0QtliYUZOQAAAIEA9wM8p6CrtLeMlG8S
HT7SmI9RvTBM1BgyclraVVdCUDSFiq+IhZjP9Pnw52uHrBesuZnMTsWXe407b/mCCF9jn9
n/+bWnXDONiUfGACSJj1+ctqZXh91jMb0ZfvGfTCJIEgaaFGyF2oEykMWPHPpLC2AF7VRT
XD7E2q/pIiMLp2sAAAAPb2N0ZXQtdGVzdC1vbmx5AQIDBA==
-----END OPENSSH PRIVATE KEY-----
";

    #[test]
    fn an_rsa_key_is_refused_where_it_is_read() {
        // It is a well-formed OpenSSH key: refused for being RSA, not for
        // its form, wherever a key file's text is read (the terminal command
        // and the window's own program go through `is_locked` and `import`).
        assert_eq!(read(RSA_TEST_KEY_ONLY).unwrap_err().to_string(), NO_RSA);
        assert_eq!(is_locked(RSA_TEST_KEY_ONLY).unwrap_err().to_string(), NO_RSA);
        assert_eq!(
            import("old", RSA_TEST_KEY_ONLY, None, Some("a long passphrase")).err().unwrap().to_string(),
            NO_RSA
        );
        assert_eq!(import("old", RSA_TEST_KEY_ONLY, None, None).err().unwrap().to_string(), NO_RSA);
    }

    #[test]
    fn a_key_the_person_has_is_taken_and_locked_again() {
        let theirs = make("theirs", Some("their own phrase")).unwrap();
        // Locked with their phrase: opened with it, locked with a new one.
        let taken =
            import("staging", &theirs.text, Some("their own phrase"), Some("octet's own phrase")).unwrap();
        assert!(taken.locked);
        assert_eq!(taken.info.fingerprint, theirs.info.fingerprint);
        assert!(open(&taken.text, Some("their own phrase")).is_err());
        assert!(open(&taken.text, Some("octet's own phrase")).is_ok());
        assert!(import("staging", &theirs.text, Some("not theirs!"), None).is_err());
        // Other formats and kinds are refused with a sentence.
        let refused =
            read("-----BEGIN RSA PRIVATE KEY-----\nabc\n-----END RSA PRIVATE KEY-----").unwrap_err();
        assert!(
            refused.to_string().starts_with("This is not a private key in OpenSSH's format"),
            "{refused}"
        );
        let ecdsa =
            PrivateKey::random(&mut rand::rng(), Algorithm::new("ecdsa-sha2-nistp256").unwrap()).unwrap();
        let text = ecdsa.to_openssh(LineEnding::LF).unwrap();
        let taken = import("db", &text, None, None).unwrap();
        assert_eq!(taken.info.algorithm, "ecdsa-sha2-nistp256");
        assert!(!taken.locked);
    }
}
