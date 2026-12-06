//! Threads started without a project folder (capability `no_project`):
//! each gets an empty folder of its own, `<octet home>/chats/<thread id>`,
//! always works there itself, and is named "No project" where a folder
//! would be named.

mod common;

use std::path::{Path, PathBuf};

use common::*;
use octet_core::event::EventKind;
use octet_core::model::Isolation;
use octet_engine::NewThread;

/// A new thread without a project folder, already being followed.
async fn chat(h: &Harness, isolation: Option<Isolation>) -> String {
    let new = NewThread { project_dir: PathBuf::new(), isolation, ..Default::default() };
    let thread = h.client.start_thread(new).await.unwrap();
    h.client.subscribe(&thread.meta.id, 0).await.unwrap();
    thread.meta.id
}

/// The folder is `chats/<thread>` in the test's Octet home.
fn is_chat_folder(h: &Harness, folder: &Path, thread: &str) -> bool {
    let same = |a: &Path, b: &Path| std::fs::canonicalize(a).ok() == std::fs::canonicalize(b).ok();
    folder.file_name().is_some_and(|name| name == thread) && same(folder, &h.paths.chat_dir(thread))
}

fn names_in(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_without_a_project_works_in_an_empty_folder_of_its_own() {
    let mut h = Harness::start("no-project").await;
    assert!(h.client.can("no_project"), "{:?}", h.client.capabilities());
    h.account("claude", "main").await;

    // Even asked to keep to a copy: there is nothing to copy.
    let thread = chat(&h, Some(Isolation::Copy)).await;
    let meta = h.snapshot(&thread).await.meta;
    assert!(meta.no_project);
    assert_eq!((meta.isolation, meta.workspace.clone()), (Isolation::Folder, None));
    let folder = meta.project_dir.clone();
    assert!(is_chat_folder(&h, &folder, &thread), "{}", folder.display());
    assert!(names_in(&folder).is_empty(), "made empty");
    let err = h.client.set_isolation(&thread, Isolation::Copy).await.unwrap_err().to_string();
    assert!(err.contains("without a project folder"), "{err}");

    // A turn works, and what the AI writes lands in that folder.
    let events = h.ask(&thread, "[write:notes.txt=just talking]").await;
    assert_eq!(answer(&events), "Wrote notes.txt.");
    let snapshot = h.wait_idle(&thread).await;
    assert_eq!((snapshot.meta.isolation, snapshot.meta.workspace), (Isolation::Folder, None));
    assert_eq!(std::fs::read_to_string(folder.join("notes.txt")).unwrap(), "just talking");
    // A folder outside git behaves as one always did: no checkpoints, and
    // changes cannot be shown or saved (said in a sentence, nothing breaks).
    let history = h.history(&thread).await;
    assert!(!history.iter().any(|event| matches!(event.kind, EventKind::Checkpoint { .. })));
    let err = h.client.diff(&thread).await.unwrap_err().to_string();
    assert!(err.contains("not a git repository"), "{err}");
    let err = h.client.commit(&thread, "save").await.unwrap_err().to_string();
    assert!(err.contains("not a git repository"), "{err}");
    let saved = h.client.export(&thread).await.unwrap();
    assert!(saved.contains("No project folder · Model: "), "{saved}");
    assert!(!saved.contains(&folder.display().to_string()), "{saved}");

    // A fork gets an empty folder of its own; the files are not copied.
    let fork = h.client.fork(&thread, None).await.unwrap();
    assert!(fork.meta.no_project);
    assert_eq!((fork.meta.isolation, fork.meta.workspace.clone()), (Isolation::Folder, None));
    assert_ne!(fork.meta.project_dir, folder);
    assert!(is_chat_folder(&h, &fork.meta.project_dir, &fork.meta.id), "{}", fork.meta.project_dir.display());
    assert!(names_in(&fork.meta.project_dir).is_empty());
    assert_eq!(names_in(&folder), ["notes.txt"], "the source's folder is as it was");
    h.client.subscribe(&fork.meta.id, 0).await.unwrap();
    assert_eq!(answer(&h.ask(&fork.meta.id, "[write:mine.txt=fork]").await), "Wrote mine.txt.");
    assert_eq!(names_in(&fork.meta.project_dir), ["mine.txt"]);
    h.wait_idle(&fork.meta.id).await;

    // Archiving changes nothing of the folder.
    h.client.archive(&thread, true).await.unwrap();
    assert_eq!(names_in(&folder), ["notes.txt"]);

    // The terminal's list names no project for it.
    let (ok, listed) = h.octet(&["threads", "--all"]);
    assert!(ok, "{listed}");
    let line = listed.lines().find(|line| line.contains(&thread[thread.len() - 8..])).unwrap_or_default();
    assert!(line.contains("No project"), "{listed}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_with_a_folder_that_is_not_there_is_still_refused() {
    let h = Harness::start("no-project-missing").await;
    let missing = h.paths.root().join("nowhere");
    let new = NewThread { project_dir: missing, ..Default::default() };
    let err = h.client.start_thread(new).await.unwrap_err().to_string();
    assert!(err.contains("does not exist"), "{err}");
    assert!(!h.paths.chats_dir().exists(), "no folder is made for a thread with a project");
    h.finish().await;
}
