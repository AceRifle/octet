//! Antigravity signed in without a code at this computer: Octet starts
//! `agy acp` as a thread does and asks it to `authenticate` with its Google
//! way; the program opens the browser itself and Octet only waits (it opens
//! nothing, listens on nothing, and is handed no address or code). When the
//! program cannot do that here it turns into the code way (`agy acp
//! --login`) by itself and says why. And `agy acp` gets longer to start than
//! the other programs. Stand-ins only: no real program, account or network.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::process::Seen;
use common::*;
use octet_core::event::{EventKind, StopReason};
use octet_core::model::{Account, Target};
use octet_core::proto::SignInStep;
use serde_json::{json, Value};

/// The sign-in without a code gives up after this many seconds here (300
/// for real), and one second of a program's start limit lasts 50 ms here:
/// Antigravity's 150 seconds are 7.5 s, everyone else's 60 are 3 s. Set
/// once for every test of this file.
const SETTINGS: [(&str, &str); 2] = [("OCTET_SIGN_IN_BROWSER_SECS", "10"), ("OCTET_ACP_START_UNIT_MS", "50")];

async fn start(name: &str) -> Harness {
    Harness::start_with(name, &SETTINGS).await
}

const SIGNED_IN: &str = "Google account (signed in to Antigravity on this computer)";
const NO_BROWSER: &str = "Antigravity could not open a browser here, so it gives a code instead.";
const NO_METHOD: &str =
    "This version of Antigravity cannot sign in without a code, so it gives a code instead.";
const BROWSER_OPENED_PAGE: &str = "https://accounts.google.com/o/oauth2/v2/auth?client_id=fake&redirect_uri=\
     http%3A%2F%2F127.0.0.1%3A50123%2F&response_type=code&state=fake-loopback";

/// Leave a cue for the fake Antigravity in Octet's home.
fn cue(h: &Harness, name: &str) {
    std::fs::write(h.paths.root().join(name), "").unwrap();
}

/// Everything the fake Antigravity of this test wrote down so far.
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

/// The methods it was asked, in order.
fn methods(h: &Harness) -> Vec<String> {
    record(h).iter().filter_map(|entry| entry["method"].as_str().map(str::to_string)).collect()
}

fn sent(h: &Harness, method: &str) -> Vec<Value> {
    record(h)
        .into_iter()
        .filter(|entry| entry["method"] == method)
        .map(|entry| entry["params"].clone())
        .collect()
}

/// The newest start of the fake Antigravity and the helper it started
/// while it waited for the browser (the listener a real one has).
async fn program_and_helper(h: &Harness) -> (Seen, Seen) {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        let entries = record(h);
        let newest = entries.iter().rposition(|entry| entry["start"]["pid"].is_u64());
        if let Some(at) = newest {
            let program = entries[at]["start"]["pid"].as_u64().unwrap();
            // The helper of this start, not of an earlier one.
            let helper = entries[at..].iter().find_map(|entry| entry["helper"]["pid"].as_u64());
            if let Some(helper) = helper {
                return (Seen::now(program as u32), Seen::now(helper as u32));
            }
        }
        assert!(tokio::time::Instant::now() < deadline, "the program or its helper was not started");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Wait until the process seen has stopped.
async fn gone(seen: &Seen, what: &str) {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while seen.runs() {
        assert!(tokio::time::Instant::now() < deadline, "{what} still runs");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Wait until `folder` is gone.
async fn folder_gone(folder: &Path) {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while folder.exists() {
        assert!(tokio::time::Instant::now() < deadline, "{} is still there", folder.display());
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Every file under `dir` that holds `needle`.
fn files_holding(dir: &Path, needle: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(dir) = todo.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                todo.push(path);
            } else if let Ok(bytes) = std::fs::read(&path) {
                if bytes.windows(needle.len()).any(|window| window == needle.as_bytes()) {
                    found.push(path.display().to_string());
                }
            }
        }
    }
    found
}

/// Nothing of the address or a code was written anywhere of Octet's.
async fn nothing_written(h: &Harness, secrets: &[&str]) {
    tokio::time::sleep(Duration::from_millis(500)).await;
    for secret in secrets {
        let found = files_holding(h.paths.root(), secret);
        assert!(found.is_empty(), "`{secret}` was written to {found:?}");
    }
}

/// The step of the way without a code: the browser opened by the program,
/// nothing to paste.
fn browser_step(step: &SignInStep) {
    assert!(step.opened && !step.wants_code && !step.ends_with_code, "{step:?}");
    assert!(step.address.is_none() && step.show_code.is_none() && step.why_code.is_none(), "{step:?}");
}

/// The step of the code way it turned into, saying why.
fn code_step(step: &SignInStep, why: &str) {
    assert_eq!(step.why_code.as_deref(), Some(why), "{step:?}");
    assert!(step.wants_code && step.ends_with_code && step.local_address.is_none(), "{step:?}");
    let address = step.address.as_deref().expect("no address");
    assert!(address.starts_with("https://accounts.google.com/o/oauth2/auth?"), "{address}");
}

#[tokio::test(flavor = "multi_thread")]
async fn antigravity_signs_in_in_the_browser_without_a_code() {
    let mut h = start("agy-browser").await;
    h.sign_ins_wait();
    cue(&h, "fake-agy-auth-page");

    // Started as a thread starts it: `agy acp`, with only the switch its
    // help lists to keep it from sending telemetry.
    let step = h.client.sign_in_start_code_free("antigravity", None, false).await.unwrap();
    browser_step(&step);
    // The page it printed in case no browser opened: Google's own only
    // (it also printed one that only looks like it, which is not shown).
    assert_eq!(step.local_address.as_deref(), Some(BROWSER_OPENED_PAGE), "{step:?}");
    let start = starts(&h).pop().expect("the fake agy wrote no start down");
    assert_eq!(start["args"], json!(["acp", "--disable-telemetry"]));
    assert_eq!(start["update"], "true");
    assert_eq!(start["present"], json!([]));
    assert_eq!((start["browser"].as_bool(), start["ssh"].as_bool()), (Some(false), Some(false)));
    let temp = start["temp"].as_str().map(PathBuf::from).expect("no temporary folder");
    assert!(temp.starts_with(h.paths.program_temp_dir()), "{temp:?}");
    assert_eq!(methods(&h), ["initialize", "authenticate"]);
    assert_eq!(sent(&h, "authenticate")[0], json!({ "methodId": "oauth-personal" }));
    let (program, helper) = program_and_helper(&h).await;

    // Approved in the browser: checked with a session, the program ended,
    // and whoever is signed in on this computer is the account.
    h.approve_sign_in();
    let account = h.sign_in_done(&step.id).await.unwrap();
    assert_eq!(account.provider, "antigravity");
    assert_eq!(account.profile_dir, None, "its one sign-in is the computer's");
    assert_eq!(account.identity.as_deref(), Some(SIGNED_IN));
    assert!(h.agy_home().join("fake-login.json").is_file());
    // Whether it can be checked is learned beside the sign-in and may turn
    // true between these two answers (`agy_usage` tests it): set it aside.
    let unmarked = |account: &Account| Account { usage_check: false, ..account.clone() };
    let listed: Vec<Account> = h.client.accounts().await.unwrap().iter().map(unmarked).collect();
    assert_eq!(listed, [unmarked(&account)]);
    assert_eq!(methods(&h), ["initialize", "authenticate", "session/new"]);
    assert_eq!(starts(&h).len(), 1, "one start of the program, no second one to check");
    gone(&program, "Antigravity after its sign-in").await;
    gone(&helper, "Antigravity's helper after its sign-in").await;
    folder_gone(&temp).await;

    // Signed out later: signing in again keeps that one account.
    std::fs::remove_file(h.agy_home().join("fake-login.json")).unwrap();
    let step = h.client.sign_in_start_code_free("antigravity", None, false).await.unwrap();
    browser_step(&step);
    h.approve_sign_in();
    let again = h.sign_in_done(&step.id).await.unwrap();
    assert_eq!(again.id, account.id);
    assert_eq!(h.client.accounts().await.unwrap().len(), 1);

    nothing_written(&h, &["fake-loopback", "127.0.0.1%3A50123", "accounts.google.com", "fake-elsewhere"])
        .await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_cannot_sign_in_without_a_code_turns_into_the_code_way() {
    let mut h = start("agy-browser-turns").await;
    h.sign_ins_wait();

    // No browser here: refused at once, so the code way is the first step,
    // with the line saying why, and nothing opened.
    cue(&h, "fake-agy-auth-no-browser");
    let step = h.client.sign_in_start_code_free("antigravity", None, false).await.unwrap();
    code_step(&step, NO_BROWSER);
    assert!(!step.opened, "{step:?}");
    let ways: Vec<Value> = starts(&h).iter().map(|start| start["args"].clone()).collect();
    assert_eq!(ways, [json!(["acp", "--disable-telemetry"]), json!(["acp", "--login"])]);
    h.client.sign_in_code(&step.id, "good-code").await.unwrap();
    let account = h.sign_in_done(&step.id).await.unwrap();
    assert_eq!(account.identity.as_deref(), Some(SIGNED_IN));
    std::fs::remove_file(h.paths.root().join("fake-agy-auth-no-browser")).unwrap();

    // A version without that method (asked, or never listed): the code way,
    // which opens the browser by itself on Windows as the real one did.
    for missing in ["fake-agy-auth-unknown", "fake-agy-no-google-method"] {
        cue(&h, missing);
        let asked = sent(&h, "authenticate").len();
        let step = h.client.sign_in_start_code_free("antigravity", None, false).await.unwrap();
        code_step(&step, NO_METHOD);
        assert_eq!(step.opened, cfg!(windows), "{missing}: {step:?}");
        let listed = missing == "fake-agy-auth-unknown";
        assert_eq!(sent(&h, "authenticate").len(), asked + usize::from(listed), "{missing}");
        h.client.sign_in_code(&step.id, "good-code").await.unwrap();
        assert_eq!(h.sign_in_done(&step.id).await.unwrap().id, account.id);
        std::fs::remove_file(h.paths.root().join(missing)).unwrap();
    }

    // Refused after the browser step was shown: the window is told the
    // code way's step in its place.
    let step = h.client.sign_in_start_code_free("antigravity", None, false).await.unwrap();
    browser_step(&step);
    let (program, helper) = program_and_helper(&h).await;
    cue(&h, "fake-agy-auth-refuse");
    let changed = h.sign_in_changed(&step.id).await;
    assert_eq!(changed.id, step.id);
    code_step(&changed, NO_BROWSER);
    assert!(!changed.opened, "{changed:?}");
    gone(&program, "the program that could not sign in without a code").await;
    gone(&helper, "its helper").await;
    h.client.sign_in_code(&step.id, "good-code").await.unwrap();
    assert_eq!(h.sign_in_done(&step.id).await.unwrap().id, account.id);
    assert_eq!(h.client.accounts().await.unwrap().len(), 1);

    // Its ACP mode does not start: the code way all the same.
    cue(&h, "fake-agy-acp-broken");
    let step = h.client.sign_in_start_code_free("antigravity", None, false).await.unwrap();
    code_step(
        &step,
        "Antigravity could not be started to sign in without a code, so it gives a code instead.",
    );
    h.client.sign_in_cancel(&step.id).await.unwrap();
    std::fs::remove_file(h.paths.root().join("fake-agy-acp-broken")).unwrap();

    nothing_written(&h, &["good-code", "accounts.google.com", "fake-state"]).await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_without_a_code_that_is_given_up_or_takes_too_long_ends_its_program() {
    let mut h = start("agy-browser-ends").await;
    h.sign_ins_wait();

    // Given up: the program and what it started stop at once.
    let step = h.client.sign_in_start_code_free("antigravity", None, false).await.unwrap();
    browser_step(&step);
    let (program, helper) = program_and_helper(&h).await;
    assert!(program.runs() && helper.runs());
    h.client.sign_in_cancel(&step.id).await.unwrap();
    gone(&program, "Antigravity's sign-in that was given up").await;
    gone(&helper, "the helper of the sign-in that was given up").await;
    let late = h.client.sign_in_code(&step.id, "good-code").await.unwrap_err().to_string();
    assert!(late.contains("no longer under way"), "{late}");
    // An approval that comes now is nobody's.
    h.approve_sign_in();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(h.paths.root().join("fake-approve").is_file(), "a stopped sign-in took the approval");
    std::fs::remove_file(h.paths.root().join("fake-approve")).unwrap();
    assert!(h.client.accounts().await.unwrap().is_empty());

    // Never approved: it ends at its limit (10 seconds here), and so do
    // the program and what it started.
    let began = tokio::time::Instant::now();
    let step = h.client.sign_in_start_code_free("antigravity", None, false).await.unwrap();
    browser_step(&step);
    let (program, helper) = program_and_helper(&h).await;
    let said = h.sign_in_done(&step.id).await.unwrap_err();
    assert_eq!(said, "The sign-in to Antigravity was not finished in time. Start it again.");
    let took = began.elapsed();
    assert!(took >= Duration::from_secs(9) && took < Duration::from_secs(40), "{took:?}");
    gone(&program, "Antigravity's sign-in that took too long").await;
    gone(&helper, "the helper of the sign-in that took too long").await;
    assert!(h.client.accounts().await.unwrap().is_empty());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn from_another_device_or_an_older_window_it_is_the_code_way() {
    let mut h = start("agy-browser-device").await;
    h.sign_ins_wait();

    // Another device: the code way straight away, nothing opened here.
    let step = h.client.sign_in_start_code_free("antigravity", None, true).await.unwrap();
    assert!(!step.opened && step.wants_code && step.why_code.is_none(), "{step:?}");
    // A window that does not ask for the way without a code.
    let older = h.client.sign_in_start("antigravity", None, false).await.unwrap();
    assert!(older.wants_code && older.why_code.is_none(), "{older:?}");
    assert_eq!(h.sign_in_done(&step.id).await.unwrap_err(), "Another sign-in was started in its place.");
    let ways: Vec<Value> = starts(&h).iter().map(|start| start["args"].clone()).collect();
    assert_eq!(ways, [json!(["acp", "--login"]), json!(["acp", "--login"])]);
    assert!(sent(&h, "authenticate").is_empty() && sent(&h, "initialize").is_empty());
    h.client.sign_in_code(&older.id, "good-code").await.unwrap();
    assert_eq!(h.sign_in_done(&older.id).await.unwrap().identity.as_deref(), Some(SIGNED_IN));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn antigravity_alone_gets_longer_to_start() {
    let mut h = start("agy-slow-start").await;
    h.account("antigravity", "google").await;
    h.account("cursor", "main").await;
    // Every program takes 4 of these seconds to answer its handshake:
    // within Antigravity's limit (7.5 here), past everyone else's (3).
    std::fs::write(h.paths.root().join("fake-acp-slow-start"), "4").unwrap();

    let agy =
        h.client.create_thread(&h.project, Some(Target::new("antigravity", "default")), None, None).await;
    let agy = agy.unwrap().meta.id;
    h.client.subscribe(&agy, 0).await.unwrap();
    let began = tokio::time::Instant::now();
    let events = h.ask(&agy, "hello there").await;
    assert!(began.elapsed() >= Duration::from_secs(4), "the handshake was not slow: {:?}", began.elapsed());
    assert_eq!(answer(&events), "You said: hello there");
    assert_eq!(stop_reason(&events), StopReason::Completed);
    let notes: Vec<String> = h
        .history(&agy)
        .await
        .into_iter()
        .filter_map(|event| match event.kind {
            EventKind::Info { text } | EventKind::Note { text } => Some(text),
            _ => None,
        })
        .collect();
    assert!(notes.iter().all(|text| !text.contains("older, simpler way")), "{notes:?}");
    assert_eq!(starts(&h)[0]["args"], json!(["acp", "--disable-telemetry"]));
    // A thread still never signs in by itself.
    assert!(sent(&h, "authenticate").is_empty(), "a thread asked Antigravity to sign in");

    let cursor = h.client.create_thread(&h.project, Some(Target::new("cursor", "default")), None, None).await;
    let cursor = cursor.unwrap().meta.id;
    h.client.subscribe(&cursor, 0).await.unwrap();
    let events = h.ask(&cursor, "hello there").await;
    assert_eq!(stop_reason(&events), StopReason::Failed);
    let said = errors(&events);
    assert!(said.iter().any(|(_, text)| text.contains("did not complete its startup handshake")), "{said:?}");
    h.finish().await;
}
