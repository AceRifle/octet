//! Threads working in parallel on one project: a copy of the project per
//! thread, looking at what a thread changed, and the git actions on it.
//! Every test makes its own scratch repository; the fake agent's
//! `[write:<file>=<text>]` stands in for an AI editing files.

mod common;

use std::path::Path;
use std::time::Duration;

use common::*;
use octet_core::event::EventKind;
use octet_core::model::{Isolation, Workspace};
use octet_core::proto::FileChange;
use octet_engine::NewThread;

const PROVIDERS: [&str; 3] = ["claude", "codex", "antigravity"];

/// A new thread in the test project that is to work in its own copy.
async fn copy_thread(h: &Harness) -> String {
    let new =
        NewThread { project_dir: h.project.clone(), isolation: Some(Isolation::Copy), ..Default::default() };
    let thread = h.client.start_thread(new).await.unwrap().meta.id;
    h.client.subscribe(&thread, 0).await.unwrap();
    thread
}

async fn workspace(h: &Harness, thread: &str) -> Workspace {
    h.snapshot(thread).await.meta.workspace.expect("the thread has no copy of its own")
}

fn read(file: impl AsRef<Path>) -> String {
    std::fs::read_to_string(file.as_ref())
        .unwrap_or_else(|err| panic!("cannot read {}: {err}", file.as_ref().display()))
}

fn added(path: &str) -> FileChange {
    FileChange { path: path.into(), status: "added".into() }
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

async fn wait_until(what: &str, ready: impl Fn() -> bool) {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while !ready() {
        assert!(tokio::time::Instant::now() < deadline, "waited in vain for {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_thread_in_a_busy_project_gets_its_own_copy() {
    let mut h = Harness::start("ws-auto").await;
    make_repo(&h.project);
    h.account("claude", "main").await;
    let first = h.thread().await;
    let second = h.thread().await;

    h.hold(true);
    h.client.send(&first, "[slow] long job").await.unwrap();
    h.until(&first, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;

    // The first thread is in the middle of its work in the project folder.
    let events = h.ask(&second, "[write:made.txt=from the second thread]").await;
    assert_eq!(answer(&events), "Wrote made.txt.");
    let snapshot = h.wait_idle(&second).await;
    assert_eq!(snapshot.meta.isolation, Isolation::Copy);
    let copy = snapshot.meta.workspace.expect("the second thread should have its own copy");
    assert_eq!(read(copy.path.join("made.txt")), "from the second thread");
    assert!(!h.project.join("made.txt").exists(), "the file landed in the project folder");
    assert!(copy.root.starts_with(h.paths.worktrees_dir()), "{}", copy.root.display());
    assert!(
        copy.branch.starts_with("octet/write-made-txt") && copy.branch.ends_with(&second[second.len() - 8..]),
        "{}",
        copy.branch
    );
    assert_eq!(git(&copy.path, &["rev-parse", "--abbrev-ref", "HEAD"]), copy.branch);
    assert_eq!(git(&h.project, &["rev-parse", "HEAD"]), copy.base);

    h.hold(false);
    h.turn(&first).await;
    let snapshot = h.wait_idle(&first).await;
    assert_eq!(snapshot.meta.workspace, None, "the first thread works in the project folder");
    assert_eq!(snapshot.meta.isolation, Isolation::Folder);

    // Where a thread works is settled by its first message.
    let err = h.client.set_isolation(&first, Isolation::Copy).await.unwrap_err().to_string();
    assert!(err.contains("already started work"), "{err}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lone_thread_works_in_the_folder_unless_told_to_copy() {
    for provider in PROVIDERS {
        let mut h = Harness::start("ws-lone").await;
        make_repo(&h.project);
        h.account(provider, "main").await;
        if provider == "antigravity" {
            // Its old way, which writes without asking in this mode; over
            // ACP it asks first, which this test does not answer.
            std::fs::write(h.paths.root().join("fake-agy-no-acp"), "").unwrap();
        }

        let lone = h.thread().await;
        assert_eq!(h.snapshot(&lone).await.meta.isolation, Isolation::Auto);
        assert_eq!(answer(&h.ask(&lone, "[write:lone.txt=alone]").await), "Wrote lone.txt.", "{provider}");
        let snapshot = h.wait_idle(&lone).await;
        assert_eq!(
            (snapshot.meta.isolation, snapshot.meta.workspace),
            (Isolation::Folder, None),
            "{provider}"
        );
        assert_eq!(read(h.project.join("lone.txt")), "alone", "{provider}");

        // Nothing else is running, but this one was asked to keep to itself.
        let own = copy_thread(&h).await;
        assert_eq!(h.snapshot(&own).await.meta.workspace, None, "the copy is made at the first message");
        assert_eq!(answer(&h.ask(&own, "[write:own.txt=apart]").await), "Wrote own.txt.", "{provider}");
        let copy = workspace(&h, &own).await;
        assert_eq!(read(copy.path.join("own.txt")), "apart", "{provider}");
        assert!(!h.project.join("own.txt").exists(), "{provider}");
        assert!(!copy.path.join("lone.txt").exists(), "work that was never committed is not in the copy");
        h.wait_idle(&own).await;
        h.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_thread_changed_can_be_reviewed_committed_and_merged() {
    let mut h = Harness::start("ws-review").await;
    make_repo(&h.project);
    h.account("claude", "main").await;
    let thread = copy_thread(&h).await;
    h.ask(&thread, "[write:feature.txt=new work]").await;
    h.wait_idle(&thread).await;
    let copy = workspace(&h, &thread).await;

    let diff = h.client.diff(&thread).await.unwrap();
    assert_eq!(diff.files, [added("feature.txt")]);
    assert!(diff.patch.contains("+new work"), "{}", diff.patch);
    assert!(diff.uncommitted && !diff.truncated);
    assert_eq!(diff.work_dir, copy.path);
    assert_eq!(diff.branch.as_deref(), Some(copy.branch.as_str()));
    assert_eq!(diff.base.as_deref(), Some(copy.base.as_str()));
    // Looking leaves the folder, the branch and git's staging area alone.
    assert_eq!(git(&copy.path, &["status", "--porcelain"]), "?? feature.txt");

    // The same from the command line: the list alone, or with the changes.
    let listed = octet(&h, &["diff", &thread, "--stat"]);
    assert!(listed.contains(&format!("On the branch {}", copy.branch)), "{listed}");
    assert!(listed.contains("added     feature.txt") && !listed.contains("+new work"), "{listed}");
    let shown = octet(&h, &["diff", &thread[thread.len() - 8..]]);
    assert!(shown.contains("added     feature.txt") && shown.contains("+new work"), "{shown}");

    let err = h.client.merge(&thread).await.unwrap_err().to_string();
    assert!(err.contains("Commit them first"), "{err}");
    let err = h.client.commit(&thread, "  ").await.unwrap_err().to_string();
    assert_eq!(err, "A commit needs a message.");

    let told = h.client.commit(&thread, "Add the feature").await.unwrap();
    let id = told.strip_prefix("Committed as ").and_then(|rest| rest.strip_suffix('.')).expect(&told);
    assert_eq!(git(&copy.path, &["rev-parse", "--short", "HEAD"]), id);
    assert_eq!(git(&copy.path, &["log", "-1", "--format=%s"]), "Add the feature");

    // The review is of everything the thread did, committed or not.
    let diff = h.client.diff(&thread).await.unwrap();
    assert_eq!(diff.files, [added("feature.txt")]);
    assert!(!diff.uncommitted);
    let err = h.client.commit(&thread, "again").await.unwrap_err().to_string();
    assert!(err.contains("nothing to commit"), "{err}");
    let err = h.client.push(&thread).await.unwrap_err().to_string();
    assert!(err.contains("nowhere to push"), "{err}");

    // While the AI is working, looking is allowed and changing is not.
    h.client.send(&thread, "[slow] more work").await.unwrap();
    h.until(&thread, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
    for refused in [
        h.client.commit(&thread, "too early").await,
        h.client.push(&thread).await,
        h.client.pull_request(&thread, "").await,
        h.client.merge(&thread).await,
    ] {
        let err = refused.unwrap_err().to_string();
        assert_eq!(err, "Wait until the AI has finished, or stop it first.");
    }
    assert_eq!(h.client.diff(&thread).await.unwrap().files, [added("feature.txt")]);
    h.turn(&thread).await;
    h.wait_idle(&thread).await;

    assert!(!h.project.join("feature.txt").exists());
    let told = h.client.merge(&thread).await.unwrap();
    assert_eq!(told, format!("Merged {} into main.", copy.branch));
    assert_eq!(read(h.project.join("feature.txt")), "new work");

    // A thread in the project folder is compared with the files as they
    // were before its first message (see `rewind.rs`), and has no branch of
    // its own to merge.
    let plain = h.thread().await;
    h.ask(&plain, "[write:notes/plain.txt=in the folder]").await;
    h.wait_idle(&plain).await;
    let diff = h.client.diff(&plain).await.unwrap();
    assert_eq!(diff.files, [added("notes/plain.txt")]);
    assert_eq!(diff.branch, None);
    let start = h.history(&plain).await.into_iter().find_map(|event| match event.kind {
        EventKind::Checkpoint { commit, .. } => Some(commit),
        _ => None,
    });
    assert!(start.is_some(), "the thread took no checkpoint");
    assert_eq!(diff.base, start);
    assert_eq!(diff.work_dir, h.snapshot(&plain).await.meta.project_dir);
    let err = h.client.merge(&plain).await.unwrap_err().to_string();
    assert!(err.contains("nothing to merge"), "{err}");
    let told = octet(&h, &["commit", &plain, "-m", "Notes"]);
    assert!(told.starts_with("Committed as "), "{told}");
    assert_eq!(git(&h.project, &["status", "--porcelain"]), "");

    // `octet run` can ask for a copy too, and `octet merge` brings it in.
    let printed = octet(&h, &["run", "--isolation", "copy", "[write:cli.txt=from the command line]"]);
    assert!(printed.contains("Wrote cli.txt."), "{printed}");
    assert!(!h.project.join("cli.txt").exists(), "`octet run --isolation copy` wrote to the project folder");
    let threads = h.client.threads(true).await.unwrap();
    let ran = threads.iter().find(|other| other.meta.title.contains("cli.txt")).expect("no thread was made");
    let ran_copy = ran.meta.workspace.clone().expect("the thread has no copy of its own");
    h.wait_idle(&ran.meta.id).await;
    octet(&h, &["commit", &ran.meta.id, "--message", "From the command line"]);
    let told = octet(&h, &["merge", &ran.meta.id]);
    assert_eq!(told.trim_end(), format!("Merged {} into main.", ran_copy.branch));
    assert_eq!(read(h.project.join("cli.txt")), "from the command line");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_that_cannot_be_copied_says_so() {
    let mut h = Harness::start("ws-plain").await;
    h.account("claude", "main").await;

    // Not a git repository: a copy is refused in plain words, at once.
    let new =
        NewThread { project_dir: h.project.clone(), isolation: Some(Isolation::Copy), ..Default::default() };
    let err = h.client.start_thread(new).await.unwrap_err().to_string();
    assert!(err.contains("is not a git repository") && err.contains("project folder"), "{err}");
    assert!(h.client.threads(true).await.unwrap().is_empty(), "no thread is made for a refused request");

    let first = h.thread().await;
    let err = h.client.set_isolation(&first, Isolation::Copy).await.unwrap_err().to_string();
    assert!(err.contains("is not a git repository"), "{err}");
    assert_eq!(
        h.client.set_isolation(&first, Isolation::Folder).await.unwrap().meta.isolation,
        Isolation::Folder
    );
    assert_eq!(
        h.client.set_isolation(&first, Isolation::Auto).await.unwrap().meta.isolation,
        Isolation::Auto
    );

    // On `auto`, threads simply share the folder, as before.
    let second = h.thread().await;
    h.hold(true);
    h.client.send(&first, "[slow] long job").await.unwrap();
    h.until(&first, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
    assert_eq!(answer(&h.ask(&second, "[write:shared.txt=side by side]").await), "Wrote shared.txt.");
    let snapshot = h.wait_idle(&second).await;
    assert_eq!((snapshot.meta.isolation, snapshot.meta.workspace), (Isolation::Folder, None));
    assert_eq!(read(h.project.join("shared.txt")), "side by side");
    h.hold(false);
    h.turn(&first).await;
    h.wait_idle(&first).await;

    let err = h.client.diff(&second).await.unwrap_err().to_string();
    assert!(err.contains("not a git repository"), "{err}");
    let err = h.client.commit(&second, "x").await.unwrap_err().to_string();
    assert!(err.contains("not a git repository"), "{err}");

    // A repository without a single commit cannot be copied either.
    let third = h.thread().await;
    git(&h.project, &["init", "--quiet", "--initial-branch=main"]);
    let err = h.client.set_isolation(&third, Isolation::Copy).await.unwrap_err().to_string();
    assert!(err.contains("no commits yet"), "{err}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_cannot_get_its_copy_leaves_the_thread_untouched() {
    let mut h = Harness::start("ws-refused").await;
    make_repo(&h.project);
    h.account("claude", "main").await;
    let thread = copy_thread(&h).await;

    // The repository goes away between choosing a copy and the first message.
    let hidden = h.project.join("hidden-git");
    std::fs::rename(h.project.join(".git"), &hidden).unwrap();
    let err = h.client.send(&thread, "[write:a.txt=x]").await.unwrap_err().to_string();
    assert!(err.contains("is not a git repository"), "{err}");
    let snapshot = h.snapshot(&thread).await;
    assert_eq!((snapshot.meta.isolation, snapshot.meta.workspace.clone()), (Isolation::Copy, None));
    assert_eq!(
        snapshot.meta.title,
        octet_engine::DEFAULT_TITLE,
        "the refused message must not name the thread"
    );
    assert!(h.history(&thread).await.is_empty());

    // With the repository back, the same message goes through.
    std::fs::rename(&hidden, h.project.join(".git")).unwrap();
    assert_eq!(answer(&h.ask(&thread, "[write:a.txt=x]").await), "Wrote a.txt.");
    assert_eq!(read(workspace(&h, &thread).await.path.join("a.txt")), "x");
    h.wait_idle(&thread).await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sub_agent_works_in_its_parents_copy() {
    let mut h = Harness::start("ws-helper").await;
    make_repo(&h.project);
    h.account("claude", "main").await;
    let parent = copy_thread(&h).await;

    let text = answer(&h.ask(&parent, "[delegate::] [write:helper.txt=from the helper]").await);
    assert!(text.starts_with("Delegate said:") && text.contains("Wrote helper.txt."), "{text}");
    let copy = workspace(&h, &parent).await;
    assert_eq!(read(copy.path.join("helper.txt")), "from the helper");
    assert!(!h.project.join("helper.txt").exists(), "the sub-agent worked in the project folder");

    let threads = h.client.threads(true).await.unwrap();
    let child = threads.iter().find(|other| other.meta.parent.as_deref() == Some(parent.as_str())).unwrap();
    assert_eq!(child.meta.workspace, None, "a sub-agent has no copy of its own");
    assert!(!h.paths.worktree_dir(&child.meta.id).exists());

    // Asked about the sub-agent, the review is of the copy it worked in.
    h.wait_idle(&child.meta.id).await;
    let diff = h.client.diff(&child.meta.id).await.unwrap();
    assert_eq!(diff.files, [added("helper.txt")]);
    assert_eq!(diff.branch.as_deref(), Some(copy.branch.as_str()));
    h.wait_idle(&parent).await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_archived_threads_copy_is_put_away_and_comes_back() {
    let mut h = Harness::start("ws-archive").await;
    make_repo(&h.project);
    h.account("claude", "main").await;

    let clean = copy_thread(&h).await;
    h.ask(&clean, "[write:kept.txt=committed work]").await;
    h.wait_idle(&clean).await;
    h.client.commit(&clean, "Keep this").await.unwrap();
    let dirty = copy_thread(&h).await;
    h.ask(&dirty, "[write:loose.txt=not committed]").await;
    h.wait_idle(&dirty).await;
    let (clean_copy, dirty_copy) = (workspace(&h, &clean).await, workspace(&h, &dirty).await);

    h.client.archive(&dirty, true).await.unwrap();
    h.client.archive(&clean, true).await.unwrap();
    wait_until("the clean copy's folder to go", || !clean_copy.root.exists()).await;
    let kept = h.snapshot(&clean).await.meta;
    assert_eq!(kept.workspace.as_ref(), Some(&clean_copy), "the thread still knows its copy");
    assert!(
        git(&h.project, &["branch", "--list", &clean_copy.branch]).contains(&clean_copy.branch),
        "the branch must stay"
    );
    let err = h.client.diff(&clean).await.unwrap_err().to_string();
    assert!(err.contains("put away"), "{err}");

    // Work that was not committed is never thrown away.
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while !h.client.status().await.unwrap().runners.is_empty() {
        assert!(tokio::time::Instant::now() < deadline, "the workers did not leave");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(read(dirty_copy.path.join("loose.txt")), "not committed");

    // A message brings the copy back, with the work that was committed.
    h.client.archive(&clean, false).await.unwrap();
    assert_eq!(answer(&h.ask(&clean, "[write:again.txt=back]").await), "Wrote again.txt.");
    assert_eq!(read(clean_copy.path.join("kept.txt")), "committed work");
    assert_eq!(read(clean_copy.path.join("again.txt")), "back");
    assert_eq!(workspace(&h, &clean).await, clean_copy);
    h.wait_idle(&clean).await;
    h.finish().await;
}

/// Without the GitHub CLI (as for every test here: `OCTET_GH_BIN` names a
/// file that is not there), a thread's branch is still known, no pull
/// request is found, and the engine says once in its log that it rests.
/// (The rest of it is in `pull_requests.rs`, with the stand-in.)
#[tokio::test(flavor = "multi_thread")]
async fn without_the_github_cli_the_branch_is_known_and_nothing_is_looked_for_a_while() {
    let mut h = Harness::start("ws-no-gh").await;
    make_repo(&h.project);
    let remote = h.scratch().join("remote.git");
    std::fs::create_dir_all(&remote).unwrap();
    git(&remote, &["init", "--quiet", "--bare"]);
    git(&h.project, &["remote", "add", "origin", &remote.to_string_lossy()]);
    git(&h.project, &["checkout", "--quiet", "-b", "feature"]);
    let thread = h.thread().await;

    h.client.pull_requests(&[&thread], true).await.unwrap();
    let notice = h
        .notice(|notice| {
            matches!(notice, octet_core::proto::Notification::ThreadGit(git)
                if git.thread == thread && git.branch.is_some())
        })
        .await;
    let octet_core::proto::Notification::ThreadGit(found) = notice else { unreachable!() };
    assert_eq!((found.branch.as_deref(), found.pull_request), (Some("feature"), None));
    let log = h.paths.logs_dir().join("engine.log");
    let rests = || {
        std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .filter(|line| line.contains("could not be started, so pull requests are not looked for"))
            .count()
    };
    wait_until("the engine to say why it rests", || rests() == 1).await;
    // Asked again (nothing was found, so a look would be due): it rests.
    for fresh in [false, true] {
        let again = h.client.pull_requests(&[&thread], fresh).await.unwrap();
        assert_eq!(again[0].branch.as_deref(), Some("feature"));
    }
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(rests(), 1);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_in_a_sub_folder_is_worked_on_in_the_same_sub_folder_of_the_copy() {
    let mut h = Harness::start("ws-below").await;
    make_repo(&h.project);
    let app = h.project.join("apps").join("web");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(app.join("index.txt"), "home\n").unwrap();
    git(&h.project, &["add", "--all"]);
    git(&h.project, &["commit", "--quiet", "-m", "add the app"]);
    h.account("claude", "main").await;

    let new = NewThread { project_dir: app.clone(), isolation: Some(Isolation::Copy), ..Default::default() };
    let thread = h.client.start_thread(new).await.unwrap().meta.id;
    h.client.subscribe(&thread, 0).await.unwrap();
    assert_eq!(answer(&h.ask(&thread, "[write:page.txt=a page]").await), "Wrote page.txt.");
    let copy = workspace(&h, &thread).await;
    assert_eq!(copy.path, copy.root.join("apps").join("web"));
    assert_eq!(read(copy.path.join("page.txt")), "a page");
    assert!(copy.path.join("index.txt").is_file());
    assert!(!app.join("page.txt").exists());
    assert_eq!(h.client.diff(&thread).await.unwrap().files, [added("apps/web/page.txt")]);
    h.wait_idle(&thread).await;
    h.finish().await;
}
