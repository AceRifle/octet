//! Stopping an AI's program that is at rest takes no time to speak of: its
//! input is ended by giving the handle up, and the program goes by itself
//! (on Windows, tokio's `shutdown` of the input only flushed it, and every
//! stop waited its three seconds and then killed). Seen through clearing
//! (`/clear`), which stops the thread's program before it appends `Cleared`.

mod common;

use std::time::{Duration, Instant};

use common::*;
use octet_core::event::EventKind;
use octet_core::model::Target;

/// A thread on `provider`, its program started by a message and at rest,
/// stopped three times; each stop well under a second. `cue`: a file left in
/// Octet's home for the fake agent first.
async fn stops_at_once(name: &str, provider: &str, cue: Option<&str>) {
    let mut h = Harness::start(name).await;
    if let Some(cue) = cue {
        std::fs::write(h.paths.root().join(cue), "").unwrap();
    }
    h.account(provider, "main").await;
    let target = Target::new(provider, "default");
    let thread = h.client.create_thread(&h.project, Some(target), None, None).await.unwrap().meta.id;
    h.client.subscribe(&thread, 0).await.unwrap();
    for run in 1..=3 {
        let said = answer(&h.ask(&thread, &format!("message {run}")).await);
        assert!(said.contains(&format!("message {run}")), "{provider}: {said}");
        h.wait_idle(&thread).await;
        let asked = Instant::now();
        h.client.clear(&thread).await.unwrap();
        h.until(&thread, |kind| matches!(kind, EventKind::Cleared)).await;
        let took = asked.elapsed();
        assert!(took < Duration::from_secs(1), "{provider}, stop {run} took {took:?}");
    }
    h.wait_idle(&thread).await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_code_stops_at_once() {
    stops_at_once("stop-claude", "claude", None).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn codex_stops_at_once() {
    stops_at_once("stop-codex", "codex", None).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_over_acp_stops_at_once() {
    stops_at_once("stop-acp", "cursor", None).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn antigravity_over_acp_stops_at_once() {
    stops_at_once("stop-agy-acp", "antigravity", None).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn antigravity_the_old_way_stops_at_once() {
    stops_at_once("stop-agy-old", "antigravity", Some("fake-agy-no-acp")).await;
}
