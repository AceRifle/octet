//! A project's server whose key the engine makes, unlocked: allowed only
//! where the key store is the system's own (Windows' Credential Manager).
//!
//! **Fenced from the person's key store:** this test program runs every
//! process with `OCTET_SECRET_STORE=file-as-system` (set by `common::setup`
//! before anything else): a debug build keeps keys as files in the test's
//! scratch home and treats them as a system store; a release build takes it
//! as plain files and refuses (so this test checks only what a debug build
//! does). Nothing here can reach the real Credential Manager.

mod common;

use std::path::{Path, PathBuf};

use common::ssh::StandIn;
use common::*;
use octet_core::event::{ApprovalDecision, EventKind};

const ENV: &[(&str, &str)] = &[("OCTET_SECRET_STORE", "file-as-system")];

fn found_in_files(root: &Path, skip: &[PathBuf], needles: &[String]) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if skip.iter().any(|skipped| path.starts_with(skipped)) {
                continue;
            }
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_file() {
                let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap_or_default()).into_owned();
                found.extend(
                    needles
                        .iter()
                        .filter(|needle| text.contains(needle.as_str()))
                        .map(|n| (path.clone(), n.clone())),
                );
            }
        }
    }
    found
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_system_store_takes_a_key_the_engine_makes_without_a_passphrase() {
    let mut h = Harness::start_with("servers-system", ENV).await;
    assert_eq!(std::env::var("OCTET_SECRET_STORE").unwrap(), "file-as-system", "the key store is not fenced");
    if !cfg!(debug_assertions) {
        println!("A release build takes file-as-system as plain files: nothing to try here.");
        h.finish().await;
        return;
    }
    h.account("claude", "main").await;
    let project = h.project.display().to_string();
    let stand_in = StandIn::start(&h.scratch().join("server-root"), "deploy").await;
    let port = stand_in.port.to_string();

    let (ok, said) = h.octet(&[
        "server",
        "add",
        &project,
        "made",
        "--host",
        "127.0.0.1",
        "--port",
        &port,
        "--user",
        "deploy",
        "--no-passphrase",
    ]);
    assert!(ok, "{said}");
    assert!(!said.contains("locked"), "{said}");
    let public =
        said.lines().find(|line| line.starts_with("ssh-ed25519 ")).expect("the public line").to_string();
    stand_in.accept(&public);
    let made = h.client.servers(&h.project).await.unwrap().pop().unwrap();
    assert!(!made.locked && made.unlocked && made.key.algorithm == "ssh-ed25519", "{made:?}");
    let (ok, listed) = h.octet(&["server", "list", &project]);
    assert!(ok && listed.contains("key without a passphrase"), "{listed}");
    let (ok, said) = h.octet(&["server", "lock", &project, "made"]);
    assert!(ok && said.contains("has no passphrase, so it cannot be locked"), "{said}");

    // Its entry in the (stand-in) system store is the key, unlocked.
    let keys = h.paths.root().join("keys");
    let entry = std::fs::read_to_string(keys.join(format!(".server-{}", made.id))).unwrap();
    let text = entry.split_once(':').unwrap().1.to_string();
    assert!(!octet_accounts::server_key::is_locked(&text).unwrap());

    // The AI uses it after asking.
    let thread = h.thread().await;
    h.client.send(&thread, "[server:run {\"server\": \"made\", \"command\": \"echo made\"}]").await.unwrap();
    let mut events = h.until(&thread, |kind| matches!(kind, EventKind::ApprovalRequest { .. })).await;
    let Some(EventKind::ApprovalRequest { id, summary, .. }) = events.last().map(|event| event.kind.clone())
    else {
        unreachable!()
    };
    assert_eq!(summary, "Run a command on made (deploy@127.0.0.1)");
    h.client.approve(&thread, &id, ApprovalDecision::Allow).await.unwrap();
    events.extend(h.turn(&thread).await);
    let said = answer(&events);
    assert!(said.contains("\"stdout\":\"made\\n\""), "{said}");

    // The key is nowhere else: no other file of the home, no event, no log,
    // nothing the AI's program was started with.
    let needles: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("-----") && line.len() >= 20)
        .map(str::to_string)
        .collect();
    assert!(!needles.is_empty());
    let leaks = found_in_files(&h.scratch(), std::slice::from_ref(&keys), &needles);
    assert!(leaks.is_empty(), "{leaks:?}");

    // Removed: its entry goes.
    let (ok, said) = h.octet(&["server", "remove", &project, "made"]);
    assert!(ok, "{said}");
    assert!(!keys.join(format!(".server-{}", made.id)).exists());
    h.finish().await;
}
