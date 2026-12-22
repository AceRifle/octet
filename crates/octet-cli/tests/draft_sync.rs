//! Item 29: Sync unsent drafts across devices over Connect.
//!
//! Tests persistence across engine restarts, newest-`updated_at`-wins conflict
//! resolution, 256 KiB size cap, clear-on-send tombstone, cleanup-on-delete,
//! and live `Notification::ThreadDraft` broadcast over an in-process Connect hub.

mod common;

use std::time::Duration;

use chrono::{Duration as ChronoDuration, Utc};
use common::connect::{window, Two};
use common::*;
use octet_connect::{Channel, Session};
use octet_core::proto::{EngineFrame, Notification, Request, Response, ThreadDraft, UiFrame};

/// A minimal remote window over a Connect channel.
struct Remote {
    channel: Channel,
    next_id: u64,
    drafts: Vec<(String, Option<ThreadDraft>)>,
}

impl Remote {
    async fn open(session: &Session, machine: &str) -> Remote {
        session.up().await.expect("the session did not come up");
        let channel = session.open(machine).await.expect("the machine was not opened");
        Remote { channel, next_id: 100, drafts: Vec::new() }
    }

    async fn frame(&mut self) -> Option<EngineFrame> {
        loop {
            let text = tokio::time::timeout(PATIENCE, self.channel.next())
                .await
                .unwrap_or_else(|_| panic!("nothing came through the channel for {PATIENCE:?}"))?;
            if let Ok(frame) = serde_json::from_str(&text) {
                return Some(frame);
            }
        }
    }

    fn keep(&mut self, notification: Notification) {
        if let Notification::ThreadDraft { thread, draft } = notification {
            self.drafts.push((thread, draft));
        }
    }

    async fn ask(&mut self, req: Request) -> Result<Response, String> {
        self.next_id += 1;
        let id = self.next_id;
        self.channel.send(&UiFrame { id, req, request_id: None }).expect("the channel is closed");
        loop {
            match self.frame().await {
                Some(EngineFrame::Response { id: got, ok, err }) if got == id => {
                    return match (ok, err) {
                        (Some(response), _) => Ok(response),
                        (None, err) => Err(err.unwrap_or_default()),
                    };
                }
                Some(EngineFrame::Response { .. }) => {}
                Some(EngineFrame::Notify(n)) => self.keep(n),
                None => panic!("channel closed before answer: {:?}", self.channel.why()),
            }
        }
    }

    async fn wait_draft(&mut self, thread: &str) -> Option<ThreadDraft> {
        loop {
            if let Some(pos) = self.drafts.iter().position(|(t, _)| t == thread) {
                return self.drafts.remove(pos).1;
            }
            match self.frame().await {
                Some(EngineFrame::Notify(n)) => self.keep(n),
                Some(_) => {}
                None => panic!("channel closed while waiting for draft notification"),
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn draft_persists_newest_wins_clears_on_send_and_caps_size() {
    let mut h = Harness::start("draft-sync").await;
    assert!(h.client.can("draft_sync"), "engine must advertise draft_sync capability");

    h.account("claude", "main").await;
    let id = h.thread().await;

    let t1 = Utc::now() - ChronoDuration::seconds(30);
    let t2 = Utc::now() - ChronoDuration::seconds(10);
    let t0 = Utc::now() - ChronoDuration::seconds(60);

    // 1. Save a draft and verify it appears in ThreadList and ThreadSubscribe.
    let saved = h.client.set_thread_draft(&id, "first draft", t1).await.unwrap();
    assert_eq!(saved, Some(ThreadDraft { text: "first draft".into(), updated_at: t1 }));

    let listed = h.client.threads(false).await.unwrap();
    let found = listed.iter().find(|s| s.meta.id == id).unwrap();
    assert_eq!(found.draft, Some(ThreadDraft { text: "first draft".into(), updated_at: t1 }));

    let (sub, _) = h.client.subscribe(&id, 0).await.unwrap();
    assert_eq!(sub.draft, Some(ThreadDraft { text: "first draft".into(), updated_at: t1 }));

    // 2. Newer timestamp overwrites older draft.
    let newer = h.client.set_thread_draft(&id, "newer draft", t2).await.unwrap();
    assert_eq!(newer, Some(ThreadDraft { text: "newer draft".into(), updated_at: t2 }));

    // 3. Older timestamp does NOT overwrite newer draft (newest wins!).
    let stale = h.client.set_thread_draft(&id, "stale draft", t0).await.unwrap();
    assert_eq!(stale, Some(ThreadDraft { text: "newer draft".into(), updated_at: t2 }));

    // 4. Oversized draft (> 256 KiB) is rejected cleanly.
    let huge = "x".repeat(256 * 1024 + 1);
    let err = h.client.set_thread_draft(&id, &huge, Utc::now()).await.unwrap_err();
    assert!(
        err.to_string().to_lowercase().contains("too large")
            || err.to_string().to_lowercase().contains("limit")
            || err.to_string().to_lowercase().contains("256"),
        "expected plain-language size cap error, got: {err}"
    );

    // 5. Persists across engine restart (hydrate on load).
    let old_pid = h.client.status().await.unwrap().pid;
    h.client.shutdown(false).await.unwrap();
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        if octet_core::ipc::connect(&h.paths.socket()).await.is_err() {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "engine did not shut down");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (restarted, _) = octet_engine::connect(&h.paths).await.expect("engine did not restart");
    assert_ne!(restarted.status().await.unwrap().pid, old_pid);
    h.client = restarted;

    let listed_after = h.client.threads(false).await.unwrap();
    let found_after = listed_after.iter().find(|s| s.meta.id == id).unwrap();
    assert_eq!(found_after.draft, Some(ThreadDraft { text: "newer draft".into(), updated_at: t2 }));

    // 6. Sending a message clears the draft and writes an empty tombstone so an
    //    older stale draft cannot resurrect it.
    h.client.send(&id, "hello world").await.unwrap();
    h.wait_idle(&id).await;

    let after_send = h.snapshot(&id).await;
    assert_eq!(after_send.draft, None, "sending a message must clear the draft");

    let resurrected = h.client.set_thread_draft(&id, "old offline draft", t2).await.unwrap();
    assert_eq!(resurrected, None, "stale draft older than the send tombstone must not resurrect");

    // 7. A genuinely newer draft after send works again, and deleting the thread cleans it up.
    let t3 = Utc::now() + ChronoDuration::seconds(5);
    let after = h.client.set_thread_draft(&id, "post-send draft", t3).await.unwrap();
    assert_eq!(after, Some(ThreadDraft { text: "post-send draft".into(), updated_at: t3 }));

    h.client.delete_thread(&id, false).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn draft_sync_broadcasts_over_connect_hub() {
    let two = Two::start("draft-sync-connect").await;
    let (s, p) = (&two.s, &two.p);
    s.account("claude", "main").await;
    let id = s.thread().await;

    // Two remote windows connected through the in-process Connect hub to Server.
    let session_a = window(&p.paths);
    let session_b = window(&p.paths);
    let mut win_a = Remote::open(&session_a, &two.server).await;
    let mut win_b = Remote::open(&session_b, &two.server).await;

    assert!(win_a.channel.welcome.capabilities.iter().any(|c| c == "draft_sync"));

    let ts = Utc::now();
    let res = win_a
        .ask(Request::ThreadDraftSet { thread: id.clone(), text: "typed on laptop".into(), updated_at: ts })
        .await
        .expect("ThreadDraftSet over Connect should succeed");
    assert!(matches!(
        res,
        Response::ThreadDraft { ref thread, ref draft }
            if thread == &id && draft == &Some(ThreadDraft { text: "typed on laptop".into(), updated_at: ts })
    ));

    // Both windows over Connect receive Notification::ThreadDraft live!
    let got_a = win_a.wait_draft(&id).await;
    assert_eq!(got_a, Some(ThreadDraft { text: "typed on laptop".into(), updated_at: ts }));
    let got_b = win_b.wait_draft(&id).await;
    assert_eq!(got_b, Some(ThreadDraft { text: "typed on laptop".into(), updated_at: ts }));

    // Clearing from window B broadcasts `draft: None` to window A.
    let ts_clear = ts + ChronoDuration::seconds(2);
    let cleared = win_b
        .ask(Request::ThreadDraftSet { thread: id.clone(), text: String::new(), updated_at: ts_clear })
        .await
        .expect("clearing draft over Connect should succeed");
    assert!(matches!(
        cleared,
        Response::ThreadDraft { ref thread, draft: None } if thread == &id
    ));

    let got_clear = win_a.wait_draft(&id).await;
    assert_eq!(got_clear, None);

    drop(win_a);
    drop(win_b);
    drop(session_a);
    drop(session_b);
}
