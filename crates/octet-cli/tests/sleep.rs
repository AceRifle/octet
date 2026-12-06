//! Quiet threads sleep: a thread's worker (and with it the vendor program)
//! leaves after a quiet time and the next message starts it again. Here
//! the quiet time is one second (`OCTET_RUNNER_IDLE_SECS`). It does not
//! leave while the program says it runs something in the background, nor
//! while messages are held in the queue. Workers are started through a
//! queue in the engine, one at a time here (`OCTET_RUNNER_STARTS`, debug
//! builds only). (`idle.rs` has the plain leaving and coming back.)

mod common;

use std::time::Duration;

use common::*;
use octet_core::event::{EventKind, StopReason};

async fn start(name: &str) -> Harness {
    Harness::start_with(name, &[("OCTET_RUNNER_IDLE_SECS", "1"), ("OCTET_RUNNER_STARTS", "1")]).await
}

async fn has_runner(h: &Harness, thread: &str) -> bool {
    h.client.status().await.unwrap().runners.iter().any(|runner| runner.thread == thread)
}

/// The runner is there all the time for `seconds` (several quiet times:
/// one that leaves after one second is gone within about four, since its
/// vendor program gets three seconds to end).
async fn stays(h: &Harness, thread: &str, seconds: u64, why: &str) {
    let until = tokio::time::Instant::now() + Duration::from_secs(seconds);
    while tokio::time::Instant::now() < until {
        assert!(has_runner(h, thread).await, "the runner left while {why}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

async fn leaves(h: &Harness, thread: &str, why: &str) {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while has_runner(h, thread).await {
        assert!(tokio::time::Instant::now() < deadline, "the runner did not leave after {why}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn background_work_keeps_the_worker_until_it_ends() {
    let mut h = start("sleep-background").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    assert_eq!(answer(&h.ask(&thread, "[background] start it").await), "Left a command running.");
    stays(&h, &thread, 6, "the program said something runs in the background").await;

    // The program says the list is empty again: the quiet time starts.
    std::fs::write(h.paths.root().join("fake-background-done"), "").unwrap();
    leaves(&h, &thread, "the background work ended").await;
    let record = h.fake_record();
    assert!(record.iter().any(|entry| entry["background"] == "ended"), "the program never said it ended");

    // And the thread answers again afterwards, as after any sleep.
    assert_eq!(answer(&h.ask(&thread, "awake again").await), "You said: awake again");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn held_messages_keep_the_worker() {
    let mut h = start("sleep-held").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    // A turn under way, a message queued behind it, then Stop: the queue
    // is held (it does not go out by itself after a stop).
    h.hold(true);
    h.client.send(&thread, "[slow] working").await.unwrap();
    h.wait_for(&thread, |snapshot| snapshot.meta.status.is_busy()).await;
    h.client.send(&thread, "held back").await.unwrap();
    h.wait_for(&thread, |snapshot| !snapshot.queue.is_empty()).await;
    h.client.interrupt(&thread).await.unwrap();
    h.hold(false);
    let stopped = h.until(&thread, |kind| matches!(kind, EventKind::TurnCompleted { .. })).await;
    assert_eq!(stop_reason(&stopped), StopReason::Interrupted);

    stays(&h, &thread, 6, "a message was held in the queue").await;
    let queue = h.snapshot(&thread).await.queue;
    assert_eq!(queue.len(), 1, "{queue:?}");

    // Once the queue is empty, the worker goes like any quiet one.
    h.client.dequeue(&thread, queue[0].id).await.unwrap();
    leaves(&h, &thread, "the held message was taken out").await;
    h.finish().await;
}

/// Three threads sent to at once, with one start at a time: never more
/// than one worker is starting (between being started and connecting, as
/// the engine's log says), and all three answer.
#[tokio::test(flavor = "multi_thread")]
async fn workers_start_one_after_another() {
    let mut h = start("sleep-starts").await;
    h.account("claude", "main").await;
    // (In the project folder itself: no copy of it is first made ready.)
    let mut threads = Vec::new();
    for _ in 0..3 {
        let new = octet_engine::NewThread {
            project_dir: h.project.clone(),
            isolation: Some(octet_core::model::Isolation::Folder),
            ..Default::default()
        };
        let thread = h.client.start_thread(new).await.unwrap().meta.id;
        h.client.subscribe(&thread, 0).await.unwrap();
        threads.push(thread);
    }
    // All three at the same moment (a worker connects within milliseconds).
    let (a, b, c) = tokio::join!(
        h.client.send(&threads[0], "hello number 0"),
        h.client.send(&threads[1], "hello number 1"),
        h.client.send(&threads[2], "hello number 2"),
    );
    for sent in [a, b, c] {
        sent.unwrap();
    }
    for (n, thread) in threads.iter().enumerate() {
        assert_eq!(answer(&h.turn(thread).await), format!("You said: hello number {n}"));
    }

    let log = std::fs::read_to_string(h.paths.logs_dir().join("engine.log")).unwrap();
    let mut starting: Vec<&str> = Vec::new();
    let (mut started, mut queued) = (0, 0);
    for line in log.lines() {
        let Some(thread) = threads.iter().find(|thread| line.contains(&format!("runner of {thread} ")))
        else {
            continue;
        };
        if line.ends_with(" started") {
            started += 1;
            starting.push(thread);
            assert_eq!(starting.len(), 1, "more than one worker was starting at once:\n{log}");
        } else if line.ends_with(" connected") || line.ends_with(" did not connect") {
            starting.retain(|other| other != thread);
        } else if line.contains(" waits to be started") {
            queued += 1;
        }
    }
    assert_eq!(started, 3, "{log}");
    assert!(queued >= 1, "no worker waited for its turn to start:\n{log}");
    // The stand-in's starts, one for each thread, carry their times.
    let starts: Vec<u64> = h
        .fake_record()
        .iter()
        .filter(|entry| entry["who"] == "claude" && entry["args"].is_array())
        .filter_map(|entry| entry["started_ms"].as_u64())
        .collect();
    assert_eq!(starts.len(), 3, "{starts:?}");
    h.finish().await;
}
