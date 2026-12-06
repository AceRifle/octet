//! What changed in each step of a thread: one step is one of the user's
//! messages and the work on it, up to the next one. The fake agent's
//! `[write:<file>=<text>]` stands in for an AI editing files.

mod common;

use common::*;
use octet_core::event::{Event, EventKind};
use octet_core::proto::DiffView;

const ONE: &str = "[write:one.txt=first]";
const TWO: &str = "[write:two.txt=second]";
const THREE: &str = "[write:three.txt=third]";
const TALK: &str = "and now just talk";

/// What a thread without records says when its steps are asked for.
const NO_RECORDS: &str = "Octet did not record this thread's files before each message (it was brought in \
                          from elsewhere, or it started before Octet kept such records), so its steps cannot \
                          be shown one by one.";

fn paths(diff: &DiffView) -> Vec<&str> {
    diff.files.iter().map(|file| file.path.as_str()).collect()
}

fn checkpoints(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::Checkpoint { commit, .. } => Some(commit.clone()),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn each_step_shows_only_its_own_change() {
    let mut h = Harness::start("steps").await;
    make_repo(&h.project);
    h.account("claude", "main").await;
    let thread = h.thread().await;
    for message in [ONE, TWO, THREE, TALK] {
        h.ask(&thread, message).await;
        h.wait_idle(&thread).await;
    }

    // The whole thread, as always: everything since before its first
    // message, compared with the files as they were then.
    let whole = h.client.diff(&thread).await.unwrap();
    assert_eq!(paths(&whole), ["one.txt", "three.txt", "two.txt"]);
    assert_eq!(whole.base.as_deref(), checkpoints(&h.history(&thread).await).first().map(String::as_str));
    assert_eq!((whole.from, whole.to, whole.no_steps.as_deref()), (None, None, None));
    assert!(whole.patch.contains("+first") && whole.patch.contains("+third"), "{}", whole.patch);

    // Every answer lists the steps, oldest first.
    let listed: Vec<(u32, &str, bool)> =
        whole.steps.iter().map(|step| (step.number, step.text.as_str(), step.changed)).collect();
    assert_eq!(listed, [(1, ONE, true), (2, TWO, true), (3, THREE, true), (4, TALK, false)]);

    // Each step shows only its own change.
    for (step, (file, text)) in
        whole.steps.iter().zip([("one.txt", "+first"), ("two.txt", "+second"), ("three.txt", "+third")])
    {
        let shown = h.client.diff_steps(&thread, Some(step.seq), Some(step.seq)).await.unwrap();
        assert_eq!(paths(&shown), [file], "step {}", step.number);
        assert!(shown.patch.contains(text), "step {}: {}", step.number, shown.patch);
        assert_eq!((shown.from, shown.to), (Some(step.seq), Some(step.seq)));
        assert_eq!(shown.steps, whole.steps, "the list comes with every answer");
    }
    // A step that changed nothing shows nothing.
    let talk = whole.steps[3].seq;
    let quiet = h.client.diff_steps(&thread, Some(talk), Some(talk)).await.unwrap();
    assert!(quiet.files.is_empty() && quiet.patch.is_empty(), "{}", quiet.patch);
    // A run of steps, and one step on to now.
    let (second, third) = (whole.steps[1].seq, whole.steps[2].seq);
    assert_eq!(
        paths(&h.client.diff_steps(&thread, Some(second), Some(third)).await.unwrap()),
        ["three.txt", "two.txt"]
    );
    assert_eq!(paths(&h.client.diff_steps(&thread, Some(third), None).await.unwrap()), ["three.txt"]);
    assert_eq!(
        paths(&h.client.diff_steps(&thread, None, Some(second)).await.unwrap()),
        ["one.txt", "two.txt"]
    );
    // What is not a step, and steps the wrong way round, are said so.
    let err = h.client.diff_steps(&thread, Some(talk + 1000), None).await.unwrap_err().to_string();
    assert!(err.contains("That is not a step of this thread."), "{err}");
    let err = h.client.diff_steps(&thread, Some(third), Some(second)).await.unwrap_err().to_string();
    assert!(err.contains("The first step shown has to come before the last one."), "{err}");
    // Asking the whole thread again changed nothing about it.
    let again = h.client.diff(&thread).await.unwrap();
    assert_eq!((paths(&again), &again.patch, &again.base), (paths(&whole), &whole.patch, &whole.base));

    // On the command line.
    let (ok, said) = h.octet(&["diff", &thread, "--steps"]);
    assert!(ok, "{said}");
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(lines.len(), 4, "{said}");
    assert!(
        lines[0].starts_with("    1  ") && lines[0].contains("changed") && lines[0].ends_with(ONE),
        "{said}"
    );
    assert!(
        lines[3].starts_with("    4  ") && lines[3].contains("no change") && lines[3].ends_with(TALK),
        "{said}"
    );
    let (ok, said) = h.octet(&["diff", &thread, "--step", "2"]);
    assert!(ok, "{said}");
    assert!(said.starts_with(&format!("Step 2: “{TWO}”")), "{said}");
    assert!(said.contains("two.txt") && said.contains("+second"), "{said}");
    assert!(!said.contains("one.txt") && !said.contains("three.txt"), "{said}");
    let (ok, said) = h.octet(&["diff", &thread, "--step", "last", "--stat"]);
    assert!(ok, "{said}");
    assert!(said.contains("Nothing changed in step 4."), "{said}");
    let (ok, said) = h.octet(&["diff", &thread, "--step", "7"]);
    assert!(!ok && said.contains("This thread has no step 7"), "{said}");
    let (ok, said) = h.octet(&["diff", &thread, "--step", "soon"]);
    assert!(!ok && said.contains("`soon` is neither"), "{said}");
    // Without the new flags, `octet diff` says what it always said.
    let (ok, said) = h.octet(&["diff", &thread, "--stat"]);
    assert!(ok, "{said}");
    assert!(!said.contains("Step") && said.contains("one.txt") && said.contains("three.txt"), "{said}");

    // After going back to before the third message, the steps from there
    // on are gone.
    h.client.rewind(&thread, third, true).await.unwrap();
    h.until(&thread, |kind| matches!(kind, EventKind::Rewound { .. })).await;
    h.wait_idle(&thread).await;
    let after = h.client.diff(&thread).await.unwrap();
    let left: Vec<&str> = after.steps.iter().map(|step| step.text.as_str()).collect();
    assert_eq!(left, [ONE, TWO]);
    assert_eq!(paths(&after), ["one.txt", "two.txt"]);
    let err = h.client.diff_steps(&thread, Some(third), Some(third)).await.unwrap_err().to_string();
    assert!(err.contains("That is not a step of this thread."), "{err}");
    // The last step left runs to now: nothing is there of the third.
    let last = h.client.diff_steps(&thread, Some(second), None).await.unwrap();
    assert_eq!(paths(&last), ["two.txt"]);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_without_records_says_so() {
    let mut h = Harness::start("steps-none").await;
    make_repo(&h.project);
    h.account("claude", "main").await;
    let thread = h.thread().await;
    h.ask(&thread, ONE).await;
    h.wait_idle(&thread).await;

    // A thread brought in from elsewhere has no record of its files before
    // each message; a fork starts the same way.
    let fork = h.client.fork(&thread, None).await.unwrap().meta.id;
    let diff = h.client.diff(&fork).await.unwrap();
    assert!(diff.steps.is_empty());
    assert_eq!(diff.no_steps.as_deref(), Some(NO_RECORDS));
    let err = h.client.diff_steps(&fork, None, Some(1)).await.unwrap_err().to_string();
    assert!(err.contains(NO_RECORDS), "{err}");
    let (ok, said) = h.octet(&["diff", &fork, "--steps"]);
    assert!(ok && said.contains(NO_RECORDS), "{said}");
    let (ok, said) = h.octet(&["diff", &fork, "--step", "1"]);
    assert!(!ok && said.contains(NO_RECORDS), "{said}");

    // A new thread without messages has no steps yet.
    let fresh = h.thread().await;
    let (ok, said) = h.octet(&["diff", &fresh, "--steps"]);
    assert!(ok && said.contains("This thread has no messages yet, so it has no steps."), "{said}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_that_is_not_in_git_says_so() {
    let mut h = Harness::start("steps-no-git").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    h.ask(&thread, ONE).await;
    h.wait_idle(&thread).await;
    let (ok, said) = h.octet(&["diff", &thread, "--step", "1"]);
    assert!(!ok && said.contains("This project is not a git repository"), "{said}");
    h.finish().await;
}
