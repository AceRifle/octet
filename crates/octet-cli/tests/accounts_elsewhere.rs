//! Subscriptions across the person's machines: each machine signs in
//! itself, and all the others are told is what it is signed in to (the
//! service, the name it was given, who it is signed in as, and the
//! account's id: the `signed_in` kind of the shared set). From that a
//! machine offers "Sign in" for what it lacks, signs in under the other
//! machine's id, and takes a Model Profile that names the other machine's
//! accounts.
//!
//! Two engines joined through a real Connect hub on 127.0.0.1 (see
//! `common::connect`) for what travels; one engine with a `joined.json`
//! written by hand (a window-only joining: no link starts) for the rest,
//! with the test playing the link. No internet, no Tailscale, no real key
//! store, no real account.

mod common;

use std::path::{Path, PathBuf};

use common::connect::*;
use common::*;
use octet_connect::{files, Channel, Session};
use octet_core::event::EventKind;
use octet_core::model::{Profile, Target};
use octet_core::proto::{
    AccountElsewhere, EngineFrame, Notification, Request, Response, SharedEntry, SharedFailure, SharedItem,
    SharedKey, UiFrame,
};
use serde_json::{json, Value};

/// A token planted in a stand-in's login folder: it must turn up nowhere
/// but there.
const TOKEN: &str = "tok-login-never-leaves-7d3e9a1f";

// ───────────────────────── asking an engine ─────────────────────────

async fn list(h: &Harness) -> Vec<SharedEntry> {
    match h.client.request(Request::SharedList {}).await.unwrap() {
        Response::SharedList { items } => items,
        other => panic!("not a list: {other:?}"),
    }
}

/// The `signed_in` items listed, by name.
async fn signed_in_names(h: &Harness) -> Vec<String> {
    list(h).await.into_iter().filter(|entry| entry.kind == "signed_in").map(|entry| entry.name).collect()
}

async fn get(h: &Harness, kind: &str, name: &str) -> Option<Value> {
    let keys = vec![SharedKey { kind: kind.into(), name: name.into() }];
    match h.client.request(Request::SharedGet { keys }).await.unwrap() {
        Response::Shared { mut items } => items.remove(0).content,
        other => panic!("not items: {other:?}"),
    }
}

async fn apply(h: &Harness, items: Vec<SharedItem>) -> Vec<SharedFailure> {
    match h.client.request(Request::SharedApply { items }).await.unwrap() {
        Response::SharedApplied { failed } => failed,
        other => panic!("not applied: {other:?}"),
    }
}

fn item(kind: &str, name: &str, content: Value) -> SharedItem {
    SharedItem { kind: kind.into(), name: name.into(), content: Some(content), ..SharedItem::default() }
}

/// Another machine's `signed_in` item, as its link brings it.
fn signed_in(device: &str, account: &str, provider: &str, label: &str, identity: &str) -> SharedItem {
    let content = json!({ "device": device, "account": account, "provider": provider, "label": label, "identity": identity });
    item("signed_in", &format!("{device}.{account}"), content)
}

fn profile(alias: &str, rows: &[(&str, &str)], accounts: Option<&[&str]>) -> Profile {
    Profile {
        alias: alias.into(),
        rows: rows.iter().map(|(provider, model)| Target::new(*provider, *model)).collect(),
        accounts: accounts.map(|ids| ids.iter().map(|id| id.to_string()).collect()),
    }
}

async fn on_profile(h: &Harness, alias: &str) -> anyhow::Result<octet_core::proto::ThreadSnapshot> {
    let create = Request::ThreadCreate {
        project_dir: h.project.clone(),
        target: None,
        account: None,
        permission: None,
        title: None,
        profile: Some(alias.into()),
        isolation: None,
    };
    match h.client.request(create).await? {
        Response::Thread(thread) => Ok(thread),
        other => panic!("not a thread: {other:?}"),
    }
}

/// This engine's computer joined a Connect as `name`, as a window only:
/// it knows its device id, and no link is started for it.
fn join_by_hand(h: &Harness, device: &str, name: &str) {
    let joined = files::Joined {
        address: "ws://127.0.0.1:9".into(),
        hub_key: "not-used".into(),
        device: device.into(),
        name: name.into(),
        machine: false,
    };
    files::write_joined(&h.paths, &joined).unwrap();
}

const SERVER: &str = "d_server000001";
const PC: &str = "d_pcpcpcpc0001";

// ───────────────────────── searching ─────────────────────────

fn every_file(dir: &Path, into: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            every_file(&path, into);
        } else if path.is_file() {
            into.push(path);
        }
    }
}

/// The `signed_in` items Connect holds (also kept versions): name and content.
fn hub_signed_in(server: &Path) -> Vec<(String, Value)> {
    let mut files = Vec::new();
    every_file(&server.join("connect").join("shared"), &mut files);
    let mut found = Vec::new();
    for file in files {
        let Some(held) =
            std::fs::read_to_string(&file).ok().and_then(|text| serde_json::from_str::<Value>(&text).ok())
        else {
            continue;
        };
        for head in ["head", "kept"] {
            if held[head]["kind"] == "signed_in" {
                found.push((
                    held[head]["name"].as_str().unwrap_or_default().to_string(),
                    held["content"].clone(),
                ));
            }
        }
    }
    found
}

/// What a `signed_in` item may hold: these five fields, all text, and
/// nothing else.
fn only_the_four_things(content: &Value) {
    let fields = content.as_object().unwrap_or_else(|| panic!("not an object: {content}"));
    let mut names: Vec<&str> = fields.keys().map(String::as_str).collect();
    names.sort();
    assert_eq!(names, ["account", "device", "identity", "label", "provider"], "{content}");
    assert!(fields.values().all(Value::is_string), "{content}");
}

// ───────────────────────── a window somewhere else ─────────────────────────

/// A window on another device, asking through a channel.
struct Remote {
    channel: Channel,
    next_id: u64,
}

impl Remote {
    async fn open(session: &Session, machine: &str) -> Remote {
        session.up().await.expect("the session did not come up");
        let channel = session.open(machine).await.expect("the machine was not opened");
        Remote { channel, next_id: 100 }
    }

    async fn ask(&mut self, req: Request) -> Result<Response, String> {
        self.next_id += 1;
        let wanted = self.next_id;
        self.channel.send(&UiFrame { id: wanted, req, request_id: None }).expect("the channel is closed");
        loop {
            let text = tokio::time::timeout(PATIENCE, self.channel.next())
                .await
                .unwrap_or_else(|_| panic!("nothing came through the channel for {PATIENCE:?}"))
                .unwrap_or_else(|| panic!("the channel closed: {:?}", self.channel.why()));
            if let Ok(EngineFrame::Response { id, ok, err }) = serde_json::from_str(&text) {
                if id == wanted {
                    return ok.ok_or_else(|| err.unwrap_or_default());
                }
            }
        }
    }
}

fn sign_in_for(provider: &str, account: &str) -> Request {
    Request::SignInStart {
        provider: provider.into(),
        label: None,
        device: true,
        account: Some(account.into()),
        code_free: false,
        again: None,
    }
}

/// The end of a sign-in: the account it added and the sentence that came with it.
async fn sign_in_ended(
    h: &mut Harness,
    id: &str,
) -> (Option<octet_core::model::Account>, Option<String>, Option<String>) {
    let ended =
        h.notice(|notice| matches!(notice, Notification::SignInDone { id: ended, .. } if ended == id)).await;
    let Notification::SignInDone { account, error, note, .. } = ended else { unreachable!() };
    (account, error, note)
}

fn elsewhere(
    provider: &str,
    label: &str,
    identity: &str,
    account: &str,
    devices: &[&str],
) -> AccountElsewhere {
    AccountElsewhere {
        provider: provider.into(),
        label: label.into(),
        identity: identity.into(),
        account: account.into(),
        devices: devices.iter().map(|device| device.to_string()).collect(),
    }
}

// ───────────────────────── the tests ─────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_a_machine_is_signed_in_to_is_known_on_the_others_and_nothing_else_leaves() {
    let mut two = Two::start("elsewhere").await;
    let pc = joined(&two.p.paths).device;
    let (s, p) = (&mut two.s, &mut two.p);

    // On the PC: a Claude "work" and a Codex, each with a login (and a
    // token planted in it).
    let work = p.account("claude", "work").await;
    let codex = p.account("codex", "personal").await;
    for account in [&work, &codex] {
        std::fs::write(p.login_folder(account).join("token.json"), format!("{{\"token\":\"{TOKEN}\"}}"))
            .unwrap();
    }

    // The server is told, and lists both with the PC's device.
    let told =
        s.notice(|notice| matches!(notice, Notification::AccountsElsewhere(list) if list.len() == 2)).await;
    let Notification::AccountsElsewhere(told) = told else { unreachable!() };
    let both = vec![
        elsewhere("claude", "work", "work@example.com", "acct-work", &[&pc]),
        elsewhere("codex", "personal", "personal@example.com", "acct-personal", &[&pc]),
    ];
    assert_eq!(told, both);
    assert_eq!(s.client.accounts_elsewhere().await.unwrap(), both);
    // The PC lists none of its own.
    assert_eq!(p.client.accounts_elsewhere().await.unwrap(), []);
    // Neither became an account on the server.
    assert!(s.client.accounts().await.unwrap().is_empty());

    // Nothing but the four things leaves: what the PC hands its link for
    // `signed_in`, and everything Connect holds of it.
    let mine = signed_in_names(p).await;
    assert_eq!(mine, [format!("{pc}.acct-personal"), format!("{pc}.acct-work")]);
    for name in &mine {
        let content = get(p, "signed_in", name).await.expect("it is handed out");
        only_the_four_things(&content);
        assert_eq!(content["device"], pc.as_str());
    }
    let held = hub_signed_in(s.paths.root());
    assert!(held.len() >= 2, "{held:?}");
    for (name, content) in &held {
        only_the_four_things(content);
        assert!(name.starts_with(&format!("{pc}.")), "{name}");
    }
    // The server lists them back as they came, so all is in step.
    let theirs = signed_in_names(s).await;
    assert_eq!(theirs, mine);

    // Removed on the PC: gone from the server's list.
    p.client.remove_account("acct-personal").await.unwrap();
    s.notice(|notice| matches!(notice, Notification::AccountsElsewhere(list) if list.len() == 1)).await;
    assert_eq!(s.client.accounts_elsewhere().await.unwrap(), both[..1]);

    // No login and no path to one anywhere on the server, which is
    // Connect too: not in what Connect holds, not in the database, not in
    // a log.
    let profiles = p.paths.profiles_dir().display().to_string();
    let needles = [
        TOKEN.to_string(),
        "fake-login".to_string(),
        profiles.clone(),
        profiles.replace('\\', "\\\\"),
        "profiles/".to_string(),
        "profiles\\\\".to_string(),
    ];
    let mut files = Vec::new();
    every_file(s.paths.root(), &mut files);
    let mut holding = Vec::new();
    for file in &files {
        let text = String::from_utf8_lossy(&std::fs::read(file).unwrap_or_default()).into_owned();
        for needle in &needles {
            if text.contains(needle.as_str()) {
                holding.push(format!("{} holds {needle}", file.display()));
            }
        }
    }
    assert_eq!(holding, Vec::<String>::new());

    // The PC is removed from Connect: nothing of it is elsewhere any more.
    let removed = ok(s, &["connect", "devices", "--remove", "PC"]).await;
    assert!(removed.contains("PC"), "{removed}");
    s.notice(|notice| matches!(notice, Notification::AccountsElsewhere(list) if list.is_empty())).await;
    assert_eq!(s.client.accounts_elsewhere().await.unwrap(), []);
    soon("the server lists none of the PC's", || async { signed_in_names(s).await.is_empty() }).await;

    two.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_subscription_of_another_machine_is_signed_in_here_under_its_id() {
    let mut two = Two::start("elsewhere-sign-in").await;
    let (pc, server) = (joined(&two.p.paths).device, two.server.clone());
    two.p.account("codex", "personal").await;
    two.s.sign_ins_wait();
    two.s.notice(|notice| matches!(notice, Notification::AccountsElsewhere(list) if list.len() == 1)).await;

    // From the PC, through a channel: sign the server in to the PC's Codex.
    let session = window(&two.p.paths);
    let mut remote = Remote::open(&session, &server).await;
    // (The server signs in as the same person.)
    std::fs::write(two.s.paths.root().join("fake-sign-in-as"), "Personal@example.com").unwrap();
    let Ok(Response::SignIn(step)) = remote.ask(sign_in_for("codex", "acct-personal")).await else {
        panic!("the sign-in did not start")
    };
    assert_eq!(step.address.as_deref(), Some("https://fake.example/codex/device"));
    two.s.approve_sign_in();
    let (account, error, note) = sign_in_ended(&mut two.s, &step.id).await;
    let account = account.unwrap_or_else(|| panic!("no account: {error:?}"));
    assert_eq!(
        (account.id.as_str(), account.label.as_str()),
        ("acct-personal", "personal"),
        "the PC's id and name"
    );
    assert_eq!(note, None);
    // (Its login is in a folder of its own, never named after the id.)
    let folder = account.profile_dir.clone().unwrap();
    assert!(
        folder.starts_with(two.s.paths.profiles_dir()) && !folder.ends_with("acct-personal"),
        "{folder:?}"
    );
    // Not elsewhere any more (the windows were told before the sign-in
    // ended); and the server says it is signed in to it.
    assert_eq!(two.s.client.accounts_elsewhere().await.unwrap(), []);
    let said = signed_in_names(&two.s).await;
    assert!(said.contains(&format!("{server}.acct-personal")), "{said:?}");
    assert!(said.contains(&format!("{pc}.acct-personal")), "{said:?}");
    // The PC hears of it, and has it itself: nothing is elsewhere for it.
    soon("the PC has the server's item", || async {
        signed_in_names(&two.p).await.contains(&format!("{server}.acct-personal"))
    })
    .await;
    assert_eq!(two.p.client.accounts_elsewhere().await.unwrap(), []);

    // Again for the same id: refused, with a sentence.
    let refused = remote.ask(sign_in_for("codex", "acct-personal")).await.unwrap_err();
    assert_eq!(refused, "This computer already has that account (“personal”).");
    let refused = remote.ask(sign_in_for("codex", "not an id!")).await.unwrap_err();
    assert!(refused.contains("is not an account id"), "{refused}");

    // A Claude account on the PC, signed in on the server as somebody else:
    // still added, under an id of its own, and said so.
    two.p.account("claude", "work").await;
    two.s.notice(|notice| matches!(notice, Notification::AccountsElsewhere(list) if list.len() == 1)).await;
    let refused = remote.ask(sign_in_for("codex", "acct-work")).await.unwrap_err();
    assert_eq!(refused, "That account is a Claude Code account, not a Codex one.");
    std::fs::write(two.s.paths.root().join("fake-sign-in-as"), "someone@example.com").unwrap();
    let Ok(Response::SignIn(step)) = remote.ask(sign_in_for("claude", "acct-work")).await else {
        panic!("the sign-in did not start")
    };
    two.s.approve_sign_in();
    let (account, error, note) = sign_in_ended(&mut two.s, &step.id).await;
    let account = account.unwrap_or_else(|| panic!("no account: {error:?}"));
    assert_ne!(account.id, "acct-work");
    assert_eq!(account.identity.as_deref(), Some("someone@example.com (max)"));
    assert_eq!(account.label, "someone@example.com", "not the PC's name for its own account");
    assert_eq!(
        note.as_deref(),
        Some("It is signed in as someone@example.com, not as work@example.com, so it was added as its own account.")
    );
    // The PC's is still elsewhere: it is somebody else's.
    let left = two.s.client.accounts_elsewhere().await.unwrap();
    assert_eq!(left, [elsewhere("claude", "work", "work@example.com", "acct-work", &[&pc])]);

    drop(remote);
    drop(session);
    two.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_account_under_two_ids_is_the_same_account_here() {
    let mut h = Harness::start("elsewhere-same").await;
    join_by_hand(&h, SERVER, "Server");
    // Signed in here itself, under its own id; the PC has the same person.
    let mine = h.account("codex", "mine").await;
    assert_eq!(signed_in_names(&h).await, [format!("{SERVER}.acct-mine")]);
    let theirs = signed_in(PC, "acct-pc-codex", "codex", "personal", "Mine@Example.com (plus)");
    // A profile that names the PC's id arrives with it, and is taken.
    let coder = profile("coder", &[("codex", "gpt-fake-sol")], Some(&["acct-pc-codex"]));
    let failed = apply(&h, vec![item("profile", "coder", json!(coder)), theirs.clone()]).await;
    assert_eq!(failed, []);
    assert_eq!(h.client.profiles().await.unwrap(), std::slice::from_ref(&coder), "as it came");
    // It is the same account: not elsewhere.
    assert_eq!(h.client.accounts_elsewhere().await.unwrap(), []);
    // The item is listed back as it came.
    assert_eq!(get(&h, "signed_in", &theirs.name).await, theirs.content);

    // A thread on the profile runs on this machine's own account.
    let thread = on_profile(&h, "coder").await.unwrap();
    assert_eq!(thread.meta.account.as_deref(), Some(mine.id.as_str()));
    let id = thread.meta.id.clone();
    h.subscribe(&id, 0).await;
    let events = h.ask(&id, "hello from either machine").await;
    assert!(!answer(&events).is_empty());
    assert_eq!(
        count(&events, |kind| matches!(kind, EventKind::Info { text } if text.contains("Skipped"))),
        0
    );
    h.wait_idle(&id).await;
    assert_eq!(h.snapshot(&id).await.meta.account.as_deref(), Some(mine.id.as_str()));
    // A window that names the PC's id gets this machine's account too.
    let set = h.client.set_account(&id, Some("acct-pc-codex".into())).await.unwrap();
    assert_eq!(set.meta.account.as_deref(), Some(mine.id.as_str()));
    let plain = h
        .client
        .create_thread(
            &h.project,
            Some(Target::new("codex", "gpt-fake-sol")),
            Some("acct-pc-codex".into()),
            None,
        )
        .await
        .unwrap();
    assert_eq!(plain.meta.account.as_deref(), Some(mine.id.as_str()));

    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_profile_cannot_use_here_is_passed_over_and_said_once() {
    let mut h = Harness::start("elsewhere-skipped").await;
    join_by_hand(&h, SERVER, "Server");
    let mine = h.account("codex", "mine").await;
    // The PC has a Claude "work" this machine is not signed in to.
    let failed = apply(&h, vec![signed_in(PC, "acct-pc-work", "claude", "work", "work@example.com")]).await;
    assert_eq!(failed, []);
    assert_eq!(
        h.client.accounts_elsewhere().await.unwrap(),
        [elsewhere("claude", "work", "work@example.com", "acct-pc-work", &[PC])]
    );

    // Claude first, then Codex: it runs on Codex, and says why, once.
    let both = profile(
        "both",
        &[("claude", "sonnet"), ("codex", "gpt-fake-sol")],
        Some(&["acct-pc-work", "acct-mine"]),
    );
    h.client.put_profile(both).await.unwrap();
    let thread = on_profile(&h, "both").await.unwrap();
    assert_eq!(thread.meta.account.as_deref(), Some(mine.id.as_str()));
    assert_eq!(thread.meta.target, Target::new("codex", "gpt-fake-sol"));
    let id = thread.meta.id.clone();
    h.subscribe(&id, 0).await;
    let events = h.ask(&id, "carry on wherever you can").await;
    assert!(!answer(&events).is_empty());
    h.wait_idle(&id).await;
    let line =
        "Skipped Claude Code (work): it is not signed in on Server. Sign in from Settings → Accounts, or on \
                Server itself.";
    let history = h.history(&id).await;
    let said = count(&history, |kind| matches!(kind, EventKind::Info { text } if text == line));
    let all: Vec<String> = history
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::Info { text } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(said, 1, "{all:?}");

    // A service that is not here at all is passed over and said too.
    let any = profile("any", &[("claude", "sonnet"), ("codex", "gpt-fake-sol")], None);
    h.client.put_profile(any).await.unwrap();
    let thread = on_profile(&h, "any").await.unwrap();
    let id = thread.meta.id.clone();
    h.subscribe(&id, 0).await;
    h.ask(&id, "anything").await;
    h.wait_idle(&id).await;
    let line =
        "Skipped Claude Code (sonnet): Claude Code is not signed in on Server. Sign in from Settings → \
                Accounts, or on Server itself.";
    assert_eq!(
        count(&h.history(&id).await, |kind| matches!(kind, EventKind::Info { text } if text == line)),
        1
    );

    // Nothing usable here: the plain reason.
    let none = profile("none", &[("claude", "sonnet")], Some(&["acct-pc-work"]));
    h.client.put_profile(none).await.unwrap();
    let refused = on_profile(&h, "none").await.unwrap_err().to_string();
    assert_eq!(
        refused,
        "The profile “none” has no account it can use on Server. Skipped Claude Code (work): it is not signed in on \
         Server. Sign in from Settings → Accounts, or on Server itself."
    );

    // An id known nowhere is refused, from a window and from Connect.
    let unknown = profile("lost", &[("codex", "gpt-fake-sol")], Some(&["acct-nowhere"]));
    let refused = h.client.put_profile(unknown.clone()).await.unwrap_err().to_string();
    assert_eq!(refused, "There is no such account.");
    let failed = apply(&h, vec![item("profile", "lost", json!(unknown))]).await;
    assert!(failed.len() == 1 && failed[0].why == "There is no such account.", "{failed:?}");
    // And a thread asked for on an account only the PC has says where it is.
    let refused = h
        .client
        .create_thread(&h.project, Some(Target::new("claude", "sonnet")), Some("acct-pc-work".into()), None)
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(
        refused,
        "Claude Code (work) is signed in on another of your machines, not on Server. Sign in to it here first."
    );

    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_machine_that_has_not_joined_lists_nothing_signed_in_and_nothing_elsewhere() {
    let h = Harness::start("elsewhere-alone").await;
    h.account("claude", "main").await;
    assert_eq!(signed_in_names(&h).await, Vec::<String>::new());
    assert_eq!(h.client.accounts_elsewhere().await.unwrap(), []);
    let failed = apply(&h, vec![signed_in(PC, "acct-pc-work", "claude", "work", "work@example.com")]).await;
    assert!(failed.len() == 1 && failed[0].why == "This computer is not part of a Connect.", "{failed:?}");
    assert_eq!(h.client.accounts_elsewhere().await.unwrap(), []);

    // Joined: its own is listed, another machine's is kept, and one under
    // its own device id is not taken from elsewhere.
    join_by_hand(&h, SERVER, "Server");
    assert_eq!(signed_in_names(&h).await, [format!("{SERVER}.acct-main")]);
    let failed = apply(
        &h,
        vec![
            signed_in(PC, "acct-pc-work", "claude", "work", "work@example.com"),
            signed_in(SERVER, "acct-forged", "claude", "forged", "me@example.com"),
            item("signed_in", &format!("{PC}.acct-other"), json!({ "device": PC, "account": "acct-x" })),
            SharedItem {
                name: format!("{PC}.acct-other"),
                ..signed_in(PC, "acct-x", "claude", "x", "x@example.com")
            },
        ],
    )
    .await;
    let why: Vec<&str> = failed.iter().map(|failure| failure.why.as_str()).collect();
    assert_eq!(why.len(), 3, "{why:?}");
    assert!(why[0].contains("this computer's own"), "{why:?}");
    assert!(why[1].contains("came in a form this Octet does not know"), "{why:?}");
    assert!(why[2].contains("does not name the machine and the account"), "{why:?}");
    assert_eq!(h.client.accounts_elsewhere().await.unwrap().len(), 1);
    // Left again (the file is gone): nothing is said to be elsewhere, and
    // nothing is listed.
    std::fs::remove_file(h.paths.connect_dir().join("joined.json")).unwrap();
    let deadline = std::time::Instant::now() + PATIENCE;
    while !h.client.accounts_elsewhere().await.unwrap().is_empty() {
        assert!(std::time::Instant::now() < deadline, "it still says something is elsewhere");
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    assert_eq!(signed_in_names(&h).await, Vec::<String>::new());

    h.finish().await;
}
