//! Reading an account's limits without a thread (`Request::UsageCheck`),
//! against the stand-in: Codex's `account/rateLimits/read` and Claude
//! Code's `get_usage` on a start of their own, the accounts that cannot be
//! asked, every account at once with a slow one among them, and nothing
//! left running afterwards.

mod common;

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use common::process::Seen;
use common::*;
use octet_core::model::{Account, AccountKind, AccountSpend};
use octet_core::proto::Notification;
use octet_engine::NewAccount;

/// The overall limit of a check (`usage_check::LIMIT` in the engine).
const LIMIT: Duration = Duration::from_secs(20);

/// How the stand-in answers `get_usage` for this account (`good`, `silent`,
/// anything else an error), or Codex's limits (`silent`, `error`).
fn usage_cue(h: &Harness, account: &Account, file: &str, how: &str) {
    std::fs::write(h.login_folder(account).join(file), how).unwrap();
}

/// The stand-in plays an Antigravity without `--settings` in its help.
fn old_agy(h: &Harness) {
    std::fs::write(h.paths.root().join("fake-agy-no-settings"), "").unwrap();
}

fn find(accounts: &[Account], id: &str) -> Account {
    accounts.iter().find(|account| account.id == id).cloned().expect("the account is listed")
}

fn windows(account: &Account) -> Vec<(String, Option<f64>)> {
    account.usage.iter().map(|window| (window.name.clone(), window.used_percent)).collect()
}

/// The stand-ins that were asked for limits without a thread: Codex's
/// `codex-limits`, Claude Code's `get_usage` control requests.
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

/// The starts of Claude Code that were asked `initialize` while the cue
/// `fake-claude-usage` said `cue` (the stand-in writes them down as
/// `claude-initialize`), with whether its sign-in was already erased.
fn starts(h: &Harness, cue: &str) -> Vec<(Seen, bool)> {
    h.fake_record()
        .into_iter()
        .filter(|entry| entry["who"] == "claude-initialize" && entry["usage"] == cue)
        .map(|entry| {
            let pid = entry["pid"].as_u64().expect("the record says the process number") as u32;
            let at = entry["at_ms"].as_u64().expect("the record says when");
            (Seen::new(pid, UNIX_EPOCH + Duration::from_millis(at)), entry["erased"] == true)
        })
        .collect()
}

/// Wait for background Claude Code model catalog discovery (started when the
/// account is added) to finish before asserting exact `claude-initialize` counts.
async fn wait_claude_catalog(h: &Harness) {
    let deadline = Instant::now() + PATIENCE;
    while !h
        .client
        .catalog(false)
        .await
        .unwrap()
        .iter()
        .any(|c| c.provider == "claude" && c.models.iter().any(|m| m.id == "default"))
    {
        assert!(Instant::now() < deadline, "stand-in claude catalog never arrived");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// None of these stand-ins runs any more (it may take the system a moment).
async fn none_left(seen: &[Seen]) {
    assert!(!seen.is_empty(), "nothing was asked");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while seen.iter().any(Seen::runs) {
        assert!(tokio::time::Instant::now() < deadline, "a stand-in still runs after its check: {seen:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// No message was sent to any stand-in: no turn ran.
fn no_message(h: &Harness) {
    let sent: Vec<_> = h
        .fake_record()
        .into_iter()
        .filter(|entry| entry.get("message").is_some() || entry["method"] == "turn/start")
        .collect();
    assert!(sent.is_empty(), "a message was sent: {sent:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_codex_accounts_limits_arrive_without_a_thread() {
    let mut h = Harness::start("uc-codex").await;
    let account = h.account("codex", "work").await;
    let listed = find(&h.client.accounts().await.unwrap(), &account.id);
    assert!(listed.usage_check, "a Codex subscription can be checked");
    assert!(listed.usage.is_empty() && listed.usage_checked_at.is_none());

    let before = chrono::Utc::now();
    let checked = find(&h.client.usage_check(Some(&account.id)).await.unwrap(), &account.id);
    assert_eq!(windows(&checked), [("5 hour".to_string(), Some(12.0)), ("weekly".to_string(), Some(40.0))]);
    let stamped = checked.usage_checked_at.expect("the time of the reading");
    assert!(stamped >= before, "{stamped} {before}");
    assert!(checked.exhausted_until.is_none() && checked.limit_resets_at.is_none());
    assert!(checked.usage_check);
    // Every window is told, as of any change of an account.
    let told = h
        .notice(|notice| {
            matches!(notice, Notification::Accounts(accounts)
                if accounts.iter().any(|known| known.id == account.id && known.usage_checked_at.is_some()))
        })
        .await;
    let Notification::Accounts(told) = told else { unreachable!() };
    assert_eq!(find(&told, &account.id).usage_checked_at, Some(stamped));
    // Without a thread or a message, and the stand-in is gone.
    assert!(h.client.threads(true).await.unwrap().is_empty());
    no_message(&h);
    none_left(&asked(&h, "codex-limits")).await;

    // While a thread of the account works, a check goes on beside it.
    let thread = h.thread().await;
    h.hold(true);
    h.client.send(&thread, "[slow] keep going").await.unwrap();
    h.wait_for(&thread, |snapshot| snapshot.meta.status.is_busy()).await;
    let beside = find(&h.client.usage_check(Some(&account.id)).await.unwrap(), &account.id);
    assert!(beside.usage_checked_at.unwrap() > stamped);
    assert!(h.snapshot(&thread).await.meta.status.is_busy(), "the turn was not disturbed");
    h.hold(false);
    let turn = h.turn(&thread).await;
    assert!(errors(&turn).is_empty(), "{turn:?}");

    // A thread's own reading stamps the time too (another account, never
    // checked).
    let other = h.account("codex", "other").await;
    let other_thread = h.client.create_thread(&h.project, None, Some(other.id.clone()), None).await.unwrap();
    h.client.subscribe(&other_thread.meta.id, 0).await.unwrap();
    h.ask(&other_thread.meta.id, "hello").await;
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while find(&h.client.accounts().await.unwrap(), &other.id).usage_checked_at.is_none() {
        assert!(tokio::time::Instant::now() < deadline, "a thread's reading did not stamp the time");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // A check takes the limits in as a thread does: a limit the program
    // says is reached sets the account aside until it resets, and a later
    // reading that says it is not frees it again.
    let resets = chrono::Utc::now().timestamp() + 3600;
    h.set_failing(&account, Some(&format!("limit {resets}")));
    let out = find(&h.client.usage_check(Some(&account.id)).await.unwrap(), &account.id);
    assert_eq!(out.limit_resets_at.map(|at| at.timestamp()), Some(resets));
    assert_eq!(out.exhausted_until, out.limit_resets_at);
    h.set_failing(&account, None);
    let back = find(&h.client.usage_check(Some(&account.id)).await.unwrap(), &account.id);
    assert!(back.exhausted_until.is_none() && back.limit_resets_at.is_none());
    none_left(&asked(&h, "codex-limits")).await;

    // A Codex that refuses leaves the reading and its time as they were.
    usage_cue(&h, &account, "fake-codex-usage", "error");
    let refused = find(&h.client.usage_check(Some(&account.id)).await.unwrap(), &account.id);
    assert_eq!(
        (refused.usage.clone(), refused.usage_checked_at),
        (back.usage.clone(), back.usage_checked_at)
    );
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_code_answers_stays_silent_or_refuses_and_only_an_answer_counts() {
    let h = Harness::start("uc-claude").await;
    let account = h.account("claude", "main").await;
    assert!(find(&h.client.accounts().await.unwrap(), &account.id).usage_check);

    // It answers: the windows are shown, nothing more.
    usage_cue(&h, &account, "fake-claude-usage", "good");
    let checked = find(&h.client.usage_check(Some(&account.id)).await.unwrap(), &account.id);
    assert_eq!(
        windows(&checked),
        [
            ("5 hour".to_string(), Some(42.0)),
            ("weekly".to_string(), Some(7.5)),
            ("weekly (Fake Opus)".to_string(), Some(90.0)),
            // `model_scoped`: one model's own weekly allowance.
            ("weekly (Fable)".to_string(), Some(55.0)),
        ]
    );
    let stamped = checked.usage_checked_at.expect("the time of the reading");
    assert!(checked.exhausted_until.is_none() && checked.limit_resets_at.is_none());

    // It stays silent: the old reading and its time stay, and the request
    // is still answered well within the limit.
    usage_cue(&h, &account, "fake-claude-usage", "silent");
    let started = Instant::now();
    let quiet = find(&h.client.usage_check(Some(&account.id)).await.unwrap(), &account.id);
    let took = started.elapsed();
    assert!(took < LIMIT, "{took:?}");
    assert_eq!((windows(&quiet), quiet.usage_checked_at), (windows(&checked), Some(stamped)));

    // It refuses (as a Claude Code that does not know `get_usage`): the same.
    usage_cue(&h, &account, "fake-claude-usage", "error");
    let started = Instant::now();
    let refused = find(&h.client.usage_check(Some(&account.id)).await.unwrap(), &account.id);
    assert!(started.elapsed() < Duration::from_secs(8), "a refusal is not waited out");
    assert_eq!((windows(&refused), refused.usage_checked_at), (windows(&checked), Some(stamped)));

    // Three asks, each with `skip_behaviors: true`, no thread, no message,
    // and no stand-in left running.
    let get_usage_entries: Vec<_> = h
        .fake_record()
        .into_iter()
        .filter(|entry| entry["who"] == "claude-control" && entry["request"]["subtype"] == "get_usage")
        .collect();
    assert_eq!(get_usage_entries.len(), 3);
    assert!(
        get_usage_entries.iter().all(|entry| entry["request"]["skip_behaviors"] == true),
        "expected skip_behaviors: true on get_usage requests: {get_usage_entries:?}"
    );
    let asks = asked(&h, "claude-control");
    assert_eq!(asks.len(), 3);
    assert!(h.client.threads(true).await.unwrap().is_empty());
    no_message(&h);
    none_left(&asks).await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn accounts_whose_programs_cannot_say_are_not_asked() {
    let h = Harness::start("uc-cannot").await;
    let api = h.fake_api();
    let key = h.api_account(&api, "openai-api", "api-a").await;
    // An Antigravity whose help names no `--settings` (older than its status
    // line for one session; see `agy_usage` for one that has it).
    old_agy(&h);
    let agy = h.account("antigravity", "agy").await;
    let listed = h.client.accounts().await.unwrap();
    assert!(!find(&listed, &key.id).usage_check && !find(&listed, &agy.id).usage_check);

    // Named: refused with a plain sentence.
    let refused = h.client.usage_check(Some(&key.id)).await.unwrap_err().to_string();
    assert!(refused.contains("OpenAI API only reports its limits while a thread runs."), "{refused}");
    let refused = h.client.usage_check(Some(&agy.id)).await.unwrap_err().to_string();
    assert!(refused.contains("Antigravity only reports its limits while a thread runs."), "{refused}");
    let unknown = h.client.usage_check(Some("acct-nobody")).await.unwrap_err().to_string();
    assert!(unknown.contains("There is no such account."), "{unknown}");

    // All of them: nothing to ask, so the list as it is, at once.
    let started = Instant::now();
    let all = h.client.usage_check(None).await.unwrap();
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(all.len(), 2);
    assert!(all.iter().all(|account| account.usage_checked_at.is_none() && account.usage.is_empty()));
    assert!(h
        .fake_record()
        .iter()
        .all(|entry| entry["who"] != "codex-limits" && entry["who"] != "claude-control"));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn every_account_at_once_with_a_slow_one_among_them() {
    let h = Harness::start("uc-all").await;
    let codex = h.account("codex", "work").await;
    let fast = h.account("claude", "fast").await;
    let slow = h.account("claude", "slow").await;
    let paused = h.account("claude", "paused").await;
    old_agy(&h);
    let agy = h.account("antigravity", "agy").await;
    usage_cue(&h, &fast, "fake-claude-usage", "good");
    usage_cue(&h, &slow, "fake-claude-usage", "silent");
    usage_cue(&h, &paused, "fake-claude-usage", "good");
    h.client.pause_account(&paused.id, true).await.unwrap();

    // Two requests for every account at once: one ask per account.
    let started = Instant::now();
    let (first, second) = tokio::join!(h.client.usage_check(None), h.client.usage_check(Some(&slow.id)));
    let took = started.elapsed();
    let (first, second) = (first.unwrap(), second.unwrap());
    assert!(took < LIMIT, "the whole is answered within the limit: {took:?}");
    assert_eq!(asked(&h, "codex-limits").len(), 1);
    assert_eq!(asked(&h, "claude-control").len(), 2, "the fast and the slow one, each once");

    // The others arrived; the slow one, the paused one and Antigravity are as
    // they were.
    for accounts in [&first, &second] {
        assert_eq!(windows(&find(accounts, &codex.id)).len(), 2);
        assert_eq!(windows(&find(accounts, &fast.id)).len(), 4);
        for quiet in [&slow, &paused, &agy] {
            let quiet = find(accounts, &quiet.id);
            assert!(quiet.usage.is_empty() && quiet.usage_checked_at.is_none(), "{quiet:?}");
        }
    }
    let shown: Vec<(String, bool)> =
        first.iter().map(|account| (account.label.clone(), account.usage_check)).collect();
    assert_eq!(
        shown,
        [
            ("work".to_string(), true),
            ("fast".to_string(), true),
            ("slow".to_string(), true),
            ("paused".to_string(), true),
            ("agy".to_string(), false),
        ]
    );
    no_message(&h);
    let mut all = asked(&h, "codex-limits");
    all.extend(asked(&h, "claude-control"));
    none_left(&all).await;
    // (The clock the record keeps is this computer's.)
    assert!(all.iter().all(|seen| seen.at <= SystemTime::now()));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn openrouter_and_moonshot_api_keys_report_spend_without_a_thread() {
    let h = Harness::start("uc-api-spend").await;
    let api = h.fake_api();
    let or_limited = h.api_account(&api, "openrouter", "api-a").await;
    octet_accounts::secrets::set_api_key(&h.paths, "acct-or-unlimited", "sk-openrouter-unlimited-key")
        .unwrap();
    let or_unlimited = h
        .client
        .add_account(NewAccount {
            provider: "openrouter".into(),
            kind: AccountKind::ApiKey,
            label: "or-unlimited".into(),
            id: Some("acct-or-unlimited".into()),
            profile_dir: None,
            identity: None,
            base_url: Some(api.base("openrouter")),
        })
        .await
        .unwrap();
    let moonshot = h.api_account(&api, "moonshot-api", "api-b").await;
    let openai = h.api_account(&api, "openai-api", "api-funded").await;

    let listed = h.client.accounts().await.unwrap();
    assert!(find(&listed, &or_limited.id).usage_check);
    assert!(find(&listed, &or_unlimited.id).usage_check);
    assert!(find(&listed, &moonshot.id).usage_check);
    assert!(!find(&listed, &openai.id).usage_check);

    let before = chrono::Utc::now();
    let checked = h.client.usage_check(None).await.unwrap();

    let got_limited = find(&checked, &or_limited.id);
    assert_eq!(
        got_limited.spend,
        Some(AccountSpend {
            used: Some(12.5),
            limit: Some(50.0),
            remaining: Some(37.5),
            currency: "USD".into(),
            period: Some("monthly".into()),
        })
    );
    assert!(got_limited.usage_checked_at.is_some_and(|at| at >= before));

    let got_unlimited = find(&checked, &or_unlimited.id);
    assert_eq!(
        got_unlimited.spend,
        Some(AccountSpend {
            used: Some(4.25),
            limit: None,
            remaining: None,
            currency: "USD".into(),
            period: None,
        })
    );
    assert!(got_unlimited.usage_checked_at.is_some_and(|at| at >= before));

    let got_moonshot = find(&checked, &moonshot.id);
    assert_eq!(
        got_moonshot.spend,
        Some(AccountSpend {
            used: None,
            limit: None,
            remaining: Some(42.5),
            currency: "USD".into(),
            period: None,
        })
    );
    assert!(got_moonshot.usage_checked_at.is_some_and(|at| at >= before));

    let got_openai = find(&checked, &openai.id);
    assert!(!got_openai.usage_check);
    assert_eq!(got_openai.spend, None);
    assert_eq!(got_openai.usage_checked_at, None);

    assert!(h.client.threads(true).await.unwrap().is_empty());
    assert!(api.chats().is_empty());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_claude_code_whose_sign_in_ran_out_says_so_at_once() {
    let h = Harness::start("uc-claude-signed-out").await;
    let account = h.account("claude", "main").await;

    // First a healthy check.
    usage_cue(&h, &account, "fake-claude-usage", "good");
    let good = find(&h.client.usage_check(Some(&account.id)).await.unwrap(), &account.id);
    assert!(!good.signed_out && !good.usage_check_failed);
    let old_windows = windows(&good);
    assert!(!old_windows.is_empty());
    let old_stamped = good.usage_checked_at.expect("initial usage_checked_at");

    // Each signed-out state marks signed_out at once and keeps old windows/timestamp.
    for (cue, expects_get_usage) in
        [("signed-out", 0usize), ("expired", 0usize), ("refused", 1usize), ("old-signed-out", 1usize)]
    {
        usage_cue(&h, &account, "fake-claude-usage", cue);
        let before_asks = asked(&h, "claude-control").len();
        let started = Instant::now();
        let out = find(&h.client.usage_check(Some(&account.id)).await.unwrap(), &account.id);
        let took = started.elapsed();
        assert!(took < Duration::from_secs(5), "{cue} took {took:?}");
        assert!(out.signed_out, "{cue} should set signed_out");
        assert!(!out.usage_check_failed, "{cue} should clear usage_check_failed");
        assert_eq!(windows(&out), old_windows, "{cue} should keep old windows");
        assert_eq!(out.usage_checked_at, Some(old_stamped), "{cue} should keep old usage_checked_at");
        let after_asks = asked(&h, "claude-control").len();
        assert_eq!(
            after_asks - before_asks,
            expects_get_usage,
            "{cue} expected {expects_get_usage} get_usage request(s)"
        );
    }

    // Healthy again clears signed_out and refreshes usage_checked_at.
    tokio::time::sleep(Duration::from_millis(5)).await;
    usage_cue(&h, &account, "fake-claude-usage", "good");
    let recovered = find(&h.client.usage_check(Some(&account.id)).await.unwrap(), &account.id);
    assert!(!recovered.signed_out && !recovered.usage_check_failed);
    assert!(recovered.usage_checked_at.unwrap() > old_stamped);

    assert!(h.client.threads(true).await.unwrap().is_empty());
    no_message(&h);
    none_left(&asked(&h, "claude-control")).await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_the_service_refuses_is_told_at_the_first_check() {
    let h = Harness::start("uc-claude-revoked-erases").await;
    let account = h.account("claude", "main").await;
    wait_claude_catalog(&h).await;

    usage_cue(&h, &account, "fake-claude-usage", "good");
    let good = find(&h.client.usage_check(Some(&account.id)).await.unwrap(), &account.id);
    assert!(!good.signed_out && !good.usage_check_failed);
    let old_windows = windows(&good);
    assert!(!old_windows.is_empty());
    let old_stamped = good.usage_checked_at.expect("initial usage_checked_at");

    // The first start still names the plan and answers `get_usage` without
    // limits, then erases its sign-in; the second start says signed out.
    usage_cue(&h, &account, "fake-claude-usage", "revoked-erases");
    let before_asks = asked(&h, "claude-control").len();
    let started = Instant::now();
    let out = find(&h.client.usage_check(Some(&account.id)).await.unwrap(), &account.id);
    let took = started.elapsed();
    assert!(took < Duration::from_secs(5), "{took:?}");
    assert!(out.signed_out, "one check says signed out");
    assert!(!out.usage_check_failed);
    assert_eq!(windows(&out), old_windows);
    assert_eq!(out.usage_checked_at, Some(old_stamped));

    let asks = asked(&h, "claude-control");
    assert_eq!(asks.len() - before_asks, 1, "exactly one get_usage");
    let started_now = starts(&h, "revoked-erases");
    assert_eq!(
        started_now.iter().map(|(_, erased)| *erased).collect::<Vec<_>>(),
        [false, true],
        "two starts of Claude Code: the one asked get_usage, then one already signed out"
    );

    assert!(h.client.threads(true).await.unwrap().is_empty());
    no_message(&h);
    let mut all: Vec<Seen> = asks;
    all.extend(started_now.into_iter().map(|(seen, _)| seen));
    none_left(&all).await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_check_without_a_reading_is_marked_and_a_reading_clears_it() {
    let h = Harness::start("uc-claude-failed").await;
    let account = h.account("claude", "main").await;
    wait_claude_catalog(&h).await;

    // Seed with a good reading so we can verify old windows are kept.
    usage_cue(&h, &account, "fake-claude-usage", "good");
    let good = find(&h.client.usage_check(Some(&account.id)).await.unwrap(), &account.id);
    assert!(!good.usage_check_failed && !good.signed_out);
    let old_windows = windows(&good);
    assert!(!old_windows.is_empty());

    // `revoked` still says signed in at a second start, so it costs two;
    // `silent` and `error` never start a second program.
    for (cue, expected_starts) in [("revoked", 2usize), ("silent", 1), ("error", 1)] {
        usage_cue(&h, &account, "fake-claude-usage", cue);
        let before = starts(&h, cue).len();
        let checked = find(&h.client.usage_check(Some(&account.id)).await.unwrap(), &account.id);
        assert!(checked.usage_check_failed, "{cue} should set usage_check_failed");
        assert!(!checked.signed_out, "{cue} should not set signed_out");
        assert_eq!(windows(&checked), old_windows, "{cue} should keep old windows");
        assert_eq!(starts(&h, cue).len() - before, expected_starts, "{cue}: starts of Claude Code");
    }

    // A good reading clears usage_check_failed.
    usage_cue(&h, &account, "fake-claude-usage", "good");
    let recovered = find(&h.client.usage_check(Some(&account.id)).await.unwrap(), &account.id);
    assert!(!recovered.usage_check_failed && !recovered.signed_out);
    none_left(&asked(&h, "claude-control")).await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_that_is_not_signed_in_marks_its_account() {
    let h = Harness::start("uc-claude-thread-auth").await;
    let account = h.account("claude", "main").await;
    let thread = h.client.create_thread(&h.project, None, Some(account.id.clone()), None).await.unwrap();
    h.client.subscribe(&thread.meta.id, 0).await.unwrap();

    h.client.send(&thread.meta.id, "[auth] hello").await.unwrap();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !find(&h.client.accounts().await.unwrap(), &account.id).signed_out {
        assert!(tokio::time::Instant::now() < deadline, "auth error did not mark account signed_out");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // A good usage check clears signed_out.
    usage_cue(&h, &account, "fake-claude-usage", "good");
    let recovered = find(&h.client.usage_check(Some(&account.id)).await.unwrap(), &account.id);
    assert!(!recovered.signed_out && !recovered.usage_check_failed);
    h.finish().await;
}
