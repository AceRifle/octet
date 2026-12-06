//! Google's "Chrome for Testing", fetched into Octet's own folder when the
//! computer has no browser of its own (no Edge or Chrome on Windows, no
//! Chrome on a Linux server).
//!
//! One version is pinned here, with the size and the SHA-256 of its archive
//! for each kind of computer. Google publishes no SHA-256: each was worked
//! out by Octet's makers from a download whose MD5 and CRC-32C matched what
//! Google's storage reports for that file (the notes of stage 5, task 7).
//! The archive is fetched only from Google's own address, no redirect is
//! followed, and a file whose size or SHA-256 differs is deleted and never
//! unpacked.
//!
//! Where it goes (`<home>/browser/`, see [`crate::find::download_folder`]):
//! - `chrome-win64/`, `chrome-linux64/` or `chrome-linux-arm64/`: the browser;
//! - `downloaded.json`: which version is there;
//! - `download.lock`: held while a download runs (one at a time per home);
//! - `download-temp/`: the archive while it arrives and the folder it is
//!   unpacked into; the browser that was there before, for a moment, while
//!   the new one takes its place. Whatever an interrupted run left there is
//!   cleaned up at the next start (an old browser that was set aside is put
//!   back first).
//!
//! Nothing is fetched unless a person asked for it: this module is only ever
//! called for the app's button and `octet browser install`, never for the AI.
//!
//! Debug builds only: `OCTET_BROWSER_DOWNLOAD_URL`, `…_SHA256`, `…_SIZE` and
//! `…_VERSION` replace the address, the checksum, the size and the version,
//! so that tests fetch a small made-up archive from a server on this
//! computer. A release build has no code that reads them.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::find::download_folder;
use crate::zip::{self, ZipError};

/// The version of Chrome for Testing Octet downloads.
pub const VERSION: &str = "158.0.8127.36";

/// Where Google keeps Chrome for Testing.
pub const HOST: &str = "storage.googleapis.com";

/// One kind of computer's archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pinned {
    /// Google's name for the kind of computer (`win64`, `linux64`, `linux-arm64`).
    pub platform: &'static str,
    /// The archive's size in bytes.
    pub bytes: u64,
    /// What it takes once unpacked, in bytes.
    pub unpacked: u64,
    /// The archive's SHA-256, in hex.
    pub sha256: &'static str,
}

/// The archives of [`VERSION`]: size and SHA-256 worked out on 2026-11-19
/// from downloads whose MD5 and CRC-32C matched Google's storage.
pub const PINNED: [Pinned; 3] = [
    Pinned {
        platform: "win64",
        bytes: 214_927_656,
        unpacked: 470_514_394,
        sha256: "6a8ad290952cc612c7777ffb3eb62f345539a2a1a8d440cfac190c6d36b34d2c",
    },
    Pinned {
        platform: "linux64",
        bytes: 208_062_943,
        unpacked: 431_953_643,
        sha256: "dba9cc838e1ce269c33ea68170881127bd15d078fc3ca5891c90802819a4d7c7",
    },
    Pinned {
        platform: "linux-arm64",
        bytes: 205_790_900,
        unpacked: 428_728_962,
        sha256: "f811b64a50cbc73f94fda7b3f3b3bf62be5d9409b3207e6ead9b61e6706afffe",
    },
];

/// Google's name for this computer's kind, when Octet can download a
/// browser for it (64-bit Windows on Intel or AMD, 64-bit Linux on Intel or
/// AMD and on ARM). There is no Chrome for Testing for Windows on ARM.
pub fn platform() -> Option<&'static str> {
    if cfg!(all(windows, target_arch = "x86_64")) {
        Some("win64")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("linux64")
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        Some("linux-arm64")
    } else {
        None
    }
}

/// The pinned archive for this computer.
pub fn pinned() -> Option<&'static Pinned> {
    let platform = platform()?;
    PINNED.iter().find(|pinned| pinned.platform == platform)
}

/// Google's address of a pinned archive.
pub fn address(platform: &str) -> String {
    format!("https://{HOST}/chrome-for-testing-public/{VERSION}/{platform}/chrome-{platform}.zip")
}

/// The folder an archive of `platform` unpacks to, and the program in it.
pub fn program_in(platform: &str) -> PathBuf {
    let folder = PathBuf::from(format!("chrome-{platform}"));
    if platform.starts_with("win") {
        folder.join("chrome.exe")
    } else {
        folder.join("chrome")
    }
}

/// What a download fetches: from where, how much, what it must hash to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub url: String,
    pub bytes: u64,
    pub unpacked: u64,
    pub sha256: String,
    pub version: String,
    pub platform: String,
}

const NO_BUILD: &str = "Octet has no browser to download for this kind of computer.";

/// What this computer would download: the pinned archive (in a debug build,
/// what the variables say instead).
pub fn plan() -> Result<Plan, String> {
    let pinned = pinned().ok_or(NO_BUILD)?;
    let mut plan = Plan {
        url: address(pinned.platform),
        bytes: pinned.bytes,
        unpacked: pinned.unpacked,
        sha256: pinned.sha256.to_string(),
        version: VERSION.to_string(),
        platform: pinned.platform.to_string(),
    };
    stand_in(&mut plan);
    Ok(plan)
}

/// The tests' stand-ins for the address, checksum, size and version. **A
/// release build never reads these variables**: this function is not
/// compiled into one (the one below is).
#[cfg(debug_assertions)]
fn stand_in(plan: &mut Plan) {
    let var =
        |name: &str| std::env::var(name).ok().map(|value| value.trim().to_string()).filter(|v| !v.is_empty());
    if let Some(url) = var("OCTET_BROWSER_DOWNLOAD_URL") {
        plan.url = url;
    }
    if let Some(sha256) = var("OCTET_BROWSER_DOWNLOAD_SHA256") {
        plan.sha256 = sha256.to_ascii_lowercase();
    }
    if let Some(bytes) = var("OCTET_BROWSER_DOWNLOAD_SIZE").and_then(|bytes| bytes.parse().ok()) {
        plan.bytes = bytes;
        plan.unpacked = bytes;
    }
    if let Some(version) = var("OCTET_BROWSER_DOWNLOAD_VERSION") {
        plan.version = version;
    }
}

#[cfg(not(debug_assertions))]
fn stand_in(_plan: &mut Plan) {}

/// Whether a debug build was told to fetch from somewhere else than Google
/// (for `status` to say so). Always `false` in a release build.
pub fn stood_in() -> bool {
    cfg!(debug_assertions)
        && std::env::var_os("OCTET_BROWSER_DOWNLOAD_URL").is_some_and(|url| !url.is_empty())
}

// ───────────────────────── what is there ─────────────────────────

/// The file beside the browser that says which version is there.
const NOTE: &str = "downloaded.json";
const LOCK: &str = "download.lock";
const TEMP: &str = "download-temp";

/// Octet's own downloaded browser, when there is one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    /// Its version; empty when the note beside it is missing.
    pub version: String,
    pub platform: String,
    pub program: PathBuf,
}

/// The downloaded browser of this home, when its program is there.
pub fn installed(home: &Path) -> Option<Installed> {
    let platform = platform()?;
    let folder = download_folder(home);
    let program = folder.join(program_in(platform));
    if !program.is_file() {
        return None;
    }
    let version = std::fs::read(folder.join(NOTE))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|note| note["version"].as_str().map(str::to_string))
        .unwrap_or_default();
    Some(Installed { version, platform: platform.to_string(), program })
}

/// Whether version `a` is newer than `b` (dotted numbers; anything that is
/// not a number counts as 0, and an unknown `b` is older than anything).
pub fn newer(a: &str, b: &str) -> bool {
    let parts =
        |text: &str| -> Vec<u64> { text.split('.').map(|part| part.trim().parse().unwrap_or(0)).collect() };
    let (a, b) = (parts(a), parts(b));
    for at in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(at).copied().unwrap_or(0), b.get(at).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

// ───────────────────────── how it goes ─────────────────────────

/// What a download is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Fetching,
    Checking,
    Unpacking,
}

/// Why a download did not install anything. `Display` is one sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failed {
    /// Somebody stopped it.
    Cancelled,
    /// Another download for this home is under way.
    Busy,
    /// Anything else, said in a sentence.
    Said(String),
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failed::Cancelled => write!(f, "{CANCELLED}"),
            Failed::Busy => write!(f, "{BUSY}"),
            Failed::Said(text) => write!(f, "{text}"),
        }
    }
}

pub const BUSY: &str = "A download of the browser is already under way.";
pub const CANCELLED: &str = "The download was stopped. Nothing was installed.";
pub const NOT_EXPECTED: &str = "The file that arrived is not the one Octet expects. Nothing was installed.";
const UNREACHABLE: &str = "Octet could not reach Google's download server. Check this computer's internet \
                           connection and try again. Nothing was installed.";
const GONE: &str = "Google no longer offers the browser this version of Octet downloads. Update Octet and \
                    try again. Nothing was installed.";
const ELSEWHERE: &str =
    "Google's download server sent Octet somewhere else. Octet downloads only from Google's \
                         own address, so nothing was installed.";
const STOPPED: &str = "The download stopped part-way. Nothing was installed. Try again.";
const CANNOT_UNPACK: &str = "The file that arrived could not be unpacked. Nothing was installed.";
const NO_PROGRAM: &str =
    "The file that arrived does not hold the browser Octet expects. Nothing was installed.";

/// How much is read at a time, and so how soon a cancel is noticed.
const CHUNK: usize = 64 * 1024;
/// Progress is said at most this often (and at each step's start and end).
const REPORT_EVERY: Duration = Duration::from_millis(200);

fn full(err: &io::Error) -> bool {
    // ENOSPC on Linux; ERROR_HANDLE_DISK_FULL and ERROR_DISK_FULL on Windows.
    matches!(err.kind(), io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded)
        || matches!(err.raw_os_error(), Some(28) if cfg!(unix))
        || matches!(err.raw_os_error(), Some(39 | 112) if cfg!(windows))
}

/// A writing error as the sentence for it.
fn disk(folder: &Path, unpacked: u64, err: &io::Error) -> Failed {
    if full(err) {
        Failed::Said(format!(
            "There is not enough free space on this computer for the browser (about {} MB are needed while it \
             is installed). Nothing was installed.",
            (unpacked + unpacked / 2) / 1_000_000 + 1
        ))
    } else {
        Failed::Said(format!(
            "Octet could not write to the folder {}: {err}. Nothing was installed.",
            folder.display()
        ))
    }
}

/// Delete a file or folder; one that is not there is fine. Windows may hold
/// a file a moment longer than the program that used it (a virus scanner
/// reading a new program, say), so a refusal there is tried again for a
/// while.
pub(crate) fn remove(path: &Path) -> io::Result<()> {
    let began = Instant::now();
    loop {
        let result = match path.symlink_metadata() {
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(err) => Err(err),
            Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(path),
            Ok(_) => std::fs::remove_file(path),
        };
        match result {
            Ok(()) => return Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(err) if cfg!(windows) && began.elapsed() < Duration::from_secs(10) => {
                let _ = err;
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(err) => return Err(err),
        }
    }
}

/// Rename, tried again for a while on Windows (see [`remove`]).
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let began = Instant::now();
    loop {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(err)
                if cfg!(windows)
                    && err.kind() != io::ErrorKind::NotFound
                    && began.elapsed() < Duration::from_secs(10) =>
            {
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(err) => return Err(err),
        }
    }
}

/// The home's download lock, held: `None` when another download has it.
fn lock(folder: &Path) -> Result<Option<File>, Failed> {
    std::fs::create_dir_all(folder).map_err(|err| disk(folder, 0, &err))?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(folder.join(LOCK))
        .map_err(|err| disk(folder, 0, &err))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        // No locks on this file system: the helper keeps it to one.
        Err(std::fs::TryLockError::Error(_)) => Ok(Some(file)),
    }
}

/// Whether a download is running for this home (its lock is held).
pub fn running(home: &Path) -> bool {
    let Ok(file) = std::fs::OpenOptions::new().write(true).open(download_folder(home).join(LOCK)) else {
        return false;
    };
    matches!(file.try_lock(), Err(std::fs::TryLockError::WouldBlock))
}

/// What an interrupted run left behind goes. A browser it had set aside
/// while the new one was put in its place comes back first, when its place
/// is empty.
fn clean_up(folder: &Path, platform: &str) -> io::Result<()> {
    let temp = folder.join(TEMP);
    let name = format!("chrome-{platform}");
    let old = temp.join(format!("old-{name}"));
    if old.is_dir() && !folder.join(&name).exists() {
        rename(&old, &folder.join(&name))?;
        let note = temp.join(format!("old-{NOTE}"));
        if note.is_file() && !folder.join(NOTE).exists() {
            let _ = rename(&note, &folder.join(NOTE));
        }
    }
    remove(&temp)
}

/// A browser fetched, checked and unpacked, waiting to take the place of
/// the one that is there (if any). Holds the home's download lock until it
/// is put in place or dropped; dropping it removes what was unpacked.
pub struct Staged {
    folder: PathBuf,
    plan: Plan,
    unpacked: PathBuf,
    _lock: Option<File>,
    done: bool,
}

impl std::fmt::Debug for Staged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Staged").field("version", &self.plan.version).finish()
    }
}

impl Staged {
    pub fn version(&self) -> &str {
        &self.plan.version
    }

    /// Put the new browser in place. The old one is moved aside first and
    /// deleted only once the new one is there; when anything fails, the
    /// old one is put back. Nothing may run from the old one meanwhile
    /// (Windows does not let a folder whose program runs be moved).
    pub fn swap(mut self) -> Result<Installed, Failed> {
        let folder = self.folder.clone();
        let fail = |err: io::Error| disk(&folder, 0, &err);
        let name = format!("chrome-{}", self.plan.platform);
        let place = folder.join(&name);
        let temp = folder.join(TEMP);
        let old = temp.join(format!("old-{name}"));
        let note_now = folder.join(NOTE);
        let old_note = temp.join(format!("old-{NOTE}"));
        if place.exists() {
            rename(&place, &old).map_err(fail)?;
        }
        if note_now.exists() {
            let _ = rename(&note_now, &old_note);
        }
        if let Err(err) = rename(&self.unpacked.join(&name), &place) {
            // Back as it was.
            if old.exists() {
                let _ = rename(&old, &place);
            }
            if old_note.exists() {
                let _ = rename(&old_note, &note_now);
            }
            return Err(fail(err));
        }
        let note = serde_json::json!({
            "version": self.plan.version,
            "platform": self.plan.platform,
            "sha256": self.plan.sha256,
            "installed": chrono_now(),
        });
        let written = temp.join(NOTE);
        std::fs::write(&written, serde_json::to_vec_pretty(&note).unwrap_or_default())
            .and_then(|()| rename(&written, &note_now))
            .map_err(fail)?;
        self.done = true;
        // The old browser and the rest of the temporary folder go.
        let _ = remove(&temp);
        Ok(Installed {
            version: self.plan.version.clone(),
            platform: self.plan.platform.clone(),
            program: folder.join(program_in(&self.plan.platform)),
        })
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if !self.done {
            let _ = remove(&self.folder.join(TEMP));
        }
    }
}

/// The time now as text (seconds since 1970, for the note).
fn chrono_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

/// Fetch the archive `plan` names into `<home>/browser/download-temp/`,
/// check its size and SHA-256, unpack it beside, and check that the
/// browser's program is there. `progress` is told the step and how many
/// bytes of how many, a few times a second; `cancel` stops it. On any
/// failure nothing of it is left and what was there before is untouched.
/// The browser is put in place by [`Staged::swap`].
pub fn fetch(
    home: &Path,
    plan: &Plan,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(Step, u64, u64),
) -> Result<Staged, Failed> {
    let folder = download_folder(home);
    let Some(lock) = lock(&folder)? else { return Err(Failed::Busy) };
    clean_up(&folder, &plan.platform).map_err(|err| disk(&folder, plan.unpacked, &err))?;
    let temp = folder.join(TEMP);
    std::fs::create_dir_all(&temp).map_err(|err| disk(&folder, plan.unpacked, &err))?;
    let mut staged = Staged {
        folder: folder.clone(),
        plan: plan.clone(),
        unpacked: temp.join("unpacked"),
        _lock: Some(lock),
        done: false,
    };
    let archive = temp.join("chrome.zip");

    progress(Step::Fetching, 0, plan.bytes);
    let digest = receive(&plan.url, &archive, plan, cancel, &folder, progress)?;
    progress(Step::Checking, plan.bytes, plan.bytes);
    if !digest.eq_ignore_ascii_case(&plan.sha256) {
        // Deleted at once (and the rest of the temporary folder when
        // `staged` goes).
        let _ = remove(&archive);
        return Err(Failed::Said(NOT_EXPECTED.into()));
    }

    progress(Step::Unpacking, 0, plan.unpacked);
    let mut said = Instant::now();
    let unpacked = zip::unpack(&archive, &staged.unpacked, cancel, &mut |done, of| {
        if said.elapsed() >= REPORT_EVERY {
            said = Instant::now();
            progress(Step::Unpacking, done, of);
        }
    });
    match unpacked {
        Ok(()) => {}
        Err(ZipError::Cancelled) => return Err(Failed::Cancelled),
        Err(ZipError::Io(err)) => return Err(disk(&folder, plan.unpacked, &err)),
        Err(ZipError::Bad(_) | ZipError::Unsafe(_)) => return Err(Failed::Said(CANNOT_UNPACK.into())),
    }
    let _ = remove(&archive);
    if !staged.unpacked.join(program_in(&plan.platform)).is_file() {
        return Err(Failed::Said(NO_PROGRAM.into()));
    }
    progress(Step::Unpacking, plan.unpacked, plan.unpacked);
    staged.folder = folder;
    Ok(staged)
}

/// Fetch `url` into `file`, refusing more than `plan.bytes`; the SHA-256 of
/// what arrived.
fn receive(
    url: &str,
    file: &Path,
    plan: &Plan,
    cancel: &AtomicBool,
    folder: &Path,
    progress: &mut dyn FnMut(Step, u64, u64),
) -> Result<String, Failed> {
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(60))
        .build();
    let response = match agent.get(url).call() {
        Ok(response) if (300..400).contains(&response.status()) => {
            return Err(Failed::Said(ELSEWHERE.into()))
        }
        Ok(response) => response,
        Err(ureq::Error::Status(code, _)) if (300..400).contains(&code) => {
            return Err(Failed::Said(ELSEWHERE.into()))
        }
        Err(ureq::Error::Status(403 | 404 | 410, _)) => return Err(Failed::Said(GONE.into())),
        Err(ureq::Error::Status(code, _)) => {
            return Err(Failed::Said(format!(
                "Google's download server refused the download (answer {code}). Try again later. Nothing was \
                 installed."
            )))
        }
        Err(ureq::Error::Transport(_)) => return Err(Failed::Said(UNREACHABLE.into())),
    };
    if let Some(length) =
        response.header("Content-Length").and_then(|length| length.trim().parse::<u64>().ok())
    {
        if length != plan.bytes {
            return Err(Failed::Said(NOT_EXPECTED.into()));
        }
    }
    let mut output = File::create(file).map_err(|err| disk(folder, plan.unpacked, &err))?;
    let mut body = response.into_reader();
    let mut hash = Sha256::new();
    let mut chunk = vec![0u8; CHUNK];
    let mut have = 0u64;
    let mut said = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(Failed::Cancelled);
        }
        let read = match body.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => read,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(Failed::Said(STOPPED.into())),
        };
        have += read as u64;
        if have > plan.bytes {
            return Err(Failed::Said(NOT_EXPECTED.into()));
        }
        hash.update(&chunk[..read]);
        output.write_all(&chunk[..read]).map_err(|err| disk(folder, plan.unpacked, &err))?;
        if said.elapsed() >= REPORT_EVERY {
            said = Instant::now();
            progress(Step::Fetching, have, plan.bytes);
        }
    }
    output.flush().map_err(|err| disk(folder, plan.unpacked, &err))?;
    if have < plan.bytes {
        return Err(Failed::Said(STOPPED.into()));
    }
    progress(Step::Fetching, have, plan.bytes);
    Ok(hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Remove Octet's own downloaded browser (never an installed one, never a
/// profile): `true` when there was one. Nothing may run from it.
pub fn uninstall(home: &Path) -> Result<bool, Failed> {
    let folder = download_folder(home);
    let Some(_lock) = lock(&folder)? else { return Err(Failed::Busy) };
    let mut there = false;
    for platform in PINNED.iter().map(|pinned| pinned.platform) {
        let _ = clean_up(&folder, platform);
        let place = folder.join(format!("chrome-{platform}"));
        if place.exists() {
            there = true;
            remove(&place).map_err(|err| disk(&folder, 0, &err))?;
        }
    }
    remove(&folder.join(NOTE)).map_err(|err| disk(&folder, 0, &err))?;
    let _ = remove(&folder.join(TEMP));
    Ok(there)
}

/// What [`crate::find`] and the remover know about: the downloaded
/// browser's folders and files under `browser/`, for each kind of computer.
pub fn files() -> Vec<String> {
    let mut names: Vec<String> = PINNED.iter().map(|pinned| format!("chrome-{}", pinned.platform)).collect();
    names.extend([NOTE.to_string(), LOCK.to_string(), TEMP.to_string()]);
    names
}

/// A web server on this computer for tests (here and in the crates that
/// build on this one), serving one file the way it is told to.
#[cfg(any(test, debug_assertions))]
pub mod testing {
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};
    use std::time::Duration;

    /// What the server does with each request.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Serves {
        /// The whole file (200).
        Everything,
        /// Says the whole size but sends only this many bytes, then hangs up.
        StopsAt(usize),
        /// The whole file, a piece every few milliseconds.
        Slowly,
        /// 404.
        Nothing,
        /// A redirect elsewhere (302).
        Elsewhere,
    }

    /// Serve `content` at `http://127.0.0.1:<port>/chrome.zip` until the
    /// test ends; the address.
    pub fn serve(content: Vec<u8>, serves: Serves) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/chrome.zip", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let content = content.clone();
                std::thread::spawn(move || {
                    // A client that hangs up half-way is nothing to stop for.
                    let _ = answer(stream, &content, serves);
                });
            }
        });
        url
    }

    /// The SHA-256 of `bytes`, in hex (what a download is checked against).
    pub fn sha256(bytes: &[u8]) -> String {
        use sha2::Digest;
        sha2::Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// An address where nothing answers.
    pub fn nowhere() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/chrome.zip", listener.local_addr().unwrap());
        drop(listener);
        url
    }

    fn answer(stream: TcpStream, content: &[u8], serves: Serves) -> std::io::Result<()> {
        // Read through the stream itself, never a `try_clone` of it: on
        // Windows that copy is a handle every program started meanwhile
        // inherits (the browser, its helpers), and the end of such a
        // program resets the connection, throwing away what the client had
        // already received.
        let mut reader = BufReader::new(&stream);
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
                break;
            }
        }
        let mut stream = &stream;
        let head = |status: &str, length: usize, extra: &str| {
            format!("HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n{extra}\r\n")
        };
        match serves {
            Serves::Nothing => stream.write_all(head("404 Not Found", 0, "").as_bytes())?,
            Serves::Elsewhere => stream.write_all(
                head("302 Found", 0, "Location: http://127.0.0.1:1/elsewhere.zip\r\n").as_bytes(),
            )?,
            Serves::Everything => {
                stream.write_all(head("200 OK", content.len(), "").as_bytes())?;
                stream.write_all(content)?;
            }
            Serves::StopsAt(at) => {
                // Broken off on purpose: no orderly end.
                stream.write_all(head("200 OK", content.len(), "").as_bytes())?;
                stream.write_all(&content[..at.min(content.len())])?;
                stream.flush()?;
                let _ = stream.shutdown(std::net::Shutdown::Both);
                return Ok(());
            }
            Serves::Slowly => {
                stream.write_all(head("200 OK", content.len(), "").as_bytes())?;
                for piece in content.chunks(8 * 1024) {
                    stream.write_all(piece)?;
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
        finish(stream)
    }

    /// End an answer so that all of it reaches the client: send the rest,
    /// say no more is coming, and read until the client closes (at most
    /// 10 s), instead of closing first, which may reset the connection.
    fn finish(stream: &TcpStream) -> std::io::Result<()> {
        use std::io::Read;
        let mut stream = stream;
        stream.flush()?;
        stream.shutdown(std::net::Shutdown::Write)?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let mut rest = [0u8; 1024];
        while matches!(stream.read(&mut rest), Ok(read) if read > 0) {}
        Ok(())
    }
}

// (Not on macOS: Octet downloads no browser there, it uses the one installed.)
#[cfg(all(test, not(target_os = "macos")))]
mod tests {
    use super::testing::{nowhere, serve, Serves};
    use super::*;
    use crate::zip::testing::{archive, file, Made};

    /// This computer's kind (the tests run where Octet downloads a browser).
    fn here() -> &'static str {
        platform().expect("these tests run on 64-bit Windows or Linux")
    }

    /// A made-up browser archive: the program, a file beside it, and
    /// `extra` entries.
    fn browser_zip(version: &str, extra: &[(&str, &[u8])]) -> Vec<u8> {
        let program = program_in(here()).to_string_lossy().replace('\\', "/");
        let beside = format!("chrome-{}/{version}.manifest", here());
        let filler = version.as_bytes().repeat(5_000);
        let mut made = vec![
            Made { name: &program, data: b"#!/bin/sh\necho made-up\n", mode: Some(0o100755), deflate: false },
            file(&beside, &filler),
        ];
        made.extend(extra.iter().map(|(name, data)| file(name, data)));
        archive(&made)
    }

    fn sha256(bytes: &[u8]) -> String {
        Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn plan_for(url: String, content: &[u8], version: &str) -> Plan {
        Plan {
            url,
            bytes: content.len() as u64,
            unpacked: content.len() as u64 * 3,
            sha256: sha256(content),
            version: version.to_string(),
            platform: here().to_string(),
        }
    }

    fn home() -> PathBuf {
        let home = std::env::temp_dir().join(format!(
            "octet-browser-download-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&home).unwrap();
        home
    }

    /// What is in `<home>/browser/`, by name.
    fn left(home: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(download_folder(home))
            .map(|entries| {
                entries.flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    fn install(home: &Path, plan: &Plan) -> Result<Installed, Failed> {
        let never = AtomicBool::new(false);
        fetch(home, plan, &never, &mut |_, _, _| {})?.swap()
    }

    #[test]
    fn a_browser_is_fetched_checked_unpacked_and_put_in_place() {
        let home = home();
        let content = browser_zip("1.0.0.1", &[]);
        let plan = plan_for(serve(content.clone(), Serves::Everything), &content, "1.0.0.1");
        let never = AtomicBool::new(false);
        let mut steps = Vec::new();
        let staged = fetch(&home, &plan, &never, &mut |step, have, of| steps.push((step, have, of))).unwrap();
        assert!(installed(&home).is_none(), "nothing is in place before the swap");
        assert!(running(&home), "the lock is held while it waits to be put in place");
        let done = staged.swap().unwrap();
        assert!(!running(&home));
        assert_eq!(done.version, "1.0.0.1");
        assert_eq!(installed(&home), Some(done.clone()));
        assert!(done.program.is_file());
        assert_eq!(left(&home), vec!["chrome-".to_string() + here(), LOCK.into(), NOTE.into()]);
        let total = content.len() as u64;
        assert_eq!(steps.first(), Some(&(Step::Fetching, 0, total)));
        assert!(steps.contains(&(Step::Fetching, total, total)));
        assert!(steps.contains(&(Step::Checking, total, total)));
        assert_eq!(steps.last().map(|step| step.0), Some(Step::Unpacking));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&done.program).unwrap().permissions().mode();
            assert_eq!(mode & 0o111, 0o111, "the program can still be run: {mode:o}");
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_file_that_is_not_the_expected_one_is_never_unpacked() {
        let home = home();
        let content = browser_zip("1.0.0.1", &[]);
        // The checksum is another file's.
        let mut plan = plan_for(serve(content.clone(), Serves::Everything), &content, "1.0.0.1");
        plan.sha256 = sha256(b"something else");
        assert_eq!(install(&home, &plan).unwrap_err(), Failed::Said(NOT_EXPECTED.into()));
        assert_eq!(left(&home), vec![LOCK.to_string()], "nothing half-made is left");
        // The size is another file's: refused before a byte is kept.
        let mut plan = plan_for(serve(content.clone(), Serves::Everything), &content, "1.0.0.1");
        plan.bytes += 1;
        assert_eq!(install(&home, &plan).unwrap_err(), Failed::Said(NOT_EXPECTED.into()));
        assert_eq!(left(&home), vec![LOCK.to_string()]);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_download_that_stops_part_way_leaves_what_was_there() {
        let home = home();
        let old = browser_zip("1.0.0.1", &[]);
        install(&home, &plan_for(serve(old.clone(), Serves::Everything), &old, "1.0.0.1")).unwrap();
        let new = browser_zip("2.0.0.2", &[]);
        let plan = plan_for(serve(new.clone(), Serves::StopsAt(new.len() / 2)), &new, "2.0.0.2");
        assert_eq!(install(&home, &plan).unwrap_err(), Failed::Said(STOPPED.into()));
        assert_eq!(installed(&home).unwrap().version, "1.0.0.1", "the old browser is untouched");
        assert_eq!(left(&home), vec!["chrome-".to_string() + here(), LOCK.into(), NOTE.into()]);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_cancel_while_fetching_or_unpacking_leaves_nothing() {
        let home = home();
        let content = browser_zip("1.0.0.1", &[]);
        let plan = plan_for(serve(content.clone(), Serves::Slowly), &content, "1.0.0.1");
        let cancel = AtomicBool::new(false);
        let got = fetch(&home, &plan, &cancel, &mut |step, have, _| {
            if step == Step::Fetching && have > 0 {
                cancel.store(true, Ordering::Relaxed);
            }
        });
        assert_eq!(got.unwrap_err(), Failed::Cancelled);
        assert_eq!(left(&home), vec![LOCK.to_string()]);

        let plan = plan_for(serve(content.clone(), Serves::Everything), &content, "1.0.0.1");
        let cancel = AtomicBool::new(false);
        let got = fetch(&home, &plan, &cancel, &mut |step, _, _| {
            if step == Step::Unpacking {
                cancel.store(true, Ordering::Relaxed);
            }
        });
        assert_eq!(got.unwrap_err(), Failed::Cancelled);
        assert_eq!(left(&home), vec![LOCK.to_string()]);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn an_archive_with_an_entry_outside_its_folder_is_refused_whole() {
        let home = home();
        let content = browser_zip("1.0.0.1", &[("../../escaped.txt", b"out")]);
        let plan = plan_for(serve(content.clone(), Serves::Everything), &content, "1.0.0.1");
        assert_eq!(install(&home, &plan).unwrap_err(), Failed::Said(CANNOT_UNPACK.into()));
        assert_eq!(left(&home), vec![LOCK.to_string()]);
        assert!(!home.join("escaped.txt").exists() && !home.parent().unwrap().join("escaped.txt").exists());
        // An archive without the browser's program is no browser.
        let content = archive(&[file("chrome-elsewhere/chrome", b"x")]);
        let plan = plan_for(serve(content.clone(), Serves::Everything), &content, "1.0.0.1");
        assert_eq!(install(&home, &plan).unwrap_err(), Failed::Said(NO_PROGRAM.into()));
        assert_eq!(left(&home), vec![LOCK.to_string()]);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_newer_browser_replaces_the_older_one_whole() {
        let home = home();
        let old = browser_zip("1.0.0.1", &[]);
        install(&home, &plan_for(serve(old.clone(), Serves::Everything), &old, "1.0.0.1")).unwrap();
        let folder = download_folder(&home).join(format!("chrome-{}", here()));
        assert!(folder.join("1.0.0.1.manifest").is_file());
        // What the person's browser keeps beside it is not Octet's to touch.
        std::fs::create_dir_all(download_folder(&home).join("kept")).unwrap();
        let new = browser_zip("2.0.0.2", &[]);
        let done =
            install(&home, &plan_for(serve(new.clone(), Serves::Everything), &new, "2.0.0.2")).unwrap();
        assert_eq!(done.version, "2.0.0.2");
        assert_eq!(installed(&home).unwrap().version, "2.0.0.2");
        assert!(folder.join("2.0.0.2.manifest").is_file());
        assert!(!folder.join("1.0.0.1.manifest").exists(), "nothing of the old one is left in it");
        assert_eq!(
            left(&home),
            vec!["chrome-".to_string() + here(), LOCK.into(), NOTE.into(), "kept".into()]
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn only_one_download_runs_at_a_time_for_a_home() {
        let home = home();
        let content = browser_zip("1.0.0.1", &[]);
        let plan = plan_for(serve(content.clone(), Serves::Everything), &content, "1.0.0.1");
        let never = AtomicBool::new(false);
        let first = fetch(&home, &plan, &never, &mut |_, _, _| {}).unwrap();
        assert_eq!(fetch(&home, &plan, &never, &mut |_, _, _| {}).unwrap_err(), Failed::Busy);
        assert_eq!(uninstall(&home).unwrap_err(), Failed::Busy);
        assert_eq!(Failed::Busy.to_string(), BUSY);
        first.swap().unwrap();
        // Once it is done, another may run.
        install(&home, &plan).unwrap();
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn what_an_interrupted_run_left_is_cleaned_up_and_a_browser_set_aside_comes_back() {
        let home = home();
        let content = browser_zip("1.0.0.1", &[]);
        install(&home, &plan_for(serve(content.clone(), Serves::Everything), &content, "1.0.0.1")).unwrap();
        // As if Octet stopped in the middle of putting a new one in place:
        // the old one set aside, its place empty, a half-made archive.
        let folder = download_folder(&home);
        let temp = folder.join(TEMP);
        std::fs::create_dir_all(temp.join("unpacked")).unwrap();
        std::fs::write(temp.join("chrome.zip"), b"half").unwrap();
        std::fs::rename(
            folder.join(format!("chrome-{}", here())),
            temp.join(format!("old-chrome-{}", here())),
        )
        .unwrap();
        std::fs::rename(folder.join(NOTE), temp.join(format!("old-{NOTE}"))).unwrap();
        assert!(installed(&home).is_none());
        // The next start, even one that fails, cleans up first.
        let plan = plan_for(serve(Vec::new(), Serves::Nothing), &content, "2.0.0.2");
        assert_eq!(install(&home, &plan).unwrap_err(), Failed::Said(GONE.into()));
        assert_eq!(installed(&home).unwrap().version, "1.0.0.1");
        assert_eq!(left(&home), vec!["chrome-".to_string() + here(), LOCK.into(), NOTE.into()]);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn each_failure_is_said_in_a_sentence() {
        let home = home();
        let content = browser_zip("1.0.0.1", &[]);
        let cases = [
            (serve(Vec::new(), Serves::Nothing), GONE),
            (serve(Vec::new(), Serves::Elsewhere), ELSEWHERE),
            (nowhere(), UNREACHABLE),
        ];
        for (url, said) in cases {
            let plan = plan_for(url.clone(), &content, "1.0.0.1");
            assert_eq!(install(&home, &plan).unwrap_err(), Failed::Said(said.into()), "{url}");
            assert_eq!(left(&home), vec![LOCK.to_string()]);
        }
        assert!(GONE.contains("Update Octet and try again"));
        let full = io::Error::from(io::ErrorKind::StorageFull);
        let said = disk(Path::new("x"), 470_000_000, &full).to_string();
        assert!(said.starts_with("There is not enough free space"), "{said}");
        assert!(said.contains("about 706 MB"), "{said}");
        #[cfg(windows)]
        assert!(super::full(&io::Error::from_raw_os_error(112)));
        #[cfg(unix)]
        assert!(super::full(&io::Error::from_raw_os_error(28)));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn remove_takes_only_the_downloaded_browser() {
        let home = home();
        assert!(!uninstall(&home).unwrap(), "nothing to remove is fine");
        let content = browser_zip("1.0.0.1", &[]);
        install(&home, &plan_for(serve(content.clone(), Serves::Everything), &content, "1.0.0.1")).unwrap();
        let folder = download_folder(&home);
        for keep in ["profile", "kept/project", "downloads", "shots"] {
            std::fs::create_dir_all(folder.join(keep)).unwrap();
        }
        assert!(uninstall(&home).unwrap());
        assert!(installed(&home).is_none());
        assert_eq!(
            left(&home),
            vec![LOCK.to_string(), "downloads".into(), "kept".into(), "profile".into(), "shots".into()]
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn the_pinned_version_has_an_archive_for_each_kind_of_computer() {
        for platform in ["win64", "linux64", "linux-arm64"] {
            let pinned = PINNED.iter().find(|pinned| pinned.platform == platform).unwrap();
            assert_eq!(pinned.sha256.len(), 64);
            assert!(pinned.sha256.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
            assert!(pinned.bytes > 100_000_000 && pinned.unpacked > pinned.bytes);
        }
        assert_eq!(
            address("linux-arm64"),
            "https://storage.googleapis.com/chrome-for-testing-public/158.0.8127.36/linux-arm64/chrome-linux-arm64.zip"
        );
        assert_eq!(program_in("win64"), Path::new("chrome-win64").join("chrome.exe"));
        assert_eq!(program_in("linux-arm64"), Path::new("chrome-linux-arm64").join("chrome"));
        if cfg!(all(windows, target_arch = "x86_64")) {
            assert_eq!(pinned().map(|pinned| pinned.platform), Some("win64"));
        }
    }

    #[test]
    fn versions_are_compared_by_their_numbers() {
        assert!(newer("158.0.8127.36", "157.0.9999.1"));
        assert!(newer("158.0.8127.36", "158.0.8127.9"));
        assert!(!newer("158.0.8127.36", "158.0.8127.36"));
        assert!(!newer("157.1", "158"));
        assert!(newer("1", ""), "an unknown version is older than any");
    }
}
