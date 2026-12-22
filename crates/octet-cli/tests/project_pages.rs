//! The projects the engine keeps (capability `project_pages`): the list
//! holds each project's folder once and says whether it is still there, a
//! project can be named and pinned, and removing one deletes its threads as
//! deleting a thread does, never a file in its folder unless asked, and is
//! finished by the next engine when one stopped half-way. Asked
//! (capability `project_files`), the folder of a project directly inside
//! this computer's projects folder is deleted too, and nothing else ever is.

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

// ───────────────────────── removing a project's files ─────────────────────────

/// How often a folder's deletion is tried before it is given up: a second,
/// not four (for the folder a test holds on to). The same in every test,
/// so that whichever engine starts first takes the same.
const REMOVE_TRIES: &str = "10";

/// A harness whose projects folder is `projects` in its own scratch folder.
async fn with_projects_folder(name: &str) -> (Harness, PathBuf) {
    std::env::set_var("OCTET_REMOVE_TRIES", REMOVE_TRIES);
    let h = Harness::start(name).await;
    assert!(h.client.can("project_files"), "{:?}", h.client.capabilities());
    let projects = h.scratch().join("projects");
    std::fs::create_dir_all(&projects).unwrap();
    let mut settings = h.client.settings().await.unwrap();
    settings.projects_dir = Some(projects.clone());
    h.client.set_settings(settings).await.unwrap();
    h.account("claude", "main").await;
    (h, projects)
}

/// A folder made now, with a file of the person's in it.
fn folder_at(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("mine.txt"), "the person's").unwrap();
    dir.to_path_buf()
}

fn removable(list: &[ProjectInfo], dir: &Path) -> bool {
    find(list, dir).unwrap_or_else(|| panic!("{} is not listed: {list:?}", dir.display())).files_removable
}

/// The projects as the engine keeps them in its database.
fn kept_records(h: &Harness) -> String {
    let db = rusqlite::Connection::open(h.paths.db()).unwrap();
    db.query_row("SELECT value FROM settings WHERE key = 'projects'", [], |row| row.get(0))
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_project_directly_in_the_projects_folder_can_go_with_its_files() {
    let (h, projects) = with_projects_folder("project-files-list").await;
    let shop = folder_at(&projects.join("shop"));
    let shop = dir_of(&h, &thread_in(&h, &shop, None).await).await;
    let deeper = folder_at(&projects.join("shop").join("admin"));
    let deeper = dir_of(&h, &thread_in(&h, &deeper, None).await).await;
    let elsewhere = dir_of(&h, &h.thread().await).await;
    h.client.project_set(&projects, Some("All of them"), None).await.unwrap();
    let gone = projects.join("gone");
    h.client.project_set(&gone, Some("Gone"), None).await.unwrap();

    let list = h.client.project_list().await.unwrap();
    assert!(removable(&list, &shop), "{list:?}");
    assert!(!removable(&list, &deeper), "a folder deeper inside");
    assert!(!removable(&list, &elsewhere), "a folder elsewhere");
    assert!(!removable(&list, &projects), "the projects folder itself");
    assert!(!removable(&list, &gone), "a folder that is not there");
    // A list without it reads as before.
    let written = serde_json::to_value(find(&list, &elsewhere).unwrap()).unwrap();
    assert!(written.get("files_removable").is_none(), "{written}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn removing_a_project_with_its_files_deletes_its_folder() {
    let (mut h, projects) = with_projects_folder("project-files-remove").await;
    let shop = folder_at(&projects.join("shop"));
    make_repo(&shop);
    std::fs::create_dir_all(shop.join("deeper")).unwrap();
    let locked = shop.join("deeper").join("locked.txt");
    std::fs::write(&locked, "read only").unwrap();
    let mut permissions = std::fs::metadata(&locked).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&locked, permissions).unwrap();
    let beside = folder_at(&projects.join("beside"));
    let thread = thread_in(&h, &shop, None).await;
    h.ask(&thread, "work here").await;
    h.wait_idle(&thread).await;
    let shop = dir_of(&h, &thread).await;
    h.client.project_set(&shop, Some("Shop"), None).await.unwrap();
    h.notices_for(Duration::from_millis(300)).await;

    let list = h.client.project_remove_with_files(&shop).await.unwrap();
    assert!(find(&list, &shop).is_none(), "{list:?}");
    assert!(!shop.exists(), "the project's folder is still there");
    assert!(!listed(&h, &thread).await);
    let told = h.notices_for(Duration::from_millis(400)).await;
    assert!(told_matches(&told, &list), "{told:?}");
    assert!(!told.iter().any(|told| matches!(told, Notification::ProjectFilesKept { .. })), "{told:?}");
    // The folder beside it is untouched, and the record is forgotten.
    assert_eq!(std::fs::read_to_string(beside.join("mine.txt")).unwrap(), "the person's");
    assert!(projects.is_dir());
    assert_eq!(kept_records(&h), "[]");
    restart(&mut h).await;
    let list = h.client.project_list().await.unwrap();
    assert!(find(&list, &shop).is_none(), "{list:?}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn files_outside_the_projects_folder_are_never_removed() {
    let (h, projects) = with_projects_folder("project-files-outside").await;
    std::fs::write(h.project.join("mine.txt"), "the person's").unwrap();
    let thread = h.thread().await;
    let project = dir_of(&h, &thread).await;
    h.client.project_set(&project, Some("Site"), None).await.unwrap();
    let records = kept_records(&h);

    let err = h.client.project_remove_with_files(&project).await.unwrap_err().to_string();
    assert_eq!(
        err,
        format!(
            "Octet only deletes a project's files when its folder is in this computer's projects folder ({}). \
             Nothing was removed.",
            projects.display()
        )
    );
    // Nothing was touched: the thread, the record and the folder.
    assert!(listed(&h, &thread).await);
    assert_eq!(kept_records(&h), records);
    let list = h.client.project_list().await.unwrap();
    assert_eq!(find(&list, &project).unwrap().name.as_deref(), Some("Site"));
    assert_eq!(std::fs::read_to_string(h.project.join("mine.txt")).unwrap(), "the person's");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_that_holds_another_project_is_not_removed() {
    let (h, projects) = with_projects_folder("project-files-inside").await;
    let shop = folder_at(&projects.join("shop"));
    let outer = thread_in(&h, &shop, None).await;
    let inner_folder = folder_at(&shop.join("admin"));
    let inner = thread_in(&h, &inner_folder, None).await;
    let shop = dir_of(&h, &outer).await;
    let inner_dir = dir_of(&h, &inner).await;

    let err = h.client.project_remove_with_files(&shop).await.unwrap_err().to_string();
    assert_eq!(
        err,
        format!(
            "The project in {} is inside this folder. Remove that project first. Nothing was removed.",
            inner_dir.display()
        )
    );
    assert!(listed(&h, &outer).await && listed(&h, &inner).await);
    assert!(inner_folder.join("mine.txt").is_file() && shop.join("mine.txt").is_file());
    // Once the inner project is removed (its files staying), the outer one
    // can go with its folder.
    h.client.project_remove(&inner_dir).await.unwrap();
    let list = h.client.project_remove_with_files(&shop).await.unwrap();
    assert!(find(&list, &shop).is_none(), "{list:?}");
    assert!(!shop.exists());
    h.finish().await;
}

/// A link at `link` to the folder `to`: a symbolic link, or on Windows a
/// junction. `false`: it could not be made here.
fn make_link(to: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(to, link).is_ok()
    }
    #[cfg(windows)]
    {
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(link).arg(to).output();
        made.is_ok_and(|made| made.status.success()) && link.exists()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_in_the_projects_folder_is_never_followed() {
    let (h, projects) = with_projects_folder("project-files-link").await;
    let target = folder_at(&h.scratch().join("elsewhere"));
    let link = projects.join("linked");
    if !make_link(&target, &link) {
        println!("skipped: a link could not be made here");
        h.finish().await;
        return;
    }
    h.client.project_set(&link, Some("Linked"), None).await.unwrap();
    let list = h.client.project_list().await.unwrap();
    assert!(find(&list, &link).unwrap().exists);
    assert!(!removable(&list, &link), "{list:?}");

    let err = h.client.project_remove_with_files(&link).await.unwrap_err().to_string();
    assert_eq!(
        err,
        format!(
            "{} is a link to another folder, and Octet never deletes through a link. Nothing was removed.",
            link.display()
        )
    );
    assert_eq!(std::fs::read_to_string(target.join("mine.txt")).unwrap(), "the person's");
    assert!(std::fs::symlink_metadata(&link).is_ok(), "the link was deleted");
    let list = h.client.project_list().await.unwrap();
    assert_eq!(find(&list, &link).unwrap().name.as_deref(), Some("Linked"));
    h.finish().await;
}

/// Something in `dir` the engine cannot delete until it is let go.
struct Held {
    #[cfg(windows)]
    _file: std::fs::File,
    #[cfg(unix)]
    shut: PathBuf,
}

impl Held {
    fn on(dir: &Path) -> Held {
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // Shared for reading and writing, never for deleting.
            let file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .share_mode(0x1 | 0x2)
                .open(dir.join("open.txt"))
                .unwrap();
            Held { _file: file }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let shut = dir.join("shut");
            std::fs::create_dir_all(&shut).unwrap();
            std::fs::write(shut.join("inside.txt"), "x").unwrap();
            std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o555)).unwrap();
            Held { shut }
        }
    }
}

#[cfg(unix)]
impl Drop for Held {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.shut, std::fs::Permissions::from_mode(0o755));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_that_cannot_be_deleted_keeps_the_project_listed() {
    let (mut h, projects) = with_projects_folder("project-files-held").await;
    let shop = folder_at(&projects.join("shop"));
    let thread = thread_in(&h, &shop, None).await;
    let shop = dir_of(&h, &thread).await;
    h.client.project_list().await.unwrap();
    let held = Held::on(&shop);

    let list = h.client.project_remove_with_files(&shop).await.unwrap();
    let told = h.notices_for(Duration::from_millis(400)).await;
    if find(&list, &shop).is_none() {
        // (Run as root on unix, nothing is ever refused.)
        if cfg!(windows) {
            panic!("the folder went though it was held: {list:?}");
        }
        drop(held);
        h.finish().await;
        return;
    }
    assert!(!listed(&h, &thread).await, "the threads went");
    assert!(shop.exists());
    let kept = told
        .iter()
        .position(|told| matches!(told, Notification::ProjectFilesKept { .. }))
        .unwrap_or_else(|| panic!("no word of the kept folder: {told:?}"));
    let Notification::ProjectFilesKept { dir, error } = &told[kept] else { unreachable!() };
    assert_eq!(dir, &shop);
    let start = format!("Octet could not delete all of {}: ", shop.display());
    assert!(error.starts_with(&start), "{error}");
    assert!(error.ends_with(". The project is still listed, so you can try again."), "{error}");
    assert!(!error.contains("os error"), "{error}");
    // The new list comes after it, with the project still in it.
    let wanted = serde_json::to_value(Notification::Projects(list.clone())).unwrap();
    let listed_at = told.iter().position(|told| serde_json::to_value(told).unwrap() == wanted);
    assert!(listed_at.is_some_and(|at| at > kept), "{told:?}");
    assert!(!kept_records(&h).contains("removing"), "{}", kept_records(&h));
    // A new thread there is not refused: the removal is over.
    let again = thread_in(&h, &shop, None).await;
    h.client.delete_thread(&again, true).await.unwrap();

    // Let go of it, and remove it again: now it goes.
    drop(held);
    let list = h.client.project_remove_with_files(&shop).await.unwrap();
    assert!(find(&list, &shop).is_none(), "{list:?}");
    assert!(!shop.exists());
    assert!(!listed(&h, &thread).await);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removal_with_files_stopped_half_way_is_finished_by_the_next_engine() {
    let (mut h, projects) = with_projects_folder("project-files-crash").await;
    let shop = folder_at(&projects.join("shop"));
    let beside = folder_at(&projects.join("beside"));
    octet_engine::stop_engine(&h.paths, false).await.unwrap();
    // As an engine leaves it that wrote the removal down, deleted the
    // threads and stopped before the folder.
    {
        let db = rusqlite::Connection::open(h.paths.db()).unwrap();
        let removing =
            serde_json::json!([{ "dir": shop, "name": "Shop", "removing": true, "files": true }]).to_string();
        db.execute("INSERT OR REPLACE INTO settings (key, value) VALUES ('projects', ?1)", [&removing])
            .unwrap();
    }
    h.reconnect().await;
    let err = h.client.create_thread(&shop, None, None, None).await.unwrap_err().to_string();
    assert_eq!(err, BEING_REMOVED);
    eventually("the deletion of the folder", || !shop.exists()).await;
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while kept_records(&h) != "[]" {
        assert!(tokio::time::Instant::now() < deadline, "the record was never forgotten");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let list = h.client.project_list().await.unwrap();
    assert!(find(&list, &shop).is_none(), "{list:?}");
    assert!(beside.join("mine.txt").is_file());
    h.finish().await;
}

/// A removal an earlier engine wrote down whose folder is not directly
/// inside the projects folder: the next engine deletes no file of it, and
/// the project stays listed.
async fn a_left_removal_keeps(h: &mut Harness, dir: &Path) {
    octet_engine::stop_engine(&h.paths, false).await.unwrap();
    {
        let db = rusqlite::Connection::open(h.paths.db()).unwrap();
        let removing =
            serde_json::json!([{ "dir": dir, "name": "Kept", "removing": true, "files": true }]).to_string();
        db.execute("INSERT OR REPLACE INTO settings (key, value) VALUES ('projects', ?1)", [&removing])
            .unwrap();
    }
    h.reconnect().await;
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while kept_records(h).contains("removing") {
        assert!(tokio::time::Instant::now() < deadline, "the removal never ended: {}", kept_records(h));
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let records = kept_records(h);
    assert!(!records.contains("\"files\""), "{records}");
    let list = h.client.project_list().await.unwrap();
    assert_eq!(find(&list, dir).unwrap_or_else(|| panic!("{list:?}")).name.as_deref(), Some("Kept"));
    assert_eq!(std::fs::read_to_string(dir.join("mine.txt")).unwrap(), "the person's");
    assert!(dir.join("deeper").join("more.txt").is_file());
    // A new thread may start there again.
    h.client.create_thread(dir, None, None, None).await.unwrap();
}

/// A folder with files at two depths.
fn full_folder(dir: &Path) -> PathBuf {
    let dir = folder_at(dir);
    std::fs::create_dir_all(dir.join("deeper")).unwrap();
    std::fs::write(dir.join("deeper").join("more.txt"), "more").unwrap();
    dir
}

#[tokio::test(flavor = "multi_thread")]
async fn a_left_removal_never_deletes_a_folder_outside_the_projects_folder() {
    let (mut h, projects) = with_projects_folder("project-files-left-outside").await;
    let outside = full_folder(&h.scratch().join("elsewhere").join("shop"));
    let beside = folder_at(&projects.join("beside"));
    a_left_removal_keeps(&mut h, &outside).await;
    assert!(beside.join("mine.txt").is_file());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_left_removal_is_checked_against_the_projects_folder_as_it_is_now() {
    let (mut h, projects) = with_projects_folder("project-files-left-moved").await;
    // In the projects folder when the removal was written down, but the
    // projects folder was changed before the next engine started.
    let shop = full_folder(&projects.join("shop"));
    let moved = h.scratch().join("other-projects");
    std::fs::create_dir_all(&moved).unwrap();
    let mut settings = h.client.settings().await.unwrap();
    settings.projects_dir = Some(moved);
    h.client.set_settings(settings).await.unwrap();
    a_left_removal_keeps(&mut h, &shop).await;
    h.finish().await;
}
