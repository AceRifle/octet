//! The phone app that Connect keeps for the user's phones.
//!
//! A phone app cannot replace itself quietly on Android. So the process that runs Connect
//! (`octet __hub`) keeps the newest one: at start, every six hours, and when
//! asked (`octet connect app --check`) it looks at the newest release (with
//! this computer's update token, as `octet update` does), and a version newer
//! than the one it holds is downloaded into a part file, checked against
//! Octet's release key for the target `android-aarch64`, and only then kept
//! as `connect/app/Octet-<version>.apk` with its record beside it
//! (`octet_connect::app`, where the hub reads it to hand it out). Older
//! versions are removed. A check that fails changes nothing; what it found is
//! written to `connect/app/checked.json` and said in Connect's log once.
//!
//! The update token is only ever handed to `octet_update::release::Source`,
//! which puts it into the request to GitHub; it is never written or said.
//! Everything here is blocking: the hub's process calls it in
//! `spawn_blocking`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Utc};
use octet_connect::app::{self as kept, AppRecord};
use octet_core::paths::Paths;
use octet_update::release::{self, Release, Source};
use serde::{Deserialize, Serialize};

/// How often Connect looks for a newer phone app.
pub const EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// How soon it looks again after a look that may mend by itself (GitHub out
/// of reach, a download that broke off).
pub const SOON: Duration = Duration::from_secs(30 * 60);
/// A part file older than this is from a check that did not finish.
const STALE: Duration = Duration::from_secs(60 * 60);

/// What a check found, when it worked.
#[derive(Debug, Clone, PartialEq)]
pub enum Found {
    /// A newer version was fetched, checked and is kept now.
    Kept(AppRecord),
    /// The newest release is not newer than what is kept.
    AlreadyKept(AppRecord),
}

impl Found {
    /// What it means, in a sentence.
    pub fn said(&self) -> String {
        match self {
            Found::Kept(record) => {
                format!("Fetched the phone app {} and kept it for your phones.", record.version)
            }
            Found::AlreadyKept(record) => {
                format!(
                    "The phone app {} is the newest one; Connect keeps it for your phones.",
                    record.version
                )
            }
        }
    }
}

/// Why a look changed nothing: the sentence, and whether it may mend by
/// itself in minutes (`soon`: GitHub could not be reached, or a download
/// broke off). A refused or missing token, a release without the phone app,
/// a version Octet does not understand or a failed signature do not.
#[derive(Debug, Clone, PartialEq)]
pub struct Failed {
    pub said: String,
    pub soon: bool,
}

impl Failed {
    /// A failure that does not mend by itself.
    fn lasting(said: String) -> Failed {
        Failed { said, soon: false }
    }

    /// A failure of a request to GitHub: it may mend when `err` says so.
    fn of(said: String, err: &anyhow::Error) -> Failed {
        Failed { said, soon: release::unreachable(err) }
    }
}

/// How long the keeper waits before it looks again after `found`.
pub fn wait_after(found: &Result<Found, Failed>) -> Duration {
    match found {
        Err(Failed { soon: true, .. }) => SOON,
        _ => EVERY,
    }
}

/// When Connect last looked, and what it found (`connect/app/checked.json`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Checked {
    pub at: DateTime<Utc>,
    pub said: String,
    #[serde(default)]
    pub ok: bool,
}

fn checked_file(paths: &Paths) -> PathBuf {
    kept::dir(paths).join("checked.json")
}

/// When Connect last looked for a newer phone app; none when it never did.
pub fn last_checked(paths: &Paths) -> Option<Checked> {
    std::fs::read(checked_file(paths)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

fn note(paths: &Paths, said: &str, ok: bool) {
    let checked = Checked { at: Utc::now(), said: said.to_string(), ok };
    if let Ok(bytes) = serde_json::to_vec_pretty(&checked) {
        let _ = std::fs::create_dir_all(kept::dir(paths));
        let _ = write_whole(&checked_file(paths), &bytes);
    }
}

/// The line for `octet connect status` and `octet connect app`, when a
/// phone app is kept.
pub fn kept_line(record: &AppRecord) -> String {
    format!("Phone app kept for your phones: {}", record.version)
}

/// Look now, with this computer's update token and Octet's release key, and
/// write down what was found.
pub fn check_now(paths: &Paths) -> Result<Found, Failed> {
    let source = Source::new(octet_accounts::secrets::update_token(paths));
    let found = check(paths, &source, &crate::update::public_key());
    match &found {
        Ok(found) => note(paths, &found.said(), true),
        Err(why) => note(paths, &why.said, false),
    }
    found
}

/// Look at the newest release of `source` and keep its phone app when it is
/// newer than the one kept, checked against `public_key`. `Err` says why
/// nothing changed.
pub fn check(paths: &Paths, source: &Source, public_key: &str) -> Result<Found, Failed> {
    let release = source
        .latest()
        .map_err(|err| Failed::of(format!("Could not look for a newer phone app: {err:#}."), &err))?;
    let version = release.version().to_string();
    if !kept::plain_version(&version) {
        return Err(Failed::lasting(format!(
            "The newest release has a version Octet does not understand ({}).",
            release.tag_name
        )));
    }
    let held = kept::held(paths);
    if let Some(held) = &held {
        if !kept::is_newer(&version, &held.version) {
            return Ok(Found::AlreadyKept(held.clone()));
        }
    }
    let record = fetch(paths, source, &release, &version, public_key)?;
    // Only now is anything older taken away.
    tidy(paths, Some(&record.version));
    Ok(Found::Kept(record))
}

fn fetch(
    paths: &Paths,
    source: &Source,
    release: &Release,
    version: &str,
    public_key: &str,
) -> Result<AppRecord, Failed> {
    let find = |name: &str| release.assets.iter().find(|asset| asset.name == name);
    let (Some(apk), Some(sig)) = (find(kept::ASSET), find(kept::SIGNATURE_ASSET)) else {
        return Err(Failed::lasting(format!(
            "The newest release ({version}) has no phone app in it ({} and {}), so nothing changed.",
            kept::ASSET,
            kept::SIGNATURE_ASSET
        )));
    };
    let not_downloaded = |err: anyhow::Error| {
        Failed::of(format!("The phone app {version} could not be downloaded: {err:#}."), &err)
    };
    let not_kept =
        |err: std::io::Error| Failed::lasting(format!("The phone app {version} could not be kept: {err}."));
    let signature = source.download_text(sig).map_err(not_downloaded)?.trim().to_string();
    let dir = kept::dir(paths);
    std::fs::create_dir_all(&dir).map_err(not_kept)?;
    tidy(paths, None);
    // A part file of its own: another check at the same time does not write into it.
    let part = dir.join(format!("Octet-{version}.apk.{}.part", octet_core::new_id()));
    let result = (|| {
        source.download(apk, &part).map_err(not_downloaded)?;
        let size = std::fs::metadata(&part).map(|meta| meta.len()).unwrap_or(0);
        let sha256 = kept::sha256_file(&part)
            .map_err(|err| Failed::lasting(format!("The phone app {version} could not be read: {err}.")))?;
        kept::verify_release(public_key, version, kept::TARGET, &sha256, &signature).map_err(|_| {
            Failed::lasting(format!(
                "The phone app {version} failed its signature check, so it was not kept."
            ))
        })?;
        let record = AppRecord { version: version.to_string(), size, sha256, signature: signature.clone() };
        std::fs::rename(&part, kept::file(paths, version)).map_err(not_kept)?;
        let text = serde_json::to_vec_pretty(&record).map_err(|err| Failed::lasting(err.to_string()))?;
        write_whole(&kept::record_file(paths, version), &text).map_err(not_kept)?;
        Ok(record)
    })();
    let _ = std::fs::remove_file(&part);
    if result.is_err() {
        // (A record is only ever written after its file: without one the file is nothing.)
        if kept::held(paths).is_none_or(|held| held.version != version) {
            let _ = std::fs::remove_file(kept::file(paths, version));
        }
    }
    result
}

/// Write a small file whole: into a file beside it first, then in its place.
fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut beside = path.as_os_str().to_owned();
    beside.push(".new");
    let beside = PathBuf::from(beside);
    std::fs::write(&beside, bytes)?;
    std::fs::rename(&beside, path)
}

/// Remove what is not the version kept: older versions (with `keep`), and
/// part files of checks that did not finish.
fn tidy(paths: &Paths, keep: Option<&str>) {
    let Ok(entries) = std::fs::read_dir(kept::dir(paths)) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".part") {
            let old = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|at| at.elapsed().ok())
                .is_some_and(|age| age > STALE);
            if old {
                let _ = std::fs::remove_file(entry.path());
            }
            continue;
        }
        let Some(keep) = keep else { continue };
        let Some(rest) = name.strip_prefix("Octet-") else { continue };
        let version = rest.strip_suffix(".apk").or_else(|| rest.strip_suffix(".json"));
        if version.is_some_and(|version| kept::plain_version(version) && version != keep) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The keeper, beside the hub in `octet __hub`: looks at once and then every
/// six hours (after a failure that may mend by itself, in half an hour), and
/// says in Connect's log what it found whenever that differs from what it
/// said last (a failure is said once, not at every look).
pub async fn keep(paths: Paths) {
    let mut said_last: Option<String> = None;
    loop {
        let looking = paths.clone();
        let found = tokio::task::spawn_blocking(move || check_now(&looking)).await.unwrap_or_else(|_| {
            Err(Failed::lasting("Looking for a newer phone app stopped unexpectedly.".to_string()))
        });
        let said = match &found {
            Ok(found) => found.said(),
            Err(why) => why.said.clone(),
        };
        if said_last.as_deref() != Some(said.as_str()) {
            // (Written as every line of Connect's log is: the time, then `connect:`.)
            eprintln!("[{}] connect: phone app: {said}", Utc::now());
            said_last = Some(said);
        }
        tokio::time::sleep(wait_after(&found)).await;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{Shutdown, TcpListener, TcpStream};
    use std::sync::{Arc, Mutex};

    use octet_update::sign;

    use super::*;

    /// The files of a release: (name, bytes).
    pub type Files = Vec<(String, Vec<u8>)>;

    /// A stand-in for GitHub on 127.0.0.1: one release with the files it is
    /// given, and what it was asked (the request lines and the
    /// `Authorization` headers).
    pub struct GitHub {
        pub api: String,
        pub asked: Arc<Mutex<Vec<String>>>,
        pub files: Arc<Mutex<Files>>,
        pub tag: Arc<Mutex<String>>,
        /// Answer the release with this status instead (404: no release).
        pub status: Arc<Mutex<u16>>,
        /// The file of this name breaks off in the middle (its whole length is said).
        pub cut: Arc<Mutex<Option<String>>>,
    }

    impl GitHub {
        pub fn start(tag: &str, files: Files) -> GitHub {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let api = format!("http://{}", listener.local_addr().unwrap());
            let github = GitHub {
                api: api.clone(),
                asked: Arc::default(),
                files: Arc::new(Mutex::new(files)),
                tag: Arc::new(Mutex::new(tag.to_string())),
                status: Arc::new(Mutex::new(200)),
                cut: Arc::default(),
            };
            let (asked, files, tag, status, cut) = (
                github.asked.clone(),
                github.files.clone(),
                github.tag.clone(),
                github.status.clone(),
                github.cut.clone(),
            );
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { continue };
                    // Read through the stream itself, never a `try_clone` of
                    // it: on Windows that copy is a handle every program
                    // started meanwhile inherits, and the end of such a
                    // program resets the connection.
                    let mut reader = BufReader::new(&stream);
                    let mut first = String::new();
                    if reader.read_line(&mut first).is_err() {
                        continue;
                    }
                    asked.lock().unwrap().push(first.trim().to_string());
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                            break;
                        }
                        if line.to_ascii_lowercase().starts_with("authorization:") {
                            asked.lock().unwrap().push(line.trim().to_string());
                        }
                    }
                    let path = first.split(' ').nth(1).unwrap_or("").to_string();
                    let (code, body) = if path.ends_with("/releases/latest") {
                        let code = *status.lock().unwrap();
                        let assets: Vec<serde_json::Value> = files
                            .lock()
                            .unwrap()
                            .iter()
                            .map(|(name, _)| serde_json::json!({"name": name, "url": format!("{api}/assets/{name}")}))
                            .collect();
                        let release = serde_json::json!({"tag_name": *tag.lock().unwrap(), "assets": assets});
                        (code, release.to_string().into_bytes())
                    } else if let Some(name) = path.strip_prefix("/assets/") {
                        match files.lock().unwrap().iter().find(|(file, _)| file == name) {
                            Some((_, bytes)) => (200, bytes.clone()),
                            None => (404, Vec::new()),
                        }
                    } else {
                        (404, Vec::new())
                    };
                    let head = format!(
                        "HTTP/1.1 {code} X\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = (&stream).write_all(head.as_bytes());
                    let broken =
                        cut.lock().unwrap().as_deref().is_some_and(|name| path == format!("/assets/{name}"));
                    let _ = (&stream).write_all(if broken { &body[..body.len() / 2] } else { &body });
                    finish(&stream);
                }
            });
            github
        }

        pub fn source(&self, token: Option<&str>) -> Source {
            Source { repo: "octet/test".into(), api: self.api.clone(), token: token.map(str::to_string) }
        }
    }

    /// The end of an answer: all of it sent, the sending side shut, and the
    /// client's own close waited for (10 s at most), so that nothing it has
    /// not read yet is thrown away with the connection.
    fn finish(stream: &TcpStream) {
        let mut stream = stream;
        let _ = stream.flush();
        let _ = stream.shutdown(Shutdown::Write);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let mut rest = [0u8; 1024];
        while matches!(stream.read(&mut rest), Ok(read) if read > 0) {}
    }

    /// An `Octet.apk` and its `.sig`, signed with `secret` for `version`.
    pub fn signed(secret: &str, version: &str, bytes: &[u8]) -> Files {
        let dir = std::env::temp_dir().join(format!("octet-apk-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("Octet.apk");
        std::fs::write(&file, bytes).unwrap();
        let signature = sign::sign_release_file(secret, &file, version, kept::TARGET).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        vec![
            (kept::ASSET.to_string(), bytes.to_vec()),
            (kept::SIGNATURE_ASSET.to_string(), signature.into_bytes()),
        ]
    }

    fn scratch() -> Paths {
        Paths::at(std::env::temp_dir().join(format!("octet-phone-app-{}", octet_core::new_id())))
    }

    fn names(paths: &Paths) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(kept::dir(paths))
            .map(|entries| {
                entries.flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    #[test]
    fn a_newer_phone_app_is_fetched_checked_and_kept() {
        let (secret, public) = sign::generate_keypair();
        let apk: Vec<u8> = (0..300_000).map(|n| (n % 241) as u8).collect();
        let github = GitHub::start("v1.5.0", signed(&secret, "1.5.0", &apk));
        let paths = scratch();
        let source = github.source(Some("ghp_secret_token_123"));

        let found = check(&paths, &source, &public).unwrap();
        let Found::Kept(record) = &found else { panic!("{found:?}") };
        assert_eq!((record.version.as_str(), record.size), ("1.5.0", apk.len() as u64));
        assert_eq!(found.said(), "Fetched the phone app 1.5.0 and kept it for your phones.");
        assert_eq!(kept::held(&paths).as_ref(), Some(record));
        assert_eq!(std::fs::read(kept::file(&paths, "1.5.0")).unwrap(), apk);
        assert_eq!(names(&paths), ["Octet-1.5.0.apk", "Octet-1.5.0.json"]);
        // The token went to GitHub, and only there.
        assert!(github
            .asked
            .lock()
            .unwrap()
            .iter()
            .any(|line| line == "Authorization: Bearer ghp_secret_token_123"));
        let record_text = std::fs::read_to_string(kept::record_file(&paths, "1.5.0")).unwrap();
        assert!(!record_text.contains("ghp_secret"));

        // The same release again: nothing is fetched.
        let before = github.asked.lock().unwrap().len();
        let again = check(&paths, &source, &public).unwrap();
        assert_eq!(again, Found::AlreadyKept(record.clone()));
        assert!(!github.asked.lock().unwrap()[before..].iter().any(|line| line.contains("/assets/")));

        // A newer one replaces it; the older files go.
        *github.files.lock().unwrap() = signed(&secret, "1.6.0", b"version one point six");
        *github.tag.lock().unwrap() = "v1.6.0".into();
        let Found::Kept(newer) = check(&paths, &source, &public).unwrap() else { panic!() };
        assert_eq!(newer.version, "1.6.0");
        assert_eq!(names(&paths), ["Octet-1.6.0.apk", "Octet-1.6.0.json"]);

        // An older release than the one kept: nothing changes.
        *github.files.lock().unwrap() = signed(&secret, "1.5.9", b"older");
        *github.tag.lock().unwrap() = "v1.5.9".into();
        assert_eq!(check(&paths, &source, &public).unwrap(), Found::AlreadyKept(newer));
        assert_eq!(names(&paths), ["Octet-1.6.0.apk", "Octet-1.6.0.json"]);
        let _ = std::fs::remove_dir_all(paths.root());
    }

    #[test]
    fn a_check_that_fails_changes_nothing_and_says_why() {
        let (secret, public) = sign::generate_keypair();
        let paths = scratch();
        // Something is kept already: none of these may touch it.
        let github = GitHub::start("v1.5.0", signed(&secret, "1.5.0", b"kept one"));
        let Found::Kept(held) = check(&paths, &github.source(None), &public).unwrap() else { panic!() };
        let kept_before = names(&paths);

        // A bad signature: signed with another key.
        let (other, _) = sign::generate_keypair();
        *github.files.lock().unwrap() = signed(&other, "1.6.0", b"from somebody else");
        *github.tag.lock().unwrap() = "v1.6.0".into();
        let why = check(&paths, &github.source(None), &public).unwrap_err();
        assert_eq!(why.said, "The phone app 1.6.0 failed its signature check, so it was not kept.");
        // (Not downloaded again every half hour.)
        assert!(!why.soon);
        assert_eq!(names(&paths), kept_before);
        assert_eq!(kept::held(&paths), Some(held.clone()));

        // A signature for another version (a genuine file passed off as newer).
        *github.files.lock().unwrap() = signed(&secret, "1.5.0", b"really 1.5.0");
        assert_eq!(
            check(&paths, &github.source(None), &public).unwrap_err(),
            Failed {
                said: "The phone app 1.6.0 failed its signature check, so it was not kept.".into(),
                soon: false
            }
        );

        // The release has no phone app.
        github.files.lock().unwrap().clear();
        assert_eq!(
            check(&paths, &github.source(None), &public).unwrap_err(),
            Failed {
                said: "The newest release (1.6.0) has no phone app in it (Octet.apk and Octet.apk.sig), so nothing changed."
                    .into(),
                soon: false
            }
        );
        // Only the signature, no file.
        *github.files.lock().unwrap() = signed(&secret, "1.6.0", b"x").into_iter().skip(1).collect();
        let why = check(&paths, &github.source(None), &public).unwrap_err();
        assert!(why.said.contains("has no phone app in it") && !why.soon, "{why:?}");

        // A download that breaks off in the middle: said, and looked at again soon.
        *github.files.lock().unwrap() = signed(&secret, "1.6.0", &[7u8; 100_000]);
        *github.cut.lock().unwrap() = Some(kept::ASSET.to_string());
        let why = check(&paths, &github.source(None), &public).unwrap_err();
        assert!(why.said.starts_with("The phone app 1.6.0 could not be downloaded: "), "{why:?}");
        assert!(why.soon, "{why:?}");
        assert_eq!(names(&paths), kept_before, "no part is left");
        *github.cut.lock().unwrap() = None;

        // A version Octet does not understand.
        *github.tag.lock().unwrap() = "nightly".into();
        assert_eq!(
            check(&paths, &github.source(None), &public).unwrap_err(),
            Failed {
                said: "The newest release has a version Octet does not understand (nightly).".into(),
                soon: false
            }
        );
        *github.tag.lock().unwrap() = "v1.6.0".into();

        // GitHub's own trouble (a 5xx): may mend.
        *github.status.lock().unwrap() = 502;
        let why = check(&paths, &github.source(None), &public).unwrap_err();
        assert!(
            why.said.starts_with("Could not look for a newer phone app: could not reach GitHub"),
            "{why:?}"
        );
        assert!(why.soon);

        // No published release yet (GitHub says 404).
        *github.status.lock().unwrap() = 404;
        let why = check(&paths, &github.source(None), &public).unwrap_err();
        assert!(why.said.contains("no release has been published yet"), "{why:?}");
        assert!(!why.soon);
        // A token GitHub refuses: the sentence, never the token.
        *github.status.lock().unwrap() = 401;
        let why = check(&paths, &github.source(Some("ghp_refused_token")), &public).unwrap_err();
        assert!(why.said.contains("GitHub refused the access token"), "{why:?}");
        assert!(!why.said.contains("ghp_refused"), "{why:?}");
        assert!(!why.soon);

        // No network: nothing answers there.
        // Port 1: the system never hands it out, and nothing listens
        // there. (A port bound and let go again may be another test's
        // by the time it is asked.)
        let nowhere = "http://127.0.0.1:1".to_string();
        let source = Source { repo: "octet/test".into(), api: nowhere, token: Some("ghp_never_said".into()) };
        let why = check(&paths, &source, &public).unwrap_err();
        assert!(
            why.said.starts_with("Could not look for a newer phone app: could not reach GitHub"),
            "{why:?}"
        );
        assert!(!why.said.contains("ghp_never"), "{why:?}");
        assert!(why.soon);

        assert_eq!(names(&paths), kept_before, "nothing changed");
        assert_eq!(kept::held(&paths), Some(held));
        let _ = std::fs::remove_dir_all(paths.root());
    }

    #[test]
    fn connect_looks_again_soon_only_after_a_failure_that_may_mend() {
        let record =
            AppRecord { version: "1.5.0".into(), size: 1, sha256: "a".into(), signature: "s".into() };
        assert_eq!(wait_after(&Ok(Found::Kept(record.clone()))), EVERY);
        assert_eq!(wait_after(&Ok(Found::AlreadyKept(record))), EVERY);
        let failed = |soon| Err(Failed { said: "Why.".into(), soon });
        assert_eq!(wait_after(&failed(true)), SOON);
        assert_eq!(wait_after(&failed(false)), EVERY);
        assert_eq!((SOON.as_secs(), EVERY.as_secs()), (30 * 60, 6 * 60 * 60));
    }

    #[test]
    fn what_was_found_is_written_down_and_kept_for_the_line() {
        let paths = scratch();
        assert_eq!(last_checked(&paths), None);
        note(&paths, "Could not look for a newer phone app: no network.", false);
        let checked = last_checked(&paths).unwrap();
        assert!(!checked.ok);
        assert_eq!(checked.said, "Could not look for a newer phone app: no network.");
        let record =
            AppRecord { version: "1.5.0".into(), size: 1, sha256: "a".into(), signature: "s".into() };
        assert_eq!(kept_line(&record), "Phone app kept for your phones: 1.5.0");
        let _ = std::fs::remove_dir_all(paths.root());
    }
}
