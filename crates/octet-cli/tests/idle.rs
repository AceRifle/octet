//! Workers that have nothing to do go away, and come back when needed.

mod common;

use std::time::Duration;

use common::*;

#[tokio::test(flavor = "multi_thread")]
async fn an_idle_worker_leaves_and_the_chat_resumes_later() {
    let mut h = Harness::start_with("idle", &[("OCTET_RUNNER_IDLE_SECS", "1")]).await;
    h.account("claude", "main").await;
    h.account("codex", "other").await;
    let catalog = h.client.catalog(false).await.unwrap();

    for entry in &catalog {
        let thread = h.client.create_thread(&h.project, entry.default_target(), None, None).await.unwrap();
        let thread = thread.meta.id;
        h.client.subscribe(&thread, 0).await.unwrap();
        let first = answer(&h.ask(&thread, "[session]").await);
        assert!(first.contains("resumed=false"), "{first}");
        let session = first.split_whitespace().next().unwrap().to_string();

        // Nothing happens for a while: the worker and the vendor CLI exit.
        let deadline = tokio::time::Instant::now() + PATIENCE;
        while !h.client.status().await.unwrap().runners.is_empty() {
            assert!(tokio::time::Instant::now() < deadline, "the idle worker never left");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        h.wait_idle(&thread).await;

        // The next message starts a worker again, on the same conversation.
        let later = answer(&h.ask(&thread, "[session]").await);
        assert_eq!(later, format!("{session} resumed=true"), "{}", entry.provider);
    }
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_answer_is_not_mistaken_for_idleness() {
    let mut h = Harness::start_with("idle-busy", &[("OCTET_RUNNER_IDLE_SECS", "1")]).await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    // Three seconds of work with a one second idle limit.
    let events = h.ask(&thread, "[slow] take your time").await;
    assert!(answer(&events).ends_with("step 20"), "{}", answer(&events));
    h.finish().await;
}
