//! Extra context folders linked to a project or thread: validation, persistence,
//! deduplication, and propagation into the running backend's instructions.

mod common;

use std::path::{Path, PathBuf};

use common::*;

fn plain_canon(path: &Path) -> PathBuf {
    let full = std::fs::canonicalize(path).unwrap();
    let text = full.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => PathBuf::from(rest),
        _ => full,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn extra_dirs_validate_persist_and_propagate_to_instructions() {
    let mut h = Harness::start("extra_dirs").await;
    h.account("claude", "main").await;

    let extra_project = h.project.parent().unwrap().join("shared-docs");
    let extra_thread = h.project.parent().unwrap().join("design-specs");
    let not_a_dir = h.project.parent().unwrap().join("plain-file.txt");
    std::fs::create_dir_all(&extra_project).unwrap();
    std::fs::create_dir_all(&extra_thread).unwrap();
    std::fs::write(&not_a_dir, "hello").unwrap();

    let thread = h.thread().await;

    // Nonexistent path or file is refused.
    let missing = h.project.parent().unwrap().join("does-not-exist");
    assert!(h.client.set_thread_extra_dirs(&thread, vec![missing.clone()]).await.is_err());
    assert!(h.client.set_thread_extra_dirs(&thread, vec![not_a_dir.clone()]).await.is_err());
    assert!(h.client.set_project_extra_dirs(&h.project, vec![missing]).await.is_err());

    // Cap at 20 extra folders.
    let mut too_many = Vec::new();
    for i in 0..21 {
        let dir = h.project.parent().unwrap().join(format!("cap-dir-{i}"));
        std::fs::create_dir_all(&dir).unwrap();
        too_many.push(dir);
    }
    assert!(h.client.set_thread_extra_dirs(&thread, too_many.clone()).await.is_err());
    assert!(h.client.set_project_extra_dirs(&h.project, too_many).await.is_err());

    // Project extra dirs: deduplicated, excludes the project itself, persists in settings.
    let settings = h
        .client
        .set_project_extra_dirs(
            &h.project,
            vec![h.project.clone(), extra_project.clone(), extra_project.clone()],
        )
        .await
        .unwrap();
    let project_key = plain_canon(&h.project);
    let canonical_project_extra = plain_canon(&extra_project);
    assert_eq!(settings.project_extra_dirs.get(&project_key), Some(&vec![canonical_project_extra.clone()]));

    // Thread extra dirs: deduplicated, excludes the project itself, persists on ThreadMeta.
    let snap = h
        .client
        .set_thread_extra_dirs(&thread, vec![h.project.clone(), extra_thread.clone(), extra_thread.clone()])
        .await
        .unwrap();
    let canonical_thread_extra = plain_canon(&extra_thread);
    assert_eq!(snap.meta.extra_dirs, vec![canonical_thread_extra.clone()]);

    // Both project and thread extra dirs appear in the backend's standing instructions.
    let events = h.ask(&thread, "[instructions]").await;
    let given = answer(&events);
    assert!(
        given.contains("Extra context folders linked by the user (you may read files in these folders for context; do not modify them unless the user explicitly asks):"),
        "missing extra dirs header: {given}"
    );
    assert!(
        given.contains(&canonical_project_extra.display().to_string()),
        "missing project extra dir: {given}"
    );
    assert!(
        given.contains(&canonical_thread_extra.display().to_string()),
        "missing thread extra dir: {given}"
    );

    // Clearing project extra dirs removes the key from settings.
    let cleared = h.client.set_project_extra_dirs(&h.project, Vec::new()).await.unwrap();
    assert!(!cleared.project_extra_dirs.contains_key(&project_key));

    // A deleted extra folder does not break the thread when a new session starts.
    std::fs::remove_dir_all(&extra_thread).unwrap();
    let second = h.thread().await;
    let extra_live = h.project.parent().unwrap().join("live-dir");
    std::fs::create_dir_all(&extra_live).unwrap();
    h.client.set_thread_extra_dirs(&second, vec![extra_live.clone()]).await.unwrap();
    std::fs::remove_dir_all(&extra_live).unwrap();
    let events2 = h.ask(&second, "[instructions]").await;
    let given2 = answer(&events2);
    assert!(
        !given2.contains("Extra context folders linked by the user"),
        "deleted extra folder should be filtered out at launch: {given2}"
    );

    // Archived thread cannot be modified.
    h.client.archive(&thread, true).await.unwrap();
    let another = h.project.parent().unwrap().join("another-dir");
    std::fs::create_dir_all(&another).unwrap();
    assert!(h.client.set_thread_extra_dirs(&thread, vec![another]).await.is_err());
}
