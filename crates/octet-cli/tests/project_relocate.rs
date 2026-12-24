//! Moving a thread to another project (`Request::ThreadMoveProject`) and
//! re-pointing a project whose folder moved on disk (`Request::ProjectRelocate`).
//! Capability: `project_relocate`.

mod common;

use std::path::{Path, PathBuf};

use common::*;
use octet_core::model::{Isolation, ThreadStatus};
use octet_core::proto::{Automation, Schedule};
use octet_engine::NewThread;

fn plain_canon(path: &Path) -> PathBuf {
    let full = std::fs::canonicalize(path).unwrap();
    let text = full.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => PathBuf::from(rest),
        _ => full,
    }
}

fn init_git_repo(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    let run = |args: &[&str]| {
        let out =
            std::process::Command::new("git").current_dir(dir).args(args).output().expect("git should run");
        assert!(out.status.success(), "git {:?} failed: {}", args, String::from_utf8_lossy(&out.stderr));
    };
    run(&["init", "-b", "main"]);
    run(&["config", "user.name", "Test"]);
    run(&["config", "user.email", "test@example.com"]);
    std::fs::write(dir.join("README.md"), "# test\n").unwrap();
    run(&["add", "."]);
    run(&["commit", "-m", "initial"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn move_thread_project_updates_dir_clears_sessions_and_refuses_worktree_or_busy() {
    let mut h = Harness::start("move_thread_project").await;
    assert!(h.client.can("project_relocate"), "engine must advertise project_relocate capability");
    h.account("claude", "main").await;

    let project_a = h.project.clone();
    let project_b = h.project.parent().unwrap().join("project-b");
    std::fs::create_dir_all(&project_b).unwrap();
    let canon_b = plain_canon(&project_b);

    // 1. Create an idle thread in Project A, run one turn so it has a live runner & backend session.
    let thread = h.thread().await;
    let first_events = h.ask(&thread, "hello in A").await;
    assert!(!answer(&first_events).is_empty());

    // Move to Project B -> project_dir updates to B, backend_sessions cleared, updated_at preserved, next message runs in B.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let before_move = loop {
        let snap = h.client.threads(false).await.unwrap().into_iter().find(|t| t.meta.id == thread).unwrap();
        if snap.meta.status == ThreadStatus::Idle {
            break snap;
        }
        assert!(std::time::Instant::now() < deadline, "thread never returned to Idle");
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    };
    let moved = h.client.move_thread_project(&thread, &project_b).await.unwrap();
    assert_eq!(moved.meta.project_dir, canon_b);
    assert!(!moved.meta.no_project);
    assert!(moved.meta.backend_sessions.is_empty(), "backend_sessions should be cleared on move");
    assert_eq!(moved.meta.updated_at, before_move.meta.updated_at, "updated_at should be preserved on move");

    // Next turn genuinely runs in Project B's working directory.
    let write_events = h.ask(&thread, "[write:moved.txt=in-project-b]").await;
    let write_reply = answer(&write_events);
    assert!(
        write_reply.contains("Wrote moved.txt"),
        "expected fake-agent to write moved.txt, got: {write_reply}"
    );
    assert_eq!(
        std::fs::read_to_string(project_b.join("moved.txt")).unwrap_or_default(),
        "in-project-b",
        "next turn should have written moved.txt inside Project B"
    );
    assert!(!project_a.join("moved.txt").exists(), "moved.txt should not be written in Project A");

    // Moving to the same folder is a clean no-op returning current snapshot.
    let same = h.client.move_thread_project(&thread, &project_b).await.unwrap();
    assert_eq!(same.meta.project_dir, canon_b);

    // Nonexistent target folder is refused.
    let missing = h.project.parent().unwrap().join("does-not-exist-move");
    assert!(h.client.move_thread_project(&thread, &missing).await.is_err());

    // 2. Worktree thread (Isolation::Copy) is refused with a clear plain-language message.
    let repo_a = h.project.parent().unwrap().join("git-repo-a");
    init_git_repo(&repo_a);
    let wt_thread = h
        .client
        .start_thread(NewThread {
            project_dir: repo_a.clone(),
            isolation: Some(Isolation::Copy),
            ..Default::default()
        })
        .await
        .unwrap()
        .meta
        .id;
    h.client.subscribe(&wt_thread, 0).await.unwrap();
    let _ = h.ask(&wt_thread, "make worktree").await;
    let wt_err = h.client.move_thread_project(&wt_thread, &project_b).await.unwrap_err();
    let wt_msg = format!("{wt_err:#}");
    assert!(wt_msg.contains("git copy"), "expected clear git worktree refusal message, got: {wt_msg}");

    // 3. Busy thread is refused.
    let busy_thread = h.thread().await;
    let hold_file = project_a.join("octet-fake-hold");
    std::fs::write(&hold_file, "hold").unwrap();
    h.client.send(&busy_thread, "[slow] working").await.unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let threads = h.client.threads(false).await.unwrap();
        if threads.iter().any(|t| t.meta.id == busy_thread && t.meta.status == ThreadStatus::Running) {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "busy thread never entered Running");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(
        h.client.move_thread_project(&busy_thread, &project_b).await.is_err(),
        "moving a busy thread must be refused"
    );
    let _ = std::fs::remove_file(&hold_file);
    let _ = h.client.interrupt(&busy_thread).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn relocate_project_migrates_threads_settings_automations_and_repairs_worktree() {
    let mut h = Harness::start("relocate_project").await;
    h.account("claude", "main").await;

    let repo_a = h.project.parent().unwrap().join("repo-relocate-a");
    init_git_repo(&repo_a);
    let canon_a = plain_canon(&repo_a);

    // Create a normal thread and a worktree thread in repo_a.
    let normal_thread = h
        .client
        .start_thread(NewThread { project_dir: repo_a.clone(), ..Default::default() })
        .await
        .unwrap()
        .meta
        .id;
    h.client.subscribe(&normal_thread, 0).await.unwrap();

    let wt_thread = h
        .client
        .start_thread(NewThread {
            project_dir: repo_a.clone(),
            isolation: Some(Isolation::Copy),
            ..Default::default()
        })
        .await
        .unwrap()
        .meta
        .id;
    h.client.subscribe(&wt_thread, 0).await.unwrap();
    let _ = h.ask(&wt_thread, "hello worktree").await;

    // Configure per-project settings: trusted_mcp_projects, project_extra_dirs, project name/pin, and an automation.
    let extra_dir = h.project.parent().unwrap().join("extra-context");
    std::fs::create_dir_all(&extra_dir).unwrap();
    h.client.set_project_extra_dirs(&repo_a, vec![extra_dir.clone()]).await.unwrap();

    let mut settings = h.client.settings().await.unwrap();
    settings.trusted_mcp_projects.insert(canon_a.clone());
    h.client.set_settings(settings).await.unwrap();

    h.client.project_set(&repo_a, Some("My Relocated Repo"), Some(true)).await.unwrap();

    let automation = Automation {
        id: String::new(),
        name: "Daily check".to_string(),
        project_dir: repo_a.clone(),
        prompt: "Check repo".to_string(),
        schedule: Schedule::Every { minutes: 30 },
        target: None,
        profile: None,
        permission: None,
        isolation: Isolation::Folder,
        enabled: false,
        next_run: None,
        last_run: None,
        last_thread: None,
        reuse_thread: false,
        thread_id: None,
        effort: None,
        last_error: None,
        gate_command: None,
        quiet_if_unchanged: false,
        single_pin: false,
        follow_model: false,
        last_gate_skipped_at: None,
    };
    h.client.put_automation(automation).await.unwrap();

    // Wait briefly for idle runners to settle, then rename repo_a -> repo_a2 on disk.
    let repo_a2 = h.project.parent().unwrap().join("repo-relocate-a2");
    std::fs::rename(&repo_a, &repo_a2).unwrap();
    let canon_a2 = plain_canon(&repo_a2);

    // Relocate Project A -> A2.
    let moved = h.client.relocate_project(&canon_a, &repo_a2).await.unwrap();
    assert_eq!(moved, 2, "expected both threads in repo_a to be relocated");

    // Verify threads updated to A2.
    let threads = h.client.threads(true).await.unwrap();
    let normal_snap = threads.iter().find(|t| t.meta.id == normal_thread).unwrap();
    let wt_snap = threads.iter().find(|t| t.meta.id == wt_thread).unwrap();
    assert_eq!(normal_snap.meta.project_dir, canon_a2);
    assert_eq!(wt_snap.meta.project_dir, canon_a2);

    // Verify Settings migrated (trusted_mcp_projects & project_extra_dirs).
    let after_settings = h.client.settings().await.unwrap();
    assert!(
        after_settings.trusted_mcp_projects.contains(&canon_a2),
        "trusted_mcp_projects should contain new path"
    );
    assert!(
        !after_settings.trusted_mcp_projects.contains(&canon_a),
        "trusted_mcp_projects should no longer contain old path"
    );
    assert!(
        after_settings.project_extra_dirs.contains_key(&canon_a2),
        "project_extra_dirs should contain new path"
    );
    assert!(
        !after_settings.project_extra_dirs.contains_key(&canon_a),
        "project_extra_dirs should no longer contain old path"
    );

    // Verify Project record migrated (name & pin preserved on new path).
    let projects = h.client.project_list().await.unwrap();
    let migrated_project = projects.iter().find(|p| p.dir == canon_a2).expect("relocated project listed");
    assert_eq!(migrated_project.name.as_deref(), Some("My Relocated Repo"));
    assert!(migrated_project.pinned);
    assert!(migrated_project.exists);

    // Verify Automation migrated.
    let automations = h.client.automations().await.unwrap();
    assert_eq!(automations.len(), 1);
    assert_eq!(automations[0].project_dir, canon_a2);

    // Verify the git worktree thread was repaired and still works cleanly with git & turns!
    let wt_ws = wt_snap.meta.workspace.as_ref().expect("worktree kept");
    assert_eq!(wt_ws.repo, canon_a2, "worktree workspace.repo should update to new path");
    let wt_path = wt_ws.path.clone();
    let git_status = std::process::Command::new("git")
        .current_dir(&wt_path)
        .args(["status", "--porcelain"])
        .output()
        .expect("git status in repaired worktree");
    assert!(
        git_status.status.success(),
        "repaired worktree git status failed: {}",
        String::from_utf8_lossy(&git_status.stderr)
    );
    let wt_events = h.ask(&wt_thread, "still working after relocate").await;
    assert!(!answer(&wt_events).is_empty());

    // Relocating a folder with no project is refused.
    let unknown = h.project.parent().unwrap().join("never-a-project");
    assert!(h.client.relocate_project(&unknown, &repo_a2).await.is_err());
}
