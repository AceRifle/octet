//! The named secrets, end to end: `octet secret …` through the real binary
//! and the engine.
//!
//! **Fenced from the person's key store:** every process of this test
//! program, the test itself included, runs with `OCTET_SECRET_STORE=file`
//! (`common::setup`, before anything else), so every value and the lock go
//! into the test's scratch home as files; `fenced()` checks it before
//! anything is kept. There a lock is required. (`secrets_system.rs` is the
//! same with `file-as-system`, where it is not.) Every value and passphrase
//! here is made up and says so.

mod common;

use std::io::Write;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use common::*;
use octet_core::proto::{Passphrase, Request, SecretList, SecretLockState, SecretValue, ServerRule};

const PASSPHRASE: &str = "not-a-real-passphrase-one";
const NEW_PASSPHRASE: &str = "not-a-real-passphrase-two";
const VALUE: &str = "not-a-real-secret-api-token-3f9a";
const NEW_VALUE: &str = "not-a-real-secret-api-token-7c21";
const KEY_VALUE: &str = "not-a-real-secret-key-first-line\nnot-a-real-secret-key-second-line\n  indented  ";

/// The key store of every process here is files in the scratch home.
fn fenced() {
    let store = std::env::var("OCTET_SECRET_STORE").unwrap_or_default();
    assert_eq!(store, "file", "the key store is not fenced: {store:?}");
}

/// Run `octet` with these arguments in the test's project, typing `input`
/// into it (no terminal: a passphrase is read as a line, a value as all
/// that is left).
fn octet_typed(h: &Harness, args: &[&str], input: &str) -> (bool, String) {
    let mut child = std::process::Command::new(octet_binary())
        .args(args)
        .current_dir(&h.project)
        .env("OCTET_HOME", h.paths.root())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("could not run octet");
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let output = child.wait_with_output().unwrap();
    let said =
        format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    (output.status.success(), said)
}

/// Every file under `root` that holds one of `needles`: (file, needle).
fn found_in_files(root: &Path, needles: &[String]) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_file() {
                let Ok(bytes) = std::fs::read(&path) else { continue };
                let text = String::from_utf8_lossy(&bytes);
                for needle in needles {
                    if text.contains(needle.as_str()) {
                        found.push((path.clone(), needle.clone()));
                    }
                }
            }
        }
    }
    found
}

/// A value as it is, each of its lines, and in base64 (both alphabets,
/// with and without padding) and hex (both cases).
fn disguises(value: &str) -> Vec<String> {
    use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
    let hex: String = value.bytes().map(|byte| format!("{byte:02x}")).collect();
    let mut needles = vec![value.to_string(), hex.clone(), hex.to_uppercase()];
    for engine in [STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD] {
        needles.push(engine.encode(value));
    }
    needles.extend(value.lines().map(str::trim).filter(|line| line.len() >= 8).map(str::to_string));
    needles.sort();
    needles.dedup();
    needles
}

/// The one file of `keys` whose name starts with `start` and has no piece
/// number (the first entry of a value, or the lock).
fn kept_file(h: &Harness, start: &str) -> PathBuf {
    let keys = h.paths.root().join("keys");
    let found: Vec<PathBuf> = std::fs::read_dir(&keys)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            name.starts_with(start) && name.matches('.').count() == 2
        })
        .collect();
    assert_eq!(found.len(), 1, "{start}: {found:?}");
    found[0].clone()
}

/// What `name`'s kept value opens to with the lock kept now and `passphrase`
/// (read here, as the engine does: the files are the test's own).
fn opened_with(h: &Harness, name: &str, passphrase: &str) -> anyhow::Result<String> {
    use octet_accounts::secret_lock;
    let lock = std::fs::read_to_string(kept_file(h, ".secrets-lock."))?;
    let key = secret_lock::unlock(&lock, passphrase)?;
    let first = std::fs::read_to_string(kept_file(h, &format!(".secret-{name}.")))?;
    let (count, text) = first.split_once(':').unwrap();
    assert_eq!(count, "1", "a short value is one entry");
    Ok(secret_lock::open(Some(&key), name, text)?.to_string())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn secrets_are_kept_locked_changed_and_removed_from_the_terminal() {
    let mut h = Harness::start("secrets").await;
    fenced();
    // Every value and passphrase of this test, in each disguise: what a
    // command prints is checked against them before any assertion can
    // print it.
    let mut needles = Vec::new();
    for value in [VALUE, NEW_VALUE, KEY_VALUE, &format!("{VALUE}-3"), &format!("{VALUE}-named")] {
        needles.extend(disguises(value));
    }
    for passphrase in [PASSPHRASE, NEW_PASSPHRASE] {
        needles.extend(disguises(passphrase));
    }
    let said = |(ok, text): (bool, String)| {
        assert!(
            !needles.iter().any(|needle| text.contains(needle.as_str())),
            "a value or passphrase was printed"
        );
        (ok, text)
    };

    let (ok, listed) = said(h.octet(&["secret", "list"]));
    assert!(
        ok && listed.contains("No secrets yet.") && listed.contains("The secrets have no passphrase."),
        "{listed}"
    );

    // A name that is not one, before anything is asked.
    let (ok, text) = said(octet_typed(&h, &["secret", "add", "Api_Token"], ""));
    assert!(
        !ok && text.contains("A secret's name is 1 to 63 lower-case letters, digits and dashes"),
        "{text}"
    );

    // The first add: the lock is required here, so a passphrase is asked
    // for twice first; two that differ change nothing.
    let add = ["secret", "add", "api-token", "--note", "the staging API", "--ask", "thread"];
    let (ok, text) =
        said(octet_typed(&h, &add, &format!("{PASSPHRASE}\nnot-a-real-passphrase-other\n{VALUE}\n")));
    assert!(!ok && text.contains("The two passphrases differ, so nothing was changed."), "{text}");
    assert_eq!(h.client.secrets().await.unwrap().lock, SecretLockState::None);
    let (ok, text) = said(octet_typed(&h, &add, &format!("{PASSPHRASE}\n{PASSPHRASE}\n{VALUE}\n")));
    assert!(ok, "{text}");
    assert!(text.contains("On this computer secrets need a passphrase"), "{text}");
    assert!(text.contains("Set the passphrase and added the secret api-token."), "{text}");
    let list = h.client.secrets().await.unwrap();
    assert_eq!((list.lock, list.lock_required), (SecretLockState::Open, true));
    assert_eq!(list.secrets.len(), 1);
    let first = list.secrets[0].clone();
    assert_eq!(
        (first.name.as_str(), first.note.as_str(), first.rule),
        ("api-token", "the staging API", ServerRule::Thread)
    );
    let (ok, listed) = said(h.octet(&["secret", "list"]));
    assert!(ok, "{listed}");
    assert!(
        listed.lines().any(|line| line.starts_with("api-token  asks once per thread  changed ")
            && line.ends_with("  — the staging API")),
        "{listed}"
    );
    assert!(listed.contains("The secrets are unlocked."), "{listed}");

    // The same name twice, a short value, a bad name: refused, nothing kept.
    let (ok, text) = said(octet_typed(&h, &["secret", "add", "api-token"], &format!("{VALUE}\n")));
    assert!(!ok && text.contains("There is already a secret called api-token."), "{text}");
    let (ok, text) = said(octet_typed(&h, &["secret", "add", "short-one"], "1234567\n"));
    assert!(!ok && text.contains("A secret's value needs at least 8 characters"), "{text}");
    let refused = h.client.secret_add("-bad", "", ServerRule::Ask, VALUE).await.unwrap_err().to_string();
    assert!(refused.starts_with("A secret's name is 1 to 63"), "{refused}");
    assert_eq!(h.client.secrets().await.unwrap().secrets.len(), 1);

    // A value of many lines, kept byte for byte but the typed line's end.
    let (ok, text) = said(octet_typed(&h, &["secret", "add", "deploy-key"], &format!("{KEY_VALUE}\n")));
    assert!(ok && text.contains("Added the secret deploy-key."), "{text}");

    // Note and rule changed; the value replaced.
    let (ok, text) =
        said(h.octet(&["secret", "change", "api-token", "--note", "the live API", "--ask", "every"]));
    assert!(ok && text.contains("Changed the secret api-token."), "{text}");
    let changed = h.client.secrets().await.unwrap();
    let api = changed.secrets.iter().find(|secret| secret.name == "api-token").unwrap();
    assert_eq!((api.note.as_str(), api.rule, api.changed), ("the live API", ServerRule::Ask, first.changed));
    let (ok, text) = said(octet_typed(&h, &["secret", "set", "api-token"], &format!("{NEW_VALUE}\n")));
    assert!(ok && text.contains("Replaced the value of api-token."), "{text}");
    let replaced = h.client.secrets().await.unwrap();
    assert!(
        replaced.secrets.iter().find(|secret| secret.name == "api-token").unwrap().changed > first.changed
    );
    assert_eq!(opened_with(&h, "api-token", PASSPHRASE).unwrap(), NEW_VALUE);
    assert_eq!(opened_with(&h, "deploy-key", PASSPHRASE).unwrap(), KEY_VALUE);

    // Asking only once per thread needs the passphrase here: any program of
    // the person's (the AI's own shell too) could otherwise loosen a rule.
    let rule_of = |list: &SecretList, name: &str| {
        list.secrets.iter().find(|secret| secret.name == name).map(|secret| secret.rule).unwrap()
    };
    let ask_once = ["secret", "change", "api-token", "--ask", "thread", "--note", "the thread API"];
    let (ok, text) = said(octet_typed(&h, &ask_once, ""));
    assert!(!ok && text.contains("No passphrase was given."), "{text}");
    let needs = "Asking only once per thread needs the secrets' passphrase, typed at the computer itself.";
    let refused =
        h.client.secret_change("api-token", None, Some(ServerRule::Thread)).await.unwrap_err().to_string();
    assert_eq!(refused, needs);
    let refused = h
        .client
        .secret_change("api-token", Some("changed anyway".into()), Some(ServerRule::Thread))
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(refused, needs);
    let (ok, text) = said(octet_typed(&h, &ask_once, "not-the-passphrase\n"));
    assert!(!ok && text.contains("That passphrase does not open the secrets."), "{text}");
    let list = h.client.secrets().await.unwrap();
    let api = list.secrets.iter().find(|secret| secret.name == "api-token").unwrap();
    assert_eq!((api.rule, api.note.as_str()), (ServerRule::Ask, "the live API"));
    // The right one, while open: the rule and the note change, the lock
    // stays open.
    let (ok, text) = said(octet_typed(&h, &ask_once, &format!("{PASSPHRASE}\n")));
    assert!(ok && text.contains("Changed the secret api-token."), "{text}");
    let list = h.client.secrets().await.unwrap();
    let api = list.secrets.iter().find(|secret| secret.name == "api-token").unwrap();
    assert_eq!(
        (api.rule, api.note.as_str(), list.lock),
        (ServerRule::Thread, "the thread API", SecretLockState::Open)
    );
    // Tightening needs nothing.
    let list = h.client.secret_change("api-token", None, Some(ServerRule::Ask)).await.unwrap();
    assert_eq!(rule_of(&list, "api-token"), ServerRule::Ask);
    // While locked: the rule changes, the lock stays closed.
    h.client.secret_lock().await.unwrap();
    let (ok, text) = said(octet_typed(
        &h,
        &["secret", "change", "api-token", "--ask", "thread"],
        &format!("{PASSPHRASE}\n"),
    ));
    assert!(ok && text.contains("Changed the secret api-token."), "{text}");
    let list = h.client.secrets().await.unwrap();
    assert_eq!((rule_of(&list, "api-token"), list.lock), (ServerRule::Thread, SecretLockState::Locked));
    // Over the client too, and once per thread already: done.
    let list = h.client.secret_ask_once("api-token", "not-checked-as-it-asks-once-already").await.unwrap();
    assert_eq!((rule_of(&list, "api-token"), list.lock), (ServerRule::Thread, SecretLockState::Locked));
    let refused = h.client.secret_ask_once("nope", PASSPHRASE).await.unwrap_err().to_string();
    assert_eq!(refused, "There is no such secret.");
    h.client.secret_unlock(PASSPHRASE).await.unwrap();

    // Locked, then opened: a wrong passphrase is refused.
    let (ok, text) = said(h.octet(&["secret", "lock"]));
    assert!(ok && text.contains("Locked the secrets."), "{text}");
    assert_eq!(h.client.secrets().await.unwrap().lock, SecretLockState::Locked);
    let (ok, text) = said(octet_typed(&h, &["secret", "unlock"], "not-the-passphrase\n"));
    assert!(!ok && text.contains("That passphrase does not open the secrets."), "{text}");
    let (ok, text) = said(octet_typed(&h, &["secret", "unlock"], &format!("{PASSPHRASE}\n")));
    assert!(ok && text.contains("Unlocked the secrets."), "{text}");
    // While locked, a value is asked for after the passphrase.
    h.client.secret_lock().await.unwrap();
    let (ok, text) =
        said(octet_typed(&h, &["secret", "add", "third-one"], &format!("{PASSPHRASE}\n{VALUE}-3\n")));
    assert!(ok && text.contains("Added the secret third-one."), "{text}");

    // Removed: from the list, and its value from the key store.
    let (ok, text) = said(h.octet(&["secret", "remove", "deploy-key"]));
    assert!(ok && text.contains("Removed the secret deploy-key and its value."), "{text}");
    let keys = h.paths.root().join("keys");
    let left: Vec<String> = std::fs::read_dir(&keys)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .filter(|name| name.starts_with(".secret-deploy-key"))
        .collect();
    assert!(left.is_empty(), "{left:?}");

    // The engine stopped and started again: the list is there, locked.
    octet_engine::stop_engine(&h.paths, false).await.unwrap();
    h.reconnect().await;
    let again = h.client.secrets().await.unwrap();
    assert_eq!(again.lock, SecretLockState::Locked);
    let names: Vec<&str> = again.secrets.iter().map(|secret| secret.name.as_str()).collect();
    assert_eq!(names, ["api-token", "third-one"]);

    // A new passphrase: the old one opens nothing any more, the new one
    // does, and the values are as they were.
    let (ok, text) = said(octet_typed(
        &h,
        &["secret", "passphrase"],
        &format!("{PASSPHRASE}\n{NEW_PASSPHRASE}\n{NEW_PASSPHRASE}\n"),
    ));
    assert!(ok && text.contains("Changed the passphrase."), "{text}");
    h.client.secret_lock().await.unwrap();
    let refused = h.client.secret_unlock(PASSPHRASE).await.unwrap_err().to_string();
    assert_eq!(refused, "That passphrase does not open the secrets.");
    assert_eq!(h.client.secret_unlock(NEW_PASSPHRASE).await.unwrap().lock, SecretLockState::Open);
    assert!(opened_with(&h, "api-token", PASSPHRASE).is_err());
    assert_eq!(opened_with(&h, "api-token", NEW_PASSPHRASE).unwrap(), NEW_VALUE);
    // Taking it away is refused where the store is files.
    let (ok, text) =
        said(octet_typed(&h, &["secret", "passphrase", "--remove"], &format!("{NEW_PASSPHRASE}\n")));
    assert!(!ok && text.contains("On this computer the secrets must keep their passphrase"), "{text}");
    let refused = h.client.secret_passphrase(Some(NEW_PASSPHRASE), None).await.unwrap_err().to_string();
    assert!(refused.starts_with("On this computer the secrets must keep their passphrase"), "{refused}");
    assert_eq!(h.client.secrets().await.unwrap().lock, SecretLockState::Open);

    // What carries a value or a passphrase is never written down, even
    // sent under a name for repeating (the repeat log keeps it in memory
    // only).
    let named_add = Request::SecretAdd {
        name: "named-one".into(),
        note: String::new(),
        rule: ServerRule::Ask,
        value: SecretValue(format!("{VALUE}-named")),
    };
    h.client.request_as("add-named-one", named_add).await.unwrap();
    let named_unlock = Request::SecretUnlock { passphrase: Passphrase(NEW_PASSPHRASE.into()) };
    h.client.request_as("unlock-named", named_unlock).await.unwrap();

    // Five wrong passphrases in a row: asking stops for a minute, the
    // right one too. A wrong one to ask once per thread counts as well.
    h.client.secret_lock().await.unwrap();
    for _ in 0..3 {
        let refused = h.client.secret_unlock("not-the-passphrase").await.unwrap_err().to_string();
        assert_eq!(refused, "That passphrase does not open the secrets.");
    }
    for _ in 0..2 {
        let refused =
            h.client.secret_ask_once("third-one", "not-the-passphrase").await.unwrap_err().to_string();
        assert_eq!(refused, "That passphrase does not open the secrets.");
    }
    let wait = "Five wrong passphrases in a row: try again in a minute.";
    assert_eq!(h.client.secret_unlock(NEW_PASSPHRASE).await.unwrap_err().to_string(), wait);
    assert_eq!(h.client.secret_ask_once("third-one", NEW_PASSPHRASE).await.unwrap_err().to_string(), wait);
    let list = h.client.secrets().await.unwrap();
    let third = list.secrets.iter().find(|secret| secret.name == "third-one").unwrap();
    assert_eq!((third.rule, list.lock), (ServerRule::Ask, SecretLockState::Locked));

    // No value, in any disguise, and no passphrase is in any file of the
    // scratch folder (the home, its database, its logs and the key store
    // itself); what commands printed was checked as they printed it. Only
    // where a leak is is named, never what leaked.
    let leaks: Vec<PathBuf> =
        found_in_files(&h.scratch(), &needles).into_iter().map(|(path, _)| path).collect();
    assert!(leaks.is_empty(), "a value or passphrase is kept in {leaks:?}");
    h.finish().await;
}
