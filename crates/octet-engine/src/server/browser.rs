//! A thread's browser: the engine's part.
//!
//! One small program per Octet home owns the browser (`octet __browser`,
//! the "helper", started here when a browser is first needed). Like a
//! terminal's host it finds the engine itself and finds the next one when
//! this one goes, so open tabs carry on through an update. The helper
//! decides who may do what (the AI, or the person who took over); the
//! engine only relays, and keeps:
//! - what was asked while the helper was not there yet (sent when it comes,
//!   or answered with a sentence when it does not);
//! - each thread's last tabs and state, so that listing needs no round trip;
//! - who follows which tab, and the pictures: each follower is sent the next
//!   picture only once it has acknowledged the last, and a follower that is
//!   behind is sent the newest when it is ready, never a backlog (at most
//!   one picture waits per follower). The helper's stream of a tab goes at
//!   the pace of its quickest follower and is never larger than its largest
//!   follower needs; with no follower it stops.
//!
//! Open tabs are not a reason for the engine to stay up (unlike terminals).

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use chrono::Utc;
use octet_core::proc;
use octet_core::proto::{
    BrowserAnswer, BrowserCall, BrowserCommand, BrowserGo, BrowserInput, BrowserMessage, BrowserOp,
    BrowserSites, BrowserState, BrowserTab, BrowserWho, EngineFrame, LocalServer, Notification, Request,
    Response,
};

use super::{push, Engine, Reply, Tx};

/// A helper that has not connected after this long did not start. (Tests:
/// `OCTET_BROWSER_START_SECS`, in debug builds only.)
const START_LIMIT: Duration = Duration::from_secs(20);
/// The helper's log is begun anew when it is larger than this when the
/// helper is started.
const LOG_MOST: u64 = 1024 * 1024;
/// The largest picture a window may ask for, each way.
const PICTURE_MOST: u32 = 4096;

const NOT_STARTED: &str = "The browser's helper did not start. Details are in the logs folder.";
pub(super) const HELPER_GONE: &str = "The browser's helper stopped before it answered. Try again.";
const STOPPING: &str = "Octet is being stopped.";
/// Said in a thread's state when the helper went with tabs of it open.
const HELPER_STOPPED: &str =
    "The browser's helper stopped, so this thread's tabs closed. Opening a page starts it again.";
const TAB_CLOSED: &str = "That tab is closed.";

/// What is done with an answer of the helper.
type Then = Box<dyn FnOnce(&mut Engine, Result<BrowserAnswer>) + Send>;

#[derive(Default)]
pub(super) struct Browsers {
    /// The helper's connection, once it has one.
    helper: Option<(u64, Tx)>,
    /// Since when a helper is waited for (one this engine started).
    waiting_since: Option<Instant>,
    /// Commands waiting for the helper to connect.
    queue: Vec<BrowserCommand>,
    next_id: u64,
    /// Who waits for the answer to a command, by its number.
    pending: HashMap<u64, Then>,
    /// Each thread's tabs and the AI's current tab, as last told.
    tabs: HashMap<String, (Vec<BrowserTab>, Option<String>)>,
    /// Each thread's browser state, as last told.
    states: HashMap<String, BrowserState>,
    /// Who follows which tab: (thread, tab).
    follows: HashMap<(String, String), Follow>,
    /// The windows that asked the helper for something (for the rule that
    /// hands the browser back when the person's windows have gone).
    windows: HashSet<u64>,
    /// Each thread's sites rule (`browser_sites`), given again to a helper
    /// that connects.
    sites: HashMap<String, BrowserSites>,
    /// What the AI's browser tools keep (see `browser_tools`).
    pub(super) tools: super::browser_tools::Tools,
    /// The last look at each thread's servers, kept a moment when a look
    /// costs much (see `browser_servers`).
    servers: HashMap<String, Looked>,
    /// *Keep me signed in here*, per thread, as read from its folder.
    kept: HashMap<String, bool>,
    /// The download of the browser (see `browser_download`).
    pub(super) download: super::browser_download::Download,
}

/// One look at a thread's servers.
struct Looked {
    at: Instant,
    cost: Duration,
    servers: Vec<LocalServer>,
}

/// A look at a thread's servers that took longer than this is kept for
/// [`LOOK_KEPT`] and given to who asks meanwhile.
const LOOK_COSTLY: Duration = Duration::from_millis(100);
const LOOK_KEPT: Duration = Duration::from_secs(1);

/// The file in a thread's folder that says *Keep me signed in here* is on.
const KEPT_FILE: &str = "browser-signed-in.json";

/// The folder-safe name of a project (its folder, as this computer writes
/// it), for the sign-ins kept for it: never the folder's own name or path.
pub(super) fn project_key(dir: &std::path::Path) -> String {
    let dir = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
    let mut text = dir.to_string_lossy().into_owned();
    if cfg!(windows) {
        text = text.replace('/', "\\").to_lowercase();
    }
    while text.len() > 1 && (text.ends_with('\\') || text.ends_with('/')) {
        text.pop();
    }
    let hash = octet_core::shared::hash(&serde_json::Value::String(text));
    hash[..24].to_string()
}

/// The followers of one tab.
#[derive(Default)]
struct Follow {
    followers: HashMap<u64, Follower>,
    /// The size of the pictures asked of the helper, while they are.
    asked: Option<(u32, u32)>,
    /// The newest picture of the helper's: its number and its notification.
    last: Option<(u64, String)>,
    /// The newest picture the helper was told was taken.
    acked: Option<u64>,
}

struct Follower {
    width: u32,
    height: u32,
    /// The picture it was sent and has not acknowledged yet.
    sent: Option<u64>,
    /// The newest picture that came meanwhile (only one ever waits).
    held: Option<(u64, String)>,
}

/// Delete a folder with what is in it; one that is not there is fine.
fn remove_folder(folder: &std::path::Path) -> Result<()> {
    match std::fs::remove_dir_all(folder) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => {
            eprintln!("[{}] could not delete {}: {err}", Utc::now(), folder.display());
            Err(anyhow!("Octet could not delete what was kept. Details are in the logs folder."))
        }
    }
}

/// A setting of debug builds, for the tests; nothing in a release build.
fn debug_var(name: &str) -> Option<String> {
    if cfg!(debug_assertions) {
        std::env::var(name).ok().filter(|value| !value.is_empty())
    } else {
        None
    }
}

fn start_limit() -> Duration {
    debug_var("OCTET_BROWSER_START_SECS")
        .and_then(|secs| secs.parse().ok())
        .map(Duration::from_secs)
        .unwrap_or(START_LIMIT)
}

/// Whether `thread` is a synthetic local preview key (`fwd:<id>`) used to
/// view a remote Connect machine's forwarded dev server in this computer's own
/// browser pane without requiring a local thread record.
fn is_forwarded_browser(thread: &str) -> bool {
    thread.starts_with("fwd:") && thread.len() > 4 && thread.len() <= 128
}

impl Engine {
    /// Ask the thread's browser for something, on behalf of a person at a
    /// window or of the AI, and carry on with the answer in `then` (on the
    /// engine's loop). The helper is started when it is not running; what
    /// is asked meanwhile waits for it. The AI's tools (T4) come in here.
    pub(super) fn browser_call(
        &mut self,
        thread: &str,
        who: BrowserWho,
        call: BrowserCall,
        then: impl FnOnce(&mut Engine, Result<BrowserAnswer>) + Send + 'static,
    ) {
        let refused = if is_forwarded_browser(thread) {
            if self.quitting.is_some() || self.stopping {
                Some(anyhow!(STOPPING))
            } else {
                None
            }
        } else {
            match self.thread(thread) {
                Err(err) => Some(err),
                Ok(_) if self.quitting.is_some() || self.stopping => Some(anyhow!(STOPPING)),
                Ok(snapshot) if snapshot.meta.archived => {
                    Some(anyhow!("This thread is archived. Take it out of the archive to use its browser."))
                }
                Ok(_) => None,
            }
        };
        if let Some(err) = refused {
            return then(self, Err(err));
        }
        if let BrowserWho::Person { conn } = who {
            self.browser.windows.insert(conn);
        }
        let op = BrowserOp::Call { thread: thread.to_string(), who, call };
        self.browser_send(op, Some(Box::new(then)), true);
    }

    /// Which sites the thread's pages may go to while the AI has its
    /// browser. Kept here as well, and given again to a helper that
    /// connects later. (The AI's tools set it: `browser_gate`.)
    pub(super) fn browser_sites(&mut self, thread: &str, sites: BrowserSites) {
        self.browser.sites.insert(thread.to_string(), sites.clone());
        if self.browser.helper.is_some() {
            self.browser_send(BrowserOp::Sites { thread: thread.to_string(), sites }, None, false);
        }
    }

    /// Send a command to the helper (or keep it until it connects, starting
    /// it when `start` and none is on its way).
    fn browser_send(&mut self, op: BrowserOp, then: Option<Then>, start: bool) {
        self.browser_send_numbered(op, then, start);
    }

    /// As [`Engine::browser_send`], and the command's number.
    pub(super) fn browser_send_numbered(&mut self, op: BrowserOp, then: Option<Then>, start: bool) -> u64 {
        self.browser.next_id += 1;
        let command = BrowserCommand { id: self.browser.next_id, op };
        if let Some(then) = then {
            self.browser.pending.insert(command.id, then);
        }
        let id = command.id;
        match &self.browser.helper {
            Some((_, tx)) => push(tx, &command),
            None => {
                self.browser.queue.push(command);
                if start {
                    self.browser_start();
                }
            }
        }
        id
    }

    /// Take back a command that still waits for the helper to connect:
    /// `false` when it was sent already. Nobody is answered.
    pub(super) fn browser_unsend(&mut self, id: u64) -> bool {
        let Some(at) = self.browser.queue.iter().position(|command| command.id == id) else { return false };
        self.browser.queue.remove(at);
        self.browser.pending.remove(&id);
        true
    }

    /// Start the helper, unless one is waited for already.
    fn browser_start(&mut self) {
        if self.browser.waiting_since.is_some() {
            return;
        }
        self.browser.waiting_since = Some(Instant::now());
        // Tests stand in for the helper themselves (debug builds only).
        if debug_var("OCTET_BROWSER_NO_START").is_some() {
            return;
        }
        let exe = proc::current_binary(&self.paths);
        let log = self.paths.logs_dir().join("browser.log");
        if std::fs::metadata(&log).is_ok_and(|meta| meta.len() > LOG_MOST) {
            let _ = std::fs::rename(&log, log.with_extension("log.old"));
        }
        let home = self.paths.root().to_string_lossy().into_owned();
        if let Err(err) = proc::spawn_detached(&exe, &["__browser"], &[("OCTET_HOME", &home)], &log) {
            eprintln!("[{}] could not start the browser's helper ({}): {err}", Utc::now(), exe.display());
            self.browser.waiting_since = None;
            self.browser_fail_queue(NOT_STARTED);
        }
    }

    /// Answer everything that waits for the helper with this sentence.
    fn browser_fail_queue(&mut self, why: &str) {
        for command in std::mem::take(&mut self.browser.queue) {
            if let Some(then) = self.browser.pending.remove(&command.id) {
                then(self, Err(anyhow!("{why}")));
            }
        }
    }

    /// Give up on a helper that never connected.
    pub(super) fn check_browser(&mut self, now: Instant) {
        let late = self.browser.waiting_since.is_some_and(|since| now.duration_since(since) > start_limit());
        if late && self.browser.helper.is_none() {
            self.browser.waiting_since = None;
            self.browser_fail_queue(NOT_STARTED);
        }
    }

    pub(super) fn on_browser_connected(&mut self, conn: u64, tx: Tx) {
        // One helper per home: a second one is told to leave. So is one
        // that comes while Octet is being stopped.
        if self.browser.helper.is_some() || self.quitting.is_some() {
            push(&tx, &BrowserCommand { id: 0, op: BrowserOp::Quit {} });
            return;
        }
        self.browser.helper = Some((conn, tx.clone()));
        self.browser.waiting_since = None;
        // The sites rules this engine knows come first, then what waited.
        for (thread, sites) in self.browser.sites.clone() {
            self.browser.next_id += 1;
            push(&tx, &BrowserCommand { id: self.browser.next_id, op: BrowserOp::Sites { thread, sites } });
        }
        // So do the threads whose pages open where their sign-ins are kept.
        let threads: Vec<String> = self.threads.keys().cloned().collect();
        for thread in threads {
            if let Some(project) = self.browser_place(&thread) {
                self.browser.next_id += 1;
                let op = BrowserOp::Place { thread, kept: Some(project) };
                push(&tx, &BrowserCommand { id: self.browser.next_id, op });
            }
        }
        for command in std::mem::take(&mut self.browser.queue) {
            push(&tx, &command);
        }
    }

    fn is_helper(&self, conn: u64) -> bool {
        self.browser.helper.as_ref().is_some_and(|(helper, _)| *helper == conn)
    }

    pub(super) fn on_browser_message(&mut self, conn: u64, message: BrowserMessage) {
        if !self.is_helper(conn) {
            return;
        }
        match message {
            BrowserMessage::Answer { id, ok, err } => {
                let Some(then) = self.browser.pending.remove(&id) else { return };
                let result = match (ok, err) {
                    (Some(answer), _) => Ok(answer),
                    (None, err) => Err(anyhow!("{}", err.unwrap_or_else(|| HELPER_GONE.to_string()))),
                };
                then(self, result);
            }
            BrowserMessage::Tabs { thread, tabs, current } => {
                if !self.browser_thread_here(&thread, !tabs.is_empty()) {
                    return;
                }
                // Followers of a tab that went follow nothing any more.
                self.browser
                    .follows
                    .retain(|(of, tab), _| *of != thread || tabs.iter().any(|t| t.id == *tab));
                self.broadcast(&Notification::BrowserTabs {
                    thread: thread.clone(),
                    tabs: tabs.clone(),
                    current: current.clone(),
                });
                self.browser.tabs.insert(thread, (tabs, current));
            }
            BrowserMessage::State(mut state) => {
                if !self.browser_thread_here(&state.thread, false) {
                    return;
                }
                self.browser_dress(&mut state);
                self.broadcast(&Notification::BrowserState(state.clone()));
                self.browser.states.insert(state.thread.clone(), state);
            }
            BrowserMessage::Frame { thread, tab, seq, width, height, sharp, jpeg } => {
                self.on_browser_frame(thread, tab, seq, width, height, sharp, jpeg)
            }
            BrowserMessage::Install(progress) => self.on_browser_install(progress),
        }
    }

    /// Whether the helper's word about a thread is kept: not for a thread
    /// that is archived or not here any more (the helper is told so, when
    /// it has something open for it).
    fn browser_thread_here(&mut self, thread: &str, open: bool) -> bool {
        let gone = match self.threads.get(thread) {
            None => Some(true),
            Some(snapshot) if snapshot.meta.archived => Some(false),
            Some(_) => None,
        };
        let Some(deleted) = gone else { return true };
        if deleted {
            self.browser_thread_deleted(thread);
            self.browser.kept.remove(thread);
            self.browser.servers.remove(thread);
            // Its project may have gone with it.
            self.browser_kept_sweep();
        }
        if open {
            self.browser_send(BrowserOp::ThreadGone { thread: thread.to_string(), deleted }, None, false);
        }
        false
    }

    pub(super) fn on_browser_gone(&mut self, conn: u64) {
        if !self.is_helper(conn) {
            return;
        }
        self.browser.helper = None;
        self.browser.tools.helper_gone();
        // Nothing it held is open any more: what the windows were shown goes,
        // and they are shown what the next helper starts every thread with
        // (the AI has it, the usual size). Where tabs were open, with why
        // they closed, unless Octet is being stopped.
        let tabs = std::mem::take(&mut self.browser.tabs);
        let states = std::mem::take(&mut self.browser.states);
        self.browser.follows.clear();
        self.browser.windows.clear();
        let stopping = self.quitting.is_some() || self.stopping;
        let mut threads: Vec<&String> = tabs.keys().chain(states.keys()).collect();
        threads.sort();
        threads.dedup();
        for thread in threads {
            let had_tabs = tabs.get(thread).is_some_and(|(open, _)| !open.is_empty());
            if tabs.contains_key(thread) {
                let notification =
                    Notification::BrowserTabs { thread: thread.clone(), tabs: Vec::new(), current: None };
                self.broadcast(&notification);
            }
            let mut fresh = BrowserState::new(thread);
            if had_tabs && !stopping {
                fresh.said = Some(HELPER_STOPPED.to_string());
                self.browser.states.insert(thread.clone(), fresh.clone());
            }
            self.browser_dress(&mut fresh);
            self.broadcast(&Notification::BrowserState(fresh));
        }
        let sent: Vec<u64> = self.browser.pending.keys().copied().collect();
        let queued: HashSet<u64> = self.browser.queue.iter().map(|command| command.id).collect();
        for id in sent.into_iter().filter(|id| !queued.contains(id)) {
            if let Some(then) = self.browser.pending.remove(&id) {
                then(self, Err(anyhow!(HELPER_GONE)));
            }
        }
        // What came meanwhile goes to the next one.
        if !self.browser.queue.is_empty() && self.quitting.is_none() {
            self.browser_start();
        }
    }

    /// A thread was archived: its tabs go (its downloads stay).
    pub(super) fn browser_thread_archived(&mut self, thread: &str) {
        if self.browser.helper.is_some() || self.browser.waiting_since.is_some() {
            self.browser_send(
                BrowserOp::ThreadGone { thread: thread.to_string(), deleted: false },
                None,
                false,
            );
        }
        self.browser.follows.retain(|(of, _), _| of != thread);
        let had_tabs = self.browser.tabs.remove(thread).is_some();
        if had_tabs {
            self.broadcast(&Notification::BrowserTabs {
                thread: thread.to_string(),
                tabs: Vec::new(),
                current: None,
            });
        }
        // What the windows were shown of its state goes too: they are shown
        // the state a thread's browser starts with (what listing answers).
        if self.browser.states.remove(thread).is_some() || had_tabs {
            let mut fresh = BrowserState::new(thread);
            self.browser_dress(&mut fresh);
            self.broadcast(&Notification::BrowserState(fresh));
        }
    }

    /// A thread was deleted: its browser closes, and everything kept of it
    /// goes (its downloads too: by the helper, or with its files when no
    /// helper runs). The windows are told nothing more of it.
    pub(super) fn browser_thread_removed(&mut self, thread: &str) {
        if self.browser.helper.is_some() || self.browser.waiting_since.is_some() {
            self.browser_send(
                BrowserOp::ThreadGone { thread: thread.to_string(), deleted: true },
                None,
                false,
            );
        }
        self.browser.follows.retain(|(of, _), _| of != thread);
        self.browser.tabs.remove(thread);
        self.browser.states.remove(thread);
        self.browser.sites.remove(thread);
        self.browser.servers.remove(thread);
        self.browser.kept.remove(thread);
        self.browser_thread_deleted(thread);
        // Its project may have gone with it.
        self.browser_kept_sweep();
    }

    /// A window went away: it follows nothing any more, and the helper
    /// knows (for the rule that hands the browser back).
    pub(super) fn browser_window_gone(&mut self, conn: u64) {
        let followed: Vec<(String, String)> = self
            .browser
            .follows
            .iter()
            .filter(|(_, follow)| follow.followers.contains_key(&conn))
            .map(|(key, _)| key.clone())
            .collect();
        for (thread, tab) in followed {
            if let Some(follow) = self.browser.follows.get_mut(&(thread.clone(), tab.clone())) {
                follow.followers.remove(&conn);
            }
            self.browser_restream(&thread, &tab);
        }
        if self.browser.windows.remove(&conn) && self.browser.helper.is_some() {
            self.browser_send(BrowserOp::WindowGone { conn }, None, false);
        }
    }

    /// Octet is being stopped: the helper closes the browser and leaves.
    pub(super) fn browser_quit(&mut self) {
        if let Some((_, tx)) = &self.browser.helper {
            self.browser.next_id += 1;
            push(tx, &BrowserCommand { id: self.browser.next_id, op: BrowserOp::Quit {} });
        }
        self.browser_fail_queue(STOPPING);
    }

    /// Whether the helper is still connected (Octet waits for it to leave
    /// when it is being stopped).
    pub(super) fn has_browser_helper(&self) -> bool {
        self.browser.helper.is_some()
    }

    // ─────────────────── servers, and the sign-ins kept ───────────────────

    /// `Request::BrowserServers`: read from the system now, off the loop.
    /// A look that cost more than [`LOOK_COSTLY`] is given again for
    /// [`LOOK_KEPT`] to who asks meanwhile (several windows ask every few
    /// seconds while they show the list).
    fn browser_servers(&mut self, reply: Reply, thread: String) -> Result<Option<Response>> {
        self.thread(&thread)?;
        if let Some(looked) = self.browser.servers.get(&thread) {
            if looked.cost > LOOK_COSTLY && looked.at.elapsed() < LOOK_KEPT {
                return Ok(Some(Response::BrowserServers { thread, servers: looked.servers.clone() }));
            }
        }
        let (paths, of) = (self.paths.clone(), thread.clone());
        self.later(
            reply,
            move || {
                let began = Instant::now();
                let servers = crate::programs::servers(&paths, &of);
                Ok((servers, began.elapsed()))
            },
            move |engine, produced| {
                let (servers, cost) = produced?;
                let looked = Looked { at: Instant::now(), cost, servers: servers.clone() };
                engine.browser.servers.insert(thread.clone(), looked);
                Ok(Response::BrowserServers { thread, servers })
            },
        );
        Ok(None)
    }

    /// Whether *Keep me signed in here* is on for a thread (read from its
    /// folder the first time).
    pub(super) fn browser_kept(&mut self, thread: &str) -> bool {
        if is_forwarded_browser(thread) {
            return false;
        }
        if let Some(kept) = self.browser.kept.get(thread) {
            return *kept;
        }
        let file = self.paths.thread_dir(thread).join(KEPT_FILE);
        let kept = std::fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .is_some_and(|value| value["keep"] == true);
        self.browser.kept.insert(thread.to_string(), kept);
        kept
    }

    /// The project a thread's sign-ins are kept for, while it keeps them.
    fn browser_place(&mut self, thread: &str) -> Option<String> {
        if !self.browser_kept(thread) {
            return None;
        }
        self.threads.get(thread).map(|snapshot| project_key(&snapshot.meta.project_dir))
    }

    fn kept_folder(&self, project: &str) -> std::path::PathBuf {
        self.paths.root().join("browser").join("kept").join(project)
    }

    /// What only the engine knows of a thread's browser state: whether its
    /// sign-ins are kept, and whether any are kept for its project.
    pub(super) fn browser_dress(&mut self, state: &mut BrowserState) {
        state.kept = self.browser_kept(&state.thread);
        state.kept_any = self
            .threads
            .get(&state.thread)
            .map(|snapshot| project_key(&snapshot.meta.project_dir))
            .is_some_and(|project| self.kept_folder(&project).is_dir());
    }

    /// Show every window the state of these threads again (what is kept
    /// changed).
    fn browser_redress(&mut self, threads: Vec<String>) {
        for thread in threads {
            let mut state =
                self.browser.states.get(&thread).cloned().unwrap_or_else(|| BrowserState::new(&thread));
            self.browser_dress(&mut state);
            if self.browser.states.contains_key(&thread) {
                self.browser.states.insert(thread.clone(), state.clone());
            }
            self.broadcast(&Notification::BrowserState(state));
        }
    }

    /// The threads of a project (archived ones too).
    fn project_threads(&self, project: &str) -> Vec<String> {
        let mut threads: Vec<String> = self
            .threads
            .values()
            .filter(|snapshot| project_key(&snapshot.meta.project_dir) == project)
            .map(|snapshot| snapshot.meta.id.clone())
            .collect();
        threads.sort();
        threads
    }

    /// `Request::BrowserKeep`: kept with the thread; its open tabs move.
    fn browser_keep(&mut self, reply: Reply, thread: String, keep: bool) -> Result<Option<Response>> {
        let snapshot = self.thread(&thread)?;
        if snapshot.meta.archived {
            bail!("This thread is archived. Take it out of the archive to use its browser.");
        }
        let file = self.paths.thread_dir(&thread).join(KEPT_FILE);
        if keep {
            if let Some(dir) = file.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(&file, serde_json::to_vec(&serde_json::json!({ "keep": true }))?)?;
        } else {
            match std::fs::remove_file(&file) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(err.into()),
            }
        }
        self.browser.kept.insert(thread.clone(), keep);
        let place = self.browser_place(&thread);
        // A helper that is not there takes the place when it comes.
        if self.browser.helper.is_none() {
            self.browser_redress(vec![thread]);
            return Ok(Some(Response::Ok));
        }
        let op = BrowserOp::Place { thread: thread.clone(), kept: place };
        let then = move |engine: &mut Engine, result: Result<BrowserAnswer>| {
            engine.browser_redress(vec![thread]);
            engine.answer(reply, result.map(|_| Response::Ok));
        };
        self.browser_send(op, Some(Box::new(then)), false);
        Ok(None)
    }

    /// `Request::BrowserForget`: the sign-ins kept for the thread's project
    /// go: its browser closes and its folder is deleted.
    fn browser_forget(&mut self, reply: Reply, thread: String) -> Result<Option<Response>> {
        let project = project_key(&self.thread(&thread)?.meta.project_dir);
        self.browser_forget_project(project, Some(reply));
        Ok(None)
    }

    /// Forget what is kept for a project (and answer `reply` once it is).
    fn browser_forget_project(&mut self, project: String, reply: Option<Reply>) {
        let threads = self.project_threads(&project);
        let finish = move |engine: &mut Engine, result: Result<()>| {
            engine.browser_redress(threads);
            if let Some(reply) = reply {
                engine.answer(reply, result.map(|()| Response::Ok));
            }
        };
        if self.browser.helper.is_some() {
            let op = BrowserOp::Forget { project };
            let then =
                move |engine: &mut Engine, result: Result<BrowserAnswer>| finish(engine, result.map(|_| ()));
            self.browser_send(op, Some(Box::new(then)), false);
            return;
        }
        // No helper: no browser of it runs; its folder is deleted here.
        let folder = self.kept_folder(&project);
        let downloads = self.paths.root().join("browser").join("downloads").join("kept").join(&project);
        self.off_loop(
            move || {
                remove_folder(&folder)?;
                let _ = remove_folder(&downloads);
                Ok(())
            },
            finish,
        );
    }

    /// The sign-ins kept for projects no thread is of any more are
    /// forgotten (a project goes with its last thread).
    pub(super) fn browser_kept_sweep(&mut self) {
        let Ok(entries) = std::fs::read_dir(self.paths.root().join("browser").join("kept")) else { return };
        let known: HashSet<String> =
            self.threads.values().map(|snapshot| project_key(&snapshot.meta.project_dir)).collect();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.path().is_dir() && !known.contains(&name) {
                eprintln!("[{}] the sign-ins kept for a project that is gone are forgotten", Utc::now());
                self.browser_forget_project(name, None);
            }
        }
    }

    // ───────────────────────── windows ─────────────────────────

    /// A window's request for a thread's browser. `None`: answered later.
    pub(super) fn browser_request(&mut self, reply: Reply, request: Request) -> Result<Option<Response>> {
        let person = BrowserWho::Person { conn: reply.conn };
        let ok = move |engine: &mut Engine, result: Result<BrowserAnswer>| {
            engine.answer(reply, result.map(|_| Response::Ok));
        };
        match request {
            Request::BrowserTabs { thread } => {
                if !is_forwarded_browser(&thread) {
                    self.thread(&thread)?;
                }
                let (tabs, current) = self.browser.tabs.get(&thread).cloned().unwrap_or_default();
                let mut state =
                    self.browser.states.get(&thread).cloned().unwrap_or_else(|| BrowserState::new(&thread));
                self.browser_dress(&mut state);
                Ok(Some(Response::BrowserTabs { thread, tabs, current, state }))
            }
            Request::BrowserServers { thread } => self.browser_servers(reply, thread),
            Request::BrowserKeep { thread, keep } => self.browser_keep(reply, thread, keep),
            Request::BrowserForget { thread } => self.browser_forget(reply, thread),
            Request::BrowserStatus {} => {
                self.browser_status(reply);
                Ok(None)
            }
            Request::BrowserInstall {} => self.browser_install(reply),
            Request::BrowserInstallCancel {} => self.browser_install_cancel(),
            Request::BrowserRemove {} => self.browser_remove(reply),
            Request::BrowserOpen { thread, address, port } => {
                let address = match (port, address) {
                    (Some(port), _) => format!("http://localhost:{port}/"),
                    (None, Some(address)) => address,
                    (None, None) => bail!("No address was given."),
                };
                self.browser_call(&thread, person, BrowserCall::Open { address }, move |engine, result| {
                    let response = result.and_then(|answer| match answer {
                        BrowserAnswer::Opened { tab, load } => {
                            Ok(Response::BrowserTab { tab, load: Some(load) })
                        }
                        other => Err(anyhow!("The browser's helper answered something else: {other:?}")),
                    });
                    engine.answer(reply, response);
                });
                Ok(None)
            }
            Request::BrowserAttach { thread, tab, width, height } => {
                self.browser_attach(reply.conn, thread, tab, width, height).map(Some)
            }
            Request::BrowserDetach { thread, tab } => {
                if let Some(follow) = self.browser.follows.get_mut(&(thread.clone(), tab.clone())) {
                    follow.followers.remove(&reply.conn);
                }
                self.browser_restream(&thread, &tab);
                Ok(Some(Response::Ok))
            }
            Request::BrowserAck { thread, tab, seq } => {
                self.browser_ack(reply.conn, &thread, &tab, seq);
                Ok(Some(Response::Ok))
            }
            Request::BrowserInput { thread, tab, input } => {
                let input = clamp_input(input);
                self.browser_call(&thread, person, BrowserCall::Input { tab, input }, ok);
                Ok(None)
            }
            Request::BrowserControl { thread, take } => {
                self.browser_call(&thread, person, BrowserCall::Control { take }, ok);
                Ok(None)
            }
            // Stopping is answered with the tab as it then is.
            Request::BrowserGo { thread, tab, go: go @ BrowserGo::Stop {} } => {
                self.browser_call(
                    &thread,
                    person,
                    BrowserCall::Go { tab: Some(tab), go },
                    move |engine, result| {
                        let response = result.and_then(|answer| match answer {
                            BrowserAnswer::Tab { tab } => Ok(Response::BrowserTab { tab, load: None }),
                            other => Err(anyhow!("The browser's helper answered something else: {other:?}")),
                        });
                        engine.answer(reply, response);
                    },
                );
                Ok(None)
            }
            Request::BrowserGo { thread, tab, go } => {
                self.browser_call(&thread, person, BrowserCall::Go { tab: Some(tab), go }, ok);
                Ok(None)
            }
            Request::BrowserClose { thread, tab } => {
                self.browser_call(&thread, person, BrowserCall::Close { tab: Some(tab) }, ok);
                Ok(None)
            }
            Request::BrowserSet { thread, width, height, dark, mobile, zoom } => {
                let zoom = zoom.map(octet_core::proto::browser_zoom);
                self.browser_call(
                    &thread,
                    person,
                    BrowserCall::Set { width, height, dark, mobile, zoom },
                    ok,
                );
                Ok(None)
            }
            Request::BrowserFind { thread, tab, text, forward, fresh } => {
                let call = BrowserCall::Find { tab: Some(tab), text, forward, fresh };
                self.browser_call(&thread, person, call, move |engine, result| {
                    let response = result.and_then(|answer| match answer {
                        BrowserAnswer::Found { matches, current } => {
                            Ok(Response::BrowserFound { matches, current })
                        }
                        other => Err(anyhow!("The browser's helper answered something else: {other:?}")),
                    });
                    engine.answer(reply, response);
                });
                Ok(None)
            }
            Request::BrowserFindStop { thread, tab } => {
                self.browser_call(&thread, person, BrowserCall::FindStop { tab: Some(tab) }, ok);
                Ok(None)
            }
            Request::BrowserShot { thread, tab } => {
                self.browser_call(
                    &thread,
                    person,
                    BrowserCall::Shot { tab: Some(tab) },
                    move |engine, result| {
                        let response = result.and_then(|answer| match answer {
                            BrowserAnswer::Shot { png } => Ok(Response::BrowserShot { png }),
                            other => Err(anyhow!("The browser's helper answered something else: {other:?}")),
                        });
                        engine.answer(reply, response);
                    },
                );
                Ok(None)
            }
            Request::BrowserDialog { thread, tab, accept, text } => {
                self.browser_call(&thread, person, BrowserCall::Dialog { tab: Some(tab), accept, text }, ok);
                Ok(None)
            }
            _ => bail!("That is not a request for a thread's browser."),
        }
    }

    fn browser_attach(
        &mut self,
        conn: u64,
        thread: String,
        tab: String,
        width: u32,
        height: u32,
    ) -> Result<Response> {
        if !is_forwarded_browser(&thread) {
            self.thread(&thread)?;
        }
        let known = self
            .browser
            .tabs
            .get(&thread)
            .and_then(|(tabs, _)| tabs.iter().find(|known| known.id == tab))
            .cloned()
            .ok_or_else(|| anyhow!(TAB_CLOSED))?;
        let (width, height) = (width.clamp(1, PICTURE_MOST), height.clamp(1, PICTURE_MOST));
        let follow = self.browser.follows.entry((thread.clone(), tab.clone())).or_default();
        let follower =
            follow.followers.entry(conn).or_insert(Follower { width, height, sent: None, held: None });
        (follower.width, follower.height) = (width, height);
        // A window that starts following is shown the newest picture at once.
        let first = match (&follower.sent, &follow.last) {
            (None, Some((seq, line))) => {
                follower.sent = Some(*seq);
                Some(line.clone())
            }
            _ => None,
        };
        self.browser_restream(&thread, &tab);
        // The picture goes right after the answer, which is sent when this
        // returns: the engine's loop takes it up next.
        if let Some(line) = first {
            let _ = self.inbox.send(super::Msg::Then(Box::new(move |engine: &mut Engine| {
                if let Some(ui) = engine.uis.get(&conn) {
                    let _ = ui.tx.send(line);
                }
            })));
        }
        Ok(Response::BrowserTab { tab: known, load: None })
    }

    /// Ask the helper for pictures of a tab at the size its followers need
    /// now, or for none when nobody follows it.
    fn browser_restream(&mut self, thread: &str, tab: &str) {
        let key = (thread.to_string(), tab.to_string());
        let Some(follow) = self.browser.follows.get_mut(&key) else { return };
        let wanted = follow.followers.values().fold(None, |most: Option<(u32, u32)>, follower| {
            Some(most.map_or((follower.width, follower.height), |(w, h)| {
                (w.max(follower.width), h.max(follower.height))
            }))
        });
        if wanted == follow.asked {
            if wanted.is_none() {
                self.browser.follows.remove(&key);
            }
            return;
        }
        follow.asked = wanted;
        let op = match wanted {
            Some((width, height)) => {
                BrowserOp::Stream { thread: key.0.clone(), tab: key.1.clone(), width, height }
            }
            None => {
                self.browser.follows.remove(&key);
                BrowserOp::StreamStop { thread: key.0, tab: key.1 }
            }
        };
        self.browser_send(op, None, false);
    }

    #[allow(clippy::too_many_arguments)]
    fn on_browser_frame(
        &mut self,
        thread: String,
        tab: String,
        seq: u64,
        width: u32,
        height: u32,
        sharp: bool,
        jpeg: String,
    ) {
        let key = (thread.clone(), tab.clone());
        let Some(follow) = self.browser.follows.get_mut(&key) else {
            // Nobody follows it (any more).
            self.browser_send(BrowserOp::StreamStop { thread, tab }, None, false);
            return;
        };
        let notification = Notification::BrowserFrame { thread, tab, seq, width, height, sharp, jpeg };
        let Ok(line) = serde_json::to_string(&EngineFrame::Notify(notification)) else { return };
        follow.last = Some((seq, line.clone()));
        for (conn, follower) in follow.followers.iter_mut() {
            if follower.sent.is_none() {
                if let Some(ui) = self.uis.get(conn) {
                    let _ = ui.tx.send(line.clone());
                    follower.sent = Some(seq);
                }
            } else {
                // Behind: only the newest waits.
                follower.held = Some((seq, line.clone()));
            }
        }
    }

    fn browser_ack(&mut self, conn: u64, thread: &str, tab: &str, seq: u64) {
        let key = (thread.to_string(), tab.to_string());
        let Some(follow) = self.browser.follows.get_mut(&key) else { return };
        let Some(follower) = follow.followers.get_mut(&conn) else { return };
        if follower.sent != Some(seq) {
            return;
        }
        follower.sent = None;
        if let Some((held, line)) = follower.held.take() {
            if let Some(ui) = self.uis.get(&conn) {
                let _ = ui.tx.send(line);
                follower.sent = Some(held);
            }
        }
        // The quickest follower has the newest picture: the helper may make
        // the next.
        let newest = follow.last.as_ref().is_some_and(|(last, _)| *last == seq);
        if newest && follow.acked != Some(seq) {
            follow.acked = Some(seq);
            let op = BrowserOp::StreamAck { thread: key.0, tab: key.1, seq };
            self.browser_send(op, None, false);
        }
    }
}

/// Input as the helper takes it: a position that is no number is the corner.
fn clamp_input(input: BrowserInput) -> BrowserInput {
    let place = |value: f64| if value.is_finite() { value.clamp(-1e6, 1e6) } else { 0.0 };
    match input {
        BrowserInput::Mouse { action, x, y, button, clicks, modifiers } => {
            BrowserInput::Mouse { action, x: place(x), y: place(y), button, clicks: clicks.min(3), modifiers }
        }
        BrowserInput::Wheel { x, y, dx, dy, modifiers } => {
            BrowserInput::Wheel { x: place(x), y: place(y), dx: place(dx), dy: place(dy), modifiers }
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use octet_core::paths::Paths;
    use octet_core::proto::{BrowserHolder, ThreadSnapshot};
    use serde_json::{json, Value};
    use tokio::sync::mpsc;

    use super::*;

    type Lines = mpsc::UnboundedReceiver<String>;

    fn snapshot(id: &str, archived: bool) -> ThreadSnapshot {
        serde_json::from_value(json!({"meta": {
            "id": id, "title": id, "project_dir": "/projects/x",
            "target": {"provider": "claude", "model": "m"},
            "archived": archived,
            "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z",
        }}))
        .unwrap()
    }

    /// An engine of its own in a scratch home, with a thread `th` and an
    /// archived thread `old`, that never starts a real helper: one counts as
    /// on its way.
    fn engine() -> Engine {
        let home = std::env::temp_dir().join(format!("octet-browser-engine-{}", octet_core::new_id()));
        let paths = Paths::at(home);
        paths.ensure().unwrap();
        let (inbox, _) = mpsc::unbounded_channel();
        let mut engine = Engine::load(paths, inbox).unwrap();
        engine.threads.insert("th".into(), snapshot("th", false));
        engine.threads.insert("old".into(), snapshot("old", true));
        engine.browser.waiting_since = Some(Instant::now());
        engine
    }

    fn lines(rx: &mut Lines) -> Vec<Value> {
        let mut out = Vec::new();
        while let Ok(line) = rx.try_recv() {
            out.push(serde_json::from_str(&line).unwrap());
        }
        out
    }

    fn helper(engine: &mut Engine, conn: u64) -> Lines {
        let (tx, rx) = mpsc::unbounded_channel();
        engine.on_browser_connected(conn, tx);
        rx
    }

    fn window(engine: &mut Engine, conn: u64) -> Lines {
        let (tx, rx) = mpsc::unbounded_channel();
        engine.uis.insert(conn, super::super::Ui { tx, subscriptions: HashSet::new(), background: false });
        rx
    }

    type Said = Arc<Mutex<Vec<std::result::Result<BrowserAnswer, String>>>>;

    fn keep(said: &Said) -> impl FnOnce(&mut Engine, Result<BrowserAnswer>) + Send + 'static {
        let said = said.clone();
        move |_, result| said.lock().unwrap().push(result.map_err(|err| err.to_string()))
    }

    fn tab(id: &str) -> BrowserTab {
        BrowserTab {
            id: id.into(),
            url: "http://localhost:1/".into(),
            title: "x".into(),
            opener: None,
            crashed: false,
            loading: false,
        }
    }

    #[tokio::test]
    async fn the_ais_calls_wait_for_the_helper_and_come_back() {
        let mut engine = engine();
        let said = Said::default();
        // Asked before the helper is there: kept, with the sites rule.
        engine.browser_sites("th", BrowserSites::Only { sites: vec!["docs.test".into()] });
        let call = BrowserCall::Snapshot { tab: None, limit: None, within: None };
        engine.browser_call("th", BrowserWho::Ai, call, keep(&said));
        assert_eq!(engine.browser.queue.len(), 1);
        assert!(said.lock().unwrap().is_empty());

        // The helper comes: the rule first, then what waited.
        let mut from_engine = helper(&mut engine, 7);
        let sent = lines(&mut from_engine);
        assert_eq!(sent.len(), 2, "{sent:?}");
        assert_eq!(
            sent[0]["op"]["sites"],
            json!({"thread": "th", "sites": {"only": {"sites": ["docs.test"]}}})
        );
        assert_eq!(sent[1]["op"]["call"]["who"], "ai");
        assert_eq!(sent[1]["op"]["call"]["thread"], "th");
        let id = sent[1]["id"].as_u64().unwrap();

        // An answer from anything that is not the helper is not taken.
        let answer = BrowserAnswer::Snapshot {
            tab: "t1".into(),
            text: "Hello".into(),
            title: "x".into(),
            url: "http://localhost:1/".into(),
            loading: false,
            dialog: None,
            left_out: 0,
        };
        engine.on_browser_message(8, BrowserMessage::Answer { id, ok: Some(answer.clone()), err: None });
        assert!(said.lock().unwrap().is_empty());
        engine.on_browser_message(7, BrowserMessage::Answer { id, ok: Some(answer.clone()), err: None });
        assert_eq!(said.lock().unwrap().as_slice(), &[Ok(answer)]);

        // A rule given now goes straight there.
        engine.browser_sites("th", BrowserSites::Any);
        assert_eq!(lines(&mut from_engine)[0]["op"], json!({"sites": {"thread": "th", "sites": "any"}}));

        // A second helper is told to leave; the first one stays.
        let mut second = helper(&mut engine, 9);
        assert_eq!(lines(&mut second)[0], json!({"id": 0, "op": {"quit": {}}}));
        assert!(engine.is_helper(7));
    }

    #[tokio::test]
    async fn what_cannot_be_asked_is_said_at_once() {
        let mut engine = engine();
        let said = Said::default();
        engine.browser_call("old", BrowserWho::Ai, BrowserCall::Tabs {}, keep(&said));
        engine.browser_call("gone", BrowserWho::Ai, BrowserCall::Tabs {}, keep(&said));
        let said = said.lock().unwrap();
        assert!(said[0].as_ref().unwrap_err().contains("archived"), "{said:?}");
        assert!(said[1].is_err());
        assert!(engine.browser.queue.is_empty());
    }

    #[tokio::test]
    async fn a_helper_that_never_comes_or_goes_is_said() {
        let mut engine = engine();
        let said = Said::default();
        engine.browser_call("th", BrowserWho::Ai, BrowserCall::Tabs {}, keep(&said));
        // Not yet.
        engine.check_browser(Instant::now());
        assert!(said.lock().unwrap().is_empty());
        engine.check_browser(Instant::now() + START_LIMIT + Duration::from_secs(1));
        assert_eq!(said.lock().unwrap().as_slice(), &[Err(NOT_STARTED.to_string())]);

        // One that goes before it answers.
        engine.browser.waiting_since = Some(Instant::now());
        let mut from_engine = helper(&mut engine, 3);
        engine.browser_call("th", BrowserWho::Ai, BrowserCall::Tabs {}, keep(&said));
        assert_eq!(lines(&mut from_engine).len(), 1);
        engine.on_browser_message(
            3,
            BrowserMessage::Tabs { thread: "th".into(), tabs: vec![tab("t1")], current: Some("t1".into()) },
        );
        let mut seen = window(&mut engine, 1);
        engine.on_browser_gone(3);
        assert_eq!(said.lock().unwrap()[1], Err(HELPER_GONE.to_string()));
        // Its tabs went with it.
        let told = lines(&mut seen);
        assert!(told.iter().any(|line| line["notify"]["browser_tabs"]["tabs"] == json!([])), "{told:?}");
        assert!(engine.browser.tabs.is_empty());
    }

    /// The states a window was told, by thread.
    fn states_told(told: &[Value]) -> Vec<(String, Value)> {
        told.iter()
            .filter_map(|line| line["notify"].get("browser_state"))
            .map(|state| (state["thread"].as_str().unwrap().to_string(), state.clone()))
            .collect()
    }

    #[tokio::test]
    async fn when_the_helper_goes_every_thread_it_held_is_the_ais_again() {
        let mut engine = engine();
        engine.threads.insert("two".into(), snapshot("two", false));
        let _from_engine = helper(&mut engine, 3);
        let mut seen = window(&mut engine, 1);
        // `th`: the person's, with a tab, at a phone's size. `two`: a state
        // but no tab.
        engine.on_browser_message(
            3,
            BrowserMessage::Tabs { thread: "th".into(), tabs: vec![tab("t1")], current: None },
        );
        let mut held = BrowserState::new("th");
        (held.control, held.width, held.said) =
            (BrowserHolder::Person, 390, Some("You opened this page".into()));
        engine.on_browser_message(3, BrowserMessage::State(held));
        let mut dark = BrowserState::new("two");
        dark.dark = true;
        engine.on_browser_message(3, BrowserMessage::State(dark));
        lines(&mut seen);

        engine.on_browser_gone(3);
        let told = lines(&mut seen);
        assert!(told.iter().any(|line| line["notify"]["browser_tabs"]["thread"] == "th"
            && line["notify"]["browser_tabs"]["tabs"] == json!([])));
        let states = states_told(&told);
        assert_eq!(states.len(), 2, "{told:?}");
        let mut expected = BrowserState::new("th");
        expected.said = Some(HELPER_STOPPED.into());
        let th = &states.iter().find(|(thread, _)| thread == "th").unwrap().1;
        assert_eq!(th, &serde_json::to_value(&expected).unwrap());
        assert_eq!(th["control"], "ai");
        // No tab was open in `two`: nothing to say why.
        let two = &states.iter().find(|(thread, _)| thread == "two").unwrap().1;
        assert_eq!(two, &serde_json::to_value(BrowserState::new("two")).unwrap());
        // Listing answers what the windows were told.
        let reply = Reply { conn: 1, id: 1, token: 0 };
        let Ok(Some(Response::BrowserTabs { tabs, state, .. })) =
            engine.browser_request(reply, Request::BrowserTabs { thread: "th".into() })
        else {
            panic!("no tabs")
        };
        assert!(tabs.is_empty());
        assert_eq!(state, expected);
        let reply = Reply { conn: 1, id: 2, token: 0 };
        let Ok(Some(Response::BrowserTabs { state, .. })) =
            engine.browser_request(reply, Request::BrowserTabs { thread: "two".into() })
        else {
            panic!("no tabs")
        };
        assert_eq!(state, BrowserState::new("two"));

        // A helper that goes while Octet is being stopped: no sentence.
        let _again = helper(&mut engine, 4);
        engine.on_browser_message(
            4,
            BrowserMessage::Tabs { thread: "th".into(), tabs: vec![tab("t1")], current: None },
        );
        lines(&mut seen);
        engine.quitting = Some(Instant::now());
        engine.on_browser_gone(4);
        let states = states_told(&lines(&mut seen));
        assert_eq!(states.len(), 1);
        assert_eq!(states[0].1, serde_json::to_value(BrowserState::new("th")).unwrap());
    }

    #[tokio::test]
    async fn the_next_helpers_state_replaces_why_the_tabs_closed() {
        let mut engine = engine();
        let _first = helper(&mut engine, 3);
        let mut seen = window(&mut engine, 1);
        engine.on_browser_message(
            3,
            BrowserMessage::Tabs { thread: "th".into(), tabs: vec![tab("t1")], current: None },
        );
        engine.on_browser_gone(3);
        assert_eq!(engine.browser.states["th"].said.as_deref(), Some(HELPER_STOPPED));
        lines(&mut seen);

        // A new helper opens the thread's next page: it says the tabs, and
        // the state (its first tab of the thread), which knows no sentence.
        let _next = helper(&mut engine, 4);
        engine.on_browser_message(
            4,
            BrowserMessage::Tabs { thread: "th".into(), tabs: vec![tab("t1")], current: Some("t1".into()) },
        );
        engine.on_browser_message(4, BrowserMessage::State(BrowserState::new("th")));
        let states = states_told(&lines(&mut seen));
        assert_eq!(states, vec![("th".to_string(), serde_json::to_value(BrowserState::new("th")).unwrap())]);
        let reply = Reply { conn: 1, id: 1, token: 0 };
        let Ok(Some(Response::BrowserTabs { tabs, state, .. })) =
            engine.browser_request(reply, Request::BrowserTabs { thread: "th".into() })
        else {
            panic!("no tabs")
        };
        assert_eq!(tabs.len(), 1);
        assert_eq!(state, BrowserState::new("th"));
        assert!(state.said.is_none());
    }

    #[tokio::test]
    async fn a_window_behind_is_sent_the_newest_picture_only() {
        let mut engine = engine();
        let mut from_engine = helper(&mut engine, 3);
        let mut quick = window(&mut engine, 1);
        let mut slow = window(&mut engine, 2);
        engine.on_browser_message(
            3,
            BrowserMessage::Tabs { thread: "th".into(), tabs: vec![tab("t1")], current: None },
        );
        lines(&mut quick);
        lines(&mut slow);
        // Following asks for pictures as large as the largest follower.
        engine.browser_attach(1, "th".into(), "t1".into(), 800, 600).unwrap();
        engine.browser_attach(2, "th".into(), "t1".into(), 1200, 500).unwrap();
        let asked = lines(&mut from_engine);
        assert_eq!(
            asked.last().unwrap()["op"],
            json!({"stream": {"thread": "th", "tab": "t1", "width": 1200, "height": 600}})
        );
        // An unknown tab cannot be followed.
        assert_eq!(
            engine.browser_attach(1, "th".into(), "t9".into(), 1, 1).unwrap_err().to_string(),
            TAB_CLOSED
        );

        let frame = |seq: u64| BrowserMessage::Frame {
            thread: "th".into(),
            tab: "t1".into(),
            seq,
            width: 1200,
            height: 600,
            sharp: false,
            jpeg: format!("picture{seq}"),
        };
        let seqs = |rx: &mut Lines| -> Vec<u64> {
            lines(rx).iter().filter_map(|line| line["notify"]["browser_frame"]["seq"].as_u64()).collect()
        };
        engine.on_browser_message(3, frame(1));
        assert_eq!(seqs(&mut quick), [1]);
        assert_eq!(seqs(&mut slow), [1]);
        // The quick one acknowledges each picture; the helper is told only
        // of the newest.
        engine.browser_ack(1, "th", "t1", 1);
        assert_eq!(
            lines(&mut from_engine)[0]["op"],
            json!({"stream_ack": {"thread": "th", "tab": "t1", "seq": 1}})
        );
        for seq in 2..=5 {
            engine.on_browser_message(3, frame(seq));
            assert_eq!(seqs(&mut quick), [seq]);
            engine.browser_ack(1, "th", "t1", seq);
            assert_eq!(lines(&mut from_engine).len(), 1);
        }
        // The slow one was sent nothing more meanwhile: no pile-up.
        assert!(seqs(&mut slow).is_empty());
        // When it is ready it gets the newest, not what it missed.
        engine.browser_ack(2, "th", "t1", 1);
        assert_eq!(seqs(&mut slow), [5]);
        // An old number acknowledges nothing.
        engine.browser_ack(2, "th", "t1", 3);
        engine.on_browser_message(3, frame(6));
        assert!(seqs(&mut slow).is_empty());

        // The large follower goes: the pictures get smaller.
        engine.browser_window_gone(2);
        assert_eq!(lines(&mut from_engine).last().unwrap()["op"]["stream"]["width"], 800);
        // The last one goes: no pictures.
        let detach = Request::BrowserDetach { thread: "th".into(), tab: "t1".into() };
        engine.browser_request(Reply { conn: 1, id: 1, token: 0 }, detach).unwrap();
        let stop = json!({"stream_stop": {"thread": "th", "tab": "t1"}});
        assert_eq!(lines(&mut from_engine).last().unwrap()["op"], stop);
        // A picture nobody wants stops the stream.
        engine.on_browser_message(3, frame(7));
        assert_eq!(lines(&mut from_engine).last().unwrap()["op"], stop);
    }

    #[tokio::test]
    async fn archiving_closes_a_threads_browser() {
        let mut engine = engine();
        let mut from_engine = helper(&mut engine, 3);
        let mut seen = window(&mut engine, 1);
        engine.on_browser_message(
            3,
            BrowserMessage::Tabs { thread: "th".into(), tabs: vec![tab("t1")], current: None },
        );
        let mut state = BrowserState::new("th");
        state.control = BrowserHolder::Person;
        engine.on_browser_message(3, BrowserMessage::State(state));
        lines(&mut seen);
        engine.browser_thread_archived("th");
        let archived = json!({"thread_gone": {"thread": "th", "deleted": false}});
        assert_eq!(lines(&mut from_engine)[0]["op"], archived);
        let told = lines(&mut seen);
        assert!(told.iter().any(|line| line["notify"]["browser_tabs"]["tabs"] == json!([])));
        // The person's state goes too: the windows are told the fresh one,
        // which is also what listing answers.
        let states = states_told(&told);
        assert_eq!(states.len(), 1, "{told:?}");
        assert_eq!(states[0].1, serde_json::to_value(BrowserState::new("th")).unwrap());
        let reply = Reply { conn: 1, id: 1, token: 0 };
        let Ok(Some(Response::BrowserTabs { state, .. })) =
            engine.browser_request(reply, Request::BrowserTabs { thread: "th".into() })
        else {
            panic!("no tabs")
        };
        assert_eq!(state, BrowserState::new("th"));
        // What the helper says of an archived thread is not kept, and it is
        // told again; of a thread not here any more, that it is gone.
        engine.threads.get_mut("th").unwrap().meta.archived = true;
        engine.on_browser_message(
            3,
            BrowserMessage::Tabs { thread: "th".into(), tabs: vec![tab("t1")], current: None },
        );
        engine.on_browser_message(
            3,
            BrowserMessage::Tabs { thread: "nope".into(), tabs: vec![tab("t1")], current: None },
        );
        let sent = lines(&mut from_engine);
        assert_eq!(sent[0]["op"], archived);
        assert_eq!(sent[1]["op"], json!({"thread_gone": {"thread": "nope", "deleted": true}}));
        assert!(lines(&mut seen).is_empty());
        assert!(engine.browser.tabs.is_empty());
    }

    #[tokio::test]
    async fn a_window_opens_by_port_and_its_input_stays_on_the_page() {
        let mut engine = engine();
        let mut from_engine = helper(&mut engine, 3);
        let reply = Reply { conn: 1, id: 1, token: 0 };
        let request = Request::BrowserOpen { thread: "th".into(), address: None, port: Some(5173) };
        assert!(engine.browser_request(reply, request).unwrap().is_none());
        let sent = lines(&mut from_engine);
        assert_eq!(sent[0]["op"]["call"]["who"], json!({"person": {"conn": 1}}));
        assert_eq!(sent[0]["op"]["call"]["call"], json!({"open": {"address": "http://localhost:5173/"}}));
        let none = Request::BrowserOpen { thread: "th".into(), address: None, port: None };
        let refused = engine.browser_request(Reply { conn: 1, id: 2, token: 0 }, none).unwrap_err();
        assert_eq!(refused.to_string(), "No address was given.");
        let wild = clamp_input(BrowserInput::Mouse {
            action: octet_core::proto::BrowserMouse::Press,
            x: f64::NAN,
            y: 1e12,
            button: Default::default(),
            clicks: 40,
            modifiers: Default::default(),
        });
        let BrowserInput::Mouse { x, y, clicks, .. } = wild else { unreachable!() };
        assert_eq!((x, y, clicks), (0.0, 1e6, 3));
    }

    // ─────────────────── servers, and the sign-ins kept ───────────────────

    type Inbox = mpsc::UnboundedReceiver<super::super::Msg>;

    /// As [`engine`], keeping what work off the loop sends back, with `two`
    /// of the same project as `th` and `far` of another.
    fn engine_at(home: &std::path::Path) -> (Engine, Inbox) {
        let paths = Paths::at(home.to_path_buf());
        paths.ensure().unwrap();
        let (inbox, rx) = mpsc::unbounded_channel();
        let mut engine = Engine::load(paths, inbox).unwrap();
        engine.threads.insert("th".into(), snapshot("th", false));
        engine.threads.insert("old".into(), snapshot("old", true));
        engine.threads.insert("two".into(), snapshot("two", false));
        let mut far = snapshot("far", false);
        far.meta.project_dir = "/projects/y".into();
        engine.threads.insert("far".into(), far);
        engine.browser.waiting_since = None;
        (engine, rx)
    }

    fn scratch_home() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("octet-browser-kept-{}", octet_core::new_id()))
    }

    /// Carry on with the next piece of work done off the loop.
    async fn settle(engine: &mut Engine, rx: &mut Inbox) {
        let next = tokio::time::timeout(Duration::from_secs(10), rx.recv()).await;
        match next {
            Ok(Some(super::super::Msg::Then(then))) => then(engine),
            Ok(Some(_)) => panic!("something else came back"),
            _ => panic!("no work came back"),
        }
    }

    fn answers(told: &[Value]) -> Vec<Value> {
        told.iter().filter_map(|line| line.get("response")).cloned().collect()
    }

    #[tokio::test]
    async fn keeping_sign_ins_is_kept_with_the_thread_and_told_to_each_helper() {
        let home = scratch_home();
        let (mut engine, _rx) = engine_at(&home);
        let project = project_key(std::path::Path::new("/projects/x"));
        assert_eq!(project.len(), 24);
        assert!(project.chars().all(|c| c.is_ascii_hexdigit()), "{project}");
        assert_ne!(project, project_key(std::path::Path::new("/projects/y")));
        assert_eq!(project, project_key(std::path::Path::new("/projects/x/")));
        let mut seen = window(&mut engine, 1);
        let ask = |engine: &mut Engine, id: u64, request: Request| {
            engine.browser_request(Reply { conn: 1, id, token: 0 }, request)
        };

        // With no helper: kept, and the windows shown it.
        let on = Request::BrowserKeep { thread: "th".into(), keep: true };
        assert!(matches!(ask(&mut engine, 1, on), Ok(Some(Response::Ok))));
        let states = states_told(&lines(&mut seen));
        assert_eq!(states.len(), 1);
        let flag = |state: &Value, name: &str| state[name].as_bool().unwrap_or(false);
        assert_eq!((flag(&states[0].1, "kept"), flag(&states[0].1, "kept_any")), (true, false));
        let refused =
            ask(&mut engine, 2, Request::BrowserKeep { thread: "old".into(), keep: true }).unwrap_err();
        assert!(refused.to_string().contains("archived"), "{refused}");

        // It lasts: the next engine reads it, and tells the helper first.
        drop(engine);
        let (mut engine, _rx) = engine_at(&home);
        let mut seen = window(&mut engine, 1);
        let Ok(Some(Response::BrowserTabs { state, .. })) =
            ask(&mut engine, 3, Request::BrowserTabs { thread: "th".into() })
        else {
            panic!()
        };
        assert!(state.kept && !state.kept_any, "{state:?}");
        let mut from_engine = helper(&mut engine, 7);
        let sent = lines(&mut from_engine);
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!(sent[0]["op"], json!({"place": {"thread": "th", "kept": project}}));

        // With the helper: it is told, and the window answered once it did.
        assert!(ask(&mut engine, 4, Request::BrowserKeep { thread: "two".into(), keep: true })
            .unwrap()
            .is_none());
        let sent = lines(&mut from_engine);
        assert_eq!(sent[0]["op"], json!({"place": {"thread": "two", "kept": project}}));
        assert!(answers(&lines(&mut seen)).is_empty());
        let id = sent[0]["id"].as_u64().unwrap();
        engine.on_browser_message(
            7,
            BrowserMessage::Answer { id, ok: Some(BrowserAnswer::Done {}), err: None },
        );
        let told = lines(&mut seen);
        assert_eq!(answers(&told)[0]["id"], 4, "{told:?}");
        assert_eq!(states_told(&told)[0].1["kept"], true);
        // Off: the thread's pages open where nothing is kept.
        assert!(ask(&mut engine, 5, Request::BrowserKeep { thread: "two".into(), keep: false })
            .unwrap()
            .is_none());
        assert_eq!(lines(&mut from_engine)[0]["op"], json!({"place": {"thread": "two"}}));
        assert!(!engine.paths.thread_dir("two").join(KEPT_FILE).exists());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[tokio::test]
    async fn forgetting_deletes_what_is_kept_and_a_project_that_is_gone_is_forgotten() {
        let home = scratch_home();
        let (mut engine, mut rx) = engine_at(&home);
        let mut seen = window(&mut engine, 1);
        let project = project_key(std::path::Path::new("/projects/x"));
        let browser = engine.paths.root().join("browser");
        let kept = browser.join("kept").join(&project);
        let downloads = browser.join("downloads").join("kept").join(&project);
        for folder in [&kept, &downloads] {
            std::fs::create_dir_all(folder.join("Default")).unwrap();
            std::fs::write(folder.join("Default").join("anything"), b"x").unwrap();
        }
        let Ok(Some(Response::BrowserTabs { state, .. })) = engine.browser_request(
            Reply { conn: 1, id: 1, token: 0 },
            Request::BrowserTabs { thread: "th".into() },
        ) else {
            panic!()
        };
        assert!(!state.kept && state.kept_any, "{state:?}");

        // No helper: the folders are deleted here, and every thread of the
        // project is shown that nothing is kept for it any more.
        let forget = Request::BrowserForget { thread: "two".into() };
        assert!(engine.browser_request(Reply { conn: 1, id: 2, token: 0 }, forget).unwrap().is_none());
        settle(&mut engine, &mut rx).await;
        assert!(!kept.exists() && !downloads.exists());
        let told = lines(&mut seen);
        assert_eq!(answers(&told)[0]["ok"], "ok", "{told:?}");
        let states = states_told(&told);
        let threads: Vec<&str> = states.iter().map(|(thread, _)| thread.as_str()).collect();
        assert_eq!(threads, ["old", "th", "two"]);
        assert!(states.iter().all(|(_, state)| state.get("kept_any").is_none()), "{states:?}");

        // With the helper: it closes the browser and deletes.
        let mut from_engine = helper(&mut engine, 7);
        lines(&mut from_engine);
        let forget = Request::BrowserForget { thread: "far".into() };
        assert!(engine.browser_request(Reply { conn: 1, id: 3, token: 0 }, forget).unwrap().is_none());
        let far = project_key(std::path::Path::new("/projects/y"));
        assert_eq!(lines(&mut from_engine)[0]["op"], json!({"forget": {"project": far}}));
        engine.on_browser_gone(7);

        // A project no thread is of any more: what was kept for it goes
        // when the engine starts (or a thread is found gone); a project
        // that is still there keeps what it has.
        let gone = browser.join("kept").join("0123456789abcdef01234567");
        std::fs::create_dir_all(gone.join("Default")).unwrap();
        std::fs::create_dir_all(&kept).unwrap();
        engine.browser_kept_sweep();
        settle(&mut engine, &mut rx).await;
        assert!(!gone.exists());
        assert!(kept.exists());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[tokio::test]
    async fn a_look_at_the_servers_is_answered_off_the_loop_and_kept_when_it_cost() {
        let home = scratch_home();
        let (mut engine, mut rx) = engine_at(&home);
        let mut seen = window(&mut engine, 1);
        let look = || Request::BrowserServers { thread: "th".into() };
        assert!(engine.browser_request(Reply { conn: 1, id: 1, token: 0 }, look()).unwrap().is_none());
        settle(&mut engine, &mut rx).await;
        let told = lines(&mut seen);
        assert_eq!(answers(&told)[0]["ok"], json!({"browser_servers": {"thread": "th", "servers": []}}));
        // A costly look is given again for a second.
        engine.browser.servers.get_mut("th").unwrap().cost = Duration::from_millis(500);
        let again = engine.browser_request(Reply { conn: 1, id: 2, token: 0 }, look()).unwrap();
        assert!(matches!(again, Some(Response::BrowserServers { .. })), "{again:?}");
        // A cheap one is looked at again.
        engine.browser.servers.get_mut("th").unwrap().cost = Duration::from_millis(5);
        assert!(engine.browser_request(Reply { conn: 1, id: 3, token: 0 }, look()).unwrap().is_none());
        settle(&mut engine, &mut rx).await;
        let none = engine.browser_request(
            Reply { conn: 1, id: 4, token: 0 },
            Request::BrowserServers { thread: "nope".into() },
        );
        assert!(none.is_err());
        let _ = std::fs::remove_dir_all(&home);
    }

    // ───────────────────── the download of a browser ─────────────────────

    use octet_core::proto::{BrowserInstall, BrowserInstallStep};

    use super::super::browser_download::{HELPER_STOPPED as DOWNLOAD_STOPPED, REMOVE_WHILE_DOWNLOADING};

    /// The downloads told to the windows: (step, have, error).
    fn installs_told(told: &[Value]) -> Vec<(String, u64, Option<String>)> {
        told.iter()
            .filter_map(|line| line["notify"].get("browser_install"))
            .map(|install| {
                (
                    install["step"].as_str().unwrap().to_string(),
                    install["have"].as_u64().unwrap(),
                    install["error"].as_str().map(str::to_string),
                )
            })
            .collect()
    }

    /// An engine whose helper never starts by itself: one counts as on its
    /// way until the test connects one.
    fn download_engine(home: &std::path::Path) -> (Engine, Inbox) {
        let (mut engine, rx) = engine_at(home);
        engine.browser.waiting_since = Some(Instant::now());
        (engine, rx)
    }

    fn progress(step: BrowserInstallStep, have: u64) -> BrowserInstall {
        BrowserInstall { step, have, total: 1000, version: "158.0.8127.36".into(), error: None }
    }

    #[tokio::test]
    async fn the_status_is_read_off_the_loop_with_the_machines_name() {
        let home = scratch_home();
        let (mut engine, mut rx) = download_engine(&home);
        let mut seen = window(&mut engine, 1);
        let asked = engine.browser_request(Reply { conn: 1, id: 1, token: 0 }, Request::BrowserStatus {});
        assert!(asked.unwrap().is_none());
        settle(&mut engine, &mut rx).await;
        let told = lines(&mut seen);
        let status = &answers(&told)[0]["ok"]["browser_status"];
        assert!(!status["machine"].as_str().unwrap().is_empty(), "{status}");
        assert_eq!(status["system"], std::env::consts::OS);
        assert!(status["installing"].is_null(), "{status}");
        assert!(status["downloaded"].is_null(), "nothing was downloaded into this home: {status}");
        // Nothing was asked of a helper, and none was started.
        assert!(engine.browser.queue.is_empty());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[tokio::test]
    async fn the_helper_downloads_and_every_window_hears_how_it_goes() {
        if octet_browser::download::plan().is_err() {
            return; // No browser is offered for this system.
        }
        let home = scratch_home();
        let (mut engine, mut rx) = download_engine(&home);
        let mut seen = window(&mut engine, 1);
        let mut other = window(&mut engine, 2);
        let install = |engine: &mut Engine, id: u64| {
            engine.browser_request(Reply { conn: 1, id, token: 0 }, Request::BrowserInstall {})
        };

        // Asked: every window hears it began, and the status says so.
        assert!(install(&mut engine, 1).unwrap().is_none());
        settle(&mut engine, &mut rx).await;
        let told = lines(&mut seen);
        assert_eq!(installs_told(&told), [("fetching".to_string(), 0, None)]);
        assert_eq!(answers(&told)[0]["ok"]["browser_status"]["installing"]["step"], "fetching");
        assert_eq!(installs_told(&lines(&mut other)).len(), 1);
        // A second ask is the same download.
        assert!(install(&mut engine, 2).unwrap().is_none());
        settle(&mut engine, &mut rx).await;
        assert!(installs_told(&lines(&mut seen)).is_empty());
        assert_eq!(engine.browser.queue.len(), 1);
        // Removing is refused while it runs.
        let refused = engine.browser_request(Reply { conn: 1, id: 3, token: 0 }, Request::BrowserRemove {});
        assert_eq!(refused.unwrap_err().to_string(), REMOVE_WHILE_DOWNLOADING);

        // The helper comes and is asked for it.
        let mut from_engine = helper(&mut engine, 7);
        let sent = lines(&mut from_engine);
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!(sent[0]["op"], json!({"install": {}}));
        // What it says is said to every window.
        engine.on_browser_message(7, BrowserMessage::Install(progress(BrowserInstallStep::Fetching, 400)));
        assert_eq!(installs_told(&lines(&mut seen)), [("fetching".to_string(), 400, None)]);
        assert_eq!(installs_told(&lines(&mut other)), [("fetching".to_string(), 400, None)]);

        // The helper goes half way: the windows hear the download stopped.
        engine.on_browser_gone(7);
        let told = installs_told(&lines(&mut seen));
        assert_eq!(told.len(), 1, "{told:?}");
        assert_eq!(told[0].0, "failed");
        assert_eq!(told[0].2.as_deref(), Some(DOWNLOAD_STOPPED));
        assert!(!engine.browser.download.running);

        // Again, to its end: the helper says it, its answer only repeats it.
        engine.browser.waiting_since = Some(Instant::now());
        assert!(install(&mut engine, 4).unwrap().is_none());
        settle(&mut engine, &mut rx).await;
        let mut from_engine = helper(&mut engine, 8);
        let id = lines(&mut from_engine)[0]["id"].as_u64().unwrap();
        engine.on_browser_message(8, BrowserMessage::Install(progress(BrowserInstallStep::Unpacking, 1000)));
        engine.on_browser_message(8, BrowserMessage::Install(progress(BrowserInstallStep::Done, 1000)));
        engine.on_browser_message(
            8,
            BrowserMessage::Answer { id, ok: Some(BrowserAnswer::Done {}), err: None },
        );
        let steps: Vec<String> = installs_told(&lines(&mut seen)).into_iter().map(|told| told.0).collect();
        assert_eq!(steps, ["fetching", "unpacking", "done"]);
        assert!(!engine.browser.download.running);
        // What the helper says after the end is not news.
        engine.on_browser_message(8, BrowserMessage::Install(progress(BrowserInstallStep::Fetching, 5)));
        assert!(installs_told(&lines(&mut seen)).is_empty());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[tokio::test]
    async fn a_download_is_stopped_before_or_after_it_reached_the_helper() {
        if octet_browser::download::plan().is_err() {
            return;
        }
        let home = scratch_home();
        let (mut engine, mut rx) = download_engine(&home);
        let mut seen = window(&mut engine, 1);
        let ask = |engine: &mut Engine, id: u64, request: Request| {
            engine.browser_request(Reply { conn: 1, id, token: 0 }, request)
        };
        // Stopping when nothing runs is fine.
        assert!(matches!(ask(&mut engine, 1, Request::BrowserInstallCancel {}), Ok(Some(Response::Ok))));

        // Still waiting for the helper: taken back here.
        ask(&mut engine, 2, Request::BrowserInstall {}).unwrap();
        settle(&mut engine, &mut rx).await;
        lines(&mut seen);
        assert!(matches!(ask(&mut engine, 3, Request::BrowserInstallCancel {}), Ok(Some(Response::Ok))));
        let told = installs_told(&lines(&mut seen));
        assert_eq!(told, [("cancelled".to_string(), 0, None)]);
        assert!(engine.browser.queue.is_empty());
        assert!(engine.browser.pending.is_empty());
        // The helper that comes is asked for nothing.
        let mut from_engine = helper(&mut engine, 7);
        assert!(lines(&mut from_engine).is_empty());

        // Sent already: the helper is told to stop it, and says the end.
        ask(&mut engine, 4, Request::BrowserInstall {}).unwrap();
        settle(&mut engine, &mut rx).await;
        let id = lines(&mut from_engine)[0]["id"].as_u64().unwrap();
        assert!(matches!(ask(&mut engine, 5, Request::BrowserInstallCancel {}), Ok(Some(Response::Ok))));
        assert_eq!(lines(&mut from_engine)[0]["op"], json!({"install_cancel": {}}));
        engine.on_browser_message(7, BrowserMessage::Install(progress(BrowserInstallStep::Cancelled, 0)));
        let stopped = octet_browser::download::CANCELLED.to_string();
        engine.on_browser_message(7, BrowserMessage::Answer { id, ok: None, err: Some(stopped) });
        let steps: Vec<String> = installs_told(&lines(&mut seen)).into_iter().map(|told| told.0).collect();
        assert_eq!(steps, ["fetching", "cancelled"], "the end is said once");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[tokio::test]
    async fn removing_with_no_helper_deletes_the_download_here_and_keeps_the_rest() {
        let Some(platform) = octet_browser::download::platform() else { return };
        let home = scratch_home();
        let (mut engine, mut rx) = download_engine(&home);
        let folder = home.join("browser");
        let program = folder.join(octet_browser::download::program_in(platform));
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        std::fs::write(&program, b"not really a browser").unwrap();
        std::fs::write(folder.join("downloaded.json"), br#"{"version":"158.0.8127.36"}"#).unwrap();
        std::fs::create_dir_all(folder.join("kept").join("abc")).unwrap();
        let mut seen = window(&mut engine, 1);
        let asked = engine.browser_request(Reply { conn: 1, id: 1, token: 0 }, Request::BrowserRemove {});
        assert!(asked.unwrap().is_none());
        // Deleted off the loop, then the status is read.
        settle(&mut engine, &mut rx).await;
        settle(&mut engine, &mut rx).await;
        let told = lines(&mut seen);
        let status = &answers(&told)[0]["ok"]["browser_status"];
        assert!(status["downloaded"].is_null(), "{status}");
        assert!(!folder.join(format!("chrome-{platform}")).exists());
        assert!(!folder.join("downloaded.json").exists());
        assert!(folder.join("kept").join("abc").is_dir(), "the sign-ins kept stay");
        // Nothing was asked of a helper.
        assert!(engine.browser.queue.is_empty());
        let _ = std::fs::remove_dir_all(&home);
    }
}
