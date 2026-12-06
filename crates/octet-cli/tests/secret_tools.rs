//! The AI's secret tools, end to end: the engine, Octet's tool server and
//! the stand-in AI, as `project_servers.rs` drives the server tools. Each
//! command is written for this computer's shell (`cfg!`): Windows
//! PowerShell here, sh on GitHub's Linux machine.
//!
//! **Fenced from the person's key store:** every process of this test
//! program, the test itself included, runs with `OCTET_SECRET_STORE=file`
//! (`common::setup`, before anything else), so every value and the lock go
//! into the test's scratch home as files; `fenced()` checks it before
//! anything is kept. Every value and passphrase here is made up and says
//! so, and none is ever printed: what the AI is told is checked against
//! every value, in each disguise, before any assertion could print it.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use common::*;
use octet_core::event::{ApprovalDecision, Event, EventKind};
use octet_core::model::PermissionMode;
use octet_core::proto::ServerRule;
use serde_json::{json, Value};

const PASSPHRASE: &str = "not-a-real-passphrase-for-tools";
const VALUE: &str = "not-a-real-secret-api-token-3f9a";
const DB_VALUE: &str = "not-a-real-secret-db-password-81c4";
const NEW_DB_VALUE: &str = "not-a-real-secret-db-password-d07e";
const STORE_VALUE: &str = "not-a-real-secret-called-store-5b19";

/// The key store of every process here is files in the scratch home.
fn fenced() {
    let store = std::env::var("OCTET_SECRET_STORE").unwrap_or_default();
    assert_eq!(store, "file", "the key store is not fenced: {store:?}");
}

/// A command for this computer's shell.
fn shell(powershell: &str, sh: &str) -> String {
    if cfg!(windows) { powershell } else { sh }.to_string()
}

/// A value as it is, and in base64 (both alphabets, with and without
/// padding) and hex (both cases).
fn disguises(value: &str) -> Vec<String> {
    use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
    let hex: String = value.bytes().map(|byte| format!("{byte:02x}")).collect();
    let mut needles = vec![value.to_string(), hex.clone(), hex.to_uppercase()];
    for engine in [STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD] {
        needles.push(engine.encode(value));
    }
    needles
}

/// Every value and the passphrase, in each disguise.
fn needles() -> Vec<String> {
    [VALUE, DB_VALUE, NEW_DB_VALUE, STORE_VALUE, PASSPHRASE]
        .iter()
        .flat_map(|value| disguises(value))
        .collect()
}

/// Panic, without saying it, if `text` holds a value or the passphrase.
fn holds_none(text: &str) {
    assert!(
        !needles().iter().any(|needle| text.contains(needle.as_str())),
        "a value or the passphrase was shown"
    );
}

/// Every file under `root` that holds one of `needles`: (file, which one,
/// by its number in `needles`: never the needle itself).
fn found_in_files(root: &Path, needles: &[String]) -> Vec<(PathBuf, usize)> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_file() {
                let Ok(bytes) = std::fs::read(&path) else { continue };
                let text = String::from_utf8_lossy(&bytes);
                for (number, needle) in needles.iter().enumerate() {
                    if text.contains(needle.as_str()) {
                        found.push((path.clone(), number));
                    }
                }
            }
        }
    }
    found
}

/// The questions in some events: (id, tool, summary, detail).
fn questions(events: &[Event]) -> Vec<(String, String, String, String)> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::ApprovalRequest { id, tool, summary, detail } => Some((
                id.clone(),
                tool.clone(),
                summary.clone(),
                detail.as_str().unwrap_or_default().to_string(),
            )),
            _ => None,
        })
        .collect()
}

/// What the one tool of a turn said, and whether it failed (checked for
/// values before anything else is done with it).
fn tool_said(events: &[Event]) -> (bool, String) {
    let said = answer(events);
    holds_none(&said);
    for (marker, failed) in [(" failed:\n", true), (" said:\n", false)] {
        if let Some(at) = said.find(marker) {
            return (failed, said[at + marker.len()..].trim().to_string());
        }
    }
    panic!("no tool answered: {said}");
}

/// A command's result, as the AI is told it.
fn ran(events: &[Event]) -> Value {
    let (failed, text) = tool_said(events);
    let value: Value = serde_json::Deserializer::from_str(&text)
        .into_iter::<Value>()
        .next()
        .unwrap_or_else(|| panic!("not a result: {text}"))
        .unwrap_or_else(|err| panic!("not a result ({err}): {text}"));
    assert_eq!(failed, value["timed_out"] == true, "{text}");
    value
}

/// The lines of an output, without their ends.
fn lines(output: &Value) -> Vec<String> {
    output.as_str().unwrap_or_default().lines().map(|line| line.trim_end().to_string()).collect()
}

/// Ask the AI to use a tool, and wait for Octet's question about it.
async fn asked(h: &mut Harness, thread: &str, cue: &str) -> (Vec<Event>, (String, String, String, String)) {
    h.client.send(thread, cue).await.unwrap();
    let events = h.until(thread, |kind| matches!(kind, EventKind::ApprovalRequest { .. })).await;
    let question = questions(&events).pop().unwrap();
    (events, question)
}

/// Answer the question, and the rest of the turn.
async fn answered(h: &mut Harness, thread: &str, mut events: Vec<Event>, id: &str, yes: bool) -> Vec<Event> {
    let decision = if yes { ApprovalDecision::Allow } else { ApprovalDecision::Deny };
    h.client.approve(thread, id, decision).await.unwrap();
    events.extend(h.turn(thread).await);
    events
}

/// `[secret:run …]` for this command.
fn run(command: &str) -> String {
    format!("[secret:run {}]", json!({ "command": command }))
}

/// A command that uses `name` and prints nothing.
fn uses(name: &str) -> String {
    shell(&format!("$null = \"$secret({name})\""), &format!(": \"$secret({name})\""))
}

/// The person's two secrets: `api-token` asked about every time,
/// `db-password` once per thread.
async fn two_secrets(h: &Harness) {
    h.client.secret_passphrase(None, Some(PASSPHRASE)).await.unwrap();
    h.client.secret_add("api-token", "the staging API", ServerRule::Ask, VALUE).await.unwrap();
    h.client.secret_add("db-password", "", ServerRule::Thread, DB_VALUE).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_ai_uses_a_secret_only_after_asking_and_never_sees_it() {
    let mut h = Harness::start("secret-tools").await;
    fenced();
    h.account("claude", "main").await;
    two_secrets(&h).await;

    // The program is handed both tools; the list is not asked about.
    let thread = h.thread().await;
    let tools = answer(&h.ask(&thread, "[tools]").await);
    for tool in octet_backend::SECRET_TOOLS {
        assert!(tools.contains(tool), "{tools}");
    }
    let events = h.ask(&thread, "[secret:list]").await;
    assert!(questions(&events).is_empty());
    let (failed, text) = tool_said(&events);
    assert!(!failed, "{text}");
    let list: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        list,
        json!({ "secrets": [
            { "name": "api-token", "note": "the staging API", "ask": "every" },
            { "name": "db-password", "note": "", "ask": "thread" },
        ], "locked": false })
    );

    // The first use: asked, with the command as the AI wrote it. The value
    // reaches the command (its length and the sum of its bytes), which
    // runs in the thread's folder.
    let check = shell(
        "$v = \"$secret(api-token)\"; Write-Output $v.Length; \
         Write-Output ([Text.Encoding]::UTF8.GetBytes($v) | Measure-Object -Sum).Sum; Write-Output (Get-Location).Path",
        "v=\"$secret(api-token)\"; printf '%s\\n' \"${#v}\"; \
         printf '%s' \"$v\" | od -An -tu1 | tr -s ' ' '\\n' | awk '{s+=$1} END {print s}'; pwd",
    );
    let (events, (id, tool, summary, detail)) = asked(&mut h, &thread, &run(&check)).await;
    assert!(id.starts_with("octet-secret-"), "{id}");
    assert_eq!(
        (tool.as_str(), summary.as_str(), detail.as_str()),
        ("secret_run", "Run a command with the secret api-token", check.as_str())
    );
    let result = ran(&answered(&mut h, &thread, events, &id, true).await);
    assert_eq!(result["exit_code"], 0, "{result}");
    let printed = lines(&result["stdout"]);
    let sum: u64 = VALUE.bytes().map(u64::from).sum();
    assert_eq!(printed[..2], [VALUE.len().to_string(), sum.to_string()], "{result}");
    assert_eq!(
        std::fs::canonicalize(&printed[2]).unwrap(),
        std::fs::canonicalize(&h.project).unwrap(),
        "{result}"
    );

    // Printed as it is, in base64 and in hex, and as an error: the AI
    // reads the secret's name each time. Each use is asked again.
    let shown = shell(
        "$v = \"$secret(api-token)\"; Write-Output $v; \
         Write-Output ([Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($v))); \
         Write-Output (-join ([Text.Encoding]::UTF8.GetBytes($v) | ForEach-Object { $_.ToString('x2') })); \
         [Console]::Error.WriteLine($v)",
        "v=\"$secret(api-token)\"; echo \"$v\"; printf '%s' \"$v\" | base64; \
         printf '%s' \"$v\" | od -An -tx1 | tr -d ' \\n'; echo; echo \"$v\" >&2",
    );
    let (events, (id, ..)) = asked(&mut h, &thread, &run(&shown)).await;
    let result = ran(&answered(&mut h, &thread, events, &id, true).await);
    assert_eq!(lines(&result["stdout"]), ["[secret api-token]"; 3], "{result}");
    assert_eq!(lines(&result["stderr"]), ["[secret api-token]"], "{result}");
    assert_eq!((result["exit_code"].as_i64(), result["cut"].as_bool()), (Some(0), Some(false)), "{result}");
    // The thread's stored events hold the name where the value stood.
    let stored = serde_json::to_string(&h.history(&thread).await).unwrap();
    holds_none(&stored);
    assert!(stored.contains("[secret api-token]"));

    // A no runs nothing.
    let touch = shell(
        "$null = \"$secret(api-token)\"; New-Item -ItemType File denied.txt | Out-Null",
        ": \"$secret(api-token)\"; touch denied.txt",
    );
    let (events, (id, ..)) = asked(&mut h, &thread, &run(&touch)).await;
    let events = answered(&mut h, &thread, events, &id, false).await;
    assert_eq!(tool_said(&events), (true, "The person said no.".to_string()));
    assert!(!h.project.join("denied.txt").exists());

    // Two secrets, one question; the yes for db-password holds in this
    // thread from then on.
    let both = shell(
        "Write-Output \"$secret(api-token)/$secret(db-password)\"",
        "echo \"$secret(api-token)/$secret(db-password)\"",
    );
    let (events, (id, _, summary, detail)) = asked(&mut h, &thread, &run(&both)).await;
    assert_eq!(
        (summary.as_str(), detail.as_str()),
        ("Run a command with the secrets api-token and db-password", both.as_str())
    );
    let result = ran(&answered(&mut h, &thread, events, &id, true).await);
    assert_eq!(lines(&result["stdout"]), ["[secret api-token]/[secret db-password]"], "{result}");
    // Only this command's own secrets are in its environment.
    let variables = shell(
        "$null = \"$secret(db-password)\"; (Get-ChildItem env: | Where-Object { $_.Name -like 'OCTET_SECRET_VALUE_*' } \
         | ForEach-Object { $_.Name }) -join ','",
        ": \"$secret(db-password)\"; env | cut -d= -f1 | grep '^OCTET_SECRET_VALUE_' | sort | paste -sd, -",
    );
    let events = h.ask(&thread, &run(&variables)).await;
    assert!(questions(&events).is_empty(), "once per thread: not asked again");
    assert_eq!(lines(&ran(&events)["stdout"]), ["OCTET_SECRET_VALUE_DB_PASSWORD"]);
    // A secret may be called `store`: its value reaches the command, and
    // Octet's own setting of where the key store is stays as it was.
    h.client.secret_add("store", "", ServerRule::Ask, STORE_VALUE).await.unwrap();
    let store = shell(
        "$v = \"$secret(store)\"; Write-Output $v.Length; Write-Output $env:OCTET_SECRET_STORE",
        "v=\"$secret(store)\"; printf '%s\\n' \"${#v}\"; printf '%s\\n' \"$OCTET_SECRET_STORE\"",
    );
    let (events, (id, _, summary, _)) = asked(&mut h, &thread, &run(&store)).await;
    assert_eq!(summary, "Run a command with the secret store");
    let result = ran(&answered(&mut h, &thread, events, &id, true).await);
    let setting = std::env::var("OCTET_SECRET_STORE").unwrap();
    assert_eq!(lines(&result["stdout"]), [STORE_VALUE.len().to_string(), setting], "{result}");
    // The AI's program itself never has one.
    let env = answer(&h.ask(&thread, "[env]").await);
    assert!(env.contains("leaked=[]"), "{env}");

    // A new value is asked about again, once.
    h.client.secret_set("db-password", NEW_DB_VALUE).await.unwrap();
    let print_db = shell("Write-Output \"$secret(db-password)\"", "echo \"$secret(db-password)\"");
    let (events, (id, _, summary, _)) = asked(&mut h, &thread, &run(&print_db)).await;
    assert_eq!(summary, "Run a command with the secret db-password");
    assert_eq!(
        lines(&ran(&answered(&mut h, &thread, events, &id, true).await)["stdout"]),
        ["[secret db-password]"]
    );
    let events = h.ask(&thread, &run(&print_db)).await;
    assert!(questions(&events).is_empty());
    assert_eq!(lines(&ran(&events)["stdout"]), ["[secret db-password]"]);
    // Another thread is asked; an archived thread forgets its yes.
    let second = h.thread().await;
    let (events, (id, ..)) = asked(&mut h, &second, &run(&uses("db-password"))).await;
    assert_eq!(ran(&answered(&mut h, &second, events, &id, true).await)["exit_code"], 0);
    h.wait_idle(&thread).await;
    h.client.archive(&thread, true).await.unwrap();
    tokio::time::sleep(Duration::from_millis(2500)).await;
    h.client.archive(&thread, false).await.unwrap();
    let (events, (id, ..)) = asked(&mut h, &thread, &run(&uses("db-password"))).await;
    assert_eq!(ran(&answered(&mut h, &thread, events, &id, true).await)["exit_code"], 0);

    // Full auto still asks.
    h.client.set_permission(&thread, PermissionMode::FullAuto).await.unwrap();
    let (events, (id, ..)) = asked(&mut h, &thread, &run(&uses("api-token"))).await;
    assert_eq!(ran(&answered(&mut h, &thread, events, &id, true).await)["exit_code"], 0);

    // A command that never ends is ended at its time.
    let forever = shell(
        "$null = \"$secret(api-token)\"; Start-Sleep -Seconds 60",
        ": \"$secret(api-token)\"; sleep 60",
    );
    let cue = format!("[secret:run {}]", json!({ "command": forever, "timeout_secs": 1 }));
    let (events, (id, ..)) = asked(&mut h, &thread, &cue).await;
    let result = ran(&answered(&mut h, &thread, events, &id, true).await);
    assert_eq!((result["timed_out"].as_bool(), result["exit_code"].as_i64()), (Some(true), None), "{result}");
    assert!(
        result["note"]
            .as_str()
            .unwrap()
            .starts_with("The command was still running after 1 seconds; Octet ended it."),
        "{result}"
    );

    // Without a turn, the tools say so.
    h.wait_idle(&thread).await;
    let idle = h.client.secret_tool(&thread, "secret_list", json!({})).await.unwrap_err().to_string();
    assert_eq!(idle, "The secret tools work only while this thread's AI is working.");

    // No value and not the passphrase is in any file of Octet's home (logs,
    // events, settings, kept requests), of the project, or in what the AI's
    // program was started with (`fake-record.jsonl`).
    assert!(!h.fake_record().is_empty());
    let leaks = found_in_files(&h.scratch(), &needles());
    assert!(leaks.is_empty(), "{leaks:?}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_secret_is_refused_where_it_cannot_be_used() {
    let mut h = Harness::start("secret-refused").await;
    fenced();
    h.account("claude", "main").await;
    h.account("codex", "work").await;
    let thread = h.thread().await;
    let refused = |events: &[Event], sentence: &str| {
        assert!(questions(events).is_empty(), "refused before anything is asked");
        assert_eq!(tool_said(events), (true, sentence.to_string()));
    };

    // No secrets at all yet.
    let events = h.ask(&thread, &run(&uses("api-token"))).await;
    refused(&events, "There are no secrets on this computer yet.");
    let events = h.ask(&thread, "[secret:list]").await;
    assert_eq!(
        serde_json::from_str::<Value>(&tool_said(&events).1).unwrap(),
        json!({ "secrets": [], "locked": false })
    );

    two_secrets(&h).await;
    // A name that is not one, one in single quotes, none at all.
    let events = h.ask(&thread, &run(&uses("nope"))).await;
    refused(&events, "There is no secret called nope. The secrets here are: api-token, db-password.");
    let quoted = shell("Write-Output '$secret(api-token)'", "echo '$secret(api-token)'");
    let events = h.ask(&thread, &run(&quoted)).await;
    refused(
        &events,
        "$secret(api-token) stands inside single quotes, where the shell would not fill it in. Use double quotes.",
    );
    let events = h.ask(&thread, &run("echo hi")).await;
    refused(
        &events,
        "The command names no secret. Write $secret(name) where the value belongs, or use your own shell.",
    );

    // A thread that plans, and a sub-agent that may only look.
    h.client.set_permission(&thread, PermissionMode::Plan).await.unwrap();
    let events = h.ask(&thread, &run(&uses("api-token"))).await;
    refused(&events, "This thread is planning, so it cannot use a secret.");
    h.client.set_permission(&thread, PermissionMode::Ask).await.unwrap();
    let catalog = h.client.catalog(false).await.unwrap();
    let parent =
        h.client.create_thread(&h.project, catalog[0].default_target(), None, None).await.unwrap().meta.id;
    h.client.subscribe(&parent, 0).await.unwrap();
    let delegated = format!("[delegate:code-reviewer:codex] {}", run(&uses("api-token")));
    let said = answer(&h.ask(&parent, &delegated).await);
    holds_none(&said);
    assert!(said.contains("This thread may only look, so it cannot use a secret."), "{said}");

    // Locked: the AI is told each time, the person once in the thread.
    h.client.secret_lock().await.unwrap();
    let locked = "The secrets are locked. The person has to unlock them at this computer first.";
    let mut events = Vec::new();
    for name in ["api-token", "db-password"] {
        let turn = h.ask(&thread, &run(&uses(name))).await;
        refused(&turn, locked);
        events.extend(turn);
    }
    let told: Vec<&String> = events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::Info { text } if text.contains("the secrets are locked") => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0].starts_with("The AI asked to use a secret, but the secrets are locked. Unlock them on ")
            && told[0].ends_with("in Settings → Secrets, or with `octet secret unlock` in a terminal."),
        "{}",
        told[0]
    );
    let events = h.ask(&thread, "[secret:list]").await;
    assert_eq!(serde_json::from_str::<Value>(&tool_said(&events).1).unwrap()["locked"], true);
    h.client.secret_unlock(PASSPHRASE).await.unwrap();
    let (events, (id, ..)) = asked(&mut h, &thread, &run(&uses("api-token"))).await;
    assert_eq!(ran(&answered(&mut h, &thread, events, &id, true).await)["exit_code"], 0);

    let leaks = found_in_files(&h.scratch(), &needles());
    assert!(leaks.is_empty(), "{leaks:?}");
    h.finish().await;
}
