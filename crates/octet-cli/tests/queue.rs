//! The queue: messages sent while the AI works wait their turn. After a
//! stop, a failed turn or a restart they are held until the user lets them
//! go on, and one that is still queued can be changed.

mod common;

use common::*;
use octet_core::event::{EventKind, StopReason};
use octet_core::model::{Attachment, ThreadStatus};
use octet_core::proto::ThreadSnapshot;

const NOTHING_HELD: &str = "Nothing in this thread's queue is being held back.";
const ALREADY_SENT: &str = "That message has already been sent, so it can no longer be changed.";

fn texts(snapshot: &ThreadSnapshot) -> Vec<&str> {
    snapshot.queue.iter().map(|queued| queued.text.as_str()).collect()
}

/// What the fake Claude Code was sent, message by message.
fn sent(h: &Harness) -> Vec<String> {
    h.fake_record()
        .into_iter()
        .filter(|entry| entry["who"] == "claude" && !entry["message"].is_null())
        .map(|entry| entry["message"]["content"].as_str().unwrap_or_default().to_string())
        .collect()
}

/// `queue_held` of the thread as `octet threads --json` prints it.
fn held_in_json(h: &Harness, thread: &str) -> serde_json::Value {
    let (ok, said) = h.octet(&["threads", "--json"]);
    assert!(ok, "{said}");
    let listed: serde_json::Value = serde_json::from_str(&said).unwrap();
    let found =
        listed.as_array().unwrap().iter().find(|entry| entry["meta"]["id"] == thread).unwrap().clone();
    found["queue_held"].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_holds_the_queue_until_it_is_let_go_and_a_queued_message_can_be_changed() {
    let mut h = Harness::start("queue-held").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    let notes = h.scratch().join("notes.txt");
    std::fs::write(&notes, "the word is heron\n").unwrap();

    // Nothing is held while nothing is queued.
    assert_eq!(h.client.resume_queue(&thread).await.unwrap_err().to_string(), NOTHING_HELD);
    assert_eq!(held_in_json(&h, &thread), false);

    h.hold(true);
    h.client.send(&thread, "[slow] long job").await.unwrap();
    h.wait_for(&thread, |snapshot| snapshot.meta.status == ThreadStatus::Running).await;
    h.client.send(&thread, "queued one").await.unwrap();
    h.client.send_with(&thread, "queued two", std::slice::from_ref(&notes)).await.unwrap();
    let waiting = h.wait_for(&thread, |snapshot| snapshot.queue.len() == 2).await;
    assert!(!waiting.queue_held, "a queue behind running work is not held");

    // Stopped with two messages queued: they are held, and it says so.
    h.client.interrupt(&thread).await.unwrap();
    h.hold(false);
    assert_eq!(stop_reason(&h.turn(&thread).await), StopReason::Interrupted);
    let held = h.wait_for(&thread, |snapshot| snapshot.queue_held).await;
    assert_eq!(texts(&held), ["queued one", "queued two"]);
    assert_eq!(held.meta.status, ThreadStatus::Idle);
    assert_eq!(held_in_json(&h, &thread), true);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(texts(&h.snapshot(&thread).await), ["queued one", "queued two"], "nothing went by itself");

    // A queued message is changed in its place; its file stays with it.
    let (one, two) = (held.queue[0].id, held.queue[1].id);
    assert_eq!(
        h.client.edit_queued(&thread, two, "  ").await.unwrap_err().to_string(),
        "There is nothing to send."
    );
    h.client.edit_queued(&thread, two, "queued two, changed").await.unwrap();
    let edited = h.wait_for(&thread, |snapshot| texts(snapshot).contains(&"queued two, changed")).await;
    assert_eq!(texts(&edited), ["queued one", "queued two, changed"]);
    assert_eq!((edited.queue[1].id, &edited.queue[1].attachments), (two, &vec![Attachment::of(&notes)]));
    assert!(edited.queue_held, "changing a message lets nothing go");

    // Going on sends them in order, the changed one as it now reads.
    h.client.resume_queue(&thread).await.unwrap();
    assert_eq!(answer(&h.turn(&thread).await), "You said: queued one");
    let events = h.turn(&thread).await;
    let attached = format!("\n\nAttached files:\n- {}", notes.display());
    assert_eq!(answer(&events), format!("You said: queued two, changed{attached}"));
    let done =
        h.wait_for(&thread, |snapshot| snapshot.queue.is_empty() && !snapshot.meta.status.is_busy()).await;
    assert!(!done.queue_held);
    let said = sent(&h);
    assert_eq!(said[said.len() - 2..], ["queued one".to_string(), format!("queued two, changed{attached}")]);
    // The conversation shows what was sent.
    let history = h.history(&thread).await;
    assert!(history.iter().any(|event| matches!(&event.kind,
        EventKind::UserMessage { text, .. } if text == "queued two, changed")));

    // A message that has been sent can no longer be changed, and there is
    // nothing left to let go.
    assert_eq!(h.client.edit_queued(&thread, one, "too late").await.unwrap_err().to_string(), ALREADY_SENT);
    assert_eq!(h.client.resume_queue(&thread).await.unwrap_err().to_string(), NOTHING_HELD);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_turn_holds_the_queue_and_a_new_message_lets_it_go() {
    let mut h = Harness::start("queue-failed").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;

    h.hold(true);
    h.client.send(&thread, "[crash] now").await.unwrap();
    h.wait_for(&thread, |snapshot| snapshot.meta.status == ThreadStatus::Running).await;
    h.client.send(&thread, "queued one").await.unwrap();
    h.wait_for(&thread, |snapshot| snapshot.queue.len() == 1).await;
    h.hold(false);
    assert_eq!(stop_reason(&h.turn(&thread).await), StopReason::Failed);
    let held = h.wait_for(&thread, |snapshot| snapshot.queue_held).await;
    assert_eq!(texts(&held), ["queued one"]);

    // A new message lets the queue go on: what was queued first.
    h.client.send(&thread, "a new one").await.unwrap();
    assert_eq!(answer(&h.turn(&thread).await), "You said: queued one");
    assert_eq!(answer(&h.turn(&thread).await), "You said: a new one");
    assert!(!h.wait_idle(&thread).await.queue_held);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restarted_runner_holds_the_queue() {
    let mut h = Harness::start("queue-restart").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;

    h.hold(true);
    h.client.send(&thread, "[slow] long job").await.unwrap();
    h.wait_for(&thread, |snapshot| snapshot.meta.status == ThreadStatus::Running).await;
    h.client.send(&thread, "queued one").await.unwrap();
    h.wait_for(&thread, |snapshot| snapshot.queue.len() == 1).await;
    h.client.interrupt(&thread).await.unwrap();
    h.hold(false);
    h.turn(&thread).await;
    h.wait_for(&thread, |snapshot| snapshot.queue_held).await;
    let before = sent(&h).len();

    // A new runner reads the queue from disk and holds it too, even once it
    // has its settings.
    h.restart_runner(&thread).await;
    let id = h.snapshot(&thread).await.queue[0].id;
    h.client.edit_queued(&thread, id, "queued one, after the restart").await.unwrap();
    let edited = h.wait_for(&thread, |snapshot| texts(snapshot) == ["queued one, after the restart"]).await;
    assert!(edited.queue_held);
    assert!(h.client.status().await.unwrap().runners.iter().any(|runner| runner.thread == thread));
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert_eq!(texts(&h.snapshot(&thread).await), ["queued one, after the restart"]);
    assert_eq!(sent(&h).len(), before, "nothing was sent by itself");

    h.client.resume_queue(&thread).await.unwrap();
    assert_eq!(answer(&h.turn(&thread).await), "You said: queued one, after the restart");
    h.finish().await;
}
