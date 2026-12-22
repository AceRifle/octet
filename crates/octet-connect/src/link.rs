//! The link: the small program on a computer that runs threads, which
//! connects that computer outward to the user's Connect.
//!
//! It is started by the engine (`octet __link`) and ends with it. For every
//! window that comes in through the hub it opens an ordinary window
//! connection of its own to this computer's engine, says the engine's
//! `Hello` itself (so nothing from outside can come in as anything but a
//! window), and passes the lines both ways. Every request from outside is
//! held, before the engine sees it, to the lower of what that device may do
//! and what this computer lets Connect do right now (`Settings::connect`):
//! see [`check`].
//!
//! It also keeps the hub's copy of this computer's conversations current
//! (`follow.rs`), whatever `Settings::connect` says: from its own engine
//! connection it takes the list of all threads and every changed summary,
//! and the events it reads from the threads' files. And it tells the hub
//! whenever this computer is set to *only keep a copy* (`mirror_only`), so
//! that the hub answers a window from that copy instead of asking here.
//!
//! What it keeps on disk: `connect/link.json`, saying what it is doing
//! ([`LinkStatus`]), and `connect/link.lock`, which it holds open so that
//! only one link runs per home. What it writes to its log (the error
//! output, which the engine sends to `logs/link.log`): the connection's
//! ups and downs, channels opening and closing with the device's name, and
//! every request that acts or is refused, by its name and thread. Never a
//! message's text, what is typed into a terminal, a code or a key.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use chrono::{DateTime, Utc};
use octet_core::ipc;
use octet_core::paths::Paths;
use octet_core::proto::{
    Access, ConnectAccess, EngineFrame, Hello, Notification, Request, Response, Role, SharedEntry,
    SharedFailure, SharedItem, SharedKey, UiFrame, Welcome,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;

use crate::carry::{self, Engine};
pub use crate::carry::{SharedNote, SharedStatus, HAS_KEY, WAITING_FOR_KEY};
use crate::client::{Incoming, Session, SessionOptions, State};
use crate::files::{self, Joined};
use crate::follow::{self, Heard};
use crate::grants::Keeper;
use crate::keys::PrivateKey;
use crate::wire::{Kind, Rights, ALERTS};

/// How long the link waits for an engine that is not there yet.
const ENGINE_WAIT: Duration = Duration::from_secs(60);
/// How long the engine has to answer a greeting or a question.
const ANSWER_WAIT: Duration = Duration::from_secs(10);
/// How often the link looks whether this computer is still joined.
const JOINED_EVERY: Duration = Duration::from_secs(3);

/// What the link is doing, as `octet connect status` shows it
/// (`connect/link.json`). Written whenever the state changes; removed when
/// the link ends, except when the hub turned this device away for good:
/// then it stays, with the reason.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct LinkStatus {
    /// The link's process.
    pub pid: u32,
    /// `connecting`, `up`, `down`, `waiting` (to be let in: `code` says
    /// by which code), `stopped`, or `refused` (it waited and was not let
    /// in: this computer has left that Connect).
    pub state: String,
    /// Why it is down or has stopped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// While it waits to be let in: the code to check where it is let in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// Since when it is in this state.
    pub since: DateTime<Utc>,
    /// The device this computer was joined as when the link ran.
    #[serde(default)]
    pub device: String,
    /// How this computer stands with the set your computers have in
    /// common: in step, catching up, or not taking part and why. `None`
    /// from a link of before it, and until the link has looked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<SharedStatus>,
}

pub fn status_file(paths: &Paths) -> PathBuf {
    paths.connect_dir().join("link.json")
}

/// What the link last said about itself; `None` when there is nothing.
pub fn read_status(paths: &Paths) -> Option<LinkStatus> {
    files::read(&status_file(paths)).ok().flatten()
}

/// Forget what a link left behind (when this computer joins or leaves).
pub fn clear_status(paths: &Paths) {
    let _ = std::fs::remove_file(status_file(paths));
}

/// The link waited to be let in and was refused: it removed `joined.json`,
/// and what started it is to forget this computer's key for that Connect.
pub fn turned_away(paths: &Paths) -> bool {
    read_status(paths).is_some_and(|status| status.state == "refused")
}

fn log(line: std::fmt::Arguments<'_>) {
    crate::log_line("link", line);
}

/// Writes `link.json`: what the connection is doing, and beside it what
/// is to be said about the shared set. Either may change; the file is
/// always written whole from both.
struct Status {
    paths: Paths,
    device: String,
    last: Mutex<Option<LinkStatus>>,
}

impl Status {
    fn new(paths: &Paths, device: &str) -> Status {
        Status { paths: paths.clone(), device: device.to_string(), last: Mutex::new(None) }
    }

    fn write(&self, state: &str, why: Option<&str>) {
        self.write_with(state, why, None);
    }

    fn write_with(&self, state: &str, why: Option<&str>, code: Option<&str>) {
        let Ok(mut last) = self.last.lock() else { return };
        let status = LinkStatus {
            pid: std::process::id(),
            state: state.to_string(),
            why: why.map(str::to_string),
            code: code.map(str::to_string),
            since: Utc::now(),
            device: self.device.clone(),
            shared: last.as_ref().and_then(|last| last.shared.clone()),
        };
        self.put(&status);
        *last = Some(status);
    }

    /// What is to be said about the shared set changed.
    fn shared(&self, shared: SharedStatus) {
        let Ok(mut last) = self.last.lock() else { return };
        let Some(status) = last.as_mut() else { return };
        status.shared = Some(shared);
        self.put(status);
    }

    fn put(&self, status: &LinkStatus) {
        if let Err(err) = files::write(&status_file(&self.paths), status) {
            log(format_args!("what the link is doing could not be written down: {err:#}"));
        }
    }
}

/// Only one link runs per home: the one that holds `connect/link.lock`.
/// The system lets go of it when the process ends, however it ends. `None`:
/// another link is running.
fn only_one(paths: &Paths) -> Option<std::fs::File> {
    let _ = std::fs::create_dir_all(paths.connect_dir());
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(paths.connect_dir().join("link.lock"))
        .ok()?;
    // A link that is just ending (its engine was replaced) gets a moment.
    for _ in 0..15 {
        match file.try_lock() {
            Ok(()) => return Some(file),
            Err(std::fs::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(200)),
            // No locks on this file system: go by the process the last link
            // wrote down instead.
            Err(std::fs::TryLockError::Error(_)) => {
                let other = read_status(paths).is_some_and(|left| {
                    left.pid != std::process::id() && octet_core::proc::is_alive(left.pid)
                });
                return (!other).then_some(file);
            }
        }
    }
    None
}

/// What every channel of a link needs to know.
struct Shared {
    /// What this computer is called in the user's Connect.
    machine: String,
    /// The version of this computer's engine.
    version: String,
    /// The engine's local address.
    socket: String,
    /// What this computer lets Connect do, as it is now.
    access: watch::Receiver<ConnectAccess>,
}

/// Open a window connection to the engine: the `Hello` is said here, by
/// the link, and by nobody else.
async fn greet(socket: &str, background: bool) -> std::io::Result<(ipc::Conn, Welcome)> {
    let mut conn = ipc::connect(socket).await?;
    conn.writer
        .write(&Hello {
            role: Role::Ui,
            version: octet_core::version().to_string(),
            protocol: octet_core::PROTOCOL,
            thread: None,
            terminal: None,
            background,
        })
        .await?;
    let no_answer = || std::io::Error::other("the engine did not answer");
    match tokio::time::timeout(ANSWER_WAIT, conn.reader.read::<Welcome>()).await {
        Ok(Ok(Some(Ok(welcome)))) => Ok((conn, welcome)),
        Ok(Err(err)) => Err(err),
        _ => Err(no_answer()),
    }
}

/// Whether this computer is still joined the way it was when the link
/// started. A file that cannot be read just now does not count as leaving.
fn still_joined(paths: &Paths, as_before: &Joined) -> bool {
    match files::read_joined(paths) {
        Ok(Some(now)) => now.machine && now.device == as_before.device && now.address == as_before.address,
        Ok(None) => false,
        Err(_) => true,
    }
}

/// Run the link for this home until its engine goes, this computer leaves
/// its Connect, or the hub turns it away for good. `key` is this
/// computer's device key, from the key store; `keeper` is where the
/// network key the machines seal their secrets with is kept (the key
/// store too: see [`crate::grants`]).
///
/// Returns at once when this computer has not joined a Connect as one that
/// runs threads, and when another link is already running for this home.
pub async fn run(paths: Paths, key: PrivateKey, keeper: Arc<dyn Keeper>) -> Result<()> {
    let Some(joined) = files::read_joined(&paths)? else { return Ok(()) };
    if !joined.machine {
        return Ok(());
    }
    let Some(_only) = only_one(&paths) else {
        log(format_args!("another link is already running for this home"));
        return Ok(());
    };
    let status = Arc::new(Status::new(&paths, &joined.device));
    status.write("connecting", None);
    let kept = match serve(&paths, &joined, key, keeper, &status).await {
        Ok(kept) => kept,
        Err(err) => {
            log(format_args!("{err:#}"));
            false
        }
    };
    if !kept {
        clear_status(&paths);
    }
    Ok(())
}

/// The link's work. True when what it wrote about itself is to stay (the
/// hub turned this device away for good).
async fn serve(
    paths: &Paths,
    joined: &Joined,
    key: PrivateKey,
    keeper: Arc<dyn Keeper>,
    status: &Arc<Status>,
) -> Result<bool> {
    // One connection of its own to the engine: it says which version and
    // capabilities this computer has, it follows the switch, and it is
    // what ends the link when the engine goes.
    let socket = paths.socket();
    let started = tokio::time::Instant::now();
    let (control, welcome) = loop {
        match greet(&socket, true).await {
            Ok(greeted) => break greeted,
            // Not there yet: a little later, for a minute at most.
            Err(_) if started.elapsed() < ENGINE_WAIT => {
                if !still_joined(paths, joined) {
                    return Ok(false);
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            Err(err) => bail!("Octet's engine on this computer could not be reached ({err})"),
        }
    };
    if welcome.protocol != octet_core::PROTOCOL {
        bail!(
            "the engine on this computer (Octet {}) and this link (Octet {}) cannot talk",
            welcome.version,
            octet_core::version()
        );
    }
    let ipc::Conn { mut reader, mut writer } = control;
    writer.write(&UiFrame { id: 1, req: Request::Settings, request_id: None }).await?;
    let first = async {
        loop {
            match reader.read::<EngineFrame>().await {
                Ok(Some(Ok(EngineFrame::Response {
                    id: 1, ok: Some(Response::Settings(settings)), ..
                }))) => return Ok(settings.connect),
                Ok(Some(Ok(EngineFrame::Response { id: 1, .. }))) => {
                    bail!("the engine did not say what Connect may do here")
                }
                Ok(Some(_)) => continue,
                Ok(None) | Err(_) => bail!("the engine went away"),
            }
        }
    };
    let access = tokio::time::timeout(ANSWER_WAIT, first)
        .await
        .map_err(|_| anyhow!("the engine did not say what Connect may do here"))??;
    // `switched` is the switch as the engine says it; `access` is what the
    // channels go by, and follows it once the hub was told (below).
    let (switch, mut switched) = watch::channel(access);
    let (passed_on, access) = watch::channel(access);
    log(format_args!(
        "started for {} ({}), engine {}; other devices may: {}",
        joined.name,
        joined.device,
        welcome.version,
        access_word(*access.borrow())
    ));
    // For the copy Connect keeps: every thread there is, archived ones
    // and sub-agents' included; changed ones follow as notifications.
    const THREADS: u64 = 2;
    writer
        .write(&UiFrame {
            id: THREADS,
            req: Request::ThreadList { include_archived: true },
            request_id: None,
        })
        .await?;
    let (heard, hearing) = mpsc::unbounded_channel();
    // The engine's alerts (it says them to every window, this connection
    // too): passed to the hub, for the windows that asked.
    let (alert, mut alerts) = mpsc::unbounded_channel::<(Option<String>, Option<String>, String, String)>();
    // Follows the switch and the threads for as long as the engine is there.
    let mut engine = tokio::spawn(async move {
        // (Held so that the connection stays open.)
        let _writer = writer;
        loop {
            match reader.read::<EngineFrame>().await {
                Ok(Some(Ok(EngineFrame::Notify(Notification::Settings(settings))))) => {
                    let changed = switch.send_if_modified(|access| {
                        let changed = *access != settings.connect;
                        *access = settings.connect;
                        changed
                    });
                    if changed {
                        log(format_args!("other devices may now: {}", access_word(settings.connect)));
                    }
                }
                Ok(Some(Ok(EngineFrame::Notify(Notification::Thread(snapshot))))) => {
                    let _ = heard.send(Heard::Thread(Box::new(snapshot)));
                }
                Ok(Some(Ok(EngineFrame::Notify(Notification::ThreadDeleted { thread })))) => {
                    let _ = heard.send(Heard::Deleted(thread));
                }
                Ok(Some(Ok(EngineFrame::Notify(Notification::Alert {
                    id,
                    thread,
                    kind: _,
                    quiet_phone,
                    title,
                    text,
                })))) => {
                    if !quiet_phone {
                        let _ = alert.send((id, thread, title, text));
                    }
                }
                Ok(Some(Ok(EngineFrame::Response { id: THREADS, ok, .. }))) => match ok {
                    Some(Response::Threads(threads)) => {
                        let _ = heard.send(Heard::Threads(threads));
                    }
                    _ => log(format_args!(
                        "mirror: the engine did not list its threads; no copies are sent to Connect"
                    )),
                },
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => break,
            }
        }
    });

    let secrets = carry::Secrets { device: key.clone(), keeper };
    let mut options = SessionOptions::new(joined, key, Kind::Machine);
    options.version = welcome.version.clone();
    options.capabilities = welcome.capabilities.clone();
    options.mirror_only = *access.borrow() == ConnectAccess::Copy;
    let mut session = Session::start(options)?;
    let mut state = session.state();
    // Never in the way of the channels: a task of its own, which reads
    // files off the runtime's threads.
    let following = session
        .mirror()
        .map(|said| tokio::spawn(follow::run(paths.clone(), hearing, said, follow::Pace::default())));
    // The set this computer has in common with the others: a task of its
    // own too, with an engine connection of its own.
    let carrying = session.shared().map(|hub| {
        let (poke, poked) = mpsc::unbounded_channel();
        let said = status.clone();
        tokio::spawn(carry::run(carry::Setup {
            paths: paths.clone(),
            device: joined.device.clone(),
            hub_key: joined.hub_key.clone(),
            engine: OwnEngine { socket: socket.clone(), conn: None, next: 0, poke },
            engine_can: welcome.capabilities.iter().any(|capability| capability == "shared"),
            hub,
            access: access.clone(),
            poke: poked,
            pace: carry::Pace::default(),
            say: Box::new(move |shared| said.shared(shared)),
            secrets: Some(secrets),
        }))
    });
    let shared =
        Arc::new(Shared { machine: joined.name.clone(), version: welcome.version.clone(), socket, access });
    let mut channels = JoinSet::new();
    let mut look = tokio::time::interval(JOINED_EVERY);
    let mut taking = true;
    let mut kept = false;
    // Whether the link is up already: being up is said once, not again
    // each time the list of machines changes.
    let mut up = false;
    loop {
        tokio::select! {
            _ = &mut engine => {
                log(format_args!("the engine on this computer went away; the link ends with it"));
                break;
            }
            changed = state.changed() => {
                if changed.is_err() {
                    break;
                }
                let now = state.borrow_and_update().clone();
                let was_up = std::mem::replace(&mut up, matches!(now, State::Up { .. }));
                match now {
                    State::Connecting => status.write("connecting", None),
                    State::Up { .. } if was_up => {}
                    State::Up { you, hub_version, .. } => {
                        log(format_args!("connected as {} (Connect {hub_version})", you.name));
                        status.write("up", None);
                    }
                    State::Down { why, .. } => {
                        log(format_args!("not connected: {why}"));
                        status.write("down", Some(&why));
                    }
                    State::Waiting { code } => {
                        log(format_args!("connected, and waits to be let in (code {code})"));
                        status.write_with("waiting", None, Some(&code));
                    }
                    // It waited and was not let in: this computer is not
                    // part of that Connect (any more).
                    State::Stopped { why } if session.turned_away() => {
                        log(format_args!("not let in: {why}"));
                        status.write("refused", Some(&why));
                        if let Err(err) = files::clear_joined(paths) {
                            log(format_args!("what this computer joined could not be forgotten: {err:#}"));
                        }
                        kept = true;
                        break;
                    }
                    State::Stopped { why } => {
                        log(format_args!("stopped: {why}"));
                        status.write("stopped", Some(&why));
                        kept = true;
                        break;
                    }
                }
            }
            changed = switched.changed() => {
                // (The engine's side is gone: the link ends just below.)
                if changed.is_err() {
                    break;
                }
                // The hub hears it before the channels do: when they close
                // and their windows open again at once, the hub already
                // answers from its copy (or passes them on again).
                let now = *switched.borrow_and_update();
                session.mirror_only(now == ConnectAccess::Copy);
                passed_on.send_replace(now);
            }
            incoming = session.incoming(), if taking => match incoming {
                Some(incoming) => {
                    channels.spawn(channel(incoming, shared.clone()));
                }
                // The session has stopped; its state says why.
                None => taking = false,
            },
            Some(_) = channels.join_next(), if !channels.is_empty() => {}
            // (What it says is not logged: a thread's title is the user's.)
            Some((id, thread, title, text)) = alerts.recv() => {
                let passes = session.hub_capabilities().is_some_and(|can| can.iter().any(|it| it == ALERTS));
                if passes {
                    session.alert_with_id(id, thread, title, text);
                }
            }
            _ = look.tick() => {
                if !still_joined(paths, joined) {
                    log(format_args!("this computer left its Connect; the link ends"));
                    break;
                }
            }
        }
    }
    // Everything is closed: the channels end with the session (and each
    // says why when it was the engine that went).
    engine.abort();
    if let Some(following) = following {
        following.abort();
    }
    if let Some(carrying) = carrying {
        carrying.abort();
    }
    let closing = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        drop(session);
        while channels.join_next().await.is_some() {}
    };
    let _ = tokio::time::timeout(Duration::from_secs(2), closing).await;
    Ok(kept)
}

// ───────────────────────── the engine, for the shared set ─────────────────────────

/// How long the engine has to answer a request about the shared set
/// (taking in a skill writes files).
const SHARED_WAIT: Duration = Duration::from_secs(60);

/// The link's own connection to this computer's engine for the shared
/// set: its three requests, one at a time. It is opened when first needed
/// and again after it was lost.
struct OwnEngine {
    socket: String,
    conn: Option<EngineLine>,
    next: u64,
    /// Told when the engine says something of the shared set changed here.
    poke: mpsc::UnboundedSender<()>,
}

struct EngineLine {
    writer: ipc::FrameWriter,
    answers: mpsc::UnboundedReceiver<(u64, Option<Response>, Option<String>)>,
    reader: tokio::task::JoinHandle<()>,
}

impl Drop for EngineLine {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

impl OwnEngine {
    async fn ask(&mut self, req: Request) -> Result<Response, String> {
        const GONE: &str = "Octet on this computer did not answer";
        if self.conn.is_none() {
            let (conn, _) = greet(&self.socket, true).await.map_err(|_| GONE.to_string())?;
            let ipc::Conn { mut reader, writer } = conn;
            let (answered, answers) = mpsc::unbounded_channel();
            let poke = self.poke.clone();
            // Everything the engine says is read, so that nothing piles
            // up; only answers and the one notice are of interest.
            let reader = tokio::spawn(async move {
                loop {
                    match reader.read::<EngineFrame>().await {
                        Ok(Some(Ok(EngineFrame::Response { id, ok, err }))) => {
                            if answered.send((id, ok, err)).is_err() {
                                break;
                            }
                        }
                        Ok(Some(Ok(EngineFrame::Notify(Notification::SharedChanged {})))) => {
                            let _ = poke.send(());
                        }
                        Ok(Some(_)) => {}
                        Ok(None) | Err(_) => break,
                    }
                }
            });
            self.conn = Some(EngineLine { writer, answers, reader });
        }
        self.next += 1;
        let id = self.next;
        let Some(line) = self.conn.as_mut() else { return Err(GONE.to_string()) };
        let answer = async {
            line.writer.write(&UiFrame { id, req, request_id: None }).await.ok()?;
            loop {
                let (answered, ok, err) = line.answers.recv().await?;
                if answered == id {
                    return Some((ok, err));
                }
            }
        };
        match tokio::time::timeout(SHARED_WAIT, answer).await {
            Ok(Some((Some(response), _))) => Ok(response),
            // The engine's own sentence: it refused the request.
            Ok(Some((None, err))) => Err(err.unwrap_or_else(|| GONE.to_string())),
            // No answer, or the connection is gone: a new one next time.
            Ok(None) | Err(_) => {
                self.conn = None;
                Err(GONE.to_string())
            }
        }
    }
}

impl Engine for OwnEngine {
    async fn list(&mut self) -> Result<Vec<SharedEntry>, String> {
        match self.ask(Request::SharedList {}).await? {
            Response::SharedList { items } => Ok(items),
            _ => Err("Octet on this computer gave an answer the link did not expect".to_string()),
        }
    }

    async fn get(&mut self, keys: Vec<SharedKey>) -> Result<Vec<SharedItem>, String> {
        match self.ask(Request::SharedGet { keys }).await? {
            Response::Shared { items } => Ok(items),
            _ => Err("Octet on this computer gave an answer the link did not expect".to_string()),
        }
    }

    async fn apply(&mut self, items: Vec<SharedItem>) -> Result<Vec<SharedFailure>, String> {
        match self.ask(Request::SharedApply { items }).await? {
            Response::SharedApplied { failed } => Ok(failed),
            _ => Err("Octet on this computer gave an answer the link did not expect".to_string()),
        }
    }
}

fn access_word(access: ConnectAccess) -> &'static str {
    match access {
        ConnectAccess::Everything => "everything",
        ConnectAccess::Look => "look",
        ConnectAccess::Copy => "nothing",
    }
}

fn only_a_copy(machine: &str) -> String {
    format!("{machine} is closed to other devices right now. Nothing there can be opened from outside.")
}

/// One window that came in: a connection of its own to the engine, and the
/// lines passed both ways until either side ends.
async fn channel(incoming: Incoming, shared: Arc<Shared>) {
    let (who, rights) = (incoming.name.clone(), incoming.rights);
    if *shared.access.borrow() == ConnectAccess::Copy {
        log(format_args!("{who} was not let in: this computer is closed to other devices"));
        incoming.refuse(&only_a_copy(&shared.machine));
        return;
    }
    let (conn, welcome) = match greet(&shared.socket, false).await {
        Ok(greeted) => greeted,
        Err(err) => {
            log(format_args!("{who} could not be connected to the engine: {err}"));
            incoming.refuse(&format!("{}'s Octet did not answer. Try again in a moment.", shared.machine));
            return;
        }
    };
    let Ok(mut channel) = incoming.accept(&welcome) else { return };
    log(format_args!("{who} opened a connection ({})", rights_word(rights)));
    let ipc::Conn { mut reader, mut writer } = conn;
    let sender = channel.sender();
    let mut access = shared.access.clone();
    let stopped = || format!("{}'s Octet was stopped or is starting again.", shared.machine);
    // `Some`: this side ends it, and says why.
    let why: Option<String> = loop {
        tokio::select! {
            frame = channel.next() => match frame {
                None => break None,
                Some(text) => {
                    // What this computer lets Connect do right now.
                    let switch = *access.borrow();
                    match check(&text, rights, switch, &shared.machine, &shared.version) {
                        Verdict::Drop => {}
                        Verdict::Pass { line, acts } => {
                            if let Some(named) = acts {
                                log(format_args!("{who}: {named}"));
                            }
                            if writer.write_line(&line).await.is_err() {
                                break Some(stopped());
                            }
                        }
                        Verdict::Refuse { id, err, named, why } => {
                            log(format_args!("{who}: {named} refused ({why})"));
                            let answer = EngineFrame::Response { id, ok: None, err: Some(err) };
                            if sender.send(&answer).is_err() {
                                break None;
                            }
                        }
                    }
                }
            },
            line = reader.line() => match line {
                // Lines of the engine go out untouched.
                Ok(Some(line)) => {
                    if sender.send_text(&line).is_err() && sender.is_closed() {
                        break None;
                    }
                }
                Ok(None) | Err(_) => break Some(stopped()),
            },
            changed = access.changed() => {
                if changed.is_err() {
                    break Some(stopped());
                }
                if *access.borrow_and_update() == ConnectAccess::Copy {
                    break Some(only_a_copy(&shared.machine));
                }
            }
        }
    };
    match why {
        Some(why) => {
            log(format_args!("the connection of {who} was closed: {why}"));
            channel.close_because(&why);
        }
        None => {
            log(format_args!(
                "the connection of {who} closed{}",
                channel.why().map(|why| format!(": {why}")).unwrap_or_default()
            ));
        }
    }
}

fn rights_word(rights: Rights) -> &'static str {
    match rights {
        Rights::Everything => "may do everything",
        Rights::Look => "may only look",
    }
}

/// A request by its name and thread, for the log: never what it carries.
#[derive(Debug, PartialEq)]
pub(crate) struct Named {
    name: String,
    thread: Option<String>,
}

impl std::fmt::Display for Named {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.thread {
            Some(thread) => write!(f, "{} (thread {thread})", self.name),
            None => write!(f, "{}", self.name),
        }
    }
}

impl Named {
    fn of(request: &Request) -> Named {
        // The name is the variant's, as it is written on the wire; the
        // thread is the request's own field of that name.
        let (name, inside) = match serde_json::to_value(request) {
            Ok(Value::String(name)) => (name, Value::Null),
            Ok(Value::Object(map)) => match map.into_iter().next() {
                Some((name, inside)) => (name, inside),
                None => ("request".to_string(), Value::Null),
            },
            _ => ("request".to_string(), Value::Null),
        };
        let thread =
            inside.get("thread").or_else(|| inside.get("parent")).and_then(Value::as_str).map(str::to_string);
        Named { name, thread }
    }

    fn unknown() -> Named {
        Named { name: "a request this Octet does not know".to_string(), thread: None }
    }
}

/// What happens to one frame from outside.
#[derive(Debug)]
pub(crate) enum Verdict {
    /// Not a request at all (no usable `id`): it goes nowhere.
    Drop,
    /// It goes to the engine, as this line. `acts`: it changes something,
    /// and is written to the log by this name.
    Pass { line: String, acts: Option<Named> },
    /// The link answers it itself; the engine never sees it.
    /// `err` is the sentence for the person there, `why` the same in
    /// short for the log.
    Refuse { id: u64, err: String, named: Named, why: &'static str },
}

/// One frame from outside, read the way the engine reads it: loosely
/// first, then the request.
pub(crate) enum Asked {
    /// Not a request at all (no usable `id`).
    Nothing,
    /// A request this build does not know, with its `id`.
    Unknown { id: u64 },
    /// `frame` is everything that was read, to be written out again.
    Request { id: u64, request: Box<Request>, frame: Value },
}

pub(crate) fn asked(text: &str) -> Asked {
    let Ok(frame) = serde_json::from_str::<Value>(text) else { return Asked::Nothing };
    let Some(id) = frame.get("id").and_then(Value::as_u64) else { return Asked::Nothing };
    match serde_json::from_value::<Request>(frame.get("req").cloned().unwrap_or(Value::Null)) {
        Ok(request) => Asked::Request { id, request: Box::new(request), frame },
        Err(_) => Asked::Unknown { id },
    }
}

/// The answer to a request that the Octet asked does not know. `whose` is
/// the computer that Octet runs on.
pub(crate) fn not_known(whose: &str, version: &str) -> String {
    format!("{whose}'s Octet ({version}) does not know this request. Update Octet there.")
}

/// Hold one frame from outside to what its device may do: `rights` is the
/// device's, `switch` what this computer lets Connect do right now.
///
/// The frame is read the way the engine reads it (loosely first, then the
/// request), and what goes on is written out again from what was read: one
/// line, holding exactly what was checked.
pub(crate) fn check(
    text: &str,
    rights: Rights,
    switch: ConnectAccess,
    machine: &str,
    version: &str,
) -> Verdict {
    let (id, request, value) = match asked(text) {
        Asked::Nothing => return Verdict::Drop,
        Asked::Unknown { id } => {
            return Verdict::Refuse {
                id,
                err: not_known(machine, version),
                named: Named::unknown(),
                why: "not known",
            }
        }
        Asked::Request { id, request, frame } => (id, *request, frame),
    };
    let refuse = |err: String, named: Named, why: &'static str| Verdict::Refuse { id, err, named, why };
    let named = Named::of(&request);
    match request.access() {
        Access::Here => refuse(
            format!("This can only be done at {machine} itself."),
            named,
            "only at the computer itself",
        ),
        Access::Act if rights != Rights::Everything => {
            refuse(format!("This device may only look at {machine}."), named, "the device may only look")
        }
        Access::Act if switch != ConnectAccess::Everything => refuse(
            format!("{machine} lets other devices only look right now."),
            named,
            "this computer lets other devices only look",
        ),
        Access::Act => {
            let mut value = value;
            if matches!(request, Request::SignInStart { .. }) {
                from_another_device(&mut value);
            }
            match serde_json::to_string(&value) {
                Ok(line) => Verdict::Pass { line, acts: Some(named) },
                Err(_) => Verdict::Drop,
            }
        }
        Access::Look => match serde_json::to_string(&value) {
            Ok(line) => Verdict::Pass { line, acts: None },
            Err(_) => Verdict::Drop,
        },
    }
}

/// A sign-in asked through Connect is always one for the device that asked:
/// its page opens there and its code is typed there, never at this computer
/// and never without a code (`Request::SignInStart`'s `device` and
/// `code_free`), whatever the frame said. A window at the computer does not
/// come this way.
fn from_another_device(frame: &mut Value) {
    let asked =
        frame.get_mut("req").and_then(|req| req.get_mut("sign_in_start")).and_then(Value::as_object_mut);
    if let Some(asked) = asked {
        asked.insert("device".into(), Value::Bool(true));
        asked.remove("code_free");
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_sign_in_through_connect_is_always_for_the_device_that_asked() {
        let asked = json!({ "id": 9, "req": { "sign_in_start": {
            "provider": "antigravity", "device": false, "code_free": true } }, "request_id": "s-1" });
        let (frame, acts) = passed(checked(asked, Rights::Everything, ConnectAccess::Everything));
        assert_eq!(
            frame,
            json!({ "id": 9, "req": { "sign_in_start": { "provider": "antigravity", "device": true } },
                "request_id": "s-1" })
        );
        assert_eq!(acts.unwrap().to_string(), "sign_in_start");
        // Left out, it is the device's too; nothing else of the frame changes.
        let bare = json!({ "id": 10, "req": { "sign_in_start": { "provider": "claude", "label": "Work" } } });
        let (frame, _) = passed(checked(bare, Rights::Everything, ConnectAccess::Everything));
        assert_eq!(
            frame,
            json!({ "id": 10, "req": { "sign_in_start": { "provider": "claude", "label": "Work", "device": true } } })
        );
        let Request::SignInStart { device, code_free, .. } =
            serde_json::from_value(frame["req"].clone()).unwrap()
        else {
            panic!("not a sign-in");
        };
        assert!(device && !code_free);
        // Other requests are passed on as they came.
        let send = json!({ "id": 11, "req": { "send": { "thread": "t1", "text": "device: false" } } });
        let (frame, _) = passed(checked(send.clone(), Rights::Everything, ConnectAccess::Everything));
        assert_eq!(frame, send);
    }

    fn checked(frame: Value, rights: Rights, switch: ConnectAccess) -> Verdict {
        check(&frame.to_string(), rights, switch, "Server", "1.2.0")
    }

    fn refusal(verdict: Verdict) -> (u64, String, Named) {
        match verdict {
            Verdict::Refuse { id, err, named, .. } => (id, err, named),
            other => panic!("not refused: {other:?}"),
        }
    }

    fn passed(verdict: Verdict) -> (Value, Option<Named>) {
        match verdict {
            Verdict::Pass { line, acts } => {
                assert!(!line.contains('\n'), "more than one line: {line}");
                (serde_json::from_str(&line).unwrap(), acts)
            }
            other => panic!("not passed on: {other:?}"),
        }
    }

    #[test]
    fn every_request_is_held_to_the_device_and_the_switch() {
        let (all, look) = (Rights::Everything, Rights::Look);
        let (open, only_look) = (ConnectAccess::Everything, ConnectAccess::Look);
        let send = json!({ "id": 7, "req": { "send": { "thread": "t1", "text": "the secret plan" } },
            "request_id": "r-1" });
        let list = json!({ "id": 8, "req": { "thread_list": {} } });

        // Looking is passed on for everyone, and is not written to the log.
        for (rights, switch) in [(all, open), (look, open), (all, only_look), (look, only_look)] {
            let (frame, acts) = passed(checked(list.clone(), rights, switch));
            assert_eq!(frame, list);
            assert_eq!(acts, None);
        }
        // Acting: only a device that may do everything, on a computer that lets it.
        let (frame, acts) = passed(checked(send.clone(), all, open));
        assert_eq!(frame, send, "it travels with its name for repeating");
        let named = acts.unwrap();
        assert_eq!(named, Named { name: "send".into(), thread: Some("t1".into()) });
        assert_eq!(named.to_string(), "send (thread t1)");
        let (id, err, named) = refusal(checked(send.clone(), look, open));
        assert_eq!((id, err.as_str()), (7, "This device may only look at Server."));
        assert!(!named.to_string().contains("secret"));
        let (id, err, _) = refusal(checked(send.clone(), all, only_look));
        assert_eq!((id, err.as_str()), (7, "Server lets other devices only look right now."));
        // The device's own limit is named first.
        let (_, err, _) = refusal(checked(send.clone(), look, only_look));
        assert_eq!(err, "This device may only look at Server.");
        // A computer that only keeps a copy lets nothing act either.
        let (_, err, _) = refusal(checked(send, all, ConnectAccess::Copy));
        assert_eq!(err, "Server lets other devices only look right now.");

        // What is only for the computer itself is refused for everyone.
        // So is the shared set: only this computer's own link carries it.
        for here in [
            json!({ "quit": {} }),
            json!({ "shutdown": {} }),
            json!({ "shared_list": {} }),
            json!({ "shared_get": { "keys": [{ "kind": "skill", "name": "review" }] } }),
            json!({ "shared_apply": { "items": [{ "kind": "setting", "name": "failover", "content": true }] } }),
        ] {
            let (id, err, _) = refusal(checked(json!({ "id": 3, "req": here }), all, open));
            assert_eq!((id, err.as_str()), (3, "This can only be done at Server itself."));
        }
        // Installing or updating an AI program there, and stopping that: only
        // its name travels (the command is the server's own), for a device
        // that may do everything (updating was for the computer itself
        // before `provider_install`).
        for upkeep in [
            json!({ "provider_update": { "provider": "claude" } }),
            json!({ "provider_install": { "provider": "codex" } }),
            json!({ "provider_install_cancel": { "provider": "codex" } }),
        ] {
            let name = upkeep.as_object().unwrap().keys().next().unwrap().clone();
            let frame = json!({ "id": 3, "req": upkeep });
            let (_, err, _) = refusal(checked(frame.clone(), look, open));
            assert_eq!(err, "This device may only look at Server.");
            let (_, err, _) = refusal(checked(frame.clone(), all, only_look));
            assert_eq!(err, "Server lets other devices only look right now.");
            let (passed_on, acts) = passed(checked(frame.clone(), all, open));
            assert_eq!((passed_on, acts.unwrap().to_string()), (frame, name));
        }
        // A sub-agent's request is logged with the thread it belongs to.
        let delegate = json!({ "id": 4, "req": { "delegate": { "parent": "t9", "prompt": "do it" } } });
        let (_, acts) = passed(checked(delegate, all, open));
        assert_eq!(acts.unwrap().to_string(), "delegate (thread t9)");
        let (_, acts) = passed(checked(json!({ "id": 5, "req": { "folders": {} } }), all, open));
        assert_eq!(acts.unwrap().to_string(), "folders");

        // Fetching a project onto this computer acts; where one came from is looked at.
        let clone = json!({ "id": 6, "req": { "project_clone": { "address": "https://github.com/me/site.git" } },
            "request_id": "c-1" });
        let (_, err, _) = refusal(checked(clone.clone(), look, open));
        assert_eq!(err, "This device may only look at Server.");
        let (frame, acts) = passed(checked(clone, all, open));
        assert_eq!(frame["req"]["project_clone"]["address"], "https://github.com/me/site.git");
        assert_eq!(acts.unwrap().to_string(), "project_clone");
        let cancel = json!({ "id": 7, "req": { "project_clone_cancel": { "id": "x" } } });
        let (_, err, _) = refusal(checked(cancel, look, open));
        assert_eq!(err, "This device may only look at Server.");
        let origin = json!({ "id": 8, "req": { "project_origin": { "cwd": "/srv/site" } } });
        let (frame, acts) = passed(checked(origin.clone(), look, only_look));
        assert_eq!((frame, acts), (origin, None));

        // The projects: listing them is looking; naming, pinning and
        // removing one (with its threads) act.
        let projects = json!({ "id": 12, "req": { "project_list": {} } });
        let (frame, acts) = passed(checked(projects.clone(), look, only_look));
        assert_eq!((frame, acts), (projects, None));
        for change in [
            json!({ "project_set": { "dir": "/srv/site", "name": "Site", "pinned": true } }),
            json!({ "project_remove": { "dir": "/srv/site" } }),
        ] {
            let name = change.as_object().unwrap().keys().next().unwrap().clone();
            let frame = json!({ "id": 13, "req": change });
            let (_, err, _) = refusal(checked(frame.clone(), look, open));
            assert_eq!(err, "This device may only look at Server.");
            let (_, err, _) = refusal(checked(frame.clone(), all, only_look));
            assert_eq!(err, "Server lets other devices only look right now.");
            let (passed_on, acts) = passed(checked(frame.clone(), all, open));
            assert_eq!((passed_on, acts.unwrap().to_string()), (frame, name));
        }

        // Putting a file here acts, and is logged without what it carries;
        // fetching one a thread names is looking.
        let put = json!({ "id": 9, "req": { "attachment_put": { "id": "u-1", "name": "plan.pdf", "index": 0,
            "last": true, "data": "c2VjcmV0IHBsYW4=" } } });
        let (_, err, named) = refusal(checked(put.clone(), look, open));
        assert_eq!(err, "This device may only look at Server.");
        assert!(!named.to_string().contains("c2VjcmV0") && !named.to_string().contains("plan"));
        let (_, err, _) = refusal(checked(put.clone(), all, only_look));
        assert_eq!(err, "Server lets other devices only look right now.");
        let (frame, acts) = passed(checked(put.clone(), all, open));
        assert_eq!(frame, put);
        assert_eq!(acts.unwrap().to_string(), "attachment_put");
        let get = json!({ "id": 10, "req": { "attachment_get": { "thread": "t1", "path": "/h/a.png", "offset": 0 } } });
        let (frame, acts) = passed(checked(get.clone(), look, only_look));
        assert_eq!((frame, acts), (get, None));
        // Continuing a conversation here makes a thread: it acts.
        let adopt = json!({ "id": 11, "req": { "thread_adopt": { "project_dir": "/srv/app", "from": "PC",
            "messages": [{ "role": "user", "text": "the secret plan" }] } } });
        let (_, err, named) = refusal(checked(adopt.clone(), look, open));
        assert_eq!(err, "This device may only look at Server.");
        assert!(!named.to_string().contains("secret"));
        let (_, acts) = passed(checked(adopt, all, open));
        assert_eq!(acts.unwrap().to_string(), "thread_adopt");

        // A thread's browser: following a tab is looking; taking it over and
        // typing into it act, and what is typed is not written down.
        let follow = json!({ "id": 12, "req": { "browser_attach": { "thread": "t1", "tab": "t1", "width": 390,
            "height": 700 } } });
        let (frame, acts) = passed(checked(follow.clone(), look, only_look));
        assert_eq!((frame, acts), (follow, None));
        let take = json!({ "id": 13, "req": { "browser_control": { "thread": "t1", "take": true } } });
        let (_, err, _) = refusal(checked(take.clone(), look, open));
        assert_eq!(err, "This device may only look at Server.");
        let (_, acts) = passed(checked(take, all, open));
        assert_eq!(acts.unwrap().to_string(), "browser_control (thread t1)");
        let typed = json!({ "id": 14, "req": { "browser_input": { "thread": "t1", "tab": "t1",
            "input": { "text": { "text": "my password" } } } } });
        let (_, err, named) = refusal(checked(typed.clone(), look, open));
        assert_eq!(err, "This device may only look at Server.");
        assert!(!named.to_string().contains("password"));
        let (_, acts) = passed(checked(typed, all, open));
        assert!(!acts.unwrap().to_string().contains("password"));
    }

    #[test]
    fn what_is_not_a_request_goes_nowhere_and_an_unknown_one_is_answered() {
        let (all, open) = (Rights::Everything, ConnectAccess::Everything);
        // Shaped like the greeting of a runner or of a terminal's host: no `id`.
        let hello = json!({ "role": "runner", "version": "1.2.0", "protocol": 1, "thread": "t1" });
        assert!(matches!(checked(hello, all, open), Verdict::Drop));
        // Nor is anything through a channel ever the browser's helper.
        let helper = json!({ "role": "browser", "version": "1.2.0", "protocol": 1 });
        assert!(matches!(checked(helper, all, open), Verdict::Drop));
        for nothing in ["", "not json", "[1,2]", "7", r#"{"id":"x","req":"status"}"#, r#"{"req":"status"}"#] {
            assert!(matches!(check(nothing, all, open, "Server", "1.2.0"), Verdict::Drop), "{nothing}");
        }
        let (id, err, named) = refusal(checked(json!({ "id": 5, "req": { "made_up": {} } }), all, open));
        assert_eq!(
            (id, err.as_str()),
            (5, "Server's Octet (1.2.0) does not know this request. Update Octet there.")
        );
        assert!(!named.to_string().contains("made_up"), "what is not known is not written down");
        // No request at all, and two requests in one.
        refusal(checked(json!({ "id": 6 }), all, open));
        refusal(checked(json!({ "id": 6, "req": { "status": null, "quit": {} } }), all, open));
    }

    #[test]
    fn a_frame_cannot_carry_a_second_one_past_the_check() {
        let (all, open) = (Rights::Everything, ConnectAccess::Everything);
        // One JSON value over several lines, one of which is a request of
        // its own: the engine reads lines, so it must never get this as is.
        let smuggled = "{\"id\":1,\"req\":\"status\",\"x\":\n{\"id\":2,\"req\":{\"quit\":{}}}\n}";
        let (frame, _) = passed(check(smuggled, all, open, "Server", "1.2.0"));
        assert_eq!(frame["id"], 1);
        // The same key twice: what goes on is what was checked.
        let twice = r#"{"id":1,"req":"status","req":{"quit":{}}}"#;
        let (id, err, _) = refusal(check(twice, all, open, "Server", "1.2.0"));
        assert_eq!((id, err.as_str()), (1, "This can only be done at Server itself."));
        let twice = r#"{"id":1,"req":{"quit":{}},"req":"status"}"#;
        let (frame, _) = passed(check(twice, all, open, "Server", "1.2.0"));
        assert_eq!(frame, json!({ "id": 1, "req": "status" }));
    }

    #[test]
    fn the_status_file_is_written_read_and_cleared() {
        let root = std::env::temp_dir().join(format!("octet-link-status-{}", octet_core::new_id()));
        let paths = Paths::at(&root);
        assert_eq!(read_status(&paths), None);
        let status = Status::new(&paths, "d_1");
        status.write("down", Some("Connect did not answer."));
        let read = read_status(&paths).unwrap();
        assert_eq!((read.pid, read.state.as_str()), (std::process::id(), "down"));
        assert_eq!(read.why.as_deref(), Some("Connect did not answer."));
        assert_eq!(read.device, "d_1");
        status.write("up", None);
        assert!(!std::fs::read_to_string(status_file(&paths)).unwrap().contains("why"));
        clear_status(&paths);
        assert_eq!(read_status(&paths), None);

        // Only one link per home.
        let first = only_one(&paths).expect("the first link runs");
        assert!(only_one(&paths).is_none(), "a second one does not");
        drop(first);
        assert!(only_one(&paths).is_some());
        let _ = std::fs::remove_dir_all(&root);
    }
}
