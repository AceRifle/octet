//! `octet send`: talking to a thread you already have, from a script. The
//! message never interrupts; `--wait` waits for that message's own turn,
//! prints its answer and says how it ended in the exit code (0 done, 1
//! failed, 2 the AI waits for an answer from you, 3 Octet waits to carry
//! on, 130 stopped). The stand-in agent plays the AI.

mod common;

use std::io::Write;
use std::process::Stdio;
use std::time::Duration;

use common::connect::*;
use common::*;
use octet_core::event::{EventKind, StopReason};
use octet_core::model::{PermissionMode, ThreadStatus, WaitReason};

/// What one run of `octet` gave: its exit code, standard output, standard error.
struct Said {
    code: Option<i32>,
    out: String,
    err: String,
}

impl std::fmt::Debug for Said {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "exit {:?}\n--- out ---\n{}\n--- err ---\n{}", self.code, self.out, self.err)
    }
}

/// Run `octet` in the test's project, away from the test's own thread,
/// with `input` on its standard input (nothing when `None`).
async fn octet_with(h: &Harness, args: &[&str], input: Option<&str>) -> Said {
    let (home, folder) = (h.paths.root().to_path_buf(), h.project.clone());
    let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
    let input = input.map(str::to_string);
    tokio::task::spawn_blocking(move || {
        let mut child = std::process::Command::new(octet_binary())
            .args(&args)
            .current_dir(&folder)
            .env("OCTET_HOME", &home)
            .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("could not run octet");
        if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
            stdin.write_all(text.as_bytes()).unwrap();
        }
        let output = child.wait_with_output().unwrap();
        Said {
            code: output.status.code(),
            out: String::from_utf8_lossy(&output.stdout).into_owned(),
            err: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    })
    .await
    .unwrap()
}

async fn send(h: &Harness, args: &[&str]) -> Said {
    let mut whole = vec!["send"];
    whole.extend_from_slice(args);
    octet_with(h, &whole, None).await
}

/// The last eight characters of a thread's id, as `octet threads` shows them.
fn short(thread: &str) -> &str {
    &thread[thread.len() - 8..]
}

/// Wait until the thread is working on something.
async fn working(h: &Harness, thread: &str) {
    h.wait_for(thread, |snapshot| snapshot.meta.status == ThreadStatus::Running).await;
}

/// 1: accepted without waiting; 2: a busy thread gets it next, and the turn
/// under way is not interrupted (its answer is whole).
#[tokio::test(flavor = "multi_thread")]
async fn a_message_is_taken_at_once_and_a_busy_thread_gets_it_next() {
    let mut h = Harness::start("send-queue").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    h.ask(&thread, "a first word").await;
    h.wait_idle(&thread).await;
    let title = h.snapshot(&thread).await.meta.title;

    // Taken at once: the command is back while the turn is still held.
    h.hold(true);
    let said = send(&h, &[short(&thread), "[slow] keep going"]).await;
    assert_eq!(said.code, Some(0), "{said:?}");
    assert_eq!(said.out.trim(), format!("Sent to {title} ({}).", short(&thread)), "{said:?}");
    assert_eq!(h.snapshot(&thread).await.meta.status, ThreadStatus::Running, "it waited for the turn");

    // Busy: it goes into the queue behind the turn under way.
    let said = send(&h, &[&thread, "and then this"]).await;
    assert_eq!(said.code, Some(0), "{said:?}");
    assert_eq!(said.out.trim(), format!("Queued behind 1 other message in {title} ({}).", short(&thread)));
    let queued = h.snapshot(&thread).await.queue;
    assert!(queued.iter().any(|message| message.text == "and then this"), "{queued:?}");
    let said = send(&h, &[&thread, "and this too"]).await;
    assert_eq!(said.out.trim(), format!("Queued behind 2 other messages in {title} ({}).", short(&thread)));
    h.hold(false);

    // The turn under way was not interrupted, and the others follow it.
    let first = h.until(&thread, |kind| matches!(kind, EventKind::TurnCompleted { .. })).await;
    assert_eq!(stop_reason(&first), StopReason::Completed);
    assert!(answer(&first).ends_with("step 20"), "{}", answer(&first));
    assert!(!answer(&first).contains("steered"), "{}", answer(&first));
    assert_eq!(answer(&h.turn(&thread).await), "You said: and then this");
    assert_eq!(answer(&h.turn(&thread).await), "You said: and this too");
    h.finish().await;
}

/// 3: `--wait` prints that message's own answer (not the one of the turn it
/// waited behind) and ends with 0.
#[tokio::test(flavor = "multi_thread")]
async fn with_wait_it_prints_the_answer_to_that_message() {
    let h = Harness::start("send-wait").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    h.hold(true);
    h.client.send(&thread, "[slow] before it").await.unwrap();
    working(&h, &thread).await;
    let waiting = {
        let (home, folder, id) = (h.paths.root().to_path_buf(), h.project.clone(), thread.clone());
        tokio::task::spawn_blocking(move || {
            std::process::Command::new(octet_binary())
                .args(["send", &id, "the one to answer", "--wait"])
                .current_dir(folder)
                .env("OCTET_HOME", home)
                .stdin(Stdio::null())
                .output()
                .unwrap()
        })
    };
    h.wait_for(&thread, |snapshot| snapshot.queue.iter().any(|queued| queued.text == "the one to answer"))
        .await;
    h.hold(false);
    let output = tokio::time::timeout(PATIENCE, waiting).await.expect("send --wait never ended").unwrap();
    let (out, err) = (String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    assert_eq!(output.status.code(), Some(0), "{out}\n{err}");
    assert_eq!(out.trim(), "You said: the one to answer", "{err}");
    h.finish().await;
}

/// 4: a turn that fails ends with 1; 6: one Octet waits to carry on with
/// ends with 3; and a plain error for a thread nobody has, or nothing to say.
#[tokio::test(flavor = "multi_thread")]
async fn a_failure_a_wait_and_mistakes_have_their_own_endings() {
    let h = Harness::start("send-fail").await;
    let account = h.account("claude", "main").await;
    let thread = h.thread().await;

    h.set_failing(&account, Some("billing"));
    let said = send(&h, &[&thread, "try it", "--wait"]).await;
    assert_eq!(said.code, Some(1), "{said:?}");
    assert!(h.snapshot(&thread).await.meta.waiting.is_none());
    h.set_failing(&account, None);
    h.wait_for(&thread, |snapshot| !snapshot.meta.status.is_busy()).await;

    let said = send(&h, &[&thread, "[auth] try it", "--wait"]).await;
    assert_eq!(said.code, Some(3), "{said:?}");
    assert!(said.err.contains("Not logged in"), "{said:?}");
    assert!(said.err.contains("Octet is waiting for you to sign in again"), "{said:?}");
    assert!(!said.err.contains("/continue"), "{said:?}");
    assert_eq!(
        h.snapshot(&thread).await.meta.waiting.as_ref().map(|w| w.reason),
        Some(WaitReason::SignedOut)
    );
    h.client.cancel_wait(&thread).await.unwrap();

    h.set_failing(&account, Some("overloaded"));
    let said = send(&h, &[&thread, "hello again", "--wait"]).await;
    assert_eq!(said.code, Some(3), "{said:?}");
    assert!(said.err.contains("Octet is waiting to carry on"), "{said:?}");
    h.client.cancel_wait(&thread).await.unwrap();
    h.set_failing(&account, None);

    let said = send(&h, &["nothing-like-this", "hi"]).await;
    assert_eq!(said.code, Some(1), "{said:?}");
    assert_eq!(said.err.trim(), "octet: No thread matches `nothing-like-this`. See them with: octet threads");
    let said = send(&h, &[&thread, "   "]).await;
    assert_eq!(said.code, Some(1), "{said:?}");
    assert_eq!(said.err.trim(), "octet: There is nothing to send.");
    h.finish().await;
}

/// 5: the AI asks for a yes (a thread in Ask mode about to run a command):
/// the exit code is 2, what it asks is said, and the question is still open
/// for a window to answer.
#[tokio::test(flavor = "multi_thread")]
async fn a_question_is_left_open_and_ends_with_2() {
    let mut h = Harness::start("send-ask").await;
    h.account("claude", "main").await;
    let thread =
        h.client.create_thread(&h.project, None, None, Some(PermissionMode::Ask)).await.unwrap().meta.id;
    h.client.subscribe(&thread, 0).await.unwrap();

    let said = send(&h, &[&thread, "[tool] run it", "--wait"]).await;
    assert_eq!(said.code, Some(2), "{said:?}");
    assert!(said.err.contains("? The AI asks:") && said.err.contains("echo hi"), "{said:?}");
    // Nobody answered it: the thread still waits, with the question open.
    let snapshot = h.snapshot(&thread).await;
    assert_eq!(snapshot.meta.status, ThreadStatus::WaitingApproval);
    let events = h.until(&thread, |kind| matches!(kind, EventKind::ApprovalRequest { .. })).await;
    let Some(EventKind::ApprovalRequest { id, .. }) = events.last().map(|event| &event.kind) else {
        unreachable!()
    };
    assert_eq!(
        count(&h.history(&thread).await, |kind| matches!(kind, EventKind::ApprovalResolved { .. })),
        0
    );

    // A message sent while it waits says so too, and is kept for later.
    let said = send(&h, &[&thread, "after that", "--wait", "--json"]).await;
    assert_eq!(said.code, Some(2), "{said:?}");
    let last: serde_json::Value = serde_json::from_str(said.out.trim().lines().last().unwrap()).unwrap();
    assert_eq!(last["outcome"], "waiting_for_you", "{said:?}");
    assert_eq!(last["exit"], 2);

    // A window answers it later, and the thread goes on.
    h.client.approve(&thread, id, octet_core::event::ApprovalDecision::Allow).await.unwrap();
    assert_eq!(answer(&h.turn(&thread).await), "The command printed hi.");
    assert_eq!(answer(&h.turn(&thread).await), "You said: after that");
    h.finish().await;
}

/// 7: a turn stopped from another window ends the wait with 130.
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_stopped_elsewhere_ends_with_130() {
    let h = Harness::start("send-stop").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    h.hold(true);
    let waiting = {
        let (home, folder, id) = (h.paths.root().to_path_buf(), h.project.clone(), thread.clone());
        tokio::task::spawn_blocking(move || {
            std::process::Command::new(octet_binary())
                .args(["send", &id, "[slow] stop me", "--wait"])
                .current_dir(folder)
                .env("OCTET_HOME", home)
                .stdin(Stdio::null())
                .output()
                .unwrap()
        })
    };
    working(&h, &thread).await;
    // (Its first words are out: the command is following the turn.)
    tokio::time::sleep(Duration::from_millis(500)).await;
    h.client.interrupt(&thread).await.unwrap();
    h.hold(false);
    let output = tokio::time::timeout(PATIENCE, waiting).await.expect("send --wait never ended").unwrap();
    let err = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(130), "{err}");
    h.finish().await;
}

/// 8: the message from standard input, with `-` and with no text at all;
/// 9: every JSON line carries the thread's id.
#[tokio::test(flavor = "multi_thread")]
async fn the_message_can_come_from_input_and_json_names_the_thread() {
    let h = Harness::start("send-input").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;

    let said = octet_with(&h, &["send", &thread, "-", "--wait"], Some("from the input\n")).await;
    assert_eq!(said.code, Some(0), "{said:?}");
    assert_eq!(said.out.trim(), "You said: from the input");
    let said = octet_with(&h, &["send", short(&thread), "--wait"], Some("no text given")).await;
    assert_eq!(said.code, Some(0), "{said:?}");
    assert_eq!(said.out.trim(), "You said: no text given");
    h.wait_idle(&thread).await;

    // Without waiting: one line, with where the message went.
    let said = send(&h, &[short(&thread), "in json", "--json"]).await;
    assert_eq!(said.code, Some(0), "{said:?}");
    let lines: Vec<serde_json::Value> =
        said.out.lines().map(|line| serde_json::from_str(line).expect("not JSON")).collect();
    assert_eq!(lines.len(), 1, "{said:?}");
    assert_eq!(lines[0]["thread"], thread.as_str());
    assert_eq!(lines[0]["queued"], 0);
    assert!(lines[0]["message"].is_u64(), "{said:?}");
    h.wait_idle(&thread).await;

    // Waiting: the events, then how it ended.
    let said = send(&h, &[short(&thread), "in json again", "--wait", "--json"]).await;
    assert_eq!(said.code, Some(0), "{said:?}");
    let lines: Vec<serde_json::Value> =
        said.out.lines().map(|line| serde_json::from_str(line).expect("not JSON")).collect();
    assert!(lines.len() > 2, "{said:?}");
    assert!(lines.iter().all(|line| line["thread"] == thread.as_str()), "{said:?}");
    assert!(
        lines.iter().any(|line| line["kind"]["type"] == "assistant_message"
            && line["kind"]["text"] == "You said: in json again"),
        "{said:?}"
    );
    let last = lines.last().unwrap();
    assert_eq!((&last["outcome"], &last["exit"]), (&serde_json::json!("completed"), &serde_json::json!(0)));
    h.finish().await;
}

/// 10: `--on` reaches a thread of another computer, as `run` does, and a
/// computer that lets others only look refuses it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn send_works_on_another_machine_with_on() {
    let two = Two::start("send-on").await;
    let (s, p) = (&two.s, &two.p);
    s.account("claude", "main").await;
    let thread = s.client.create_thread(&s.project, None, None, None).await.unwrap().meta.id;
    let said =
        octet_with(p, &["--on", "Server", "send", short(&thread), "hello from far away", "--wait"], None)
            .await;
    assert_eq!(said.code, Some(0), "{said:?}");
    assert_eq!(said.out.trim(), "You said: hello from far away");
    assert!(p.client.threads(true).await.unwrap().is_empty(), "a thread was made on the PC");
    s.wait_idle(&thread).await;

    ok(s, &["settings", "connect", "look"]).await;
    let only_looking = "octet: Server lets other devices only look right now.";
    soon("the server's link to hear of the switch", || async {
        octet(p, &["--on", "Server", "pin", short(&thread)]).await.1.trim() == only_looking
    })
    .await;
    let said = octet_with(p, &["--on", "Server", "send", short(&thread), "may I"], None).await;
    assert_eq!(said.code, Some(1), "{said:?}");
    assert_eq!(said.err.trim(), only_looking);
    ok(s, &["settings", "connect", "everything"]).await;
    two.finish().await;
}
