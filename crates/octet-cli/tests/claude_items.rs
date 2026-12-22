//! Integration tests for Claude items 1, 2, and 3:
//! 1. `CLAUDE_CODE_ENTRYPOINT=octet` on every Claude Code run (threads, usage
//!    checks, one-answer naming, guided sign-in, and identity check), even when
//!    the parent shell exported another value.
//! 2. `cleanupPeriodDays: 3650` passed via `--settings` on Claude threads even
//!    when the command guard is off, without writing anything into
//!    `CLAUDE_CONFIG_DIR`.
//! 3. Sign in again from inside a thread: an auth error sets
//!    `WaitReason::SignedOut`, messages sent meanwhile wait in the held queue,
//!    `ContinueNow` is refused while signed out, and signing in again
//!    automatically clears the wait and runs waiting messages (or carries on
//!    when no messages were queued).

mod common;

use std::collections::BTreeSet;

use common::*;
use octet_core::event::{EventKind, StopReason};
use octet_core::model::WaitReason;

fn entries_in(dir: &std::path::Path) -> BTreeSet<String> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_runs_always_name_octet_as_entrypoint_even_when_parent_sets_another() {
    let mut h = Harness::start_with("ci-entrypoint", &[("CLAUDE_CODE_ENTRYPOINT", "other")]).await;
    let account = h.account("claude", "work").await;
    std::fs::write(h.login_folder(&account).join("fake-claude-usage"), "good").unwrap();

    // 1. Thread turn + one-answer naming ([name:...]).
    let thread = h.thread().await;
    let events = h.ask(&thread, "[name:Entrypoint check] hello").await;
    assert_eq!(stop_reason(&events), StopReason::Completed);
    h.wait_for(&thread, |s| s.meta.title == "Entrypoint check").await;

    // 2. Usage check (probe_command).
    let _ = h.client.usage_check(Some(&account.id)).await.unwrap();

    // 3. Guided sign-in again + claude_identity (`claude auth status`).
    let step = h.client.sign_in_again("claude", &account.id, false).await.unwrap();
    let done = h.sign_in_done(&step.id).await;
    assert!(done.is_ok(), "sign in again should succeed: {done:?}");

    let record = h.fake_record();

    let thread_starts: Vec<_> =
        record.iter().filter(|entry| entry["who"] == "claude" && entry.get("args").is_some()).collect();
    assert!(!thread_starts.is_empty(), "expected at least one claude thread start");
    for entry in &thread_starts {
        assert_eq!(entry["entrypoint"], "octet", "thread start entrypoint: {entry}");
    }

    let probes: Vec<_> = record
        .iter()
        .filter(|entry| entry["who"] == "claude-control" && entry["request"]["subtype"] == "get_usage")
        .collect();
    assert!(!probes.is_empty(), "expected at least one usage probe");
    for entry in &probes {
        assert_eq!(entry["entrypoint"], "octet", "usage probe entrypoint: {entry}");
    }

    let one_shots: Vec<_> = record.iter().filter(|entry| entry["who"] == "claude-one-shot").collect();
    assert!(!one_shots.is_empty(), "expected at least one claude-one-shot run");
    for entry in &one_shots {
        assert_eq!(entry["entrypoint"], "octet", "one-shot entrypoint: {entry}");
    }

    let sign_ins: Vec<_> = record.iter().filter(|entry| entry["who"] == "claude-sign-in").collect();
    assert!(!sign_ins.is_empty(), "expected at least one claude-sign-in run");
    for entry in &sign_ins {
        assert_eq!(entry["entrypoint"], "octet", "sign-in entrypoint: {entry}");
    }

    let statuses: Vec<_> = record.iter().filter(|entry| entry["who"] == "claude-auth-status").collect();
    assert!(!statuses.is_empty(), "expected at least one claude-auth-status run");
    for entry in &statuses {
        assert_eq!(entry["entrypoint"], "octet", "auth status entrypoint: {entry}");
    }

    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_thread_with_guard_off_still_passes_ten_year_cleanup_without_touching_profile_dir() {
    let mut h = Harness::start("ci-cleanup").await;
    // Switch the command guard off so `config.guard` is inactive.
    std::fs::write(h.paths.root().join("guard-off"), "").unwrap();

    let account = h.account("claude", "work").await;
    let profile_dir = h.login_folder(&account);
    let before = entries_in(&profile_dir);

    let thread = h.thread().await;
    let events = h.ask(&thread, "hello without guard").await;
    assert_eq!(stop_reason(&events), StopReason::Completed);

    let starts: Vec<_> = h
        .fake_record()
        .into_iter()
        .filter(|entry| entry["who"] == "claude" && entry.get("args").is_some())
        .collect();
    assert!(!starts.is_empty(), "expected a claude thread start");
    let start = &starts[0];
    assert_eq!(start["settings"]["cleanupPeriodDays"], 3650, "thread settings: {start}");
    assert!(start["settings"].get("hooks").is_none(), "guard is off so hooks must be absent: {start}");

    // Nothing was written inside CLAUDE_CONFIG_DIR.
    let after = entries_in(&profile_dir);
    assert_eq!(before, after, "Octet must never write files into CLAUDE_CONFIG_DIR");

    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn signed_out_thread_holds_messages_and_runs_them_after_sign_in_again() {
    let mut h = Harness::start("ci-signin-queue").await;
    assert!(h.client.can("thread_sign_in"), "engine should advertise thread_sign_in");
    let account = h.account("claude", "work").await;
    let thread = h.thread().await;

    // 1. Trigger an auth error on the thread.
    let events = h.ask(&thread, "[auth] please check").await;
    assert_eq!(stop_reason(&events), StopReason::Failed);

    let snap = h
        .wait_for(&thread, |s| s.meta.waiting.as_ref().is_some_and(|w| w.reason == WaitReason::SignedOut))
        .await;
    let waiting = snap.meta.waiting.as_ref().unwrap();
    assert_eq!(waiting.reason, WaitReason::SignedOut);
    assert!(waiting.until.is_none());
    assert!(waiting.message.contains("Claude Code"), "message: {}", waiting.message);

    // ContinueNow is refused while signed out.
    let err = h.client.continue_now(&thread).await.unwrap_err();
    assert!(err.to_string().contains("Sign in again first"), "unexpected error: {err:#}");

    // 2. Send a message while signed out: it waits in the held queue and does NOT clear `waiting`.
    h.client.send(&thread, "queued while signed out").await.unwrap();
    let snap = h
        .wait_for(&thread, |s| {
            s.queue_held
                && s.queue.iter().any(|m| m.text == "queued while signed out")
                && s.meta.waiting.as_ref().is_some_and(|w| w.reason == WaitReason::SignedOut)
        })
        .await;
    assert!(snap.queue_held);
    assert_eq!(snap.queue.len(), 1);
    assert_eq!(snap.queue[0].text, "queued while signed out");
    assert_eq!(snap.meta.waiting.as_ref().map(|w| w.reason), Some(WaitReason::SignedOut));

    // 3. Sign in again on that account -> waiting clears and the queued message runs!
    let step = h.client.sign_in_again("claude", &account.id, false).await.unwrap();
    let done = h.sign_in_done(&step.id).await;
    assert!(done.is_ok(), "sign in again should succeed: {done:?}");

    let events = h.turn(&thread).await;
    assert_eq!(stop_reason(&events), StopReason::Completed);
    assert!(answer(&events).contains("queued while signed out"), "answer: {}", answer(&events));

    let after = h.wait_idle(&thread).await;
    assert!(after.meta.waiting.is_none(), "waiting should be cleared after sign-in");
    assert!(after.queue.is_empty(), "queue should be drained after sign-in");
    assert!(!after.queue_held);

    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn signed_out_thread_without_queued_messages_carries_on_after_sign_in_again() {
    let mut h = Harness::start("ci-signin-carry").await;
    let account = h.account("claude", "work").await;
    let thread = h.thread().await;

    // 1. Trigger an auth error on the thread.
    let events = h.ask(&thread, "[auth] stopped mid work").await;
    assert_eq!(stop_reason(&events), StopReason::Failed);

    h.wait_for(&thread, |s| s.meta.waiting.as_ref().is_some_and(|w| w.reason == WaitReason::SignedOut)).await;

    // 2. Sign in again with no queued messages -> engine automatically sends "Carry on from where you stopped."
    let step = h.client.sign_in_again("claude", &account.id, false).await.unwrap();
    let done = h.sign_in_done(&step.id).await;
    assert!(done.is_ok(), "sign in again should succeed: {done:?}");

    let events = h.turn(&thread).await;
    assert_eq!(stop_reason(&events), StopReason::Completed);
    assert!(
        events.iter().any(|ev| matches!(
            &ev.kind,
            EventKind::UserMessage { text, by_octet: true, .. }
                if text == "Carry on from where you stopped."
        )),
        "expected automatic carry-on message in {events:?}"
    );

    let after = h.wait_idle(&thread).await;
    assert!(after.meta.waiting.is_none(), "waiting should be cleared after sign-in");

    h.finish().await;
}
