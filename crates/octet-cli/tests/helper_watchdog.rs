//! Item 30: Helper (sub-agent) silent watchdog (10 min default, overridable in
//! debug builds via `OCTET_HELPER_SILENT_SECS`) and force-stopping a silent
//! turn (`Request::ThreadForceStop`, capability `"force_stop"`).

mod common;

use std::time::{Duration, Instant};

use common::*;
use octet_core::event::{EventKind, StopReason};
use octet_core::model::{PermissionMode, Target, ThreadStatus};
use octet_core::proto::Notification;

/// A delegated helper that goes silent warns its parent ONCE via both
/// `Notification::HelperSilent` and `EventKind::HelperSilent`, and calling
/// `client.force_stop(&child_id)` immediately terminates the hung helper and
/// unblocks the parent's waiting tool call cleanly.
#[tokio::test(flavor = "multi_thread")]
async fn silent_helper_warns_parent_once_and_force_stop_unblocks() {
    let mut h = Harness::start_with("helper-silent", &[("OCTET_HELPER_SILENT_SECS", "2")]).await;
    assert!(h.client.can("force_stop"), "engine should advertise the `force_stop` capability");
    h.account("claude", "main").await;

    // A second client connection lets us observe raw `Notification::HelperSilent`.
    let (_watch_client, mut watch_notifs) =
        octet_engine::connect_existing(&h.paths).await.unwrap().expect("engine running");

    // Hold `[slow]` half-way so the child hangs silently without answering
    // normal interrupts.
    let hold_file = h.project.join("octet-fake-hold");
    std::fs::write(&hold_file, "hold").unwrap();

    let parent = h
        .client
        .create_thread(&h.project, Some(Target::new("claude", "default")), None, None)
        .await
        .unwrap()
        .meta
        .id;
    h.subscribe(&parent, 0).await;

    // Parent delegates a `[slow]` task to a helper.
    h.client.send(&parent, "[delegate::claude] [slow] hang quietly").await.unwrap();

    // Wait for `Notification::HelperSilent` for our parent.
    let silent = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            match watch_notifs.recv().await {
                Some(Notification::HelperSilent { parent: p, child, title, silent_secs, started })
                    if p == parent =>
                {
                    return (child, title, silent_secs, started);
                }
                Some(_) => {}
                None => panic!("notification stream ended before HelperSilent"),
            }
        }
    })
    .await
    .expect("expected Notification::HelperSilent within 20s");

    let (child_id, title, silent_secs, started) = silent;
    assert!(!child_id.is_empty());
    assert!(!title.is_empty());
    assert!(silent_secs >= 2, "expected silent_secs >= 2, got {silent_secs}");
    assert!(started, "helper should have started before going silent");

    // Confirm the parent's event log also received `EventKind::HelperSilent`.
    let (_, parent_events) = h.client.subscribe(&parent, 0).await.unwrap();
    let silent_events: Vec<_> =
        parent_events.iter().filter(|ev| matches!(ev.kind, EventKind::HelperSilent { .. })).collect();
    assert_eq!(silent_events.len(), 1, "expected exactly 1 HelperSilent event in parent log");

    // Wait another 3 seconds (> silent limit of 2s) and confirm NO second warning!
    let extra_deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < extra_deadline {
        let remaining = extra_deadline.saturating_duration_since(Instant::now());
        match tokio::time::timeout(remaining, watch_notifs.recv()).await {
            Ok(Some(Notification::HelperSilent { parent: p, child: c, .. }))
                if p == parent && c == child_id =>
            {
                panic!("HelperSilent was sent more than once for child {child_id}");
            }
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => break,
        }
    }
    let (_, parent_events_after) = h.client.subscribe(&parent, 0).await.unwrap();
    let silent_events_after: Vec<_> =
        parent_events_after.iter().filter(|ev| matches!(ev.kind, EventKind::HelperSilent { .. })).collect();
    assert_eq!(silent_events_after.len(), 1, "parent event log must still have exactly 1 HelperSilent event");

    // Force-stop the hung child while `octet-fake-hold` is STILL present.
    let stop_started = Instant::now();
    h.client.force_stop(&child_id).await.unwrap();

    // Child should promptly transition to Idle with `last_stop == Some(StopReason::Interrupted)`.
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let (snap, _) = h.client.subscribe(&child_id, 0).await.unwrap();
        if snap.meta.status == ThreadStatus::Idle && snap.meta.last_stop == Some(StopReason::Interrupted) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "child did not become Idle/Interrupted promptly after force_stop (status={:?}, last_stop={:?})",
            snap.meta.status,
            snap.meta.last_stop
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        stop_started.elapsed() < Duration::from_secs(8),
        "force_stop took too long: {:?}",
        stop_started.elapsed()
    );

    // Parent's waiting delegate tool call should unblock and finish cleanly!
    h.wait_idle(&parent).await;

    let _ = std::fs::remove_file(&hold_file);
    h.finish().await;
}

/// A helper that is waiting on user approval (`WaitingApproval`) is NOT silent/stuck
/// and must NOT trigger a false `HelperSilent` warning.
#[tokio::test(flavor = "multi_thread")]
async fn helper_waiting_for_approval_does_not_warn() {
    let mut h = Harness::start_with("helper-approval", &[("OCTET_HELPER_SILENT_SECS", "2")]).await;
    h.account("claude", "main").await;

    let (_watch_client, mut watch_notifs) =
        octet_engine::connect_existing(&h.paths).await.unwrap().expect("engine running");

    let parent = h
        .client
        .create_thread(&h.project, Some(Target::new("claude", "default")), None, Some(PermissionMode::Ask))
        .await
        .unwrap()
        .meta
        .id;
    h.subscribe(&parent, 0).await;

    // Delegate a task that asks for approval (`[tool]`).
    let child = h.client.delegate(&parent, None, None, None, "[tool] run echo hi").await.unwrap().meta.id;

    // Wait until the child is `WaitingApproval`.
    let wait_deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let (snap, _) = h.client.subscribe(&child, 0).await.unwrap();
        if snap.meta.status == ThreadStatus::WaitingApproval {
            break;
        }
        assert!(Instant::now() < wait_deadline, "child never reached WaitingApproval");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // Wait 3.5 seconds (> 2s silent limit) while in WaitingApproval; must NOT warn!
    let check_deadline = Instant::now() + Duration::from_millis(3500);
    while Instant::now() < check_deadline {
        let remaining = check_deadline.saturating_duration_since(Instant::now());
        match tokio::time::timeout(remaining, watch_notifs.recv()).await {
            Ok(Some(Notification::HelperSilent { child: c, .. })) if c == child => {
                panic!("HelperSilent falsely fired while helper was WaitingApproval");
            }
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => break,
        }
    }

    // Clean up by force-stopping the waiting child.
    h.client.force_stop(&child).await.unwrap();
    h.wait_idle(&child).await;
    h.finish().await;
}

/// A helper that produces normal output and completes promptly must NOT trigger
/// `HelperSilent`.
#[tokio::test(flavor = "multi_thread")]
async fn active_helper_does_not_warn() {
    let mut h = Harness::start_with("helper-active", &[("OCTET_HELPER_SILENT_SECS", "2")]).await;
    h.account("claude", "main").await;

    let (_watch_client, mut watch_notifs) =
        octet_engine::connect_existing(&h.paths).await.unwrap().expect("engine running");

    let parent = h
        .client
        .create_thread(&h.project, Some(Target::new("claude", "default")), None, None)
        .await
        .unwrap()
        .meta
        .id;
    h.subscribe(&parent, 0).await;

    let child = h.client.delegate(&parent, None, None, None, "say hello").await.unwrap().meta.id;
    h.wait_idle(&child).await;

    // Drain notifications briefly and ensure no HelperSilent arrived.
    let deadline = Instant::now() + Duration::from_millis(500);
    while Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match tokio::time::timeout(remaining, watch_notifs.recv()).await {
            Ok(Some(Notification::HelperSilent { child: c, .. })) if c == child => {
                panic!("HelperSilent falsely fired for active completed helper");
            }
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => break,
        }
    }

    h.finish().await;
}
