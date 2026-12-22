//! Antigravity's limits from its own status line (stage 12): the real
//! engine asks the stand-in, started the way the real `agy` is for this
//! (`agy --settings <file>` behind a pseudo-terminal, see its `agy`), on
//! "Check now" and once after a turn; its odd ways give no reading, and
//! nothing is left running or written afterwards.

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

use common::process::Seen;
use common::*;
use octet_core::model::{Account, Target};

/// How long a check waits for the buckets here (debug builds read it; the
/// real wait is 19 s, the engine's limit 20 s).
const WAIT: Duration = Duration::from_secs(4);
/// The address the stand-in hands its status line: never to be kept.
const SECRET: &str = "status-secret@example.com";

async fn start(name: &str) -> Harness {
    let h = Harness::start_with(name, &[("OCTET_AGY_STATUS_WAIT_MS", "4000")]).await;
    std::fs::write(h.paths.root().join("fake-sign-in-as"), SECRET).unwrap();
    h
}

/// Start a harness where fake `agy` plays an older build without `agy usage --json`
/// so Octet exercises the `--settings` status-line fallback.
async fn start_status_line(name: &str) -> Harness {
    let h = start(name).await;
    std::fs::write(h.paths.root().join("fake-agy-no-usage-cmd"), "").unwrap();
    h
}

fn find(accounts: &[Account], id: &str) -> Account {
    accounts.iter().find(|account| account.id == id).cloned().expect("the account is listed")
}

/// The account, once the engine has read its program's help and says it
/// can be checked.
async fn checkable(h: &Harness, label: &str) -> Account {
    let account = h.account("antigravity", label).await;
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        let listed = find(&h.client.accounts().await.unwrap(), &account.id);
        if listed.usage_check {
            return listed;
        }
        assert!(tokio::time::Instant::now() < deadline, "Antigravity never became checkable");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The stand-in's starts for a status line, and the helpers they started.
fn status_starts(h: &Harness) -> Vec<Seen> {
    seen(h, "agy-status")
}

fn seen(h: &Harness, who: &str) -> Vec<Seen> {
    h.fake_record()
        .into_iter()
        .filter(|entry| entry["who"] == who)
        .map(|entry| {
            let pid = entry["pid"].as_u64().unwrap() as u32;
            Seen::new(pid, UNIX_EPOCH + Duration::from_millis(entry["at_ms"].as_u64().unwrap()))
        })
        .collect()
}

/// Nothing of the checks runs any more, and their folders are gone.
async fn nothing_left(h: &Harness) {
    let mut all = status_starts(h);
    all.extend(seen(h, "agy-helper"));
    assert!(!all.is_empty(), "nothing was started");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let running: Vec<&Seen> = all.iter().filter(|seen| seen.runs()).collect();
        let folders = check_folders(h);
        if running.is_empty() && folders.is_empty() {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "still there after the check: {running:?} {folders:?}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// The checks' own folders in Octet's folder for temporary files.
fn check_folders(h: &Harness) -> Vec<PathBuf> {
    std::fs::read_dir(h.paths.program_temp_dir())
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| {
                    path.file_name().is_some_and(|name| name.to_string_lossy().starts_with("agyq-"))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// No file under `folder` holds `text`.
fn nowhere_in(folder: &Path, text: &str) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            // The stand-in's own sign-in, which holds the address as the real one would.
            if path.file_name().is_some_and(|name| name == "fake-agy") {
                continue;
            }
            nowhere_in(&path, text);
        } else if path.file_name().is_some_and(|name| name != "fake-sign-in-as") {
            let bytes = std::fs::read(&path).unwrap_or_default();
            assert!(
                !String::from_utf8_lossy(&bytes).contains(text),
                "{} holds the signed-in address",
                path.display()
            );
        }
    }
}

fn names_and_used(account: &Account) -> Vec<(String, Option<f64>)> {
    account.usage.iter().map(|window| (window.name.clone(), window.used_percent)).collect()
}

fn four() -> Vec<(String, Option<f64>)> {
    vec![
        ("5 hour".into(), Some(25.0)),
        ("weekly".into(), Some(10.0)),
        ("5 hour (other models)".into(), Some(0.0)),
        ("weekly (other models)".into(), Some(50.0)),
    ]
}

#[tokio::test(flavor = "multi_thread")]
async fn check_now_gives_its_four_windows_and_keeps_nothing_else() {
    let h = start_status_line("agy-usage-check").await;
    let account = checkable(&h, "google").await;
    assert!(account.usage.is_empty() && account.usage_checked_at.is_none());

    let before = chrono::Utc::now();
    let started = Instant::now();
    let checked = find(&h.client.usage_check(Some(&account.id)).await.unwrap(), &account.id);
    assert!(started.elapsed() < WAIT, "{:?}", started.elapsed());
    assert_eq!(names_and_used(&checked), four());
    let hours = |window: usize| {
        checked.usage[window].resets_at.map(|at| ((at - before).num_minutes() as f64 / 60.0).round() as i64)
    };
    assert_eq!((hours(0), hours(1), hours(2), hours(3)), (Some(3), Some(5 * 24), None, Some(3 * 24)));
    assert!(checked.usage_checked_at.unwrap() >= before);
    // Shown only: routing is not touched.
    assert!(checked.exhausted_until.is_none() && checked.limit_resets_at.is_none());

    // Started for nothing else: with a status line of Octet's own program,
    // in a folder of the check's own, and no thread or message.
    let record: Vec<serde_json::Value> =
        h.fake_record().into_iter().filter(|entry| entry["who"] == "agy-status").collect();
    assert_eq!(record.len(), 1, "{record:?}");
    let args: Vec<String> = serde_json::from_value(record[0]["args"].clone()).unwrap();
    assert_eq!(args[0], "--settings");
    let settings = PathBuf::from(&args[1]);
    assert!(settings.starts_with(h.paths.program_temp_dir()), "{}", settings.display());
    assert!(h.client.threads(true).await.unwrap().is_empty());
    nothing_left(&h).await;
    assert!(!settings.exists(), "the check's folder went with its files");

    // The address it was handed is nowhere in Octet's folder: not in the
    // account, a log, the store.
    let shown = serde_json::to_string(&h.client.accounts().await.unwrap()).unwrap();
    assert!(!shown.contains(SECRET), "{shown}");
    nowhere_in(h.paths.root(), SECRET);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn its_odd_ways_give_no_reading_in_time_and_leave_nothing_running() {
    let h = start_status_line("agy-usage-odd").await;
    let account = checkable(&h, "google").await;
    // A first reading, which the odd ways must leave as it is.
    let first = find(&h.client.usage_check(Some(&account.id)).await.unwrap(), &account.id);
    assert_eq!(names_and_used(&first), four());

    for how in ["none", "asks", "hangs"] {
        std::fs::write(h.paths.root().join("fake-agy-status"), how).unwrap();
        let started = Instant::now();
        let after = find(&h.client.usage_check(Some(&account.id)).await.unwrap(), &account.id);
        let took = started.elapsed();
        assert!(
            took >= WAIT - Duration::from_millis(500) && took < WAIT + Duration::from_secs(8),
            "{how}: {took:?}"
        );
        assert_eq!(
            (names_and_used(&after), after.usage_checked_at),
            (names_and_used(&first), first.usage_checked_at),
            "{how}"
        );
        nothing_left(&h).await;
    }
    assert_eq!(status_starts(&h).len(), 4);
    assert_eq!(seen(&h, "agy-helper").len(), 4, "each start had its helper, and each is gone");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_asks_once_and_the_reading_replaces_a_reached_limit() {
    let mut h = start_status_line("agy-usage-turn").await;
    let account = checkable(&h, "google").await;
    let thread =
        h.client.create_thread(&h.project, Some(Target::new("antigravity", "default")), None, None).await;
    let thread = thread.unwrap().meta.id;
    h.client.subscribe(&thread, 0).await.unwrap();

    // A turn: its account is asked once, afterwards.
    h.ask(&thread, "hello").await;
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        let listed = find(&h.client.accounts().await.unwrap(), &account.id);
        if names_and_used(&listed) == four() {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "no reading after the turn: {listed:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(status_starts(&h).len(), 1);

    // Another turn within ten minutes: not asked again.
    h.ask(&thread, "hello again").await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(status_starts(&h).len(), 1);

    // A reached limit leaves its window `quota` (the turn's own reading)…
    h.ask(&thread, "[quota]").await;
    let limited = find(&h.client.accounts().await.unwrap(), &account.id);
    assert!(limited.usage.iter().any(|window| window.name == "quota"), "{:?}", limited.usage);
    // … which the next reading replaces.
    let checked = find(&h.client.usage_check(Some(&account.id)).await.unwrap(), &account.id);
    assert_eq!(names_and_used(&checked), four());
    assert_eq!(status_starts(&h).len(), 2);
    nothing_left(&h).await;

    // A paused account is not asked after a turn (nor by "Check now").
    h.client.pause_account(&account.id, true).await.unwrap();
    let all = h.client.usage_check(None).await.unwrap();
    assert_eq!(names_and_used(&find(&all, &account.id)), four());
    assert_eq!(status_starts(&h).len(), 2);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_antigravity_without_the_setting_is_never_asked() {
    let mut h = start("agy-usage-old").await;
    std::fs::write(h.paths.root().join("fake-agy-no-settings"), "").unwrap();
    let account = h.account("antigravity", "google").await;
    // Its help was read (once), and said no.
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while seen(&h, "agy-help").is_empty() {
        h.client.accounts().await.unwrap();
        assert!(tokio::time::Instant::now() < deadline, "the help was never read");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!find(&h.client.accounts().await.unwrap(), &account.id).usage_check);
    let refused = h.client.usage_check(Some(&account.id)).await.unwrap_err().to_string();
    assert!(refused.contains("Antigravity only reports its limits while a thread runs."), "{refused}");
    let thread =
        h.client.create_thread(&h.project, Some(Target::new("antigravity", "default")), None, None).await;
    let thread = thread.unwrap().meta.id;
    h.client.subscribe(&thread, 0).await.unwrap();
    h.ask(&thread, "hello").await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(status_starts(&h).is_empty());
    assert_eq!(seen(&h, "agy-help").len(), 1, "asked once for this program file");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn official_agy_usage_json_reads_four_windows_without_status_folder() {
    let h = start("agy-usage-official").await;
    let account = checkable(&h, "google").await;
    assert!(account.usage.is_empty() && account.usage_checked_at.is_none());

    let before = chrono::Utc::now();
    let checked = find(&h.client.usage_check(Some(&account.id)).await.unwrap(), &account.id);
    assert_eq!(names_and_used(&checked), four());
    assert!(checked.usage_checked_at.unwrap() >= before);
    assert!(!checked.signed_out && !checked.usage_check_failed);

    // Ran `agy usage --json`, never PTY `--settings`, and left no status folders.
    let official: Vec<_> = h.fake_record().into_iter().filter(|e| e["agy_usage"] == true).collect();
    assert_eq!(official.len(), 1, "{official:?}");
    assert!(status_starts(&h).is_empty(), "must not spawn PTY --settings when usage --json is supported");
    assert!(check_folders(&h).is_empty(), "must not create any status-line folder");
    assert!(h.client.threads(true).await.unwrap().is_empty());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn official_agy_usage_signed_out_marks_account_and_recovers() {
    let h = start("agy-usage-signed-out").await;
    let account = checkable(&h, "google").await;

    std::fs::write(h.paths.root().join("fake-agy-usage"), "signed-out").unwrap();
    let out = find(&h.client.usage_check(Some(&account.id)).await.unwrap(), &account.id);
    assert!(out.signed_out, "signed-out exit must set signed_out: true");
    assert!(!out.usage_check_failed, "signed-out must not set usage_check_failed");

    std::fs::write(h.paths.root().join("fake-agy-usage"), "good").unwrap();
    let recovered = find(&h.client.usage_check(Some(&account.id)).await.unwrap(), &account.id);
    assert!(!recovered.signed_out && !recovered.usage_check_failed);
    assert_eq!(names_and_used(&recovered), four());
    assert!(status_starts(&h).is_empty());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn official_agy_usage_unexpected_argument_falls_back_to_status_line() {
    let h = start("agy-usage-fallback").await;
    let account = checkable(&h, "google").await;

    std::fs::write(h.paths.root().join("fake-agy-usage"), "old").unwrap();
    let checked = find(&h.client.usage_check(Some(&account.id)).await.unwrap(), &account.id);
    assert_eq!(names_and_used(&checked), four());
    assert_eq!(status_starts(&h).len(), 1, "should have fallen back to --settings status line");
    nothing_left(&h).await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn status_line_waits_past_empty_quota_tick_b5() {
    let h = start_status_line("agy-usage-empty-first").await;
    std::fs::write(h.paths.root().join("fake-agy-status"), "empty-first").unwrap();
    let account = checkable(&h, "google").await;

    let checked = find(&h.client.usage_check(Some(&account.id)).await.unwrap(), &account.id);
    assert_eq!(names_and_used(&checked), four());
    assert_eq!(status_starts(&h).len(), 1);
    nothing_left(&h).await;
    h.finish().await;
}
