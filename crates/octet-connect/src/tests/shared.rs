//! The shared set: what the person's machines have in common, held by the
//! hub (`shared.rs`) and carried by each machine's link (`carry.rs`).
//!
//! The real hub and real sessions, with the link's own carrying over
//! stand-in engines (what a machine has is in the test's hands), and, for
//! the hub's rules with exact times, a machine that says the shared set's
//! messages by hand.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use chrono::{DateTime, Utc};
use octet_core::proto::{ConnectAccess, SharedEntry, SharedFailure, SharedItem, SharedKey};
use serde_json::value::RawValue;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

use super::mirror::Line;
use super::*;
use crate::carry::{self, Engine, Pace, SharedStatus};
use crate::client::{SharedLine, SharedSaid};
use crate::shared;
use crate::wire::{PutOutcome, SharedBody, SharedHead, SharedOverview};

mod secrets;

// ───────────────────────── a stand-in engine ─────────────────────────

type Key = (String, String);

fn key(kind: &str, name: &str) -> Key {
    (kind.to_string(), name.to_string())
}

fn hash_of(text: &str) -> String {
    octet_core::shared::hash(&json!(text))
}

/// What a machine has, and how its engine behaves.
#[derive(Default)]
struct Has {
    items: BTreeMap<Key, Value>,
    /// Here, but cannot be shared (with the engine's sentence).
    unfit: BTreeMap<Key, String>,
    /// Items the engine does not take in (with its sentence).
    refuses: BTreeMap<Key, String>,
    list_fails: bool,
    /// Listed, but `get` says they are not here.
    hides: BTreeSet<Key>,
    /// What this engine puts at the end of every text it takes in: it
    /// stores things slightly differently from what it is given.
    ending: Option<&'static str>,
    /// Every content this machine held at the moment it changed or
    /// deleted that item itself.
    superseded: BTreeSet<String>,
    /// Every item `apply` was asked to take.
    applied: Vec<Key>,
    /// Changed here by the person in the instant before `apply` writes
    /// (once): `apply` then finds that `was` is no longer so.
    sneak: BTreeMap<Key, Value>,
    /// The key store this engine reads the network key from, like the
    /// real one: secret items (`account`, `tool_server`) are then "sealed"
    /// with that key's id, and listed unfit without one.
    keeper: Option<Arc<MemKeeper>>,
    poke: Option<mpsc::UnboundedSender<()>>,
    /// Its items are files, like skills: each is listed with its time of
    /// change (`stamps`), which writing here or taking in sets to now.
    /// Otherwise they are like the kinds in the engine's state: no time.
    files: bool,
    stamps: BTreeMap<Key, DateTime<Utc>>,
}

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<Has>>);

impl Fake {
    fn has(&self) -> std::sync::MutexGuard<'_, Has> {
        self.0.lock().unwrap()
    }
}

/// A key store in memory, as a link is handed one. It can be made to fail.
#[derive(Default)]
struct MemKeeper {
    text: Mutex<Option<String>>,
    fails: std::sync::atomic::AtomicBool,
}

impl MemKeeper {
    fn failing(&self) -> bool {
        self.fails.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn fail(&self, fails: bool) {
        self.fails.store(fails, std::sync::atomic::Ordering::SeqCst);
    }

    /// The key as the engine reads it: none while the store fails.
    fn key(&self) -> Option<octet_core::shared::NetworkKey> {
        if self.failing() {
            return None;
        }
        self.text.lock().unwrap().as_deref().and_then(octet_core::shared::NetworkKey::from_text)
    }

    fn set(&self, key: &octet_core::shared::NetworkKey) {
        *self.text.lock().unwrap() = Some(key.to_text());
    }
}

impl crate::grants::Keeper for MemKeeper {
    fn read(&self) -> Result<Option<String>, String> {
        if self.failing() {
            return Err("the key store is locked just now".to_string());
        }
        Ok(self.text.lock().unwrap().clone())
    }

    fn keep(&self, text: &str) -> Result<(), String> {
        if self.failing() {
            return Err("the key store is locked just now".to_string());
        }
        *self.text.lock().unwrap() = Some(text.to_string());
        Ok(())
    }
}

const NO_KEY: &str = "This computer has no key for sharing secrets yet.";

impl Has {
    /// The id of the network key the engine has now.
    fn key_id(&self) -> Option<String> {
        self.keeper.as_ref()?.key().map(|key| key.id)
    }

    /// The hash an item is listed with: for a secret, made with the key
    /// (here: its id in front of the plain hash).
    fn listed_hash(&self, key: &Key) -> Option<String> {
        let content = self.items.get(key)?;
        let plain = octet_core::shared::hash(content);
        if octet_core::shared::is_secret(&key.0) {
            return self.key_id().map(|id| format!("{id}:{plain}"));
        }
        Some(plain)
    }
}

impl Engine for Fake {
    async fn list(&mut self) -> Result<Vec<SharedEntry>, String> {
        let has = self.has();
        if has.list_fails {
            return Err("the stand-in engine does not list".to_string());
        }
        let mut entries: Vec<SharedEntry> = has
            .items
            .keys()
            .filter(|key| !has.unfit.contains_key(*key))
            .map(|key| {
                let hash = has.listed_hash(key);
                SharedEntry {
                    kind: key.0.clone(),
                    name: key.1.clone(),
                    unfit: hash.is_none().then(|| NO_KEY.to_string()),
                    hash: hash.unwrap_or_default(),
                    changed: has.stamps.get(key).copied().filter(|_| has.files),
                }
            })
            .collect();
        entries.extend(has.unfit.iter().map(|((kind, name), why)| SharedEntry {
            kind: kind.clone(),
            name: name.clone(),
            hash: String::new(),
            unfit: Some(why.clone()),
            changed: None,
        }));
        Ok(entries)
    }

    async fn get(&mut self, keys: Vec<SharedKey>) -> Result<Vec<SharedItem>, String> {
        let has = self.has();
        Ok(keys
            .into_iter()
            .map(|SharedKey { kind, name }| {
                let key = (kind, name);
                let hidden = has.hides.contains(&key) || has.unfit.contains_key(&key);
                let content = has.items.get(&key).filter(|_| !hidden).cloned();
                if octet_core::shared::is_secret(&key.0) {
                    // Sealed: the key's id and the content (a stand-in for
                    // the real sealing, which the engine's own tests check).
                    let (Some(content), Some(id)) = (content, has.key_id()) else {
                        return SharedItem { kind: key.0, name: key.1, ..SharedItem::default() };
                    };
                    let hash = has.listed_hash(&key);
                    let sealed = json!({"key": id, "sealed": content});
                    return SharedItem { kind: key.0, name: key.1, content: Some(sealed), hash, was: None };
                }
                SharedItem { kind: key.0, name: key.1, content, ..SharedItem::default() }
            })
            .collect())
    }

    async fn apply(&mut self, items: Vec<SharedItem>) -> Result<Vec<SharedFailure>, String> {
        let mut has = self.has();
        let mut failed = Vec::new();
        for item in items {
            let key = (item.kind.clone(), item.name.clone());
            has.applied.push(key.clone());
            let refused = has.refuses.get(&key).or_else(|| has.unfit.get(&key)).cloned();
            if let Some(why) = refused {
                failed.push(SharedFailure {
                    kind: item.kind,
                    name: item.name,
                    why,
                    ..SharedFailure::default()
                });
                continue;
            }
            if let Some(sneaked) = has.sneak.remove(&key) {
                has.items.insert(key.clone(), sneaked);
            }
            let mut item = item;
            if octet_core::shared::is_secret(&key.0) {
                let fail = |why: &str| SharedFailure {
                    kind: key.0.clone(),
                    name: key.1.clone(),
                    why: why.to_string(),
                    ..SharedFailure::default()
                };
                let Some(id) = has.key_id() else {
                    failed.push(fail(NO_KEY));
                    continue;
                };
                if let Some(sealed) = item.content.take() {
                    if sealed.get("key").and_then(Value::as_str) != Some(id.as_str()) {
                        failed.push(fail("It was sealed with a key this computer does not have (yet)."));
                        continue;
                    }
                    item.content = sealed.get("sealed").cloned();
                }
            }
            // Only if what is here is still what the link saw.
            if let Some(was) = &item.was {
                let here = has.listed_hash(&key).unwrap_or_default();
                if here != *was {
                    failed.push(SharedFailure {
                        kind: item.kind,
                        name: item.name,
                        why: "It changed here meanwhile.".into(),
                        changed_here: true,
                    });
                    continue;
                }
            }
            // (A file that is written gets the time it was written.)
            match item.content {
                Some(_) if has.files => {
                    has.stamps.insert(key.clone(), Utc::now());
                }
                Some(_) => {}
                None => {
                    has.stamps.remove(&key);
                }
            }
            match item.content {
                Some(Value::String(text)) if has.ending.is_some() => {
                    let stored = format!("{}{}", text.trim_end(), has.ending.unwrap_or_default());
                    has.items.insert(key, json!(stored));
                }
                Some(content) => {
                    has.items.insert(key, content);
                }
                None => {
                    has.items.remove(&key);
                }
            }
        }
        Ok(failed)
    }
}

// ───────────────────────── a machine ─────────────────────────

fn pace() -> Pace {
    Pace {
        look: Duration::from_millis(50),
        answer: Duration::from_secs(2),
        puts: 4,
        gets: 4,
        keep_look: Duration::from_secs(60),
    }
}

struct Running {
    session: Session,
    task: JoinHandle<()>,
    status: Arc<Mutex<Option<SharedStatus>>>,
}

/// A machine of the person's: its device, its home (where `shared.json`
/// is), what it has, and, while it is on, its link's carrying.
struct Machine {
    member: Member,
    home: Paths,
    fake: Fake,
    access: watch::Sender<ConnectAccess>,
    running: Option<Running>,
    /// Where its link keeps the network key; none: it does not hand it on.
    secrets: Option<carry::Secrets>,
    /// Its link's pace (`pace()` unless a test says otherwise).
    pace: Pace,
}

impl Machine {
    async fn new(server: &Server, name: &str) -> Machine {
        Self::with(server.device(name, true, false).await, name)
    }

    fn with(member: Member, name: &str) -> Machine {
        Machine {
            member,
            home: scratch(&format!("shared-{name}")),
            fake: Fake::default(),
            access: watch::channel(ConnectAccess::Everything).0,
            running: None,
            secrets: None,
            pace: pace(),
        }
    }

    /// A machine whose items are files, each with its time of change.
    async fn of_files(server: &Server, name: &str) -> Machine {
        let machine = Self::new(server, name).await;
        machine.fake.has().files = true;
        machine
    }

    async fn on(server: &Server, name: &str) -> Machine {
        let mut machine = Self::new(server, name).await;
        machine.start();
        machine
    }

    fn id(&self) -> &str {
        self.member.id()
    }

    /// The link starts: towards the hub, or towards `port` instead.
    fn start_at(&mut self, port: Option<u16>) {
        assert!(self.running.is_none(), "it is on already");
        let mut options = self.member.options(Kind::Machine);
        if let Some(port) = port {
            options.address = format!("ws://127.0.0.1:{port}");
        }
        let mut session = Session::start(options).unwrap();
        let (poke, poked) = mpsc::unbounded_channel();
        let status = Arc::new(Mutex::new(None));
        let said = status.clone();
        let task = tokio::spawn(carry::run(carry::Setup {
            paths: self.home.clone(),
            device: self.member.joined.device.clone(),
            hub_key: self.member.joined.hub_key.clone(),
            engine: self.fake.clone(),
            engine_can: true,
            hub: session.shared().unwrap(),
            access: self.access.subscribe(),
            poke: poked,
            pace: self.pace.clone(),
            say: Box::new(move |status| *said.lock().unwrap() = Some(status)),
            secrets: self.secrets.clone(),
        }));
        self.fake.has().poke = Some(poke);
        self.running = Some(Running { session, task, status });
    }

    fn start(&mut self) {
        self.start_at(None);
    }

    /// The link ends (the machine is off, or its link was stopped).
    async fn stop(&mut self) {
        if let Some(running) = self.running.take() {
            running.task.abort();
            let _ = running.task.await;
            drop(running.session);
        }
        self.fake.has().poke = None;
    }

    fn poke(&self) {
        if let Some(poke) = &self.fake.has().poke {
            let _ = poke.send(());
        }
    }

    /// The person changes something on this machine. Gives the time of
    /// change it has (on a machine of files), taken while the engine is
    /// held: a look that begins after it sees the change.
    fn write(&self, kind: &str, name: &str, text: &str) -> DateTime<Utc> {
        self.write_with(kind, name, text, None)
    }

    /// The same, with the time of change the file has (on a machine of
    /// files): a file put back as it was, or a clock that is off.
    fn write_at(&self, kind: &str, name: &str, text: &str, at: DateTime<Utc>) {
        self.write_with(kind, name, text, Some(at));
    }

    fn write_with(&self, kind: &str, name: &str, text: &str, at: Option<DateTime<Utc>>) -> DateTime<Utc> {
        let mut has = self.fake.has();
        let at = at.unwrap_or_else(Utc::now);
        if let Some(Value::String(before)) = has.items.insert(key(kind, name), json!(text)) {
            has.superseded.insert(before);
        }
        has.stamps.insert(key(kind, name), at);
        drop(has);
        self.poke();
        at
    }

    fn delete(&self, kind: &str, name: &str) {
        let mut has = self.fake.has();
        if let Some(Value::String(before)) = has.items.remove(&key(kind, name)) {
            has.superseded.insert(before);
        }
        has.stamps.remove(&key(kind, name));
        drop(has);
        self.poke();
    }

    /// When the link wrote down that an item changed here, and with which
    /// hash (none: a deletion), as `shared.json` holds it.
    fn noted(&self, kind: &str, name: &str) -> Option<(Option<String>, DateTime<Utc>)> {
        let agreed: Value = serde_json::from_str(&self.agreed()).ok()?;
        let entry = agreed["items"]
            .as_array()?
            .iter()
            .find(|entry| entry["kind"] == kind && entry["name"] == name)?;
        let changed = entry.get("changed")?;
        let hash = changed.get("hash").and_then(Value::as_str).map(str::to_string);
        Some((hash, changed["at"].as_str()?.parse().ok()?))
    }

    /// When the link last looked, as `shared.json` holds it.
    fn looked(&self) -> Option<DateTime<Utc>> {
        let agreed: Value = serde_json::from_str(&self.agreed()).ok()?;
        agreed["looked"].as_str()?.parse().ok()
    }

    fn text(&self, kind: &str, name: &str) -> Option<String> {
        self.fake.has().items.get(&key(kind, name)).and_then(Value::as_str).map(str::to_string)
    }

    fn set(&self) -> BTreeMap<Key, Value> {
        self.fake.has().items.clone()
    }

    fn status(&self) -> Option<SharedStatus> {
        self.running.as_ref().and_then(|running| running.status.lock().unwrap().clone())
    }

    fn state(&self) -> String {
        self.status().map(|status| status.state).unwrap_or_default()
    }

    /// How often the engine was asked to take this item in.
    fn applied(&self, kind: &str, name: &str) -> usize {
        self.fake.has().applied.iter().filter(|applied| **applied == key(kind, name)).count()
    }

    fn agreed(&self) -> String {
        std::fs::read_to_string(self.home.connect_shared_file()).unwrap_or_default()
    }

    async fn end(mut self) {
        self.stop().await;
        let _ = std::fs::remove_dir_all(self.home.root());
    }
}

async fn overview(server: &Server) -> SharedOverview {
    match server.ask(Question::Shared).await.unwrap() {
        Reply::Shared(overview) => overview,
        other => panic!("not an overview: {other:?}"),
    }
}

async fn head(server: &Server, kind: &str, name: &str) -> Option<SharedHead> {
    overview(server).await.heads.into_iter().find(|head| head.kind == kind && head.name == name)
}

/// Whether everyone is in step and holds what the hub holds.
async fn settled(server: &Server, machines: &[&Machine]) -> Result<(), String> {
    for machine in machines {
        if machine.state() != carry::IN_STEP {
            return Err(format!("{} is {:?}", machine.member.joined.name, machine.status()));
        }
    }
    let heads = overview(server).await.heads;
    let theirs: BTreeMap<Key, String> = heads
        .iter()
        .filter(|head| !head.deleted)
        .map(|head| (key(&head.kind, &head.name), head.hash.clone()))
        .collect();
    for machine in machines {
        let own: BTreeMap<Key, String> = machine
            .set()
            .iter()
            .map(|(key, content)| (key.clone(), octet_core::shared::hash(content)))
            .collect();
        if own != theirs {
            let differs: Vec<&Key> =
                own.keys().chain(theirs.keys()).filter(|key| own.get(*key) != theirs.get(*key)).collect();
            return Err(format!("{} and Connect differ in {differs:?}", machine.member.joined.name));
        }
    }
    Ok(())
}

/// Wait until everyone is connected, in step, and holds the same set as
/// the hub, and things stay that way for a while.
async fn settle(server: &Server, machines: &[&Machine]) {
    let (mut quiet, mut last) = (0, String::new());
    for _ in 0..1500 {
        match settled(server, machines).await {
            Ok(()) => quiet += 1,
            Err(why) => (quiet, last) = (0, why),
        }
        if quiet >= 8 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("things never settled: {last}");
}

/// Let several looks go by.
async fn a_while() {
    tokio::time::sleep(pace().look * 8).await;
}

async fn restart(server: &mut Server) {
    let mut options = server.options.clone();
    options.port = Some(server.port);
    let hub = soon(async {
        loop {
            match hub::start(options.clone()).await {
                Ok(hub) => break hub,
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        }
    })
    .await;
    server.hub = Some(hub);
}

/// A port of this computer nothing listens on: port 1, which the system
/// never hands out (a port bound and let go again may be another test's
/// hub by the time a machine dials it).
fn dead_port() -> u16 {
    1
}

// ───────────────────────── a machine by hand ─────────────────────────

/// A machine's session that says the shared set's messages one by one.
struct Hand {
    _session: Session,
    said: mpsc::UnboundedReceiver<SharedSaid>,
    line: SharedLine,
    next: u64,
}

impl Hand {
    async fn start(member: &Member) -> Hand {
        let mut session = Session::start(member.options(Kind::Machine)).unwrap();
        let mut said = session.shared().unwrap();
        let line = loop {
            match soon(said.recv()).await.expect("the session ended") {
                SharedSaid::Connected { capabilities, line, .. } => {
                    assert!(capabilities.iter().any(|capability| capability == wire::SHARED));
                    break line;
                }
                _ => continue,
            }
        };
        Hand { _session: session, said, line, next: 0 }
    }

    fn send_put(
        &mut self,
        kind: &str,
        name: &str,
        base: Option<u64>,
        text: Option<&str>,
        at: DateTime<Utc>,
    ) -> u64 {
        self.next += 1;
        let content = text.map(|text| serde_json::value::to_raw_value(&json!(text)).unwrap());
        assert!(self.line.send(&Up::SharedPut {
            id: self.next,
            kind: kind.into(),
            name: name.into(),
            base,
            hash: text.map(hash_of).unwrap_or_default(),
            content,
            at,
        }));
        self.next
    }

    /// Put, and what the hub answered: (counter, outcome, why).
    async fn put(
        &mut self,
        kind: &str,
        name: &str,
        base: Option<u64>,
        text: Option<&str>,
        at: DateTime<Utc>,
    ) -> (u64, PutOutcome, Option<String>) {
        let asked = self.send_put(kind, name, base, text, at);
        loop {
            match soon(self.said.recv()).await.expect("the session ended") {
                SharedSaid::PutDone { id, counter, outcome, why } if id == asked => {
                    return (counter, outcome, why)
                }
                _ => continue,
            }
        }
    }

    async fn get(&mut self, kind: &str, name: &str) -> SharedBody {
        self.next += 1;
        let asked = self.next;
        let keys = vec![SharedKey { kind: kind.into(), name: name.into() }];
        assert!(self.line.send(&Up::SharedGet { id: asked, keys }));
        loop {
            match soon(self.said.recv()).await.expect("the session ended") {
                SharedSaid::Items { id, mut items } if id == asked => return items.remove(0),
                _ => continue,
            }
        }
    }

    /// The whole list, as the hub answers `shared_list`.
    async fn list(&mut self) -> Vec<SharedHead> {
        assert!(self.line.send(&Up::SharedList {}));
        loop {
            match soon(self.said.recv()).await.expect("the session ended") {
                SharedSaid::Heads { heads, whole: true } => return heads,
                _ => continue,
            }
        }
    }

    /// The next changed heads the hub says unasked.
    async fn told(&mut self) -> Vec<SharedHead> {
        loop {
            match soon(self.said.recv()).await.expect("the session ended") {
                SharedSaid::Heads { heads, whole: false } => return heads,
                _ => continue,
            }
        }
    }
}

fn text_of(body: &SharedBody) -> Option<String> {
    body.content.as_ref().map(|raw| serde_json::from_str::<String>(raw.get()).unwrap())
}

fn ago(seconds: i64) -> DateTime<Utc> {
    Utc::now() - chrono::Duration::seconds(seconds)
}

// ───────────────────────── the messages ─────────────────────────

#[test]
fn the_shared_sets_messages() {
    let at: DateTime<Utc> = "2026-01-02T03:04:05Z".parse().unwrap();
    let put = Up::SharedPut {
        id: 3,
        kind: "skill".into(),
        name: "review".into(),
        base: Some(2),
        hash: "ab".into(),
        content: Some(RawValue::from_string(r#"{"b":1,  "a":"é"}"#.into()).unwrap()),
        at,
    };
    let text = serde_json::to_string(&put).unwrap();
    assert_eq!(
        text,
        r#"{"shared_put":{"id":3,"kind":"skill","name":"review","base":2,"hash":"ab","content":{"b":1,  "a":"é"},"at":"2026-01-02T03:04:05Z"}}"#,
        "a content travels as it stands"
    );
    assert!(matches!(serde_json::from_str::<Up>(&text).unwrap(), Up::SharedPut { base: Some(2), .. }));
    // A deletion by a machine that never met the item: no base, no content.
    let gone: Up = serde_json::from_str(
        r#"{"shared_put":{"id":4,"kind":"skill","name":"x","at":"2026-01-02T03:04:05Z"}}"#,
    )
    .unwrap();
    assert!(matches!(gone, Up::SharedPut { base: None, content: None, .. }));
    assert_eq!(serde_json::to_value(Up::SharedList {}).unwrap(), json!({"shared_list": {}}));
    assert_eq!(
        serde_json::to_value(Up::SharedGet {
            id: 1,
            keys: vec![SharedKey { kind: "k".into(), name: "n".into() }]
        })
        .unwrap(),
        json!({"shared_get": {"id": 1, "keys": [{"kind": "k", "name": "n"}]}})
    );
    let head = SharedHead {
        kind: "skill".into(),
        name: "review".into(),
        counter: 3,
        hash: "ab".into(),
        deleted: false,
        by: "PC".into(),
        by_id: "d_1".into(),
        at,
    };
    assert_eq!(
        serde_json::to_value(Down::SharedHeads { heads: vec![head], whole: true }).unwrap(),
        json!({"shared_heads": {"heads": [{"kind": "skill", "name": "review", "counter": 3, "hash": "ab",
            "deleted": false, "by": "PC", "by_id": "d_1", "at": "2026-01-02T03:04:05Z"}], "whole": true}})
    );
    assert_eq!(
        serde_json::to_value(Down::SharedPutDone { id: 3, counter: 4, outcome: PutOutcome::Won, why: None })
            .unwrap(),
        json!({"shared_put_done": {"id": 3, "counter": 4, "outcome": "won"}})
    );
    assert_eq!(serde_json::to_value(Ask::Shared).unwrap(), json!("shared"));
    assert_eq!(
        serde_json::to_value(Ask::SharedUse { id: "k1".into() }).unwrap(),
        json!({"shared_use": {"id": "k1"}})
    );
}

// ───────────────────────── 1: three machines ─────────────────────────

#[tokio::test]
async fn three_machines_have_the_same_set() {
    let server = Server::start("shared-three").await;
    let a = Machine::on(&server, "A").await;
    let b = Machine::on(&server, "B").await;
    let c = Machine::on(&server, "C").await;
    let all = [&a, &b, &c];
    settle(&server, &all).await;

    a.write("profile", "coder", "the profile");
    a.write("skill", "review", "the skill");
    settle(&server, &all).await;
    for machine in all {
        assert_eq!(machine.text("profile", "coder").as_deref(), Some("the profile"));
        assert_eq!(machine.text("skill", "review").as_deref(), Some("the skill"));
    }
    let skill = head(&server, "skill", "review").await.unwrap();
    assert_eq!((skill.counter, skill.by.as_str(), skill.deleted), (1, "A", false));
    assert_eq!(skill.hash, hash_of("the skill"), "the hash is the machine's own");
    assert_eq!(skill.by_id, a.id());

    // Deleting is a change like any other.
    c.delete("skill", "review");
    settle(&server, &all).await;
    assert!(all.iter().all(|machine| machine.text("skill", "review").is_none()));
    let skill = head(&server, "skill", "review").await.unwrap();
    assert_eq!((skill.counter, skill.by.as_str(), skill.deleted), (2, "C", true));

    // And one of the same name again is there again, on all three.
    a.write("skill", "review", "the skill, again");
    settle(&server, &all).await;
    assert!(all.iter().all(|machine| machine.text("skill", "review").as_deref() == Some("the skill, again")));
    let skill = head(&server, "skill", "review").await.unwrap();
    assert_eq!((skill.counter, skill.deleted), (3, false));
    assert!(overview(&server).await.kept.is_empty(), "nobody changed anything at the same time");

    // `shared.json` holds counters and hashes, never a content.
    let agreed = a.agreed();
    assert!(agreed.contains(&hash_of("the skill, again")) && agreed.contains("\"counter\": 3"), "{agreed}");
    assert!(!agreed.contains("the skill") && !agreed.contains("the profile"), "{agreed}");
    // What a machine says it is signed in to is listed, but is not one of
    // the things the computers have in common: it is not counted.
    a.write("signed_in", &format!("{}.claude-main", a.id()), "signed in as sam");
    settle(&server, &all).await;
    assert!(head(&server, "signed_in", &format!("{}.claude-main", a.id())).await.is_some());
    let Reply::Status(status) = server.ask(Question::Status).await.unwrap() else { panic!() };
    assert_eq!(status.shared, Some(shared::Count { items: 2, kept: 0 }));
    for machine in [a, b, c] {
        machine.end().await;
    }
    server.end().await;
}

// ───────────────────────── 2: every order ─────────────────────────

/// A small made-up sequence of numbers that is the same every time.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) % sides
    }
}

/// One network of three machines going through many made-up histories of
/// the same handful of items; each history is checked when it is over.
async fn histories(net: u64, runs: u64) -> (u64, usize, usize) {
    let server = Server::start(&format!("shared-orders-{net}")).await;
    let mut machines = Vec::new();
    for name in ["A", "B", "C"] {
        machines.push(Machine::on(&server, name).await);
    }
    let dead = dead_port();
    let mut dice = Dice(0x5eed_0000 + net);
    let mut written: Vec<String> = Vec::new();
    let mut steps_taken = 0;
    for run in 0..runs {
        let names: Vec<String> = (0..3).map(|item| format!("n{net}r{run}k{item}")).collect();
        let steps = 5 + dice.roll(7);
        for step in 0..steps {
            steps_taken += 1;
            let machine = dice.roll(3) as usize;
            let name = &names[dice.roll(3) as usize];
            match dice.roll(12) {
                0..=5 => {
                    let text = format!("n{net} r{run} s{step} by {machine}");
                    machines[machine].write("t", name, &text);
                    written.push(text);
                }
                6..=7 => machines[machine].delete("t", name),
                // Off (its link does not run), and on again.
                8 => match machines[machine].running.is_some() {
                    true => machines[machine].stop().await,
                    false => machines[machine].start(),
                },
                // Its link runs, but cannot reach the hub.
                9 => {
                    machines[machine].stop().await;
                    machines[machine].start_at(Some(dead));
                }
                // Time goes by: what is under way arrives.
                10 => tokio::time::sleep(Duration::from_millis(120)).await,
                _ => tokio::time::sleep(Duration::from_millis(dice.roll(30))).await,
            }
            if dice.roll(3) == 0 {
                tokio::time::sleep(Duration::from_millis(dice.roll(25))).await;
            }
        }
        // Everyone is connected, and things become quiet.
        for machine in &mut machines {
            machine.stop().await;
            machine.start();
        }
        let all: Vec<&Machine> = machines.iter().collect();
        settle(&server, &all).await;

        // All three hold the same set (`settle` saw to that), and every
        // content anyone ever wrote is some item's content now, or was
        // replaced by a later change of a machine that had seen it, or is
        // among the kept versions.
        let now: BTreeSet<String> =
            machines[0].set().values().filter_map(Value::as_str).map(str::to_string).collect();
        let kept: BTreeSet<String> = overview(&server).await.kept.into_iter().map(|kept| kept.hash).collect();
        let mut seen_and_replaced = BTreeSet::new();
        for machine in &machines {
            seen_and_replaced.extend(machine.fake.has().superseded.iter().cloned());
        }
        for text in &written {
            assert!(
                now.contains(text) || kept.contains(&hash_of(text)) || seen_and_replaced.contains(text),
                "{text:?} is simply gone (network {net}, history {run})"
            );
        }
    }
    let kept = overview(&server).await.kept.len();
    let replaced = machines.iter().map(|machine| machine.fake.has().superseded.len()).sum();
    for machine in machines {
        machine.end().await;
    }
    server.end().await;
    (steps_taken, kept, replaced)
}

// (One thread: what the test changes on a machine never falls between the
// link's look and what it does about it. With a real engine that gap is
// there, a few milliseconds wide; see the report of this task.)
#[tokio::test]
async fn in_every_order_nothing_anyone_wrote_is_simply_gone() {
    let networks: Vec<_> = (0..8).map(|net| tokio::spawn(histories(net, 40))).collect();
    let (mut steps, mut kept, mut replaced) = (0, 0, 0);
    for network in networks {
        let (took, keeps, replaces) =
            tokio::time::timeout(Duration::from_secs(600), network).await.expect("too slow").unwrap();
        (steps, kept, replaced) = (steps + took, kept + keeps, replaced + replaces);
    }
    // (That the histories really crossed each other.)
    assert!(steps > 2000, "{steps} steps in 320 histories");
    assert!(kept > 50 && replaced > 200, "{kept} versions kept, {replaced} replaced by who had seen them");
    println!("{steps} steps, {kept} versions kept, {replaced} replaced by a machine that had seen them");
}

// ───────────────────────── 3: both changed ─────────────────────────

#[tokio::test]
async fn both_changed_the_later_one_is_the_item_and_the_other_is_kept() {
    let server = Server::start("shared-both").await;
    let mut a = Machine::on(&server, "A").await;
    let b = Machine::on(&server, "B").await;
    a.write("skill", "review", "the first version");
    settle(&server, &[&a, &b]).await;

    // A's link is stopped; both change the skill. A's change is noticed
    // when its link runs again: it is the later one.
    a.stop().await;
    a.write("skill", "review", "from A");
    let before = Utc::now();
    b.write("skill", "review", "from B");
    settle(&server, &[&b]).await;
    let after = Utc::now();
    a.start();
    settle(&server, &[&a, &b]).await;
    assert_eq!(a.text("skill", "review").as_deref(), Some("from A"));
    assert_eq!(b.text("skill", "review").as_deref(), Some("from A"));
    let seen = overview(&server).await;
    let item = seen.heads.iter().find(|head| head.name == "review").unwrap();
    assert_eq!((item.counter, item.by.as_str()), (3, "A"));
    assert_eq!(seen.kept.len(), 1, "{:?}", seen.kept);
    let kept = &seen.kept[0];
    assert_eq!((kept.kind.as_str(), kept.name.as_str()), ("skill", "review"));
    assert_eq!((kept.by.as_str(), kept.lost_to.as_str(), kept.lost_to_deletion), ("B", "A", false));
    assert_eq!(kept.newcomer, Some(false), "it lost to a later change, not as a newcomer");
    assert_eq!(kept.hash, hash_of("from B"));
    assert!(kept.at >= before && kept.at <= after, "when B changed it: {} ({before} to {after})", kept.at);
    assert!(item.at > kept.at);

    // Use it: the kept version is the item everywhere, and is kept no more.
    assert_eq!(server.ask(Question::SharedUse { id: kept.id.clone() }).await.unwrap(), Reply::Done);
    settle(&server, &[&a, &b]).await;
    assert_eq!(a.text("skill", "review").as_deref(), Some("from B"));
    assert_eq!(b.text("skill", "review").as_deref(), Some("from B"));
    let seen = overview(&server).await;
    assert!(seen.kept.is_empty(), "what it replaced is not kept again: {:?}", seen.kept);
    assert_eq!(seen.heads.iter().find(|head| head.name == "review").unwrap().counter, 4);
    assert_eq!(
        server.ask(Question::SharedUse { id: kept.id.clone() }).await.unwrap_err().to_string(),
        shared::NO_SUCH_KEPT
    );

    // The other way round: A notices its change first, but cannot reach
    // the hub; B changes later and gets there first. The time A wrote
    // down is what counts, also after its link was started again.
    a.stop().await;
    a.start_at(Some(dead_port()));
    a.write("skill", "review", "early, from A");
    until("A's link wrote down when it noticed", || a.agreed().contains(&hash_of("early, from A"))).await;
    assert!(a.agreed().contains("\"at\""), "{}", a.agreed());
    a.stop().await;
    tokio::time::sleep(Duration::from_millis(30)).await;
    b.write("skill", "review", "late, from B");
    settle(&server, &[&b]).await;
    a.start();
    settle(&server, &[&a, &b]).await;
    assert_eq!(a.text("skill", "review").as_deref(), Some("late, from B"));
    let seen = overview(&server).await;
    assert_eq!(seen.kept.len(), 1);
    let kept = &seen.kept[0];
    assert_eq!((kept.by.as_str(), kept.lost_to.as_str()), ("A", "B"));
    assert_eq!(kept.hash, hash_of("early, from A"));
    let item = seen.heads.iter().find(|head| head.name == "review").unwrap();
    assert_eq!((item.counter, item.by.as_str()), (5, "B"));
    assert!(kept.at < item.at);
    // Drop it: it is gone, and nothing else changes.
    assert_eq!(server.ask(Question::SharedDrop { id: kept.id.clone() }).await.unwrap(), Reply::Done);
    settle(&server, &[&a, &b]).await;
    let seen = overview(&server).await;
    assert!(seen.kept.is_empty());
    assert_eq!(seen.heads.iter().find(|head| head.name == "review").unwrap().counter, 5);
    assert_eq!(b.text("skill", "review").as_deref(), Some("late, from B"));

    // Both changed it to the same: that is no conflict, nothing is kept.
    a.stop().await;
    a.write("skill", "review", "the same on both");
    b.write("skill", "review", "the same on both");
    settle(&server, &[&b]).await;
    a.start();
    settle(&server, &[&a, &b]).await;
    let seen = overview(&server).await;
    assert!(seen.kept.is_empty());
    assert_eq!(seen.heads.iter().find(|head| head.name == "review").unwrap().counter, 6);

    // A device that may do everything picks through the hub as well; one
    // that may only look does not.
    let phone = server.device("Phone", false, false).await.session(Kind::Window).await;
    let Answer::Shared(asked) = soon(phone.ask(Ask::Shared)).await.unwrap() else { panic!() };
    assert_eq!(asked, seen);
    let tablet = server.device("Tablet", false, true).await.session(Kind::Window).await;
    assert_eq!(soon(tablet.ask(Ask::Shared)).await.unwrap_err().to_string(), hub::LOOK_ONLY);
    a.end().await;
    b.end().await;
    server.end().await;
}

// ───────────────────────── 3b: when a change was made ─────────────────────────

#[tokio::test]
async fn a_file_changed_while_its_link_was_off_is_given_the_time_it_was_changed() {
    let server = Server::start("shared-file-times").await;
    let mut pc = Machine::of_files(&server, "PC").await;
    let mut srv = Machine::of_files(&server, "Server").await;
    pc.start();
    srv.start();
    pc.write("skill", "review", "the first version");
    settle(&server, &[&pc, &srv]).await;

    // The PC's Octet is not running (its link with it); the skill is
    // changed there by hand, and a moment later on the server.
    pc.stop().await;
    let on_the_pc = Utc::now();
    pc.write_at("skill", "review", "from the PC", on_the_pc);
    tokio::time::sleep(Duration::from_millis(50)).await;
    srv.write("skill", "review", "from the server");
    settle(&server, &[&srv]).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    // The PC's link notices its change only now, but gives it the file's
    // time: the server's change is the later one, and is in use.
    pc.start();
    settle(&server, &[&pc, &srv]).await;
    for machine in [&pc, &srv] {
        assert_eq!(machine.text("skill", "review").as_deref(), Some("from the server"));
    }
    let seen = overview(&server).await;
    let item = seen.heads.iter().find(|head| head.name == "review").unwrap();
    assert_eq!(item.by, "Server");
    assert_eq!(seen.kept.len(), 1, "{:?}", seen.kept);
    let kept = &seen.kept[0];
    assert_eq!((kept.by.as_str(), kept.lost_to.as_str()), ("PC", "Server"));
    assert_eq!(kept.hash, hash_of("from the PC"));
    assert_eq!(kept.at, on_the_pc, "the time the PC's file was changed");
    assert_eq!(kept.newcomer, Some(false));
    assert!(item.at > kept.at);

    // The same with a kind that is no file (no time of change): the change
    // noticed later is given the moment it was noticed, as before.
    pc.fake.has().files = false;
    srv.fake.has().files = false;
    pc.write("profile", "coder", "the first version");
    settle(&server, &[&pc, &srv]).await;
    pc.stop().await;
    pc.write("profile", "coder", "the PC's");
    srv.write("profile", "coder", "the server's");
    settle(&server, &[&srv]).await;
    pc.start();
    settle(&server, &[&pc, &srv]).await;
    assert_eq!(srv.text("profile", "coder").as_deref(), Some("the PC's"));
    pc.end().await;
    srv.end().await;
    server.end().await;
}

#[tokio::test]
async fn a_files_time_counts_only_between_the_last_look_and_now() {
    let server = Server::start("shared-file-window").await;
    // (Its link cannot reach Connect: what it writes down stays written.)
    let mut a = Machine::of_files(&server, "A").await;
    a.start_at(Some(dead_port()));
    until("A's link looked", || a.looked().is_some()).await;
    a_while().await;

    // Changed while the link runs: the file's own time, as it was.
    let changed = a.write("skill", "fresh", "just now");
    until("A noticed the fresh one", || a.noted("skill", "fresh").is_some()).await;
    assert_eq!(a.noted("skill", "fresh"), Some((Some(hash_of("just now")), changed)));

    // An old file put back (its time lies before the last look): now.
    let before = Utc::now();
    a.write_at("skill", "old", "put back", ago(3600));
    until("A noticed the old one", || a.noted("skill", "old").is_some()).await;
    let (_, at) = a.noted("skill", "old").unwrap();
    assert!(at >= before && at <= Utc::now(), "{at} is not now ({before})");

    // A time to come (a clock that is off): now, never later.
    let before = Utc::now();
    a.write_at("skill", "future", "from tomorrow", Utc::now() + chrono::Duration::days(1));
    until("A noticed the future one", || a.noted("skill", "future").is_some()).await;
    let (_, at) = a.noted("skill", "future").unwrap();
    assert!(at >= before && at <= Utc::now(), "{at} is not now ({before})");

    // Changed while the link was off, after it last looked: the file's
    // time, also after a start.
    a.stop().await;
    let while_off = Utc::now();
    a.write_at("skill", "while-off", "written by hand", while_off);
    tokio::time::sleep(Duration::from_millis(30)).await;
    a.start_at(Some(dead_port()));
    until("A noticed it after its start", || a.noted("skill", "while-off").is_some()).await;
    assert_eq!(a.noted("skill", "while-off").unwrap().1, while_off);
    a.end().await;

    // A deletion noticed after a start is given now: it has no time.
    let mut b = Machine::of_files(&server, "B").await;
    b.start();
    b.write("skill", "gone", "to be deleted");
    settle(&server, &[&b]).await;
    b.stop().await;
    b.delete("skill", "gone");
    tokio::time::sleep(Duration::from_millis(30)).await;
    let before = Utc::now();
    b.start_at(Some(dead_port()));
    until("B noticed the deletion", || b.noted("skill", "gone").is_some()).await;
    let (hash, at) = b.noted("skill", "gone").unwrap();
    assert_eq!(hash, None, "a deletion");
    assert!(at >= before && at <= Utc::now(), "{at} is not now ({before})");
    // And the hub, once reached, has it from then.
    b.stop().await;
    b.start();
    settle(&server, &[&b]).await;
    let gone = head(&server, "skill", "gone").await.unwrap();
    assert!(gone.deleted && gone.at >= before, "{gone:?}");
    b.end().await;
    server.end().await;
}

#[tokio::test]
async fn an_idle_link_writes_down_when_it_looked_only_once_in_a_while() {
    let server = Server::start("shared-looked").await;
    let a = Machine::on(&server, "A").await;
    a.write("skill", "review", "something");
    settle(&server, &[&a]).await;
    let looked = a.looked().expect("the link wrote down when it looked");
    let agreed = a.agreed();
    // Many looks go by: nothing is written while nothing changes.
    a_while().await;
    a_while().await;
    assert_eq!(a.agreed(), agreed, "an idle link wrote shared.json");
    // When something is written anyway, the time of the last look goes with it.
    a.write("skill", "other", "something else");
    settle(&server, &[&a]).await;
    assert!(a.looked().unwrap() > looked);

    // With a shorter while, the time of the last look is written on its own.
    let mut b = Machine::new(&server, "B").await;
    b.pace.keep_look = Duration::from_millis(200);
    b.start();
    settle(&server, &[&a, &b]).await;
    let first = b.looked().unwrap();
    until("B wrote down a later look", || b.looked().is_some_and(|looked| looked > first)).await;
    a.end().await;
    b.end().await;
    server.end().await;
}

// ───────────────────────── 4: a newcomer ─────────────────────────

#[tokio::test]
async fn a_newcomer_brings_what_it_has_and_overrides_nothing() {
    let server = Server::start("shared-newcomer").await;
    let a = Machine::on(&server, "A").await;
    a.write("skill", "review", "the hub's review");
    a.write("profile", "coder", "only on the hub");
    a.write("command", "old", "was deleted long ago");
    settle(&server, &[&a]).await;
    a.delete("command", "old");
    settle(&server, &[&a]).await;

    // D has things of its own, changed long after (the times do not count).
    let mut d = Machine::new(&server, "D").await;
    d.write("skill", "review", "the newcomer's review");
    d.write("agent", "own", "only on the newcomer");
    d.write("command", "old", "the newcomer still has it");
    d.write("rules", "rules", "the same on both");
    a.write("rules", "rules", "the same on both");
    settle(&server, &[&a]).await;
    d.start();
    settle(&server, &[&a, &d]).await;

    for machine in [&a, &d] {
        // The hub's version stays; what is on one side only is on both now.
        assert_eq!(machine.text("skill", "review").as_deref(), Some("the hub's review"));
        assert_eq!(machine.text("profile", "coder").as_deref(), Some("only on the hub"));
        assert_eq!(machine.text("agent", "own").as_deref(), Some("only on the newcomer"));
        assert_eq!(machine.text("command", "old"), None, "a deleted item stays deleted");
    }
    let seen = overview(&server).await;
    assert!(!seen.heads.iter().find(|head| head.name == "coder").unwrap().deleted);
    assert_eq!(seen.heads.iter().find(|head| head.kind == "rules").unwrap().counter, 1, "equal is equal");
    // The newcomer's versions are kept beside.
    let kept: BTreeMap<&str, (&str, &str, bool)> = seen
        .kept
        .iter()
        .map(|kept| (kept.name.as_str(), (kept.by.as_str(), kept.lost_to.as_str(), kept.lost_to_deletion)))
        .collect();
    assert_eq!(kept, BTreeMap::from([("review", ("D", "A", false)), ("old", ("D", "A", true))]));
    // Connect says that they lost because D was new to the others.
    assert!(seen.kept.iter().all(|kept| kept.newcomer == Some(true)), "{:?}", seen.kept);
    assert_eq!(
        seen.kept.iter().find(|kept| kept.name == "review").unwrap().hash,
        hash_of("the newcomer's review")
    );
    a.end().await;
    d.end().await;
    server.end().await;
}

// ───────────────────────── 5: deleting ─────────────────────────

#[tokio::test]
async fn a_deletion_against_a_change_goes_by_the_later_one() {
    let server = Server::start("shared-delete-rule").await;
    let (one, two) = (server.device("One", true, false).await, server.device("Two", true, false).await);
    let (mut one, mut two) = (Hand::start(&one).await, Hand::start(&two).await);
    use PutOutcome::{Lost, Taken, Won};
    // (Times that are over: the hub never takes one later than its own clock.)
    let then = ago(100);
    let at = |seconds: i64| then + chrono::Duration::seconds(seconds);

    // Two changed it, then One deleted it without having seen that: later.
    assert_eq!(one.put("skill", "a", None, Some("first"), at(0)).await, (1, Taken, None));
    assert_eq!(two.put("skill", "a", Some(1), Some("changed"), at(10)).await, (2, Taken, None));
    assert_eq!(one.put("skill", "a", Some(1), None, at(20)).await, (3, Won, None));
    let gone = one.get("skill", "a").await;
    assert!(gone.deleted && gone.counter == 3 && gone.content.is_none());
    // The deletion won: the content it deleted is kept.
    let seen = overview(&server).await;
    assert_eq!(seen.kept.len(), 1);
    assert_eq!(seen.kept[0].hash, hash_of("changed"));
    assert_eq!((seen.kept[0].by.as_str(), seen.kept[0].lost_to.as_str()), ("Two", "One"));
    assert!(seen.kept[0].lost_to_deletion);
    assert_eq!(seen.kept[0].at, at(10), "when Two changed it");

    // The same, but the deletion is the earlier one: it loses, and
    // leaves nothing to keep.
    assert_eq!(one.put("skill", "b", None, Some("first"), at(0)).await, (1, Taken, None));
    assert_eq!(two.put("skill", "b", Some(1), Some("changed"), at(20)).await, (2, Taken, None));
    assert_eq!(one.put("skill", "b", Some(1), None, at(10)).await, (2, Lost, None));
    assert_eq!(text_of(&one.get("skill", "b").await).as_deref(), Some("changed"));
    assert_eq!(overview(&server).await.kept.len(), 1);

    // Two deleted it, then One changed it without having seen that.
    assert_eq!(one.put("skill", "c", None, Some("first"), at(0)).await, (1, Taken, None));
    assert_eq!(two.put("skill", "c", Some(1), None, at(10)).await, (2, Taken, None));
    assert_eq!(one.put("skill", "c", Some(1), Some("changed later"), at(20)).await, (3, Won, None));
    assert_eq!(text_of(&two.get("skill", "c").await).as_deref(), Some("changed later"));
    assert_eq!(overview(&server).await.kept.len(), 1, "the deletion that lost left nothing");
    // And the change is the earlier one: the item stays deleted, the
    // change is kept.
    assert_eq!(one.put("skill", "d", None, Some("first"), at(0)).await, (1, Taken, None));
    assert_eq!(two.put("skill", "d", Some(1), None, at(20)).await, (2, Taken, None));
    assert_eq!(one.put("skill", "d", Some(1), Some("changed earlier"), at(10)).await, (2, Lost, None));
    assert!(two.get("skill", "d").await.deleted);
    let seen = overview(&server).await;
    assert_eq!(seen.kept.len(), 2);
    assert_eq!(seen.kept[1].hash, hash_of("changed earlier"));
    assert!(seen.kept[1].lost_to_deletion);

    // The times are the machines', but never later than the hub's clock.
    let (counter, outcome, _) = one.put("skill", "e", None, Some("from tomorrow"), ago(-86_400)).await;
    assert_eq!((counter, outcome), (1, Taken));
    assert!(head(&server, "skill", "e").await.unwrap().at <= Utc::now());
    // Both deleted it: nothing to do.
    assert_eq!(one.put("skill", "d", Some(2), None, ago(1)).await, (2, PutOutcome::Same, None));
    server.end().await;
}

#[tokio::test]
async fn a_deleted_item_does_not_come_back_from_a_machine_that_was_off() {
    let server = Server::start("shared-tombstone").await;
    let a = Machine::on(&server, "A").await;
    let mut b = Machine::on(&server, "B").await;
    let mut c = Machine::on(&server, "C").await;
    a.write("skill", "old", "an old skill");
    a.write("skill", "other", "another one");
    settle(&server, &[&a, &b, &c]).await;

    b.stop().await;
    c.stop().await;
    a.delete("skill", "old");
    a.delete("skill", "other");
    settle(&server, &[&a]).await;
    // B comes back with the old content, unchanged: it takes the deletion.
    b.start();
    settle(&server, &[&a, &b]).await;
    assert_eq!(b.text("skill", "old"), None);
    assert_eq!(a.text("skill", "old"), None);
    let old = head(&server, "skill", "old").await.unwrap();
    assert_eq!((old.counter, old.deleted, old.by.as_str()), (2, true, "A"));
    assert!(overview(&server).await.kept.is_empty());

    // C changed one of them meanwhile: that is a change against a
    // deletion, and C's is the later one.
    c.write("skill", "other", "C went on working on it");
    c.start();
    settle(&server, &[&a, &b, &c]).await;
    for machine in [&a, &b, &c] {
        assert_eq!(machine.text("skill", "other").as_deref(), Some("C went on working on it"));
        assert_eq!(machine.text("skill", "old"), None, "what C did not change stays deleted");
    }
    let other = head(&server, "skill", "other").await.unwrap();
    assert_eq!((other.counter, other.deleted, other.by.as_str()), (3, false, "C"));
    for machine in [a, b, c] {
        machine.end().await;
    }
    server.end().await;
}

// ───────────────────────── 6: an engine that stores differently ─────────────────────────

#[tokio::test]
async fn an_engine_that_stores_things_its_own_way_starts_no_back_and_forth() {
    let server = Server::start("shared-own-way").await;
    let a = Machine::on(&server, "A").await;
    let b = Machine::on(&server, "B").await;
    a.fake.has().ending = Some("\n");
    b.fake.has().ending = Some("\r\n");
    settle(&server, &[&a, &b]).await;

    a.write("rules", "rules", "be kind");
    until("B took it in", || b.text("rules", "rules").is_some()).await;
    a_while().await;
    // B holds it its own way; nothing was sent back, by either.
    assert_eq!(b.text("rules", "rules").as_deref(), Some("be kind\r\n"));
    assert_eq!(a.text("rules", "rules").as_deref(), Some("be kind"));
    assert_eq!(head(&server, "rules", "rules").await.unwrap().counter, 1, "one put, and no more");
    assert_eq!((a.state(), b.state()), (carry::IN_STEP.to_string(), carry::IN_STEP.to_string()));
    assert_eq!(b.applied("rules", "rules"), 1);
    // The base is B's own hash, not the hub's.
    assert!(b.agreed().contains(&hash_of("be kind\r\n")) && !b.agreed().contains(&hash_of("be kind")));

    // A real change on B travels, once.
    b.write("rules", "rules", "be kind and brief");
    until("A took it in", || a.text("rules", "rules").as_deref() == Some("be kind and brief\n")).await;
    a_while().await;
    let rules = head(&server, "rules", "rules").await.unwrap();
    assert_eq!((rules.counter, rules.by.as_str()), (2, "B"));
    assert_eq!((a.applied("rules", "rules"), b.applied("rules", "rules")), (1, 1));
    assert!(overview(&server).await.kept.is_empty());
    a.end().await;
    b.end().await;
    server.end().await;
}

// ───────────────────────── 7: what the engine does not take ─────────────────────────

#[tokio::test]
async fn what_an_engine_refuses_is_left_until_it_changes_and_is_never_sent_back() {
    let server = Server::start("shared-refused").await;
    let a = Machine::on(&server, "A").await;
    let b = Machine::on(&server, "B").await;
    b.fake.has().refuses.insert(key("skill", "bad"), "That skill cannot be used here.".into());
    a.write("skill", "bad", "one");
    a.write("skill", "good", "fine");
    until("B took the other one", || b.text("skill", "good").is_some()).await;
    until("B says what it could not take", || b.status().is_some_and(|status| !status.failed.is_empty()))
        .await;
    a_while().await;
    let status = b.status().unwrap();
    assert_eq!(status.state, carry::IN_STEP);
    assert_eq!(status.failed.len(), 1);
    assert_eq!(
        (status.failed[0].name.as_str(), status.failed[0].why.as_str()),
        ("bad", "That skill cannot be used here.")
    );
    assert_eq!(b.applied("skill", "bad"), 1, "tried once, and not again");
    assert_eq!(b.text("skill", "bad"), None);
    // Never put back as if B had deleted it.
    let bad = head(&server, "skill", "bad").await.unwrap();
    assert_eq!((bad.counter, bad.deleted, bad.by.as_str()), (1, false, "A"));
    assert_eq!(a.text("skill", "bad").as_deref(), Some("one"));

    // It changes at the hub: tried again, once.
    a.write("skill", "bad", "two");
    until("B tried again", || b.applied("skill", "bad") == 2).await;
    a_while().await;
    assert_eq!(b.applied("skill", "bad"), 2);
    assert_eq!(head(&server, "skill", "bad").await.unwrap().counter, 2);
    // Now B's engine would take it; it does when the item changes next.
    b.fake.has().refuses.clear();
    a_while().await;
    assert_eq!(b.applied("skill", "bad"), 2);
    a.write("skill", "bad", "three");
    settle(&server, &[&a, &b]).await;
    assert_eq!(b.text("skill", "bad").as_deref(), Some("three"));
    assert!(b.status().unwrap().failed.is_empty());

    // The engine cannot say what it has: that is no deletion of anything.
    b.fake.has().list_fails = true;
    b.poke();
    until("B is waiting for its engine", || b.state() == carry::CATCHING_UP).await;
    a.write("skill", "more", "written meanwhile");
    a_while().await;
    let seen = overview(&server).await;
    assert!(seen.heads.iter().all(|head| !head.deleted), "{:?}", seen.heads);
    assert_eq!(a.set().len(), 3);
    assert_eq!(b.text("skill", "more"), None, "and nothing is taken in blind");
    // An item that is listed but not handed out is no deletion either.
    b.fake.has().list_fails = false;
    settle(&server, &[&a, &b]).await;
    b.fake.has().hides.insert(key("skill", "good"));
    b.write("skill", "good", "changed, but cannot be read just now");
    a_while().await;
    let good = head(&server, "skill", "good").await.unwrap();
    assert_eq!((good.counter, good.deleted), (1, false));
    assert_eq!(a.text("skill", "good").as_deref(), Some("fine"));
    b.fake.has().hides.clear();
    settle(&server, &[&a, &b]).await;
    assert_eq!(a.text("skill", "good").as_deref(), Some("changed, but cannot be read just now"));
    a.end().await;
    b.end().await;
    server.end().await;
}

// ───────────────────────── 8: who takes part ─────────────────────────

#[tokio::test]
async fn only_a_machine_set_to_everything_takes_part() {
    let server = Server::start("shared-part").await;
    let a = Machine::on(&server, "A").await;
    let b = Machine::on(&server, "B").await;
    a.write("skill", "one", "from A");
    settle(&server, &[&a, &b]).await;

    let switches = [
        (ConnectAccess::Look, "This computer lets other devices only look."),
        (ConnectAccess::Copy, "This computer is closed to other devices."),
    ];
    for (round, (switch, why)) in switches.into_iter().enumerate() {
        b.access.send_replace(switch);
        until("B says it does not take part", || b.state() == carry::OFF).await;
        assert_eq!(b.status().unwrap().why.as_deref(), Some(why));
        let before = b.fake.has().applied.len();
        let (new, own) = (format!("new{round}"), format!("own{round}"));
        a.write("skill", "one", &format!("changed in round {round}"));
        a.write("skill", &new, "made on A meanwhile");
        b.write("skill", &own, "made on B meanwhile");
        settle(&server, &[&a]).await;
        a_while().await;
        // It sends nothing and takes nothing.
        assert_eq!(b.fake.has().applied.len(), before);
        assert_eq!(b.text("skill", &new), None);
        assert_ne!(b.text("skill", "one"), a.text("skill", "one"));
        assert!(head(&server, "skill", &own).await.is_none());
        assert_eq!(b.state(), carry::OFF);
        // Set back, it catches up as after having been off, both ways.
        b.access.send_replace(ConnectAccess::Everything);
        settle(&server, &[&a, &b]).await;
        assert_eq!(a.text("skill", &own).as_deref(), Some("made on B meanwhile"));
        assert_eq!(b.text("skill", &new).as_deref(), Some("made on A meanwhile"));
        assert_eq!(b.text("skill", "one"), Some(format!("changed in round {round}")));
        assert!(overview(&server).await.kept.is_empty());
    }

    // A device that may only look: the same, and the hub would not have
    // it either.
    let mut look = Machine::with(server.device("Looker", true, true).await, "Looker");
    look.write("skill", "theirs", "from a device that may only look");
    look.start();
    until("it says it does not take part", || look.state() == carry::OFF).await;
    assert_eq!(look.status().unwrap().why.as_deref(), Some("This computer may only look in your Connect."));
    a_while().await;
    assert_eq!(look.text("skill", "one"), None);
    assert!(look.fake.has().applied.is_empty());
    assert!(head(&server, "skill", "theirs").await.is_none());
    look.stop().await;
    let mut by_hand = Hand::start(&look.member).await;
    by_hand.send_put("skill", "theirs", None, Some("by hand"), Utc::now());
    assert!(by_hand.line.send(&Up::SharedList {}));
    a_while().await;
    assert!(head(&server, "skill", "theirs").await.is_none());
    assert!(by_hand.said.try_recv().is_err(), "it is not answered, and not told what changes");
    a.write("skill", "one", "changed once more");
    settle(&server, &[&a, &b]).await;
    assert!(by_hand.said.try_recv().is_err());
    a.end().await;
    b.end().await;
    look.end().await;
    server.end().await;
}

// ───────────────────────── 9: things that go in the middle ─────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_set_survives_a_hub_a_link_and_a_line_that_go_in_the_middle() {
    let mut server = Server::start("shared-middle").await;
    let mut a = Machine::on(&server, "A").await;
    let b = Machine::on(&server, "B").await;
    settle(&server, &[&a, &b]).await;

    // The hub is stopped while changes are under way, and started again.
    for item in 0..30 {
        a.write("skill", &format!("s{item}"), &format!("skill {item}"));
    }
    tokio::time::sleep(Duration::from_millis(15)).await;
    server.stop().await;
    for item in 30..40 {
        a.write("skill", &format!("s{item}"), &format!("skill {item}"));
    }
    b.write("agent", "b", "made while Connect was away");
    restart(&mut server).await;
    settle(&server, &[&a, &b]).await;
    assert_eq!(b.set().len(), 41);
    let seen = overview(&server).await;
    assert!(seen.kept.is_empty(), "{:?}", seen.kept);
    assert!(seen.heads.iter().all(|head| head.counter == 1), "nothing was taken twice");

    // The line between A and the hub is cut again and again while A
    // changes things.
    a.stop().await;
    let line = Line::start(server.port).await;
    a.start_at(Some(line.port));
    for round in 0..12 {
        for item in 0..40 {
            a.write("skill", &format!("s{item}"), &format!("skill {item}, round {round}"));
        }
        tokio::time::sleep(Duration::from_millis(7 * (round % 4) + 3)).await;
        line.cut();
    }
    settle(&server, &[&a, &b]).await;
    assert_eq!(b.text("skill", "s39").as_deref(), Some("skill 39, round 11"));
    let seen = overview(&server).await;
    assert!(seen.kept.is_empty(), "a put whose answer was lost is no conflict with itself: {:?}", seen.kept);

    // A's link is stopped in the middle, with changes noticed and not sent.
    for item in 0..40 {
        a.write("skill", &format!("s{item}"), &format!("skill {item}, the last"));
    }
    tokio::time::sleep(Duration::from_millis(5)).await;
    a.stop().await;
    a.start();
    settle(&server, &[&a, &b]).await;
    assert_eq!(b.text("skill", "s0").as_deref(), Some("skill 0, the last"));
    assert!(overview(&server).await.kept.is_empty());
    drop(line);
    a.end().await;
    b.end().await;
    server.end().await;
}

#[tokio::test]
async fn a_put_whose_answer_was_lost_is_no_change_against_itself() {
    let mut server = Server::start("shared-twice").await;
    let (first, second) = (server.device("One", true, false).await, server.device("Two", true, false).await);
    let (mut one, mut two) = (Hand::start(&first).await, Hand::start(&second).await);
    use PutOutcome::{Lost, Taken, Won};
    // The same put again (the answer never arrived): the same answer.
    assert_eq!(one.put("skill", "a", None, Some("v1"), ago(50)).await, (1, Taken, None));
    assert_eq!(one.put("skill", "a", None, Some("v1"), ago(50)).await, (1, Taken, None));
    // It changed here again before any answer came: the new put, from the
    // same base, follows this machine's own earlier one.
    assert_eq!(one.put("skill", "a", None, Some("v2"), ago(40)).await, (2, Taken, None));
    assert_eq!(one.put("skill", "a", Some(2), Some("v3"), ago(30)).await, (3, Taken, None));
    assert_eq!(one.put("skill", "a", Some(2), Some("v3"), ago(30)).await, (3, Taken, None));
    assert_eq!(one.put("skill", "a", Some(2), Some("v4"), ago(20)).await, (4, Taken, None));
    assert!(overview(&server).await.kept.is_empty());
    // Someone else went on from there: the old put, sent once more, gets
    // its old answer and changes nothing.
    assert_eq!(two.put("skill", "a", Some(4), Some("two's"), ago(10)).await, (5, Taken, None));
    assert_eq!(one.put("skill", "a", Some(2), Some("v4"), ago(20)).await, (4, Taken, None));
    assert_eq!(text_of(&one.get("skill", "a").await).as_deref(), Some("two's"));
    assert!(overview(&server).await.kept.is_empty());
    // A put that lost, sent again: it is kept once.
    assert_eq!(one.put("skill", "a", Some(2), Some("too late"), ago(15)).await, (5, Lost, None));
    assert_eq!(one.put("skill", "a", Some(2), Some("too late"), ago(15)).await, (5, Lost, None));
    assert_eq!(overview(&server).await.kept.len(), 1);
    // One that won, sent again: the same answer, nothing more is kept.
    assert_eq!(one.put("skill", "a", Some(2), Some("in time"), ago(5)).await, (6, Won, None));
    assert_eq!(one.put("skill", "a", Some(2), Some("in time"), ago(5)).await, (6, Won, None));
    let seen = overview(&server).await;
    assert_eq!(seen.kept.len(), 2);
    assert_eq!(seen.kept[1].hash, hash_of("two's"));
    // All of it holds after the hub was stopped and started.
    drop((one, two));
    server.stop().await;
    restart(&mut server).await;
    let mut one = Hand::start(&first).await;
    assert_eq!(one.put("skill", "a", Some(2), Some("in time"), ago(5)).await, (6, Won, None));
    let heads = one.list().await;
    assert_eq!(heads.len(), 1);
    assert_eq!(
        (heads[0].counter, heads[0].by.as_str(), heads[0].hash.clone()),
        (6, "One", hash_of("in time"))
    );
    assert_eq!(overview(&server).await, seen);
    server.end().await;
}

// ───────────────────────── 10, 11: what the hub takes, and where it puts it ─────────────────────────

/// Arrive as a window, by hand: the connection, once the hub said welcome.
async fn window_by_hand(server: &Server, member: &Member) -> (wire::Outbox, wire::Inbox) {
    let hub_key = server.key.public();
    let (out, inbox, welcome) =
        by_hand(server.port, Kind::Window, member.id(), PROTOCOL, &member.key, &hub_key).await;
    let Down::Welcome { capabilities, .. } = welcome else { panic!("no welcome: {welcome:?}") };
    assert_eq!(capabilities, ["mirror", "shared", "grants", "app", "alerts"]);
    (out, inbox)
}

#[tokio::test]
async fn the_hub_takes_only_what_it_may_and_keeps_it_in_its_own_folder() {
    let server = Server::start("shared-hub").await;
    let pc = server.device("PC", true, false).await;
    let mut hand = Hand::start(&pc).await;
    use PutOutcome::{Refused, Taken};
    const SECRET: &str = "the-shared-content-marker-7f3a";
    assert_eq!(hand.put("skill", "review", None, Some(SECRET), ago(9)).await, (1, Taken, None));

    // A window's shared messages change nothing and are not answered,
    // whatever the device may do.
    let (out, mut inbox) = window_by_hand(&server, &pc).await;
    let content = || Some(serde_json::value::to_raw_value(&json!("from a window")).unwrap());
    out.send(&Up::SharedPut {
        id: 1,
        kind: "skill".into(),
        name: "review".into(),
        base: Some(1),
        hash: hash_of("from a window"),
        content: content(),
        at: Utc::now(),
    });
    out.send(&Up::SharedPut {
        id: 2,
        kind: "skill".into(),
        name: "new".into(),
        base: None,
        hash: hash_of("from a window"),
        content: content(),
        at: Utc::now(),
    });
    out.send(&Up::SharedList {});
    out.send(&Up::SharedGet { id: 3, keys: vec![SharedKey { kind: "skill".into(), name: "review".into() }] });
    // (An ask is answered: what came before it was read by then.)
    out.send(&Up::Ask { id: 9, what: Ask::Shared });
    let seen = loop {
        match soon(inbox.next_known::<Down>()).await.expect("the hub hung up") {
            Down::Answer { id: 9, ok: Some(Answer::Shared(seen)), .. } => break seen,
            Down::Machines { .. } => continue,
            other => panic!("the window was told {other:?}"),
        }
    };
    assert_eq!(seen.heads.len(), 1);
    assert_eq!((seen.heads[0].counter, seen.heads[0].hash.clone()), (1, hash_of(SECRET)));

    // An item over the limit is refused with a sentence; one just under
    // is taken.
    let big = "x".repeat(wire::SHARED_BYTES);
    assert_eq!(
        hand.put("skill", "big", None, Some(&big), ago(8)).await,
        (0, Refused, Some(shared::TOO_BIG.to_string()))
    );
    let fits = "x".repeat(wire::SHARED_BYTES - 2);
    assert_eq!(hand.put("skill", "fits", None, Some(&fits), ago(8)).await, (1, Taken, None));
    assert_eq!(text_of(&hand.get("skill", "fits").await).map(|text| text.len()), Some(fits.len()));

    // Odd names are names like any other, and never a path.
    let long = "n".repeat(wire::SHARED_NAME);
    for (kind, name) in [
        ("skill", "../x"),
        ("..", ".."),
        ("skill", "a/b"),
        ("skill", r"C:\x"),
        ("skill", "nul"),
        ("skill", long.as_str()),
    ] {
        assert_eq!(hand.put(kind, name, None, Some("odd"), ago(7)).await, (1, Taken, None), "{kind}/{name}");
        assert_eq!(text_of(&hand.get(kind, name).await).as_deref(), Some("odd"));
    }
    let too_long = "n".repeat(wire::SHARED_NAME + 1);
    for (kind, name) in [("skill", too_long.as_str()), ("", "x"), ("skill", "")] {
        let (counter, outcome, why) = hand.put(kind, name, None, Some("odd"), ago(7)).await;
        assert_eq!((counter, outcome, why.as_deref()), (0, Refused, Some(shared::ODD_NAME)));
    }
    // A kept version too.
    let (other, mut other_hand) = {
        let other = server.device("Other", true, false).await;
        let hand = Hand::start(&other).await;
        (other, hand)
    };
    assert_eq!(
        other_hand.put("skill", "../x", None, Some("another odd one"), ago(1)).await.1,
        PutOutcome::Lost
    );
    drop(other);

    // Everything the hub wrote is in its own folder, under names of its own.
    let mut files = Vec::new();
    every_file(server.paths.root(), &mut files);
    let root = server.paths.root().display().to_string();
    let shared_dir = server.paths.connect_shared_dir();
    let mut items = 0;
    for (path, bytes) in &files {
        let inside =
            std::path::Path::new(path).strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
        if std::path::Path::new(path).starts_with(&shared_dir) {
            let name = std::path::Path::new(path).file_name().unwrap().to_string_lossy().into_owned();
            let stem = name.trim_end_matches(".json");
            if inside.starts_with("connect/shared/items/") {
                items += 1;
                assert!(stem.len() == 64 && stem.chars().all(|c| c.is_ascii_hexdigit()), "{inside}");
            } else {
                assert!(inside.starts_with("connect/shared/kept/k"), "{inside}");
                assert!(stem.len() == 13 && stem.chars().all(|c| c.is_ascii_alphanumeric()), "{inside}");
            }
        } else {
            assert!(
                ["connect/hub.json", "connect/devices.json"].contains(&inside.as_str()),
                "a file outside the shared set's folder: {inside}"
            );
            let text = String::from_utf8_lossy(bytes);
            // (The contents as they would be written, whole: three letters
            // alone also turn up in a random key now and then.)
            let odd = text.contains("\"odd\"") || text.contains("another odd one");
            assert!(!text.contains(SECRET) && !odd, "{inside} holds a content");
        }
    }
    assert_eq!(items, 8, "the review, the one that fits, six odd names");
    assert!(!server.paths.root().parent().unwrap().join("x").exists());
    server.end().await;
}

// ───────────────────────── 12: a device's own items ─────────────────────────

#[tokio::test]
async fn an_item_can_belong_to_one_device() {
    let server = Server::start("shared-own").await;
    let a = Machine::on(&server, "A").await;
    let b = Machine::on(&server, "B").await;
    settle(&server, &[&a, &b]).await;
    let own = format!("{}.claude-main", a.id());
    let forged = format!("{}.forged", a.id());

    // A's is taken and reaches B.
    a.write("signed_in", &own, "signed in on A");
    a.write("skill", "plain", "not anyone's own");
    settle(&server, &[&a, &b]).await;
    assert_eq!(b.text("signed_in", &own).as_deref(), Some("signed in on A"));

    // B cannot put or delete what is A's.
    b.write("signed_in", &forged, "B says A is signed in");
    b.write("signed_in", &own, "B changes what is A's");
    until("B was told no", || b.status().is_some_and(|status| status.refused.len() == 2)).await;
    let status = b.status().unwrap();
    assert!(status.refused.iter().all(|refused| refused.why == shared::NOT_YOURS), "{status:?}");
    a_while().await;
    assert!(head(&server, "signed_in", &forged).await.is_none());
    assert_eq!(head(&server, "signed_in", &own).await.unwrap().counter, 1);
    assert_eq!(a.text("signed_in", &own).as_deref(), Some("signed in on A"));
    b.delete("signed_in", &own);
    a_while().await;
    assert!(!head(&server, "signed_in", &own).await.unwrap().deleted);
    // (B's own hand put it right again; nothing is forced on it.)
    b.delete("signed_in", &forged);
    b.write("signed_in", &own, "signed in on A");
    settle(&server, &[&a, &b]).await;

    // A is removed from Connect: the hub deletes what was A's own, and
    // nothing else.
    assert_eq!(server.ask(Question::Remove { device: a.id().to_string() }).await.unwrap(), Reply::Done);
    settle(&server, &[&b]).await;
    assert_eq!(b.text("signed_in", &own), None);
    assert_eq!(b.text("skill", "plain").as_deref(), Some("not anyone's own"));
    let gone = head(&server, "signed_in", &own).await.unwrap();
    assert_eq!((gone.counter, gone.deleted, gone.by.as_str()), (2, true, "Home"));
    assert!(
        !head(&server, "skill", "plain").await.unwrap().deleted,
        "removing a device removes nothing else"
    );
    a.end().await;
    b.end().await;
    server.end().await;
}

// ───────────────────────── 13: what cannot be shared ─────────────────────────

#[tokio::test]
async fn what_an_engine_cannot_share_is_left_alone_entirely() {
    let server = Server::start("shared-unfit").await;
    let a = Machine::on(&server, "A").await;
    let b = Machine::on(&server, "B").await;
    a.write("skill", "big", "v1");
    settle(&server, &[&a, &b]).await;

    // On B it grew too big to be shared.
    b.fake.has().items.insert(key("skill", "big"), json!("B's own, far too big"));
    b.fake.has().unfit.insert(key("skill", "big"), "The skill big is too big to be shared.".into());
    b.poke();
    until("B says so", || b.status().is_some_and(|status| !status.unfit.is_empty())).await;
    let status = b.status().unwrap();
    assert_eq!(status.unfit[0].why, "The skill big is too big to be shared.");
    a_while().await;
    // Never sent, never deleted elsewhere.
    let big = head(&server, "skill", "big").await.unwrap();
    assert_eq!((big.counter, big.deleted, big.hash.clone()), (1, false, hash_of("v1")));
    assert_eq!(a.text("skill", "big").as_deref(), Some("v1"));
    let agreed = b.agreed();

    // Never overwritten here, also when the hub's version changes.
    a.write("skill", "big", "v2");
    a.write("skill", "other", "travels as ever");
    until("B took the other one", || b.text("skill", "other").is_some()).await;
    a_while().await;
    assert_eq!(b.text("skill", "big").as_deref(), Some("B's own, far too big"));
    assert_eq!(b.applied("skill", "big"), 1, "only the first version was ever given to B's engine");
    assert_eq!(head(&server, "skill", "big").await.unwrap().counter, 2);
    // Its base was not touched.
    let entry = |text: &str| -> Value {
        let file: Value = serde_json::from_str(text).unwrap();
        file["items"].as_array().unwrap().iter().find(|item| item["name"] == "big").cloned().unwrap()
    };
    assert_eq!(entry(&b.agreed()), entry(&agreed));
    assert_eq!(entry(&agreed)["base"], json!({"counter": 1, "hash": hash_of("v1")}));

    // Fit again, it is a change here like any other: both changed, B's
    // is the later one, A's is kept.
    b.fake.has().unfit.clear();
    b.poke();
    settle(&server, &[&a, &b]).await;
    assert_eq!(a.text("skill", "big").as_deref(), Some("B's own, far too big"));
    let seen = overview(&server).await;
    assert_eq!(seen.kept.len(), 1);
    assert_eq!((seen.kept[0].hash.clone(), seen.kept[0].by.as_str()), (hash_of("v2"), "A"));
    assert!(b.status().unwrap().unfit.is_empty());
    a.end().await;
    b.end().await;
    server.end().await;
}

#[tokio::test]
async fn everyone_who_takes_part_is_told_what_changed() {
    let server = Server::start("shared-told").await;
    let (one, two) = (server.device("One", true, false).await, server.device("Two", true, false).await);
    let (mut one, mut two) = (Hand::start(&one).await, Hand::start(&two).await);
    assert!(one.list().await.is_empty());
    assert_eq!(one.put("profile", "coder", None, Some("p"), ago(3)).await.1, PutOutcome::Taken);
    let told = two.told().await;
    assert_eq!(told.len(), 1);
    assert_eq!((told[0].kind.as_str(), told[0].name.as_str(), told[0].counter), ("profile", "coder", 1));
    assert_eq!((told[0].by.as_str(), told[0].hash.clone(), told[0].deleted), ("One", hash_of("p"), false));
    // What the hub does not hold comes as deleted, with counter 0.
    let nothing = two.get("profile", "none").await;
    assert_eq!((nothing.counter, nothing.deleted, nothing.content.is_none()), (0, true, true));
    assert_eq!(two.put("profile", "none", None, None, ago(1)).await, (0, PutOutcome::Same, None));
    assert_eq!(two.list().await.len(), 1);
    // A hub from before the shared set says nothing of it.
    let old = Server::start_with("shared-old", |options| options.shared = false).await;
    let device = old.device("PC", true, false).await;
    let mut session = Session::start(device.options(Kind::Machine)).unwrap();
    let mut said = session.shared().unwrap();
    let Some(SharedSaid::Connected { capabilities, .. }) = soon(said.recv()).await else { panic!() };
    assert_eq!(capabilities, ["mirror", "app", "alerts"]);
    assert_eq!(old.ask(Question::Shared).await.unwrap_err().to_string(), hub::NO_SHARED);
    let Reply::Status(status) = old.ask(Question::Status).await.unwrap() else { panic!() };
    assert_eq!(status.shared, None);
    old.end().await;
    server.end().await;
}
