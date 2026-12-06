//! The projects the engine keeps (capability `project_pages`): the list
//! holds each project's folder once and says whether it is still there, a
//! project can be named and pinned, and removing one deletes its threads as
//! deleting a thread does, never a file in its folder, and is finished by
//! the next engine when one stopped half-way.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use octet_core::event::EventKind;
use octet_core::model::Isolation;
use octet_core::proto::{Notification, ProjectInfo};
use octet_engine::NewThread;

const BEING_REMOVED: &str = "This project is being removed.";

/// A new thread in `folder`, already being followed (no message yet, so no
/// worker holds the folder).
async fn thread_in(h: &Harness, folder: &Path, isolation: Option<Isolation>) -> String {
    let new = NewThread { project_dir: folder.to_path_buf(), isolation, ..Default::default() };
    let thread = h.client.start_thread(new).await.unwrap().meta.id;
    h.client.subscribe(&thread, 0).await.unwrap();
    thread
}

/// A folder beside the test's project, made now.
fn folder(h: &Harness, name: &str) -> PathBuf {
    let dir = h.project.parent().unwrap().join(name);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The folder a thread works for, as the engine wrote it.
async fn dir_of(h: &Harness, thread: &str) -> PathBuf {
    h.snapshot(thread).await.meta.project_dir
}

fn find<'a>(list: &'a [ProjectInfo], dir: &Path) -> Option<&'a ProjectInfo> {
    list.iter().find(|project| project.dir == dir)
}

async fn listed(h: &Harness, thread: &str) -> bool {
    h.client.threads(true).await.unwrap().iter().any(|snapshot| snapshot.meta.id == thread)
}

/// What the engine said of the projects to this window lately.
async fn told_projects(h: &mut Harness) -> Vec<Vec<ProjectInfo>> {
    h.notices_for(Duration::from_millis(400))
        .await
        .into_iter()
        .filter_map(|told| match told {
            Notification::Projects(list) => Some(list),
            _ => None,
        })
        .collect()
}

async fn eventually(what: &str, done: impl Fn() -> bool) {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while !done() {
        assert!(tokio::time::Instant::now() < deadline, "{what} never happened");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn restart(h: &mut Harness) {
    octet_engine::stop_engine(&h.paths, false).await.unwrap();
    h.reconnect().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_list_holds_each_projects_folder_once() {
    let mut h = Harness::start("project-list").await;
    assert!(h.client.can("project_pages"), "{:?}", h.client.capabilities());
    make_repo(&h.project);
    h.account("claude", "main").await;
    // Two threads in the project, and one with a copy of its own.
    let first = h.thread().await;
    h.thread().await;
    let copied = thread_in(&h, &h.project.clone(), Some(Isolation::Copy)).await;
    h.ask(&copied, "[write:feature.txt=new work]").await;
    let copy = h.wait_idle(&copied).await.meta.workspace.expect("the thread has no copy of its own");
    // A thread working in that copy, and a thread without a project: their
    // folders are Octet's own, never projects.
    thread_in(&h, &copy.root, Some(Isolation::Folder)).await;
    let chat = h.client.start_thread(NewThread { project_dir: PathBuf::new(), ..Default::default() }).await;
    let chat_folder = chat.unwrap().meta.project_dir;
    // Another project, and a folder recorded that is not there.
    let other = folder(&h, "other");
    let in_other = thread_in(&h, &other, None).await;
    let recorded = h.project.parent().unwrap().join("recorded");
    h.client.project_set(&recorded, None, None).await.unwrap();

    let project = dir_of(&h, &first).await;
    let other = dir_of(&h, &in_other).await;
    let list = h.client.project_list().await.unwrap();
    let dirs: Vec<&Path> = list.iter().map(|project| project.dir.as_path()).collect();
    assert_eq!(dirs, [other.as_path(), project.as_path(), recorded.as_path()], "{list:?}");
    assert!(find(&list, &copy.root).is_none() && find(&list, &chat_folder).is_none());
    assert!(find(&list, &project).unwrap().exists && find(&list, &other).unwrap().exists);
    assert!(!find(&list, &recorded).unwrap().exists);
    assert!(list.iter().all(|project| project.name.is_none() && !project.pinned));

    // A folder that was deleted is listed as not there.
    std::fs::remove_dir_all(&other).unwrap();
    let list = h.client.project_list().await.unwrap();
    assert!(!find(&list, &other).unwrap().exists, "{list:?}");
    assert!(find(&list, &project).unwrap().exists);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_is_named_and_pinned() {
    let mut h = Harness::start("project-set").await;
    h.account("claude", "main").await;
    let project = dir_of(&h, &h.thread().await).await;
    let other = folder(&h, "other");
    let other = dir_of(&h, &thread_in(&h, &other, None).await).await;
    // A window that never asks for the projects (as one from before).
    let (_older, mut older_told) = octet_engine::connect(&h.paths).await.unwrap();
    h.client.project_list().await.unwrap();

    let list = h.client.project_set(&project, Some("  My site  "), None).await.unwrap();
    assert_eq!(find(&list, &project).unwrap().name.as_deref(), Some("My site"));
    assert_eq!(told_projects(&mut h).await, std::slice::from_ref(&list), "the window that asked is told");
    // The way the path is written does not matter: a separator at the end.
    let mut with_end = project.clone().into_os_string();
    with_end.push(std::path::MAIN_SEPARATOR_STR);
    let list = h.client.project_set(Path::new(&with_end), None, Some(true)).await.unwrap();
    assert_eq!(list.len(), 2, "{list:?}");
    assert_eq!(list[0].dir, project);
    assert!(list[0].pinned && list[0].name.as_deref() == Some("My site"), "a field left out stays");
    // Pinned first, then by name: `other` comes first once it is pinned
    // and the project is not.
    h.client.project_set(&other, None, Some(true)).await.unwrap();
    let list = h.client.project_set(&project, None, Some(false)).await.unwrap();
    assert_eq!((list[0].dir.as_path(), list[1].dir.as_path()), (other.as_path(), project.as_path()));
    h.notices_for(Duration::from_millis(300)).await;

    // A name of 80 characters is kept; one more is refused.
    let longest = "x".repeat(80);
    let list = h.client.project_set(&project, Some(&longest), None).await.unwrap();
    assert_eq!(find(&list, &project).unwrap().name.as_deref(), Some(longest.as_str()));
    let err = h.client.project_set(&project, Some(&format!("{longest}y")), None).await.unwrap_err();
    assert_eq!(err.to_string(), "A project's name can be at most 80 characters.");
    // Only spaces take the person's name away.
    let list = h.client.project_set(&project, Some("   "), None).await.unwrap();
    assert_eq!(find(&list, &project).unwrap().name, None);
    h.notices_for(Duration::from_millis(300)).await;
    // The same again changes nothing, and nobody is told.
    h.client.project_set(&project, Some(""), Some(false)).await.unwrap();
    assert!(told_projects(&mut h).await.is_empty());

    // A path that is not a full one, and Octet's own folders, are refused.
    let err = h.client.project_set(Path::new("relative/folder"), Some("x"), None).await.unwrap_err();
    assert_eq!(err.to_string(), "That is not a folder's full path.");
    let err = h.client.project_remove(Path::new("relative")).await.unwrap_err();
    assert_eq!(err.to_string(), "That is not a folder's full path.");
    let own = h.paths.worktrees_dir().join("some-thread");
    let err = h.client.project_set(&own, None, Some(true)).await.unwrap_err();
    assert_eq!(err.to_string(), "That folder is one of Octet's own, not a project.");

    // The window that never asked was told nothing of the projects.
    let mut older = Vec::new();
    while let Ok(Some(told)) = tokio::time::timeout(Duration::from_millis(300), older_told.recv()).await {
        older.push(told);
    }
    assert!(!older.iter().any(|told| matches!(told, Notification::Projects(_))), "{older:?}");

    // A new engine keeps the names and pins.
    h.client.project_set(&other, Some("Other"), None).await.unwrap();
    restart(&mut h).await;
    let list = h.client.project_list().await.unwrap();
    let kept = find(&list, &other).unwrap();
    assert_eq!((kept.name.as_deref(), kept.pinned), (Some("Other"), true));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn removing_a_project_deletes_its_threads_and_never_its_files() {
    let mut h = Harness::start("project-remove").await;
    h.account("claude", "main").await;
    h.account("codex", "work").await;
    std::fs::write(h.project.join("mine.txt"), "the person's").unwrap();
    std::fs::create_dir_all(h.project.join("deeper")).unwrap();
    std::fs::write(h.project.join("deeper").join("notes.md"), "kept").unwrap();
    // A thread with a sub-agent, an archived thread, and a thread of
    // another project.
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
    let archived = h.thread().await;
    h.ask(&archived, "put away").await;
    h.wait_idle(&archived).await;
    h.client.archive(&archived, true).await.unwrap();
    let other = folder(&h, "other");
    let elsewhere = thread_in(&h, &other, None).await;
    let project = dir_of(&h, &parent).await;
    h.client.project_set(&project, Some("Site"), Some(true)).await.unwrap();
    h.notices_for(Duration::from_millis(300)).await;

    let list = h.client.project_remove(&project).await.unwrap();
    assert!(find(&list, &project).is_none(), "{list:?}");
    assert!(find(&list, &dir_of(&h, &elsewhere).await).is_some());
    let told = h.notices_for(Duration::from_millis(400)).await;
    let mut gone: Vec<&str> = told
        .iter()
        .filter_map(|told| match told {
            Notification::ThreadDeleted { thread } => Some(thread.as_str()),
            _ => None,
        })
        .collect();
    gone.sort();
    let mut expected = vec![parent.as_str(), child.as_str(), archived.as_str()];
    expected.sort();
    assert_eq!(gone, expected, "{told:?}");
    assert!(told_matches(&told, &list), "{told:?}");
    for thread in [&parent, &child, &archived] {
        assert!(!listed(&h, thread).await, "{thread}");
    }
    assert!(listed(&h, &elsewhere).await);
    // Every file in the project's folder is still there.
    assert_eq!(std::fs::read_to_string(h.project.join("mine.txt")).unwrap(), "the person's");
    assert_eq!(std::fs::read_to_string(h.project.join("deeper").join("notes.md")).unwrap(), "kept");
    let record = h.paths.thread_dir(&parent);
    eventually("the removal of the threads' records", || !record.exists()).await;

    // Removing it again finds nothing to remove; a new engine does not
    // bring anything back.
    assert_eq!(h.client.project_remove(&project).await.unwrap(), list);
    restart(&mut h).await;
    let list = h.client.project_list().await.unwrap();
    assert!(find(&list, &project).is_none(), "{list:?}");
    for thread in [&parent, &child, &archived] {
        assert!(!listed(&h, thread).await, "{thread}");
    }
    assert!(h.project.join("mine.txt").is_file());
    h.finish().await;
}

/// Whether the window was told this list (`Notification` is compared by
/// the JSON it is written as).
fn told_matches(told: &[Notification], list: &[ProjectInfo]) -> bool {
    let wanted = serde_json::to_value(Notification::Projects(list.to_vec())).unwrap();
    told.iter().any(|told| serde_json::to_value(told).unwrap() == wanted)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_whose_folder_is_gone_is_removed() {
    let h = Harness::start("project-gone").await;
    h.account("claude", "main").await;
    let gone_folder = folder(&h, "gone");
    let thread = thread_in(&h, &gone_folder, None).await;
    let dir = dir_of(&h, &thread).await;
    h.client.project_set(&dir, Some("Old work"), None).await.unwrap();
    std::fs::remove_dir_all(&gone_folder).unwrap();
    let list = h.client.project_list().await.unwrap();
    assert!(!find(&list, &dir).unwrap().exists);
    // A new thread there is refused, as before, with a sentence.
    let err = h.client.create_thread(&gone_folder, None, None, None).await.unwrap_err().to_string();
    assert!(err.starts_with("The folder ") && err.ends_with(" does not exist."), "{err}");

    let list = h.client.project_remove(&dir).await.unwrap();
    assert!(find(&list, &dir).is_none(), "{list:?}");
    assert!(!listed(&h, &thread).await);
    assert!(!gone_folder.exists(), "nothing was made where the folder was");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn while_a_project_is_removed_nothing_new_starts_in_it() {
    let mut h = Harness::start("project-removing").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    h.client.send(&thread, "[slow] long job").await.unwrap();
    h.until(&thread, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
    let project = dir_of(&h, &thread).await;

    // Sent one after the other: the first waits for the working thread to
    // stop, and meanwhile the others are refused.
    let (first, again, new) = tokio::join!(
        h.client.project_remove(&project),
        h.client.project_remove(&project),
        h.client.create_thread(&project, None, None, None),
    );
    assert!(find(&first.unwrap(), &project).is_none());
    assert_eq!(again.unwrap_err().to_string(), BEING_REMOVED);
    assert_eq!(new.unwrap_err().to_string(), BEING_REMOVED);
    assert!(!listed(&h, &thread).await);
    // Once it is over, the folder can be a project again.
    let fresh = h.client.create_thread(&project, None, None, None).await.unwrap();
    assert_eq!(fresh.meta.project_dir, project);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removal_stopped_half_way_is_finished_by_the_next_engine() {
    let mut h = Harness::start("project-remove-crash").await;
    h.account("claude", "main").await;
    std::fs::write(h.project.join("mine.txt"), "the person's").unwrap();
    let written_down = h.thread().await;
    h.ask(&written_down, "first").await;
    h.wait_idle(&written_down).await;
    let left = h.thread().await;
    h.ask(&left, "second").await;
    h.wait_idle(&left).await;
    let other = folder(&h, "other");
    let elsewhere = thread_in(&h, &other, None).await;
    let project = dir_of(&h, &left).await;
    octet_engine::stop_engine(&h.paths, false).await.unwrap();

    // As an engine leaves it that stopped after writing the removal down
    // and one thread's deletion, before the other's.
    {
        let db = rusqlite::Connection::open(h.paths.db()).unwrap();
        let removing = serde_json::json!([{ "dir": project, "name": "Site", "removing": true }]).to_string();
        db.execute("INSERT OR REPLACE INTO settings (key, value) VALUES ('projects', ?1)", [&removing])
            .unwrap();
        let deleted = serde_json::json!([{ "thread": written_down }]).to_string();
        db.execute("INSERT OR REPLACE INTO settings (key, value) VALUES ('deleted_threads', ?1)", [&deleted])
            .unwrap();
    }
    h.reconnect().await;
    assert!(!listed(&h, &written_down).await, "a deleted thread came back");
    // A new thread there is refused while the removal is finished.
    let err = h.client.create_thread(&project, None, None, None).await.unwrap_err().to_string();
    assert_eq!(err, BEING_REMOVED);
    // The thread that was left goes once the workers had their chance to
    // find the new engine; then the project is forgotten.
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while listed(&h, &left).await {
        assert!(tokio::time::Instant::now() < deadline, "the thread that was left was never removed");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let list = h.client.project_list().await.unwrap();
    assert!(find(&list, &project).is_none(), "{list:?}");
    assert!(listed(&h, &elsewhere).await);
    assert_eq!(std::fs::read_to_string(h.project.join("mine.txt")).unwrap(), "the person's");
    let db = rusqlite::Connection::open(h.paths.db()).unwrap();
    let kept: String =
        db.query_row("SELECT value FROM settings WHERE key = 'projects'", [], |row| row.get(0)).unwrap();
    assert_eq!(kept, "[]");
    h.finish().await;
}
