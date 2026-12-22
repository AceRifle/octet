//! Side question beside a thread (capability `side_question`):
//! - Can be created while the main thread is idle or while it is running a slow turn.
//! - Uses its own model/provider, receives the main thread's conversation history,
//!   runs read-only, and never touches the main thread's events or vendor sessions.
//! - Deleting a side thread never deletes the main thread's worktree; deleting the
//!   main thread cascades and removes its side threads.

mod common;

use std::time::Duration;

use common::*;
use octet_core::event::{Event, EventKind, StopReason};
use octet_core::model::{Isolation, Target, ThreadStatus};
use octet_core::proto::{Notification, ThreadSnapshot, CAPABILITIES};
use octet_engine::NewThread;

fn assistant_texts(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::AssistantMessage { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn turn_stop(events: &[Event]) -> Option<StopReason> {
    events.iter().rev().find_map(|event| match &event.kind {
        EventKind::TurnCompleted { stop, .. } => Some(*stop),
        _ => None,
    })
}

async fn find_thread(h: &Harness, id: &str) -> Option<ThreadSnapshot> {
    h.client.threads(true).await.unwrap().into_iter().find(|t| t.meta.id == id)
}

#[tokio::test(flavor = "multi_thread")]
async fn side_question_uses_own_model_with_main_history_and_leaves_main_untouched() {
    assert!(CAPABILITIES.contains(&"side_question"));
    let mut h = Harness::start("side-question-basic").await;
    h.account("claude", "claude-main").await;
    h.account("codex", "codex-side").await;

    let main = h.thread().await;
    h.client.send(&main, "Our project uses SQLite for storage.").await.unwrap();
    let events = h.turn(&main).await;
    assert_eq!(turn_stop(&events), Some(StopReason::Completed));
    let main_before = h.wait_idle(&main).await;
    let main_events_before = std::fs::read_to_string(h.paths.events_file(&main)).unwrap();
    let main_sessions_before = main_before.meta.backend_sessions.clone();

    // Create a side question with a different provider/model while main is idle.
    let side_target = Target::new("codex", "gpt-5.4");
    let side = h.client.create_side_thread(&main, Some(side_target.clone()), None, None).await.unwrap();
    assert_eq!(side.meta.side_of.as_deref(), Some(main.as_str()));
    assert!(side.meta.read_only, "side thread must be read-only");
    assert_eq!(side.meta.isolation, Isolation::Folder);
    assert_eq!(side.meta.target.provider, "codex");
    assert_eq!(side.meta.target.model, "gpt-5.4");
    assert!(side.meta.backend_sessions.is_empty());
    assert!(side.meta.parent.is_none());
    let history_seq = side.meta.side_history_seq.expect("side_history_seq should be recorded");
    assert!(history_seq > 0);

    // Refuses creating a side question of a side question.
    assert!(h.client.create_side_thread(&side.meta.id, None, None, None).await.is_err());

    // Send a question in the side thread and verify it sees main history without touching main.
    h.client.subscribe(&side.meta.id, 0).await.unwrap();
    h.client.send(&side.meta.id, "[history] What database does our project use?").await.unwrap();
    let side_turn = h.turn(&side.meta.id).await;
    assert_eq!(turn_stop(&side_turn), Some(StopReason::Completed));
    let side_after = h.wait_idle(&side.meta.id).await;
    assert!(!side_after.meta.unread, "side thread should never be marked unread");

    let side_events = h.history(&side.meta.id).await;
    let after_history: Vec<_> =
        side_events.iter().filter(|e| e.seq.is_some_and(|s| s > history_seq)).cloned().collect();
    let replies = assistant_texts(&after_history);
    assert!(!replies.is_empty(), "expected side reply after history_seq={history_seq}");
    let combined = replies.join("\n");
    assert!(
        combined.contains("SQLite")
            || side_events
                .iter()
                .any(|e| matches!(&e.kind, EventKind::UserMessage { text, .. } if text.contains("SQLite"))),
        "side thread should include main thread's history: {side_events:?}"
    );

    // Main thread's events.jsonl and backend_sessions must be completely untouched.
    let main_events_after = std::fs::read_to_string(h.paths.events_file(&main)).unwrap();
    assert_eq!(main_events_before, main_events_after);
    let main_after = find_thread(&h, &main).await.unwrap();
    assert_eq!(main_after.meta.backend_sessions, main_sessions_before);
}

#[tokio::test(flavor = "multi_thread")]
async fn side_question_works_while_main_is_running_and_deletes_safely() {
    let mut h = Harness::start("side-question-running-delete").await;
    h.account("claude", "claude-main").await;
    h.account("codex", "codex-side").await;
    make_repo(&h.project);

    // Create a main thread with its own git worktree copy.
    let main_snap = h
        .client
        .start_thread(NewThread {
            project_dir: h.project.clone(),
            isolation: Some(Isolation::Copy),
            ..Default::default()
        })
        .await
        .unwrap();
    let main = main_snap.meta.id.clone();
    h.client.subscribe(&main, 0).await.unwrap();
    h.client.send(&main, "First turn in copy").await.unwrap();
    let events = h.turn(&main).await;
    assert_eq!(turn_stop(&events), Some(StopReason::Completed));
    let main_snap = h.wait_idle(&main).await;
    let worktree_root = main_snap.meta.workspace.as_ref().expect("main should have a worktree").root.clone();
    assert!(worktree_root.is_dir());

    // Start a slow turn on main and hold it so main stays Running.
    let hold_file = worktree_root.join("octet-fake-hold");
    std::fs::write(&hold_file, "").unwrap();
    h.client.send(&main, "[slow] working on a big refactor").await.unwrap();
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        let cur = find_thread(&h, &main).await.unwrap();
        if cur.meta.status == ThreadStatus::Running {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "main thread never entered Running");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // Creating a side question while main is Running must succeed!
    let side =
        h.client.create_side_thread(&main, Some(Target::new("codex", "gpt-5.4")), None, None).await.unwrap();
    assert_eq!(side.meta.side_of.as_deref(), Some(main.as_str()));
    assert_eq!(
        side.meta.workspace.as_ref().map(|w| w.root.clone()),
        Some(worktree_root.clone()),
        "side thread should share main's worktree read-only"
    );

    // Let main finish its slow turn.
    let _ = std::fs::remove_file(&hold_file);
    let events = h.turn(&main).await;
    assert_eq!(turn_stop(&events), Some(StopReason::Completed));
    h.wait_idle(&main).await;

    // Deleting the side thread (even with worktree=true) must NOT remove main's worktree!
    h.client.delete_thread(&side.meta.id, true).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(worktree_root.is_dir(), "deleting side thread must NOT delete main's worktree");
    assert!(find_thread(&h, &main).await.is_some());

    // Create another side thread, then delete main -> side thread must be cascade-deleted too.
    let side2 = h.client.create_side_thread(&main, None, None, None).await.unwrap();
    let side2_id = side2.meta.id.clone();
    h.client.delete_thread(&main, true).await.unwrap();
    let notices = h.notices_for(Duration::from_millis(300)).await;
    let deleted: Vec<String> = notices
        .into_iter()
        .filter_map(|n| match n {
            Notification::ThreadDeleted { thread } => Some(thread),
            _ => None,
        })
        .collect();
    assert!(deleted.contains(&side2_id), "deleting main should cascade-delete side2: {deleted:?}");
    assert!(deleted.contains(&main), "deleting main should report main deleted: {deleted:?}");
    assert!(find_thread(&h, &side2_id).await.is_none());
    assert!(find_thread(&h, &main).await.is_none());
}
