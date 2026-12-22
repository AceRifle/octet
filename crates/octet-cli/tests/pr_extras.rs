//! Pull request extras: failing checks, re-running failed workflow runs,
//! and review comments (capability `pr_extras`), against the stand-in GitHub
//! CLI (`tests/fake-agent/src/gh.rs`). The real `gh` is never started:
//! `OCTET_GH_BIN` names the stand-in for every test of this file.

mod common;

use std::path::{Path, PathBuf};

use common::*;

async fn start(name: &str) -> Harness {
    let agent = fake_agent();
    let h = Harness::start_with(
        name,
        &[
            ("OCTET_GH_BIN", agent.to_str().unwrap()),
            ("OCTET_PR_FRESH_SECS", "1"),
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

fn add_remote(h: &Harness, project: &Path) -> PathBuf {
    let name = format!("remote-{}.git", project.file_name().unwrap().to_string_lossy());
    let remote = h.scratch().join(name);
    std::fs::create_dir_all(&remote).unwrap();
    git(&remote, &["init", "--quiet", "--bare"]);
    git(project, &["remote", "add", "origin", &remote.to_string_lossy()]);
    remote
}

fn calls(h: &Harness) -> Vec<String> {
    std::fs::read_to_string(gh_folder(h).join("calls.txt"))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn fetches_checks_and_review_comments_and_reruns_failed_workflows() {
    let h = start("pr-extras-flow").await;
    assert!(h.client.can("pr_extras"), "engine must advertise pr_extras capability");

    make_repo(&h.project);
    add_remote(&h, &h.project.clone());
    git(&h.project, &["checkout", "--quiet", "-b", "feature/pr-extras"]);
    let thread = h.client.create_thread(&h.project, None, None, None).await.unwrap().meta.id;

    // Stand-in PR metadata (`gh pr view --json number,url,title,state,isDraft`)
    let pr_view = serde_json::json!({
        "isDraft": false,
        "number": 42,
        "state": "OPEN",
        "title": "Add PR extras",
        "url": "https://github.com/octet-test/project/pull/42",
    });
    std::fs::write(gh_folder(&h).join("pr-view.json"), pr_view.to_string()).unwrap();

    // Stand-in checks (`gh pr checks 42 --json ...`) — exit code 1 (failing checks)
    let checks_json = serde_json::json!([
        {
            "name": "test-suite",
            "state": "FAILURE",
            "bucket": "fail",
            "link": "https://github.com/octet-test/project/actions/runs/99112233/job/555",
            "workflow": "CI"
        },
        {
            "name": "lint",
            "state": "SUCCESS",
            "bucket": "pass",
            "link": "https://github.com/octet-test/project/actions/runs/99112233/job/556",
            "workflow": "CI"
        }
    ]);
    std::fs::write(gh_folder(&h).join("pr-checks.json"), checks_json.to_string()).unwrap();
    std::fs::write(gh_folder(&h).join("pr-checks-exit"), "1").unwrap();

    // Stand-in general PR comments + review summaries (`gh pr view 42 --json comments,reviews`)
    let comments_json = serde_json::json!({
        "comments": [
            {
                "id": "IC_1",
                "author": { "login": "bob" },
                "body": "General comment on the PR",
                "createdAt": "2026-12-15T10:05:00Z",
                "url": "https://github.com/octet-test/project/pull/42#issuecomment-1"
            }
        ],
        "reviews": [
            {
                "id": "PRR_empty",
                "author": { "login": "carol" },
                "body": "   ",
                "submittedAt": "2026-12-15T10:02:00Z",
                "url": "https://github.com/octet-test/project/pull/42#pullrequestreview-1"
            },
            {
                "id": "PRR_2",
                "author": { "login": "carol" },
                "body": "Please fix the failing test.",
                "submittedAt": "2026-12-15T10:06:00Z",
                "url": "https://github.com/octet-test/project/pull/42#pullrequestreview-2"
            }
        ]
    });
    std::fs::write(gh_folder(&h).join("pr-comments.json"), comments_json.to_string()).unwrap();

    // Stand-in inline diff comments (`gh api repos/{owner}/{repo}/pulls/42/comments`)
    let inline_json = serde_json::json!([
        {
            "id": 7001,
            "user": { "login": "alice" },
            "body": "Handle the empty case here.",
            "path": "src/lib.rs",
            "line": 18,
            "created_at": "2026-12-15T10:01:00Z",
            "html_url": "https://github.com/octet-test/project/pull/42#discussion_r7001"
        }
    ]);
    std::fs::write(gh_folder(&h).join("pr-inline-comments.json"), inline_json.to_string()).unwrap();

    // 1. Fetch PR details
    let details = h.client.pull_request_details(&thread).await.unwrap();
    assert_eq!(details.number, 42);
    assert_eq!(details.checks.len(), 2);
    assert_eq!(details.checks[0].name, "test-suite");
    assert_eq!(details.checks[0].bucket, "fail");
    assert_eq!(details.checks[0].run_id.as_deref(), Some("99112233"));

    // Comments sorted chronologically, empty review skipped
    assert_eq!(details.comments.len(), 3);
    assert_eq!(details.comments[0].author, "alice");
    assert_eq!(details.comments[0].path.as_deref(), Some("src/lib.rs"));
    assert_eq!(details.comments[0].line, Some(18));
    assert_eq!(details.comments[1].author, "bob");
    assert_eq!(details.comments[1].path, None);
    assert_eq!(details.comments[2].author, "carol");
    assert_eq!(details.comments[2].body, "Please fix the failing test.");

    // 2. Reject invalid run_id before invoking gh
    let calls_before = calls(&h).len();
    let err =
        h.client.pull_request_rerun_failed(&thread, vec!["--all".into()]).await.unwrap_err().to_string();
    assert!(err.to_lowercase().contains("run"), "unexpected error: {err}");
    assert_eq!(calls(&h).len(), calls_before, "invalid run_id must never invoke gh");

    // 3. Re-run failed workflow runs (with duplicate id deduplicated)
    let count = h
        .client
        .pull_request_rerun_failed(&thread, vec!["99112233".into(), "99112233".into()])
        .await
        .unwrap();
    assert_eq!(count, 1);

    let all_calls = calls(&h);
    assert!(
        all_calls.iter().any(|line| line == "run rerun 99112233 --failed"),
        "expected `run rerun 99112233 --failed` in {all_calls:?}"
    );
}
