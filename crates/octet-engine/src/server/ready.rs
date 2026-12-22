//! A thread's new copy of a project, made ready to work in.
//!
//! A copy holds what git keeps. Two things make it ready beyond that, both
//! the project's own choice:
//!
//! - **Files to bring**: what `.worktreeinclude` names and git does not
//!   keep (`.env`, `config/local.json`, …) is copied in from the project's
//!   folder (`octet_workspace::bring_ignored`).
//! - **A set-up command**: `.octet/copy.json` (`{"setup": "npm ci"}`), read
//!   from the commit the copy starts from and never from the folder, so
//!   that the AI cannot write the command that then runs. It runs only when
//!   the person allowed exactly that command for this project on this
//!   computer (`Settings::trusted_setup`, `octet settings allow-setup`),
//!   through the system's shell in the copy, with nothing of Octet's or the
//!   vendors' secrets in its surroundings, for ten minutes at most.
//!
//! What happened becomes lines of the thread: plain lines, and the set-up
//! command as one step that folds open on the end of its output. They are
//! handed to the thread's worker with the first message
//! (`RunnerCommand::Send::lines`), because only the worker writes the
//! thread's log.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use octet_core::event::EventKind;
use octet_core::model::Workspace;
use octet_core::proc::{own_group, stop_tree};
use octet_workspace as git;
use serde_json::json;

use super::hooks::shell;

/// Where a project keeps what a new copy of it runs.
pub(super) const COPY_FILE: &str = ".octet/copy.json";
/// How long a set-up command may run.
const SETUP_LIMIT: Duration = Duration::from_secs(600);
/// How much of its output the thread shows: the end of it.
const TAIL_BYTES: usize = 64 * 1024;
const TAIL_LINES: usize = 200;
/// The name the step has in the thread.
pub(super) const SETUP_STEP: &str = "Set-up command";

/// What making a copy ready needs to know, taken from the engine before the
/// work leaves its loop.
pub(super) struct Ready {
    /// The set-up commands the person allowed, by project.
    pub trusted: BTreeMap<PathBuf, String>,
    pub limit: Duration,
}

/// How long a set-up command (and a project's check command) may run: ten
/// minutes. (A test makes it short with `OCTET_SETUP_LIMIT_SECS`.)
pub(super) fn setup_limit() -> Duration {
    std::env::var("OCTET_SETUP_LIMIT_SECS")
        .ok()
        .and_then(|secs| secs.parse::<u64>().ok())
        .map_or(SETUP_LIMIT, Duration::from_secs)
}

/// Run a project's check command (`project_merge`) in `dir` as a set-up
/// command runs (the system's shell, the same scrub, `limit`): whether it
/// succeeded, and the last `most` characters of what it printed, with a
/// line saying why when it did not end by itself.
pub(super) fn run_check(dir: &Path, command: &str, limit: Duration, most: usize) -> (bool, String) {
    let ran = run_setup(dir, command, limit);
    let (ok, why) = match &ran.end {
        End::Done => (true, None),
        End::Failed(_) => (false, None),
        End::TimedOut => (false, Some(format!("It was stopped after {}.", duration_words(limit)))),
        End::NotStarted(why) => (false, Some(format!("It could not be started: {why}."))),
    };
    let mut said = ran.output;
    if let Some(why) = why {
        if !said.is_empty() {
            said.push('\n');
        }
        said.push_str(&why);
    }
    let count = said.chars().count();
    if count > most {
        said = said.chars().skip(count - most).collect();
    }
    (ok, said)
}

impl Ready {
    pub fn new(trusted: &BTreeMap<PathBuf, String>) -> Self {
        Ready { trusted: trusted.clone(), limit: setup_limit() }
    }

    /// Make `workspace` (a copy just made, or made again) ready: the lines
    /// the thread shows about it.
    pub fn make(&self, workspace: &Workspace) -> Vec<EventKind> {
        let mut lines = Vec::new();
        let info = |text: String| EventKind::Info { text };
        match git::bring_ignored(&workspace.repo, &workspace.root, git::BRING_LIMITS) {
            Ok(brought) => {
                if brought.files > 0 {
                    lines.push(info(format!(
                        "Brought {} into this thread's copy, as {} names.",
                        if brought.files == 1 {
                            "1 file".to_string()
                        } else {
                            format!("{} files", brought.files)
                        },
                        git::INCLUDE_FILE
                    )));
                }
                lines.extend(brought.left.into_iter().map(info));
            }
            Err(err) => lines.push(info(format!("No files were brought into this thread's copy: {err:#}"))),
        }
        let command = match read_setup(&workspace.repo, &workspace.base) {
            Ok(Some(command)) => command,
            Ok(None) => return lines,
            Err(err) => {
                lines.push(info(format!("{err:#}")));
                return lines;
            }
        };
        let project = workspace.repo.display().to_string();
        match allowed(&self.trusted, &workspace.repo) {
            Some(allowed) if *allowed == command => {}
            Some(_) => {
                lines.push(info(format!(
                    "This project's set-up command changed (to `{command}`, in {COPY_FILE}). It was not run, \
                     because it has not been allowed on this computer as it is now. To allow it: octet settings \
                     allow-setup \"{project}\""
                )));
                return lines;
            }
            None => {
                lines.push(info(format!(
                    "This project has a set-up command (`{command}`, in {COPY_FILE}). It was not run, because \
                     it has not been allowed on this computer yet. To allow it: octet settings allow-setup \
                     \"{project}\""
                )));
                return lines;
            }
        }
        let id = format!("octet-setup-{}", octet_core::new_id());
        lines.push(EventKind::ToolCall {
            id: id.clone(),
            name: SETUP_STEP.to_string(),
            input: json!({ "command": command }),
        });
        let ran = run_setup(&workspace.root, &command, self.limit);
        let (is_error, said) = match &ran.end {
            End::Done => (false, None),
            End::Failed(Some(code)) => (true, Some(format!("The set-up command failed (it ended with {code}). The message was sent all the same."))),
            End::Failed(None) => (true, Some("The set-up command failed. The message was sent all the same.".to_string())),
            End::TimedOut => (
                true,
                Some(format!(
                    "The set-up command was stopped after {}, before it had finished. The message was sent all \
                     the same.",
                    duration_words(self.limit)
                )),
            ),
            End::NotStarted(why) => {
                (true, Some(format!("The set-up command could not be started: {why}. The message was sent all the same.")))
            }
        };
        lines.push(EventKind::ToolResult { id, output: ran.output, is_error });
        lines.extend(said.map(info));
        lines
    }
}

/// `10 minutes`, `1 second`.
fn duration_words(limit: Duration) -> String {
    let secs = limit.as_secs();
    match secs {
        _ if secs >= 60 && secs.is_multiple_of(60) => {
            let minutes = secs / 60;
            format!("{minutes} {}", if minutes == 1 { "minute" } else { "minutes" })
        }
        1 => "1 second".to_string(),
        _ => format!("{secs} seconds"),
    }
}

/// The set-up command `.octet/copy.json` names in `commit` of the
/// repository in `repo`. `None`: there is none.
pub(super) fn read_setup(repo: &Path, commit: &str) -> Result<Option<String>> {
    let Some(text) = git::file_at(repo, commit, COPY_FILE)? else { return Ok(None) };
    let parsed: serde_json::Value = serde_json::from_str(&text)
        .map_err(|err| anyhow!("{COPY_FILE} could not be read, so no set-up command was run: {err}"))?;
    match &parsed["setup"] {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::String(command) if command.trim().is_empty() => Ok(None),
        serde_json::Value::String(command) => Ok(Some(command.trim().to_string())),
        _ => Err(anyhow!("`setup` in {COPY_FILE} is not a command, so nothing was run.")),
    }
}

/// The command allowed for the project in `repo`, if any. Folders are the
/// same however their path was written (`C:/x` and `c:\x` on Windows).
pub(super) fn allowed<'a>(trusted: &'a BTreeMap<PathBuf, String>, repo: &Path) -> Option<&'a String> {
    let key = folder_key(repo);
    trusted.iter().find(|(folder, _)| folder_key(folder) == key).map(|(_, command)| command)
}

/// A folder, as it is compared.
pub(super) fn folder_key(folder: &Path) -> String {
    let parts: Vec<String> = folder
        .components()
        .filter(|part| !matches!(part, std::path::Component::CurDir))
        .map(|part| part.as_os_str().to_string_lossy().replace('\\', "/"))
        .collect();
    let key = parts.join("/");
    if cfg!(windows) {
        key.to_lowercase()
    } else {
        key
    }
}

enum End {
    Done,
    Failed(Option<i32>),
    TimedOut,
    NotStarted(String),
}

struct Ran {
    /// The end of what it printed.
    output: String,
    end: End,
}

/// Run a set-up command through the system's shell in `dir`: what it
/// printed (the end of it), and how it ended.
fn run_setup(dir: &Path, command: &str, limit: Duration) -> Ran {
    let mut process = shell(command);
    process.current_dir(dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // Nothing of the vendors' or of Octet's own secrets.
    for name in octet_backend::process::leaked_vars().into_iter().chain(octet_backend::mcp::octets_secrets())
    {
        process.env_remove(name);
    }
    process.env("OCTET_SETUP", "1");
    own_group(&mut process);
    let mut child = match process.spawn() {
        Ok(child) => child,
        Err(err) => return Ran { output: String::new(), end: End::NotStarted(err.to_string()) },
    };
    let kept = Arc::new(Mutex::new(Vec::<u8>::new()));
    let (done, finished) = std::sync::mpsc::channel::<()>();
    let mut readers = 0;
    let out: Option<Box<dyn Read + Send>> =
        child.stdout.take().map(|out| Box::new(out) as Box<dyn Read + Send>);
    let err: Option<Box<dyn Read + Send>> =
        child.stderr.take().map(|err| Box::new(err) as Box<dyn Read + Send>);
    for mut from in [out, err].into_iter().flatten() {
        readers += 1;
        let (kept, done) = (kept.clone(), done.clone());
        std::thread::spawn(move || {
            let mut buffer = [0u8; 8192];
            while let Ok(read) = from.read(&mut buffer) {
                if read == 0 {
                    break;
                }
                let mut kept = kept.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                kept.extend_from_slice(&buffer[..read]);
                if kept.len() > 2 * TAIL_BYTES {
                    let mut cut = kept.len() - TAIL_BYTES;
                    let mut skipped = 0;
                    while skipped < 3 && cut < kept.len() && (kept[cut] & 0xC0) == 0x80 {
                        cut += 1;
                        skipped += 1;
                    }
                    kept.drain(..cut);
                }
            }
            let _ = done.send(());
        });
    }
    let end = wait(&mut child, limit);
    // What it started and left running may hold on to its output: that is
    // not waited for long.
    let deadline = Instant::now() + Duration::from_secs(2);
    for _ in 0..readers {
        let left = deadline.saturating_duration_since(Instant::now());
        if finished.recv_timeout(left).is_err() {
            break;
        }
    }
    let bytes = kept.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
    Ran { output: tail(&bytes), end }
}

fn wait(child: &mut Child, limit: Duration) -> End {
    let deadline = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return End::Done,
            Ok(Some(status)) => return End::Failed(status.code()),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            Ok(None) => {
                stop_tree(child);
                return End::TimedOut;
            }
            Err(err) => {
                stop_tree(child);
                return End::NotStarted(err.to_string());
            }
        }
    }
}

/// The end of some output: its last 64 KiB, and of those the last 200 lines.
fn tail(bytes: &[u8]) -> String {
    let cut_bytes = bytes.len() > TAIL_BYTES;
    let bytes = &bytes[bytes.len().saturating_sub(TAIL_BYTES)..];
    let bytes = if cut_bytes { octet_core::text::trim_leading_incomplete_utf8(bytes) } else { bytes };
    let text = String::from_utf8_lossy(bytes).replace("\r\n", "\n");
    let text = text.trim_end();
    let lines: Vec<&str> = text.split('\n').collect();
    let cut_lines = lines.len() > TAIL_LINES;
    let shown = lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n");
    if cut_bytes || cut_lines {
        format!("… (only the end of what it printed is shown)\n{shown}")
    } else {
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_end_of_the_output_is_kept() {
        assert_eq!(tail(b"one\r\ntwo\n"), "one\ntwo");
        let many: String = (0..500).map(|n| format!("line {n}\n")).collect();
        let shown = tail(many.as_bytes());
        assert!(shown.starts_with("… (only the end"), "{shown}");
        assert_eq!(shown.lines().count(), TAIL_LINES + 1);
        assert!(shown.ends_with("line 499"));
        let big = vec![b'x'; 3 * TAIL_BYTES];
        assert!(tail(&big).len() <= TAIL_BYTES + 100);
        assert_eq!(duration_words(Duration::from_secs(600)), "10 minutes");
        assert_eq!(duration_words(Duration::from_secs(1)), "1 second");
    }

    #[test]
    fn a_project_is_found_however_its_folder_is_written() {
        let mut trusted = BTreeMap::new();
        trusted.insert(PathBuf::from("/work/site"), "npm ci".to_string());
        assert_eq!(allowed(&trusted, Path::new("/work/site/")).map(String::as_str), Some("npm ci"));
        assert_eq!(allowed(&trusted, Path::new("/work/./site")).map(String::as_str), Some("npm ci"));
        assert!(allowed(&trusted, Path::new("/work/other")).is_none());
        #[cfg(windows)]
        {
            let mut trusted = BTreeMap::new();
            trusted.insert(PathBuf::from(r"C:\Work\Site"), "npm ci".to_string());
            assert!(allowed(&trusted, Path::new("c:/work/site")).is_some());
        }
    }

    #[test]
    fn tail_never_splits_multibyte_utf8() {
        for sample in ["é", "你好", "🚀"] {
            let repeated = sample.repeat(TAIL_BYTES / sample.len() + 5);
            for pad in 0..sample.len() {
                let mut bytes = vec![b'a'; pad];
                bytes.extend_from_slice(repeated.as_bytes());
                let shown = tail(&bytes);
                assert!(!shown.contains('\u{FFFD}'), "sample={sample:?} pad={pad}");
            }
        }
    }
}
