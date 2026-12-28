//! Running a command for the AI: through the system's shell, in the working
//! folder, without a window, with a time limit, and stopped as a whole
//! (everything it started included) when it runs over or the user says stop.
//! Where the computer can do it, the command is held to the folders it may
//! change (see `octet-sandbox`).
//!
//! Two users: the threads that use an API key ([`run`], one output for
//! both streams) and the engine's command with secrets ([`run_apart`], each
//! output on its own, with the values in that one command's environment).

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

use super::tools::Outcome;
use super::Cancel;
use crate::process::kill_tree;

/// A command's time when none is said, and at most (seconds).
pub const DEFAULT_TIMEOUT: u64 = 120;
pub const MAX_TIMEOUT: u64 = 600;
/// How much of a command's output the model is given, in characters.
pub const OUTPUT_MAX: usize = 30_000;
/// How much is kept while the command runs (the start and the end of it).
pub const KEEP_BYTES: usize = 256 * 1024;

/// The shell `run_command` uses on this system, as the model is told.
pub fn shell_name() -> &'static str {
    if cfg!(windows) {
        "Windows PowerShell (powershell.exe)"
    } else {
        "sh"
    }
}

/// Put in front of every command on Windows: print as UTF-8, without a mark.
#[cfg(windows)]
const UTF8_OUTPUT: &str = "[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); ";

/// How a command is held: started through Octet's helper, which puts the
/// walls up and then starts the shell behind them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    /// The `octet` program.
    pub launcher: PathBuf,
    pub walls: octet_sandbox::Walls,
}

/// `env`: what this one command is given besides the cleaned environment
/// (a command with secrets: their values). Never printed: a `Command`
/// that carries one is never shown with `{:?}`.
fn shell(command: &str, cwd: &Path, held: Option<&Held>, env: &[(&str, &str)]) -> Command {
    // The shell, started as it is or behind the walls.
    let start = |program: &str| match held {
        Some(held) => {
            let mut cmd = Command::new(&held.launcher);
            cmd.args(held.walls.helper_args()).arg(program);
            cmd
        }
        None => Command::new(program),
    };
    #[cfg(windows)]
    let mut cmd = {
        // Windows PowerShell prints in an old code page unless told
        // otherwise, which turns every letter outside ASCII into "?" or worse.
        let command = format!("{UTF8_OUTPUT}{command}");
        let mut cmd = start("powershell.exe");
        cmd.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", &command]);
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut cmd = start("sh");
        cmd.args(["-c", command]);
        // A group of its own, so that all of it can be stopped at once.
        cmd.process_group(0);
        cmd
    };
    // (This takes out every `OCTET_SECRET_VALUE_*` too: a value is only ever the
    // one command's below.)
    crate::process::clean_env(&mut cmd);
    // The keys Octet was given for tests and servers are not the command's.
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().to_uppercase().starts_with("OCTET_API_KEY_") {
            cmd.env_remove(name);
        }
    }
    for (name, value) in env {
        cmd.env(name, value);
    }
    cmd.current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    cmd
}

/// The start and the end of what a command printed, while it runs: `keep`
/// bytes of each.
struct Kept {
    head: Vec<u8>,
    tail: std::collections::VecDeque<u8>,
    dropped: usize,
    keep: usize,
}

impl Default for Kept {
    fn default() -> Self {
        Kept::new(KEEP_BYTES)
    }
}

impl Kept {
    fn new(keep: usize) -> Self {
        Kept { head: Vec::new(), tail: std::collections::VecDeque::new(), dropped: 0, keep }
    }

    fn push(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            if self.head.len() < self.keep {
                self.head.push(byte);
            } else {
                if self.tail.len() == self.keep {
                    self.tail.pop_front();
                    self.dropped += 1;
                }
                self.tail.push_back(byte);
            }
        }
    }

    fn text(&self) -> String {
        if self.dropped == 0 {
            let mut all = Vec::with_capacity(self.head.len() + self.tail.len());
            all.extend_from_slice(&self.head);
            all.extend(self.tail.iter().copied());
            return String::from_utf8_lossy(&all).into_owned();
        }
        let head = octet_core::text::trim_trailing_incomplete_utf8(&self.head);
        let tail_bytes: Vec<u8> = self.tail.iter().copied().collect();
        let tail = octet_core::text::trim_leading_incomplete_utf8(&tail_bytes);
        let dropped = self.dropped + (self.head.len() - head.len()) + (tail_bytes.len() - tail.len());
        let mut out = String::from_utf8_lossy(head).into_owned();
        out.push_str(&format!("\n… ({dropped} bytes left out) …\n"));
        out.push_str(&String::from_utf8_lossy(tail));
        out
    }
}

async fn drain(mut pipe: impl AsyncRead + Unpin, kept: Arc<Mutex<Kept>>) {
    let mut buffer = [0u8; 8192];
    while let Ok(read) = pipe.read(&mut buffer).await {
        if read == 0 {
            break;
        }
        kept.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(&buffer[..read]);
    }
}

/// At most `max` characters of `text`: its start and its end, with a note
/// in between saying how much was left out.
pub fn cap_output(text: &str, max: usize) -> String {
    let total = text.chars().count();
    if total <= max {
        return text.to_string();
    }
    let head = max / 2;
    let tail = max - head;
    let start: String = text.chars().take(head).collect();
    let end: String = text.chars().skip(total - tail).collect();
    format!("{start}\n… ({} characters left out) …\n{end}", total - max)
}

/// How a command ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    /// By itself, with its exit code (`None`: it was ended by a signal).
    Exited(Option<i32>),
    /// It was still running when its time was over, and was ended.
    TimedOut,
    /// The turn was stopped, and the command with it.
    Stopped,
    /// It could not be followed to its end (why).
    Lost(String),
}

/// Follow a started command to its end, its standard output going into
/// `out` and its errors into `err` (the same one for one output).
async fn follow(
    mut child: tokio::process::Child,
    seconds: u64,
    cancel: &Cancel,
    out: Arc<Mutex<Kept>>,
    err: Arc<Mutex<Kept>>,
) -> End {
    let pid = child.id();
    let readers = [
        child.stdout.take().map(|pipe| tokio::spawn(drain(pipe, out))),
        child.stderr.take().map(|pipe| tokio::spawn(drain(pipe, err))),
    ];
    let end = tokio::select! {
        status = child.wait() => match status {
            Ok(status) => End::Exited(status.code()),
            Err(err) => End::Lost(err.to_string()),
        },
        _ = tokio::time::sleep(Duration::from_secs(seconds)) => End::TimedOut,
        _ = cancel.cancelled() => End::Stopped,
    };
    if !matches!(end, End::Exited(_)) {
        kill_tree(pid, &mut child).await;
    }
    // Something the command left running may still hold its output open;
    // what has been printed by now is what there is.
    for reader in readers.into_iter().flatten() {
        let abort = reader.abort_handle();
        if tokio::time::timeout(Duration::from_secs(2), reader).await.is_err() {
            abort.abort();
        }
    }
    end
}

/// Run `input.command`, behind walls when `held` says which. Never fails
/// as such: what went wrong is the outcome.
pub(crate) async fn run(cwd: &Path, input: &Value, cancel: &Cancel, held: Option<&Held>) -> Outcome {
    let Some(command) = input.get("command").and_then(Value::as_str).filter(|c| !c.trim().is_empty()) else {
        return Outcome::error("This tool needs a `command`.");
    };
    let seconds =
        input.get("timeout_seconds").and_then(Value::as_u64).unwrap_or(DEFAULT_TIMEOUT).clamp(1, MAX_TIMEOUT);
    let child = match shell(command, cwd, held, &[]).spawn() {
        Ok(child) => child,
        Err(err) => return Outcome::error(format!("The command could not be started: {err}")),
    };
    let kept = Arc::new(Mutex::new(Kept::default()));
    let end = follow(child, seconds, cancel, kept.clone(), kept.clone()).await;
    let printed = kept.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).text();
    let printed = cap_output(printed.trim_end(), OUTPUT_MAX);
    let body = if printed.is_empty() { "(nothing was printed)".to_string() } else { printed };
    match end {
        End::Exited(code) => {
            let code_text =
                code.map(|code| code.to_string()).unwrap_or_else(|| "none (it was stopped)".into());
            Outcome {
                output: format!("Exit code: {code_text}\n{body}"),
                is_error: code != Some(0),
                image: None,
            }
        }
        End::TimedOut => Outcome::error(format!(
            "The command was stopped: it was still running after {seconds} seconds.\n{body}"
        )),
        End::Stopped => Outcome::error(format!("The command was stopped by the user.\n{body}")),
        End::Lost(why) => Outcome::error(format!("The command could not be followed: {why}\n{body}")),
    }
}

/// What one output of a command held: all of it (`dropped` is 0: `head`
/// and then `tail`), or its start and its end with `dropped` bytes left out
/// between them. As it was printed: nothing is cleaned or cut here.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Printed {
    pub head: Vec<u8>,
    pub tail: Vec<u8>,
    pub dropped: usize,
}

impl Printed {
    fn of(kept: &Kept) -> Printed {
        Printed { head: kept.head.clone(), tail: kept.tail.iter().copied().collect(), dropped: kept.dropped }
    }
}

/// What a command run with [`run_apart`] came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ran {
    pub end: End,
    pub stdout: Printed,
    pub stderr: Printed,
}

/// Run `command` in `cwd` through the system's shell, behind walls when
/// `held` says which, for at most `seconds`, until `cancel` is set: as
/// [`run`] does, but each output kept on its own (up to `keep` bytes of its
/// start and of its end), and with `env` in the command's own environment
/// and nowhere else. `Err` is why it could not be started (the system's
/// words, which hold no variable's value).
pub async fn run_apart(
    cwd: &Path,
    command: &str,
    seconds: u64,
    cancel: &Cancel,
    held: Option<&Held>,
    env: &[(&str, &str)],
    keep: usize,
) -> std::io::Result<Ran> {
    let child = shell(command, cwd, held, env).spawn()?;
    let (out, err) = (Arc::new(Mutex::new(Kept::new(keep))), Arc::new(Mutex::new(Kept::new(keep))));
    let end = follow(child, seconds.clamp(1, MAX_TIMEOUT), cancel, out.clone(), err.clone()).await;
    let printed =
        |kept: &Arc<Mutex<Kept>>| Printed::of(&kept.lock().unwrap_or_else(|poisoned| poisoned.into_inner()));
    Ok(Ran { end, stdout: printed(&out), stderr: printed(&err) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_output_keeps_its_start_and_its_end() {
        assert_eq!(cap_output("short", 30_000), "short");
        let long: String = (0..10_000).map(|n| format!("{n:05}\n")).collect();
        let capped = cap_output(&long, 30_000);
        assert!(capped.starts_with("00000\n00001\n"));
        assert!(capped.ends_with("09998\n09999\n"));
        assert!(capped.contains("… (30000 characters left out) …"));
        assert_eq!(capped.chars().count(), 30_000 + "\n… (30000 characters left out) …\n".chars().count());
        // Counted in characters, not bytes.
        assert_eq!(cap_output("ééééé", 4), "éé\n… (1 characters left out) …\néé");
    }

    #[test]
    fn what_is_kept_while_running_is_bounded() {
        let mut kept = Kept::default();
        kept.push(&vec![b'a'; KEEP_BYTES]);
        kept.push(&vec![b'b'; KEEP_BYTES]);
        kept.push(b"the end");
        let text = kept.text();
        assert!(text.starts_with("aaaa") && text.ends_with("the end"));
        assert!(text.contains("(7 bytes left out)"));
        assert!(text.len() < 2 * KEEP_BYTES + 100);
    }

    #[tokio::test]
    async fn commands_report_their_exit_code_and_output() {
        let cwd = std::env::temp_dir();
        let cancel = Cancel::default();
        let ok = run(&cwd, &serde_json::json!({ "command": "echo hello" }), &cancel, None).await;
        assert_eq!(ok, Outcome::ok("Exit code: 0\nhello"));
        let failed = run(&cwd, &serde_json::json!({ "command": "exit 3" }), &cancel, None).await;
        assert_eq!(failed, Outcome::error("Exit code: 3\n(nothing was printed)"));
        assert!(run(&cwd, &serde_json::json!({}), &cancel, None).await.is_error);
    }

    #[tokio::test]
    async fn letters_outside_ascii_come_back_as_they_were_printed() {
        let outcome = run(
            &std::env::temp_dir(),
            &serde_json::json!({ "command": "echo 'héllo åäö'" }),
            &Cancel::default(),
            None,
        )
        .await;
        assert_eq!(outcome, Outcome::ok("Exit code: 0\nhéllo åäö"));
    }

    #[tokio::test]
    async fn a_command_over_its_time_is_stopped() {
        let command =
            if cfg!(windows) { "echo before; Start-Sleep -Seconds 60" } else { "echo before; sleep 60" };
        // Long enough for the shell to have started and printed its first
        // line on a slow, busy computer (PowerShell can take seconds), and
        // far short of the 60 seconds the command would run.
        let limit: u64 = if cfg!(windows) { 10 } else { 2 };
        let started = std::time::Instant::now();
        let outcome = run(
            &std::env::temp_dir(),
            &serde_json::json!({ "command": command, "timeout_seconds": limit }),
            &Cancel::default(),
            None,
        )
        .await;
        assert!(outcome.is_error);
        assert!(
            outcome.output.contains(&format!("still running after {limit} seconds")),
            "{}",
            outcome.output
        );
        assert!(outcome.output.contains("before"), "{}", outcome.output);
        assert!(started.elapsed() < Duration::from_secs(45));
    }

    /// Each output on its own, and what the one command is given reaches it
    /// (its length is printed, never the value itself).
    #[tokio::test]
    async fn a_command_apart_keeps_its_outputs_apart_and_gets_its_own_variables() {
        let value = "not-a-real-secret-for-one-command";
        let command = if cfg!(windows) {
            "Write-Output ${env:OCTET_SECRET_VALUE_UNIT_TEST}.Length; [Console]::Error.WriteLine('to err'); exit 4"
        } else {
            "printf '%s\\n' \"${#OCTET_SECRET_VALUE_UNIT_TEST}\"; echo 'to err' >&2; exit 4"
        };
        let env = [("OCTET_SECRET_VALUE_UNIT_TEST", value)];
        let ran = run_apart(&std::env::temp_dir(), command, 60, &Cancel::default(), None, &env, KEEP_BYTES)
            .await
            .unwrap();
        assert_eq!(ran.end, End::Exited(Some(4)));
        let text = |printed: &Printed| String::from_utf8_lossy(&printed.head).trim().to_string();
        assert_eq!(text(&ran.stdout), value.len().to_string());
        assert_eq!(text(&ran.stderr), "to err");
        assert_eq!((ran.stdout.dropped, ran.stdout.tail.len()), (0, 0));
        // Without it, the next command does not see it.
        let plain = run(
            &std::env::temp_dir(),
            &serde_json::json!({ "command": if cfg!(windows) {
                "Write-Output \"[${env:OCTET_SECRET_VALUE_UNIT_TEST}]\""
            } else {
                "echo \"[${OCTET_SECRET_VALUE_UNIT_TEST}]\""
            } }),
            &Cancel::default(),
            None,
        )
        .await;
        assert_eq!(plain, Outcome::ok("Exit code: 0\n[]"));
    }

    #[test]
    fn a_long_output_apart_keeps_its_start_and_its_end() {
        let mut kept = Kept::new(4);
        kept.push(b"abcdefghij");
        let printed = Printed::of(&kept);
        assert_eq!(
            (printed.head.as_slice(), printed.tail.as_slice(), printed.dropped),
            (&b"abcd"[..], &b"ghij"[..], 2)
        );
    }

    #[test]
    fn kept_truncation_never_splits_multibyte_utf8() {
        for sample in ["é", "你好", "🚀"] {
            let repeated = sample.repeat(20);
            for keep in 1..=10 {
                let mut kept = Kept::new(keep);
                kept.push(repeated.as_bytes());
                let text = kept.text();
                assert!(!text.contains('\u{FFFD}'), "sample={sample:?} keep={keep} text={text:?}");
            }
        }
        // Also when head + tail hold the full text (dropped == 0) with a char straddling head/tail.
        let mut kept = Kept::new(5);
        kept.push("a你好b".as_bytes()); // 1 + 3 + 3 + 1 = 8 bytes, head=5 cuts middle of second char
        assert_eq!(kept.text(), "a你好b");
    }

    #[tokio::test]
    async fn a_running_command_can_be_stopped() {
        let command = if cfg!(windows) { "Start-Sleep -Seconds 60" } else { "sleep 60" };
        let cancel = Cancel::default();
        let stopper = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(500)).await;
            stopper.cancel();
        });
        let started = std::time::Instant::now();
        let outcome =
            run(&std::env::temp_dir(), &serde_json::json!({ "command": command }), &cancel, None).await;
        assert!(outcome.output.starts_with("The command was stopped by the user."), "{}", outcome.output);
        assert!(started.elapsed() < Duration::from_secs(30));
    }
}
