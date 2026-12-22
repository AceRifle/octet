//! Auto-compact at chosen context fullness (`Settings::auto_compact_percent`,
//! `Settings::auto_compact_by_provider`, capability `auto_compact`).

mod common;

use std::time::Duration;

use common::*;
use octet_core::event::{EventKind, StopReason};
use octet_core::model::ThreadStatus;
use octet_core::proto::Settings;

#[tokio::test(flavor = "multi_thread")]
async fn out_of_range_auto_compact_thresholds_are_rejected() {
    let h = Harness::start("auto-compact-validate").await;
    let base = h.client.settings().await.unwrap();

    for bad in [49u8, 96u8] {
        let mut s = base.clone();
        s.auto_compact_percent = Some(bad);
        let err = h.client.set_settings(s).await.unwrap_err().to_string();
        assert_eq!(err, "Auto-compact fullness must be between 50% and 95%.", "global {bad}");

        let mut s = base.clone();
        s.auto_compact_by_provider.insert("claude".into(), Some(bad));
        let err = h.client.set_settings(s).await.unwrap_err().to_string();
        assert_eq!(err, "Auto-compact fullness must be between 50% and 95%.", "provider {bad}");
    }

    // Boundary values 50 and 95 are accepted.
    let mut ok = base.clone();
    ok.auto_compact_percent = Some(50);
    ok.auto_compact_by_provider.insert("claude".into(), Some(95));
    let saved = h.client.set_settings(ok).await.unwrap();
    assert_eq!(saved.auto_compact_percent, Some(50));
    assert_eq!(saved.auto_compact_by_provider.get("claude"), Some(&Some(95)));

    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn auto_compact_triggers_at_threshold_without_looping_and_respects_overrides() {
    let mut h = Harness::start("auto-compact-trigger").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;

    // Configure global threshold = 80%.
    let mut settings: Settings = h.client.settings().await.unwrap();
    settings.auto_compact_percent = Some(80);
    h.client.set_settings(settings).await.unwrap();

    // 1. Turn finishing at 70% does NOT trigger compaction.
    let events = h.ask(&thread, "[usage:70000/100000] below threshold").await;
    assert_eq!(stop_reason(&events), StopReason::Completed);
    h.wait_idle(&thread).await;
    tokio::time::sleep(Duration::from_millis(250)).await;
    let history = h.history(&thread).await;
    let compacted_count = history.iter().filter(|e| matches!(e.kind, EventKind::Compacted { .. })).count();
    assert_eq!(compacted_count, 0, "70% must not trigger compaction at 80% threshold");

    // 2. Turn finishing at 85% triggers automatic Compacted event and does NOT loop.
    let events = h.ask(&thread, "[usage:85000/100000] over threshold").await;
    assert_eq!(stop_reason(&events), StopReason::Completed);
    h.until(&thread, |kind| matches!(kind, EventKind::Compacted { .. })).await;
    h.wait_for(&thread, |snap| snap.meta.status == ThreadStatus::Idle).await;
    tokio::time::sleep(Duration::from_millis(350)).await;
    let history = h.history(&thread).await;
    let compacted_count = history.iter().filter(|e| matches!(e.kind, EventKind::Compacted { .. })).count();
    assert_eq!(compacted_count, 1, "85% must trigger exactly one compaction and not loop");

    // 3. Per-provider override Some(None) suppresses compaction at 85%.
    let mut settings = h.client.settings().await.unwrap();
    settings.auto_compact_percent = Some(80);
    settings.auto_compact_by_provider.insert("claude".into(), None);
    h.client.set_settings(settings).await.unwrap();

    let events = h.ask(&thread, "[usage:85000/100000] suppressed by provider override").await;
    assert_eq!(stop_reason(&events), StopReason::Completed);
    h.wait_idle(&thread).await;
    tokio::time::sleep(Duration::from_millis(250)).await;
    let history = h.history(&thread).await;
    let compacted_count = history.iter().filter(|e| matches!(e.kind, EventKind::Compacted { .. })).count();
    assert_eq!(compacted_count, 1, "provider override None must suppress auto-compact");

    h.finish().await;
}
