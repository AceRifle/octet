//! The branch each thread works on and the pull request of that branch
//! (capability `pull_requests`), against the stand-in GitHub CLI
//! (`tests/fake-agent/src/gh.rs`, its folder `fake-gh` in each test's Octet
//! home). The real `gh` is never started: `OCTET_GH_BIN` names the stand-in
//! for every test of this file. The times are shortened: a fresh look after
//! 2 seconds instead of 30, a rest of 5 seconds instead of 15 minutes, and
//! 3 seconds for the GitHub CLI to answer instead of 20.

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::*;
use octet_core::proto::{Notification, PullRequestInfo, PullRequestState, ThreadGit};
use octet_engine::NewThread;

const FRESH: Duration = Duration::from_secs(2);
const REST: Duration = Duration::from_secs(5);
const LOOK: Duration = Duration::from_secs(3);

/// The command the engine asks the GitHub CLI with.
const VIEW: [&str; 4] = ["pr", "view", "--json", "number,url,title,state,isDraft"];

async fn start(name: &str) -> Harness {
    let agent = fake_agent();
    let h = Harness::start_with(
        name,
        &[
            ("OCTET_GH_BIN", agent.to_str().unwrap()),
            ("OCTET_PR_FRESH_SECS", "2"),
            ("OCTET_PR_REST_SECS", "5"),
            ("OCTET_PR_LOOK_SECS", "3"),
        ],
    )
    .await;
    std::fs::create_dir_all(gh_folder(&h)).unwrap();
    h
}

fn gh_folder(h: &Harness) -> PathBuf {
    h.paths.root().join("fake-gh")
}

/// Every `gh pr view` the stand-in was asked, in order.
fn views(h: &Harness) -> Vec<serde_json::Value> {
    std::fs::read_to_string(gh_folder(h).join("views.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

/// What the stand-in answers `gh pr view` with from now on.
fn answers(h: &Harness, number: u64, state: &str, draft: bool) {
    let json = serde_json::json!({
        "isDraft": draft, "number": number, "state": state,
        "title": format!("Pull request {number}"),
        "url": format!("https://github.com/octet-test/project/pull/{number}"),
    });
    std::fs::write(gh_folder(h).join("pr-view.json"), json.to_string()).unwrap();
}

fn pull_request(number: u64, state: PullRequestState) -> PullRequestInfo {
    PullRequestInfo {
        number,
        url: format!("https://github.com/octet-test/project/pull/{number}"),
        title: format!("Pull request {number}"),
        state,
    }
}

fn cue(h: &Harness, name: &str, on: bool) {
    let file = gh_folder(h).join(name);
    if on {
        std::fs::write(file, "").unwrap();
    } else {
        let _ = std::fs::remove_file(file);
    }
}

/// A bare repository beside the test's project, as its `origin`.
fn add_remote(h: &Harness, project: &Path) -> PathBuf {
    let name = format!("remote-{}.git", project.file_name().unwrap().to_string_lossy());
    let remote = h.scratch().join(name);
    std::fs::create_dir_all(&remote).unwrap();
    git(&remote, &["init", "--quiet", "--bare"]);
    git(project, &["remote", "add", "origin", &remote.to_string_lossy()]);
    remote
}

/// A thread working in `project` itself.
async fn thread_in(h: &Harness, project: &Path) -> String {
    h.client.create_thread(project, None, None, None).await.unwrap().meta.id
}

/// What the engine knows of `thread` now.
async fn known(h: &Harness, thread: &str) -> ThreadGit {
    let found = h.client.pull_requests(&[thread], false).await.unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    found.into_iter().next().unwrap()
}

/// The first `ThreadGit` told for `thread` that `wanted` accepts.
async fn told(h: &mut Harness, thread: &str, wanted: impl Fn(&ThreadGit) -> bool) -> ThreadGit {
    let notice = h
        .notice(
            |notice| matches!(notice, Notification::ThreadGit(git) if git.thread == thread && wanted(git)),
        )
        .await;
    let Notification::ThreadGit(git) = notice else { unreachable!() };
    git
}

fn same_folder(a: &str, b: &Path) -> bool {
    std::fs::canonicalize(a).ok() == std::fs::canonicalize(b).ok()
}

/// Wait until `ready` holds, `PATIENCE` at most.
async fn wait_until(what: &str, ready: impl Fn() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !ready() {
        assert!(Instant::now() < deadline, "waited in vain for {what}");
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

/// Every file under `dir`, read as text.
fn files_under(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else { return found };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(files_under(&path));
        } else if let Ok(bytes) = std::fs::read(&path) {
            found.push((path, String::from_utf8_lossy(&bytes).into_owned()));
        }
    }
    found
}

#[tokio::test(flavor = "multi_thread")]
async fn a_threads_pull_request_is_found_in_each_state_and_told_to_every_window() {
    let mut h = start("pr-states").await;
    make_repo(&h.project);
    add_remote(&h, &h.project.clone());
    git(&h.project, &["checkout", "--quiet", "-b", "feature/login"]);
    let thread = thread_in(&h, &h.project.clone()).await;
    answers(&h, 12, "OPEN", false);
    // Another window, which never asks, is told as well.
    let (_other, mut other_told) = octet_engine::connect(&h.paths).await.unwrap();

    // Answered at once, from what is known: nothing yet.
    let first = h.client.pull_requests(&[&thread, "not-a-thread"], false).await.unwrap();
    assert_eq!(first, [ThreadGit { thread: thread.clone(), ..Default::default() }]);
    let found = told(&mut h, &thread, |git| git.pull_request.is_some()).await;
    assert_eq!(found.branch.as_deref(), Some("feature/login"));
    assert_eq!(found.pull_request, Some(pull_request(12, PullRequestState::Open)));
    let deadline = Instant::now() + PATIENCE;
    loop {
        let notice = tokio::time::timeout_at(deadline.into(), other_told.recv())
            .await
            .expect("the other window was never told")
            .expect("the engine went away");
        if matches!(&notice, Notification::ThreadGit(git) if git.pull_request.is_some()) {
            break;
        }
    }
    // The GitHub CLI was asked once, in the thread's folder, as agreed.
    let asked = views(&h);
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(asked[0]["args"], serde_json::json!(VIEW));
    assert!(same_folder(asked[0]["cwd"].as_str().unwrap(), &h.project), "{asked:?}");
    assert_eq!(asked[0]["no_update_notifier"], true);

    // Asked again, the answer is what is known; nothing is looked for again
    // so soon, not even when asked to be fresh.
    assert_eq!(known(&h, &thread).await, found);
    assert_eq!(h.client.pull_requests(&[&thread], true).await.unwrap(), std::slice::from_ref(&found));
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(views(&h).len(), 1, "looked again within the fresh time");

    // Every state, each found by a fresh request once the answer is older.
    for (number, state, draft, expected) in [
        (12, "OPEN", true, PullRequestState::Draft),
        (12, "MERGED", false, PullRequestState::Merged),
        (13, "CLOSED", false, PullRequestState::Closed),
        (14, "SOMETHING_NEW", false, PullRequestState::Other),
    ] {
        answers(&h, number, state, draft);
        tokio::time::sleep(FRESH + Duration::from_millis(200)).await;
        h.client.pull_requests(&[&thread], true).await.unwrap();
        let found =
            told(&mut h, &thread, |git| git.pull_request.as_ref().is_some_and(|pr| pr.state == expected))
                .await;
        assert_eq!(found.pull_request.unwrap().number, number);
    }
    // An older answer is kept for a request that is not fresh.
    std::fs::remove_file(gh_folder(&h).join("pr-view.json")).unwrap();
    tokio::time::sleep(FRESH + Duration::from_millis(200)).await;
    let before = views(&h).len();
    h.client.pull_requests(&[&thread], false).await.unwrap();
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(views(&h).len(), before, "a request that is not fresh looked again within five minutes");
    // No pull request any more: the branch stays, the pull request goes.
    h.client.pull_requests(&[&thread], true).await.unwrap();
    let none = told(&mut h, &thread, |git| git.pull_request.is_none()).await;
    assert_eq!(none.branch.as_deref(), Some("feature/login"));

    // None of it is written anywhere in Octet's home: not in the thread's
    // log, the database or the engine's log.
    assert!(h.history(&thread).await.is_empty());
    for (file, text) in files_under(h.paths.root()) {
        if file.starts_with(gh_folder(&h)) {
            continue;
        }
        assert!(
            !text.contains("octet-test/project/pull") && !text.contains("Pull request 1"),
            "{} holds what was found",
            file.display()
        );
    }
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_looked_for_where_no_pull_request_can_be() {
    let mut h = start("pr-none").await;
    let folder = |name: &str| {
        let dir = h.scratch().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    };
    // The remote's default branch, when the remote does not say which: main.
    let on_main = folder("on-main");
    make_repo(&on_main);
    add_remote(&h, &on_main);
    // The remote says its default branch is `trunk`.
    let on_trunk = folder("on-trunk");
    make_repo(&on_trunk);
    add_remote(&h, &on_trunk);
    git(&on_trunk, &["push", "--quiet", "origin", "main:trunk"]);
    git(&on_trunk, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/trunk"]);
    git(&on_trunk, &["checkout", "--quiet", "-b", "trunk"]);
    // No remote at all.
    let no_remote = folder("no-remote");
    make_repo(&no_remote);
    git(&no_remote, &["checkout", "--quiet", "-b", "feature"]);
    // Not on a branch, and not in git.
    let detached = folder("detached");
    make_repo(&detached);
    git(&detached, &["checkout", "--quiet", "--detach"]);
    let outside = folder("outside");

    let mut threads = Vec::new();
    for dir in [&on_main, &on_trunk, &no_remote, &detached, &outside] {
        threads.push(thread_in(&h, dir).await);
    }
    let chat = h
        .client
        .start_thread(NewThread { project_dir: PathBuf::new(), ..Default::default() })
        .await
        .unwrap()
        .meta
        .id;
    threads.push(chat.clone());
    answers(&h, 3, "OPEN", false);
    let asked: Vec<&str> = threads.iter().map(String::as_str).collect();
    let first = h.client.pull_requests(&asked, true).await.unwrap();
    assert_eq!(first.len(), 6, "{first:?}");
    for (thread, branch) in [(&threads[0], "main"), (&threads[1], "trunk"), (&threads[2], "feature")] {
        told(&mut h, thread, |git| git.branch.as_deref() == Some(branch)).await;
    }
    for (thread, git) in threads.iter().zip(h.client.pull_requests(&asked, true).await.unwrap()) {
        assert_eq!(&git.thread, thread);
        assert_eq!(git.pull_request, None, "{git:?}");
    }
    for thread in [&threads[3], &threads[4], &chat] {
        assert_eq!(known(&h, thread).await, ThreadGit { thread: thread.clone(), ..Default::default() });
    }
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(views(&h).is_empty(), "the GitHub CLI was asked: {:?}", views(&h));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn threads_on_one_branch_share_one_look_and_a_copy_has_its_own() {
    let mut h = start("pr-shared").await;
    make_repo(&h.project);
    add_remote(&h, &h.project.clone());
    git(&h.project, &["checkout", "--quiet", "-b", "feature"]);
    h.account("claude", "main").await;
    let (one, two) = (h.thread().await, h.thread().await);
    answers(&h, 5, "OPEN", false);

    // Two threads in the project folder: one look, one answer for both.
    h.client.pull_requests(&[&one, &two], false).await.unwrap();
    // (Both are told at the same moment, in either order.)
    h.notice(|notice| matches!(notice, Notification::ThreadGit(git) if git.pull_request.is_some())).await;
    for thread in [&one, &two] {
        let found = known(&h, thread).await;
        assert_eq!(found.branch.as_deref(), Some("feature"));
        assert_eq!(found.pull_request, Some(pull_request(5, PullRequestState::Open)));
    }
    assert_eq!(views(&h).len(), 1, "{:?}", views(&h));
    // Asked for one after the other, when a look is due: still one.
    tokio::time::sleep(FRESH + Duration::from_millis(200)).await;
    let (first, second) = ([one.as_str()], [two.as_str()]);
    let (a, b) = tokio::join!(h.client.pull_requests(&first, true), h.client.pull_requests(&second, true));
    a.unwrap();
    b.unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(views(&h).len(), 2, "{:?}", views(&h));

    // A thread that gets a copy of its own works on the copy's branch: it
    // is told so without asking again, and looked for in the copy.
    let new = NewThread {
        project_dir: h.project.clone(),
        isolation: Some(octet_core::model::Isolation::Copy),
        ..Default::default()
    };
    let copied = h.client.start_thread(new).await.unwrap().meta.id;
    h.client.subscribe(&copied, 0).await.unwrap();
    h.client.pull_requests(&[&copied], false).await.unwrap();
    told(&mut h, &copied, |git| git.branch.as_deref() == Some("feature")).await;
    answers(&h, 6, "OPEN", true);
    h.client.send(&copied, "[write:copy.txt=in the copy]").await.unwrap();
    let found = told(&mut h, &copied, |git| {
        git.branch.as_deref().is_some_and(|branch| branch.starts_with("octet/")) && git.pull_request.is_some()
    })
    .await;
    h.turn(&copied).await;
    let copy = h.wait_idle(&copied).await.meta.workspace.expect("the thread has no copy");
    assert_eq!(found.branch.as_deref(), Some(copy.branch.as_str()));
    assert_eq!(found.pull_request, Some(pull_request(6, PullRequestState::Draft)));
    let last = views(&h).pop().unwrap();
    assert!(same_folder(last["cwd"].as_str().unwrap(), &copy.path), "{last}");
    // The two in the project folder are where they were.
    assert_eq!(known(&h, &one).await.pull_request, Some(pull_request(5, PullRequestState::Open)));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_github_cli_nobody_is_signed_in_to_is_left_alone_for_a_while() {
    let mut h = start("pr-signed-out").await;
    make_repo(&h.project);
    add_remote(&h, &h.project.clone());
    git(&h.project, &["checkout", "--quiet", "-b", "feature"]);
    let thread = thread_in(&h, &h.project.clone()).await;
    cue(&h, "pr-view-signed-out", true);

    h.client.pull_requests(&[&thread], true).await.unwrap();
    told(&mut h, &thread, |git| git.branch.is_some()).await;
    let log = h.paths.logs_dir().join("engine.log");
    let rests = || {
        std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .filter(|line| line.contains("says nobody is signed in"))
            .count()
    };
    wait_until("the engine to say why it rests", || rests() == 1).await;
    let rested_at = Instant::now();
    assert_eq!(views(&h).len(), 1);

    // Signed in meanwhile: nothing is looked for until the rest is over,
    // and it was said once.
    cue(&h, "pr-view-signed-out", false);
    answers(&h, 8, "OPEN", false);
    tokio::time::sleep(FRESH + Duration::from_millis(200)).await;
    h.client.pull_requests(&[&thread], true).await.unwrap();
    h.client.pull_requests(&[&thread], false).await.unwrap();
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(views(&h).len(), 1, "looked while resting");
    tokio::time::sleep(
        (rested_at + REST + Duration::from_millis(300)).saturating_duration_since(Instant::now()),
    )
    .await;
    h.client.pull_requests(&[&thread], true).await.unwrap();
    let found = told(&mut h, &thread, |git| git.pull_request.is_some()).await;
    assert_eq!(found.pull_request.unwrap().number, 8);
    assert_eq!(rests(), 1);
    // Nothing the GitHub CLI said is in the log.
    let said = std::fs::read_to_string(&log).unwrap();
    assert!(!said.contains("gh auth login") && !said.contains("GH_TOKEN"), "{said}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_github_cli_that_does_not_answer_is_stopped_with_what_it_started() {
    let mut h = start("pr-hang").await;
    make_repo(&h.project);
    add_remote(&h, &h.project.clone());
    git(&h.project, &["checkout", "--quiet", "-b", "feature"]);
    let thread = thread_in(&h, &h.project.clone()).await;
    cue(&h, "pr-view-hang", true);

    let asked_at = Instant::now();
    h.client.pull_requests(&[&thread], false).await.unwrap();
    told(&mut h, &thread, |git| git.branch.is_some()).await;
    let pid = |name: &str| {
        std::fs::read_to_string(gh_folder(&h).join(name))
            .ok()
            .and_then(|text| text.trim().parse::<u32>().ok())
    };
    wait_until("the stand-in and its own program to start", || {
        pid("hang.pid").is_some() && pid("hang-child.pid").is_some()
    })
    .await;
    // Each was running when it wrote its number down.
    let seen = |name: &str| {
        let written = std::fs::metadata(gh_folder(&h).join(name)).unwrap().modified().unwrap();
        common::process::Seen::new(pid(name).unwrap(), written)
    };
    let (parent, child) = (seen("hang.pid"), seen("hang-child.pid"));
    // The engine is not held up meanwhile.
    let answered_at = Instant::now();
    assert_eq!(known(&h, &thread).await.branch.as_deref(), Some("feature"));
    assert!(answered_at.elapsed() < Duration::from_secs(5));
    wait_until("both to be stopped", || !parent.runs() && !child.runs()).await;
    let took = asked_at.elapsed();
    assert!(took >= LOOK - Duration::from_millis(500) && took < LOOK + Duration::from_secs(20), "{took:?}");
    assert_eq!(known(&h, &thread).await.pull_request, None);

    // A look that could not tell is tried again after the fresh time, by an
    // ordinary request too (not only after five minutes), and goes through.
    cue(&h, "pr-view-hang", false);
    answers(&h, 9, "OPEN", false);
    tokio::time::sleep(FRESH + Duration::from_millis(200)).await;
    h.client.pull_requests(&[&thread], false).await.unwrap();
    assert_eq!(told(&mut h, &thread, |git| git.pull_request.is_some()).await.pull_request.unwrap().number, 9);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_look_that_cannot_tell_keeps_what_was_known_and_tells_nobody() {
    let mut h = start("pr-unknown").await;
    make_repo(&h.project);
    add_remote(&h, &h.project.clone());
    git(&h.project, &["checkout", "--quiet", "-b", "feature"]);
    let thread = thread_in(&h, &h.project.clone()).await;
    answers(&h, 30, "OPEN", false);
    h.client.pull_requests(&[&thread], false).await.unwrap();
    told(&mut h, &thread, |git| git.pull_request.is_some()).await;
    let open = Some(pull_request(30, PullRequestState::Open));

    // Nothing about the thread is told after a look that could not tell.
    let quiet = |told: Vec<Notification>| {
        let about: Vec<_> = told
            .into_iter()
            .filter(|notice| matches!(notice, Notification::ThreadGit(git) if git.thread == thread))
            .collect();
        assert!(about.is_empty(), "told {about:?}");
    };

    // The network is down (a fresh request), then the GitHub CLI prints
    // something that is not what was asked for (an ordinary request, after
    // the fresh time): the open pull request stays.
    for (looks, cue_name, fresh) in [(2, "pr-view-network", true), (3, "pr-view-garbled", false)] {
        cue(&h, cue_name, true);
        tokio::time::sleep(FRESH + Duration::from_millis(200)).await;
        h.client.pull_requests(&[&thread], fresh).await.unwrap();
        wait_until("the look", || views(&h).len() == looks).await;
        quiet(h.notices_for(Duration::from_millis(800)).await);
        assert_eq!(known(&h, &thread).await.pull_request, open, "after {cue_name}");
        cue(&h, cue_name, false);
    }

    // It does not answer in time: stopped, and the pull request stays.
    cue(&h, "pr-view-hang", true);
    tokio::time::sleep(FRESH + Duration::from_millis(200)).await;
    h.client.pull_requests(&[&thread], true).await.unwrap();
    let pid = |name: &str| {
        std::fs::read_to_string(gh_folder(&h).join(name))
            .ok()
            .and_then(|text| text.trim().parse::<u32>().ok())
    };
    wait_until("the stand-in to start", || pid("hang.pid").is_some()).await;
    let written = std::fs::metadata(gh_folder(&h).join("hang.pid")).unwrap().modified().unwrap();
    let hung = common::process::Seen::new(pid("hang.pid").unwrap(), written);
    wait_until("it to be stopped", || !hung.runs()).await;
    quiet(h.notices_for(Duration::from_millis(800)).await);
    assert_eq!(known(&h, &thread).await.pull_request, open);
    cue(&h, "pr-view-hang", false);
    // Nothing of it is in the engine's log: no rest was taken.
    let log = std::fs::read_to_string(h.paths.logs_dir().join("engine.log")).unwrap_or_default();
    assert!(!log.contains("GitHub CLI"), "{log}");

    // An answer again, after the fresh time: told as usual.
    answers(&h, 30, "CLOSED", false);
    tokio::time::sleep(FRESH + Duration::from_millis(200)).await;
    h.client.pull_requests(&[&thread], false).await.unwrap();
    let closed = told(&mut h, &thread, |git| git.pull_request.is_some()).await;
    assert_eq!(closed.pull_request, Some(pull_request(30, PullRequestState::Closed)));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn octets_own_push_and_pull_request_look_again_at_once() {
    let mut h = start("pr-actions").await;
    make_repo(&h.project);
    add_remote(&h, &h.project.clone());
    git(&h.project, &["checkout", "--quiet", "-b", "feature"]);
    let thread = thread_in(&h, &h.project.clone()).await;

    h.client.pull_requests(&[&thread], false).await.unwrap();
    told(&mut h, &thread, |git| git.branch.is_some()).await;
    wait_until("the first look", || views(&h).len() == 1).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(known(&h, &thread).await.pull_request, None);

    // Pushed by Octet: looked for again, without anyone asking.
    answers(&h, 21, "OPEN", true);
    assert_eq!(h.client.push(&thread).await.unwrap(), "Pushed the branch feature.");
    let found = told(&mut h, &thread, |git| git.pull_request.is_some()).await;
    assert_eq!(found.pull_request, Some(pull_request(21, PullRequestState::Draft)));
    assert_eq!(views(&h).len(), 2);

    // The GitHub CLI says nobody is signed in: Octet rests ...
    cue(&h, "pr-view-signed-out", true);
    tokio::time::sleep(FRESH + Duration::from_millis(200)).await;
    h.client.pull_requests(&[&thread], true).await.unwrap();
    wait_until("the third look", || views(&h).len() == 3).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    // ... until Octet itself opens a pull request with it: it works, so the
    // pull request is looked for at once.
    cue(&h, "pr-view-signed-out", false);
    answers(&h, 22, "OPEN", false);
    let opened = h.client.pull_request(&thread, "").await.unwrap();
    assert_eq!(opened, "Pull request opened: https://github.com/octet-test/project/pull/7");
    let found =
        told(&mut h, &thread, |git| git.pull_request.as_ref().is_some_and(|pr| pr.number == 22)).await;
    assert_eq!(found.pull_request.unwrap().state, PullRequestState::Open);
    assert_eq!(views(&h).len(), 4);
    h.finish().await;
}
