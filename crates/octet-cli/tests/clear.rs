//! `/clear`: a new conversation in the same thread. The AI starts again and
//! is told nothing of what was said before; the conversation above stays in
//! the log, as do the checkpoints, the queue and what was used.

mod common;

use common::*;
use octet_core::event::{Event, EventKind, StopReason, CLEARED_TEXT};
use octet_core::model::ThreadStatus;

const BUSY: &str = "Wait until the AI has finished, or stop it first.";
/// How a briefing of an earlier conversation begins (see `History::handoff`).
const BRIEFING: &str = "[Octet] This conversation is being continued";

/// The fake Claude Code's record: every start and every message, in order.
fn starts(h: &Harness) -> Vec<serde_json::Value> {
    h.fake_record().into_iter().filter(|entry| entry["who"] == "claude" && !entry["args"].is_null()).collect()
}

fn last_message(h: &Harness) -> String {
    let record = h.fake_record();
    let last =
        record.iter().rev().find(|entry| entry["who"] == "claude" && !entry["message"].is_null()).unwrap();
    last["message"]["content"].as_str().unwrap_or_default().to_string()
}

fn user_texts(events: &[Event]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::UserMessage { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_conversation_starts_fresh_and_the_old_one_stays_in_the_log() {
    let mut h = Harness::start("clear").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;

    // Nothing to clear yet.
    let err = h.client.clear(&thread).await.unwrap_err().to_string();
    assert_eq!(err, "There is no conversation to clear yet.");

    h.ask(&thread, "the word is heron").await;
    let answered = h.ask(&thread, "[session]").await;
    let first_session = answer(&answered);
    assert!(first_session.starts_with("session="), "{first_session}");
    h.wait_idle(&thread).await;

    // Not while the AI works.
    h.hold(true);
    h.client.send(&thread, "[slow] busy").await.unwrap();
    h.wait_for(&thread, |snapshot| snapshot.meta.status == ThreadStatus::Running).await;
    assert_eq!(h.client.clear(&thread).await.unwrap_err().to_string(), BUSY);
    h.hold(false);
    h.turn(&thread).await;
    h.wait_idle(&thread).await;
    let usage = h.client.usage_history(30).await.unwrap();
    assert!(!usage.totals.is_empty());
    let started = starts(&h).len();

    h.client.clear(&thread).await.unwrap();
    let events =
        h.until(&thread, |kind| matches!(kind, EventKind::Info { text } if text == CLEARED_TEXT)).await;
    // The divider for windows that draw it, then the line for those that do not.
    let kinds: Vec<&EventKind> = events.iter().map(|event| &event.kind).collect();
    let at = kinds.iter().position(|kind| matches!(kind, EventKind::Cleared)).expect("a cleared event");
    assert!(matches!(kinds[at + 1], EventKind::Info { text } if text == CLEARED_TEXT), "{kinds:?}");
    // The context meter starts again. (The runner says so in the state it
    // sends after those two events: the engine may answer a question about
    // the thread between them, so the test waits for that state.)
    let cleared = h
        .wait_for(&thread, |snapshot| snapshot.meta.status == ThreadStatus::Idle && snapshot.usage.is_none())
        .await;
    assert!(cleared.meta.backend_session().is_none(), "the vendor's session is forgotten");
    // What was used stays counted.
    assert_eq!(h.client.usage_history(30).await.unwrap(), usage);

    // Everything said before is still in the log.
    let history = h.history(&thread).await;
    assert_eq!(user_texts(&history), ["the word is heron", "[session]", "[slow] busy"]);
    assert!(history.iter().any(|event| matches!(event.kind, EventKind::Cleared)));

    // The next message starts a new session, not a resumed one, and is not
    // told what was said before.
    let events = h.ask(&thread, "[session]").await;
    assert_eq!(stop_reason(&events), StopReason::Completed);
    let said = answer(&events);
    assert!(said.contains("resumed=false"), "{said}");
    assert_ne!(said, first_session);
    let start = starts(&h).pop().unwrap();
    assert!(starts(&h).len() > started);
    assert!(!start["args"].to_string().contains("--resume"), "{start}");
    let message = last_message(&h);
    assert!(!message.contains(BRIEFING) && !message.contains("heron"), "{message}");
    // And a plain message gets the plain answer.
    assert_eq!(answer(&h.ask(&thread, "hello again").await), "You said: hello again");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_conversation_keeps_the_queue_and_the_steps() {
    let mut h = Harness::start("clear-keeps").await;
    make_repo(&h.project);
    h.account("claude", "main").await;
    let thread = h.thread().await;
    h.ask(&thread, "[write:one.txt=first]").await;
    h.wait_idle(&thread).await;

    // A held queue (after a stop) is still there, still held.
    h.hold(true);
    h.client.send(&thread, "[slow] long job").await.unwrap();
    h.wait_for(&thread, |snapshot| snapshot.meta.status == ThreadStatus::Running).await;
    h.client.send(&thread, "queued one").await.unwrap();
    h.wait_for(&thread, |snapshot| snapshot.queue.len() == 1).await;
    h.client.interrupt(&thread).await.unwrap();
    h.hold(false);
    h.turn(&thread).await;
    h.wait_for(&thread, |snapshot| snapshot.queue_held).await;
    let steps = h.client.diff(&thread).await.unwrap().steps;

    h.client.clear(&thread).await.unwrap();
    h.until(&thread, |kind| matches!(kind, EventKind::Info { text } if text == CLEARED_TEXT)).await;
    let after = h.wait_idle(&thread).await;
    assert_eq!(after.queue.iter().map(|queued| queued.text.as_str()).collect::<Vec<_>>(), ["queued one"]);
    assert!(after.queue_held);
    // The steps and what they changed are as they were.
    let diff = h.client.diff(&thread).await.unwrap();
    assert_eq!(diff.steps, steps);
    assert_eq!(diff.files.iter().map(|file| file.path.as_str()).collect::<Vec<_>>(), ["one.txt"]);

    // Going on: the queued message is the first of the new conversation.
    h.client.resume_queue(&thread).await.unwrap();
    assert_eq!(answer(&h.turn(&thread).await), "You said: queued one");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn compacting_still_briefs_the_new_session() {
    let mut h = Harness::start("clear-compact").await;
    h.account("antigravity", "main").await;
    let thread = h.thread().await;
    h.ask(&thread, "the word is heron").await;
    h.wait_idle(&thread).await;
    h.client.compact(&thread).await.unwrap();
    h.until(&thread, |kind| matches!(kind, EventKind::Compacted { .. })).await;
    h.wait_idle(&thread).await;
    let said = answer(&h.ask(&thread, "what was the word?").await);
    assert!(said.contains(BRIEFING) && said.contains("Summary of earlier conversation:"), "{said}");
    assert!(!h.history(&thread).await.iter().any(|event| matches!(event.kind, EventKind::Cleared)));
    h.finish().await;
}
