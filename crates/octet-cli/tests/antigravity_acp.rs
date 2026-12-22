//! Antigravity driven over ACP (`agy acp`) through the one ACP adapter,
//! and its old way of being run when that cannot be: the real engine and
//! runners, with the fake agent playing `agy acp` (see its `acp`).

mod common;

use std::path::{Path, PathBuf};

use common::*;
use octet_core::event::{ApprovalDecision, ErrorKind, Event, EventKind, StopReason};
use octet_core::model::{PermissionMode, ProviderCatalog, Target, WaitReason};
use octet_core::proto::Notification;
use serde_json::Value;

/// Variables Antigravity must not see, set for every Octet process of this
/// test program (some in odd letter case, which must not matter).
const STRAY: [(&str, &str); 11] = [
    ("GEMINI_API_KEY", "stray-key"),
    ("Google_Api_Key", "stray-key"),
    ("GOOGLE_APPLICATION_CREDENTIALS", "stray.json"),
    ("GOOGLE_CLOUD_PROJECT", "stray-project"),
    ("GOOGLE_GENAI_USE_VERTEXAI", "true"),
    ("CLOUDSDK_CORE_PROJECT", "stray-project"),
    ("AGY_ACP_ENABLE_OAUTH", "1"),
    ("agy_acp_force_file_storage", "1"),
    ("ANTIGRAVITY_HARNESS_PATH", "stray-harness"),
    // Shorter waits for every test of this program (debug builds only):
    // a request 12 s instead of 60, a session's start 30 s instead of 150,
    // so that a session that takes longer than a request may still start.
    ("OCTET_RPC_UNIT_MS", "200"),
    ("OCTET_ACP_START_UNIT_MS", "200"),
];

async fn start(name: &str) -> Harness {
    let h = Harness::start_with(name, &STRAY).await;
    // These tests are about its threads: no check of its limits after a turn
    // (an Antigravity without a status line for one session; see `agy_usage`).
    cue(&h, "fake-agy-no-settings");
    h
}

/// A new thread on Antigravity, already being followed.
async fn thread_on(h: &Harness, target: Target, permission: Option<PermissionMode>) -> String {
    let thread = h.client.create_thread(&h.project, Some(target), None, permission).await.unwrap().meta.id;
    h.client.subscribe(&thread, 0).await.unwrap();
    thread
}

fn agy() -> Target {
    Target::new("antigravity", "default")
}

/// Leave a cue for the fake Antigravity in Octet's home.
fn cue(h: &Harness, name: &str) {
    std::fs::write(h.paths.root().join(name), "").unwrap();
}

/// Everything the fake `agy acp` of this test wrote down so far.
fn record(h: &Harness) -> Vec<Value> {
    std::fs::read_to_string(h.agy_home().join("acp-record.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

fn starts(h: &Harness) -> Vec<Value> {
    record(h).into_iter().filter_map(|entry| entry.get("start").cloned()).collect()
}

fn sent(h: &Harness, method: &str) -> Vec<Value> {
    record(h)
        .into_iter()
        .filter(|entry| entry["method"] == method)
        .map(|entry| entry["params"].clone())
        .collect()
}

/// The lines the thread says itself: in the conversation, and aside (notes).
fn infos(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::Info { text } | EventKind::Note { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// Only the notes: what is said aside, about how the thread runs here.
fn notes(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::Note { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn approvals(events: &[Event]) -> Vec<(String, String)> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::ApprovalRequest { id, tool, .. } => Some((id.clone(), tool.clone())),
            _ => None,
        })
        .collect()
}

/// Send, answer the one question it leads to, wait for the end of the turn.
async fn ask_and_decide(h: &mut Harness, thread: &str, text: &str, decision: ApprovalDecision) -> Vec<Event> {
    h.client.send(thread, text).await.unwrap();
    let mut events = h.until(thread, |kind| matches!(kind, EventKind::ApprovalRequest { .. })).await;
    let (id, _) = approvals(&events).pop().unwrap();
    h.client.approve(thread, &id, decision).await.unwrap();
    events.extend(h.turn(thread).await);
    events
}

/// The folders Antigravity's starts have in Octet's folder for these.
fn temp_folders(h: &Harness) -> Vec<PathBuf> {
    std::fs::read_dir(h.paths.program_temp_dir())
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default()
}

/// Wait until `folder` is gone.
async fn gone(folder: &Path) {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while folder.exists() {
        assert!(tokio::time::Instant::now() < deadline, "{} is still there", folder.display());
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

/// How the note about the old way begins, and its two endings.
const OLD_WAY: &str =
    "Antigravity is running in its older, simpler way here, so it cannot ask for your OK or take a message while it works.";
const TOO_OLD: &str =
    " This version of Antigravity is too old for the newer way; updating Antigravity fixes it.";
const NOT_STARTED: &str = " Its newer way did not start: ";

/// What the old way's stand-in was asked to do with `agy -p`: never anything.
fn printed(h: &Harness) -> Vec<Value> {
    old_record(h).into_iter().filter(|entry| entry.get("print").is_some()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_on_antigravity_goes_through_acp_with_an_environment_of_its_own() {
    let mut h = start("agy-acp").await;
    h.account("antigravity", "google").await;
    let thread = h.thread().await;
    assert_eq!(h.snapshot(&thread).await.meta.target.provider, "antigravity");

    let events = h.ask(&thread, "hello there").await;
    assert_eq!(answer(&events), "You said: hello there");
    assert_eq!(stop_reason(&events), StopReason::Completed);
    assert!(errors(&events).is_empty(), "{:?}", errors(&events));
    assert!(notes(&h.history(&thread).await).is_empty(), "{:?}", notes(&h.history(&thread).await));

    // Started as `agy acp`, with the update switched off and none of the
    // variables that would point it at another Google account or project,
    // although every one of them is set for Octet.
    let started = starts(&h);
    assert_eq!(started.len(), 1, "{started:?}");
    let start = &started[0];
    // `--disable-telemetry` because its help lists it.
    assert_eq!(start["args"], serde_json::json!(["acp", "--disable-telemetry"]));
    assert_eq!(start["update"], "true");
    assert_eq!(start["present"], serde_json::json!([]), "{start}");
    if std::env::var_os("BROWSER").is_none() {
        assert_eq!(start["browser"], false, "Octet sets no BROWSER for it");
    }
    if std::env::var_os("SSH_CONNECTION").is_none() {
        assert_eq!(start["ssh"], false, "Octet pretends no SSH connection");
    }
    // Its temporary files go to a folder of this start's own, in Octet's home.
    let temp = PathBuf::from(start["temp"].as_str().expect("a temporary folder"));
    assert_eq!(temp.parent(), Some(h.paths.program_temp_dir().as_path()), "{}", temp.display());
    let name = temp.file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with("agy-") && name.len() == "agy-".len() + 8, "{name}");
    if cfg!(windows) {
        assert_eq!(start["tmp"], start["temp"]);
    }
    assert_eq!(start["unpacked"], true);
    assert!(temp.join("fake-agy-unpacked").is_dir(), "in use while the program runs");

    // Over ACP: one handshake, no sign-in of Octet's own, a session in the
    // project with Octet's tool server.
    assert_eq!(sent(&h, "initialize").len(), 1);
    assert!(sent(&h, "authenticate").is_empty(), "Octet must not start a Google sign-in");
    // Nor a turn of its own to see whether it is signed in (`agy -p /usage`).
    assert!(printed(&h).is_empty(), "{:?}", printed(&h));
    let opened = sent(&h, "session/new");
    assert_eq!(opened.len(), 1, "{opened:?}");
    assert_eq!(Path::new(opened[0]["cwd"].as_str().unwrap()), h.project);
    assert_eq!(opened[0]["mcpServers"][0]["name"], "octet");
    let snapshot = h.wait_idle(&thread).await;
    assert!(snapshot.meta.backend_session().is_some(), "the session id is kept");

    // The program stopped: its folder goes, with what it unpacked there.
    h.restart_runner(&thread).await;
    gone(&temp).await;
    assert!(temp_folders(&h).is_empty(), "{:?}", temp_folders(&h));

    // The next start continues the same session, in a folder of its own.
    let events = h.ask(&thread, "[session]").await;
    assert!(answer(&events).contains("resumed=true"), "{}", answer(&events));
    assert_eq!(sent(&h, "session/resume").len(), 1);
    let started = starts(&h);
    assert_eq!(started.len(), 2);
    assert_ne!(started[1]["temp"], started[0]["temp"]);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_a_dead_start_left_behind_goes_at_the_next_start() {
    let mut h = start("agy-acp-left").await;
    h.account("antigravity", "google").await;
    // What a start that died left: its lock file is there, nobody holds it.
    let left = h.paths.program_temp_dir().join("agy-deadbeef");
    std::fs::create_dir_all(left.join("unpacked")).unwrap();
    std::fs::write(left.join(".octet-lock"), "").unwrap();
    std::fs::write(left.join("unpacked").join("big.bin"), "x").unwrap();
    // Not one of these folders: left alone.
    let other = h.paths.program_temp_dir().join("keep-me");
    std::fs::create_dir_all(&other).unwrap();

    let thread = h.thread().await;
    assert_eq!(answer(&h.ask(&thread, "hello").await), "You said: hello");
    assert!(!left.exists(), "the folder left behind is cleared");
    assert!(other.exists());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn it_asks_in_ask_mode_and_gets_the_answer() {
    let mut h = start("agy-acp-ask").await;
    h.account("antigravity", "google").await;
    let thread = thread_on(&h, agy(), Some(PermissionMode::Ask)).await;

    let events = ask_and_decide(&mut h, &thread, "[run]", ApprovalDecision::Allow).await;
    assert_eq!(answer(&events), "The command printed hi.");
    assert!(
        events.iter().any(|event| matches!(
            &event.kind,
            EventKind::ApprovalResolved { decision: ApprovalDecision::Allow, .. }
        )),
        "{events:?}"
    );
    let events = ask_and_decide(&mut h, &thread, "[write:no.txt=x]", ApprovalDecision::Deny).await;
    assert_eq!(answer(&events), "Did not write no.txt.");
    assert!(!h.project.join("no.txt").exists());
    // The answers, as the program got them.
    let chosen: Vec<Value> = record(&h)
        .into_iter()
        .filter(|entry| !entry["response"].is_null())
        .map(|entry| entry["result"]["outcome"]["optionId"].clone())
        .collect();
    assert_eq!(chosen, ["allow", "reject"]);
    // Nothing said it cannot ask.
    assert!(infos(&h.history(&thread).await).iter().all(|text| !text.contains("cannot ask")));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn octets_tools_are_offered_to_it() {
    let mut h = start("agy-acp-tools").await;
    h.account("antigravity", "google").await;
    let thread = thread_on(&h, agy(), None).await;

    let text = answer(&h.ask(&thread, "[tools]").await);
    assert!(text.starts_with("tools="), "{text}");
    let tools: Vec<&str> = text["tools=".len()..].split(',').collect();
    assert!(tools.contains(&"delegate"), "{tools:?}");
    assert!(tools.iter().any(|tool| tool.starts_with("browser_")), "{tools:?}");

    // A sub-agent, on Antigravity too: a reviewer that may only look.
    let text = answer(&h.ask(&thread, "[delegate:code-reviewer:antigravity] [access] look at this").await);
    assert!(text.starts_with("Delegate said:") && text.contains("access=read-only"), "{text}");
    let threads = h.client.threads(true).await.unwrap();
    let child = threads.iter().find(|other| other.meta.parent.as_deref() == Some(thread.as_str())).unwrap();
    assert_eq!(child.meta.target.provider, "antigravity");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_guard_turns_down_its_test_command() {
    let mut h = start("agy-acp-guard").await;
    h.account("antigravity", "google").await;
    let thread = thread_on(&h, agy(), Some(PermissionMode::FullAuto)).await;

    let events = h.ask(&thread, "[run:octet-guard-test]").await;
    assert_eq!(answer(&events), "I did not run the command.");
    let said = infos(&events);
    assert!(
        said.iter().any(|text| text.starts_with("Octet's guard turned down the command `octet-guard-test`")),
        "{said:?}"
    );
    assert_eq!(answer(&h.ask(&thread, "[run:echo harmless]").await), "The command printed hi.");
    h.finish().await;
}

/// The settings Octet changed on the sessions, in order: `(id, value)`.
fn config_changes(h: &Harness) -> Vec<(String, String)> {
    sent(h, "session/set_config_option")
        .into_iter()
        .filter(|params| params["configId"] != "mode")
        .map(|params| (params["configId"].as_str().unwrap().into(), params["value"].as_str().unwrap().into()))
        .collect()
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(id, value)| (id.to_string(), value.to_string())).collect()
}

fn target(model: &str, effort: Option<&str>) -> Target {
    let mut target = Target::new("antigravity", model);
    target.effort = effort.map(str::to_string);
    target
}

#[tokio::test(flavor = "multi_thread")]
async fn a_family_with_an_effort_and_a_kept_variant_both_run_over_acp_without_a_note() {
    let mut h = start("agy-acp-model").await;
    h.account("antigravity", "google").await;

    // Its first family at "high", where a session of 1.5.17 starts.
    let thread = thread_on(&h, target("gemini-fake-pro", Some("high")), None).await;
    assert_eq!(answer(&h.ask(&thread, "[model]").await), "model=gemini-fake-pro effort=high");
    assert!(notes(&h.history(&thread).await).is_empty(), "{:?}", notes(&h.history(&thread).await));
    // A thread that still names the variant, as threads kept it before.
    let thread = thread_on(&h, target("gemini-fake-pro-high", None), None).await;
    assert_eq!(answer(&h.ask(&thread, "[model]").await), "model=gemini-fake-pro effort=high");
    assert!(notes(&h.history(&thread).await).is_empty(), "{:?}", notes(&h.history(&thread).await));
    assert!(config_changes(&h).is_empty(), "nothing to change: {:?}", config_changes(&h));

    // Another family with an effort: the family, then its level.
    let thread = thread_on(&h, target("gemini-fake-flash", Some("low")), None).await;
    assert_eq!(answer(&h.ask(&thread, "[model]").await), "model=gemini-fake-flash effort=low");
    assert!(notes(&h.history(&thread).await).is_empty(), "{:?}", notes(&h.history(&thread).await));
    assert_eq!(config_changes(&h), pairs(&[("model", "gemini-fake-flash"), ("thought_level", "low")]));
    // A kept variant of it: its family, and its level as the effort.
    let thread = thread_on(&h, target("gemini-fake-flash-medium", None), None).await;
    assert_eq!(answer(&h.ask(&thread, "[model]").await), "model=gemini-fake-flash effort=medium");
    assert!(notes(&h.history(&thread).await).is_empty(), "{:?}", notes(&h.history(&thread).await));
    assert_eq!(
        config_changes(&h)[2..],
        pairs(&[("model", "gemini-fake-flash"), ("thought_level", "medium")])
    );
    // What the thread keeps is not rewritten.
    assert_eq!(h.snapshot(&thread).await.meta.target.model, "gemini-fake-flash-medium");
    // The thread's own effort comes before the level a variant names.
    let thread = thread_on(&h, target("gemini-fake-flash-medium", Some("high")), None).await;
    assert_eq!(answer(&h.ask(&thread, "[model]").await), "model=gemini-fake-flash effort=high");
    // An effort the model does not have is left out, without a word.
    let thread = thread_on(&h, target("gemini-fake-orchestrator", Some("xhigh")), None).await;
    let events = h.ask(&thread, "[model]").await;
    assert_eq!(answer(&events), "model=gemini-fake-orchestrator effort=none");
    assert!(errors(&events).is_empty(), "{:?}", errors(&events));
    assert!(notes(&h.history(&thread).await).is_empty(), "{:?}", notes(&h.history(&thread).await));
    let changes = config_changes(&h);
    assert_eq!(changes.last(), pairs(&[("model", "gemini-fake-orchestrator")]).first(), "{changes:?}");

    // Every one of them over ACP: the old way was never started.
    assert!(old_starts(&h).is_empty(), "{:?}", old_starts(&h));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_the_account_does_not_have_fails_the_turn_and_stays_on_acp() {
    let mut h = start("agy-acp-no-model").await;
    h.account("antigravity", "google").await;
    let thread = thread_on(&h, target("gemini-old-only", Some("high")), None).await;
    let events = h.ask(&thread, "[model]").await;
    assert_eq!(stop_reason(&events), StopReason::Failed);
    let said: Vec<String> = errors(&events).into_iter().map(|(_, text)| text).collect();
    assert_eq!(
        said,
        ["Antigravity does not offer the model gemini-old-only to this account. Choose another model for this thread."]
    );
    assert!(notes(&h.history(&thread).await).is_empty(), "{:?}", notes(&h.history(&thread).await));
    assert!(old_starts(&h).is_empty(), "never the old way: {:?}", old_starts(&h));
    assert_eq!(starts(&h).len(), 1);

    // Another model chosen: the same thread carries on over ACP.
    h.client.set_target(&thread, target("gemini-fake-flash", None)).await.unwrap();
    assert_eq!(answer(&h.ask(&thread, "[model]").await), "model=gemini-fake-flash effort=high");
    assert!(old_starts(&h).is_empty(), "{:?}", old_starts(&h));
    assert!(notes(&h.history(&thread).await).is_empty(), "{:?}", notes(&h.history(&thread).await));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_that_takes_longer_than_a_request_still_starts_over_acp() {
    let mut h = start("agy-acp-slow-session").await;
    h.account("antigravity", "google").await;
    // 15 s: longer than a request may take in these tests (12 s), shorter
    // than a session's start (30 s), as 70 s is against 60 s and 150 s.
    std::fs::write(h.paths.root().join("fake-acp-slow-session"), "15").unwrap();
    let thread = thread_on(&h, agy(), None).await;
    let events = h.ask(&thread, "hello").await;
    assert_eq!(answer(&events), "You said: hello");
    assert!(notes(&h.history(&thread).await).is_empty(), "{:?}", notes(&h.history(&thread).await));
    assert_eq!(sent(&h, "session/new").len(), 1);
    assert!(old_starts(&h).is_empty(), "{:?}", old_starts(&h));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_version_whose_help_does_not_list_the_telemetry_switch_is_started_without_it() {
    let mut h = start("agy-acp-no-flag").await;
    h.account("antigravity", "google").await;
    cue(&h, "fake-agy-no-telemetry-flag");
    let thread = thread_on(&h, agy(), None).await;
    assert_eq!(answer(&h.ask(&thread, "hello").await), "You said: hello");
    let started = starts(&h);
    assert_eq!(started.len(), 1, "{started:?}");
    assert_eq!(started[0]["args"], serde_json::json!(["acp"]));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn its_tokens_and_paths_are_read_as_it_means_them() {
    let mut h = start("agy-acp-tokens").await;
    h.account("antigravity", "google").await;
    let thread = thread_on(&h, agy(), Some(PermissionMode::FullAuto)).await;
    let events = h.ask(&thread, "[write:new.txt=hello]").await;
    assert_eq!(answer(&events), "Wrote new.txt.");
    // Its output is `outputTokens` alone: its thinking is counted in them.
    let Some(EventKind::TurnCompleted { usage: Some(usage), .. }) = events.last().map(|event| &event.kind)
    else {
        panic!("no usage: {events:?}")
    };
    assert_eq!((usage.input_tokens, usage.output_tokens), (900, 30), "{usage:?}");
    // A file it made is said to be made (it sends no old text for it).
    let output = events
        .iter()
        .find_map(|event| match &event.kind {
            EventKind::ToolResult { output, .. } if output.ends_with("+hello") => Some(output.clone()),
            _ => None,
        })
        .expect("the change is shown");
    assert!(output.starts_with("Created ") && output.contains("new.txt"), "{output}");
    // A path it writes `/C:/…` loses that first slash everywhere.
    if cfg!(windows) {
        let drive = h.project.display().to_string()[..2].to_string();
        assert!(output.starts_with(&format!("Created {drive}/")), "{output}");
        let all = format!("{events:?}");
        assert!(!all.contains(&format!("/{drive}/")), "{all}");
    }
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_its_acp_mode_it_runs_the_old_way_and_says_so() {
    let mut h = start("agy-acp-none").await;
    h.account("antigravity", "google").await;
    cue(&h, "fake-agy-no-acp");
    let thread = thread_on(&h, agy(), Some(PermissionMode::Ask)).await;

    let events = h.ask(&thread, "hello").await;
    assert_eq!(answer(&events), "You said: hello");
    let said = infos(&h.history(&thread).await);
    let old: Vec<&String> = said.iter().filter(|text| text.starts_with(OLD_WAY)).collect();
    assert_eq!(old, [&format!("{OLD_WAY}{TOO_OLD}")], "{said:?}");
    // Both standing facts are said aside, as notes, never as lines of the conversation.
    let history = h.history(&thread).await;
    let aside = notes(&history);
    assert!(aside.iter().any(|text| text.starts_with(OLD_WAY)), "{aside:?}");
    assert!(
        aside.iter().any(|text| text.starts_with("Antigravity cannot ask for your OK through Octet.")),
        "{aside:?}"
    );
    let in_line = history.iter().any(|event| {
        matches!(&event.kind, EventKind::Info { text }
            if text.starts_with(OLD_WAY) || text.starts_with("Antigravity cannot ask for your OK"))
    });
    assert!(!in_line, "{:?}", infos(&history));
    // …nor part of the conversation saved as a file.
    let saved = h.client.export(&thread).await.unwrap();
    assert!(saved.contains("You said: hello") && !saved.contains("Antigravity"), "{saved}");
    // Its ACP mode was never started, only asked about.
    assert!(starts(&h).is_empty(), "{:?}", starts(&h));
    // The old way: it cannot ask, so nothing needing an OK runs.
    let events = h.ask(&thread, "[tool] run it").await;
    assert!(approvals(&events).is_empty());
    assert_eq!(answer(&events), "I did not run the command.");
    // Said once for the conversation, not at every start.
    h.restart_runner(&thread).await;
    assert_eq!(answer(&h.ask(&thread, "again").await), "You said: again");
    let said = infos(&h.history(&thread).await);
    assert_eq!(said.iter().filter(|text| text.starts_with(OLD_WAY)).count(), 1, "{said:?}");
    // The old way was never asked to print anything, nor about its usage.
    assert!(printed(&h).is_empty(), "{:?}", printed(&h));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_acp_start_falls_back_to_the_old_way() {
    let mut h = start("agy-acp-broken").await;
    h.account("antigravity", "google").await;
    cue(&h, "fake-agy-acp-broken");
    let thread = thread_on(&h, agy(), None).await;

    let events = h.ask(&thread, "hello").await;
    assert_eq!(answer(&events), "You said: hello");
    assert_eq!(stop_reason(&events), StopReason::Completed);
    let said = infos(&h.history(&thread).await);
    let old: Vec<&String> = said.iter().filter(|text| text.starts_with(OLD_WAY)).collect();
    assert_eq!(old, [&format!("{OLD_WAY}{NOT_STARTED}it stopped while starting.")], "{said:?}");
    // It was started over ACP, and never got as far as the handshake.
    assert_eq!(starts(&h).len(), 1);
    assert!(sent(&h, "initialize").is_empty());
    // The folder of that start went with it.
    let temp = PathBuf::from(starts(&h)[0]["temp"].as_str().unwrap());
    gone(&temp).await;
    h.finish().await;
}

/// What the old way's stand-in was started with and sent, in order.
fn old_record(h: &Harness) -> Vec<Value> {
    std::fs::read_to_string(h.agy_home().join("agy-record.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

/// The old way's starts (`agy` running a conversation), without the times
/// it was only asked for its models.
fn old_starts(h: &Harness) -> Vec<Value> {
    old_record(h).into_iter().filter(|entry| entry["args"].is_array()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn whether_someone_is_signed_in_is_asked_without_a_turn() {
    let h = start("agy-acp-who").await;
    std::fs::create_dir_all(h.agy_home()).unwrap();
    std::fs::write(h.agy_home().join("fake-login.json"), "{}").unwrap();
    let (worked, said) = h.octet(&["account", "add", "antigravity"]);
    assert!(worked && said.contains("Connected Antigravity account"), "{said}");
    // `agy models` was asked, signed in; never `agy -p`, which is a turn.
    let asked: Vec<Value> =
        old_record(&h).into_iter().filter_map(|entry| entry.get("models").cloned()).collect();
    assert!(!asked.is_empty() && asked.iter().all(|signed_in| *signed_in == true), "{asked:?}");
    assert!(printed(&h).is_empty(), "{:?}", printed(&h));
    assert!(old_starts(&h).is_empty() && starts(&h).is_empty(), "nothing else was started");
    h.finish().await;
}

/// The arguments of the old way's newest start.
fn old_args(h: &Harness) -> Vec<String> {
    let started = old_record(h).into_iter().rfind(|entry| entry["args"].is_array()).expect("never started");
    serde_json::from_value(started["args"].clone()).unwrap()
}

/// The newest message the old way was sent.
fn old_message(h: &Harness) -> String {
    let sent = old_record(h).into_iter().rfind(|entry| entry["message"].is_string()).expect("nothing sent");
    sent["message"].as_str().unwrap().to_string()
}

/// The newest prompt the ACP way was sent.
fn acp_prompt(h: &Harness) -> String {
    let prompts = sent(h, "session/prompt");
    prompts.last().expect("nothing sent")["prompt"][0]["text"].as_str().unwrap().to_string()
}

fn kept(snapshot: &octet_core::proto::ThreadSnapshot) -> String {
    snapshot.meta.backend_session().expect("a kept conversation").to_string()
}

const BRIEFED: &str = "[Octet] This conversation is being continued from another model or account.";

fn not_reopened(h_history: &[Event], why: &str) -> usize {
    let line = format!("Could not reopen the earlier Antigravity session ({why}); starting a new one.");
    infos(h_history).iter().filter(|text| **text == line).count()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_made_over_acp_is_not_handed_to_the_old_way() {
    let mut h = start("agy-acp-then-old").await;
    h.account("antigravity", "google").await;
    let thread = thread_on(&h, agy(), None).await;
    assert_eq!(answer(&h.ask(&thread, "the plan is blue").await), "You said: the plan is blue");
    let made = kept(&h.wait_idle(&thread).await);
    assert!(made.starts_with("acp:"), "kept as made over ACP: {made}");
    let session = made.trim_start_matches("acp:").to_string();
    assert_eq!(opened_sessions(&h), std::slice::from_ref(&session));

    // Antigravity has to be run the old way from now on.
    h.restart_runner(&thread).await;
    cue(&h, "fake-agy-no-acp");
    let said = answer(&h.ask(&thread, "[session] what colour?").await);
    assert!(said.contains("resumed=false"), "{said}");
    let args = old_args(&h);
    assert!(!args.iter().any(|arg| arg == "--conversation" || *arg == session || *arg == made), "{args:?}");
    // A new conversation, told what was said.
    let message = old_message(&h);
    assert!(message.contains(BRIEFED) && message.contains("the plan is blue"), "{message}");
    let history = h.history(&thread).await;
    let why = "it was made over ACP, and Antigravity runs the old way now";
    assert_eq!(not_reopened(&history, why), 1, "{:?}", infos(&history));
    let old = kept(&h.wait_idle(&thread).await);
    assert!(!old.starts_with("acp:"), "kept as the old way's: {old}");

    // Staying the old way, it carries on with its own conversation.
    h.restart_runner(&thread).await;
    let said = answer(&h.ask(&thread, "[session] again").await);
    assert!(said.contains("resumed=true"), "{said}");
    let args = old_args(&h);
    let at = args.iter().position(|arg| arg == "--conversation").expect("continued");
    assert_eq!(args[at + 1], old);
    assert!(!old_message(&h).contains(BRIEFED), "not told again");
    assert_eq!(not_reopened(&h.history(&thread).await, why), 1);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_made_the_old_way_is_not_handed_to_acp() {
    let mut h = start("agy-old-then-acp").await;
    h.account("antigravity", "google").await;
    cue(&h, "fake-agy-no-acp");
    let thread = thread_on(&h, agy(), None).await;
    assert_eq!(answer(&h.ask(&thread, "the plan is green").await), "You said: the plan is green");
    let old = kept(&h.wait_idle(&thread).await);
    assert!(!old.starts_with("acp:"), "{old}");

    // A newer Antigravity, with its ACP mode.
    h.restart_runner(&thread).await;
    std::fs::remove_file(h.paths.root().join("fake-agy-no-acp")).unwrap();
    let said = answer(&h.ask(&thread, "[session] what colour?").await);
    assert!(said.contains("resumed=false"), "{said}");
    // Not asked to continue the old way's conversation: a new session,
    // told what was said.
    assert!(sent(&h, "session/resume").is_empty() && sent(&h, "session/load").is_empty());
    assert_eq!(sent(&h, "session/new").len(), 1);
    let prompt = acp_prompt(&h);
    assert!(prompt.contains(BRIEFED) && prompt.contains("the plan is green"), "{prompt}");
    let history = h.history(&thread).await;
    let why = "it was made the old way, and Antigravity runs over ACP now";
    assert_eq!(not_reopened(&history, why), 1, "{:?}", infos(&history));
    let made = kept(&h.wait_idle(&thread).await);
    assert!(made.starts_with("acp:"), "{made}");

    // Staying over ACP, it carries on with its own session.
    h.restart_runner(&thread).await;
    let said = answer(&h.ask(&thread, "[session] again").await);
    assert!(said.contains("resumed=true"), "{said}");
    let resumed = sent(&h, "session/resume");
    assert_eq!(resumed.len(), 1);
    assert_eq!(resumed[0]["sessionId"], made.trim_start_matches("acp:"));
    assert!(!acp_prompt(&h).contains(BRIEFED), "not told again");
    assert_eq!(not_reopened(&h.history(&thread).await, why), 1);
    h.finish().await;
}

/// The ids of the sessions the ACP way opened.
fn opened_sessions(h: &Harness) -> Vec<String> {
    sent(h, "session/prompt")
        .into_iter()
        .filter_map(|params| params["sessionId"].as_str().map(str::to_string))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn not_signed_in_it_says_to_sign_in_with_antigravitys_own_program() {
    let mut h = start("agy-acp-signed-out").await;
    h.signed_out_account("antigravity", "google").await;
    let thread = thread_on(&h, agy(), None).await;

    let events = h.ask(&thread, "hello").await;
    assert_eq!(stop_reason(&events), StopReason::Failed);
    assert_eq!(
        errors(&events),
        [(ErrorKind::Auth, octet_backend::antigravity::SIGN_IN_WITH_ITS_PROGRAM.to_string())]
    );
    assert!(sent(&h, "authenticate").is_empty(), "Octet must not start a Google sign-in");
    // The program was stopped again: its folder is gone.
    let temp = PathBuf::from(starts(&h)[0]["temp"].as_str().unwrap());
    gone(&temp).await;

    // Signed in with its own program meanwhile: dismiss the signed-out wait and
    // the next message works.
    h.wait_for(&thread, |s| s.meta.waiting.as_ref().is_some_and(|w| w.reason == WaitReason::SignedOut)).await;
    h.client.cancel_wait(&thread).await.unwrap();
    std::fs::write(h.agy_home().join("fake-login.json"), "{}").unwrap();
    let events = h.ask(&thread, "hello again").await;
    assert_eq!(stop_reason(&events), StopReason::Completed);
    assert!(answer(&events).ends_with("hello again"), "{}", answer(&events));
    // A sign-in that ran out in the middle of a conversation.
    let events = h.ask(&thread, "[auth]").await;
    assert_eq!(errors(&events).first().map(|(kind, _)| *kind), Some(ErrorKind::Auth));
    h.finish().await;
}

/// The tool calls of a turn: `(name, input)`.
fn tool_calls(events: &[Event]) -> Vec<(String, Value)> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::ToolCall { name, input, .. } => Some((name.clone(), input.clone())),
            _ => None,
        })
        .collect()
}

/// The text of the first block of every prompt Antigravity was sent.
fn prompt_texts(h: &Harness) -> Vec<String> {
    sent(h, "session/prompt")
        .iter()
        .map(|params| params["prompt"][0]["text"].as_str().unwrap_or_default().to_string())
        .collect()
}

/// What `_meta` asked Antigravity to add to its system prompt when a
/// session was opened, `resumed` or not.
fn system_prompts(h: &Harness, method: &str) -> Vec<Option<String>> {
    sent(h, method)
        .iter()
        .map(|params| params["_meta"]["antigravity"]["systemPrompt"]["append"].as_str().map(str::to_string))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn its_command_line_is_guarded_and_shown_like_any_command() {
    let mut h = start("agy-acp-command-line").await;
    h.account("antigravity", "google").await;
    let thread = thread_on(&h, agy(), Some(PermissionMode::FullAuto)).await;

    // As 1.5.17 asks to run a command: only `rawInput.CommandLine` says it.
    let events = h.ask(&thread, "[command:octet-guard-test]").await;
    assert_eq!(answer(&events), "I did not run the command.");
    let said = infos(&events);
    assert!(
        said.iter().any(|text| text.starts_with("Octet's guard turned down the command `octet-guard-test`")),
        "{said:?}"
    );
    let events = h.ask(&thread, "[command:echo ok]").await;
    assert_eq!(answer(&events), "The command ran.");
    let calls = tool_calls(&events);
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0].0, "shell");
    assert_eq!(calls[0].1["command"], "echo ok", "the windows' summary reads the command");

    // A reviewer that may only look runs a command that only looks, and
    // not one that does more, though nobody is there to ask.
    let events = h.ask(&thread, "[delegate:code-reviewer:antigravity] [command:rm -rf build]").await;
    assert!(approvals(&events).is_empty());
    assert!(answer(&events).contains("I did not run the command."), "{}", answer(&events));
    let events = h.ask(&thread, "[delegate:code-reviewer:antigravity] [command:git status]").await;
    assert!(answer(&events).contains("The command ran."), "{}", answer(&events));
    let chosen: Vec<Value> = record(&h)
        .into_iter()
        .filter(|entry| !entry["response"].is_null())
        .map(|entry| entry["result"]["outcome"]["optionId"].clone())
        .collect();
    assert_eq!(chosen, ["reject", "allow", "reject", "allow"]);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn octets_own_tools_are_not_asked_about_under_its_names_for_them() {
    let mut h = start("agy-acp-own-tools").await;
    h.account("antigravity", "google").await;
    let thread = thread_on(&h, agy(), Some(PermissionMode::Ask)).await;

    // `Run mcp_octet_skill`, as 1.5.17 asks, and `MCP Tool browser_open`
    // with the server and the tool in its input: through without a question.
    let events = h.ask(&thread, "[own:skill]").await;
    assert_eq!(answer(&events), "The tool skill was allowed.");
    assert!(approvals(&events).is_empty(), "{:?}", approvals(&events));
    let events = h.ask(&thread, "[own-mcp:browser_open]").await;
    assert_eq!(answer(&events), "The tool browser_open was allowed.");
    assert!(approvals(&events).is_empty(), "{:?}", approvals(&events));

    // A tool Octet's tool server does not have is asked about as any other.
    let events = ask_and_decide(&mut h, &thread, "[own:rm_rf]", ApprovalDecision::Deny).await;
    assert_eq!(answer(&events), "The tool rm_rf was refused.");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn standing_instructions_go_with_the_session_and_its_plan_comes_back() {
    let mut h = start("agy-acp-system-prompt").await;
    h.account("antigravity", "google").await;
    let thread = thread_on(&h, agy(), None).await;

    // Into its system prompt when the session is opened, not in front of
    // the first message.
    let events = h.ask(&thread, "[instructions]").await;
    let given = answer(&events);
    assert!(given.starts_with("Instructions: # House rules"), "{given}");
    let opened = system_prompts(&h, "session/new");
    assert_eq!(opened.len(), 1);
    assert!(opened[0].as_deref().is_some_and(|text| text.starts_with("# House rules")), "{opened:?}");
    assert_eq!(prompt_texts(&h), ["[instructions]"]);
    // The same session is not told again.
    assert_eq!(answer(&h.ask(&thread, "[instructions]").await), "No instructions.");

    // The account's plan, as the program named it, is kept on the account.
    let account =
        h.client.accounts().await.unwrap().into_iter().find(|a| a.provider == "antigravity").unwrap();
    assert_eq!(account.plan.as_deref(), Some("Google AI Fake Pro"));

    // Started again, the session it continues is given them again.
    h.restart_runner(&thread).await;
    assert!(answer(&h.ask(&thread, "[session]").await).contains("resumed=true"));
    let resumed = system_prompts(&h, "session/resume");
    assert!(resumed.len() == 1 && resumed[0].as_deref() == opened[0].as_deref(), "{resumed:?}");
    assert!(prompt_texts(&h).iter().all(|text| !text.contains("[Octet] Standing instructions")));
    h.finish().await;

    // A version that does not take them there: in front of the first
    // message, as with the other programs, and no plan.
    let mut h = start("agy-acp-no-system-prompt").await;
    cue(&h, "fake-agy-no-system-prompt");
    h.account("antigravity", "google").await;
    let thread = thread_on(&h, agy(), None).await;
    let given = answer(&h.ask(&thread, "[instructions]").await);
    assert!(given.starts_with("Instructions: # House rules"), "{given}");
    assert_eq!(system_prompts(&h, "session/new"), [None]);
    assert!(prompt_texts(&h)[0].starts_with("[Octet] Standing instructions"), "{:?}", prompt_texts(&h));
    let account =
        h.client.accounts().await.unwrap().into_iter().find(|a| a.provider == "antigravity").unwrap();
    assert_eq!(account.plan, None);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_sent_while_it_works_joins_the_turn() {
    let mut h = start("agy-acp-steer").await;
    h.account("antigravity", "google").await;
    let thread = thread_on(&h, agy(), None).await;

    h.client.send(&thread, "[slow] long job").await.unwrap();
    h.until(&thread, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
    h.client.steer_text(&thread, "also say this").await.unwrap();
    let events = h.turn(&thread).await;
    // Not stopped: the work carries on, and the second prompt's answer ends
    // the one turn.
    assert_eq!(stop_reason(&events), StopReason::Completed, "{events:?}");
    let text = answer(&h.history(&thread).await);
    assert!(text.starts_with("step 1 ") && text.ends_with("Also told: also say this"), "{text}");
    assert!(sent(&h, "session/cancel").is_empty(), "nothing was stopped");
    assert_eq!(prompt_texts(&h), ["[slow] long job", "also say this"]);
    let history = h.history(&thread).await;
    assert_eq!(count(&history, |kind| matches!(kind, EventKind::UserMessage { steer: true, .. })), 1);
    assert_eq!(count(&history, |kind| matches!(kind, EventKind::TurnCompleted { .. })), 1);
    // The next message is a turn of its own, in the same session.
    assert_eq!(answer(&h.ask(&thread, "hello").await), "You said: hello");
    assert_eq!(sent(&h, "session/new").len(), 1);

    // An Antigravity older than 1.5.0: the turn is stopped and the message
    // goes next, as with the other programs that cannot take one.
    cue(&h, "fake-agy-version-1-4");
    h.restart_runner(&thread).await;
    h.client.send(&thread, "[slow] another job").await.unwrap();
    h.until(&thread, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
    h.client.steer_text(&thread, "do this instead").await.unwrap();
    assert_eq!(stop_reason(&h.turn(&thread).await), StopReason::Interrupted);
    let events = h.turn(&thread).await;
    assert_eq!(answer(&events), "You said: do this instead");
    assert_eq!(sent(&h, "session/cancel").len(), 1);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_text_file_goes_with_the_message_as_its_text() {
    let mut h = start("agy-acp-attach").await;
    h.account("antigravity", "google").await;
    let thread = thread_on(&h, agy(), None).await;
    let folder = h.scratch().join("to attach");
    std::fs::create_dir_all(&folder).unwrap();
    let notes = folder.join("notes.md");
    std::fs::write(&notes, "the word is heron\n").unwrap();
    let tool = folder.join("tool.exe");
    std::fs::write(&tool, "MZ").unwrap();

    h.client.send_with(&thread, "what is in these?", &[notes.clone(), tool.clone()]).await.unwrap();
    assert_eq!(stop_reason(&h.turn(&thread).await), StopReason::Completed);
    let prompt = sent(&h, "session/prompt")[0]["prompt"].clone();
    let blocks = prompt.as_array().unwrap();
    assert_eq!(blocks.len(), 2, "the text, then the one text file: {prompt}");
    // Every file is still listed under the text.
    let text = blocks[0]["text"].as_str().unwrap();
    assert!(
        text.contains(&notes.display().to_string()) && text.contains(&tool.display().to_string()),
        "{text}"
    );
    assert_eq!(blocks[1]["type"], "resource");
    assert_eq!(blocks[1]["resource"]["text"], "the word is heron\n");
    assert_eq!(blocks[1]["resource"]["mimeType"], "text/markdown");
    let uri = blocks[1]["resource"]["uri"].as_str().unwrap();
    assert!(uri.starts_with("file://") && uri.ends_with("/notes.md"), "{uri}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn its_limit_is_said_as_its_limit_and_marks_the_account() {
    let mut h = start("agy-acp-quota").await;
    h.account("antigravity", "google").await;
    let thread = thread_on(&h, agy(), None).await;
    const SAID: &str = "You have reached your Antigravity limit for now.";

    // Its own words for a used-up quota, sent as its answer.
    let before = chrono::Utc::now();
    let events = h.ask(&thread, "[quota]").await;
    assert_eq!(stop_reason(&events), StopReason::Failed);
    assert!(errors(&events).contains(&(ErrorKind::Limit, SAID.to_string())), "{:?}", errors(&events));
    assert!(!answer(&h.history(&thread).await).contains("quota"), "not shown as the AI's answer");
    let account =
        h.client.accounts().await.unwrap().into_iter().find(|a| a.provider == "antigravity").unwrap();
    let resets = account.limit_resets_at.expect("the reset it named");
    let wait = (resets - before).num_minutes();
    assert!((23..=25).contains(&wait), "{wait}");
    assert!(account.usage.iter().any(|window| window.resets_at == Some(resets)), "{:?}", account.usage);

    // The turn it ends as `refusal`: the same, with no time to wait for.
    let events = h.ask(&thread, "[stop:refusal]").await;
    assert_eq!(stop_reason(&events), StopReason::Failed);
    assert!(errors(&events).contains(&(ErrorKind::Limit, SAID.to_string())), "{:?}", errors(&events));

    // An answer that only speaks of a quota is an answer.
    let events = h.ask(&thread, "Individual quota reached is what it says?").await;
    assert_eq!(stop_reason(&events), StopReason::Completed);
    assert_eq!(answer(&events), "You said: Individual quota reached is what it says?");
    assert!(errors(&events).is_empty(), "{:?}", errors(&events));
    h.finish().await;
}

/// Antigravity's list as Octet now makes it of the fake's `agy models`:
/// the families, each with its levels as efforts, and no variant of its own.
fn grouped(catalog: &[ProviderCatalog]) -> bool {
    catalog.iter().find(|entry| entry.provider == "antigravity").is_some_and(|agy| {
        let pro = agy.models.iter().find(|model| model.name == "Gemini Fake Pro");
        pro.is_some_and(|pro| pro.efforts == ["low", "medium", "high", "xhigh"])
            && !agy.models.iter().any(|model| model.name.ends_with("(High)"))
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_list_an_earlier_version_kept_is_asked_again_when_the_engine_starts() {
    let mut h = start("agy-kept-list").await;
    h.account("antigravity", "google").await;
    // This engine's own list is in before it stops (so that it is not
    // written over the old one afterwards).
    h.notice(|notice| matches!(notice, Notification::Catalog(catalog) if grouped(catalog))).await;
    octet_engine::stop_engine(&h.paths, false).await.unwrap();

    // The list as 1.5.0 kept it, a moment ago: one model per variant,
    // "(High)" in the names, no efforts, and no word of who made it.
    let variant = |id: &str, name: &str| serde_json::json!({ "id": id, "name": name });
    let old = serde_json::json!({
        "at": chrono::Utc::now(),
        "catalog": {
            "provider": "antigravity",
            "name": "Antigravity",
            "models": [
                { "id": "default", "name": "Default", "is_default": true },
                variant("gemini-fake-pro-high", "Gemini Fake Pro (High)"),
                variant("gemini-fake-pro-xhigh", "Gemini Fake Pro (XHigh)"),
                variant("gemini-fake-pro-medium", "Gemini Fake Pro (Medium)"),
                variant("gemini-fake-pro-low", "Gemini Fake Pro (Low)"),
                variant("gemini-fake-flash-medium", "Gemini Fake Flash (Medium)"),
            ]
        }
    });
    {
        let db = rusqlite::Connection::open(h.paths.db()).unwrap();
        db.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES ('catalog:antigravity', ?1)",
            [old.to_string()],
        )
        .unwrap();
    }
    // The program takes a moment to answer, as it does on a cold start.
    std::fs::write(h.paths.root().join("fake-agy-models-slow"), "8").unwrap();
    h.reconnect().await;

    // While it is asked, the old list is still offered (not "Default" alone).
    let meanwhile = h.client.catalog(false).await.unwrap();
    let agy = meanwhile.iter().find(|entry| entry.provider == "antigravity").unwrap();
    assert!(agy.models.iter().any(|model| model.name == "Gemini Fake Pro (High)"), "{agy:?}");

    // Nobody asks for a refresh: the new engine asks the program itself and
    // tells the window the list it makes of the answer.
    h.notice(|notice| matches!(notice, Notification::Catalog(catalog) if grouped(catalog))).await;
    assert!(grouped(&h.client.catalog(false).await.unwrap()));
    // Kept now as this version made it.
    let db = rusqlite::Connection::open(h.paths.db()).unwrap();
    let kept: String = db
        .query_row("SELECT value FROM settings WHERE key = 'catalog:antigravity'", [], |row| row.get(0))
        .unwrap();
    let kept: Value = serde_json::from_str(&kept).unwrap();
    assert_eq!(kept["by"], octet_core::VERSION);
    drop(db);
    h.finish().await;
}
