//! Release signatures (Ed25519).
//!
//! What gets signed is not the file alone but a short statement naming the
//! version, the platform and the file's SHA-256. A validly signed file can
//! therefore not be passed off as a different version or platform.
//!
//! The statement and the check itself are `octet_connect::app`'s
//! ([`octet_connect::app::release_statement`],
//! [`octet_connect::app::verify_release`]): the phone app checks the file it
//! got from Connect with the same function, and has no `octet-update`.

use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use ed25519_dalek::{Signer, SigningKey};

/// A fresh key pair as `(secret, public)`, both base64.
pub fn generate_keypair() -> (String, String) {
    let key = SigningKey::generate(&mut rand_core::OsRng);
    (B64.encode(key.to_bytes()), B64.encode(key.verifying_key().to_bytes()))
}

pub fn public_from_secret(secret: &str) -> Result<String> {
    Ok(B64.encode(signing_key(secret)?.verifying_key().to_bytes()))
}

/// The statement that is signed for a release file.
pub fn release_statement(version: &str, target: &str, sha256_hex: &str) -> Vec<u8> {
    octet_connect::app::release_statement(version, target, sha256_hex)
}

pub fn sha256_file(path: &Path) -> Result<String> {
    octet_connect::app::sha256_file(path).with_context(|| format!("cannot open {}", path.display()))
}

pub fn sign(secret: &str, message: &[u8]) -> Result<String> {
    Ok(B64.encode(signing_key(secret)?.sign(message).to_bytes()))
}

pub fn verify(public: &str, message: &[u8], signature: &str) -> Result<()> {
    octet_connect::app::verify_signature(public, message, signature).map_err(|why| anyhow!(why))
}

/// Sign a release file. Returns the signature text for the `.sig` file.
pub fn sign_release_file(secret: &str, path: &Path, version: &str, target: &str) -> Result<String> {
    sign(secret, &release_statement(version, target, &sha256_file(path)?))
}

/// Check a downloaded release file before it is installed.
pub fn verify_release_file(
    public: &str,
    path: &Path,
    version: &str,
    target: &str,
    signature: &str,
) -> Result<()> {
    if public.trim().is_empty() {
        bail!("this build has no release key, so it cannot verify updates");
    }
    let sha256 = sha256_file(path)?;
    octet_connect::app::verify_release(public, version, target, &sha256, signature)
        .map_err(|why| anyhow!(why))
        .context("the downloaded update failed its signature check and was not installed")
}

fn signing_key(secret: &str) -> Result<SigningKey> {
    let bytes: [u8; 32] = B64
        .decode(secret.trim())
        .context("signing key is not valid base64")?
        .try_into()
        .map_err(|_| anyhow!("signing key has the wrong length"))?;
    Ok(SigningKey::from_bytes(&bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_genuine_rejects_tampered() {
        let (secret, public) = generate_keypair();
        let dir = std::env::temp_dir().join(format!("octet-sign-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("octet.bin");
        std::fs::write(&file, b"release contents").unwrap();

        let sig = sign_release_file(&secret, &file, "v1.2.3", "x86_64-pc-windows-msvc").unwrap();
        verify_release_file(&public, &file, "1.2.3", "x86_64-pc-windows-msvc", &sig).unwrap();

        // Wrong version, wrong platform, changed contents, wrong key: all refused.
        assert!(verify_release_file(&public, &file, "1.2.4", "x86_64-pc-windows-msvc", &sig).is_err());
        assert!(verify_release_file(&public, &file, "1.2.3", "x86_64-unknown-linux-gnu", &sig).is_err());
        std::fs::write(&file, b"release contents!").unwrap();
        assert!(verify_release_file(&public, &file, "1.2.3", "x86_64-pc-windows-msvc", &sig).is_err());
        std::fs::write(&file, b"release contents").unwrap();
        let (_, other_public) = generate_keypair();
        assert!(verify_release_file(&other_public, &file, "1.2.3", "x86_64-pc-windows-msvc", &sig).is_err());
        assert_eq!(public_from_secret(&secret).unwrap(), public);
    }
}
