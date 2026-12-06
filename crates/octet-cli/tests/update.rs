//! Installing a new version while threads are working.
//!
//! The "new version" here is the same program told to call itself 9.9.9,
//! installed through the real `octet update` path with a test signing key.

mod common;

use std::path::Path;
use std::process::Command;

use common::terminal::Terminal;
use common::*;
use octet_core::event::{EventKind, StopReason};
use octet_core::proc::binary_name;
use octet_update::sign;

const NEW_VERSION: &str = "9.9.9";

/// `octet update --from-file …` as a person's terminal would run it: no test
/// shortcuts, so the new engine and runners come from the installed folder.
fn update_command(h: &Harness, file: &Path, signature: &str, public_key: &str) -> Command {
    let signature_file = file.with_extension("sig");
    std::fs::write(&signature_file, signature).unwrap();
    let mut command = Command::new(octet_binary());
    command
        .args(["update", "--from-file"])
        .arg(file)
        .arg("--signature")
        .arg(&signature_file)
        .args(["--as-version", NEW_VERSION])
        .env("OCTET_HOME", h.paths.root())
        .env("OCTET_UPDATE_PUBLIC_KEY", public_key)
        .env("OCTET_VERSION_OVERRIDE", NEW_VERSION)
        .env_remove("OCTET_BIN");
    command
}

#[tokio::test(flavor = "multi_thread")]
async fn threads_keep_working_through_an_update() {
    let mut h = Harness::start("update").await;
    h.account("claude", "main").await;
    h.account("codex", "second").await;
    let catalog = h.client.catalog(false).await.unwrap();
    let old_version = h.client.engine_version().to_string();

    // Two threads in the middle of long answers, each with a message queued.
    // The answers wait half-way until the update is in, so that this does
    // not depend on how fast the computer is.
    let hold = h.project.join("octet-fake-hold");
    std::fs::write(&hold, "").unwrap();
    let mut threads = Vec::new();
    for entry in &catalog {
        let thread = h.client.create_thread(&h.project, entry.default_target(), None, None).await.unwrap();
        let thread = thread.meta.id;
        h.client.subscribe(&thread, 0).await.unwrap();
        h.client.send(&thread, "[slow] long job").await.unwrap();
        h.until(&thread, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
        h.client.send(&thread, "after the update").await.unwrap();
        threads.push(thread);
    }

    // A window is open on the newest thread, with a message half typed.
    let mut window = Terminal::open_with(&h, |command| command.env_remove("OCTET_BIN"));
    window.see("Type what you want done");
    window.press("	");
    window.press(common::terminal::DOWN);
    window.press(common::terminal::ENTER);
    window.see("[slow] long job");
    window.press("half typed");
    window.see("half typed");

    let (secret, public) = sign::generate_keypair();
    let download = h.project.join("octet-download");
    std::fs::copy(octet_binary(), &download).unwrap();
    let signature = sign::sign_release_file(&secret, &download, NEW_VERSION, octet_update::TARGET).unwrap();

    // A download that was tampered with is refused and changes nothing.
    let tampered = h.project.join("octet-tampered");
    let mut bytes = std::fs::read(&download).unwrap();
    bytes.extend_from_slice(b"extra");
    std::fs::write(&tampered, bytes).unwrap();
    let refused = update_command(&h, &tampered, &signature, &public).output().unwrap();
    assert!(!refused.status.success(), "a tampered download was accepted");
    assert!(!h.paths.version_dir(NEW_VERSION).exists(), "a refused download left files behind");
    // So is one signed by somebody else.
    let (_, other_public) = sign::generate_keypair();
    let refused = update_command(&h, &download, &signature, &other_public).output().unwrap();
    assert!(!refused.status.success(), "a download signed with an unknown key was accepted");
    assert!(!h.paths.version_dir(NEW_VERSION).exists());

    // The real update, while both threads are mid-answer.
    let installed = update_command(&h, &download, &signature, &public).output().unwrap();
    assert!(
        installed.status.success(),
        "update failed: {}{}",
        String::from_utf8_lossy(&installed.stdout),
        String::from_utf8_lossy(&installed.stderr)
    );
    assert!(h.paths.version_dir(NEW_VERSION).join(binary_name()).is_file());
    assert_eq!(octet_core::proc::current_version(&h.paths).as_deref(), Some(NEW_VERSION));

    // The open window comes back by itself as the new version, on the same
    // thread, with what was typed still in the box.
    window.see_all(&["Octet was updated.", "half typed", "[slow] long job"]);
    std::fs::remove_file(&hold).unwrap();

    // The window reconnects and finds the new coordinator.
    h.reconnect().await;
    assert_eq!(h.client.engine_version(), NEW_VERSION);
    assert_ne!(old_version, NEW_VERSION);

    for thread in &threads {
        let (_, mut events) = h.subscribe(thread, 0).await;
        let finished =
            |events: &[_]| count(events, |kind| matches!(kind, EventKind::TurnCompleted { .. })) >= 2;
        while !finished(&events) {
            events.push(h.next_event(thread).await);
        }
        // Neither answer was cut short, nothing failed, nothing ran twice.
        let answers: Vec<&str> = events
            .iter()
            .filter_map(|event| match &event.kind {
                EventKind::AssistantMessage { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(answers.len(), 2, "{answers:?}");
        assert!(answers[0].ends_with("step 20"), "the running answer was cut short: {}", answers[0]);
        assert_eq!(answers[1], "You said: after the update");
        assert_eq!(count(&events, |kind| matches!(kind, EventKind::Error { .. })), 0);
        assert!(events.iter().all(|event| !matches!(
            event.kind,
            EventKind::TurnCompleted { stop: StopReason::Failed | StopReason::Interrupted, .. }
        )));
        h.wait_for(thread, |snapshot| !snapshot.meta.status.is_busy() && snapshot.queue.is_empty()).await;
    }

    // Each thread moved to the new version once its step was done.
    let status = h.client.status().await.unwrap();
    assert_eq!(status.version, NEW_VERSION);
    assert_eq!(status.runners.len(), threads.len());
    for runner in &status.runners {
        assert_eq!(runner.version, NEW_VERSION, "a thread is still on the old version");
    }

    // And the conversation is still the vendor's own, not a retelling.
    for thread in &threads {
        let events = h.ask(thread, "[session]").await;
        assert!(answer(&events).contains("resumed=true"), "{}", answer(&events));
    }
    // The window followed along the whole time.
    let screen = window.see("You said: after the update");
    assert!(screen.contains("step 20"), "{screen}");
    drop(window);
    h.finish().await;
}
