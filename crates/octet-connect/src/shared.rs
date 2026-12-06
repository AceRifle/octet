//! The hub's side of the shared set: the one copy of what the person's
//! machines have in common (Model Profiles, switches, working rules,
//! skills, agents, commands, own words, …).
//!
//! An item is `kind/name` with a content, or is deleted. The hub keeps for
//! each: a **counter** that goes up by one with every change it takes, the
//! **hash** of the content as the machine that changed it said it (the hub
//! never computes one), **who** changed it (the device's name, from the
//! connection, never from a message) and **when** the machine says it was
//! changed (never later than the hub's own clock). A deleted item keeps
//! its counter for good, so that a machine that was off does not bring it
//! back. Contents are opaque here: JSON, stored as it came.
//!
//! A machine puts an item with the counter it last agreed on (its base):
//!
//! - the hub holds the same already: nothing happens;
//! - the base is the hub's counter: taken;
//! - the machine never met the item and the hub has one that differs: the
//!   hub's stays, whatever the times say (a newcomer never overrides);
//! - otherwise both changed: the later change wins, by the times the
//!   machines gave.
//!
//! Whatever loses and has a content is **kept beside the item** (`kept/`)
//! and applied nowhere, until a device that may do everything uses it (it
//! becomes the item's content, a change like any other) or drops it. A
//! deletion that loses leaves nothing to keep; a deletion that wins keeps
//! the content it deleted.
//!
//! A put whose answer never arrived is sent again. So that this is not a
//! change against itself, each item remembers the last few puts it took
//! (who, from which base, which hash, the counter it gave): the same put
//! again gets the same answer, and a newer put by the same machine from
//! the same base follows its own earlier one.
//!
//! A name that begins with a device's id and a dot is that device's own
//! ([`owner_of`]): only its machine may put it, and when the device is
//! removed its items are deleted here.
//!
//! On disk, under `connect/shared/`: `items/<name>.json`, one file per
//! item (its head, the remembered puts, the content), and
//! `kept/<id>.json`, one per kept version. An item's kind and name never
//! become a path: the file is named by the SHA-256 of both. Every file is
//! written whole beside its place and renamed, so a crash in the middle
//! loses nothing that was there. All file work happens here, on a thread
//! of its own with a queue, like the mirror: the hub's loop only hands
//! over, and the answers go out from here.
//!
//! The log names items by kind and name and never holds a content.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};

use chrono::{DateTime, Utc};
use octet_core::paths::Paths;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};
use tokio::task::JoinHandle;

use crate::keys;
use crate::wire::{
    self, Answer, Down, Outbox, PutOutcome, SharedBody, SharedHead, SharedKept, SharedKey, SharedOverview,
};

/// How much the shared set holds, for `octet connect status`.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Count {
    /// Items that are there (deleted ones are not counted, nor what each
    /// machine says it is signed in to: that is listed, never shared).
    pub items: usize,
    /// Versions kept beside an item, waiting for the person to pick.
    pub kept: usize,
}

/// Who does something to the set: a device as the hub knows it.
#[derive(Clone, Debug)]
pub(crate) struct Who {
    pub id: String,
    pub name: String,
}

/// One `shared_put`, as it arrived.
pub(crate) struct Put {
    pub id: u64,
    pub kind: String,
    pub name: String,
    pub base: Option<u64>,
    pub hash: String,
    pub content: Option<Box<RawValue>>,
    pub at: DateTime<Utc>,
}

/// Where the answer to a question about the set goes.
pub(crate) type Answerer = Box<dyn FnOnce(Result<Answer, String>) + Send>;
/// Told whenever items changed: their heads as they are now.
pub(crate) type Teller = Box<dyn Fn(Vec<SharedHead>) + Send>;

pub(crate) const TOO_BIG: &str = "That is too big to be shared between your computers (2 MB at most).";
pub(crate) const ODD_NAME: &str = "That name cannot be shared between your computers.";
pub(crate) const NOT_YOURS: &str = "That belongs to another of your devices; only that one can change it.";
pub(crate) const NO_SUCH_KEPT: &str = "That kept version is not there (any more).";

/// How many puts an item remembers.
const NOTES: usize = 8;
/// The most items one `shared_get` is answered with, and the most their
/// contents are together (the rest is asked for again).
const GET_ITEMS: usize = 64;
const GET_BYTES: usize = 32 * 1024 * 1024;

enum Job {
    List { out: Outbox },
    Get { id: u64, keys: Vec<SharedKey>, out: Outbox },
    Put { who: Who, put: Put, out: Outbox },
    Overview { reply: Answerer },
    Use { id: String, who: Who, reply: Answerer },
    Drop { id: String, reply: Answerer },
    Forget { device: String, who: Who },
}

/// The handle to the shared set. Everything it is asked is done in order,
/// on the set's own thread; nothing here waits for a file.
pub struct Shared {
    jobs: mpsc::Sender<Job>,
    count: Arc<Mutex<Count>>,
    worker: Option<JoinHandle<()>>,
}

fn log(line: std::fmt::Arguments<'_>) {
    crate::log_line("connect", line);
}

impl Shared {
    /// Start the shared set for this home. Must be called inside a tokio
    /// runtime. `tell` is called (on the set's own thread) with the heads
    /// of items that changed.
    pub(crate) fn start(paths: &Paths, tell: Teller) -> Shared {
        let (jobs, queue) = mpsc::channel();
        let count = Arc::new(Mutex::new(Count::default()));
        let mut store = Store {
            root: paths.connect_shared_dir(),
            items: BTreeMap::new(),
            kept: Vec::new(),
            count: count.clone(),
            changed: Vec::new(),
        };
        let worker = tokio::task::spawn_blocking(move || {
            store.load();
            while let Ok(job) = queue.recv() {
                store.job(job);
                let changed = std::mem::take(&mut store.changed);
                if !changed.is_empty() {
                    tell(changed);
                }
                store.count();
            }
        });
        Shared { jobs, count, worker: Some(worker) }
    }

    fn hand(&self, job: Job) {
        let _ = self.jobs.send(job);
    }

    /// Every item's head. Answered on `out` with `shared_heads` (`whole`).
    pub(crate) fn list(&self, out: &Outbox) {
        self.hand(Job::List { out: out.clone() });
    }

    /// Items with their contents. Answered on `out` with `shared_items`.
    pub(crate) fn get(&self, id: u64, keys: Vec<SharedKey>, out: &Outbox) {
        self.hand(Job::Get { id, keys, out: out.clone() });
    }

    /// A machine changed or deleted an item. Answered on `out` with
    /// `shared_put_done`.
    pub(crate) fn put(&self, who: Who, put: Put, out: &Outbox) {
        self.hand(Job::Put { who, put, out: out.clone() });
    }

    pub(crate) fn overview(&self, reply: Answerer) {
        self.hand(Job::Overview { reply });
    }

    /// Make a kept version the item's content.
    pub(crate) fn use_kept(&self, id: String, who: Who, reply: Answerer) {
        self.hand(Job::Use { id, who, reply });
    }

    /// Throw a kept version away.
    pub(crate) fn drop_kept(&self, id: String, reply: Answerer) {
        self.hand(Job::Drop { id, reply });
    }

    /// A device was removed: the items that were its own are deleted.
    /// `who` is who the others are told deleted them.
    pub(crate) fn forget(&self, device: &str, who: Who) {
        self.hand(Job::Forget { device: device.to_string(), who });
    }

    /// How much is held right now.
    pub fn count(&self) -> Count {
        self.count.lock().map(|count| *count).unwrap_or_default()
    }

    /// Finish what was handed over and stop.
    pub async fn stop(mut self) {
        let Some(worker) = self.worker.take() else { return };
        let Shared { jobs, .. } = self;
        drop(jobs);
        let _ = worker.await;
    }
}

/// The device a name belongs to, when it is one device's own: the name
/// begins with a device id (`d_` and 12 small letters or digits) and a
/// dot, and something follows.
pub fn owner_of(name: &str) -> Option<&str> {
    let (first, rest) = name.split_once('.')?;
    let id = first.strip_prefix("d_")?;
    let plain = id.len() == 12 && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    (plain && !rest.is_empty()).then_some(first)
}

/// Whether a kind and a name can be an item's: not empty, not endless.
fn plain_key(kind: &str, name: &str) -> bool {
    (1..=wire::SHARED_KIND).contains(&kind.len()) && (1..=wire::SHARED_NAME).contains(&name.len())
}

/// An item's kind and name for the log: one line, not endless.
fn label(kind: &str, name: &str) -> String {
    let text: String =
        format!("{kind}/{name}").chars().map(|c| if c.is_control() { '?' } else { c }).take(120).collect();
    text
}

/// The name of an item's file: never the item's own name.
fn file_name(kind: &str, name: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(kind.as_bytes());
    hasher.update([0]);
    hasher.update(name.as_bytes());
    let digest = hasher.finalize();
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{hex}.json")
}

/// A put the item took: enough to know the same put when it comes again.
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Note {
    by_id: String,
    #[serde(default)]
    base: Option<u64>,
    #[serde(default)]
    hash: String,
    #[serde(default)]
    deleted: bool,
    /// The item's counter after it.
    counter: u64,
    outcome: PutOutcome,
}

/// An item as it is on disk.
#[derive(Serialize, Deserialize)]
struct ItemFile {
    head: SharedHead,
    #[serde(default)]
    puts: Vec<Note>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    content: Option<Box<RawValue>>,
}

/// A kept version as it is on disk.
#[derive(Serialize, Deserialize)]
struct KeptFile {
    /// Kept versions are listed in this order.
    seq: u64,
    kept: SharedKept,
    #[serde(default)]
    by_id: String,
    content: Box<RawValue>,
}

struct Item {
    head: SharedHead,
    puts: Vec<Note>,
}

struct Kept {
    seq: u64,
    kept: SharedKept,
    by_id: String,
    file: PathBuf,
}

struct Store {
    root: PathBuf,
    items: BTreeMap<(String, String), Item>,
    kept: Vec<Kept>,
    count: Arc<Mutex<Count>>,
    /// The heads of the items the job at hand changed.
    changed: Vec<SharedHead>,
}

/// Write a file whole: beside its place first, then renamed.
fn write_whole(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = file.parent().ok_or_else(|| std::io::Error::other("a file has a folder"))?;
    std::fs::create_dir_all(dir)?;
    let scratch = dir.join(format!(".{}.tmp", keys::random_characters(10)));
    let written =
        octet_core::paths::write_private(&scratch, bytes).and_then(|()| std::fs::rename(&scratch, file));
    if written.is_err() {
        let _ = std::fs::remove_file(&scratch);
    }
    written
}

/// The `.json` files of a folder; what a write left half-done is removed.
fn files_of(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            let _ = std::fs::remove_file(entry.path());
        } else if name.ends_with(".json") {
            files.push(entry.path());
        }
    }
    files.sort();
    files
}

impl Store {
    fn items_dir(&self) -> PathBuf {
        self.root.join("items")
    }

    fn kept_dir(&self) -> PathBuf {
        self.root.join("kept")
    }

    fn item_file(&self, kind: &str, name: &str) -> PathBuf {
        self.items_dir().join(file_name(kind, name))
    }

    fn count(&self) {
        let count = Count {
            items: self
                .items
                .values()
                .filter(|item| !item.head.deleted && item.head.kind != octet_core::shared::SIGNED_IN)
                .count(),
            kept: self.kept.len(),
        };
        if let Ok(mut shown) = self.count.lock() {
            *shown = count;
        }
    }

    /// After a start: what is on disk.
    fn load(&mut self) {
        let mut odd = 0;
        for file in files_of(&self.items_dir()) {
            let read = std::fs::read_to_string(&file)
                .ok()
                .and_then(|text| serde_json::from_str::<ItemFile>(&text).ok());
            match read {
                // (Only a file under the name its item gives it counts.)
                Some(item) if self.item_file(&item.head.kind, &item.head.name) == file => {
                    let key = (item.head.kind.clone(), item.head.name.clone());
                    self.items.insert(key, Item { head: item.head, puts: item.puts });
                }
                _ => odd += 1,
            }
        }
        for file in files_of(&self.kept_dir()) {
            let read = std::fs::read_to_string(&file)
                .ok()
                .and_then(|text| serde_json::from_str::<KeptFile>(&text).ok());
            match read {
                Some(kept) => {
                    self.kept.push(Kept { seq: kept.seq, kept: kept.kept, by_id: kept.by_id, file })
                }
                None => odd += 1,
            }
        }
        self.kept.sort_by_key(|kept| kept.seq);
        self.count();
        if odd > 0 {
            log(format_args!("shared: {odd} files of the shared set cannot be read and are left alone"));
        }
    }

    fn job(&mut self, job: Job) {
        match job {
            Job::List { out } => {
                let heads = self.items.values().map(|item| item.head.clone()).collect();
                out.send(&Down::SharedHeads { heads, whole: true });
            }
            Job::Get { id, keys, out } => {
                let items = self.get(keys);
                out.send(&Down::SharedItems { id, items });
            }
            Job::Put { who, put, out } => {
                let id = put.id;
                // (No answer when the disk failed: the machine asks again.)
                if let Some((counter, outcome, why)) = self.put(&who, put) {
                    out.send(&Down::SharedPutDone { id, counter, outcome, why });
                }
            }
            Job::Overview { reply } => reply(Ok(Answer::Shared(self.overview()))),
            Job::Use { id, who, reply } => reply(self.use_kept(&id, &who).map(|()| Answer::Done)),
            Job::Drop { id, reply } => reply(self.drop_kept(&id).map(|()| Answer::Done)),
            Job::Forget { device, who } => self.forget(&device, &who),
        }
    }

    fn overview(&self) -> SharedOverview {
        SharedOverview {
            heads: self.items.values().map(|item| item.head.clone()).collect(),
            kept: self.kept.iter().map(|kept| kept.kept.clone()).collect(),
        }
    }

    /// An item's content as it is on disk. `Err`: the file cannot be read.
    fn content(&self, kind: &str, name: &str) -> Result<Option<Box<RawValue>>, ()> {
        let text = std::fs::read_to_string(self.item_file(kind, name)).map_err(|_| ())?;
        serde_json::from_str::<ItemFile>(&text).map(|item| item.content).map_err(|_| ())
    }

    fn get(&self, keys: Vec<SharedKey>) -> Vec<SharedBody> {
        let mut items = Vec::new();
        let mut bytes = 0;
        for key in keys.into_iter().take(GET_ITEMS) {
            let gone = |counter| SharedBody {
                kind: key.kind.clone(),
                name: key.name.clone(),
                counter,
                hash: String::new(),
                deleted: true,
                content: None,
            };
            let Some(item) = self.items.get(&(key.kind.clone(), key.name.clone())) else {
                items.push(gone(0));
                continue;
            };
            if item.head.deleted {
                items.push(gone(item.head.counter));
                continue;
            }
            // (What cannot be read now is left out, and asked for again.)
            let Ok(Some(content)) = self.content(&key.kind, &key.name) else {
                log(format_args!("shared: {} cannot be read just now", label(&key.kind, &key.name)));
                continue;
            };
            bytes += content.get().len();
            if bytes > GET_BYTES && !items.is_empty() {
                break;
            }
            items.push(SharedBody {
                kind: key.kind,
                name: key.name,
                counter: item.head.counter,
                hash: item.head.hash.clone(),
                deleted: false,
                content: Some(content),
            });
        }
        items
    }

    /// Write an item and remember it. False when the disk failed (nothing
    /// is changed then).
    fn store(&mut self, head: SharedHead, puts: Vec<Note>, content: Option<Box<RawValue>>) -> bool {
        let file = self.item_file(&head.kind, &head.name);
        let on_disk = ItemFile { head, puts, content };
        let written = serde_json::to_vec(&on_disk)
            .map_err(std::io::Error::other)
            .and_then(|bytes| write_whole(&file, &bytes));
        if let Err(err) = written {
            log(format_args!(
                "shared: {} could not be written: {err}",
                label(&on_disk.head.kind, &on_disk.head.name)
            ));
            return false;
        }
        let ItemFile { head, puts, .. } = on_disk;
        self.changed.push(head.clone());
        self.items.insert((head.kind.clone(), head.name.clone()), Item { head, puts });
        true
    }

    /// Keep a version beside its item. The same version of the same
    /// device is kept once. False when the disk failed.
    fn keep(&mut self, kept: SharedKept, by_id: &str, content: Box<RawValue>) -> bool {
        let there = self.kept.iter().any(|other| {
            other.kept.kind == kept.kind
                && other.kept.name == kept.name
                && other.kept.hash == kept.hash
                && other.by_id == by_id
        });
        if there {
            return true;
        }
        let seq = self.kept.last().map_or(1, |last| last.seq + 1);
        let file = self.kept_dir().join(format!("{}.json", kept.id));
        let on_disk = KeptFile { seq, kept, by_id: by_id.to_string(), content };
        let written = serde_json::to_vec(&on_disk)
            .map_err(std::io::Error::other)
            .and_then(|bytes| write_whole(&file, &bytes));
        if let Err(err) = written {
            log(format_args!(
                "shared: a version of {} could not be kept: {err}",
                label(&on_disk.kept.kind, &on_disk.kept.name)
            ));
            return false;
        }
        log(format_args!(
            "shared: the version of {} from {} is kept beside the one from {}",
            label(&on_disk.kept.kind, &on_disk.kept.name),
            on_disk.kept.by,
            on_disk.kept.lost_to
        ));
        self.kept.push(Kept { seq, kept: on_disk.kept, by_id: on_disk.by_id, file });
        true
    }

    /// One put. `None`: the disk failed, nothing is answered.
    fn put(&mut self, who: &Who, put: Put) -> Option<(u64, PutOutcome, Option<String>)> {
        let key = (put.kind.clone(), put.name.clone());
        let named = label(&put.kind, &put.name);
        // (Owned: what follows changes the set.)
        let current: Option<Item> =
            self.items.get(&key).map(|item| Item { head: item.head.clone(), puts: item.puts.clone() });
        let current = current.as_ref();
        let counter = current.map_or(0, |item| item.head.counter);
        let refuse = |why: &str| {
            log(format_args!("shared: a change of {named} by {} was refused: {why}", who.name));
            Some((counter, PutOutcome::Refused, Some(why.to_string())))
        };
        if !plain_key(&put.kind, &put.name) {
            return refuse(ODD_NAME);
        }
        if owner_of(&put.name).is_some_and(|owner| owner != who.id) {
            return refuse(NOT_YOURS);
        }
        let deleted = put.content.is_none();
        if put.content.as_ref().is_some_and(|content| content.get().len() > wire::SHARED_BYTES) {
            return refuse(TOO_BIG);
        }
        if !deleted && (put.hash.is_empty() || put.hash.len() > 128) {
            return refuse("That came without what tells one version from another.");
        }
        let hash = if deleted { String::new() } else { put.hash.clone() };
        // Never later than this clock.
        let at = put.at.min(Utc::now());

        // The same put again (its answer was lost): the same answer.
        let same_put = |note: &&Note| {
            note.by_id == who.id && note.base == put.base && note.deleted == deleted && note.hash == hash
        };
        if let Some(note) = current.and_then(|item| item.puts.iter().rev().find(same_put)) {
            return Some((note.counter, note.outcome, None));
        }
        // The same content, or deleted on both sides: nothing to do.
        let equal = match current {
            None => deleted,
            Some(item) => item.head.deleted == deleted && (deleted || item.head.hash == hash),
        };
        if equal {
            return Some((counter, PutOutcome::Same, None));
        }
        // It follows what is here: the machine had seen the hub's version,
        // or that version is this machine's own earlier put from the same
        // base (whose answer it never got).
        let follows = match current {
            None => true,
            Some(item) => {
                put.base == Some(item.head.counter)
                    || item.puts.iter().any(|note| {
                        note.by_id == who.id && note.base == put.base && note.counter == item.head.counter
                    })
            }
        };
        let mut outcome = PutOutcome::Taken;
        if let (false, Some(item)) = (follows, current) {
            // Both changed. A newcomer never overrides; otherwise the
            // later change wins.
            let wins = put.base.is_some() && at > item.head.at;
            if !wins {
                if let Some(content) = put.content {
                    let kept = SharedKept {
                        id: format!("k{}", keys::random_characters(12)),
                        kind: put.kind,
                        name: put.name,
                        hash,
                        by: who.name.clone(),
                        at,
                        lost_to: item.head.by.clone(),
                        lost_to_deletion: item.head.deleted,
                        newcomer: Some(put.base.is_none()),
                    };
                    if !self.keep(kept, &who.id, content) {
                        return None;
                    }
                }
                return Some((counter, PutOutcome::Lost, None));
            }
            outcome = PutOutcome::Won;
            if !item.head.deleted {
                let former = SharedKept {
                    id: format!("k{}", keys::random_characters(12)),
                    kind: put.kind.clone(),
                    name: put.name.clone(),
                    hash: item.head.hash.clone(),
                    by: item.head.by.clone(),
                    at: item.head.at,
                    lost_to: who.name.clone(),
                    lost_to_deletion: deleted,
                    newcomer: Some(false),
                };
                // What cannot be kept is not replaced.
                let Ok(Some(content)) = self.content(&put.kind, &put.name) else {
                    log(format_args!("shared: {named} cannot be read just now; it is not replaced"));
                    return None;
                };
                if !self.keep(former, &item.head.by_id, content) {
                    return None;
                }
            }
        }
        let mut puts = current.map(|item| item.puts.clone()).unwrap_or_default();
        puts.push(Note {
            by_id: who.id.clone(),
            base: put.base,
            hash: hash.clone(),
            deleted,
            counter: counter + 1,
            outcome,
        });
        if puts.len() > NOTES {
            puts.drain(..puts.len() - NOTES);
        }
        let head = SharedHead {
            kind: put.kind,
            name: put.name,
            counter: counter + 1,
            hash,
            deleted,
            by: who.name.clone(),
            by_id: who.id.clone(),
            at,
        };
        if !self.store(head, puts, put.content) {
            return None;
        }
        log(format_args!(
            "shared: {named} was {} by {} (change {})",
            if deleted { "deleted" } else { "changed" },
            who.name,
            counter + 1
        ));
        Some((counter + 1, outcome, None))
    }

    fn use_kept(&mut self, id: &str, who: &Who) -> Result<(), String> {
        let failed = || "Connect could not save that. Try again.".to_string();
        let at = self.kept.iter().position(|kept| kept.kept.id == id).ok_or(NO_SUCH_KEPT)?;
        let (picked, file) = (self.kept[at].kept.clone(), self.kept[at].file.clone());
        let content = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| serde_json::from_str::<KeptFile>(&text).ok())
            .map(|file| file.content)
            .ok_or_else(failed)?;
        let key = (picked.kind.clone(), picked.name.clone());
        let named = label(&key.0, &key.1);
        let current = self.items.get(&key);
        // (It is the item already: only the kept copy goes.)
        let is_it = current.is_some_and(|item| !item.head.deleted && item.head.hash == picked.hash);
        if !is_it {
            let counter = current.map_or(0, |item| item.head.counter) + 1;
            let puts = current.map(|item| item.puts.clone()).unwrap_or_default();
            let head = SharedHead {
                kind: key.0,
                name: key.1,
                counter,
                hash: picked.hash.clone(),
                deleted: false,
                by: who.name.clone(),
                by_id: who.id.clone(),
                at: Utc::now(),
            };
            if !self.store(head, puts, Some(content)) {
                return Err(failed());
            }
            log(format_args!(
                "shared: {named} is now the kept version from {}, picked by {} (change {counter})",
                picked.by, who.name
            ));
        }
        let gone = self.kept.remove(at);
        let _ = std::fs::remove_file(&gone.file);
        Ok(())
    }

    fn drop_kept(&mut self, id: &str) -> Result<(), String> {
        let at = self.kept.iter().position(|kept| kept.kept.id == id).ok_or(NO_SUCH_KEPT)?;
        let gone = self.kept.remove(at);
        if let Err(err) = std::fs::remove_file(&gone.file) {
            if gone.file.exists() {
                log(format_args!("shared: a kept version could not be deleted: {err}"));
                self.kept.insert(at, gone);
                return Err("Connect could not delete that. Try again.".to_string());
            }
        }
        log(format_args!(
            "shared: the kept version of {} from {} was dropped",
            label(&gone.kept.kind, &gone.kept.name),
            gone.kept.by
        ));
        Ok(())
    }

    /// A device is gone: what was its own is deleted (and stays deleted).
    fn forget(&mut self, device: &str, who: &Who) {
        let theirs: Vec<(String, String)> = self
            .items
            .iter()
            .filter(|((_, name), item)| !item.head.deleted && owner_of(name) == Some(device))
            .map(|(key, _)| key.clone())
            .collect();
        for key in theirs {
            let Some((counter, puts)) =
                self.items.get(&key).map(|item| (item.head.counter, item.puts.clone()))
            else {
                continue;
            };
            let head = SharedHead {
                kind: key.0.clone(),
                name: key.1.clone(),
                counter: counter + 1,
                hash: String::new(),
                deleted: true,
                by: who.name.clone(),
                by_id: who.id.clone(),
                at: Utc::now(),
            };
            if self.store(head, puts, None) {
                log(format_args!(
                    "shared: {} was deleted with the device it belonged to",
                    label(&key.0, &key.1)
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_a_devices_own_only_with_its_id_in_front() {
        assert_eq!(owner_of("d_abc123def456.claude-main"), Some("d_abc123def456"));
        assert_eq!(owner_of("d_abc123def456.a.b"), Some("d_abc123def456"));
        for nobody in [
            "review",
            "d_abc123def456",
            "d_abc123def456.",
            "d_short.x",
            "d_ABC123DEF456.x",
            "x.d_abc123def456.y",
            "d_abc123def45/.x",
        ] {
            assert_eq!(owner_of(nobody), None, "{nobody}");
        }
    }

    #[test]
    fn an_items_name_never_becomes_a_path() {
        for (kind, name) in
            [("skill", "../x"), ("skill", "a/b"), ("..", ".."), ("skill", "C:\\x"), ("k", &"n".repeat(512))]
        {
            let file = file_name(kind, name);
            assert_eq!(file.len(), 64 + 5, "{file}");
            assert!(file.trim_end_matches(".json").chars().all(|c| c.is_ascii_hexdigit()), "{file}");
        }
        assert_ne!(file_name("a", "bc"), file_name("ab", "c"));
        assert!(plain_key("skill", "../x") && !plain_key("", "x") && !plain_key("skill", ""));
        assert!(!plain_key("skill", &"n".repeat(513)) && !plain_key(&"k".repeat(65), "x"));
        assert!(!label("skill", "a\nb").contains('\n'));
    }
}
