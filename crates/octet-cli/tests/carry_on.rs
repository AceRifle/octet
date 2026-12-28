//! Carrying on by itself: after a usage limit with nothing left to move to,
//! a busy service or a lost connection, Octet waits and then sends the thread
//! "Carry on from where you stopped." of its own accord. The stand-in agent
//! plays Claude Code and Codex failing as the cue file of an account says
//! (see `Harness::set_failing`); times are shortened through the debug-only
//! `OCTET_WAIT_UNIT_MS` (one "second" of a wait is 20 ms here), and the
//! connection checks go to a port of this computer, never to the internet.

mod common;

use std::sync::OnceLock;
use std::time::Duration;

use chrono::Utc;
use common::*;
use octet_core::event::{ErrorKind, Event, EventKind, StopReason};
use octet_core::model::{Account, WaitReason, Waiting};
use octet_core::proto::{LongestWait, ThreadSnapshot};

/// The port the connection checks try: free when the tests start, opened by
/// the test of a connection coming back.
fn reach_port() -> u16 {
    static PORT: OnceLock<u16> = OnceLock::new();
    *PORT.get_or_init(common::ports::free_port)
}

async fn start(name: &str) -> Harness {
    let reach = format!("127.0.0.1:{}", reach_port());
    Harness::start_with(
        name,
        &[
            ("OCTET_WAIT_UNIT_MS", "20"),
            ("OCTET_API_RETRY_MS", "5"),
            ("OCTET_REACH_ADDRESS", &reach),
            ("OCTET_RUNNER_IDLE_SECS", "3"),
            ("OCTET_ENGINE_IDLE_SECS", "3"),
        ],
    )
    .await
}

/// The time `seconds` from now, as the services write it.
fn epoch_in(seconds: i64) -> i64 {
    Utc::now().timestamp() + seconds
}

fn infos(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::Info { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// Octet's own messages in these events.
fn carried(events: &[Event]) -> usize {
    count(events, |kind| {
        matches!(kind, EventKind::UserMessage { text, by_octet: true, .. }
        if text == "Carry on from where you stopped.")
    })
}

async fn waiting(h: &Harness, thread: &str) -> Waiting {
    h.wait_for(thread, |snapshot| snapshot.meta.waiting.is_some()).await.meta.waiting.unwrap()
}

/// Wait for a line of the thread that contains `words`.
async fn line(h: &mut Harness, thread: &str, words: &str) -> Vec<Event> {
    h.until(thread, |kind| matches!(kind, EventKind::Info { text } if text.contains(words))).await
}

/// Wait for the next turn of the thread to end, Octet's own included.
async fn next_turn(h: &mut Harness, thread: &str) -> Vec<Event> {
    h.until(thread, |kind| matches!(kind, EventKind::TurnCompleted { .. })).await
}

async fn switch(h: &Harness, change: impl FnOnce(&mut octet_core::proto::Settings)) {
    let mut settings = h.client.settings().await.unwrap();
    change(&mut settings);
    h.client.set_settings(settings).await.unwrap();
}

fn hooks_file(h: &Harness) {
    let line =
        if cfg!(windows) { "echo %OCTET_EVENT%> usage.txt" } else { "echo \"$OCTET_EVENT\" > usage.txt" };
    let hooks = serde_json::json!({ "hooks": [{ "on": "out_of_usage", "run": line }] });
    std::fs::write(h.paths.hooks_file(), hooks.to_string()).unwrap();
}

async fn file_appears(path: &std::path::Path) -> String {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        if let Ok(text) = std::fs::read_to_string(path) {
            if !text.trim().is_empty() {
                return text;
            }
        }
        assert!(tokio::time::Instant::now() < deadline, "{} never appeared", path.display());
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn alerted(h: &Harness, thread: &str, title: &str) -> bool {
    h.alerts.iter().any(|(from, said, _)| from.as_deref() == Some(thread) && said.starts_with(title))
}

/// Test 1: A limit that resets in a few seconds, failover off: the thread waits
/// (in its meta, with a line, in `octet threads`), then carries on by itself
/// and finishes; the usage hook fired and the alert says when.
#[tokio::test(flavor = "multi_thread")]
async fn a_limit_that_resets_soon_is_waited_for_and_carried_on_from() {
    let mut h = start("carry-limit").await;
    hooks_file(&h);
    let account = h.account("claude", "main").await;
    let thread = h.thread().await;
    h.set_failing(&account, Some(&format!("limit {}", epoch_in(3))));

    let events = h.ask(&thread, "hello").await;
    assert_eq!(stop_reason(&events), StopReason::Failed);
    assert_eq!(errors(&events).first().map(|(kind, _)| *kind), Some(ErrorKind::Limit));
    let wait = waiting(&h, &thread).await;
    assert_eq!((wait.reason, wait.attempt), (WaitReason::Limit, 1));
    assert!(wait.until.is_some_and(|until| until > Utc::now()), "{wait:?}");
    let said = line(&mut h, &thread, "Octet will carry on by itself").await;
    assert!(
        infos(&said).iter().any(|text| text.contains("when the limit of “main” resets")),
        "{:?}",
        infos(&said)
    );
    assert!(alerted(&h, &thread, "Waiting until"), "{:?}", h.alerts);
    assert!(!alerted(&h, &thread, "Stopped with a problem"), "{:?}", h.alerts);
    assert_eq!(file_appears(&h.project.join("usage.txt")).await.trim(), "out_of_usage");

    // The command line says so, and its JSON carries the wait.
    let (ok, listed) = h.octet(&["threads"]);
    assert!(ok && listed.contains("waiting until"), "{listed}");
    let (ok, json) = h.octet(&["threads", "--json"]);
    assert!(ok, "{json}");
    let threads: Vec<ThreadSnapshot> = serde_json::from_str(&json).unwrap();
    let listed = threads.iter().find(|t| t.meta.id == thread).unwrap();
    assert_eq!(listed.meta.waiting.as_ref().map(|w| w.reason), Some(WaitReason::Limit));

    // Once the limit has reset, Octet carries on by itself.
    let events = next_turn(&mut h, &thread).await;
    assert_eq!(carried(&events), 1, "{events:?}");
    assert_eq!(stop_reason(&events), StopReason::Completed);
    assert_eq!(answer(&events), "You said: Carry on from where you stopped.");
    let after = h.wait_idle(&thread).await;
    assert_eq!((after.meta.waiting.is_none(), after.meta.carried_on), (true, 1));
    // As it is stored, for a window that opens the thread later.
    assert_eq!(carried(&h.history(&thread).await), 1);
    h.finish().await;
}

/// Test 2: Two accounts, failover on: the thread moves to the second first; when
/// both are used up it waits for the earlier reset and carries on there.
#[tokio::test(flavor = "multi_thread")]
async fn with_failover_it_moves_on_first_then_waits_for_the_earliest_reset() {
    let mut h = start("carry-failover").await;
    let first = h.account("claude", "first").await;
    let second = h.account("claude", "second").await;
    switch(&h, |settings| settings.failover = true).await;
    let thread = h.thread().await;
    h.set_failing(&first, Some(&format!("limit {}", epoch_in(600))));
    // Long enough to still be out when the thread gets there (moving on
    // takes a few seconds), short enough for the test.
    h.set_failing(&second, Some(&format!("limit {}", epoch_in(15))));

    let events = h.ask(&thread, "hello").await;
    assert_eq!(stop_reason(&events), StopReason::Failed, "{events:?}");
    assert!(
        infos(&events).iter().any(|text| text.contains("Carrying on with the account “second”")),
        "{:?}",
        infos(&events)
    );
    let wait = waiting(&h, &thread).await;
    assert_eq!(wait.reason, WaitReason::Limit);
    assert!(wait.message.contains("“second”"), "{}", wait.message);
    assert!(wait.until.unwrap() < Utc::now() + chrono::Duration::seconds(60), "the earlier reset: {wait:?}");
    assert!(alerted(&h, &thread, "Waiting until"), "{:?}", h.alerts);
    assert!(!alerted(&h, &thread, "Out of usage"), "one alert, not two: {:?}", h.alerts);

    let events = next_turn(&mut h, &thread).await;
    assert_eq!((carried(&events), stop_reason(&events)), (1, StopReason::Completed), "{events:?}");
    assert_eq!(h.snapshot(&thread).await.meta.account.as_deref(), Some(second.id.as_str()));
    h.finish().await;
}

/// Test 3: A reset further away than `longest-wait`: no wait, and the line says
/// why and what changes it.
#[tokio::test(flavor = "multi_thread")]
async fn a_reset_further_away_than_the_longest_wait_is_not_waited_for() {
    let mut h = start("carry-far").await;
    let account = h.account("claude", "main").await;
    let (ok, said) = h.octet(&["settings", "longest-wait", "6h"]);
    assert!(ok && said.contains("longest-wait is now 6h"), "{said}");
    assert_eq!(h.client.settings().await.unwrap().longest_wait, LongestWait::SixHours);
    let (_, listed) = h.octet(&["settings"]);
    assert!(listed.contains("longest-wait") && listed.contains("wait-for-reset"), "{listed}");
    let thread = h.thread().await;
    h.set_failing(&account, Some(&format!("limit {}", epoch_in(7 * 3600))));

    h.ask(&thread, "hello").await;
    let said = line(&mut h, &thread, "further away than Octet waits").await;
    let text = infos(&said).pop().unwrap();
    assert!(text.contains("(6 hours)") && text.contains("octet settings longest-wait"), "{text}");
    assert!(h.snapshot(&thread).await.meta.waiting.is_none());
    assert!(alerted(&h, &thread, "Out of usage"), "{:?}", h.alerts);

    // With no limit to the wait it waits.
    let (ok, said) = h.octet(&["settings", "longest-wait", "none"]);
    assert!(ok, "{said}");
    h.ask(&thread, "again").await;
    assert_eq!(waiting(&h, &thread).await.reason, WaitReason::Limit);
    let (ok, said) = h.octet(&["settings", "longest-wait", "forever-and-a-day"]);
    assert!(!ok && said.contains("6h, 24h, none"), "{said}");
    h.finish().await;
}

/// 4 and 5. A limit whose reset the service did not give, credit that ran
/// out, a key with no credit: no wait.
#[tokio::test(flavor = "multi_thread")]
async fn a_limit_without_a_reset_time_or_one_that_does_not_pass_is_not_waited_for() {
    let mut h = start("carry-never").await;
    let account = h.account("claude", "main").await;
    let thread = h.thread().await;

    h.set_failing(&account, Some("unknown"));
    h.ask(&thread, "hello").await;
    line(&mut h, &thread, "did not say when the limit resets").await;
    assert!(h.snapshot(&thread).await.meta.waiting.is_none());

    h.client.pause_account(&account.id, false).await.unwrap();
    h.set_failing(&account, Some("billing"));
    let events = h.ask(&thread, "hello").await;
    assert_eq!(errors(&events).first().map(|(kind, _)| *kind), Some(ErrorKind::Limit));
    line(&mut h, &thread, "does not reset by itself").await;
    assert!(h.snapshot(&thread).await.meta.waiting.is_none());

    // A key with no credit left (Octet's own loop).
    let api = h.fake_api();
    let key = h.api_account(&api, "anthropic-api", "api-a").await;
    let other = thread_on(&h, &key).await;
    let events = h.ask(&other, "[limit] hello").await;
    assert_eq!(errors(&events).first().map(|(kind, _)| *kind), Some(ErrorKind::Limit));
    line(&mut h, &other, "does not reset by itself").await;
    assert!(h.snapshot(&other).await.meta.waiting.is_none());
    h.finish().await;
}

/// 6 and 10. A busy service: 30 seconds (shortened), then 60, 120, 240;
/// after four times Octet stops with a plain failure and an alert. A
/// message of the user's lets it carry on four times again.
#[tokio::test(flavor = "multi_thread")]
async fn a_busy_service_is_tried_four_times_with_longer_waits() {
    let mut h = start("carry-busy").await;
    let account = h.account("claude", "main").await;
    let thread = h.thread().await;
    h.set_failing(&account, Some("overloaded"));

    let events = h.ask(&thread, "hello").await;
    assert_eq!(errors(&events).first().map(|(kind, _)| *kind), Some(ErrorKind::Overloaded));
    let events = line(&mut h, &thread, "Octet carried on by itself 4 times").await;
    let said = infos(&events);
    for wait in ["30 seconds", "1 minute", "2 minutes", "4 minutes"] {
        assert!(
            said.iter().any(|text| text.contains("is busy. Octet will try again in")
                && text.ends_with(&format!("{wait}."))),
            "{wait}: {said:?}"
        );
    }
    assert_eq!(carried(&events), 4, "{said:?}");
    let after = h.wait_for(&thread, |s| !s.meta.status.is_busy()).await;
    assert_eq!((after.meta.waiting.is_none(), after.meta.carried_on), (true, 4));
    assert!(alerted(&h, &thread, "Gave up carrying on"), "{:?}", h.alerts);
    // The short waits raised no alert of their own.
    assert!(!alerted(&h, &thread, "Waiting until"), "{:?}", h.alerts);

    // The user's own message: it may carry on four times again.
    h.ask(&thread, "try again").await;
    let wait = waiting(&h, &thread).await;
    assert_eq!((wait.reason, wait.attempt), (WaitReason::Overloaded, 1));
    h.set_failing(&account, None);
    let events = next_turn(&mut h, &thread).await;
    assert_eq!((carried(&events), stop_reason(&events)), (1, StopReason::Completed));
    h.finish().await;
}

/// Test 7: A lost connection: the checks go to a closed port, so it waits; once
/// something listens there it carries on after two good checks.
#[tokio::test(flavor = "multi_thread")]
async fn a_lost_connection_is_waited_for_until_it_is_back() {
    let mut h = start("carry-offline").await;
    let account = h.account("claude", "main").await;
    let thread = h.thread().await;
    h.set_failing(&account, Some("offline"));

    let events = h.ask(&thread, "hello").await;
    assert_eq!(errors(&events).first().map(|(kind, _)| *kind), Some(ErrorKind::Offline));
    let wait = waiting(&h, &thread).await;
    assert_eq!((wait.reason, wait.until), (WaitReason::Offline, None));
    line(&mut h, &thread, "It will carry on when the connection is back").await;
    h.set_failing(&account, None);
    // Many checks (one every 300 ms here) find nothing listening.
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(h.snapshot(&thread).await.meta.waiting.is_some(), "carried on with the connection still down");

    let listener =
        std::net::TcpListener::bind(("127.0.0.1", reach_port())).expect("the reserved port was taken");
    let events = next_turn(&mut h, &thread).await;
    assert_eq!((carried(&events), stop_reason(&events)), (1, StopReason::Completed), "{events:?}");
    drop(listener);
    h.finish().await;
}

/// Test 8: The wait survives the engine: stopped while a thread waits and started
/// after the time has passed, it carries on at once. And an engine with
/// nobody watching does not stop for idleness while a thread waits. (That
/// part watches the engine from outside, by whether its process lives: asking
/// it would be a visit, and a visit is a reason for it to stay.)
#[test]
fn a_wait_outlives_the_engine_and_keeps_it_up() {
    let alive_for = |alive: bool, pid: process::Seen, limit: Duration| {
        let deadline = std::time::Instant::now() + limit;
        while pid.runs() != alive {
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        true
    };
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let (paths, thread, pid) = runtime.block_on(async {
        let mut h = start("carry-restart").await;
        let account = h.account("claude", "main").await;
        let thread = h.thread().await;
        h.set_failing(&account, Some(&format!("limit {}", epoch_in(4))));
        h.ask(&thread, "hello").await;
        let wait = waiting(&h, &thread).await;
        octet_engine::stop_engine(&h.paths, false).await.unwrap();
        // Until after the time it was to carry on.
        let left = (wait.until.unwrap() - Utc::now()).to_std().unwrap_or_default();
        tokio::time::sleep(left + Duration::from_secs(1)).await;

        h.reconnect().await;
        h.client.subscribe(&thread, 0).await.unwrap();
        let after = h.wait_for(&thread, |s| s.meta.waiting.is_none() && s.meta.carried_on == 1).await;
        assert_eq!(after.meta.carried_on, 1);
        // The worker starts again first, so the turn may not have begun yet.
        let deadline = tokio::time::Instant::now() + PATIENCE;
        let history = loop {
            let history = h.history(&thread).await;
            if carried(&history) == 1 && stop_reason(&history) == StopReason::Completed {
                break history;
            }
            assert!(tokio::time::Instant::now() < deadline, "it never carried on: {history:?}");
            tokio::time::sleep(Duration::from_millis(200)).await;
        };
        assert_eq!(carried(&history), 1, "{history:?}");
        assert!(h.wait_idle(&thread).await.meta.waiting.is_none());

        // A long wait next, and then nobody watching.
        h.set_failing(&account, Some(&format!("limit {}", epoch_in(3600))));
        h.ask(&thread, "hello").await;
        waiting(&h, &thread).await;
        // Seen as it answers.
        let pid = process::Seen::now(h.client.status().await.unwrap().pid);
        (h.paths.clone(), thread, pid)
    });
    runtime.shutdown_timeout(Duration::from_secs(5));
    let _stop = StopAtEnd(paths.root().to_path_buf());

    // Well past the engine's (and the worker's) idle time in these tests
    // (3 s): it stays, a thread waits.
    std::thread::sleep(Duration::from_secs(10));
    assert!(pid.runs(), "the engine stopped while a thread waits");

    // The wait cancelled, there is no reason to stay.
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let (client, _notifications) =
            octet_engine::connect_existing(&paths).await.unwrap().expect("the engine is gone");
        assert_eq!(client.status().await.unwrap().pid, pid.pid);
        client.cancel_wait(&thread).await.unwrap();
        let kept = client.threads(false).await.unwrap();
        assert!(kept.iter().all(|snapshot| snapshot.meta.waiting.is_none()), "{kept:?}");
    });
    runtime.shutdown_timeout(Duration::from_secs(5));
    assert!(alive_for(false, pid, Duration::from_secs(40)), "the engine stayed although nothing waits");
}

/// Stops the engine of a test that drops its harness on the way.
struct StopAtEnd(std::path::PathBuf);

impl Drop for StopAtEnd {
    fn drop(&mut self) {
        let _ = std::process::Command::new(octet_binary())
            .args(["engine", "stop"])
            .env("OCTET_HOME", &self.0)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

/// A new thread on this account (on its provider's own model), followed.
async fn thread_on(h: &Harness, account: &Account) -> String {
    let catalog = h.client.catalog(false).await.unwrap();
    let target = catalog
        .iter()
        .find(|entry| entry.provider == account.provider)
        .and_then(|entry| entry.default_target());
    let thread =
        h.client.create_thread(&h.project, target, Some(account.id.clone()), None).await.unwrap().meta.id;
    h.client.subscribe(&thread, 0).await.unwrap();
    thread
}

/// Start a long wait for a limit on `thread` (its account fails until then).
async fn long_wait(h: &mut Harness, account: &Account, thread: &str) {
    h.set_failing(account, Some(&format!("limit {}", epoch_in(3600))));
    h.ask(thread, "hello").await;
    waiting(h, thread).await;
}

/// Test 9: What ends a wait: a message of the user's (sent as usual), Stop,
/// `CancelWait`, archiving, the account going, switching `wait-for-reset`
/// off; `ContinueNow` carries on at once, and so does choosing another
/// account.
#[tokio::test(flavor = "multi_thread")]
async fn a_wait_ends_when_the_user_says_so() {
    let mut h = start("carry-cancel").await;
    let account = h.account("claude", "main").await;
    let spare = h.account("claude", "spare").await;
    let thread = h.thread().await;

    // A message of the user's.
    long_wait(&mut h, &account, &thread).await;
    h.set_failing(&account, None);
    let events = h.ask(&thread, "never mind").await;
    assert_eq!(answer(&events), "You said: never mind");
    assert!(h.snapshot(&thread).await.meta.waiting.is_none());

    // Stop.
    long_wait(&mut h, &account, &thread).await;
    h.client.interrupt(&thread).await.unwrap();
    line(&mut h, &thread, "You stopped the thread").await;
    assert!(h.snapshot(&thread).await.meta.waiting.is_none());

    // `CancelWait`.
    long_wait(&mut h, &account, &thread).await;
    h.client.cancel_wait(&thread).await.unwrap();
    line(&mut h, &thread, "the wait was cancelled").await;
    assert!(h.snapshot(&thread).await.meta.waiting.is_none());
    assert!(h.client.continue_now(&thread).await.is_err(), "nothing to carry on with");

    // `ContinueNow`: at once, as Octet's own message.
    long_wait(&mut h, &account, &thread).await;
    h.set_failing(&account, None);
    h.client.continue_now(&thread).await.unwrap();
    let events = next_turn(&mut h, &thread).await;
    assert_eq!((carried(&events), stop_reason(&events)), (1, StopReason::Completed));

    // Choosing another account: the wait ends and it carries on there.
    long_wait(&mut h, &account, &thread).await;
    h.client.set_account(&thread, Some(spare.id.clone())).await.unwrap();
    let events = next_turn(&mut h, &thread).await;
    assert_eq!((carried(&events), stop_reason(&events)), (1, StopReason::Completed));
    assert!(h.snapshot(&thread).await.meta.waiting.is_none());
    h.client.set_account(&thread, Some(account.id.clone())).await.unwrap();

    // Waiting switched off: every waiting thread stops waiting, with a line.
    let other = thread_on(&h, &account).await;
    long_wait(&mut h, &account, &thread).await;
    h.ask(&other, "hello").await;
    waiting(&h, &other).await;
    let (ok, said) = h.octet(&["settings", "wait-for-reset", "off"]);
    assert!(ok && said.contains("wait-for-reset is now off"), "{said}");
    line(&mut h, &thread, "Waiting to carry on was switched off").await;
    line(&mut h, &other, "Waiting to carry on was switched off").await;
    assert!(h.snapshot(&other).await.meta.waiting.is_none());
    // And while it is off, nothing waits.
    h.ask(&thread, "hello").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(h.snapshot(&thread).await.meta.waiting.is_none());
    switch(&h, |settings| settings.wait_for_reset = true).await;

    // The account going.
    long_wait(&mut h, &account, &thread).await;
    h.client.remove_account(&account.id).await.unwrap();
    line(&mut h, &thread, "was removed, so Octet will not carry on").await;
    assert!(h.snapshot(&thread).await.meta.waiting.is_none());

    // Archiving.
    let account = h.account("claude", "again").await;
    h.client.set_account(&other, Some(account.id.clone())).await.unwrap();
    long_wait(&mut h, &account, &other).await;
    h.client.archive(&other, true).await.unwrap();
    line(&mut h, &other, "The thread was archived").await;
    assert!(h.snapshot(&other).await.meta.waiting.is_none());
    h.finish().await;
}

/// Test 11: A bare 429 "temporary capacity issue" is the service being busy, not
/// the account's limit: with failover on, the thread stays where it is.
#[tokio::test(flavor = "multi_thread")]
async fn a_capacity_blip_does_not_move_the_thread_to_another_account() {
    let mut h = start("carry-blip").await;
    let first = h.account("claude", "first").await;
    h.account("claude", "second").await;
    switch(&h, |settings| settings.failover = true).await;
    let thread = h.thread().await;
    h.set_failing(&first, Some("blip"));

    let events = h.ask(&thread, "hello").await;
    assert_eq!(errors(&events).first().map(|(kind, _)| *kind), Some(ErrorKind::Overloaded));
    assert!(!infos(&events).iter().any(|text| text.contains("Carrying on with")), "{:?}", infos(&events));
    assert_eq!(waiting(&h, &thread).await.reason, WaitReason::Overloaded);
    let accounts = h.client.accounts().await.unwrap();
    let kept = accounts.iter().find(|a| a.id == first.id).unwrap();
    assert!(kept.exhausted_until.is_none(), "a blip is not the account's limit: {kept:?}");

    h.set_failing(&first, None);
    let events = next_turn(&mut h, &thread).await;
    assert_eq!((carried(&events), stop_reason(&events)), (1, StopReason::Completed));
    assert_eq!(h.snapshot(&thread).await.meta.account.as_deref(), Some(first.id.as_str()));
    h.finish().await;
}

/// The same with Codex: a limit with its window's reset, a busy server and
/// a connection that failed.
#[tokio::test(flavor = "multi_thread")]
async fn codex_is_carried_on_from_the_same_way() {
    let mut h = start("carry-codex").await;
    let account = h.account("codex", "main").await;
    let thread = h.thread().await;

    h.set_failing(&account, Some(&format!("limit {}", epoch_in(3))));
    let events = h.ask(&thread, "hello").await;
    assert_eq!(errors(&events).first().map(|(kind, _)| *kind), Some(ErrorKind::Limit));
    assert_eq!(waiting(&h, &thread).await.reason, WaitReason::Limit);
    let events = next_turn(&mut h, &thread).await;
    assert_eq!((carried(&events), stop_reason(&events)), (1, StopReason::Completed), "{events:?}");

    h.set_failing(&account, Some("overloaded"));
    let events = h.ask(&thread, "more").await;
    assert_eq!(errors(&events).first().map(|(kind, _)| *kind), Some(ErrorKind::Overloaded));
    assert_eq!(waiting(&h, &thread).await.reason, WaitReason::Overloaded);
    h.client.cancel_wait(&thread).await.unwrap();

    h.set_failing(&account, Some("offline"));
    let events = h.ask(&thread, "more").await;
    assert_eq!(errors(&events).first().map(|(kind, _)| *kind), Some(ErrorKind::Offline));
    assert_eq!(waiting(&h, &thread).await.until, None);
    h.client.cancel_wait(&thread).await.unwrap();

    h.set_failing(&account, Some("blip"));
    let events = h.ask(&thread, "more").await;
    assert_eq!(errors(&events).first().map(|(kind, _)| *kind), Some(ErrorKind::Overloaded));
    h.finish().await;
}

/// Octet's own loop: a service that stays busy beyond its six tries is
/// waited for too, and the request is made again afterwards.
#[tokio::test(flavor = "multi_thread")]
async fn a_service_reached_with_a_key_that_stays_busy_is_tried_again_later() {
    let mut h = start("carry-api").await;
    let api = h.fake_api();
    let key = h.api_account(&api, "anthropic-api", "api-a").await;
    let thread = thread_on(&h, &key).await;

    let events = h.ask(&thread, "[busy] hello").await;
    let (kind, message) = errors(&events).pop().unwrap();
    assert_eq!(kind, ErrorKind::Overloaded, "{message}");
    assert!(message.contains("Octet tried 6 times"), "{message}");
    assert_eq!(waiting(&h, &thread).await.reason, WaitReason::Overloaded);
    // The newest message is Octet's own, which the stand-in answers.
    let events = next_turn(&mut h, &thread).await;
    assert_eq!((carried(&events), stop_reason(&events)), (1, StopReason::Completed), "{events:?}");
    h.finish().await;
}

/// `octet run` on a thread that goes into a wait ends with exit code 3.
#[tokio::test(flavor = "multi_thread")]
async fn octet_run_says_when_octet_waits_to_carry_on() {
    let h = start("carry-run").await;
    let account = h.account("claude", "main").await;
    h.set_failing(&account, Some("overloaded"));
    let output = std::process::Command::new(octet_binary())
        .args(["run", "hello"])
        .current_dir(&h.project)
        .env("OCTET_HOME", h.paths.root())
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(3), "{said}");
    assert!(
        said.contains("is busy. Octet will try again in 30 seconds.") && said.contains("waiting to carry on"),
        "{said}"
    );
    for thread in h.client.threads(false).await.unwrap() {
        let _ = h.client.cancel_wait(&thread.meta.id).await;
    }
    h.finish().await;
}

/// Unchecking automatic continuation keeps the wait card without auto-starting
/// when the limit resets; re-checking carries on, and automatic carry-on never
/// clears the user's unsent draft.
#[tokio::test(flavor = "multi_thread")]
async fn wait_auto_continue_toggle_and_draft_preservation() {
    let mut h = start("carry-auto-draft").await;
    let account = h.account("claude", "main").await;
    let thread = h.thread().await;

    // 1. Hit a limit that resets soon (with headroom for runner startup under
    //    parallel tests); wait starts with `auto_continue == true`.
    h.set_failing(&account, Some(&format!("limit {}", epoch_in(6))));
    let events = h.ask(&thread, "start work").await;
    assert_eq!(errors(&events).first().map(|(kind, _)| *kind), Some(ErrorKind::Limit));
    let w = waiting(&h, &thread).await;
    assert_eq!(w.reason, WaitReason::Limit);
    assert!(w.auto_continue, "wait should default to auto_continue = true");
    let until = w.until.expect("limit wait should have a reset time");

    // 2. Save an unsent draft while waiting, and disable automatic continuation.
    let draft_text = "Wait, also check the edge case before shipping.";
    h.client.set_thread_draft(&thread, draft_text, Utc::now()).await.unwrap();
    h.client.set_wait_auto_continue(&thread, false).await.unwrap();
    let paused = h.snapshot(&thread).await.meta.waiting.expect("wait should stay visible when unchecked");
    assert!(!paused.auto_continue);

    // 3. Even after the limit resets and the account stops failing, Octet must
    //    not carry on automatically while `auto_continue` is false.
    h.set_failing(&account, None);
    let wait_past = (until - Utc::now()).to_std().unwrap_or(Duration::ZERO) + Duration::from_secs(2);
    tokio::time::sleep(wait_past).await;
    let still_paused = h.snapshot(&thread).await;
    assert!(
        still_paused.meta.waiting.as_ref().is_some_and(|w| !w.auto_continue),
        "thread should still be waiting with auto_continue = false"
    );
    assert_eq!(still_paused.meta.carried_on, 0);
    assert_eq!(
        still_paused.draft.as_ref().map(|d| d.text.as_str()),
        Some(draft_text),
        "draft must remain while paused"
    );

    // 4. Re-enabling `auto_continue` after reset carries on right away and
    //    preserves the user's unsent draft.
    h.client.set_wait_auto_continue(&thread, true).await.unwrap();
    let events = next_turn(&mut h, &thread).await;
    assert_eq!((carried(&events), stop_reason(&events)), (1, StopReason::Completed), "{events:?}");
    let after = h.wait_idle(&thread).await;
    assert!(after.meta.waiting.is_none());
    assert_eq!(
        after.draft.as_ref().map(|d| d.text.as_str()),
        Some(draft_text),
        "automatic carry-on must not clear the user's unsent draft"
    );
    h.finish().await;
}
