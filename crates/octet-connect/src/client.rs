//! The device's half: joining a Connect, and staying connected to it.
//!
//! [`join`] uses a pairing link once. After that a [`Session`] is the one
//! owner of the outward connection of a joined device: it arrives, keeps
//! the connection, and comes back by itself when it is lost. A window
//! [`Session::open`]s machines; a machine's link takes what comes in
//! ([`Session::incoming`]). Either way the result is a [`Channel`]: the
//! lines of one ordinary window connection to an engine.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use chrono::{DateTime, Utc};
use octet_core::proto::Welcome;
use serde::Serialize;
use serde_json::value::RawValue;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;

use crate::files::Joined;
use crate::keys::{self, Address, Invite, PrivateKey};
use crate::net;
use crate::wire::{
    Answer, Ask, Asking, Down, Inbox, KeyMachine, Kind, Machine, Outbox, PutOutcome, Rights, SharedBody,
    SharedHead, Transport, Up, You, PROTOCOL,
};

/// Said when an address answers without the hub's signature.
pub const NOT_YOUR_CONNECT: &str = "The address answered, but it is not your Connect.";
pub(crate) const LOST: &str = "The connection to Connect was lost.";
pub(crate) const NO_ANSWER: &str = "Connect did not answer.";
pub(crate) const NOT_CONNECTED: &str = "Not connected to Connect right now.";
pub(crate) const REMOVED: &str = "This device was removed from Connect. Join again with a new pairing link.";
pub(crate) const CHANNEL_CLOSED: &str = "The connection to that computer is closed.";
/// Said when something answered a greeting with a plain refusal in place
/// of the hub's `challenge` (Connect refuses a source that tries too often
/// that way, but anyone on the way could send it too): its text is never
/// shown, and the device tries again later.
pub const NOT_TAKING: &str = "Connect is not taking this device's greeting right now. Trying again.";
/// The same for a join, which does not try again by itself.
pub const NOT_TAKING_JOIN: &str =
    "Connect is not taking this device's greeting right now. Wait a minute, then try the link again.";

// ───────────────────────── joining ─────────────────────────

/// What the hub said to a device that joined.
#[derive(Clone, Debug, PartialEq)]
pub struct JoinedAs {
    pub device: String,
    pub name: String,
    pub rights: Rights,
    pub hub_name: String,
    /// The device has to wait to be let in (or, when it was in already,
    /// for the rights it asked for): the code to check on the device that
    /// lets it in. The hub and this device made it each on its own, and
    /// they agree.
    pub waiting: Option<String>,
}

impl JoinedAs {
    /// What to keep in `joined.json` (`files::write_joined`).
    pub fn record(&self, invite: &Invite, machine: bool) -> Joined {
        Joined {
            address: invite.address.clone(),
            hub_key: invite.hub_key.clone(),
            device: self.device.clone(),
            name: self.name.clone(),
            machine,
        }
    }
}

/// Join the Connect a pairing link leads to, as a device called `name`
/// with the key `key` (new, and kept by the caller). `machine`: this
/// computer runs threads for the others.
///
/// The hub must prove that it holds the key the link carries before the
/// code is sent; an address that cannot gets nothing.
pub async fn join(invite: &Invite, name: &str, machine: bool, key: &PrivateKey) -> Result<JoinedAs> {
    join_with(invite, name, machine, key, &Transport::default()).await
}

/// [`join`] with other times than the usual ones.
pub async fn join_with(
    invite: &Invite,
    name: &str,
    machine: bool,
    key: &PrivateKey,
    transport: &Transport,
) -> Result<JoinedAs> {
    // Refused here, before any connection, when Octet would not go there.
    let address = Address::parse(&invite.address)?;
    let (out, mut inbox) = net::dial(&address, transport, CONNECT_WAIT).await?;
    let nonce = keys::nonce();
    let fresh = keys::Fresh::new();
    let seal = fresh.public().to_string();
    out.send(&Up::Knock { nonce: nonce.clone(), seal: seal.clone() });
    let (hub_nonce, hub_seal) =
        match greeted(&mut inbox, transport.dead, &invite.hub_key, &nonce, fresh, &seal).await {
            Ok((hub_nonce, hub_seal, sealed)) => {
                let (sealer, opener) = sealed.device_side();
                out.seal(sealer);
                inbox.seal(opener);
                (hub_nonce, hub_seal)
            }
            Err(Unproved::NoAnswer) => bail!(NO_ANSWER),
            Err(Unproved::NotTaking) => {
                out.cut();
                bail!(NOT_TAKING_JOIN);
            }
            Err(unproved) => {
                out.cut();
                bail!(unproved.why());
            }
        };
    let public_key = key.public();
    let signature = key.sign(&keys::join_text(&hub_nonce, &nonce, &public_key, &seal, &hub_seal));
    // The code shown while this device waits to be let in, if it has to.
    let mine = keys::let_in_code(&invite.hub_key, &public_key, &hub_nonce, &nonce);
    out.send(&Up::Join {
        code: invite.code.clone(),
        name: name.to_string(),
        public_key,
        machine,
        version: octet_core::version().to_string(),
        protocol: PROTOCOL,
        signature,
    });
    loop {
        match next(&mut inbox, transport.dead).await {
            Some(Down::Joined { device, name, rights, hub_name, waiting }) => {
                // A code that is not the one this device made: the join is
                // taken as failed.
                if waiting.as_ref().is_some_and(|code| *code != mine) {
                    bail!(NOT_YOUR_CONNECT);
                }
                return Ok(JoinedAs { device, name, rights, hub_name, waiting });
            }
            Some(Down::Refused { why, .. }) => bail!(why),
            Some(_) => continue,
            None => bail!("Connect went away before it answered. Try again."),
        }
    }
}

async fn next(inbox: &mut Inbox, wait: Duration) -> Option<Down> {
    tokio::time::timeout(wait, inbox.next_known::<Down>()).await.ok().flatten()
}

/// Why a greeting went no further than the hub's `challenge`. Nothing more
/// was sent in any of these cases, and none of them is proven to come from
/// the hub: a session tries again after each, a join fails once. What the
/// other side said is never shown, only these sentences.
enum Unproved {
    NoAnswer,
    /// It answered without a fresh key of its own: an older hub (or
    /// someone on the way pretending to be one).
    Older,
    /// It could not prove it holds the hub's key, or answered with
    /// something else (a plain `refused` among them).
    NotYours,
    /// It proved itself, but its key leaves nothing secret.
    Unsealable,
    /// A plain `refused` came in place of the `challenge`: the hub does
    /// that to a source that tries too often, and so can anyone on the way.
    NotTaking,
}

impl Unproved {
    fn why(&self) -> &'static str {
        match self {
            Unproved::NoAnswer => NO_ANSWER,
            Unproved::Older => crate::hub::TOO_NEW,
            Unproved::NotYours => NOT_YOUR_CONNECT,
            Unproved::Unsealable => LOST,
            Unproved::NotTaking => NOT_TAKING,
        }
    }
}

/// Read the hub's `challenge` and check it: its fresh key must be usable
/// and its signature must be by `hub_key` over both numbers and both fresh
/// keys. Only then are the connection's keys made from them.
async fn greeted(
    inbox: &mut Inbox,
    wait: Duration,
    hub_key: &str,
    nonce: &str,
    fresh: keys::Fresh,
    seal: &str,
) -> Result<(String, String, keys::ConnectionKeys), Unproved> {
    let Some(said) = next(inbox, wait).await else { return Err(Unproved::NoAnswer) };
    let Down::Challenge { nonce: hub_nonce, seal: hub_seal, signature } = said else {
        // (What a plain refusal says is never used.)
        if matches!(said, Down::Refused { channel: None, .. }) {
            return Err(Unproved::NotTaking);
        }
        return Err(Unproved::NotYours);
    };
    if !keys::is_seal(&hub_seal) {
        return Err(Unproved::Older);
    }
    if !keys::verify(hub_key, &keys::hub_text(nonce, &hub_nonce, seal, &hub_seal), &signature) {
        return Err(Unproved::NotYours);
    }
    let salt = keys::seal_salt_text(hub_key, nonce, &hub_nonce, seal, &hub_seal);
    let sealed = fresh.agree(&hub_seal, &salt).ok_or(Unproved::Unsealable)?;
    Ok((hub_nonce, hub_seal, sealed))
}

// ───────────────────────── the waits between tries ─────────────────────────

/// How long to wait before trying again.
#[derive(Clone, Debug)]
pub struct Waits {
    /// The first wait.
    pub first: Duration,
    /// Waits double up to this.
    pub longest: Duration,
    /// A connection that stayed up this long sets the waits back to `first`.
    pub settled: Duration,
}

impl Default for Waits {
    fn default() -> Self {
        Self {
            first: Duration::from_secs(1),
            longest: Duration::from_secs(5 * 60),
            settled: Duration::from_secs(30),
        }
    }
}

/// The calculation of the waits, by itself: they double, each has a
/// random part (half to full), they stop at the longest, and they start
/// over only once a connection has stayed up.
#[derive(Clone, Debug)]
pub struct Backoff {
    waits: Waits,
    next: Duration,
}

impl Backoff {
    pub fn new(waits: Waits) -> Self {
        let next = waits.first;
        Self { waits, next }
    }

    /// The wait before the next try. `up_for`: how long the connection
    /// that was just lost had been up (`None` when none was made).
    /// `chance`: a random number from 0 to 1.
    pub fn wait(&mut self, up_for: Option<Duration>, chance: f64) -> Duration {
        if up_for.is_some_and(|up| up >= self.waits.settled) {
            self.next = self.waits.first;
        }
        let whole = self.next;
        self.next = whole.saturating_mul(2).min(self.waits.longest);
        whole.mul_f64(0.5 + 0.5 * chance.clamp(0.0, 1.0))
    }
}

// ───────────────────────── the session ─────────────────────────

const CONNECT_WAIT: Duration = Duration::from_secs(10);

/// How a [`Session`] is run.
#[derive(Clone, Debug)]
pub struct SessionOptions {
    /// Where the hub is, its public key and this device's id: what
    /// `joined.json` holds.
    pub address: String,
    pub hub_key: String,
    pub device: String,
    /// This device's private key, from the key store.
    pub key: PrivateKey,
    pub kind: Kind,
    /// This Octet's version, and (for a machine) what its engine can do.
    pub version: String,
    pub capabilities: Vec<String>,
    pub transport: Transport,
    pub waits: Waits,
    /// How long connecting may take.
    pub connect_wait: Duration,
    /// How long [`Session::probe`] waits for an answer.
    pub probe_wait: Duration,
    /// For a machine: it is set to *only keep a copy* as the session
    /// starts. [`Session::mirror_only`] says when that changes.
    pub mirror_only: bool,
    /// For a window: it wants the machines' alerts ([`Session::alerts`]).
    pub alerts: bool,
    /// For a window: a quiet connection (slow pings, a long silence
    /// allowed: [`Transport::quiet_ping`], [`Transport::quiet_dead`]).
    pub quiet: bool,
    pub(crate) protocol: u32,
}

impl SessionOptions {
    pub fn new(joined: &Joined, key: PrivateKey, kind: Kind) -> Self {
        Self {
            address: joined.address.clone(),
            hub_key: joined.hub_key.clone(),
            device: joined.device.clone(),
            key,
            kind,
            version: octet_core::version().to_string(),
            capabilities: Vec::new(),
            transport: Transport::default(),
            waits: Waits::default(),
            connect_wait: CONNECT_WAIT,
            probe_wait: Duration::from_secs(3),
            mirror_only: false,
            alerts: false,
            quiet: false,
            protocol: PROTOCOL,
        }
    }
}

/// What the hub says about how new devices come in: in its `welcome`, and
/// again whenever it changes. A hub of before says nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct HubGate {
    /// New devices have to be let in after their pairing link.
    pub approval: bool,
    /// Connect's address is reachable from the whole internet.
    pub public: bool,
}

/// A machine's alert, as the hub passed it to a window that asked
/// ([`Session::alerts`]).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Alert {
    /// Optional unique id for deduplication across reconnects or duplicate lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The machine's device id.
    pub machine: String,
    /// What the machine is called in the Connect.
    pub name: String,
    pub thread: Option<String>,
    pub title: String,
    pub text: String,
}

/// What a session knows, in one value to watch.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Connecting,
    /// Connected: who the hub says this device is, and the machines.
    Up {
        you: You,
        hub_version: String,
        machines: Vec<Machine>,
    },
    /// Not connected: why, and when the next try is.
    Down {
        why: String,
        retry_at: DateTime<Utc>,
    },
    /// Not connected, and not trying any more: why.
    Stopped {
        why: String,
    },
    /// Connected, but not let in yet: the code to check on the device that
    /// lets this one in (or at the server). Nothing can be done meanwhile.
    /// Once let in, the session arrives again at once and is `Up`; refused,
    /// it is `Stopped` and [`Session::turned_away`] says so.
    Waiting {
        code: String,
    },
}

/// The one owner of a joined device's connection to the hub. Dropping it
/// ends the connection.
pub struct Session {
    commands: mpsc::UnboundedSender<Command>,
    state: watch::Receiver<State>,
    incoming: mpsc::UnboundedReceiver<Incoming>,
    mirror: Option<mpsc::UnboundedReceiver<MirrorSaid>>,
    shared: Option<mpsc::UnboundedReceiver<SharedSaid>>,
    only: Arc<Mutex<Only>>,
    asking: watch::Receiver<Vec<Asking>>,
    turned_away: Arc<AtomicBool>,
    gate: watch::Receiver<Option<HubGate>>,
    alerts: Option<mpsc::UnboundedReceiver<Alert>>,
}

/// Whether this machine only keeps a copy, and what the hub was told.
#[derive(Default)]
struct Only {
    on: bool,
    /// The connection that is up, and what the hub was last told on it.
    line: Option<(Outbox, bool)>,
    /// What the hub said it can do when the connection that is up
    /// arrived; `None` while none is.
    hub: Option<Vec<String>>,
}

impl Only {
    /// Tell the hub on the connection that is up, when it does not know.
    fn tell(&mut self) {
        let on = self.on;
        if let Some((out, said)) = &mut self.line {
            if *said != on && out.send(&Up::MirrorOnly { on }) {
                *said = on;
            }
        }
    }
}

/// What a machine hears about the hub's copy of its conversations
/// ([`Session::mirror`]).
pub enum MirrorSaid {
    /// A connection to the hub is up: what that hub can do (it keeps
    /// copies when it lists [`crate::wire::MIRROR`]), and the way to send
    /// it the mirror's messages for as long as this connection lasts.
    Connected { capabilities: Vec<String>, line: MirrorLine },
    /// The last number the hub holds of each of these threads.
    Have(BTreeMap<String, u64>),
    /// The hub stored this thread's events up to this number.
    Ack { thread: String, seq: u64 },
    /// The connection is over; the next begins with `Connected`.
    Lost,
}

/// The way a machine sends the mirror's messages on one connection to the
/// hub. Once that connection is over, nothing sent here goes anywhere.
#[derive(Clone)]
pub struct MirrorLine {
    out: Outbox,
}

impl MirrorLine {
    /// Queue one of the mirror's messages (anything else is not sent).
    /// False when nothing was queued: the connection is over.
    pub fn send(&self, message: &Up) -> bool {
        let mirrors = matches!(
            message,
            Up::MirrorThreads { .. }
                | Up::MirrorEvents { .. }
                | Up::MirrorThread { .. }
                | Up::MirrorReset { .. }
        );
        mirrors && self.out.send(message)
    }

    /// Bytes queued on this connection and not yet written: everything,
    /// the channels' frames included. A connection that falls too far
    /// behind is closed ([`Transport::behind`]).
    pub fn behind(&self) -> usize {
        self.out.behind()
    }

    pub fn is_open(&self) -> bool {
        self.out.is_open()
    }
}

/// What a machine hears from the hub about the set the machines have in
/// common ([`Session::shared`]).
pub enum SharedSaid {
    /// A connection to the hub is up: what that hub can do (it holds the
    /// shared set when it lists [`crate::wire::SHARED`]), what this device
    /// may do there, and the way to send it the shared set's messages for
    /// as long as this connection lasts.
    Connected { capabilities: Vec<String>, rights: Rights, line: SharedLine },
    /// Items as the hub holds them now. `whole`: all of them.
    Heads { heads: Vec<SharedHead>, whole: bool },
    /// The answer to a `shared_get`.
    Items { id: u64, items: Vec<SharedBody> },
    /// The answer to a `shared_put`.
    PutDone { id: u64, counter: u64, outcome: PutOutcome, why: Option<String> },
    /// The network key as the hub knows it (`grants`, see [`crate::grants`]).
    Grants { current: Option<String>, make: bool, mine: Option<String>, wanting: Vec<KeyMachine> },
    /// The connection is over; the next begins with `Connected`.
    Lost,
}

/// The way a machine sends the shared set's messages on one connection to
/// the hub. Once that connection is over, nothing sent here goes anywhere.
#[derive(Clone)]
pub struct SharedLine {
    out: Outbox,
}

impl SharedLine {
    /// Queue one of the shared set's messages (anything else is not
    /// sent). False when nothing was queued: the connection is over.
    pub fn send(&self, message: &Up) -> bool {
        let shared = matches!(
            message,
            Up::SharedList {} | Up::SharedGet { .. } | Up::SharedPut { .. } | Up::Grants { .. }
        );
        shared && self.out.send(message)
    }

    pub fn is_open(&self) -> bool {
        self.out.is_open()
    }
}

enum Command {
    Open {
        machine: String,
        reply: oneshot::Sender<Result<Channel, String>>,
    },
    Ask {
        what: Ask,
        reply: oneshot::Sender<Result<Answer, String>>,
    },
    Probe,
    /// A channel was dropped: (which connection it was on, its number).
    Forget {
        connection: u64,
        channel: u32,
    },
    /// For a machine: pass this alert of its engine to the hub.
    Alert {
        id: Option<String>,
        thread: Option<String>,
        title: String,
        text: String,
    },
    End,
}

impl Session {
    /// Start connecting. Must be called inside a tokio runtime. An address
    /// Octet would not connect to is refused here, before any connection.
    pub fn start(options: SessionOptions) -> Result<Session> {
        let address = Address::parse(&options.address)?;
        if !keys::is_public_key(&options.hub_key) {
            bail!("What Octet kept about your Connect cannot be read. Join again with a new pairing link.");
        }
        let (commands, inbox) = mpsc::unbounded_channel();
        let (state, watching) = watch::channel(State::Connecting);
        let (incoming, taking) = mpsc::unbounded_channel();
        // Only a machine has anything to mirror.
        let (mirror, mirrored) = match options.kind {
            Kind::Machine => {
                let (mirror, mirrored) = mpsc::unbounded_channel();
                (Some(mirror), Some(mirrored))
            }
            Kind::Window => (None, None),
        };
        // And only a machine carries the shared set.
        let (shared, sharing) = match options.kind {
            Kind::Machine => {
                let (shared, sharing) = mpsc::unbounded_channel();
                (Some(shared), Some(sharing))
            }
            Kind::Window => (None, None),
        };
        let only = Arc::new(Mutex::new(Only { on: options.mirror_only, line: None, hub: None }));
        let (asking, asked) = watch::channel(Vec::new());
        let turned_away = Arc::new(AtomicBool::new(false));
        let (gate, gated) = watch::channel(None);
        // Only a window that asked hears alerts.
        let (alerts, alerted) = match (options.kind, options.alerts) {
            (Kind::Window, true) => {
                let (alerts, alerted) = mpsc::unbounded_channel();
                (Some(alerts), Some(alerted))
            }
            _ => (None, None),
        };
        let sides = Sides { mirror, shared, asking, turned_away: turned_away.clone(), gate, alerts };
        tokio::spawn(run(options, address, inbox, commands.clone(), state, incoming, sides, only.clone()));
        Ok(Session {
            commands,
            state: watching,
            incoming: taking,
            mirror: mirrored,
            shared: sharing,
            only,
            asking: asked,
            turned_away,
            gate: gated,
            alerts: alerted,
        })
    }

    /// What the hub said about how new devices come in, on the connection
    /// that is up; `None` while not connected, and from a hub of before.
    pub fn hub_gate(&self) -> Option<HubGate> {
        *self.gate.borrow()
    }

    /// Where [`Session::hub_gate`] changes are heard.
    pub fn hub_gate_changes(&self) -> watch::Receiver<Option<HubGate>> {
        self.gate.clone()
    }

    /// For a window that asked for them (`SessionOptions::alerts`): the
    /// machines' alerts as the hub passes them, connection after
    /// connection. It can be taken once; `None` after that, and for a
    /// session that did not ask.
    pub fn alerts(&mut self) -> Option<mpsc::UnboundedReceiver<Alert>> {
        self.alerts.take()
    }

    /// For a machine: pass an alert of its engine to the hub, on the
    /// connection that is up. While none is it is dropped (the hub keeps no
    /// alert either: the thread itself shows what happened).
    pub fn alert(&self, thread: Option<String>, title: String, text: String) {
        self.alert_with_id(None, thread, title, text);
    }

    /// Same as [`Self::alert`], attaching an optional unique `id` for
    /// deduplication on receiving devices.
    pub fn alert_with_id(&self, id: Option<String>, thread: Option<String>, title: String, text: String) {
        let _ = self.commands.send(Command::Alert { id, thread, title, text });
    }

    /// For a device that may do everything: the devices that wait to be let
    /// in, as the hub said last on the connection that is up (empty while
    /// none waits, and while not connected).
    pub fn asking(&self) -> watch::Receiver<Vec<Asking>> {
        self.asking.clone()
    }

    /// The hub refused this device while it waited to be let in (by hand,
    /// or because nobody let it in in time). The session has stopped; what
    /// this device kept of its Connect (`joined.json`, its key) is to be
    /// forgotten, as after a join that failed.
    pub fn turned_away(&self) -> bool {
        self.turned_away.load(Ordering::SeqCst)
    }

    /// The state, to read now and to wait on for changes.
    pub fn state(&self) -> watch::Receiver<State> {
        self.state.clone()
    }

    /// The state as it is now.
    pub fn now(&self) -> State {
        self.state.borrow().clone()
    }

    /// Wait until connected. An error when the session stopped for good.
    pub async fn up(&self) -> Result<()> {
        let mut state = self.state.clone();
        let reached = state.wait_for(|state| matches!(state, State::Up { .. } | State::Stopped { .. })).await;
        match reached.as_deref() {
            Ok(State::Up { .. }) => Ok(()),
            Ok(State::Stopped { why }) => Err(anyhow!(why.clone())),
            _ => Err(anyhow!(NOT_CONNECTED)),
        }
    }

    /// The computer woke, or the network changed: check the connection
    /// now. It is only made anew when no answer comes in time. While
    /// waiting to try again, the try is made at once.
    pub fn probe(&self) {
        let _ = self.commands.send(Command::Probe);
    }

    fn why_not(&self) -> anyhow::Error {
        why_not(&self.state)
    }

    /// A window reaches a machine (by device id): a connection to its
    /// engine, as if it were on this computer.
    pub async fn open(&self, machine: &str) -> Result<Channel> {
        open(&self.commands, &self.state, machine).await
    }

    /// A way to open machines that can be cloned and handed to another
    /// task (a [`crate::Remote`] keeps one). It works for as long as this
    /// session lives.
    pub fn opener(&self) -> Opener {
        Opener { commands: self.commands.clone(), state: self.state.clone() }
    }

    /// Ask the hub (`devices`, `remove_device`, `pair`). Only a device
    /// that may do everything gets an answer; others get the hub's
    /// sentence as the error.
    pub async fn ask(&self, what: Ask) -> Result<Answer> {
        let (reply, answer) = oneshot::channel();
        self.commands.send(Command::Ask { what, reply }).map_err(|_| self.why_not())?;
        match answer.await {
            Ok(Ok(answer)) => Ok(answer),
            Ok(Err(why)) => Err(anyhow!(why)),
            Err(_) => Err(self.why_not()),
        }
    }

    /// For a machine: what the hub says about its copy of this machine's
    /// conversations, and the way to send it more, connection by
    /// connection. It can be taken once; `None` after that, and for a
    /// window.
    pub fn mirror(&mut self) -> Option<mpsc::UnboundedReceiver<MirrorSaid>> {
        self.mirror.take()
    }

    /// For a machine: what the hub says about the set the machines have
    /// in common, and the way to send it changes, connection by
    /// connection. It can be taken once; `None` after that, and for a
    /// window.
    pub fn shared(&mut self) -> Option<mpsc::UnboundedReceiver<SharedSaid>> {
        self.shared.take()
    }

    /// For a machine: say whether this computer is set to *only keep a
    /// copy* (it lets no other device in). The hub is told at every
    /// connect and whenever this changes, and then answers an `open` to
    /// this machine from its copy. It is queued at once on the connection
    /// that is up, so it reaches the hub before anything said after it.
    pub fn mirror_only(&self, on: bool) {
        if let Ok(mut only) = self.only.lock() {
            only.on = on;
            only.tell();
        }
    }

    /// What the hub said it can do (`mirror`, `shared`, …) when the
    /// connection that is up now arrived; `None` while not connected. For
    /// a window as much as for a machine: a Connect from before something
    /// is told by its absence here, at once.
    pub fn hub_capabilities(&self) -> Option<Vec<String>> {
        self.only.lock().ok().and_then(|only| only.hub.clone())
    }

    /// For a machine: the next window that wants a connection to this
    /// computer's engine. `None` once the session has stopped for good.
    pub async fn incoming(&mut self) -> Option<Incoming> {
        self.incoming.recv().await
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::End);
    }
}

fn why_not(state: &watch::Receiver<State>) -> anyhow::Error {
    match &*state.borrow() {
        State::Stopped { why } => anyhow!(why.clone()),
        _ => anyhow!(NOT_CONNECTED),
    }
}

async fn open(
    commands: &mpsc::UnboundedSender<Command>,
    state: &watch::Receiver<State>,
    machine: &str,
) -> Result<Channel> {
    let (reply, answer) = oneshot::channel();
    commands.send(Command::Open { machine: machine.to_string(), reply }).map_err(|_| why_not(state))?;
    match answer.await {
        Ok(Ok(channel)) => Ok(channel),
        Ok(Err(why)) => Err(anyhow!(why)),
        Err(_) => Err(why_not(state)),
    }
}

/// What a task of its own needs of a [`Session`] to open machines: see
/// [`Session::opener`]. Once the session is gone every `open` fails, and
/// the state no longer changes.
#[derive(Clone)]
pub struct Opener {
    commands: mpsc::UnboundedSender<Command>,
    state: watch::Receiver<State>,
}

impl Opener {
    /// As [`Session::open`].
    pub async fn open(&self, machine: &str) -> Result<Channel> {
        open(&self.commands, &self.state, machine).await
    }

    /// As [`Session::state`].
    pub fn state(&self) -> watch::Receiver<State> {
        self.state.clone()
    }
}

// ───────────────────────── channels ─────────────────────────

enum Item {
    Frame(String),
    Closed(Option<String>),
}

/// The sending half of a [`Channel`]; it can be cloned and moved to
/// another task.
#[derive(Clone)]
pub struct FrameSender {
    out: Outbox,
    channel: u32,
    closed: Arc<AtomicBool>,
}

impl FrameSender {
    /// Send one frame (a `UiFrame` from a window, an `EngineFrame` from a
    /// machine).
    pub fn send<T: Serialize>(&self, frame: &T) -> Result<()> {
        self.send_raw(serde_json::value::to_raw_value(frame)?)
    }

    /// Send one frame that is already JSON text (a line of the engine's
    /// protocol). It travels as it is.
    pub fn send_text(&self, json: &str) -> Result<()> {
        let frame = RawValue::from_string(json.trim().to_string())
            .map_err(|_| anyhow!("That is not a message of Octet's."))?;
        self.send_raw(frame)
    }

    fn send_raw(&self, frame: Box<RawValue>) -> Result<()> {
        if self.closed.load(Ordering::SeqCst) {
            bail!(CHANNEL_CLOSED);
        }
        if !self.out.send(&Up::Frame { channel: self.channel, frame }) {
            bail!(LOST);
        }
        Ok(())
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst) || !self.out.is_open()
    }
}

/// One connection to an engine on another computer, through the hub.
/// Dropping it closes it. It lives as long as the session's connection
/// does: after a reconnect, channels are opened anew.
pub struct Channel {
    /// The `Welcome` of the engine at the other end (for a machine's
    /// link: the one it answered with).
    pub welcome: Welcome,
    sender: FrameSender,
    frames: mpsc::UnboundedReceiver<Item>,
    why: Option<String>,
    commands: mpsc::UnboundedSender<Command>,
    connection: u64,
}

impl Channel {
    /// A sending half of its own, for another task.
    pub fn sender(&self) -> FrameSender {
        self.sender.clone()
    }

    /// Its number on its connection (for tests that write a frame by hand).
    #[cfg(test)]
    pub(crate) fn number(&self) -> u32 {
        self.sender.channel
    }

    pub fn send<T: Serialize>(&self, frame: &T) -> Result<()> {
        self.sender.send(frame)
    }

    pub fn send_text(&self, json: &str) -> Result<()> {
        self.sender.send_text(json)
    }

    /// The next frame, as JSON text, in the order it was sent. `None`
    /// when the channel is closed; [`Channel::why`] then says why.
    pub async fn next(&mut self) -> Option<String> {
        if self.sender.closed.load(Ordering::SeqCst) && self.why.is_some() {
            return None;
        }
        match self.frames.recv().await {
            Some(Item::Frame(frame)) => Some(frame),
            Some(Item::Closed(why)) => {
                self.sender.closed.store(true, Ordering::SeqCst);
                self.why = Some(why.unwrap_or_else(|| "The other side closed the connection.".to_string()));
                None
            }
            None => {
                self.sender.closed.store(true, Ordering::SeqCst);
                self.why = Some(LOST.to_string());
                None
            }
        }
    }

    /// Why the channel closed, once [`Channel::next`] gave `None`.
    pub fn why(&self) -> Option<&str> {
        self.why.as_deref()
    }

    /// Close it. (Dropping it does the same.)
    pub fn close(self) {}

    /// Close it and tell the other side why, in a sentence for the person
    /// there.
    pub fn close_because(self, why: &str) {
        if !self.sender.closed.swap(true, Ordering::SeqCst) {
            self.sender.out.send(&Up::Closed { channel: self.sender.channel, why: Some(why.to_string()) });
        }
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        if !self.sender.closed.swap(true, Ordering::SeqCst) {
            self.sender.out.send(&Up::Close { channel: self.sender.channel });
        }
        let _ =
            self.commands.send(Command::Forget { connection: self.connection, channel: self.sender.channel });
    }
}

/// A window that wants a connection to this machine's engine. Answer it
/// with [`Incoming::accept`] or [`Incoming::refuse`]; dropping it refuses.
pub struct Incoming {
    /// Who asks: the device's id and name, and what it may do. The link
    /// holds every request to these rights.
    pub device: String,
    pub name: String,
    pub rights: Rights,
    parts: Option<Parts>,
}

struct Parts {
    sender: FrameSender,
    frames: mpsc::UnboundedReceiver<Item>,
    commands: mpsc::UnboundedSender<Command>,
    connection: u64,
}

impl Incoming {
    /// Take it: `welcome` is what this computer's engine answered to the
    /// link's own `Hello`.
    pub fn accept(mut self, welcome: &Welcome) -> Result<Channel> {
        let Some(parts) = self.parts.take() else { bail!(CHANNEL_CLOSED) };
        let channel = Channel {
            welcome: welcome.clone(),
            sender: parts.sender,
            frames: parts.frames,
            why: None,
            commands: parts.commands,
            connection: parts.connection,
        };
        let opened = Up::Opened { channel: channel.sender.channel, welcome: serde_json::to_value(welcome)? };
        if !channel.sender.out.send(&opened) {
            bail!(LOST);
        }
        Ok(channel)
    }

    /// Do not take it; `why` is a sentence for the person at the window.
    pub fn refuse(mut self, why: &str) {
        self.refuse_with(why);
    }

    fn refuse_with(&mut self, why: &str) {
        if let Some(parts) = self.parts.take() {
            parts.sender.closed.store(true, Ordering::SeqCst);
            parts.sender.out.send(&Up::Refused { channel: parts.sender.channel, why: why.to_string() });
            let _ = parts
                .commands
                .send(Command::Forget { connection: parts.connection, channel: parts.sender.channel });
        }
    }
}

impl Drop for Incoming {
    fn drop(&mut self) {
        self.refuse_with("That computer could not open the connection.");
    }
}

// ───────────────────────── the task that owns the connection ─────────────────────────

enum Failed {
    /// Try again later.
    Retry(String),
    /// The hub said no: trying again would not help.
    Stop(String),
}

struct Arrived {
    out: Outbox,
    inbox: Inbox,
    you: You,
    hub_version: String,
    machines: Vec<Machine>,
    capabilities: Vec<String>,
    /// What the greeting said about only keeping a copy.
    mirror_only: bool,
    gate: Option<HubGate>,
}

/// What a greeting that went through came to.
enum Arrival {
    In(Arrived),
    /// The device has not been let in yet: it waits on this connection.
    Outside {
        out: Outbox,
        inbox: Inbox,
        code: String,
    },
}

async fn arrive(options: &SessionOptions, address: &Address, only: &Mutex<Only>) -> Result<Arrival, Failed> {
    let (out, mut inbox) = net::dial(address, &options.transport, options.connect_wait)
        .await
        .map_err(|err| Failed::Retry(err.to_string()))?;
    let wait = options.transport.dead;
    let nonce = keys::nonce();
    let fresh = keys::Fresh::new();
    let seal = fresh.public().to_string();
    let mirror_only = options.kind == Kind::Machine && only.lock().is_ok_and(|only| only.on);
    // (Only a window asks for alerts or is quiet.)
    let window = options.kind == Kind::Window;
    let quiet = window && options.quiet;
    if quiet {
        out.quiet();
    }
    out.send(&Up::Hello {
        kind: options.kind,
        device: options.device.clone(),
        version: options.version.clone(),
        protocol: options.protocol,
        capabilities: options.capabilities.clone(),
        nonce: nonce.clone(),
        mirror_only,
        seal: seal.clone(),
        alerts: window && options.alerts,
        quiet,
    });
    // The hub proves itself first. Without that nothing more is sent, and
    // nothing it says is believed; with it, everything after is sealed.
    let (hub_nonce, hub_seal) = match greeted(&mut inbox, wait, &options.hub_key, &nonce, fresh, &seal).await
    {
        Ok((hub_nonce, hub_seal, sealed)) => {
            let (sealer, opener) = sealed.device_side();
            out.seal(sealer);
            inbox.seal(opener);
            (hub_nonce, hub_seal)
        }
        Err(Unproved::NoAnswer) => return Err(Failed::Retry(NO_ANSWER.to_string())),
        // Nothing unproven stops the session for good: an older hub's
        // challenge cannot be checked, so anyone on the way could have
        // sent it. It is said (`TOO_NEW`) while down, and tried again.
        Err(unproved) => {
            out.cut();
            return Err(Failed::Retry(unproved.why().to_string()));
        }
    };
    let proof = keys::device_text(&hub_nonce, &nonce, options.kind, &options.device, &seal, &hub_seal);
    out.send(&Up::Proof { signature: options.key.sign(&proof) });
    loop {
        match next(&mut inbox, wait).await {
            Some(Down::Welcome { hub_version, you, machines, capabilities, approval, public }) => {
                let gate = match (approval, public) {
                    (Some(approval), Some(public)) => Some(HubGate { approval, public }),
                    _ => None,
                };
                return Ok(Arrival::In(Arrived {
                    out,
                    inbox,
                    you,
                    hub_version,
                    machines,
                    capabilities,
                    mirror_only,
                    gate,
                }));
            }
            Some(Down::Waiting { code }) => return Ok(Arrival::Outside { out, inbox, code }),
            Some(Down::Refused { why, .. }) => return Err(Failed::Stop(why)),
            Some(_) => continue,
            None => return Err(Failed::Retry(NO_ANSWER.to_string())),
        }
    }
}

/// How a connection ended.
enum Ended {
    /// The session was dropped.
    Dropped,
    Stopped(String),
    /// `at_once`: try again without waiting (a probe got no answer).
    Lost {
        why: String,
        at_once: bool,
    },
}

fn refuse(command: Command, why: &str) {
    match command {
        Command::Open { reply, .. } => {
            let _ = reply.send(Err(why.to_string()));
        }
        Command::Ask { reply, .. } => {
            let _ = reply.send(Err(why.to_string()));
        }
        Command::Probe | Command::Forget { .. } | Command::Alert { .. } | Command::End => {}
    }
}

/// The sides of a machine's session that are not channels: where what the
/// hub says about the mirror and about the shared set goes.
struct Sides {
    mirror: Option<mpsc::UnboundedSender<MirrorSaid>>,
    shared: Option<mpsc::UnboundedSender<SharedSaid>>,
    /// Who waits to be let in, as the hub says it.
    asking: watch::Sender<Vec<Asking>>,
    /// Set when the hub refused this device while it waited.
    turned_away: Arc<AtomicBool>,
    /// How new devices come in, as the hub says it.
    gate: watch::Sender<Option<HubGate>>,
    /// Where the machines' alerts go, for a window that asked.
    alerts: Option<mpsc::UnboundedSender<Alert>>,
}

/// How waiting to be let in ended.
enum Outcome {
    LetIn,
    /// Refused (by hand, or too late): the hub's sentence.
    Refused(String),
    /// The hub said something else that ends it for good.
    Stopped(String),
    Dropped,
    Lost {
        why: String,
        at_once: bool,
    },
}

/// Wait on a connection until the hub lets this device in, or refuses it.
/// Nothing can be done meanwhile: an `open` or a question is answered with
/// a sentence here, without asking the hub.
async fn wait_outside(
    out: &Outbox,
    mut inbox: Inbox,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    probe_wait: Duration,
) -> Outcome {
    let mut probe: Option<(Instant, u64)> = None;
    loop {
        let probe_by = probe.map(|(by, _)| by);
        tokio::select! {
            text = inbox.next() => match text {
                None => return Outcome::Lost { why: LOST.to_string(), at_once: false },
                Some(text) => match serde_json::from_str::<Down>(&text) {
                    Ok(Down::LetIn {}) => return Outcome::LetIn,
                    Ok(Down::Refused { channel: None, why }) => return Outcome::Refused(why),
                    Ok(Down::Removed {}) => return Outcome::Stopped(REMOVED.to_string()),
                    _ => {}
                },
            },
            command = commands.recv() => match command {
                Some(Command::End) | None => return Outcome::Dropped,
                Some(Command::Probe) => {
                    if probe.is_none() {
                        probe = Some((Instant::now() + probe_wait, out.heard()));
                        out.ping();
                    }
                }
                Some(command) => refuse(command, crate::hub::NOT_IN_YET),
            },
            _ = async {
                match probe_by {
                    Some(by) => tokio::time::sleep_until(by).await,
                    None => std::future::pending().await,
                }
            } => {
                let heard_then = probe.take().map(|(_, heard)| heard);
                if heard_then == Some(out.heard()) {
                    return Outcome::Lost { why: NO_ANSWER.to_string(), at_once: true };
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run(
    options: SessionOptions,
    address: Address,
    mut commands: mpsc::UnboundedReceiver<Command>,
    handle: mpsc::UnboundedSender<Command>,
    state: watch::Sender<State>,
    incoming: mpsc::UnboundedSender<Incoming>,
    sides: Sides,
    only: Arc<Mutex<Only>>,
) {
    let Sides { mut mirror, mut shared, asking, turned_away, gate, alerts } = sides;
    let mut backoff = Backoff::new(options.waits.clone());
    let mut connection: u64 = 0;
    loop {
        state.send_replace(State::Connecting);
        let arrived = {
            let arriving = arrive(&options, &address, &only);
            tokio::pin!(arriving);
            loop {
                tokio::select! {
                    arrived = &mut arriving => break arrived,
                    command = commands.recv() => match command {
                        Some(Command::End) | None => return,
                        Some(command) => refuse(command, NOT_CONNECTED),
                    },
                }
            }
        };
        let (why, up_for, at_once) = match arrived {
            Ok(Arrival::Outside { out, inbox, code }) => {
                let since = Instant::now();
                state.send_replace(State::Waiting { code });
                match wait_outside(&out, inbox, &mut commands, options.probe_wait).await {
                    Outcome::LetIn => {
                        out.close();
                        continue;
                    }
                    Outcome::Refused(why) => {
                        out.close();
                        turned_away.store(true, Ordering::SeqCst);
                        state.send_replace(State::Stopped { why });
                        return;
                    }
                    Outcome::Stopped(why) => {
                        out.close();
                        state.send_replace(State::Stopped { why });
                        return;
                    }
                    Outcome::Dropped => {
                        out.close();
                        return;
                    }
                    Outcome::Lost { why, at_once } => {
                        out.cut();
                        (why, Some(since.elapsed()), at_once)
                    }
                }
            }
            Ok(Arrival::In(arrived)) => {
                let since = Instant::now();
                connection += 1;
                let rights = arrived.you.rights;
                // (Before the state: whoever sees `Up` sees these too.)
                if let Ok(mut only) = only.lock() {
                    only.hub = Some(arrived.capabilities.clone());
                }
                gate.send_replace(arrived.gate);
                state.send_replace(State::Up {
                    you: arrived.you,
                    hub_version: arrived.hub_version,
                    machines: arrived.machines,
                });
                // What changed while the greeting was under way is said now.
                if options.kind == Kind::Machine {
                    if let Ok(mut only) = only.lock() {
                        only.line = Some((arrived.out.clone(), arrived.mirror_only));
                        only.tell();
                    }
                }
                // (The mirror's side of the session was dropped: nothing is kept for it.)
                if mirror.as_ref().is_some_and(|mirror| mirror.is_closed()) {
                    mirror = None;
                }
                if shared.as_ref().is_some_and(|shared| shared.is_closed()) {
                    shared = None;
                }
                if let Some(shared) = &shared {
                    let line = SharedLine { out: arrived.out.clone() };
                    let capabilities = arrived.capabilities.clone();
                    let _ = shared.send(SharedSaid::Connected { capabilities, rights, line });
                }
                if let Some(mirror) = &mirror {
                    let line = MirrorLine { out: arrived.out.clone() };
                    let _ = mirror.send(MirrorSaid::Connected { capabilities: arrived.capabilities, line });
                }
                let mut live = Live {
                    connection,
                    out: arrived.out,
                    routes: HashMap::new(),
                    opening: HashMap::new(),
                    asking: HashMap::new(),
                    next_channel: 0,
                    next_ask: 0,
                    handle: handle.clone(),
                    incoming: incoming.clone(),
                    mirror: mirror.clone(),
                    shared: shared.clone(),
                    state: &state,
                    probe: None,
                    probe_wait: options.probe_wait,
                    who_waits: &asking,
                    gate: &gate,
                    alerts: alerts.clone(),
                    machine: options.kind == Kind::Machine,
                };
                let ended = live.run(arrived.inbox, &mut commands).await;
                asking.send_if_modified(|list| {
                    let had = !list.is_empty();
                    list.clear();
                    had
                });
                gate.send_replace(None);
                let said = match &ended {
                    Ended::Dropped => LOST,
                    Ended::Stopped(why) | Ended::Lost { why, .. } => why.as_str(),
                };
                live.end(said);
                if let Ok(mut only) = only.lock() {
                    only.line = None;
                    only.hub = None;
                }
                if let Some(mirror) = &mirror {
                    let _ = mirror.send(MirrorSaid::Lost);
                }
                if let Some(shared) = &shared {
                    let _ = shared.send(SharedSaid::Lost);
                }
                match ended {
                    Ended::Dropped => {
                        live.out.close();
                        return;
                    }
                    Ended::Stopped(why) => {
                        live.out.close();
                        state.send_replace(State::Stopped { why });
                        return;
                    }
                    Ended::Lost { why, at_once } => {
                        live.out.cut();
                        (why, Some(since.elapsed()), at_once)
                    }
                }
            }
            Err(Failed::Stop(why)) => {
                state.send_replace(State::Stopped { why });
                return;
            }
            Err(Failed::Retry(why)) => (why, None, false),
        };
        if at_once {
            continue;
        }
        let wait = backoff.wait(up_for, keys::chance());
        let retry_at =
            Utc::now() + chrono::Duration::from_std(wait).unwrap_or_else(|_| chrono::Duration::zero());
        state.send_replace(State::Down { why, retry_at });
        let waiting = tokio::time::sleep(wait);
        tokio::pin!(waiting);
        loop {
            tokio::select! {
                _ = &mut waiting => break,
                command = commands.recv() => match command {
                    Some(Command::End) | None => return,
                    Some(Command::Probe) => break,
                    Some(command) => refuse(command, NOT_CONNECTED),
                },
            }
        }
    }
}

/// An `open` under way: who waits for it, and where its frames will come.
type Opening = (oneshot::Sender<Result<Channel, String>>, mpsc::UnboundedReceiver<Item>);

/// One connection that is up.
struct Live<'a> {
    connection: u64,
    out: Outbox,
    /// Channel number → where its frames go.
    routes: HashMap<u32, mpsc::UnboundedSender<Item>>,
    /// Opens the hub has not answered yet.
    opening: HashMap<u32, Opening>,
    asking: HashMap<u64, oneshot::Sender<Result<Answer, String>>>,
    next_channel: u32,
    next_ask: u64,
    handle: mpsc::UnboundedSender<Command>,
    incoming: mpsc::UnboundedSender<Incoming>,
    mirror: Option<mpsc::UnboundedSender<MirrorSaid>>,
    shared: Option<mpsc::UnboundedSender<SharedSaid>>,
    state: &'a watch::Sender<State>,
    /// A probe under way: (answer by, what had been heard when it began).
    probe: Option<(Instant, u64)>,
    probe_wait: Duration,
    who_waits: &'a watch::Sender<Vec<Asking>>,
    gate: &'a watch::Sender<Option<HubGate>>,
    alerts: Option<mpsc::UnboundedSender<Alert>>,
    /// This is a machine's session (only a machine passes alerts up).
    machine: bool,
}

impl Live<'_> {
    async fn run(&mut self, mut inbox: Inbox, commands: &mut mpsc::UnboundedReceiver<Command>) -> Ended {
        loop {
            let probe_by = self.probe.map(|(by, _)| by);
            tokio::select! {
                text = inbox.next() => match text {
                    None => return Ended::Lost { why: LOST.to_string(), at_once: false },
                    // What this build does not know is skipped.
                    Some(text) => if let Ok(message) = serde_json::from_str::<Down>(&text) {
                        if let Some(ended) = self.down(message) {
                            return ended;
                        }
                    },
                },
                command = commands.recv() => match command {
                    Some(Command::End) | None => return Ended::Dropped,
                    Some(command) => self.command(command),
                },
                _ = async {
                    match probe_by {
                        Some(by) => tokio::time::sleep_until(by).await,
                        None => std::future::pending().await,
                    }
                } => {
                    let heard_then = self.probe.take().map(|(_, heard)| heard);
                    if heard_then == Some(self.out.heard()) {
                        return Ended::Lost { why: NO_ANSWER.to_string(), at_once: true };
                    }
                }
            }
        }
    }

    fn sender(&self, channel: u32) -> FrameSender {
        FrameSender { out: self.out.clone(), channel, closed: Arc::new(AtomicBool::new(false)) }
    }

    fn command(&mut self, command: Command) {
        match command {
            Command::Open { machine, reply } => {
                self.next_channel += 1;
                let channel = self.next_channel;
                let (route, frames) = mpsc::unbounded_channel();
                if !self.out.send(&Up::Open { channel, machine }) {
                    let _ = reply.send(Err(LOST.to_string()));
                    return;
                }
                self.routes.insert(channel, route);
                self.opening.insert(channel, (reply, frames));
            }
            Command::Ask { what, reply } => {
                self.next_ask += 1;
                if !self.out.send(&Up::Ask { id: self.next_ask, what }) {
                    let _ = reply.send(Err(LOST.to_string()));
                    return;
                }
                self.asking.insert(self.next_ask, reply);
            }
            Command::Probe => {
                if self.probe.is_none() {
                    self.probe = Some((Instant::now() + self.probe_wait, self.out.heard()));
                    self.out.ping();
                }
            }
            Command::Forget { connection, channel } => {
                if connection == self.connection {
                    self.routes.remove(&channel);
                }
            }
            Command::Alert { id, thread, title, text } => {
                if self.machine {
                    self.out.send(&Up::Alert { id, thread, title, text });
                }
            }
            Command::End => {}
        }
    }

    fn down(&mut self, message: Down) -> Option<Ended> {
        match message {
            Down::Machines { machines: list } => {
                self.state.send_modify(|state| {
                    if let State::Up { machines, .. } = state {
                        *machines = list;
                    }
                });
            }
            Down::Removed {} => return Some(Ended::Stopped(REMOVED.to_string())),
            // Given the rights it asked for: the hub closes this connection,
            // and the device arrives again at once, with them.
            Down::LetIn {} => return Some(Ended::Lost { why: LOST.to_string(), at_once: true }),
            Down::Asking { devices } => {
                self.who_waits.send_replace(devices);
            }
            Down::Gate { approval, public } => {
                self.gate.send_replace(Some(HubGate { approval, public }));
            }
            Down::Alert { id, machine, name, thread, title, text } => {
                if let Some(alerts) = &self.alerts {
                    let _ = alerts.send(Alert { id, machine, name, thread, title, text });
                }
            }
            Down::Opened { channel, welcome } => {
                let (reply, frames) = self.opening.remove(&channel)?;
                let sender = self.sender(channel);
                match serde_json::from_value::<Welcome>(welcome) {
                    Ok(welcome) => {
                        let channel = Channel {
                            welcome,
                            sender,
                            frames,
                            why: None,
                            commands: self.handle.clone(),
                            connection: self.connection,
                        };
                        // (If nobody waits for it any more it is dropped, and so closed.)
                        let _ = reply.send(Ok(channel));
                    }
                    Err(_) => {
                        self.routes.remove(&channel);
                        self.out.send(&Up::Close { channel });
                        let _ =
                            reply
                                .send(Err("That computer answered in a way this Octet does not understand."
                                    .to_string()));
                    }
                }
            }
            Down::Refused { channel: Some(channel), why } => {
                self.routes.remove(&channel);
                if let Some((reply, _)) = self.opening.remove(&channel) {
                    let _ = reply.send(Err(why));
                }
            }
            Down::Open { channel, device, name, rights } => {
                let (route, frames) = mpsc::unbounded_channel();
                self.routes.insert(channel, route);
                let asked = Incoming {
                    device,
                    name,
                    rights,
                    parts: Some(Parts {
                        sender: self.sender(channel),
                        frames,
                        commands: self.handle.clone(),
                        connection: self.connection,
                    }),
                };
                // (Nobody takes them: it is dropped, and so refused.)
                let _ = self.incoming.send(asked);
            }
            Down::Frame { channel, frame } => {
                if let Some(route) = self.routes.get(&channel) {
                    let text: Box<str> = frame.into();
                    if route.send(Item::Frame(text.into())).is_err() {
                        self.routes.remove(&channel);
                    }
                }
            }
            Down::Close { channel } => self.closed(channel, None),
            Down::Closed { channel, why } => self.closed(channel, why),
            Down::Answer { id, ok, err } => {
                if let Some(reply) = self.asking.remove(&id) {
                    let _ = reply.send(match (ok, err) {
                        (Some(answer), _) => Ok(answer),
                        (None, Some(why)) => Err(why),
                        (None, None) => Err(NO_ANSWER.to_string()),
                    });
                }
            }
            Down::MirrorHave { threads } => {
                if let Some(mirror) = &self.mirror {
                    let _ = mirror.send(MirrorSaid::Have(threads));
                }
            }
            Down::MirrorAck { thread, seq } => {
                if let Some(mirror) = &self.mirror {
                    let _ = mirror.send(MirrorSaid::Ack { thread, seq });
                }
            }
            Down::SharedHeads { heads, whole } => {
                if let Some(shared) = &self.shared {
                    let _ = shared.send(SharedSaid::Heads { heads, whole });
                }
            }
            Down::SharedItems { id, items } => {
                if let Some(shared) = &self.shared {
                    let _ = shared.send(SharedSaid::Items { id, items });
                }
            }
            Down::SharedPutDone { id, counter, outcome, why } => {
                if let Some(shared) = &self.shared {
                    let _ = shared.send(SharedSaid::PutDone { id, counter, outcome, why });
                }
            }
            Down::Grants { current, make, mine, wanting } => {
                if let Some(shared) = &self.shared {
                    let _ = shared.send(SharedSaid::Grants { current, make, mine, wanting });
                }
            }
            // The greeting is over; these mean nothing here.
            Down::Refused { channel: None, .. }
            | Down::Challenge { .. }
            | Down::Welcome { .. }
            | Down::Joined { .. }
            | Down::Waiting { .. } => {}
        }
        None
    }

    fn closed(&mut self, channel: u32, why: Option<String>) {
        if let Some((reply, _)) = self.opening.remove(&channel) {
            let _ = reply.send(Err(why.clone().unwrap_or_else(|| CHANNEL_CLOSED.to_string())));
        }
        if let Some(route) = self.routes.remove(&channel) {
            let _ = route.send(Item::Closed(why));
        }
    }

    /// The connection is over: everything that hung on it is told.
    fn end(&mut self, why: &str) {
        for (_, (reply, _)) in self.opening.drain() {
            let _ = reply.send(Err(why.to_string()));
        }
        for (_, route) in self.routes.drain() {
            let _ = route.send(Item::Closed(Some(why.to_string())));
        }
        for (_, reply) in self.asking.drain() {
            let _ = reply.send(Err(why.to_string()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_waits() {
        let waits = Waits::default();
        let secs = Duration::from_secs;
        // They double and stop at five minutes (the random part at its fullest).
        let mut backoff = Backoff::new(waits.clone());
        let whole: Vec<u64> = (0..12).map(|_| backoff.wait(None, 1.0).as_secs()).collect();
        assert_eq!(whole, [1, 2, 4, 8, 16, 32, 64, 128, 256, 300, 300, 300]);
        // The random part: half to full.
        let mut backoff = Backoff::new(waits.clone());
        assert_eq!(backoff.wait(None, 0.0), Duration::from_millis(500));
        assert_eq!(backoff.wait(None, 0.5), Duration::from_millis(1500));
        assert_eq!(backoff.wait(None, 1.0), secs(4));
        assert_eq!(backoff.wait(None, 7.0), secs(8), "a chance out of range is not more than full");
        // A connection that was up, but not for long, does not start them over.
        assert_eq!(backoff.wait(Some(secs(29)), 1.0), secs(16));
        assert_eq!(backoff.wait(Some(Duration::ZERO), 1.0), secs(32));
        // One that stayed up for 30 seconds does.
        assert_eq!(backoff.wait(Some(secs(30)), 1.0), secs(1));
        assert_eq!(backoff.wait(None, 1.0), secs(2));
        assert_eq!(backoff.wait(Some(secs(3600)), 0.0), Duration::from_millis(500));
    }
}
