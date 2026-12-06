//! Going back in a thread (the conversation and the files), and starting a
//! new thread from an earlier point. Every test makes its own scratch
//! project; the fake agent's `[write:<file>=<text>]` stands in for an AI
//! editing files, and its plain answer (`You said: …`) shows exactly what
//! it was handed, briefing included.

mod common;

use std::path::Path;
use std::time::Duration;

use common::*;
use octet_core::event::{live, Event, EventKind};
use octet_core::model::Isolation;
use octet_core::proto::FileChange;
use octet_engine::NewThread;

const BUSY: &str = "Wait until the AI has finished, or stop it first.";

fn read(file: impl AsRef<Path>) -> String {
    std::fs::read_to_string(file.as_ref())
        .unwrap_or_else(|err| panic!("cannot read {}: {err}", file.as_ref().display()))
}

/// What the user sent, in order.
fn said(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::UserMessage { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn checkpoints(events: &[Event]) -> Vec<(u64, String)> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::Checkpoint { commit, message_seq } => Some((*message_seq, commit.clone())),
            _ => None,
        })
        .collect()
}

/// Go back and wait until the thread has: (to_seq, files) of the `rewound` event.
async fn go_back(h: &mut Harness, thread: &str, seq: u64, files: bool) -> (u64, bool) {
    // Going back needs a thread that is not working: the end of a turn is
    // seen a moment before the engine has marked the thread idle.
    h.wait_idle(thread).await;
    h.client.rewind(thread, seq, files).await.unwrap();
    let events = h.until(thread, |kind| matches!(kind, EventKind::Rewound { .. })).await;
    match events.last().map(|event| &event.kind) {
        Some(EventKind::Rewound { to_seq, files }) => (*to_seq, *files),
        other => panic!("expected the thread to go back, got {other:?}"),
    }
}

/// Stop the thread's background worker, so that the next message starts a
/// new one that knows only what the log says.
async fn restart_worker(h: &Harness, thread: &str) {
    h.wait_idle(thread).await;
    h.client.archive(thread, true).await.unwrap();
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while h.client.status().await.unwrap().runners.iter().any(|runner| runner.thread == thread) {
        assert!(tokio::time::Instant::now() < deadline, "the worker did not leave");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    h.client.archive(thread, false).await.unwrap();
}

/// Run `octet` in the test project, the way a person does, and give back
/// what it printed.
fn octet(h: &Harness, args: &[&str]) -> String {
    let output = std::process::Command::new(octet_binary())
        .args(args)
        .current_dir(&h.project)
        .env("OCTET_HOME", h.paths.root())
        .stdin(std::process::Stdio::null())
        .output()
        .expect("could not run octet");
    let printed = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        output.status.success(),
        "octet {args:?} failed:\n{printed}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    printed
}

const FIRST: &str = "[write:one.txt=first]";
const SECOND: &str = "[write:one.txt=changed] [write:two.txt=second]";
const THIRD: &str = "[write:three.txt=third]";

#[tokio::test(flavor = "multi_thread")]
async fn going_back_undoes_the_conversation_and_the_files() {
    let mut h = Harness::start("rw-files").await;
    make_repo(&h.project);
    h.account("claude", "main").await;
    let thread = h.thread().await;
    for message in [FIRST, SECOND, THIRD] {
        h.ask(&thread, message).await;
    }
    let before = h.wait_idle(&thread).await;
    let old_session = before.meta.backend_session().expect("no vendor session").to_string();
    assert_eq!(read(h.project.join("one.txt")), "changed");
    let head = git(&h.project, &["rev-parse", "HEAD"]);

    let points = h.client.rewind_points(&thread).await.unwrap();
    let listed: Vec<(&str, bool)> = points.iter().map(|point| (point.text.as_str(), point.files)).collect();
    assert_eq!(listed, [(THIRD, true), (SECOND, true), (FIRST, true)], "newest first");
    let second = points[1].seq;

    assert_eq!(go_back(&mut h, &thread, second, true).await, (second, true));

    // The files are exactly as they were before the second message.
    assert_eq!(read(h.project.join("one.txt")), "first", "a changed file is put back");
    assert!(!h.project.join("two.txt").exists() && !h.project.join("three.txt").exists());
    assert_eq!(read(h.project.join("a.txt")), "one\n");
    // The user's branch and staging area were never touched.
    assert_eq!(git(&h.project, &["rev-parse", "HEAD"]), head);
    assert_eq!(git(&h.project, &["rev-parse", "--abbrev-ref", "HEAD"]), "main");
    assert_eq!(git(&h.project, &["status", "--porcelain"]), "?? one.txt");
    assert_eq!(git(&h.project, &["diff", "--cached", "--name-only"]), "");
    // What was undone is kept, in case it is wanted after all.
    let kept = git(&h.project, &["for-each-ref", "--format=%(refname)", "refs/octet/checkpoints"]);
    assert!(
        kept.contains(&format!("{thread}/undo")) && kept.contains(&format!("{thread}/c{second}")),
        "{kept}"
    );
    let undone = git(&h.project, &["show", &format!("refs/octet/checkpoints/{thread}/undo:three.txt")]);
    assert_eq!(undone, "third");

    // Nothing left the log; what counts is the first exchange alone.
    let history = h.history(&thread).await;
    assert_eq!(said(&history), [FIRST, SECOND, THIRD]);
    assert_eq!(count(&history, |kind| matches!(kind, EventKind::Rewound { .. })), 1);
    assert_eq!(checkpoints(&history).len(), 3);
    let left = live(history);
    assert_eq!(said(&left), [FIRST]);
    assert_eq!(answer(&left), "Wrote one.txt.");
    assert_eq!(checkpoints(&left).len(), 1);
    let points = h.client.rewind_points(&thread).await.unwrap();
    assert_eq!(points.len(), 1);
    assert_eq!(points[0].text, FIRST);

    // The vendor's session remembers what was undone, so it is dropped: the
    // next message goes to a fresh one, briefed with what is left.
    let snapshot = h.wait_for(&thread, |snapshot| snapshot.meta.backend_sessions.is_empty()).await;
    assert_eq!(snapshot.meta.status, octet_core::model::ThreadStatus::Idle);
    let told = answer(&h.ask(&thread, "what now?").await);
    assert!(told.starts_with("You said: [Octet] This conversation is being continued"), "{told}");
    assert!(told.contains(FIRST) && told.contains("Wrote one.txt."), "the first exchange is missing: {told}");
    assert!(
        !told.contains("two.txt") && !told.contains("three.txt"),
        "undone messages were handed on: {told}"
    );
    assert!(told.ends_with("The user's new message:\n\nwhat now?"), "{told}");
    let after = h.wait_idle(&thread).await;
    let new_session = after.meta.backend_session().expect("no vendor session").to_string();
    assert_ne!(new_session, old_session, "the old vendor session was continued");
    // The briefing is given once; after that the fresh session is continued.
    assert_eq!(answer(&h.ask(&thread, "and then?").await), "You said: and then?");
    assert_eq!(said(&live(h.history(&thread).await)), [FIRST, "what now?", "and then?"]);
    h.wait_idle(&thread).await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn going_back_can_leave_the_files_alone() {
    let mut h = Harness::start("rw-keep").await;
    make_repo(&h.project);
    h.account("codex", "main").await;
    let thread = h.thread().await;
    h.ask(&thread, FIRST).await;
    h.ask(&thread, SECOND).await;
    h.wait_idle(&thread).await;
    let second = h.client.rewind_points(&thread).await.unwrap()[0].seq;

    assert_eq!(go_back(&mut h, &thread, second, false).await, (second, false));
    assert_eq!(read(h.project.join("one.txt")), "changed");
    assert_eq!(read(h.project.join("two.txt")), "second");
    assert_eq!(said(&live(h.history(&thread).await)), [FIRST]);

    // From the command line: the last message by default, files and all.
    let printed = octet(&h, &["rewind", &thread]);
    assert!(printed.contains(&format!("Went back to before: “{FIRST}”")), "{printed}");
    assert!(printed.contains("The files are as they were before that message."), "{printed}");
    assert!(!h.project.join("one.txt").exists() && !h.project.join("two.txt").exists());
    assert!(live(h.history(&thread).await).is_empty());
    assert!(h.client.rewind_points(&thread).await.unwrap().is_empty());
    let output = std::process::Command::new(octet_binary())
        .args(["rewind", &thread])
        .env("OCTET_HOME", h.paths.root())
        .output()
        .unwrap();
    assert!(!output.status.success());
    let err = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(err.contains("no message to go back to"), "{err}");

    // A thread that went all the way back starts over like a new one.
    assert_eq!(answer(&h.ask(&thread, "hello again").await), "You said: hello again");
    h.wait_idle(&thread).await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn going_back_is_refused_when_it_cannot_be_done() {
    let mut h = Harness::start("rw-refused").await;
    make_repo(&h.project);
    h.account("claude", "main").await;
    let thread = h.thread().await;
    h.ask(&thread, FIRST).await;
    h.wait_idle(&thread).await;
    let first = h.client.rewind_points(&thread).await.unwrap()[0].seq;

    // While the AI is working.
    h.hold(true);
    h.client.send(&thread, "[slow] long job").await.unwrap();
    h.until(&thread, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
    let err = h.client.rewind(&thread, first, true).await.unwrap_err().to_string();
    assert_eq!(err, BUSY);
    let err = h.client.fork(&thread, None).await.unwrap_err().to_string();
    assert_eq!(err, BUSY, "everything so far is not known while the AI adds to it");
    h.hold(false);
    h.turn(&thread).await;
    h.wait_idle(&thread).await;

    // To something that is not a message the user sent to begin a turn.
    let history = h.history(&thread).await;
    let an_answer = history
        .iter()
        .find(|event| matches!(event.kind, EventKind::AssistantMessage { .. }))
        .and_then(|event| event.seq)
        .unwrap();
    for seq in [an_answer, 0, 9_999] {
        let err = h.client.rewind(&thread, seq, true).await.unwrap_err().to_string();
        assert_eq!(err, "That is not a message this thread can go back to.", "seq {seq}");
        let err = h.client.fork(&thread, Some(seq)).await.unwrap_err().to_string();
        assert!(err.contains("not a message this thread can be forked at"), "seq {seq}: {err}");
    }
    assert!(h.client.rewind_points("no-such-thread").await.is_err());

    // In a sub-agent: it goes where the thread that started it goes.
    h.ask(&thread, "[delegate::] say hello").await;
    let threads = h.client.threads(true).await.unwrap();
    let child = threads.iter().find(|other| other.meta.parent.as_deref() == Some(thread.as_str())).unwrap();
    h.wait_idle(&child.meta.id).await;
    let point = h.client.rewind_points(&child.meta.id).await.unwrap()[0].clone();
    assert!(!point.files, "sub-agents take no checkpoints");
    let err = h.client.rewind(&child.meta.id, point.seq, true).await.unwrap_err().to_string();
    assert!(err.contains("sub-agent"), "{err}");

    // None of that changed anything.
    assert_eq!(count(&h.history(&thread).await, |kind| matches!(kind, EventKind::Rewound { .. })), 0);
    assert_eq!(read(h.project.join("one.txt")), "first");
    h.wait_idle(&thread).await;
    h.finish().await;
}

/// How many times the fake Claude Code was started in this test.
fn claude_starts(h: &Harness) -> usize {
    h.fake_record().iter().filter(|entry| entry["who"] == "claude" && entry["args"].is_array()).count()
}

#[tokio::test(flavor = "multi_thread")]
async fn going_back_in_the_conversation_alone_waits_for_no_ai_program() {
    let mut h = Harness::start("rw-quick").await;
    make_repo(&h.project);
    h.account("claude", "main").await;
    let thread = h.thread().await;
    for message in [FIRST, SECOND, THIRD] {
        h.ask(&thread, message).await;
    }
    h.wait_idle(&thread).await;
    let points = h.client.rewind_points(&thread).await.unwrap();
    let (second, third) = (points[1].seq, points[0].seq);

    // The AI's program is still running, standing by for the next message.
    // Its vendor session is dropped, but going back is written down without
    // waiting for the program to end (on Windows that took three seconds).
    let asked = std::time::Instant::now();
    assert_eq!(go_back(&mut h, &thread, third, false).await, (third, false));
    let took = asked.elapsed();
    assert!(took < Duration::from_millis(2500), "going back took {took:?}");
    assert_eq!(said(&live(h.history(&thread).await)), [FIRST, SECOND]);
    assert_eq!(read(h.project.join("three.txt")), "third", "the files were left alone");
    h.wait_for(&thread, |snapshot| snapshot.meta.backend_sessions.is_empty()).await;

    // With no worker running, going back starts one but no AI program.
    restart_worker(&h, &thread).await;
    let starts = claude_starts(&h);
    assert_eq!(go_back(&mut h, &thread, second, false).await, (second, false));
    assert_eq!(claude_starts(&h), starts, "an AI program was started to go back");
    let history = h.history(&thread).await;
    assert!(matches!(history.last().map(|event| &event.kind), Some(EventKind::Rewound { .. })));
    assert_eq!(said(&live(history)), [FIRST]);

    // The next message goes to a fresh session, told what is left.
    let told = answer(&h.ask(&thread, "what now?").await);
    assert!(told.contains(FIRST) && !told.contains("two.txt") && !told.contains("three.txt"), "{told}");
    assert_eq!(claude_starts(&h), starts + 1);
    h.wait_idle(&thread).await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn going_back_with_the_files_waits_for_the_files_not_for_the_ai_program() {
    let mut h = Harness::start("rw-files-quick").await;
    make_repo(&h.project);
    h.account("claude", "main").await;
    let thread = h.thread().await;
    for message in [FIRST, SECOND, THIRD] {
        h.ask(&thread, message).await;
    }
    h.wait_idle(&thread).await;
    let third = h.client.rewind_points(&thread).await.unwrap()[0].seq;

    // What putting the files back takes by itself: no worker, so no AI
    // program to stop (only a worker to start, which is quick).
    restart_worker(&h, &thread).await;
    let asked = std::time::Instant::now();
    assert_eq!(go_back(&mut h, &thread, third, true).await, (third, true));
    let files_alone = asked.elapsed();
    assert!(!h.project.join("three.txt").exists());

    // With the program running it is stopped first (it must not be in the
    // files meanwhile), and that adds no more than a moment.
    h.ask(&thread, "[write:four.txt=four]").await;
    h.wait_idle(&thread).await;
    let four = h.client.rewind_points(&thread).await.unwrap()[0].seq;
    let asked = std::time::Instant::now();
    assert_eq!(go_back(&mut h, &thread, four, true).await, (four, true));
    let with_program = asked.elapsed();
    assert!(
        with_program < files_alone + Duration::from_secs(1),
        "going back with the program running took {with_program:?}, the files alone {files_alone:?}"
    );
    assert!(!h.project.join("four.txt").exists());
    assert_eq!(read(h.project.join("one.txt")), "changed");
    assert_eq!(said(&live(h.history(&thread).await)), [FIRST, SECOND]);
    h.wait_idle(&thread).await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restarted_worker_agrees_with_one_that_went_back_itself() {
    let mut h = Harness::start("rw-restart").await;
    make_repo(&h.project);
    h.account("claude", "main").await;

    let mut told = Vec::new();
    for restart in [false, true] {
        let new = NewThread {
            project_dir: h.project.clone(),
            isolation: Some(Isolation::Copy),
            ..Default::default()
        };
        let thread = h.client.start_thread(new).await.unwrap().meta.id;
        h.client.subscribe(&thread, 0).await.unwrap();
        for message in [FIRST, SECOND, THIRD] {
            h.ask(&thread, message).await;
        }
        h.wait_idle(&thread).await;
        let second = h.client.rewind_points(&thread).await.unwrap()[1].seq;
        assert_eq!(go_back(&mut h, &thread, second, true).await, (second, true));
        if restart {
            restart_worker(&h, &thread).await;
        }
        let snapshot = h.snapshot(&thread).await;
        assert!(snapshot.meta.backend_sessions.is_empty(), "restart {restart}");
        told.push(answer(&h.ask(&thread, "what do you know?").await));
        // The thread's own copy went back too, and the project folder never changed.
        let copy = h.wait_idle(&thread).await.meta.workspace.expect("no copy");
        assert_eq!(read(copy.path.join("one.txt")), "first", "restart {restart}");
        assert!(!copy.path.join("two.txt").exists() && !copy.path.join("three.txt").exists());
        assert!(!h.project.join("one.txt").exists());
        assert_eq!(said(&live(h.history(&thread).await)), [FIRST, "what do you know?"]);
    }
    assert!(told[0].contains(FIRST) && !told[0].contains("two.txt"), "{}", told[0]);
    assert_eq!(told[0], told[1], "a restarted worker remembered the conversation differently");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fork_starts_from_an_earlier_point_in_its_own_copy() {
    let mut h = Harness::start("rw-fork").await;
    make_repo(&h.project);
    h.account("claude", "main").await;
    let thread = h.thread().await;
    h.ask(&thread, FIRST).await;
    h.ask(&thread, SECOND).await;
    let source = h.wait_idle(&thread).await;
    let source_log = h.history(&thread).await;
    let head = git(&h.project, &["rev-parse", "HEAD"]);
    let status = git(&h.project, &["status", "--porcelain"]);
    let second = h.client.rewind_points(&thread).await.unwrap()[0].seq;

    // At the second message: the conversation and the files before it.
    let fork = h.client.fork(&thread, Some(second)).await.unwrap();
    let id = fork.meta.id.clone();
    assert_ne!(id, thread);
    assert_eq!(fork.meta.title, format!("{} (fork)", source.meta.title));
    assert_eq!(
        (&fork.meta.project_dir, &fork.meta.target, &fork.meta.account, fork.meta.permission),
        (&source.meta.project_dir, &source.meta.target, &source.meta.account, source.meta.permission)
    );
    assert_eq!((fork.meta.parent.as_ref(), fork.meta.isolation), (None, Isolation::Copy));
    assert!(fork.meta.backend_sessions.is_empty() && fork.usage.is_none());
    let copy = fork.meta.workspace.clone().expect("the fork has no copy of its own");
    assert!(copy.root.starts_with(h.paths.worktrees_dir()), "{}", copy.root.display());
    assert!(
        copy.branch.starts_with("octet/") && copy.branch.ends_with(&id[id.len() - 8..]),
        "{}",
        copy.branch
    );
    assert_eq!(copy.base, head);
    assert_eq!(git(&copy.path, &["rev-parse", "HEAD"]), head);
    assert_eq!(read(copy.path.join("one.txt")), "first");
    assert!(!copy.path.join("two.txt").exists());
    assert_eq!(git(&copy.path, &["status", "--porcelain"]), "?? one.txt", "carried over uncommitted");

    let log = h.subscribe(&id, 0).await.1;
    assert_eq!(said(&log), [FIRST]);
    assert_eq!(answer(&log), "Wrote one.txt.");
    let numbers: Vec<u64> = log.iter().filter_map(|event| event.seq).collect();
    assert_eq!(numbers, (1..=log.len() as u64).collect::<Vec<_>>(), "numbered from 1");
    assert!(
        log.iter().all(|event| !matches!(
            event.kind,
            EventKind::Checkpoint { .. } | EventKind::BackendSession { .. } | EventKind::RateLimit { .. }
        )),
        "{log:?}"
    );
    let line = format!("Forked from “{}”.", source.meta.title);
    assert!(matches!(&log.last().unwrap().kind, EventKind::Info { text } if text == &line), "{log:?}");

    // Its first message briefs a fresh session; its work stays in its copy.
    let told = answer(&h.ask(&id, "where were we?").await);
    assert!(told.contains("[Octet] This conversation is being continued") && told.contains(FIRST), "{told}");
    assert!(!told.contains("two.txt"), "{told}");
    assert_eq!(answer(&h.ask(&id, "[write:fork.txt=apart]").await), "Wrote fork.txt.");
    assert_eq!(read(copy.path.join("fork.txt")), "apart");
    assert!(!h.project.join("fork.txt").exists());
    h.wait_idle(&id).await;
    assert_eq!(
        h.client.rewind_points(&id).await.unwrap().len(),
        3,
        "the carried message can be gone back to"
    );

    // From where the thread stands: the files as they are now. (By command.)
    let printed = octet(&h, &["fork", &thread]);
    let whole = printed.split_whitespace().next().unwrap().to_string();
    assert!(printed.contains(&format!("{} (fork)", source.meta.title)), "{printed}");
    assert!(printed.contains("its own copy of the project, on the branch octet/"), "{printed}");
    let whole_copy = h.snapshot(&whole).await.meta.workspace.expect("no copy");
    assert_eq!(read(whole_copy.path.join("one.txt")), "changed");
    assert_eq!(read(whole_copy.path.join("two.txt")), "second");
    assert_eq!(said(&h.client.subscribe(&whole, 0).await.unwrap().1), [FIRST, SECOND]);
    // `--at 2` is the first message: nothing of the thread's work yet.
    let printed = octet(&h, &["fork", &thread, "--at", "2"]);
    let empty = printed.split_whitespace().next().unwrap().to_string();
    let empty_copy = h.snapshot(&empty).await.meta.workspace.expect("no copy");
    assert!(!empty_copy.path.join("one.txt").exists() && empty_copy.path.join("a.txt").is_file());
    assert!(said(&h.client.subscribe(&empty, 0).await.unwrap().1).is_empty());

    // The source and the project folder are exactly as they were.
    assert_eq!(h.snapshot(&thread).await, source);
    assert_eq!(h.history(&thread).await, source_log);
    assert_eq!(git(&h.project, &["rev-parse", "HEAD"]), head);
    assert_eq!(git(&h.project, &["status", "--porcelain"]), status);
    assert_eq!(read(h.project.join("one.txt")), "changed");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn outside_git_there_are_no_checkpoints_but_the_conversation_still_goes_back() {
    let mut h = Harness::start("rw-plain").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    h.ask(&thread, FIRST).await;
    h.ask(&thread, SECOND).await;
    h.wait_idle(&thread).await;
    assert!(checkpoints(&h.history(&thread).await).is_empty());
    let points = h.client.rewind_points(&thread).await.unwrap();
    assert_eq!(points.iter().map(|point| point.files).collect::<Vec<_>>(), [false, false]);

    // A fork shares the folder.
    let fork = h.client.fork(&thread, None).await.unwrap();
    assert_eq!((fork.meta.isolation, fork.meta.workspace.clone()), (Isolation::Folder, None));
    assert_eq!(fork.meta.project_dir, h.snapshot(&thread).await.meta.project_dir);
    h.client.subscribe(&fork.meta.id, 0).await.unwrap();
    assert_eq!(answer(&h.ask(&fork.meta.id, "[write:shared.txt=side by side]").await), "Wrote shared.txt.");
    assert_eq!(read(h.project.join("shared.txt")), "side by side");
    h.wait_idle(&fork.meta.id).await;

    // Asked to put the files back too, only the conversation can go back.
    let second = points[0].seq;
    assert_eq!(go_back(&mut h, &thread, second, true).await, (second, false));
    assert_eq!(read(h.project.join("one.txt")), "changed");
    assert_eq!(read(h.project.join("two.txt")), "second");
    assert_eq!(said(&live(h.history(&thread).await)), [FIRST]);
    let told = answer(&h.ask(&thread, "go on").await);
    assert!(told.contains(FIRST) && !told.contains("two.txt"), "{told}");
    h.wait_idle(&thread).await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_review_of_a_folder_thread_is_of_what_the_thread_did() {
    let mut h = Harness::start("rw-diff").await;
    make_repo(&h.project);
    h.account("claude", "main").await;
    // Work of the user's own that was never committed.
    std::fs::write(h.project.join("a.txt"), "edited by hand\n").unwrap();
    std::fs::write(h.project.join("mine.txt"), "mine\n").unwrap();

    let thread = h.thread().await;
    h.ask(&thread, "[write:made.txt=by the thread]").await;
    h.wait_idle(&thread).await;
    let diff = h.client.diff(&thread).await.unwrap();
    assert_eq!(diff.files, [FileChange { path: "made.txt".into(), status: "added".into() }]);
    assert!(
        diff.patch.contains("+by the thread") && !diff.patch.contains("edited by hand"),
        "{}",
        diff.patch
    );
    let start = checkpoints(&h.history(&thread).await)[0].1.clone();
    assert_eq!(diff.base.as_deref(), Some(start.as_str()), "compared with the thread's first checkpoint");
    assert_ne!(diff.base, Some(git(&h.project, &["rev-parse", "HEAD"])));
    assert!(diff.uncommitted && diff.branch.is_none());

    // Later messages do not move the starting point.
    h.ask(&thread, "[write:more.txt=later]").await;
    h.wait_idle(&thread).await;
    let diff = h.client.diff(&thread).await.unwrap();
    let paths: Vec<&str> = diff.files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(paths, ["made.txt", "more.txt"]);
    assert_eq!(diff.base.as_deref(), Some(start.as_str()));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_threads_branch_can_be_pushed() {
    let mut h = Harness::start("rw-push").await;
    make_repo(&h.project);
    // A server of the project's own, next door.
    let origin = h.project.with_file_name("origin.git");
    std::fs::create_dir_all(&origin).unwrap();
    git(&origin, &["init", "--quiet", "--bare", "--initial-branch=main"]);
    git(&h.project, &["remote", "add", "origin", origin.to_str().unwrap()]);
    h.account("claude", "main").await;

    let new =
        NewThread { project_dir: h.project.clone(), isolation: Some(Isolation::Copy), ..Default::default() };
    let thread = h.client.start_thread(new).await.unwrap().meta.id;
    h.client.subscribe(&thread, 0).await.unwrap();
    h.ask(&thread, "[write:feature.txt=new work]").await;
    let copy = h.wait_idle(&thread).await.meta.workspace.expect("the thread has no copy of its own");
    h.client.commit(&thread, "Add the feature").await.unwrap();

    let told = h.client.push(&thread).await.unwrap();
    assert_eq!(told, format!("Pushed the branch {}.", copy.branch));
    let arrived = git(&origin, &["rev-parse", &format!("refs/heads/{}", copy.branch)]);
    assert_eq!(arrived, git(&copy.path, &["rev-parse", "HEAD"]));
    assert_eq!(git(&origin, &["show", &format!("{}:feature.txt", copy.branch)]), "new work");
    // The copy's branch now follows the one on the server.
    let upstream = git(&copy.path, &["rev-parse", "--abbrev-ref", "@{upstream}"]);
    assert_eq!(upstream, format!("origin/{}", copy.branch));
    // Pushing again, with nothing new, is fine too.
    assert_eq!(h.client.push(&thread).await.unwrap(), told);
    h.finish().await;
}
