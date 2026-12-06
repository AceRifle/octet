//! Two or more Codex accounts on one computer share one store of
//! conversations (`<octet home>/codex-shared`), so that a thread that moves
//! to another of them carries on in the same Codex conversation: when they
//! are joined, what a join moves, what is passed to every Codex of a joined
//! account, a hand-over that works and one that does not, the cases a join
//! leaves alone, a stop in the middle of a join, removing accounts, the
//! switch, and the login the user already had. The stand-in Codex keeps
//! its conversations as files under its `CODEX_HOME` and reopens only those
//! it can see there (see the fake agent's `codex`).

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use octet_core::event::{Event, EventKind, StopReason};
use octet_core::folder_link;
use octet_core::model::{Account, AccountKind, CodexSharing, Target};
use octet_engine::NewAccount;

/// The tests here are about the joins (`OCTET_CODEX_JOINS`).
async fn start(name: &str) -> Harness {
    Harness::start_with(name, &[("OCTET_CODEX_JOINS", "on")]).await
}

const LINKED: [&str; 3] = ["sessions", "archived_sessions", "thread-writer-locks"];
const SAME: &str = "Carrying on in the same Codex conversation, now on";
const NOT_REOPENED: &str = "Could not reopen the earlier Codex session";
/// The takeover briefing's summary of the conversation.
const SUMMARY: &str = "The conversation so far follows";
/// The briefing of a model that is told what was said (a normal start).
const TOLD: &str = "This conversation is being continued from another model or account";

fn store(h: &Harness) -> PathBuf {
    h.paths.root().join("codex-shared")
}

fn profile(account: &Account) -> PathBuf {
    account.profile_dir.clone().expect("an account of Octet's own")
}

/// A Codex thread on this account, already being followed.
async fn codex_thread(h: &Harness, account: &Account) -> String {
    let thread = h
        .client
        .create_thread(&h.project, Some(Target::new("codex", "gpt-fake-sol")), Some(account.id.clone()), None)
        .await
        .unwrap();
    h.client.subscribe(&thread.meta.id, 0).await.unwrap();
    thread.meta.id
}

async fn set_shared(h: &Harness, on: bool) {
    let mut settings = h.client.settings().await.unwrap();
    settings.codex_shared = on;
    h.client.set_settings(settings).await.unwrap();
}

async fn switch_failover(h: &Harness) {
    let mut settings = h.client.settings().await.unwrap();
    settings.failover = true;
    h.client.set_settings(settings).await.unwrap();
}

async fn sharing(h: &Harness, account: &Account) -> Option<CodexSharing> {
    let accounts = h.client.accounts().await.unwrap();
    accounts.into_iter().find(|found| found.id == account.id).and_then(|found| found.sharing)
}

/// Wait until the engine says each of these accounts shares.
async fn wait_shared(h: &Harness, accounts: &[&Account]) {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        let mut all = true;
        for account in accounts {
            all &= sharing(h, account).await == Some(CodexSharing::Shared);
        }
        if all {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "not joined in time: {:?}",
            h.client.accounts().await
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Wait until the account keeps its conversations apart for a reason that
/// contains `why`.
async fn wait_apart(h: &Harness, account: &Account, why: &str) -> String {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        if let Some(CodexSharing::Apart { why: said }) = sharing(h, account).await {
            if said.contains(why) {
                return said;
            }
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "never apart for `{why}`: {:?}",
            sharing(h, account).await
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// The three links of a joined account point into the store.
fn assert_linked(h: &Harness, account: &Account) {
    for name in LINKED {
        let entry = profile(account).join(name);
        assert!(folder_link::points_at(&entry, &store(h).join(name)), "{} is not linked", entry.display());
    }
}

fn assert_not_linked(account: &Account) {
    for name in LINKED {
        let entry = profile(account).join(name);
        assert!(!folder_link::is_link(&entry), "{} is a link", entry.display());
    }
}

/// Every file under `dir` (followed through links), as paths below it.
fn files(dir: &Path) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(base, &path, out);
            } else {
                out.push(path.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

fn rollouts(dir: &Path) -> Vec<String> {
    files(&dir.join("sessions"))
}

/// What the stand-in Codex opened: (`thread/start` or `thread/resume`,
/// the conversation, the `CODEX_HOME` it ran with).
fn opened(h: &Harness) -> Vec<(String, String, PathBuf)> {
    h.fake_record()
        .iter()
        .filter(|entry| entry["who"] == "codex" && entry["opened"].is_string())
        .map(|entry| {
            (
                entry["opened"].as_str().unwrap().to_string(),
                entry["thread"].as_str().unwrap().to_string(),
                PathBuf::from(entry["codex_home"].as_str().unwrap_or_default()),
            )
        })
        .collect()
}

/// The command lines the stand-in Codex's conversations were started with.
fn starts(h: &Harness) -> Vec<Vec<String>> {
    h.fake_record()
        .iter()
        .filter(|entry| entry["who"] == "codex" && entry["args"].is_array())
        .map(|entry| {
            entry["args"].as_array().unwrap().iter().map(|arg| arg.as_str().unwrap().to_string()).collect()
        })
        .collect()
}

fn sqlite_home_of(args: &[String]) -> Option<String> {
    args.iter().find_map(|arg| arg.strip_prefix("sqlite_home=").map(str::to_string))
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

fn same_path(one: &Path, other: &Path) -> bool {
    let fold = |path: &Path| path.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_lowercase();
    fold(one) == fold(other)
}

/// The id of the Codex conversation the thread keeps.
async fn kept(h: &Harness, thread: &str) -> Option<String> {
    h.snapshot(thread).await.meta.backend_sessions.get("codex:@shared").cloned()
}

/// `[session]`: the conversation the stand-in is in, and whether it reopened it.
async fn session_of(h: &mut Harness, thread: &str) -> (String, bool, Vec<Event>) {
    let events = h.ask(thread, "[session]").await;
    let text = answer(&events);
    let said = text.split("session=").nth(1).unwrap_or_else(|| panic!("no session in {text}"));
    let (id, resumed) = said.split_once(" resumed=").unwrap();
    (id.trim().to_string(), resumed.trim().starts_with("true"), events)
}

/// A thread had a first answer on its account, and its runner has gone (it
/// keeps that account's Codex otherwise, and the account cannot join).
async fn talked(h: &mut Harness, account: &Account) -> String {
    let thread = codex_thread(h, account).await;
    let events = h.ask(&thread, "hello").await;
    assert_eq!(stop_reason(&events), StopReason::Completed, "{events:?}");
    h.restart_runner(&thread).await;
    thread
}

#[tokio::test(flavor = "multi_thread")]
async fn one_codex_account_is_left_as_it_always_was() {
    let mut h = start("shared-one").await;
    let first = h.account("codex", "first").await;
    let thread = codex_thread(&h, &first).await;
    assert_eq!(answer(&h.ask(&thread, "hello").await), "You said: hello");
    // Well past the moment the engine would join accounts.
    tokio::time::sleep(Duration::from_secs(11)).await;
    assert_eq!(answer(&h.ask(&thread, "again").await), "You said: again");

    assert_not_linked(&first);
    assert!(!store(&h).exists(), "a store was made for one account");
    assert!(starts(&h).iter().all(|args| sqlite_home_of(args).is_none()), "{:?}", starts(&h));
    // Nothing is said of sharing: there is nothing to share with.
    assert_eq!(sharing(&h, &first).await, None);
    let (ok, listed) = h.octet(&["account", "list"]);
    assert!(ok && !listed.contains("conversations"), "{listed}");
    // One line: the account, and nothing under it.
    assert_eq!(listed.lines().filter(|line| !line.trim().is_empty()).count(), 1, "{listed}");
    // Its own conversation, kept as before.
    assert!(!rollouts(&profile(&first)).is_empty());
    assert!(profile(&first).join("state_5.sqlite").is_file());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_account_joins_both_and_an_earlier_thread_still_reopens() {
    let mut h = start("shared-two").await;
    let first = h.account("codex", "first").await;
    let before = talked(&mut h, &first).await;
    let (old_id, ..) = session_of(&mut h, &before).await;
    h.restart_runner(&before).await;
    let old_rollouts = rollouts(&profile(&first));
    assert_eq!(old_rollouts.len(), 1, "{old_rollouts:?}");
    assert!(profile(&first).join("state_5.sqlite").is_file());
    // Alone, it says nothing of sharing.
    assert_eq!(sharing(&h, &first).await, None);

    let second = h.account("codex", "second").await;
    let logins: Vec<Vec<u8>> = [&first, &second]
        .iter()
        .map(|account| std::fs::read(profile(account).join("fake-login.json")).unwrap())
        .collect();
    let starts_before = starts(&h).len();
    wait_shared(&h, &[&first, &second]).await;

    // Three links each, into the store; the first one's conversation and
    // databases are in the store now.
    assert_linked(&h, &first);
    assert_linked(&h, &second);
    assert_eq!(rollouts(&store(&h)), old_rollouts);
    assert!(store(&h).join("sqlite").join("state_5.sqlite").is_file());
    assert!(!profile(&first).join("state_5.sqlite").exists(), "the first one's database stayed");
    assert!(store(&h).join("store.json").is_file());
    assert!(!store(&h).join("joining.json").exists());
    // The logins: untouched, each in its own folder, none in the store.
    for (account, bytes) in [&first, &second].iter().zip(&logins) {
        assert_eq!(&std::fs::read(profile(account).join("fake-login.json")).unwrap(), bytes);
    }
    assert!(files(&store(&h)).iter().all(|file| !file.contains("fake-login")), "{:?}", files(&store(&h)));

    // The thread from before the join reopens its conversation, on its own account.
    let (id, resumed, events) = session_of(&mut h, &before).await;
    assert!(resumed && id == old_id, "{id} {resumed} (was {old_id})");
    assert!(!infos(&events).iter().any(|info| info.contains(NOT_REOPENED)), "{:?}", infos(&events));
    assert_eq!(kept(&h, &before).await, Some(format!("shared:{old_id}")));
    let last = opened(&h).pop().unwrap();
    assert_eq!(last.0, "thread/resume");
    assert!(same_path(&last.2, &profile(&first)));

    // A thread of the second account; every Codex started since the join
    // was pointed at the shared databases.
    let other = codex_thread(&h, &second).await;
    assert_eq!(answer(&h.ask(&other, "hi").await), "You said: hi");
    let since: Vec<Vec<String>> = starts(&h).into_iter().skip(starts_before).collect();
    assert!(since.len() >= 2, "{since:?}");
    let shared_db = store(&h).join("sqlite");
    for args in &since {
        let given = sqlite_home_of(args).unwrap_or_else(|| panic!("no sqlite_home in {args:?}"));
        let given: String = serde_json::from_str(&given).unwrap();
        assert!(same_path(Path::new(&given), &shared_db), "{given}");
    }
    // Its "database" lines went to the store's.
    let db = std::fs::read_to_string(shared_db.join("state_5.sqlite")).unwrap();
    assert!(db.contains("sqlite_home="), "{db}");
    assert_eq!(rollouts(&store(&h)).len(), 2);
    let (ok, listed) = h.octet(&["account", "list"]);
    assert!(
        ok && listed.matches("shares conversations with your other Codex accounts").count() == 2,
        "{listed}"
    );
    h.finish().await;
}

/// Two joined accounts and a thread on the first, which runs out half-way
/// through an answer: (the thread, the events of the turn, the id of its
/// conversation before).
async fn run_out_half_way(h: &mut Harness, first: &Account) -> (String, Vec<Event>, String) {
    switch_failover(h).await;
    let thread = codex_thread(h, first).await;
    let (id, ..) = session_of(h, &thread).await;
    h.hold(true);
    h.client.send(&thread, "[slow] long job").await.unwrap();
    h.until(&thread, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
    h.set_limited(first, true);
    h.hold(false);
    let events = h.turn(&thread).await;
    (thread, events, id)
}

#[tokio::test(flavor = "multi_thread")]
async fn failing_over_carries_on_in_the_same_conversation() {
    let mut h = start("shared-failover").await;
    let first = h.account("codex", "first").await;
    let second = h.account("codex", "second").await;
    wait_shared(&h, &[&first, &second]).await;

    let (thread, events, id) = run_out_half_way(&mut h, &first).await;
    assert_eq!(stop_reason(&events), StopReason::Completed);
    assert_eq!(h.snapshot(&thread).await.meta.account.as_deref(), Some(second.id.as_str()));
    let notes = infos(&events);
    assert_eq!(notes.iter().filter(|note| note.contains(SAME)).count(), 1, "{notes:?}");
    assert!(notes.iter().any(|note| note == &format!("{SAME} second.")), "{notes:?}");
    assert!(!notes.iter().any(|note| note.contains(NOT_REOPENED)), "{notes:?}");
    // The cut-off message, sent again without a summary of the conversation.
    let text = answer(&events);
    assert!(text.contains("Took over:") && text.contains("long job"), "{text}");
    assert!(!text.contains(SUMMARY) && !text.contains("User:\n"), "a summary was told: {text}");
    // Reopened under the second account: the same conversation.
    let last = opened(&h).pop().unwrap();
    assert_eq!((last.0.as_str(), last.1.as_str()), ("thread/resume", id.as_str()));
    assert!(same_path(&last.2, &profile(&second)), "{last:?}");
    assert_eq!(kept(&h, &thread).await, Some(format!("shared:{id}")));
    let (now, resumed, _) = session_of(&mut h, &thread).await;
    assert!(resumed && now == id);
    // One file holds what both accounts were sent.
    let file = rollouts(&store(&h)).into_iter().find(|file| file.contains(&id)).unwrap();
    let written = std::fs::read_to_string(store(&h).join("sessions").join(file)).unwrap();
    let homes: std::collections::HashSet<String> = written
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter_map(|line| line["payload"]["codex_home"].as_str().map(str::to_string))
        .collect();
    assert_eq!(homes.len(), 2, "{written}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_codex_that_refuses_another_accounts_thread_is_told_the_conversation() {
    let mut h = start("shared-refused").await;
    let first = h.account("codex", "first").await;
    let second = h.account("codex", "second").await;
    wait_shared(&h, &[&first, &second]).await;
    std::fs::write(h.paths.root().join("fake-codex-refuse-other-account"), "").unwrap();

    let (thread, events, id) = run_out_half_way(&mut h, &first).await;
    assert_eq!(stop_reason(&events), StopReason::Completed);
    let notes = infos(&events);
    assert!(
        notes.iter().any(|note| note.contains(NOT_REOPENED)
            && note.contains("This thread was created with a different ChatGPT account or workspace.")),
        "{notes:?}"
    );
    assert!(!notes.iter().any(|note| note.contains(SAME)), "{notes:?}");
    let text = answer(&events);
    assert!(text.contains("Took over:") && text.contains(SUMMARY), "no summary: {text}");
    // A new conversation, kept from now on.
    let new = kept(&h, &thread).await.unwrap();
    assert!(new.starts_with("shared:") && new != format!("shared:{id}"), "{new}");
    let refused = h.fake_record().into_iter().any(|entry| entry["refused"] == "thread/resume");
    assert!(refused);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_account_with_conversations_of_its_own_brings_them_along() {
    let mut h = start("shared-later").await;
    let first = h.account("codex", "first").await;
    set_shared(&h, false).await;
    let second = h.account("codex", "second").await;
    let one = talked(&mut h, &first).await;
    let two = talked(&mut h, &second).await;
    let (two_id, ..) = session_of(&mut h, &two).await;
    h.restart_runner(&two).await;
    let (first_files, second_files) = (rollouts(&profile(&first)), rollouts(&profile(&second)));
    assert!(profile(&second).join("state_5.sqlite").is_file());
    let second_db = std::fs::read(profile(&second).join("state_5.sqlite")).unwrap();

    set_shared(&h, true).await;
    wait_shared(&h, &[&first, &second]).await;
    let mut all: Vec<String> = first_files.iter().chain(&second_files).cloned().collect();
    all.sort();
    assert_eq!(rollouts(&store(&h)), all);
    // Its own databases stay in its folder, as they were.
    assert_eq!(std::fs::read(profile(&second).join("state_5.sqlite")).unwrap(), second_db);
    assert!(store(&h).join("sqlite").join("state_5.sqlite").is_file());

    let (id, resumed, events) = session_of(&mut h, &two).await;
    assert!(resumed && id == two_id, "{id} {resumed}");
    assert!(!infos(&events).iter().any(|info| info.contains(NOT_REOPENED)));
    let (_, resumed, _) = session_of(&mut h, &one).await;
    assert!(resumed);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_join_does_not_expect_is_left_alone_and_said() {
    let mut h = start("shared-odd").await;
    set_shared(&h, false).await;
    let first = h.account("codex", "first").await;
    let clash = h.account("codex", "clash").await;
    let file = h.account("codex", "file").await;
    let elsewhere = h.account("codex", "elsewhere").await;
    talked(&mut h, &first).await;
    // A conversation file of the same name as the first one's.
    let name = rollouts(&profile(&first)).pop().unwrap();
    let copy = profile(&clash).join("sessions").join(&name);
    std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
    std::fs::write(&copy, "its own").unwrap();
    // A `sessions` that is a file.
    std::fs::write(profile(&file).join("sessions"), "a file").unwrap();
    // A `sessions` that is a link to somewhere else.
    let other = h.scratch().join("somewhere-else");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("keep.txt"), "mine").unwrap();
    folder_link::make(&other, &profile(&elsewhere).join("sessions")).unwrap();

    set_shared(&h, true).await;
    wait_shared(&h, &[&first]).await;
    let said = [
        wait_apart(&h, &clash, "already has a conversation file called").await,
        wait_apart(&h, &file, "is a file, not a folder").await,
        wait_apart(&h, &elsewhere, "is a link to another folder").await,
    ];
    let (ok, listed) = h.octet(&["account", "list"]);
    assert!(ok, "{listed}");
    for why in &said {
        assert!(listed.contains(&format!("keeps its conversations apart: {why}")), "{why}\n{listed}");
    }
    // Nothing of theirs moved.
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), "its own");
    assert_not_linked(&clash);
    assert!(profile(&file).join("sessions").is_file());
    assert!(folder_link::points_at(&profile(&elsewhere).join("sessions"), &other));
    assert_eq!(std::fs::read_to_string(other.join("keep.txt")).unwrap(), "mine");
    for name in ["archived_sessions", "thread-writer-locks"] {
        assert!(!folder_link::is_link(&profile(&file).join(name)));
        assert!(!folder_link::is_link(&profile(&elsewhere).join(name)));
    }
    assert_eq!(rollouts(&store(&h)), vec![name]);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_join_stopped_half_way_is_finished_at_the_next_start() {
    let mut h = start("shared-stopped").await;
    set_shared(&h, false).await;
    let first = h.account("codex", "first").await;
    let second = h.account("codex", "second").await;
    let one = talked(&mut h, &first).await;
    let (one_id, ..) = session_of(&mut h, &one).await;
    h.restart_runner(&one).await;
    let before = rollouts(&profile(&first));
    // An engine that stops (as if the computer went off) right after the
    // first thing a join moves.
    octet_engine::quit_all(&h.paths).await.unwrap();
    let mut engine = std::process::Command::new(octet_binary())
        .arg("__engine")
        .env("OCTET_HOME", h.paths.root())
        .env("OCTET_CODEX_JOIN_STOP", "first-move")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    // (That one, not one started by connecting too early.)
    let deadline = std::time::Instant::now() + PATIENCE;
    while octet_engine::client::connect_existing(&h.paths).await.unwrap().is_none() {
        assert!(std::time::Instant::now() < deadline, "the engine did not start");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    h.reconnect().await;
    set_shared(&h, true).await;
    let deadline = std::time::Instant::now() + PATIENCE;
    let code = loop {
        if let Some(status) = engine.try_wait().unwrap() {
            break status.code();
        }
        assert!(std::time::Instant::now() < deadline, "the engine did not stop half-way");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(code, Some(3));
    assert!(store(&h).join("joining.json").is_file(), "no join was under way");
    assert_not_linked(&first);

    // The next engine finishes it before anything else.
    h.reconnect().await;
    wait_shared(&h, &[&first, &second]).await;
    assert!(!store(&h).join("joining.json").exists());
    assert_eq!(rollouts(&store(&h)), before, "a conversation was lost");
    assert!(!profile(&first).join(".octet-joining").exists());
    // (The new engine's window follows the thread again.)
    h.subscribe(&one, 0).await;
    let (id, resumed, _) = session_of(&mut h, &one).await;
    assert!(resumed && id == one_id);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn removing_joined_accounts_leaves_the_conversations() {
    let mut h = start("shared-removed").await;
    let first = h.account("codex", "first").await;
    let second = h.account("codex", "second").await;
    wait_shared(&h, &[&first, &second]).await;
    talked(&mut h, &first).await;
    let two = talked(&mut h, &second).await;
    let (two_id, ..) = session_of(&mut h, &two).await;
    h.restart_runner(&two).await;
    let all = rollouts(&store(&h));
    assert_eq!(all.len(), 2);

    h.client.remove_account(&first.id).await.unwrap();
    assert!(!profile(&first).exists());
    assert_eq!(rollouts(&store(&h)), all, "the store lost something");
    assert_linked(&h, &second);
    let (id, resumed, _) = session_of(&mut h, &two).await;
    assert!(resumed && id == two_id);
    h.restart_runner(&two).await;

    // The last one: the store stays, and where it is is said.
    let (ok, said) = h.octet(&["account", "remove", "second"]);
    assert!(ok, "{said}");
    assert!(said.contains("No Codex account shares its conversations any more"), "{said}");
    assert!(said.contains(&store(&h).display().to_string()), "{said}");
    assert!(!profile(&second).exists());
    assert_eq!(rollouts(&store(&h)), all);
    assert!(store(&h).join("store.json").is_file());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn with_the_switch_off_nothing_more_joins_and_a_moving_thread_is_told() {
    let mut h = start("shared-off").await;
    let first = h.account("codex", "first").await;
    let second = h.account("codex", "second").await;
    wait_shared(&h, &[&first, &second]).await;
    let one = talked(&mut h, &first).await;
    let (one_id, ..) = session_of(&mut h, &one).await;
    set_shared(&h, false).await;

    let third = h.account("codex", "third").await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    let why = wait_apart(&h, &third, "switched off").await;
    assert!(why.contains("codex-shared"), "{why}");
    assert_not_linked(&third);
    // The joined ones stay joined, and keep their threads.
    assert_eq!(sharing(&h, &first).await, Some(CodexSharing::Shared));
    assert_linked(&h, &first);
    let (id, resumed, _) = session_of(&mut h, &one).await;
    assert!(resumed && id == one_id);

    // Moved to the other joined account: told what was said, as before.
    h.client.set_account(&one, Some(second.id.clone())).await.unwrap();
    let events = h.ask(&one, "after the move").await;
    let text = answer(&events);
    assert!(text.contains(TOLD), "not told: {text}");
    assert!(!infos(&events).iter().any(|info| info.contains(SAME)));
    let (ok, listed) = h.octet(&["settings"]);
    assert!(
        ok && listed.contains("codex-shared") && listed.contains("those that joined stay joined"),
        "{listed}"
    );
    let (ok, said) = h.octet(&["settings", "codex-shared", "off"]);
    assert!(ok && said.contains("Accounts that joined already stay joined."), "{said}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_login_the_user_already_had_is_never_linked() {
    let mut h = start("shared-existing").await;
    let existing = h
        .client
        .add_account(NewAccount {
            provider: "codex".into(),
            kind: AccountKind::Subscription,
            label: "existing".into(),
            id: Some("acct-existing".into()),
            profile_dir: None,
            identity: Some("existing@example.com".into()),
            base_url: None,
        })
        .await
        .unwrap();
    // The only Codex account: nothing is said of it.
    assert_eq!(sharing(&h, &existing).await, None);
    let (ok, listed) = h.octet(&["account", "list"]);
    assert!(ok && !listed.contains("conversations"), "{listed}");

    // With one of Octet's: each says why it is apart.
    let first = h.account("codex", "first").await;
    let own = wait_apart(&h, &existing, "uses your own Codex folder").await;
    let only = wait_apart(&h, &first, "the only other Codex account is the login you already had").await;
    let (ok, listed) = h.octet(&["account", "list"]);
    assert!(ok, "{listed}");
    for why in [&own, &only] {
        assert_eq!(listed.matches(&format!("keeps its conversations apart: {why}")).count(), 1, "{listed}");
    }

    let second = h.account("codex", "second").await;
    wait_shared(&h, &[&first, &second]).await;
    let Some(CodexSharing::Apart { why }) = sharing(&h, &existing).await else { panic!("not said") };
    assert!(why.contains("uses your own Codex folder") && why.contains("left as it is"), "{why}");
    let (ok, listed) = h.octet(&["account", "list"]);
    assert!(ok, "{listed}");
    assert_eq!(listed.matches("shares conversations with your other Codex accounts").count(), 2, "{listed}");
    assert_eq!(listed.matches(&format!("keeps its conversations apart: {why}")).count(), 1, "{listed}");

    let thread = codex_thread(&h, &existing).await;
    assert_eq!(answer(&h.ask(&thread, "hello").await), "You said: hello");
    let args = starts(&h).pop().unwrap();
    assert!(sqlite_home_of(&args).is_none(), "{args:?}");
    // The stand-in for `~/.codex`: nothing of the store in it.
    let user_home = PathBuf::from(std::env::var_os("OCTET_USER_HOME").unwrap());
    for name in LINKED {
        assert!(!folder_link::is_link(&user_home.join(".codex").join(name)));
    }
    h.finish().await;
}
