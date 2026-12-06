//! The copies Octet Connect keeps of every machine's conversations (the
//! mirror), the whole way from real engines: two scratch Octets on this
//! computer (see `common::connect`), S playing the server (the hub and a
//! machine) and P the PC, with the stand-in agent. Each machine's link
//! reads its threads' own files and sends them; the hub on S stores them
//! under `connect/mirror/<device>/<thread>/`.
//!
//! (The line between a link and the hub being cut in the middle of a
//! batch, copies that went wrong while the hub was stopped, and a history
//! of many megabytes are tried against the same hub and the same follower
//! in `octet-connect/src/tests/mirror.rs`, where the test holds the line.)
//! No internet, no Tailscale, no real key store.

mod common;

use std::collections::BTreeSet;
use std::path::Path;

use common::connect::*;
use common::*;
use octet_core::event::{EventKind, StopReason};
use octet_core::paths::Paths;
use serde_json::Value;

/// Said in a thread on the PC. It must turn up in no log.
const SENTENCE: &str = "the heron flies at dusk over the-mirror-marker-51c7";

/// The stored events in a file, parsed, in order.
fn stored(file: &Path) -> Vec<Value> {
    let Ok(text) = std::fs::read_to_string(file) else { return Vec::new() };
    text.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|value| value.get("seq").is_some_and(Value::is_u64))
        .collect()
}

/// What is not yet the same between a machine's threads and the hub's
/// copy of them; `None` when the copy is the machine's own: every thread
/// there is (archived ones and sub-agents' included), event for event, and
/// each summary as the engine has it now.
async fn difference(hub: &Paths, machine: &Harness, device: &str) -> Option<String> {
    let copies = hub.connect_mirror_dir().join(device);
    let threads = machine.client.threads(true).await.unwrap();
    for thread in &threads {
        let id = &thread.meta.id;
        let own = stored(&machine.paths.events_file(id));
        let theirs = stored(&copies.join(id).join("events.jsonl"));
        if own != theirs {
            return Some(format!("thread {id}: {} events here, {} in the copy", own.len(), theirs.len()));
        }
        let lines = std::fs::read_to_string(copies.join(id).join("events.jsonl")).unwrap_or_default();
        if lines.lines().count() != theirs.len() {
            return Some(format!("thread {id}: the copy holds lines that are no stored events"));
        }
        let summary = std::fs::read_to_string(copies.join(id).join("thread.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok());
        if summary != Some(serde_json::to_value(thread).unwrap()) {
            return Some(format!("thread {id}: its summary in the copy is not the engine's"));
        }
    }
    let listed: BTreeSet<String> = threads.iter().map(|thread| thread.meta.id.clone()).collect();
    let kept: BTreeSet<String> = std::fs::read_dir(&copies)
        .map(|entries| {
            entries.flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).collect()
        })
        .unwrap_or_default();
    (listed != kept).then(|| format!("the copy has {} threads, the machine {}", kept.len(), listed.len()))
}

/// Wait until the hub's copy of this machine's conversations is its own.
async fn copied(hub: &Paths, machine: &Harness, device: &str) {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        let Some(different) = difference(hub, machine, device).await else { return };
        assert!(
            tokio::time::Instant::now() < deadline,
            "the copy never became the machine's own: {different}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    }
}

/// End a process of a scratch home at once, the way a crash does.
fn kill(pid: u32) {
    let pid = pid.to_string();
    let (program, args): (&str, Vec<&str>) =
        if cfg!(windows) { ("taskkill", vec!["/F", "/PID", &pid]) } else { ("kill", vec!["-9", &pid]) };
    let _ = std::process::Command::new(program).args(args).stdin(std::process::Stdio::null()).output();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_machines_conversations_are_copied_to_connect() {
    let mut two = Two::start("mirror").await;
    let hub = two.s.paths.clone();
    let (server, pc) = (two.server.clone(), joined(&two.p.paths).device);
    let (s, p) = (&mut two.s, &mut two.p);
    s.account("claude", "main").await;
    p.account("claude", "main").await;
    p.account("codex", "work").await;

    // A storm on the PC: a plain turn, one that is steered, one that is
    // stopped, a sub-agent's thread, an archived thread, one never used.
    let plain = p.thread().await;
    p.ask(&plain, SENTENCE).await;
    let steered = p.thread().await;
    p.client.send(&steered, "[slow] build it").await.unwrap();
    p.until(&steered, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
    p.client.send(&steered, "use blue").await.unwrap();
    let waiting = p.wait_for(&steered, |snapshot| snapshot.queue.len() == 1).await;
    p.client.steer_queued(&steered, waiting.queue[0].id).await.unwrap();
    let stopped = p.thread().await;
    p.client.send(&stopped, "[slow] long job").await.unwrap();
    p.until(&stopped, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
    p.client.interrupt(&stopped).await.unwrap();
    assert_eq!(stop_reason(&p.turn(&stopped).await), StopReason::Interrupted);
    let events = p.turn(&steered).await;
    assert!(events.iter().any(
        |event| matches!(&event.kind, EventKind::UserMessage { text, steer: true, .. } if text == "use blue")
    ));
    let catalog = p.client.catalog(false).await.unwrap();
    let parent =
        p.client.create_thread(&p.project, catalog[0].default_target(), None, None).await.unwrap().meta.id;
    p.client.subscribe(&parent, 0).await.unwrap();
    let delegated = answer(&p.ask(&parent, "[delegate:code-reviewer:codex] look at this").await);
    assert!(delegated.starts_with("Delegate said:"), "{delegated}");
    let archived = p.thread().await;
    p.ask(&archived, "this one is put away").await;
    p.wait_idle(&archived).await;
    p.client.archive(&archived, true).await.unwrap();
    let unused = p.thread().await;
    // And on the server itself, with a turn still running while it is copied.
    let own = s.thread().await;
    s.ask(&own, "said on the server").await;
    let running = s.thread().await;
    s.client.send(&running, "[slow] a long answer on the server").await.unwrap();

    for thread in [&plain, &steered, &stopped, &parent, &archived] {
        p.wait_idle(thread).await;
    }
    let threads = p.client.threads(true).await.unwrap();
    assert!(threads.iter().any(|thread| thread.meta.parent.as_deref() == Some(parent.as_str())));
    assert!(threads.iter().any(|thread| thread.meta.id == archived && thread.meta.archived));
    assert_eq!(threads.len(), 7, "six threads and a sub-agent's");
    copied(&hub, p, &pc).await;
    s.turn(&running).await;
    s.wait_idle(&running).await;
    copied(&hub, s, &server).await;
    // What was said is in the copy, as it is in the thread's own file.
    let said = std::fs::read_to_string(hub.connect_mirror_dir().join(&pc).join(&plain).join("events.jsonl"))
        .unwrap();
    assert!(said.contains(SENTENCE));
    assert!(!hub.connect_mirror_dir().join(&pc).join(&unused).join("events.jsonl").exists());
    // Mirroring reads the files; it opens no thread, so nothing is marked
    // as read by it and no window of another device was needed.

    // `status` on the computer Connect runs on says how much it keeps.
    let status = ok(s, &["connect", "status"]).await;
    let line = status
        .lines()
        .find(|line| line.contains("Copies of conversations:"))
        .unwrap_or_else(|| panic!("no line about the copies in:\n{status}"));
    assert!(line.contains("Copies of conversations: 2 machines, 9 threads, "), "{line}");
    assert!(line.ends_with(" KB") || line.ends_with(" MB"), "{line}");
    assert!(!ok(p, &["connect", "status"]).await.contains("Copies of conversations"));

    // The PC's link is ended in the middle of a turn, as by a crash. The
    // engine starts a new one, and the copy is the machine's own again.
    let old_link = link_now(&p.paths);
    p.client.send(&plain, "[slow] while the link goes away").await.unwrap();
    p.until(&plain, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
    kill(old_link.pid);
    soon("the old link to be gone", || async { !old_link.runs() }).await;
    p.turn(&plain).await;
    p.ask(&steered, "said while no link ran, or just after").await;
    // The old one is gone: a link that is up is a new one (which may have
    // been given the old one's number).
    soon("a new link on the PC", || async { link_up(&p.paths) }).await;
    p.wait_idle(&plain).await;
    p.wait_idle(&steered).await;
    copied(&hub, p, &pc).await;

    // Connect is stopped in the middle of a turn and started again.
    p.client.send(&plain, "[slow] while Connect is stopped").await.unwrap();
    p.until(&plain, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
    assert!(ok(s, &["connect", "stop"]).await.contains("Connect is stopped."));
    p.turn(&plain).await;
    s.ask(&own, "said while Connect was stopped").await;
    let fresh = p.thread().await;
    p.ask(&fresh, "a thread made while Connect was stopped").await;
    ok(s, &["connect", "start"]).await;
    soon("both links to come back", || async { link_up(&s.paths) && link_up(&p.paths) }).await;
    for thread in [&plain, &fresh] {
        p.wait_idle(thread).await;
    }
    s.wait_idle(&own).await;
    copied(&hub, p, &pc).await;
    copied(&hub, s, &server).await;
    let status = ok(s, &["connect", "status"]).await;
    assert!(status.contains("Copies of conversations: 2 machines, 10 threads, "), "{status}");

    // Neither Connect's log nor the links' hold a word of a conversation:
    // thread ids and counts only.
    let hub_log = std::fs::read_to_string(hub.logs_dir().join("hub.log")).unwrap();
    assert!(hub_log.contains("mirror: ") && hub_log.contains(" lists 8 threads"), "{hub_log}");
    let link_logs =
        [&s.paths, &p.paths].map(|paths| std::fs::read_to_string(paths.logs_dir().join("link.log")).unwrap());
    assert!(link_logs[1].contains("mirror: Connect's copy is up to date"), "{}", link_logs[1]);
    for log in [&hub_log, &link_logs[0], &link_logs[1]] {
        for never in [
            SENTENCE,
            "the heron",
            "mirror-marker",
            "You said",
            "use blue",
            "long job",
            "put away",
            "said on the server",
            "while Connect",
        ] {
            assert!(!log.contains(never), "`{never}` is in a log:\n{log}");
        }
    }

    // The PC is removed from Connect: the copies of its conversations are
    // deleted, the server's own stay.
    let removed = ok(s, &["connect", "devices", "--remove", "PC"]).await;
    assert!(removed.contains("Removed PC."), "{removed}");
    let theirs = hub.connect_mirror_dir().join(&pc);
    soon("the PC's copies to be deleted", || async { !theirs.exists() }).await;
    assert_eq!(difference(&hub, s, &server).await, None);
    let status = ok(s, &["connect", "status"]).await;
    assert!(status.contains("Copies of conversations: 1 machine, 2 threads, "), "{status}");
    // The conversations themselves are where they were.
    assert!(!stored(&p.paths.events_file(&plain)).is_empty());

    // Taking Connect off the server leaves nothing of the mirror behind.
    let gone = ok(s, &["connect", "remove", "--yes"]).await;
    assert!(gone.contains("Connect has been removed from this computer."), "{gone}");
    assert!(!hub.connect_mirror_dir().exists(), "the mirror is still there");
    assert!(!hub.connect_dir().exists(), "something of Connect is still there");
    assert!(!stored(&s.paths.events_file(&own)).is_empty(), "the server's own threads stay");

    two.finish().await;
}
