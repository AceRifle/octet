//! The named secrets where the key store is the system's own: there a
//! passphrase is not required, a value is kept as it is until one is set,
//! and the passphrase can be taken away again.
//!
//! **Fenced from the person's key store:** this test program runs every
//! process with `OCTET_SECRET_STORE=file-as-system` (set by `common::setup`
//! before anything else): a debug build keeps keys as files in the test's
//! scratch home and treats them as a system store; a release build takes it
//! as plain files (so this test checks only what a debug build does).
//! Nothing here can reach the real Credential Manager. Every value and
//! passphrase here is made up and says so.

mod common;

use std::io::Write;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use common::*;
use octet_accounts::secret_lock::{self, Form};
use octet_core::proto::SecretLockState;

const ENV: &[(&str, &str)] = &[("OCTET_SECRET_STORE", "file-as-system")];
const PASSPHRASE: &str = "not-a-real-passphrase-system";
const VALUE: &str = "not-a-real-secret-system-token-51e0";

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

/// Every file under `root`, but those under `skip`, that holds one of
/// `needles`.
fn found_in_files(root: &Path, skip: &Path, needles: &[String]) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.starts_with(skip) {
                continue;
            }
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_file() {
                let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap_or_default()).into_owned();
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

fn disguises(value: &str) -> Vec<String> {
    use base64::engine::general_purpose::{STANDARD, URL_SAFE};
    let hex: String = value.bytes().map(|byte| format!("{byte:02x}")).collect();
    vec![value.to_string(), STANDARD.encode(value), URL_SAFE.encode(value), hex.to_uppercase(), hex]
}

/// The names of the files in the scratch home's `keys` that start with
/// `start`.
fn kept(h: &Harness, start: &str) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(h.paths.root().join("keys"))
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .filter(|name| name.starts_with(start))
        .collect();
    names.sort();
    names
}

/// The kept text of a one-entry value in this file of `keys`.
fn kept_text(h: &Harness, file: &str) -> String {
    let first = std::fs::read_to_string(h.paths.root().join("keys").join(file)).unwrap();
    let (count, text) = first.split_once(':').unwrap();
    assert_eq!(count, "1", "a short value is one entry");
    text.to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_system_store_keeps_secrets_with_or_without_a_passphrase() {
    let h = Harness::start_with("secrets-system", ENV).await;
    assert_eq!(std::env::var("OCTET_SECRET_STORE").unwrap(), "file-as-system", "the key store is not fenced");
    if !cfg!(debug_assertions) {
        println!("A release build takes file-as-system as plain files: nothing to try here.");
        h.finish().await;
        return;
    }
    // What a command prints is checked before any assertion can print it.
    let mut needles = disguises(VALUE);
    needles.extend(disguises(PASSPHRASE));
    let printed = |text: &str| {
        assert!(
            !needles.iter().any(|needle| text.contains(needle.as_str())),
            "a value or passphrase was printed"
        );
    };

    let list = h.client.secrets().await.unwrap();
    assert_eq!((list.lock, list.lock_required), (SecretLockState::None, false));

    // Added without a passphrase: nothing is asked but the value, and it
    // is kept as it is.
    let (ok, text) = octet_typed(&h, &["secret", "add", "token"], &format!("{VALUE}\n"));
    printed(&text);
    assert!(ok && text.contains("Added the secret token.") && !text.contains("passphrase"), "{text}");
    assert_eq!(kept(&h, ".secret-token."), [".secret-token.a"]);
    let text = kept_text(&h, ".secret-token.a");
    assert_eq!(secret_lock::form(&text).unwrap(), Form::Plain);
    assert_eq!(secret_lock::open(None, "token", &text).unwrap().as_str(), VALUE);
    let (ok, text) = h.octet(&["secret", "lock"]);
    printed(&text);
    assert!(ok && text.contains("The secrets have no passphrase, so they cannot be locked."), "{text}");
    // Without a passphrase, asking once per thread is changed as any rule,
    // with nothing asked (there is nothing to type).
    let (ok, text) = octet_typed(&h, &["secret", "change", "token", "--ask", "thread"], "");
    printed(&text);
    assert!(ok && text.contains("Changed the secret token."), "{text}");
    let rule = |list: &octet_core::proto::SecretList| list.secrets[0].rule;
    assert_eq!(rule(&h.client.secrets().await.unwrap()), octet_core::proto::ServerRule::Thread);
    let list = h.client.secret_change("token", None, Some(octet_core::proto::ServerRule::Ask)).await.unwrap();
    assert_eq!(rule(&list), octet_core::proto::ServerRule::Ask);
    let list =
        h.client.secret_change("token", None, Some(octet_core::proto::ServerRule::Thread)).await.unwrap();
    assert_eq!(rule(&list), octet_core::proto::ServerRule::Thread);
    let list = h.client.secret_change("token", None, Some(octet_core::proto::ServerRule::Ask)).await.unwrap();
    assert_eq!(rule(&list), octet_core::proto::ServerRule::Ask);

    // A passphrase set: every value is sealed into its other place and the
    // plain copy is gone.
    let (ok, text) = octet_typed(&h, &["secret", "passphrase"], &format!("{PASSPHRASE}\n{PASSPHRASE}\n"));
    printed(&text);
    assert!(ok && text.contains("Set the passphrase; every secret is locked with it."), "{text}");
    assert_eq!(h.client.secrets().await.unwrap().lock, SecretLockState::Open);
    assert_eq!(kept(&h, ".secret-token."), [".secret-token.b"]);
    let lock_files = kept(&h, ".secrets-lock.");
    assert_eq!(lock_files.len(), 1, "{lock_files:?}");
    let lock = std::fs::read_to_string(h.paths.root().join("keys").join(&lock_files[0])).unwrap();
    let key = secret_lock::unlock(&lock, PASSPHRASE).unwrap();
    let text = kept_text(&h, ".secret-token.b");
    assert_eq!(secret_lock::form(&text).unwrap(), Form::Sealed);
    assert!(secret_lock::open(None, "token", &text).is_err());
    assert_eq!(secret_lock::open(Some(&key), "token", &text).unwrap().as_str(), VALUE);

    // Locked, then the passphrase taken away: the value is kept as it is
    // again, and the lock is gone.
    let (ok, text) = h.octet(&["secret", "lock"]);
    printed(&text);
    assert!(ok && text.contains("Locked the secrets."), "{text}");
    let (ok, text) = octet_typed(&h, &["secret", "passphrase", "--remove"], "not-the-passphrase\n");
    printed(&text);
    assert!(!ok && text.contains("That passphrase does not open the secrets."), "{text}");
    let (ok, text) = octet_typed(&h, &["secret", "passphrase", "--remove"], &format!("{PASSPHRASE}\n"));
    printed(&text);
    assert!(ok && text.contains("Removed the passphrase; the secrets are kept without one."), "{text}");
    assert_eq!(h.client.secrets().await.unwrap().lock, SecretLockState::None);
    assert!(kept(&h, ".secrets-lock.").is_empty());
    assert_eq!(kept(&h, ".secret-token."), [".secret-token.a"]);
    let text = kept_text(&h, ".secret-token.a");
    assert_eq!(secret_lock::open(None, "token", &text).unwrap().as_str(), VALUE);
    let (ok, text) = octet_typed(&h, &["secret", "passphrase", "--remove"], "");
    printed(&text);
    assert!(ok && text.contains("The secrets have no passphrase to remove."), "{text}");

    // The value is only in the (stand-in) system store; the passphrase is
    // nowhere, and neither is in anything printed.
    // (Only where a leak is is named, never what leaked.)
    let leaks: Vec<PathBuf> = found_in_files(&h.scratch(), &h.paths.root().join("keys"), &needles)
        .into_iter()
        .map(|(path, _)| path)
        .collect();
    assert!(leaks.is_empty(), "a value or passphrase is kept in {leaks:?}");
    let passphrase = disguises(PASSPHRASE);
    let in_store: Vec<PathBuf> =
        found_in_files(&h.paths.root().join("keys"), Path::new("/nowhere"), &passphrase)
            .into_iter()
            .map(|(path, _)| path)
            .collect();
    assert!(in_store.is_empty(), "the passphrase is kept in {in_store:?}");
    h.finish().await;
}
