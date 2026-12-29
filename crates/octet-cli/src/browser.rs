//! The browser's helper: `octet __browser`, one per Octet home, started by
//! the engine when a browser is first needed.
//!
//! It owns the browser (started at the first page, on the profile folder
//! `<home>/browser/profile`) and gives each thread a compartment of its own
//! in it (its own cookies and storage, its downloads in
//! `<home>/browser/downloads/<thread>/`), made at the thread's first page.
//! Tabs have short names per thread (`t1`, `t2`, …) that are not used again
//! while the browser runs; the tab the AI used last is its "current" one.
//!
//! Who may do what is decided here and nowhere else: by default the AI has
//! a thread's browser and a window only watches; a person takes it over and
//! hands it back (see [`Control`]). This survives the engine being replaced:
//! like a terminal's host, the helper finds the next engine by itself and
//! first tells it everything that is open.
//!
//! It leaves when no tab has been open for [`IDLE`], when there has been no
//! engine for [`ORPHAN`], and when Octet is stopped; it closes tabs nothing
//! used for [`UNUSED`]. It never writes page content, typed text, cookies or
//! the query part of an address to its log: addresses there are cut to
//! scheme, host and port ([`shown`]).
//!
//! It also downloads Google's browser into Octet's own folder when a person
//! asked for it (`BrowserOp::Install`), and deletes it again
//! (`BrowserOp::RemoveDownload`): the browsers that run from the download
//! close first, and the next page opened uses what is there then. It does
//! not leave while a download runs.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use chrono::{DateTime, Utc};
use octet_browser as web;
use octet_core::ipc;
use octet_core::paths::Paths;
use octet_core::proto::{
    BrowserAction, BrowserAnswer, BrowserButton, BrowserCall, BrowserCommand, BrowserConsoleEntry,
    BrowserDialog, BrowserDownload, BrowserGo, BrowserHolder, BrowserInput, BrowserInstall,
    BrowserInstallStep, BrowserLoad, BrowserMessage, BrowserModifiers, BrowserMouse, BrowserOp, BrowserSites,
    BrowserState, BrowserStopped, BrowserTab, BrowserWaitFor, BrowserWaitOutcome, BrowserWent, BrowserWho,
    Hello, Role, Welcome,
};
use tokio::sync::mpsc;

/// How long the helper waits between two tries to find the engine.
const RETRY: Duration = Duration::from_millis(500);
/// With no tab open in any thread for this long, the helper closes the
/// browser and leaves. (Tests: `OCTET_BROWSER_IDLE_SECS`, debug builds.)
pub const IDLE: Duration = Duration::from_secs(600);
/// A tab nothing used for this long (no call, no input, nobody following
/// it) is closed. (Tests: `OCTET_BROWSER_UNUSED_SECS`.)
pub const UNUSED: Duration = Duration::from_secs(2 * 60 * 60);
/// With no engine for this long, the helper closes the browser and leaves:
/// an update brings the next engine within seconds. (Tests:
/// `OCTET_BROWSER_ORPHAN_SECS`.)
pub const ORPHAN: Duration = Duration::from_secs(600);
/// A person's hold on a thread's browser goes back to the AI this long
/// after the last window that could have handed it back has gone.
/// (Tests: `OCTET_BROWSER_HAND_BACK_SECS`.)
pub const HAND_BACK: Duration = Duration::from_secs(120);
/// How long a page is waited for to load (opening, going somewhere).
const LOAD_LIMIT: Duration = Duration::from_secs(30);
/// How long the AI's action waits for a page it starts loading, when it
/// says nothing.
const ACT_LIMIT: Duration = Duration::from_secs(10);
/// How long input or answering a dialog may take.
const INPUT_LIMIT: Duration = Duration::from_secs(10);
/// No call of the helper's waits longer than this, whatever it is.
const CALL_MOST: Duration = Duration::from_secs(90);
/// How long a compartment that is going may wait for calls still using it.
const DISPOSE_WAIT: Duration = Duration::from_secs(95);

const TAKE_OVER_FIRST: &str = "Take over first.";
const USER_HAS_IT: &str =
    "The user is using the browser in this thread. Wait, or do something else, and try again later.";
const NO_BROWSER: &str = "No browser was found on this computer.";
/// What a person at a window is told when there is no browser.
const NO_BROWSER_PERSON: &str =
    "No browser was found on this computer. Open the browser pane to download one.";
/// What the AI is told when there is no browser.
const NO_BROWSER_AI: &str =
    "No browser was found on this computer. Tell the user they can download one from the \
                             browser pane or with `octet browser install`.";
const DOWNLOADING: &str =
    "Google's browser is being downloaded for this computer. Try again when it is done.";
const REPLACED: &str =
    "The browser was replaced by a newer one, so this thread's tabs closed. Opening a page starts it again.";
const REMOVED: &str = "The browser Octet downloaded was removed, so this thread's tabs closed.";
const REMOVE_WHILE_DOWNLOADING: &str =
    "The browser is being downloaded. Stop the download first, or wait until it is done.";
const NO_PAGE: &str = "No page is open in this thread's browser.";
const TAB_CLOSED: &str = "That tab is closed.";
const FIRST_PAGE: &str =
    "You opened this page, so you have the browser now. Hand it back when the AI may use it.";
const LEFT_ALONE: &str = "Nobody was at the browser any more, so it went back to the AI.";
const DIED: &str =
    "The browser stopped by itself, so this thread's tabs closed. Opening a page starts it again.";
const ARCHIVED: &str = "This thread's browser was closed: the thread was archived.";
const MOVED: &str = "This thread's pages moved to where its sign-ins are kept, or back.";
const FORGOTTEN: &str =
    "The sign-ins kept for this project were forgotten, so this thread's tabs closed. Opening a page starts afresh.";
const NO_ANSWER: &str = "The browser did not answer in time.";
/// The largest picture given to a person (its PNG's bytes): a message to
/// another device stays well within what Octet Connect carries (64 MB at
/// most, a connection 32 MB behind is closed). A 1280 × 800 page is a few
/// hundred kilobytes; only a very large and busy page comes near.
const SHOT_MOST: usize = 12 * 1024 * 1024;

/// A limit, shortened by a variable in debug builds (for the tests).
fn limit(name: &str, default: Duration) -> Duration {
    if cfg!(debug_assertions) {
        if let Some(secs) = std::env::var(name).ok().and_then(|secs| secs.parse::<u64>().ok()) {
            return Duration::from_secs(secs.max(1));
        }
    }
    default
}

struct Limits {
    idle: Duration,
    unused: Duration,
    orphan: Duration,
    hand_back: Duration,
}

impl Limits {
    fn read() -> Limits {
        Limits {
            idle: limit("OCTET_BROWSER_IDLE_SECS", IDLE),
            unused: limit("OCTET_BROWSER_UNUSED_SECS", UNUSED),
            orphan: limit("OCTET_BROWSER_ORPHAN_SECS", ORPHAN),
            hand_back: limit("OCTET_BROWSER_HAND_BACK_SECS", HAND_BACK),
        }
    }
}

fn log(line: std::fmt::Arguments<'_>) {
    eprintln!("[{}] browser: {line}", Utc::now());
}

/// An address as the log may show it: its scheme, host and port, never its
/// path, query, fragment or a name and password in it.
pub fn shown(address: &str) -> String {
    let address = address.trim();
    let Some((scheme, rest)) = address.split_once("://") else {
        return address.split([':', '?', '#', '/']).next().unwrap_or_default().to_string();
    };
    let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or_default();
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    format!("{}://{host}", scheme.to_ascii_lowercase())
}

/// A duration as a person says it: "2 hours", "10 minutes", "4 seconds".
fn spoken(duration: Duration) -> String {
    let secs = duration.as_secs();
    let (count, unit) = if secs >= 3600 && secs.is_multiple_of(3600) {
        (secs / 3600, "hour")
    } else if secs >= 60 && secs.is_multiple_of(60) {
        (secs / 60, "minute")
    } else {
        (secs, "second")
    };
    format!("{count} {unit}{}", if count == 1 { "" } else { "s" })
}

/// What is said when there is no browser, to whoever asked.
fn no_browser(who: BrowserWho) -> &'static str {
    match who {
        BrowserWho::Person { .. } => NO_BROWSER_PERSON,
        BrowserWho::Ai => NO_BROWSER_AI,
    }
}

/// The crate's errors in the words a person reads.
fn said(err: &web::Error) -> String {
    match err {
        web::Error::NotFound => NO_BROWSER.to_string(),
        other => other.to_string(),
    }
}

// ───────────────────────── state ─────────────────────────

/// Who has a thread's browser.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Control {
    Ai,
    /// The person, at any of their windows. `windows`: those that could hand
    /// it back (that took over or asked for something since); when the last
    /// of them has gone, `alone_since` says when.
    Person {
        windows: HashSet<u64>,
        alone_since: Option<Instant>,
    },
}

impl Control {
    fn person(conn: u64) -> Control {
        Control::Person { windows: HashSet::from([conn]), alone_since: None }
    }

    fn holder(&self) -> BrowserHolder {
        match self {
            Control::Ai => BrowserHolder::Ai,
            Control::Person { .. } => BrowserHolder::Person,
        }
    }
}

/// A page waiting to be opened.
struct Opening {
    id: u64,
    thread: String,
    who: BrowserWho,
    address: String,
    /// This open gave the browser to the person who asked for it (their
    /// thread's first page): only then does its failing hand it back.
    gave: bool,
}

struct Slot {
    name: String,
    id: web::TabId,
    url: String,
    title: String,
    opener: Option<web::TabId>,
    crashed: bool,
    /// Its page is loading.
    loading: bool,
    /// When something last used it (a call, input, a window following it).
    used: Instant,
}

/// One thread's browser.
struct ThreadBrowser {
    compartment: Option<Arc<web::Compartment>>,
    /// Its compartment is being made.
    making: bool,
    /// Pages waiting for the compartment.
    waiting: Vec<Opening>,
    tabs: Vec<Slot>,
    /// The number of the last tab name given (`t3`: 3).
    named: u32,
    /// The tab the AI used last.
    current: Option<String>,
    /// The engine's sites rule, for while the AI has the browser.
    sites: web::Sites,
    control: Control,
    view: web::View,
    said: Option<String>,
    dialogs: Vec<BrowserDialog>,
    /// Changes when its compartment goes: what was under way for the old
    /// one is not given to the new one.
    epoch: u64,
    /// Where its pages open (see [`Place`]).
    place: Place,
}

impl ThreadBrowser {
    fn new(epoch: u64) -> ThreadBrowser {
        ThreadBrowser {
            place: None,
            compartment: None,
            making: false,
            waiting: Vec::new(),
            tabs: Vec::new(),
            named: 0,
            current: None,
            sites: web::Sites::none(),
            control: Control::Ai,
            view: web::View::default(),
            said: None,
            dialogs: Vec::new(),
            epoch,
        }
    }

    /// The sites rule the compartment goes by now: the engine's while the
    /// AI has the browser, any while a person has it.
    fn sites_now(&self) -> web::Sites {
        match self.control {
            Control::Ai => self.sites.clone(),
            Control::Person { .. } => web::Sites::Any,
        }
    }

    fn apply_sites(&self) {
        if let Some(compartment) = &self.compartment {
            compartment.set_sites(self.sites_now());
        }
    }

    fn slot(&self, name: &str) -> Option<&Slot> {
        self.tabs.iter().find(|slot| slot.name == name)
    }

    fn slot_mut(&mut self, name: &str) -> Option<&mut Slot> {
        self.tabs.iter_mut().find(|slot| slot.name == name)
    }
}

/// Where a thread's pages open: in the browser every thread shares, each
/// in a compartment of its own that starts clean (`None`), or in the
/// browser of a project whose sign-ins are kept on this computer
/// (`Some(project)`: *Keep me signed in here*), in that browser's own
/// compartment, which keeps cookies and storage in its profile folder
/// `<home>/browser/kept/<project>` and is shared by the project's threads
/// that have it on. Each thread there still has its own tabs, rule of
/// sites, size and control.
type Place = Option<String>;

enum Phase {
    Off,
    /// `token`: the start under way (a later one is another start).
    Starting {
        token: u64,
    },
    On {
        browser: Arc<web::Browser>,
        generation: u64,
    },
}

/// One browser the helper runs: the shared one, or a project's kept one.
struct Run {
    phase: Phase,
    /// Pages waiting for it to start.
    waiting_start: Vec<Opening>,
    /// A kept browser's own compartment, shared by its threads.
    own: Option<Arc<web::Compartment>>,
    /// Since when none of its threads has had a tab (a kept browser closes
    /// after [`IDLE`] of that).
    no_tab_since: Instant,
    /// Its sign-ins are to be forgotten once its start has ended (command
    /// numbers to answer then).
    forget: Vec<u64>,
}

impl Run {
    fn new() -> Run {
        Run {
            phase: Phase::Off,
            waiting_start: Vec::new(),
            own: None,
            no_tab_since: Instant::now(),
            forget: Vec::new(),
        }
    }

    fn browser(&self) -> Option<Arc<web::Browser>> {
        match &self.phase {
            Phase::On { browser, .. } => Some(browser.clone()),
            _ => None,
        }
    }

    fn generation(&self) -> Option<u64> {
        match &self.phase {
            Phase::On { generation, .. } => Some(*generation),
            _ => None,
        }
    }
}

enum StreamCtl {
    Ack,
    Resize(u32, u32),
    Stop,
}

struct StreamHandle {
    token: u64,
    ctl: mpsc::UnboundedSender<StreamCtl>,
    size: (u32, u32),
    /// The picture sent to the engine that is not acknowledged yet.
    pending: Option<u64>,
}

type Key = (String, String);

/// A download of the browser, or its removal, under way.
struct Downloading {
    /// Set to stop a download (`None`: a removal, which is not stopped).
    cancel: Option<Arc<AtomicBool>>,
    /// `true` once it has ended (the helper leaves only after).
    ended: tokio::sync::watch::Receiver<bool>,
}

enum Inner {
    Linked(ipc::Conn),
    LinkFailed,
    Command(BrowserCommand),
    LinkLost(u64),
    Started {
        place: Place,
        token: u64,
        result: std::result::Result<Started, web::Error>,
    },
    /// Something that happened to a tab of the browser of `place`.
    Tab {
        place: Place,
        generation: u64,
        event: web::TabEvent,
    },
    Frame {
        key: Key,
        token: u64,
        frame: web::Frame,
    },
    StreamEnded {
        key: Key,
        token: u64,
    },
    Then(Box<dyn FnOnce(&mut Helper) + Send>),
}

struct Helper {
    paths: Paths,
    limits: Limits,
    inner: mpsc::UnboundedSender<Inner>,
    /// Lines for the engine, while there is one.
    link: Option<mpsc::UnboundedSender<String>>,
    link_number: u64,
    connecting: bool,
    next_try: Instant,
    /// Since when there has been no engine.
    alone_since: Instant,
    /// The browsers, by place.
    runs: HashMap<Place, Run>,
    /// Kept browsers closing (writing what they keep): `true` once ended.
    closing: HashMap<Place, tokio::sync::watch::Receiver<bool>>,
    generation: u64,
    epochs: u64,
    threads: HashMap<String, ThreadBrowser>,
    by_compartment: HashMap<web::CompartmentId, String>,
    names: HashMap<web::TabId, Key>,
    streams: HashMap<Key, StreamHandle>,
    seqs: HashMap<Key, u64>,
    next_stream: u64,
    /// Calls under way.
    busy: usize,
    /// The tabs' titles are being read again (see [`Helper::refresh`]).
    refreshing: bool,
    next_refresh: Instant,
    no_tab_since: Instant,
    leaving: Option<String>,
    /// The download (or removal) of the browser under way.
    downloading: Option<Downloading>,
}

// ───────────────────────── the program ─────────────────────────

/// Only one helper runs per home: the one that holds `browser/helper.lock`.
/// The system lets go of it when the process ends, however it ends.
fn only_one(paths: &Paths) -> Option<Option<std::fs::File>> {
    let folder = paths.root().join("browser");
    let _ = std::fs::create_dir_all(&folder);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(folder.join("helper.lock"))
        .ok();
    let Some(file) = file else { return Some(None) };
    // One that is just leaving gets a moment.
    for _ in 0..10 {
        match file.try_lock() {
            Ok(()) => return Some(Some(file)),
            Err(std::fs::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(100)),
            // No locks on this file system: the engine keeps it to one.
            Err(std::fs::TryLockError::Error(_)) => return Some(None),
        }
    }
    None
}

/// Wait, at most `limit`, until no helper runs for this home (none holds
/// its lock: a helper closes its browsers before it lets go). `true` when
/// none does.
pub fn wait_until_gone(paths: &Paths, limit: Duration) -> bool {
    let lock = paths.root().join("browser").join("helper.lock");
    let Ok(file) = std::fs::OpenOptions::new().write(true).open(&lock) else { return true };
    let began = std::time::Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) | Err(std::fs::TryLockError::Error(_)) => return true,
            Err(std::fs::TryLockError::WouldBlock) if began.elapsed() >= limit => return false,
            Err(std::fs::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

/// Run the helper until it leaves.
pub async fn host(paths: &Paths) -> Result<()> {
    let Some(_lock) = only_one(paths) else {
        log(format_args!("another helper runs for this Octet home; leaving"));
        return Ok(());
    };
    log(format_args!("started (pid {})", std::process::id()));
    let (inner, mut inbox) = mpsc::unbounded_channel();
    let now = Instant::now();
    let mut helper = Helper {
        paths: paths.clone(),
        limits: Limits::read(),
        inner,
        link: None,
        link_number: 0,
        connecting: false,
        next_try: now,
        alone_since: now,
        runs: HashMap::new(),
        closing: HashMap::new(),
        generation: 0,
        epochs: 0,
        threads: HashMap::new(),
        by_compartment: HashMap::new(),
        names: HashMap::new(),
        streams: HashMap::new(),
        seqs: HashMap::new(),
        next_stream: 0,
        busy: 0,
        refreshing: false,
        next_refresh: now,
        no_tab_since: now,
        leaving: None,
        downloading: None,
    };
    let mut ticker = tokio::time::interval(Duration::from_millis(250));
    while helper.leaving.is_none() {
        tokio::select! {
            Some(message) = inbox.recv() => helper.handle(message),
            _ = ticker.tick() => helper.tick(),
        }
    }
    helper.close().await;
    Ok(())
}

/// What a start gives: the browser, and for a kept place its own compartment.
struct Started {
    browser: web::Browser,
    own: Option<web::Compartment>,
}

async fn connect(addr: &str) -> std::io::Result<ipc::Conn> {
    let mut conn = ipc::connect(addr).await?;
    conn.writer
        .write(&Hello {
            role: Role::Browser,
            version: octet_core::version().to_string(),
            protocol: octet_core::PROTOCOL,
            thread: None,
            terminal: None,
            background: false,
        })
        .await?;
    match tokio::time::timeout(Duration::from_secs(5), conn.reader.read::<Welcome>()).await {
        Ok(Ok(Some(Ok(_)))) => Ok(conn),
        _ => Err(std::io::Error::other("the engine did not answer")),
    }
}

impl Helper {
    fn handle(&mut self, message: Inner) {
        match message {
            Inner::Linked(conn) => self.linked(conn),
            Inner::LinkFailed => {
                self.connecting = false;
                self.next_try = Instant::now() + RETRY;
            }
            Inner::Command(command) => self.command(command),
            Inner::LinkLost(number) => {
                if number == self.link_number {
                    self.unlinked();
                }
            }
            Inner::Started { place, token, result } => self.started(place, token, result),
            Inner::Tab { place, generation, event } => {
                if self.runs.get(&place).and_then(Run::generation) == Some(generation) {
                    self.on_tab_event(&place, event);
                }
            }
            Inner::Frame { key, token, frame } => self.frame(key, token, frame),
            Inner::StreamEnded { key, token } => {
                if self.streams.get(&key).is_some_and(|stream| stream.token == token) {
                    self.streams.remove(&key);
                }
            }
            Inner::Then(then) => then(self),
        }
    }

    // ───────────────────────── the engine ─────────────────────────

    fn linked(&mut self, conn: ipc::Conn) {
        self.connecting = false;
        self.link_number += 1;
        let number = self.link_number;
        let ipc::Conn { mut reader, mut writer } = conn;
        let (out, mut lines) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            while let Some(line) = lines.recv().await {
                if writer.write_line(&line).await.is_err() {
                    break;
                }
            }
        });
        let inner = self.inner.clone();
        tokio::spawn(async move {
            loop {
                match reader.read::<BrowserCommand>().await {
                    Ok(Some(Ok(command))) => {
                        if inner.send(Inner::Command(command)).is_err() {
                            return;
                        }
                    }
                    // Something a newer engine says that this build does not know.
                    Ok(Some(Err(_))) => continue,
                    Ok(None) | Err(_) => break,
                }
            }
            let _ = inner.send(Inner::LinkLost(number));
        });
        self.link = Some(out);
        log(format_args!("connected to the engine"));
        // First of all, everything that is open, for an engine that was not
        // there to see it.
        let threads: Vec<String> = self.threads.keys().cloned().collect();
        for thread in threads {
            self.send_tabs(&thread);
            self.send_state(&thread);
        }
    }

    /// The engine has gone: nobody follows a tab, and no window of the
    /// person's is there to hand a browser back.
    fn unlinked(&mut self) {
        self.link = None;
        let now = Instant::now();
        self.alone_since = now;
        self.next_try = now + RETRY;
        for (_, stream) in self.streams.drain() {
            let _ = stream.ctl.send(StreamCtl::Stop);
        }
        for thread in self.threads.values_mut() {
            if let Control::Person { windows, alone_since } = &mut thread.control {
                windows.clear();
                alone_since.get_or_insert(now);
            }
        }
        log(format_args!("the engine has gone"));
    }

    fn send(&self, message: &BrowserMessage) {
        if let (Some(link), Ok(line)) = (&self.link, serde_json::to_string(message)) {
            let _ = link.send(line);
        }
    }

    fn answer(&self, id: u64, result: std::result::Result<BrowserAnswer, String>) {
        let message = match result {
            Ok(answer) => BrowserMessage::Answer { id, ok: Some(answer), err: None },
            Err(err) => BrowserMessage::Answer { id, ok: None, err: Some(err) },
        };
        self.send(&message);
    }

    fn tab_list(&self, thread: &str) -> (Vec<BrowserTab>, Option<String>) {
        let Some(state) = self.threads.get(thread) else { return (Vec::new(), None) };
        let tabs = state
            .tabs
            .iter()
            .map(|slot| BrowserTab {
                id: slot.name.clone(),
                url: slot.url.clone(),
                title: slot.title.clone(),
                opener: slot
                    .opener
                    .as_ref()
                    .and_then(|opener| self.names.get(opener))
                    .map(|(_, name)| name.clone()),
                crashed: slot.crashed,
                loading: slot.loading,
            })
            .collect();
        (tabs, state.current.clone())
    }

    fn tab_view(&self, thread: &str, name: &str) -> Option<BrowserTab> {
        self.tab_list(thread).0.into_iter().find(|tab| tab.id == name)
    }

    fn state(&self, thread: &str) -> BrowserState {
        let mut state = BrowserState::new(thread);
        if let Some(browser) = self.threads.get(thread) {
            state.control = browser.control.holder();
            state.dialogs = browser.dialogs.clone();
            state.width = browser.view.width;
            state.height = browser.view.height;
            state.dark = browser.view.dark;
            state.mobile = browser.view.mobile;
            state.zoom = browser.view.zoom;
            state.said = browser.said.clone();
        }
        state
    }

    fn send_tabs(&self, thread: &str) {
        let (tabs, current) = self.tab_list(thread);
        self.send(&BrowserMessage::Tabs { thread: thread.to_string(), tabs, current });
    }

    fn send_state(&self, thread: &str) {
        self.send(&BrowserMessage::State(self.state(thread)));
    }

    fn thread(&mut self, thread: &str) -> &mut ThreadBrowser {
        let epochs = &mut self.epochs;
        self.threads.entry(thread.to_string()).or_insert_with(|| {
            *epochs += 1;
            ThreadBrowser::new(*epochs)
        })
    }

    fn command(&mut self, command: BrowserCommand) {
        let BrowserCommand { id, op } = command;
        match op {
            BrowserOp::Call { thread, who, call } => self.call(id, thread, who, call),
            BrowserOp::Sites { thread, sites } => {
                let state = self.thread(&thread);
                state.sites = match sites {
                    BrowserSites::Any => web::Sites::Any,
                    BrowserSites::Only { sites } => web::Sites::only(sites),
                };
                state.apply_sites();
                self.answer(id, Ok(BrowserAnswer::Done {}));
            }
            BrowserOp::Stream { thread, tab, width, height } => {
                let result = self.stream(thread, tab, width.max(1), height.max(1));
                self.answer(id, result.map(|()| BrowserAnswer::Done {}));
            }
            BrowserOp::StreamStop { thread, tab } => {
                if let Some(stream) = self.streams.remove(&(thread, tab)) {
                    let _ = stream.ctl.send(StreamCtl::Stop);
                }
                self.answer(id, Ok(BrowserAnswer::Done {}));
            }
            BrowserOp::StreamAck { thread, tab, seq } => {
                if let Some(stream) = self.streams.get_mut(&(thread, tab)) {
                    if stream.pending == Some(seq) {
                        stream.pending = None;
                        let _ = stream.ctl.send(StreamCtl::Ack);
                    }
                }
                self.answer(id, Ok(BrowserAnswer::Done {}));
            }
            BrowserOp::ThreadGone { thread, deleted } => {
                self.thread_gone(&thread, deleted);
                self.answer(id, Ok(BrowserAnswer::Done {}));
            }
            BrowserOp::WindowGone { conn } => {
                let now = Instant::now();
                for state in self.threads.values_mut() {
                    if let Control::Person { windows, alone_since } = &mut state.control {
                        if windows.remove(&conn) && windows.is_empty() {
                            *alone_since = Some(now);
                        }
                    }
                }
                self.answer(id, Ok(BrowserAnswer::Done {}));
            }
            BrowserOp::Quit {} => {
                self.answer(id, Ok(BrowserAnswer::Done {}));
                self.leaving = Some("Octet is being stopped".into());
            }
            BrowserOp::Place { thread, kept } => {
                self.place(&thread, kept);
                self.answer(id, Ok(BrowserAnswer::Done {}));
            }
            BrowserOp::Forget { project } => self.forget(id, project),
            BrowserOp::Install {} => self.install(id),
            BrowserOp::InstallCancel {} => {
                if let Some(cancel) = self.downloading.as_ref().and_then(|now| now.cancel.as_ref()) {
                    cancel.store(true, Ordering::Relaxed);
                }
                self.answer(id, Ok(BrowserAnswer::Done {}));
            }
            BrowserOp::RemoveDownload {} => self.remove_download(id),
        }
    }

    // ───────────────────────── who may ─────────────────────────

    fn call(&mut self, id: u64, thread: String, who: BrowserWho, call: BrowserCall) {
        let has_tabs = {
            let state = self.thread(&thread);
            !state.tabs.is_empty() || !state.waiting.is_empty()
        };
        let in_start =
            self.runs.values().any(|run| run.waiting_start.iter().any(|opening| opening.thread == thread));
        let state = self.thread(&thread);
        let mut gave = false;
        match who {
            BrowserWho::Person { conn } => {
                let ai_only = matches!(
                    call,
                    BrowserCall::Snapshot { .. }
                        | BrowserCall::Act { .. }
                        | BrowserCall::Wait { .. }
                        | BrowserCall::Evaluate { .. }
                        | BrowserCall::Console { .. }
                        | BrowserCall::Screenshot { .. }
                        | BrowserCall::Downloads {}
                );
                if ai_only {
                    return self.answer(id, Err("That is for the AI's tools, not for a window.".into()));
                }
                // (A picture changes nothing: whoever has the browser.)
                let looking = matches!(
                    call,
                    BrowserCall::Tabs {} | BrowserCall::Control { .. } | BrowserCall::Shot { .. }
                );
                let first_page = matches!(call, BrowserCall::Open { .. }) && !has_tabs && !in_start;
                match &mut state.control {
                    Control::Person { windows, alone_since } => {
                        if !looking {
                            windows.insert(conn);
                            *alone_since = None;
                        }
                    }
                    Control::Ai if first_page => {
                        // They opened it, they are using it.
                        state.control = Control::person(conn);
                        state.said = Some(FIRST_PAGE.into());
                        state.apply_sites();
                        gave = true;
                        self.send_state(&thread);
                    }
                    Control::Ai if !looking => return self.answer(id, Err(TAKE_OVER_FIRST.into())),
                    Control::Ai => {}
                }
            }
            BrowserWho::Ai => {
                if matches!(call, BrowserCall::Control { .. }) {
                    return self
                        .answer(id, Err("Only a person takes the browser over or hands it back.".into()));
                }
                let reading = matches!(
                    call,
                    BrowserCall::Tabs {}
                        | BrowserCall::Snapshot { .. }
                        | BrowserCall::Console { .. }
                        | BrowserCall::Wait { .. }
                        | BrowserCall::Screenshot { .. }
                        | BrowserCall::Shot { .. }
                        | BrowserCall::Downloads {}
                );
                if !reading && matches!(state.control, Control::Person { .. }) {
                    return self.answer(id, Err(USER_HAS_IT.into()));
                }
            }
        }
        self.do_call(id, thread, who, call, gave);
    }

    fn control(&mut self, id: u64, thread: &str, conn: u64, take: bool) {
        let state = self.thread(thread);
        let changed = match (&mut state.control, take) {
            (Control::Ai, true) => {
                state.control = Control::person(conn);
                true
            }
            (Control::Person { windows, alone_since }, true) => {
                windows.insert(conn);
                *alone_since = None;
                false
            }
            (Control::Person { .. }, false) => {
                state.control = Control::Ai;
                true
            }
            (Control::Ai, false) => false,
        };
        if changed {
            state.said = None;
            state.apply_sites();
            self.send_state(thread);
        }
        self.answer(id, Ok(BrowserAnswer::Done {}));
    }

    /// The tab a call is for: the one named, or the AI's current one (else
    /// the newest).
    fn resolve(&self, thread: &str, tab: Option<&str>) -> std::result::Result<(String, web::TabId), String> {
        let Some(state) = self.threads.get(thread).filter(|state| !state.tabs.is_empty()) else {
            return Err(match tab {
                Some(_) => TAB_CLOSED.into(),
                None => NO_PAGE.into(),
            });
        };
        let slot = match tab {
            Some(name) => state.slot(name).ok_or_else(|| {
                let open: Vec<&str> = state.tabs.iter().map(|slot| slot.name.as_str()).collect();
                format!("There is no tab {name} in this thread (open: {}).", open.join(", "))
            })?,
            None => state
                .current
                .as_deref()
                .and_then(|current| state.slot(current))
                .or_else(|| state.tabs.last())
                .ok_or_else(|| NO_PAGE.to_string())?,
        };
        Ok((slot.name.clone(), slot.id.clone()))
    }

    /// The browser a thread's pages are in, while it runs.
    fn browser_of(&self, thread: &str) -> Option<Arc<web::Browser>> {
        let place = self.threads.get(thread).map(|state| state.place.clone()).unwrap_or_default();
        self.runs.get(&place).and_then(Run::browser)
    }

    /// Run `work` beside the loop, with a time limit, and answer command
    /// `id` with what `then` makes of its result.
    fn spawn_call<T: Send + 'static>(
        &mut self,
        id: u64,
        work: impl Future<Output = web::Result<T>> + Send + 'static,
        then: impl FnOnce(&mut Helper, T) -> std::result::Result<BrowserAnswer, String> + Send + 'static,
    ) {
        self.busy += 1;
        let inner = self.inner.clone();
        tokio::spawn(async move {
            let result = match tokio::time::timeout(CALL_MOST, work).await {
                Ok(result) => result.map_err(|err| said(&err)),
                Err(_) => Err(NO_ANSWER.to_string()),
            };
            let _ = inner.send(Inner::Then(Box::new(move |helper: &mut Helper| {
                helper.busy -= 1;
                let answer = result.and_then(|value| then(helper, value));
                helper.answer(id, answer);
            })));
        });
    }

    /// A call that works on one tab of a thread.
    fn tab_call<T: Send + 'static, F>(
        &mut self,
        id: u64,
        thread: &str,
        who: BrowserWho,
        tab: Option<&str>,
        work: impl FnOnce(web::Tab) -> F + Send + 'static,
        then: impl FnOnce(&mut Helper, String, T) -> std::result::Result<BrowserAnswer, String> + Send + 'static,
    ) where
        F: Future<Output = web::Result<T>> + Send + 'static,
    {
        let (name, tab_id) = match self.resolve(thread, tab) {
            Ok(found) => found,
            Err(err) => return self.answer(id, Err(err)),
        };
        let Some(browser) = self.browser_of(thread) else { return self.answer(id, Err(NO_PAGE.into())) };
        let state = self.thread(thread);
        if let Some(slot) = state.slot_mut(&name) {
            slot.used = Instant::now();
        }
        if who == BrowserWho::Ai && state.current.as_deref() != Some(name.as_str()) {
            state.current = Some(name.clone());
            self.send_tabs(thread);
        }
        let shown_name = name.clone();
        self.spawn_call(
            id,
            async move {
                let tab = browser.tab(&tab_id).await?;
                work(tab).await
            },
            move |helper, value| then(helper, shown_name, value),
        );
    }

    /// `gave`: this call (a first page) just gave the browser to the person.
    fn do_call(&mut self, id: u64, thread: String, who: BrowserWho, call: BrowserCall, gave: bool) {
        match call {
            BrowserCall::Tabs {} => {
                let (tabs, current) = self.tab_list(&thread);
                let state = self.state(&thread);
                self.answer(id, Ok(BrowserAnswer::Tabs { tabs, current, state }));
            }
            BrowserCall::Control { take } => {
                let BrowserWho::Person { conn } = who else { return };
                self.control(id, &thread, conn, take);
            }
            BrowserCall::Open { address } => {
                let opening = Opening { id, thread, who, address, gave };
                if let Err(err) = web::address::check(&opening.address) {
                    self.undo_first_page(&opening);
                    return self.answer(id, Err(err));
                }
                self.open(opening);
            }
            BrowserCall::Input { tab, input } => self.tab_call(
                id,
                &thread,
                who,
                Some(&tab),
                move |tab| async move {
                    if let Some(dialog) = tab.dialog() {
                        return Err(web::Error::Refused(format!("{} Answer it first.", dialog.sentence())));
                    }
                    let input = async {
                        match input {
                            BrowserInput::Mouse { action, x, y, button, clicks, modifiers } => {
                                let action = match action {
                                    BrowserMouse::Move => web::MouseAction::Move,
                                    BrowserMouse::Press => web::MouseAction::Press,
                                    BrowserMouse::Release => web::MouseAction::Release,
                                };
                                let button = match button {
                                    BrowserButton::None => web::Button::None,
                                    BrowserButton::Left => web::Button::Left,
                                    BrowserButton::Middle => web::Button::Middle,
                                    BrowserButton::Right => web::Button::Right,
                                };
                                // Where the person sees it: zoomed, on
                                // the page that is a place divided by
                                // the zoom (`Tab::pointer`).
                                tab.pointer(web::Mouse {
                                    action,
                                    x,
                                    y,
                                    button,
                                    clicks,
                                    modifiers: keys(modifiers),
                                })
                                .await
                            }
                            BrowserInput::Wheel { x, y, dx, dy, modifiers } => {
                                let action = web::MouseAction::Wheel { dx, dy };
                                let mouse = web::Mouse {
                                    action,
                                    x,
                                    y,
                                    button: web::Button::None,
                                    clicks: 0,
                                    modifiers: keys(modifiers),
                                };
                                tab.pointer(mouse).await
                            }
                            BrowserInput::Key { key, down, modifiers } => {
                                tab.key(&web::Key { key, down, modifiers: keys(modifiers) }).await
                            }
                            BrowserInput::Text { text } => tab.insert_text(&text).await,
                        }
                    };
                    tokio::time::timeout(INPUT_LIMIT, input)
                        .await
                        .unwrap_or(Err(web::Error::NoAnswer("input")))
                },
                |_, _, ()| Ok(BrowserAnswer::Done {}),
            ),
            BrowserCall::Go { tab, go: BrowserGo::Stop {} } => {
                let thread_name = thread.clone();
                self.tab_call(
                    id,
                    &thread,
                    who,
                    tab.as_deref(),
                    |tab| async move { tab.stop().await },
                    move |helper, name, ()| {
                        // Not loading any more (as the tabs are told).
                        if let Some(slot) = helper.thread(&thread_name).slot_mut(&name) {
                            slot.loading = false;
                        }
                        let tab = helper.tab_view(&thread_name, &name).ok_or_else(|| TAB_CLOSED.to_string())?;
                        Ok(BrowserAnswer::Tab { tab })
                    },
                )
            }
            BrowserCall::Go { tab, go } => self.tab_call(
                id,
                &thread,
                who,
                tab.as_deref(),
                move |tab| async move {
                    match go {
                        BrowserGo::Address { address } => tab.navigate(&address, LOAD_LIMIT).await,
                        BrowserGo::Back {} => tab.back(LOAD_LIMIT).await,
                        BrowserGo::Forward {} => tab.forward(LOAD_LIMIT).await,
                        BrowserGo::Reload {} => tab.reload(LOAD_LIMIT).await,
                        BrowserGo::HardReload {} => tab.hard_reload(LOAD_LIMIT).await,
                        // (Above.)
                        BrowserGo::Stop {} => tab.stop().await.map(|()| web::Navigated::Stopped),
                    }
                },
                |_, _, navigated| Ok(BrowserAnswer::Went { load: load(navigated) }),
            ),
            BrowserCall::Find { tab, text, forward, fresh } => self.tab_call(
                id,
                &thread,
                who,
                tab.as_deref(),
                move |tab| async move {
                    if let Some(dialog) = tab.dialog() {
                        return Err(web::Error::Refused(format!("{} Answer it first.", dialog.sentence())));
                    }
                    tab.find_text(&text, forward, fresh).await
                },
                |_, _, found| Ok(BrowserAnswer::Found { matches: found.matches, current: found.current }),
            ),
            BrowserCall::FindStop { tab } => self.tab_call(
                id,
                &thread,
                who,
                tab.as_deref(),
                |tab| async move {
                    // A page showing a dialog runs nothing: nothing is marked
                    // that could be cleared now.
                    if tab.dialog().is_some() {
                        return Ok(());
                    }
                    tab.find_end().await
                },
                |_, _, ()| Ok(BrowserAnswer::Done {}),
            ),
            BrowserCall::Shot { tab } => self.tab_call(
                id,
                &thread,
                who,
                tab.as_deref(),
                |tab| async move { tab.picture().await },
                |_, _, png| {
                    if png.len() > SHOT_MOST {
                        return Err(format!(
                            "The picture of this page is too large to send ({} MB). Make the browser smaller and try again.",
                            png.len().div_ceil(1024 * 1024)
                        ));
                    }
                    use base64::Engine as _;
                    Ok(BrowserAnswer::Shot { png: base64::engine::general_purpose::STANDARD.encode(png) })
                },
            ),
            BrowserCall::Close { tab } => self.tab_call(
                id,
                &thread,
                who,
                tab.as_deref(),
                |tab| async move { tab.close().await },
                |_, _, ()| Ok(BrowserAnswer::Done {}),
            ),
            BrowserCall::Set { width, height, dark, mobile, zoom } => {
                self.set(id, &thread, width, height, dark, mobile, zoom)
            }
            BrowserCall::Dialog { tab, accept, text } => self.tab_call(
                id,
                &thread,
                who,
                tab.as_deref(),
                move |tab| async move {
                    if tab.dialog().is_none() {
                        return Err(web::Error::Refused("This tab shows no dialog.".into()));
                    }
                    tab.act(&web::Action::Dialog { accept, text }, INPUT_LIMIT).await
                },
                |_, _, _| Ok(BrowserAnswer::Done {}),
            ),
            BrowserCall::Snapshot { tab, limit, within } => self.tab_call(
                id,
                &thread,
                who,
                tab.as_deref(),
                move |tab| async move {
                    let options =
                        web::SnapshotOptions { limit: limit.unwrap_or(web::SNAPSHOT_CHARS), within };
                    tab.snapshot(&options).await
                },
                |_, name, snapshot| {
                    Ok(BrowserAnswer::Snapshot {
                        dialog: snapshot.dialog.as_ref().map(|dialog| dialog_view(&name, dialog)),
                        tab: name,
                        text: snapshot.text,
                        title: snapshot.title,
                        url: snapshot.url,
                        loading: snapshot.loading,
                        left_out: snapshot.left_out,
                    })
                },
            ),
            BrowserCall::Act { tab, action, limit_ms } => {
                let wait = limit_ms.map(Duration::from_millis).unwrap_or(ACT_LIMIT).min(web::WAIT_MOST);
                let thread_name = thread.clone();
                self.tab_call(
                    id,
                    &thread,
                    who,
                    tab.as_deref(),
                    move |tab| async move { tab.act(&action_of(action), wait).await },
                    move |helper, name, acted| {
                        let opened =
                            acted.opened.iter().map(|tab| helper.name_tab(&thread_name, tab, None)).collect();
                        helper.send_tabs(&thread_name);
                        Ok(BrowserAnswer::Acted {
                            navigated: acted
                                .navigated
                                .map(|went| BrowserWent { url: went.url, load: load(went.load) }),
                            opened,
                            dialog: acted.dialog.as_ref().map(|dialog| dialog_view(&name, dialog)),
                            stopped: acted
                                .stopped
                                .into_iter()
                                .map(|(url, site)| BrowserStopped { url, site })
                                .collect(),
                            sentence: acted.sentence,
                            tab: name,
                        })
                    },
                )
            }
            BrowserCall::Wait { tab, what, limit_ms } => {
                let wait =
                    limit_ms.map(Duration::from_millis).unwrap_or(web::WAIT_DEFAULT).min(web::WAIT_MOST);
                self.tab_call(
                    id,
                    &thread,
                    who,
                    tab.as_deref(),
                    move |tab| async move {
                        let what = match what {
                            BrowserWaitFor::Text { text } => web::WaitFor::Text(text),
                            BrowserWaitFor::TextGone { text } => web::WaitFor::TextGone(text),
                            BrowserWaitFor::Settled {} => web::WaitFor::Settled,
                        };
                        tab.wait_for(&what, wait).await
                    },
                    |_, name, waited| {
                        let outcome = match waited.outcome {
                            web::WaitOutcome::Happened => BrowserWaitOutcome::Happened,
                            web::WaitOutcome::TimedOut => BrowserWaitOutcome::TimedOut,
                            web::WaitOutcome::Dialog(dialog) => {
                                BrowserWaitOutcome::Dialog { dialog: dialog_view(&name, &dialog) }
                            }
                            web::WaitOutcome::Closed => BrowserWaitOutcome::Closed,
                            web::WaitOutcome::Crashed => BrowserWaitOutcome::Crashed,
                        };
                        Ok(BrowserAnswer::Waited {
                            tab: name,
                            outcome,
                            took_ms: waited.took.as_millis() as u64,
                            sentence: waited.sentence,
                        })
                    },
                )
            }
            BrowserCall::Evaluate { tab, script, limit_ms } => {
                let wait =
                    limit_ms.map(Duration::from_millis).unwrap_or(web::EVALUATE_DEFAULT).min(web::WAIT_MOST);
                self.tab_call(
                    id,
                    &thread,
                    who,
                    tab.as_deref(),
                    move |tab| async move { tab.evaluate(&script, wait).await },
                    |_, name, evaluated| {
                        Ok(BrowserAnswer::Evaluated {
                            tab: name,
                            text: evaluated.text,
                            threw: evaluated.threw,
                            stopped: evaluated.stopped,
                            cut: evaluated.cut,
                            took_ms: evaluated.took.as_millis() as u64,
                        })
                    },
                )
            }
            BrowserCall::Console { tab, since, kinds } => {
                let mut wanted = Vec::new();
                for kind in &kinds {
                    match web::ConsoleKind::from_name(kind) {
                        Some(kind) => wanted.push(kind),
                        None => {
                            let known: Vec<&str> =
                                web::ConsoleKind::ALL.iter().map(|kind| kind.name()).collect();
                            let refused =
                                format!("\"{kind}\" is not a kind of console line ({}).", known.join(", "));
                            return self.answer(id, Err(refused));
                        }
                    }
                }
                self.tab_call(
                    id,
                    &thread,
                    who,
                    tab.as_deref(),
                    move |tab| async move { Ok(tab.console(since, &wanted)) },
                    |_, name, entries| {
                        let entries = entries
                            .into_iter()
                            .map(|entry| BrowserConsoleEntry {
                                line: entry.to_string(),
                                number: entry.number,
                                at: DateTime::<Utc>::from(entry.at),
                                kind: entry.kind.name().to_string(),
                                text: entry.text,
                                source: entry.source,
                                count: entry.count,
                            })
                            .collect();
                        Ok(BrowserAnswer::Console { tab: name, entries })
                    },
                )
            }
            BrowserCall::Downloads {} => {
                let downloads = self
                    .thread(&thread)
                    .compartment
                    .as_ref()
                    .map(|compartment| compartment.downloads())
                    .unwrap_or_default()
                    .into_iter()
                    .map(|download| BrowserDownload {
                        id: download.id,
                        name: download.suggested_name,
                        path: download.path,
                        state: match download.state {
                            web::DownloadState::ComingIn => "coming_in",
                            web::DownloadState::Finished => "finished",
                            web::DownloadState::GivenUp => "given_up",
                            web::DownloadState::Refused => "refused",
                        }
                        .to_string(),
                        received: download.received,
                        total: download.total,
                        url: download.url,
                    })
                    .collect();
                self.answer(id, Ok(BrowserAnswer::Downloads { downloads }));
            }
            BrowserCall::Screenshot { tab, path, whole_page } => self.tab_call(
                id,
                &thread,
                who,
                tab.as_deref(),
                move |tab| async move { tab.screenshot(&path, whole_page).await },
                |_, name, pictured| {
                    Ok(BrowserAnswer::Pictured {
                        tab: name,
                        width: pictured.size.width,
                        height: pictured.size.height,
                        cut_from: pictured.cut_from,
                    })
                },
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn set(
        &mut self,
        id: u64,
        thread: &str,
        width: Option<u32>,
        height: Option<u32>,
        dark: Option<bool>,
        mobile: Option<bool>,
        zoom: Option<u32>,
    ) {
        let state = self.thread(thread);
        let mut view = state.view;
        view.width = width.unwrap_or(view.width);
        view.height = height.unwrap_or(view.height);
        view.dark = dark.unwrap_or(view.dark);
        view.mobile = mobile.unwrap_or(view.mobile);
        view.zoom = zoom.map(octet_core::proto::browser_zoom).unwrap_or(view.zoom);
        if !(1..=10_000).contains(&view.width) || !(1..=10_000).contains(&view.height) {
            return self.answer(id, Err("A page is between 1 and 10000 pixels wide and high.".into()));
        }
        let Some(compartment) = state.compartment.clone() else {
            // Given to the compartment when it is made.
            state.view = view;
            self.send_state(thread);
            return self.answer(id, Ok(BrowserAnswer::Done {}));
        };
        let thread = thread.to_string();
        self.spawn_call(id, async move { compartment.set_view(view).await }, move |helper, ()| {
            let state = helper.thread(&thread);
            state.view = view;
            let names: Vec<String> = state.tabs.iter().map(|slot| slot.name.clone()).collect();
            // A stream is made for one size of the page: it starts again.
            for name in names {
                if let Some(stream) = helper.streams.get_mut(&(thread.clone(), name)) {
                    stream.pending = None;
                    let _ = stream.ctl.send(StreamCtl::Resize(stream.size.0, stream.size.1));
                }
            }
            helper.send_state(&thread);
            Ok(BrowserAnswer::Done {})
        });
    }

    /// A first page that was not opened after all leaves the browser with
    /// the AI again. Only the open that gave the person the browser can
    /// undo that: an open by someone who already held it changes nothing.
    fn undo_first_page(&mut self, opening: &Opening) {
        if !opening.gave {
            return;
        }
        let state = self.thread(&opening.thread);
        let held = matches!(state.control, Control::Person { .. });
        if held && state.tabs.is_empty() && state.waiting.is_empty() {
            state.control = Control::Ai;
            if state.said.as_deref() == Some(FIRST_PAGE) {
                state.said = None;
            }
            state.apply_sites();
            self.send_state(&opening.thread);
        }
    }

    // ───────────────────────── opening ─────────────────────────

    fn open(&mut self, opening: Opening) {
        let place = self.thread(&opening.thread).place.clone();
        let run = self.runs.entry(place.clone()).or_insert_with(Run::new);
        match &run.phase {
            Phase::Starting { .. } => run.waiting_start.push(opening),
            Phase::Off => {
                let found = (!web::system::as_root()).then(|| web::find(self.paths.root()));
                let refused = match found {
                    None => web::system::AS_ROOT,
                    // What a download is about to replace is not started.
                    Some(Some(found))
                        if found.kind == web::Kind::Downloaded && self.downloading.is_some() =>
                    {
                        DOWNLOADING
                    }
                    Some(Some(found)) => return self.start(place, found, opening),
                    Some(None) if self.downloading.is_some() => DOWNLOADING,
                    Some(None) => no_browser(opening.who),
                };
                self.undo_first_page(&opening);
                self.answer(opening.id, Err(refused.into()));
            }
            Phase::On { browser, generation } => {
                let (browser, generation) = (browser.clone(), *generation);
                self.open_on(browser, generation, opening);
            }
        }
    }

    /// Start the browser of `place` for `opening`.
    fn start(&mut self, place: Place, found: web::Found, opening: Opening) {
        self.generation += 1;
        let token = self.generation;
        let run = self.runs.entry(place.clone()).or_insert_with(Run::new);
        run.phase = Phase::Starting { token };
        run.waiting_start.push(opening);
        let browser_folder = self.paths.root().join("browser");
        let (profile, downloads) = match &place {
            None => (browser_folder.join("profile"), None),
            Some(project) => {
                let kept = browser_folder.join("kept");
                let _ = std::fs::create_dir_all(&kept);
                // What is kept there is the person's alone: a command
                // the AI runs held to the project cannot read it.
                match octet_sandbox::close_to_commands(&kept) {
                    Ok(true) => {}
                    Ok(false) => log(format_args!("held commands cannot be kept out of the sign-ins here")),
                    Err(err) => log(format_args!("the sign-ins could not be closed to commands: {err}")),
                }
                (kept.join(project), Some(browser_folder.join("downloads").join("kept").join(project)))
            }
        };
        let mut options = web::Options::new(found, profile);
        // A browser of this folder may still be closing, of another
        // helper's (Octet stopped and started again at once): it has
        // the folder until it has written what it keeps and ended.
        options.in_use_wait = match &place {
            None => web::CLOSE_LIMIT,
            Some(_) => web::KEPT_CLOSE_LIMIT,
        } + Duration::from_secs(10);
        // Or this helper's own: then it is waited for first.
        let closing = self.closing.get(&place).cloned();
        let inner = self.inner.clone();
        // Linux: the browser is told to die with the thread that
        // started it (`PR_SET_PDEATHSIG`, see octet-browser's
        // `process/unix.rs`). It is started here, in a task of the
        // multi-threaded runtime that `main` runs the whole command
        // on: such a task runs on the runtime's worker threads (never
        // on its blocking pool, whose threads end when idle), and those
        // live until the runtime ends, which is when this process
        // ends. Never move this into `spawn_blocking` or a thread of
        // its own.
        tokio::spawn(async move {
            if let Some(mut closing) = closing {
                let _ = closing.wait_for(|closed| *closed).await;
            }
            let result = async {
                let browser = web::Browser::start(options).await?;
                let own = match &downloads {
                    Some(folder) => Some(browser.own_compartment(Some(folder)).await?),
                    None => None,
                };
                Ok(Started { browser, own })
            }
            .await;
            let _ = inner.send(Inner::Started { place, token, result });
        });
    }

    /// Open `opening`'s page in the browser that runs for its thread.
    fn open_on(&mut self, browser: Arc<web::Browser>, generation: u64, opening: Opening) {
        let place = self.thread(&opening.thread).place.clone();
        let own = self.runs.get(&place).and_then(|run| run.own.clone());
        let downloads = self.downloads(&opening.thread);
        let thread = opening.thread.clone();
        let state = self.thread(&thread);
        if let Some(compartment) = state.compartment.clone() {
            return self.open_in(compartment, opening);
        }
        state.waiting.push(opening);
        if state.making {
            return;
        }
        state.making = true;
        let (epoch, sites, view) = (state.epoch, state.sites_now(), state.view);
        self.busy += 1;
        let inner = self.inner.clone();
        tokio::spawn(async move {
            let made = async {
                // In a kept browser: the thread's part of its own
                // compartment; else a compartment of the thread's own.
                let compartment = match &own {
                    Some(own) => own.for_owner(&thread),
                    None => browser.compartment(Some(&downloads)).await?,
                };
                compartment.set_sites(sites);
                if view != web::View::default() {
                    compartment.set_view(view).await?;
                }
                Ok::<_, web::Error>(compartment)
            };
            let made = match tokio::time::timeout(CALL_MOST, made).await {
                Ok(made) => made,
                Err(_) => Err(web::Error::NoAnswer("a compartment")),
            };
            let _ = inner.send(Inner::Then(Box::new(move |helper: &mut Helper| {
                helper.busy -= 1;
                helper.made(&thread, generation, epoch, made);
            })));
        });
    }

    fn started(&mut self, place: Place, token: u64, result: std::result::Result<Started, web::Error>) {
        let Some(run) = self
            .runs
            .get_mut(&place)
            .filter(|run| matches!(run.phase, Phase::Starting { token: t } if t == token))
        else {
            // A start nobody waits for any more: dropping it stops it.
            return;
        };
        let waiting = std::mem::take(&mut run.waiting_start);
        let forget = std::mem::take(&mut run.forget);
        if !forget.is_empty() {
            // Its sign-ins were forgotten meanwhile: it goes at once.
            run.phase = Phase::Off;
            if let Ok(started) = result {
                started.browser.kill();
            }
            for opening in waiting {
                self.answer(opening.id, Err(FORGOTTEN.into()));
            }
            if let Some(project) = place {
                self.forget_folders(forget, project, None);
            }
            return;
        }
        match result {
            Ok(Started { browser, own }) if self.leaving.is_none() => {
                self.generation += 1;
                let generation = self.generation;
                let mut events = browser.tab_events();
                let inner = self.inner.clone();
                let of = place.clone();
                tokio::spawn(async move {
                    while let Some(event) = events.recv().await {
                        if inner.send(Inner::Tab { place: of.clone(), generation, event }).is_err() {
                            return;
                        }
                    }
                });
                log(format_args!(
                    "started {} (pid {}){}",
                    browser.found().kind.name(),
                    browser.pid(),
                    if place.is_some() { ", with the sign-ins kept for a project" } else { "" }
                ));
                run.phase = Phase::On { browser: Arc::new(browser), generation };
                run.own = own.map(Arc::new);
                run.no_tab_since = Instant::now();
                for opening in waiting {
                    self.open(opening);
                }
            }
            // Leaving already: it is dropped, which stops it.
            Ok(_) => run.phase = Phase::Off,
            Err(err) => {
                run.phase = Phase::Off;
                log(format_args!("the browser did not start: {err}"));
                for opening in waiting {
                    self.undo_first_page(&opening);
                    self.answer(opening.id, Err(said(&err)));
                }
            }
        }
    }

    fn made(
        &mut self,
        thread: &str,
        generation: u64,
        epoch: u64,
        made: std::result::Result<web::Compartment, web::Error>,
    ) {
        let place = self.threads.get(thread).map(|state| state.place.clone()).unwrap_or_default();
        let current = self.runs.get(&place).and_then(Run::generation) == Some(generation);
        let state = self.threads.get_mut(thread).filter(|state| state.epoch == epoch);
        let (Some(state), true) = (state, current) else {
            // Its thread's browser went meanwhile.
            if let Ok(compartment) = made {
                self.dispose(Arc::new(compartment), None);
            }
            return;
        };
        state.making = false;
        let waiting = std::mem::take(&mut state.waiting);
        match made {
            Ok(compartment) => {
                let compartment = Arc::new(compartment);
                state.compartment = Some(compartment.clone());
                // The control may have changed meanwhile.
                state.apply_sites();
                if compartment.owner().is_none() {
                    self.by_compartment.insert(compartment.id().clone(), thread.to_string());
                }
                for opening in waiting {
                    self.open_in(compartment.clone(), opening);
                }
            }
            Err(err) => {
                for opening in waiting {
                    self.undo_first_page(&opening);
                    self.answer(opening.id, Err(said(&err)));
                }
            }
        }
    }

    fn open_in(&mut self, compartment: Arc<web::Compartment>, opening: Opening) {
        let Opening { id, thread, who, address, gave } = opening;
        log(format_args!("thread {thread}: a page at {}", shown(&address)));
        let (epoch, said_before) = {
            let state = self.thread(&thread);
            (state.epoch, state.said.clone())
        };
        self.spawn_call(
            id,
            async move {
                let (tab, navigated) = compartment.open(&address, LOAD_LIMIT).await?;
                Ok((tab.id().clone(), tab.info(), navigated))
            },
            move |helper, (tab, info, navigated)| {
                let here = helper.threads.get(&thread).is_some_and(|state| state.epoch == epoch);
                if !here {
                    return Err(ARCHIVED.into());
                }
                let name = helper.name_tab(&thread, &tab, info.as_ref());
                let state = helper.thread(&thread);
                if who == BrowserWho::Ai {
                    state.current = Some(name.clone());
                }
                // A page is open: what was said before it ("…tabs closed",
                // nobody at the browser) is over. What this open said (its
                // first page), or what its page did meanwhile, stays.
                let over = !gave && state.said.is_some() && state.said == said_before;
                if over {
                    state.said = None;
                }
                // The only tab: an engine may still keep a sentence of its
                // own for the thread (the helper stopped), so it is told.
                let only = state.tabs.len() == 1;
                helper.send_tabs(&thread);
                if over || only {
                    helper.send_state(&thread);
                }
                let tab = helper.tab_view(&thread, &name).ok_or_else(|| TAB_CLOSED.to_string())?;
                Ok(BrowserAnswer::Opened { tab, load: load(navigated) })
            },
        );
    }

    /// The short name of a tab of a thread, given now when it has none.
    fn name_tab(&mut self, thread: &str, tab: &web::TabId, info: Option<&web::TabInfo>) -> String {
        if let Some((_, name)) = self.names.get(tab) {
            let name = name.clone();
            if let (Some(info), Some(slot)) = (info, self.thread(thread).slot_mut(&name)) {
                slot.url = info.url.clone();
                slot.title = info.title.clone();
                slot.crashed = info.crashed;
            }
            return name;
        }
        let state = self.thread(thread);
        state.named += 1;
        let name = format!("t{}", state.named);
        state.tabs.push(Slot {
            name: name.clone(),
            id: tab.clone(),
            url: info.map(|info| info.url.clone()).unwrap_or_default(),
            title: info.map(|info| info.title.clone()).unwrap_or_default(),
            opener: info.and_then(|info| info.opener.clone()),
            crashed: info.is_some_and(|info| info.crashed),
            loading: false,
            used: Instant::now(),
        });
        self.names.insert(tab.clone(), (thread.to_string(), name.clone()));
        name
    }

    fn on_tab_event(&mut self, place: &Place, event: web::TabEvent) {
        match event {
            web::TabEvent::Opened(info) | web::TabEvent::Changed(info) => {
                // A kept browser's tab is its owner's (a thread there); in the
                // shared browser, its compartment's thread's.
                let thread = match &info.owner {
                    Some(owner) => {
                        self.threads.get(owner).filter(|state| state.place == *place).map(|_| owner.clone())
                    }
                    None if place.is_none() => self.by_compartment.get(&info.compartment).cloned(),
                    None => None,
                };
                let Some(thread) = thread else { return };
                self.name_tab(&thread, &info.id, Some(&info));
                self.send_tabs(&thread);
            }
            web::TabEvent::Loading { tab, loading } => {
                let Some((thread, name)) = self.names.get(&tab).cloned() else { return };
                let Some(slot) = self.thread(&thread).slot_mut(&name) else { return };
                if slot.loading != loading {
                    slot.loading = loading;
                    self.send_tabs(&thread);
                }
            }
            web::TabEvent::Crashed(tab) => {
                let Some((thread, name)) = self.names.get(&tab).cloned() else { return };
                if let Some(slot) = self.thread(&thread).slot_mut(&name) {
                    slot.crashed = true;
                }
                self.send_tabs(&thread);
            }
            web::TabEvent::Closed(tab) => {
                let Some((thread, name)) = self.names.remove(&tab) else { return };
                let state = self.thread(&thread);
                state.tabs.retain(|slot| slot.name != name);
                if state.current.as_deref() == Some(name.as_str()) {
                    state.current = None;
                }
                let dialogs = state.dialogs.len();
                state.dialogs.retain(|dialog| dialog.tab != name);
                let dialog_went = dialogs != state.dialogs.len();
                if let Some(stream) = self.streams.remove(&(thread.clone(), name)) {
                    let _ = stream.ctl.send(StreamCtl::Stop);
                }
                self.send_tabs(&thread);
                if dialog_went {
                    self.send_state(&thread);
                }
            }
            web::TabEvent::NotAllowed { tab, site, .. } => {
                let Some((thread, name)) = self.names.get(&tab).cloned() else { return };
                self.thread(&thread).said = Some(format!(
                    "The page in {name} tried to go to {site}, which this thread may not visit yet."
                ));
                self.send_state(&thread);
            }
            web::TabEvent::DialogOpened { tab, dialog } => {
                let Some((thread, name)) = self.names.get(&tab).cloned() else { return };
                let state = self.thread(&thread);
                state.dialogs.retain(|open| open.tab != name);
                state.dialogs.push(dialog_view(&name, &dialog));
                self.send_state(&thread);
            }
            web::TabEvent::DialogClosed(tab) => {
                let Some((thread, name)) = self.names.get(&tab).cloned() else { return };
                self.thread(&thread).dialogs.retain(|open| open.tab != name);
                self.send_state(&thread);
            }
            // A tab of a kept browser that no thread's tab opened (as the
            // browser tells it): the browser closed it at once. No thread
            // is told (none is its own); one line, without its address.
            web::TabEvent::Unowned(_) => {
                log(format_args!("a tab opened in a kept browser by no thread's tab was closed at once"));
            }
            // (Downloads are the AI's tools' to tell of.)
            // (A stop is answered to whoever asked for it.)
            web::TabEvent::Refused { .. } | web::TabEvent::Download(_) | web::TabEvent::LoadStopped(_) => {}
        }
    }

    // ───────────────────────── pictures ─────────────────────────

    fn stream(
        &mut self,
        thread: String,
        tab: String,
        width: u32,
        height: u32,
    ) -> std::result::Result<(), String> {
        let key = (thread, tab);
        let (_, tab_id) = self.resolve(&key.0, Some(&key.1)).map_err(|_| TAB_CLOSED.to_string())?;
        let browser = self.browser_of(&key.0).ok_or_else(|| TAB_CLOSED.to_string())?;
        if let Some(stream) = self.streams.get_mut(&key) {
            if stream.size != (width, height) {
                stream.size = (width, height);
                stream.pending = None;
                let _ = stream.ctl.send(StreamCtl::Resize(width, height));
            }
            return Ok(());
        }
        self.next_stream += 1;
        let token = self.next_stream;
        let (ctl, control) = mpsc::unbounded_channel();
        self.streams.insert(key.clone(), StreamHandle { token, ctl, size: (width, height), pending: None });
        tokio::spawn(stream_pictures(
            browser,
            tab_id,
            key,
            token,
            (width, height),
            control,
            self.inner.clone(),
        ));
        Ok(())
    }

    fn frame(&mut self, key: Key, token: u64, frame: web::Frame) {
        let Some(stream) = self.streams.get_mut(&key).filter(|stream| stream.token == token) else { return };
        let seq = self.seqs.entry(key.clone()).or_default();
        *seq += 1;
        stream.pending = Some(*seq);
        let seq = *seq;
        if let Some(slot) = self.threads.get_mut(&key.0).and_then(|state| state.slot_mut(&key.1)) {
            slot.used = Instant::now();
        }
        self.send(&BrowserMessage::Frame {
            thread: key.0,
            tab: key.1,
            seq,
            width: frame.size.width,
            height: frame.size.height,
            sharp: frame.sharp,
            jpeg: frame.jpeg_base64,
        });
    }

    // ───────────────────────── going ─────────────────────────

    /// A thread was archived or is not there any more: its compartment goes
    /// with its tabs, cookies and storage (and on delete its downloads).
    fn thread_gone(&mut self, thread: &str, deleted: bool) {
        let streams: Vec<Key> = self.streams.keys().filter(|(of, _)| of == thread).cloned().collect();
        for key in streams {
            if let Some(stream) = self.streams.remove(&key) {
                let _ = stream.ctl.send(StreamCtl::Stop);
            }
        }
        for opening in self.take_waiting(thread) {
            self.answer(opening.id, Err(ARCHIVED.into()));
        }
        // A thread whose sign-ins are kept has no download folder of its own
        // (they are its project's).
        let own_downloads = self.threads.get(thread).is_none_or(|state| state.place.is_none());
        let Some(state) = self.threads.remove(thread) else {
            if deleted {
                let _ = std::fs::remove_dir_all(self.downloads(thread));
            }
            return;
        };
        for opening in &state.waiting {
            self.answer(opening.id, Err(ARCHIVED.into()));
        }
        for slot in &state.tabs {
            self.names.remove(&slot.id);
        }
        if let Some(compartment) = &state.compartment {
            self.by_compartment.remove(compartment.id());
        }
        if !deleted {
            // What the engine said of its sites, and the size, stay.
            self.epochs += 1;
            let mut kept = ThreadBrowser::new(self.epochs);
            kept.sites = state.sites.clone();
            kept.view = state.view;
            kept.place = state.place.clone();
            self.threads.insert(thread.to_string(), kept);
        }
        let folder = (deleted && own_downloads).then(|| self.downloads(thread));
        match state.compartment {
            Some(compartment) => self.dispose(compartment, folder),
            None => {
                if let Some(folder) = folder {
                    let _ = std::fs::remove_dir_all(folder);
                }
            }
        }
        log(format_args!(
            "thread {thread}: its browser was closed ({})",
            if deleted { "deleted" } else { "archived" }
        ));
    }

    fn downloads(&self, thread: &str) -> PathBuf {
        self.paths.root().join("browser").join("downloads").join(thread)
    }

    /// The pages of a thread waiting for a browser to start, taken away.
    fn take_waiting(&mut self, thread: &str) -> Vec<Opening> {
        let mut gone = Vec::new();
        for run in self.runs.values_mut() {
            let (of, rest): (Vec<Opening>, Vec<Opening>) = std::mem::take(&mut run.waiting_start)
                .into_iter()
                .partition(|opening| opening.thread == thread);
            run.waiting_start = rest;
            gone.extend(of);
        }
        gone
    }

    /// A thread's tabs, compartment and pages under way go (they are in
    /// the wrong place now, or that place went): its other state stays.
    /// `why`: what the pages that waited are told.
    fn clear_thread(&mut self, thread: &str, why: &str) {
        let streams: Vec<Key> = self.streams.keys().filter(|(of, _)| of == thread).cloned().collect();
        for key in streams {
            if let Some(stream) = self.streams.remove(&key) {
                let _ = stream.ctl.send(StreamCtl::Stop);
            }
        }
        for opening in self.take_waiting(thread) {
            self.answer(opening.id, Err(why.to_string()));
        }
        self.epochs += 1;
        let epoch = self.epochs;
        let Some(state) = self.threads.get_mut(thread) else { return };
        let waiting = std::mem::take(&mut state.waiting);
        let compartment = state.compartment.take();
        let names: Vec<web::TabId> = state.tabs.drain(..).map(|slot| slot.id).collect();
        state.making = false;
        state.current = None;
        state.dialogs.clear();
        state.epoch = epoch;
        for opening in waiting {
            self.answer(opening.id, Err(why.to_string()));
        }
        for id in names {
            self.names.remove(&id);
        }
        if let Some(compartment) = compartment {
            self.by_compartment.remove(compartment.id());
            self.dispose(compartment, None);
        }
    }

    /// *Keep me signed in here* was switched: the thread's pages open in
    /// the other place from now on, and its open tabs are opened there
    /// again, at their addresses.
    fn place(&mut self, thread: &str, kept: Place) {
        let state = self.thread(thread);
        if state.place == kept {
            return;
        }
        let addresses: Vec<String> = state
            .tabs
            .iter()
            .map(|slot| slot.url.clone())
            .filter(|url| !url.is_empty() && web::address::check(url).is_ok())
            .collect();
        log(format_args!(
            "thread {thread}: its pages open {} from now on ({} tabs opened again)",
            if kept.is_some() {
                "where its project's sign-ins are kept"
            } else {
                "in a compartment of its own"
            },
            addresses.len()
        ));
        self.clear_thread(thread, MOVED);
        self.thread(thread).place = kept;
        self.send_tabs(thread);
        for address in addresses {
            // Nobody waits for these: what they answer goes nowhere.
            let opening = Opening {
                id: 0,
                thread: thread.to_string(),
                who: BrowserWho::Person { conn: 0 },
                address,
                gave: false,
            };
            self.open(opening);
        }
    }

    /// Forget the sign-ins kept for a project: its browser closes, each of
    /// its threads that had tabs there is told, and its folders go.
    fn forget(&mut self, id: u64, project: String) {
        let place = Some(project.clone());
        let threads: Vec<String> = self
            .threads
            .iter()
            .filter(|(_, state)| state.place == place)
            .map(|(thread, _)| thread.clone())
            .collect();
        for thread in threads {
            let had = self.threads.get(&thread).is_some_and(|state| !state.tabs.is_empty() || state.making);
            self.clear_thread(&thread, FORGOTTEN);
            if had {
                self.thread(&thread).said = Some(FORGOTTEN.into());
                self.send_tabs(&thread);
                self.send_state(&thread);
            }
        }
        let Some(mut run) = self.runs.remove(&place) else {
            return self.forget_folders(vec![id], project, None);
        };
        match run.phase {
            // Forgotten once it has started (or not).
            Phase::Starting { .. } => {
                run.forget.push(id);
                self.runs.insert(place, run);
            }
            Phase::On { browser, .. } => {
                run.own = None;
                self.forget_folders(vec![id], project, Some(browser));
            }
            Phase::Off => self.forget_folders(vec![id], project, None),
        }
    }

    /// Close a kept browser (when there is one) and delete its folders, then
    /// answer the commands `ids`.
    fn forget_folders(&mut self, ids: Vec<u64>, project: String, browser: Option<Arc<web::Browser>>) {
        let browser_folder = self.paths.root().join("browser");
        let profile = browser_folder.join("kept").join(&project);
        let downloads = browser_folder.join("downloads").join("kept").join(&project);
        self.busy += 1;
        let inner = self.inner.clone();
        tokio::spawn(async move {
            if let Some(browser) = browser {
                // What is shared of it (a picture stream) lets go in a moment.
                let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
                let mut browser = browser;
                loop {
                    match Arc::try_unwrap(browser) {
                        Ok(owned) => {
                            owned.kill();
                            drop(owned);
                            break;
                        }
                        Err(shared) if tokio::time::Instant::now() < deadline => {
                            browser = shared;
                            tokio::time::sleep(Duration::from_millis(100)).await;
                        }
                        Err(shared) => {
                            shared.kill();
                            break;
                        }
                    }
                }
            }
            // The browser lets go of its files a moment after it has gone.
            let removed = tokio::task::spawn_blocking(move || {
                let deadline = Instant::now() + Duration::from_secs(15);
                loop {
                    match std::fs::remove_dir_all(&profile) {
                        Ok(()) => break Ok(()),
                        Err(err) if err.kind() == std::io::ErrorKind::NotFound => break Ok(()),
                        Err(err) if Instant::now() >= deadline => break Err(err.to_string()),
                        Err(_) => std::thread::sleep(Duration::from_millis(200)),
                    }
                }
                .map(|()| {
                    let _ = std::fs::remove_dir_all(&downloads);
                })
            })
            .await
            .unwrap_or_else(|err| Err(err.to_string()));
            let _ = inner.send(Inner::Then(Box::new(move |helper: &mut Helper| {
                helper.busy -= 1;
                let answer = match removed {
                    Ok(()) => {
                        log(format_args!("the sign-ins kept for a project were forgotten"));
                        Ok(BrowserAnswer::Done {})
                    }
                    Err(err) => {
                        log(format_args!("the sign-ins kept for a project could not all be deleted: {err}"));
                        Err("Octet could not delete everything that was kept. Try again in a moment."
                            .to_string())
                    }
                };
                for id in ids {
                    helper.answer(id, answer.clone());
                }
            })));
        });
    }

    /// Throw a compartment away once nothing uses it any more, then its
    /// download folder when one is given.
    fn dispose(&mut self, compartment: Arc<web::Compartment>, folder: Option<PathBuf>) {
        self.busy += 1;
        let inner = self.inner.clone();
        tokio::spawn(async move {
            let deadline = tokio::time::Instant::now() + DISPOSE_WAIT;
            let mut compartment = compartment;
            loop {
                match Arc::try_unwrap(compartment) {
                    Ok(owned) => {
                        let _ = tokio::time::timeout(CALL_MOST, owned.dispose()).await;
                        break;
                    }
                    Err(shared) if tokio::time::Instant::now() < deadline => {
                        compartment = shared;
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                    Err(_) => break,
                }
            }
            if let Some(folder) = folder {
                let _ = tokio::task::spawn_blocking(move || std::fs::remove_dir_all(folder)).await;
            }
            let _ = inner.send(Inner::Then(Box::new(|helper: &mut Helper| helper.busy -= 1)));
        });
    }

    /// The browser has gone: every thread's tabs went with it.
    fn browser_gone(&mut self, place: &Place, why: &str) {
        let Some(run) = self.runs.get_mut(place) else { return };
        let Phase::On { browser, .. } = std::mem::replace(&mut run.phase, Phase::Off) else { return };
        run.own = None;
        // Whatever of it is left, goes.
        browser.kill();
        drop(browser);
        self.tabs_gone(place, why);
    }

    // ───────────────────────── the downloaded browser ─────────────────────────

    /// Download the browser (see `BrowserOp::Install`). Its progress goes
    /// to the engine as it comes; the browsers that run from an older
    /// download close just before the new one takes its place.
    fn install(&mut self, id: u64) {
        if self.downloading.is_some() {
            return self.answer(id, Err(web::download::BUSY.into()));
        }
        if web::system::as_root() {
            return self.answer(id, Err(web::system::AS_ROOT.into()));
        }
        let plan = match web::download::plan() {
            Ok(plan) => plan,
            Err(err) => return self.answer(id, Err(err)),
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let (ended, ended_rx) = tokio::sync::watch::channel(false);
        self.downloading = Some(Downloading { cancel: Some(cancel.clone()), ended: ended_rx });
        self.busy += 1;
        log(format_args!("downloading the browser, version {}, from {}", plan.version, shown(&plan.url)));
        let (home, inner) = (self.paths.root().to_path_buf(), self.inner.clone());
        let version = plan.version.clone();
        let tell = {
            let inner = inner.clone();
            let version = version.clone();
            move |step: BrowserInstallStep, have: u64, total: u64, error: Option<String>| {
                let message = BrowserMessage::Install(BrowserInstall {
                    step,
                    have,
                    total,
                    version: version.clone(),
                    error,
                });
                let _ = inner.send(Inner::Then(Box::new(move |helper: &mut Helper| helper.send(&message))));
            }
        };
        tokio::spawn(async move {
            let fetching = {
                let (tell, cancel, plan) = (tell.clone(), cancel.clone(), plan.clone());
                tokio::task::spawn_blocking(move || {
                    web::download::fetch(&home, &plan, &cancel, &mut |step, have, total| {
                        let step = match step {
                            web::download::Step::Fetching => BrowserInstallStep::Fetching,
                            web::download::Step::Checking => BrowserInstallStep::Checking,
                            web::download::Step::Unpacking => BrowserInstallStep::Unpacking,
                        };
                        tell(step, have, total, None);
                    })
                })
            };
            let fetched = fetching.await.unwrap_or_else(|_| {
                Err(web::download::Failed::Said("The download stopped unexpectedly.".into()))
            });
            let result = match fetched {
                Err(failed) => Err(failed),
                Ok(staged) => {
                    // What runs from the old download closes first (the
                    // helper's loop does that, then hands back what to wait
                    // for). A helper that is leaving meanwhile no longer
                    // runs its loop: then it says so by the cancel, and the
                    // new browser is thrown away.
                    let (stopped, mut stopped_rx) = tokio::sync::oneshot::channel();
                    let _ = inner.send(Inner::Then(Box::new(move |helper: &mut Helper| {
                        let stopping = helper.stop_downloaded(REPLACED);
                        let _ = stopped.send(stopping);
                    })));
                    let stopping = loop {
                        tokio::select! {
                            got = &mut stopped_rx => break got.ok(),
                            () = tokio::time::sleep(Duration::from_millis(100)) => {
                                if cancel.load(Ordering::Relaxed) {
                                    break None;
                                }
                            }
                        }
                    };
                    match stopping {
                        None => Err(web::download::Failed::Cancelled),
                        Some(stopping) => {
                            for stop in stopping {
                                let _ = stop.await;
                            }
                            tokio::task::spawn_blocking(move || staged.swap()).await.unwrap_or_else(|_| {
                                Err(web::download::Failed::Said("The download stopped unexpectedly.".into()))
                            })
                        }
                    }
                }
            };
            let total = plan.unpacked;
            match &result {
                Ok(installed) => {
                    log(format_args!("the browser was downloaded: version {}", installed.version));
                    tell(BrowserInstallStep::Done, total, total, None);
                }
                Err(web::download::Failed::Cancelled) => {
                    log(format_args!("the download of the browser was stopped"));
                    tell(BrowserInstallStep::Cancelled, 0, 0, None);
                }
                Err(failed) => {
                    log(format_args!("the download of the browser failed: {failed}"));
                    tell(BrowserInstallStep::Failed, 0, 0, Some(failed.to_string()));
                }
            }
            let _ = ended.send(true);
            let _ = inner.send(Inner::Then(Box::new(move |helper: &mut Helper| {
                helper.busy -= 1;
                helper.downloading = None;
                helper
                    .answer(id, result.map(|_| BrowserAnswer::Done {}).map_err(|failed| failed.to_string()));
            })));
        });
    }

    /// Delete the downloaded browser, once what runs from it has closed.
    fn remove_download(&mut self, id: u64) {
        if self.downloading.is_some() {
            return self.answer(id, Err(REMOVE_WHILE_DOWNLOADING.into()));
        }
        let (ended, ended_rx) = tokio::sync::watch::channel(false);
        self.downloading = Some(Downloading { cancel: None, ended: ended_rx });
        self.busy += 1;
        let stopping = self.stop_downloaded(REMOVED);
        let (home, inner) = (self.paths.root().to_path_buf(), self.inner.clone());
        tokio::spawn(async move {
            for stop in stopping {
                let _ = stop.await;
            }
            let removed =
                tokio::task::spawn_blocking(move || web::download::uninstall(&home)).await.unwrap_or_else(
                    |_| Err(web::download::Failed::Said("Removing it stopped unexpectedly.".into())),
                );
            let _ = ended.send(true);
            let _ = inner.send(Inner::Then(Box::new(move |helper: &mut Helper| {
                helper.busy -= 1;
                helper.downloading = None;
                if let Ok(true) = removed {
                    log(format_args!("the downloaded browser was removed"));
                }
                helper
                    .answer(id, removed.map(|_| BrowserAnswer::Done {}).map_err(|failed| failed.to_string()));
            })));
        });
    }

    /// Close every browser that runs from Octet's own download (on purpose,
    /// so that a kept one writes what it keeps): their threads' tabs go,
    /// with `why`. What to wait for until they have ended.
    fn stop_downloaded(&mut self, why: &str) -> Vec<tokio::task::JoinHandle<()>> {
        let places: Vec<Place> = self
            .runs
            .iter()
            .filter(|(_, run)| {
                run.browser().is_some_and(|browser| browser.found().kind == web::Kind::Downloaded)
            })
            .map(|(place, _)| place.clone())
            .collect();
        let mut stopping = Vec::new();
        for place in places {
            let Some(run) = self.runs.get_mut(&place) else { continue };
            let Phase::On { browser, .. } = std::mem::replace(&mut run.phase, Phase::Off) else { continue };
            run.own = None;
            self.tabs_gone(&place, why);
            stopping.push(tokio::spawn(stop_browser(browser, place)));
        }
        stopping
    }

    /// The tabs of every thread whose pages were in the browser of `place`
    /// went with it: `why` is said.
    fn tabs_gone(&mut self, place: &Place, why: &str) {
        let threads: Vec<String> = self
            .threads
            .iter()
            .filter(|(_, state)| state.place == *place)
            .map(|(thread, _)| thread.clone())
            .collect();
        let streams: Vec<Key> = self.streams.keys().filter(|(of, _)| threads.contains(of)).cloned().collect();
        for key in streams {
            if let Some(stream) = self.streams.remove(&key) {
                let _ = stream.ctl.send(StreamCtl::Stop);
            }
        }
        for thread in threads {
            self.epochs += 1;
            let epoch = self.epochs;
            let Some(state) = self.threads.get_mut(&thread) else { continue };
            let had = !state.tabs.is_empty() || state.compartment.is_some() || state.making;
            let waiting = std::mem::take(&mut state.waiting);
            if let Some(compartment) = state.compartment.take() {
                self.by_compartment.remove(compartment.id());
            }
            for slot in state.tabs.drain(..) {
                self.names.remove(&slot.id);
            }
            state.making = false;
            state.current = None;
            state.dialogs.clear();
            state.named = 0;
            state.epoch = epoch;
            if had {
                state.said = Some(why.to_string());
            }
            for opening in waiting {
                self.answer(opening.id, Err(why.to_string()));
            }
            if had {
                self.send_tabs(&thread);
                self.send_state(&thread);
            }
        }
    }

    fn tick(&mut self) {
        let now = Instant::now();
        // The engine.
        if self.link.is_none() {
            if now.duration_since(self.alone_since) > self.limits.orphan {
                self.leaving = Some(format!("there has been no engine for {}", spoken(self.limits.orphan)));
                return;
            }
            if !self.connecting && now >= self.next_try {
                self.connecting = true;
                let addr = self.paths.socket();
                let inner = self.inner.clone();
                tokio::spawn(async move {
                    let _ = match connect(&addr).await {
                        Ok(conn) => inner.send(Inner::Linked(conn)),
                        Err(_) => inner.send(Inner::LinkFailed),
                    };
                });
            }
        }
        // A browser went away by itself.
        let stopped: Vec<(Place, Option<u32>)> = self
            .runs
            .iter()
            .filter_map(|(place, run)| {
                run.browser().filter(|browser| browser.has_stopped()).map(|b| (place.clone(), b.exit_code()))
            })
            .collect();
        for (place, code) in stopped {
            log(format_args!("the browser stopped by itself (exit code {code:?})"));
            self.browser_gone(&place, DIED);
        }
        // A person's hold, when nobody is left to hand it back.
        let hand_back = self.limits.hand_back;
        let mut handed = Vec::new();
        for (thread, state) in self.threads.iter_mut() {
            if let Control::Person { windows, alone_since: Some(since) } = &state.control {
                if windows.is_empty() && now.duration_since(*since) > hand_back {
                    state.control = Control::Ai;
                    state.said = Some(LEFT_ALONE.into());
                    state.apply_sites();
                    handed.push(thread.clone());
                }
            }
        }
        for thread in handed {
            self.send_state(&thread);
        }
        self.refresh(now);
        // Tabs nothing used.
        let unused = self.limits.unused;
        let mut closing: HashMap<Place, Vec<web::TabId>> = HashMap::new();
        let mut told = Vec::new();
        for (thread, state) in self.threads.iter_mut() {
            let mut closed_some = false;
            for slot in state.tabs.iter_mut() {
                if self.streams.contains_key(&(thread.clone(), slot.name.clone())) {
                    slot.used = now;
                } else if now.duration_since(slot.used) > unused {
                    slot.used = now;
                    closing.entry(state.place.clone()).or_default().push(slot.id.clone());
                    closed_some = true;
                }
            }
            if closed_some {
                state.said = Some(format!("Tabs nothing had used for {} were closed.", spoken(unused)));
                told.push(thread.clone());
            }
        }
        for (place, tabs) in closing {
            if let Some(browser) = self.runs.get(&place).and_then(Run::browser) {
                tokio::spawn(async move {
                    for tab in tabs {
                        if let Ok(Ok(tab)) = tokio::time::timeout(INPUT_LIMIT, browser.tab(&tab)).await {
                            let _ = tokio::time::timeout(INPUT_LIMIT, tab.close()).await;
                        }
                    }
                });
            }
        }
        for thread in told {
            self.send_state(&thread);
        }
        // A kept browser none of whose threads has had a tab for a while
        // closes (its sign-ins stay in its folder).
        let idle = self.limits.idle;
        let mut closing_runs = Vec::new();
        for (place, run) in self.runs.iter_mut() {
            if place.is_none() {
                continue;
            }
            let open = self
                .threads
                .values()
                .any(|state| state.place == *place && (!state.tabs.is_empty() || state.making))
                || !run.waiting_start.is_empty()
                || matches!(run.phase, Phase::Starting { .. });
            if open || matches!(run.phase, Phase::Off) {
                run.no_tab_since = now;
            } else if now.duration_since(run.no_tab_since) > idle {
                closing_runs.push(place.clone());
            }
        }
        for place in closing_runs {
            self.close_kept(&place);
        }
        // Nothing open anywhere.
        let open = self.threads.values().any(|state| !state.tabs.is_empty() || state.making)
            || self.busy > 0
            || self
                .runs
                .values()
                .any(|run| matches!(run.phase, Phase::Starting { .. }) || !run.waiting_start.is_empty());
        if open {
            self.no_tab_since = now;
        } else if now.duration_since(self.no_tab_since) > self.limits.idle {
            self.leaving = Some(format!("no tab was open for {}", spoken(self.limits.idle)));
        }
    }

    /// Close a kept browser that nothing uses: on purpose, so that it
    /// writes what it keeps to its folder first.
    fn close_kept(&mut self, place: &Place) {
        let Some(mut run) = self.runs.remove(place) else { return };
        let Phase::On { browser, .. } = std::mem::replace(&mut run.phase, Phase::Off) else { return };
        run.own = None;
        // Its threads' parts of its compartment are of a browser that goes.
        let threads: Vec<String> = self
            .threads
            .iter()
            .filter(|(_, state)| state.place == *place)
            .map(|(thread, _)| thread.clone())
            .collect();
        for thread in threads {
            if let Some(state) = self.threads.get_mut(&thread) {
                state.compartment = None;
                state.epoch = {
                    self.epochs += 1;
                    self.epochs
                };
            }
        }
        log(format_args!(
            "closed the browser of a project's kept sign-ins: nothing used it for {}",
            spoken(self.limits.idle)
        ));
        self.busy += 1;
        // A page opened there meanwhile starts its browser once this one has
        // ended (two cannot have one folder).
        let (closed, closing) = tokio::sync::watch::channel(false);
        self.closing.insert(place.clone(), closing);
        let inner = self.inner.clone();
        let place = place.clone();
        tokio::spawn(async move {
            stop_browser(browser, place.clone()).await;
            let _ = closed.send(true);
            let _ = inner.send(Inner::Then(Box::new(move |helper: &mut Helper| {
                helper.busy -= 1;
                if helper.closing.get(&place).is_some_and(|closing| *closing.borrow()) {
                    helper.closing.remove(&place);
                }
            })));
        });
    }

    /// Read the open tabs' titles and addresses again, once a second while
    /// there are any. The browser says when a tab goes somewhere else, but
    /// not when a page changes its title (found with Edge: the title stayed
    /// the address it had while loading), and windows show the titles.
    fn refresh(&mut self, now: Instant) {
        if self.refreshing || now < self.next_refresh {
            return;
        }
        let browsers: Vec<Arc<web::Browser>> = self
            .runs
            .iter()
            .filter(|(place, _)| {
                self.threads.values().any(|state| state.place == **place && !state.tabs.is_empty())
            })
            .filter_map(|(_, run)| run.browser())
            .collect();
        if browsers.is_empty() {
            return;
        }
        self.refreshing = true;
        self.next_refresh = now + Duration::from_secs(1);
        let inner = self.inner.clone();
        tokio::spawn(async move {
            let mut pages: Vec<(String, String, String)> = Vec::new();
            for browser in browsers {
                let asked = browser.connection().call(None, "Target.getTargets", serde_json::json!({}));
                let answer = tokio::time::timeout(Duration::from_secs(5), asked).await;
                if let Ok(Ok(answer)) = answer {
                    pages.extend(
                        answer["targetInfos"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter(|info| info["type"] == "page")
                            .map(|info| {
                                let text = |key: &str| info[key].as_str().unwrap_or_default().to_string();
                                (text("targetId"), text("url"), text("title"))
                            }),
                    );
                }
            }
            let _ = inner.send(Inner::Then(Box::new(move |helper: &mut Helper| {
                helper.refreshing = false;
                helper.refreshed(pages);
            })));
        });
    }

    fn refreshed(&mut self, pages: Vec<(String, String, String)>) {
        let mut changed = HashSet::new();
        for (id, url, title) in pages {
            let Some((thread, name)) = self.names.get(&web::TabId(id)).cloned() else { continue };
            let Some(slot) = self.threads.get_mut(&thread).and_then(|state| state.slot_mut(&name)) else {
                continue;
            };
            if slot.url != url || slot.title != title {
                (slot.url, slot.title) = (url, title);
                changed.insert(thread);
            }
        }
        for thread in changed {
            self.send_tabs(&thread);
        }
    }

    /// Close the browsers on the way out.
    async fn close(&mut self) {
        log(format_args!("leaving: {}", self.leaving.as_deref().unwrap_or("asked to")));
        for (_, stream) in self.streams.drain() {
            let _ = stream.ctl.send(StreamCtl::Stop);
        }
        self.threads.clear();
        self.by_compartment.clear();
        let mut stopping = Vec::new();
        for (place, mut run) in self.runs.drain() {
            run.own = None;
            if let Phase::On { browser, .. } = std::mem::replace(&mut run.phase, Phase::Off) {
                stopping.push(tokio::spawn(stop_browser(browser, place)));
            }
        }
        // (And those that were closing already: this helper ends after them.)
        for (_, mut closing) in self.closing.drain() {
            stopping.push(tokio::spawn(async move {
                let _ = closing.wait_for(|closed| *closed).await;
            }));
        }
        // A download under way stops, and nothing of it is left behind.
        if let Some(downloading) = self.downloading.take() {
            if let Some(cancel) = &downloading.cancel {
                cancel.store(true, Ordering::Relaxed);
            }
            let mut ended = downloading.ended;
            stopping.push(tokio::spawn(async move {
                let _ = ended.wait_for(|ended| *ended).await;
            }));
        }
        for stop in stopping {
            let _ = stop.await;
        }
        // The last answers reach the engine before the process ends.
        self.link = None;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Ask a browser to close and wait until it has ended by itself: on its way
/// out it writes what it keeps (a kept browser: the sign-ins), and is ended
/// from outside only after [`web::KEPT_CLOSE_LIMIT`] (else
/// [`web::CLOSE_LIMIT`]). A picture stream that still holds the browser
/// meanwhile only finds it closed.
async fn stop_browser(browser: Arc<web::Browser>, place: Place) {
    let began = Instant::now();
    let by_itself = browser.close().await;
    match (&place, by_itself) {
        (Some(_), true) => {
            log(format_args!("a kept browser closed after {:.1} s", began.elapsed().as_secs_f64()))
        }
        (Some(_), false) => log(format_args!(
            "a kept browser had not closed after {}, so it was ended: what it had not written yet is lost",
            spoken(web::KEPT_CLOSE_LIMIT)
        )),
        (None, _) => {}
    }
}

/// Pictures of one tab until told to stop: each one waits for the engine's
/// acknowledgement of the last; another size starts the stream again.
async fn stream_pictures(
    browser: Arc<web::Browser>,
    tab: web::TabId,
    key: Key,
    token: u64,
    mut size: (u32, u32),
    mut control: mpsc::UnboundedReceiver<StreamCtl>,
    inner: mpsc::UnboundedSender<Inner>,
) {
    let ended = |inner: &mpsc::UnboundedSender<Inner>, key: Key| {
        let _ = inner.send(Inner::StreamEnded { key, token });
    };
    let Ok(Ok(tab)) = tokio::time::timeout(INPUT_LIMIT, browser.tab(&tab)).await else {
        return ended(&inner, key);
    };
    drop(browser);
    'stream: loop {
        let most = web::Size { width: size.0, height: size.1 };
        let Ok(Ok(mut stream)) = tokio::time::timeout(INPUT_LIMIT, tab.stream(most)).await else {
            return ended(&inner, key);
        };
        let mut waiting = false;
        loop {
            tokio::select! {
                frame = stream.next(), if !waiting => match frame {
                    Ok(frame) => {
                        waiting = true;
                        if inner.send(Inner::Frame { key: key.clone(), token, frame }).is_err() {
                            return;
                        }
                    }
                    Err(_) => return ended(&inner, key),
                },
                told = control.recv() => match told {
                    Some(StreamCtl::Ack) => {
                        if waiting {
                            stream.ack();
                            waiting = false;
                        }
                    }
                    Some(StreamCtl::Resize(width, height)) => {
                        let _ = tokio::time::timeout(INPUT_LIMIT, stream.stop()).await;
                        size = (width, height);
                        continue 'stream;
                    }
                    Some(StreamCtl::Stop) | None => {
                        let _ = tokio::time::timeout(INPUT_LIMIT, stream.stop()).await;
                        return;
                    }
                },
            }
        }
    }
}

fn keys(modifiers: BrowserModifiers) -> web::Modifiers {
    web::Modifiers { alt: modifiers.alt, ctrl: modifiers.ctrl, meta: modifiers.meta, shift: modifiers.shift }
}

fn load(navigated: web::Navigated) -> BrowserLoad {
    match navigated {
        web::Navigated::Loaded => BrowserLoad::Loaded,
        web::Navigated::TimedOut => BrowserLoad::TimedOut,
        web::Navigated::Failed(text) => BrowserLoad::Failed { text },
        web::Navigated::Stopped => BrowserLoad::Stopped,
    }
}

fn dialog_view(tab: &str, dialog: &web::Dialog) -> BrowserDialog {
    BrowserDialog {
        tab: tab.to_string(),
        kind: dialog.kind.name().to_string(),
        text: dialog.message.clone(),
        default_text: dialog.default_text.clone(),
    }
}

fn action_of(action: BrowserAction) -> web::Action {
    match action {
        BrowserAction::Click { reference, double, button } => web::Action::Click {
            reference,
            double,
            button: match button {
                Some(BrowserButton::Right) => web::Button::Right,
                Some(BrowserButton::Middle) => web::Button::Middle,
                _ => web::Button::Left,
            },
        },
        BrowserAction::Drag { reference, target } => web::Action::Drag { from: reference, to: target },
        BrowserAction::Type { reference, text, append, submit } => {
            web::Action::Type { reference, text, append, submit }
        }
        BrowserAction::Press { keys, reference } => web::Action::Press { keys, reference },
        BrowserAction::Choose { reference, choices } => web::Action::Choose { reference, choices },
        BrowserAction::Check { reference, checked } => web::Action::Check { reference, checked },
        BrowserAction::Hover { reference } => web::Action::Hover { reference },
        BrowserAction::ScrollIntoView { reference } => web::Action::Scroll(web::Scroll::IntoView(reference)),
        BrowserAction::ScrollBy { within, dx, dy } => web::Action::Scroll(web::Scroll::By { within, dx, dy }),
        BrowserAction::ScrollTop { within } => web::Action::Scroll(web::Scroll::Top { within }),
        BrowserAction::ScrollBottom { within } => web::Action::Scroll(web::Scroll::Bottom { within }),
        BrowserAction::Dialog { accept, text } => web::Action::Dialog { accept, text },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_shows_only_where_an_address_goes() {
        assert_eq!(shown("http://127.0.0.1:3000/login?user=sam&token=abc#top"), "http://127.0.0.1:3000");
        assert_eq!(shown("HTTPS://user:pw@Example.test/a/b"), "https://Example.test");
        assert_eq!(shown("https://example.test?q=secret"), "https://example.test");
        assert_eq!(shown("http://localhost:5173"), "http://localhost:5173");
        assert_eq!(shown("about:blank"), "about");
        assert_eq!(shown("http://a.test\\@b.test/x"), "http://a.test");
    }

    #[test]
    fn limits_are_said_as_a_person_says_them() {
        assert_eq!(spoken(UNUSED), "2 hours");
        assert_eq!(spoken(IDLE), "10 minutes");
        assert_eq!(spoken(Duration::from_secs(1)), "1 second");
        assert_eq!(spoken(Duration::from_secs(90)), "90 seconds");
    }

    #[test]
    fn a_person_holds_the_browser_from_any_of_their_windows() {
        let mut state = ThreadBrowser::new(1);
        assert_eq!(state.sites_now(), web::Sites::none());
        state.sites = web::Sites::only(["docs.test"]);
        assert_eq!(state.sites_now(), web::Sites::only(["docs.test"]));
        state.control = Control::person(4);
        assert_eq!(state.control.holder(), BrowserHolder::Person);
        // While a person has it, any site; the rule is kept for after.
        assert_eq!(state.sites_now(), web::Sites::Any);
        state.control = Control::Ai;
        assert_eq!(state.sites_now(), web::Sites::only(["docs.test"]));
    }

    #[test]
    fn the_ais_actions_are_its_tools_one_to_one() {
        assert_eq!(
            action_of(BrowserAction::ScrollBy { within: Some("e3".into()), dx: 0.0, dy: 200.0 }),
            web::Action::Scroll(web::Scroll::By { within: Some("e3".into()), dx: 0.0, dy: 200.0 })
        );
        assert_eq!(
            action_of(BrowserAction::Type {
                reference: "e1".into(),
                text: "hi".into(),
                append: true,
                submit: false
            }),
            web::Action::Type { reference: "e1".into(), text: "hi".into(), append: true, submit: false }
        );
        assert_eq!(
            action_of(BrowserAction::Click {
                reference: "e2".into(),
                double: false,
                button: Some(BrowserButton::Right),
            }),
            web::Action::Click { reference: "e2".into(), double: false, button: web::Button::Right }
        );
        assert_eq!(
            action_of(BrowserAction::Drag { reference: "e4".into(), target: "e5".into() }),
            web::Action::Drag { from: "e4".into(), to: "e5".into() }
        );
        assert_eq!(
            load(web::Navigated::Failed("net::X".into())),
            BrowserLoad::Failed { text: "net::X".into() }
        );
    }
}
