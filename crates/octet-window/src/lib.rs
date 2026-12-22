//! A window and Octet Connect: this window's connection to the user's
//! Connect, and to every other computer in it. The Windows app and the
//! phone both use it; each hands in what differs between them.
//!
//! One task ([`Connect::new`] gives it, to be spawned) owns all of it:
//!
//! - **The session.** While this window's device has joined a Connect
//!   (on a computer: `connect/joined.json` and its key in the key store) a
//!   [`Session`] as a window. Where that place is kept is looked at again
//!   every three seconds, and at once after the window's own join or
//!   leave, so that a `octet connect join` or `leave` typed in a terminal
//!   is noticed: joined → a session is started; left → everything is
//!   dropped; joined as another device → everything is started anew.
//! - **The machines.** For every computer in the session's list that is
//!   not this one a [`Remote`], kept for as long as the computer is in the
//!   list (also while it is off: it comes back by itself).
//!
//! What the page is told goes through one closure ([`Tell`]; the app
//! turns it into the events `octet:connect` and `octet:remote`), this
//! computer's own engine is reached through [`Local`] ([`NoEngine`] for a
//! device that has none), and where this window's place in the Connect and
//! its key are kept is [`Membership`], so that everything here is tested
//! without a window.
//!
//! This crate is built for Android too: it knows neither the engine, nor
//! the accounts and the key store, nor a window toolkit
//! (`the_crate_names_none_it_must_not` in the tests holds it to that).
//!
//! Nothing here stops the app from starting: not having joined, a Connect
//! that cannot be reached, a key that is missing are states the page is
//! told ([`ConnectInfo`]). No secret reaches the page: not the key, and
//! not a pairing link once it was used.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::time::Instant;

use chrono::{DateTime, Utc};
use octet_connect::files::Joined;
use octet_connect::link::{LinkStatus, SharedNote};
use octet_connect::wire::{self as connect_wire, SharedHead, SharedKept};
use octet_connect::{
    Answer, Ask, Asking, Device, HubGate, Kind, Machine, PrivateKey, Remote, RemoteEvent, RemoteEvents,
    RemoteOptions, Rights, Session, SessionOptions, State, Tries,
};
use octet_core::proto::{Notification, Request, Response, Welcome};
use serde::Serialize;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;

/// How many notifications of one machine are passed to the page in one go
/// at most.
const BATCH: usize = 500;
/// How often `joined.json` is looked at again.
const LOOK_EVERY: Duration = Duration::from_secs(3);
/// How long Connect has to answer a question about devices.
const ASK_WAIT: Duration = Duration::from_secs(15);
/// When the session has stopped, `joined.json` is looked at at once and
/// this often again, before the page is told that it stopped: a computer
/// that is leaving (`octet connect leave` in a terminal) is cut off by
/// Connect a moment before its file is gone.
const SETTLE_EVERY: Duration = Duration::from_millis(250);
const SETTLE_LOOKS: u8 = 3;

pub const NOT_JOINED: &str = "This computer has not joined a Connect.";
pub const NOT_PART: &str = "That computer is not part of your Connect (any more).";
const ALREADY_JOINED: &str = "This computer is already part of a Connect. Leave that one first.";
const KEY_MISSING: &str =
    "This computer's key for Connect is missing. Leave Connect and join again with a new pairing link.";
const NOT_CONNECTED: &str = "Not connected to Connect right now.";
const NO_ANSWER: &str = "Connect did not answer.";
const LEAVE_INSTEAD: &str =
    "That is this computer. To take it out of your Connect, leave Connect here instead.";
/// Said for a machine that was connected when this computer's own place
/// in the Connect went away.
const LEFT: &str = "This computer is not connected to that Connect any more.";
/// Said when what was kept of a Connect could not be forgotten here.
const NOT_FORGOTTEN: &str = "Octet could not forget that Connect here. Try again.";

// The same sentences, said by a phone (the page's stand-in says them too).
const PHONE_NOT_JOINED: &str = "This phone has not joined a Connect.";
const PHONE_ALREADY_JOINED: &str = "This phone is already part of a Connect. Remove it from that one first.";
const PHONE_KEY_MISSING: &str =
    "This phone's key for Connect is missing. Remove this phone from your Connect and pair it again with a new link.";
const PHONE_LEAVE_INSTEAD: &str =
    "That is this phone. To take it out of your Connect, remove it below instead.";
const PHONE_LEFT: &str = "This phone is not connected to that Connect any more.";

/// What kind of device the window speaks for: the few sentences that name
/// the device itself ("This computer…", "This phone…") say it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ThisDevice {
    /// A computer (the Windows app).
    #[default]
    Computer,
    /// A phone (the Android app): it runs no threads, it is removed rather
    /// than left.
    Phone,
}

impl ThisDevice {
    /// Said when the device has not joined a Connect.
    pub fn not_joined(self) -> &'static str {
        match self {
            ThisDevice::Computer => NOT_JOINED,
            ThisDevice::Phone => PHONE_NOT_JOINED,
        }
    }

    /// Said when the device is asked to join while it is part of one.
    pub fn already_joined(self) -> &'static str {
        match self {
            ThisDevice::Computer => ALREADY_JOINED,
            ThisDevice::Phone => PHONE_ALREADY_JOINED,
        }
    }

    /// Said while the device's place is there and its key is not.
    pub fn key_missing(self) -> &'static str {
        match self {
            ThisDevice::Computer => KEY_MISSING,
            ThisDevice::Phone => PHONE_KEY_MISSING,
        }
    }

    /// Said when the device is asked to remove itself from the device list.
    pub fn leave_instead(self) -> &'static str {
        match self {
            ThisDevice::Computer => LEAVE_INSTEAD,
            ThisDevice::Phone => PHONE_LEAVE_INSTEAD,
        }
    }

    /// Said for a machine that was connected when the device's own place
    /// in the Connect went away.
    pub fn left(self) -> &'static str {
        match self {
            ThisDevice::Computer => LEFT,
            ThisDevice::Phone => PHONE_LEFT,
        }
    }
}

/// Said by the three commands of the shared set when this computer's
/// Connect is from before it.
pub const SHARED_UNKNOWN: &str = "Your Connect does not keep what your computers have in common yet. \
     Update Octet on the computer Connect runs on, then try again.";

fn not_connected_now(name: &str) -> String {
    format!("{name} is not connected right now.")
}

fn told(err: impl std::fmt::Display) -> String {
    format!("{err:#}")
}

// ───────────────────────── what the page sees ─────────────────────────

/// This window's connection to Connect.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// This computer has not joined a Connect.
    #[default]
    None,
    Connecting,
    Up,
    /// Not connected; Octet keeps trying.
    Down,
    /// Not connected, and not trying any more (see `why`).
    Stopped,
    /// Connected, but this device has not been let in yet: `code` is what
    /// the device that lets it in shows too. Nothing can be done meanwhile.
    Waiting,
}

/// This window's line to a machine's engine. (For this computer itself
/// always `up`: its engine is not reached through Connect.)
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Reach {
    Up,
    /// The machine is connected to Connect, this window not (yet) to it.
    Down,
    /// The machine is not connected to Connect.
    Off,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct JoinedInfo {
    pub address: String,
    pub name: String,
    pub device: String,
    pub machine: bool,
}

/// What this window's line to a machine reads: the machine's own engine,
/// or Connect's copy of its conversations (while it is off or closed).
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Reading {
    Machine,
    Copy,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct MachineInfo {
    pub id: String,
    pub name: String,
    pub online: bool,
    pub version: String,
    pub capabilities: Vec<String>,
    pub last_seen: Option<DateTime<Utc>>,
    /// This computer itself.
    pub here: bool,
    pub reach: Reach,
    /// The sentence when it is down.
    pub why: Option<String>,
    /// Connect holds a copy of its conversations, which can be read while
    /// the machine cannot answer itself.
    pub copy: bool,
    /// It is connected, but set to let no other device in: a line to it
    /// reads Connect's copy.
    pub closed: bool,
    /// What this window's line to it reads while that line is up (`None`
    /// while it is not). This computer itself: always `machine`. (`reach`
    /// says whether the machine is connected to Connect; this says what a
    /// line reaches, so an off machine whose copy is read is `reach: off,
    /// reading: copy`.)
    pub reading: Option<Reading>,
}

/// How this computer stands with the set your computers have in common, as
/// its link says it (`connect/link.json`).
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct SharedHere {
    /// `in_step`, `catching_up` or `off`.
    pub state: String,
    pub why: Option<String>,
    pub unfit: Vec<SharedNote>,
    pub failed: Vec<SharedNote>,
    pub refused: Vec<SharedNote>,
}

/// One item of the shared set, at a glance.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct SharedItemInfo {
    pub kind: String,
    pub name: String,
    pub deleted: bool,
    /// Who changed it last (the device's name).
    pub by: String,
    pub at: DateTime<Utc>,
}

/// A version kept beside an item after it lost to another change.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct SharedKeptInfo {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub by: String,
    pub at: DateTime<Utc>,
    pub lost_to: String,
    pub lost_to_deletion: bool,
    /// It lost because its computer met the others for the first time;
    /// none from a Connect that does not say.
    pub newcomer: Option<bool>,
}

/// The shared set as Connect holds it (`connect_shared`).
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct SharedOverview {
    pub items: Vec<SharedItemInfo>,
    pub kept: Vec<SharedKeptInfo>,
}

impl From<connect_wire::SharedOverview> for SharedOverview {
    fn from(overview: connect_wire::SharedOverview) -> Self {
        let item = |head: SharedHead| SharedItemInfo {
            kind: head.kind,
            name: head.name,
            deleted: head.deleted,
            by: head.by,
            at: head.at,
        };
        let kept = |kept: SharedKept| SharedKeptInfo {
            id: kept.id,
            kind: kept.kind,
            name: kept.name,
            by: kept.by,
            at: kept.at,
            lost_to: kept.lost_to,
            lost_to_deletion: kept.lost_to_deletion,
            newcomer: kept.newcomer,
        };
        SharedOverview {
            items: overview.heads.into_iter().map(item).collect(),
            kept: overview.kept.into_iter().map(kept).collect(),
        }
    }
}

/// Everything the page knows about Connect, in one value.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct ConnectInfo {
    pub joined: Option<JoinedInfo>,
    pub state: Phase,
    pub why: Option<String>,
    pub rights: Option<Rights>,
    /// Connect itself runs on this computer.
    pub hub: bool,
    pub machines: Vec<MachineInfo>,
    /// This computer and the shared set, while its link runs and has said
    /// it.
    pub shared: Option<SharedHere>,
    /// The key for sharing secrets: `has_key` or `waiting`; none while
    /// this computer does not take part, or its Connect does not pass it.
    pub secrets: Option<String>,
    /// While this device waits to be let in: the code the device that lets
    /// it in shows too (`K7QM-2XFD`). It stays while the line is down
    /// meanwhile (`state` says how the line is), and goes once it is in.
    pub code: Option<String>,
    /// For a device that may do everything: the devices that wait to be
    /// let in, the one that asked first first. Empty otherwise, and from a
    /// Connect of before letting in.
    pub asking: Vec<Asking>,
    /// How Connect said new devices come in (`approval`, `public`), in its
    /// welcome and whenever that changed since, while connected; none from
    /// a Connect of before. (The page asks `connect_gate` again when it
    /// changes.)
    pub letting_in: Option<HubGate>,
    /// This device waited and was not let in (refused, or nobody let it in
    /// in time): Connect's sentence. It is no part of that Connect any more
    /// (`joined` is none); said until it joins again.
    pub refused: Option<String>,
}

/// How new devices come into this Connect, as Settings → Connect says it
/// (`connect_gate`). What is not known here is none, and is not said.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct Gate {
    /// A new device has to be let in after its pairing link.
    pub approval: Option<bool>,
    /// Connect's address is reachable from the whole internet (and so a new
    /// device always has to be let in).
    pub public: Option<bool>,
    /// The tries Connect refused in the last day: for a device that may do
    /// everything, of a Connect that counts them.
    pub tries: Option<Tries>,
}

/// A pairing link for a new device, as the page shows it: as text, and as
/// the squares of its QR code (rows from the top, `true` dark, without the
/// border: the page puts [`octet_connect::qr::QUIET`] light squares round
/// them). It works once. It goes to the page and is kept nowhere; its
/// `Debug` leaves the link out.
#[derive(Serialize, Clone, PartialEq)]
pub struct Pairing {
    pub link: String,
    /// Until when Connect takes it (by Connect's clock).
    pub expires: DateTime<Utc>,
    /// For how many minutes it works from now, when this device's clock
    /// and Connect's agree well enough to say (between 1 and 60).
    pub minutes: Option<u32>,
    pub squares: Vec<Vec<bool>>,
}

impl std::fmt::Debug for Pairing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Pairing(expires: {}, {} squares a side)", self.expires, self.squares.len())
    }
}

/// For how many whole minutes a link that Connect takes until `expires`
/// works from `now`: none when the two clocks are too far apart to say.
fn minutes_left(expires: DateTime<Utc>, now: DateTime<Utc>) -> Option<u32> {
    let seconds = (expires - now).num_seconds();
    if !(30..=3600).contains(&seconds) {
        return None;
    }
    u32::try_from((seconds + 30) / 60).ok().filter(|minutes| *minutes >= 1)
}

/// What a machine's connection says (the event `octet:remote`).
#[derive(Serialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RemoteTold {
    /// A connection to the machine's engine is up (again): the version of
    /// Octet there. Always before the first `notify` of that connection.
    /// `copy`: the line reads Connect's copy of the machine's
    /// conversations (it is off or closed); only reading works on it.
    Connected {
        machine: String,
        version: String,
        copy: bool,
    },
    Disconnected {
        machine: String,
        why: String,
    },
    /// What the machine's engine said unasked, in order, 500 at most.
    Notify {
        machine: String,
        batch: Vec<Notification>,
    },
}

/// One thing the page is told.
#[derive(Clone, Debug)]
pub enum Told {
    /// The event `octet:connect`: only when it is not the same again.
    Connect(Box<ConnectInfo>),
    /// The event `octet:remote`.
    Remote(RemoteTold),
    /// The event `octet:upload`: how far a file sent to another machine
    /// is (`id` as the page named it).
    Upload { id: String, sent: u64, size: u64 },
}

/// How the page is told.
pub type Tell = Arc<dyn Fn(Told) + Send + Sync>;

/// An answer that comes later; the error is a sentence for a person.
pub type Later<'a, T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send + 'a>>;

/// This computer's own engine, as it is handed in.
pub trait Local: Send + Sync + 'static {
    fn request(&self, request: Request) -> Later<'_, Response>;
    fn request_with_id(&self, request: Request, _request_id: Option<String>) -> Later<'_, Response> {
        self.request(request)
    }
    fn capabilities(&self) -> Later<'_, Vec<String>>;
}

/// Said by [`NoEngine`] to everything it is asked.
pub const NO_ENGINE: &str = "This device runs no threads itself.";

/// The engine of a device that has none (a phone): every request, and the
/// question what it can do, is refused with [`NO_ENGINE`].
#[derive(Clone, Copy, Debug, Default)]
pub struct NoEngine;

impl Local for NoEngine {
    fn request(&self, _request: Request) -> Later<'_, Response> {
        Box::pin(async { Err(NO_ENGINE.to_string()) })
    }

    fn capabilities(&self) -> Later<'_, Vec<String>> {
        Box::pin(async { Err(NO_ENGINE.to_string()) })
    }
}

/// Where this window's place in the Connect and its key are kept, as it is
/// handed in: on a computer `connect/joined.json` and the key store (the
/// Windows app's `octet-accounts`, the same as `octet connect join` and
/// `leave`), on a phone the app's own store.
///
/// The six methods without `Later` are blocking (files, a key store):
/// they are only ever called off the async loop, in `spawn_blocking`, or by
/// a command (`join`, `leave`) the way it reads `joined.json` today. Every
/// `Err` is a sentence for a person, passed on as it is.
pub trait Membership: Send + Sync + 'static {
    /// The place this device has in a Connect (`joined.json`); `None` when
    /// it has not joined one. `Err`: it cannot be read just now (what runs
    /// is then left as it is).
    fn joined(&self) -> Result<Option<Joined>, String>;
    /// This device's own key, when there is one. (A key that cannot be read
    /// is as good as none.) Only asked when a session is to be started.
    fn key(&self) -> Option<PrivateKey>;
    /// Whether Connect itself runs on this device.
    fn hub_here(&self) -> bool {
        false
    }
    /// What this computer's link last wrote about itself
    /// (`connect/link.json`); `None` where there is none. (A status that
    /// says it stopped, or whose process has gone, is not shown.)
    fn link_status(&self) -> Option<LinkStatus> {
        None
    }
    /// Join the Connect a pairing link leads to, as `name` (none: the
    /// device's own name). Whether the device runs threads for the others
    /// is the implementation's business. The place and the key are kept
    /// before this answers; on an error nothing is kept. `Some(code)`: the
    /// device has to wait to be let in, and this is the code to check
    /// (`JoinedAs::waiting`).
    fn join(&self, link: String, name: Option<String>) -> Later<'_, Option<String>>;
    /// Forget the place and the key here without asking Connect (a device
    /// that waits to be let in cannot ask it anything): when its wait is
    /// given up, and when Connect did not let it in. Nothing is left that
    /// would start a session again.
    fn forget(&self) -> Result<(), String>;
    /// How new devices come in, where this device knows it without asking
    /// over the network (on the computer Connect runs on: from its own
    /// line). Nothing elsewhere; `tries` is asked of Connect by the window.
    fn gate(&self) -> Later<'_, Gate> {
        Box::pin(async { Ok(Gate::default()) })
    }
    /// Whether this device may leave the place it has: `Err` with the
    /// sentence why not (on the computer Connect itself runs on).
    fn may_leave(&self, _joined: &Joined) -> Result<(), String> {
        Ok(())
    }
    /// Leave: Connect is asked to forget the device when it can be reached,
    /// and the place and the key are removed. Threads are not touched.
    fn leave(&self) -> Later<'_, ()>;
}

/// A change to how the session is run.
pub type Tune = Arc<dyn Fn(&mut SessionOptions) + Send + Sync>;

/// The times of everything here.
#[derive(Clone)]
pub struct Options {
    pub look_every: Duration,
    pub remote: RemoteOptions,
    /// Changes how the session is run (tests make its waits short).
    pub session: Option<Tune>,
    /// What kind of device the window speaks for (its sentences).
    pub this: ThisDevice,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            look_every: LOOK_EVERY,
            remote: RemoteOptions::default(),
            session: None,
            this: ThisDevice::Computer,
        }
    }
}

// ───────────────────────── the handle the commands use ─────────────────────────

/// A machine's kept connection, as a command gets hold of it.
#[derive(Clone)]
struct Reached {
    remote: Arc<Remote>,
    /// Ends (with an error) when the owner lets go of this machine.
    gone: watch::Receiver<()>,
}

/// What the commands read; written by the owner only.
#[derive(Default)]
struct View {
    info: ConnectInfo,
    session: Option<Arc<Session>>,
    remotes: HashMap<String, Reached>,
}

enum Order {
    /// Look at `joined.json` now; answered when that is done. With the
    /// code a join that has to wait was given: the place it finds now waits.
    Look(oneshot::Sender<()>, Option<String>),
    /// Let go of the session and the machines until the next look.
    Hold(oneshot::Sender<()>),
    /// Look now, unless everything is being held; nobody waits for it.
    Glance,
}

/// What the app knows about Connect. Cheap to clone; the owner task ends
/// when the last one is dropped.
#[derive(Clone)]
pub struct Connect {
    membership: Arc<dyn Membership>,
    local: Arc<dyn Local>,
    tell: Tell,
    view: Arc<Mutex<View>>,
    orders: mpsc::UnboundedSender<Order>,
    looked: watch::Receiver<bool>,
    /// The sentence while this window's session has stopped for good.
    ended: watch::Receiver<Option<String>>,
    /// What kind of device it speaks for.
    this: ThisDevice,
    /// On-demand loopback TCP forwarders to remote machines' dev servers.
    forwarder: Arc<forward::PortForwarder>,
}

impl Connect {
    /// The handle, and the task that owns everything: spawn it on the
    /// runtime (it starts sessions and connections there).
    pub fn new(
        membership: Arc<dyn Membership>,
        local: Arc<dyn Local>,
        tell: Tell,
        options: Options,
    ) -> (Connect, impl Future<Output = ()> + Send + 'static) {
        let view: Arc<Mutex<View>> = Arc::default();
        let (orders, ordered) = mpsc::unbounded_channel();
        let (looked_once, looked) = watch::channel(false);
        let (stopped, ended) = watch::channel(None);
        let (pieces, arriving) = mpsc::unbounded_channel();
        let forwarder = Arc::new(forward::PortForwarder::new());
        let this = options.this;
        let owner = Owner {
            membership: membership.clone(),
            tell: tell.clone(),
            view: view.clone(),
            options,
            orders: ordered,
            looked: looked_once,
            ended: stopped,
            pieces,
            arriving,
            member: None,
            hub: false,
            held: false,
            serial: 0,
            settle: None,
            parked: Vec::new(),
            link: None,
            joined_code: None,
            refused: None,
            forwarder: forwarder.clone(),
        };
        (Connect { membership, local, tell, view, orders, looked, ended, this, forwarder }, owner.run())
    }

    /// Once `joined.json` has been looked at for the first time.
    async fn started(&self) {
        let mut looked = self.looked.clone();
        let _ = looked.wait_for(|looked| *looked).await;
    }

    /// Have the owner look at `joined.json` now, and wait until it has.
    async fn look(&self) {
        self.look_with(None).await;
    }

    /// [`Connect::look`], after a join that has to wait with this code.
    async fn look_with(&self, code: Option<String>) {
        let (done, looked) = oneshot::channel();
        if self.orders.send(Order::Look(done, code)).is_ok() {
            let _ = looked.await;
        }
    }

    pub async fn info(&self) -> ConnectInfo {
        self.started().await;
        self.view.lock().unwrap().info.clone()
    }

    /// Ask an engine: this computer's own (no machine, or this computer's
    /// own id), or the one of another computer in the Connect.
    pub async fn request(&self, request: Request, machine: Option<String>) -> Result<Response, String> {
        self.request_with_id(request, machine, None).await
    }

    /// Start (or reuse) a local `127.0.0.1:<local_port>` loopback forwarder to
    /// `port` on remote Connect machine `machine`.
    pub async fn port_forward_start(&self, machine: &str, port: u16) -> Result<u16, String> {
        if port == 0 {
            return Err("Port 0 cannot be forwarded.".to_string());
        }
        self.started().await;
        let (remote, name) = {
            let view = self.view.lock().unwrap();
            let Some(joined) = &view.info.joined else {
                return Err(self.this.not_joined().to_string());
            };
            if joined.device == machine {
                return Err("That port is already on this computer.".to_string());
            }
            if view.info.state == Phase::Stopped {
                return Err(why_stopped(&view.info));
            }
            let Some(known) = view.info.machines.iter().find(|known| known.id == machine) else {
                return Err(NOT_PART.to_string());
            };
            if !known.online {
                return Err(not_connected_now(&known.name));
            }
            let Some(reached) = view.remotes.get(machine) else {
                return Err(NOT_PART.to_string());
            };
            (reached.remote.clone(), known.name.clone())
        };
        if let Some(welcome) = remote.welcome().filter(|welcome| welcome.protocol != octet_core::PROTOCOL) {
            return Err(octet_connect::too_far_apart(&name, &welcome.version));
        }
        self.forwarder.start(machine, remote, port).await
    }

    /// Stop forwarding `port` on remote Connect machine `machine`.
    pub fn port_forward_stop(&self, machine: &str, port: u16) {
        self.forwarder.stop(machine, port);
    }

    /// Ask an engine with an optional caller-chosen `request_id` so retries
    /// deduplicate against the engine's journal.
    pub async fn request_with_id(
        &self,
        request: Request,
        machine: Option<String>,
        request_id: Option<String>,
    ) -> Result<Response, String> {
        let Some(machine) = named(machine) else {
            return self.local.request_with_id(request, request_id).await;
        };
        self.started().await;
        let reached = {
            let view = self.view.lock().unwrap();
            let Some(joined) = &view.info.joined else { return Err(self.this.not_joined().to_string()) };
            if joined.device == machine {
                None
            } else {
                // Not trying any more (this computer was removed, say):
                // nothing would ever reach the machine.
                if view.info.state == Phase::Stopped {
                    return Err(why_stopped(&view.info));
                }
                let Some(known) = view.info.machines.iter().find(|known| known.id == machine) else {
                    return Err(NOT_PART.to_string());
                };
                // A machine that is off is not waited for, unless Connect
                // holds a copy of it: then the copy answers what it can.
                if !known.online && !known.copy {
                    return Err(not_connected_now(&known.name));
                }
                match view.remotes.get(&machine) {
                    Some(reached) => Some((reached.clone(), known.name.clone())),
                    None => return Err(NOT_PART.to_string()),
                }
            }
        };
        let Some((mut reached, name)) = reached else {
            return self.local.request_with_id(request, request_id).await;
        };
        // An engine that speaks another protocol number is not asked.
        if let Some(welcome) =
            reached.remote.welcome().filter(|welcome| welcome.protocol != octet_core::PROTOCOL)
        {
            return Err(octet_connect::too_far_apart(&name, &welcome.version));
        }
        tokio::select! {
            answer = reached.remote.request_with_id(request, request_id) => answer,
            // The machine left the list (or this computer its Connect)
            // while the request waited.
            _ = reached.gone.changed() => Err(NOT_PART.to_string()),
            // This window's session stopped for good while it waited.
            why = stopped_for_good(self.ended.clone()) => Err(why),
        }
    }

    /// What an engine can do, by name: this computer's own, or a
    /// machine's — what its engine said while the connection to it is up,
    /// else what Connect's list says.
    pub async fn capabilities(&self, machine: Option<String>) -> Result<Vec<String>, String> {
        let Some(machine) = named(machine) else { return self.local.capabilities().await };
        self.started().await;
        {
            let view = self.view.lock().unwrap();
            let Some(joined) = &view.info.joined else { return Err(self.this.not_joined().to_string()) };
            if joined.device != machine {
                let Some(known) = view.info.machines.iter().find(|known| known.id == machine) else {
                    return Err(NOT_PART.to_string());
                };
                let said = view
                    .remotes
                    .get(&machine)
                    .and_then(|reached| reached.remote.welcome())
                    .filter(|welcome| welcome.protocol == octet_core::PROTOCOL);
                return Ok(said
                    .map(|welcome| welcome.capabilities)
                    .unwrap_or_else(|| known.capabilities.clone()));
            }
        }
        self.local.capabilities().await
    }

    /// Join the Connect a pairing link leads to (as what, the
    /// [`Membership`] says: the Windows app as a computer that runs
    /// threads). `name`: what this device is called there; none, its own
    /// name.
    pub async fn join(&self, link: String, name: Option<String>) -> Result<ConnectInfo, String> {
        if self.membership.joined()?.is_some() {
            return Err(self.this.already_joined().to_string());
        }
        let name = name.map(|name| name.trim().to_string()).filter(|name| !name.is_empty());
        let joined = self.membership.join(link, name).await;
        // (Whatever happened, the page is shown what is true now: a device
        // that has to wait shows its code at once.)
        self.look_with(joined.clone().ok().flatten()).await;
        joined?;
        Ok(self.info().await)
    }

    /// Take this computer out of its Connect. Threads stay. While it waits
    /// to be let in this is only done here (it cannot ask Connect anything):
    /// giving up the wait.
    pub async fn leave(&self) -> Result<ConnectInfo, String> {
        if let Some(joined) = self.membership.joined()? {
            self.membership.may_leave(&joined)?;
            self.started().await;
            let waiting = self.view.lock().unwrap().info.code.is_some();
            // Let go first, so that being cut off by Connect is not shown
            // as something that went wrong.
            let (done, held) = oneshot::channel();
            if self.orders.send(Order::Hold(done)).is_ok() {
                let _ = held.await;
            }
            let left: Result<(), String> = if waiting {
                let membership = self.membership.clone();
                tokio::task::spawn_blocking(move || membership.forget())
                    .await
                    .unwrap_or_else(|_| Err(NOT_FORGOTTEN.to_string()))
            } else {
                self.membership.leave().await
            };
            self.look().await;
            left?;
        } else {
            self.look().await;
        }
        Ok(self.info().await)
    }

    /// Ask Connect itself, as the device this computer is there.
    async fn ask(&self, what: Ask) -> Result<Answer, String> {
        self.started().await;
        let session = {
            let view = self.view.lock().unwrap();
            if view.info.joined.is_none() {
                return Err(self.this.not_joined().to_string());
            }
            match &view.session {
                Some(session) => session.clone(),
                None => return Err(view.info.why.clone().unwrap_or_else(|| NOT_CONNECTED.to_string())),
            }
        };
        match tokio::time::timeout(ASK_WAIT, session.ask(what)).await {
            Ok(answer) => answer.map_err(told),
            Err(_) => Err(NO_ANSWER.to_string()),
        }
    }

    /// The devices that may come in. A device that may only look gets
    /// Connect's sentence.
    pub async fn devices(&self) -> Result<Vec<Device>, String> {
        match self.ask(Ask::Devices).await? {
            Answer::Devices(devices) => Ok(devices),
            _ => Err("Connect gave an answer Octet did not expect.".to_string()),
        }
    }

    /// A pairing link for a new device (`look`: it may only look), with
    /// its QR code. Only a device that may do everything gets one; the
    /// others get Connect's own sentence. Whatever joins with it is a new
    /// device of its own; the link works once.
    pub async fn pair(&self, look: bool) -> Result<Pairing, String> {
        match self.ask(Ask::Pair { look }).await? {
            Answer::Pairing { link, expires } => {
                let squares = octet_connect::qr::squares(&link)?;
                Ok(Pairing { minutes: minutes_left(expires, Utc::now()), link, expires, squares })
            }
            _ => Err("Connect gave an answer Octet did not expect.".to_string()),
        }
    }

    /// Remove a device (by id): it is cut off at once. Gives the list
    /// that is left.
    pub async fn remove_device(&self, id: String) -> Result<Vec<Device>, String> {
        let own = self.info().await.joined.is_some_and(|joined| joined.device == id.trim());
        if own {
            return Err(self.this.leave_instead().to_string());
        }
        self.ask(Ask::RemoveDevice { device: id.trim().to_string() }).await?;
        self.devices().await
    }

    /// Let in a device that waits (by id): it comes in at once, with what
    /// it asked for. Gives the list as it is then. Only a device that may do
    /// everything may; the others get Connect's sentence.
    pub async fn let_in(&self, id: String) -> Result<Vec<Device>, String> {
        self.ask(Ask::LetIn { device: id.trim().to_string() }).await?;
        self.devices().await
    }

    /// Refuse a device that waits (by id): a new one is not let in (and is
    /// told so), one that asked for more rights keeps what it has. Gives the
    /// list as it is then.
    pub async fn refuse(&self, id: String) -> Result<Vec<Device>, String> {
        self.ask(Ask::Refuse { device: id.trim().to_string() }).await?;
        self.devices().await
    }

    /// How new devices come into this Connect, as far as this device can
    /// know it: whether they have to be let in (on the computer Connect runs
    /// on) and, for a device that may do everything, the refused tries of
    /// the last day. What is not known is left out; a Connect of before
    /// letting in says nothing, and that is not an error.
    pub async fn gate(&self) -> Result<Gate, String> {
        let rights = self.info().await.rights;
        if self.view.lock().unwrap().info.joined.is_none() {
            return Err(self.this.not_joined().to_string());
        }
        let mut gate = self.membership.gate().await.unwrap_or_default();
        // Elsewhere: what Connect said in its welcome, and since (a Connect
        // of before says nothing about it, and nothing is shown).
        if !self.membership.hub_here() {
            let session = self.view.lock().unwrap().session.clone();
            if let Some(told) = session.and_then(|session| session.hub_gate()) {
                gate.approval = gate.approval.or(Some(told.approval));
                gate.public = gate.public.or(Some(told.public));
            }
        }
        if rights == Some(Rights::Everything) {
            gate.tries = match self.ask(Ask::Tries).await {
                Ok(Answer::Tries(tries)) => Some(tries),
                _ => None,
            };
        }
        Ok(gate)
    }

    /// The shared set as Connect holds it. A Connect from before it gets
    /// one sentence at once.
    pub async fn shared(&self) -> Result<SharedOverview, String> {
        self.knows_shared().await?;
        match self.ask(Ask::Shared).await? {
            Answer::Shared(overview) => Ok(overview.into()),
            _ => Err("Connect gave an answer Octet did not expect.".to_string()),
        }
    }

    /// Use a kept version (by its id): it becomes the item on all the
    /// person's computers. Gives the set as it is then.
    pub async fn shared_use(&self, id: String) -> Result<SharedOverview, String> {
        self.knows_shared().await?;
        self.ask(Ask::SharedUse { id: id.trim().to_string() }).await?;
        self.shared().await
    }

    /// Throw a kept version away. Gives the set as it is then.
    pub async fn shared_drop(&self, id: String) -> Result<SharedOverview, String> {
        self.knows_shared().await?;
        self.ask(Ask::SharedDrop { id: id.trim().to_string() }).await?;
        self.shared().await
    }

    /// Whether this computer's Connect keeps the shared set, by what it
    /// said it can do when the session arrived. (Not connected: the
    /// asking itself says so.)
    async fn knows_shared(&self) -> Result<(), String> {
        self.started().await;
        let session = self.view.lock().unwrap().session.clone();
        match session.and_then(|session| session.hub_capabilities()) {
            Some(capabilities) if !capabilities.iter().any(|name| name == connect_wire::SHARED) => {
                Err(SHARED_UNKNOWN.to_string())
            }
            _ => Ok(()),
        }
    }

    /// Tell the page how far a file sent to another machine is.
    pub fn tell_upload(&self, id: &str, sent: u64, size: u64) {
        (self.tell)(Told::Upload { id: id.to_string(), sent, size });
    }

    /// A machine the page named that is another computer of the Connect:
    /// what it is called, and whether this window's line to it reads its
    /// copy. `None`: this computer itself (or none named).
    pub async fn elsewhere(&self, machine: Option<String>) -> Result<Option<Elsewhere>, String> {
        let Some(machine) = named(machine) else { return Ok(None) };
        self.started().await;
        let view = self.view.lock().unwrap();
        let Some(joined) = &view.info.joined else { return Err(self.this.not_joined().to_string()) };
        if joined.device == machine {
            return Ok(None);
        }
        let Some(known) = view.info.machines.iter().find(|known| known.id == machine) else {
            return Err(NOT_PART.to_string());
        };
        let copy = match known.reading {
            Some(reading) => reading == Reading::Copy,
            // (Not connected yet: what the line will reach.)
            None => known.copy && (!known.online || known.closed),
        };
        Ok(Some(Elsewhere { id: known.id.clone(), name: known.name.clone(), copy, closed: known.closed }))
    }

    /// The window came to the front, or the network changed: check the
    /// connection now, and look whether this computer still is joined.
    pub fn probe(&self) {
        if let Some(session) = &self.view.lock().unwrap().session {
            session.probe();
        }
        let _ = self.orders.send(Order::Glance);
    }
}

/// Another computer of the Connect, as a command needs to know it.
#[derive(Clone, Debug, PartialEq)]
pub struct Elsewhere {
    pub id: String,
    pub name: String,
    /// This window's line to it reads Connect's copy (or will: it is off
    /// or closed, and Connect has one).
    pub copy: bool,
    pub closed: bool,
}

/// Why this window's session has stopped for good, as the page is told.
fn why_stopped(info: &ConnectInfo) -> String {
    info.why.clone().unwrap_or_else(|| NOT_CONNECTED.to_string())
}

/// Once this window's session has stopped for good: the sentence why.
/// Never, while it has not (or once nobody tells any more).
async fn stopped_for_good(mut ended: watch::Receiver<Option<String>>) -> String {
    let why = ended.wait_for(Option::is_some).await.ok().and_then(|why| why.clone());
    match why {
        Some(why) => why,
        None => std::future::pending().await,
    }
}

/// A machine that was named: not nothing, not blank.
fn named(machine: Option<String>) -> Option<String> {
    machine.map(|machine| machine.trim().to_string()).filter(|machine| !machine.is_empty())
}

// ───────────────────────── the owner ─────────────────────────

/// What a machine's connection said, as its forwarder passes it on.
enum Piece {
    Up(Welcome),
    Down(String),
    Notify(Vec<Notification>),
}

/// The last thing the page was told about a machine's connection.
#[derive(PartialEq, Eq)]
enum Said {
    Nothing,
    Connected,
    Disconnected,
}

/// One other computer of the Connect.
struct Entry {
    reached: Reached,
    /// Dropped with the entry: requests that still wait are let go.
    _gone: watch::Sender<()>,
    /// Which `Remote` this is, so that what an earlier one still had to
    /// say is not taken for this one's.
    serial: u64,
    said: Said,
    why: Option<String>,
    /// What its engine said of itself, while the connection is up.
    welcome: Option<Welcome>,
    /// The connection that is up reads Connect's copy.
    copy: bool,
    forwarder: JoinHandle<()>,
}

impl Drop for Entry {
    fn drop(&mut self) {
        self.forwarder.abort();
    }
}

/// This computer as a part of a Connect.
struct Member {
    joined: Joined,
    session: Option<Arc<Session>>,
    watching: Option<watch::Receiver<State>>,
    /// The key store had no key: looked for again at every look.
    keyless: bool,
    phase: Phase,
    why: Option<String>,
    rights: Option<Rights>,
    /// The session has stopped, with this sentence, and the page has not
    /// been told yet (see [`SETTLE_EVERY`]).
    stopping: Option<String>,
    /// The list as Connect last said it.
    machines: Vec<Machine>,
    remotes: HashMap<String, Entry>,
    /// While it waits to be let in: the code.
    code: Option<String>,
    /// Who waits to be let in, as the session last heard it (for a device
    /// that may do everything), and where that is heard.
    asking: Vec<Asking>,
    hearing: Option<watch::Receiver<Vec<Asking>>>,
    /// How Connect said new devices come in, and where that is heard.
    gate: Option<HubGate>,
    gating: Option<watch::Receiver<Option<HubGate>>>,
}

/// What a look at the disk found.
struct Found {
    /// `Err`: `joined.json` could not be read just now.
    joined: Result<Option<Joined>, ()>,
    /// The key, when it was asked for.
    key: Option<PrivateKey>,
    hub: bool,
    /// What this computer's link last said, while it runs.
    link: Option<LinkStatus>,
    /// The link waited as this device and was not let in: its sentence.
    turned: Option<String>,
}

struct Owner {
    membership: Arc<dyn Membership>,
    tell: Tell,
    view: Arc<Mutex<View>>,
    options: Options,
    orders: mpsc::UnboundedReceiver<Order>,
    looked: watch::Sender<bool>,
    /// Said whenever what [`ConnectInfo`] says changes: the sentence while
    /// the session has stopped for good (requests that wait end with it).
    ended: watch::Sender<Option<String>>,
    pieces: mpsc::UnboundedSender<(String, u64, Piece)>,
    arriving: mpsc::UnboundedReceiver<(String, u64, Piece)>,
    member: Option<Member>,
    hub: bool,
    /// Between `Hold` and the next look: nothing is started.
    held: bool,
    serial: u64,
    /// While a stop is not told yet: when to look next, and how many
    /// looks there were.
    settle: Option<(Instant, u8)>,
    /// What the machines' connections said meanwhile.
    parked: Vec<(String, u64, Piece)>,
    /// What this computer's link last said (`connect/link.json`), while
    /// it runs.
    link: Option<LinkStatus>,
    /// The code the window's own join was given, for the place the next
    /// look finds.
    joined_code: Option<String>,
    /// Connect did not let this device in: its sentence, until it joins
    /// again.
    refused: Option<String>,
    forwarder: Arc<forward::PortForwarder>,
}

/// What the session said.
enum Heard {
    /// Its state changed; `false`: that was its last word.
    State(bool),
    /// Who waits to be let in; none: it will say no more.
    Asking(Option<Vec<Asking>>),
    /// How new devices come in; the outer none: it will say no more.
    Gate(Option<Option<HubGate>>),
}

async fn at(when: Option<Instant>) {
    match when {
        Some(when) => tokio::time::sleep_until(when).await,
        None => std::future::pending().await,
    }
}

/// The session's next word: a change of its state, or of who waits to be
/// let in. Never, when there is no session to hear.
async fn session_changed(member: &mut Option<Member>) -> Heard {
    let Some(member) = member.as_mut() else { return std::future::pending().await };
    let (watching, hearing, gating) =
        (member.watching.as_mut(), member.hearing.as_mut(), member.gating.as_mut());
    tokio::select! {
        gate = async {
            match gating {
                Some(gating) => match gating.changed().await {
                    Ok(()) => Some(*gating.borrow_and_update()),
                    Err(_) => None,
                },
                None => std::future::pending().await,
            }
        } => Heard::Gate(gate),
        alive = async {
            match watching {
                Some(watching) => watching.changed().await.is_ok(),
                None => std::future::pending().await,
            }
        } => Heard::State(alive),
        list = async {
            match hearing {
                Some(hearing) => match hearing.changed().await {
                    Ok(()) => Some(hearing.borrow_and_update().clone()),
                    Err(_) => None,
                },
                None => std::future::pending().await,
            }
        } => Heard::Asking(list),
    }
}

impl Owner {
    async fn run(mut self) {
        let mut ticker = tokio::time::interval(self.options.look_every);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                // (The first tick is at once.)
                _ = ticker.tick() => {
                    if !self.held {
                        self.look().await;
                    }
                }
                order = self.orders.recv() => match order {
                    // Nobody holds a handle any more.
                    None => return,
                    Some(Order::Look(done, code)) => {
                        self.held = false;
                        self.joined_code = code;
                        self.look().await;
                        // A glance meanwhile found the place first: the code is
                        // its all the same, until the session says more.
                        if let (Some(code), Some(member)) = (self.joined_code.take(), self.member.as_mut()) {
                            if member.code.is_none() && member.phase != Phase::Up {
                                member.code = Some(code);
                                self.publish();
                            }
                        }
                        let _ = done.send(());
                    }
                    Some(Order::Glance) => {
                        if !self.held {
                            self.look().await;
                        }
                    }
                    Some(Order::Hold(done)) => {
                        self.held = true;
                        self.let_go();
                        // (The page is told at the next look; the commands
                        // let go now.)
                        let mut view = self.view.lock().unwrap();
                        view.session = None;
                        view.remotes.clear();
                        drop(view);
                        let _ = done.send(());
                    }
                },
                heard = session_changed(&mut self.member) => match heard {
                    Heard::State(alive) => self.session_said(alive).await,
                    Heard::Asking(list) => self.asking_said(list),
                    Heard::Gate(gate) => self.gate_said(gate),
                },
                Some((machine, serial, piece)) = self.arriving.recv() => {
                    if self.settle.is_some() {
                        self.parked.push((machine, serial, piece));
                    } else {
                        self.piece(&machine, serial, piece);
                    }
                }
                _ = at(self.settle.map(|(when, _)| when)) => self.settled().await,
            }
        }
    }

    fn tell_remote(&self, told: RemoteTold) {
        (self.tell)(Told::Remote(told));
    }

    /// Look at where this window's place is kept (the disk), and make what
    /// runs fit what is there.
    async fn look(&mut self) {
        let membership = self.membership.clone();
        let current = self.member.as_ref().map(|member| (member.joined.clone(), member.keyless));
        let found = tokio::task::spawn_blocking(move || {
            let joined = membership.joined().map_err(|_| ());
            // The key store is only asked when a session is to be started.
            let wanted = match (&joined, &current) {
                (Ok(Some(joined)), Some((now, keyless))) => *keyless || !same_place(now, joined),
                (Ok(Some(_)), None) => true,
                _ => false,
            };
            let key = if wanted { membership.key() } else { None };
            let status = membership.link_status();
            // The link waited as this device and was not let in (it has
            // removed `joined.json` itself): what it was told.
            let turned = status
                .as_ref()
                .filter(|status| status.state == "refused")
                .filter(|status| current.as_ref().is_some_and(|(now, _)| now.device == status.device))
                .map(|status| {
                    status.why.clone().unwrap_or_else(|| octet_connect::hub::NOT_LET_IN.to_string())
                });
            // (What a link left behind when it ended is not true any more.)
            let link =
                status.filter(|status| status.state != "stopped" && octet_core::proc::is_alive(status.pid));
            Found { joined, key, hub: membership.hub_here(), link, turned }
        })
        .await;
        if let Ok(found) = found {
            self.hub = found.hub;
            self.link = found.link;
            match found.joined {
                // (Not readable just now: what runs is left as it is.)
                Err(()) => {}
                Ok(None) => {
                    // Gone while it waited: Connect did not let it in, if
                    // the link says so (else it was left in a terminal).
                    let waited = self.member.as_ref().is_some_and(|member| member.code.is_some());
                    if waited && found.turned.is_some() {
                        self.refused = found.turned;
                    }
                    self.let_go();
                }
                Ok(Some(joined)) => match &mut self.member {
                    Some(member) if same_place(&member.joined, &joined) => {
                        member.joined = joined;
                        if member.keyless && found.key.is_some() {
                            self.start(found.key);
                        }
                    }
                    _ => {
                        self.let_go();
                        // A new place: what was said of the last one is over.
                        self.refused = None;
                        self.member = Some(Member {
                            joined,
                            session: None,
                            watching: None,
                            keyless: false,
                            phase: Phase::Stopped,
                            why: None,
                            rights: None,
                            stopping: None,
                            machines: Vec::new(),
                            remotes: HashMap::new(),
                            code: self.joined_code.take(),
                            asking: Vec::new(),
                            hearing: None,
                            gate: None,
                            gating: None,
                        });
                        self.start(found.key);
                    }
                },
            }
        }
        self.publish();
        self.looked.send_replace(true);
    }

    /// Start the member's session with its key; without one, say so.
    fn start(&mut self, key: Option<PrivateKey>) {
        let Some(member) = &mut self.member else { return };
        let Some(key) = key else {
            member.keyless = true;
            member.phase = Phase::Stopped;
            member.why = Some(self.options.this.key_missing().to_string());
            return;
        };
        member.keyless = false;
        let mut options = SessionOptions::new(&member.joined, key, Kind::Window);
        if let Some(change) = &self.options.session {
            change(&mut options);
        }
        match Session::start(options) {
            Ok(session) => {
                member.watching = Some(session.state());
                member.hearing = Some(session.asking());
                member.gating = Some(session.hub_gate_changes());
                member.session = Some(Arc::new(session));
                member.phase = Phase::Connecting;
                member.why = None;
            }
            Err(err) => {
                member.phase = Phase::Stopped;
                member.why = Some(told(err));
            }
        }
    }

    /// The session has stopped: look whether this computer has left its
    /// Connect before the page hears of it. If it has, the page goes
    /// straight to "not joined"; if it still has not after the last look,
    /// the stop is told, and what the machines said meanwhile after it.
    async fn settled(&mut self) {
        let Some((_, looks)) = self.settle.take() else { return };
        if !self.held {
            self.look().await;
        }
        let waiting = self.member.as_ref().is_some_and(|member| member.stopping.is_some());
        if !waiting {
            // (Left, or joined anew: what the old connections said is of no use.)
            self.parked.clear();
            return;
        }
        if looks + 1 < SETTLE_LOOKS {
            self.settle = Some((Instant::now() + SETTLE_EVERY, looks + 1));
            return;
        }
        if let Some(member) = &mut self.member {
            member.phase = Phase::Stopped;
            member.why = member.stopping.take();
        }
        for (machine, serial, piece) in std::mem::take(&mut self.parked) {
            self.piece(&machine, serial, piece);
        }
        self.publish();
    }

    /// Drop the session and every machine's connection. The page hears of
    /// the machines that were connected; the rest is in the next
    /// [`ConnectInfo`].
    fn let_go(&mut self) {
        self.forwarder.stop_all();
        let Some(mut member) = self.member.take() else { return };
        for (machine, entry) in member.remotes.drain() {
            if entry.said == Said::Connected {
                self.tell_remote(RemoteTold::Disconnected {
                    machine,
                    why: self.options.this.left().to_string(),
                });
            }
        }
    }

    /// The session's state changed: take it over, and make the machines'
    /// connections fit its list.
    async fn session_said(&mut self, alive: bool) {
        let Some(member) = &mut self.member else { return };
        let Some(watching) = &mut member.watching else { return };
        let now = watching.borrow_and_update().clone();
        if !alive {
            member.watching = None;
        }
        match now {
            State::Connecting => {
                member.phase = Phase::Connecting;
                member.why = None;
            }
            State::Up { you, machines, .. } => {
                member.phase = Phase::Up;
                member.why = None;
                member.code = None;
                member.rights = Some(you.rights);
                member.machines = machines;
                self.fit_machines();
            }
            State::Down { why, .. } => {
                member.phase = Phase::Down;
                member.why = Some(why);
            }
            State::Waiting { code } => {
                member.phase = Phase::Waiting;
                member.why = None;
                member.code = Some(code);
            }
            // Connect did not let this device in: what it kept of that
            // Connect is forgotten, and the page is back at joining.
            State::Stopped { why }
                if member.session.as_ref().is_some_and(|session| session.turned_away()) =>
            {
                self.turned_away(why).await;
                return;
            }
            // Not told yet: first a look whether this computer has left.
            State::Stopped { why } => {
                member.stopping = Some(why);
                self.settle = Some((Instant::now(), 0));
                return;
            }
        }
        self.publish();
    }

    /// Connect refused this device while it waited (by hand, or because
    /// nobody let it in in time): its place and key are forgotten here, and
    /// the page is told `why` with the join.
    async fn turned_away(&mut self, why: String) {
        let membership = self.membership.clone();
        let _ = tokio::task::spawn_blocking(move || membership.forget()).await;
        self.let_go();
        self.refused = Some(why);
        self.publish();
    }

    /// Who waits to be let in, as the session heard it.
    fn asking_said(&mut self, list: Option<Vec<Asking>>) {
        let Some(member) = &mut self.member else { return };
        match list {
            Some(list) => member.asking = list,
            // (The session has ended: it says no more.)
            None => {
                member.hearing = None;
                member.asking.clear();
            }
        }
        self.publish();
    }

    /// How new devices come in, as the session heard Connect say it.
    fn gate_said(&mut self, gate: Option<Option<HubGate>>) {
        let Some(member) = &mut self.member else { return };
        match gate {
            Some(gate) => member.gate = gate,
            None => {
                member.gating = None;
                member.gate = None;
            }
        }
        self.publish();
    }

    /// A `Remote` for every other machine in the list, none for one that
    /// left it; a machine that was up and is off in the list now is said
    /// to be disconnected.
    fn fit_machines(&mut self) {
        let Some(member) = &mut self.member else { return };
        let Some(session) = member.session.clone() else { return };
        let mut tell: Vec<RemoteTold> = Vec::new();
        let left: Vec<String> = member
            .remotes
            .keys()
            .filter(|id| !member.machines.iter().any(|machine| &machine.id == *id))
            .cloned()
            .collect();
        for machine in left {
            self.forwarder.stop_machine(&machine);
            if let Some(entry) = member.remotes.remove(&machine) {
                if entry.said == Said::Connected {
                    tell.push(RemoteTold::Disconnected { machine, why: NOT_PART.to_string() });
                }
            }
        }
        for machine in &member.machines {
            if machine.id == member.joined.device {
                continue;
            }
            match member.remotes.get_mut(&machine.id) {
                Some(entry) => {
                    // (A line that reads the copy stays: the copy is there
                    // for exactly this.)
                    if !machine.online && entry.said == Said::Connected && !entry.copy {
                        self.forwarder.stop_machine(&machine.id);
                        let why = not_connected_now(&machine.name);
                        entry.said = Said::Disconnected;
                        entry.why = Some(why.clone());
                        entry.welcome = None;
                        tell.push(RemoteTold::Disconnected { machine: machine.id.clone(), why });
                    }
                }
                None => {
                    self.serial += 1;
                    let (remote, events) = Remote::start(&session, &machine.id, self.options.remote.clone());
                    let (gone, going) = watch::channel(());
                    let forwarder =
                        tokio::spawn(forward(machine.id.clone(), self.serial, events, self.pieces.clone()));
                    member.remotes.insert(
                        machine.id.clone(),
                        Entry {
                            reached: Reached { remote: Arc::new(remote), gone: going },
                            _gone: gone,
                            serial: self.serial,
                            said: Said::Nothing,
                            why: None,
                            welcome: None,
                            copy: false,
                            forwarder,
                        },
                    );
                }
            }
        }
        for told in tell {
            self.tell_remote(told);
        }
    }

    /// Something a machine's connection said.
    fn piece(&mut self, machine: &str, serial: u64, piece: Piece) {
        let Some(member) = &mut self.member else { return };
        let Some(entry) = member.remotes.get_mut(machine) else { return };
        if entry.serial != serial {
            return;
        }
        let machine = machine.to_string();
        match piece {
            // An engine with another protocol number is not used: the page
            // is not told `connected`, and the machine stays down with the
            // sentence, until it comes up with the right number.
            Piece::Up(welcome) if welcome.protocol != octet_core::PROTOCOL => {
                let name =
                    member.machines.iter().find(|known| known.id == machine).map(|known| known.name.clone());
                entry.why = Some(octet_connect::too_far_apart(
                    name.as_deref().unwrap_or("that computer"),
                    &welcome.version,
                ));
                entry.welcome = None;
                entry.copy = false;
                self.publish();
            }
            Piece::Up(welcome) => {
                let version = welcome.version.clone();
                let copy = reads_copy(&welcome);
                entry.said = Said::Connected;
                entry.why = None;
                entry.welcome = Some(welcome);
                entry.copy = copy;
                self.tell_remote(RemoteTold::Connected { machine, version, copy });
                self.publish();
            }
            Piece::Down(why) => {
                self.forwarder.stop_machine(&machine);
                let off = member.machines.iter().any(|known| known.id == machine && !known.online);
                // A machine that went off in the list was said to be
                // disconnected then: once is enough.
                let said_already = off && entry.said == Said::Disconnected;
                entry.said = Said::Disconnected;
                entry.welcome = None;
                entry.copy = false;
                if !said_already {
                    entry.why = Some(why.clone());
                    self.tell_remote(RemoteTold::Disconnected { machine, why });
                }
                self.publish();
            }
            // (What a connection still had to say after the page was told
            // that it is gone is dropped: the page asks each thread again
            // from the last event it holds once the machine is back.)
            Piece::Notify(batch) => {
                let mut rest = Vec::with_capacity(batch.len());
                for note in batch {
                    if !self.forwarder.handle_notification(&machine, &note) {
                        rest.push(note);
                    }
                }
                if entry.said == Said::Connected && !rest.is_empty() {
                    self.tell_remote(RemoteTold::Notify { machine, batch: rest });
                }
            }
        }
    }

    fn info(&self) -> ConnectInfo {
        let Some(member) = &self.member else {
            return ConnectInfo { hub: self.hub, refused: self.refused.clone(), ..ConnectInfo::default() };
        };
        let machines = member
            .machines
            .iter()
            .map(|machine| {
                let entry = member.remotes.get(&machine.id);
                let up = entry.is_some_and(|entry| entry.said == Said::Connected);
                let here = machine.id == member.joined.device;
                let reach = match (machine.online, up) {
                    // This computer's own engine is reached directly,
                    // whatever Connect is doing.
                    _ if here => Reach::Up,
                    (false, _) => Reach::Off,
                    (true, true) => Reach::Up,
                    (true, false) => Reach::Down,
                };
                let reading = match entry {
                    _ if here => Some(Reading::Machine),
                    Some(entry) if entry.said == Said::Connected => {
                        Some(if entry.copy { Reading::Copy } else { Reading::Machine })
                    }
                    _ => None,
                };
                // (A copy says what the copy can do; what the machine itself
                // can do is what Connect's list says.)
                let welcome = entry
                    .and_then(|entry| entry.welcome.as_ref())
                    .filter(|_| reach == Reach::Up && reading == Some(Reading::Machine));
                MachineInfo {
                    id: machine.id.clone(),
                    name: machine.name.clone(),
                    online: machine.online,
                    version: welcome
                        .map_or_else(|| machine.version.clone(), |welcome| welcome.version.clone()),
                    capabilities: welcome
                        .map_or_else(|| machine.capabilities.clone(), |welcome| welcome.capabilities.clone()),
                    last_seen: machine.last_seen,
                    here,
                    reach,
                    why: match reach {
                        Reach::Down => entry.and_then(|entry| entry.why.clone()),
                        _ => None,
                    },
                    copy: machine.copy,
                    closed: machine.closed,
                    reading,
                }
            })
            .collect();
        // Only what the link said as this device.
        let shared = self
            .link
            .as_ref()
            .filter(|status| status.device == member.joined.device)
            .and_then(|status| status.shared.as_ref());
        ConnectInfo {
            joined: Some(JoinedInfo {
                address: member.joined.address.clone(),
                name: member.joined.name.clone(),
                device: member.joined.device.clone(),
                machine: member.joined.machine,
            }),
            state: member.phase,
            why: member.why.clone(),
            rights: member.rights,
            hub: self.hub,
            machines,
            shared: shared.map(|shared| SharedHere {
                state: shared.state.clone(),
                why: shared.why.clone(),
                unfit: shared.unfit.clone(),
                failed: shared.failed.clone(),
                refused: shared.refused.clone(),
            }),
            secrets: shared.and_then(|shared| shared.secrets.clone()),
            code: member.code.clone(),
            // (Only a device that may do everything is told; and only while
            // it is connected is the list true.)
            asking: match (member.phase, member.rights) {
                (Phase::Up, Some(Rights::Everything)) => member.asking.clone(),
                _ => Vec::new(),
            },
            letting_in: member.gate.filter(|_| member.phase == Phase::Up),
            refused: None,
        }
    }

    /// Write down what the commands read, and tell the page when it is
    /// not the same again.
    fn publish(&mut self) {
        let info = self.info();
        let changed = {
            let mut view = self.view.lock().unwrap();
            view.session = self.member.as_ref().and_then(|member| member.session.clone());
            view.remotes = match &self.member {
                Some(member) => {
                    member.remotes.iter().map(|(id, entry)| (id.clone(), entry.reached.clone())).collect()
                }
                None => HashMap::new(),
            };
            let changed = view.info != info;
            if changed {
                view.info = info.clone();
            }
            changed
        };
        // (After the view: a request that finds it stopped, and one that
        // waits, end with the same sentence.)
        let ended = (info.joined.is_some() && info.state == Phase::Stopped).then(|| why_stopped(&info));
        self.ended.send_if_modified(|now| {
            let new = *now != ended;
            if new {
                now.clone_from(&ended);
            }
            new
        });
        if changed {
            (self.tell)(Told::Connect(Box::new(info)));
        }
    }
}

/// Whether a line reaches Connect's copy of a machine rather than the
/// machine's engine: the copy says so with its only capability.
fn reads_copy(welcome: &Welcome) -> bool {
    welcome.capabilities.iter().any(|name| name == connect_wire::MIRROR)
}

/// Whether both are the same place in the same Connect.
fn same_place(one: &Joined, other: &Joined) -> bool {
    one.device == other.device && one.address == other.address && one.hub_key == other.hub_key
}

/// Pass on what one machine's connection says, in order; notifications
/// that are already waiting go in one piece, 500 at most (an answer being
/// written arrives as a flood of small ones).
async fn forward(
    machine: String,
    serial: u64,
    mut events: RemoteEvents,
    out: mpsc::UnboundedSender<(String, u64, Piece)>,
) {
    let mut held: Option<RemoteEvent> = None;
    loop {
        let first = match held.take() {
            Some(event) => event,
            None => match events.recv().await {
                Some(event) => event,
                None => return,
            },
        };
        let piece = match first {
            RemoteEvent::Up(welcome) => Piece::Up(welcome),
            RemoteEvent::Down(why) => Piece::Down(why),
            RemoteEvent::Notify(first) => {
                let mut batch = vec![first];
                while batch.len() < BATCH {
                    match events.try_recv() {
                        Ok(RemoteEvent::Notify(next)) => batch.push(next),
                        Ok(other) => {
                            held = Some(other);
                            break;
                        }
                        Err(_) => break,
                    }
                }
                Piece::Notify(batch)
            }
        };
        if out.send((machine.clone(), serial, piece)).is_err() {
            return;
        }
    }
}

pub mod app;
pub mod elsewhere;
pub mod forward;
pub mod listen;

#[cfg(any(test, feature = "testing"))]
pub mod testing;

#[cfg(test)]
mod tests;
