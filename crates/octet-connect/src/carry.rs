//! The link's side of the shared set: it carries changes between this
//! computer's engine and the hub, which holds the one shared set
//! (`shared.rs`).
//!
//! The engine is asked with its three requests (what do you have, hand
//! these out, take these in) behind the small trait [`Engine`], so that
//! the rules below can be tried without an engine. The hub is talked to
//! through the session ([`crate::Session::shared`]).
//!
//! Per item the link remembers, in `connect/shared.json`: the hub's counter
//! it last agreed on, and **this machine's own hash at that moment** (the
//! base). With that it can tell *changed here* (the engine's hash differs
//! from the base's, or the item is gone here, or is new here) from *changed
//! there* (the hub's counter differs from the base's):
//!
//! - neither: nothing;
//! - only there: fetched from the hub and given to the engine; the base
//!   becomes the hub's counter and the hash the engine lists afterwards (an
//!   engine may store something slightly differently from what it was
//!   given: comparing against its own hash is what keeps two machines from
//!   sending an item back and forth for ever);
//! - only here: put to the hub with the base's counter;
//! - both, and equal: the base is brought up to date, nothing is sent;
//! - both, and different: put with the base's counter; the hub decides
//!   (the later change wins, the other is kept beside it), and when this
//!   machine's version lost, the winner is fetched and applied;
//! - never met (no base): what is only here is put, what is only there is
//!   applied, and what differs is put without a base: the hub's stays and
//!   this machine's is kept beside it. What is merely absent here is never
//!   put as a deletion.
//!
//! What the engine could not take in is written to the log and not tried
//! again until the hub's counter for it changes. What the engine lists as
//! unfit (it is here but cannot be shared) is left alone entirely. A read
//! that fails is never a deletion: when the engine cannot list, nothing is
//! sent; and when it lists a key but hands out no content for it, that key
//! waits.
//!
//! When the link first notices that an item changed here it writes the
//! time down in `shared.json`: that is the *when* the hub is given, also
//! after a restart while the hub could not be reached. The time is the
//! file's own time of change (`SharedEntry::changed`) when that lies
//! between the link's look before and now, and otherwise now: so a file
//! changed while the link was not running (Octet leaves when idle) gets
//! the time it was really changed, and an old file put back, a clock that
//! jumped, a deletion or a kind that is no file gets the moment it was
//! noticed, as when the link runs all the while. Never a time to come.
//! The link remembers when it last looked in `shared.json` too, written
//! at most about once a minute (`Pace::keep_look`) unless the file is
//! written anyway, so that an idle computer does not write all the time.
//!
//! Only a computer set to *everything* takes part (`Settings::connect`),
//! and only as a device that may do everything: otherwise nothing is
//! listed, sent, fetched or applied. Switching back catches up as after
//! having been off.
//!
//! `shared.json` is written whole (beside, then renamed) and holds
//! counters, hashes, times and the engine's sentences: never a content.
//! The log names items by kind and name only.
//!
//! What the link gives the engine always says what it expects to replace
//! (`SharedItem::was`: the hash this machine listed, empty when it is not
//! here). When the engine finds that it changed here meanwhile it takes
//! nothing and says so (`SharedFailure::changed_here`): that is no
//! failure. The item is looked at again and goes the way of "both
//! changed", so that both versions stay (one the item, one kept beside it
//! in Connect).
//!
//! **Secrets** (`account`, `tool_server`: `octet_core::shared::is_secret`)
//! travel sealed with the person's network key; the engine seals and
//! opens them, and gives their hash itself (`SharedItem::hash`). The link
//! also hands the network key between the machines (`grants.rs`): it makes
//! it on the computer Connect runs on when Connect has none, takes this
//! machine's grant and has the key kept (through the [`Keeper`] it was
//! handed), and grants the key to the machines that wait for it. A secret
//! sealed with any key but Connect's current one is not put. When a key
//! arrives, the secrets that could not be taken in are tried again.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::future::Future;
use std::path::PathBuf;
use std::time::Duration;

use chrono::{DateTime, Utc};
use octet_core::paths::Paths;
use octet_core::proto::{ConnectAccess, SharedEntry, SharedFailure, SharedItem, SharedKey};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use std::sync::Arc;

use crate::client::{SharedLine, SharedSaid};
use crate::files;
use crate::grants::{self, Keeper};
use crate::keys::PrivateKey;
use crate::wire::{self, KeyMachine, PutOutcome, Rights, SharedBody, SharedHead, Up};

/// The engine's three requests about the shared set. An `Err` is a
/// sentence: the engine could not be asked, or refused the whole request.
pub(crate) trait Engine: Send {
    /// What this machine has right now.
    fn list(&mut self) -> impl Future<Output = Result<Vec<SharedEntry>, String>> + Send;
    /// The contents of these items; one that is not here comes without.
    fn get(&mut self, keys: Vec<SharedKey>) -> impl Future<Output = Result<Vec<SharedItem>, String>> + Send;
    /// Take these in (without content: remove). What could not be taken
    /// comes back, each with a sentence.
    fn apply(
        &mut self,
        items: Vec<SharedItem>,
    ) -> impl Future<Output = Result<Vec<SharedFailure>, String>> + Send;
}

/// The times and sizes of carrying.
#[derive(Clone, Debug)]
pub(crate) struct Pace {
    /// How often the engine is asked what it has.
    pub look: Duration,
    /// How long the hub has to answer before something is asked again.
    pub answer: Duration,
    /// How many puts are under way at once, and how many items one fetch
    /// asks for.
    pub puts: usize,
    pub gets: usize,
    /// When the link last looked is written down at most this often
    /// (unless `shared.json` is written anyway).
    pub keep_look: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            look: Duration::from_secs(5),
            answer: Duration::from_secs(30),
            puts: 4,
            gets: 4,
            keep_look: Duration::from_secs(60),
        }
    }
}

/// An item and one sentence about it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SharedNote {
    pub kind: String,
    pub name: String,
    pub why: String,
}

/// What the link says about the shared set (`link.json`: `shared`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct SharedStatus {
    /// `in_step`, `catching_up`, or `off` (this computer does not take
    /// part).
    pub state: String,
    /// Why it does not take part, or what it is waiting for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Here, but cannot be shared (the engine's sentence).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unfit: Vec<SharedNote>,
    /// Arrived, but could not be taken in here (the engine's sentence).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed: Vec<SharedNote>,
    /// Changed here, but Connect did not take it (its sentence).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refused: Vec<SharedNote>,
    /// The key for sharing secrets: [`HAS_KEY`] or [`WAITING_FOR_KEY`];
    /// none while this computer does not take part, or its Connect does
    /// not pass the key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secrets: Option<String>,
}

/// This computer has the network key Connect names.
pub const HAS_KEY: &str = "has_key";
/// It waits for the key from another of the person's machines.
pub const WAITING_FOR_KEY: &str = "waiting";

pub(crate) const IN_STEP: &str = "in_step";
pub(crate) const CATCHING_UP: &str = "catching_up";
pub(crate) const OFF: &str = "off";

fn log(line: std::fmt::Arguments<'_>) {
    crate::log_line("link", line);
}

type Key = (String, String);

/// An item's kind and name for the log: one line, not endless.
fn label(key: &Key) -> String {
    format!("{}/{}", key.0, key.1).chars().map(|c| if c.is_control() { '?' } else { c }).take(120).collect()
}

// ───────────────────────── shared.json ─────────────────────────

/// What was last agreed on with the hub about one item.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
struct Base {
    /// The hub's counter. 0: this machine's version lost against the
    /// hub's, which is still to be taken in.
    counter: u64,
    /// This machine's own hash at that moment; none: not here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hash: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
struct Failed {
    /// The hub's counter of the version the engine could not take.
    counter: u64,
    why: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
struct Refused {
    /// The hash of what the hub did not take; none: a deletion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hash: Option<String>,
    why: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
struct Changed {
    /// The hash the change was noticed with; none: it was removed here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hash: Option<String>,
    /// When it was changed: the file's own time of change when that lies
    /// between the look before and the moment the link noticed it;
    /// otherwise that moment.
    at: DateTime<Utc>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
struct Entry {
    kind: String,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    base: Option<Base>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    failed: Option<Failed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    refused: Option<Refused>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    changed: Option<Changed>,
}

impl Entry {
    fn is_empty(&self) -> bool {
        self.base.is_none() && self.failed.is_none() && self.refused.is_none() && self.changed.is_none()
    }
}

/// `connect/shared.json`. It belongs to one joining: with another device
/// id or another Connect it is started anew.
#[derive(Serialize, Deserialize, Default)]
struct Kept {
    device: String,
    hub_key: String,
    /// When the link last looked at what this computer has (as of the
    /// last time this file was written). None from a build before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    looked: Option<DateTime<Utc>>,
    #[serde(default)]
    items: Vec<Entry>,
}

// ───────────────────────── carrying ─────────────────────────

/// An item as the engine lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Local {
    Fit(String),
    /// Here, but cannot be shared: left alone entirely.
    Unfit(String),
}

/// A put the hub has not answered yet.
struct Pending {
    key: Key,
    hash: Option<String>,
    sent: Instant,
}

/// An item from the hub, to be taken in here.
struct Body {
    key: Key,
    counter: u64,
    hash: String,
    content: Option<Value>,
}

/// What a link needs to carry the shared set.
pub(crate) struct Setup<E> {
    pub paths: Paths,
    /// The device this computer is in its Connect, and that Connect's key:
    /// what `shared.json` belongs to.
    pub device: String,
    pub hub_key: String,
    pub engine: E,
    /// Whether the engine knows the shared set's requests at all.
    pub engine_can: bool,
    pub hub: mpsc::UnboundedReceiver<SharedSaid>,
    /// What this computer lets Connect do, as it is now.
    pub access: watch::Receiver<ConnectAccess>,
    /// Something of the shared set changed here: look now.
    pub poke: mpsc::UnboundedReceiver<()>,
    pub pace: Pace,
    /// Told whenever what there is to say about the shared set changes.
    pub say: Box<dyn Fn(SharedStatus) + Send>,
    /// This device's key and where the network key is kept; none: the
    /// network key is not handled (secrets are carried, never granted).
    pub secrets: Option<Secrets>,
}

/// What the link needs to hand the network key on.
#[derive(Clone)]
pub(crate) struct Secrets {
    pub device: PrivateKey,
    pub keeper: Arc<dyn Keeper>,
}

/// What the hub last said about the network key.
#[derive(Default)]
struct HubKey {
    current: Option<String>,
    make: bool,
    mine: Option<String>,
    wanting: Vec<KeyMachine>,
    /// Said and not acted on yet.
    due: bool,
}

struct Carry<E> {
    file: PathBuf,
    device: String,
    hub_key: String,
    engine: E,
    engine_can: bool,
    pace: Pace,
    access: ConnectAccess,
    say: Box<dyn Fn(SharedStatus) + Send>,
    said: Option<SharedStatus>,
    entries: BTreeMap<Key, Entry>,
    dirty: bool,
    /// What the engine listed last; none: not known (again).
    local: Option<BTreeMap<Key, Local>>,
    /// The files' own times of change, as the engine listed them last.
    stamps: BTreeMap<Key, DateTime<Utc>>,
    /// When the last look that the engine answered began (from
    /// `shared.json` until this link looked itself); and when the one
    /// before it began, which is what a change noticed now lies after.
    looked: Option<DateTime<Utc>>,
    since: Option<DateTime<Utc>>,
    /// `looked` as `shared.json` holds it, and when that file was written.
    looked_kept: Option<DateTime<Utc>>,
    kept_at: Option<Instant>,
    /// The connection to the hub, while there is one that shares.
    line: Option<SharedLine>,
    connected: bool,
    rights: Option<Rights>,
    hub_can: bool,
    /// What the hub holds, once its whole list came on this connection.
    hub: Option<BTreeMap<Key, SharedHead>>,
    asked: bool,
    puts: HashMap<u64, Pending>,
    /// A fetch the hub has not answered yet: its id, how many items it
    /// asked for, and when.
    getting: Option<(u64, usize, Instant)>,
    /// A fetch did not bring all it asked for: the next one waits a little.
    fetch_after: Option<Instant>,
    /// What a fetch brought, to be taken in.
    arrived: Vec<Body>,
    next: u64,
    /// After the engine would not list or take in: not again before this.
    hold: Option<Instant>,
    /// The engine could not be asked (said once in the log).
    engine_down: bool,
    secrets: Option<Secrets>,
    /// What the hub said about the network key; none: nothing (yet, on
    /// this connection).
    net_key: Option<HubKey>,
    /// The id of the network key the key store holds, as last read.
    have: Option<String>,
    /// The key store could not be read, or a grant did not open (said
    /// once in the log).
    key_trouble: bool,
}

/// Carry the shared set for as long as the link lives.
pub(crate) async fn run<E: Engine>(setup: Setup<E>) {
    let Setup {
        paths,
        device,
        hub_key,
        engine,
        engine_can,
        mut hub,
        mut access,
        mut poke,
        pace,
        say,
        secrets,
    } = setup;
    let have = secrets
        .as_ref()
        .and_then(|secrets| secrets.keeper.read().ok().flatten())
        .and_then(|text| octet_core::shared::NetworkKey::from_text(&text))
        .map(|key| key.id);
    let file = paths.connect_shared_file();
    let (entries, looked) = load(&file, &device, &hub_key);
    let mut look = tokio::time::interval(pace.look);
    look.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut carry = Carry {
        file,
        device,
        hub_key,
        engine,
        engine_can,
        pace,
        access: *access.borrow_and_update(),
        say,
        said: None,
        entries,
        dirty: false,
        local: None,
        stamps: BTreeMap::new(),
        looked,
        since: None,
        looked_kept: looked,
        kept_at: None,
        line: None,
        connected: false,
        rights: None,
        hub_can: false,
        hub: None,
        asked: false,
        puts: HashMap::new(),
        getting: None,
        fetch_after: None,
        arrived: Vec::new(),
        next: 0,
        hold: None,
        engine_down: false,
        secrets,
        net_key: None,
        have,
        key_trouble: false,
    };
    let mut poking = true;
    loop {
        let mut list = false;
        tokio::select! {
            said = hub.recv() => match said {
                Some(said) => carry.heard(said),
                None => break,
            },
            poked = poke.recv(), if poking => match poked {
                Some(()) => list = true,
                None => poking = false,
            },
            changed = access.changed() => {
                if changed.is_err() {
                    break;
                }
                carry.access = *access.borrow_and_update();
                list = true;
            }
            _ = look.tick() => list = true,
        }
        carry.round(list).await;
    }
}

/// What was agreed, and when the link last looked.
fn load(
    file: &std::path::Path,
    device: &str,
    hub_key: &str,
) -> (BTreeMap<Key, Entry>, Option<DateTime<Utc>>) {
    match files::read::<Kept>(file) {
        Ok(Some(kept)) if kept.device == device && kept.hub_key == hub_key => {
            let entries = kept
                .items
                .into_iter()
                .filter(|entry| !entry.is_empty())
                .map(|entry| ((entry.kind.clone(), entry.name.clone()), entry))
                .collect();
            (entries, kept.looked)
        }
        Ok(_) => (BTreeMap::new(), None),
        Err(_) => {
            log(format_args!(
                "shared: what was agreed with Connect cannot be read; this computer meets the shared set anew"
            ));
            (BTreeMap::new(), None)
        }
    }
}

/// What the engine listed: each item, and the times of change it gave.
fn locals(entries: Vec<SharedEntry>) -> (BTreeMap<Key, Local>, BTreeMap<Key, DateTime<Utc>>) {
    let mut stamps = BTreeMap::new();
    let local = entries
        .into_iter()
        .map(|entry| {
            let key = (entry.kind, entry.name);
            if let Some(changed) = entry.changed {
                stamps.insert(key.clone(), changed);
            }
            let local = match entry.unfit {
                Some(why) => Local::Unfit(why),
                None => Local::Fit(entry.hash),
            };
            (key, local)
        })
        .collect();
    (local, stamps)
}

/// How one item stands between here, the base and the hub.
struct Stand {
    changed_here: bool,
    changed_there: bool,
    /// Here and at the hub it is the same (or gone on both sides).
    equal: bool,
    hub_counter: u64,
    hub_deleted: bool,
}

impl<E: Engine> Carry<E> {
    fn heard(&mut self, said: SharedSaid) {
        match said {
            SharedSaid::Connected { capabilities, rights, line } => {
                self.lost();
                self.connected = true;
                self.rights = Some(rights);
                self.hub_can = capabilities.iter().any(|capability| capability == wire::SHARED);
                if self.hub_can {
                    self.line = Some(line);
                }
            }
            SharedSaid::Heads { heads, whole } => {
                if whole {
                    self.hub = Some(
                        heads
                            .into_iter()
                            .map(|head| ((head.kind.clone(), head.name.clone()), head))
                            .collect(),
                    );
                } else if let Some(hub) = &mut self.hub {
                    for head in heads {
                        let key = (head.kind.clone(), head.name.clone());
                        // (Never back to an older one.)
                        if hub.get(&key).is_none_or(|known| known.counter <= head.counter) {
                            hub.insert(key, head);
                        }
                    }
                }
            }
            SharedSaid::Items { id, items } => {
                if let Some((_, wanted, _)) = self.getting.filter(|(asked, _, _)| *asked == id) {
                    self.getting = None;
                    self.arrived = items.into_iter().filter_map(body).collect();
                    // What the hub could not hand out just now is asked
                    // for again, but not at once.
                    if self.arrived.len() < wanted {
                        self.fetch_after = Some(Instant::now() + self.pace.look);
                    }
                }
            }
            SharedSaid::PutDone { id, counter, outcome, why } => self.put_done(id, counter, outcome, why),
            SharedSaid::Grants { current, make, mine, wanting } => {
                self.net_key = Some(HubKey { current, make, mine, wanting, due: true });
            }
            SharedSaid::Lost => {
                self.lost();
                self.connected = false;
                self.rights = None;
            }
        }
    }

    /// The connection is over: whatever hung on it is asked again later.
    fn lost(&mut self) {
        self.line = None;
        self.hub = None;
        self.net_key = None;
        self.asked = false;
        self.puts.clear();
        self.getting = None;
        self.arrived.clear();
    }

    /// Why this computer does not take part right now, when it does not.
    fn apart(&self) -> Option<&'static str> {
        if !self.engine_can {
            return Some("The Octet on this computer is too old to share settings.");
        }
        match self.access {
            ConnectAccess::Everything => {}
            ConnectAccess::Look => return Some("This computer lets other devices only look."),
            ConnectAccess::Copy => return Some("This computer is closed to other devices."),
        }
        if self.rights == Some(Rights::Look) {
            return Some("This computer may only look in your Connect.");
        }
        if self.connected && !self.hub_can {
            return Some("Your Connect does not share settings yet. Update Octet where Connect runs.");
        }
        None
    }

    fn entry(&mut self, key: &Key) -> &mut Entry {
        self.entries.entry(key.clone()).or_insert_with(|| Entry {
            kind: key.0.clone(),
            name: key.1.clone(),
            ..Entry::default()
        })
    }

    /// The hash of an item here; `Err`: it is unfit, and left alone.
    fn here(&self, key: &Key) -> Result<Option<&String>, ()> {
        match self.local.as_ref().and_then(|local| local.get(key)) {
            Some(Local::Fit(hash)) => Ok(Some(hash)),
            Some(Local::Unfit(_)) => Err(()),
            None => Ok(None),
        }
    }

    /// How an item stands. `None`: it is unfit here.
    fn stand(&self, key: &Key) -> Option<Stand> {
        let here = self.here(key).ok()?;
        let base = self.entries.get(key).and_then(|entry| entry.base.as_ref());
        let head = self.hub.as_ref().and_then(|hub| hub.get(key));
        let hub_counter = head.map_or(0, |head| head.counter);
        let hub_deleted = head.is_none_or(|head| head.deleted);
        let changed_here = match base {
            Some(base) => base.hash.as_ref() != here,
            None => here.is_some(),
        };
        let changed_there = match base {
            Some(base) => base.counter != hub_counter,
            None => head.is_some(),
        };
        let equal = match (here, head) {
            (Some(hash), Some(head)) => !head.deleted && head.hash == *hash,
            (None, _) => hub_deleted,
            (Some(_), None) => false,
        };
        Some(Stand { changed_here, changed_there, equal, hub_counter, hub_deleted })
    }

    /// Whether an item changed here, going by the base alone.
    fn changed_here(&self, key: &Key) -> Option<bool> {
        let here = self.here(key).ok()?;
        Some(match self.entries.get(key).and_then(|entry| entry.base.as_ref()) {
            Some(base) => base.hash.as_ref() != here,
            None => here.is_some(),
        })
    }

    /// When a change here that is noticed now was made: the file's own
    /// time of change if that lies after the look before and not after
    /// now; otherwise now (no file, a deletion, an old file put back, a
    /// clock that jumped, a time to come).
    fn when_changed(&self, key: &Key, here: Option<&String>, now: DateTime<Utc>) -> DateTime<Utc> {
        let stamp = here.and(self.stamps.get(key)).copied();
        match (stamp, self.since) {
            (Some(stamp), Some(since)) if stamp > since && stamp <= now => stamp,
            _ => now,
        }
    }

    /// After a look: write down when a change here was first noticed.
    fn notice(&mut self) {
        let Some(local) = &self.local else { return };
        let keys: BTreeSet<Key> = local.keys().chain(self.entries.keys()).cloned().collect();
        let now = Utc::now();
        for key in keys {
            let Some(changed) = self.changed_here(&key) else { continue };
            let here = self.here(&key).ok().flatten().cloned();
            let noted = self.entries.get(&key).and_then(|entry| entry.changed.as_ref());
            if changed {
                if noted.is_none_or(|noted| noted.hash != here) {
                    let at = self.when_changed(&key, here.as_ref(), now);
                    self.entry(&key).changed = Some(Changed { hash: here, at });
                    self.dirty = true;
                }
            } else if noted.is_some() {
                self.entry(&key).changed = None;
                self.dirty = true;
            }
        }
    }

    async fn look(&mut self) -> bool {
        // (Taken before asking: a file changed while the engine looks is
        // after this, also when this look does not see it.)
        let began = Utc::now();
        match self.engine.list().await {
            Ok(entries) => {
                if std::mem::take(&mut self.engine_down) {
                    log(format_args!("shared: the engine says again what this computer has"));
                }
                let (local, stamps) = locals(entries);
                self.local = Some(local);
                self.stamps = stamps;
                // (After a clock jumped back, `since` lies after now, and
                // every change noticed is given now.)
                self.since = self.looked;
                self.looked = Some(began);
                true
            }
            Err(why) => {
                // A read that fails is never a deletion: nothing is sent.
                if !std::mem::replace(&mut self.engine_down, true) {
                    log(format_args!(
                        "shared: the engine did not say what this computer has ({why}); nothing is sent"
                    ));
                }
                self.local = None;
                self.hold = Some(Instant::now() + self.pace.look);
                false
            }
        }
    }

    fn held(&self) -> bool {
        self.hold.is_some_and(|until| until > Instant::now())
    }

    fn id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    async fn round(&mut self, list: bool) {
        if let Some(why) = self.apart() {
            // Neither sent nor fetched nor applied; coming back catches
            // up as after having been off.
            self.local = None;
            self.hub = None;
            self.asked = false;
            self.puts.clear();
            self.getting = None;
            self.arrived.clear();
            self.tell(OFF, Some(why.to_string()));
            return;
        }
        if list || (self.local.is_none() && !self.held()) {
            if !self.look().await {
                self.tell(CATCHING_UP, Some("Octet on this computer did not answer.".to_string()));
                return;
            }
            self.notice();
        }
        if self.local.is_none() {
            return;
        }
        let Some(line) = self.line.clone().filter(SharedLine::is_open) else {
            self.save();
            self.tell(CATCHING_UP, Some("Connect cannot be reached right now.".to_string()));
            return;
        };
        self.grants(&line);
        if self.hub.is_none() {
            if !self.asked {
                self.asked = line.send(&Up::SharedList {});
            }
            self.save();
            self.tell(CATCHING_UP, None);
            return;
        }
        // What the hub did not answer in time is asked again.
        let now = Instant::now();
        let patience = self.pace.answer;
        self.puts.retain(|_, pending| now.duration_since(pending.sent) < patience);
        if self.getting.is_some_and(|(_, _, sent)| now.duration_since(sent) >= patience) {
            self.getting = None;
        }

        let arrived = std::mem::take(&mut self.arrived);
        if !arrived.is_empty() {
            self.take_in(arrived).await;
        }
        let (mut fetch, remove, mut put) = self.plan();
        if !remove.is_empty() {
            self.take_in(remove).await;
            (fetch, _, put) = self.plan();
        }
        let mut busy = !self.puts.is_empty() || self.getting.is_some() || self.held();
        if !fetch.is_empty() {
            busy = true;
            if self.getting.is_none() && self.fetch_after.is_none_or(|after| after <= Instant::now()) {
                fetch.truncate(self.pace.gets.max(1));
                let (id, wanted) = (self.id(), fetch.len());
                let keys = fetch.into_iter().map(|(kind, name)| SharedKey { kind, name }).collect();
                if line.send(&Up::SharedGet { id, keys }) {
                    self.getting = Some((id, wanted, Instant::now()));
                    self.fetch_after = None;
                }
            }
        }
        if !put.is_empty() {
            busy = true;
            let room = self.pace.puts.max(1).saturating_sub(self.puts.len());
            put.truncate(room);
            if !put.is_empty() {
                self.put(put, &line).await;
            }
        }
        self.save();
        if busy {
            self.tell(CATCHING_UP, None);
        } else {
            self.tell(IN_STEP, None);
        }
    }

    /// What is to be done: (to fetch from the hub, deletions to take in
    /// here, to put to the hub). What is equal on both sides is agreed on
    /// here and now.
    fn plan(&mut self) -> (Vec<Key>, Vec<Body>, Vec<Key>) {
        let (mut fetch, mut remove, mut put) = (Vec::new(), Vec::new(), Vec::new());
        let (Some(local), Some(hub)) = (&self.local, &self.hub) else { return (fetch, remove, put) };
        let keys: BTreeSet<Key> =
            local.keys().chain(self.entries.keys()).chain(hub.keys()).cloned().collect();
        let held = self.held();
        let under_way: BTreeSet<Key> = self.puts.values().map(|pending| pending.key.clone()).collect();
        for key in keys {
            let Some(stand) = self.stand(&key) else { continue };
            if !stand.changed_here && !stand.changed_there {
                continue;
            }
            let here = self.here(&key).ok().flatten().cloned();
            if stand.equal {
                // The same on both sides: only the base is brought up to date.
                let base = (stand.hub_counter > 0 || here.is_some())
                    .then_some(Base { counter: stand.hub_counter, hash: here });
                let entry = self.entry(&key);
                entry.base = base;
                entry.failed = None;
                entry.refused = None;
                entry.changed = None;
                self.dirty = true;
                continue;
            }
            let entry = self.entries.get(&key);
            if !stand.changed_here {
                // Only there. What the engine could not take is not tried
                // again until the hub's counter changes.
                if entry
                    .and_then(|entry| entry.failed.as_ref())
                    .is_some_and(|f| f.counter == stand.hub_counter)
                    || held
                {
                    continue;
                }
                if stand.hub_deleted {
                    remove.push(Body { key, counter: stand.hub_counter, hash: String::new(), content: None });
                } else {
                    fetch.push(key);
                }
                continue;
            }
            // Changed here (and maybe there too: the hub decides).
            if entry.and_then(|entry| entry.refused.as_ref()).is_some_and(|refused| refused.hash == here)
                || under_way.contains(&key)
            {
                continue;
            }
            put.push(key);
        }
        (fetch, remove, put)
    }

    /// Give items from the hub to the engine, and agree on them.
    async fn take_in(&mut self, bodies: Vec<Body>) {
        if bodies.is_empty() || self.held() {
            return;
        }
        // A fresh look first: what changed here meanwhile is not overwritten.
        if !self.look().await {
            return;
        }
        self.notice();
        let mut items = Vec::new();
        let mut taking = Vec::new();
        for body in bodies {
            // What a fetch brought is the hub's own word.
            if let Some(hub) = &mut self.hub {
                let known = hub.get(&body.key).map_or(0, |head| head.counter);
                if body.counter > known {
                    let head = SharedHead {
                        kind: body.key.0.clone(),
                        name: body.key.1.clone(),
                        counter: body.counter,
                        hash: body.hash.clone(),
                        deleted: body.content.is_none(),
                        by: String::new(),
                        by_id: String::new(),
                        at: Utc::now(),
                    };
                    hub.insert(body.key.clone(), head);
                } else if body.counter < known {
                    continue;
                }
            }
            let Some(stand) = self.stand(&body.key) else { continue };
            let failed_already = self
                .entries
                .get(&body.key)
                .and_then(|entry| entry.failed.as_ref())
                .is_some_and(|failed| failed.counter == body.counter);
            if stand.changed_here || !stand.changed_there || stand.equal || failed_already {
                continue;
            }
            // What it replaces is what was listed here just now.
            let was = self.here(&body.key).ok().flatten().cloned().unwrap_or_default();
            items.push(SharedItem {
                kind: body.key.0.clone(),
                name: body.key.1.clone(),
                content: body.content,
                was: Some(was),
                ..SharedItem::default()
            });
            taking.push((body.key, body.counter));
        }
        if items.is_empty() {
            return;
        }
        let failed = match self.engine.apply(items).await {
            Ok(failed) => failed,
            Err(why) => {
                log(format_args!(
                    "shared: the engine took nothing in ({why}); {} items are tried again",
                    taking.len()
                ));
                self.hold = Some(Instant::now() + self.pace.look);
                return;
            }
        };
        // The base is the hash the engine lists afterwards: its own.
        if !self.look().await {
            return;
        }
        for (key, counter) in taking {
            let Ok(here) = self.here(&key).map(|here| here.cloned()) else { continue };
            let failure = failed.iter().find(|failure| failure.kind == key.0 && failure.name == key.1);
            let named = label(&key);
            if failure.is_some_and(|failure| failure.changed_here) {
                // Changed here meanwhile: no failure. Nothing is agreed on;
                // the change here is noticed and put with the base it had,
                // as when both changed.
                log(format_args!(
                    "shared: {named} changed here while change {counter} came in; both versions are kept"
                ));
                continue;
            }
            let entry = self.entry(&key);
            match failure {
                Some(failure) => {
                    log(format_args!(
                        "shared: {named} (change {counter}) could not be taken in here: {}",
                        failure.why
                    ));
                    // Not as if it had been changed here: the base keeps
                    // its counter and follows what is here now.
                    let before = entry.base.as_ref().map_or(0, |base| base.counter);
                    entry.base = Some(Base { counter: before, hash: here });
                    entry.failed = Some(Failed { counter, why: failure.why.clone() });
                }
                None => {
                    log(format_args!("shared: {named} was taken in (change {counter})"));
                    entry.base = Some(Base { counter, hash: here });
                    entry.failed = None;
                }
            }
            entry.changed = None;
            entry.refused = None;
        }
        self.dirty = true;
        self.notice();
    }

    /// Put what changed here to the hub.
    async fn put(&mut self, keys: Vec<Key>, line: &SharedLine) {
        let wanted: Vec<SharedKey> = keys
            .iter()
            .filter(|key| matches!(self.here(key), Ok(Some(_))))
            .map(|(kind, name)| SharedKey { kind: kind.clone(), name: name.clone() })
            .collect();
        let got = if wanted.is_empty() {
            Vec::new()
        } else {
            match self.engine.get(wanted).await {
                Ok(got) => got,
                Err(why) => {
                    log(format_args!("shared: the engine did not hand out what changed here ({why})"));
                    self.hold = Some(Instant::now() + self.pace.look);
                    return;
                }
            }
        };
        for key in keys {
            let Ok(here) = self.here(&key).map(|here| here.cloned()) else { continue };
            let content = match &here {
                None => None,
                Some(hash) => {
                    let found = got.iter().find(|item| item.kind == key.0 && item.name == key.1);
                    let secret = octet_core::shared::is_secret(&key.0);
                    // Listed, but not handed out, or not what was listed:
                    // no deletion and no guess. It is looked at again. (A
                    // sealed content differs each time: its hash is the
                    // engine's word.)
                    let Some(content) = found
                        .filter(|item| match &item.content {
                            Some(content) if secret => {
                                item.hash.as_ref() == Some(hash) && content.is_object()
                            }
                            Some(content) => octet_core::shared::hash(content) == *hash,
                            None => false,
                        })
                        .and_then(|item| item.content.as_ref())
                    else {
                        self.local = None;
                        continue;
                    };
                    // Sealed with a key Connect does not name now: not put
                    // (it waits for this machine to have that key).
                    if secret && !self.sealed_with_current(content) {
                        continue;
                    }
                    match serde_json::value::to_raw_value(content) {
                        Ok(raw) => Some(raw),
                        Err(_) => continue,
                    }
                }
            };
            let entry = self.entries.get(&key);
            let base = entry.and_then(|entry| entry.base.as_ref()).map(|base| base.counter);
            let at = entry
                .and_then(|entry| entry.changed.as_ref())
                .filter(|changed| changed.hash == here)
                .map_or_else(Utc::now, |changed| changed.at);
            let id = self.id();
            let message = Up::SharedPut {
                id,
                kind: key.0.clone(),
                name: key.1.clone(),
                base,
                hash: here.clone().unwrap_or_default(),
                content,
                at,
            };
            if !line.send(&message) {
                return;
            }
            self.puts.insert(id, Pending { key, hash: here, sent: Instant::now() });
        }
    }

    fn put_done(&mut self, id: u64, counter: u64, outcome: PutOutcome, why: Option<String>) {
        let Some(pending) = self.puts.remove(&id) else { return };
        let named = label(&pending.key);
        let (key, hash) = (pending.key, pending.hash);
        match outcome {
            PutOutcome::Taken | PutOutcome::Won | PutOutcome::Same => {
                // The hub holds what is here.
                if let Some(hub) = &mut self.hub {
                    if counter > 0 && hub.get(&key).is_none_or(|head| head.counter < counter) {
                        hub.insert(
                            key.clone(),
                            SharedHead {
                                kind: key.0.clone(),
                                name: key.1.clone(),
                                counter,
                                hash: hash.clone().unwrap_or_default(),
                                deleted: hash.is_none(),
                                by: String::new(),
                                by_id: String::new(),
                                at: Utc::now(),
                            },
                        );
                    }
                }
                match outcome {
                    PutOutcome::Won => log(format_args!(
                        "shared: {named} was sent (change {counter}); the version it replaced is kept in Connect"
                    )),
                    PutOutcome::Taken => log(format_args!("shared: {named} was sent (change {counter})")),
                    _ => {}
                }
                let entry = self.entry(&key);
                entry.base = (counter > 0 || hash.is_some()).then(|| Base { counter, hash: hash.clone() });
                entry.refused = None;
                if entry.changed.as_ref().is_some_and(|changed| changed.hash == hash) {
                    entry.changed = None;
                }
            }
            PutOutcome::Lost => {
                log(format_args!(
                    "shared: {named} was changed elsewhere too; the other version is used, this computer's is kept in Connect"
                ));
                // The hub's version is still to be taken in here. (When
                // it is not known yet: there is one, with this counter.)
                if let Some(hub) = &mut self.hub {
                    if hub.get(&key).is_none_or(|head| head.counter < counter) {
                        hub.insert(
                            key.clone(),
                            SharedHead {
                                kind: key.0.clone(),
                                name: key.1.clone(),
                                counter,
                                hash: String::new(),
                                deleted: false,
                                by: String::new(),
                                by_id: String::new(),
                                at: Utc::now(),
                            },
                        );
                    }
                }
                let entry = self.entry(&key);
                entry.base = Some(Base { counter: 0, hash: hash.clone() });
                if entry.changed.as_ref().is_some_and(|changed| changed.hash == hash) {
                    entry.changed = None;
                }
            }
            PutOutcome::Refused => {
                let why = why.unwrap_or_else(|| "Connect did not take it.".to_string());
                log(format_args!("shared: {named} was not taken by Connect: {why}"));
                self.entry(&key).refused = Some(Refused { hash, why });
            }
        }
        self.dirty = true;
    }

    /// Whether a sealed content is sealed with Connect's current key.
    fn sealed_with_current(&self, content: &Value) -> bool {
        let current = self.net_key.as_ref().and_then(|hub| hub.current.as_deref());
        current.is_some() && content.get("key").and_then(Value::as_str) == current
    }

    /// Act on what the hub last said about the network key: make it (on
    /// the computer Connect runs on, when there is none), take this
    /// machine's grant, and grant it to the machines that wait for it.
    fn grants(&mut self, line: &SharedLine) {
        let Some(secrets) = self.secrets.clone() else { return };
        let Some(hub) = self.net_key.as_mut().filter(|hub| hub.due) else { return };
        hub.due = false;
        let (current, make, mine, wanting) =
            (hub.current.clone(), hub.make, hub.mine.clone(), hub.wanting.clone());
        let stored = match secrets.keeper.read() {
            Ok(text) => text.and_then(|text| octet_core::shared::NetworkKey::from_text(&text)),
            Err(why) => {
                // Tried again at the next round; never a new key over one
                // that merely could not be read.
                if !std::mem::replace(&mut self.key_trouble, true) {
                    log(format_args!("shared: the key for sharing secrets could not be read here ({why})"));
                }
                if let Some(hub) = &mut self.net_key {
                    hub.due = true;
                }
                return;
            }
        };
        let before = self.have.clone();
        self.have = stored.as_ref().map(|key| key.id.clone());
        let key = match &current {
            None if make => {
                let key = grants::new_key();
                if let Err(why) = secrets.keeper.keep(&key.to_text()) {
                    log(format_args!("shared: a key for sharing secrets could not be kept here ({why})"));
                    if let Some(hub) = &mut self.net_key {
                        hub.due = true;
                    }
                    return;
                }
                log(format_args!("shared: this computer made the key for sharing secrets"));
                self.have = Some(key.id.clone());
                key
            }
            None => return,
            Some(current) => match stored.filter(|stored| stored.id == *current) {
                Some(key) => key,
                None => {
                    let opened =
                        mine.as_deref().and_then(|mine| grants::open(&secrets.device, mine, current));
                    let Some(key) = opened else {
                        // Not granted yet (it comes when a machine that has
                        // it is connected), or a grant that does not open.
                        if mine.is_some() && !std::mem::replace(&mut self.key_trouble, true) {
                            log(format_args!("shared: the key Connect passed on does not open here"));
                        }
                        return;
                    };
                    if let Err(why) = secrets.keeper.keep(&key.to_text()) {
                        log(format_args!(
                            "shared: the key for sharing secrets could not be kept here ({why})"
                        ));
                        if let Some(hub) = &mut self.net_key {
                            hub.due = true;
                        }
                        return;
                    }
                    log(format_args!("shared: this computer has the key for sharing secrets now"));
                    self.have = Some(key.id.clone());
                    key
                }
            },
        };
        self.key_trouble = false;
        if self.have != before {
            self.key_arrived();
        }
        let given: Vec<wire::Grant> =
            wanting.iter().filter_map(|machine| grants::grant(&key, machine)).collect();
        if !given.is_empty() {
            line.send(&Up::Grants { key: key.id.clone(), grants: given });
        }
    }

    /// A key arrived here: what was sealed with it can be opened now, so
    /// the secrets that could not be taken in are tried again, after a
    /// fresh look (their hashes are the new key's).
    fn key_arrived(&mut self) {
        for entry in self.entries.values_mut() {
            if octet_core::shared::is_secret(&entry.kind) && entry.failed.take().is_some() {
                self.dirty = true;
            }
        }
        self.local = None;
    }

    fn save(&mut self) {
        // When the link last looked is written with everything else, and
        // on its own at most once in `keep_look`.
        let look_due = self.looked != self.looked_kept
            && self.kept_at.is_none_or(|at| at.elapsed() >= self.pace.keep_look);
        let dirty = std::mem::take(&mut self.dirty);
        if !dirty && !look_due {
            return;
        }
        self.entries.retain(|_, entry| !entry.is_empty());
        let kept = Kept {
            device: self.device.clone(),
            hub_key: self.hub_key.clone(),
            looked: self.looked,
            items: self.entries.values().cloned().collect(),
        };
        match files::write(&self.file, &kept) {
            Ok(()) => {
                self.looked_kept = self.looked;
                self.kept_at = Some(Instant::now());
            }
            Err(err) => {
                log(format_args!("shared: what was agreed with Connect could not be written down: {err:#}"));
                // Tried again at the next round; the time of a look alone
                // only after `keep_look`.
                self.dirty = dirty;
                if !dirty {
                    self.kept_at = Some(Instant::now());
                }
            }
        }
    }

    fn tell(&mut self, state: &str, why: Option<String>) {
        let mut status = SharedStatus { state: state.to_string(), why, ..SharedStatus::default() };
        if state != OFF && self.secrets.is_some() {
            if let Some(hub) = &self.net_key {
                let has = hub.current.is_some() && hub.current == self.have;
                status.secrets = Some(if has { HAS_KEY } else { WAITING_FOR_KEY }.to_string());
            }
        }
        if state != OFF {
            let note = |key: &Key, why: &str| SharedNote {
                kind: key.0.clone(),
                name: key.1.clone(),
                why: why.to_string(),
            };
            for (key, local) in self.local.iter().flatten() {
                if let Local::Unfit(why) = local {
                    status.unfit.push(note(key, why));
                }
            }
            for (key, entry) in &self.entries {
                let head = self.hub.as_ref().and_then(|hub| hub.get(key));
                if let Some(failed) = &entry.failed {
                    if head.is_none_or(|head| head.counter == failed.counter) {
                        status.failed.push(note(key, &failed.why));
                    }
                }
                if let Some(refused) = &entry.refused {
                    if self.here(key).ok().flatten() == refused.hash.as_ref() {
                        status.refused.push(note(key, &refused.why));
                    }
                }
            }
        }
        if self.said.as_ref() != Some(&status) {
            (self.say)(status.clone());
            self.said = Some(status);
        }
    }
}

/// An item as the hub handed it out. `None`: its content is not JSON.
fn body(item: SharedBody) -> Option<Body> {
    let content = match item.content {
        Some(raw) if !item.deleted => Some(serde_json::from_str::<Value>(raw.get()).ok()?),
        _ => None,
    };
    Some(Body { key: (item.kind, item.name), counter: item.counter, hash: item.hash, content })
}
