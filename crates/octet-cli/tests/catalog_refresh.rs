//! Automatic model catalog refresh: periodic expiry while running, and
//! immediate refresh when a vendor CLI binary changes on disk.

mod common;

use std::time::{Duration, Instant};

use common::*;

static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn claude_model_ids(h: &Harness) -> Vec<String> {
    h.client
        .catalog(false)
        .await
        .unwrap()
        .into_iter()
        .find(|entry| entry.provider == "claude")
        .map(|entry| entry.models.into_iter().map(|m| m.id).collect())
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn claude_catalog_refreshes_automatically_when_cache_expires() {
    let _guard = SERIAL.lock().await;
    setup(&[]);
    let agent = fake_agent();
    std::env::set_var("OCTET_CLAUDE_BIN", &agent);
    std::env::set_var("OCTET_CATALOG_MAX_AGE_SECS", "1");
    std::env::set_var("OCTET_CATALOG_CHECK_SECS", "1");
    let h = Harness::start("catalog-ttl").await;
    h.account("claude", "main").await;

    // Wait for the initial discovery to populate the fake baseline list.
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let ids = claude_model_ids(&h).await;
        if ids.iter().any(|id| id == "default") && !ids.iter().any(|id| id == "claude-opus-5-6") {
            break;
        }
        assert!(Instant::now() < deadline, "initial catalog never settled: {ids:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // Now the provider starts returning Opus 5.6; the running engine must
    // pick it up automatically on its periodic check without restarting or
    // requiring a manual refresh.
    std::fs::write(h.paths.root().join("fake-claude-5-6"), "").unwrap();

    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let ids = claude_model_ids(&h).await;
        if ids.iter().any(|id| id == "claude-opus-5-6") {
            assert!(ids.iter().any(|id| id == "claude-sonnet-5-6"), "{ids:?}");
            break;
        }
        assert!(Instant::now() < deadline, "Opus 5.6 never arrived automatically: {ids:?}");
        tokio::time::sleep(Duration::from_millis(150)).await;
    }

    h.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn claude_catalog_refreshes_immediately_when_cli_binary_changes_on_disk() {
    let _guard = SERIAL.lock().await;
    setup(&[]);
    // Copy the fake agent to a scratch path so we can replace/touch it
    // without disturbing other tests.
    let dir = std::env::temp_dir().join(format!("octet-cli-stamp-{}", octet_core::new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bin = dir.join(if cfg!(windows) { "claude-copy.exe" } else { "claude-copy" });
    std::fs::copy(fake_agent(), &bin).unwrap();

    // Very long TTL so time alone would NEVER expire the cache.
    std::env::set_var("OCTET_CLAUDE_BIN", &bin);
    std::env::set_var("OCTET_CATALOG_MAX_AGE_SECS", "86400");
    std::env::set_var("OCTET_CATALOG_CHECK_SECS", "86400");
    let h = Harness::start("catalog-stamp").await;
    h.account("claude", "main").await;

    // Wait for initial discovery with the original binary stamp.
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let ids = claude_model_ids(&h).await;
        if ids.iter().any(|id| id == "default") && !ids.iter().any(|id| id == "claude-opus-5-6") {
            break;
        }
        assert!(Instant::now() < deadline, "initial catalog never settled: {ids:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // Simulate an external Claude Code upgrade: update the binary on disk
    // (changing its mtime/stamp) and enable Opus 5.6 in its response.
    std::fs::write(h.paths.root().join("fake-claude-5-6"), "").unwrap();
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let tmp_bin = dir.join(if cfg!(windows) { "claude-copy-new.exe" } else { "claude-copy-new" });
    std::fs::copy(fake_agent(), &tmp_bin).unwrap();
    let _ = std::fs::remove_file(&bin);
    std::fs::rename(&tmp_bin, &bin).unwrap();

    // Calling `catalog(false)` (what opening the model picker does) must
    // notice the changed binary stamp and refresh automatically.
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let ids = claude_model_ids(&h).await;
        if ids.iter().any(|id| id == "claude-opus-5-6") {
            break;
        }
        assert!(Instant::now() < deadline, "binary stamp change did not refresh catalog: {ids:?}");
        tokio::time::sleep(Duration::from_millis(150)).await;
    }

    h.finish().await;
    let _ = std::fs::remove_dir_all(&dir);
}
