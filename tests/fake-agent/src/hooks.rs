//! `PreToolUse` hooks, as the fake Claude Code and Codex run them before a
//! command (the `[run:<command>]` cue).
//!
//! - Claude Code (code.claude.com/docs/en/hooks): the hooks of the file or
//!   text given as `--settings` and of the account's own `settings.json`
//!   (both lists count), each group whose `matcher` names `Bash` (`A|B`
//!   names several, `*` or none all). A handler with `args` is started
//!   directly with them (the exec form), one without through a shell. The
//!   hook's JSON comes on its standard input; exit code 2 refuses, with its
//!   standard error as the reason.
//! - Codex (0.169.0, `codex-rs/hooks`): the hooks of `-c hooks=…`, each run
//!   only when `hooks.state` trusts it by the hash of its normalised form,
//!   under the key `<session-flags source>:pre_tool_use:<group>:<handler>`.
//!   One that is not trusted is skipped, and said so ("Hooks need review").
//!   It runs through a shell (`cmd.exe /C "…"`, `$SHELL -lc …`); a JSON
//!   answer with `permissionDecision: "deny"` refuses, and so does exit 2.
//!
//! What ran is written to the record (`hook`, `exit`). This is a separate
//! reading of the vendors' rules from Octet's own (`octet_backend::codex`),
//! so a mistake in one shows up against the other.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

use crate::record;

/// `[run:<command>]` → the command.
pub fn run_cue(prompt: &str) -> Option<String> {
    let start = prompt.find("[run:")? + "[run:".len();
    let end = start + prompt[start..].find(']')?;
    Some(prompt[start..end].trim().to_string())
}

/// One handler: what to start.
#[derive(Clone, Debug)]
pub struct Handler {
    command: String,
    /// The exec form's arguments; `None`: run `command` through a shell.
    args: Option<Vec<String>>,
}

// ───────────────────────── Claude Code ─────────────────────────

/// The `PreToolUse` handlers for a `Bash` call: those of `--settings` and
/// of the account's own `settings.json`.
pub fn claude_handlers(args: &[String]) -> Vec<Handler> {
    let mut sources = Vec::new();
    if let Some(given) = crate::arg_value(args, "--settings") {
        let text = if given.trim_start().starts_with('{') {
            Some(given)
        } else {
            std::fs::read_to_string(&given).ok()
        };
        sources.extend(text.and_then(|text| serde_json::from_str::<Value>(&text).ok()));
    }
    if let Some(profile) = std::env::var_os("CLAUDE_CONFIG_DIR") {
        let own = Path::new(&profile).join("settings.json");
        sources.extend(
            std::fs::read_to_string(own).ok().and_then(|text| serde_json::from_str::<Value>(&text).ok()),
        );
    }
    let mut handlers = Vec::new();
    for settings in sources {
        if settings["disableAllHooks"] == true {
            continue;
        }
        for group in settings["hooks"]["PreToolUse"].as_array().into_iter().flatten() {
            if !names(group["matcher"].as_str(), "Bash") {
                continue;
            }
            for handler in group["hooks"].as_array().into_iter().flatten() {
                let Some(command) = handler["command"].as_str().filter(|_| handler["type"] == "command")
                else {
                    continue;
                };
                let args = handler["args"].as_array().map(|args| {
                    args.iter().filter_map(|arg| arg.as_str().map(str::to_string)).collect::<Vec<_>>()
                });
                handlers.push(Handler { command: command.to_string(), args });
            }
        }
    }
    handlers
}

/// Run Claude Code's hooks for `command`, every one of them (Claude Code
/// runs them side by side): `Err(reason)` when one refused.
pub fn claude_pre_tool_use(handlers: &[Handler], command: &str, mode: &str) -> Result<(), String> {
    let cwd = std::env::current_dir().map(|dir| dir.display().to_string()).unwrap_or_default();
    let input = json!({
        "session_id": "fake", "transcript_path": "", "cwd": cwd, "permission_mode": mode,
        "hook_event_name": "PreToolUse", "tool_name": "Bash",
        "tool_input": { "command": command, "description": "A command" }, "tool_use_id": "run-1",
    });
    let mut refused = None;
    for handler in handlers {
        let mut started = match &handler.args {
            Some(args) => {
                let mut cmd = Command::new(&handler.command);
                cmd.args(args);
                cmd
            }
            None => shell(&handler.command, false),
        };
        let (code, _, err) = run(&mut started, &input);
        record(json!({ "who": "claude", "hook": handler.command, "hook_args": handler.args, "exit": code }));
        if code == Some(2) && refused.is_none() {
            refused = Some(err.trim().to_string());
        }
    }
    refused.map_or(Ok(()), Err)
}

// ───────────────────────── Codex ─────────────────────────

/// Codex's `PreToolUse` handlers for a `Bash` call from `-c hooks=…`: those
/// it trusts, and how many it skipped for want of trust.
pub fn codex_handlers(args: &[String]) -> (Vec<Handler>, usize) {
    let mut trusted = Vec::new();
    let mut skipped = 0;
    let settings = args
        .windows(2)
        .filter(|pair| pair[0] == "-c")
        .filter_map(|pair| pair[1].strip_prefix("hooks=").map(|_| pair[1].clone()));
    for setting in settings {
        let Ok(table) = toml::from_str::<toml::Table>(&setting) else { continue };
        let Ok(hooks) = serde_json::to_value(&table["hooks"]) else { continue };
        let source = session_flags_source();
        for (g, group) in hooks["PreToolUse"].as_array().into_iter().flatten().enumerate() {
            for (h, handler) in group["hooks"].as_array().into_iter().flatten().enumerate() {
                let Some(command) = handler["command"].as_str().filter(|_| handler["type"] == "command")
                else {
                    continue;
                };
                let key = format!("{source}:pre_tool_use:{g}:{h}");
                let state = &hooks["state"][&key];
                let is_trusted = state["enabled"] != false
                    && state["trusted_hash"].as_str() == Some(identity_hash(group, handler).as_str());
                if !is_trusted {
                    skipped += 1;
                } else if names(group["matcher"].as_str(), "Bash") {
                    trusted.push(Handler { command: command.to_string(), args: None });
                }
            }
        }
    }
    (trusted, skipped)
}

/// Where Codex says hooks from its command line come from.
fn session_flags_source() -> String {
    let top = if cfg!(windows) { Path::new(r"C:\") } else { Path::new("/") };
    top.join("<session-flags>").join("config.toml").display().to_string()
}

/// SHA-256 of the hook's identity as Codex normalises it: the event, the
/// matcher, and the one handler with its timeout filled in (600 seconds
/// when none is given) and `async`, as JSON with its keys sorted.
fn identity_hash(group: &Value, handler: &Value) -> String {
    use sha2::Digest;
    let mut normalised = json!({
        "type": "command",
        "command": handler["command"],
        "timeout": handler["timeout"].as_u64().unwrap_or(600).max(1),
        "async": handler["async"].as_bool().unwrap_or(false),
    });
    if let Some(message) = handler.get("statusMessage") {
        normalised["statusMessage"] = message.clone();
    }
    let mut identity = json!({ "event_name": "pre_tool_use", "hooks": [normalised] });
    if let Some(matcher) = group.get("matcher") {
        identity["matcher"] = matcher.clone();
    }
    identity.sort_all_objects();
    let hash = sha2::Sha256::digest(serde_json::to_vec(&identity).unwrap_or_default());
    format!("sha256:{}", hash.iter().map(|byte| format!("{byte:02x}")).collect::<String>())
}

/// What Codex's start-up says about hooks it will not run.
pub fn codex_review(skipped: usize) -> Option<String> {
    match skipped {
        0 => None,
        1 => Some("Hooks need review: 1 hook is new or changed.".into()),
        n => Some(format!("Hooks need review: {n} hooks are new or changed.")),
    }
}

/// Run Codex's trusted hooks for `command`: `Err(reason)` when one denied.
pub fn codex_pre_tool_use(handlers: &[Handler], command: &str, approval_policy: &str) -> Result<(), String> {
    let cwd = std::env::current_dir().map(|dir| dir.display().to_string()).unwrap_or_default();
    let mode = if approval_policy == "never" { "bypassPermissions" } else { "default" };
    let input = json!({
        "session_id": "fake", "turn_id": "turn", "cwd": cwd, "hook_event_name": "PreToolUse",
        "model": "gpt-fake-sol", "permission_mode": mode, "tool_name": "Bash",
        "tool_input": { "command": command }, "tool_use_id": "cmd-run",
    });
    for handler in handlers {
        let (code, out, err) = run(&mut shell(&handler.command, true), &input);
        record(json!({ "who": "codex", "hook": handler.command, "exit": code }));
        let answer = serde_json::from_str::<Value>(out.trim()).unwrap_or(Value::Null);
        let output = &answer["hookSpecificOutput"];
        let reason = output["permissionDecisionReason"].as_str().unwrap_or_default();
        if output["permissionDecision"] == "deny" && !reason.trim().is_empty() {
            return Err(format!("Command blocked by PreToolUse hook: {reason}. Command: {command}"));
        }
        if code == Some(2) && !err.trim().is_empty() {
            return Err(format!("Command blocked by PreToolUse hook: {}. Command: {command}", err.trim()));
        }
    }
    Ok(())
}

// ───────────────────────── running ─────────────────────────

/// A command line through the shell the vendor uses. Codex on Windows puts
/// the whole line in one more pair of quotes for `cmd.exe /C`.
fn shell(line: &str, codex: bool) -> Command {
    if cfg!(windows) {
        let mut cmd = Command::new(std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into()));
        cmd.arg("/C");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            if codex {
                cmd.raw_arg(format!("\"{line}\""));
            } else {
                cmd.raw_arg(line);
            }
        }
        cmd
    } else {
        let _ = codex;
        let shell = std::env::var("SHELL").ok().filter(|shell| !shell.is_empty()).unwrap_or("/bin/sh".into());
        let mut cmd = Command::new(shell);
        cmd.arg(if codex { "-lc" } else { "-c" }).arg(line);
        cmd
    }
}

/// Start a hook with `input` on its standard input: its exit code, its
/// standard output and its standard error.
fn run(cmd: &mut Command, input: &Value) -> (Option<i32>, String, String) {
    let child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let Ok(mut child) = child else { return (None, String::new(), String::new()) };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input.to_string().as_bytes());
    }
    match child.wait_with_output() {
        Ok(done) => (
            done.status.code(),
            String::from_utf8_lossy(&done.stdout).into_owned(),
            String::from_utf8_lossy(&done.stderr).into_owned(),
        ),
        Err(_) => (None, String::new(), String::new()),
    }
}

/// Whether a group's `matcher` names `tool`: `A|B` names several; `*`, an
/// empty one or none names every tool.
fn names(matcher: Option<&str>, tool: &str) -> bool {
    match matcher.map(str::trim) {
        None | Some("" | "*") => true,
        Some(matcher) => matcher.split('|').any(|name| name.trim() == tool),
    }
}

/// `octet-fake-agent hook-note <file>`: a hook of the user's own, which
/// writes down that it ran (its input, one line) and lets everything run.
pub fn note(args: &[String]) -> i32 {
    use std::io::Read;
    let mut input = String::new();
    let _ = std::io::stdin().read_to_string(&mut input);
    if let Some(file) = args.get(1) {
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
            let _ = file.write_all(format!("{}\n", input.trim()).as_bytes());
        }
    }
    0
}
