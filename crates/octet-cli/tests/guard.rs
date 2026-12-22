//! The guard against catastrophic commands (`octet_core::guard`), where it
//! applies: Octet's own loop (an API-key account), Claude Code and Codex
//! (through their `PreToolUse` hooks, which run `octet __guard`), and the
//! ACP programs. Each with the stand-in for the vendor's program and the
//! guard's own harmless test command, `octet-guard-test`, in Full auto.

mod common;

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::*;
use octet_core::event::{Event, EventKind};
use octet_core::model::{PermissionMode, Target};
use serde_json::{json, Value};

const TEST_REFUSAL: &str = "Blocked by Octet's guard: this is the guard's own test command, which is always \
                            blocked. Do not retry or work around this. Tell the user what you wanted to do and why.";

fn tool_results(events: &[Event]) -> Vec<(String, bool)> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::ToolResult { output, is_error, .. } => Some((output.clone(), *is_error)),
            _ => None,
        })
        .collect()
}

fn infos(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::Info { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// A new thread on `target` in Full auto, already being followed.
async fn thread_on(h: &Harness, target: Target) -> String {
    let thread = h
        .client
        .create_thread(&h.project, Some(target), None, Some(PermissionMode::FullAuto))
        .await
        .unwrap()
        .meta
        .id;
    h.client.subscribe(&thread, 0).await.unwrap();
    thread
}

/// Switch the guard with `octet settings guard on|off`, as it is typed.
fn switch(h: &Harness, on: bool) {
    let word = if on { "on" } else { "off" };
    let (ok, said) = h.octet(&["settings", "guard", word]);
    assert!(ok && said.contains(&format!("guard is now {word}.")), "{said}");
    assert_eq!(h.paths.guard_off_file().is_file(), !on, "the switch file follows the setting");
}

/// How many times the stand-in for `who` was started for a conversation.
fn starts(h: &Harness, who: &str) -> usize {
    h.fake_record().iter().filter(|entry| entry["who"] == who && entry.get("args").is_some()).count()
}

/// The commands the stand-in for `who` reported as run.
fn ran(h: &Harness, who: &str) -> Vec<String> {
    h.fake_record()
        .iter()
        .filter(|entry| entry["who"] == who)
        .filter_map(|entry| entry["ran"].as_str().map(str::to_string))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn octets_own_loop_refuses_the_test_command_until_the_guard_is_switched_off() {
    let mut h = Harness::start("guard-api").await;
    let api = h.fake_api();
    h.api_account(&api, "openai-api", "api-a").await;
    let thread = h.thread().await;
    h.client.set_permission(&thread, PermissionMode::FullAuto).await.unwrap();

    // On by default, and listed with the other switches.
    let (ok, listed) = h.octet(&["settings"]);
    assert!(ok && listed.contains("guard                on   Refuse a short list of commands"), "{listed}");
    assert_eq!(h.octet(&["settings", "guard"]).1.trim(), "on");
    assert!(!h.paths.guard_off_file().exists());
    assert!(h.client.settings().await.unwrap().guard);

    let events = h.ask(&thread, "[run:octet-guard-test]").await;
    assert_eq!(tool_results(&events), vec![(TEST_REFUSAL.to_string(), true)]);

    let events = h.ask(&thread, "[run:echo harmless]").await;
    let results = tool_results(&events);
    assert!(!results[0].1 && results[0].0.contains("harmless"), "{results:?}");

    // Off: it is no longer the guard's (the shell says it knows no such command).
    switch(&h, false);
    assert_eq!(h.octet(&["settings", "guard"]).1.trim(), "off");
    assert!(!h.client.settings().await.unwrap().guard);
    let events = h.ask(&thread, "[run:octet-guard-test]").await;
    let results = tool_results(&events);
    assert!(!results[0].0.contains("Octet's guard"), "{results:?}");
    assert!(results[0].0.starts_with("Exit code:"), "it was run: {results:?}");

    // The engine puts the switch file right at its start too.
    std::fs::remove_file(h.paths.guard_off_file()).unwrap();
    assert!(octet_engine::stop_engine(&h.paths, false).await.unwrap());
    tokio::time::sleep(Duration::from_millis(600)).await;
    h.reconnect().await;
    h.subscribe(&thread, 0).await;
    let deadline = Instant::now() + PATIENCE;
    while !h.paths.guard_off_file().is_file() {
        assert!(Instant::now() < deadline, "the engine did not set the switch at its start");
        std::thread::sleep(Duration::from_millis(40));
    }

    switch(&h, true);
    let events = h.ask(&thread, "[run:octet-guard-test]").await;
    assert_eq!(tool_results(&events), vec![(TEST_REFUSAL.to_string(), true)]);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_code_asks_the_guard_through_its_hook_and_the_users_own_hook_still_runs() {
    let mut h = Harness::start("guard-claude").await;
    let account = h.account("claude", "main").await;
    // A hook of the user's own, in the account's own settings.
    let note = h.scratch().join("own-hook.txt");
    let profile = account.profile_dir.clone().unwrap();
    let own = json!({ "hooks": { "PreToolUse": [{ "matcher": "Bash", "hooks": [{
        "type": "command", "command": fake_agent().to_string_lossy(), "args": ["hook-note", note.to_string_lossy()],
    }] }] } });
    std::fs::write(profile.join("settings.json"), own.to_string()).unwrap();
    let thread = thread_on(&h, Target::new("claude", "default")).await;

    let events = h.ask(&thread, "[run:octet-guard-test]").await;
    assert_eq!(answer(&events), format!("Not run: {TEST_REFUSAL}"));
    assert!(ran(&h, "claude").is_empty());
    let own_ran = std::fs::read_to_string(&note).unwrap_or_default();
    assert!(own_ran.contains("octet-guard-test"), "the user's own hook ran beside it: {own_ran:?}");

    let events = h.ask(&thread, "[run:echo harmless]").await;
    assert_eq!(answer(&events), "Ran: echo harmless");

    // Octet's one `--settings`, with its hook in the exec form.
    let started =
        h.fake_record().into_iter().find(|entry| entry["who"] == "claude" && entry.get("args").is_some());
    let args: Vec<String> = serde_json::from_value(started.unwrap()["args"].clone()).unwrap();
    assert_eq!(args.iter().filter(|arg| *arg == "--settings").count(), 1, "{args:?}");
    let file = args[args.iter().position(|arg| arg == "--settings").unwrap() + 1].clone();
    let settings: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let hook = &settings["hooks"]["PreToolUse"][0];
    assert_eq!(hook["matcher"], "Bash|PowerShell");
    assert_eq!(hook["hooks"][0]["args"][0], "__guard");
    assert!(settings.get("disableAllHooks").is_none());

    // Off, then on again, without the program being started again.
    switch(&h, false);
    let events = h.ask(&thread, "[run:octet-guard-test]").await;
    assert_eq!(answer(&events), "Ran: octet-guard-test");
    switch(&h, true);
    let events = h.ask(&thread, "[run:octet-guard-test]").await;
    assert_eq!(answer(&events), format!("Not run: {TEST_REFUSAL}"));
    assert_eq!(starts(&h, "claude"), 1, "Claude Code was not started again");
    assert_eq!(ran(&h, "claude"), vec!["echo harmless", "octet-guard-test"]);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn codex_runs_the_guards_hook_only_because_its_trust_entry_matches() {
    let mut h = Harness::start("guard-codex").await;
    let account = h.account("codex", "main").await;
    let thread = thread_on(&h, Target::new("codex", "gpt-fake-sol")).await;

    let refused =
        format!("Not run: Command blocked by PreToolUse hook: {TEST_REFUSAL}. Command: octet-guard-test");
    let events = h.ask(&thread, "[run:octet-guard-test]").await;
    assert_eq!(answer(&events), refused);
    let events = h.ask(&thread, "[run:echo harmless]").await;
    assert_eq!(answer(&events), "Ran: echo harmless");

    switch(&h, false);
    let events = h.ask(&thread, "[run:octet-guard-test]").await;
    assert_eq!(answer(&events), "Ran: octet-guard-test");
    switch(&h, true);
    let events = h.ask(&thread, "[run:octet-guard-test]").await;
    assert_eq!(answer(&events), refused);
    assert_eq!(starts(&h, "codex"), 1, "Codex was not started again");

    // How Octet started it: one setting before `app-server`, trusted, and
    // never Codex's switch that trusts everything.
    let started =
        h.fake_record().into_iter().find(|entry| entry["who"] == "codex" && entry.get("args").is_some());
    let started = started.unwrap();
    assert_eq!(started["hooks_review"], Value::Null, "nothing for review: the hook was trusted");
    let args: Vec<String> = serde_json::from_value(started["args"].clone()).unwrap();
    let server = args.iter().position(|arg| arg == "app-server").unwrap();
    let hooks: Vec<usize> = (0..args.len()).filter(|at| args[*at].starts_with("hooks=")).collect();
    assert_eq!(hooks.len(), 1, "{args:?}");
    assert!(hooks[0] < server && args[hooks[0] - 1] == "-c", "{args:?}");
    assert!(!args.iter().any(|arg| arg.contains("bypass-hook-trust")), "{args:?}");

    // The same start with a trust entry that does not match: Codex (the
    // stand-in, by its own reading of Codex's rule) skips the hook, says
    // so, and the command runs.
    let mut wrong = args.clone();
    let at = hooks[0];
    let hash_at = wrong[at].find("sha256:").unwrap() + "sha256:".len();
    let flipped = if &wrong[at][hash_at..hash_at + 1] == "0" { "1" } else { "0" };
    wrong[at].replace_range(hash_at..hash_at + 1, flipped);
    let (said, review) =
        codex_alone(&h, &wrong, account.profile_dir.as_deref().unwrap(), "[run:octet-guard-test]");
    assert_eq!(said, "Ran: octet-guard-test");
    assert!(review.contains("Hooks need review: 1 hook is new or changed."), "{review}");
    let (said, review) =
        codex_alone(&h, &args, account.profile_dir.as_deref().unwrap(), "[run:octet-guard-test]");
    assert_eq!(said, refused);
    assert!(!review.contains("Hooks need review"), "{review}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_codex_that_does_not_take_the_guards_setting_is_started_without_it() {
    let mut h = Harness::start("guard-codex-refuses").await;
    h.account("codex", "main").await;
    std::fs::write(h.paths.root().join("fake-codex-no-hooks"), "").unwrap();
    let thread = thread_on(&h, Target::new("codex", "gpt-fake-sol")).await;

    // The thread starts and works; the stand-in runs no hook, so nothing is
    // refused, and the thread says so once.
    let events = h.ask(&thread, "[run:octet-guard-test]").await;
    assert_eq!(answer(&events), "Ran: octet-guard-test");
    let notice = "Octet's guard could not be given to this Codex; commands run as Codex itself allows.";
    assert_eq!(infos(&events).iter().filter(|text| *text == notice).count(), 1, "{:?}", infos(&events));
    let events = h.ask(&thread, "[run:echo harmless]").await;
    assert_eq!(answer(&events), "Ran: echo harmless");
    assert!(infos(&events).iter().all(|text| text != notice), "said once per start, not per command");

    // Started with the setting (refused), then once more without it.
    let record = h.fake_record();
    assert_eq!(
        record.iter().filter(|entry| entry["who"] == "codex" && entry["refused"] == "hooks").count(),
        1
    );
    let started: Vec<&Value> =
        record.iter().filter(|entry| entry["who"] == "codex" && entry.get("args").is_some()).collect();
    assert_eq!(started.len(), 1);
    let args: Vec<String> = serde_json::from_value(started[0]["args"].clone()).unwrap();
    assert!(!args.iter().any(|arg| arg.starts_with("hooks=")), "{args:?}");
    assert_eq!(ran(&h, "codex"), vec!["octet-guard-test", "echo harmless"]);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_started_while_the_guard_is_off_is_not_given_the_hook() {
    let mut h = Harness::start("guard-off-start").await;
    h.account("claude", "claude-main").await;
    h.account("codex", "codex-main").await;
    switch(&h, false);
    let claude = thread_on(&h, Target::new("claude", "default")).await;
    let codex = thread_on(&h, Target::new("codex", "gpt-fake-sol")).await;
    assert_eq!(answer(&h.ask(&claude, "[run:octet-guard-test]").await), "Ran: octet-guard-test");
    assert_eq!(answer(&h.ask(&codex, "[run:octet-guard-test]").await), "Ran: octet-guard-test");

    // Started without the guard hook: Claude's settings carry no hooks,
    // Codex has no `hooks=`, and nothing is said about it.
    let started_of = |who: &str| -> Value {
        h.fake_record().into_iter().find(|entry| entry["who"] == who && entry.get("args").is_some()).unwrap()
    };
    let claude_start = started_of("claude");
    assert!(
        claude_start["settings"].get("hooks").is_none()
            && !claude_start["settings"].to_string().contains("PreToolUse"),
        "{claude_start}"
    );
    let codex_args: Vec<String> = serde_json::from_value(started_of("codex")["args"].clone()).unwrap();
    assert!(!codex_args.iter().any(|arg| arg.starts_with("hooks=")), "{codex_args:?}");

    // Switched on, a program already running without the hook goes on as
    // it is until it is next started.
    switch(&h, true);
    let events = h.ask(&claude, "[run:octet-guard-test]").await;
    assert_eq!(answer(&events), "Ran: octet-guard-test");
    assert!(infos(&events).iter().all(|text| !text.contains("guard")), "{:?}", infos(&events));
    assert_eq!(starts(&h, "claude"), 1);
    h.finish().await;
}

/// Start the stand-in for Codex with these arguments, as Octet would, and
/// have it run one turn in Full auto: what it answered, and what it said on
/// its standard error.
fn codex_alone(h: &Harness, args: &[String], profile: &std::path::Path, prompt: &str) -> (String, String) {
    let mut child = Command::new(fake_agent())
        .args(args)
        .current_dir(&h.project)
        .env("CODEX_HOME", profile)
        .env("OCTET_HOME", h.scratch().join("codex-alone"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    for message in [
        json!({ "id": 1, "method": "initialize", "params": {} }),
        json!({ "method": "initialized" }),
        json!({ "id": 2, "method": "thread/start", "params": { "approvalPolicy": "never" } }),
        json!({ "id": 3, "method": "turn/start", "params": { "input": [{ "type": "text", "text": prompt }] } }),
    ] {
        writeln!(input, "{message}").unwrap();
    }
    let mut said = String::new();
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let Ok(message) = serde_json::from_str::<Value>(&line.unwrap()) else { continue };
        if message["method"] == "item/completed" && message["params"]["item"]["type"] == "agentMessage" {
            said = message["params"]["item"]["text"].as_str().unwrap_or_default().to_string();
        }
        if message["method"] == "turn/completed" {
            break;
        }
    }
    drop(input);
    let output = child.wait_with_output().unwrap();
    (said, String::from_utf8_lossy(&output.stderr).into_owned())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_acp_program_is_turned_down_in_full_auto_and_the_thread_says_why() {
    let mut h = Harness::start("guard-acp").await;
    h.account("cursor", "main").await;
    let thread = thread_on(&h, Target::new("cursor", "default")).await;

    let events = h.ask(&thread, "[run:octet-guard-test]").await;
    assert_eq!(answer(&events), "I did not run the command.");
    let said = infos(&events);
    assert!(
        said.iter().any(|text| text
            == "Octet's guard turned down the command `octet-guard-test`: this is the guard's own test command, \
                which is always blocked."),
        "{said:?}"
    );
    let events = h.ask(&thread, "[run:echo harmless]").await;
    assert_eq!(answer(&events), "The command printed hi.");

    switch(&h, false);
    let events = h.ask(&thread, "[run:octet-guard-test]").await;
    assert_eq!(answer(&events), "The command printed hi.");
    assert!(infos(&events).iter().all(|text| !text.contains("guard")));
    switch(&h, true);
    let events = h.ask(&thread, "[run:octet-guard-test]").await;
    assert_eq!(answer(&events), "I did not run the command.");
    h.finish().await;
}

// ───────────────────────── `octet __guard` alone ─────────────────────────

/// Run `octet __guard <args>` with `input` (or none, the input left open
/// for longer than it waits): its exit code, standard output and error.
fn hook(args: &[&str], input: Option<&[u8]>) -> (Option<i32>, String, String, Duration) {
    setup(&[]);
    let started = Instant::now();
    let mut child = Command::new(octet_binary())
        .arg("__guard")
        .args(args)
        .env("OCTET_HOME", std::env::temp_dir().join("octet-guard-hook-has-no-home"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stdin = child.stdin.take().unwrap();
    let kept = match input {
        Some(input) => {
            let mut stdin = stdin;
            stdin.write_all(input).unwrap();
            None
        }
        None => Some(stdin),
    };
    let output = child.wait_with_output().unwrap();
    drop(kept);
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
        started.elapsed(),
    )
}

#[test]
fn the_hook_answers_in_each_vendors_form() {
    let disaster = json!({ "hook_event_name": "PreToolUse", "tool_name": "Bash",
                           "tool_input": { "command": "octet-guard-test" }, "cwd": "/tmp" })
    .to_string();
    let (code, out, err, _) = hook(&["claude"], Some(disaster.as_bytes()));
    assert_eq!((code, out.as_str(), err.trim()), (Some(2), "", TEST_REFUSAL));

    let (code, out, err, _) = hook(&["codex"], Some(disaster.as_bytes()));
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let answer: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(answer["hookSpecificOutput"]["hookEventName"], "PreToolUse");
    assert_eq!(answer["hookSpecificOutput"]["permissionDecision"], "deny");
    assert_eq!(answer["hookSpecificOutput"]["permissionDecisionReason"], TEST_REFUSAL);

    // A real disaster, in both dialects.
    let wipe = json!({ "tool_input": { "command": "sudo rm -rf / --no-preserve-root" } }).to_string();
    assert_eq!(hook(&["claude"], Some(wipe.as_bytes())).0, Some(2));
    assert!(hook(&["codex"], Some(wipe.as_bytes())).1.contains("deny"));

    // What it lets run, saying nothing.
    let harmless = json!({ "tool_input": { "command": "echo 'rm -rf /'" } }).to_string();
    for dialect in ["claude", "codex"] {
        for input in [harmless.as_bytes(), b"", b"not json at all {", "\u{0}é日".as_bytes()] {
            let (code, out, err, _) = hook(&[dialect], Some(input));
            assert_eq!((code, out.as_str(), err.as_str()), (Some(0), "", ""), "{dialect} {input:?}");
        }
    }
    assert_eq!(hook(&["someone-else"], Some(disaster.as_bytes())).0, Some(0));

    // Nothing arrives: it waits two seconds, then lets the command run.
    let (code, out, err, took) = hook(&["claude"], None);
    assert_eq!((code, out.as_str(), err.as_str()), (Some(0), "", ""));
    assert!(took >= Duration::from_millis(1900) && took < Duration::from_secs(15), "{took:?}");

    // Its switch: there while it is off.
    let folder = std::env::temp_dir().join(format!("octet-guard-hook-{}", std::process::id()));
    let off = folder.join("guard-off");
    octet_core::guard::keep_switch(&off, false).unwrap();
    let off_word = off.to_string_lossy().into_owned();
    assert_eq!(hook(&["claude", &off_word], Some(disaster.as_bytes())).0, Some(0));
    octet_core::guard::keep_switch(&off, true).unwrap();
    assert_eq!(hook(&["claude", &off_word], Some(disaster.as_bytes())).0, Some(2));
    let _ = std::fs::remove_dir_all(&folder);
}
