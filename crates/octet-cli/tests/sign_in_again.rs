//! Signing an account in again (`Request::SignInStart::again`,
//! `octet account sign-in`): same id, same folder, nothing added, folder kept
//! on failure/cancel/stop, note when signed in as somebody else, refusals,
//! and plain sign-in naming without a number when the plan distinguishes it.

mod common;

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use common::*;
use octet_core::model::{Account, AccountKind};
use octet_core::proto::{Notification, Request};
use octet_engine::NewAccount;

/// How many folders are inside `dir` (0 when it does not exist yet).
fn folders_in(dir: &Path) -> usize {
    std::fs::read_dir(dir)
        .map(|entries| entries.flatten().filter(|entry| entry.path().is_dir()).count())
        .unwrap_or(0)
}

/// Wait for `Notification::SignInDone` for `id`, returning `(account, error, note)`.
async fn sign_in_ended(h: &mut Harness, id: &str) -> (Option<Account>, Option<String>, Option<String>) {
    let ended =
        h.notice(|notice| matches!(notice, Notification::SignInDone { id: ended, .. } if ended == id)).await;
    let Notification::SignInDone { account, error, note, .. } = ended else { unreachable!() };
    (account, error, note)
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_in_again_is_the_same_account_in_the_same_folder() {
    let mut h = Harness::start("sign-in-again-same").await;
    h.sign_ins_wait();
    let profiles = h.paths.profiles_dir();

    let before = h.signed_out_account("claude", "main").await;
    assert_eq!(before.identity.as_deref(), Some("main@example.com"));
    let folder = h.login_folder(&before);
    let keep = folder.join("keep.txt");
    std::fs::write(&keep, "still here").unwrap();
    std::fs::write(h.paths.root().join("fake-sign-in-as"), "main@example.com").unwrap();
    std::fs::write(folder.join("fake-claude-usage"), "good").unwrap();
    let folders_before = folders_in(&profiles);

    let step = h.client.sign_in_again("claude", &before.id, true).await.unwrap();
    h.client.sign_in_code(&step.id, "good-code").await.unwrap();
    let (account, error, note) = sign_in_ended(&mut h, &step.id).await;
    assert_eq!(error, None);
    assert_eq!(note, None);
    let after = account.expect("the account came back");
    assert_eq!(after.id, before.id);
    assert_eq!(after.label, "main");
    assert_eq!(after.profile_dir, before.profile_dir);
    assert_eq!(after.identity.as_deref(), Some("main@example.com (max)"));

    let listed = h.client.accounts().await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, before.id);
    assert_eq!(folders_in(&profiles), folders_before);
    assert!(keep.is_file(), "existing file in login folder stayed");
    assert!(folder.join("fake-login.json").is_file(), "vendor program wrote the login into the same folder");

    // The usage check started right after signing in fills in usage windows and usage_checked_at.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let current = h.client.accounts().await.unwrap().into_iter().find(|a| a.id == before.id).unwrap();
        if !current.usage.is_empty() && current.usage_checked_at.is_some() {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "usage did not arrive within 10 s after signing in again: {current:?}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // A thread on the account answers.
    let thread = h.client.create_thread(&h.project, None, Some(before.id.clone()), None).await.unwrap();
    h.subscribe(&thread.meta.id, 0).await;
    let events = h.ask(&thread.meta.id, "hello again").await;
    assert_eq!(answer(&events), "You said: hello again");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_again_that_fails_or_is_given_up_leaves_the_account_and_its_folder() {
    let mut h = Harness::start("sign-in-again-keep").await;
    h.sign_ins_wait();
    let profiles = h.paths.profiles_dir();
    let scratch = h.paths.root().join("sign-in");

    let account = h.signed_out_account("claude", "main").await;
    let folder = h.login_folder(&account);
    let keep = folder.join("keep.txt");
    std::fs::write(&keep, "keep me").unwrap();
    let folders_before = folders_in(&profiles);

    // (a) Wrong code: sign-in ends with an error, account and folder stay.
    let step = h.client.sign_in_again("claude", &account.id, true).await.unwrap();
    h.client.sign_in_code(&step.id, "a-wrong-code-123").await.unwrap();
    let (done_account, error, _) = sign_in_ended(&mut h, &step.id).await;
    assert!(done_account.is_none() && error.is_some(), "{done_account:?} {error:?}");
    assert_eq!(h.client.accounts().await.unwrap().len(), 1);
    assert_eq!(folders_in(&profiles), folders_before);
    assert!(keep.is_file());

    // (b) Cancelled: account and folder stay after the vendor program exits.
    let step = h.client.sign_in_again("claude", &account.id, true).await.unwrap();
    h.client.sign_in_cancel(&step.id).await.unwrap();
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while folders_in(&scratch) != 0 {
        assert!(tokio::time::Instant::now() < deadline, "cancelled sign-in scratch folder stayed");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(h.client.accounts().await.unwrap().len(), 1);
    assert_eq!(folders_in(&profiles), folders_before);
    assert!(keep.is_file());

    // (c) Engine stopped while sign-in waits: account and folder stay, and
    // after restarting the engine they are still there.
    let _step = h.client.sign_in_again("claude", &account.id, true).await.unwrap();
    assert_eq!(folders_in(&scratch), 1);
    octet_engine::stop_engine(&h.paths, false).await.unwrap();
    assert_eq!(folders_in(&scratch), 0);
    assert_eq!(folders_in(&profiles), folders_before);
    assert!(keep.is_file());

    h.reconnect().await;
    let listed = h.client.accounts().await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, account.id);
    assert_eq!(folders_in(&profiles), folders_before);
    assert!(keep.is_file());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_in_again_as_somebody_else_says_so() {
    let mut h = Harness::start("sign-in-again-other").await;
    h.sign_ins_wait();

    // First: default-labelled account (`old@example.com`, identity `old@example.com (max)`).
    let id1 = "acct-old-default".to_string();
    let dir1 = h.paths.profile_dir(&id1);
    std::fs::create_dir_all(&dir1).unwrap();
    let first = h
        .client
        .add_account(NewAccount {
            provider: "claude".into(),
            kind: AccountKind::Subscription,
            label: "old@example.com".into(),
            id: Some(id1.clone()),
            profile_dir: Some(dir1.clone()),
            identity: Some("old@example.com (max)".into()),
            base_url: None,
        })
        .await
        .unwrap();

    // Give it usage via a `good` check first, then remove the cue so the
    // post-sign-in check does not refill it before we assert it was cleared.
    std::fs::write(dir1.join("fake-claude-usage"), "good").unwrap();
    let checked =
        h.client.usage_check(Some(&first.id)).await.unwrap().into_iter().find(|a| a.id == first.id).unwrap();
    assert!(!checked.usage.is_empty() && checked.usage_checked_at.is_some());
    std::fs::remove_file(dir1.join("fake-claude-usage")).unwrap();

    std::fs::write(h.paths.root().join("fake-sign-in-as"), "new@example.com").unwrap();
    let step = h.client.sign_in_again("claude", &first.id, true).await.unwrap();
    h.client.sign_in_code(&step.id, "good-code").await.unwrap();
    let (account, error, note) = sign_in_ended(&mut h, &step.id).await;
    assert_eq!(error, None);
    assert_eq!(note.as_deref(), Some("It is now signed in as new@example.com, not as old@example.com."));
    let updated = account.expect("updated account");
    assert_eq!(updated.id, first.id);
    assert_eq!(updated.label, "new@example.com");
    assert_eq!(updated.identity.as_deref(), Some("new@example.com (max)"));
    assert!(updated.usage.is_empty(), "old subscription's usage was cleared");
    assert!(updated.usage_checked_at.is_none(), "old subscription's usage_checked_at was cleared");

    // Second: custom-labelled account (`work`): label stays `work`.
    let id2 = "acct-old-work".to_string();
    let dir2 = h.paths.profile_dir(&id2);
    std::fs::create_dir_all(&dir2).unwrap();
    let second = h
        .client
        .add_account(NewAccount {
            provider: "claude".into(),
            kind: AccountKind::Subscription,
            label: "work".into(),
            id: Some(id2.clone()),
            profile_dir: Some(dir2.clone()),
            identity: Some("old@example.com (max)".into()),
            base_url: None,
        })
        .await
        .unwrap();

    let step = h.client.sign_in_again("claude", &second.id, true).await.unwrap();
    h.client.sign_in_code(&step.id, "good-code").await.unwrap();
    let (account, error, note) = sign_in_ended(&mut h, &step.id).await;
    assert_eq!(error, None);
    assert_eq!(note.as_deref(), Some("It is now signed in as new@example.com, not as old@example.com."));
    let updated = account.expect("updated account");
    assert_eq!(updated.id, second.id);
    assert_eq!(updated.label, "work");
    assert_eq!(updated.identity.as_deref(), Some("new@example.com (max)"));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_cannot_be_signed_in_again_is_refused() {
    let h = Harness::start("sign-in-again-refused").await;
    let profiles = h.paths.profiles_dir();
    let api = h.fake_api();

    let api_acct = h.api_account(&api, "openai-api", "api-a").await;
    let codex_acct = h.account("codex", "codex-one").await;
    let accounts_before = h.client.accounts().await.unwrap().len();
    let folders_before = folders_in(&profiles);

    // Unknown id.
    let err = h.client.sign_in_again("claude", "no-such-id", true).await.unwrap_err().to_string();
    assert_eq!(err, "There is no such account.");

    // API-key account.
    let err = h.client.sign_in_again("claude", &api_acct.id, true).await.unwrap_err().to_string();
    assert_eq!(err, format!("“{}” is an API key: there is no sign-in to do again.", api_acct.label));

    // Codex account asked for with provider `claude`.
    let err = h.client.sign_in_again("claude", &codex_acct.id, true).await.unwrap_err().to_string();
    assert_eq!(err, format!("“{}” is a Codex account, not a Claude Code one.", codex_acct.label));

    // `again` together with `account`.
    let err = h
        .client
        .request(Request::SignInStart {
            provider: "codex".into(),
            label: None,
            device: true,
            account: Some("other-id".into()),
            code_free: false,
            again: Some(codex_acct.id.clone()),
        })
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(err, "Give either the account to sign in again or another computer's account, not both.");

    assert_eq!(h.client.accounts().await.unwrap().len(), accounts_before);
    assert_eq!(folders_in(&profiles), folders_before);
    drop(api);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plain_sign_in_still_adds_an_account_and_names_it_without_a_number() {
    let mut h = Harness::start("sign-in-plain-label").await;
    h.sign_ins_wait();

    let id = "acct-first".to_string();
    let dir = h.paths.profile_dir(&id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("fake-login.json"), r#"{"email":"fake@example.com"}"#).unwrap();
    let first = h
        .client
        .add_account(NewAccount {
            provider: "claude".into(),
            kind: AccountKind::Subscription,
            label: "fake@example.com".into(),
            id: Some(id),
            profile_dir: Some(dir),
            identity: Some("fake@example.com (max)".into()),
            base_url: None,
        })
        .await
        .unwrap();

    let step = h.client.sign_in_start("claude", None, true).await.unwrap();
    h.client.sign_in_code(&step.id, "good-code").await.unwrap();
    let second = h.sign_in_done(&step.id).await.unwrap();
    assert_ne!(second.id, first.id);
    assert_eq!(second.label, "fake@example.com (max)");
    assert_eq!(h.client.accounts().await.unwrap().len(), 2);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_command_signs_an_account_in_again() {
    let h = Harness::start("sign-in-again-cli").await;
    h.sign_ins_wait();

    let before = h.signed_out_account("claude", "main").await;
    let folder = h.login_folder(&before);
    let keep = folder.join("keep.txt");
    std::fs::write(&keep, "keep").unwrap();
    std::fs::write(h.paths.root().join("fake-sign-in-as"), "main@example.com").unwrap();

    let mut child = Command::new(octet_binary())
        .args(["account", "sign-in", "main", "--device"])
        .env("OCTET_HOME", h.paths.root())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut keyboard = child.stdin.take().unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    keyboard.write_all(b"good-code\n").unwrap();
    keyboard.flush().unwrap();
    drop(keyboard);

    let (ok, out, err) = tokio::task::spawn_blocking(move || {
        let (mut out, mut err) = (String::new(), String::new());
        child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
        child.stderr.take().unwrap().read_to_string(&mut err).unwrap();
        (child.wait().unwrap().success(), out, err)
    })
    .await
    .unwrap();
    assert!(ok, "stdout:\n{out}\nstderr:\n{err}");
    let last_line = out.lines().last().unwrap_or("");
    assert_eq!(last_line, "Signed in again: Claude Code account \"main\" (main@example.com (max)).");

    let accounts = h.client.accounts().await.unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].id, before.id);
    assert_eq!(accounts[0].profile_dir, before.profile_dir);
    assert!(keep.is_file());
    assert!(folder.join("fake-login.json").is_file());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn removing_an_account_while_it_is_signed_in_again_ends_the_sign_in() {
    let mut h = Harness::start("sign-in-again-remove").await;
    h.sign_ins_wait();
    let scratch = h.paths.root().join("sign-in");

    let main = h.signed_out_account("claude", "main").await;
    let other = h.signed_out_account("claude", "other").await;
    let main_folder = h.login_folder(&main);
    let other_folder = h.login_folder(&other);
    let main_keep = main_folder.join("keep.txt");
    let other_keep = other_folder.join("keep.txt");
    std::fs::write(&main_keep, "main").unwrap();
    std::fs::write(&other_keep, "other").unwrap();

    let step = h.client.sign_in_again("claude", &main.id, true).await.unwrap();
    h.client.remove_account(&main.id).await.unwrap();

    let (account, error, note) = sign_in_ended(&mut h, &step.id).await;
    assert_eq!(account, None);
    assert_eq!(error.as_deref(), Some("The account was removed."));
    assert_eq!(note, None);

    let deadline = tokio::time::Instant::now() + PATIENCE;
    while folders_in(&scratch) != 0 || main_folder.exists() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "removed account's sign-in did not tidy up: scratch={}, main_folder_exists={}",
            folders_in(&scratch),
            main_folder.exists()
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let accounts = h.client.accounts().await.unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].id, other.id);
    assert!(other_folder.is_dir());
    assert_eq!(std::fs::read_to_string(&other_keep).unwrap(), "other");

    let err = h.client.sign_in_code(&step.id, "good-code").await.unwrap_err().to_string();
    assert!(err.contains("no longer under way"), "{err}");
    h.finish().await;
}
