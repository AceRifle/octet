//! Deleting a thread for good (capability `thread_delete`): it stops, its
//! sub-agents' threads go with it, everything Octet kept of it goes (the
//! record, a thread without a project's own folder, and when asked its own
//! copy of the project, never the branch), every window is told, and a
//! later engine does not bring it back.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use octet_core::event::{EventKind, StopReason};
use octet_core::model::{Isolation, ThreadStatus};
use octet_core::proto::Notification;
use octet_engine::NewThread;

const NO_SUCH: &str = "There is no such thread.";

/// A new thread without a project folder, already being followed.
async fn chat(h: &Harness) -> String {
    let new = NewThread { project_dir: PathBuf::new(), ..Default::default() };
    let thread = h.client.start_thread(new).await.unwrap();
    h.client.subscribe(&thread.meta.id, 0).await.unwrap();
    thread.meta.id
}

/// A new thread in `folder`, already being followed.
async fn thread_in(h: &Harness, folder: &Path, isolation: Isolation) -> String {
    let new =
        NewThread { project_dir: folder.to_path_buf(), isolation: Some(isolation), ..Default::default() };
    let thread = h.client.start_thread(new).await.unwrap().meta.id;
    h.client.subscribe(&thread, 0).await.unwrap();
    thread
}

/// Delete, and give the threads the engine said went, in the order said.
async fn delete(h: &mut Harness, thread: &str, worktree: bool) -> Vec<String> {
    h.client.delete_thread(thread, worktree).await.unwrap();
    let mut gone = Vec::new();
    // (Every notice is said before the answer; they wait in the queue.)
    for told in h.notices_for(Duration::from_millis(300)).await {
        if let Notification::ThreadDeleted { thread } = told {
            gone.push(thread);
        }
    }
    gone
}

async fn listed(h: &Harness, thread: &str) -> bool {
    h.client.threads(true).await.unwrap().iter().any(|snapshot| snapshot.meta.id == thread)
}

/// Wait until `done` holds (what is on disk goes just after the answer).
async fn eventually(what: &str, done: impl Fn() -> bool) {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while !done() {
        assert!(tokio::time::Instant::now() < deadline, "{what} never happened");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Everything Octet keeps of a thread on disk is gone.
async fn files_gone(h: &Harness, thread: &str) {
    let record = h.paths.thread_dir(thread);
    let log = h.paths.logs_dir().join(format!("runner-{thread}.log"));
    eventually(&format!("the removal of {thread}'s files"), || !record.exists() && !log.exists()).await;
}

/// The rows the database keeps of a thread: the thread, and the requests
/// remembered with it.
fn rows(h: &Harness, thread: &str) -> (i64, i64) {
    let db = rusqlite::Connection::open(h.paths.db()).unwrap();
    let count = |sql: &str| db.query_row(sql, [thread], |row| row.get::<_, i64>(0)).unwrap();
    (
        count("SELECT COUNT(*) FROM threads WHERE id = ?1"),
        count("SELECT COUNT(*) FROM requests WHERE scope = ?1"),
    )
}

/// The refs Octet keeps in the project for a thread (its checkpoints).
fn checkpoints(h: &Harness, thread: &str) -> Vec<String> {
    let prefix = format!("refs/octet/checkpoints/{thread}/");
    git(&h.project, &["for-each-ref", "--format=%(refname)", "refs/octet/"])
        .lines()
        .filter(|name| name.starts_with(&prefix))
        .map(str::to_string)
        .collect()
}

/// The person's branches and tags, and the copies' branches.
fn branches_and_tags(h: &Harness) -> Vec<String> {
    let listed = git(&h.project, &["for-each-ref", "--format=%(refname)", "refs/heads/", "refs/tags/"]);
    let mut names: Vec<String> = listed.lines().map(str::to_string).collect();
    names.sort();
    names
}

async fn restart(h: &mut Harness) {
    octet_engine::stop_engine(&h.paths, false).await.unwrap();
    h.reconnect().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_idle_thread_is_deleted_for_good() {
    let mut h = Harness::start("delete-idle").await;
    assert!(h.client.can("thread_delete"), "{:?}", h.client.capabilities());
    h.account("claude", "main").await;
    let thread = h.thread().await;
    let other = h.thread().await;
    h.ask(&thread, "remember the heron").await;
    h.ask(&other, "and the kingfisher").await;
    h.wait_idle(&thread).await;
    h.wait_idle(&other).await;
    assert!(h.paths.thread_dir(&thread).is_dir());
    assert_eq!(rows(&h, &thread).0, 1);
    // A thread in a project: nothing of its own to remove but its record.
    assert_eq!(h.client.thread_delete_look(&thread).await.unwrap(), (0, false));

    // The window that follows it is told, once, and nothing more of it.
    assert_eq!(delete(&mut h, &thread, false).await, [thread.as_str()]);
    assert!(!listed(&h, &thread).await);
    files_gone(&h, &thread).await;
    assert_eq!(rows(&h, &thread), (0, 0));
    let later = h.notices_for(Duration::from_millis(500)).await;
    assert!(later.is_empty(), "{later:?}");
    // What is asked of it afterwards is answered as for any thread that
    // does not exist; deleting it again does nothing more.
    let err = h.client.subscribe(&thread, 0).await.unwrap_err().to_string();
    assert_eq!(err, NO_SUCH);
    let err = h.client.send(&thread, "are you there").await.unwrap_err().to_string();
    assert_eq!(err, NO_SUCH);
    let err = h.client.delete_thread(&thread, false).await.unwrap_err().to_string();
    assert_eq!(err, NO_SUCH);
    let err = h.client.thread_delete_look(&thread).await.unwrap_err().to_string();
    assert_eq!(err, NO_SUCH);
    assert!(h.notices_for(Duration::from_millis(300)).await.is_empty());

    // The other thread is as it was.
    let before = h.history(&other).await.len();
    assert_eq!(stop_reason(&h.ask(&other, "still here").await), StopReason::Completed);
    assert!(h.history(&other).await.len() > before);

    // A new engine does not bring it back.
    restart(&mut h).await;
    assert!(!listed(&h, &thread).await);
    assert!(listed(&h, &other).await);
    assert!(!h.paths.thread_dir(&thread).exists());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_working_thread_is_stopped_first() {
    let mut h = Harness::start("delete-working").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    h.client.send(&thread, "[slow] long job").await.unwrap();
    h.until(&thread, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
    assert_eq!(h.snapshot(&thread).await.meta.status, ThreadStatus::Running);

    assert_eq!(delete(&mut h, &thread, false).await, [thread.as_str()]);
    assert!(!listed(&h, &thread).await);
    // Its worker has left: the files go only once it has, and nothing
    // writes them again.
    files_gone(&h, &thread).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(!h.paths.thread_dir(&thread).exists(), "a worker wrote to the deleted thread");
    let said = h.notices_for(Duration::from_millis(300)).await;
    assert!(said.is_empty(), "{said:?}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_goes_with_its_sub_agents() {
    let mut h = Harness::start("delete-family").await;
    h.account("claude", "main").await;
    h.account("codex", "work").await;
    let catalog = h.client.catalog(false).await.unwrap();
    let parent =
        h.client.create_thread(&h.project, catalog[0].default_target(), None, None).await.unwrap().meta.id;
    h.client.subscribe(&parent, 0).await.unwrap();
    let delegated = answer(&h.ask(&parent, "[delegate:code-reviewer:codex] look at this").await);
    assert!(delegated.starts_with("Delegate said:"), "{delegated}");
    h.wait_idle(&parent).await;
    let children: Vec<String> = h
        .client
        .threads(true)
        .await
        .unwrap()
        .into_iter()
        .filter(|snapshot| snapshot.meta.parent.as_deref() == Some(parent.as_str()))
        .map(|snapshot| snapshot.meta.id)
        .collect();
    assert_eq!(children.len(), 1, "{children:?}");
    let child = children[0].clone();
    h.wait_idle(&child).await;
    let other = h.thread().await;

    // Each thread that went is said once, the sub-agent's first.
    assert_eq!(delete(&mut h, &parent, false).await, [child.clone(), parent.clone()]);
    assert!(!listed(&h, &parent).await && !listed(&h, &child).await);
    assert!(listed(&h, &other).await);
    files_gone(&h, &parent).await;
    files_gone(&h, &child).await;
    assert_eq!(rows(&h, &child), (0, 0));
    restart(&mut h).await;
    assert!(!listed(&h, &parent).await && !listed(&h, &child).await);
    h.finish().await;
}

/// A parent, its sub-agent, and that sub-agent's own sub-agent. Octet does
/// not let a sub-agent start one now, so the third is made one by hand in
/// the database, as an earlier version or an import could have left it.
#[tokio::test(flavor = "multi_thread")]
async fn a_thread_goes_with_its_sub_agents_sub_agents() {
    let mut h = Harness::start("delete-grandchild").await;
    h.account("claude", "main").await;
    h.account("codex", "work").await;
    let catalog = h.client.catalog(false).await.unwrap();
    let parent =
        h.client.create_thread(&h.project, catalog[0].default_target(), None, None).await.unwrap().meta.id;
    h.client.subscribe(&parent, 0).await.unwrap();
    h.ask(&parent, "[delegate:code-reviewer:codex] look at this").await;
    h.wait_idle(&parent).await;
    let child = h
        .client
        .threads(true)
        .await
        .unwrap()
        .into_iter()
        .find(|snapshot| snapshot.meta.parent.as_deref() == Some(parent.as_str()))
        .expect("no sub-agent's thread")
        .meta
        .id;
    h.wait_idle(&child).await;
    let grandchild = h.thread().await;
    h.ask(&grandchild, "the sub-agent's sub-agent").await;
    h.wait_idle(&grandchild).await;
    let other = h.thread().await;

    octet_engine::stop_engine(&h.paths, false).await.unwrap();
    {
        let db = rusqlite::Connection::open(h.paths.db()).unwrap();
        let data: String =
            db.query_row("SELECT data FROM threads WHERE id = ?1", [&grandchild], |row| row.get(0)).unwrap();
        let mut snapshot: serde_json::Value = serde_json::from_str(&data).unwrap();
        snapshot["meta"]["parent"] = serde_json::json!(child);
        db.execute("UPDATE threads SET data = ?1 WHERE id = ?2", [snapshot.to_string(), grandchild.clone()])
            .unwrap();
    }
    h.reconnect().await;
    assert_eq!(h.snapshot(&grandchild).await.meta.parent.as_deref(), Some(child.as_str()));
    h.client.subscribe(&parent, 0).await.unwrap();

    // All three go, each said once, every thread after the threads it
    // started: the grandchild, the child, the parent.
    assert_eq!(delete(&mut h, &parent, false).await, [grandchild.clone(), child.clone(), parent.clone()]);
    for thread in [&parent, &child, &grandchild] {
        assert!(!listed(&h, thread).await, "{thread}");
        files_gone(&h, thread).await;
        assert_eq!(rows(&h, thread), (0, 0));
    }
    assert!(listed(&h, &other).await);
    restart(&mut h).await;
    for thread in [&parent, &child, &grandchild] {
        assert!(!listed(&h, thread).await, "{thread}");
    }
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_without_a_project_takes_its_own_folder_and_nothing_else() {
    let mut h = Harness::start("delete-own-folder").await;
    h.account("claude", "main").await;
    let thread = chat(&h).await;
    let folder = h.snapshot(&thread).await.meta.project_dir;
    h.ask(&thread, "[write:notes.txt=just talking]").await;
    h.ask(&thread, "[write:more/deeper.txt=and more]").await;
    h.wait_idle(&thread).await;
    assert!(folder.join("more").join("deeper.txt").is_file());
    // A thread in a project, with a file of the person's in it.
    std::fs::write(h.project.join("mine.txt"), "the person's").unwrap();
    let in_project = h.thread().await;
    h.ask(&in_project, "hello").await;
    h.wait_idle(&in_project).await;

    assert_eq!(h.client.thread_delete_look(&thread).await.unwrap(), (2, false));
    assert_eq!(h.client.thread_delete_look(&in_project).await.unwrap(), (0, false));
    assert_eq!(delete(&mut h, &thread, false).await, [thread.as_str()]);
    files_gone(&h, &thread).await;
    eventually("the removal of its own folder", || !folder.exists()).await;
    assert!(h.paths.chats_dir().is_dir(), "only the thread's own folder goes");

    // A thread in a project: the project's folder and its files stay.
    assert_eq!(delete(&mut h, &in_project, false).await, [in_project.as_str()]);
    files_gone(&h, &in_project).await;
    assert_eq!(std::fs::read_to_string(h.project.join("mine.txt")).unwrap(), "the person's");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_threads_own_copy_goes_only_when_asked_and_when_it_is_its_alone() {
    let mut h = Harness::start("delete-copy").await;
    make_repo(&h.project);
    // The person's own branch and tag.
    git(&h.project, &["branch", "mine"]);
    git(&h.project, &["tag", "v1"]);
    h.account("claude", "main").await;

    // A thread in the project itself: its checkpoints (Octet's own refs)
    // go; no branch or tag is touched.
    let plain = thread_in(&h, &h.project.clone(), Isolation::Folder).await;
    h.ask(&plain, "[write:plain.txt=in the project]").await;
    h.wait_idle(&plain).await;
    assert!(!checkpoints(&h, &plain).is_empty(), "no checkpoint was kept for the test to see go");
    let before = branches_and_tags(&h);
    assert_eq!(delete(&mut h, &plain, false).await, [plain.as_str()]);
    files_gone(&h, &plain).await;
    eventually("the removal of its checkpoints", || checkpoints(&h, &plain).is_empty()).await;
    assert_eq!(branches_and_tags(&h), before);
    assert_eq!(std::fs::read_to_string(h.project.join("plain.txt")).unwrap(), "in the project");

    // Asked to keep its copy: the copy and its branch stay; its checkpoints
    // go all the same.
    let kept = thread_in(&h, &h.project.clone(), Isolation::Copy).await;
    h.ask(&kept, "[write:feature.txt=new work]").await;
    let copy = h.wait_idle(&kept).await.meta.workspace.expect("the thread has no copy of its own");
    assert!(copy.root.is_dir());
    assert!(!checkpoints(&h, &kept).is_empty());
    assert_eq!(h.client.thread_delete_look(&kept).await.unwrap(), (0, true));
    assert_eq!(delete(&mut h, &kept, false).await, [kept.as_str()]);
    files_gone(&h, &kept).await;
    eventually("the removal of its checkpoints", || checkpoints(&h, &kept).is_empty()).await;
    assert_eq!(std::fs::read_to_string(copy.root.join("feature.txt")).unwrap(), "new work");
    assert!(!git(&h.project, &["branch", "--list", &copy.branch]).trim().is_empty());

    // Another thread works in a thread's copy: the copy stays, whatever is
    // asked.
    let shared = thread_in(&h, &h.project.clone(), Isolation::Copy).await;
    h.ask(&shared, "[write:shared.txt=both]").await;
    let shared_copy = h.wait_idle(&shared).await.meta.workspace.unwrap();
    let guest = thread_in(&h, &shared_copy.root, Isolation::Folder).await;
    // (Archived, it still counts.)
    h.client.archive(&guest, true).await.unwrap();
    assert_eq!(h.client.thread_delete_look(&shared).await.unwrap(), (0, false));
    assert_eq!(delete(&mut h, &shared, true).await, [shared.as_str()]);
    files_gone(&h, &shared).await;
    assert!(shared_copy.root.join("shared.txt").is_file());
    assert!(listed(&h, &guest).await);

    // Its alone and asked: the copy goes, forced (what was not committed
    // goes with it), and the branch stays.
    let gone = thread_in(&h, &h.project.clone(), Isolation::Copy).await;
    h.ask(&gone, "[write:uncommitted.txt=lost]").await;
    let gone_copy = h.wait_idle(&gone).await.meta.workspace.unwrap();
    assert_eq!(h.client.thread_delete_look(&gone).await.unwrap(), (0, true));
    assert_eq!(delete(&mut h, &gone, true).await, [gone.as_str()]);
    files_gone(&h, &gone).await;
    eventually("the removal of its copy", || !gone_copy.root.exists()).await;
    assert!(!git(&h.project, &["branch", "--list", &gone_copy.branch]).trim().is_empty(), "the branch stays");
    let copies = git(&h.project, &["worktree", "list", "--porcelain"]);
    assert!(!copies.contains(&gone_copy.root.file_name().unwrap().to_string_lossy().to_string()), "{copies}");
    eventually("the removal of its checkpoints", || checkpoints(&h, &gone).is_empty()).await;
    // The project itself is as it was: the person's branch and tag, and
    // every copy's branch.
    assert!(h.project.join(".git").exists());
    assert!(!h.project.join("uncommitted.txt").exists());
    let left = branches_and_tags(&h);
    for name in ["refs/heads/mine".to_string(), "refs/tags/v1".to_string()]
        .into_iter()
        .chain([&copy, &shared_copy, &gone_copy].map(|copy| format!("refs/heads/{}", copy.branch)))
    {
        assert!(left.contains(&name), "{name} is gone: {left:?}");
    }
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_archived_thread_can_be_deleted() {
    let mut h = Harness::start("delete-archived").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    h.ask(&thread, "put away soon").await;
    h.wait_idle(&thread).await;
    h.client.archive(&thread, true).await.unwrap();
    h.notices_for(Duration::from_millis(300)).await;
    assert_eq!(delete(&mut h, &thread, false).await, [thread.as_str()]);
    assert!(!listed(&h, &thread).await);
    files_gone(&h, &thread).await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deletion_stopped_half_way_is_finished_by_the_next_engine() {
    let mut h = Harness::start("delete-crash").await;
    h.account("claude", "main").await;
    let thread = chat(&h).await;
    h.ask(&thread, "[write:notes.txt=half]").await;
    h.wait_idle(&thread).await;
    let folder = h.snapshot(&thread).await.meta.project_dir;
    octet_engine::stop_engine(&h.paths, false).await.unwrap();

    // As an engine leaves it that stopped right after writing down what is
    // to be removed: the row is still there, the files too.
    {
        let db = rusqlite::Connection::open(h.paths.db()).unwrap();
        let written = serde_json::json!([{ "thread": thread, "own_folder": true }]).to_string();
        db.execute("INSERT INTO settings (key, value) VALUES ('deleted_threads', ?1)", [&written]).unwrap();
    }
    assert_eq!(rows(&h, &thread).0, 1);
    h.reconnect().await;
    assert!(!listed(&h, &thread).await, "a deleted thread came back");
    assert_eq!(rows(&h, &thread).0, 0);
    files_gone(&h, &thread).await;
    eventually("the removal of its own folder", || !folder.exists()).await;
    // What was written down is taken off once it is done.
    let db = rusqlite::Connection::open(h.paths.db()).unwrap();
    let left = || {
        db.query_row("SELECT value FROM settings WHERE key = 'deleted_threads'", [], |row| {
            row.get::<_, String>(0)
        })
        .unwrap_or_default()
    };
    eventually("the list of what is left to remove emptied", || left() == "[]").await;
    h.finish().await;
}
