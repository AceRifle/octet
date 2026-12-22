//! What travels between a device and the hub, and how.
//!
//! WebSocket text messages, one JSON value each, tagged by name in
//! snake_case like the rest of Octet (`octet_core::proto`). The protocol
//! only grows: a message this build does not know is skipped, never an
//! error.
//!
//! Under the messages is one transport, used by the hub and by the devices
//! alike ([`start`]): a message longer than [`Transport::part`] goes out in
//! pieces and is put together again by the receiver, both sides say `ping`
//! every few seconds, and a side that hears nothing for a while is gone.
//!
//! **Sealed.** Only the greeting's first message each way travels as a
//! WebSocket text message (`hello` or `knock` up, `challenge` down, or a
//! `refused` in its place), with `ping` and `pong` around it. Once a side
//! has the connection's keys ([`Outbox::seal`], [`Inbox::seal`]), everything
//! it sends — messages, pieces, pings and pongs alike — is one binary
//! WebSocket message each: ChaCha20-Poly1305 of the text it would have
//! been, the nonce four zero bytes and the message's number in that
//! direction (8 bytes, big-endian, from 0), no associated data. The
//! numbers are counted on both sides, never sent. Text and binary tell
//! themselves apart, so the switch is safe while pings cross it:
//!
//! - a side sends one plain message at most, and it must be whole; after
//!   [`Outbox::seal`] nothing goes out plain again;
//! - a side takes one plain message at most (besides `ping` and `pong`),
//!   and none at all once a sealed one has arrived, nor a plain piece;
//! - a sealed message that arrives before the keys waits for them (the
//!   greeting's own time limit, and the dead time, still hold);
//! - one that does not open (changed, repeated, out of order, from another
//!   connection, or no text inside) ends the connection at once, and
//!   nothing of it is passed on.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use chrono::{DateTime, Utc};
use futures::stream::{SplitSink, SplitStream};
use futures::{SinkExt, StreamExt};
pub use octet_core::proto::SharedKey;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

/// The number of this protocol. Both sides must have the same. 2: the
/// sealed connection (1, never released, travelled readable after the
/// greeting).
pub const PROTOCOL: u32 = 2;

/// How a device is connected: as the computer that runs threads (its
/// link), or as a window onto other computers.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Machine,
    Window,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Machine => "machine",
            Kind::Window => "window",
        }
    }
}

/// What a device may do (plan §7.4).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Rights {
    /// The same as sitting at that computer.
    Everything,
    /// Reading only.
    Look,
}

/// A computer that runs threads, as everyone is told about it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Machine {
    pub id: String,
    pub name: String,
    pub online: bool,
    /// Its Octet version and what its engine can do, as it said when it
    /// arrived. Empty while it has not been seen since the hub started.
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub last_seen: Option<DateTime<Utc>>,
    /// Connect holds a copy of its conversations, which can be read while
    /// the machine itself cannot answer (it is off, or `closed`).
    #[serde(default)]
    pub copy: bool,
    /// It is connected but set to *only keep a copy*: an `open` to it is
    /// answered from Connect's copy.
    #[serde(default)]
    pub closed: bool,
}

/// A device that may come in, as the hub lists them.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub machine: bool,
    pub rights: Rights,
    pub added: DateTime<Utc>,
    #[serde(default)]
    pub last_seen: Option<DateTime<Utc>>,
    #[serde(default)]
    pub online: bool,
    /// True for the computer the hub itself runs on. It cannot be removed.
    #[serde(default)]
    pub hub: bool,
    /// It waits to be let in (or, `already_in`, to be let do more than it
    /// may). None from a hub of before approval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<DeviceWaiting>,
}

/// What a device that waits to be let in asked for, as the list of
/// devices shows it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DeviceWaiting {
    /// The code both sides show (`K7QM-2XFD`).
    pub code: String,
    /// When it asked; ten minutes later it is refused by itself.
    pub since: DateTime<Utc>,
    /// What it may do once it is let in.
    pub rights: Rights,
    /// It is in already, and asks to do more than it may.
    #[serde(default, skip_serializing_if = "is_false")]
    pub already_in: bool,
}

/// A device that waits to be let in, as a device that may do everything
/// is told about it (`asking`) and the hub's own line lists it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Asking {
    pub device: String,
    pub name: String,
    /// It runs threads for the others.
    #[serde(default)]
    pub machine: bool,
    /// What it may do once it is let in.
    pub rights: Rights,
    /// The code the device shows: the person checks the two agree.
    pub code: String,
    pub since: DateTime<Utc>,
    /// It is in already, and asks to do more than it may (it joined again
    /// with a link for a device that may do everything).
    #[serde(default, skip_serializing_if = "is_false")]
    pub already_in: bool,
}

/// The tries Connect refused: failed tries (a pairing link or a key that
/// did not fit, a device it does not know) and greetings it did not take
/// (too many, or from an address that is paused).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Tries {
    /// How many in the last 24 hours (counted by the hour).
    pub day: u64,
    /// When the last one was, and where from (an IP address).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

/// Who the hub says a device is.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct You {
    pub device: String,
    pub name: String,
    pub rights: Rights,
}

/// What a device may ask the hub. Most of it only a device that may do
/// everything; the phone app (`app`, `app_piece`) any device that may come
/// in.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Ask {
    Devices,
    /// By id or by name.
    RemoveDevice {
        device: String,
    },
    Pair {
        #[serde(default)]
        look: bool,
    },
    /// What the machines have in common: every item's head, and the
    /// versions that were kept beside one (without their contents).
    Shared,
    /// Make a kept version (by its `id`) the item's content. What it
    /// replaces is not kept again.
    SharedUse {
        id: String,
    },
    /// Throw a kept version away.
    SharedDrop {
        id: String,
    },
    /// The network key as Connect knows it: its id, and every machine
    /// that may get it. Only from a machine device that may do everything.
    Keys,
    /// A new network key (`octet connect new-key`): from a machine device
    /// that holds a grant for the current one, with a grant for every
    /// machine that may get it. Connect forgets every grant of the key
    /// before.
    NewKey {
        key: String,
        #[serde(default)]
        grants: Vec<Grant>,
    },
    /// Which version of the phone app Connect keeps for the phones
    /// ([`crate::app`]). From any device (also one that may only look: a
    /// phone that may only look still has to be updated), and only of a hub
    /// whose `welcome` lists [`APP`]. Answered with [`Answer::App`].
    App,
    /// A piece of the phone app Connect keeps: of that `version`, from byte
    /// `offset`, at most [`crate::app::PIECE`] bytes. Answered with
    /// [`Answer::AppPiece`]; another version or an offset outside the file
    /// is refused with a sentence.
    AppPiece {
        version: String,
        offset: u64,
    },
    /// Let in a device that waits (by id or by name). From a device that
    /// may do everything and is itself let in. Answered `done`.
    LetIn {
        device: String,
    },
    /// Refuse a device that waits (by id or by name): a new one is
    /// removed, one that asked for more rights keeps what it has.
    Refuse {
        device: String,
    },
    /// The tries Connect refused (for a device that may do everything).
    /// Answered with [`Answer::Tries`].
    Tries,
}

/// The hub's answer to an [`Ask`].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Devices(Vec<Device>),
    Done,
    Pairing {
        link: String,
        expires: DateTime<Utc>,
    },
    Shared(SharedOverview),
    Keys {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        current: Option<String>,
        /// Every machine that may do everything, whether it holds a grant
        /// for the current key or not.
        #[serde(default)]
        machines: Vec<KeyMachine>,
    },
    /// The phone app Connect keeps; none while it keeps none.
    App(Option<crate::app::AppRecord>),
    /// A piece of it: `data` in base64, `last` when it ends the file.
    AppPiece {
        data: String,
        #[serde(default)]
        last: bool,
    },
    Tries(Tries),
}

/// A machine that may get the network key, with its public half (text).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct KeyMachine {
    pub device: String,
    pub name: String,
    pub public_key: String,
    /// It holds a grant for the current key.
    #[serde(default, skip_serializing_if = "is_false")]
    pub granted: bool,
}

/// The network key sealed to one machine's public half
/// ([`crate::keys::seal_to`]): only that machine can open it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Grant {
    pub device: String,
    pub sealed: String,
}

/// The longest sealed grant Connect keeps (characters).
pub const GRANT_CHARS: usize = 1024;

/// What a hub can do beyond passing channels, as it says in its `welcome`:
/// it keeps a copy of every machine's conversations.
pub const MIRROR: &str = "mirror";

/// What a hub can do beyond passing channels, as it says in its `welcome`:
/// it holds the set the machines have in common.
pub const SHARED: &str = "shared";

/// What a hub can do beyond passing channels, as it says in its `welcome`:
/// it passes the network key between the machines, sealed to each
/// (`grants`), and never has it itself.
pub const GRANTS: &str = "grants";

/// What a hub can do beyond passing channels, as it says in its `welcome`:
/// it keeps the newest phone app for the phones (`app`, `app_piece`).
pub const APP: &str = "app";

/// What a hub can do beyond passing channels, as it says in its `welcome`:
/// it passes the machines' alerts to the windows that ask (`alert`), and
/// takes `quiet` connections.
pub const ALERTS: &str = "alerts";

/// The most one shared item's content may be (bytes of JSON).
pub const SHARED_BYTES: usize = 2 * 1024 * 1024;
/// The longest kind and the longest name of a shared item (bytes).
pub const SHARED_KIND: usize = 64;
pub const SHARED_NAME: usize = 512;

/// A shared item as the hub knows it, without its content.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SharedHead {
    pub kind: String,
    pub name: String,
    /// One more with every change the hub takes. Starts at 1.
    pub counter: u64,
    /// The hash of the content as the machine that changed it said it.
    /// Empty for a deleted item.
    #[serde(default)]
    pub hash: String,
    /// The item was deleted. Its counter is kept for good.
    #[serde(default)]
    pub deleted: bool,
    /// Who changed it last: the device's name, as the hub knows it.
    #[serde(default)]
    pub by: String,
    #[serde(default)]
    pub by_id: String,
    /// When the machine says it was changed (never later than the hub's
    /// own clock at the time).
    pub at: DateTime<Utc>,
}

/// A shared item with its content, as the hub hands it out. An item the
/// hub does not have comes as deleted with counter 0.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SharedBody {
    pub kind: String,
    pub name: String,
    pub counter: u64,
    #[serde(default)]
    pub hash: String,
    #[serde(default)]
    pub deleted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Box<RawValue>>,
}

/// A version that lost against another and is kept beside it until the
/// person uses it or drops it. Without its content.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SharedKept {
    /// What `shared_use` and `shared_drop` name it by.
    pub id: String,
    pub kind: String,
    pub name: String,
    #[serde(default)]
    pub hash: String,
    /// Whose version it is, and when that device changed it.
    pub by: String,
    pub at: DateTime<Utc>,
    /// Whose change it lost to.
    pub lost_to: String,
    /// What it lost to was a deletion.
    #[serde(default)]
    pub lost_to_deletion: bool,
    /// It lost because its computer met the others for the first time
    /// (its change came without a base: a newcomer never overrides), not
    /// because the other change was later. Set by the hub; none for a
    /// version kept by a hub from before this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newcomer: Option<bool>,
}

/// The shared set at a glance.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct SharedOverview {
    /// Every item, deleted ones included.
    pub heads: Vec<SharedHead>,
    /// The kept versions, oldest first.
    pub kept: Vec<SharedKept>,
}

/// What became of a `shared_put`.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PutOutcome {
    /// It is the item now.
    Taken,
    /// The hub holds the same already: nothing was changed or kept.
    Same,
    /// The hub's version stays; what was put is kept beside it.
    Lost,
    /// It is the item now; the hub's former content is kept beside it.
    Won,
    /// Not taken at all; `why` says it in a sentence.
    Refused,
}

/// The most events one `mirror_events` carries.
pub const MIRROR_EVENTS: usize = 256;
/// The most text (bytes of JSON) the events of one `mirror_events` are
/// together. One event that is longer than this travels alone.
pub const MIRROR_BYTES: usize = 1024 * 1024;

/// A thread id or a device id as the mirror takes it: it becomes the name
/// of a folder, so letters, digits, `-` and `_` only, and not endless.
pub fn plain_id(id: &str) -> bool {
    (1..=128).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// One thread of a machine, for the hub's copy: its id and its summary
/// (the engine's `ThreadSnapshot`, as JSON).
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct MirrorThread {
    pub id: String,
    pub snapshot: Box<RawValue>,
}

/// From a device to the hub.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Up {
    /// A known device arrives.
    Hello {
        kind: Kind,
        device: String,
        version: String,
        protocol: u32,
        #[serde(default)]
        capabilities: Vec<String>,
        nonce: String,
        /// From a machine: it is set to *only keep a copy* as it arrives
        /// (see [`Up::MirrorOnly`]).
        #[serde(default, skip_serializing_if = "is_false")]
        mirror_only: bool,
        /// The device's fresh X25519 public key for this connection
        /// (base64url, 32 bytes). A `hello` without one is refused, plain.
        #[serde(default)]
        seal: String,
        /// From a window: it wants the machines' alerts on this connection
        /// ([`Down::Alert`]). Absent: it does not.
        #[serde(default, skip_serializing_if = "is_false")]
        alerts: bool,
        /// From a window: a quiet connection. Both sides then ping every
        /// [`Transport::quiet_ping`] and give up after
        /// [`Transport::quiet_dead`] of silence (a phone in the
        /// background, whose radio a ping every few seconds keeps awake).
        #[serde(default, skip_serializing_if = "is_false")]
        quiet: bool,
    },
    /// A new device arrives with a pairing link.
    Knock {
        nonce: String,
        /// As in `hello`.
        #[serde(default)]
        seal: String,
    },
    Proof {
        signature: String,
    },
    Join {
        code: String,
        name: String,
        public_key: String,
        #[serde(default)]
        machine: bool,
        version: String,
        protocol: u32,
        signature: String,
    },
    /// A window asks for a machine.
    Open {
        channel: u32,
        machine: String,
    },
    /// A machine's link took an `open`: `welcome` is its engine's `Welcome`.
    Opened {
        channel: u32,
        welcome: serde_json::Value,
    },
    /// A machine's link did not take an `open`.
    Refused {
        channel: u32,
        why: String,
    },
    Frame {
        channel: u32,
        frame: Box<RawValue>,
    },
    Close {
        channel: u32,
    },
    Closed {
        channel: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        why: Option<String>,
    },
    Ask {
        id: u64,
        what: Ask,
    },
    // The mirror: from a connection that arrived as a machine only, and
    // always about that machine's own threads (the hub takes the machine
    // from the connection, never from a message). Sent only to a hub whose
    // `welcome` lists [`MIRROR`].
    /// Every thread this machine has. The hub answers `mirror_have` and
    /// drops its copies of threads of this machine that are not listed.
    MirrorThreads {
        threads: Vec<MirrorThread>,
    },
    /// Stored events as they stand in the thread's `events.jsonl`, in
    /// order. `after` is the number just before the first one. Answered
    /// with `mirror_ack`, or with `mirror_have` when it was not taken.
    MirrorEvents {
        thread: String,
        after: u64,
        events: Vec<Box<RawValue>>,
    },
    /// A thread is new, or its summary changed.
    MirrorThread {
        id: String,
        snapshot: Box<RawValue>,
    },
    /// Drop the hub's copy of this thread's events (it is then sent whole).
    MirrorReset {
        thread: String,
    },
    /// From a machine, whenever its switch changes: `on` when it is set to
    /// *only keep a copy* (it lets no other device in). While it is on the
    /// hub passes no `open` to this machine and answers from its copy. A
    /// link from before this message says nothing, and refuses each `open`
    /// itself.
    MirrorOnly {
        on: bool,
    },
    // The shared set: from a connection that arrived as a machine, of a
    // device that may do everything. From anything else these are
    // ignored. Sent only to a hub whose `welcome` lists [`SHARED`].
    /// Every item the hub holds. Answered with `shared_heads` (`whole`).
    SharedList {},
    /// The contents of these items. Answered with `shared_items`.
    SharedGet {
        id: u64,
        #[serde(default)]
        keys: Vec<SharedKey>,
    },
    /// This machine changed an item (`content`) or deleted it (none).
    /// `base` is the hub's counter this machine last agreed on; none when
    /// it never met this item. `hash` is the content's, `at` when the
    /// machine noticed the change. Answered with `shared_put_done`.
    SharedPut {
        id: u64,
        kind: String,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base: Option<u64>,
        #[serde(default)]
        hash: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        content: Option<Box<RawValue>>,
        at: DateTime<Utc>,
    },
    /// Grants of the network key `key`, for machines that have none yet.
    /// From a machine connection of a device that may do everything (and
    /// only to a hub whose `welcome` lists [`GRANTS`]). When Connect has no
    /// key yet it takes these only from the computer it runs on, and the
    /// key becomes Connect's current one.
    Grants {
        key: String,
        #[serde(default)]
        grants: Vec<Grant>,
    },
    /// From a machine's link: its engine just said `alert` (a thread
    /// finished, needs an answer, ran out of usage). The hub passes it to
    /// every window that asked for alerts, never back to this machine, and
    /// keeps nothing of it. From anything but a `machine` connection it is
    /// ignored. Sent only to a hub whose `welcome` lists [`ALERTS`].
    Alert {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread: Option<String>,
        title: String,
        text: String,
    },
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// From the hub to a device.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Down {
    /// The last plain message of the hub: its number, its fresh X25519
    /// public key for this connection, and its signature over both sides'
    /// numbers and keys ([`crate::keys::hub_text`]). Everything after it is
    /// sealed.
    Challenge {
        nonce: String,
        #[serde(default)]
        seal: String,
        signature: String,
    },
    Welcome {
        hub_version: String,
        you: You,
        machines: Vec<Machine>,
        /// What this hub can do beyond passing channels ([`MIRROR`]). An
        /// older hub says nothing here.
        #[serde(default)]
        capabilities: Vec<String>,
        /// Whether new devices have to be let in after their pairing link
        /// (`hub.json`'s `approval`, always while `public`). Absent from a
        /// hub of before: not known. Said again with [`Down::Gate`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        approval: Option<bool>,
        /// Whether Connect's address is reachable from the whole internet.
        /// Absent from a hub of before: not known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        public: Option<bool>,
    },
    /// Without a channel: the device may not come in. With one: an `open`
    /// was not taken.
    Refused {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        channel: Option<u32>,
        why: String,
    },
    Joined {
        device: String,
        name: String,
        rights: Rights,
        hub_name: String,
        /// It has to wait to be let in (or, for a device that is in
        /// already, for the rights it asked for): the code the hub shows
        /// beside it. The device makes it itself too, and they must agree.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        waiting: Option<String>,
    },
    /// To a machine's link: this device wants a connection to your engine.
    Open {
        channel: u32,
        device: String,
        name: String,
        rights: Rights,
    },
    Opened {
        channel: u32,
        welcome: serde_json::Value,
    },
    Frame {
        channel: u32,
        frame: Box<RawValue>,
    },
    Close {
        channel: u32,
    },
    Closed {
        channel: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        why: Option<String>,
    },
    Machines {
        machines: Vec<Machine>,
    },
    Removed {},
    Answer {
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ok: Option<Answer>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        err: Option<String>,
    },
    /// To a machine: the last number the hub holds of each of these
    /// threads (0: nothing). The answer to `mirror_threads`, and to a
    /// `mirror_events` that was not taken.
    MirrorHave {
        threads: BTreeMap<String, u64>,
    },
    /// To a machine: this thread's events are stored up to here.
    MirrorAck {
        thread: String,
        seq: u64,
    },
    /// To a machine that may do everything: items of the shared set as
    /// they are now. `whole`: these are all there are (the answer to
    /// `shared_list`); otherwise the ones that just changed.
    SharedHeads {
        heads: Vec<SharedHead>,
        #[serde(default, skip_serializing_if = "is_false")]
        whole: bool,
    },
    /// The answer to `shared_get`.
    SharedItems {
        id: u64,
        items: Vec<SharedBody>,
    },
    /// The answer to `shared_put`: the item's counter now, and what became
    /// of what was put.
    SharedPutDone {
        id: u64,
        counter: u64,
        outcome: PutOutcome,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        why: Option<String>,
    },
    /// To a machine connection of a device that may do everything: the
    /// network key as Connect knows it. Sent as it arrives and whenever
    /// that changes. `current`: the key's id, none while there is none;
    /// `make`: there is none and this is the computer Connect runs on, so
    /// it is to make one; `mine`: the key sealed to this device, when
    /// there is a grant for it; `wanting`: the machines that have no grant
    /// for the current key yet (all of them when there is no key).
    Grants {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        current: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        make: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mine: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        wanting: Vec<KeyMachine>,
    },
    /// In place of `welcome`, to a device that has not been let in yet:
    /// the code it is to be let in by. The connection stays open and does
    /// nothing else until `let_in` or `refused`.
    Waiting {
        code: String,
    },
    /// The device was let in (or given the rights it asked for): the hub
    /// closes this connection, and the device arrives again at once.
    LetIn {},
    /// To a device that may do everything (and is let in): the devices that
    /// wait to be let in. Right after `welcome` when there are any, and
    /// whenever that changes (also to none).
    Asking {
        devices: Vec<Asking>,
    },
    /// To every device that is let in, whenever `approval` or `public`
    /// changes while it is connected (as they are in `welcome`).
    Gate {
        approval: bool,
        public: bool,
    },
    /// To a window that asked for alerts (`hello`'s `alerts`): a machine's
    /// engine said `alert`. `machine` is its device id, `name` what it is
    /// called in the Connect at this moment. Never to the machine itself,
    /// never to a device that waits to be let in; the hub keeps none.
    Alert {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        machine: String,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread: Option<String>,
        title: String,
        text: String,
    },
}

/// The transport's own messages. They never reach whoever uses it.
#[derive(Serialize, Deserialize, Debug)]
#[serde(rename_all = "snake_case")]
enum Low {
    Part { id: u64, index: u32, last: bool, text: String },
    Ping {},
    Pong {},
}

// ───────────────────────── the transport ─────────────────────────

/// The times and sizes of a connection. The same on both sides.
#[derive(Clone, Debug)]
pub struct Transport {
    /// How often `ping` is said.
    pub ping: Duration,
    /// Hearing nothing for this long means the connection is dead.
    pub dead: Duration,
    /// A message longer than this (bytes of JSON) goes out in pieces.
    pub part: usize,
    /// The longest message that is put together again; more ends the
    /// connection.
    pub largest: usize,
    /// How far a connection may fall behind in what it is being sent
    /// before it is closed.
    pub behind: usize,
    /// `ping` and `dead` of a quiet connection (a window that said `quiet`
    /// in its `hello`): from the moment [`Outbox::quiet`] is called, on
    /// both sides.
    pub quiet_ping: Duration,
    pub quiet_dead: Duration,
}

impl Default for Transport {
    fn default() -> Self {
        Self {
            ping: Duration::from_secs(5),
            dead: Duration::from_secs(15),
            part: 256 * 1024,
            largest: 64 * 1024 * 1024,
            behind: 32 * 1024 * 1024,
            quiet_ping: Duration::from_secs(45),
            quiet_dead: Duration::from_secs(120),
        }
    }
}

/// How often a connection pings and how long a silence it takes, as they
/// are now (they change once when a connection becomes quiet).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pace {
    ping: Duration,
    dead: Duration,
}

const RUNNING: u8 = 0;
/// We said goodbye and only wait for the other side to hang up.
const LEAVING: u8 = 1;
const OVER: u8 = 2;

/// How long a side that said goodbye waits for the other to hang up, so
/// that what it said last is not lost with the connection.
const GOODBYE: Duration = Duration::from_secs(2);

enum Out {
    Text(String),
    Ping,
    /// From here on everything is sealed with this.
    Seal(Box<Sealer>),
    Close,
}

/// The nonce of the message numbered `number`: four zero bytes, then the
/// number as 8 bytes big-endian.
fn nonce_of(number: u64) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[4..].copy_from_slice(&number.to_be_bytes());
    nonce
}

/// Seals what one side sends, one message after the other. Its key is
/// wiped when it goes, and it cannot be printed.
pub(crate) struct Sealer {
    cipher: ChaCha20Poly1305,
    next: u64,
}

impl Sealer {
    pub(crate) fn new(key: &[u8; 32]) -> Self {
        Self { cipher: ChaCha20Poly1305::new(Key::from_slice(key)), next: 0 }
    }

    /// The next message, sealed. `None` once the numbers have run out.
    pub(crate) fn seal(&mut self, plain: &[u8]) -> Option<Vec<u8>> {
        let nonce = nonce_of(self.next);
        self.next = self.next.checked_add(1)?;
        self.cipher.encrypt(Nonce::from_slice(&nonce), plain).ok()
    }
}

/// Opens what the other side sends, in the order it was sealed. Its key is
/// wiped when it goes, and it cannot be printed.
pub(crate) struct Opener {
    cipher: ChaCha20Poly1305,
    next: u64,
}

impl Opener {
    pub(crate) fn new(key: &[u8; 32]) -> Self {
        Self { cipher: ChaCha20Poly1305::new(Key::from_slice(key)), next: 0 }
    }

    /// The next message, opened. `None` when it is not the next message
    /// sealed with this key: changed, repeated, out of order, or another's.
    pub(crate) fn open(&mut self, sealed: &[u8]) -> Option<Vec<u8>> {
        let plain = self.cipher.decrypt(Nonce::from_slice(&nonce_of(self.next)), sealed).ok()?;
        self.next = self.next.checked_add(1)?;
        Some(plain)
    }
}

struct Shared {
    /// Bytes handed over and not yet written to the connection.
    queued: AtomicUsize,
    behind: usize,
    state: watch::Sender<u8>,
    /// Counts everything that arrives, pings included.
    heard: AtomicU64,
    /// The times the writer and the reader go by now.
    pace: watch::Sender<Pace>,
    /// What [`Outbox::quiet`] switches to.
    quiet: Pace,
}

/// The sending half of a connection. Sending never waits: what is handed
/// over is queued, and a connection that falls too far behind is closed.
#[derive(Clone)]
pub struct Outbox {
    tx: mpsc::UnboundedSender<Out>,
    shared: Arc<Shared>,
}

impl Outbox {
    /// Queue one JSON text. False when the connection is over (or was
    /// just closed for being too far behind).
    pub fn send_text(&self, text: String) -> bool {
        if *self.shared.state.borrow() != RUNNING {
            return false;
        }
        let size = text.len();
        let before = self.shared.queued.fetch_add(size, Ordering::SeqCst);
        if before > 0 && before + size > self.shared.behind {
            self.cut();
            return false;
        }
        self.tx.send(Out::Text(text)).is_ok()
    }

    pub fn send<T: Serialize>(&self, message: &T) -> bool {
        match serde_json::to_string(message) {
            Ok(text) => self.send_text(text),
            Err(_) => false,
        }
    }

    /// Say `ping` now rather than at the next turn.
    pub fn ping(&self) {
        let _ = self.tx.send(Out::Ping);
    }

    /// From now on this connection is quiet: it pings every
    /// [`Transport::quiet_ping`] and is dead after [`Transport::quiet_dead`]
    /// of silence (counted from what arrived last).
    pub fn quiet(&self) {
        self.shared.pace.send_replace(self.shared.quiet);
    }

    /// Seal everything handed over after this (pings and pongs too). What
    /// was handed over before still goes out as it was: the greeting's
    /// plain message.
    pub(crate) fn seal(&self, sealer: Sealer) {
        let _ = self.tx.send(Out::Seal(Box::new(sealer)));
    }

    /// End the connection once what is queued has been sent.
    pub fn close(&self) {
        let _ = self.tx.send(Out::Close);
    }

    /// End the connection at once; what is queued is dropped.
    pub fn cut(&self) {
        self.shared.state.send_replace(OVER);
    }

    pub fn is_open(&self) -> bool {
        *self.shared.state.borrow() == RUNNING
    }

    /// How many messages (pings included) have arrived so far.
    pub fn heard(&self) -> u64 {
        self.shared.heard.load(Ordering::SeqCst)
    }

    /// Bytes queued and not yet written.
    pub fn behind(&self) -> usize {
        self.shared.queued.load(Ordering::SeqCst)
    }
}

/// The receiving half: whole messages, in order. `None` when the
/// connection is over.
pub struct Inbox {
    rx: mpsc::Receiver<String>,
    /// Where the key for opening goes; taken by [`Inbox::seal`].
    keys: Option<oneshot::Sender<Opener>>,
}

impl Inbox {
    pub async fn next(&mut self) -> Option<String> {
        self.rx.recv().await
    }

    /// The key for opening what the other side seals. A sealed message
    /// that arrived before it waits for it.
    pub(crate) fn seal(&mut self, opener: Opener) {
        if let Some(keys) = self.keys.take() {
            let _ = keys.send(opener);
        }
    }

    /// The next message this build knows; others are skipped.
    pub async fn next_known<T: serde::de::DeserializeOwned>(&mut self) -> Option<T> {
        loop {
            let text = self.next().await?;
            if let Ok(message) = serde_json::from_str(&text) {
                return Some(message);
            }
        }
    }
}

/// What a WebSocket of ours accepts in one message (a piece with its
/// wrapping, or a whole message from something that does not cut).
pub(crate) fn socket_config() -> WebSocketConfig {
    WebSocketConfig::default().max_message_size(Some(16 * 1024 * 1024)).max_frame_size(Some(16 * 1024 * 1024))
}

/// Run a connection: two tasks own the WebSocket until it ends. It ends
/// when the other side goes or falls silent, when [`Outbox::close`] or
/// [`Outbox::cut`] is called, or when every `Outbox` is dropped. It starts
/// plain, for the greeting only; [`Outbox::seal`] and [`Inbox::seal`]
/// hand it the keys.
pub(crate) fn start<S>(socket: WebSocketStream<S>, transport: &Transport) -> (Outbox, Inbox)
where
    S: AsyncRead + AsyncWrite + Send + Unpin + 'static,
{
    let (sink, stream) = socket.split();
    let (state, _) = watch::channel(RUNNING);
    let (pace, _) = watch::channel(Pace { ping: transport.ping, dead: transport.dead });
    let shared = Arc::new(Shared {
        queued: AtomicUsize::new(0),
        behind: transport.behind,
        state,
        heard: AtomicU64::new(0),
        pace,
        quiet: Pace { ping: transport.quiet_ping, dead: transport.quiet_dead },
    });
    let (out_tx, out_rx) = mpsc::unbounded_channel();
    let (pong_tx, pong_rx) = mpsc::unbounded_channel();
    let (in_tx, in_rx) = mpsc::channel(64);
    let (keys_tx, keys_rx) = oneshot::channel();
    tokio::spawn(write(sink, out_rx, pong_rx, shared.clone(), transport.clone()));
    tokio::spawn(read(stream, in_tx, pong_tx, keys_rx, shared.clone(), transport.clone()));
    (Outbox { tx: out_tx, shared }, Inbox { rx: in_rx, keys: Some(keys_tx) })
}

async fn until(state: &mut watch::Receiver<u8>, wanted: u8) {
    // An error means nobody can change it any more: the connection is over.
    let _ = state.wait_for(|now| *now >= wanted).await;
}

/// A long message on its way out, piece by piece.
struct Cutting {
    id: u64,
    text: String,
    at: usize,
    index: u32,
}

impl Cutting {
    fn next(&mut self, size: usize) -> (String, usize, bool) {
        let mut end = (self.at + size.max(1)).min(self.text.len());
        while !self.text.is_char_boundary(end) {
            end += 1;
        }
        let piece = &self.text[self.at..end];
        let last = end == self.text.len();
        let low = Low::Part { id: self.id, index: self.index, last, text: piece.to_string() };
        let written = piece.len();
        self.at = end;
        self.index += 1;
        (serde_json::to_string(&low).unwrap_or_default(), written, last)
    }
}

async fn write<S>(
    mut sink: SplitSink<WebSocketStream<S>, Message>,
    mut out: mpsc::UnboundedReceiver<Out>,
    mut pongs: mpsc::UnboundedReceiver<()>,
    shared: Arc<Shared>,
    transport: Transport,
) where
    S: AsyncRead + AsyncWrite + Unpin,
{
    const PING: &str = r#"{"ping":{}}"#;
    const PONG: &str = r#"{"pong":{}}"#;
    let mut state = shared.state.subscribe();
    let mut pace = shared.pace.subscribe();
    let every = |each: Duration| {
        let mut ping = tokio::time::interval_at(Instant::now() + each, each);
        ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ping
    };
    let mut ping = every(pace.borrow_and_update().ping);
    let mut cutting: Option<Cutting> = None;
    let mut parts: u64 = 0;
    let mut pongs_open = true;
    // None until the keys are handed over: until then only the greeting's
    // one message (and pings and pongs) go out, plain.
    let mut sealer: Option<Sealer> = None;
    let mut said_plain = false;
    // What `end` means: Some(true) = say goodbye first, Some(false) = just stop.
    let goodbye = loop {
        // (text, bytes this takes off the queue)
        let (text, released): (String, usize) = if let Some(long) = cutting.as_mut() {
            // Between two pieces a ping or pong that is due goes first, so
            // a long message never looks like silence.
            tokio::select! {
                biased;
                _ = until(&mut state, LEAVING) => break false,
                Ok(()) = pace.changed() => {
                    ping = every(pace.borrow_and_update().ping);
                    continue;
                }
                _ = ping.tick() => (PING.to_string(), 0),
                Some(()) = pongs.recv(), if pongs_open => (PONG.to_string(), 0),
                _ = std::future::ready(()) => {
                    let (text, written, last) = long.next(transport.part);
                    if last {
                        cutting = None;
                    }
                    (text, written)
                }
            }
        } else {
            tokio::select! {
                biased;
                _ = until(&mut state, LEAVING) => break false,
                Ok(()) = pace.changed() => {
                    ping = every(pace.borrow_and_update().ping);
                    continue;
                }
                _ = ping.tick() => (PING.to_string(), 0),
                pong = pongs.recv(), if pongs_open => match pong {
                    Some(()) => (PONG.to_string(), 0),
                    None => {
                        pongs_open = false;
                        continue;
                    }
                },
                next = out.recv() => match next {
                    // Before the keys: one message, whole. Anything more
                    // would go out readable, so the connection ends instead.
                    Some(Out::Text(text)) if sealer.is_none() => {
                        if said_plain || text.len() > transport.part {
                            break false;
                        }
                        said_plain = true;
                        let size = text.len();
                        (text, size)
                    }
                    Some(Out::Seal(next)) => {
                        if sealer.is_some() {
                            break false;
                        }
                        sealer = Some(*next);
                        continue;
                    }
                    Some(Out::Text(text)) if text.len() > transport.part => {
                        parts += 1;
                        cutting = Some(Cutting { id: parts, text, at: 0, index: 0 });
                        continue;
                    }
                    Some(Out::Text(text)) => {
                        let size = text.len();
                        (text, size)
                    }
                    Some(Out::Ping) => (PING.to_string(), 0),
                    // Asked to close, or nobody holds the sending half any more.
                    Some(Out::Close) | None => break true,
                },
            }
        };
        let message = match sealer.as_mut() {
            Some(sealer) => match sealer.seal(text.as_bytes()) {
                Some(sealed) => Message::binary(sealed),
                None => break false,
            },
            None => Message::text(text),
        };
        let sent = tokio::select! {
            biased;
            _ = until(&mut state, LEAVING) => break false,
            sent = sink.send(message) => sent,
        };
        shared.queued.fetch_sub(released, Ordering::SeqCst);
        if sent.is_err() {
            break false;
        }
    };
    if goodbye {
        let said = tokio::time::timeout(GOODBYE, sink.send(Message::Close(None))).await;
        if matches!(said, Ok(Ok(()))) {
            // The reader waits for the other side to hang up.
            shared.state.send_if_modified(|now| {
                let change = *now == RUNNING;
                if change {
                    *now = LEAVING;
                }
                change
            });
            return;
        }
    }
    shared.state.send_replace(OVER);
}

/// Puts pieces together again. Pieces of several messages may be under
/// way at once.
pub(crate) struct Assembler {
    largest: usize,
    held: usize,
    pieces: HashMap<u64, (u32, String)>,
}

/// More messages under way at once than anything of ours ever sends.
const MOST_AT_ONCE: usize = 64;

impl Assembler {
    pub(crate) fn new(largest: usize) -> Self {
        Self { largest, held: 0, pieces: HashMap::new() }
    }

    /// `Ok(Some(whole))` with the last piece; `Err` when the connection
    /// must end (too much, or pieces out of order).
    pub(crate) fn take(&mut self, id: u64, index: u32, last: bool, text: &str) -> Result<Option<String>, ()> {
        if self.held + text.len() > self.largest {
            return Err(());
        }
        if index == 0 {
            if self.pieces.len() >= MOST_AT_ONCE || self.pieces.contains_key(&id) {
                return Err(());
            }
            self.pieces.insert(id, (0, String::new()));
        }
        let Some((next, whole)) = self.pieces.get_mut(&id) else { return Err(()) };
        if *next != index {
            return Err(());
        }
        *next += 1;
        whole.push_str(text);
        self.held += text.len();
        if !last {
            return Ok(None);
        }
        let (_, whole) = self.pieces.remove(&id).ok_or(())?;
        self.held -= whole.len();
        Ok(Some(whole))
    }
}

async fn read<S>(
    mut stream: SplitStream<WebSocketStream<S>>,
    inbox: mpsc::Sender<String>,
    pongs: mpsc::UnboundedSender<()>,
    keys: oneshot::Receiver<Opener>,
    shared: Arc<Shared>,
    transport: Transport,
) where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut state = shared.state.subscribe();
    let mut assembler = Assembler::new(transport.largest);
    let mut pace = shared.pace.subscribe();
    let mut dead = pace.borrow_and_update().dead;
    // When something last arrived: the silence is counted from there.
    let mut last = Instant::now();
    let mut deadline = last + dead;
    let mut leaving = false;
    let mut deaf = false;
    // The key for opening, once it is handed over.
    let mut keys = Some(keys);
    let mut opener: Option<Opener> = None;
    // The one plain message was taken; a sealed one has arrived.
    let mut took_plain = false;
    let mut sealed_seen = false;
    loop {
        let message = tokio::select! {
            biased;
            _ = until(&mut state, if leaving { OVER } else { LEAVING }) => {
                if *state.borrow() >= OVER {
                    break;
                }
                leaving = true;
                deadline = Instant::now() + GOODBYE.min(dead);
                continue;
            }
            Ok(()) = pace.changed() => {
                dead = pace.borrow_and_update().dead;
                if !leaving {
                    deadline = last + dead;
                }
                continue;
            }
            _ = tokio::time::sleep_until(deadline) => break,
            message = stream.next() => message,
        };
        let (text, sealed) = match message {
            Some(Ok(Message::Text(text))) => (text.as_str().to_string(), false),
            Some(Ok(Message::Binary(bytes))) => {
                if leaving {
                    continue;
                }
                // A sealed message before the keys waits for them.
                if opener.is_none() {
                    let Some(waiting) = keys.take() else { break };
                    let came = tokio::select! {
                        biased;
                        _ = until(&mut state, LEAVING) => None,
                        _ = tokio::time::sleep_until(deadline) => None,
                        came = waiting => came.ok(),
                    };
                    match came {
                        Some(came) => opener = Some(came),
                        None => break,
                    }
                }
                // What does not open ends the connection, and nothing of
                // it goes on. (Nor what is not text inside.)
                let Some(plain) = opener.as_mut().and_then(|opener| opener.open(&bytes)) else { break };
                let Ok(text) = String::from_utf8(plain) else { break };
                (text, true)
            }
            Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
            Some(Ok(_)) => continue,
        };
        if leaving {
            continue;
        }
        if !sealed && sealed_seen {
            // Nothing plain after the first sealed message.
            break;
        }
        sealed_seen |= sealed;
        last = Instant::now();
        deadline = last + dead;
        shared.heard.fetch_add(1, Ordering::SeqCst);
        let whole = match serde_json::from_str::<Low>(text.as_str()) {
            Ok(Low::Ping {}) => {
                let _ = pongs.send(());
                continue;
            }
            Ok(Low::Pong {}) => continue,
            // The greeting's plain message is whole.
            Ok(Low::Part { .. }) if !sealed => break,
            Ok(Low::Part { id, index, last, text }) => match assembler.take(id, index, last, &text) {
                Ok(Some(whole)) => whole,
                Ok(None) => continue,
                Err(()) => break,
            },
            Err(_) if text.len() > transport.largest => break,
            Err(_) if !sealed => {
                // One plain message, the greeting's own; a second ends it.
                if took_plain {
                    break;
                }
                took_plain = true;
                text
            }
            Err(_) => text,
        };
        if deaf {
            continue;
        }
        let delivered = tokio::select! {
            biased;
            _ = until(&mut state, OVER) => break,
            delivered = inbox.send(whole) => delivered,
        };
        // Nobody listens any more. The connection stays until the sending
        // half is done too (what it still has to say must get out).
        deaf = delivered.is_err();
    }
    shared.state.send_replace(OVER);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn messages_are_tagged_by_name() {
        let hello = Up::Hello {
            kind: Kind::Machine,
            device: "d_1".into(),
            version: "1.2.0".into(),
            protocol: PROTOCOL,
            capabilities: vec!["terminals".into()],
            nonce: "n".into(),
            mirror_only: false,
            seal: "s".into(),
            alerts: false,
            quiet: false,
        };
        assert_eq!(
            serde_json::to_value(&hello).unwrap(),
            json!({"hello": {"kind": "machine", "device": "d_1", "version": "1.2.0", "protocol": 2,
                "capabilities": ["terminals"], "nonce": "n", "seal": "s"}})
        );
        // Without a seal they are still read (and then refused).
        let Up::Knock { seal, .. } = serde_json::from_str(r#"{"knock":{"nonce":"n"}}"#).unwrap() else {
            panic!()
        };
        assert_eq!(seal, "");
        let challenge = Down::Challenge { nonce: "h".into(), seal: "s".into(), signature: "g".into() };
        assert_eq!(
            serde_json::to_value(&challenge).unwrap(),
            json!({"challenge": {"nonce": "h", "seal": "s", "signature": "g"}})
        );
        assert_eq!(serde_json::to_value(Down::Removed {}).unwrap(), json!({"removed": {}}));
        assert_eq!(
            serde_json::to_value(Down::Refused { channel: None, why: "No.".into() }).unwrap(),
            json!({"refused": {"why": "No."}})
        );
        assert_eq!(
            serde_json::to_value(Up::Ask { id: 4, what: Ask::Devices }).unwrap(),
            json!({"ask": {"id": 4, "what": "devices"}})
        );
        assert_eq!(
            serde_json::to_value(Up::Ask { id: 5, what: Ask::Pair { look: true } }).unwrap(),
            json!({"ask": {"id": 5, "what": {"pair": {"look": true}}}})
        );
        assert_eq!(
            serde_json::to_value(Down::Answer { id: 5, ok: Some(Answer::Done), err: None }).unwrap(),
            json!({"answer": {"id": 5, "ok": "done"}})
        );
        assert_eq!(serde_json::to_value(Low::Ping {}).unwrap(), json!({"ping": {}}));
    }

    #[test]
    fn the_mirrors_messages() {
        let text = r#"{"mirror_events":{"thread":"t1","after":2,"events":[{"seq":3,  "x":"é"},{"seq":4}]}}"#;
        let Up::MirrorEvents { thread, after, events } = serde_json::from_str(text).unwrap() else {
            panic!()
        };
        assert_eq!((thread.as_str(), after, events.len()), ("t1", 2, 2));
        assert_eq!(events[0].get(), r#"{"seq":3,  "x":"é"}"#, "an event travels as it stands");
        let again = serde_json::to_string(&Up::MirrorEvents { thread, after, events }).unwrap();
        assert_eq!(again, text);
        let have = Down::MirrorHave { threads: [("t1".to_string(), 4), ("t2".to_string(), 0)].into() };
        assert_eq!(
            serde_json::to_value(&have).unwrap(),
            json!({"mirror_have": {"threads": {"t1": 4, "t2": 0}}})
        );
        assert_eq!(
            serde_json::to_value(Down::MirrorAck { thread: "t1".into(), seq: 4 }).unwrap(),
            json!({"mirror_ack": {"thread": "t1", "seq": 4}})
        );
        assert_eq!(
            serde_json::to_value(Up::MirrorReset { thread: "t1".into() }).unwrap(),
            json!({"mirror_reset": {"thread": "t1"}})
        );
        // A welcome from a hub of before the mirror is read: it can do nothing more.
        let old = r#"{"welcome":{"hub_version":"1.1.0","you":{"device":"d","name":"PC","rights":"look"},"machines":[]}}"#;
        let Down::Welcome { capabilities, .. } = serde_json::from_str(old).unwrap() else { panic!() };
        assert!(capabilities.is_empty());

        assert!(plain_id("0198c0de7f3a7b6e9d2f4a5b6c7d8e9f") && plain_id("d_abc-1"));
        for odd in ["", "../x", "a/b", r"a\b", "a.b", "..", "a b", "é", &"x".repeat(129)] {
            assert!(!plain_id(odd), "{odd}");
        }
    }

    #[test]
    fn the_grants_messages() {
        let grants = Down::Grants { current: None, make: true, mine: None, wanting: Vec::new() };
        assert_eq!(serde_json::to_value(&grants).unwrap(), json!({"grants": {"make": true}}));
        let up =
            Up::Grants { key: "k1".into(), grants: vec![Grant { device: "d1".into(), sealed: "s".into() }] };
        assert_eq!(
            serde_json::to_value(&up).unwrap(),
            json!({"grants": {"key": "k1", "grants": [{"device": "d1", "sealed": "s"}]}})
        );
        let Down::Grants { current, make, mine, wanting } =
            serde_json::from_str(r#"{"grants":{"current":"k1","mine":"s","wanting":[{"device":"d2","name":"S","public_key":"p"}]}}"#)
                .unwrap()
        else {
            panic!()
        };
        assert_eq!((current.as_deref(), make, mine.as_deref()), (Some("k1"), false, Some("s")));
        assert_eq!(wanting[0].device, "d2");
        assert!(!wanting[0].granted);
        assert_eq!(serde_json::to_value(Ask::Keys).unwrap(), json!("keys"));
        assert_eq!(
            serde_json::to_value(Ask::NewKey { key: "k2".into(), grants: Vec::new() }).unwrap(),
            json!({"new_key": {"key": "k2", "grants": []}})
        );
    }

    #[test]
    fn the_phone_apps_messages() {
        assert_eq!(serde_json::to_value(Ask::App).unwrap(), json!("app"));
        assert_eq!(
            serde_json::to_value(Ask::AppPiece { version: "1.5.0".into(), offset: 262144 }).unwrap(),
            json!({"app_piece": {"version": "1.5.0", "offset": 262144}})
        );
        let record = crate::app::AppRecord {
            version: "1.5.0".into(),
            size: 3,
            sha256: "ab".into(),
            signature: "s".into(),
        };
        assert_eq!(
            serde_json::to_value(Answer::App(Some(record))).unwrap(),
            json!({"app": {"version": "1.5.0", "size": 3, "sha256": "ab", "signature": "s"}})
        );
        assert_eq!(serde_json::to_value(Answer::App(None)).unwrap(), json!({"app": null}));
        let Down::Answer { ok: Some(Answer::App(None)), .. } =
            serde_json::from_str(r#"{"answer":{"id":1,"ok":{"app":null}}}"#).unwrap()
        else {
            panic!()
        };
        assert_eq!(
            serde_json::to_value(Answer::AppPiece { data: "AAE=".into(), last: true }).unwrap(),
            json!({"app_piece": {"data": "AAE=", "last": true}})
        );
    }

    #[test]
    fn a_frame_travels_untouched() {
        let text = r#"{"frame":{"channel":7,"frame":{"id":1,  "b":[1,2,3],"a":"é\n"}}}"#;
        let Up::Frame { channel, frame } = serde_json::from_str(text).unwrap() else { panic!() };
        assert_eq!(channel, 7);
        assert_eq!(frame.get(), r#"{"id":1,  "b":[1,2,3],"a":"é\n"}"#);
        let down = serde_json::to_string(&Down::Frame { channel: 2, frame }).unwrap();
        assert_eq!(down, r#"{"frame":{"channel":2,"frame":{"id":1,  "b":[1,2,3],"a":"é\n"}}}"#);
    }

    #[test]
    fn what_is_not_known_is_not_a_message() {
        assert!(serde_json::from_str::<Down>(r#"{"something_new":{"x":1}}"#).is_err());
        // A known message with more in it than this build knows is read.
        let down: Down = serde_json::from_str(r#"{"removed":{"since":"today"}}"#).unwrap();
        assert!(matches!(down, Down::Removed {}));
    }

    #[test]
    fn pieces_come_out_whole_also_when_mixed() {
        let mut assembler = Assembler::new(100);
        assert_eq!(assembler.take(1, 0, false, "he"), Ok(None));
        assert_eq!(assembler.take(2, 0, false, "wor"), Ok(None));
        assert_eq!(assembler.take(1, 1, true, "llo"), Ok(Some("hello".into())));
        assert_eq!(assembler.take(2, 1, true, "ld"), Ok(Some("world".into())));
        // Out of order, or a piece of nothing: the connection ends.
        assert_eq!(assembler.take(3, 1, false, "x"), Err(()));
        let mut assembler = Assembler::new(100);
        assert_eq!(assembler.take(1, 0, false, "a"), Ok(None));
        assert_eq!(assembler.take(1, 2, false, "b"), Err(()));
    }

    #[test]
    fn more_than_64_mib_is_refused() {
        let mut assembler = Assembler::new(Transport::default().largest);
        let piece = "x".repeat(Transport::default().part);
        for index in 0..256 {
            assert_eq!(assembler.take(9, index, false, &piece), Ok(None), "piece {index}");
        }
        // 64 MiB are held; one more byte is too much.
        assert_eq!(assembler.take(9, 256, true, "x"), Err(()));
    }

    #[test]
    fn pieces_are_cut_between_characters() {
        let text = "aé".repeat(10);
        let mut cutting = Cutting { id: 1, text: text.clone(), at: 0, index: 0 };
        let mut assembler = Assembler::new(1000);
        let mut whole = None;
        let mut pieces = 0;
        while whole.is_none() {
            let (json, _, _) = cutting.next(4);
            let Low::Part { id, index, last, text } = serde_json::from_str(&json).unwrap() else { panic!() };
            whole = assembler.take(id, index, last, &text).unwrap();
            pieces += 1;
        }
        assert_eq!(whole.unwrap(), text);
        assert!(pieces > 5);
    }
}
