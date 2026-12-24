//! One short answer to one question: no tools, no conversation kept, no
//! hooks, nothing of it in any thread.
//!
//! Octet uses it to have a small model of the account a thread is already
//! on write the thread's name and suggest commit messages and pull-request
//! texts (`written-names`). It always fails open: `None` means the caller
//! does what Octet did before.
//!
//! - Claude Code: the program itself, once, the way Anthropic documents a
//!   run with nothing saved (`claude --help`: `-p`, `--input-format text`, `--output-format json`,
//!   `--no-session-persistence`, `--tools ""` for none, `--strict-mcp-config`,
//!   `--settings`), with the hooks switched off (`disableAllHooks`).
//! - Codex: `codex exec --ephemeral` (its help: "Run without persisting
//!   session files to disk"), read-only, without the user's config file,
//!   the last message written to a file (`--output-last-message`).
//! - An API-key account: one request with no tools.
//! - Every other program: `None`.
//!
//! The question (a person's message, part of an answer, a diff) goes to
//! the programs on standard input, never on the command line: there every
//! user of the computer could read it in the process list, and Windows
//! passes a `.cmd` wrapper's arguments through `cmd.exe`, which reads `%`,
//! `"`, `&` and line breaks its own way and takes about 8,000 characters
//! at most.
//!
//! These runs do not go through a runner, so they are not in the usage
//! totals. Neither the question nor the answer is written to any log, and
//! no secret is read here (an API key comes in `OneAccount::api`).

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::AsyncReadExt;

use crate::provider::{CLAUDE, CODEX};
use crate::ApiAccess;

/// The system prompt of the request an API-key account gets.
pub const SYSTEM: &str = "You write short texts for Octet, a program for working with AI coding assistants. \
     Answer with the text that is asked for and nothing else: no introduction, no explanation, no quotes.";

/// The most of a program's output that is read.
const MOST_OUTPUT: u64 = 1024 * 1024;

/// The account a question goes to: always the one the thread is on.
#[derive(Clone, Debug)]
pub struct OneAccount {
    /// `claude`, `codex`, or an API-key provider (`anthropic-api`, …).
    pub provider: String,
    /// The account's own profile folder (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`);
    /// `None` is the program's own default folder.
    pub profile_dir: Option<PathBuf>,
    /// For an API-key account: its key and address.
    pub api: Option<ApiAccess>,
    /// An empty folder of Octet's own for this one run: its working folder
    /// and where its few files go. The caller removes it afterwards.
    pub scratch: PathBuf,
}

/// Whether this provider can be asked at all.
pub fn can_ask(provider: &str) -> bool {
    provider == CLAUDE.id || provider == CODEX.id || crate::provider::is_api(provider)
}

/// The names of small models, in order: the first of these that one of the
/// account's own models carries is the one used. Octet's catalog has no
/// size, so this is a table of the vendors' usual names.
pub const SMALL_HINTS: [&[&str]; 8] =
    [&["haiku"], &["nano"], &["mini"], &["flash", "lite"], &["flash"], &["lite"], &["small"], &["fast"]];

/// The smallest model among `ids` (the account's own list), by
/// [`SMALL_HINTS`]: a hint counts only as whole words of the id (so
/// `gemini` is not `mini`). For Claude Code the built-in alias `haiku`
/// always selects the account's current small model regardless of whether
/// the catalog lists versioned or fallback IDs. `None`: none is known to be
/// small, and the thread's own model is never used instead.
pub fn smallest_model(provider: &str, ids: &[&str]) -> Option<String> {
    if provider == CLAUDE.id {
        return Some("haiku".to_string());
    }
    let words_of = |id: &str| -> Vec<String> {
        id.to_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_string)
            .collect()
    };
    for hint in SMALL_HINTS {
        let found = ids.iter().find(|id| {
            let words = words_of(id);
            words.windows(hint.len()).any(|run| run.iter().zip(hint.iter()).all(|(word, want)| word == want))
        });
        if let Some(id) = found {
            return Some(id.to_string());
        }
    }
    None
}

/// One short answer to one question: no tools, no conversation kept, no
/// hooks, nothing of it in the thread. `None` when this account has no way
/// to do it, or it failed, or took longer than `wait` (the program is then
/// ended): the caller then does what Octet did before. The answer is
/// cleaned (see [`clean`]).
pub async fn one_answer(
    account: &OneAccount,
    model: &str,
    question: &str,
    most_chars: usize,
    keep_lines: bool,
    wait: Duration,
) -> Option<String> {
    if model.trim().is_empty() || question.trim().is_empty() {
        return None;
    }
    let asked = async {
        match account.provider.as_str() {
            "claude" => claude(account, model, question).await,
            "codex" => codex(account, model, question).await,
            provider if crate::provider::is_api(provider) => {
                let access = account.api.as_ref()?;
                crate::api::one_request(provider, access, model, SYSTEM, question).await
            }
            _ => None,
        }
    };
    // A program still running when the time is up is dropped through
    // `ShortRun`, which closes its input and gives it `given_up_grace` to
    // finish before ending its tree.
    let raw = tokio::time::timeout(wait, asked).await.ok().flatten()?;
    clean(&raw, most_chars, keep_lines)
}

/// The arguments Claude Code is started with. The question is not among
/// them: it goes on standard input (`-p` with no prompt argument reads it
/// there, as plain text: `--input-format text`), so it is never in the
/// process list nor passed through `cmd.exe` to a `.cmd` wrapper, and its
/// length is not limited by the command line. `--tools ""` stays last:
/// `--tools` takes a list and would swallow an option after it.
pub fn claude_args(
    model: &str,
    settings: &Path,
    mcp: &Path,
    has_managed_mcp: bool,
) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> = Vec::new();
    for arg in [
        "-p",
        "--input-format",
        "text",
        "--model",
        model,
        "--output-format",
        "json",
        "--no-session-persistence",
        "--setting-sources",
        "",
        "--disable-slash-commands",
        "--max-turns",
        "1",
    ] {
        args.push(arg.into());
    }
    args.push("--settings".into());
    args.push(settings.as_os_str().to_owned());
    args.push("--mcp-config".into());
    args.push(mcp.as_os_str().to_owned());
    if !has_managed_mcp {
        args.push("--strict-mcp-config".into());
    }
    args.push("--tools".into());
    args.push("".into());
    args
}

/// The settings Claude Code is given: every hook switched off (the user's
/// own and Octet's guard), for this is not a conversation and runs no tools.
pub fn claude_settings() -> Value {
    json!({ "disableAllHooks": true })
}

async fn claude(account: &OneAccount, model: &str, question: &str) -> Option<String> {
    let program = crate::claude::program().ok()?;
    let settings = account.scratch.join("settings.json");
    let mcp = account.scratch.join("mcp.json");
    octet_core::paths::write_private(&settings, &serde_json::to_vec(&claude_settings()).ok()?).ok()?;
    octet_core::paths::write_private(&mcp, br#"{"mcpServers":{}}"#).ok()?;
    let mut cmd = program.command();
    cmd.args(claude_args(model, &settings, &mcp, crate::claude::managed_mcp_path().exists()))
        .env("DISABLE_AUTOUPDATER", "1")
        .env("ENABLE_CLAUDEAI_MCP_SERVERS", "false")
        .env("CLAUDE_CODE_AUTO_CONNECT_IDE", "0")
        .env("CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL", "1");
    if let Some(entrypoint) = crate::claude::claude_entrypoint() {
        cmd.env("CLAUDE_CODE_ENTRYPOINT", entrypoint);
    }
    if let Some(profile) = &account.profile_dir {
        cmd.env(CLAUDE.profile_env, profile);
    }
    let (status, out) = run(cmd, &account.scratch, question, Some(&account.scratch), None).await?;
    if !status.success() {
        return None;
    }
    answer_of_claude(&out)
}

/// The answer in Claude Code's single JSON result: its `result`, unless it
/// says it is an error (a limit, a refusal, a failed request).
pub fn answer_of_claude(output: &str) -> Option<String> {
    let line = output.lines().rev().find(|line| line.trim_start().starts_with('{'))?;
    let value: Value = serde_json::from_str(line.trim()).ok()?;
    if value["is_error"].as_bool().unwrap_or(false) {
        return None;
    }
    if value["subtype"].as_str().is_some_and(|subtype| subtype != "success") {
        return None;
    }
    value["result"].as_str().map(str::to_string)
}

/// The arguments Codex is started with: its throw-away run (nothing kept on
/// disk), read-only, outside any repository, without the user's
/// `config.toml` (so without their hooks and tool servers; the sign-in
/// still comes from `CODEX_HOME`) and without their command rules. The
/// answer goes to `answer` (`--output-last-message`). The question is not
/// among them: the prompt `-` has Codex read it from standard input (its
/// help: "If not provided as an argument (or if `-` is used), instructions
/// are read from stdin").
pub fn codex_args(model: &str, answer: &Path) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> = Vec::new();
    for arg in [
        "exec",
        "--ephemeral",
        "--skip-git-repo-check",
        "--sandbox",
        "read-only",
        "--ignore-user-config",
        "--ignore-rules",
        "--color",
        "never",
        "--model",
        model,
        "--output-last-message",
    ] {
        args.push(arg.into());
    }
    args.push(answer.as_os_str().to_owned());
    args.push("-".into());
    args
}

async fn codex(account: &OneAccount, model: &str, question: &str) -> Option<String> {
    let program = crate::process::find_program(&CODEX).ok()?;
    // (Held by the run until Codex has ended, whichever way it ends.)
    let in_use = crate::codex_store::in_use(account.profile_dir.as_deref()).await;
    let answer = account.scratch.join("answer.txt");
    let mut cmd = program.command();
    let mut args = codex_args(model, &answer);
    // An account that shares its conversations keeps Codex's databases in
    // the shared store (Codex 0.169.0 takes `-c` with `--ignore-user-config`).
    let shared = crate::codex_store::sqlite_args(account.profile_dir.as_deref());
    args.splice(1..1, shared.into_iter().map(std::ffi::OsString::from));
    cmd.args(args);
    if let Some(profile) = &account.profile_dir {
        cmd.env(CODEX.profile_env, profile);
    }
    let (status, _) = run(cmd, &account.scratch, question, Some(&account.scratch), Some(in_use)).await?;
    if !status.success() {
        return None;
    }
    let text = tokio::fs::read_to_string(&answer).await.ok()?;
    (!text.trim().is_empty()).then_some(text)
}

/// Run a program to its end in `dir`, with `input` on its standard input
/// (then closed), and give back how it ended and what it printed (stderr is
/// read and dropped: it is never logged). The input is written on a task of
/// its own, so a program that does not read it cannot hold the run up; when
/// the caller gives up waiting, `ShortRun` gives the program its grace before
/// ending its tree. `in_use` (a Codex account's) is let go only once the
/// program has ended.
async fn run(
    mut cmd: tokio::process::Command,
    dir: &Path,
    input: &str,
    cleanup_dir: Option<&Path>,
    in_use: Option<crate::codex_store::InUse>,
) -> Option<(std::process::ExitStatus, String)> {
    cmd.current_dir(dir).stdin(Stdio::piped());
    #[cfg(unix)]
    cmd.process_group(0);
    let mut run = crate::process::ShortRun::new(cmd.spawn().ok()?);
    if let Some(cleanup) = cleanup_dir {
        run = run.remove_dir_on_drop(cleanup.to_path_buf());
    }
    if let Some(in_use) = in_use {
        run = run.holding(in_use);
    }
    let mut stdin = run.child().stdin.take()?;
    let input = input.as_bytes().to_vec();
    let writer = tokio::spawn(async move {
        use tokio::io::AsyncWriteExt;
        // A program that ends without reading it all is no failure here.
        let _ = stdin.write_all(&input).await;
        let _ = stdin.shutdown().await;
        drop(stdin);
    });
    // Ended with the run, whichever way it ends.
    let _writer = AbortOnDrop(writer);
    let mut stdout = run.child().stdout.take()?;
    let mut stderr = run.child().stderr.take()?;
    let read_out = async {
        let mut text = String::new();
        let _ = (&mut stdout).take(MOST_OUTPUT).read_to_string(&mut text).await;
        text
    };
    let drain_err = async {
        let mut sink = Vec::new();
        let _ = (&mut stderr).take(MOST_OUTPUT).read_to_end(&mut sink).await;
    };
    let (text, (), status) = tokio::join!(read_out, drain_err, run.child().wait());
    let status = status.ok()?;
    run.end().await;
    Some((status, text))
}

/// The task writing a program's input, stopped when the run is over.
struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Labels a model may put in front of its answer, which are not part of it.
/// (A conventional commit's `fix:` is not one of them.)
const LABELS: [&str; 14] = [
    "title",
    "name",
    "thread name",
    "thread title",
    "conversation name",
    "conversation title",
    "subject",
    "commit message",
    "commit",
    "message",
    "pull request title",
    "pull request",
    "pr title",
    "answer",
];

/// An answer made fit to use: trimmed; a fence around all of it, quotes
/// around all of it and a leading `Title:`-style label taken off; only its
/// first line unless `keep_lines` (then at most one empty line in a row);
/// cut to `most_chars` at a word. `None` when nothing is left.
pub fn clean(text: &str, most_chars: usize, keep_lines: bool) -> Option<String> {
    let mut text = text.trim().replace("\r\n", "\n");
    // A fence around the whole answer.
    if let Some(inner) = text.strip_prefix("```") {
        let inner = inner.split_once('\n').map_or("", |(_, rest)| rest);
        text = inner.trim_end().strip_suffix("```").unwrap_or(inner).trim().to_string();
    }
    text = strip_label(&strip_wrapping(&text)).trim().to_string();
    text = strip_wrapping(&text);
    let text = if keep_lines {
        let mut kept: Vec<&str> = Vec::new();
        for line in text.lines().map(str::trim_end) {
            if line.trim().is_empty() && kept.last().is_none_or(|last| last.trim().is_empty()) {
                continue;
            }
            kept.push(line);
        }
        while kept.last().is_some_and(|last| last.trim().is_empty()) {
            kept.pop();
        }
        kept.join("\n")
    } else {
        text.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default().to_string()
    };
    let cut = cut_at_word(text.trim(), most_chars);
    (!cut.is_empty()).then_some(cut)
}

/// Quotes, backticks or bold marks around the whole text, taken off.
fn strip_wrapping(text: &str) -> String {
    const PAIRS: [(&str, &str); 8] =
        [("\"", "\""), ("'", "'"), ("“", "”"), ("‘", "’"), ("«", "»"), ("„", "“"), ("`", "`"), ("**", "**")];
    let mut text = text.trim().to_string();
    loop {
        let Some(inner) = PAIRS.iter().find_map(|(open, close)| {
            let inner = text.strip_prefix(open)?.strip_suffix(close)?;
            // Only around the whole: not two quoted pieces side by side.
            (!inner.is_empty() && !inner.contains(open) && !inner.contains(close))
                .then(|| inner.trim().to_string())
        }) else {
            return text;
        };
        text = inner;
    }
}

/// A leading label (`Title:`, `**Commit message:**`) taken off.
fn strip_label(text: &str) -> String {
    let trimmed = text.trim_start_matches(['*', '#', ' ']);
    let Some((label, rest)) = trimmed.split_once(':') else { return text.to_string() };
    let label = label.trim().trim_matches('*').trim().to_lowercase();
    if LABELS.contains(&label.as_str()) {
        rest.trim_start_matches('*').trim_start().to_string()
    } else {
        text.to_string()
    }
}

/// At most `most` characters, cut at the last space before that when there
/// is one, with trailing punctuation that would dangle taken off.
pub fn cut_at_word(text: &str, most: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= most {
        return text.to_string();
    }
    let hard: String = chars[..most].iter().collect();
    let at_word = match hard.rfind(char::is_whitespace) {
        // The cut falls between two words already.
        _ if chars[most].is_whitespace() => hard.as_str(),
        Some(space) if space > 0 => &hard[..space],
        _ => hard.as_str(),
    };
    at_word.trim_end().trim_end_matches([',', ';', ':', '-', '–', '—', '(', '/']).trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_smallest_model_is_found_by_whole_words_of_its_id() {
        assert_eq!(
            smallest_model("claude", &["default", "opus", "sonnet", "haiku"]).as_deref(),
            Some("haiku")
        );
        // Claude Code's alias stands for its small model even with versioned IDs.
        assert_eq!(smallest_model("claude", &["default", "opus"]).as_deref(), Some("haiku"));
        assert_eq!(
            smallest_model("claude", &["claude-opus-5-5", "claude-haiku-5-5"]).as_deref(),
            Some("haiku")
        );
        assert_eq!(
            smallest_model("codex", &["gpt-6.1-sol", "gpt-6.1-codex-mini", "gpt-6-nano"]).as_deref(),
            Some("gpt-6-nano"),
            "nano comes before mini"
        );
        assert_eq!(smallest_model("codex", &["gpt-fake-sol", "gpt-fake-luna"]), None);
        // `gemini` is not `mini`.
        assert_eq!(smallest_model("openrouter", &["google/gemini-4-pro"]), None);
        assert_eq!(
            smallest_model("openrouter", &["google/gemini-4-flash", "google/gemini-4-flash-lite"]).as_deref(),
            Some("google/gemini-4-flash-lite")
        );
        assert_eq!(
            smallest_model("anthropic-api", &["claude-opus-5-5", "claude-haiku-4-5"]).as_deref(),
            Some("claude-haiku-4-5")
        );
        assert_eq!(smallest_model("openai-api", &["gpt-4o", "gpt-5", "fake-unknown-size"]), None);
        assert_eq!(smallest_model("openai-api", &["gpt-4o", "GPT-4o-Mini"]).as_deref(), Some("GPT-4o-Mini"));
    }

    #[test]
    fn answers_are_cleaned() {
        assert_eq!(clean("  \"Fix the login page\"  ", 50, false).as_deref(), Some("Fix the login page"));
        assert_eq!(clean("Title: “Fix the login page”", 50, false).as_deref(), Some("Fix the login page"));
        assert_eq!(clean("**Title:** Fix the login page", 50, false).as_deref(), Some("Fix the login page"));
        assert_eq!(
            clean("Fix the login page\nBecause it broke", 50, false).as_deref(),
            Some("Fix the login page")
        );
        // A conventional commit's prefix stays.
        assert_eq!(
            clean("fix: handle an empty list", 72, false).as_deref(),
            Some("fix: handle an empty list")
        );
        assert_eq!(clean("```\nAdd a guard\n```", 72, false).as_deref(), Some("Add a guard"));
        assert_eq!(clean("```text\nAdd a guard\n```", 72, false).as_deref(), Some("Add a guard"));
        // Two quoted pieces are not one quoted whole.
        assert_eq!(clean("\"a\" and \"b\"", 50, false).as_deref(), Some("\"a\" and \"b\""));
        assert_eq!(
            clean("Commit message:\nAdd a guard\n\n\n- one\n- two\n", 500, true).as_deref(),
            Some("Add a guard\n\n- one\n- two")
        );
        assert_eq!(clean("   ", 50, false), None);
        assert_eq!(clean("Title:", 50, false), None);
    }

    #[test]
    fn a_long_answer_is_cut_at_a_word() {
        assert_eq!(cut_at_word("Make the login page faster", 20), "Make the login page");
        assert_eq!(cut_at_word("Make the login, page", 15), "Make the login");
        assert_eq!(cut_at_word("Averyveryverylongword", 5), "Avery");
        assert_eq!(cut_at_word("short", 50), "short");
        assert_eq!(cut_at_word("äöü äöü", 5), "äöü");
    }

    #[test]
    fn claude_code_is_asked_once_with_nothing_kept_and_no_tools() {
        let args =
            claude_args("haiku", Path::new("/scratch/settings.json"), Path::new("/scratch/mcp.json"), false);
        let args: Vec<String> = args.iter().map(|arg| arg.to_string_lossy().into_owned()).collect();
        // The question goes on standard input, never among the arguments.
        assert_eq!(
            args,
            [
                "-p",
                "--input-format",
                "text",
                "--model",
                "haiku",
                "--output-format",
                "json",
                "--no-session-persistence",
                "--setting-sources",
                "",
                "--disable-slash-commands",
                "--max-turns",
                "1",
                "--settings",
                "/scratch/settings.json",
                "--mcp-config",
                "/scratch/mcp.json",
                "--strict-mcp-config",
                "--tools",
                ""
            ]
        );
        let managed =
            claude_args("haiku", Path::new("/scratch/settings.json"), Path::new("/scratch/mcp.json"), true);
        let managed: Vec<String> = managed.iter().map(|arg| arg.to_string_lossy().into_owned()).collect();
        assert!(!managed.iter().any(|a| a == "--strict-mcp-config"), "{managed:?}");
        assert_eq!(&managed[managed.len() - 2..], ["--tools", ""]);
        assert_eq!(claude_settings(), json!({ "disableAllHooks": true }));
        assert_eq!(
            answer_of_claude(r#"{"type":"result","subtype":"success","is_error":false,"result":"Fix it"}"#)
                .as_deref(),
            Some("Fix it")
        );
        assert_eq!(
            answer_of_claude(r#"{"type":"result","subtype":"success","is_error":true,"result":"Limit"}"#),
            None
        );
        assert_eq!(answer_of_claude(r#"{"type":"result","subtype":"error_max_turns","result":"x"}"#), None);
        assert_eq!(answer_of_claude("not json"), None);
    }

    #[test]
    fn codex_is_asked_in_its_throw_away_form() {
        let args = codex_args("gpt-mini", Path::new("/scratch/answer.txt"));
        let args: Vec<String> = args.iter().map(|arg| arg.to_string_lossy().into_owned()).collect();
        assert_eq!(&args[..2], ["exec", "--ephemeral"]);
        assert!(args.windows(2).any(|pair| pair == ["--sandbox", "read-only"]));
        assert!(args.windows(2).any(|pair| pair == ["--model", "gpt-mini"]));
        assert!(args.windows(2).any(|pair| pair == ["--output-last-message", "/scratch/answer.txt"]));
        assert!(args.contains(&"--ignore-user-config".to_string()));
        // `-`: the question is read from standard input.
        assert_eq!(args.last().map(String::as_str), Some("-"));
        assert!(!args.contains(&"--".to_string()), "{args:?}");
    }

    /// A stand-in that writes back what came on its standard input.
    #[cfg(windows)]
    fn echo_input() -> tokio::process::Command {
        let mut cmd = tokio::process::Command::new("powershell");
        cmd.args(["-NoProfile", "-NonInteractive", "-Command", "[Console]::In.ReadToEnd()"]);
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        cmd
    }

    #[cfg(not(windows))]
    fn echo_input() -> tokio::process::Command {
        let mut cmd = tokio::process::Command::new("cat");
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        cmd
    }

    #[tokio::test]
    async fn the_question_goes_on_standard_input_whole() {
        let question = format!("line one\nline \"two\" & %PATH% {}", "x".repeat(20_000));
        let (status, out) =
            run(echo_input(), &std::env::temp_dir(), &question, None, None).await.expect("it ran");
        assert!(status.success());
        assert_eq!(out.replace("\r\n", "\n").trim_end(), question);
    }

    #[tokio::test]
    async fn a_program_that_does_not_read_holds_nothing_up() {
        // It never reads its input, and ends at once: the run ends with it.
        #[cfg(windows)]
        let cmd = {
            let mut cmd = tokio::process::Command::new("cmd");
            cmd.args(["/C", "exit 0"]);
            cmd
        };
        #[cfg(not(windows))]
        let cmd = tokio::process::Command::new("true");
        let mut cmd = cmd;
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        let question = "y".repeat(4 * 1024 * 1024);
        let ran = tokio::time::timeout(
            Duration::from_secs(20),
            run(cmd, &std::env::temp_dir(), &question, None, None),
        )
        .await;
        assert!(ran.expect("not held up").expect("it ran").0.success());
    }

    #[tokio::test]
    async fn others_are_not_asked() {
        let account = OneAccount {
            provider: "cursor".into(),
            profile_dir: None,
            api: None,
            scratch: std::env::temp_dir(),
        };
        assert!(
            !can_ask("cursor") && !can_ask("antigravity") && can_ask("claude") && can_ask("anthropic-api")
        );
        assert_eq!(one_answer(&account, "fast", "Name this", 50, false, Duration::from_secs(1)).await, None);
        let api = OneAccount { provider: "anthropic-api".into(), ..account };
        // No key: not asked.
        assert_eq!(one_answer(&api, "haiku", "Name this", 50, false, Duration::from_secs(1)).await, None);
    }
}
