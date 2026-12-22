//! Ending vendor programs gently so they are never cut off while saving a
//! renewed sign-in (`process::ShortRun` / `process::end_gently`): normal
//! checks, early signed-out exits, caller give-ups, and programs that never
//! end on their own; and a Codex account given up on is not joined into the
//! shared store while its program is still finishing.

mod common;

use std::time::{Duration, Instant, UNIX_EPOCH};

use common::process::Seen;
use common::*;
use octet_core::model::{Account, CodexSharing};

/// Shortened graces for this test binary so tests need not wait 5 s / 20 s,
/// and Codex accounts that may join (one test here is about that; the others
/// have one Codex account at most, which never joins).
const GRACES: [(&str, &str); 3] =
    [("OCTET_END_GRACE_MS", "900"), ("OCTET_GIVEN_UP_GRACE_MS", "5000"), ("OCTET_CODEX_JOINS", "on")];

fn cue(h: &Harness, account: &Account, file: &str, text: &str) {
    std::fs::write(h.login_folder(account).join(file), text).unwrap();
}

fn find(accounts: &[Account], id: &str) -> Account {
    accounts.iter().find(|account| account.id == id).cloned().expect("the account is listed")
}

fn saved_entries(h: &Harness, who: &str) -> Vec<serde_json::Value> {
    h.fake_record().into_iter().filter(|entry| entry["who"] == who && entry["saved"] == true).collect()
}

fn asked(h: &Harness, who: &str) -> Vec<Seen> {
    h.fake_record()
        .into_iter()
        .filter(|entry| match who {
            "codex-limits" => entry["who"] == "codex-limits",
            _ => entry["who"] == "claude-control" && entry["request"]["subtype"] == "get_usage",
        })
        .map(|entry| {
            let pid = entry["pid"].as_u64().expect("the record says the process number") as u32;
            let at = entry["at_ms"].as_u64().expect("the record says when");
            Seen::new(pid, UNIX_EPOCH + Duration::from_millis(at))
        })
        .collect()
}

async fn none_left(seen: &[Seen]) {
    assert!(!seen.is_empty(), "nothing was asked");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while seen.iter().any(Seen::runs) {
        assert!(tokio::time::Instant::now() < deadline, "a stand-in still runs after its check: {seen:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_and_codex_checks_let_the_program_finish_saving() {
    let h = Harness::start_with("ge-saves", &GRACES).await;

    // Claude Code: answered check lets it finish saving after stdin closes.
    let claude = h.account("claude", "claude").await;
    cue(&h, &claude, "fake-claude-usage", "good");
    cue(&h, &claude, "fake-saves-on-exit", "300");
    let checked = find(&h.client.usage_check(Some(&claude.id)).await.unwrap(), &claude.id);
    assert!(!checked.usage.is_empty(), "reading arrived");
    assert!(!saved_entries(&h, "claude").is_empty(), "Claude stand-in finished saving before exit");
    none_left(&asked(&h, "claude-control")).await;

    // Codex: answered check lets it finish saving after stdin closes.
    let codex = h.account("codex", "codex").await;
    cue(&h, &codex, "fake-saves-on-exit", "300");
    let checked = find(&h.client.usage_check(Some(&codex.id)).await.unwrap(), &codex.id);
    assert!(!checked.usage.is_empty(), "reading arrived");
    assert!(!saved_entries(&h, "codex").is_empty(), "Codex stand-in finished saving before exit");
    none_left(&asked(&h, "codex-limits")).await;

    // Signed-out Claude Code: the early signed-out path lets it finish too.
    let signed_out = h.account("claude", "out").await;
    let before_saved = saved_entries(&h, "claude").len();
    cue(&h, &signed_out, "fake-claude-usage", "signed-out");
    cue(&h, &signed_out, "fake-saves-on-exit", "300");
    let checked = find(&h.client.usage_check(Some(&signed_out.id)).await.unwrap(), &signed_out.id);
    assert!(checked.signed_out, "marked signed out");
    assert!(
        saved_entries(&h, "claude").len() > before_saved,
        "early signed-out path let the stand-in finish saving"
    );

    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn giving_up_on_a_silent_claude_code_does_not_cut_it_off() {
    let h = Harness::start_with("ge-giveup", &GRACES).await;
    let claude = h.account("claude", "silent").await;
    cue(&h, &claude, "fake-claude-usage", "silent");
    cue(&h, &claude, "fake-saves-on-exit", "400");

    let started = Instant::now();
    let checked = find(&h.client.usage_check(Some(&claude.id)).await.unwrap(), &claude.id);
    let took = started.elapsed();
    assert!(checked.usage_check_failed);
    // Answered when the 8 s `USAGE_CHECK_ANSWER` timeout expired, without
    // waiting for `given_up_grace`.
    assert!(took < Duration::from_secs(15), "took too long: {took:?}");

    // The stand-in was handed to the background grace task and writes its
    // `saved` line after the request has already returned.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while saved_entries(&h, "claude").is_empty() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "silent stand-in was cut off instead of being let finish saving"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    none_left(&asked(&h, "claude-control")).await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_never_ends_is_ended_once_its_grace_is_over() {
    let h = Harness::start_with("ge-never", &GRACES).await;
    let claude = h.account("claude", "hung").await;
    cue(&h, &claude, "fake-claude-usage", "good");
    cue(&h, &claude, "fake-never-ends", "");

    let started = Instant::now();
    let checked = find(&h.client.usage_check(Some(&claude.id)).await.unwrap(), &claude.id);
    let took = started.elapsed();
    assert!(!checked.usage.is_empty(), "reading still arrived");
    // Must not wait anywhere near the default 5 s grace (shortened to 900 ms).
    assert!(took < Duration::from_secs(4), "waited longer than answer time + grace: {took:?}");
    none_left(&asked(&h, "claude-control")).await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_renewal_marks_claude_signed_out_at_once() {
    let h = Harness::start_with("ge-refused", &GRACES).await;
    let claude = h.account("claude", "refused").await;
    cue(&h, &claude, "fake-claude-usage", "refused");

    let checked = find(&h.client.usage_check(Some(&claude.id)).await.unwrap(), &claude.id);
    assert!(checked.signed_out, "refused renewal should mark signed_out at once");
    assert!(!checked.usage_check_failed);
    none_left(&asked(&h, "claude-control")).await;
    h.finish().await;
}

async fn set_shared(h: &Harness, on: bool) {
    let mut settings = h.client.settings().await.unwrap();
    settings.codex_shared = on;
    h.client.set_settings(settings).await.unwrap();
}

async fn sharing(h: &Harness, account: &Account) -> Option<CodexSharing> {
    let accounts = h.client.accounts().await.unwrap();
    accounts.into_iter().find(|found| found.id == account.id).and_then(|found| found.sharing)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_codex_given_up_on_keeps_its_account_from_joining_until_it_has_ended() {
    let h = Harness::start_with("ge-join", &GRACES).await;
    // (Not joined before the check below has started.)
    set_shared(&h, false).await;
    let first = h.account("codex", "first").await;
    let second = h.account("codex", "second").await;
    // The second one's Codex never answers its limits, and takes 3 s to
    // save once its input is closed.
    cue(&h, &second, "fake-codex-usage", "silent");
    cue(&h, &second, "fake-saves-on-exit", "3000");

    let check = async {
        let started = Instant::now();
        let checked = find(&h.client.usage_check(Some(&second.id)).await.unwrap(), &second.id);
        (checked, started.elapsed())
    };
    let meanwhile = async {
        // Its Codex runs: now the accounts may join. The first one does;
        // the second waits for its Codex.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        while asked(&h, "codex-limits").is_empty() {
            assert!(tokio::time::Instant::now() < deadline, "the check never asked Codex");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        set_shared(&h, true).await;
    };
    let ((checked, took), ()) = tokio::join!(check, meanwhile);
    // Given up when the engine's 20 s limit was over, not after the grace.
    assert!(checked.usage_check_failed, "{checked:?}");
    assert!(took < Duration::from_secs(24), "took {took:?}");
    let given_up = Instant::now();
    let limits = asked(&h, "codex-limits");
    assert!(limits.iter().any(Seen::runs), "the given-up Codex should still be finishing: {limits:?}");
    assert_ne!(sharing(&h, &second).await, Some(CodexSharing::Shared), "joined while its Codex ran");

    // It joins, but only once its Codex has finished saving and ended.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let now = sharing(&h, &second).await;
        if now == Some(CodexSharing::Shared) {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "never joined: {now:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!limits.iter().any(Seen::runs), "joined while its given-up Codex still ran: {limits:?}");
    assert!(!saved_entries(&h, "codex").is_empty(), "joined before its Codex had finished saving");
    assert!(
        given_up.elapsed() >= Duration::from_secs(2),
        "joined {:?} after the give-up",
        given_up.elapsed()
    );
    assert_eq!(sharing(&h, &first).await, Some(CodexSharing::Shared));
    h.finish().await;
}
