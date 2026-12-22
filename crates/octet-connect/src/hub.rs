//! The hub: the one place the user's devices connect to.
//!
//! It listens on 127.0.0.1 only (what faces the network is put in front
//! of it by the user: `tailscale serve`), knows who may come in, and
//! passes messages between windows and machines without looking into
//! them. It serves no pages.
//!
//! A machine that cannot answer itself (it is off, or it said it only
//! keeps a copy: `mirror_only`) is answered for from the hub's copy of its
//! conversations, where there is one: the hub says `opened` itself and a
//! task of its own serves that channel from the mirror's files (`copy.rs`).
//! Such a channel is closed, with a sentence, as soon as the machine can
//! answer itself again.
//!
//! One task owns everything the hub knows (`State`) and takes messages;
//! it never waits on a device: sending is queueing (`wire::Outbox`), and a
//! device that falls too far behind is closed. Each connection has a task
//! of its own that does the greeting and then hands on what arrives.

use std::collections::{BTreeSet, HashMap};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use chrono::Utc;
use octet_core::ipc;
use octet_core::paths::Paths;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

use crate::admin::{self, Connected, Published, Question, Reply, Status};
use crate::copy;
use crate::files::{self, DeviceRecord, HubFile, Waiting};
use crate::gate::{Gate, Source};
pub use crate::gate::{Limits, TOO_MANY_FAILED, TOO_MANY_TRIES};
use crate::grants::{self, Grants, Held};
use crate::keys::{self, Address, Invite, PrivateKey};
use crate::mirror::Mirror;
use crate::shared::{self, Shared, Who};
use crate::tunnel::{Cloudflare, Tunnel};
use crate::wire::{
    self, Answer, Ask, Asking, Device, DeviceWaiting, Down, Grant, KeyMachine, Kind, Machine, Outbox,
    PutOutcome, Rights, SharedHead, Transport, Tries, Up, You, PROTOCOL,
};

pub(crate) const NOT_SET_UP: &str =
    "Connect is not set up on this computer yet. Run `octet connect setup` first.";
pub(crate) const ALREADY_RUNNING: &str = "Connect is already running on this computer.";
pub(crate) const UNKNOWN_DEVICE: &str =
    "This Connect does not know this device (any more). Join again with a new pairing link.";
pub(crate) const WRONG_KEY: &str =
    "This device could not prove who it is. Join again with a new pairing link.";
pub(crate) const TOO_OLD: &str =
    "The Octet on this device is too old for this Connect. Update Octet on this device.";
pub(crate) const TOO_NEW: &str =
    "This Connect is older than the Octet on this device. Update Octet on the server.";
pub(crate) const BAD_CODE: &str =
    "That pairing link cannot be used (any more). Make a new one with `octet connect pair`.";
pub(crate) const BAD_JOIN: &str =
    "This device could not show that the key it sent is its own. Try joining again.";
pub(crate) const NOT_A_MACHINE: &str =
    "This device joined as a window only, not as a computer that runs threads. Join again to change that.";
pub(crate) const LOOK_ONLY: &str =
    "This device may only look. Managing devices needs a device that may do everything.";
pub(crate) const NO_ADDRESS: &str = "This Connect has no address yet that other devices can reach. \
     Run `octet connect setup` to give it one, then pair again.";
pub(crate) const NO_SHARED: &str = "This Connect does not share settings between your computers.";
pub(crate) const THIS_COMPUTER: &str = "That is this computer.";
pub(crate) const NO_KEY_HERE: &str =
    "This computer does not have the key for sharing secrets yet, so it cannot \
     make a new one. Run this on one of your computers that has it (octet connect status says which).";
pub(crate) const NOT_KEY_MACHINE: &str =
    "Only a computer that runs threads and may do everything can hold the key for sharing secrets.";
pub(crate) const OLD_KEY: &str =
    "It is sealed with a key for sharing secrets that is not your computers' current one.";
pub(crate) const NOT_PART: &str = "That computer is not part of your Connect.";
pub(crate) const NO_APP: &str = "This Connect does not keep the phone app.";
/// To a device that waited, when it was refused.
pub const NOT_LET_IN: &str = "This device was not let in.";
/// To a device that waited, when nobody let it in in time.
pub const LET_IN_TOO_LATE: &str = "Nobody let this device in within ten minutes. Ask for a new pairing link.";
/// To a device that joins while as many wait as may.
pub const TOO_MANY_WAITING: &str =
    "Too many devices are waiting to be let in. Let them in or refuse them first.";
/// `set_approval {on: false}` while the address is public.
pub const ALWAYS_LET_IN: &str = "Connect is on a public address, so new devices always have to be let in.";
/// What a device that has not been let in yet is answered, whatever it asks.
pub const NOT_IN_YET: &str = "This device has not been let in yet.";

/// The sentence for a device, by id or by name, that does not wait.
fn not_waiting(wanted: &str) -> String {
    format!("No device is waiting to be let in as {wanted}.")
}

/// Why the computer the hub runs on is not removed from it.
pub fn runs_on(name: &str) -> String {
    format!(
        "Connect runs on {name}, so {name} cannot be removed from it. To take Connect off that computer, run there: octet connect remove"
    )
}

/// How the hub is run.
#[derive(Clone, Debug)]
pub struct HubOptions {
    pub paths: Paths,
    /// The hub's private key, from the key store. Its public half must be
    /// the one in `hub.json`.
    pub key: PrivateKey,
    /// Listen on this port of 127.0.0.1 instead of `hub.json`'s. 0 lets
    /// the system choose (see [`Hub::port`]).
    pub port: Option<u16>,
    pub transport: Transport,
    /// How long a pairing link can be used.
    pub code_life: Duration,
    /// How long a machine has to answer an `open`.
    pub open_wait: Duration,
    /// `last_seen` of connected devices is written this often at most.
    pub seen_every: Duration,
    /// Keep a copy of every machine's conversations (`connect/mirror`),
    /// and say so in the `welcome`. Off, the hub is one from before the
    /// mirror: it says nothing and takes none of its messages.
    pub mirror: bool,
    /// Hold the set the machines have in common (`connect/shared`), and
    /// say so in the `welcome`. Off, the hub is one from before it.
    pub shared: bool,
    /// Hand out the phone app kept under `connect/app/` ([`crate::app`]),
    /// and say so in the `welcome`. Off, the hub is one from before it.
    pub app: bool,
    /// How many greetings, how often, and how many may wait.
    pub limits: Limits,
    /// How long a device waits to be let in before it is refused.
    pub let_in_life: Duration,
    /// What runs the tunnel in front of the hub while it is published
    /// (`cloudflare` in `hub.json`). `None`: this hub runs none, and
    /// `publish` is refused.
    pub tunnel: Option<Arc<dyn Tunnel>>,
}

impl HubOptions {
    pub fn new(paths: Paths, key: PrivateKey) -> Self {
        Self {
            paths,
            key,
            port: None,
            transport: Transport::default(),
            code_life: Duration::from_secs(5 * 60),
            open_wait: Duration::from_secs(10),
            seen_every: Duration::from_secs(60),
            mirror: true,
            shared: true,
            app: true,
            limits: Limits::default(),
            let_in_life: Duration::from_secs(10 * 60),
            tunnel: None,
        }
    }
}

/// `publish` to a hub that runs no tunnel.
pub const NO_TUNNEL: &str =
    "This Connect cannot run a tunnel. Start it again: octet connect stop, then octet connect start";
/// `set_address` while Connect is published.
fn published_at(name: &str) -> String {
    format!("Connect is published at {name}. To give it another address, unpublish it first: octet connect unpublish")
}

/// A running hub. Dropping it stops it.
pub struct Hub {
    port: u16,
    events: mpsc::UnboundedSender<Event>,
    owner: Option<JoinHandle<()>>,
}

impl Hub {
    /// The port on 127.0.0.1 that was taken.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Tell it to stop. [`Hub::wait`] returns once it has.
    pub fn stop(&self) {
        let _ = self.events.send(Event::Stop);
    }

    /// Until the hub has stopped (by [`Hub::stop`] or the admin line's
    /// `stop`).
    pub async fn wait(mut self) {
        if let Some(owner) = self.owner.take() {
            let _ = owner.await;
        }
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Run the hub until it is told to stop.
pub async fn serve(options: HubOptions) -> Result<()> {
    start(options).await?.wait().await;
    Ok(())
}

/// Start the hub and give back a handle to it: its port, and stopping it.
pub async fn start(options: HubOptions) -> Result<Hub> {
    let paths = options.paths.clone();
    let Some(hub_file) = files::read_hub(&paths)? else { bail!(NOT_SET_UP) };
    if hub_file.public_key != options.key.public() {
        bail!("The key Octet kept for this Connect is not the one in its settings. Run `octet connect setup` again.");
    }
    let devices = files::read_devices(&paths)?;
    let cloudflare = files::read_cloudflare(&paths)?;
    std::fs::create_dir_all(paths.connect_dir())?;
    let admin_line = match ipc::Listener::bind(&paths.hub_socket()) {
        Ok(listener) => listener,
        Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => bail!(ALREADY_RUNNING),
        Err(err) => return Err(err).context("Connect could not open its line for commands on this computer"),
    };
    let wanted = options.port.unwrap_or(hub_file.port);
    // 127.0.0.1 and nothing else: there is no setting for another address.
    let listener = TcpListener::bind(("127.0.0.1", wanted)).await.map_err(|err| {
        anyhow!("Connect cannot listen on port {wanted} of this computer ({err}). Another program may be using it.")
    })?;
    let port = listener.local_addr()?.port();

    let (events, inbox) = mpsc::unbounded_channel();
    let (asked, questions) = mpsc::unbounded_channel();
    let gate = Arc::new(Mutex::new(Gate::new(&paths, options.limits.clone())));
    let door = Door {
        events: events.clone(),
        key: options.key.clone(),
        transport: options.transport.clone(),
        gate: gate.clone(),
    };
    let helpers = vec![
        tokio::spawn(accept(listener, door, options.limits.greeting)),
        tokio::spawn(admin::listen(admin_line, asked)),
    ];
    log(format_args!("listening on 127.0.0.1:{port}, {} devices may come in", devices.len()));
    let mirror = options.mirror.then(|| {
        let mirror = Mirror::start(&paths);
        // What is left of a device that is no longer known goes.
        mirror.keep(devices.iter().map(|device| device.id.clone()).collect());
        mirror
    });
    let shared = options.shared.then(|| {
        let events = events.clone();
        Shared::start(
            &paths,
            Box::new(move |heads| {
                let _ = events.send(Event::SharedChanged { heads });
            }),
        )
    });
    // The grants of the network key: with the shared set, which they serve.
    let grants_file = grants::grants_file(&paths);
    let grants = shared.as_ref().map(|_| {
        grants::read(&grants_file).unwrap_or_else(|err| {
            log(format_args!(
                "the grants of the key for sharing secrets cannot be read ({err:#}); they are made anew"
            ));
            Grants::default()
        })
    });
    let state = State {
        grants,
        grants_file,
        shared,
        held: mirror.as_ref().map(Mirror::held),
        events: events.clone(),
        mirror,
        options,
        port,
        hub_file,
        devices,
        conns: HashMap::new(),
        machines: HashMap::new(),
        said: HashMap::new(),
        waiting: Vec::new(),
        codes: Vec::new(),
        next_conn: 0,
        written: Instant::now(),
        outside: HashMap::new(),
        gate,
        counted: Instant::now(),
        cloudflare,
    };
    // Published: the tunnel runs while the hub does.
    if let (Some(published), Some(tunnel)) = (&state.cloudflare, &state.options.tunnel) {
        log(format_args!("published at {}: the tunnel is started", published.name));
        tunnel.start(published, port);
    }
    let owner = tokio::spawn(own(state, inbox, questions, helpers));
    Ok(Hub { port, events, owner: Some(owner) })
}

fn log(line: std::fmt::Arguments<'_>) {
    crate::log_line("connect", line);
}

/// The longest title and text of an alert the hub passes on (characters);
/// more is cut.
const ALERT_ID: usize = 64;
const ALERT_TITLE: usize = 300;
const ALERT_TEXT: usize = 2000;

/// `text`, at most `most` characters of it.
fn cut(text: String, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((at, _)) => text[..at].to_string(),
        None => text,
    }
}

// ───────────────────────── one connection ─────────────────────────

enum Event {
    Arrive {
        kind: Kind,
        device: String,
        version: String,
        protocol: u32,
        capabilities: Vec<String>,
        mirror_only: bool,
        /// A window that wants the machines' alerts, and one that is quiet.
        alerts: bool,
        quiet: bool,
        greeting: Greeting,
        signature: String,
        out: Outbox,
        source: Source,
        reply: oneshot::Sender<Option<u64>>,
    },
    Join {
        code: String,
        name: String,
        public_key: String,
        machine: bool,
        protocol: u32,
        signature: String,
        greeting: Greeting,
        source: Source,
        reply: oneshot::Sender<Down>,
    },
    From {
        conn: u64,
        message: Up,
    },
    Gone {
        conn: u64,
    },
    /// A channel to a copy closed itself (`copy::serve`).
    CopyOver {
        conn: u64,
        channel: u32,
    },
    /// Items of the shared set changed (said by the set's own thread).
    SharedChanged {
        heads: Vec<SharedHead>,
    },
    Stop,
}

/// What every connection's own task needs.
#[derive(Clone)]
struct Door {
    events: mpsc::UnboundedSender<Event>,
    key: PrivateKey,
    transport: Transport,
    gate: Arc<Mutex<Gate>>,
}

/// One of the connections in the greeting: it counts until it is dropped.
struct InGreeting(Arc<AtomicUsize>);

impl Drop for InGreeting {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

async fn accept(listener: TcpListener, door: Door, most: usize) {
    let greeting = Arc::new(AtomicUsize::new(0));
    loop {
        match listener.accept().await {
            Ok((stream, peer)) => {
                // One more than may be in the greeting at once is closed
                // at once, before anything is read from it.
                if greeting.load(Ordering::SeqCst) >= most {
                    drop(stream);
                    continue;
                }
                greeting.fetch_add(1, Ordering::SeqCst);
                let counted = InGreeting(greeting.clone());
                tokio::spawn(connection(stream, peer, counted, door.clone()));
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
}

/// What both sides said in the plain part of a greeting: what the device's
/// proof (or join) must be signed over.
struct Greeting {
    device_nonce: String,
    hub_nonce: String,
    device_seal: String,
    hub_seal: String,
}

/// A number the other side made up, as it must look to be signed.
fn plain(nonce: &str) -> bool {
    (16..=128).contains(&nonce.len())
        && nonce.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

// The handshake's callback answers with tungstenite's own (large) error type.
#[allow(clippy::result_large_err)]
async fn connection(stream: TcpStream, peer: SocketAddr, counted: InGreeting, door: Door) {
    let Door { events, key, transport, gate } = door;
    let _ = stream.set_nodelay(true);
    let greeting = transport.dead;
    // Where the try comes from is in the headers the program in front of
    // the hub puts in (a tunnel, a proxy), when there is one.
    let mut headers = None;
    let socket = tokio_tungstenite::accept_hdr_async_with_config(
        stream,
        |request: &Request, response: Response| {
            headers = Some(request.headers().clone());
            Ok(response)
        },
        Some(wire::socket_config()),
    );
    let Ok(Ok(socket)) = tokio::time::timeout(greeting, socket).await else { return };
    let source = Source::of(headers.as_ref(), peer);
    let (out, mut inbox) = wire::start(socket, &transport);
    // Too many tries from this source, or it is paused: it is told so,
    // plain, and nothing it sends is looked at. (A device cannot know this
    // came from the hub, and never shows it.)
    let refused = gate.lock().map(|mut gate| gate.greet(&source)).unwrap_or(Ok(()));
    if let Err(why) = refused {
        out.send(&Down::Refused { channel: None, why: why.to_string() });
        out.close();
        return;
    }
    let Ok(Some(first)) = tokio::time::timeout(greeting, inbox.next_known::<Up>()).await else {
        out.close();
        return;
    };
    // A device without a fresh key of its own speaks an older protocol:
    // it is told so, plain (it could not open anything else), and gets no
    // challenge.
    let refuse_old = || {
        out.send(&Down::Refused { channel: None, why: TOO_OLD.to_string() });
        out.close();
    };
    // The hub proves itself first: whatever comes, it answers with a number
    // and a fresh key of its own, and its signature over both sides'.
    // Everything after that is sealed, both ways.
    let hub_key = key.public();
    let mut challenge = |device_nonce: &str, device_seal: &str| -> Option<(String, String)> {
        let fresh = keys::Fresh::new();
        let hub_nonce = keys::nonce();
        let hub_seal = fresh.public().to_string();
        let salt = keys::seal_salt_text(&hub_key, device_nonce, &hub_nonce, device_seal, &hub_seal);
        // (A seal that leaves nothing secret ends the connection.)
        let sealed = fresh.agree(device_seal, &salt)?;
        let signature = key.sign(&keys::hub_text(device_nonce, &hub_nonce, device_seal, &hub_seal));
        out.send(&Down::Challenge { nonce: hub_nonce.clone(), seal: hub_seal.clone(), signature });
        let (sealer, opener) = sealed.hub_side();
        out.seal(sealer);
        inbox.seal(opener);
        Some((hub_nonce, hub_seal))
    };
    let conn = match first {
        Up::Hello { seal, .. } | Up::Knock { seal, .. } if !keys::is_seal(&seal) => {
            refuse_old();
            return;
        }
        Up::Hello {
            kind,
            device,
            version,
            protocol,
            capabilities,
            nonce,
            mirror_only,
            seal,
            alerts,
            quiet,
        } if plain(&nonce) => {
            let Some((hub_nonce, hub_seal)) = challenge(&nonce, &seal) else {
                out.close();
                return;
            };
            let Ok(Some(Up::Proof { signature })) =
                tokio::time::timeout(greeting, inbox.next_known::<Up>()).await
            else {
                out.close();
                return;
            };
            let (reply, answer) = oneshot::channel();
            let arrive = Event::Arrive {
                kind,
                device,
                version,
                protocol,
                capabilities,
                mirror_only,
                alerts,
                quiet,
                greeting: Greeting { device_nonce: nonce, hub_nonce, device_seal: seal, hub_seal },
                signature,
                out: out.clone(),
                source,
                reply,
            };
            if events.send(arrive).is_err() {
                return;
            }
            match answer.await {
                Ok(Some(conn)) => conn,
                _ => return,
            }
        }
        Up::Knock { nonce, seal } if plain(&nonce) => {
            let Some((hub_nonce, hub_seal)) = challenge(&nonce, &seal) else {
                out.close();
                return;
            };
            let next = tokio::time::timeout(greeting, inbox.next_known::<Up>()).await;
            if let Ok(Some(Up::Join { code, name, public_key, machine, protocol, signature, .. })) = next {
                let (reply, answer) = oneshot::channel();
                let join = Event::Join {
                    code,
                    name,
                    public_key,
                    machine,
                    protocol,
                    signature,
                    greeting: Greeting { device_nonce: nonce, hub_nonce, device_seal: seal, hub_seal },
                    source,
                    reply,
                };
                if events.send(join).is_ok() {
                    if let Ok(said) = answer.await {
                        out.send(&said);
                    }
                }
            }
            out.close();
            return;
        }
        _ => {
            out.close();
            return;
        }
    };
    // The greeting is over.
    drop(counted);
    while let Some(text) = inbox.next().await {
        // What this build does not know is skipped.
        if let Ok(message) = serde_json::from_str::<Up>(&text) {
            if events.send(Event::From { conn, message }).is_err() {
                return;
            }
        }
    }
    let _ = events.send(Event::Gone { conn });
}

// ───────────────────────── what the hub knows ─────────────────────────

struct Conn {
    device: String,
    kind: Kind,
    out: Outbox,
    /// Channel number on this connection → the other half.
    channels: HashMap<u32, Half>,
    /// The next channel number the hub hands out on this connection.
    next_channel: u32,
    /// Channels of this window that are answered from the hub's copy of a
    /// machine, by their number here.
    copies: HashMap<u32, Reading>,
    /// A window that asked for the machines' alerts in its `hello`.
    alerts: bool,
}

/// A window's channel to the copy of a machine: the task that serves it.
struct Reading {
    /// The machine's device id.
    machine: String,
    /// The window's frames go here.
    frames: mpsc::UnboundedSender<String>,
    /// Whether the machine is connected but closed (rather than off), for
    /// the sentence the task answers with.
    closed: Arc<AtomicBool>,
    task: JoinHandle<()>,
}

/// The other half of a channel.
#[derive(Clone, Copy)]
struct Half {
    conn: u64,
    channel: u32,
    /// False until the machine said `opened`.
    open: bool,
}

/// What a machine said about itself when it last arrived.
struct Said {
    version: String,
    capabilities: Vec<String>,
    /// It is set to *only keep a copy*, as it last said (`mirror_only`).
    /// Only means something while it is connected.
    closed: bool,
}

struct Code {
    hash: [u8; 32],
    look: bool,
    until: Instant,
}

/// A connection of a device that has not been let in yet. It is kept apart
/// from the others (`State::conns`): nothing that goes to devices that are
/// in reaches it, and it is in no list.
struct Outside {
    device: String,
    kind: Kind,
    out: Outbox,
}

struct State {
    options: HubOptions,
    port: u16,
    hub_file: HubFile,
    devices: Vec<DeviceRecord>,
    conns: HashMap<u64, Conn>,
    /// Device id → its one `machine` connection.
    machines: HashMap<String, u64>,
    said: HashMap<String, Said>,
    /// Opens a machine has not answered yet: (until, machine connection, its channel).
    waiting: Vec<(Instant, u64, u32)>,
    /// Pairing codes that can still be used. Only here, never on disk.
    codes: Vec<Code>,
    next_conn: u64,
    /// When `devices.json` was last written.
    written: Instant,
    /// The copies of the machines' conversations. All its file work is
    /// done on a thread of its own: this loop only hands over.
    mirror: Option<Mirror>,
    /// The machines the mirror holds something of, as the mirror says it.
    held: Option<watch::Receiver<BTreeSet<String>>>,
    /// The way into this loop, for the tasks that serve copies.
    events: mpsc::UnboundedSender<Event>,
    /// What the machines have in common. Its file work is its own, like
    /// the mirror's: this loop only hands over.
    shared: Option<Shared>,
    /// The network key's id and its grants (`grants.rs`), while the shared
    /// set is held. Small: written here, like `devices.json`.
    grants: Option<Grants>,
    grants_file: std::path::PathBuf,
    /// The connections of devices that wait to be let in.
    outside: HashMap<u64, Outside>,
    /// The limits on tries, and the count of those refused (shared with
    /// the connections' own tasks).
    gate: Arc<Mutex<Gate>>,
    /// When the count of refused tries was last written.
    counted: Instant,
    /// What is published at Cloudflare (`cloudflare` in `hub.json`).
    cloudflare: Option<Cloudflare>,
}

async fn own(
    mut state: State,
    mut events: mpsc::UnboundedReceiver<Event>,
    mut questions: mpsc::UnboundedReceiver<admin::Asked>,
    helpers: Vec<JoinHandle<()>>,
) {
    let mut tick = tokio::time::interval(Duration::from_millis(200));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // Of which machines there is a copy: everyone is told when that changes.
    let mut held = state.held.clone();
    loop {
        tokio::select! {
            changed = async {
                match held.as_mut() {
                    Some(held) => held.changed().await.is_ok(),
                    None => std::future::pending().await,
                }
            } => {
                if changed {
                    state.tell_machines(None);
                } else {
                    // (The mirror is gone; nothing changes any more.)
                    held = None;
                }
            }
            event = events.recv() => match event {
                Some(Event::Stop) | None => break,
                Some(event) => state.handle(event),
            },
            Some((question, reply)) = questions.recv() => {
                let stop = question == Question::Stop;
                // What needs the shared set's files is answered from its side.
                if let Some(reply) = state.ask_shared(question.clone(), reply) {
                    let _ = reply.send(state.answer(question));
                }
                if stop {
                    break;
                }
            }
            _ = tick.tick() => state.tick(),
        }
    }
    // Stopping: nobody new comes in, everyone is told goodbye.
    for helper in helpers {
        helper.abort();
        let _ = helper.await;
    }
    // The tunnel goes with the hub.
    if let Some(tunnel) = &state.options.tunnel {
        tunnel.stop();
    }
    #[cfg(unix)]
    let _ = std::fs::remove_file(state.options.paths.hub_socket());
    let now = Utc::now();
    let online: Vec<String> = state.conns.values().map(|conn| conn.device.clone()).collect();
    for device in state.devices.iter_mut().filter(|device| online.contains(&device.id)) {
        device.last_seen = Some(now);
    }
    if !online.is_empty() {
        state.write_devices();
    }
    if let Ok(mut gate) = state.gate.lock() {
        gate.write();
    }
    for outside in state.outside.values() {
        outside.out.close();
    }
    for conn in state.conns.values() {
        for reading in conn.copies.values() {
            reading.task.abort();
        }
        conn.out.close();
    }
    // What the mirror was handed is written before the hub is gone.
    if let Some(mirror) = state.mirror.take() {
        mirror.stop().await;
    }
    if let Some(shared) = state.shared.take() {
        shared.stop().await;
    }
    log(format_args!("stopped"));
    // Long enough for the goodbyes and the answer to `stop` to get out.
    tokio::time::sleep(Duration::from_millis(100)).await;
}

impl State {
    fn handle(&mut self, event: Event) {
        match event {
            Event::Arrive {
                kind,
                device,
                version,
                protocol,
                capabilities,
                mirror_only,
                alerts,
                quiet,
                greeting,
                signature,
                out,
                source,
                reply,
            } => {
                let proof = keys::device_text(
                    &greeting.hub_nonce,
                    &greeting.device_nonce,
                    kind,
                    &device,
                    &greeting.device_seal,
                    &greeting.hub_seal,
                );
                let refused = if protocol != PROTOCOL {
                    Some(if protocol < PROTOCOL { TOO_OLD } else { TOO_NEW })
                } else {
                    match self.devices.iter().find(|known| known.id == device) {
                        None => Some(UNKNOWN_DEVICE),
                        Some(known) if !keys::verify(&known.public_key, &proof, &signature) => {
                            Some(WRONG_KEY)
                        }
                        Some(known) if kind == Kind::Machine && !known.machine => Some(NOT_A_MACHINE),
                        Some(_) => None,
                    }
                };
                if let Some(why) = refused {
                    if why == UNKNOWN_DEVICE || why == WRONG_KEY {
                        self.failed(&source);
                    }
                    log(format_args!("refused {}: {why}", self.called(&device)));
                    out.send(&Down::Refused { channel: None, why: why.to_string() });
                    out.close();
                    let _ = reply.send(None);
                    return;
                }
                // A quiet window (a phone in the background): slow pings and
                // a long silence allowed, from here on, on both sides.
                if quiet && kind == Kind::Window {
                    out.quiet();
                }
                // Not let in yet: it waits, and does nothing else.
                if self.devices.iter().any(|known| known.id == device && known.outside()) {
                    let conn = self.wait_outside(kind, &device, out);
                    let _ = reply.send(Some(conn));
                    return;
                }
                // (Only a machine can be closed.)
                let closed = mirror_only && kind == Kind::Machine;
                let alerts = alerts && kind == Kind::Window;
                let conn = self.arrive(kind, &device, Said { version, capabilities, closed }, out, alerts);
                let _ = reply.send(Some(conn));
            }
            Event::Join { code, name, public_key, machine, protocol, signature, greeting, source, reply } => {
                let said =
                    match self.join(&code, &name, &public_key, machine, protocol, &signature, &greeting) {
                        Ok(joined) => joined,
                        Err(why) => {
                            if why == BAD_CODE || why == BAD_JOIN {
                                self.failed(&source);
                            }
                            log(format_args!("refused a device that wanted to join: {why}"));
                            Down::Refused { channel: None, why }
                        }
                    };
                let _ = reply.send(said);
            }
            Event::From { conn, message } => self.from(conn, message),
            Event::Gone { conn } => {
                if let Some(gone) = self.outside.remove(&conn) {
                    log(format_args!(
                        "{} left while it waited to be let in ({})",
                        self.called(&gone.device),
                        gone.kind.as_str()
                    ));
                    return;
                }
                if let Some(gone) = self.conns.get(&conn) {
                    let name = self.name_of(&gone.device);
                    log(format_args!("{} left ({})", self.called(&gone.device), gone.kind.as_str()));
                    self.drop_conn(conn, &format!("{name} went away."));
                }
            }
            Event::CopyOver { conn, channel } => {
                if let Some(reading) = self.conns.get_mut(&conn).and_then(|conn| conn.copies.remove(&channel))
                {
                    reading.task.abort();
                    log(format_args!(
                        "the copy of {} is no longer read by {} (it is being brought up to date)",
                        self.called(&reading.machine),
                        self.called(&self.conns[&conn].device)
                    ));
                }
            }
            Event::SharedChanged { heads } => {
                // Every machine that takes part hears it.
                let Ok(text) = serde_json::to_string(&Down::SharedHeads { heads, whole: false }) else {
                    return;
                };
                for conn in self.conns.values().filter(|conn| conn.kind == Kind::Machine) {
                    if self.rights_of(&conn.device) == Some(Rights::Everything) {
                        conn.out.send_text(text.clone());
                    }
                }
            }
            Event::Stop => {}
        }
    }

    fn rights_of(&self, device: &str) -> Option<Rights> {
        self.devices.iter().find(|known| known.id == device).map(|known| known.rights)
    }

    /// A failed try from this source: counted, and it may be paused.
    fn failed(&self, source: &Source) {
        if let Ok(mut gate) = self.gate.lock() {
            gate.failed(source);
        }
    }

    fn tries(&self) -> Tries {
        self.gate.lock().map(|gate| gate.tries()).unwrap_or_default()
    }

    /// A device that has not been let in arrives: it is told the code it
    /// waits by, and nothing else.
    fn wait_outside(&mut self, kind: Kind, device: &str, out: Outbox) -> u64 {
        self.next_conn += 1;
        let conn = self.next_conn;
        let code = self
            .devices
            .iter()
            .find(|known| known.id == device)
            .and_then(|known| known.waiting.as_ref())
            .map(|waiting| waiting.code.clone())
            .unwrap_or_default();
        out.send(&Down::Waiting { code });
        self.outside.insert(conn, Outside { device: device.to_string(), kind, out });
        log(format_args!("{} arrived and waits to be let in ({})", self.called(device), kind.as_str()));
        conn
    }

    /// What a device that has not been let in says. A question and an
    /// `open` are answered with a sentence; nothing else is looked at.
    fn outside_said(&self, id: u64, message: Up) {
        let Some(outside) = self.outside.get(&id) else { return };
        match message {
            Up::Ask { id: question, .. } => {
                outside.out.send(&Down::Answer { id: question, ok: None, err: Some(NOT_IN_YET.to_string()) });
            }
            Up::Open { channel, .. } => {
                outside.out.send(&Down::Refused { channel: Some(channel), why: NOT_IN_YET.to_string() });
            }
            // (Every message is named, so that a new one is sorted here.)
            Up::Hello { .. }
            | Up::Knock { .. }
            | Up::Proof { .. }
            | Up::Join { .. }
            | Up::Opened { .. }
            | Up::Refused { .. }
            | Up::Frame { .. }
            | Up::Close { .. }
            | Up::Closed { .. }
            | Up::MirrorThreads { .. }
            | Up::MirrorEvents { .. }
            | Up::MirrorThread { .. }
            | Up::MirrorReset { .. }
            | Up::MirrorOnly { .. }
            | Up::SharedList {}
            | Up::SharedGet { .. }
            | Up::SharedPut { .. }
            | Up::Grants { .. }
            | Up::Alert { .. } => {}
        }
    }

    /// Tell every device that is let in how new devices come in, when that
    /// changed from `before` (`approval`, `public`).
    fn tell_gate(&self, before: (bool, bool)) {
        let now = (self.hub_file.lets_in(), self.hub_file.public);
        if now == before {
            return;
        }
        let Ok(text) = serde_json::to_string(&Down::Gate { approval: now.0, public: now.1 }) else { return };
        for conn in self.conns.values() {
            conn.out.send_text(text.clone());
        }
    }

    /// A machine's engine said `alert`: every window device that asked hears it
    /// once (on its newest listening connection), except the machine's own.
    /// Nothing of it is kept.
    fn pass_alert(
        &self,
        machine: &str,
        id: Option<String>,
        thread: Option<String>,
        title: String,
        text: String,
    ) {
        let message = Down::Alert {
            id,
            machine: machine.to_string(),
            name: self.name_of(machine),
            thread,
            title,
            text,
        };
        let Ok(text) = serde_json::to_string(&message) else { return };
        let mut newest: HashMap<&str, (u64, &Conn)> = HashMap::new();
        for (&conn_id, conn) in &self.conns {
            if conn.kind == Kind::Window && conn.alerts && conn.device != machine {
                newest
                    .entry(conn.device.as_str())
                    .and_modify(|best| {
                        if conn_id > best.0 {
                            *best = (conn_id, conn);
                        }
                    })
                    .or_insert((conn_id, conn));
            }
        }
        for (_, conn) in newest.into_values() {
            conn.out.send_text(text.clone());
        }
    }

    /// The devices that wait to be let in, the one that asked first first.
    fn asking_list(&self) -> Vec<Asking> {
        let mut list: Vec<Asking> = self
            .devices
            .iter()
            .filter_map(|known| {
                let waiting = known.waiting.as_ref()?;
                Some(Asking {
                    device: known.id.clone(),
                    name: known.name.clone(),
                    machine: waiting.machine,
                    rights: waiting.rights,
                    code: waiting.code.clone(),
                    since: waiting.since,
                    already_in: waiting.raise,
                })
            })
            .collect();
        list.sort_by_key(|asking| asking.since);
        list
    }

    /// Tell every connection of a device that may do everything who waits.
    fn tell_asking(&self) {
        let Ok(text) = serde_json::to_string(&Down::Asking { devices: self.asking_list() }) else { return };
        for conn in self.conns.values() {
            if self.rights_of(&conn.device) == Some(Rights::Everything) {
                conn.out.send_text(text.clone());
            }
        }
    }

    /// A device that waits, by id or by name.
    fn waiting_at(&self, wanted: &str) -> Result<usize, String> {
        let wanted = wanted.trim();
        let waits = |known: &&DeviceRecord| known.waiting.is_some();
        self.devices
            .iter()
            .position(|known| waits(&known) && known.id == wanted)
            .or_else(|| {
                self.devices
                    .iter()
                    .position(|known| waits(&known) && known.name.to_lowercase() == wanted.to_lowercase())
            })
            .ok_or_else(|| not_waiting(wanted))
    }

    /// Let in a device that waits: its connections are told and closed, and
    /// it arrives again at once (with the rights it asked for).
    fn let_in(&mut self, wanted: &str) -> Result<(), String> {
        let at = self.waiting_at(wanted)?;
        let before = self.devices[at].clone();
        let Some(waiting) = self.devices[at].waiting.take() else { return Err(not_waiting(wanted)) };
        if waiting.raise {
            self.devices[at].rights = waiting.rights;
        }
        if !self.write_devices() {
            self.devices[at] = before;
            return Err("Connect could not save the list of devices. Try again.".to_string());
        }
        let (id, name) = (before.id.clone(), before.name.clone());
        log(format_args!(
            "{} was let in{}",
            self.called(&id),
            if waiting.raise { " with more rights" } else { "" }
        ));
        let outside: Vec<u64> =
            self.outside.iter().filter(|(_, outside)| outside.device == id).map(|(conn, _)| *conn).collect();
        for conn in outside {
            if let Some(outside) = self.outside.remove(&conn) {
                outside.out.send(&Down::LetIn {});
                outside.out.close();
            }
        }
        if waiting.raise {
            let theirs: Vec<u64> =
                self.conns.iter().filter(|(_, conn)| conn.device == id).map(|(conn, _)| *conn).collect();
            for conn in theirs {
                if let Some(conn) = self.conns.get(&conn) {
                    conn.out.send(&Down::LetIn {});
                    conn.out.close();
                }
                self.drop_conn(conn, &format!("{name} comes back with more rights."));
            }
        }
        self.tell_machines(None);
        // (It may hold the key for sharing secrets now.)
        self.prune_grants();
        self.tell_asking();
        Ok(())
    }

    /// Refuse a device that waits.
    fn refuse(&mut self, wanted: &str) -> Result<(), String> {
        let at = self.waiting_at(wanted)?;
        self.turn_away(at, NOT_LET_IN)
    }

    /// A device that waited is not let in: a new one is removed and its
    /// connections told `why`; one that asked for more rights keeps what it
    /// has.
    fn turn_away(&mut self, at: usize, why: &str) -> Result<(), String> {
        let record = self.devices[at].clone();
        let Some(waiting) = &record.waiting else { return Ok(()) };
        if waiting.raise {
            self.devices[at].waiting = None;
        } else {
            self.devices.remove(at);
        }
        if !self.write_devices() {
            if waiting.raise {
                self.devices[at] = record;
            } else {
                self.devices.insert(at, record);
            }
            return Err("Connect could not save the list of devices. Try again.".to_string());
        }
        log(format_args!("{} ({}) was not let in: {why}", record.name, record.id));
        if !waiting.raise {
            let outside: Vec<u64> = self
                .outside
                .iter()
                .filter(|(_, outside)| outside.device == record.id)
                .map(|(conn, _)| *conn)
                .collect();
            for conn in outside {
                if let Some(outside) = self.outside.remove(&conn) {
                    outside.out.send(&Down::Refused { channel: None, why: why.to_string() });
                    outside.out.close();
                }
            }
        }
        self.tell_asking();
        Ok(())
    }

    /// Who the others are told did something that the hub did itself, or
    /// that was asked on the hub's own computer: that computer, as it is
    /// called here.
    fn hub_as_who(&self) -> Who {
        let own = self.hub_file.own_device.as_deref().and_then(|own| {
            self.devices
                .iter()
                .find(|known| known.id == own)
                .map(|known| (known.id.clone(), known.name.clone()))
        });
        let (id, name) = own.unwrap_or_else(|| (String::new(), self.hub_file.name.clone()));
        Who { id, name }
    }

    /// A question on the hub's own line that is about the shared set: it
    /// is handed to the set, which answers. Anything else comes back.
    fn ask_shared(
        &self,
        question: Question,
        reply: oneshot::Sender<Result<Reply, String>>,
    ) -> Option<oneshot::Sender<Result<Reply, String>>> {
        if !matches!(question, Question::Shared | Question::SharedUse { .. } | Question::SharedDrop { .. }) {
            return Some(reply);
        }
        let Some(shared) = &self.shared else {
            let _ = reply.send(Err(NO_SHARED.to_string()));
            return None;
        };
        let answer: shared::Answerer = Box::new(move |answer| {
            let _ = reply.send(answer.map(|answer| match answer {
                Answer::Shared(overview) => Reply::Shared(overview),
                _ => Reply::Done,
            }));
        });
        match question {
            Question::Shared => shared.overview(answer),
            Question::SharedUse { id } => shared.use_kept(id, self.hub_as_who(), answer),
            Question::SharedDrop { id } => shared.drop_kept(id, answer),
            _ => {}
        }
        None
    }

    /// Whether the mirror holds anything of this machine.
    fn has_copy(&self, machine: &str) -> bool {
        self.held.as_ref().is_some_and(|held| held.borrow().contains(machine))
    }

    /// Whether this machine is connected and set to only keep a copy.
    fn is_closed(&self, machine: &str) -> bool {
        self.machines.contains_key(machine) && self.said.get(machine).is_some_and(|said| said.closed)
    }

    /// The machine can answer itself again: every channel to its copy is
    /// closed, saying `why`, so that its window opens anew.
    fn end_copies(&mut self, machine: &str, why: &str) {
        let mut ended = 0;
        for conn in self.conns.values_mut() {
            let channels: Vec<u32> = conn
                .copies
                .iter()
                .filter(|(_, reading)| reading.machine == machine)
                .map(|(channel, _)| *channel)
                .collect();
            for channel in channels {
                if let Some(reading) = conn.copies.remove(&channel) {
                    reading.task.abort();
                    conn.out.send(&Down::Closed { channel, why: Some(why.to_string()) });
                    ended += 1;
                }
            }
        }
        if ended > 0 {
            log(format_args!(
                "{ended} connections to the copy of {} were closed: {why}",
                self.called(machine)
            ));
        }
    }

    /// Tell the channels to a machine's copy whether it is closed or off.
    fn mark_copies(&self, machine: &str, closed: bool) {
        for reading in self.conns.values().flat_map(|conn| conn.copies.values()) {
            if reading.machine == machine {
                reading.closed.store(closed, Ordering::SeqCst);
            }
        }
    }

    /// "Name (id)" for the log.
    fn called(&self, device: &str) -> String {
        match self.devices.iter().find(|known| known.id == device) {
            Some(known) => format!("{} ({})", known.name, known.id),
            // Whatever an unknown device sent as its id is not repeated.
            None => "an unknown device".to_string(),
        }
    }

    fn name_of(&self, device: &str) -> String {
        self.devices
            .iter()
            .find(|known| known.id == device)
            .map(|known| known.name.clone())
            .unwrap_or_else(|| "A device".to_string())
    }

    fn send(&self, conn: u64, message: &Down) {
        if let Some(conn) = self.conns.get(&conn) {
            conn.out.send(message);
        }
    }

    fn write_devices(&mut self) -> bool {
        self.written = Instant::now();
        match files::write_devices(&self.options.paths, &self.devices) {
            Ok(()) => true,
            Err(err) => {
                log(format_args!("the list of devices could not be written: {err:#}"));
                false
            }
        }
    }

    fn machine_list(&self) -> Vec<Machine> {
        let now = Utc::now();
        self.devices
            .iter()
            .filter(|device| device.machine && !device.outside())
            .map(|device| {
                let online = self.machines.contains_key(&device.id);
                let said = self.said.get(&device.id);
                Machine {
                    id: device.id.clone(),
                    name: device.name.clone(),
                    online,
                    version: said.map(|said| said.version.clone()).unwrap_or_default(),
                    capabilities: said.map(|said| said.capabilities.clone()).unwrap_or_default(),
                    last_seen: if online { Some(now) } else { device.last_seen },
                    copy: self.has_copy(&device.id),
                    closed: online && said.is_some_and(|said| said.closed),
                }
            })
            .collect()
    }

    fn device_list(&self) -> Vec<Device> {
        let now = Utc::now();
        self.devices
            .iter()
            .map(|device| {
                let online = self.conns.values().any(|conn| conn.device == device.id);
                Device {
                    id: device.id.clone(),
                    name: device.name.clone(),
                    machine: device.machine,
                    rights: device.rights,
                    added: device.added,
                    last_seen: if online { Some(now) } else { device.last_seen },
                    online,
                    hub: self.hub_file.own_device.as_deref() == Some(device.id.as_str()),
                    waiting: device.waiting.as_ref().map(|waiting| DeviceWaiting {
                        code: waiting.code.clone(),
                        since: waiting.since,
                        rights: waiting.rights,
                        already_in: waiting.raise,
                    }),
                }
            })
            .collect()
    }

    /// Tell every connection (but `except`) which machines there are.
    fn tell_machines(&self, except: Option<u64>) {
        let message = Down::Machines { machines: self.machine_list() };
        let Ok(text) = serde_json::to_string(&message) else { return };
        for (id, conn) in &self.conns {
            if Some(*id) != except {
                conn.out.send_text(text.clone());
            }
        }
    }

    fn arrive(&mut self, kind: Kind, device: &str, said: Said, out: Outbox, alerts: bool) -> u64 {
        let closed = said.closed;
        if kind == Kind::Machine {
            // One machine connection per device: the newer one takes over.
            if let Some(older) = self.machines.remove(device) {
                let name = self.name_of(device);
                if let Some(conn) = self.conns.get(&older) {
                    conn.out.close();
                }
                self.drop_conn(older, &format!("{name} connected again."));
            }
            self.said.insert(device.to_string(), said);
        }
        self.next_conn += 1;
        let conn = self.next_conn;
        if let Some(known) = self.devices.iter_mut().find(|known| known.id == device) {
            known.last_seen = Some(Utc::now());
        }
        self.conns.insert(
            conn,
            Conn {
                device: device.to_string(),
                kind,
                out,
                channels: HashMap::new(),
                next_channel: 0,
                copies: HashMap::new(),
                alerts,
            },
        );
        if kind == Kind::Machine {
            self.machines.insert(device.to_string(), conn);
            // Whoever reads its copy: the machine answers itself again,
            // unless it only keeps a copy.
            if closed {
                self.mark_copies(device, true);
            } else {
                let name = self.name_of(device);
                self.end_copies(device, &copy::on_again(&name));
            }
        }
        let you = self.devices.iter().find(|known| known.id == device).map(|known| You {
            device: known.id.clone(),
            name: known.name.clone(),
            rights: known.rights,
        });
        let everything = you.as_ref().is_some_and(|you| you.rights == Rights::Everything);
        if let Some(you) = you {
            let welcome = Down::Welcome {
                hub_version: octet_core::version().to_string(),
                you,
                machines: self.machine_list(),
                capabilities: [
                    self.mirror.as_ref().map(|_| wire::MIRROR),
                    self.shared.as_ref().map(|_| wire::SHARED),
                    self.grants.as_ref().map(|_| wire::GRANTS),
                    self.options.app.then_some(wire::APP),
                    Some(wire::ALERTS),
                ]
                .into_iter()
                .flatten()
                .map(str::to_string)
                .collect(),
                approval: Some(self.hub_file.lets_in()),
                public: Some(self.hub_file.public),
            };
            self.send(conn, &welcome);
        }
        // Who waits to be let in, to a device that may let them in.
        let asking = self.asking_list();
        if everything && !asking.is_empty() {
            self.send(conn, &Down::Asking { devices: asking });
        }
        log(format_args!("{} arrived ({})", self.called(device), kind.as_str()));
        if kind == Kind::Machine {
            self.tell_machines(Some(conn));
            if let Some(grants) = self.grants_for(device) {
                self.send(conn, &grants);
            }
        }
        conn
    }

    #[allow(clippy::too_many_arguments)]
    fn join(
        &mut self,
        code: &str,
        name: &str,
        public_key: &str,
        machine: bool,
        protocol: u32,
        signature: &str,
        greeting: &Greeting,
    ) -> Result<Down, String> {
        if protocol != PROTOCOL {
            return Err(if protocol < PROTOCOL { TOO_OLD } else { TOO_NEW }.to_string());
        }
        let signed = keys::join_text(
            &greeting.hub_nonce,
            &greeting.device_nonce,
            public_key,
            &greeting.device_seal,
            &greeting.hub_seal,
        );
        if !keys::is_public_key(public_key) || !keys::verify(public_key, &signed, signature) {
            return Err(BAD_JOIN.to_string());
        }
        // Whether a code never was, was used or is too old: the answer is the same.
        let now = Instant::now();
        self.codes.retain(|code| code.until > now);
        let hash = keys::code_hash(code);
        let Some(at) = self.codes.iter().position(|code| code.hash == hash) else {
            return Err(BAD_CODE.to_string());
        };
        let rights = if self.codes[at].look { Rights::Look } else { Rights::Everything };
        // With approval on, a new device waits to be let in, and so does a
        // device that is in and asks for more rights than it has. Both sides
        // show the same code, made from this join.
        let lets_in = self.hub_file.lets_in();
        let code_shown = keys::let_in_code(
            &self.hub_file.public_key,
            public_key,
            &greeting.hub_nonce,
            &greeting.device_nonce,
        );
        let now = Utc::now();
        let wait = |raise: bool, name: &str| Waiting {
            code: code_shown.clone(),
            since: now,
            rights,
            machine,
            name: name.to_string(),
            raise,
        };
        let raises = |known: &DeviceRecord| known.rights == Rights::Look && rights == Rights::Everything;
        let known_at = self.devices.iter().position(|known| known.public_key == public_key);
        // (Its code is not used up when too many wait already.)
        let adds = lets_in
            && match known_at {
                None => true,
                Some(known) => {
                    let known = &self.devices[known];
                    known.waiting.is_none() && raises(known)
                }
            };
        let waiting_now = self.devices.iter().filter(|known| known.waiting.is_some()).count();
        if adds && waiting_now >= self.options.limits.waiting {
            return Err(TOO_MANY_WAITING.to_string());
        }
        let before = self.devices.clone();
        // A device that joins again with the key it has keeps its id. Its
        // name and whether it runs threads change at once; lower or equal
        // rights too, higher ones only once it is let in.
        let at_now = match known_at {
            Some(known) => {
                let id = self.devices[known].id.clone();
                let name = files::unique_name(&self.devices, name, Some(&id));
                let record = &mut self.devices[known];
                record.name = name.clone();
                record.machine = machine;
                if record.outside() {
                    record.rights = rights;
                    record.waiting = lets_in.then(|| wait(false, &name));
                } else if lets_in && raises(record) {
                    record.waiting = Some(wait(true, &name));
                } else {
                    record.rights = rights;
                    record.waiting = None;
                }
                known
            }
            None => {
                let name = files::unique_name(&self.devices, name, None);
                let record = DeviceRecord {
                    id: files::device_id(),
                    waiting: lets_in.then(|| wait(false, &name)),
                    name,
                    machine,
                    rights,
                    public_key: public_key.to_string(),
                    added: Utc::now(),
                    last_seen: None,
                };
                self.devices.push(record);
                self.devices.len() - 1
            }
        };
        if !self.write_devices() {
            self.devices = before;
            return Err("Connect could not save the new device. Try again.".to_string());
        }
        // Used up by success only.
        self.codes.remove(at);
        let record = self.devices[at_now].clone();
        let waiting = record.waiting.as_ref().map(|waiting| waiting.code.clone());
        log(format_args!(
            "{} joined{}",
            self.called(&record.id),
            match &record.waiting {
                Some(waiting) if waiting.raise => ", and waits to be let do everything",
                Some(_) => ", and waits to be let in",
                None => "",
            }
        ));
        self.tell_machines(None);
        // (A device that joined again may have other rights now.)
        self.prune_grants();
        if lets_in {
            self.tell_asking();
        }
        Ok(Down::Joined {
            device: record.id,
            name: record.name,
            rights: record.rights,
            hub_name: self.hub_file.name.clone(),
            waiting,
        })
    }

    /// Forget a connection: every channel it had is closed on the other
    /// side, saying `why`.
    fn drop_conn(&mut self, id: u64, why: &str) {
        let Some(conn) = self.conns.remove(&id) else { return };
        let was_machine = self.machines.get(&conn.device) == Some(&id);
        if was_machine {
            self.machines.remove(&conn.device);
            // Off now, whatever it was: its copy says so.
            if let Some(said) = self.said.get_mut(&conn.device) {
                said.closed = false;
            }
            self.mark_copies(&conn.device, false);
        }
        for reading in conn.copies.values() {
            reading.task.abort();
        }
        for (_, half) in conn.channels {
            self.end_half(half, Some(why.to_string()));
        }
        let now = Utc::now();
        if let Some(known) = self.devices.iter_mut().find(|known| known.id == conn.device) {
            known.last_seen = Some(now);
            self.write_devices();
        }
        if was_machine {
            self.tell_machines(None);
        }
    }

    /// Take a channel's half away and tell its connection.
    fn end_half(&mut self, half: Half, why: Option<String>) {
        let Some(conn) = self.conns.get_mut(&half.conn) else { return };
        if conn.channels.remove(&half.channel).is_none() {
            return;
        }
        if conn.kind == Kind::Window && !half.open {
            // The window still waits for its `open` to be answered.
            let why = why.unwrap_or_else(|| "That computer did not open the connection.".to_string());
            conn.out.send(&Down::Refused { channel: Some(half.channel), why });
        } else {
            conn.out.send(&Down::Closed { channel: half.channel, why });
        }
    }

    fn from(&mut self, id: u64, message: Up) {
        if self.outside.contains_key(&id) {
            return self.outside_said(id, message);
        }
        let Some(conn) = self.conns.get(&id) else { return };
        match message {
            Up::Frame { channel, frame } => {
                // To a copy: its task reads it.
                if let Some(reading) = conn.copies.get(&channel) {
                    let _ = reading.frames.send(frame.get().to_string());
                    return;
                }
                // In order and untouched; a frame for a channel that has
                // just been closed is dropped.
                let Some(half) = conn.channels.get(&channel) else { return };
                if half.open {
                    self.send(half.conn, &Down::Frame { channel: half.channel, frame });
                }
            }
            Up::Open { channel, machine } => self.open(id, channel, &machine),
            Up::Opened { channel, welcome } => self.opened(id, channel, welcome),
            Up::Refused { channel, why } => self.close(id, channel, Some(why)),
            Up::Close { channel } => self.close(id, channel, None),
            Up::Closed { channel, why } => self.close(id, channel, why),
            // The phone app: any device that may come in, also one that may
            // only look. The file is read off this loop.
            Up::Ask { id: question, what: what @ (Ask::App | Ask::AppPiece { .. }) } => {
                let out = conn.out.clone();
                if !self.options.app {
                    out.send(&Down::Answer { id: question, ok: None, err: Some(NO_APP.to_string()) });
                    return;
                }
                let paths = self.options.paths.clone();
                tokio::task::spawn_blocking(move || {
                    let result = match what {
                        Ask::AppPiece { version, offset } => crate::app::piece(&paths, &version, offset)
                            .map(|(data, last)| Answer::AppPiece { data, last }),
                        _ => Ok(Answer::App(crate::app::held(&paths))),
                    };
                    let (ok, err) = match result {
                        Ok(answer) => (Some(answer), None),
                        Err(why) => (None, Some(why)),
                    };
                    out.send(&Down::Answer { id: question, ok, err });
                });
            }
            Up::Ask { id: question, what } => {
                let asker = conn.device.clone();
                let rights = self.devices.iter().find(|known| known.id == asker).map(|known| known.rights);
                // About the shared set: answered from the set's own side.
                let about_shared =
                    matches!(what, Ask::Shared | Ask::SharedUse { .. } | Ask::SharedDrop { .. });
                if about_shared && rights == Some(Rights::Everything) {
                    let out = conn.out.clone();
                    let answer: shared::Answerer = Box::new(move |answer| {
                        let (ok, err) = match answer {
                            Ok(answer) => (Some(answer), None),
                            Err(why) => (None, Some(why)),
                        };
                        out.send(&Down::Answer { id: question, ok, err });
                    });
                    let who = Who { id: asker.clone(), name: self.name_of(&asker) };
                    match (&self.shared, what) {
                        (None, _) => answer(Err(NO_SHARED.to_string())),
                        (Some(shared), Ask::Shared) => shared.overview(answer),
                        (Some(shared), Ask::SharedUse { id }) => shared.use_kept(id, who, answer),
                        (Some(shared), Ask::SharedDrop { id }) => shared.drop_kept(id, answer),
                        (Some(_), _) => {}
                    }
                    return;
                }
                let result = if rights == Some(Rights::Everything) {
                    match what {
                        Ask::Devices => Ok(Answer::Devices(self.device_list())),
                        Ask::RemoveDevice { device } => self.remove(&device).map(|()| Answer::Done),
                        Ask::Pair { look } => {
                            self.pair(look).map(|(link, expires)| Answer::Pairing { link, expires })
                        }
                        Ask::Keys => match &self.grants {
                            None => Err(NO_SHARED.to_string()),
                            Some(_) if !self.may_hold_key(&asker) => Err(NOT_KEY_MACHINE.to_string()),
                            Some(grants) => Ok(Answer::Keys {
                                current: grants.current.clone(),
                                machines: self.key_machines(),
                            }),
                        },
                        Ask::NewKey { key, grants } => {
                            self.new_key(&asker, key, grants).map(|()| Answer::Done)
                        }
                        Ask::LetIn { device } => self.let_in(&device).map(|()| Answer::Done),
                        Ask::Refuse { device } => self.refuse(&device).map(|()| Answer::Done),
                        Ask::Tries => Ok(Answer::Tries(self.tries())),
                        // (Handled above.)
                        Ask::Shared | Ask::SharedUse { .. } | Ask::SharedDrop { .. } => {
                            Err(NO_SHARED.to_string())
                        }
                        Ask::App | Ask::AppPiece { .. } => Err(NO_APP.to_string()),
                    }
                } else {
                    Err(LOOK_ONLY.to_string())
                };
                let (ok, err) = match result {
                    Ok(answer) => (Some(answer), None),
                    Err(why) => (None, Some(why)),
                };
                // (A device that removed itself is gone by now.)
                self.send(id, &Down::Answer { id: question, ok, err });
            }
            // The mirror: a machine's own threads only. The machine is the
            // connection's, whatever the message says; from a window these
            // mean nothing. The file work is the mirror's own.
            Up::MirrorThreads { .. }
            | Up::MirrorEvents { .. }
            | Up::MirrorThread { .. }
            | Up::MirrorReset { .. } => {
                let Some(mirror) = &self.mirror else { return };
                if conn.kind != Kind::Machine {
                    return;
                }
                match message {
                    Up::MirrorThreads { threads } => mirror.threads(&conn.device, threads, &conn.out),
                    Up::MirrorEvents { thread, after, events } => {
                        mirror.events(&conn.device, thread, after, events, &conn.out)
                    }
                    Up::MirrorThread { id, snapshot } => mirror.thread(&conn.device, id, snapshot),
                    Up::MirrorReset { thread } => mirror.reset(&conn.device, thread),
                    _ => {}
                }
            }
            // The shared set: from the machine connection of a device
            // that may do everything. From a window, or from a device that
            // may only look, these change nothing and are not answered.
            Up::SharedList {} | Up::SharedGet { .. } | Up::SharedPut { .. } => {
                let Some(shared) = &self.shared else { return };
                if conn.kind != Kind::Machine || self.rights_of(&conn.device) != Some(Rights::Everything) {
                    return;
                }
                if let Up::SharedPut { id, kind, content, .. } = &message {
                    if !self.sealed_with_current(kind, content.as_deref()) {
                        conn.out.send(&Down::SharedPutDone {
                            id: *id,
                            counter: 0,
                            outcome: PutOutcome::Refused,
                            why: Some(OLD_KEY.to_string()),
                        });
                        return;
                    }
                }
                match message {
                    Up::SharedList {} => shared.list(&conn.out),
                    Up::SharedGet { id, keys } => shared.get(id, keys, &conn.out),
                    Up::SharedPut { id, kind, name, base, hash, content, at } => {
                        // Who it is comes from the connection, never from the message.
                        let who = Who { id: conn.device.clone(), name: self.name_of(&conn.device) };
                        shared.put(who, shared::Put { id, kind, name, base, hash, content, at }, &conn.out);
                    }
                    _ => {}
                }
            }
            // The network key's grants: from a machine connection of a
            // device that may hold it (checked in `take_grants`).
            Up::Grants { key, grants } => {
                if conn.kind == Kind::Machine {
                    let from = conn.device.clone();
                    self.take_grants(&from, key, grants);
                }
            }
            // A machine's switch: from its own connection only.
            Up::MirrorOnly { on } => {
                let device = conn.device.clone();
                if conn.kind != Kind::Machine || self.machines.get(&device) != Some(&id) {
                    return;
                }
                let Some(said) = self.said.get_mut(&device) else { return };
                if said.closed == on {
                    return;
                }
                said.closed = on;
                let name = self.name_of(&device);
                if on {
                    log(format_args!("{} only keeps a copy now", self.called(&device)));
                    self.mark_copies(&device, true);
                } else {
                    log(format_args!("{} lets other devices in again", self.called(&device)));
                    self.end_copies(&device, &copy::open_again(&name));
                }
                self.tell_machines(None);
            }
            // An alert of a machine's engine: from its own machine
            // connection only. The machine is the connection's.
            Up::Alert { id: alert_id, thread, title, text } => {
                let device = conn.device.clone();
                if conn.kind != Kind::Machine || self.machines.get(&device) != Some(&id) {
                    return;
                }
                let alert_id = alert_id.map(|value| cut(value, ALERT_ID)).filter(|value| !value.is_empty());
                let thread = thread.filter(|thread| wire::plain_id(thread));
                self.pass_alert(&device, alert_id, thread, cut(title, ALERT_TITLE), cut(text, ALERT_TEXT));
            }
            // The greeting is over; these mean nothing here.
            Up::Hello { .. } | Up::Knock { .. } | Up::Proof { .. } | Up::Join { .. } => {}
        }
    }

    /// A window asks for a machine.
    fn open(&mut self, id: u64, channel: u32, machine: &str) {
        let Some(conn) = self.conns.get(&id) else { return };
        let refuse = |why: String| {
            conn.out.send(&Down::Refused { channel: Some(channel), why });
        };
        if conn.kind != Kind::Window {
            return refuse("Only a window can ask for a computer.".to_string());
        }
        if conn.channels.contains_key(&channel) || conn.copies.contains_key(&channel) {
            // Answering with `refused` would end the channel that is open.
            return;
        }
        if machine == conn.device {
            return refuse(THIS_COMPUTER.to_string());
        }
        let found =
            self.devices.iter().find(|known| known.id == machine && known.machine && !known.outside());
        let Some(target) = found else {
            return refuse(NOT_PART.to_string());
        };
        // A machine that cannot answer itself is answered for from its
        // copy, where there is one. Any device that may come in may read it.
        let online = self.machines.get(machine).copied();
        let closed = self.is_closed(machine);
        if (online.is_none() || closed) && self.has_copy(machine) {
            let name = target.name.clone();
            return self.open_copy(id, channel, machine, &name, closed);
        }
        // (Closed and no copy: its link says so itself.)
        let Some(other) = online else {
            return refuse(format!("{} is not connected right now.", target.name));
        };
        let Some(asker) = self.devices.iter().find(|known| known.id == conn.device) else { return };
        let (device, name, rights) = (asker.id.clone(), asker.name.clone(), asker.rights);
        // The hub picks the number on the machine's connection.
        let Some(there) = self.conns.get_mut(&other) else { return };
        there.next_channel += 1;
        let theirs = there.next_channel;
        there.channels.insert(theirs, Half { conn: id, channel, open: false });
        there.out.send(&Down::Open { channel: theirs, device, name, rights });
        if let Some(conn) = self.conns.get_mut(&id) {
            conn.channels.insert(channel, Half { conn: other, channel: theirs, open: false });
        }
        self.waiting.push((Instant::now() + self.options.open_wait, other, theirs));
    }

    /// Answer a window's `open` from the copy of a machine: the hub says
    /// `opened` itself, and a task beside this loop serves the channel.
    fn open_copy(&mut self, id: u64, channel: u32, machine: &str, name: &str, closed: bool) {
        let Some(mirror) = &self.mirror else { return };
        let version = match self.said.get(machine) {
            Some(said) if !said.version.is_empty() => said.version.clone(),
            _ => octet_core::version().to_string(),
        };
        let Ok(welcome) = serde_json::to_value(copy::welcome(&version)) else { return };
        let reader = mirror.reader();
        // From here on: nothing that is stored is missed by the task.
        let stored = reader.watch();
        let Some(conn) = self.conns.get_mut(&id) else { return };
        let closed = Arc::new(AtomicBool::new(closed));
        let served = copy::Copy {
            reader,
            machine: machine.to_string(),
            name: name.to_string(),
            hub_name: self.hub_file.name.clone(),
            out: conn.out.clone(),
            channel,
            closed: closed.clone(),
        };
        conn.out.send(&Down::Opened { channel, welcome });
        let (frames, taking) = mpsc::unbounded_channel();
        let events = self.events.clone();
        let task = tokio::spawn(copy::serve(served, taking, stored, move || {
            let _ = events.send(Event::CopyOver { conn: id, channel });
        }));
        conn.copies.insert(channel, Reading { machine: machine.to_string(), frames, closed, task });
        log(format_args!(
            "{} reads the copy of {}",
            self.called(&self.conns[&id].device),
            self.called(machine)
        ));
    }

    /// A machine took an `open`: the two halves are joined.
    fn opened(&mut self, id: u64, channel: u32, welcome: serde_json::Value) {
        let Some(conn) = self.conns.get_mut(&id) else { return };
        if conn.kind != Kind::Machine {
            return;
        }
        let Some(mine) = conn.channels.get_mut(&channel) else { return };
        if mine.open {
            return;
        }
        mine.open = true;
        let half = *mine;
        if let Some(window) = self.conns.get_mut(&half.conn) {
            if let Some(theirs) = window.channels.get_mut(&half.channel) {
                theirs.open = true;
            }
            window.out.send(&Down::Opened { channel: half.channel, welcome });
        }
        self.waiting.retain(|(_, conn, theirs)| !(*conn == id && *theirs == channel));
    }

    /// One side ends a channel: the other side is told.
    fn close(&mut self, id: u64, channel: u32, why: Option<String>) {
        // A window is done with a copy.
        if let Some(reading) = self.conns.get_mut(&id).and_then(|conn| conn.copies.remove(&channel)) {
            reading.task.abort();
            return;
        }
        let Some(half) = self.conns.get_mut(&id).and_then(|conn| conn.channels.remove(&channel)) else {
            return;
        };
        self.end_half(half, why);
        let machine = if self.conns.get(&id).is_some_and(|conn| conn.kind == Kind::Machine) {
            (id, channel)
        } else {
            (half.conn, half.channel)
        };
        self.waiting.retain(|(_, conn, theirs)| (*conn, *theirs) != machine);
    }

    fn tick(&mut self) {
        let now = Instant::now();
        // Machines that did not answer an `open` in time.
        let late: Vec<(u64, u32)> = self
            .waiting
            .iter()
            .filter(|(until, _, _)| *until <= now)
            .map(|(_, conn, channel)| (*conn, *channel))
            .collect();
        self.waiting.retain(|(until, _, _)| *until > now);
        for (machine, channel) in late {
            let Some(conn) = self.conns.get_mut(&machine) else { continue };
            let Some(half) = conn.channels.get(&channel).copied() else { continue };
            if half.open {
                continue;
            }
            conn.channels.remove(&channel);
            conn.out.send(&Down::Closed { channel, why: Some("The answer came too late.".to_string()) });
            let name = self.name_of(&self.conns[&machine].device);
            self.end_half(half, Some(format!("{name} did not answer.")));
        }
        self.codes.retain(|code| code.until > now);
        // Devices that waited too long to be let in.
        let life =
            chrono::Duration::from_std(self.options.let_in_life).unwrap_or_else(|_| chrono::Duration::zero());
        let late = Utc::now() - life;
        let expired: Vec<String> = self
            .devices
            .iter()
            .filter(|known| known.waiting.as_ref().is_some_and(|waiting| waiting.since <= late))
            .map(|known| known.id.clone())
            .collect();
        for id in expired {
            if let Some(at) = self.devices.iter().position(|known| known.id == id) {
                let _ = self.turn_away(at, LET_IN_TOO_LATE);
            }
        }
        // The count of refused tries: written every few seconds at most.
        if now.duration_since(self.counted) >= Duration::from_secs(2) {
            if let Ok(mut gate) = self.gate.lock() {
                if gate.dirty() {
                    self.counted = now;
                    gate.write();
                }
            }
        }
        // `last_seen` of those who are here: once a minute at most.
        if !self.conns.is_empty() && now.duration_since(self.written) >= self.options.seen_every {
            let seen = Utc::now();
            let online: Vec<&str> = self.conns.values().map(|conn| conn.device.as_str()).collect();
            for device in self.devices.iter_mut().filter(|device| online.contains(&device.id.as_str())) {
                device.last_seen = Some(seen);
            }
            self.write_devices();
        }
    }

    // ───────────── what is asked, by a device or on this computer ─────────────

    fn pair(&mut self, look: bool) -> Result<(String, chrono::DateTime<Utc>), String> {
        let Some(address) = self.hub_file.address.clone() else { return Err(NO_ADDRESS.to_string()) };
        let code = keys::pairing_code();
        let life = self.options.code_life;
        self.codes.push(Code { hash: keys::code_hash(&code), look, until: Instant::now() + life });
        let expires =
            Utc::now() + chrono::Duration::from_std(life).unwrap_or_else(|_| chrono::Duration::zero());
        let invite = Invite { address, hub_key: self.hub_file.public_key.clone(), code };
        log(format_args!(
            "a pairing link was made ({})",
            if look { "for a device that may look" } else { "for a device that may do everything" }
        ));
        Ok((invite.link(), expires))
    }

    /// Remove a device, by id or by name: it is cut off at once.
    fn remove(&mut self, device: &str) -> Result<(), String> {
        let wanted = device.trim();
        let at = self.devices.iter().position(|known| known.id == wanted).or_else(|| {
            self.devices.iter().position(|known| known.name.to_lowercase() == wanted.to_lowercase())
        });
        let Some(at) = at else {
            return Err(format!("No device here is called {wanted}."));
        };
        // One that was never let in is refused, as it would be by hand.
        if self.devices[at].outside() {
            return self.turn_away(at, NOT_LET_IN);
        }
        // The computer this hub runs on stays: without it the server's own
        // threads could not be reached through the hub it hosts.
        if self.hub_file.own_device.as_deref() == Some(self.devices[at].id.as_str()) {
            return Err(runs_on(&self.devices[at].name));
        }
        let gone = self.devices.remove(at);
        if !self.write_devices() {
            self.devices.insert(at, gone);
            return Err("Connect could not save the list of devices. Try again.".to_string());
        }
        log(format_args!("{} ({}) was removed", gone.name, gone.id));
        let theirs: Vec<u64> =
            self.conns.iter().filter(|(_, conn)| conn.device == gone.id).map(|(id, _)| *id).collect();
        for conn in theirs {
            if let Some(conn) = self.conns.get(&conn) {
                conn.out.send(&Down::Removed {});
                conn.out.close();
            }
            self.drop_conn(conn, &format!("{} was removed from Connect.", gone.name));
        }
        self.said.remove(&gone.id);
        self.end_copies(&gone.id, &format!("{} was removed from Connect.", gone.name));
        // Its conversations are no longer kept here.
        if let Some(mirror) = &self.mirror {
            mirror.forget(&gone.id);
        }
        // Nothing leaves the shared set but what was this device's own.
        if let Some(shared) = &self.shared {
            shared.forget(&gone.id, self.hub_as_who());
        }
        if gone.machine {
            self.tell_machines(None);
        }
        if gone.waiting.is_some() {
            self.tell_asking();
        }
        // Its grant goes. (What it could open stays open to it: that is
        // what `octet connect new-key` is for.)
        self.prune_grants();
        Ok(())
    }

    // ───────────── the network key (grants.rs) ─────────────

    /// A device that may get the network key: a machine that may do
    /// everything.
    fn may_hold_key(&self, device: &str) -> bool {
        self.devices.iter().any(|known| {
            known.id == device && known.machine && known.rights == Rights::Everything && !known.outside()
        })
    }

    fn key_machines(&self) -> Vec<KeyMachine> {
        let Some(grants) = &self.grants else { return Vec::new() };
        self.devices
            .iter()
            .filter(|known| known.machine && known.rights == Rights::Everything && !known.outside())
            .map(|known| KeyMachine {
                device: known.id.clone(),
                name: known.name.clone(),
                public_key: known.public_key.clone(),
                granted: grants.current.is_some() && grants.of(&known.id).is_some(),
            })
            .collect()
    }

    /// What a machine connection of this device is told about the key;
    /// none when it may not hold it.
    fn grants_for(&self, device: &str) -> Option<Down> {
        let grants = self.grants.as_ref()?;
        if !self.may_hold_key(device) {
            return None;
        }
        let make = grants.current.is_none() && self.hub_file.own_device.as_deref() == Some(device);
        let mine = grants.current.as_ref().and_then(|_| grants.of(device)).map(|held| held.sealed.clone());
        let wanting = self.key_machines().into_iter().filter(|machine| !machine.granted).collect();
        Some(Down::Grants { current: grants.current.clone(), make, mine, wanting })
    }

    fn tell_grants(&self) {
        for conn in self.conns.values().filter(|conn| conn.kind == Kind::Machine) {
            if let Some(grants) = self.grants_for(&conn.device) {
                conn.out.send(&grants);
            }
        }
    }

    /// Keep `next` (written first). False when it could not be written:
    /// nothing changes then.
    fn keep_grants(&mut self, next: Grants) -> bool {
        match grants::write(&self.grants_file, &next) {
            Ok(()) => {
                self.grants = Some(next);
                true
            }
            Err(err) => {
                log(format_args!("the grants of the key for sharing secrets could not be written: {err:#}"));
                false
            }
        }
    }

    /// Grants of devices that may no longer hold the key go. When nobody
    /// holds the current key any more, there is none: the computer Connect
    /// runs on makes a new one. Everyone is told how it stands.
    fn prune_grants(&mut self) {
        let Some(grants) = &self.grants else { return };
        let mut next = grants.clone();
        next.grants.retain(|held| self.may_hold_key(&held.device));
        if next.grants.is_empty() {
            next.current = None;
        }
        if next != *grants {
            let dropped = grants.grants.len() - next.grants.len();
            if self.keep_grants(next) {
                log(format_args!("{dropped} grants of the key for sharing secrets were dropped"));
            }
        }
        self.tell_grants();
    }

    /// Grants a link gives (`Up::Grants`).
    fn take_grants(&mut self, from: &str, key: String, given: Vec<Grant>) {
        let Some(grants) = &self.grants else { return };
        if !self.may_hold_key(from) || !octet_core::shared::NetworkKey::plain_id(&key) {
            return;
        }
        let mut next = grants.clone();
        match &grants.current {
            // The first key: from the computer Connect runs on only.
            None if self.hub_file.own_device.as_deref() == Some(from) => {
                next.current = Some(key.clone());
                next.grants.clear();
            }
            // More grants of the current key: from a machine that has it.
            Some(current) if *current == key && grants.of(from).is_some() => {}
            _ => return,
        }
        let now = Utc::now();
        for grant in given {
            if !grants::fits(&grant) || !self.may_hold_key(&grant.device) || next.of(&grant.device).is_some()
            {
                continue;
            }
            next.grants.push(Held {
                device: grant.device,
                sealed: grant.sealed,
                by: from.to_string(),
                at: now,
            });
        }
        // The first key counts only with its maker's own grant.
        if next == *grants || next.of(from).is_none() {
            return;
        }
        let (first, added) =
            (grants.current.is_none(), next.grants.len().saturating_sub(grants.grants.len()));
        if self.keep_grants(next) {
            if first {
                log(format_args!("{} made the key for sharing secrets", self.called(from)));
            }
            log(format_args!(
                "{} granted the key for sharing secrets to {added} machines",
                self.called(from)
            ));
            self.tell_grants();
        }
    }

    /// `octet connect new-key`: a new key, granted to the machines there
    /// are now; every grant of the one before is forgotten.
    fn new_key(&mut self, from: &str, key: String, given: Vec<Grant>) -> Result<(), String> {
        let Some(grants) = &self.grants else { return Err(NO_SHARED.to_string()) };
        if !self.may_hold_key(from) {
            return Err(NOT_KEY_MACHINE.to_string());
        }
        if !octet_core::shared::NetworkKey::plain_id(&key) || grants.current.as_deref() == Some(key.as_str())
        {
            return Err("That is not a new key.".to_string());
        }
        if grants.current.is_some() && grants.of(from).is_none() {
            return Err(NO_KEY_HERE.to_string());
        }
        let now = Utc::now();
        let mut next = Grants { current: Some(key), grants: Vec::new() };
        for grant in given {
            if grants::fits(&grant) && self.may_hold_key(&grant.device) && next.of(&grant.device).is_none() {
                next.grants.push(Held {
                    device: grant.device,
                    sealed: grant.sealed,
                    by: from.to_string(),
                    at: now,
                });
            }
        }
        if next.of(from).is_none() {
            return Err("The new key must be granted to the computer that made it too.".to_string());
        }
        let count = next.grants.len();
        if !self.keep_grants(next) {
            return Err("Connect could not save the new key's grants. Try again.".to_string());
        }
        log(format_args!(
            "{} made a new key for sharing secrets, granted to {count} machines",
            self.called(from)
        ));
        self.tell_grants();
        Ok(())
    }

    /// A secret item that is put must be sealed with the current key.
    fn sealed_with_current(&self, kind: &str, content: Option<&serde_json::value::RawValue>) -> bool {
        let Some(content) = content else { return true };
        if !octet_core::shared::is_secret(kind) {
            return true;
        }
        #[derive(serde::Deserialize)]
        struct Sealed {
            key: String,
        }
        let current = self.grants.as_ref().and_then(|grants| grants.current.as_deref());
        serde_json::from_str::<Sealed>(content.get()).is_ok_and(|sealed| Some(sealed.key.as_str()) == current)
    }

    /// Write down which device is the computer this hub runs on. False
    /// when `hub.json` could not be written (nothing is changed then).
    fn note_own(&mut self, device: &str) -> bool {
        if self.hub_file.own_device.as_deref() == Some(device) {
            return true;
        }
        let before = self.hub_file.own_device.replace(device.to_string());
        match files::write_hub_with(&self.options.paths, &self.hub_file, self.cloudflare.as_ref()) {
            Ok(()) => true,
            Err(err) => {
                self.hub_file.own_device = before;
                log(format_args!("the hub's settings could not be written: {err:#}"));
                false
            }
        }
    }

    fn answer(&mut self, question: Question) -> Result<Reply, String> {
        match question {
            Question::Status => {
                let mut connected: Vec<Connected> = self
                    .conns
                    .values()
                    .map(|conn| Connected {
                        device: conn.device.clone(),
                        name: self.name_of(&conn.device),
                        kind: conn.kind,
                    })
                    .collect();
                connected.sort_by(|a, b| (&a.name, a.kind.as_str()).cmp(&(&b.name, b.kind.as_str())));
                Ok(Reply::Status(Status {
                    port: self.port,
                    address: self.hub_file.address.clone(),
                    name: self.hub_file.name.clone(),
                    version: octet_core::version().to_string(),
                    connected,
                    devices: self.devices.iter().filter(|known| !known.outside()).count(),
                    mirror: self.mirror.as_ref().map(Mirror::size),
                    shared: self.shared.as_ref().map(Shared::count),
                    approval: self.hub_file.lets_in(),
                    public: self.hub_file.public,
                    tries: Some(self.tries()),
                    waiting: self.devices.iter().filter(|known| known.waiting.is_some()).count(),
                    published: self.cloudflare.as_ref().map(|published| {
                        Box::new(Published {
                            name: published.name.clone(),
                            tunnel: published.tunnel.clone(),
                            tunnel_name: published.tunnel_name.clone(),
                            state: self.options.tunnel.as_ref().map(|tunnel| tunnel.state()),
                        })
                    }),
                }))
            }
            Question::Pair { look } => {
                self.pair(look).map(|(link, expires)| Reply::Pairing { link, expires })
            }
            Question::Devices => Ok(Reply::Devices(self.device_list())),
            Question::Remove { device } => self.remove(&device).map(|()| Reply::Done),
            Question::AddMachine { name, public_key } => {
                if !keys::is_public_key(&public_key) {
                    return Err("That is not a key a device of Octet made.".to_string());
                }
                if let Some(at) = self.devices.iter().position(|known| known.public_key == public_key) {
                    let id = self.devices[at].id.clone();
                    // (Nor does it wait for anything it asked with a link.)
                    if self.devices[at].waiting.take().is_some() {
                        if !self.write_devices() {
                            return Err("Connect could not save its settings. Try again.".to_string());
                        }
                        self.tell_machines(None);
                        self.tell_asking();
                    }
                    // (A hub set up before it kept this learns it here.)
                    if !self.note_own(&id) {
                        return Err("Connect could not save its settings. Try again.".to_string());
                    }
                    return Ok(Reply::Added { device: id });
                }
                // (The computer Connect runs on never waits to be let in.)
                let record = DeviceRecord {
                    id: files::device_id(),
                    name: files::unique_name(&self.devices, &name, None),
                    machine: true,
                    rights: Rights::Everything,
                    public_key,
                    added: Utc::now(),
                    last_seen: None,
                    waiting: None,
                };
                let id = record.id.clone();
                self.devices.push(record);
                if !self.write_devices() {
                    self.devices.pop();
                    return Err("Connect could not save the new device. Try again.".to_string());
                }
                if !self.note_own(&id) {
                    self.devices.pop();
                    self.write_devices();
                    return Err("Connect could not save the new device. Try again.".to_string());
                }
                log(format_args!("{} was added as this computer's own engine", self.called(&id)));
                self.tell_machines(None);
                self.tell_grants();
                Ok(Reply::Added { device: id })
            }
            Question::SetAddress { address, tailscale, public } => {
                if let Some(published) = &self.cloudflare {
                    return Err(published_at(&published.name));
                }
                let address = Address::parse(&address).map_err(|err| err.to_string())?.text();
                let before = self.hub_file.clone();
                self.hub_file.address = Some(address);
                if tailscale.is_some() {
                    self.hub_file.tailscale = tailscale;
                }
                // A public address: new devices always have to be let in.
                if let Some(public) = public {
                    self.hub_file.public = public;
                    if public {
                        self.hub_file.approval = true;
                    }
                }
                if let Err(err) = files::write_hub_with(&self.options.paths, &self.hub_file, None) {
                    self.hub_file = before;
                    log(format_args!("the hub's settings could not be written: {err:#}"));
                    return Err("Connect could not save its address. Try again.".to_string());
                }
                self.tell_gate((before.lets_in(), before.public));
                Ok(Reply::Done)
            }
            Question::Publish { name, tunnel, tunnel_name, address } => {
                let Some(runner) = self.options.tunnel.clone() else {
                    return Err(NO_TUNNEL.to_string());
                };
                let address = address.unwrap_or_else(|| format!("wss://{name}"));
                let address = Address::parse(&address).map_err(|err| err.to_string())?.text();
                let published = Cloudflare { name, tunnel, tunnel_name };
                let before = (self.hub_file.clone(), self.cloudflare.clone());
                self.hub_file.address = Some(address);
                self.hub_file.public = true;
                self.hub_file.approval = true;
                if let Err(err) = files::write_hub_with(&self.options.paths, &self.hub_file, Some(&published))
                {
                    (self.hub_file, self.cloudflare) = before;
                    log(format_args!("the hub's settings could not be written: {err:#}"));
                    return Err("Connect could not save its settings. Try again.".to_string());
                }
                log(format_args!("published at {}: the tunnel is started", published.name));
                runner.start(&published, self.port);
                self.cloudflare = Some(published);
                self.tell_gate((before.0.lets_in(), before.0.public));
                Ok(Reply::Done)
            }
            Question::Unpublish => {
                if let Some(runner) = &self.options.tunnel {
                    runner.stop();
                }
                // (Nothing published: an address given another way stays.)
                if self.cloudflare.is_none() {
                    return Ok(Reply::Done);
                }
                let before = (self.hub_file.clone(), self.cloudflare.clone());
                self.hub_file.address = None;
                self.hub_file.public = false;
                self.cloudflare = None;
                if let Err(err) = files::write_hub_with(&self.options.paths, &self.hub_file, None) {
                    (self.hub_file, self.cloudflare) = before;
                    log(format_args!("the hub's settings could not be written: {err:#}"));
                    return Err("Connect could not save its settings. Try again.".to_string());
                }
                log(format_args!("unpublished: the tunnel is stopped"));
                self.tell_gate((before.0.lets_in(), before.0.public));
                Ok(Reply::Done)
            }
            Question::SetApproval { on } => {
                if !on && self.hub_file.public {
                    return Err(ALWAYS_LET_IN.to_string());
                }
                if self.hub_file.approval == on {
                    return Ok(Reply::Done);
                }
                let before = self.hub_file.clone();
                self.hub_file.approval = on;
                if let Err(err) =
                    files::write_hub_with(&self.options.paths, &self.hub_file, self.cloudflare.as_ref())
                {
                    self.hub_file = before;
                    log(format_args!("the hub's settings could not be written: {err:#}"));
                    return Err("Connect could not save its settings. Try again.".to_string());
                }
                log(format_args!(
                    "{}",
                    if on {
                        "new devices have to be let in from now on"
                    } else {
                        "new devices are in at once from now on"
                    }
                ));
                self.tell_gate((before.lets_in(), before.public));
                Ok(Reply::Done)
            }
            Question::Asking => Ok(Reply::Asking(self.asking_list())),
            Question::LetIn { device } => self.let_in(&device).map(|()| Reply::Done),
            Question::Refuse { device } => self.refuse(&device).map(|()| Reply::Done),
            Question::Stop => Ok(Reply::Done),
            // (Answered by the shared set itself: `ask_shared`.)
            Question::Shared | Question::SharedUse { .. } | Question::SharedDrop { .. } => {
                Err(NO_SHARED.to_string())
            }
        }
    }
}
