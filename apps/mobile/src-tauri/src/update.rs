//! A newer Octet for the phone: the phone app the Connect keeps
//! (`octet_connect::app`), fetched through the window's side of Connect
//! (`octet_window::app`) into the app's cache, checked here, and handed to
//! Android's installer by the Kotlin plugin, which asks the person.
//!
//! - Always one file: `cache/update/Octet.apk` (the one folder
//!   `res/xml/file_paths.xml` offers, the one file `installApk` hands over),
//!   with its part file beside it while it comes and a note
//!   (`Octet.apk.json`: what Connect said of it) once it is checked.
//! - **The phone checks Octet's release signature itself**
//!   ([`octet_connect::app::verify_release`], the same function the updater
//!   of the computers uses), with the key the computers' Octet carries
//!   (`crates/octet-update/src/release_key.pub`). A file that fails is
//!   removed at once and never handed over.
//! - The file goes once the app runs as that version or a newer one.
//!
//! A debug build may be built to trust another key, for trials with a
//! scratch release: `OCTET_UPDATE_PUBLIC_KEY` in the environment *of the
//! build* ([`release_key`]). A release build has no such switch: the code
//! that reads it is not in it.

use std::path::{Path, PathBuf};

use octet_connect::app::{self as kept, AppRecord};
use octet_window::Connect;

/// Octet's release key: the same file the computers' Octet checks updates with.
const RELEASE_KEY: &str = include_str!("../../../../crates/octet-update/src/release_key.pub");

/// Said when the Connect has nothing newer than this app (any more).
pub const NONE_NEWER: &str = "Your Connect has no newer Octet for this phone right now.";
/// Said when Install is asked for before the update was fetched and checked.
pub const NOT_FETCHED: &str = "The update is not on this phone yet. Tap Install again.";

/// Said when the file is not signed by Octet.
pub fn not_genuine(version: &str) -> String {
    format!(
        "The Octet {version} that came from your Connect is not signed by Octet, so it was not installed."
    )
}

/// The key release files are checked with. A debug build built with
/// `OCTET_UPDATE_PUBLIC_KEY` set trusts that key instead (a scratch key, for
/// trials); a release build only ever trusts Octet's own.
pub fn release_key() -> &'static str {
    #[cfg(debug_assertions)]
    if let Some(key) = option_env!("OCTET_UPDATE_PUBLIC_KEY").filter(|key| !key.trim().is_empty()) {
        return key;
    }
    RELEASE_KEY
}

/// `cache/update/` of the app.
pub fn folder(cache: &Path) -> PathBuf {
    cache.join("update")
}

/// The one file handed to Android's installer.
pub fn file(cache: &Path) -> PathBuf {
    folder(cache).join("Octet.apk")
}

/// What Connect said of the file, written once it was checked.
fn note(cache: &Path) -> PathBuf {
    folder(cache).join("Octet.apk.json")
}

fn noted(cache: &Path) -> Option<AppRecord> {
    serde_json::from_slice(&std::fs::read(note(cache)).ok()?).ok()
}

/// Remove the update and everything beside it.
pub fn clear(cache: &Path) {
    let file = file(cache);
    for path in [octet_window::app::part_file(&file), octet_window::app::part_note(&file), note(cache), file]
    {
        let _ = std::fs::remove_file(path);
    }
}

/// Once the app runs as the version in the cache or a newer one, the file
/// is not needed any more (and a note-less file is not one this app made).
pub fn tidy(cache: &Path, own: &str) {
    let stale = match noted(cache) {
        Some(record) => !kept::is_newer(&record.version, own),
        None => file(cache).exists(),
    };
    if stale {
        clear(cache);
    }
}

/// The version of the phone app the Connect keeps, when it is newer than
/// `own`. A Connect from before it kept one says nothing (`None`).
pub async fn newer_held(connect: &Connect, cache: &Path, own: &str) -> Result<Option<String>, String> {
    tidy(cache, own);
    let held = connect.app_held().await?;
    Ok(held.filter(|record| kept::is_newer(&record.version, own)).map(|record| record.version))
}

/// Fetch the newer version from Connect into the cache (going on with a
/// part that is there) and check it: size, SHA-256, and Octet's release
/// signature. `progress(how far, of how much)`. Gives its version.
pub async fn fetch(
    connect: &Connect,
    cache: &Path,
    own: &str,
    key: &str,
    progress: impl Fn(u64, u64),
) -> Result<String, String> {
    tidy(cache, own);
    let Some(record) = connect.app_held().await?.filter(|record| kept::is_newer(&record.version, own)) else {
        return Err(NONE_NEWER.to_string());
    };
    // Fetched and checked before: not again.
    if noted(cache).as_ref() == Some(&record) && check(cache, key).await.is_ok() {
        progress(record.size, record.size);
        return Ok(record.version);
    }
    // A file from before is not the one asked for now: it goes with its note
    // (a part being fetched stays, to go on from).
    let target = file(cache);
    let _ = std::fs::remove_file(note(cache));
    let _ = std::fs::remove_file(&target);
    connect.app_fetch(&record, &target, progress).await?;
    let (checking, wanted, public) = (target.clone(), record.clone(), key.to_string());
    let genuine = tokio::task::spawn_blocking(move || {
        let sha256 = kept::sha256_file(&checking).map_err(|err| err.to_string())?;
        kept::verify_release(&public, &wanted.version, kept::TARGET, &sha256, &wanted.signature)
    })
    .await
    .map_err(|err| err.to_string())?;
    if genuine.is_err() {
        clear(cache);
        return Err(not_genuine(&record.version));
    }
    let written = serde_json::to_vec(&record).map_err(|err| err.to_string())?;
    std::fs::write(note(cache), written)
        .map_err(|err| format!("The update could not be kept on this phone: {err}"))?;
    Ok(record.version)
}

/// Before the file is handed over: it is there, and still the one that was
/// checked (its signature again). Gives its version. A file that fails is
/// removed.
pub async fn check(cache: &Path, key: &str) -> Result<String, String> {
    let Some(record) = noted(cache) else { return Err(NOT_FETCHED.to_string()) };
    let (checking, public) = (file(cache), key.to_string());
    let wanted = record.clone();
    let genuine = tokio::task::spawn_blocking(move || {
        let sha256 = kept::sha256_file(&checking).map_err(|_| NOT_FETCHED.to_string())?;
        if !sha256.eq_ignore_ascii_case(&wanted.sha256) {
            return Err(not_genuine(&wanted.version));
        }
        kept::verify_release(&public, &wanted.version, kept::TARGET, &sha256, &wanted.signature)
            .map_err(|_| not_genuine(&wanted.version))
    })
    .await
    .map_err(|err| err.to_string())?;
    match genuine {
        Ok(()) => Ok(record.version),
        Err(why) => {
            clear(cache);
            Err(why)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use octet_update::sign;
    use octet_window::testing::Server;

    use super::*;
    use crate::program::tests::phone_window;

    /// Have the hub keep `bytes` as the phone app `version`, signed with
    /// `secret` (the way `octet __hub`'s keeper leaves it).
    fn keep(server: &Server, secret: &str, version: &str, bytes: &[u8]) -> AppRecord {
        let file = kept::file(&server.paths, version);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, bytes).unwrap();
        let record = AppRecord {
            version: version.into(),
            size: bytes.len() as u64,
            sha256: kept::sha256_file(&file).unwrap(),
            signature: sign::sign_release_file(secret, &file, version, kept::TARGET).unwrap(),
        };
        std::fs::write(kept::record_file(&server.paths, version), serde_json::to_vec(&record).unwrap())
            .unwrap();
        record
    }

    fn forget(server: &Server, version: &str) {
        let _ = std::fs::remove_file(kept::file(&server.paths, version));
        let _ = std::fs::remove_file(kept::record_file(&server.paths, version));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_phone_takes_only_a_genuine_newer_octet_from_its_connect() {
        let (secret, public) = sign::generate_keypair();
        let server = Server::start("update-hub").await;
        let (root, _phone, connect, _seen, owner) = phone_window("update");
        connect.join(server.link(false).await, Some("Pixel".into())).await.unwrap();
        let cache = root.join("cache");
        for _ in 0..500 {
            if connect.app_held().await.is_ok() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }

        // Nothing kept, then one that is not newer: nothing offered.
        assert_eq!(newer_held(&connect, &cache, "1.4.0").await.unwrap(), None);
        let bytes: Vec<u8> = (0..300_000).map(|n| (n % 241) as u8).collect();
        let record = keep(&server, &secret, "1.5.0", &bytes);
        assert_eq!(newer_held(&connect, &cache, "1.5.0").await.unwrap(), None);
        assert_eq!(fetch(&connect, &cache, "1.5.0", &public, |_, _| {}).await.unwrap_err(), NONE_NEWER);
        assert_eq!(check(&cache, &public).await.unwrap_err(), NOT_FETCHED);

        // Newer: fetched with progress, checked, kept for the installer.
        assert_eq!(newer_held(&connect, &cache, "1.4.0").await.unwrap().as_deref(), Some("1.5.0"));
        let seen = Mutex::new(Vec::new());
        let version =
            fetch(&connect, &cache, "1.4.0", &public, |done, size| seen.lock().unwrap().push((done, size)))
                .await
                .unwrap();
        assert_eq!(version, "1.5.0");
        assert_eq!(seen.lock().unwrap().last(), Some(&(record.size, record.size)));
        assert_eq!(std::fs::read(file(&cache)).unwrap(), bytes);
        assert_eq!(check(&cache, &public).await.unwrap(), "1.5.0");
        // Asked again: not fetched again.
        forget(&server, "1.5.0");
        keep(&server, &secret, "1.5.0", &bytes);
        let seen = Mutex::new(Vec::new());
        fetch(&connect, &cache, "1.4.0", &public, |done, _| seen.lock().unwrap().push(done)).await.unwrap();
        assert_eq!(*seen.lock().unwrap(), [record.size]);

        // Changed on the phone after it was checked: refused before Android sees it, and removed.
        std::fs::write(file(&cache), b"something else").unwrap();
        assert_eq!(check(&cache, &public).await.unwrap_err(), not_genuine("1.5.0"));
        assert!(!file(&cache).exists());

        // Signed by somebody else (or for another version): fetched, refused, nothing left.
        let (other, _) = sign::generate_keypair();
        forget(&server, "1.5.0");
        keep(&server, &other, "1.5.0", &bytes);
        assert_eq!(
            fetch(&connect, &cache, "1.4.0", &public, |_, _| {}).await.unwrap_err(),
            not_genuine("1.5.0")
        );
        assert!(!file(&cache).exists() && !folder(&cache).join("Octet.apk.json").exists());
        assert_eq!(check(&cache, &public).await.unwrap_err(), NOT_FETCHED);

        // The genuine one again works; once the app runs as that version, the file goes.
        forget(&server, "1.5.0");
        keep(&server, &secret, "1.5.0", &bytes);
        fetch(&connect, &cache, "1.4.0", &public, |_, _| {}).await.unwrap();

        // Connect's file cut short (its record gives the shorter size and the old hash):
        // refused, and the file checked before goes with it (nothing is left behind).
        forget(&server, "1.5.0");
        let cut = AppRecord { size: 100_000, ..record.clone() };
        std::fs::write(kept::file(&server.paths, "1.5.0"), &bytes[..100_000]).unwrap();
        std::fs::write(kept::record_file(&server.paths, "1.5.0"), serde_json::to_vec(&cut).unwrap()).unwrap();
        assert_eq!(
            fetch(&connect, &cache, "1.4.0", &public, |_, _| {}).await.unwrap_err(),
            octet_window::app::NOT_WHOLE
        );
        assert!(!file(&cache).exists() && !folder(&cache).join("Octet.apk.json").exists());
        assert_eq!(check(&cache, &public).await.unwrap_err(), NOT_FETCHED);
        forget(&server, "1.5.0");
        keep(&server, &secret, "1.5.0", &bytes);
        fetch(&connect, &cache, "1.4.0", &public, |_, _| {}).await.unwrap();
        tidy(&cache, "1.4.0");
        assert!(file(&cache).exists());
        tidy(&cache, "1.5.0");
        assert!(!file(&cache).exists());

        // A release build trusts Octet's own key only; this test build was not built with another.
        assert_eq!(release_key(), RELEASE_KEY);

        owner.abort();
        drop(connect);
        let _ = std::fs::remove_dir_all(root);
        server.end().await;
    }
}
