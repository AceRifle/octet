//! A project's threads merged together (capability `project_merge`): what
//! each thread with a copy of its own has to merge and whether it would
//! clash, bringing the project's work into a thread (Update), a combining
//! left open and finished or undone by hand, Merge all with the project's
//! check command, and pushing the project's branch. Every test makes its
//! own scratch repository (and, to push to, a bare one beside it); the fake
//! agent's `[write:<file>=<text>]` stands in for an AI editing files.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::connect::*;
use common::*;
use octet_connect::{Channel, Session};
use octet_core::event::EventKind;
use octet_core::model::{Isolation, ThreadStatus, Workspace};
use octet_core::paths::Paths;
use octet_core::proto::{
    EngineFrame, MergeSkipped, MergeStopped, Notification, ProjectWork, Request, Response, ThreadWork,
    UiFrame,
};
use octet_engine::{Client, NewThread, Updated};

const DETACHED: &str =
    "The project folder is not on a branch. Put it on one (for example main) and try again.";
const UNCOMMITTED_PROJECT: &str =
    "The project folder has changes that are not committed. Commit or put them away first, then try again.";
const MERGING: &str = "This project is being merged already.";
const BUSY: &str = "Wait until the AI has finished, or stop it first.";

/// A new thread in the test project that is to work in its own copy.
async fn copy_thread(h: &Harness) -> String {
    let new =
        NewThread { project_dir: h.project.clone(), isolation: Some(Isolation::Copy), ..Default::default() };
    let thread = h.client.start_thread(new).await.unwrap().meta.id;
    h.client.subscribe(&thread, 0).await.unwrap();
    thread
}

/// A copy thread that wrote `file` (and committed it, when `commit`).
async fn thread_writing(h: &mut Harness, file: &str, text: &str, commit: bool) -> String {
    let thread = copy_thread(h).await;
    h.ask(&thread, &format!("[write:{file}={text}]")).await;
    h.wait_idle(&thread).await;
    if commit {
        h.client.commit(&thread, &format!("Write {file}")).await.unwrap();
    }
    thread
}

async fn workspace(h: &Harness, thread: &str) -> Workspace {
    h.snapshot(thread).await.meta.workspace.expect("the thread has no copy of its own")
}

fn of<'a>(work: &'a ProjectWork, thread: &str) -> &'a ThreadWork {
    work.threads.iter().find(|one| one.thread == thread).unwrap_or_else(|| panic!("{thread} is not listed"))
}

fn read(file: impl AsRef<Path>) -> String {
    std::fs::read_to_string(file.as_ref())
        .unwrap_or_else(|err| panic!("cannot read {}: {err}", file.as_ref().display()))
}

/// Commit a change to `file` in the project folder itself.
fn commit_in_project(h: &Harness, file: &str, text: &str) {
    std::fs::write(h.project.join(file), text).unwrap();
    git(&h.project, &["add", "--all"]);
    git(&h.project, &["commit", "--quiet", "-m", &format!("Change {file} in the project")]);
}

/// A bare repository beside the project, which the project pushes to as
/// `origin` and whose `main` it follows.
fn bare_remote(h: &Harness) -> PathBuf {
    let bare = h.scratch().join("remote.git");
    std::fs::create_dir_all(&bare).unwrap();
    git(&bare, &["init", "--quiet", "--bare", "--initial-branch=main"]);
    git(&h.project, &["remote", "add", "origin", &bare.to_string_lossy()]);
    git(&h.project, &["push", "--quiet", "--set-upstream", "origin", "main"]);
    bare
}

/// The newest picture of the project a window was told, once it is one
/// `wanted` accepts.
async fn told_work(h: &mut Harness, wanted: impl Fn(&ProjectWork) -> bool) -> ProjectWork {
    let project = h.project.clone();
    let notice = h
        .notice(|notice| matches!(notice, Notification::ProjectWork { dir, work } if *dir == project && wanted(work)))
        .await;
    let Notification::ProjectWork { work, .. } = notice else { unreachable!() };
    work
}

#[tokio::test(flavor = "multi_thread")]
async fn three_threads_are_merged_in_order_and_the_branch_is_pushed() {
    let mut h = Harness::start("merge-three").await;
    make_repo(&h.project);
    let bare = bare_remote(&h);
    h.account("claude", "main").await;
    // Oldest activity first: one, two, three (whose work is not committed).
    let one = thread_writing(&mut h, "one.txt", "1", true).await;
    let two = thread_writing(&mut h, "two.txt", "2", true).await;
    let three = thread_writing(&mut h, "three.txt", "3", false).await;
    let title = h.snapshot(&three).await.meta.title;
    // A thread in the project folder itself is not listed.
    let plain = h.thread().await;

    let work = h.client.project_work(&h.project).await.unwrap();
    assert_eq!(work.branch.as_deref(), Some("main"));
    assert_eq!((work.uncommitted, work.to_push, work.remote.as_deref()), (0, Some(0), Some("origin")));
    assert_eq!(work.threads.iter().map(|one| one.thread.as_str()).collect::<Vec<_>>(), [&three, &two, &one]);
    assert!(!work.threads.iter().any(|listed| listed.thread == plain));
    for (thread, ahead, uncommitted) in [(&one, 1, false), (&two, 1, false), (&three, 0, true)] {
        let listed = of(&work, thread);
        assert_eq!((listed.ahead, listed.behind, listed.uncommitted), (ahead, 0, uncommitted), "{listed:?}");
        assert_eq!(listed.branch, workspace(&h, thread).await.branch);
        assert_eq!(listed.clashes, Some(Vec::new()));
        assert_eq!(listed.combining, None);
        assert!(!listed.working && !listed.put_away);
    }

    // Nothing is set to check, so nothing runs.
    let merged = h.client.project_merge_all(&h.project, None).await.unwrap();
    assert_eq!(merged.merged, [one.clone(), two.clone(), three.clone()]);
    assert!(merged.skipped.is_empty() && merged.stopped.is_none() && merged.left.is_empty(), "{merged:?}");
    assert_eq!(merged.check, None);
    for file in ["one.txt", "two.txt", "three.txt"] {
        assert!(h.project.join(file).exists(), "{file} was not merged");
    }
    // The uncommitted work was committed first, under the thread's name.
    let copy = workspace(&h, &three).await;
    assert_eq!(git(&copy.root, &["log", "-1", "--format=%s"]), format!("Changes from \"{title}\""));
    assert_eq!(git(&copy.root, &["status", "--porcelain"]), "");

    // The window that asked is told: each thread's commit and its merge.
    let work = told_work(&mut h, |work| work.to_push == Some(6)).await;
    assert!(work.threads.iter().all(|listed| listed.ahead == 0 && !listed.uncommitted), "{work:?}");

    // Changes not committed in the project folder stay, and what is
    // committed is pushed all the same.
    std::fs::write(h.project.join("a.txt"), "not committed\n").unwrap();
    assert_eq!(h.client.project_push(&h.project).await.unwrap(), "Pushed main: 6 commits.");
    assert_eq!(git(&bare, &["rev-parse", "main"]), git(&h.project, &["rev-parse", "main"]));
    let work = h.client.project_work(&h.project).await.unwrap();
    assert_eq!((work.to_push, work.uncommitted), (Some(0), 1));
    assert_eq!(h.client.project_push(&h.project).await.unwrap(), "Pushed main: no new commits.");
    h.finish().await;
}

/// Found in stage 13's trial: the window was told of a turn's end while the
/// thread still counted as working, and nothing after, so its row said
/// "Working…" until the page was opened again.
#[tokio::test(flavor = "multi_thread")]
async fn a_window_is_told_when_a_thread_rests_after_its_turn() {
    let mut h = Harness::start("merge-rests").await;
    make_repo(&h.project);
    h.account("claude", "main").await;
    let thread = copy_thread(&h).await;
    // The window asks once, and is told from then on.
    h.client.project_work(&h.project).await.unwrap();
    h.ask(&thread, "[write:rest.txt=done]").await;
    h.wait_idle(&thread).await;
    let work = told_work(&mut h, |work| {
        work.threads.iter().any(|listed| listed.thread == thread && listed.uncommitted && !listed.working)
    })
    .await;
    assert!(!of(&work, &thread).working, "{work:?}");
    // Also found there: the look taken at the turn's end, while it still
    // worked, could end after the one taken once it rested, and be told
    // last. Only the latest look is told.
    let project = h.project.clone();
    let later = h.notices_for(Duration::from_secs(3)).await;
    let last = later
        .iter()
        .rev()
        .find_map(|notice| match notice {
            Notification::ProjectWork { dir, work } if *dir == project => Some(work),
            _ => None,
        })
        .unwrap_or(&work);
    assert!(!of(last, &thread).working, "{later:?}");
    h.finish().await;
}

/// Found in stage 13's trial: a merge commit puts the project's branch ahead
/// of every thread it merged, so each row said "Behind main" and none was
/// ever "Merged". A thread with no work of its own stays behind.
#[tokio::test(flavor = "multi_thread")]
async fn a_merged_thread_is_merged_though_the_branch_went_on() {
    let mut h = Harness::start("merge-merged").await;
    make_repo(&h.project);
    h.account("claude", "main").await;
    let idle = copy_thread(&h).await;
    h.ask(&idle, "hello").await;
    h.wait_idle(&idle).await;
    let one = thread_writing(&mut h, "one.txt", "1", true).await;
    let two = thread_writing(&mut h, "two.txt", "2", true).await;
    let work = h.client.project_work(&h.project).await.unwrap();
    assert!(work.threads.iter().all(|listed| !listed.merged), "{work:?}");

    let merged = h.client.project_merge_all(&h.project, None).await.unwrap();
    assert_eq!(merged.merged, [one.clone(), two.clone()]);
    let work = h.client.project_work(&h.project).await.unwrap();
    for thread in [&one, &two] {
        let listed = of(&work, thread);
        assert!(listed.ahead == 0 && listed.behind > 0 && listed.merged, "{listed:?}");
    }
    let listed = of(&work, &idle);
    assert!(listed.behind > 0 && !listed.merged, "{listed:?}");

    // New work in a merged thread is work to merge again.
    h.ask(&one, "[write:again.txt=3]").await;
    h.wait_idle(&one).await;
    h.client.commit(&one, "Write again.txt").await.unwrap();
    let work = h.client.project_work(&h.project).await.unwrap();
    let listed = of(&work, &one);
    assert!(listed.ahead == 1 && !listed.merged, "{listed:?}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_that_is_behind_is_brought_level() {
    let mut h = Harness::start("merge-behind").await;
    make_repo(&h.project);
    h.account("claude", "main").await;
    let thread = thread_writing(&mut h, "feature.txt", "new work", true).await;
    commit_in_project(&h, "b.txt", "from the project\n");

    let work = h.client.project_work(&h.project).await.unwrap();
    let listed = of(&work, &thread);
    assert_eq!((listed.ahead, listed.behind), (1, 1));
    assert_eq!(listed.clashes, Some(Vec::new()));

    let told = h.client.thread_update(&thread, false).await.unwrap();
    assert_eq!(told, Updated::Done("Brought in 1 commit from main.".into()));
    let copy = workspace(&h, &thread).await;
    assert_eq!(read(copy.root.join("b.txt")), "from the project\n");
    let work = told_work(&mut h, |work| work.threads.iter().any(|listed| listed.behind == 0)).await;
    assert_eq!((of(&work, &thread).ahead, of(&work, &thread).behind), (2, 0));
    // The thread's own work is what it has beyond the project's branch.
    assert_eq!(copy.base, git(&h.project, &["rev-parse", "main"]));
    let diff = h.client.diff(&thread).await.unwrap();
    assert_eq!(diff.files.iter().map(|file| file.path.as_str()).collect::<Vec<_>>(), ["feature.txt"]);
    let told = h.client.thread_update(&thread, false).await.unwrap();
    assert_eq!(told, Updated::Done("Already has everything from main.".into()));

    // Uncommitted work in the copy comes first.
    h.ask(&thread, "[write:more.txt=more]").await;
    h.wait_idle(&thread).await;
    let err = h.client.thread_update(&thread, false).await.unwrap_err().to_string();
    assert_eq!(err, "Commit this thread's changes first, then bring in the project's.");
    // Nothing while the AI works.
    h.client.send(&thread, "[slow] more work").await.unwrap();
    h.until(&thread, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
    assert_eq!(h.client.thread_update(&thread, false).await.unwrap_err().to_string(), BUSY);
    assert_eq!(h.client.thread_update_undo(&thread).await.unwrap_err().to_string(), BUSY);
    h.turn(&thread).await;
    h.wait_idle(&thread).await;
    // A thread in the project folder has nothing to bring in.
    let plain = h.thread().await;
    let err = h.client.thread_update(&plain, false).await.unwrap_err().to_string();
    assert_eq!(err, "This thread works in the project folder itself, so there is nothing to bring in.");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clash_is_named_before_merging_and_is_finished_by_hand() {
    let mut h = Harness::start("merge-clash").await;
    make_repo(&h.project);
    h.account("claude", "main").await;
    let thread = thread_writing(&mut h, "a.txt", "from the thread", true).await;
    commit_in_project(&h, "a.txt", "from main\n");
    let main_before = git(&h.project, &["rev-parse", "main"]);
    let copy = workspace(&h, &thread).await;

    let work = h.client.project_work(&h.project).await.unwrap();
    assert_eq!(of(&work, &thread).clashes, Some(vec!["a.txt".to_string()]));

    // Merging is refused before anything is touched.
    let err = h.client.merge(&thread).await.unwrap_err().to_string();
    assert_eq!(
        err,
        "This thread and main changed the same files: a.txt. Bring the project's work into the thread first \
         (Update), then merge."
    );
    assert_eq!(git(&h.project, &["rev-parse", "main"]), main_before);
    assert_eq!(git(&h.project, &["status", "--porcelain"]), "");

    // Bringing it in without leaving it open changes nothing.
    let err = h.client.thread_update(&thread, false).await.unwrap_err().to_string();
    assert_eq!(err, "These files were changed both here and in main: a.txt. Nothing was changed.");
    assert_eq!(git(&copy.root, &["status", "--porcelain"]), "");

    // Left open: the clash, the combining, and no commit until it is finished.
    let told = h.client.thread_update(&thread, true).await.unwrap();
    assert_eq!(told, Updated::Clash(vec!["a.txt".into()]));
    let work = h.client.project_work(&h.project).await.unwrap();
    assert_eq!(of(&work, &thread).combining, Some(vec!["a.txt".to_string()]));
    let err = h.client.commit(&thread, "Too soon").await.unwrap_err().to_string();
    assert_eq!(
        err,
        "These files still have both versions in them: a.txt. Finish them (or undo the combining) first."
    );
    // Merge all passes over it.
    let merged = h.client.project_merge_all(&h.project, Some(vec![thread.clone()])).await.unwrap();
    let skipped = MergeSkipped { thread: thread.clone(), why: "is in the middle of combining".into() };
    assert_eq!((merged.merged.len(), merged.skipped), (0, vec![skipped]));
    // Undone: as before.
    assert_eq!(h.client.thread_update_undo(&thread).await.unwrap(), "Undone: the copy is as it was before.");
    assert_eq!(git(&copy.root, &["status", "--porcelain"]), "");
    assert_eq!(read(copy.root.join("a.txt")), "from the thread");
    assert_eq!(of(&h.client.project_work(&h.project).await.unwrap(), &thread).combining, None);
    let err = h.client.thread_update_undo(&thread).await.unwrap_err().to_string();
    assert_eq!(err, "Nothing is being combined in this thread's copy.");

    // Finished by hand: the file written, then committed.
    assert_eq!(h.client.thread_update(&thread, true).await.unwrap(), Updated::Clash(vec!["a.txt".into()]));
    std::fs::write(copy.root.join("a.txt"), "both\n").unwrap();
    let work = h.client.project_work(&h.project).await.unwrap();
    assert_eq!(of(&work, &thread).combining, Some(Vec::new()));
    assert!(h.client.commit(&thread, "Combine with main").await.unwrap().starts_with("Committed as "));
    let work = h.client.project_work(&h.project).await.unwrap();
    let listed = of(&work, &thread);
    assert_eq!(
        (listed.behind, listed.combining.clone(), listed.clashes.clone()),
        (0, None, Some(Vec::new()))
    );
    // The review compares with the project's work it took in.
    assert_eq!(workspace(&h, &thread).await.base, main_before);
    let told = h.client.merge(&thread).await.unwrap();
    assert_eq!(told, format!("Merged {} into main.", copy.branch));
    assert_eq!(read(h.project.join("a.txt")), "both\n");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn merge_all_stops_at_a_clash_and_runs_the_check_only_after_a_full_merge() {
    let mut h = Harness::start("merge-all-stop").await;
    make_repo(&h.project);
    h.account("claude", "main").await;
    let check = "echo checked the merge>check-ran.txt";
    h.client.project_set_check(&h.project, check).await.unwrap();
    let listed = h.client.project_list().await.unwrap();
    assert_eq!(listed[0].check.as_deref(), Some(check));
    let one = thread_writing(&mut h, "one.txt", "1", true).await;
    let clashing = thread_writing(&mut h, "a.txt", "from the thread", true).await;
    let three = thread_writing(&mut h, "three.txt", "3", true).await;
    commit_in_project(&h, "a.txt", "from main\n");

    let merged = h.client.project_merge_all(&h.project, None).await.unwrap();
    assert_eq!(merged.merged, [one.as_str()]);
    let why =
        "These files were changed both in this thread and in main: a.txt. Bring the project's work into the \
               thread first (Update), then merge.";
    let stopped = MergeStopped { thread: clashing.clone(), files: vec!["a.txt".into()], why: why.into() };
    assert_eq!(merged.stopped, Some(stopped));
    assert_eq!(merged.left, [three.as_str()]);
    assert_eq!(merged.check, None);
    assert!(!h.project.join("check-ran.txt").exists(), "the check ran after a stop");
    assert_eq!(git(&h.project, &["status", "--porcelain", "--untracked-files=no"]), "");

    // Chosen threads, in that order: one with nothing to merge says so.
    let merged =
        h.client.project_merge_all(&h.project, Some(vec![one.clone(), three.clone()])).await.unwrap();
    assert_eq!(merged.merged, [three.as_str()]);
    assert_eq!(merged.skipped, [MergeSkipped { thread: one.clone(), why: "has nothing to merge".into() }]);
    let ran = merged.check.expect("the check did not run");
    assert!(ran.ok, "{ran:?}");
    assert_eq!(read(h.project.join("check-ran.txt")).trim(), "checked the merge");

    // A check that fails says what it printed.
    h.client.project_set_check(&h.project, "echo it broke && exit 3").await.unwrap();
    let four = thread_writing(&mut h, "four.txt", "4", true).await;
    let merged = h.client.project_merge_all(&h.project, Some(vec![four.clone()])).await.unwrap();
    assert_eq!(merged.merged, [four.as_str()]);
    let ran = merged.check.expect("the check did not run");
    assert!(!ran.ok && ran.said.contains("it broke"), "{ran:?}");
    // Taken away: nothing runs.
    h.client.project_set_check(&h.project, " ").await.unwrap();
    assert_eq!(h.client.project_list().await.unwrap()[0].check, None);

    // A thread that works is passed over; another that is not a thread of
    // this project with a copy says so.
    h.client.send(&four, "[write:five.txt=5]").await.unwrap();
    h.turn(&four).await;
    h.wait_idle(&four).await;
    h.client.commit(&four, "Five").await.unwrap();
    h.client.send(&four, "[slow] more work").await.unwrap();
    h.until(&four, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
    let plain = h.thread().await;
    let merged =
        h.client.project_merge_all(&h.project, Some(vec![four.clone(), plain.clone()])).await.unwrap();
    assert!(merged.merged.is_empty(), "{merged:?}");
    assert_eq!(
        merged.skipped,
        [
            MergeSkipped { thread: four.clone(), why: "is still working".into() },
            MergeSkipped {
                thread: plain,
                why: "is not a thread of this project with a copy of its own".into()
            },
        ]
    );
    let work = h.client.project_work(&h.project).await.unwrap();
    assert!(of(&work, &four).working);
    h.turn(&four).await;
    h.wait_idle(&four).await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn merging_is_refused_on_no_branch_with_uncommitted_work_twice_at_once_and_without_a_remote() {
    let mut h = Harness::start("merge-refused").await;
    make_repo(&h.project);
    h.account("claude", "main").await;
    let thread = thread_writing(&mut h, "one.txt", "1", true).await;

    // Without a remote there is nowhere to push.
    let err = h.client.project_push(&h.project).await.unwrap_err().to_string();
    assert_eq!(err, "This project has no repository to push to yet.");
    let work = h.client.project_work(&h.project).await.unwrap();
    assert_eq!((work.to_push, work.remote), (None, None));

    // Uncommitted changes in the project folder.
    std::fs::write(h.project.join("a.txt"), "changed\n").unwrap();
    let err = h.client.project_merge_all(&h.project, None).await.unwrap_err().to_string();
    assert_eq!(err, UNCOMMITTED_PROJECT);
    assert_eq!(h.client.merge(&thread).await.unwrap_err().to_string(), UNCOMMITTED_PROJECT);
    git(&h.project, &["checkout", "--quiet", "--", "a.txt"]);

    // On no branch.
    git(&h.project, &["checkout", "--quiet", "--detach"]);
    let work = h.client.project_work(&h.project).await.unwrap();
    assert_eq!(work.branch, None);
    assert_eq!(of(&work, &thread).ahead, 1, "the threads are still compared with what the folder has");
    for refused in [
        h.client.project_merge_all(&h.project, None).await.map(|_| ()),
        h.client.project_push(&h.project).await.map(|_| ()),
        h.client.thread_update(&thread, false).await.map(|_| ()),
        h.client.merge(&thread).await.map(|_| ()),
    ] {
        assert_eq!(refused.unwrap_err().to_string(), DETACHED);
    }
    git(&h.project, &["checkout", "--quiet", "main"]);

    // A folder outside git has no branch and no threads.
    let plain = h.scratch().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    assert_eq!(h.client.project_work(&plain).await.unwrap(), ProjectWork::default());
    let gone = h.scratch().join("gone");
    assert_eq!(h.client.project_work(&gone).await.unwrap(), ProjectWork::default());

    // One Merge all at a time: while the check runs, nothing else merges,
    // brings in or pushes.
    let slow = if cfg!(windows) { "ping -n 4 127.0.0.1 >nul" } else { "sleep 3" };
    h.client.project_set_check(&h.project, slow).await.unwrap();
    let meanwhile = async {
        tokio::time::sleep(Duration::from_millis(800)).await;
        [
            h.client.project_merge_all(&h.project, None).await.map(|_| ()),
            h.client.project_push(&h.project).await.map(|_| ()),
            h.client.thread_update(&thread, false).await.map(|_| ()),
            h.client.merge(&thread).await.map(|_| ()),
        ]
    };
    let (merged, refused) = tokio::join!(h.client.project_merge_all(&h.project, None), meanwhile);
    let merged = merged.unwrap();
    assert_eq!(merged.merged, [thread.as_str()]);
    assert!(merged.check.is_some_and(|ran| ran.ok));
    for refused in refused {
        assert_eq!(refused.unwrap_err().to_string(), MERGING);
    }
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_older_git_names_no_clashes_and_merging_is_refused_the_old_way() {
    let mut h = Harness::start("merge-old-git").await;
    make_repo(&h.project);
    h.account("claude", "main").await;
    let thread = thread_writing(&mut h, "a.txt", "from the thread", true).await;
    commit_in_project(&h, "a.txt", "from main\n");
    std::fs::write(h.paths.root().join("fake-old-git"), "").unwrap();

    let work = h.client.project_work(&h.project).await.unwrap();
    assert_eq!(of(&work, &thread).clashes, None);
    let err = h.client.merge(&thread).await.unwrap_err().to_string();
    assert!(
        err.starts_with("The changes could not be combined automatically, so nothing was changed."),
        "{err}"
    );
    assert_eq!(git(&h.project, &["status", "--porcelain"]), "");
    // Merge all stops at it all the same, without naming files.
    let merged = h.client.project_merge_all(&h.project, None).await.unwrap();
    let stopped = merged.stopped.expect("it did not stop");
    assert_eq!((stopped.thread, stopped.files.len()), (thread.clone(), 0));
    assert!(stopped.why.starts_with("The changes could not be combined automatically"), "{}", stopped.why);
    // Bringing the project's work in still names them.
    assert_eq!(h.client.thread_update(&thread, true).await.unwrap(), Updated::Clash(vec!["a.txt".into()]));
    h.client.thread_update_undo(&thread).await.unwrap();
    h.finish().await;
}

/// A check command that takes about `secs` seconds.
fn slow_check(secs: u32) -> String {
    if cfg!(windows) {
        format!("ping -n {} 127.0.0.1 >nul", secs + 1)
    } else {
        format!("sleep {secs}")
    }
}

/// How many messages the person has sent to the thread.
async fn messages_of(h: &Harness, thread: &str) -> usize {
    h.history(thread).await.iter().filter(|event| matches!(event.kind, EventKind::UserMessage { .. })).count()
}

/// Wait until the thread no longer works, through the client alone.
async fn until_idle(client: &Client, thread: &str) {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        let threads = client.threads(true).await.unwrap();
        let snapshot =
            threads.iter().find(|snapshot| snapshot.meta.id == thread).expect("the thread is gone");
        if snapshot.meta.status == ThreadStatus::Idle {
            return;
        }
        assert!(tokio::time::Instant::now() < deadline, "the thread kept working");
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn while_a_project_is_merged_none_of_its_threads_starts_working() {
    let mut h = Harness::start("merge-no-start").await;
    make_repo(&h.project);
    h.account("claude", "main").await;
    let waiting = thread_writing(&mut h, "waiting.txt", "w", true).await;
    let merged = thread_writing(&mut h, "merged.txt", "m", true).await;
    // A thread that works in the project folder itself, not started yet.
    let plain = h.thread().await;
    let copy = workspace(&h, &waiting).await;
    let before = messages_of(&h, &waiting).await;
    h.client.project_set_check(&h.project, &slow_check(3)).await.unwrap();

    let meanwhile = async {
        tokio::time::sleep(Duration::from_millis(800)).await;
        [
            h.client.send(&waiting, "[write:during.txt=too soon]").await,
            h.client.send(&merged, "[write:during.txt=too soon]").await,
            h.client.send(&plain, "[write:during.txt=too soon]").await,
        ]
    };
    let (all, refused) =
        tokio::join!(h.client.project_merge_all(&h.project, Some(vec![merged.clone()])), meanwhile);
    let all = all.unwrap();
    assert_eq!(all.merged, [merged.as_str()]);
    assert!(all.check.is_some_and(|ran| ran.ok));
    for refused in refused {
        let err = refused.expect_err("a message was taken while the project was merged").to_string();
        assert_eq!(err, "This project is being merged. Send it again in a moment.");
    }
    // None of them got a turn.
    assert_eq!(messages_of(&h, &waiting).await, before);
    assert_eq!(messages_of(&h, &plain).await, 0);
    assert!(!copy.path.join("during.txt").exists());
    assert!(!h.project.join("during.txt").exists());
    let work = h.client.project_work(&h.project).await.unwrap();
    assert!(work.threads.iter().all(|listed| !listed.working), "{work:?}");

    // Once it is over, they may.
    h.ask(&waiting, "[write:after.txt=now]").await;
    h.wait_idle(&waiting).await;
    assert_eq!(read(copy.path.join("after.txt")), "now");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_for_a_working_thread_waits_until_the_merge_is_over() {
    let mut h = Harness::start("merge-held").await;
    make_repo(&h.project);
    h.account("claude", "main").await;
    let busy = thread_writing(&mut h, "busy.txt", "b", true).await;
    let merged = thread_writing(&mut h, "merged.txt", "m", true).await;
    let copy = workspace(&h, &busy).await;
    // The busy thread's answer waits half-way until the test lets it go on.
    let hold = copy.path.join("octet-fake-hold");
    std::fs::write(&hold, "").unwrap();
    h.client.send(&busy, "[slow] keep busy").await.unwrap();
    h.until(&busy, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
    h.client.project_set_check(&h.project, &slow_check(6)).await.unwrap();

    let over = std::sync::atomic::AtomicBool::new(false);
    let merging = async {
        let all = h.client.project_merge_all(&h.project, Some(vec![merged.clone()])).await;
        over.store(true, std::sync::atomic::Ordering::SeqCst);
        all
    };
    let meanwhile = async {
        tokio::time::sleep(Duration::from_millis(800)).await;
        let sent = async {
            let sent = h.client.send(&busy, "[write:after.txt=later]").await;
            // Its answer comes only once the merge is over.
            assert!(over.load(std::sync::atomic::Ordering::SeqCst), "the message went on during the merge");
            sent
        };
        let finish_turn = async {
            tokio::time::sleep(Duration::from_millis(500)).await;
            // The working thread's turn ends while the merge still runs…
            std::fs::remove_file(&hold).unwrap();
            until_idle(&h.client, &busy).await;
            assert!(!over.load(std::sync::atomic::Ordering::SeqCst), "the merge ended before the turn did");
            // …and the message sent meanwhile does not start.
            tokio::time::sleep(Duration::from_millis(500)).await;
            assert!(!copy.path.join("after.txt").exists(), "the message started during the merge");
            assert!(!over.load(std::sync::atomic::Ordering::SeqCst), "the merge ended too soon to tell");
        };
        tokio::join!(sent, finish_turn).0
    };
    let (all, sent) = tokio::join!(merging, meanwhile);
    assert_eq!(all.unwrap().merged, [merged.as_str()]);
    sent.unwrap();
    // It starts after the merge.
    h.until(&busy, |kind| matches!(kind, EventKind::UserMessage { text, .. } if text.contains("after.txt")))
        .await;
    h.turn(&busy).await;
    h.wait_idle(&busy).await;
    assert_eq!(read(copy.path.join("after.txt")), "later");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_merged_while_a_thread_works_in_the_project_folder_itself() {
    let mut h = Harness::start("merge-folder-busy").await;
    make_repo(&h.project);
    h.account("claude", "main").await;
    let merged = thread_writing(&mut h, "merged.txt", "m", true).await;
    let before = git(&h.project, &["rev-parse", "main"]);
    // A thread in the project folder itself, held half-way through its turn.
    let plain = h.thread().await;
    h.hold(true);
    h.client.send(&plain, "[slow] work in the folder").await.unwrap();
    h.until(&plain, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
    let title = h.snapshot(&plain).await.meta.title;
    let sentence = format!(
        "A thread is working in the project folder itself: \"{title}\". Wait until it has finished, or stop it, \
         then merge."
    );
    let err = h.client.project_merge_all(&h.project, None).await.unwrap_err().to_string();
    assert_eq!(err, sentence);
    assert_eq!(h.client.merge(&merged).await.unwrap_err().to_string(), sentence);
    assert_eq!(git(&h.project, &["rev-parse", "main"]), before, "something was merged");
    assert!(!h.project.join("merged.txt").exists());
    h.hold(false);
    h.turn(&plain).await;
    h.wait_idle(&plain).await;

    // Once it has finished, both go through.
    let all = h.client.project_merge_all(&h.project, Some(vec![merged.clone()])).await.unwrap();
    assert_eq!(all.merged, [merged.as_str()]);
    let other = thread_writing(&mut h, "other.txt", "o", true).await;
    let told = h.client.merge(&other).await.unwrap();
    assert_eq!(told, format!("Merged {} into main.", workspace(&h, &other).await.branch));
    assert!(h.project.join("merged.txt").exists() && h.project.join("other.txt").exists());
    h.finish().await;
}

/// A window on another device, through a channel.
struct Far {
    channel: Channel,
    next_id: u64,
}

impl Far {
    async fn open(session: &Session, machine: &str) -> Far {
        session.up().await.expect("the session did not come up");
        let channel = session.open(machine).await.expect("the machine was not opened");
        Far { channel, next_id: 100 }
    }

    async fn ask(&mut self, req: Request) -> Result<Response, String> {
        self.next_id += 1;
        let id = self.next_id;
        self.channel.send(&UiFrame { id, req, request_id: None }).expect("the channel is closed");
        loop {
            let text = tokio::time::timeout(PATIENCE, self.channel.next())
                .await
                .expect("nothing came through the channel")
                .unwrap_or_else(|| panic!("the channel closed: {:?}", self.channel.why()));
            if let Ok(EngineFrame::Response { id: answered, ok, err }) = serde_json::from_str(&text) {
                if answered == id {
                    return ok.ok_or_else(|| err.unwrap_or_default());
                }
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_that_may_only_look_sees_the_work_and_merges_nothing() {
    let two = Two::start("merge-look").await;
    let s = &two.s;
    make_repo(&s.project);
    let phone = s.scratch().join("phone-home");
    std::fs::create_dir_all(&phone).unwrap();
    let paired = ok(s, &["connect", "pair", "--look"]).await;
    let (joined_it, said) =
        octet_at(&phone, &phone, &["connect", "join", &link_in(&paired), "--name", "Phone", "--window-only"])
            .await;
    assert!(joined_it, "{said}");
    let session = window(&Paths::at(&phone));
    let mut looking = Far::open(&session, &two.server).await;

    let Ok(Response::ProjectWork(work)) = looking.ask(Request::ProjectWork { dir: s.project.clone() }).await
    else {
        panic!("the work was not shown")
    };
    assert_eq!(work.branch.as_deref(), Some("main"));
    for acting in [
        Request::ThreadUpdate { thread: "t1".into(), leave_open: true },
        Request::ThreadUpdateUndo { thread: "t1".into() },
        Request::ProjectMergeAll { dir: s.project.clone(), threads: None },
        Request::ProjectPush { dir: s.project.clone() },
    ] {
        assert_eq!(looking.ask(acting).await.unwrap_err(), "This device may only look at Server.");
    }
    drop(looking);
    drop(session);
    two.finish().await;
}
