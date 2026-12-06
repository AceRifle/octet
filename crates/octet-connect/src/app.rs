//! The phone app that Connect keeps for the user's phones.
//!
//! An Android phone app cannot replace itself quietly. So the computer
//! Connect runs on fetches the newest `Octet.apk` of a release (in
//! `octet-cli`), checks Octet's release signature on it, and keeps
//! it here: `connect/app/Octet-<version>.apk` with a small record beside it
//! (`Octet-<version>.json`: [`AppRecord`]). The hub says so in its `welcome`
//! (capability [`crate::wire::APP`]) and hands the file out in pieces
//! ([`crate::wire::Ask::App`], [`crate::wire::Ask::AppPiece`]); the phone
//! checks the signature again itself before Android's installer sees it.
//!
//! The release signature is checked by one function, [`verify_release`],
//! here so that the phone (which has `octet-connect` but not `octet-update`)
//! and `octet-update` use the same one. What is signed is a short statement
//! naming the version, the platform and the file's SHA-256
//! ([`release_statement`]): a genuine file cannot be passed off as another
//! version or another platform.
//!
//! Everything here that reads files is blocking: the hub calls it off its
//! loop (`spawn_blocking`).

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use ed25519_dalek::{Signature, VerifyingKey};
use octet_core::paths::Paths;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The release file that holds the phone app.
pub const ASSET: &str = "Octet.apk";
/// The file beside it with Octet's release signature.
pub const SIGNATURE_ASSET: &str = "Octet.apk.sig";
/// The platform name the phone app's file is signed for.
pub const TARGET: &str = "android-aarch64";
/// The bytes one piece of the file carries (`app_piece`).
pub const PIECE: usize = 256 * 1024;

/// Said for a version that is not (or no longer) the one Connect keeps.
pub const NOT_KEPT: &str =
    "Connect does not keep that version of the phone app (any more). Ask again what it has.";
/// Said for an offset that is not inside the file.
pub const NO_SUCH_PIECE: &str = "That part of the phone app does not exist.";
/// Said when the file cannot be read just now.
pub const UNREADABLE: &str = "Connect could not read the phone app it keeps. Try again in a moment.";

/// What Connect keeps of one version of the phone app, as it hands it out.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct AppRecord {
    /// Plain `major.minor.patch`.
    pub version: String,
    /// Bytes.
    pub size: u64,
    /// The file's SHA-256, lowercase hex.
    pub sha256: String,
    /// Octet's release signature for it (the text of `Octet.apk.sig`), for
    /// the target [`TARGET`].
    pub signature: String,
}

/// `connect/app/` in Octet's home.
pub fn dir(paths: &Paths) -> PathBuf {
    paths.connect_dir().join("app")
}

/// Where a version's file is kept.
pub fn file(paths: &Paths, version: &str) -> PathBuf {
    dir(paths).join(format!("Octet-{version}.apk"))
}

/// Where a version's record is kept.
pub fn record_file(paths: &Paths, version: &str) -> PathBuf {
    dir(paths).join(format!("Octet-{version}.json"))
}

/// A version as it may be part of a file name: digits and dots only.
pub fn plain_version(version: &str) -> bool {
    (1..=32).contains(&version.len())
        && version.chars().all(|c| c.is_ascii_digit() || c == '.')
        && version.split('.').count() == 3
        && version.split('.').all(|part| !part.is_empty())
}

/// `(major, minor, patch)` of a plain version; anything else is 0.
pub fn version_key(version: &str) -> (u64, u64, u64) {
    let core = version.trim().trim_start_matches('v');
    let core = core.split(['-', '+']).next().unwrap_or(core);
    let mut parts = core.split('.').map(|part| part.parse::<u64>().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0), parts.next().unwrap_or(0))
}

/// Whether `candidate` is newer than `current`.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    version_key(candidate) > version_key(current)
}

/// The version Connect keeps now, when it keeps one: the newest record whose
/// file is there with the size the record says. Anything else in the folder
/// (part files, a record without its file) does not count.
pub fn held(paths: &Paths) -> Option<AppRecord> {
    let entries = std::fs::read_dir(dir(paths)).ok()?;
    let mut best: Option<AppRecord> = None;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(version) = name.strip_prefix("Octet-").and_then(|rest| rest.strip_suffix(".json")) else {
            continue;
        };
        if !plain_version(version) {
            continue;
        }
        let Some(record) = std::fs::read(entry.path())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<AppRecord>(&bytes).ok())
        else {
            continue;
        };
        if record.version != version {
            continue;
        }
        let there = std::fs::metadata(file(paths, version)).map(|meta| meta.len()).ok();
        if there != Some(record.size) {
            continue;
        }
        if best.as_ref().is_none_or(|best| is_newer(&record.version, &best.version)) {
            best = Some(record);
        }
    }
    best
}

/// One piece of the kept file: from `offset`, at most [`PIECE`] bytes, as
/// base64, and whether it is the last. `Err` is a sentence: a version that
/// is not the one kept now, an offset outside the file.
pub fn piece(paths: &Paths, version: &str, offset: u64) -> Result<(String, bool), String> {
    let Some(record) = held(paths).filter(|record| record.version == version) else {
        return Err(NOT_KEPT.to_string());
    };
    if offset >= record.size {
        return Err(NO_SUCH_PIECE.to_string());
    }
    let read = || -> std::io::Result<Vec<u8>> {
        let mut file = std::fs::File::open(file(paths, version))?;
        file.seek(SeekFrom::Start(offset))?;
        let wanted = (record.size - offset).min(PIECE as u64) as usize;
        let mut bytes = vec![0u8; wanted];
        file.read_exact(&mut bytes)?;
        Ok(bytes)
    };
    let bytes = read().map_err(|_| UNREADABLE.to_string())?;
    let last = offset + bytes.len() as u64 >= record.size;
    Ok((B64.encode(&bytes), last))
}

// ───────────────────────── Octet's release signature ─────────────────────────

/// The statement that is signed for a release file.
pub fn release_statement(version: &str, target: &str, sha256_hex: &str) -> Vec<u8> {
    format!("octet-release-v1\n{}\n{target}\n{sha256_hex}\n", version.trim_start_matches('v')).into_bytes()
}

/// Check an Ed25519 signature (base64) of `message` against a public key
/// (base64). `Err` says what is wrong, in a few words.
pub fn verify_signature(public: &str, message: &[u8], signature: &str) -> Result<(), String> {
    let key_bytes: [u8; 32] = B64
        .decode(public.trim())
        .map_err(|_| "public key is not valid base64".to_string())?
        .try_into()
        .map_err(|_| "public key has the wrong length".to_string())?;
    let key = VerifyingKey::from_bytes(&key_bytes).map_err(|_| "public key is not valid".to_string())?;
    let sig_bytes: [u8; 64] = B64
        .decode(signature.trim())
        .map_err(|_| "signature is not valid base64".to_string())?
        .try_into()
        .map_err(|_| "signature has the wrong length".to_string())?;
    key.verify_strict(message, &Signature::from_bytes(&sig_bytes))
        .map_err(|_| "signature does not match".to_string())
}

/// Check Octet's release signature for a file of `version` and `target`
/// whose SHA-256 is `sha256_hex`. The one check of a release file: the
/// updater (`octet-update`), the keeper of the phone app and the phone all
/// use it.
pub fn verify_release(
    public: &str,
    version: &str,
    target: &str,
    sha256_hex: &str,
    signature: &str,
) -> Result<(), String> {
    if public.trim().is_empty() {
        return Err("this build has no release key, so it cannot verify updates".to_string());
    }
    verify_signature(public, &release_statement(version, target, sha256_hex), signature)
}

/// The SHA-256 of a file, lowercase hex.
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 16];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex(&hasher.finalize()))
}

/// Bytes as lowercase hex.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use ed25519_dalek::{Signer, SigningKey};

    use super::*;

    fn key_pair() -> (SigningKey, String) {
        let key = SigningKey::generate(&mut rand_core::OsRng);
        let public = B64.encode(key.verifying_key().to_bytes());
        (key, public)
    }

    fn sign(key: &SigningKey, version: &str, target: &str, sha: &str) -> String {
        B64.encode(key.sign(&release_statement(version, target, sha)).to_bytes())
    }

    #[test]
    fn a_genuine_signature_is_taken_and_anything_else_refused() {
        let (key, public) = key_pair();
        let sha = hex(&Sha256::digest(b"the phone app"));
        let signature = sign(&key, "1.5.0", TARGET, &sha);
        verify_release(&public, "1.5.0", TARGET, &sha, &signature).unwrap();
        // A leading `v` is the same version.
        verify_release(&public, "v1.5.0", TARGET, &sha, &signature).unwrap();

        // Another version, another platform, other bytes, another key: refused.
        assert!(verify_release(&public, "1.5.1", TARGET, &sha, &signature).is_err());
        assert!(verify_release(&public, "1.5.0", "x86_64-pc-windows-msvc", &sha, &signature).is_err());
        let changed = hex(&Sha256::digest(b"the phone app!"));
        assert!(verify_release(&public, "1.5.0", TARGET, &changed, &signature).is_err());
        let (_, other) = key_pair();
        assert!(verify_release(&other, "1.5.0", TARGET, &sha, &signature).is_err());
        // Nonsense, and a build without a key.
        assert!(verify_release(&public, "1.5.0", TARGET, &sha, "not base64!").is_err());
        assert!(verify_release(&public, "1.5.0", TARGET, &sha, &B64.encode([0u8; 64])).is_err());
        assert_eq!(
            verify_release(" ", "1.5.0", TARGET, &sha, &signature).unwrap_err(),
            "this build has no release key, so it cannot verify updates"
        );
    }

    #[test]
    fn versions_are_compared_by_number() {
        assert!(is_newer("1.10.0", "1.9.9"));
        assert!(is_newer("v2.0.0", "1.99.99"));
        assert!(!is_newer("1.5.0", "1.5.0"));
        assert!(!is_newer("1.4.9", "1.5.0"));
        assert!(plain_version("1.5.0") && plain_version("10.20.30"));
        for odd in ["", "1.5", "1.5.0.1", "v1.5.0", "1..0", "1.5.0-rc", "../1.5.0", &"1".repeat(40)] {
            assert!(!plain_version(odd), "{odd}");
        }
    }

    #[test]
    fn the_kept_file_is_found_and_read_in_pieces() {
        let paths = Paths::at(std::env::temp_dir().join(format!("octet-app-{}", octet_core::new_id())));
        assert_eq!(held(&paths), None, "no folder: nothing kept");
        std::fs::create_dir_all(dir(&paths)).unwrap();
        let bytes: Vec<u8> = (0..(PIECE * 2 + 100)).map(|n| (n % 253) as u8).collect();
        let keep = |version: &str, bytes: &[u8]| {
            std::fs::write(file(&paths, version), bytes).unwrap();
            let record = AppRecord {
                version: version.into(),
                size: bytes.len() as u64,
                sha256: hex(&Sha256::digest(bytes)),
                signature: "s".into(),
            };
            std::fs::write(record_file(&paths, version), serde_json::to_vec(&record).unwrap()).unwrap();
            record
        };
        keep("1.4.0", b"older");
        let newest = keep("1.5.0", &bytes);
        // A record whose file is cut short, and a part file, do not count.
        keep("1.6.0", b"whole");
        std::fs::write(file(&paths, "1.6.0"), b"cut").unwrap();
        std::fs::write(dir(&paths).join("Octet-1.7.0.apk.part"), b"x").unwrap();
        assert_eq!(held(&paths), Some(newest.clone()));

        let mut whole = Vec::new();
        let mut offset = 0u64;
        loop {
            let (data, last) = piece(&paths, "1.5.0", offset).unwrap();
            let data = B64.decode(data).unwrap();
            assert!(data.len() <= PIECE);
            offset += data.len() as u64;
            whole.extend(data);
            if last {
                break;
            }
        }
        assert_eq!(whole, bytes, "the pieces add up to the file");
        assert_eq!(hex(&Sha256::digest(&whole)), newest.sha256);
        assert_eq!(sha256_file(&file(&paths, "1.5.0")).unwrap(), newest.sha256);

        // From the middle of a piece, too (a part file cut anywhere).
        let (data, last) = piece(&paths, "1.5.0", 7).unwrap();
        assert_eq!(B64.decode(data).unwrap(), bytes[7..7 + PIECE]);
        assert!(!last);
        // Another version, or an offset outside the file: a sentence.
        assert_eq!(piece(&paths, "1.4.0", 0).unwrap_err(), NOT_KEPT);
        assert_eq!(piece(&paths, "9.9.9", 0).unwrap_err(), NOT_KEPT);
        assert_eq!(piece(&paths, "1.5.0", newest.size).unwrap_err(), NO_SUCH_PIECE);
        assert_eq!(piece(&paths, "1.5.0", u64::MAX).unwrap_err(), NO_SUCH_PIECE);
        let _ = std::fs::remove_dir_all(paths.root());
    }
}
