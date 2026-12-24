//! Antigravity's limits, read from its own status line (stage 12).
//!
//! Over ACP Antigravity says only its plan's name. Its interactive program
//! says more to a status line of the user's choosing: started with
//! `agy --settings <file>` naming `{"statusLine": {"type": "command",
//! "command": …}}` (settings "for this session only, never saved", as its
//! help says), it runs that command and hands it a JSON text on its input
//! with the signed-in address, the plan, and the `quota` buckets
//! (`gemini-5h`, `gemini-weekly`, `3p-5h`, `3p-weekly`, each with
//! `remaining_fraction` and `reset_time`). Cloudroom reads them so on unix;
//! Octet does the same on every system, with the pseudo-terminal its own
//! terminals use (ConPTY on Windows).
//!
//! What a check does, and never does:
//! - the program is started for nothing else, in an empty folder of Octet's
//!   own (`<home>/tmp/agyq-XXXXXXXX`, also its temporary folder), behind a
//!   pseudo-terminal nobody sees; nothing is typed into it and no question
//!   it asks is answered (1.5.17 asks whether to trust the folder and runs
//!   the status line all the same);
//! - the command it runs is Octet's own program (`octet __status-line
//!   <file>`), which writes what it is handed into `status.json` in that
//!   folder; no shell syntax, no redirect;
//! - only the buckets and their reset times are taken; the address, the
//!   plan and everything else in the text are never kept, logged or passed
//!   on, and the file is removed once read;
//! - the program is ended with everything it started as soon as the
//!   buckets are there, when the time is up, and when the ask is dropped
//!   (on Windows also by a job object that goes with the engine);
//! - no message goes to a model, no login, token or file of Antigravity's
//!   is read, and no web address is called by Octet.
//!
//! Tried with the real 1.5.17 on Windows on 2026-12-02 (stage 12, task G3):
//! the file came after 0.5 s, its buckets after 2.1 s; no session was added
//! to the program's history. A command with a quote in it is never run by
//! 1.5.17 on Windows (it hands the command to `cmd /c` quoted as one
//! argument), so the command holds no quotes and no spaces: a path with a
//! space goes by its short (8.3) name, and one that has none is not used.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use chrono::{DateTime, Utc};
use octet_core::model::RateWindow;
use octet_core::paths::Paths;
use serde_json::Value;

use crate::acp::temp::OwnTemp;
use crate::process::{find_program, EndsTree, Program};
use crate::provider::ANTIGRAVITY;

/// The hidden command of Octet's own program that the status line runs.
pub const COMMAND: &str = "__status-line";
/// The file it writes, in the check's own folder.
pub const FILE: &str = "status.json";
/// The start of the name of a check's folder in `<home>/tmp`.
pub const FOLDER_PREFIX: &str = "agyq";
/// The longest a check waits for the buckets, its start included (the
/// engine gives the whole ask 20 s).
const WAIT: Duration = Duration::from_secs(19);
/// The most of a status text that is taken.
const MOST: u64 = 1024 * 1024;
/// The buckets, in the order they are shown, with their windows' names.
const BUCKETS: [(&str, &str); 4] = [
    ("gemini-5h", "5 hour"),
    ("gemini-weekly", "weekly"),
    ("3p-5h", "5 hour (other models)"),
    ("3p-weekly", "weekly (other models)"),
];

// ───────────────────────── whether the program has it ─────────────────────────

/// How this Antigravity program reports its limits without a thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Method {
    /// `agy usage --json` (agy 1.5.22+).
    Official,
    /// `agy --settings <file>` status line (older agy 1.5.17–1.5.21).
    StatusLine,
    /// Neither is supported.
    None,
}

impl Method {
    fn offered(self) -> bool {
        !matches!(self, Self::None)
    }
}

/// What `agy usage --help` and `agy --help` said for one program file.
#[derive(Clone)]
struct Known {
    /// The program file, with its time of change; `None`: not found.
    file: Option<(PathBuf, Option<SystemTime>)>,
    method: Method,
    /// When a "could not tell" is to be asked again.
    until: Option<Instant>,
}

static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
static LEARNING: AtomicBool = AtomicBool::new(false);
/// How long "not found" or "could not tell" is believed.
const ASK_AGAIN: Duration = Duration::from_secs(60);

/// The learned method for the installed Antigravity; `None` when not known
/// yet (never asked, program file changed since, or a "could not tell" ran out).
fn learned_method() -> Option<Method> {
    let known = KNOWN.lock().ok()?.clone()?;
    if known.until.is_some_and(|until| Instant::now() >= until) {
        return None;
    }
    match &known.file {
        None => Some(Method::None),
        Some((file, changed)) => {
            let now = std::fs::metadata(file).and_then(|meta| meta.modified()).ok();
            (now.is_some() && now == *changed).then_some(known.method)
        }
    }
}

/// Whether the installed Antigravity can report its limits without a thread
/// (`agy usage --json` or `--settings`), as last learned; `None` when that is
/// not known (never asked, its program file changed since, or a "could not
/// tell" ran out): [`learn`] it. Never starts anything.
pub fn offered() -> Option<bool> {
    learned_method().map(Method::offered)
}

/// Whether this caller is the one to [`learn`] now (no one else is).
pub fn start_learning() -> bool {
    !LEARNING.swap(true, Ordering::SeqCst)
}

/// Run a short `agy` subcommand in `temp_dir()` with scrubbed env, stdin null,
/// owned by [`ShortRun`] so it is never cut off prematurely.
async fn run_short(
    program: &Program,
    args: &[&str],
    limit: Duration,
) -> Option<(std::process::ExitStatus, Vec<u8>, Vec<u8>)> {
    use tokio::io::AsyncReadExt;

    let mut cmd = program.command();
    cmd.current_dir(std::env::temp_dir())
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    crate::process::provider_env(&mut cmd, &ANTIGRAVITY);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut run = crate::process::ShortRun::new(cmd.spawn().ok()?);
    let (Some(stdout), Some(stderr)) = (run.child().stdout.take(), run.child().stderr.take()) else {
        run.end().await;
        return None;
    };
    let asked = async {
        let read_out = async {
            let mut bytes = Vec::new();
            let _ = stdout.take(MOST).read_to_end(&mut bytes).await;
            bytes
        };
        let read_err = async {
            let mut bytes = Vec::new();
            let _ = stderr.take(MOST).read_to_end(&mut bytes).await;
            bytes
        };
        let (out, err, status) = tokio::join!(read_out, read_err, run.child().wait());
        status.map(|status| (status, out, err))
    };
    match tokio::time::timeout(limit, asked).await {
        Ok(Ok(done)) => {
            run.end().await;
            Some(done)
        }
        Ok(Err(_)) => {
            run.end().await;
            None
        }
        // Timed out: drop `run` so a background task gives it `given_up_grace`.
        Err(_) => None,
    }
}

/// Probe `agy --help` for `--settings`.
async fn probe_settings(program: &Program) -> Option<bool> {
    let (_status, out, err) = run_short(program, &["--help"], Duration::from_secs(15)).await?;
    let said = format!("{}{}", String::from_utf8_lossy(&out), String::from_utf8_lossy(&err));
    Some(lists_flag(&said, "--settings"))
}

/// Ask the installed Antigravity how it reports usage (`agy usage --help`
/// for `--json`, else `agy --help` for `--settings`) and remember the method.
/// Call after [`start_learning`] said yes.
pub async fn learn() -> bool {
    struct Done;
    impl Drop for Done {
        fn drop(&mut self) {
            LEARNING.store(false, Ordering::SeqCst);
        }
    }
    let _done = Done;
    let remember = |known: Known| {
        let offered = known.method.offered();
        if let Ok(mut slot) = KNOWN.lock() {
            *slot = Some(known);
        }
        offered
    };
    let later = || Some(Instant::now() + ASK_AGAIN);
    let Ok(program) = find_program(&ANTIGRAVITY) else {
        return remember(Known { file: None, method: Method::None, until: later() });
    };
    let file = program.prefix_args.first().map(PathBuf::from).unwrap_or_else(|| program.exe.clone());
    let changed = std::fs::metadata(&file).and_then(|meta| meta.modified()).ok();
    if let Some((status, out, err)) = run_short(&program, &["usage", "--help"], Duration::from_secs(15)).await
    {
        let said = format!("{}{}", String::from_utf8_lossy(&out), String::from_utf8_lossy(&err));
        if status.success() && lists_flag(&said, "--json") {
            return remember(Known { file: Some((file, changed)), method: Method::Official, until: None });
        }
    }
    match probe_settings(&program).await {
        Some(true) => {
            remember(Known { file: Some((file, changed)), method: Method::StatusLine, until: None })
        }
        Some(false) => remember(Known { file: Some((file, changed)), method: Method::None, until: None }),
        None => remember(Known { file: Some((file, changed)), method: Method::None, until: later() }),
    }
}

/// Whether a help text lists `flag` as a flag of its own.
fn lists_flag(help: &str, flag: &str) -> bool {
    help.split(|c: char| c.is_whitespace() || matches!(c, ',' | '=' | '[' | ']')).any(|word| word == flag)
}

/// Whether a help text lists `--settings` as a flag of its own.
#[cfg(test)]
fn lists_settings(help: &str) -> bool {
    lists_flag(help, "--settings")
}

// ───────────────────────── the status text ─────────────────────────

/// The windows of a status text: one per bucket that has figures, in
/// [`BUCKETS`]' order. `None` when it carries no usable buckets (not yet, or
/// never — e.g. an early tick with `"quota": {}` before real numbers arrive).
/// Only `remaining_fraction` and `reset_time` of each bucket are read.
pub fn windows(status: &Value) -> Option<Vec<RateWindow>> {
    let quota = status.get("quota")?.as_object()?;
    let windows: Vec<RateWindow> = BUCKETS
        .iter()
        .filter_map(|(key, name)| {
            let bucket = quota.get(*key)?;
            bucket_window(bucket, (*name).to_string())
        })
        .collect();
    (!windows.is_empty()).then_some(windows)
}

/// Parse one quota bucket into a [`RateWindow`].
fn bucket_window(bucket: &Value, name: String) -> Option<RateWindow> {
    if bucket.get("disabled").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let left = bucket.get("remaining_fraction")?.as_f64().filter(|left| left.is_finite())?;
    let used = (1.0 - left.clamp(0.0, 1.0)) * 100.0;
    Some(RateWindow {
        name,
        used_percent: Some((used * 10_000.0).round() / 10_000.0),
        resets_at: bucket.get("reset_time").and_then(Value::as_str).and_then(reset_time),
    })
}

/// Outcome of parsing `agy usage --json` output.
#[derive(Clone, Debug, PartialEq)]
pub enum UsageJsonOutcome {
    /// One or more usable quota windows were returned.
    Windows(Vec<RateWindow>),
    /// `status == "SUCCESS"` with a `groups` array that produced zero usable
    /// buckets (e.g. Google Workspace accounts returning `groups: []` or
    /// `buckets: []`).
    EmptySuccess,
    /// Non-success status, missing `command.data.groups`, or malformed shape.
    Invalid,
}

/// Parse the JSON output of `agy usage --json` (agy 1.5.22+):
/// requires `status == "SUCCESS"` (case-insensitive) and `command.data.groups`.
/// Known bucket IDs come first in Octet's canonical [`BUCKETS`] order,
/// followed by any extra unknown buckets using `"{group_name} · {window_or_name}"`.
pub fn parse_usage_json(value: &Value) -> UsageJsonOutcome {
    let Some(status) = value.get("status").and_then(Value::as_str) else {
        return UsageJsonOutcome::Invalid;
    };
    if !status.eq_ignore_ascii_case("SUCCESS") {
        return UsageJsonOutcome::Invalid;
    }
    let Some(groups) = value
        .get("command")
        .and_then(|c| c.get("data"))
        .and_then(|d| d.get("groups"))
        .and_then(Value::as_array)
    else {
        return UsageJsonOutcome::Invalid;
    };
    let mut known: [Option<RateWindow>; 4] = [None, None, None, None];
    let mut extra: Vec<RateWindow> = Vec::new();
    for group in groups {
        let group_name = group.get("name").and_then(Value::as_str).map(str::trim).unwrap_or("");
        let Some(buckets) = group.get("buckets").and_then(Value::as_array) else { continue };
        for bucket in buckets {
            let id = bucket.get("id").and_then(Value::as_str).map(str::trim).unwrap_or("");
            if let Some(pos) = BUCKETS.iter().position(|(key, _)| *key == id) {
                if known[pos].is_none() {
                    known[pos] = bucket_window(bucket, BUCKETS[pos].1.to_string());
                }
            } else {
                let window_or_name = bucket
                    .get("window")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        bucket.get("name").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
                    })
                    .or_else(|| (!id.is_empty()).then_some(id));
                let label = match (group_name.is_empty(), window_or_name) {
                    (false, Some(label)) => format!("{group_name} · {label}"),
                    (true, Some(label)) => label.to_string(),
                    (false, None) => group_name.to_string(),
                    (true, None) => continue,
                };
                if let Some(window) = bucket_window(bucket, label) {
                    extra.push(window);
                }
            }
        }
    }
    let mut windows: Vec<RateWindow> = known.into_iter().flatten().collect();
    windows.extend(extra);
    if windows.is_empty() {
        UsageJsonOutcome::EmptySuccess
    } else {
        UsageJsonOutcome::Windows(windows)
    }
}

/// Parse the JSON output of `agy usage --json` into windows.
/// Returns `None` if zero usable windows were produced or the JSON was invalid.
pub fn usage_json_windows(value: &Value) -> Option<Vec<RateWindow>> {
    match parse_usage_json(value) {
        UsageJsonOutcome::Windows(windows) => Some(windows),
        UsageJsonOutcome::EmptySuccess | UsageJsonOutcome::Invalid => None,
    }
}

/// Whether `agy usage --json` stderr/stdout says nobody is signed in.
fn says_signed_out(text: &str) -> bool {
    let lower = text.to_lowercase();
    ["please sign in", "not signed in", "unauthenticated"].iter().any(|needle| lower.contains(needle))
}

/// Read the limits of the Antigravity signed in on this computer: uses the
/// official `agy usage --json` when supported (agy 1.5.22+), falling back to
/// the PTY `--settings` status line only for older `agy`.
pub async fn read_reading(paths: &Paths) -> Option<crate::usage_check::Reading> {
    let method = match learned_method() {
        Some(method) => method,
        None => {
            learn().await;
            learned_method().unwrap_or(Method::None)
        }
    };
    match method {
        Method::Official => {
            let program = find_program(&ANTIGRAVITY).ok()?;
            let (status, out, err) =
                run_short(&program, &["usage", "--json"], Duration::from_secs(20)).await?;
            if status.success() {
                let value: Value = serde_json::from_slice(&out).ok()?;
                return match parse_usage_json(&value) {
                    UsageJsonOutcome::Windows(windows) => {
                        Some(crate::usage_check::Reading::UsageWindows { windows })
                    }
                    UsageJsonOutcome::EmptySuccess => {
                        Some(crate::usage_check::Reading::UsageWindows { windows: Vec::new() })
                    }
                    UsageJsonOutcome::Invalid => None,
                };
            }
            let combined = format!("{}\n{}", String::from_utf8_lossy(&err), String::from_utf8_lossy(&out));
            if says_signed_out(&combined) {
                return Some(crate::usage_check::Reading::SignedOut);
            }
            if combined.to_lowercase().contains("unexpected argument \"usage\"")
                && probe_settings(&program).await == Some(true)
            {
                let file =
                    program.prefix_args.first().map(PathBuf::from).unwrap_or_else(|| program.exe.clone());
                let changed = std::fs::metadata(&file).and_then(|meta| meta.modified()).ok();
                if let Ok(mut slot) = KNOWN.lock() {
                    *slot =
                        Some(Known { file: Some((file, changed)), method: Method::StatusLine, until: None });
                }
                return read(paths)
                    .await
                    .map(|windows| crate::usage_check::Reading::UsageWindows { windows });
            }
            None
        }
        Method::StatusLine => {
            read(paths).await.map(|windows| crate::usage_check::Reading::UsageWindows { windows })
        }
        Method::None => None,
    }
}

/// A bucket's reset time; `None` when it cannot be read or is the empty
/// time (1.5.17 says `1970-01-01T00:00:00Z` for a bucket not started).
fn reset_time(text: &str) -> Option<DateTime<Utc>> {
    let at = DateTime::parse_from_rfc3339(text.trim()).ok()?.with_timezone(&Utc);
    (at.timestamp() > 86_400).then_some(at)
}

// ───────────────────────── the command it runs ─────────────────────────

/// What the hidden `octet __status-line <file>` does: take what the status
/// line is handed (at most 1 MiB) into `file`, whole (written beside it and
/// moved in place). Only a `status.json` in a check's own folder is ever
/// written; anything else is refused.
pub fn take(file: &Path, input: impl Read) -> std::io::Result<()> {
    let prefix = format!("{FOLDER_PREFIX}-");
    let ours =
        file.file_name().and_then(|name| name.to_str()).is_some_and(|name| {
            if cfg!(windows) {
                name.eq_ignore_ascii_case(FILE)
            } else {
                name == FILE
            }
        }) && file.parent().and_then(Path::file_name).and_then(|name| name.to_str()).is_some_and(|name| {
            if cfg!(windows) {
                name.to_ascii_lowercase().starts_with(&prefix)
            } else {
                name.starts_with(&prefix)
            }
        });
    if !ours {
        return Err(std::io::Error::other("not a status file of Octet's"));
    }
    let mut text = Vec::new();
    input.take(MOST).read_to_end(&mut text)?;
    let part = file.with_extension("part");
    std::fs::File::create(&part)?.write_all(&text)?;
    std::fs::rename(&part, file)
}

/// The command line the status line runs: Octet's program, the hidden
/// command, the file. `None` when it cannot be written without quotes on
/// Windows (see the module's notes).
fn command_line(octet: &Path, folder: &Path) -> Option<String> {
    #[cfg(windows)]
    {
        let octet = plain(octet)?;
        let folder = plain(folder)?;
        Some(format!("{octet} {COMMAND} {folder}\\{FILE}"))
    }
    #[cfg(not(windows))]
    {
        let file = folder.join(FILE);
        Some(format!(
            "{} {COMMAND} {}",
            sh_quoted(&octet.to_string_lossy()),
            sh_quoted(&file.to_string_lossy())
        ))
    }
}

/// A path that `cmd /c` takes as it is: itself, else its short name.
#[cfg(windows)]
fn plain(path: &Path) -> Option<String> {
    let text = path.to_string_lossy().into_owned();
    if is_plain(&text) {
        return Some(text);
    }
    short_name(path).filter(|short| is_plain(short))
}

/// Letters, digits and `\ / : . _ - ~` only: nothing `cmd` reads as more.
#[cfg(any(windows, test))]
fn is_plain(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || "\\/:._-~".contains(c))
}

#[cfg(windows)]
fn short_name(path: &Path) -> Option<String> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    extern "system" {
        fn GetShortPathNameW(long: *const u16, short: *mut u16, length: u32) -> u32;
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut buffer = vec![0u16; 1024];
    // SAFETY: `wide` ends with a zero; the buffer's true length is given.
    let length = unsafe { GetShortPathNameW(wide.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32) };
    if length == 0 || length as usize >= buffer.len() {
        return None;
    }
    Some(std::ffi::OsString::from_wide(&buffer[..length as usize]).to_string_lossy().into_owned())
}

#[cfg(any(not(windows), test))]
fn sh_quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

// ───────────────────────── a check ─────────────────────────

/// Read the limits of the Antigravity signed in on this computer from its
/// status line: the windows, or `None` (no program, no status line, no
/// buckets in time, nothing that could be read). Dropping the future ends
/// the program and everything it started.
pub async fn read(paths: &Paths) -> Option<Vec<RateWindow>> {
    let program = find_program(&ANTIGRAVITY).ok()?;
    let octet = octet_core::proc::current_binary(paths);
    let root = paths.program_temp_dir();
    let stop = Arc::new(AtomicBool::new(false));
    // A dropped ask stops the waiting at once; what was started is ended there.
    struct StopOnDrop(Arc<AtomicBool>);
    impl Drop for StopOnDrop {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let _stop = StopOnDrop(stop.clone());
    tokio::task::spawn_blocking(move || read_now(&program, &octet, &root, wait(), &stop)).await.ok().flatten()
}

/// How long a check waits; a debug build reads `OCTET_AGY_STATUS_WAIT_MS`
/// (the tests make it short).
fn wait() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(ms) = std::env::var("OCTET_AGY_STATUS_WAIT_MS").ok().and_then(|ms| ms.parse().ok()) {
        return Duration::from_millis(ms);
    }
    WAIT
}

/// Create the check's scratch folder and its `statusLine` command line.
/// On Windows, if `root` cannot be represented as a plain `cmd /c` path (e.g.
/// a non-ASCII user profile folder on a volume with 8.3 short names disabled),
/// falls back to `std::env::temp_dir()`.
fn make_status_folder(octet: &Path, root: &Path) -> Option<(OwnTemp, String)> {
    if let Ok(folder) = OwnTemp::make(root, FOLDER_PREFIX) {
        if let Some(command) = command_line(octet, folder.path()) {
            return Some((folder, command));
        }
    }
    #[cfg(windows)]
    {
        let fallback_root = std::env::temp_dir();
        if fallback_root != root {
            if let Ok(folder) = OwnTemp::make(&fallback_root, FOLDER_PREFIX) {
                if let Some(command) = command_line(octet, folder.path()) {
                    return Some((folder, command));
                }
            }
        }
    }
    None
}

fn read_now(
    program: &Program,
    octet: &Path,
    root: &Path,
    wait: Duration,
    stop: &AtomicBool,
) -> Option<Vec<RateWindow>> {
    use portable_pty::{native_pty_system, CommandBuilder, PtySize};

    let started = Instant::now();
    let (folder, command) = make_status_folder(octet, root)?;
    let status = folder.path().join(FILE);
    let work = folder.path().join("w");
    std::fs::create_dir(&work).ok()?;
    let settings = folder.path().join("settings.json");
    let text = serde_json::json!({ "statusLine": { "type": "command", "command": command } });
    std::fs::write(&settings, text.to_string()).ok()?;

    let pty =
        native_pty_system().openpty(PtySize { rows: 30, cols: 120, pixel_width: 0, pixel_height: 0 }).ok()?;
    let mut cmd = CommandBuilder::new(&program.exe);
    cmd.args(&program.prefix_args);
    cmd.arg("--settings");
    cmd.arg(settings.as_os_str());
    cmd.cwd(&work);
    // The scrub every vendor program gets, Antigravity's own, and no key
    // Octet was given.
    for (name, _) in std::env::vars_os() {
        let text = name.to_string_lossy();
        if ANTIGRAVITY.removes(&text) || text.to_uppercase().starts_with("OCTET_API_KEY_") {
            cmd.env_remove(&name);
        }
    }
    for name in crate::process::leaked_vars() {
        cmd.env_remove(name);
    }
    for name in ANTIGRAVITY.env_remove {
        cmd.env_remove(name);
    }
    for (name, value) in ANTIGRAVITY.env {
        cmd.env(name, value);
    }
    // Its temporary files go into the check's folder, and with it.
    if cfg!(windows) {
        cmd.env("TEMP", folder.path());
        cmd.env("TMP", folder.path());
    } else {
        cmd.env("TMPDIR", folder.path());
        cmd.env("TERM", "xterm-256color");
    }
    let mut child = pty.slave.spawn_command(cmd).ok()?;
    let pid = child.process_id();
    let ends = EndsTree::new(pid);
    #[cfg(windows)]
    let tied = child.as_raw_handle().and_then(job::Job::holding);
    drop(pty.slave);
    let mut killer = child.clone_killer();
    let mut writer = pty.master.take_writer().ok();
    let printed = pty.master.try_clone_reader().ok().map(|mut reader| {
        let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
        // Read to the end whoever listens: a pseudo-terminal that is not read
        // may keep the program, and its closing, waiting.
        std::thread::spawn(move || {
            let mut buffer = [0u8; 8192];
            while let Ok(read) = reader.read(&mut buffer) {
                if read == 0 {
                    break;
                }
                let _ = tx.send(buffer[..read].to_vec());
            }
        });
        rx
    });

    // Windows asks a new terminal where its cursor is before the program
    // starts (as Octet's terminals answer it); nothing else is ever typed.
    let mut asked = cfg!(windows);
    let mut said = None;
    while started.elapsed() < wait && !stop.load(Ordering::SeqCst) {
        if let Some(printed) = &printed {
            while let Ok(bytes) = printed.try_recv() {
                if asked && bytes.windows(4).any(|piece| piece == b"\x1b[6n") {
                    asked = false;
                    if let Some(writer) = writer.as_mut() {
                        let _ = writer.write_all(b"\x1b[1;1R").and_then(|()| writer.flush());
                    }
                }
            }
        }
        if let Some(found) = read_file(&status) {
            said = Some(found);
            break;
        }
        if !matches!(child.try_wait(), Ok(None)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    // Ended with everything it started (its status line among them).
    if let Some(pid) = pid {
        crate::process::kill_tree_now(pid);
    }
    let _ = killer.kill();
    let until = Instant::now() + Duration::from_secs(3);
    while matches!(child.try_wait(), Ok(None)) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    ends.ended();
    #[cfg(windows)]
    drop(tied);
    let _ = std::fs::remove_file(&status);
    drop(writer);
    drop(pty.master);
    drop(folder);
    said.filter(|windows| !windows.is_empty())
}

/// The windows in the status file, once it holds the buckets.
fn read_file(file: &Path) -> Option<Vec<RateWindow>> {
    let mut text = Vec::new();
    std::fs::File::open(file).ok()?.take(MOST).read_to_end(&mut text).ok()?;
    let status: Value = serde_json::from_slice(&text).ok()?;
    windows(&status)
}

#[cfg(windows)]
mod job {
    //! A job object that ends the program and all it started when it is
    //! closed: at the end of a check, or by the system when the engine
    //! ends, however it ends.
    use std::ffi::c_void;

    pub struct Job(*mut c_void);

    // SAFETY: a job handle may be used and closed from any thread.
    unsafe impl Send for Job {}

    #[repr(C)]
    #[derive(Default)]
    struct BasicLimits {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }
    #[repr(C)]
    #[derive(Default)]
    struct ExtendedLimits {
        basic: BasicLimits,
        io_counters: [u64; 6],
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }
    extern "system" {
        fn CreateJobObjectW(attributes: *mut c_void, name: *const u16) -> *mut c_void;
        fn SetInformationJobObject(job: *mut c_void, class: i32, info: *const c_void, size: u32) -> i32;
        fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    const EXTENDED_LIMIT_INFORMATION: i32 = 9;
    const KILL_ON_JOB_CLOSE: u32 = 0x2000;

    impl Job {
        /// A job holding this process; `None` when the system refused.
        pub fn holding(process: std::os::windows::io::RawHandle) -> Option<Self> {
            let limits = ExtendedLimits {
                basic: BasicLimits { limit_flags: KILL_ON_JOB_CLOSE, ..Default::default() },
                ..Default::default()
            };
            // SAFETY: plain Win32 calls with the structure they expect, at
            // its true size; `process` is the live child's handle.
            unsafe {
                let job = CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
                if job.is_null() {
                    return None;
                }
                let job = Job(job);
                let size = std::mem::size_of::<ExtendedLimits>() as u32;
                let set = SetInformationJobObject(
                    job.0,
                    EXTENDED_LIMIT_INFORMATION,
                    (&raw const limits).cast(),
                    size,
                );
                (set != 0 && AssignProcessToJobObject(job.0, process.cast()) != 0).then_some(job)
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: the handle is this job's own, closed once.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A status text as 1.5.17 hands it (shortened), with an address and ids.
    fn real_like() -> Value {
        json!({
            "agent_state": "initializing",
            "conversation_id": "c-1", "session_id": "s-1",
            "email": "someone@example.com",
            "plan_tier": "Google AI Pro",
            "transcript_path": "/somewhere/c-1.jsonl",
            "quota": {
                "3p-5h": { "remaining_fraction": 1, "reset_in_seconds": 0, "reset_time": "1970-01-01T00:00:00Z" },
                "3p-weekly": { "remaining_fraction": 1, "reset_in_seconds": 93885, "reset_time": "2026-12-03T21:36:56Z" },
                "gemini-5h": { "remaining_fraction": 0.978945, "reset_in_seconds": 2985, "reset_time": "2026-12-02T20:21:56Z" },
                "gemini-weekly": { "remaining_fraction": 0.99473625, "reset_in_seconds": 589785, "reset_time": "2026-12-09T15:21:56Z" }
            },
            "version": "1.5.17"
        })
    }

    fn at(text: &str) -> Option<DateTime<Utc>> {
        Some(DateTime::parse_from_rfc3339(text).unwrap().with_timezone(&Utc))
    }

    #[test]
    fn all_four_buckets_become_windows_in_order() {
        let windows = windows(&real_like()).unwrap();
        let names: Vec<&str> = windows.iter().map(|window| window.name.as_str()).collect();
        assert_eq!(names, ["5 hour", "weekly", "5 hour (other models)", "weekly (other models)"]);
        assert_eq!(windows[0].used_percent, Some(2.1055));
        assert_eq!(windows[0].resets_at, at("2026-12-02T20:21:56Z"));
        assert_eq!(windows[1].used_percent, Some(0.5264));
        assert_eq!(windows[1].resets_at, at("2026-12-09T15:21:56Z"));
        // Not started: nothing used, no reset time (the empty time).
        assert_eq!(windows[2].used_percent, Some(0.0));
        assert_eq!(windows[2].resets_at, None);
        assert_eq!(windows[3].resets_at, at("2026-12-03T21:36:56Z"));
    }

    #[test]
    fn a_bucket_without_figures_is_left_out_and_odd_figures_are_held_in() {
        let status = json!({ "quota": {
            "gemini-5h": { "reset_time": "2026-12-02T20:21:56Z" },
            "gemini-weekly": { "remaining_fraction": -0.5, "reset_time": "not a time" },
            "3p-5h": { "remaining_fraction": 1.7, "reset_time": "2026-12-02T20:21:56Z" },
            "3p-weekly": { "remaining_fraction": 0.2, "disabled": true },
            "something-new": { "remaining_fraction": 0.1 }
        }});
        let windows = windows(&status).unwrap();
        assert_eq!(
            windows,
            [
                RateWindow { name: "weekly".into(), used_percent: Some(100.0), resets_at: None },
                RateWindow {
                    name: "5 hour (other models)".into(),
                    used_percent: Some(0.0),
                    resets_at: at("2026-12-02T20:21:56Z")
                },
            ]
        );
        let text = json!({ "quota": { "gemini-5h": { "remaining_fraction": "half" } } });
        assert_eq!(super::windows(&text), None);
    }

    #[test]
    fn empty_quota_object_is_no_reading() {
        // Early status-line tick before real quota numbers arrive (~2s after email).
        assert_eq!(windows(&json!({ "email": "a@b.c", "quota": {} })), None);
        assert_eq!(
            windows(&json!({ "quota": { "gemini-5h": { "remaining_fraction": 0.5, "disabled": true } } })),
            None
        );
    }

    #[test]
    fn no_quota_is_no_reading() {
        assert_eq!(windows(&json!({ "email": "someone@example.com", "agent_state": "initializing" })), None);
        assert_eq!(windows(&json!({ "quota": null })), None);
        assert_eq!(windows(&json!([])), None);
    }

    #[test]
    fn the_address_never_reaches_what_is_kept() {
        let windows = windows(&real_like()).unwrap();
        let event = octet_core::event::EventKind::UsageWindows { windows: windows.clone() };
        let shown = format!("{} {:?} {:?}", serde_json::to_string(&event).unwrap(), event, windows);
        for secret in ["someone@example.com", "Google AI Pro", "c-1", "s-1", "somewhere"] {
            assert!(!shown.contains(secret), "{secret} in {shown}");
        }
    }

    #[test]
    fn the_help_says_whether_it_takes_settings_for_one_session() {
        // `agy --help` of 1.5.17 (shortened).
        let help =
            "Usage of agy.exe:\n  --sandbox   Run in a sandbox\n  --settings   Settings for this session \
                    only, never saved: a JSON object of settings.json keys, inline or as a file path\n";
        assert!(lists_settings(help));
        assert!(!lists_settings("Usage of agy.exe:\n  --settings-file   x\n  --sandbox  y\n"));
        assert!(!lists_settings(""));
        assert!(lists_flag("Usage: agy usage [OPTIONS]\n  --json  Output as JSON\n", "--json"));
        assert!(!lists_flag("Usage: agy usage [OPTIONS]\n  --jsonl  x\n", "--json"));
    }

    #[test]
    fn usage_json_parses_official_schema_and_keeps_extra_buckets() {
        let payload = json!({
            "status": "SUCCESS",
            "command": {
                "name": "usage",
                "data": {
                    "groups": [
                        {
                            "name": "Claude and GPT models",
                            "buckets": [
                                { "id": "3p-5h", "window": "5h", "remaining_fraction": 1.0, "reset_time": "1970-01-01T00:00:00Z" },
                                { "id": "3p-weekly", "window": "weekly", "remaining_fraction": 0.8, "reset_time": "2030-01-07T00:00:00Z" }
                            ]
                        },
                        {
                            "name": "Gemini Models",
                            "buckets": [
                                { "id": "gemini-5h", "name": "Five Hour Limit Remaining", "window": "5h", "remaining_fraction": 0.75, "reset_time": "2030-01-01T05:00:00Z" },
                                { "id": "gemini-weekly", "name": "Weekly Limit Remaining", "window": "weekly", "remaining_fraction": 0.5, "reset_time": "2030-01-07T00:00:00Z" }
                            ]
                        },
                        {
                            "name": "Future Models",
                            "buckets": [
                                { "id": "future-daily", "name": "Daily Limit", "window": "daily", "remaining_fraction": 0.25, "reset_time": "2030-01-02T00:00:00Z" },
                                { "id": "future-disabled", "window": "5h", "remaining_fraction": 0.5, "disabled": true },
                                { "id": "future-missing", "window": "5h" }
                            ]
                        }
                    ]
                }
            }
        });
        let windows = usage_json_windows(&payload).expect("parsed windows");
        let names: Vec<&str> = windows.iter().map(|w| w.name.as_str()).collect();
        // Known buckets in canonical order, followed by extra unknown buckets.
        assert_eq!(
            names,
            ["5 hour", "weekly", "5 hour (other models)", "weekly (other models)", "Future Models · daily"]
        );
        assert_eq!(windows[0].used_percent, Some(25.0));
        assert_eq!(windows[0].resets_at, at("2030-01-01T05:00:00Z"));
        assert_eq!(windows[1].used_percent, Some(50.0));
        assert_eq!(windows[1].resets_at, at("2030-01-07T00:00:00Z"));
        // Epoch reset_time dropped.
        assert_eq!(windows[2].used_percent, Some(0.0));
        assert_eq!(windows[2].resets_at, None);
        assert_eq!(windows[3].used_percent, Some(20.0));
        assert_eq!(windows[3].resets_at, at("2030-01-07T00:00:00Z"));
        assert_eq!(windows[4].used_percent, Some(75.0));
        assert_eq!(windows[4].resets_at, at("2030-01-02T00:00:00Z"));
    }

    #[test]
    fn usage_json_rejects_malformed_failed_or_empty() {
        assert_eq!(usage_json_windows(&json!({})), None);
        assert_eq!(
            usage_json_windows(&json!({ "status": "ERROR", "command": { "data": { "groups": [] } } })),
            None
        );
        assert_eq!(
            usage_json_windows(&json!({ "status": "SUCCESS", "command": { "data": { "groups": [] } } })),
            None
        );
        assert_eq!(
            usage_json_windows(&json!({
                "status": "SUCCESS",
                "command": { "data": { "groups": [{ "name": "G", "buckets": [{ "id": "gemini-5h", "disabled": true, "remaining_fraction": 0.5 }] }] } }
            })),
            None
        );
    }

    #[test]
    fn only_a_status_file_of_a_checks_folder_is_written() {
        let root = std::env::temp_dir().join(format!("octet-agy-status-{}", std::process::id()));
        let folder = root.join("agyq-abcdefgh");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join(FILE);
        take(&file, &b"{\"quota\":{}}"[..]).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{\"quota\":{}}");
        // Written again whole, as the status line runs again.
        take(&file, &b"{}"[..]).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{}");
        assert!(!file.with_extension("part").exists());
        for refused in [folder.join("other.json"), root.join(FILE), root.join("elsewhere").join(FILE)] {
            assert!(take(&refused, &b"{}"[..]).is_err(), "{}", refused.display());
            assert!(!refused.exists());
        }
        #[cfg(windows)]
        {
            // Windows 8.3 short names uppercase both the folder and file name.
            let upper = root.join("AGYQ-1234~1");
            std::fs::create_dir_all(&upper).unwrap();
            let upper_file = upper.join("STATUS.JSON");
            take(&upper_file, &b"{\"quota\":{}}"[..]).unwrap();
            assert_eq!(std::fs::read_to_string(&upper_file).unwrap(), "{\"quota\":{}}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn make_status_folder_handles_non_ascii_root_on_windows() {
        let base = std::env::temp_dir().join(format!("octet-agy-nonascii-{}", octet_core::new_id()));
        let non_ascii_root = base.join("ユーザー名");
        std::fs::create_dir_all(&non_ascii_root).unwrap();
        let (folder, cmd) = make_status_folder(Path::new(r"C:\o\octet.exe"), &non_ascii_root)
            .expect("should succeed via 8.3 short name or temp_dir fallback");
        assert!(folder.path().is_dir());
        assert!(cmd.starts_with(r"C:\o\octet.exe __status-line "), "{cmd}");
        assert!(cmd.to_ascii_lowercase().ends_with(r"\status.json"), "{cmd}");
        let created = folder.path().to_path_buf();
        drop(folder);
        assert!(!created.exists(), "OwnTemp must clean up its folder on drop");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn the_command_line_holds_no_quotes_on_windows() {
        assert!(is_plain(r"C:\Users\sam\.octet\versions\1.5.0\octet.exe"));
        assert!(is_plain(r"C:\Users\SAMSMI~1\.octet\tmp\agyq-abcdefgh"));
        assert!(!is_plain(r"C:\Program Files\Octet\octet.exe"));
        assert!(!is_plain(r"C:\Users\a&b\x"));
        assert!(!is_plain(r"C:\Users\%PATH%\x"));
        assert!(!is_plain(""));
        assert_eq!(sh_quoted("/home/sam/it's here"), r"'/home/sam/it'\''s here'");
        #[cfg(windows)]
        {
            let line =
                command_line(Path::new(r"C:\o\octet.exe"), Path::new(r"C:\h\tmp\agyq-abcdefgh")).unwrap();
            assert_eq!(line, r"C:\o\octet.exe __status-line C:\h\tmp\agyq-abcdefgh\status.json");
            // A path with a space that has no short name cannot be said.
            assert_eq!(command_line(Path::new(r"C:\no such folder\octet.exe"), Path::new(r"C:\h")), None);
        }
        #[cfg(not(windows))]
        {
            let line =
                command_line(Path::new("/opt/my octet/octet"), Path::new("/home/sam/.octet/tmp/agyq-a"))
                    .unwrap();
            assert_eq!(line, "'/opt/my octet/octet' __status-line '/home/sam/.octet/tmp/agyq-a/status.json'");
        }
    }

    #[test]
    fn workspace_usage_json_with_empty_buckets_returns_empty_success() {
        let empty_buckets = json!({
            "status": "SUCCESS",
            "command": {
                "data": {
                    "groups": [
                        { "name": "Gemini", "buckets": [] }
                    ]
                }
            }
        });
        assert_eq!(parse_usage_json(&empty_buckets), UsageJsonOutcome::EmptySuccess);
        assert_eq!(usage_json_windows(&empty_buckets), None);

        let empty_groups = json!({
            "status": "success",
            "command": { "data": { "groups": [] } }
        });
        assert_eq!(parse_usage_json(&empty_groups), UsageJsonOutcome::EmptySuccess);

        let failed = json!({
            "status": "ERROR",
            "command": { "data": { "groups": [] } }
        });
        assert_eq!(parse_usage_json(&failed), UsageJsonOutcome::Invalid);

        let missing_groups = json!({ "status": "SUCCESS", "command": { "data": {} } });
        assert_eq!(parse_usage_json(&missing_groups), UsageJsonOutcome::Invalid);
    }
}
