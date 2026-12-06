//! `octet __guard <claude|codex> [switch]`: the guard against catastrophic
//! commands as a vendor program's `PreToolUse` hook (`octet_core::guard`).
//!
//! It reads the hook's JSON on its standard input and answers in the
//! vendor's form: Claude Code takes exit code 2 with the reason on standard
//! error; Codex takes `permissionDecision: "deny"` as JSON on standard
//! output. It starts before anything else of Octet's (no home folder, no
//! engine, no runtime), and every failure of its own (no input, input it
//! cannot read, a panic, nothing within two seconds) lets the command run,
//! saying nothing: the guard fails open.

use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

use serde_json::{json, Value};

/// The most of the hook's input that is read.
const MOST: u64 = 4 * 1024 * 1024;
/// How long the input may take to arrive.
const WAIT: Duration = Duration::from_secs(2);

/// The exit code. Nothing is printed unless a command is refused.
pub fn run(dialect: &str, switch: Option<&Path>) -> u8 {
    // A panic says nothing and lets the command run.
    std::panic::set_hook(Box::new(|_| {}));
    let answer = std::panic::catch_unwind(|| {
        if switch.is_some_and(|switch| !octet_core::guard::is_on(switch)) {
            return None;
        }
        let input = read_input()?;
        refusal(&input, keys_folder(switch).as_deref())
    });
    let Ok(Some(refusal)) = answer else { return 0 };
    match dialect {
        "claude" => {
            let _ = writeln!(std::io::stderr(), "{refusal}");
            2
        }
        "codex" => {
            let answer = json!({
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "deny",
                    "permissionDecisionReason": refusal,
                },
            });
            let _ = writeln!(std::io::stdout(), "{answer}");
            0
        }
        _ => 0,
    }
}

/// The hook's input, when it arrives in time and is JSON.
fn read_input() -> Option<Value> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut text = Vec::new();
        let read = std::io::stdin().lock().take(MOST).read_to_end(&mut text);
        let _ = tx.send(read.ok().map(|_| text));
    });
    let text = rx.recv_timeout(WAIT).ok()??;
    serde_json::from_slice(&text).ok()
}

/// Octet's own keys folder: beside the switch, in Octet's home (or, without
/// a switch, in the home this process was given). No file is read.
fn keys_folder(switch: Option<&Path>) -> Option<std::path::PathBuf> {
    match switch.and_then(Path::parent) {
        Some(home) => Some(home.join("keys")),
        None => octet_core::paths::Paths::resolve().ok().map(|paths| paths.root().join("keys")),
    }
}

/// What goes back to the AI for the command in `input`, when the guard
/// refuses it. Both vendors put the command in `tool_input.command` and the
/// folder in `cwd`.
fn refusal(input: &Value, octet_keys: Option<&Path>) -> Option<String> {
    let command = match &input["tool_input"]["command"] {
        Value::String(command) => command.clone(),
        Value::Array(words) => words.iter().map(|word| word.as_str()).collect::<Option<Vec<_>>>()?.join(" "),
        _ => return None,
    };
    let cwd = input["cwd"].as_str().filter(|cwd| !cwd.is_empty()).map(Path::new);
    let home = octet_core::paths::user_home();
    let context = octet_core::guard::Context { cwd, home: home.as_deref(), octet_keys };
    octet_core::guard::check(&command, &context).map(|reason| octet_core::guard::refusal(&reason))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_is_read_from_either_vendors_input() {
        let claude = json!({
            "session_id": "s", "hook_event_name": "PreToolUse", "tool_name": "Bash",
            "tool_input": { "command": "octet-guard-test", "description": "x" }, "cwd": "/work",
        });
        assert!(refusal(&claude, None)
            .unwrap()
            .starts_with("Blocked by Octet's guard: this is the guard's own test"));
        let codex = json!({ "tool_name": "Bash", "tool_input": { "command": ["octet-guard-test"] } });
        assert!(refusal(&codex, None).is_some());
        // Octet's keys folder, found beside the switch.
        let switch = Path::new("/srv/octet-home/guard-off");
        let keys = keys_folder(Some(switch)).unwrap();
        assert_eq!(keys, Path::new("/srv/octet-home").join("keys"));
        let reads_keys =
            json!({ "tool_input": { "command": "cat /srv/octet-home/keys/.server-1" }, "cwd": "/work" });
        assert!(refusal(&reads_keys, Some(&keys)).unwrap().contains("Octet's own keys folder"));
        assert_eq!(refusal(&reads_keys, None), None);
        for allowed in [
            json!({ "tool_input": { "command": "ls -la" }, "cwd": "/work" }),
            json!({ "tool_input": { "command": 7 } }),
            json!({ "tool_input": {} }),
            json!([]),
            json!("octet-guard-test"),
        ] {
            assert_eq!(refusal(&allowed, Some(&keys)), None, "{allowed}");
        }
    }
}
