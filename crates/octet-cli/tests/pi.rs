//! Pi (`pi --mode rpc`) end-to-end tests: the real engine and runners, with
//! the fake agent speaking Pi's documented `--mode rpc` JSONL protocol.

mod common;

use std::time::{Duration, Instant};

use common::*;
use octet_core::event::{ErrorKind, EventKind, StopReason};
use octet_core::model::{Target, ThreadStatus};

#[tokio::test(flavor = "multi_thread")]
async fn pi_streams_answer_and_tool_calls_and_completes() {
    let mut h = Harness::start("pi-answer").await;
    h.account("pi", "main").await;
    let thread = h.thread().await;
    assert_eq!(h.snapshot(&thread).await.meta.target.provider, "pi");

    let events = h.ask(&thread, "hello pi [tool]").await;
    assert_eq!(answer(&events), "You said: hello pi [tool]");
    assert_eq!(streamed(&events), "You said: hello pi [tool]");
    assert_eq!(stop_reason(&events), StopReason::Completed);
    assert!(errors(&events).is_empty(), "{:?}", errors(&events));

    assert!(
        events.iter().any(|e| matches!(&e.kind, EventKind::ToolCall { name, .. } if name == "read")),
        "expected ToolCall event in {events:?}"
    );
    assert!(
        events.iter().any(
            |e| matches!(&e.kind, EventKind::ToolResult { output, is_error: false, .. } if output == "ok")
        ),
        "expected ToolResult event in {events:?}"
    );

    let snapshot = h.wait_idle(&thread).await;
    assert!(snapshot.meta.backend_session().is_some(), "pi session id should be kept");

    // Stopping / clearing the live Pi session closes stdin and exits within END_GRACE.
    let asked = Instant::now();
    h.client.clear(&thread).await.unwrap();
    h.until(&thread, |kind| matches!(kind, EventKind::Cleared)).await;
    assert!(asked.elapsed() < Duration::from_secs(2), "pi shutdown should exit cleanly on stdin EOF");

    h.wait_idle(&thread).await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pi_steers_mid_turn_without_restarting() {
    let mut h = Harness::start("pi-steer").await;
    h.account("pi", "main").await;
    let thread = h.thread().await;

    let hold = h.project.join("octet-fake-hold");
    std::fs::write(&hold, "").unwrap();

    h.client.send(&thread, "work [slow]").await.unwrap();
    h.until(&thread, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;

    // Steer mid-turn: Pi receives `"streamingBehavior": "steer"` on stdin.
    h.client.steer_text(&thread, "pivot now").await.unwrap();
    h.until(&thread, |kind| matches!(kind, EventKind::UserMessage { steer: true, .. })).await;
    // Give the fake-agent poll loop a tick to consume stdin before releasing hold.
    tokio::time::sleep(Duration::from_millis(60)).await;
    let _ = std::fs::remove_file(&hold);

    let events = h.turn(&thread).await;
    assert_eq!(stop_reason(&events), StopReason::Completed);
    let reply = answer(&events);
    assert!(reply.contains("steered: pivot now"), "expected steered reply, got: {reply}");

    let record = h.fake_record();
    assert!(
        record.iter().any(|entry| {
            entry["who"] == "pi"
                && entry["type"] == "prompt"
                && entry["streamingBehavior"] == "steer"
                && entry["message"].as_str().is_some_and(|m| m.contains("pivot now"))
        }),
        "expected steer prompt in fake record: {record:?}"
    );

    h.wait_idle(&thread).await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pi_aborts_running_turn_cleanly_and_stays_usable() {
    let mut h = Harness::start("pi-abort").await;
    h.account("pi", "main").await;
    let thread = h.thread().await;

    let hold = h.project.join("octet-fake-hold");
    std::fs::write(&hold, "").unwrap();

    h.client.send(&thread, "long task [slow]").await.unwrap();
    h.until(&thread, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;

    h.client.interrupt(&thread).await.unwrap();
    let _ = std::fs::remove_file(&hold);

    let events = h.turn(&thread).await;
    assert_eq!(stop_reason(&events), StopReason::Interrupted);

    // The session stays alive after abort (stdin was NOT closed) and answers the next turn.
    let next = h.ask(&thread, "after abort").await;
    assert_eq!(answer(&next), "You said: after abort");
    assert_eq!(stop_reason(&next), StopReason::Completed);

    let record = h.fake_record();
    assert!(
        record.iter().any(|entry| entry["who"] == "pi" && entry["type"] == "abort"),
        "expected abort command in fake record: {record:?}"
    );

    h.wait_idle(&thread).await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pi_classifies_auth_and_rate_limit_errors() {
    let mut h = Harness::start("pi-errors").await;
    h.account("pi", "main").await;
    let target = Target::new("pi", "default");
    let thread = h.client.create_thread(&h.project, Some(target), None, None).await.unwrap().meta.id;
    h.client.subscribe(&thread, 0).await.unwrap();

    let auth_events = h.ask(&thread, "check [auth]").await;
    assert_eq!(stop_reason(&auth_events), StopReason::Failed);
    assert!(
        auth_events.iter().any(|e| matches!(&e.kind, EventKind::Error { kind: ErrorKind::Auth, .. })),
        "expected ErrorKind::Auth in {auth_events:?}"
    );

    let limit_events = h.ask(&thread, "check [limit]").await;
    assert_eq!(stop_reason(&limit_events), StopReason::Failed);
    assert!(
        limit_events.iter().any(|e| matches!(&e.kind, EventKind::Error { kind: ErrorKind::Limit, .. })),
        "expected ErrorKind::Limit in {limit_events:?}"
    );

    assert_eq!(h.snapshot(&thread).await.meta.status, ThreadStatus::Error);
    h.finish().await;
}
