//! The engine: a small background coordinator.
//!
//! It keeps the list of threads and accounts, starts a runner for each
//! working thread, and relays between windows and runners. It listens only
//! on a local pipe/socket for the current user and has no network port.
//!
//! All state is owned by one task; connections talk to it through messages.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use chrono::{DateTime, Utc};
use octet_backend::catalog;
use octet_core::event::{live, ErrorKind, Event, EventKind, StopReason};
use octet_core::ipc::{Conn, Listener};
use octet_core::model::{
    Account, AccountKind, Attachment, Isolation, PermissionMode, Profile, ProviderCatalog, RateWindow,
    Target, ThreadMeta, ThreadStatus,
};
use octet_core::paths::Paths;
use octet_core::proto::{
    AccountSpec, BrowserMessage, Defaults, EngineFrame, EngineStatus, Hello, Notification, Request, Response,
    Role, RunnerCommand, RunnerConfig, RunnerInfo, RunnerMessage, Settings, TerminalInfo, TerminalMessage,
    ThreadSnapshot, Welcome,
};
use octet_core::{eventlog, proc};
use octet_routing::route::Plan;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::awake::{AwakeLevel, KeepAwake};
use crate::store::Store;

mod alert;
mod attachments;
mod automation;
mod browser;
mod browser_download;
mod browser_rules;
mod browser_tools;
mod carry_on;
mod codex_shared;
mod computer;
mod computer_rules;
mod computer_tools;
mod connect;
mod delegate;
mod delete;
mod dictation;
mod github;
mod hooks;
mod import;
mod library;
mod library_edit;
mod port_forward;
mod project_merge;
mod project_pages;
mod project_send;
mod project_servers;
mod projects;
mod provider_updates;
mod pull_requests;
mod questions;
mod ready;
mod repeat;
mod rewind;
mod route;
mod secret_use;
mod secrets;
mod self_update;
mod shared;
mod shared_secrets;
mod sign_in;
mod signed_in;
mod skills;
mod terminal;
mod tools;
mod usage;
mod usage_check;
mod workspace;
mod written;

pub const DEFAULT_TITLE: &str = "New thread";

/// A runner that has not connected after this long failed to start.
const RUNNER_START_LIMIT: Duration = Duration::from_secs(25);
/// A runner counts as starting (and keeps the next in the start queue
/// waiting) until it has connected, its process has ended, or this long.
const RUNNER_START_TURN: Duration = Duration::from_secs(30);
/// After the engine starts, runners that were already working get this long
/// to find it again before their threads are considered stopped.
const RECONNECT_GRACE: Duration = Duration::from_secs(8);
/// How long a cached model list stays fresh before Octet automatically
/// asks the provider again (overridable in debug builds with
/// `OCTET_CATALOG_MAX_AGE_SECS`).
const CATALOG_MAX_AGE_SECS: i64 = 15 * 60;
/// How often the running engine checks whether any connected provider's
/// model list is stale or its CLI binary changed on disk.
const CATALOG_CHECK_EVERY: Duration = Duration::from_secs(15 * 60);
/// Cooldown after a failed automatic catalog discovery before retrying.
const CATALOG_RETRY_AFTER: Duration = Duration::from_secs(15 * 60);
/// How old an account's `usage_checked_at` may grow before a thread's
/// reading that changes nothing else stamps it afresh (`account_usage`).
const USAGE_STAMP_EVERY: chrono::TimeDelta = chrono::TimeDelta::seconds(60);
/// When installed versions that are no longer used get deleted.
const FIRST_CLEANUP: Duration = Duration::from_secs(60);
const CLEANUP_EVERY: Duration = Duration::from_secs(600);
/// How long the workers get to leave when everything is being stopped.
const QUIT_LIMIT: Duration = Duration::from_secs(8);
/// How often to probe the local default-route address for Wi-Fi/VPN switches.
const NET_CHECK_EVERY: Duration = Duration::from_secs(30);

/// Detect laptop sleep/wake: either wall clock jumped ahead of monotonic
/// time by at least 20 s (OSes where `Instant` pauses during suspend), or
/// the 1 s tick itself was delayed by more than 45 s (OSes where `Instant`
/// advances during suspend).
fn sleep_jump_detected(wall_delta: chrono::Duration, mono_delta: Duration) -> bool {
    if mono_delta > Duration::from_secs(45) {
        return true;
    }
    let mono = chrono::Duration::from_std(mono_delta).unwrap_or(chrono::Duration::MAX);
    wall_delta - mono >= chrono::Duration::seconds(20)
}

/// Lightweight local default-route IP probe. `UdpSocket::connect` sends zero
/// packets and only queries the OS routing table for the outbound interface.
fn local_route_signature() -> Option<String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("1.1.1.1:80").ok()?;
    Some(socket.local_addr().ok()?.ip().to_string())
}

type Tx = mpsc::UnboundedSender<String>;

enum Msg {
    UiConnected {
        conn: u64,
        tx: Tx,
        background: bool,
    },
    UiLine {
        conn: u64,
        line: String,
    },
    UiGone {
        conn: u64,
    },
    RunnerConnected {
        conn: u64,
        thread: String,
        version: String,
        tx: Tx,
    },
    Runner {
        conn: u64,
        thread: String,
        message: RunnerMessage,
    },
    RunnerGone {
        conn: u64,
        thread: String,
    },
    TerminalConnected {
        conn: u64,
        info: TerminalInfo,
        tx: Tx,
    },
    Terminal {
        conn: u64,
        id: String,
        message: TerminalMessage,
    },
    TerminalGone {
        conn: u64,
        id: String,
    },
    BrowserConnected {
        conn: u64,
        tx: Tx,
    },
    Browser {
        conn: u64,
        message: BrowserMessage,
    },
    BrowserGone {
        conn: u64,
    },
    Catalog {
        provider: String,
        result: Result<ProviderCatalog>,
        program_stamp: Option<String>,
    },
    /// Slow work that was done off the loop has finished; this is how the
    /// engine carries on with its result.
    Then(Then),
}

type Then = Box<dyn FnOnce(&mut Engine) + Send>;

/// Where the answer to a window's request goes.
#[derive(Clone, Copy)]
struct Reply {
    conn: u64,
    id: u64,
    /// Set for a request that came with a name: its answer is remembered
    /// under this number (see `repeat`). 0 for every other request.
    token: u64,
}

/// Run the engine until it is told to stop. Returns straight away when
/// another engine already serves this home directory.
pub async fn serve(paths: Paths) -> Result<()> {
    serve_inner(paths, false, false).await
}

/// Run the engine as the system's service does (`octet __engine --stay`,
/// see `stayon`): while another engine is serving this home directory, one
/// that a window started, wait quietly until it has gone, then serve.
pub async fn serve_staying(paths: Paths) -> Result<()> {
    paths.ensure()?;
    loop {
        match octet_core::ipc::connect(&paths.socket()).await {
            // Nothing is listening: this is the engine now. (Should another
            // one get there first after all, `serve_inner` leaves at once and
            // the system starts this again.)
            Err(err) if octet_core::ipc::is_absent(&err) => return serve_inner(paths, true, false).await,
            _ => tokio::time::sleep(Duration::from_secs(2)).await,
        }
    }
}

/// Start the engine after an in-place self-update handover (`octet __engine
/// --wait`): wait briefly for the previous engine to release its local pipe
/// or socket, then serve normally.
pub async fn serve_waiting(paths: Paths) -> Result<()> {
    serve_inner(paths, false, true).await
}

async fn serve_inner(paths: Paths, managed_by_service: bool, wait_for_handoff: bool) -> Result<()> {
    paths.ensure()?;
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut listener = loop {
        match Listener::bind(&paths.socket()) {
            Ok(listener) => break listener,
            Err(err) if err.kind() == std::io::ErrorKind::AddrInUse && wait_for_handoff => {
                if Instant::now() >= deadline {
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
            Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => return Ok(()),
            Err(err) => return Err(err.into()),
        }
    };
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut engine = Engine::load(paths, tx.clone())?;
    eprintln!("[{}] engine {} started (pid {})", Utc::now(), octet_core::version(), std::process::id());
    // Sign-ins kept for a project no thread is of any more go.
    engine.browser_kept_sweep();

    let accept_task = tokio::spawn(async move {
        let mut next_conn = 0u64;
        loop {
            match listener.accept().await {
                Ok(conn) => {
                    next_conn += 1;
                    tokio::spawn(serve_connection(conn, next_conn, tx.clone()));
                }
                Err(err) => {
                    eprintln!("accept failed: {err}");
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            }
        }
    });

    let mut ticker = tokio::time::interval(Duration::from_secs(1));
    while !engine.stopping {
        tokio::select! {
            message = rx.recv() => match message {
                Some(message) => engine.handle(message),
                None => break,
            },
            _ = ticker.tick() => engine.tick(),
        }
    }
    // No vendor program is left waiting for a sign-in nobody can finish.
    engine.sign_ins_stop().await;
    // Nor in a sign-in terminal (its host also stops it once the engine has gone).
    engine.sign_in_terminals_stop();
    // No clone is left half made.
    engine.clones_stop().await;
    // No pack is left half made.
    engine.packs_stop().await;
    // Close all loopback port-forward tunnels.
    engine.port_forwards_stop_all();
    // Release any Computer Use lock and stop any active sandbox/virtual desktop.
    engine.computer_quit();
    // Let the last answers reach their windows before the process ends.
    tokio::time::sleep(Duration::from_millis(250)).await;
    accept_task.abort();
    let _ = accept_task.await;
    let restart = engine.restart_for_update;
    let paths = engine.paths.clone();
    drop(engine);
    if restart && !managed_by_service {
        let exe = proc::current_binary(&paths);
        let log = paths.logs_dir().join("engine.log");
        let home = paths.root().to_string_lossy().into_owned();
        if let Err(err) = proc::spawn_detached(&exe, &["__engine", "--wait"], &[("OCTET_HOME", &home)], &log)
        {
            eprintln!("[{}] could not start updated engine ({}): {err}", Utc::now(), exe.display());
        }
    }
    eprintln!("[{}] engine stopped", Utc::now());
    Ok(())
}

async fn serve_connection(conn: Conn, id: u64, engine: mpsc::UnboundedSender<Msg>) {
    let Conn { mut reader, mut writer } = conn;
    // Connections that say nothing (a second engine probing, a port scan)
    // are simply dropped.
    let hello = match tokio::time::timeout(Duration::from_secs(5), reader.read::<Hello>()).await {
        Ok(Ok(Some(Ok(hello)))) => hello,
        _ => return,
    };
    let welcome = Welcome {
        version: octet_core::version().to_string(),
        protocol: octet_core::PROTOCOL,
        pid: std::process::id(),
        capabilities: octet_core::proto::CAPABILITIES.iter().map(|name| name.to_string()).collect(),
    };
    if writer.write(&welcome).await.is_err() {
        return;
    }
    let (tx, mut outgoing) = mpsc::unbounded_channel::<String>();
    tokio::spawn(async move {
        while let Some(line) = outgoing.recv().await {
            if writer.write_line(&line).await.is_err() {
                break;
            }
        }
    });

    match hello.role {
        Role::Ui => {
            let _ = engine.send(Msg::UiConnected { conn: id, tx, background: hello.background });
            while let Ok(Some(line)) = reader.line().await {
                if engine.send(Msg::UiLine { conn: id, line }).is_err() {
                    return;
                }
            }
            let _ = engine.send(Msg::UiGone { conn: id });
        }
        Role::Runner => {
            let Some(thread) = hello.thread else { return };
            let _ = engine.send(Msg::RunnerConnected {
                conn: id,
                thread: thread.clone(),
                version: hello.version,
                tx,
            });
            loop {
                match reader.read::<RunnerMessage>().await {
                    Ok(Some(Ok(message))) => {
                        if engine.send(Msg::Runner { conn: id, thread: thread.clone(), message }).is_err() {
                            return;
                        }
                    }
                    // Something a newer runner says that this engine does not know.
                    Ok(Some(Err(_))) => continue,
                    Ok(None) | Err(_) => break,
                }
            }
            let _ = engine.send(Msg::RunnerGone { conn: id, thread });
        }
        Role::Terminal => {
            let Some(info) = hello.terminal else { return };
            let terminal = info.id.clone();
            let _ = engine.send(Msg::TerminalConnected { conn: id, info, tx });
            loop {
                match reader.read::<TerminalMessage>().await {
                    Ok(Some(Ok(message))) => {
                        let message = Msg::Terminal { conn: id, id: terminal.clone(), message };
                        if engine.send(message).is_err() {
                            return;
                        }
                    }
                    // Something a newer host says that this engine does not know.
                    Ok(Some(Err(_))) => continue,
                    Ok(None) | Err(_) => break,
                }
            }
            let _ = engine.send(Msg::TerminalGone { conn: id, id: terminal });
        }
        // Only ever on this socket: through Octet Connect the link says the
        // greeting itself, as a window's.
        Role::Browser => {
            let _ = engine.send(Msg::BrowserConnected { conn: id, tx });
            loop {
                match reader.read::<BrowserMessage>().await {
                    Ok(Some(Ok(message))) => {
                        if engine.send(Msg::Browser { conn: id, message }).is_err() {
                            return;
                        }
                    }
                    // Something a newer helper says that this engine does not know.
                    Ok(Some(Err(_))) => continue,
                    Ok(None) | Err(_) => break,
                }
            }
            let _ = engine.send(Msg::BrowserGone { conn: id });
        }
    }
}

struct Ui {
    tx: Tx,
    subscriptions: HashSet<String>,
    background: bool,
}

enum Phase {
    /// Started, not connected yet; or, without a `pid`, waiting in the
    /// start queue for its turn to be started (see `start_next_runners`).
    /// Towards windows the two are the same.
    Starting {
        /// When it was started, or put into the queue.
        since: Instant,
        /// The runner's process, once started.
        pid: Option<u32>,
    },
    Connected {
        conn: u64,
        tx: Tx,
        version: String,
    },
    /// Told to exit, or said it is exiting.
    Leaving {
        conn: u64,
    },
}

struct Slot {
    phase: Phase,
    /// The runner's OS process id when spawned by this engine (kept across
    /// `Connected` so `ThreadForceStop` can kill a wedged runner after its
    /// fallback deadline).
    pid: Option<u32>,
    /// Commands waiting for the runner to connect.
    pending: Vec<RunnerCommand>,
    /// The next runner should carry on with the stored queue.
    resume_queue: bool,
    /// The runner asked for a successor.
    handover: bool,
    /// The standing instructions the runner was last given.
    instructions: Option<String>,
    /// The vendor program reports background work still running.
    background: bool,
    /// A work-starting command was pushed to the connected runner and has not
    /// yet been observed as processed (prevents a crossed `IdleExit` from
    /// shutting down the runner right behind `Send`).
    work_pending: bool,
    /// When a work-starting command was last pushed to this connected runner.
    last_work_at: Option<Instant>,
}

/// Whether `command` asks the runner to start or continue work (so an
/// in-flight `IdleExit` crossing it on the wire must be answered with `Stay`).
fn starts_work(command: &RunnerCommand) -> bool {
    matches!(
        command,
        RunnerCommand::Send { hold: false, .. }
            | RunnerCommand::Steer { .. }
            | RunnerCommand::Compact
            | RunnerCommand::Rewind { .. }
            | RunnerCommand::Clear
            | RunnerCommand::Approve { .. }
            | RunnerCommand::Answer { .. }
    )
}

/// Schema/normalization generation for cached provider catalogs.
const CATALOG_FORMAT: u32 = 3;

#[derive(Serialize, Deserialize)]
struct CachedCatalog {
    at: DateTime<Utc>,
    catalog: ProviderCatalog,
    /// The Octet version that made the list ("" for one kept by 1.6.0 or
    /// older): how a program's answer is read changes between versions.
    #[serde(default)]
    by: String,
    /// Schema/normalization generation (0 for lists kept before this field existed).
    #[serde(default)]
    format: u32,
    /// Fingerprint of the subscription CLI binary when this list was read,
    /// so external CLI updates invalidate the cache immediately.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    program_stamp: Option<String>,
}

impl CachedCatalog {
    /// A list just read, kept as this version made it.
    fn now(catalog: ProviderCatalog, program_stamp: Option<String>) -> Self {
        Self {
            at: Utc::now(),
            catalog,
            by: octet_core::VERSION.to_string(),
            format: CATALOG_FORMAT,
            program_stamp,
        }
    }
}

/// Whether a kept model list can be used without asking the program again:
/// it is young enough, has the current catalog format, and this very version
/// made it (another version may have read the program's answer differently).
fn catalog_fresh(
    at: DateTime<Utc>,
    by: &str,
    format: u32,
    now: DateTime<Utc>,
    version: &str,
    max_age: chrono::Duration,
) -> bool {
    format == CATALOG_FORMAT && by == version && now - at < max_age
}

fn catalog_timings() -> (chrono::Duration, Duration, Duration) {
    #[cfg(debug_assertions)]
    {
        let read_u64 = |name: &str, default: u64| {
            std::env::var(name).ok().and_then(|v| v.parse::<u64>().ok()).filter(|&n| n > 0).unwrap_or(default)
        };
        let max_age = chrono::Duration::seconds(read_u64(
            "OCTET_CATALOG_MAX_AGE_SECS",
            CATALOG_MAX_AGE_SECS as u64,
        ) as i64);
        let check_every =
            Duration::from_secs(read_u64("OCTET_CATALOG_CHECK_SECS", CATALOG_CHECK_EVERY.as_secs()));
        let retry_after =
            Duration::from_secs(read_u64("OCTET_CATALOG_RETRY_SECS", CATALOG_RETRY_AFTER.as_secs()));
        (max_age, check_every, retry_after)
    }
    #[cfg(not(debug_assertions))]
    {
        (chrono::Duration::seconds(CATALOG_MAX_AGE_SECS), CATALOG_CHECK_EVERY, CATALOG_RETRY_AFTER)
    }
}

struct Engine {
    paths: Paths,
    store: Store,
    inbox: mpsc::UnboundedSender<Msg>,
    threads: BTreeMap<String, ThreadSnapshot>,
    accounts: Vec<Account>,
    profiles: Vec<Profile>,
    settings: Settings,
    catalogs: BTreeMap<String, CachedCatalog>,
    discovering: HashSet<String>,
    /// Subscription providers whose installed CLI binary stamp is currently
    /// being checked off the loop to detect external updates.
    checking_stamps: HashSet<String>,
    /// Last failed automatic catalog refresh per provider (backoff so an
    /// unreachable CLI or API is not retried every tick).
    catalog_failed: HashMap<String, Instant>,
    /// Last forced catalog refresh triggered by a refused/unknown-model error
    /// per provider (throttled so repeated errors do not spam refreshes).
    refused_catalog_refresh: HashMap<String, Instant>,
    /// Last automatic failover return-to-primary per thread (10-minute cooldown
    /// to prevent thrashing).
    last_primary_return: HashMap<String, Instant>,
    catalog_max_age: chrono::Duration,
    catalog_check_every: Duration,
    catalog_retry_after: Duration,
    next_catalog_check: Instant,
    uis: HashMap<u64, Ui>,
    runners: HashMap<String, Slot>,
    /// Threads whose runner waits to be started, in the order they were
    /// asked for: starting one starts a vendor program, which is heavy, so
    /// only `start_limit` are starting at a time.
    start_queue: VecDeque<String>,
    start_limit: usize,
    /// The terminals that are open, by id.
    terminals: HashMap<String, terminal::Terminal>,
    /// The browser's helper, and what windows and the AI ask of it.
    browser: browser::Browsers,
    /// Opt-in desktop Computer Use subsystem (control lock, live preview
    /// streaming, safety rules, and AI tools; see `computer` & `computer_tools`).
    computer: computer::Computer,
    /// The sign-ins that are under way, by id.
    sign_ins: HashMap<String, sign_in::SignIn>,
    /// Clones under way, by their id.
    clones: HashMap<String, projects::Clone>,
    /// What making a thread's copy ready said, until the thread's worker is
    /// handed its next message (see `ready`).
    copy_lines: HashMap<String, Vec<EventKind>>,
    /// The named requests that are remembered, so that sending one again
    /// does nothing a second time.
    journal: repeat::Journal,
    /// When each working thread began its current turn.
    turn_started: HashMap<String, Instant>,
    /// Recent `notify_user` timestamps per thread (rate-limit window, in memory only).
    notice_times: HashMap<String, VecDeque<Instant>>,
    /// Active delegated helpers watched for prolonged silence (default 10 min).
    helper_watch: HashMap<String, delegate::HelperWatch>,
    /// In-memory approval state for cross-machine `delegate` (see `delegate.rs`).
    remote_delegate: delegate::RemoteDelegateState,
    /// Threads currently being force-stopped: if the runner has not reported
    /// `Idle` by the deadline (3 seconds), the engine kills the runner PID tree.
    force_stopping: HashMap<String, Instant>,
    /// Threads that emitted `EventKind::Compacted` during their current turn,
    /// so `TurnCompleted` never triggers an infinite auto-compact loop.
    saw_compacted: HashSet<String>,
    /// Threads for which the engine just initiated an automatic compaction.
    auto_compacting: HashSet<String>,
    /// Threads for which the engine sent `RunnerCommand::Compact` and is waiting
    /// for the runner to acknowledge compaction (suppresses stale pre-compact
    /// `Idle` states from a runner that just connected or finished a turn).
    compact_pending: HashMap<String, chrono::DateTime<Utc>>,
    /// Claude account ids for which `CLAUDE_CODE_ENTRYPOINT` is omitted on
    /// subsequent starts after a Console API-credit rejection (in memory only).
    claude_omit_entrypoint: HashSet<String>,
    /// Threads that were just told there is nothing left to carry on with;
    /// the failure that follows needs no second alert. With the text of the
    /// usage alert, until it is known whether Octet waits to carry on.
    out_of_usage: HashMap<String, Option<String>>,
    /// Carrying on by itself after a limit, an overload or a lost connection.
    carry: carry_on::CarryOn,
    /// Threads whose folder is being made ready for a message, each with
    /// the messages that arrived for it meanwhile.
    preparing: HashMap<String, Vec<(Reply, Request)>>,
    /// Archived threads whose copy goes once their workers have left.
    cleanups: HashSet<String>,
    /// Copies being removed right now; set to true to call the removal off.
    removals: HashMap<String, Arc<AtomicBool>>,
    /// Threads being deleted, and what is left of deleted ones on disk.
    deletions: delete::Deletions,
    /// The projects' records, and projects being removed.
    projects: project_pages::Projects,
    /// Who asked for which project's work, and the Merge alls under way
    /// (see `project_merge`), in memory only.
    merge: project_merge::ProjectMerge,
    /// The GitHub accounts, who asked for them, and when each project was
    /// last fetched (see `github`).
    github: github::Github,
    /// A project's servers, the keys the person opened, and Octet's open
    /// questions about them (see `project_servers`).
    servers: project_servers::Servers,
    /// The person's named secrets, their lock (opened: in memory only) and
    /// the changes waiting their turn (see `secrets`).
    secrets: secrets::Secrets,
    /// The threads' open questions with choices, as their runners say,
    /// and Octet's own waiting for an answer (see `questions`).
    questions: questions::Questions,
    /// A finished turn shorter than this is not worth an alert.
    alert_after: Duration,
    /// Last time a window at this computer reported desktop activity
    /// (`Request::DesktopActive`). Phone alerts pause for `desktop_active_window`.
    last_desktop_active: Option<Instant>,
    /// How long phone alerts pause after `Request::DesktopActive` (120 s;
    /// debug builds may override via `OCTET_DESKTOP_ACTIVE_SECS`).
    desktop_active_window: Duration,
    awake: KeepAwake,
    /// Cached AC power state (`on_ac_power()`), refreshed at most every 30s.
    ac_power_cache: Option<(Instant, bool)>,
    /// The messages Octet sends by itself on a schedule.
    automations: automation::Automations,
    /// The link to Octet Connect, when this computer is joined to one.
    link: connect::LinkWatch,
    /// What is remembered about the shared set's files between asks.
    shared: shared::Shared,
    /// This computer as it is part of a Connect, as last read.
    joined: Option<connect::Joined>,
    /// What the other machines said they are signed in to.
    elsewhere: signed_in::Elsewhere,
    /// The answer to `AccountsElsewhere` the windows were last told.
    elsewhere_said: Vec<octet_core::proto::AccountElsewhere>,
    /// The engine's own work on the key store, in order.
    keys: shared_secrets::KeyWork,
    /// Files being put here from another machine, piece by piece.
    uploads: attachments::Uploads,
    /// Projects being copied here from another machine, piece by piece.
    takes: project_send::Takes,
    /// Projects being packed on this computer, or finished packs waiting to be
    /// read and dropped (`Request::ProjectPack`).
    packs: HashMap<String, project_send::Pack>,
    /// Recordings a phone hands here to have them written down, held in
    /// memory only (see dictation).
    dictation: dictation::Dictation,
    /// Names and texts written by a small model (`written-names`).
    written: written::Written,
    /// The Codex accounts that share their conversations (`codex-shared`).
    codex_shared: codex_shared::CodexShared,
    /// The threads' branches and their pull requests, in memory only.
    pull: pull_requests::PullRequests,
    /// The subscriptions' programs, their versions and updates, in memory
    /// only.
    updates: provider_updates::ProviderUpdates,
    /// Accounts' limits being read without a thread, in memory only.
    usage_checks: usage_check::UsageChecks,
    /// Loopback port-forward tunnels owned by connected windows, in memory only.
    port_forwards: port_forward::PortForwards,
    /// Octet's own self-update state and automatic background checks.
    self_update: self_update::SelfUpdate,
    /// Total tracked spend per account in USD from finished turns, cached in
    /// memory so account views never query SQLite on the loop.
    account_costs: HashMap<String, f64>,
    started: Instant,
    reconciled: bool,
    next_cleanup: Instant,
    last_busy: Instant,
    last_tick_wall: DateTime<Utc>,
    last_tick_mono: Instant,
    last_net_sig: Option<String>,
    next_net_check: Instant,
    checking_net: bool,
    idle_timeout: Duration,
    stopping: bool,
    /// Set when this engine is stopping itself to hand over to a newly
    /// installed Octet version.
    restart_for_update: bool,
    /// Set when everything is being stopped (`Request::Quit`): the moment
    /// by which the engine leaves whether or not the workers have.
    quitting: Option<Instant>,
}

/// How many runners may be starting at once: half the processor's cores,
/// at least one. A debug build takes the number from `OCTET_RUNNER_STARTS`
/// (for the tests).
fn start_limit() -> usize {
    #[cfg(debug_assertions)]
    if let Some(number) =
        std::env::var("OCTET_RUNNER_STARTS").ok().and_then(|text| text.parse::<usize>().ok())
    {
        return number.max(1);
    }
    std::thread::available_parallelism().map_or(1, |cores| cores.get() / 2).max(1)
}

/// What accounts can be added for on this machine (`Request::Services`): the
/// same lists, in the same shape, as the desktop app's `app_info` gives its
/// own page.
fn services() -> Response {
    Response::Services {
        providers: octet_accounts::sign_in_providers()
            .into_iter()
            .map(|spec| octet_core::proto::ServiceProgram {
                id: spec.id.to_string(),
                name: spec.name.to_string(),
                several_accounts: spec.has_profiles(),
                untried: spec.untried,
                guided_sign_in: spec.guided_sign_in,
            })
            .collect(),
        api_providers: octet_backend::provider::API_PROVIDERS
            .iter()
            .map(|spec| octet_core::proto::ApiService {
                id: spec.id.to_string(),
                name: spec.name.to_string(),
                needs_base_url: spec.needs_base_url(),
            })
            .collect(),
    }
}

impl Engine {
    fn load(paths: Paths, inbox: mpsc::UnboundedSender<Msg>) -> Result<Self> {
        let store = Store::open(&paths.db())?;
        // A deletion an earlier engine did not finish: its rows go before
        // the threads are read, so that none comes back.
        let deletions = Engine::deletions_load(&store);
        let mut drafts = store.thread_drafts().unwrap_or_default();
        let threads = store
            .threads()?
            .into_iter()
            .map(|mut thread| {
                thread.draft = drafts.remove(&thread.meta.id);
                (thread.meta.id.clone(), thread)
            })
            .collect();
        // (A project's removal an earlier engine did not finish is found here.)
        let projects = project_pages::Projects::load(&store, &paths, &threads);
        let github = github::Github::load(&store);
        let servers = project_servers::Servers::load(&store);
        let secrets = secrets::Secrets::load(&store);
        let accounts = store.accounts()?;
        let account_costs = store.account_costs_usd().unwrap_or_default();
        let mut catalogs = BTreeMap::new();
        let known = octet_backend::provider::PROVIDERS
            .iter()
            .map(|spec| spec.id)
            .chain(octet_backend::provider::API_PROVIDERS.iter().map(|spec| spec.id));
        for id in known {
            if let Some(cached) = store.setting::<CachedCatalog>(&format!("catalog:{id}")) {
                catalogs.insert(id.to_string(), cached);
            }
        }
        let seconds = |name: &str, default: u64| {
            std::env::var(name).ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(default)
        };
        let idle_secs = seconds("OCTET_ENGINE_IDLE_SECS", 1800);
        // (One saved by an earlier version may list a row twice: it is
        // listed and routed by each row once.)
        let profiles = store
            .setting::<Vec<Profile>>("profiles")
            .unwrap_or_default()
            .into_iter()
            .map(octet_routing::route::tidy_profile)
            .collect();
        let settings = store.setting::<Settings>("settings").unwrap_or_default();
        // The guard's switch is a file the hooks look at (a small file,
        // before the loop runs).
        if let Err(err) = octet_core::guard::keep_switch(&paths.guard_off_file(), settings.guard) {
            eprintln!("could not set the guard's switch: {err}");
        }
        let automations = automation::Automations::load(&store);
        let elsewhere = signed_in::Elsewhere::load(&store);
        // (Before the loop runs: a small file.)
        let joined = connect::read_joined(&paths.connect_dir());
        let uploads = attachments::Uploads::start(&paths);
        let takes = project_send::Takes::start(&paths);
        // What one-off runs of an earlier engine left (a small folder).
        let _ = std::fs::remove_dir_all(paths.one_answer_dir());
        let dictation = dictation::Dictation::start(&paths);
        // A join of a Codex account that was stopped half-way is finished
        // (or undone) before any Codex starts (a few small files).
        let codex_shared = codex_shared::CodexShared::load(&paths, &accounts);
        let self_update = self_update::SelfUpdate::load(&paths);
        let updates = provider_updates::ProviderUpdates::load(&store);
        let (catalog_max_age, catalog_check_every, catalog_retry_after) = catalog_timings();
        let now_mono = Instant::now();
        let now_wall = Utc::now();
        let mut engine = Self {
            paths,
            store,
            inbox,
            threads,
            accounts,
            profiles,
            settings,
            catalogs,
            discovering: HashSet::new(),
            checking_stamps: HashSet::new(),
            catalog_failed: HashMap::new(),
            refused_catalog_refresh: HashMap::new(),
            last_primary_return: HashMap::new(),
            catalog_max_age,
            catalog_check_every,
            catalog_retry_after,
            next_catalog_check: Instant::now() + catalog_check_every,
            uis: HashMap::new(),
            runners: HashMap::new(),
            start_queue: VecDeque::new(),
            start_limit: start_limit(),
            terminals: HashMap::new(),
            browser: browser::Browsers::default(),
            computer: computer::Computer::new(),
            sign_ins: HashMap::new(),
            clones: HashMap::new(),
            copy_lines: HashMap::new(),
            journal: repeat::Journal::default(),
            turn_started: HashMap::new(),
            notice_times: HashMap::new(),
            helper_watch: HashMap::new(),
            remote_delegate: delegate::RemoteDelegateState::default(),
            force_stopping: HashMap::new(),
            saw_compacted: HashSet::new(),
            auto_compacting: HashSet::new(),
            compact_pending: HashMap::new(),
            claude_omit_entrypoint: HashSet::new(),
            out_of_usage: HashMap::new(),
            carry: carry_on::CarryOn::default(),
            preparing: HashMap::new(),
            cleanups: HashSet::new(),
            removals: HashMap::new(),
            deletions,
            projects,
            alert_after: Duration::from_secs(seconds("OCTET_NOTIFY_MIN_SECS", 20)),
            last_desktop_active: None,
            desktop_active_window: alert::desktop_active_window(),
            awake: KeepAwake::default(),
            ac_power_cache: None,
            automations,
            link: connect::LinkWatch::default(),
            shared: shared::Shared::default(),
            joined: None,
            elsewhere,
            elsewhere_said: Vec::new(),

            keys: shared_secrets::KeyWork::start(),
            uploads,
            takes,
            packs: HashMap::new(),
            dictation,
            written: written::Written::default(),
            codex_shared,
            pull: pull_requests::PullRequests::default(),
            merge: project_merge::ProjectMerge::default(),
            github,
            servers,
            secrets,
            questions: questions::Questions::default(),
            updates,
            usage_checks: usage_check::UsageChecks::default(),
            port_forwards: port_forward::PortForwards::default(),
            self_update,
            account_costs,
            started: now_mono,
            reconciled: false,
            next_cleanup: now_mono + FIRST_CLEANUP,
            last_busy: now_mono,
            last_tick_wall: now_wall,
            last_tick_mono: now_mono,
            last_net_sig: local_route_signature(),
            next_net_check: now_mono + NET_CHECK_EVERY,
            checking_net: false,
            idle_timeout: Duration::from_secs(idle_secs.max(1)),
            stopping: false,
            restart_for_update: false,
            quitting: None,
        };
        for provider in engine.connected_providers() {
            engine.check_or_refresh_catalog(&provider, false);
        }
        engine.backfill_usage();
        engine.sign_ins_sweep();
        engine.clones_sweep();
        // What a change of the secrets the last engine did not finish left
        // in the key store goes (in order with all key-store work).
        engine.secrets_start();
        engine.joined_now(joined);
        Ok(engine)
    }

    fn handle(&mut self, message: Msg) {
        match message {
            Msg::UiConnected { conn, tx, background } => {
                self.uis.insert(conn, Ui { tx, subscriptions: HashSet::new(), background });
            }
            Msg::UiLine { conn, line } => self.on_ui_line(conn, &line),
            Msg::UiGone { conn } => {
                self.uis.remove(&conn);
                self.terminal_window_gone(conn);
                self.browser_window_gone(conn);
                self.computer_window_gone(conn);
                self.port_forwards_gone(conn);
            }
            Msg::TerminalConnected { conn, info, tx } => self.on_terminal_connected(conn, info, tx),
            Msg::Terminal { conn, id, message } => self.on_terminal_message(conn, &id, message),
            Msg::TerminalGone { conn, id } => self.on_terminal_gone(conn, &id),
            Msg::BrowserConnected { conn, tx } => self.on_browser_connected(conn, tx),
            Msg::Browser { conn, message } => self.on_browser_message(conn, message),
            Msg::BrowserGone { conn } => self.on_browser_gone(conn),
            Msg::RunnerConnected { conn, thread, version, tx } => {
                self.on_runner_connected(conn, thread, version, tx)
            }
            Msg::Runner { conn, thread, message } => self.on_runner_message(conn, &thread, message),
            Msg::RunnerGone { conn, thread } => self.on_runner_gone(conn, &thread),
            Msg::Catalog { provider, result, program_stamp } => {
                self.discovering.remove(&provider);
                match result {
                    Ok(catalog) => {
                        self.catalog_failed.remove(&provider);
                        let cached = CachedCatalog::now(catalog, program_stamp);
                        let _ = self.store.set_setting(&format!("catalog:{provider}"), &cached);
                        self.catalogs.insert(provider, cached);
                    }
                    Err(err) => {
                        self.catalog_failed.insert(provider.clone(), Instant::now());
                        eprintln!("could not read the model list for {provider}: {err:#}");
                    }
                }
                self.broadcast(&Notification::Catalog(self.catalog_list()));
            }
            Msg::Then(then) => then(self),
        }
    }

    /// Wait `delay` away from this loop without blocking, then carry on here.
    pub(super) fn after_delay(&self, delay: Duration, then: impl FnOnce(&mut Engine) + Send + 'static) {
        let inbox = self.inbox.clone();
        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            let _ = inbox.send(Msg::Then(Box::new(then)));
        });
    }

    /// Do slow work (git, big files, the network) away from this loop, then
    /// carry on here with what it produced. Nothing else waits meanwhile.
    fn off_loop<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> Result<T> + Send + 'static,
        then: impl FnOnce(&mut Engine, Result<T>) + Send + 'static,
    ) {
        let inbox = self.inbox.clone();
        tokio::spawn(async move {
            let produced = match tokio::task::spawn_blocking(work).await {
                Ok(produced) => produced,
                Err(err) => {
                    eprintln!("[{}] work off the loop failed: {err}", Utc::now());
                    Err(anyhow!("Octet ran into a problem doing that. Details are in the logs folder."))
                }
            };
            let _ = inbox.send(Msg::Then(Box::new(move |engine| then(engine, produced))));
        });
    }

    /// Answer a request later: `work` runs off the loop, `finish` turns what
    /// it produced into the answer (and may change the engine's state).
    fn later<T: Send + 'static>(
        &self,
        reply: Reply,
        work: impl FnOnce() -> Result<T> + Send + 'static,
        finish: impl FnOnce(&mut Engine, Result<T>) -> Result<Response> + Send + 'static,
    ) {
        self.off_loop(work, move |engine, produced| {
            let result = finish(engine, produced);
            engine.answer(reply, result);
        });
    }

    fn tick(&mut self) {
        let now = Instant::now();
        let wall_now = Utc::now();
        let wall_delta = wall_now - self.last_tick_wall;
        let mono_delta = now.saturating_duration_since(self.last_tick_mono);
        self.last_tick_wall = wall_now;
        self.last_tick_mono = now;

        if let Some(limit) = self.quitting {
            // Everything was told to stop: leave once the workers have, or
            // when they have had long enough.
            if (self.runners.is_empty()
                && !self.has_terminals()
                && !self.has_browser_helper()
                && !self.updates_under_way())
                || now >= limit
            {
                self.stopping = true;
            }
            return;
        }

        if sleep_jump_detected(wall_delta, mono_delta) {
            eprintln!("[{wall_now}] engine detected sleep/wake jump; recycling idle provider runners");
            self.recycle_idle_provider_runners();
            self.next_net_check = now;
        }
        self.check_network_change(now);

        let stuck: Vec<String> = self
            .runners
            .iter()
            .filter(|(_, slot)| {
                matches!(slot.phase, Phase::Starting { since, pid: Some(_) }
                    if now.duration_since(since) > RUNNER_START_LIMIT)
            })
            .map(|(thread, _)| thread.clone())
            .collect();
        for thread in stuck {
            self.runners.remove(&thread);
            eprintln!("[{}] runner of {thread} did not connect", Utc::now());
            if self.deleting(&thread) || !self.threads.contains_key(&thread) {
                // Being deleted, or deleted: there is no failure to tell.
                continue;
            }
            self.thread_failed(
                &thread,
                "Octet could not start the background worker for this thread. Details are in the logs folder.",
            );
        }
        // A place in the start queue may have come free by time passing,
        // or by a runner's process ending before it connected.
        self.start_next_runners();

        if !self.reconciled && now.duration_since(self.started) > RECONNECT_GRACE {
            self.reconciled = true;
            let orphaned: Vec<String> = self
                .threads
                .values()
                .filter(|thread| thread.meta.status.is_busy() && !self.runners.contains_key(&thread.meta.id))
                .map(|thread| thread.meta.id.clone())
                .collect();
            for thread in orphaned {
                // The runner went away while there was no engine. The log
                // tells whether it finished what it was doing.
                let unfinished = turn_left_open(&self.paths.events_file(&thread));
                if let Some(snapshot) = self.threads.get_mut(&thread) {
                    snapshot.meta.status = if unfinished { ThreadStatus::Error } else { ThreadStatus::Idle };
                    snapshot.meta.compacting_since = None;
                    // Its open question went with it (its next runner writes
                    // that it was closed without an answer).
                    snapshot.meta.asks_question = false;
                }
                self.compact_pending.remove(&thread);
                self.saved(&thread);
            }
        }

        if now >= self.next_cleanup {
            self.remove_unused_versions(now);
        }

        self.check_automations();
        self.check_waits();
        self.check_helper_watch(now);
        self.check_remote_delegate();
        self.check_force_stopping(now);
        self.check_terminals(now);
        self.check_browser(now);
        self.check_computer(now);
        self.check_servers(now);
        self.check_secrets(now);
        self.check_link(now);
        self.check_uploads(now);
        self.check_takes(now);
        self.check_packs(now);
        self.check_dictations(now);
        self.check_codex_shared(now);
        self.deletions_go_on();
        // An update that waits for its program to be closed may run now;
        // whether each program can be updated changes as threads work.
        self.settle_updates();
        self.check_auto_provider_updates(now);
        self.tell_provider_versions();
        self.check_catalogs(now);
        self.check_self_update(now);

        // The computer stays awake for as long as any thread is working or
        // Computer Use / a sandbox is active (and on AC power when
        // `keep_awake_on_ac_only` is set). Active Computer Use also keeps the
        // display awake so screen sleep does not blank screenshots or break GUI input.
        let computer_active = self.computer.is_active();
        let working = self.threads.values().any(|thread| thread.meta.status.is_busy()) || computer_active;
        let ac = if self.settings.keep_awake && self.settings.keep_awake_on_ac_only && working {
            match self.ac_power_cache {
                Some((at, cached)) if now.duration_since(at) < Duration::from_secs(30) => cached,
                _ => {
                    let on_ac = crate::awake::on_ac_power();
                    self.ac_power_cache = Some((now, on_ac));
                    on_ac
                }
            }
        } else {
            true
        };
        let keep_awake_active =
            self.settings.keep_awake && working && (!self.settings.keep_awake_on_ac_only || ac);
        let awake_level = if !keep_awake_active {
            AwakeLevel::Off
        } else if computer_active {
            AwakeLevel::Display
        } else {
            AwakeLevel::System
        };
        self.awake.set_level(awake_level);

        // An automation that is switched on is a reason to stay: it could
        // not run otherwise.
        // So is an open terminal: something may be running in it, or active
        // Computer Use / a running sandbox.
        // And with the switch `stay-on` the engine never leaves by itself.
        // Nor while a thread waits to carry on by itself.
        if !self.uis.is_empty()
            || !self.runners.is_empty()
            || computer_active
            || self.automations.any_enabled()
            || self.any_waiting()
            || self.has_terminals()
            || !self.sign_ins.is_empty()
            || !self.clones.is_empty()
            || self.packs_under_way()
            || self.updates_under_way()
            || self.self_update.under_way()
            || self.deletions_under_way()
            || self.settings.stay_on
        {
            self.last_busy = now;
        } else if now.duration_since(self.last_busy) > self.idle_timeout {
            // Nobody is watching and nothing is running: no reason to stay.
            self.stopping = true;
        }
    }

    /// Delete installed versions that nothing runs from any more. Threads
    /// still working on an older version keep theirs until they move over.
    fn remove_unused_versions(&mut self, now: Instant) {
        let mut keep = vec![octet_core::version().to_string()];
        for slot in self.runners.values() {
            match &slot.phase {
                Phase::Connected { version, .. } => keep.push(version.clone()),
                // Not known yet which version this one runs: look again soon.
                Phase::Starting { .. } | Phase::Leaving { .. } => {
                    self.next_cleanup = now + Duration::from_secs(20);
                    return;
                }
            }
        }
        self.next_cleanup = now + CLEANUP_EVERY;
        for version in octet_update::install::remove_old_versions(&self.paths, &keep) {
            eprintln!("[{}] removed old version {version}", Utc::now());
        }
    }

    // ───────────────────────── windows ─────────────────────────

    fn on_ui_line(&mut self, conn: u64, line: &str) {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else { return };
        let Some(id) = value["id"].as_u64() else { return };
        let reply = Reply { conn, id, token: 0 };
        // A name for the request, when the window gave it one (see `repeat`).
        let name = match &value["request_id"] {
            serde_json::Value::Null => None,
            serde_json::Value::String(name) if repeat::valid_name(name) => Some(name.as_str()),
            _ => {
                let refused = anyhow!("A request's name must be 1 to 64 characters of text.");
                return self.answer(reply, Err(refused));
            }
        };
        match serde_json::from_value::<Request>(value["req"].clone()) {
            Ok(request) => {
                let reply = match name {
                    Some(name) => match self.named(reply, name, &request) {
                        Some(reply) => reply,
                        // Seen before: answered, or waiting for its answer.
                        None => return,
                    },
                    None => reply,
                };
                self.dispatch(reply, request)
            }
            Err(_) => self.answer(
                reply,
                Err(anyhow!(
                    "The running Octet engine is older than this window and does not know that action. \
                     Run `octet engine stop` and try again."
                )),
            ),
        }
    }

    /// Handle a request and answer it: now, or once slow work is done.
    fn dispatch(&mut self, reply: Reply, request: Request) {
        match self.begin(reply, request) {
            Ok(Some(response)) => self.answer(reply, Ok(response)),
            // The answer follows (see `later`).
            Ok(None) => {}
            Err(err) => self.answer(reply, Err(err)),
        }
    }

    /// Send the answer to a request, if its window is still connected.
    fn answer(&mut self, reply: Reply, result: Result<Response>) {
        if reply.token != 0 {
            self.settled(reply.token, &result);
        }
        let id = reply.id;
        let frame = match result {
            Ok(response) => EngineFrame::Response { id, ok: Some(response), err: None },
            Err(err) => EngineFrame::Response { id, ok: None, err: Some(format!("{err:#}")) },
        };
        if let Some(ui) = self.uis.get(&reply.conn) {
            push(&ui.tx, &frame);
        }
    }

    /// Start on a request. Those that need slow work first (git) are
    /// answered later and return `None` here; the rest are answered at once.
    fn begin(&mut self, reply: Reply, request: Request) -> Result<Option<Response>> {
        self.refuse_while_deleting(&request)?;
        self.refuse_new_thread_while_removing(&request)?;
        match request {
            Request::ThreadDelete { thread, worktree } => self.thread_delete(reply, &thread, worktree),
            Request::ThreadDeleteLook { thread } => self.thread_delete_look(reply, &thread),
            Request::ProjectList {} => self.project_list(reply),
            Request::ProjectSet { dir, name, pinned, check } => {
                self.project_set(reply, dir, name, pinned, check)
            }
            Request::ProjectWork { dir } => self.project_work(reply, dir),
            Request::ThreadUpdate { thread, leave_open } => self.thread_update(reply, &thread, leave_open),
            Request::ThreadUpdateUndo { thread } => self.thread_update_undo(reply, &thread),
            Request::ProjectMergeAll { dir, threads } => self.project_merge_all(reply, dir, threads),
            Request::ProjectPush { dir } => self.project_push(reply, dir),
            Request::ProjectPull { dir } => self.project_pull(reply, dir),
            Request::GithubAccounts {} => self.github_accounts(reply),
            Request::GithubLogins {} => self.github_logins(reply),
            Request::GithubAccountAdd { id, label, host, login, kind } => {
                self.github_account_add(reply, id, label, host, login, kind)
            }
            Request::GithubAccountRemove { id } => self.github_account_remove(reply, &id),
            Request::GithubRepositories { account, search } => {
                self.github_repositories(reply, &account, search)
            }
            Request::ProjectRepositorySet { dir, repository, host, account } => {
                self.project_repository_set(reply, dir, repository, host, account)
            }
            Request::ProjectRepositoryCreate { dir, name, private, account } => {
                self.project_repository_create(reply, dir, name, private, account)
            }
            Request::ProjectRemove { dir, files } => self.project_remove(reply, dir, files),
            Request::ProjectRelocate { from, to } => self.project_relocate(reply, from, to),
            Request::Send { ref thread, .. } | Request::Steer { ref thread, .. } => {
                let thread = thread.clone();
                self.message(reply, thread, request)
            }
            // (A thread without a project folder has nothing to copy.)
            Request::ThreadCreate { isolation: Some(Isolation::Copy), ref project_dir, .. }
                if !project_dir.as_os_str().is_empty() =>
            {
                self.create_with_copy(reply, request)
            }
            Request::SetIsolation { thread, isolation } => self.set_isolation(reply, thread, isolation),
            Request::ThreadPromoteWorktree { thread } => self.promote_worktree(reply, thread),
            Request::Diff { thread, from, to } => self.git(reply, &thread, workspace::Git::Diff { from, to }),
            Request::Commit { thread, message } => self.git(reply, &thread, workspace::Git::Commit(message)),
            Request::Push { thread } => self.git(reply, &thread, workspace::Git::Push),
            Request::PullRequest { thread, title } => {
                self.git(reply, &thread, workspace::Git::PullRequest(title))
            }
            Request::PullRequestDetails { thread } => self.pull_request_details_asked(reply, thread),
            Request::PullRequestRerunFailed { thread, run_ids } => {
                self.pull_request_rerun_failed_asked(reply, thread, run_ids)
            }
            Request::PrCheckLog { thread, run_id } => {
                self.pull_request_check_log_asked(reply, thread, run_id)
            }
            Request::Merge { thread } => self.git(reply, &thread, workspace::Git::Merge),
            Request::Fork { thread, seq } => self.fork(reply, &thread, seq),
            Request::ThreadSideCreate { thread, target, account, profile } => {
                self.create_side_thread(reply, &thread, target, account, profile)
            }
            Request::Search { query, include_archived } => self.search(reply, &query, include_archived),
            Request::Export { thread } => self.export(reply, &thread),
            Request::Importable { source } => self.importable(reply, source),
            Request::Import { source, id } => self.import(reply, source, id),
            Request::AutomationRun { id } => self.automation_run(reply, &id),
            Request::McpServers { project_dir } => self.mcp_servers(reply, project_dir),
            Request::McpTest { name, project_dir } => self.mcp_test(reply, name, project_dir),
            Request::TerminalOpen { thread, cols, rows } => {
                self.terminal_open(reply, thread, cols, rows).map(|()| None)
            }
            Request::SignInTerminal { provider, cols, rows } => {
                self.sign_in_terminal_open(reply, &provider, cols, rows).map(|()| None)
            }
            Request::SetSettings { settings }
                if settings.start_with_computer != self.settings.start_with_computer
                    || settings.stay_on != self.settings.stay_on =>
            {
                self.set_with_the_system(reply, settings)
            }
            Request::SignInStart { provider, label, device, account, code_free, again } => {
                self.sign_in_start(reply, &provider, label, device, account, code_free, again)
            }
            Request::AccountRemove { account } => self.account_remove(reply, &account).map(|()| None),
            Request::UsageCheck { account } => self.usage_check(reply, account),
            Request::ProviderInstall { provider } => self.provider_install(reply, &provider),
            Request::OctetUpdateCheck { now } => self.octet_update_check(reply, now),
            Request::OctetUpdate {} => self.octet_update(reply),
            Request::Folders { path } => self.folders(reply, path),
            Request::ProjectOrigin { cwd } => self.project_origin(reply, cwd),
            Request::ProjectTake { id, index, last, data, about, into } => {
                self.project_take(reply, project_send::Piece { id, index, last, data, about, into })
            }
            Request::SharedList {} => self.shared_list(reply),
            Request::SharedGet { keys } => self.shared_get(reply, keys),
            Request::SharedApply { items } => self.shared_apply(reply, items),
            Request::AttachmentPut { id, name, index, last, data } => {
                self.attachment_put(reply, attachments::Piece { id, name, index, last, data })
            }
            Request::AttachmentGet { thread, path, offset } => {
                self.attachment_get(reply, thread, path, offset)
            }
            Request::ThreadAdopt { project_dir, title, from, messages } => {
                self.adopt(reply, project_dir, title, from, messages)
            }
            Request::DictationPut { id, index, data } => self.dictation_put(reply, id, index, data),
            Request::DictationWrite { id, place, language, words } => {
                self.dictation_write(reply, id, place, language, words)
            }
            Request::DictationStop { id } => self.dictation_stop(reply, id),
            Request::DictationCleanup { text, thread, words } => {
                self.dictation_cleanup(reply, text, thread, words)
            }
            Request::SpeechModels {} => self.speech_models(reply),
            Request::CloudSpeechModels {} => self.cloud_speech_models(reply),
            request @ (Request::BrowserOpen { .. }
            | Request::BrowserTabs { .. }
            | Request::BrowserAttach { .. }
            | Request::BrowserDetach { .. }
            | Request::BrowserAck { .. }
            | Request::BrowserInput { .. }
            | Request::BrowserControl { .. }
            | Request::BrowserGo { .. }
            | Request::BrowserClose { .. }
            | Request::BrowserSet { .. }
            | Request::BrowserDialog { .. }
            | Request::BrowserFind { .. }
            | Request::BrowserFindStop { .. }
            | Request::BrowserShot { .. }
            | Request::BrowserServers { .. }
            | Request::BrowserKeep { .. }
            | Request::BrowserForget { .. }
            | Request::BrowserStatus {}
            | Request::BrowserInstall {}
            | Request::BrowserInstallCancel {}
            | Request::BrowserRemove {}) => self.browser_request(reply, request),
            Request::BrowserTool { thread, tool, input } => self.browser_tool(reply, thread, tool, input),
            Request::ComputerStatus {} => self.computer_status(reply),
            Request::ComputerWindows { thread, include_virtual } => {
                self.computer_windows(reply, thread, include_virtual)
            }
            Request::ComputerState { thread } => self.computer_state(&thread).map(Some),
            Request::ComputerFollow { thread, window, width, height } => {
                self.computer_follow(reply.conn, thread, window, width, height).map(Some)
            }
            Request::ComputerUnfollow { thread } => self.computer_unfollow(reply.conn, &thread).map(Some),
            Request::ComputerFrameAck { thread, seq } => {
                self.computer_frame_ack(reply.conn, &thread, seq).map(Some)
            }
            Request::ComputerControl { thread, control } => {
                self.computer_control(reply.conn, thread, control).map(Some)
            }
            Request::ComputerInput { thread, window, input } => {
                self.computer_input(reply.conn, reply, thread, window, input)
            }
            Request::ComputerSandbox { sandbox } => self.computer_sandbox(reply.conn, reply, sandbox),
            Request::ComputerTool { thread, name, input } => self.computer_tool(reply, thread, name, input),
            Request::PortOpen { port } => self.port_open(reply, port),
            Request::PortWrite { tunnel, data } => self.port_write(reply.conn, &tunnel, &data).map(Some),
            Request::PortClose { tunnel } => self.port_close(reply.conn, &tunnel).map(Some),
            Request::Servers { project } => self.servers_list(reply, project),
            Request::ServerAdd { project, name, host, port, user, note, rule, make, locked, id, key } => {
                self.server_add(reply, project, name, host, port, user, note, rule, make, locked, id, key)
            }
            Request::ServerRemove { id } => self.server_remove(reply, &id),
            Request::ServerUnlock { id, passphrase } => self.server_unlock(reply, &id, passphrase.0),
            Request::ServerTool { thread, tool, input } => self.server_tool(reply, thread, tool, input),
            Request::Secrets {} => self.secrets_list(reply),
            Request::SecretAdd { name, note, rule, value } => {
                self.secret_add(reply, name, note, rule, value.0)
            }
            Request::SecretSet { name, value } => self.secret_set(reply, name, value.0),
            Request::SecretChange { name, note, rule } => self.secret_change(reply, name, note, rule),
            Request::SecretRemove { name } => self.secret_remove(reply, name),
            Request::SecretUnlock { passphrase } => self.secret_unlock(reply, passphrase.0),
            Request::SecretLock {} => self.secret_lock(),
            Request::SecretPassphrase { old, new } => {
                self.secret_passphrase(reply, old.map(|old| old.0), new.map(|new| new.0))
            }
            Request::SecretTool { thread, tool, input } => self.secret_tool(reply, thread, tool, input),
            Request::SecretAskOnce { name, passphrase } => self.secret_ask_once(reply, name, passphrase.0),
            Request::AskTool { thread, input } => self.ask_tool(reply, thread, input),
            Request::DelegateRemoteApprove { thread, machine_id, machine_name, summary, detail } => {
                self.approve_remote_delegate(reply, &thread, machine_id, machine_name, summary, detail)
            }
            Request::Answer { thread, question_id, answers, dismissed } => {
                self.answer_question(thread, question_id, answers, dismissed).map(Some)
            }
            Request::Propose { thread, what } => self.propose(reply, &thread, what),
            request => self.request(reply.conn, request).map(Some),
        }
    }

    /// The requests that are answered at once.
    fn request(&mut self, conn: u64, request: Request) -> Result<Response> {
        match request {
            Request::ThreadCreate { project_dir, target, account, permission, title, profile, isolation } => {
                let id = octet_core::new_id();
                // No folder named: a thread without a project, which gets an
                // empty folder of its own and always works in it itself.
                let no_project = project_dir.as_os_str().is_empty();
                self.refuse_while_removing(&project_dir)?;
                let explicit_isolation = isolation;
                let (project_dir, isolation) = if no_project {
                    (new_chat_folder(&self.paths, &id)?, Isolation::Folder)
                } else {
                    (existing_dir(&project_dir)?, isolation.unwrap_or_default())
                };
                // A profile asked for by name; or, when nothing at all was
                // chosen, the one new threads were last started on.
                let profile = match profile {
                    Some(alias) => Some(self.profile(&alias)?.alias.clone()),
                    None if target.is_none() && account.is_none() => self.last_profile(),
                    None => None,
                };
                let explicit_target = target.is_some();
                let explicit_account = account.is_some();
                let (target, account) = match &profile {
                    Some(alias) => {
                        let start = self.profile_start(alias)?;
                        (start.target, Some(start.account))
                    }
                    None => {
                        let target = match target {
                            Some(target) => target,
                            None => self.default_target(),
                        };
                        let account = match account {
                            Some(id) => {
                                // (Another machine's id stands for the same account here.)
                                let found = self.account_here(&id)?;
                                if found.provider != target.provider {
                                    bail!(
                                        "That account belongs to {}, not {}.",
                                        found.provider,
                                        target.provider
                                    );
                                }
                                Some(found.id.clone())
                            }
                            None => self.last_account_for(&target.provider),
                        };
                        (target, account)
                    }
                };
                let explicit_permission = permission;
                let permission = permission
                    .or_else(|| self.store.setting::<PermissionMode>("default_permission"))
                    .unwrap_or_default();
                if let Some(mode) = explicit_permission {
                    let _ = self.store.set_setting("default_permission", &mode);
                }
                if !no_project {
                    if let Some(iso) = explicit_isolation {
                        let _ = self.store.set_setting("default_isolation", &iso);
                    }
                }
                if profile.is_some() {
                    let _ = self.store.set_setting("last_profile", &profile);
                } else {
                    if explicit_target {
                        let _ = self.store.set_setting("last_target", &target);
                        let _ = self.store.set_setting("last_profile", &None::<String>);
                    }
                    if explicit_account {
                        let _ = self.store.set_setting("last_account", &account);
                    } else if explicit_target {
                        let same = self
                            .store
                            .setting::<Option<String>>("last_account")
                            .flatten()
                            .is_some_and(|id| self.account(&id).is_ok_and(|a| a.provider == target.provider));
                        if !same {
                            let _ = self.store.set_setting("last_account", &None::<String>);
                        }
                    }
                }
                let now = Utc::now();
                let meta = ThreadMeta {
                    id,
                    title: title
                        .filter(|t| !t.trim().is_empty())
                        .unwrap_or_else(|| DEFAULT_TITLE.to_string()),
                    project_dir,
                    target,
                    account,
                    permission,
                    status: ThreadStatus::Idle,
                    backend_sessions: BTreeMap::new(),
                    archived: false,
                    parent: None,
                    profile,
                    agent: None,
                    read_only: false,
                    isolation,
                    workspace: None,
                    pinned: false,
                    automation: None,
                    unread: false,
                    created_at: now,
                    updated_at: now,
                    carried_on: 0,
                    waiting: None,
                    title_auto: false,
                    no_project,
                    asks_question: false,
                    last_stop: None,
                    extra_dirs: Vec::new(),
                    side_of: None,
                    side_history_seq: None,
                    muted: false,
                    failed_over_from: None,
                    last_turn_completed_at: None,
                    compacting_since: None,
                    remote_helpers: Vec::new(),
                };
                let id = meta.id.clone();
                self.threads.insert(
                    id.clone(),
                    ThreadSnapshot { meta, queue: Vec::new(), usage: None, queue_held: false, draft: None },
                );
                self.saved(&id);
                Ok(Response::Thread(self.thread(&id)?.clone()))
            }
            Request::ThreadList { include_archived } => {
                let mut threads: Vec<ThreadSnapshot> =
                    self.threads.values().filter(|t| include_archived || !t.meta.archived).cloned().collect();
                // Pinned ones first, then the most recently used.
                threads
                    .sort_by_key(|thread| (!thread.meta.pinned, std::cmp::Reverse(thread.meta.updated_at)));
                Ok(Response::Threads(threads))
            }
            Request::ThreadSubscribe { thread, from_seq } => {
                // Opening a thread is looking at it.
                self.looked_at(&thread);
                let snapshot = self.thread(&thread)?.clone();
                // Subscribe first, read second: an event that lands in between
                // arrives twice (and is dropped by its number) rather than never.
                if let Some(ui) = self.uis.get_mut(&conn) {
                    ui.subscriptions.insert(thread.clone());
                }
                let events = eventlog::read(&self.paths.events_file(&thread), from_seq)?;
                Ok(Response::Subscribed { thread: snapshot, events })
            }
            Request::ThreadUnsubscribe { thread } => {
                if let Some(ui) = self.uis.get_mut(&conn) {
                    ui.subscriptions.remove(&thread);
                }
                Ok(Response::Ok)
            }
            Request::Send { thread, text, attachments, wait_for_helpers, from_thread, from_title } => {
                if text.trim().is_empty() {
                    bail!("There is nothing to send.");
                }
                self.route(&thread)?;
                let signed_out_wait = if self.is_carry_sending(&thread) {
                    None
                } else {
                    let meta = self.thread(&thread)?.meta.clone();
                    self.thread_is_signed_out(&meta)
                };
                let hold = signed_out_wait.is_some();
                let from_other = from_thread.is_some();
                // Octet carrying on by itself, or the user (which ends a wait,
                // unless the thread is waiting on a signed-out account).
                // Messages from another thread (`thread_send`) and automatic
                // carry-on messages (`by_octet`) never clear the human's unsent draft.
                let by_octet = if hold || from_other { false } else { self.sent_by_octet(&thread) };
                // What the profile passed over on this machine is said once,
                // at the start of the turn (a message that waits in the queue
                // starts no turn of its own here).
                let idle = !hold && self.thread(&thread)?.meta.status == ThreadStatus::Idle;
                let note = if idle { self.skipped_note(&thread) } else { None };
                let snapshot = self.thread_mut(&thread)?;
                if let Some(waiting) = signed_out_wait {
                    if snapshot.meta.waiting.as_ref().is_none_or(|w| w.reason != octet_core::model::WaitReason::SignedOut) {
                        snapshot.meta.waiting = Some(waiting);
                    }
                }
                let first_line = snapshot.meta.title == DEFAULT_TITLE;
                if first_line {
                    snapshot.meta.title = title_from(&text);
                    snapshot.meta.title_auto = true;
                }
                snapshot.meta.updated_at = Utc::now();
                let project_dir = snapshot.meta.project_dir.clone();
                if first_line {
                    self.named_from_first_line(&thread);
                }
                self.saved(&thread);
                // `/name …` for one of the user's commands or a skill is
                // written out for the AI; the conversation keeps what was typed.
                let prompt = self.written_out(&project_dir, &text);
                // A session that starts with this message is told the rules,
                // notes and skills as they are now.
                self.refresh_instructions(&thread);
                // (The files were looked at before this; see `message`.)
                let attachments = attachments.into_iter().map(Attachment::of).collect();
                // What making the thread's copy ready said comes first.
                let lines = self.copy_lines.remove(&thread).unwrap_or_default();
                let send = RunnerCommand::Send {
                    text,
                    prompt,
                    attachments,
                    lines,
                    note,
                    by_octet,
                    hold,
                    wait_for_helpers,
                    from_thread,
                    from_title,
                };
                self.command_runner(&thread, send, true)?;
                if !from_other && !by_octet {
                    self.clear_thread_draft(&thread);
                }
                Ok(Response::Ok)
            }
            Request::Steer { thread, queue_id, text, attachments, from_thread, from_title } => {
                self.route(&thread)?;
                if from_thread.is_none() {
                    self.user_spoke(&thread);
                }
                // A queued message brings the files it was queued with.
                let attachments = match queue_id {
                    Some(_) => Vec::new(),
                    None => attachments.into_iter().map(Attachment::of).collect(),
                };
                self.command_runner(
                    &thread,
                    RunnerCommand::Steer { queue_id, text, attachments, from_thread, from_title },
                    true,
                )?;
                Ok(Response::Ok)
            }
            Request::NotifyUser { thread, title, text, urgent } => {
                self.notify_user(&thread, title, text, urgent)
            }
            Request::Dequeue { thread, queue_id } => {
                self.thread(&thread)?;
                self.command_runner(&thread, RunnerCommand::Dequeue { queue_id }, true)?;
                Ok(Response::Ok)
            }
            Request::ResumeQueue { thread } => {
                if !self.thread(&thread)?.queue_held {
                    bail!("Nothing in this thread's queue is being held back.");
                }
                if self
                    .thread(&thread)?
                    .meta
                    .waiting
                    .as_ref()
                    .is_some_and(|w| w.reason == octet_core::model::WaitReason::SignedOut)
                {
                    bail!("Sign in again first, then Octet will carry on.");
                }
                self.refuse_start_while_merging(&thread)?;
                self.route(&thread)?;
                self.user_spoke(&thread);
                self.command_runner(&thread, RunnerCommand::ResumeQueue, true)?;
                Ok(Response::Ok)
            }
            Request::EditQueued { thread, queue_id, text } => {
                if text.trim().is_empty() {
                    bail!("There is nothing to send.");
                }
                let snapshot = self.thread(&thread)?;
                if !snapshot.queue.iter().any(|queued| queued.id == queue_id) {
                    bail!("That message has already been sent, so it can no longer be changed.");
                }
                let project_dir = snapshot.meta.project_dir.clone();
                // As when it was sent: a `/command` is written out for the AI.
                let prompt = self.written_out(&project_dir, &text);
                self.command_runner(&thread, RunnerCommand::EditQueued { queue_id, text, prompt }, true)?;
                Ok(Response::Ok)
            }
            Request::Interrupt { thread } => {
                self.thread(&thread)?;
                // Stopping a thread stops the sub-agents working for it too.
                for child in self.children(&thread) {
                    self.command_runner(&child, RunnerCommand::Interrupt, false)?;
                    self.secrets_stop(&child);
                }
                self.command_runner(&thread, RunnerCommand::Interrupt, false)?;
                // A command with secrets is ended with the turn.
                self.secrets_stop(&thread);
                self.cancel_wait(&thread, Some("You stopped the thread, so Octet will not carry on by itself."));
                Ok(Response::Ok)
            }
            Request::ThreadForceStop { thread } => self.force_stop_thread(&thread),
            Request::ContinueNow { thread } => self.continue_now(&thread),
            Request::SetWaitAutoContinue { thread, auto_continue } => {
                self.set_wait_auto_continue(&thread, auto_continue)
            }
            Request::CancelWait { thread } => {
                let meta = self.thread(&thread)?.meta.clone();
                if meta.waiting.as_ref().is_some_and(|w| w.reason == octet_core::model::WaitReason::SignedOut) {
                    let account_id = meta.account.clone().or_else(|| {
                        self.accounts
                            .iter()
                            .find(|account| {
                                account.provider == meta.target.provider
                                    && account.kind == AccountKind::Subscription
                            })
                            .map(|account| account.id.clone())
                    });
                    if let Some(account_id) = account_id {
                        if self.usage_checks.signed_out.remove(&account_id) {
                            self.accounts_changed();
                        }
                    }
                }
                self.cancel_wait(&thread, Some("Octet will not carry on by itself: the wait was cancelled."));
                Ok(Response::Ok)
            }
            Request::Approve { thread, approval_id, decision } => {
                self.thread(&thread)?;
                self.command_runner(&thread, RunnerCommand::Approve { approval_id, decision }, false)?;
                Ok(Response::Ok)
            }
            Request::SetTarget { thread, target } => {
                let first = self.first_account(&target.provider);
                let current = self.thread(&thread)?.meta.account.clone();
                let keeps_account = current
                    .as_ref()
                    .is_some_and(|id| self.account(id).is_ok_and(|a| a.provider == target.provider));
                let _ = self.store.set_setting("last_target", &target);
                let _ = self.store.set_setting("last_profile", &None::<String>);
                if !keeps_account {
                    let _ = self.store.set_setting("last_account", &None::<String>);
                }
                let snapshot = self.thread_mut(&thread)?;
                snapshot.meta.target = target;
                // Choosing one model takes the thread off its profile and cancels any failover auto-return.
                snapshot.meta.profile = None;
                snapshot.meta.failed_over_from = None;
                if !keeps_account {
                    snapshot.meta.account = first;
                }
                self.settings_changed(&thread);
                self.moved_while_waiting(&thread);
                Ok(Response::Thread(self.thread(&thread)?.clone()))
            }
            Request::SetAccount { thread, account } => {
                let meta = self.thread(&thread)?.meta.clone();
                let mut new_target = None;
                let mut keeps_profile = meta.profile.is_some();
                // Another machine's id stands for the same account here.
                let account = match &account {
                    Some(id) => Some(self.account_here(id)?.id.clone()),
                    None => None,
                };
                if let Some(id) = &account {
                    let found = self.account(id)?;
                    if found.provider != meta.target.provider {
                        // Picking an account of another provider moves the
                        // thread to that provider.
                        new_target = Some(self.provider_default(&found.provider));
                    }
                    // A profile only stays when it may use that account for
                    // the model the thread is on.
                    keeps_profile = keeps_profile
                        && new_target.is_none()
                        && self
                            .plan(&thread)
                            .is_some_and(|plan| plan.covers(&self.accounts, &meta.target, id));
                }
                let _ = self.store.set_setting("last_account", &account);
                if let Some(ref target) = new_target {
                    let _ = self.store.set_setting("last_target", target);
                    let _ = self.store.set_setting("last_profile", &None::<String>);
                } else if !keeps_profile {
                    let _ = self.store.set_setting("last_profile", &None::<String>);
                }
                let snapshot = self.thread_mut(&thread)?;
                snapshot.meta.account = account;
                snapshot.meta.failed_over_from = None;
                if let Some(target) = new_target {
                    snapshot.meta.target = target;
                }
                if !keeps_profile {
                    snapshot.meta.profile = None;
                }
                self.settings_changed(&thread);
                self.moved_while_waiting(&thread);
                Ok(Response::Thread(self.thread(&thread)?.clone()))
            }
            Request::SetPermission { thread, mode } => {
                self.thread_mut(&thread)?.meta.permission = mode;
                let _ = self.store.set_setting("default_permission", &mode);
                self.settings_changed(&thread);
                // Which sites its pages may go to follows the mode (Full auto: any).
                self.browser_gate(&thread, true);
                Ok(Response::Thread(self.thread(&thread)?.clone()))
            }
            Request::Rename { thread, title } => {
                let title = title.trim();
                if title.is_empty() {
                    bail!("A thread needs a name.");
                }
                self.retitle(&thread, title, true)?;
                Ok(Response::Thread(self.thread(&thread)?.clone()))
            }
            Request::Archive { thread, archived } => {
                self.thread(&thread)?;
                // Sub-agent threads go where their parent goes.
                let mut all = self.children(&thread);
                all.push(thread.clone());
                for id in all {
                    if archived {
                        self.cancel_wait(&id, Some("The thread was archived, so Octet will not carry on by itself."));
                    }
                    let entry = self.thread_mut(&id)?;
                    entry.meta.archived = archived;
                    let busy = entry.meta.status.is_busy();
                    self.saved(&id);
                    // An archived thread needs no worker standing by.
                    if archived && !busy {
                        self.command_runner(&id, RunnerCommand::Shutdown, false)?;
                    }
                    // Nor its terminals, nor its browser's tabs.
                    if archived {
                        self.close_terminals(Some(&id));
                        self.browser_thread_archived(&id);
                        self.computer_thread_archived(&id);
                    }
                }
                if archived {
                    self.put_away(&thread);
                } else {
                    self.keep_copy(&thread);
                }
                Ok(Response::Thread(self.thread(&thread)?.clone()))
            }
            Request::AccountList => Ok(Response::Accounts(self.shown_accounts())),
            Request::AccountAdd { provider, kind, label, id, profile_dir, identity, base_url } => {
                let base_url = check_new_account(&provider, kind, base_url)?;
                let account = self.add_account(Account {
                    id: id.unwrap_or_else(octet_core::new_id),
                    provider,
                    kind,
                    label: label.trim().to_string(),
                    profile_dir,
                    identity,
                    usage: Vec::new(),
                    exhausted_until: None,
                    paused: false,
                    base_url,
                    created_at: Utc::now(),
                    limit_resets_at: None,
                    sharing: None,
                    usage_checked_at: None,
                    usage_check: false,
                    plan: None,
                    spend: None,
                    signed_out: false,
                    usage_check_failed: false,
                })?;
                // (What the other machines are told of it goes from `add_account`.)
                Ok(Response::Account(account))
            }
            Request::AccountsElsewhere {} => Ok(Response::AccountsElsewhere(self.accounts_elsewhere())),
            Request::Services {} => Ok(services()),
            Request::AccountRename { account, label } => {
                let label = label.trim().to_string();
                if label.is_empty() {
                    bail!("An account needs a name.");
                }
                let found = self
                    .accounts
                    .iter_mut()
                    .find(|existing| existing.id == account)
                    .ok_or_else(|| anyhow!("There is no such account."))?;
                found.label = label;
                self.store.put_account(found)?;
                self.accounts_changed();
                // API-key accounts are the same on all the person's machines,
                // and the others are told what this one is signed in to.
                self.shared_changed();
                self.elsewhere_changed();
                Ok(Response::Ok)
            }
            Request::Catalog { refresh } => {
                for provider in self.connected_providers() {
                    self.check_or_refresh_catalog(&provider, refresh);
                }
                Ok(Response::Catalog(self.catalog_list()))
            }
            Request::Status => {
                let runners = self
                    .runners
                    .iter()
                    .map(|(thread, slot)| RunnerInfo {
                        thread: thread.clone(),
                        version: match &slot.phase {
                            Phase::Connected { version, .. } => version.clone(),
                            _ => String::new(),
                        },
                        status: self.threads.get(thread).map(|t| t.meta.status).unwrap_or_default(),
                    })
                    .collect();
                Ok(Response::Status(EngineStatus {
                    version: octet_core::version().to_string(),
                    protocol: octet_core::PROTOCOL,
                    pid: std::process::id(),
                    threads: self.threads.len(),
                    running: self.threads.values().filter(|t| t.meta.status.is_busy()).count(),
                    runners,
                }))
            }
            Request::Defaults => {
                let permission =
                    self.store.setting::<PermissionMode>("default_permission").unwrap_or_default();
                let isolation = self.default_isolation();
                let profile = self.last_profile();
                if let Some(start) = profile.as_ref().and_then(|alias| self.profile_start(alias).ok()) {
                    return Ok(Response::Defaults(Defaults {
                        target: start.target,
                        account: Some(start.account),
                        permission,
                        profile,
                        isolation,
                    }));
                }
                let target = self.default_target();
                let account = self.last_account_for(&target.provider);
                Ok(Response::Defaults(Defaults { target, account, permission, profile: None, isolation }))
            }
            Request::SignInCode { id, code } => self.sign_in_code(&id, code),
            Request::SignInCancel { id } => Ok(self.sign_in_cancel(&id)),
            Request::ProjectClone { address, branch, into, account } => {
                self.project_clone(address, branch, into, account)
            }
            Request::ProjectCloneCancel { id } => Ok(self.project_clone_cancel(&id)),
            Request::ProjectPack { cwd } => self.project_pack(cwd),
            Request::ProjectPackDrop { id } => Ok(self.project_pack_drop(&id)),
            Request::Shutdown { for_update } => {
                self.broadcast(&Notification::Stopping { for_update });
                self.stop_upkeep();
                self.stopping = true;
                Ok(Response::Ok)
            }
            Request::Quit {} => {
                self.quit();
                Ok(Response::Ok)
            }
            Request::PullRequests { threads, fresh } => Ok(self.pull_requests_asked(threads, fresh)),
            Request::ProviderVersions { fresh } => Ok(self.provider_versions_asked(fresh)),
            Request::ProviderUpdate { provider } => self.provider_update(conn, &provider),
            Request::ProviderInstallCancel { provider } => self.provider_install_cancel(&provider),
            Request::Terminals { thread } => Ok(Response::Terminals(self.terminal_list(thread.as_deref()))),
            Request::TerminalAttach { id } => self.terminal_attach(conn, &id),
            Request::TerminalDetach { id } => {
                self.terminal_detach(conn, &id);
                Ok(Response::Ok)
            }
            Request::TerminalInput { id, text } => self.terminal_input(conn, &id, text).map(|()| Response::Ok),
            Request::TerminalResize { id, cols, rows } => {
                self.terminal_resize(conn, &id, cols, rows).map(|()| Response::Ok)
            }
            Request::TerminalClose { id } => self.terminal_close(conn, &id).map(|()| Response::Ok),
            Request::SetProfile { thread, profile } => self.set_profile(&thread, &profile),
            Request::ProfileList => Ok(Response::Profiles(self.profiles.clone())),
            Request::ProfilePut { profile } => self.profile_put(profile),
            Request::ProfileRemove { alias } => self.profile_remove(&alias),
            Request::Settings => Ok(Response::Settings(self.settings.clone())),
            Request::SetSettings { settings } => self.set_settings(settings),
            Request::ThreadExtraDirsSet { thread, dirs } => self.set_thread_extra_dirs(&thread, dirs),
            Request::ProjectExtraDirsSet { project_dir, dirs } => {
                self.set_project_extra_dirs(&project_dir, dirs)
            }
            Request::ThreadMoveProject { thread, project_dir } => {
                self.thread_move_project(&thread, project_dir)
            }
            Request::ThreadDraftSet { thread, text, updated_at } => {
                self.set_thread_draft(&thread, text, updated_at)
            }
            Request::AccountPause { account, paused } => {
                let response = self.account_pause(&account, paused)?;
                if !paused {
                    if let Ok(found) = self.account(&account) {
                        let provider = found.provider.clone();
                        self.refresh_catalog(&provider, true);
                    }
                }
                Ok(response)
            }
            Request::Agents { project_dir } => Ok(Response::Agents(self.agents(project_dir.as_deref()))),
            Request::Delegate { parent, agent, model, effort, prompt } => {
                self.delegate(&parent, agent, model, effort, prompt)
            }
            Request::RegisterRemoteHelper { thread, helper } => self.register_remote_helper(&thread, helper),
            Request::RewindPoints { thread } => Ok(Response::RewindPoints(self.rewind_points(&thread)?)),
            Request::Rewind { thread, seq, files } => self.rewind(&thread, seq, files),
            Request::Skills { project_dir } => Ok(Response::Skills(self.skill_list(project_dir.as_deref()))),
            Request::Commands { project_dir } => {
                Ok(Response::Commands(self.command_list(project_dir.as_deref())))
            }
            Request::HouseRules => Ok(self.house_rules()),
            Request::SetHouseRules { text } => self.set_house_rules(text),
            Request::LibraryRead { kind, name, project } => self.library_read(kind, &name, project.as_deref()),
            Request::LibrarySave { kind, name, was, new, description, body, agent } => {
                self.library_save(kind, &name, was.as_deref(), new, &description, &body, agent.as_ref())
            }
            Request::LibraryDelete { kind, name, project } => self.library_delete(kind, &name, project.as_deref()),
            Request::LibraryRestore { kind, name } => self.library_restore(kind, name.as_deref()),
            Request::Memory { project_dir } => Ok(self.memory(&project_dir)),
            Request::SetMemory { project_dir, text } => self.set_memory(&project_dir, &text),
            Request::Remember { project_dir, text } => self.remember(&project_dir, &text),
            Request::Compact { thread } => self.compact(&thread),
            Request::Clear { thread } => self.clear(&thread),
            Request::Pin { thread, pinned } => self.pin(&thread, pinned),
            Request::ThreadMute { thread, muted } => self.thread_mute(&thread, muted),
            Request::DesktopActive {} => {
                self.last_desktop_active = Some(Instant::now());
                Ok(Response::Ok)
            }
            Request::UsageHistory { days } => self.usage_history(days),
            Request::Automations => Ok(self.automation_list()),
            Request::AutomationPut { automation } => self.automation_put(automation),
            Request::AutomationRemove { id } => self.automation_remove(&id),
            Request::MarkRead { thread, unread } => self.mark_read(&thread, unread),
            Request::ServerSet { id, name, host, port, user, note, rule } => {
                self.server_set(&id, name, host, port, user, note, rule)
            }
            Request::ServerLock { id } => self.server_lock(&id),
            Request::ServerForgetHost { id } => self.server_forget_host(&id),
            // These wait for git or read whole files, and are answered from `begin`.
            Request::SetIsolation { .. }
            | Request::ThreadPromoteWorktree { .. }
            | Request::Diff { .. }
            | Request::Commit { .. }
            | Request::Push { .. }
            | Request::PullRequest { .. }
            | Request::PullRequestDetails { .. }
            | Request::PullRequestRerunFailed { .. }
            | Request::PrCheckLog { .. }
            | Request::Merge { .. }
            | Request::Fork { .. }
            | Request::ThreadSideCreate { .. }
            | Request::Search { .. }
            | Request::Export { .. }
            | Request::Importable { .. }
            | Request::Import { .. }
            | Request::AutomationRun { .. }
            | Request::McpServers { .. }
            | Request::McpTest { .. }
            | Request::TerminalOpen { .. }
            | Request::SignInTerminal { .. }
            | Request::SignInStart { .. }
            | Request::AccountRemove { .. }
            | Request::Folders { .. }
            | Request::ProjectOrigin { .. }
            | Request::ProjectTake { .. }
            | Request::SharedList {}
            | Request::SharedGet { .. }
            | Request::SharedApply { .. }
            | Request::AttachmentPut { .. }
            | Request::AttachmentGet { .. }
            | Request::ThreadAdopt { .. }
            | Request::DictationPut { .. }
            | Request::DictationWrite { .. }
            | Request::DictationStop { .. }
            | Request::DictationCleanup { .. }
            | Request::SpeechModels {}
            | Request::CloudSpeechModels {}
            // A thread's browser (see `browser`).
            | Request::BrowserOpen { .. }
            | Request::BrowserTabs { .. }
            | Request::BrowserAttach { .. }
            | Request::BrowserDetach { .. }
            | Request::BrowserAck { .. }
            | Request::BrowserInput { .. }
            | Request::BrowserControl { .. }
            | Request::BrowserGo { .. }
            | Request::BrowserClose { .. }
            | Request::BrowserSet { .. }
            | Request::BrowserDialog { .. }
            | Request::BrowserFind { .. }
            | Request::BrowserFindStop { .. }
            | Request::BrowserShot { .. }
            | Request::BrowserServers { .. }
            | Request::BrowserKeep { .. }
            | Request::BrowserForget { .. }
            | Request::BrowserStatus {}
            | Request::BrowserInstall {}
            | Request::BrowserInstallCancel {}
            | Request::BrowserRemove {}
            // The AI's browser tools (see `browser_tools`).
            | Request::BrowserTool { .. }
            // Desktop Computer Use (see `computer` and `computer_tools`).
            | Request::ComputerStatus {}
            | Request::ComputerWindows { .. }
            | Request::ComputerState { .. }
            | Request::ComputerFollow { .. }
            | Request::ComputerUnfollow { .. }
            | Request::ComputerFrameAck { .. }
            | Request::ComputerControl { .. }
            | Request::ComputerInput { .. }
            | Request::ComputerSandbox { .. }
            | Request::ComputerTool { .. }
            // Loopback port forwarding (see `port_forward`).
            | Request::PortOpen { .. }
            | Request::PortWrite { .. }
            | Request::PortClose { .. }
            | Request::Propose { .. }
            // Deleting a thread (see `delete`).
            | Request::ThreadDelete { .. }
            | Request::ThreadDeleteLook { .. }
            // Reading accounts' limits (see `usage_check`).
            | Request::UsageCheck { .. }
            // Installing a program (see `provider_updates::install`).
            | Request::ProviderInstall { .. }
            // The projects (see `project_pages`).
            | Request::ProjectList {}
            | Request::ProjectSet { .. }
            | Request::ProjectRemove { .. }
            | Request::ProjectRelocate { .. }
            // Merging a project's threads (see `project_merge`).
            | Request::ProjectWork { .. }
            | Request::ThreadUpdate { .. }
            | Request::ThreadUpdateUndo { .. }
            | Request::ProjectMergeAll { .. }
            | Request::ProjectPush { .. }
            | Request::ProjectPull { .. }
            | Request::GithubAccounts {}
            | Request::GithubLogins {}
            | Request::GithubAccountAdd { .. }
            | Request::GithubAccountRemove { .. }
            | Request::GithubRepositories { .. }
            | Request::ProjectRepositorySet { .. }
            | Request::ProjectRepositoryCreate { .. }
            // A project's servers (see `project_servers`).
            | Request::Servers { .. }
            | Request::ServerAdd { .. }
            | Request::ServerRemove { .. }
            | Request::ServerUnlock { .. }
            | Request::ServerTool { .. }
            // The secrets (see `secrets`).
            | Request::Secrets {}
            | Request::SecretAdd { .. }
            | Request::SecretSet { .. }
            | Request::SecretChange { .. }
            | Request::SecretRemove { .. }
            | Request::SecretUnlock { .. }
            | Request::SecretLock {}
            | Request::SecretPassphrase { .. }
            | Request::SecretTool { .. }
            | Request::SecretAskOnce { .. }
            // The questions with choices (see `questions`).
            | Request::AskTool { .. }
            | Request::Answer { .. }
            // Cross-machine delegation approval (see `delegate`).
            | Request::DelegateRemoteApprove { .. }
            // Octet's own self-update (see `self_update`).
            | Request::OctetUpdateCheck { .. }
            | Request::OctetUpdate {} => bail!("Octet cannot answer that straight away."),
        }
    }

    /// Stop everything Octet has running: tell the windows to close and
    /// every thread's worker to leave, then stop once they have (or after a
    /// few seconds, whichever comes first; see `tick`).
    fn quit(&mut self) {
        self.broadcast(&Notification::Quitting {});
        self.close_terminals(None);
        // An install or update under way is stopped, with what it started.
        self.stop_upkeep();
        self.browser_quit();
        self.computer_quit();
        for slot in self.runners.values_mut() {
            slot.pending.clear();
            slot.handover = false;
            let leaving = match &slot.phase {
                Phase::Connected { conn, tx, .. } => {
                    push(tx, &RunnerCommand::Shutdown);
                    Some(*conn)
                }
                _ => None,
            };
            if let Some(conn) = leaving {
                slot.phase = Phase::Leaving { conn };
            }
        }
        // Runners waiting for their turn to start are not started at all.
        self.start_queue.clear();
        self.runners.retain(|_, slot| !matches!(slot.phase, Phase::Starting { pid: None, .. }));
        self.quitting = Some(Instant::now() + QUIT_LIMIT);
    }

    // ───────────────────────── force-stop ─────────────────────────

    /// Immediately force-stop a hung or silent turn without waiting for
    /// graceful shutdown (`END_GRACE` / `INTERRUPT_GRACE`).
    fn force_stop_thread(&mut self, thread: &str) -> Result<Response> {
        self.thread(thread)?;
        self.secrets_stop(thread);
        self.cancel_wait(thread, Some("You force-stopped the thread, so Octet will not carry on by itself."));
        match self.runners.get(thread).map(|slot| (&slot.phase, slot.pid)) {
            Some((Phase::Connected { tx, .. }, _)) => {
                push(tx, &RunnerCommand::ForceStop);
                self.force_stopping.insert(thread.to_string(), Instant::now() + Duration::from_secs(3));
            }
            Some((Phase::Starting { pid, .. }, slot_pid)) => {
                let pid = (*pid).or(slot_pid);
                if let Some(pid) = pid {
                    proc::kill_tree(pid);
                }
                self.runners.remove(thread);
                self.start_queue.retain(|waiting| waiting != thread);
                self.finish_force_stopped(thread);
            }
            Some((Phase::Leaving { .. }, _)) | None => {
                if let Some(slot) = self.runners.remove(thread) {
                    if let Some(pid) = slot.pid {
                        proc::kill_tree(pid);
                    }
                    self.codex_runner_gone(thread);
                    self.browser_runner_gone(thread);
                    self.computer_runner_gone(thread);
                    self.servers_runner_gone(thread);
                    self.secrets_runner_gone(thread);
                    self.questions_runner_gone(thread);
                    self.remote_delegate_runner_gone(thread);
                }
                self.finish_force_stopped(thread);
            }
        }
        Ok(Response::Ok)
    }

    /// Fallback for `Request::ThreadForceStop`: if a connected runner does not
    /// report `Idle` within 3 seconds, kill its process tree directly and
    /// clean up the thread state.
    fn check_force_stopping(&mut self, now: Instant) {
        let expired: Vec<String> = self
            .force_stopping
            .iter()
            .filter(|(_, &deadline)| now >= deadline)
            .map(|(thread, _)| thread.clone())
            .collect();
        for thread in expired {
            self.force_stopping.remove(&thread);
            let still_busy = self.threads.get(&thread).is_some_and(|t| t.meta.status.is_busy());
            if still_busy || self.runners.contains_key(&thread) {
                if let Some(slot) = self.runners.remove(&thread) {
                    if let Some(pid) = slot.pid {
                        proc::kill_tree(pid);
                    }
                    self.codex_runner_gone(&thread);
                    self.browser_runner_gone(&thread);
                    self.computer_runner_gone(&thread);
                    self.servers_runner_gone(&thread);
                    self.secrets_runner_gone(&thread);
                    self.questions_runner_gone(&thread);
                    self.remote_delegate_runner_gone(&thread);
                }
                self.finish_force_stopped(&thread);
            }
        }
    }

    /// Mark a force-stopped thread as `Idle` with `StopReason::Interrupted`,
    /// appending `TurnCompleted` to `events.jsonl` if a turn was open.
    fn finish_force_stopped(&mut self, thread: &str) {
        self.computer_runner_gone(thread);
        self.helper_watch_forget(thread);
        self.turn_started.remove(thread);
        self.auto_compacting.remove(thread);
        self.compact_pending.remove(thread);
        let was_busy = self.threads.get(thread).is_some_and(|t| t.meta.status.is_busy());
        let needs_completed = was_busy || turn_left_open(&self.paths.events_file(thread));
        if needs_completed {
            let kind = EventKind::TurnCompleted { stop: StopReason::Interrupted, usage: None };
            let written = eventlog::EventLog::open(&self.paths.events_file(thread))
                .and_then(|mut log| log.append(kind.clone()))
                .ok();
            self.forward_event(thread, written.unwrap_or_else(|| Event::ephemeral(kind)));
        }
        if let Some(snapshot) = self.threads.get_mut(thread) {
            snapshot.meta.status = ThreadStatus::Idle;
            snapshot.meta.compacting_since = None;
            snapshot.meta.last_stop = Some(StopReason::Interrupted);
            snapshot.meta.asks_question = false;
            snapshot.meta.updated_at = Utc::now();
        }
        self.saved(thread);
        self.project_work_changed_for(thread);
    }

    // ───────────────────────── runners ─────────────────────────

    /// Probe the local default-route IP off the loop at most once every 30 s;
    /// if the active interface changed (Wi-Fi/VPN switch), recycle warm idle
    /// Claude/Codex runners so stale TCP sockets do not hang the next turn.
    fn check_network_change(&mut self, now: Instant) {
        if self.checking_net || now < self.next_net_check {
            return;
        }
        self.checking_net = true;
        self.next_net_check = now + NET_CHECK_EVERY;
        self.off_loop(
            || Ok(local_route_signature()),
            |engine, result| {
                engine.checking_net = false;
                if let Ok(sig) = result {
                    if engine.last_net_sig != sig {
                        eprintln!(
                            "[{}] engine detected network interface change ({:?} -> {:?}); recycling idle \
                             provider runners",
                            Utc::now(),
                            engine.last_net_sig,
                            sig
                        );
                        engine.recycle_idle_provider_runners();
                        engine.last_net_sig = sig;
                    }
                }
            },
        );
    }

    /// Gracefully shut down warm idle Claude/Codex runners (for example after
    /// system sleep/wake or a network interface switch) so stale TCP sockets
    /// are replaced cleanly on the next turn.
    fn recycle_idle_provider_runners(&mut self) {
        let candidates: Vec<String> = self
            .runners
            .iter()
            .filter(|(thread, slot)| {
                if slot.background || slot.work_pending || !slot.pending.is_empty() {
                    return false;
                }
                if !matches!(slot.phase, Phase::Connected { .. }) {
                    return false;
                }
                let Some(snapshot) = self.threads.get(thread.as_str()) else {
                    return false;
                };
                matches!(snapshot.meta.target.provider.as_str(), "claude" | "codex")
                    && !snapshot.meta.status.is_busy()
                    && snapshot.queue.is_empty()
            })
            .map(|(thread, _)| thread.clone())
            .collect();
        for thread in candidates {
            if let Some(slot) = self.runners.get_mut(&thread) {
                if let Phase::Connected { conn, tx, .. } = &slot.phase {
                    let conn = *conn;
                    push(tx, &RunnerCommand::Shutdown);
                    slot.phase = Phase::Leaving { conn };
                }
            }
        }
    }

    /// Stop an idle runner for `thread` so the next turn launches a fresh one
    /// with updated metadata (such as a new `project_dir`).
    pub(super) fn stop_idle_runner(&mut self, thread: &str) {
        let Some(slot) = self.runners.get_mut(thread) else { return };
        slot.pending.clear();
        slot.handover = false;
        slot.resume_queue = false;
        match &slot.phase {
            Phase::Starting { pid: None, .. } => {
                self.runners.remove(thread);
                self.start_queue.retain(|waiting| waiting != thread);
            }
            Phase::Starting { .. } => slot.pending.push(RunnerCommand::Shutdown),
            Phase::Connected { conn, tx, .. } => {
                push(tx, &RunnerCommand::Shutdown);
                slot.phase = Phase::Leaving { conn: *conn };
            }
            Phase::Leaving { .. } => {}
        }
    }

    /// Pass a command to the thread's runner. `start` says whether a runner
    /// should be started for it when none is alive.
    fn command_runner(&mut self, thread: &str, command: RunnerCommand, start: bool) -> Result<()> {
        match self.runners.get_mut(thread) {
            Some(slot) => match &slot.phase {
                Phase::Connected { tx, .. } => {
                    if starts_work(&command) {
                        slot.work_pending = true;
                        slot.last_work_at = Some(Instant::now());
                    }
                    push(tx, &command);
                }
                Phase::Starting { .. } | Phase::Leaving { .. } => slot.pending.push(command),
            },
            None if start => self.start_runner(thread, vec![command], false)?,
            None => {}
        }
        Ok(())
    }

    /// Start the thread's runner, or, while `start_limit` runners are
    /// starting already, put it into the start queue to be started in turn.
    /// Either way the thread has a slot that takes its commands from now on.
    fn start_runner(&mut self, thread: &str, pending: Vec<RunnerCommand>, resume_queue: bool) -> Result<()> {
        // (A copy made ready meanwhile, say, does not wake a thread that is
        // being deleted.)
        if self.deleting(thread) {
            bail!(delete::BEING_DELETED);
        }
        // A runner of a program that is being updated waits for the update.
        let held = self.thread_held(thread);
        let now_free = !held
            && self.start_queue.iter().all(|waiting| self.thread_held(waiting))
            && self.starting_now() < self.start_limit;
        let pid = if now_free {
            Some(self.spawn_runner(thread)?)
        } else {
            self.start_queue.push_back(thread.to_string());
            eprintln!(
                "[{}] runner of {thread} waits to be started ({} waiting{})",
                Utc::now(),
                self.start_queue.len(),
                if held { ", for its program's update" } else { "" }
            );
            None
        };
        self.runners.insert(
            thread.to_string(),
            Slot {
                phase: Phase::Starting { since: Instant::now(), pid },
                pid,
                pending,
                resume_queue,
                handover: false,
                instructions: None,
                background: false,
                work_pending: false,
                last_work_at: None,
            },
        );
        Ok(())
    }

    fn spawn_runner(&self, thread: &str) -> Result<u32> {
        let exe = proc::current_binary(&self.paths);
        let log = self.paths.logs_dir().join(format!("runner-{thread}.log"));
        let home = self.paths.root().to_string_lossy().into_owned();
        let pid =
            proc::spawn_detached(&exe, &["__runner", "--thread", thread], &[("OCTET_HOME", &home)], &log)
                .map_err(|err| {
                    anyhow!("Octet could not start a background worker ({}): {err}", exe.display())
                })?;
        eprintln!("[{}] runner of {thread} started", Utc::now());
        Ok(pid)
    }

    /// How many runners are starting right now: started, not connected
    /// yet, still running, and not for longer than `RUNNER_START_TURN`.
    fn starting_now(&self) -> usize {
        self.runners
            .values()
            .filter(|slot| match slot.phase {
                Phase::Starting { since, pid: Some(pid) } => {
                    since.elapsed() < RUNNER_START_TURN && proc::is_alive(pid)
                }
                _ => false,
            })
            .count()
    }

    /// Start runners from the start queue while there is room, in the
    /// order they were asked for.
    fn start_next_runners(&mut self) {
        // Those whose program is being updated keep their places.
        let mut held = Vec::new();
        while self.quitting.is_none() && self.starting_now() < self.start_limit {
            let Some(thread) = self.start_queue.pop_front() else { break };
            let waits = self
                .runners
                .get(&thread)
                .is_some_and(|slot| matches!(slot.phase, Phase::Starting { pid: None, .. }));
            if !waits {
                // It went in the meantime, or its runner turned up by itself.
                continue;
            }
            if self.thread_held(&thread) {
                held.push(thread);
                continue;
            }
            match self.spawn_runner(&thread) {
                Ok(pid) => {
                    if let Some(slot) = self.runners.get_mut(&thread) {
                        slot.phase = Phase::Starting { since: Instant::now(), pid: Some(pid) };
                        slot.pid = Some(pid);
                    }
                }
                Err(err) => {
                    self.runners.remove(&thread);
                    self.thread_failed(&thread, &format!("{err:#}"));
                }
            }
        }
        for thread in held.into_iter().rev() {
            self.start_queue.push_front(thread);
        }
    }

    fn runner_config(&self, thread: &str, resume_queue: bool) -> Option<RunnerConfig> {
        let meta = &self.threads.get(thread)?.meta;
        let account = meta
            .account
            .as_ref()
            .and_then(|id| self.accounts.iter().find(|account| &account.id == id))
            .map(AccountSpec::from);
        // A sub-agent works where the thread that started it works.
        let work_dir = self.owner(meta).work_dir();
        let config = RunnerConfig {
            thread: thread.to_string(),
            project_dir: meta.project_dir.clone(),
            target: meta.target.clone(),
            account,
            permission: meta.permission,
            sessions: meta.backend_sessions.clone(),
            resume_queue,
            reroute: self.plan(thread).is_some(),
            read_only: meta.read_only,
            // Sub-agents and side questions do not get to start sub-agents of their own.
            delegate: self.settings.sub_agents && meta.parent.is_none() && meta.side_of.is_none(),
            work_dir: (work_dir != meta.project_dir).then(|| work_dir.to_path_buf()),
            // Sub-agents and side questions work in their parent's folder and take no
            // checkpoints of their own.
            checkpoints: meta.parent.is_none() && meta.side_of.is_none(),
            instructions: self.instructions(meta),
            // Which tool servers of the user's the AI is offered. Only
            // names travel: the runner reads the servers from their files.
            disabled_mcp_servers: self.settings.disabled_mcp_servers.clone(),
            mcp_trusted: octet_routing::mcp::is_trusted(
                &self.settings.trusted_mcp_projects,
                &meta.project_dir,
            ),
            claude_keeps_memory: self.settings.claude_keeps_memory,
            codex_shared: self.settings.codex_shared,
            extra_dirs: self.effective_extra_dirs(meta),
            omit_entrypoint: meta.target.provider == "claude"
                && meta.account.as_ref().is_some_and(|id| self.claude_omit_entrypoint.contains(id)),
            auto_compact_percent: self.settings.auto_compact_for(&meta.target.provider),
            fast_steer: self.settings.fast_steer,
            helpers_busy: self.has_busy_children(thread),
            computer_use: self.settings.computer_use,
            tool_search_api: self.settings.tool_search_api,
            claude_tool_search: self.settings.claude_tool_search,
            mcp_tool_gateway: self.settings.mcp_tool_gateway,
        };
        self.codex_given(thread, &config);
        Some(config)
    }

    fn on_runner_connected(&mut self, conn: u64, thread: String, version: String, tx: Tx) {
        // A runner that was already working when this engine started simply
        // shows up; it gets a slot like any other.
        eprintln!("[{}] runner of {thread} connected", Utc::now());
        // Everything is being stopped, or its thread is being deleted (or
        // was): this one is sent away.
        let send_away =
            self.quitting.is_some() || self.deleting(&thread) || !self.threads.contains_key(&thread);
        let slot = self.runners.entry(thread.clone()).or_insert_with(|| Slot {
            phase: Phase::Starting { since: Instant::now(), pid: None },
            pid: None,
            pending: Vec::new(),
            resume_queue: false,
            handover: false,
            instructions: None,
            background: false,
            work_pending: false,
            last_work_at: None,
        });
        let resume_queue = std::mem::take(&mut slot.resume_queue);
        let pending = std::mem::take(&mut slot.pending);
        slot.handover = false;
        if send_away {
            slot.phase = Phase::Leaving { conn };
            push(&tx, &RunnerCommand::Shutdown);
            return;
        }
        slot.phase = Phase::Connected { conn, tx: tx.clone(), version: version.clone() };
        // It has started: the next one waiting may start.
        self.start_next_runners();

        let Some(config) = self.runner_config(&thread, resume_queue) else {
            push(&tx, &RunnerCommand::Shutdown);
            return;
        };
        if let Some(slot) = self.runners.get_mut(&thread) {
            slot.instructions = config.instructions.clone();
        }
        push(&tx, &RunnerCommand::Configure(Box::new(config)));
        let mut any_work = false;
        for command in pending {
            if starts_work(&command) {
                any_work = true;
            }
            push(&tx, &command);
        }
        if any_work {
            if let Some(slot) = self.runners.get_mut(&thread) {
                slot.work_pending = true;
                slot.last_work_at = Some(Instant::now());
            }
        }
        if octet_update::is_newer(octet_core::version(), &version) {
            // A runner from before an update: it finishes what it is doing
            // and then makes way for one of this version.
            push(&tx, &RunnerCommand::Retire);
        }
    }

    fn on_runner_message(&mut self, conn: u64, thread: &str, message: RunnerMessage) {
        let current = match self.runners.get(thread).map(|slot| &slot.phase) {
            Some(Phase::Connected { conn: c, .. } | Phase::Leaving { conn: c }) => *c == conn,
            _ => false,
        };
        if !current {
            return;
        }
        if !self.threads.contains_key(thread) && !matches!(message, RunnerMessage::Exiting { .. }) {
            // Its thread was deleted while it was leaving: nothing it says
            // has anywhere to go.
            return;
        }
        match message {
            RunnerMessage::Event(event) => {
                self.helper_watch_event(thread, &event.kind);
                if matches!(
                    event.kind,
                    EventKind::UserMessage { .. }
                        | EventKind::TurnStarted { .. }
                        | EventKind::TurnCompleted { .. }
                        | EventKind::Error { .. }
                        | EventKind::Compacted { .. }
                        | EventKind::Rewound { .. }
                        | EventKind::Cleared
                        | EventKind::ApprovalResolved { .. }
                        | EventKind::QuestionResolved { .. }
                ) {
                    if let Some(slot) = self.runners.get_mut(thread) {
                        slot.work_pending = false;
                    }
                }
                match &event.kind {
                    EventKind::RateLimit { windows, limited } => self.note_usage(thread, windows, *limited),
                    EventKind::UsageWindows { windows } => self.show_usage(thread, windows),
                    EventKind::Plan { name } => self.note_plan(thread, name),
                    EventKind::Error { kind, message, .. } => {
                        self.compact_pending.remove(thread);
                        self.carry_on_noted(thread, &event.kind);
                        // Other threads should not be sent to this account.
                        if *kind == ErrorKind::Limit {
                            if let Some(account) =
                                self.threads.get(thread).and_then(|t| t.meta.account.clone())
                            {
                                self.mark_exhausted(&account);
                            }
                        } else if *kind == ErrorKind::Auth {
                            self.usage_auth_failed(thread);
                        }
                        self.maybe_refresh_catalog_on_refused_model(thread, message);
                        if octet_backend::looks_like_console_credit_rejection(message) {
                            if let Some(account) = self
                                .threads
                                .get(thread)
                                .filter(|t| t.meta.target.provider == "claude")
                                .and_then(|t| t.meta.account.clone())
                            {
                                if self.claude_omit_entrypoint.insert(account.clone()) {
                                    self.say(
                                        thread,
                                        "Octet cleared its custom Claude Code entrypoint for this account so Console credits work on the next turn.".into(),
                                    );
                                    let affected: Vec<String> = self
                                        .threads
                                        .iter()
                                        .filter(|(tid, snap)| {
                                            snap.meta.target.provider == "claude"
                                                && snap.meta.account.as_deref() == Some(account.as_str())
                                                && self.runners.contains_key(*tid)
                                        })
                                        .map(|(tid, _)| tid.clone())
                                        .collect();
                                    for tid in affected {
                                        self.settings_changed(&tid);
                                    }
                                }
                            }
                        }
                    }
                    EventKind::Compacted { .. } => {
                        self.saw_compacted.insert(thread.to_string());
                        self.auto_compacting.remove(thread);
                        self.compact_pending.remove(thread);
                        if let Some(snapshot) = self.threads.get_mut(thread) {
                            snapshot.meta.last_turn_completed_at = None;
                            snapshot.meta.updated_at = Utc::now();
                        }
                        self.saved(thread);
                    }
                    EventKind::Cleared => {
                        if let Some(snapshot) = self.threads.get_mut(thread) {
                            snapshot.meta.last_turn_completed_at = None;
                            snapshot.meta.updated_at = Utc::now();
                        }
                        self.saved(thread);
                    }
                    EventKind::TurnStarted { .. } => {
                        self.saw_compacted.remove(thread);
                        self.auto_compacting.remove(thread);
                        self.compact_pending.remove(thread);
                        self.carry_on_noted(thread, &event.kind);
                        if let Some(snapshot) = self.threads.get_mut(thread) {
                            snapshot.meta.compacting_since = None;
                            snapshot.meta.last_stop = None;
                            snapshot.meta.updated_at = Utc::now();
                        }
                        self.turn_started.insert(thread.to_string(), Instant::now());
                    }
                    EventKind::TurnCompleted { stop, usage } => {
                        if let Some(snapshot) = self.threads.get_mut(thread) {
                            snapshot.meta.last_stop = Some(*stop);
                            if *stop == StopReason::Completed {
                                snapshot.meta.last_turn_completed_at = Some(Utc::now());
                            }
                            snapshot.meta.updated_at = Utc::now();
                        }
                        self.record_turn(thread, event.ts, usage.as_ref());
                        // Whether Octet waits to carry on decides the alerts.
                        self.carry_on_after(thread, *stop);
                        self.turn_ended(thread, *stop);
                        self.computer_turn_ended(thread);
                        self.saved(thread);
                        // A command with secrets lasts no longer than its turn.
                        self.secrets_stop(thread);
                        // Off the loop: the turn has ended for everybody already.
                        self.name_after_first_answer(thread, *stop);
                        self.usage_turn_completed(thread, *stop);
                        // Antigravity's limits come only from a check.
                        self.usage_after_turn(thread);
                        // Auto-compact if context fullness reached the chosen threshold.
                        self.maybe_auto_compact(thread, *stop, usage.as_ref());
                    }
                    EventKind::ApprovalRequest { summary, .. } => self.approval_wanted(thread, summary),
                    EventKind::QuestionRequest { .. } | EventKind::QuestionResolved { .. } => {
                        self.question_seen(thread, &event.kind)
                    }
                    _ => {}
                }
                self.forward_event(thread, event);
            }
            RunnerMessage::Exhausted { account, message } => self.on_exhausted(thread, account, &message),
            RunnerMessage::State(state) => {
                if let Some(slot) = self.runners.get_mut(thread) {
                    slot.background = state.background;
                    if !state.queue.is_empty() || state.status.is_busy() {
                        slot.work_pending = false;
                    }
                }
                let pending_since = self.compact_pending.get(thread).copied();
                if state.compacting_since.is_some() || state.status.is_busy() {
                    self.compact_pending.remove(thread);
                }
                let has_normal_turn = self.turn_started.contains_key(thread);
                let Some(snapshot) = self.threads.get_mut(thread) else { return };
                let was_busy = snapshot.meta.status.is_busy();
                let parent = snapshot.meta.parent.clone();
                if pending_since.is_some() && !state.status.is_busy() {
                    // Stale pre-compact `Idle` state (e.g. from runner connect,
                    // `Configure`, or the turn that triggered auto-compact): keep
                    // showing compacting until the runner picks up `Compact`.
                    snapshot.meta.status = ThreadStatus::Running;
                    snapshot.meta.compacting_since = snapshot.meta.compacting_since.or(pending_since);
                } else {
                    snapshot.meta.status = state.status;
                    if state.status.is_busy() {
                        snapshot.meta.compacting_since = if state.compacting_since.is_some() {
                            snapshot.meta.compacting_since.or(state.compacting_since)
                        } else if !has_normal_turn {
                            // Compatibility with an older runner that does not report
                            // `compacting_since`: keep the engine's start timestamp
                            // until the thread rests or a normal turn starts.
                            snapshot.meta.compacting_since
                        } else {
                            None
                        };
                    } else {
                        snapshot.meta.compacting_since = None;
                    }
                }
                let is_busy = snapshot.meta.status.is_busy();
                let rests = was_busy && !is_busy;
                if !is_busy {
                    self.force_stopping.remove(thread);
                }
                snapshot.queue = state.queue;
                snapshot.queue_held = state.queue_held;
                if state.reset_sessions {
                    // The thread went back in time: the vendors' sessions
                    // (and the usage) from after that point no longer hold.
                    snapshot.usage = state.usage;
                    snapshot.meta.backend_sessions = state.sessions;
                } else {
                    if state.usage.is_some() {
                        snapshot.usage = state.usage;
                    }
                    snapshot.meta.backend_sessions.extend(state.sessions);
                }
                self.questions_open(thread, state.questions);
                self.saved(thread);
                if was_busy != is_busy {
                    if let Some(parent_id) = parent {
                        self.sync_helpers_busy(&parent_id);
                    }
                }
                // The end of a turn is told to the project's windows when its
                // event comes, while the thread still counts as working: they
                // are told again once it rests (`project_merge`).
                if rests {
                    self.auto_compacting.remove(thread);
                    self.project_work_changed_for(thread);
                }
            }
            RunnerMessage::IdleExit => {
                if self.keeps_runner(thread) {
                    // Not now: the runner's quiet time starts again.
                    if let Some(Phase::Connected { tx, .. }) =
                        self.runners.get(thread).map(|slot| &slot.phase)
                    {
                        push(tx, &RunnerCommand::Stay);
                    }
                    return;
                }
                // Check off the engine loop whether this runner (or a child it
                // started) holds a listening TCP server before putting it to rest.
                let paths = self.paths.clone();
                let thread_id = thread.to_string();
                let inbox = self.inbox.clone();
                tokio::spawn(async move {
                    let check_thread = thread_id.clone();
                    let has_servers = tokio::task::spawn_blocking(move || {
                        crate::programs::has_runner_servers(&paths, &check_thread)
                    })
                    .await
                    .unwrap_or(false);
                    let _ = inbox.send(Msg::Then(Box::new(move |engine| {
                        let keep = has_servers || engine.keeps_runner(&thread_id);
                        let Some(slot) = engine.runners.get_mut(&thread_id) else { return };
                        let Phase::Connected { conn: current, tx, .. } = &slot.phase else { return };
                        if *current != conn {
                            return;
                        }
                        if keep {
                            push(tx, &RunnerCommand::Stay);
                        } else {
                            push(tx, &RunnerCommand::Shutdown);
                            slot.phase = Phase::Leaving { conn };
                        }
                    })));
                });
            }
            RunnerMessage::Exiting { handover } => {
                if let Some(slot) = self.runners.get_mut(thread) {
                    slot.handover = handover;
                    slot.phase = Phase::Leaving { conn };
                }
            }
            RunnerMessage::Answered { id, decision } if Engine::is_server_question(&id) => {
                self.server_answered(thread, &id, decision)
            }
            RunnerMessage::Answered { id, decision } if Engine::is_secret_question(&id) => {
                self.secret_answered(thread, &id, decision)
            }
            RunnerMessage::Answered { id, decision } if Engine::is_remote_delegate_question(&id) => {
                self.remote_delegate_answered(thread, &id, decision)
            }
            RunnerMessage::Answered { id, decision } if Engine::is_computer_question(&id) => {
                self.computer_answered(thread, &id, decision)
            }
            RunnerMessage::Answered { id, decision } => self.browser_answered(thread, &id, decision),
            RunnerMessage::QuestionAnswered { id, answers, dismissed } => {
                self.question_answered(thread, &id, answers, dismissed)
            }
        }
    }

    /// Whether a runner that asks to leave because it is quiet should stay
    /// all the same, for what the engine knows and it does not: a sub-agent
    /// of its thread still at work (the thread must be there to take the
    /// answer), or a message for it being made ready.
    fn keeps_runner(&self, thread: &str) -> bool {
        let child_working = self
            .children(thread)
            .iter()
            .any(|child| self.threads.get(child).is_some_and(|snapshot| self.working(&snapshot.meta)));
        let runner_busy = self.runners.get(thread).is_some_and(|slot| {
            slot.background
                || slot.work_pending
                || slot.last_work_at.is_some_and(|t| t.elapsed() < Duration::from_secs(5))
        });
        child_working || self.preparing.contains_key(thread) || runner_busy
    }

    fn on_runner_gone(&mut self, conn: u64, thread: &str) {
        let (current, expected) = match self.runners.get(thread).map(|slot| &slot.phase) {
            Some(Phase::Connected { conn: c, .. }) => (*c == conn, false),
            Some(Phase::Leaving { conn: c }) => (*c == conn, true),
            _ => (false, false),
        };
        if !current {
            return;
        }
        let Some(slot) = self.runners.remove(thread) else { return };
        self.force_stopping.remove(thread);
        self.codex_runner_gone(thread);
        // Octet's own questions it was showing cannot be answered now.
        self.browser_runner_gone(thread);
        self.computer_runner_gone(thread);
        self.servers_runner_gone(thread);
        self.secrets_runner_gone(thread);
        self.questions_runner_gone(thread);
        self.remote_delegate_runner_gone(thread);
        if self.quitting.is_some() {
            return;
        }
        if self.deleting(thread) || !self.threads.contains_key(thread) {
            // Sent away because its thread is being deleted (or was): it is
            // not started again, and has not failed.
            self.deletions_go_on();
            self.settle_updates();
            return;
        }
        if slot.handover || !slot.pending.is_empty() {
            if let Err(err) = self.start_runner(thread, slot.pending, slot.handover) {
                self.thread_failed(thread, &format!("{err:#}"));
            }
        } else if !expected && self.threads.get(thread).is_some_and(|t| t.meta.status.is_busy()) {
            self.thread_failed(
                thread,
                "The background worker for this thread stopped unexpectedly. Send a message to carry on.",
            );
        }
        // The copy of an archived thread goes once nothing has it open.
        self.clean_up(thread);
        // An update may have waited for this thread's program to close.
        self.settle_updates();
    }

    /// Mark a thread as failed and tell the windows watching it why. (Only a
    /// runner writes to a thread's log, so this message is shown live only.)
    fn thread_failed(&mut self, thread: &str, message: &str) {
        self.compact_pending.remove(thread);
        self.auto_compacting.remove(thread);
        let mut parent = None;
        if let Some(snapshot) = self.threads.get_mut(thread) {
            snapshot.meta.status = ThreadStatus::Error;
            snapshot.meta.compacting_since = None;
            parent = snapshot.meta.parent.clone();
        }
        self.ended_unwatched(thread);
        self.saved(thread);
        if let Some(parent_id) = parent {
            self.sync_helpers_busy(&parent_id);
        }
        self.forward_event(
            thread,
            Event::ephemeral(EventKind::Error {
                message: message.to_string(),
                kind: ErrorKind::Other,
                lasting: false,
            }),
        );
    }

    /// Usage windows the program told when asked (Claude Code's
    /// `get_usage`): shown with the account's others, and nothing more.
    /// They never mark the account as used up, nor free it: routing is not
    /// touched.
    fn show_usage(&mut self, thread: &str, windows: &[RateWindow]) {
        let Some(account_id) = self.threads.get(thread).and_then(|t| t.meta.account.clone()) else { return };
        self.account_usage(&account_id, windows, None, false);
    }

    /// The plan's name the program of a thread gave for the account in use
    /// (Antigravity's tier): kept on the account, told when it changed.
    fn note_plan(&mut self, thread: &str, name: &str) {
        let Some(account_id) = self.threads.get(thread).and_then(|t| t.meta.account.clone()) else { return };
        let Some(account) = self.accounts.iter_mut().find(|account| account.id == account_id) else { return };
        let name = name.trim();
        if name.is_empty() || account.plan.as_deref() == Some(name) {
            return;
        }
        account.plan = Some(name.to_string());
        let _ = self.store.put_account(account);
        self.accounts_changed();
    }

    fn note_usage(&mut self, thread: &str, windows: &[RateWindow], limited: bool) {
        let Some(account_id) = self.threads.get(thread).and_then(|t| t.meta.account.clone()) else { return };
        self.account_usage(&account_id, windows, Some(limited), false);
    }

    /// Take in an account's usage windows, from a thread or from a check
    /// (`by_check`, `usage_check`), and stamp when they were read
    /// (`usage_checked_at`). `limited`: whether the program said the limit
    /// is reached (`None`: shown only, as `show_usage`; routing is not
    /// touched).
    ///
    /// The account is stored and every window told only when something
    /// changed. A reading that changes a number or the limit state always
    /// stamps, and so does a check (the person asked for it and sees
    /// "checked just now"). A thread's reading that changes nothing else
    /// stamps only when there is no stamp or it is older than
    /// [`USAGE_STAMP_EVERY`]: a thread reads its limits often (every turn,
    /// every notice of its program), and each would otherwise be written
    /// and told for nothing.
    fn account_usage(
        &mut self,
        account_id: &str,
        windows: &[RateWindow],
        limited: Option<bool>,
        by_check: bool,
    ) -> bool {
        let cleared = if !windows.is_empty() {
            self.usage_checks.signed_out.remove(account_id) | self.usage_checks.failed.remove(account_id)
        } else {
            false
        };
        let Some(account) = self.accounts.iter_mut().find(|account| account.id == account_id) else {
            return false;
        };
        let before = account.clone();
        for window in windows {
            match account.usage.iter_mut().find(|known| known.name == window.name) {
                Some(known) => *known = window.clone(),
                None => account.usage.push(window.clone()),
            }
        }
        if let Some(limited) = limited {
            // The reset the service said (only this is ever waited for), and
            // when routing may try the account again (an hour, when not said).
            // (The window that is used up, when it is known which one is.)
            let now = Utc::now();
            let full = |window: &&RateWindow| window.used_percent.is_some_and(|used| used >= 100.0);
            let resets = |windows: &mut dyn Iterator<Item = &RateWindow>| {
                windows.filter_map(|w| w.resets_at).filter(|&at| at > now).max()
            };
            account.limit_resets_at = limited
                .then(|| resets(&mut windows.iter().filter(full)).or_else(|| resets(&mut windows.iter())))
                .flatten();
            account.exhausted_until =
                limited.then(|| account.limit_resets_at.unwrap_or_else(|| now + chrono::Duration::hours(1)));
        }
        if !windows.is_empty() {
            let now = Utc::now();
            let changed = *account != before;
            let stale = before.usage_checked_at.is_none_or(|at| now - at >= USAGE_STAMP_EVERY);
            if changed || by_check || stale {
                account.usage_checked_at = Some(now);
            }
        }
        if *account != before {
            let _ = self.store.put_account(account);
            self.accounts_changed();
            true
        } else if cleared {
            self.accounts_changed();
            true
        } else {
            false
        }
    }

    // ───────────────────────── threads and accounts ─────────────────────────

    fn thread(&self, id: &str) -> Result<&ThreadSnapshot> {
        self.threads.get(id).ok_or_else(|| anyhow!("There is no such thread."))
    }

    fn thread_mut(&mut self, id: &str) -> Result<&mut ThreadSnapshot> {
        self.threads.get_mut(id).ok_or_else(|| anyhow!("There is no such thread."))
    }

    fn account(&self, id: &str) -> Result<&Account> {
        self.accounts
            .iter()
            .find(|account| account.id == id)
            .ok_or_else(|| anyhow!("There is no such account."))
    }

    /// Key-store work, off the loop and in order behind all key-store work
    /// given before (`shared_secrets::KeyWork`); then carry on here.
    fn key_work<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
        then: impl FnOnce(&mut Engine, T) + Send + 'static,
    ) {
        let inbox = self.inbox.clone();
        self.keys.run(move || {
            let produced = work();
            let _ = inbox.send(Msg::Then(Box::new(move |engine| then(engine, produced))));
        });
    }

    /// `AccountRemove`: the account goes at once; the answer comes once its
    /// stored key is gone too, so that nothing the window does next (adding
    /// the same id again, with a key) can be undone by the removal.
    fn account_remove(&mut self, reply: Reply, account: &str) -> Result<()> {
        let removed = self.remove_account(account)?;
        if removed.kind != AccountKind::ApiKey {
            self.answer(reply, Ok(Response::Ok));
            return Ok(());
        }
        let (paths, id) = (self.paths.clone(), removed.id);
        self.key_work(
            move || {
                if let Err(err) = octet_accounts::secrets::clear_api_key(&paths, &id) {
                    eprintln!("could not remove the stored key of account {id}: {err:#}");
                }
            },
            move |engine, ()| engine.answer(reply, Ok(Response::Ok)),
        );
        Ok(())
    }

    /// Take an account away, with what belongs to it: its private login
    /// folder and its place in threads and profiles. Its stored key is the
    /// caller's to clear (through `key_work`, in order with every other
    /// key-store change).
    fn remove_account(&mut self, account: &str) -> Result<Account> {
        let removed = self.account(account)?.clone();
        self.sign_ins_of_account_stop(&removed.id);
        self.store.delete_account(account)?;
        // A thread waiting for this account's limit has nothing to wait for.
        self.cancel_waits_on(&removed);
        self.accounts.retain(|existing| existing.id != account);
        // The private login folder goes with the account. A login
        // that existed before Octet (no folder of ours) is untouched. The
        // links of a Codex account into the conversations the Codex
        // accounts share go first, as links: the conversations stay.
        if let Some(dir) = &removed.profile_dir {
            if dir.starts_with(self.paths.profiles_dir()) {
                self.codex_account_removed(&removed);
                let _ = octet_core::folder_link::remove_tree(dir);
            }
        }
        let affected: Vec<String> = self
            .threads
            .values()
            .filter(|t| t.meta.account.as_deref() == Some(account))
            .map(|t| t.meta.id.clone())
            .collect();
        for thread in affected {
            let next = self.usable_account(&removed.provider);
            if let Some(snapshot) = self.threads.get_mut(&thread) {
                snapshot.meta.account = next;
            }
            self.settings_changed(&thread);
        }
        // Profiles that named the account no longer do.
        let mut profiles_changed = false;
        for profile in &mut self.profiles {
            if let Some(allowed) = profile.accounts.as_mut() {
                let before = allowed.len();
                allowed.retain(|id| id != account);
                profiles_changed |= allowed.len() != before;
            }
        }
        if profiles_changed {
            self.profiles_changed();
        }
        self.usage_checks.signed_out.remove(&removed.id);
        self.usage_checks.failed.remove(&removed.id);
        self.accounts_changed();
        if self.accounts.iter().any(|existing| existing.provider == removed.provider) {
            self.refresh_catalog(&removed.provider, true);
        }
        self.broadcast(&Notification::Catalog(self.catalog_list()));
        // The other machines are told: an API-key account is gone from the
        // shared set, a subscription from what this one is signed in to.
        self.shared_changed();
        self.elsewhere_changed();
        Ok(removed)
    }

    /// Keep a new account (or the one with the same id, again) and tell
    /// every window. What comes back is the account as the windows are
    /// shown it (`shown_account`): the answer to `AccountAdd`, and the
    /// account a finished sign-in hands out.
    fn add_account(&mut self, account: Account) -> Result<Account> {
        self.store.put_account(&account)?;
        self.usage_checks.signed_out.remove(&account.id);
        self.usage_checks.failed.remove(&account.id);
        self.accounts.retain(|existing| existing.id != account.id);
        self.accounts.push(account.clone());
        // A second Codex account: the two may share their conversations.
        self.codex_accounts_changed(None);
        self.accounts_changed();
        // What an account can use may differ by subscription or key: ask again.
        self.refresh_catalog(&account.provider, true);
        self.broadcast(&Notification::Catalog(self.catalog_list()));
        // The other machines are told (see `remove_account`).
        self.shared_changed();
        self.elsewhere_changed();
        Ok(self.shown_account(&account))
    }

    fn first_account(&self, provider: &str) -> Option<String> {
        self.accounts.iter().find(|account| account.provider == provider).map(|account| account.id.clone())
    }

    /// The provider's first account that has usage left, else simply its first.
    fn usable_account(&self, provider: &str) -> Option<String> {
        let now = Utc::now();
        self.accounts
            .iter()
            .find(|account| account.provider == provider && account.is_available(now))
            .map(|account| account.id.clone())
            .or_else(|| self.first_account(provider))
    }

    /// The sub-agent threads started by a thread.
    fn children(&self, thread: &str) -> Vec<String> {
        self.threads
            .values()
            .filter(|child| child.meta.parent.as_deref() == Some(thread))
            .map(|child| child.meta.id.clone())
            .collect()
    }

    /// Whether any child sub-agent of `parent` is currently busy.
    fn has_busy_children(&self, parent: &str) -> bool {
        self.children(parent)
            .iter()
            .any(|child| self.threads.get(child).is_some_and(|snapshot| snapshot.meta.status.is_busy()))
    }

    /// Tell `parent_id`'s connected runner whether any of its child sub-agents
    /// are currently busy (Hard Queue).
    pub(super) fn sync_helpers_busy(&mut self, parent_id: &str) {
        let busy = self.has_busy_children(parent_id);
        if let Some(Phase::Connected { tx, .. }) = self.runners.get(parent_id).map(|slot| &slot.phase) {
            push(tx, &RunnerCommand::HelpersBusy { busy });
        }
    }

    /// Whether an error message indicates the provider refused a model ID
    /// (unknown, unavailable, or deprecated), warranting a fresh catalog check.
    pub(super) fn looks_like_refused_model_error(message: &str) -> bool {
        let lower = message.to_ascii_lowercase();
        [
            "does not offer a model",
            "model not found",
            "not_found (code 404)",
            "unknown model",
            "model_not_found",
            "deprecated",
        ]
        .iter()
        .any(|needle| lower.contains(needle))
    }

    /// Trigger a throttled fresh catalog check when a provider refuses a model
    /// ID so stale defaults are cleared automatically.
    pub(super) fn maybe_refresh_catalog_on_refused_model(&mut self, thread: &str, message: &str) -> bool {
        if !Self::looks_like_refused_model_error(message) {
            return false;
        }
        let Some(provider) = self.threads.get(thread).map(|t| t.meta.target.provider.clone()) else {
            return false;
        };
        if self.discovering.contains(&provider) {
            return false;
        }
        let now = Instant::now();
        if self
            .refused_catalog_refresh
            .get(&provider)
            .is_some_and(|last| now.duration_since(*last) < Duration::from_secs(60))
        {
            return false;
        }
        if self
            .catalog_failed
            .get(&provider)
            .is_some_and(|failed| now.duration_since(*failed) < self.catalog_retry_after)
        {
            return false;
        }
        self.refused_catalog_refresh.insert(provider.clone(), now);
        self.refresh_catalog(&provider, true);
        true
    }

    /// A thread can only work with an account of its provider. Fill in the
    /// first one when none is chosen (or the chosen one was removed).
    fn ensure_account(&mut self, thread: &str) -> Result<()> {
        let meta = &self.thread(thread)?.meta;
        let provider = meta.target.provider.clone();
        if meta.account.as_ref().is_some_and(|id| self.account(id).is_ok_and(|a| a.provider == provider)) {
            return Ok(());
        }
        let Some(account) = self.usable_account(&provider) else {
            bail!(
                "No {provider} account is connected yet. Add one in Settings → Accounts, or in a terminal \
                 with: octet account add {provider}"
            );
        };
        self.thread_mut(thread)?.meta.account = Some(account);
        self.settings_changed(thread);
        Ok(())
    }

    /// Store a thread and tell every window about it.
    fn saved(&mut self, thread: &str) {
        let Some(snapshot) = self.threads.get(thread) else { return };
        if let Err(err) = self.store.put_thread(snapshot) {
            eprintln!("could not save thread {thread}: {err:#}");
        }
        self.broadcast(&Notification::Thread(snapshot.clone()));
    }

    fn set_thread_extra_dirs(&mut self, thread: &str, dirs: Vec<PathBuf>) -> Result<Response> {
        let project_dir = {
            let snapshot = self.thread(thread)?;
            if snapshot.meta.archived {
                bail!("This thread is archived. Unarchive it before changing its extra context folders.");
            }
            if snapshot.meta.read_only || snapshot.meta.parent.is_some() {
                bail!("Extra context folders cannot be changed on a sub-agent or read-only thread.");
            }
            snapshot.meta.project_dir.clone()
        };
        let normalized = normalize_extra_dirs(&project_dir, dirs)?;
        if let Some(snapshot) = self.threads.get_mut(thread) {
            snapshot.meta.extra_dirs = normalized;
            snapshot.meta.updated_at = Utc::now();
        }
        self.settings_changed(thread);
        Ok(Response::Thread(self.thread(thread)?.clone()))
    }

    fn set_project_extra_dirs(&mut self, project_dir: &Path, dirs: Vec<PathBuf>) -> Result<Response> {
        let project_key = existing_dir(project_dir)?;
        let normalized = normalize_extra_dirs(&project_key, dirs)?;
        let target_key = dir_key(&project_key);
        self.settings.project_extra_dirs.retain(|existing, _| dir_key(existing) != target_key);
        if !normalized.is_empty() {
            self.settings.project_extra_dirs.insert(project_key, normalized);
        }
        self.store.set_setting("settings", &self.settings)?;
        self.broadcast(&Notification::Settings(self.settings.clone()));
        let affected: Vec<String> = self
            .runners
            .keys()
            .filter(|id| {
                self.threads
                    .get(*id)
                    .is_some_and(|snapshot| dir_key(&snapshot.meta.project_dir) == target_key)
            })
            .cloned()
            .collect();
        for thread in affected {
            self.settings_changed(&thread);
        }
        Ok(Response::Settings(self.settings.clone()))
    }

    pub(super) fn effective_extra_dirs(&self, meta: &ThreadMeta) -> Vec<PathBuf> {
        let project_key = dir_key(&meta.project_dir);
        let mut seen = std::collections::BTreeSet::new();
        seen.insert(project_key.clone());
        let mut out = Vec::new();
        for (project, dirs) in &self.settings.project_extra_dirs {
            if dir_key(project) == project_key {
                for dir in dirs {
                    if dir.is_dir() && seen.insert(dir_key(dir)) {
                        out.push(dir.clone());
                    }
                }
            }
        }
        for dir in &meta.extra_dirs {
            if dir.is_dir() && seen.insert(dir_key(dir)) {
                out.push(dir.clone());
            }
        }
        out
    }

    /// As [`Self::saved`], and pass the new settings on to a live runner. They
    /// take effect at its next turn.
    fn settings_changed(&mut self, thread: &str) {
        self.saved(thread);
        let Some(config) = self.runner_config(thread, false) else { return };
        if let Some(slot) = self.runners.get_mut(thread) {
            if let Phase::Connected { tx, .. } = &slot.phase {
                slot.instructions = config.instructions.clone();
                push(tx, &RunnerCommand::Configure(Box::new(config)));
            }
        }
    }

    // ───────────────────────── models ─────────────────────────

    fn connected_providers(&self) -> Vec<String> {
        let mut providers: Vec<String> =
            self.accounts.iter().map(|account| account.provider.clone()).collect();
        providers.sort_by_key(|provider| (catalog::provider_order(provider), provider.clone()));
        providers.dedup();
        providers
    }

    /// What the model switcher offers: only providers with an account.
    fn catalog_list(&self) -> Vec<ProviderCatalog> {
        self.connected_providers().iter().map(|provider| self.provider_catalog(provider)).collect()
    }

    fn provider_catalog(&self, provider: &str) -> ProviderCatalog {
        match self.catalogs.get(provider) {
            Some(cached) => cached.catalog.clone(),
            None => catalog::fallback(provider),
        }
    }

    fn provider_default(&self, provider: &str) -> Target {
        self.provider_catalog(provider).default_target().unwrap_or_else(|| Target::new(provider, "default"))
    }

    /// Where a new thread with a project folder works unless told otherwise.
    fn default_isolation(&self) -> Isolation {
        self.store.setting::<Isolation>("default_isolation").unwrap_or_default()
    }

    /// The account remembered for `provider`, if it still exists, belongs to
    /// `provider` and is available; otherwise the first usable account for
    /// `provider`.
    fn last_account_for(&self, provider: &str) -> Option<String> {
        let now = Utc::now();
        if let Some(id) = self.store.setting::<Option<String>>("last_account").flatten() {
            if self.account(&id).is_ok_and(|a| a.provider == provider && a.is_available(now)) {
                return Some(id);
            }
        }
        self.usable_account(provider)
    }

    /// The model a new thread starts on: the one used last, else the first
    /// connected provider's own default.
    fn default_target(&self) -> Target {
        let connected = self.connected_providers();
        if let Some(last) = self.store.setting::<Target>("last_target") {
            if connected.contains(&last.provider) {
                return last;
            }
        }
        self.provider_default(connected.first().map(String::as_str).unwrap_or("claude"))
    }

    fn is_catalog_fresh(&self, provider: &str) -> bool {
        self.catalogs.get(provider).is_some_and(|cached| {
            catalog_fresh(
                cached.at,
                &cached.by,
                cached.format,
                Utc::now(),
                octet_core::VERSION,
                self.catalog_max_age,
            )
        })
    }

    /// Periodic background check for stale catalogs or updated CLI binaries.
    fn check_catalogs(&mut self, now: Instant) {
        if now < self.next_catalog_check || self.quitting.is_some() || self.stopping {
            return;
        }
        self.next_catalog_check = now + self.catalog_check_every;
        for provider in self.connected_providers() {
            self.check_or_refresh_catalog(&provider, false);
        }
    }

    /// Refresh `provider`'s catalog when `force` or stale; if a subscription
    /// CLI catalog still looks fresh by age, also verify off-loop whether its
    /// CLI binary changed on disk and refresh automatically if it did.
    fn check_or_refresh_catalog(&mut self, provider: &str, force: bool) {
        if force || !self.is_catalog_fresh(provider) {
            self.refresh_catalog(provider, force);
            return;
        }
        if octet_backend::provider::resolve_provider(provider).is_none()
            || self.discovering.contains(provider)
            || self.checking_stamps.contains(provider)
            || self.held_by_update(provider)
        {
            return;
        }
        if self
            .catalog_failed
            .get(provider)
            .is_some_and(|failed| Instant::now().duration_since(*failed) < self.catalog_retry_after)
        {
            return;
        }
        let provider_owned = provider.to_string();
        self.checking_stamps.insert(provider_owned.clone());
        let check_provider = provider_owned.clone();
        self.off_loop(
            move || Ok(catalog::program_stamp(&check_provider)),
            move |engine, found| {
                engine.checking_stamps.remove(&provider_owned);
                let Ok(Some(current_stamp)) = found else { return };
                let changed = engine
                    .catalogs
                    .get(&provider_owned)
                    .is_some_and(|cached| cached.program_stamp.as_deref() != Some(current_stamp.as_str()));
                if changed {
                    engine.refresh_catalog(&provider_owned, true);
                }
            },
        );
    }

    /// Ask the provider's CLI for its models in the background.
    fn refresh_catalog(&mut self, provider: &str, force: bool) {
        let fresh = self.is_catalog_fresh(provider);
        // (Looked at once its update has ended.)
        if (fresh && !force) || self.discovering.contains(provider) || self.held_by_update(provider) {
            return;
        }
        if !force
            && self
                .catalog_failed
                .get(provider)
                .is_some_and(|failed| Instant::now().duration_since(*failed) < self.catalog_retry_after)
        {
            return;
        }
        if force {
            self.catalog_failed.remove(provider);
        }
        if provider == "claude" {
            let mut profiles: Vec<Option<PathBuf>> = Vec::new();
            let active: Vec<&Account> = self
                .accounts
                .iter()
                .filter(|account| {
                    account.provider == "claude"
                        && account.kind == AccountKind::Subscription
                        && !account.paused
                })
                .collect();
            let source: Vec<&Account> = if !active.is_empty() {
                active
            } else {
                self.accounts
                    .iter()
                    .filter(|account| {
                        account.provider == "claude" && account.kind == AccountKind::Subscription
                    })
                    .collect()
            };
            if source.is_empty() {
                return;
            }
            for account in source {
                if !profiles.contains(&account.profile_dir) {
                    profiles.push(account.profile_dir.clone());
                }
            }
            let provider = provider.to_string();
            let inbox = self.inbox.clone();
            self.discovering.insert(provider.clone());
            tokio::spawn(async move {
                let program_stamp =
                    tokio::task::spawn_blocking(|| catalog::program_stamp("claude")).await.ok().flatten();
                let result = catalog::discover_claude_profiles(&profiles).await;
                let _ = inbox.send(Msg::Catalog { provider, result, program_stamp });
            });
            return;
        }
        let Some(account) = self
            .accounts
            .iter()
            .find(|account| account.provider == provider && !account.paused)
            .or_else(|| self.accounts.iter().find(|account| account.provider == provider))
        else {
            return;
        };
        let profile_dir = account.profile_dir.clone();
        let api_account =
            (account.kind == AccountKind::ApiKey).then(|| (account.id.clone(), account.base_url.clone()));
        let provider = provider.to_string();
        let inbox = self.inbox.clone();
        let paths = self.paths.clone();
        self.discovering.insert(provider.clone());
        tokio::spawn(async move {
            let stamp_provider = provider.clone();
            let program_stamp = if api_account.is_none() {
                tokio::task::spawn_blocking(move || catalog::program_stamp(&stamp_provider))
                    .await
                    .ok()
                    .flatten()
            } else {
                None
            };
            // The key is read here, off the loop, and goes no further than
            // the request to the service.
            let api = match api_account {
                Some((id, base_url)) => tokio::task::spawn_blocking(move || {
                    octet_accounts::secrets::api_key(&paths, &id)
                        .map(|key| octet_backend::ApiAccess { key, base_url })
                })
                .await
                .ok()
                .flatten(),
                None => None,
            };
            let result = catalog::discover(&provider, profile_dir.as_deref(), api.as_ref()).await;
            let _ = inbox.send(Msg::Catalog { provider, result, program_stamp });
        });
    }

    // ───────────────────────── synced thread drafts ─────────────────────────

    fn set_thread_draft(
        &mut self,
        thread: &str,
        text: String,
        updated_at: DateTime<Utc>,
    ) -> Result<Response> {
        if self.deleting(thread) {
            bail!(delete::BEING_DELETED);
        }
        // Verify thread exists.
        self.thread(thread)?;
        if text.len() > octet_core::proto::DRAFT_MAX_BYTES {
            bail!("This draft is too large to sync (limit is 256 KB).");
        }
        if let Some((existing_text, existing_updated_at)) = self.store.thread_draft(thread)? {
            if existing_updated_at > updated_at {
                let draft = (!existing_text.is_empty()).then_some(octet_core::model::ThreadDraft {
                    text: existing_text,
                    updated_at: existing_updated_at,
                });
                return Ok(Response::ThreadDraft { thread: thread.to_string(), draft });
            }
        }
        self.store.put_thread_draft(thread, &text, updated_at)?;
        let draft = (!text.is_empty()).then_some(octet_core::model::ThreadDraft { text, updated_at });
        if let Ok(snapshot) = self.thread_mut(thread) {
            snapshot.draft = draft.clone();
        }
        self.broadcast(&Notification::ThreadDraft { thread: thread.to_string(), draft: draft.clone() });
        Ok(Response::ThreadDraft { thread: thread.to_string(), draft })
    }

    fn clear_thread_draft(&mut self, thread: &str) {
        let now = Utc::now();
        let _ = self.store.put_thread_draft(thread, "", now);
        if let Ok(snapshot) = self.thread_mut(thread) {
            snapshot.draft = None;
        }
        self.broadcast(&Notification::ThreadDraft { thread: thread.to_string(), draft: None });
    }

    // ───────────────────────── sending ─────────────────────────

    fn broadcast(&self, notification: &Notification) {
        let Ok(line) = serde_json::to_string(&EngineFrame::Notify(notification.clone())) else { return };
        for ui in self.uis.values() {
            let _ = ui.tx.send(line.clone());
        }
    }

    fn forward_event(&self, thread: &str, event: Event) {
        let frame = EngineFrame::Notify(Notification::Event { thread: thread.to_string(), event });
        let Ok(line) = serde_json::to_string(&frame) else { return };
        for ui in self.uis.values().filter(|ui| ui.subscriptions.contains(thread)) {
            let _ = ui.tx.send(line.clone());
        }
    }
}

fn push<T: Serialize>(tx: &Tx, value: &T) {
    if let Ok(line) = serde_json::to_string(value) {
        let _ = tx.send(line);
    }
}

/// A short thread name from its first message.
fn title_from(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or(DEFAULT_TITLE);
    let mut title: String = line.chars().take(60).collect();
    if line.chars().count() > 60 {
        title.push('…');
    }
    title
}

/// The empty folder of its own a thread without a project works in
/// (`<octet home>/chats/<thread id>`), made now.
fn new_chat_folder(paths: &Paths, thread: &str) -> Result<PathBuf> {
    let folder = paths.chat_dir(thread);
    std::fs::create_dir_all(&folder)
        .map_err(|err| anyhow!("Could not make a folder for this thread ({err})."))?;
    existing_dir(&folder)
}

/// Maximum number of extra context folders linked to one thread or project.
const MAX_EXTRA_DIRS: usize = 20;

fn dir_key(path: &Path) -> String {
    let text = path.to_string_lossy();
    let trimmed = text.trim_end_matches(['/', '\\']);
    let kept = if trimmed.is_empty() { text.as_ref() } else { trimmed };
    #[cfg(windows)]
    {
        kept.replace('/', "\\").to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        kept.to_string()
    }
}

fn normalize_extra_dirs(project_dir: &Path, dirs: Vec<PathBuf>) -> Result<Vec<PathBuf>> {
    let project_key = dir_key(&existing_dir(project_dir).unwrap_or_else(|_| project_dir.to_path_buf()));
    let mut seen = std::collections::BTreeSet::new();
    seen.insert(project_key);
    let mut out = Vec::new();
    for dir in dirs {
        let resolved = existing_dir(&dir)?;
        if seen.insert(dir_key(&resolved)) {
            if out.len() >= MAX_EXTRA_DIRS {
                bail!("At most {MAX_EXTRA_DIRS} extra context folders can be linked at once.");
            }
            out.push(resolved);
        }
    }
    Ok(out)
}

fn existing_dir(path: &Path) -> Result<PathBuf> {
    let full =
        std::fs::canonicalize(path).map_err(|_| anyhow!("The folder {} does not exist.", path.display()))?;
    if !full.is_dir() {
        bail!("{} is not a folder.", path.display());
    }
    Ok(plain_path(full))
}

/// Windows hands back `\\?\C:\…` paths, which many programs (the vendor CLIs
/// among them) do not accept as a working folder.
fn plain_path(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => PathBuf::from(rest),
        _ => path,
    }
}

/// Whether the thread's log ends inside a turn.
fn turn_left_open(events_file: &Path) -> bool {
    let mut open = false;
    for event in live(eventlog::read(events_file, 0).unwrap_or_default()) {
        match event.kind {
            EventKind::TurnStarted { .. } => open = true,
            EventKind::TurnCompleted { .. } => open = false,
            _ => {}
        }
    }
    open
}

/// Whether an account of this kind can be added for this provider, and the
/// address to keep with it. Subscriptions go with the vendors' own
/// programs, API keys with the services Octet talks to itself; the two are
/// never mixed up.
fn check_new_account(provider: &str, kind: AccountKind, base_url: Option<String>) -> Result<Option<String>> {
    use octet_backend::provider::{api_provider, is_known, provider_name};
    if !is_known(provider) {
        bail!("Octet does not know a provider called `{provider}`.");
    }
    let name = provider_name(provider).unwrap_or(provider);
    let base_url = base_url.map(|url| url.trim().to_string()).filter(|url| !url.is_empty());
    match (api_provider(provider), kind) {
        (Some(_), AccountKind::Subscription) => {
            bail!("{name} is used with an API key, not by signing in with a subscription.")
        }
        (None, AccountKind::ApiKey) => {
            bail!("{name} is used by signing in with your subscription, not with an API key.")
        }
        (None, AccountKind::Subscription) => Ok(None),
        (Some(spec), AccountKind::ApiKey) => {
            if spec.needs_base_url() && base_url.is_none() {
                bail!("{name} needs the address of the service, for example http://localhost:11434/v1.");
            }
            if base_url
                .as_deref()
                .is_some_and(|url| !(url.starts_with("http://") || url.starts_with("https://")))
            {
                bail!("The address of the service must start with http:// or https://.");
            }
            Ok(base_url)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn services_are_the_lists_the_desktop_app_gives_its_page() {
        let Response::Services { providers, api_providers } = services() else {
            panic!("`services` answers with the services");
        };
        let programs: Vec<&str> =
            octet_accounts::sign_in_providers().into_iter().map(|spec| spec.id).collect();
        assert_eq!(providers.iter().map(|program| program.id.as_str()).collect::<Vec<_>>(), programs);
        assert!(!providers.is_empty() && providers.iter().all(|program| !program.name.is_empty()));
        let keys: Vec<&str> = octet_backend::provider::API_PROVIDERS.iter().map(|spec| spec.id).collect();
        assert_eq!(api_providers.iter().map(|service| service.id.as_str()).collect::<Vec<_>>(), keys);
        for (service, spec) in api_providers.iter().zip(octet_backend::provider::API_PROVIDERS.iter()) {
            assert_eq!(service.needs_base_url, spec.needs_base_url(), "{}", service.id);
        }
        // A window learns it can ask from the engine's hello.
        assert!(octet_core::proto::CAPABILITIES.contains(&"services"));
    }

    #[test]
    fn accounts_are_added_only_in_the_kind_their_provider_takes() {
        let add = |provider: &str, kind, url: Option<&str>| {
            check_new_account(provider, kind, url.map(str::to_string)).map_err(|err| err.to_string())
        };
        assert_eq!(add("claude", AccountKind::Subscription, None), Ok(None));
        assert_eq!(add("openai-api", AccountKind::ApiKey, None), Ok(None));
        assert_eq!(
            add("openai-api", AccountKind::ApiKey, Some(" http://127.0.0.1:9/v1 ")),
            Ok(Some("http://127.0.0.1:9/v1".into()))
        );
        assert!(add("openai-api", AccountKind::Subscription, None).unwrap_err().contains("with an API key"));
        assert!(add("codex", AccountKind::ApiKey, None).unwrap_err().contains("with your subscription"));
        assert!(add("compatible", AccountKind::ApiKey, None).unwrap_err().contains("needs the address"));
        assert!(add("compatible", AccountKind::ApiKey, Some("localhost:1")).unwrap_err().contains("http://"));
        assert!(add("nothing", AccountKind::ApiKey, None).unwrap_err().contains("does not know"));
    }

    #[test]
    fn a_kept_model_list_is_fresh_only_when_young_and_made_by_this_version() {
        let now = Utc::now();
        let max_age = chrono::Duration::seconds(CATALOG_MAX_AGE_SECS);
        let young = now - chrono::Duration::minutes(10);
        let old = now - max_age - chrono::Duration::seconds(1);
        assert!(catalog_fresh(young, "1.7.0", CATALOG_FORMAT, now, "1.7.0", max_age));
        assert!(!catalog_fresh(young, "1.7.0", 0, now, "1.7.0", max_age));
        assert!(!catalog_fresh(young, "1.7.0", CATALOG_FORMAT - 1, now, "1.7.0", max_age));
        assert!(!catalog_fresh(young, "1.6.0", CATALOG_FORMAT, now, "1.7.0", max_age));
        assert!(!catalog_fresh(young, "", CATALOG_FORMAT, now, "1.7.0", max_age));
        assert!(!catalog_fresh(old, "1.7.0", CATALOG_FORMAT, now, "1.7.0", max_age));
        // Right at the limit it is asked again.
        assert!(!catalog_fresh(now - max_age, "1.7.0", CATALOG_FORMAT, now, "1.7.0", max_age));
    }

    #[test]
    fn a_model_list_kept_by_an_older_version_still_reads_and_a_new_one_carries_this_version() {
        let dir = std::env::temp_dir().join(format!("octet-catalog-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("octet.db")).unwrap();
        let max_age = chrono::Duration::seconds(CATALOG_MAX_AGE_SECS);
        // As 1.6.0 and older kept it: no `by`, no `format`, and no `program_stamp`.
        let old = serde_json::json!({
            "at": Utc::now(),
            "catalog": {
                "provider": "antigravity",
                "name": "Antigravity",
                "models": [{ "id": "gemini-4-neon-high", "name": "Gemini 4 Neon (High)" }]
            }
        });
        store.set_setting("catalog:antigravity", &old).unwrap();
        let read = store.setting::<CachedCatalog>("catalog:antigravity").expect("an old list still reads");
        assert_eq!(read.by, "");
        assert_eq!(read.format, 0);
        assert_eq!(read.program_stamp, None);
        assert_eq!(read.catalog.models[0].name, "Gemini 4 Neon (High)");
        assert!(!catalog_fresh(read.at, &read.by, read.format, Utc::now(), octet_core::VERSION, max_age));

        // Same version written before `format` bumped: still reads and is stale.
        let same_version_no_format = serde_json::json!({
            "at": Utc::now(),
            "by": octet_core::VERSION,
            "catalog": read.catalog
        });
        store.set_setting("catalog:antigravity", &same_version_no_format).unwrap();
        let read = store.setting::<CachedCatalog>("catalog:antigravity").unwrap();
        assert_eq!(read.format, 0);
        assert!(!catalog_fresh(read.at, &read.by, read.format, Utc::now(), octet_core::VERSION, max_age));

        let kept = CachedCatalog::now(read.catalog, Some("stamp-v1".to_string()));
        assert_eq!(kept.by, octet_core::VERSION);
        assert_eq!(kept.format, CATALOG_FORMAT);
        assert_eq!(kept.program_stamp.as_deref(), Some("stamp-v1"));
        store.set_setting("catalog:antigravity", &kept).unwrap();
        let raw = store.setting::<serde_json::Value>("catalog:antigravity").unwrap();
        assert_eq!(raw["by"], octet_core::VERSION);
        assert_eq!(raw["format"], CATALOG_FORMAT);
        assert_eq!(raw["program_stamp"], "stamp-v1");
        let again = store.setting::<CachedCatalog>("catalog:antigravity").unwrap();
        assert_eq!(again.program_stamp.as_deref(), Some("stamp-v1"));
        assert!(catalog_fresh(again.at, &again.by, again.format, Utc::now(), octet_core::VERSION, max_age));
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn titles_are_short_single_lines() {
        assert_eq!(title_from("\n  Fix the login bug\nplease"), "Fix the login bug");
        assert_eq!(title_from(&"x".repeat(100)).chars().count(), 61);
        assert_eq!(title_from("   "), DEFAULT_TITLE);
    }

    #[test]
    fn plain_paths_drop_the_windows_prefix() {
        assert_eq!(plain_path(PathBuf::from(r"\\?\C:\work")), PathBuf::from(r"C:\work"));
        assert_eq!(
            plain_path(PathBuf::from(r"\\?\UNC\server\share")),
            PathBuf::from(r"\\?\UNC\server\share")
        );
        assert_eq!(plain_path(PathBuf::from("/home/me")), PathBuf::from("/home/me"));
    }

    #[tokio::test]
    async fn idle_exit_crossing_send_gets_stay_not_shutdown() {
        let dir = std::env::temp_dir().join(format!("octet-idle-race-{}", octet_core::new_id()));
        let paths = Paths::at(&dir);
        paths.ensure().unwrap();
        let (inbox, _rx) = mpsc::unbounded_channel();
        let mut engine = Engine::load(paths, inbox).unwrap();
        let snapshot: ThreadSnapshot = serde_json::from_value(serde_json::json!({
            "meta": {
                "id": "th",
                "title": "Test",
                "project_dir": dir,
                "target": { "provider": "claude", "model": "claude-fake" },
                "permission": "full_auto",
                "status": "idle",
                "created_at": Utc::now(),
                "updated_at": Utc::now(),
            }
        }))
        .unwrap();
        engine.threads.insert("th".into(), snapshot);
        let (tx, mut rx) = mpsc::unbounded_channel();
        engine.runners.insert(
            "th".into(),
            Slot {
                phase: Phase::Connected { conn: 1, tx, version: octet_core::VERSION.into() },
                pid: None,
                pending: Vec::new(),
                resume_queue: false,
                handover: false,
                instructions: None,
                background: false,
                work_pending: false,
                last_work_at: None,
            },
        );

        // Engine pushes Send; concurrently an in-flight IdleExit arrives from the runner.
        engine
            .command_runner(
                "th",
                RunnerCommand::Send {
                    text: "hello".into(),
                    prompt: None,
                    attachments: Vec::new(),
                    lines: Vec::new(),
                    note: None,
                    by_octet: false,
                    hold: false,
                    wait_for_helpers: false,
                    from_thread: None,
                    from_title: None,
                },
                false,
            )
            .unwrap();
        engine.on_runner_message(1, "th", RunnerMessage::IdleExit);

        let first: RunnerCommand = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        let second: RunnerCommand = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert!(matches!(first, RunnerCommand::Send { .. }), "{first:?}");
        assert!(matches!(second, RunnerCommand::Stay), "crossed IdleExit must get Stay, got {second:?}");
        assert!(matches!(engine.runners["th"].phase, Phase::Connected { conn: 1, .. }));

        // Clear work_pending & last_work_at, then report background = true via State:
        // keeps_runner must still return true and IdleExit must still get Stay.
        engine.runners.get_mut("th").unwrap().work_pending = false;
        engine.runners.get_mut("th").unwrap().last_work_at = None;
        engine.on_runner_message(
            1,
            "th",
            RunnerMessage::State(octet_core::proto::RunnerState {
                status: ThreadStatus::Idle,
                queue: Vec::new(),
                sessions: BTreeMap::new(),
                usage: None,
                reset_sessions: false,
                queue_held: false,
                questions: Vec::new(),
                background: true,
                compacting_since: None,
            }),
        );
        assert!(engine.keeps_runner("th"));
        engine.on_runner_message(1, "th", RunnerMessage::IdleExit);
        let third: RunnerCommand = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert!(matches!(third, RunnerCommand::Stay), "background=true must get Stay, got {third:?}");

        drop(engine);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn queued_send_interrupt_and_dequeue_clears_work_pending() {
        let dir = std::env::temp_dir().join(format!("octet-dequeue-wp-{}", octet_core::new_id()));
        let paths = Paths::at(&dir);
        paths.ensure().unwrap();
        let (inbox, _rx) = mpsc::unbounded_channel();
        let mut engine = Engine::load(paths.clone(), inbox).unwrap();
        let snapshot: ThreadSnapshot = serde_json::from_value(serde_json::json!({
            "meta": {
                "id": "th",
                "title": "t",
                "project_dir": dir,
                "target": { "provider": "claude", "model": "default" },
                "permission": "accept_edits",
                "status": "running",
                "created_at": Utc::now(),
                "updated_at": Utc::now(),
            }
        }))
        .unwrap();
        engine.threads.insert("th".into(), snapshot);
        let (tx, _rx) = mpsc::unbounded_channel();
        engine.runners.insert(
            "th".into(),
            Slot {
                phase: Phase::Connected { conn: 1, tx, version: octet_core::VERSION.into() },
                pid: None,
                pending: Vec::new(),
                resume_queue: false,
                handover: false,
                instructions: None,
                background: false,
                work_pending: false,
                last_work_at: None,
            },
        );

        // A queued Send while already busy sets work_pending = true.
        engine
            .command_runner(
                "th",
                RunnerCommand::Send {
                    text: "queued".into(),
                    prompt: None,
                    attachments: Vec::new(),
                    lines: Vec::new(),
                    note: None,
                    by_octet: false,
                    hold: false,
                    wait_for_helpers: false,
                    from_thread: None,
                    from_title: None,
                },
                false,
            )
            .unwrap();
        assert!(engine.runners["th"].work_pending);

        // Runner acknowledges the queued message via State (not TurnStarted).
        let queued = octet_core::model::QueuedMessage {
            id: 1,
            text: "queued".into(),
            prompt: None,
            attachments: Vec::new(),
            by_octet: false,
            queued_at: Some(Utc::now()),
            wait_for_helpers: false,
            from_thread: None,
            from_title: None,
        };
        engine.on_runner_message(
            1,
            "th",
            RunnerMessage::State(octet_core::proto::RunnerState {
                status: ThreadStatus::Running,
                queue: vec![queued],
                sessions: BTreeMap::new(),
                usage: None,
                reset_sessions: false,
                queue_held: false,
                questions: Vec::new(),
                background: false,
                compacting_since: None,
            }),
        );
        assert!(!engine.runners["th"].work_pending, "State with busy/queue must clear work_pending");

        // Even if work_pending were still set before an interrupted turn ends,
        // TurnCompleted clears it so Dequeue -> idle allows IdleExit.
        engine.runners.get_mut("th").unwrap().work_pending = true;
        engine.on_runner_message(
            1,
            "th",
            RunnerMessage::Event(octet_core::event::Event {
                seq: Some(1),
                ts: Utc::now(),
                kind: EventKind::TurnCompleted { stop: StopReason::Interrupted, usage: None },
            }),
        );
        assert!(!engine.runners["th"].work_pending, "TurnCompleted must clear work_pending");

        // Dequeue leaves the runner idle with an empty queue.
        engine.on_runner_message(
            1,
            "th",
            RunnerMessage::State(octet_core::proto::RunnerState {
                status: ThreadStatus::Idle,
                queue: Vec::new(),
                sessions: BTreeMap::new(),
                usage: None,
                reset_sessions: false,
                queue_held: false,
                questions: Vec::new(),
                background: false,
                compacting_since: None,
            }),
        );
        engine.runners.get_mut("th").unwrap().last_work_at = None;
        assert!(!engine.keeps_runner("th"), "idle runner after dequeue must not be kept");

        drop(engine);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn helper_never_started_warns_parent_once() {
        let dir = std::env::temp_dir().join(format!("octet-helper-never-{}", octet_core::new_id()));
        let paths = Paths::at(&dir);
        paths.ensure().unwrap();
        let (inbox, _rx) = mpsc::unbounded_channel();
        let mut engine = Engine::load(paths.clone(), inbox).unwrap();

        let make_thread = |id: &str, parent: Option<&str>, status: &str| -> ThreadSnapshot {
            serde_json::from_value(serde_json::json!({
                "meta": {
                    "id": id,
                    "title": format!("title-{id}"),
                    "project_dir": dir,
                    "target": { "provider": "claude", "model": "claude-fake" },
                    "permission": "full_auto",
                    "status": status,
                    "parent": parent,
                    "created_at": Utc::now(),
                    "updated_at": Utc::now(),
                }
            }))
            .unwrap()
        };
        engine.threads.insert("parent".into(), make_thread("parent", None, "running"));
        engine.threads.insert("child".into(), make_thread("child", Some("parent"), "idle"));

        let (ui_tx, mut ui_rx) = mpsc::unbounded_channel();
        let mut subs = HashSet::new();
        subs.insert("parent".into());
        engine.uis.insert(1, Ui { tx: ui_tx, subscriptions: subs, background: false });

        let started_at = Instant::now();
        engine.helper_watch.insert(
            "child".into(),
            delegate::HelperWatch {
                parent: "parent".into(),
                title: "researcher: never starts".into(),
                started: false,
                last_activity: started_at,
                warned: false,
            },
        );

        let after_limit = started_at + delegate::helper_silent_limit() + Duration::from_secs(1);
        engine.check_helper_watch(after_limit);
        // Calling again later must NOT warn a second time.
        engine.check_helper_watch(after_limit + Duration::from_secs(120));

        let mut silent_notifs = 0;
        let mut silent_events = 0;
        while let Ok(line) = ui_rx.try_recv() {
            let frame: EngineFrame = serde_json::from_str(&line).unwrap();
            match frame {
                EngineFrame::Notify(Notification::HelperSilent { parent, child, title, started, .. }) => {
                    assert_eq!(parent, "parent");
                    assert_eq!(child, "child");
                    assert_eq!(title, "researcher: never starts");
                    assert!(!started);
                    silent_notifs += 1;
                }
                EngineFrame::Notify(Notification::Event {
                    thread,
                    event: Event { kind: EventKind::HelperSilent { child, started, .. }, .. },
                }) => {
                    assert_eq!(thread, "parent");
                    assert_eq!(child, "child");
                    assert!(!started);
                    silent_events += 1;
                }
                _ => {}
            }
        }
        assert_eq!(silent_notifs, 1, "expected exactly 1 HelperSilent notification");
        assert_eq!(silent_events, 1, "expected exactly 1 HelperSilent event");

        drop(engine);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn force_stop_without_runner_and_fallback_deadline_cleanup() {
        let dir = std::env::temp_dir().join(format!("octet-force-stop-{}", octet_core::new_id()));
        let paths = Paths::at(&dir);
        paths.ensure().unwrap();
        let (inbox, _rx) = mpsc::unbounded_channel();
        let mut engine = Engine::load(paths.clone(), inbox).unwrap();

        let make_running = |id: &str| -> ThreadSnapshot {
            serde_json::from_value(serde_json::json!({
                "meta": {
                    "id": id,
                    "title": id,
                    "project_dir": dir,
                    "target": { "provider": "claude", "model": "claude-fake" },
                    "permission": "full_auto",
                    "status": "running",
                    "created_at": Utc::now(),
                    "updated_at": Utc::now(),
                }
            }))
            .unwrap()
        };

        // 1. Thread running with NO live runner: immediately cleaned up to Idle + Interrupted.
        engine.threads.insert("orphan".into(), make_running("orphan"));
        engine.force_stop_thread("orphan").unwrap();
        let snap = &engine.threads["orphan"];
        assert_eq!(snap.meta.status, ThreadStatus::Idle);
        assert_eq!(snap.meta.last_stop, Some(StopReason::Interrupted));
        let evs = eventlog::read(&paths.events_file("orphan"), 0).unwrap();
        assert!(evs
            .iter()
            .any(|e| matches!(e.kind, EventKind::TurnCompleted { stop: StopReason::Interrupted, .. })));

        // 2. Thread running with a connected runner that ignores ForceStop:
        //    3-second fallback clears runner, marks Idle + Interrupted, appends TurnCompleted.
        engine.threads.insert("wedged".into(), make_running("wedged"));
        let (tx, mut rx) = mpsc::unbounded_channel();
        engine.runners.insert(
            "wedged".into(),
            Slot {
                phase: Phase::Connected { conn: 7, tx, version: octet_core::VERSION.into() },
                pid: None,
                pending: Vec::new(),
                resume_queue: false,
                handover: false,
                instructions: None,
                background: false,
                work_pending: false,
                last_work_at: None,
            },
        );
        engine.force_stop_thread("wedged").unwrap();
        let cmd: RunnerCommand = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert!(matches!(cmd, RunnerCommand::ForceStop));
        assert!(engine.force_stopping.contains_key("wedged"));

        // Trigger the 3-second fallback deadline.
        engine.check_force_stopping(Instant::now() + Duration::from_secs(4));
        assert!(!engine.runners.contains_key("wedged"));
        assert!(!engine.force_stopping.contains_key("wedged"));
        let snap = &engine.threads["wedged"];
        assert_eq!(snap.meta.status, ThreadStatus::Idle);
        assert_eq!(snap.meta.last_stop, Some(StopReason::Interrupted));
        let evs = eventlog::read(&paths.events_file("wedged"), 0).unwrap();
        assert!(evs
            .iter()
            .any(|e| matches!(e.kind, EventKind::TurnCompleted { stop: StopReason::Interrupted, .. })));

        drop(engine);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn account_usage_ignores_stale_past_resets_at_and_keeps_future_resets_at() {
        let dir = std::env::temp_dir().join(format!("octet-stale-reset-{}", octet_core::new_id()));
        let paths = Paths::at(&dir);
        paths.ensure().unwrap();
        let (inbox, _rx) = mpsc::unbounded_channel();
        let mut engine = Engine::load(paths, inbox).unwrap();
        let account: Account = serde_json::from_value(serde_json::json!({
            "id": "acc-1",
            "provider": "claude",
            "kind": "subscription",
            "label": "Main",
            "created_at": Utc::now(),
        }))
        .unwrap();
        engine.accounts.push(account);

        let before = Utc::now();
        let past_reset = before - chrono::Duration::minutes(15);
        engine.account_usage(
            "acc-1",
            &[RateWindow { name: "5h".into(), used_percent: Some(100.0), resets_at: Some(past_reset) }],
            Some(true),
            true,
        );
        let acc = &engine.accounts[0];
        assert_eq!(acc.limit_resets_at, None, "stale past resets_at must be ignored");
        let exhausted = acc.exhausted_until.expect("exhausted_until must be set");
        assert!(exhausted > before + chrono::Duration::minutes(55), "expected ~1h fallback, got {exhausted}");
        assert!(exhausted <= Utc::now() + chrono::Duration::hours(1) + chrono::Duration::seconds(5));

        let future_reset = Utc::now() + chrono::Duration::minutes(42);
        engine.account_usage(
            "acc-1",
            &[RateWindow { name: "5h".into(), used_percent: Some(100.0), resets_at: Some(future_reset) }],
            Some(true),
            true,
        );
        let acc = &engine.accounts[0];
        assert_eq!(acc.limit_resets_at, Some(future_reset), "future resets_at must be kept");
        assert_eq!(acc.exhausted_until, Some(future_reset));

        drop(engine);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn thread_move_project_preserves_updated_at() {
        let dir = std::env::temp_dir().join(format!("octet-move-ts-{}", octet_core::new_id()));
        let proj_a = dir.join("proj-a");
        let proj_b = dir.join("proj-b");
        std::fs::create_dir_all(&proj_a).unwrap();
        std::fs::create_dir_all(&proj_b).unwrap();
        let paths = Paths::at(dir.join("home"));
        paths.ensure().unwrap();
        let (inbox, _rx) = mpsc::unbounded_channel();
        let mut engine = Engine::load(paths, inbox).unwrap();

        let original_updated = Utc::now() - chrono::Duration::hours(5);
        let snap: ThreadSnapshot = serde_json::from_value(serde_json::json!({
            "meta": {
                "id": "t-move",
                "title": "Old thread",
                "project_dir": proj_a,
                "target": { "provider": "claude", "model": "claude-fake" },
                "permission": "full_auto",
                "status": "idle",
                "created_at": original_updated,
                "updated_at": original_updated,
            }
        }))
        .unwrap();
        engine.threads.insert("t-move".into(), snap);

        let resp = engine.thread_move_project("t-move", proj_b).unwrap();
        let Response::Thread(moved) = resp else { panic!("expected Thread response") };
        assert_eq!(moved.meta.updated_at, original_updated, "moving project must preserve updated_at");

        drop(engine);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn claude_console_credit_error_omits_entrypoint_on_next_turn_and_emits_info() {
        let dir = std::env::temp_dir().join(format!("octet-credit-ep-{}", octet_core::new_id()));
        let paths = Paths::at(&dir);
        paths.ensure().unwrap();
        let (inbox, _rx) = mpsc::unbounded_channel();
        let mut engine = Engine::load(paths.clone(), inbox).unwrap();

        let snap: ThreadSnapshot = serde_json::from_value(serde_json::json!({
            "meta": {
                "id": "t-claude",
                "title": "Claude thread",
                "project_dir": dir,
                "target": { "provider": "claude", "model": "claude-sonnet" },
                "account": "acc-claude",
                "permission": "full_auto",
                "status": "running",
                "created_at": Utc::now(),
                "updated_at": Utc::now(),
            }
        }))
        .unwrap();
        engine.threads.insert("t-claude".into(), snap);
        let (tx, mut rx) = mpsc::unbounded_channel();
        engine.runners.insert(
            "t-claude".into(),
            Slot {
                phase: Phase::Connected { conn: 1, tx, version: octet_core::VERSION.into() },
                pid: None,
                pending: Vec::new(),
                resume_queue: false,
                handover: false,
                instructions: None,
                background: false,
                work_pending: false,
                last_work_at: None,
            },
        );
        assert!(!engine.runner_config("t-claude", false).unwrap().omit_entrypoint);

        engine.on_runner_message(
            1,
            "t-claude",
            RunnerMessage::Event(Event::ephemeral(EventKind::Error {
                message: "Your credit balance is too low to access the Anthropic API.".into(),
                kind: ErrorKind::Backend,
                lasting: false,
            })),
        );
        assert!(engine.claude_omit_entrypoint.contains("acc-claude"));
        assert!(engine.runner_config("t-claude", false).unwrap().omit_entrypoint);
        let mut saw_say = false;
        let mut saw_configure = false;
        while let Ok(raw) = rx.try_recv() {
            match serde_json::from_str::<RunnerCommand>(&raw).unwrap() {
                RunnerCommand::Say { text } if text.contains("Console credits") => saw_say = true,
                RunnerCommand::Configure(cfg) if cfg.omit_entrypoint => saw_configure = true,
                _ => {}
            }
        }
        assert!(saw_say, "expected RunnerCommand::Say notice on credit error");
        assert!(saw_configure, "expected RunnerCommand::Configure with omit_entrypoint=true");

        drop(engine);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sleep_jump_detected_catches_suspend_and_ignores_normal_ticks() {
        assert!(!sleep_jump_detected(chrono::Duration::seconds(1), Duration::from_secs(1)));
        assert!(!sleep_jump_detected(chrono::Duration::seconds(10), Duration::from_secs(1)));
        assert!(!sleep_jump_detected(chrono::Duration::seconds(-30), Duration::from_secs(1)));
        assert!(!sleep_jump_detected(chrono::Duration::seconds(20), Duration::from_secs(1)));
        assert!(sleep_jump_detected(chrono::Duration::seconds(21), Duration::from_secs(1)));
        assert!(sleep_jump_detected(chrono::Duration::seconds(120), Duration::from_secs(1)));
        assert!(sleep_jump_detected(chrono::Duration::seconds(60), Duration::from_secs(60)));
    }

    #[tokio::test]
    async fn recycle_idle_provider_runners_shuts_down_idle_claude_and_codex_only() {
        let dir = std::env::temp_dir().join(format!("octet-recycle-idle-{}", octet_core::new_id()));
        let paths = Paths::at(&dir);
        paths.ensure().unwrap();
        let (inbox, _rx) = mpsc::unbounded_channel();
        let mut engine = Engine::load(paths, inbox).unwrap();

        let make_thread = |id: &str, provider: &str, status: &str| -> ThreadSnapshot {
            serde_json::from_value(serde_json::json!({
                "meta": {
                    "id": id,
                    "title": id,
                    "project_dir": dir,
                    "target": { "provider": provider, "model": "default" },
                    "permission": "full_auto",
                    "status": status,
                    "created_at": Utc::now(),
                    "updated_at": Utc::now(),
                }
            }))
            .unwrap()
        };

        let make_slot = |conn: u64, tx: Tx, background: bool| Slot {
            phase: Phase::Connected { conn, tx, version: octet_core::VERSION.into() },
            pid: None,
            pending: Vec::new(),
            resume_queue: false,
            handover: false,
            instructions: None,
            background,
            work_pending: false,
            last_work_at: None,
        };

        engine.threads.insert("idle-claude".into(), make_thread("idle-claude", "claude", "idle"));
        engine.threads.insert("idle-codex".into(), make_thread("idle-codex", "codex", "idle"));
        engine.threads.insert("busy-claude".into(), make_thread("busy-claude", "claude", "running"));
        engine.threads.insert("bg-claude".into(), make_thread("bg-claude", "claude", "idle"));
        engine.threads.insert("idle-other".into(), make_thread("idle-other", "antigravity", "idle"));

        let (tx_ic, mut rx_ic) = mpsc::unbounded_channel();
        let (tx_ix, mut rx_ix) = mpsc::unbounded_channel();
        let (tx_bc, mut rx_bc) = mpsc::unbounded_channel();
        let (tx_bg, mut rx_bg) = mpsc::unbounded_channel();
        let (tx_ot, mut rx_ot) = mpsc::unbounded_channel();

        engine.runners.insert("idle-claude".into(), make_slot(1, tx_ic, false));
        engine.runners.insert("idle-codex".into(), make_slot(2, tx_ix, false));
        engine.runners.insert("busy-claude".into(), make_slot(3, tx_bc, false));
        engine.runners.insert("bg-claude".into(), make_slot(4, tx_bg, true));
        engine.runners.insert("idle-other".into(), make_slot(5, tx_ot, false));

        engine.recycle_idle_provider_runners();

        let cmd_ic: RunnerCommand = serde_json::from_str(&rx_ic.try_recv().unwrap()).unwrap();
        assert!(
            matches!(cmd_ic, RunnerCommand::Shutdown),
            "expected Shutdown for idle-claude, got {cmd_ic:?}"
        );
        assert!(matches!(engine.runners["idle-claude"].phase, Phase::Leaving { conn: 1 }));

        let cmd_ix: RunnerCommand = serde_json::from_str(&rx_ix.try_recv().unwrap()).unwrap();
        assert!(
            matches!(cmd_ix, RunnerCommand::Shutdown),
            "expected Shutdown for idle-codex, got {cmd_ix:?}"
        );
        assert!(matches!(engine.runners["idle-codex"].phase, Phase::Leaving { conn: 2 }));

        assert!(rx_bc.try_recv().is_err(), "busy runner must not be recycled");
        assert!(matches!(engine.runners["busy-claude"].phase, Phase::Connected { conn: 3, .. }));

        assert!(rx_bg.try_recv().is_err(), "background=true runner must not be recycled");
        assert!(matches!(engine.runners["bg-claude"].phase, Phase::Connected { conn: 4, .. }));

        assert!(rx_ot.try_recv().is_err(), "non-claude/codex runner must not be recycled");
        assert!(matches!(engine.runners["idle-other"].phase, Phase::Connected { conn: 5, .. }));

        drop(engine);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn last_turn_completed_at_updates_on_completed_and_clears_on_compacted_and_cleared() {
        let dir = std::env::temp_dir().join(format!("octet-last-turn-ts-{}", octet_core::new_id()));
        let paths = Paths::at(dir.clone());
        paths.ensure().unwrap();
        let (inbox, _rx) = mpsc::unbounded_channel();
        let mut engine = Engine::load(paths, inbox).unwrap();
        let snapshot: ThreadSnapshot = serde_json::from_value(serde_json::json!({
            "meta": {
                "id": "th-ts",
                "title": "Test",
                "project_dir": ".",
                "target": { "provider": "claude", "model": "claude-sonnet-4" },
                "status": "idle",
                "created_at": "2026-12-01T00:00:00Z",
                "updated_at": "2026-12-01T00:00:00Z"
            }
        }))
        .unwrap();
        engine.threads.insert("th-ts".into(), snapshot);
        let (tx, _rx_runner) = mpsc::unbounded_channel();
        engine.runners.insert(
            "th-ts".into(),
            Slot {
                phase: Phase::Connected { conn: 1, tx, version: octet_core::VERSION.into() },
                pid: None,
                pending: Vec::new(),
                resume_queue: false,
                handover: false,
                instructions: None,
                background: false,
                work_pending: false,
                last_work_at: None,
            },
        );

        // Interrupted turn does not set last_turn_completed_at.
        engine.on_runner_message(
            1,
            "th-ts",
            RunnerMessage::Event(Event {
                seq: Some(1),
                ts: Utc::now(),
                kind: EventKind::TurnCompleted { stop: StopReason::Interrupted, usage: None },
            }),
        );
        assert!(engine.threads["th-ts"].meta.last_turn_completed_at.is_none());

        // Completed turn sets last_turn_completed_at.
        engine.on_runner_message(
            1,
            "th-ts",
            RunnerMessage::Event(Event {
                seq: Some(2),
                ts: Utc::now(),
                kind: EventKind::TurnCompleted { stop: StopReason::Completed, usage: None },
            }),
        );
        assert!(engine.threads["th-ts"].meta.last_turn_completed_at.is_some());

        // Compacted clears last_turn_completed_at.
        engine.on_runner_message(
            1,
            "th-ts",
            RunnerMessage::Event(Event {
                seq: Some(3),
                ts: Utc::now(),
                kind: EventKind::Compacted { summary: "summary".into() },
            }),
        );
        assert!(engine.threads["th-ts"].meta.last_turn_completed_at.is_none());

        // Completed turn sets it again, then Cleared clears it.
        engine.on_runner_message(
            1,
            "th-ts",
            RunnerMessage::Event(Event {
                seq: Some(4),
                ts: Utc::now(),
                kind: EventKind::TurnCompleted { stop: StopReason::Completed, usage: None },
            }),
        );
        assert!(engine.threads["th-ts"].meta.last_turn_completed_at.is_some());

        engine.on_runner_message(
            1,
            "th-ts",
            RunnerMessage::Event(Event { seq: Some(5), ts: Utc::now(), kind: EventKind::Cleared }),
        );
        assert!(engine.threads["th-ts"].meta.last_turn_completed_at.is_none());

        drop(engine);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn start_compact_marks_compacting_immediately_and_clears_when_done() {
        let dir = std::env::temp_dir().join(format!("octet-compact-state-{}", octet_core::new_uuid()));
        let paths = Paths::at(&dir);
        paths.ensure().unwrap();
        let (tx_in, _rx_in) = mpsc::unbounded_channel();
        let mut engine = Engine::load(paths, tx_in).unwrap();
        let now = Utc::now();
        let snapshot: ThreadSnapshot = serde_json::from_value(serde_json::json!({
            "meta": {
                "id": "th-cmp",
                "title": "Compact state",
                "project_dir": dir.to_string_lossy(),
                "target": { "provider": "claude", "model": "sonnet" },
                "account": "a1",
                "permission": "ask",
                "status": "idle",
                "created_at": now,
                "updated_at": now
            },
            "queue": [],
            "usage": null
        }))
        .unwrap();
        engine.threads.insert("th-cmp".into(), snapshot);
        let (tx, mut rx_runner) = mpsc::unbounded_channel();
        engine.runners.insert(
            "th-cmp".into(),
            Slot {
                phase: Phase::Connected { conn: 1, tx, version: octet_core::VERSION.into() },
                pid: None,
                pending: Vec::new(),
                resume_queue: false,
                handover: false,
                instructions: None,
                background: false,
                work_pending: false,
                last_work_at: None,
            },
        );

        // Immediately upon start_compact, thread is Running with compacting_since set.
        engine.start_compact("th-cmp").unwrap();
        let cmd: RunnerCommand = serde_json::from_str(&rx_runner.try_recv().unwrap()).unwrap();
        assert!(matches!(cmd, RunnerCommand::Compact));
        assert_eq!(engine.threads["th-cmp"].meta.status, ThreadStatus::Running);
        let started =
            engine.threads["th-cmp"].meta.compacting_since.expect("compacting_since set immediately");

        // A stale pre-compact Idle state from the runner does not flicker back to Idle.
        engine.on_runner_message(
            1,
            "th-cmp",
            RunnerMessage::State(octet_core::proto::RunnerState {
                status: ThreadStatus::Idle,
                queue: Vec::new(),
                sessions: BTreeMap::new(),
                usage: None,
                reset_sessions: false,
                queue_held: false,
                questions: Vec::new(),
                background: false,
                compacting_since: None,
            }),
        );
        assert_eq!(engine.threads["th-cmp"].meta.status, ThreadStatus::Running);
        assert_eq!(engine.threads["th-cmp"].meta.compacting_since, Some(started));

        // Runner confirms compaction started, then finishes and goes Idle.
        engine.on_runner_message(
            1,
            "th-cmp",
            RunnerMessage::State(octet_core::proto::RunnerState {
                status: ThreadStatus::Running,
                queue: Vec::new(),
                sessions: BTreeMap::new(),
                usage: None,
                reset_sessions: false,
                queue_held: false,
                questions: Vec::new(),
                background: false,
                compacting_since: Some(Utc::now()),
            }),
        );
        assert_eq!(engine.threads["th-cmp"].meta.status, ThreadStatus::Running);
        assert_eq!(engine.threads["th-cmp"].meta.compacting_since, Some(started));

        engine.on_runner_message(
            1,
            "th-cmp",
            RunnerMessage::Event(Event {
                seq: Some(1),
                ts: Utc::now(),
                kind: EventKind::Compacted { summary: "summary".into() },
            }),
        );
        engine.on_runner_message(
            1,
            "th-cmp",
            RunnerMessage::State(octet_core::proto::RunnerState {
                status: ThreadStatus::Idle,
                queue: Vec::new(),
                sessions: BTreeMap::new(),
                usage: None,
                reset_sessions: false,
                queue_held: false,
                questions: Vec::new(),
                background: false,
                compacting_since: None,
            }),
        );
        assert_eq!(engine.threads["th-cmp"].meta.status, ThreadStatus::Idle);
        assert!(engine.threads["th-cmp"].meta.compacting_since.is_none());

        // If a queued message starts a normal turn right after compact, TurnStarted clears compacting_since.
        engine.start_compact("th-cmp").unwrap();
        assert!(engine.threads["th-cmp"].meta.compacting_since.is_some());
        engine.on_runner_message(
            1,
            "th-cmp",
            RunnerMessage::Event(Event {
                seq: Some(2),
                ts: Utc::now(),
                kind: EventKind::TurnStarted {
                    target: octet_core::model::Target::new("claude", "sonnet"),
                    account: Some("a1".into()),
                },
            }),
        );
        assert!(engine.threads["th-cmp"].meta.compacting_since.is_none());

        drop(engine);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn inter_thread_send_and_steer_preserve_human_draft_and_pass_attribution() {
        let dir = std::env::temp_dir().join(format!("octet-inter-thread-{}", octet_core::new_uuid()));
        let paths = Paths::at(&dir);
        paths.ensure().unwrap();
        let (tx_in, _rx_in) = mpsc::unbounded_channel();
        let mut engine = Engine::load(paths, tx_in).unwrap();
        let now = Utc::now();
        let account: Account = serde_json::from_value(serde_json::json!({
            "id": "a1",
            "provider": "claude",
            "label": "Claude",
            "kind": "api_key",
            "created_at": now
        }))
        .unwrap();
        engine.accounts.push(account);
        let mut snapshot: ThreadSnapshot = serde_json::from_value(serde_json::json!({
            "meta": {
                "id": "th-target",
                "title": "Captain",
                "project_dir": dir.to_string_lossy(),
                "target": { "provider": "claude", "model": "sonnet" },
                "account": "a1",
                "permission": "ask",
                "status": "idle",
                "created_at": now,
                "updated_at": now
            },
            "queue": [],
            "usage": null
        }))
        .unwrap();
        snapshot.draft =
            Some(octet_core::model::ThreadDraft { text: "human unsent reply".into(), updated_at: now });
        snapshot.meta.carried_on = 2;
        engine.threads.insert("th-target".into(), snapshot);
        let (tx, mut rx_runner) = mpsc::unbounded_channel();
        engine.runners.insert(
            "th-target".into(),
            Slot {
                phase: Phase::Connected { conn: 1, tx, version: octet_core::VERSION.into() },
                pid: None,
                pending: Vec::new(),
                resume_queue: false,
                handover: false,
                instructions: None,
                background: false,
                work_pending: false,
                last_work_at: None,
            },
        );

        // 1. Inter-thread Request::Send passes from_thread/from_title and keeps draft + carried_on.
        engine
            .request(
                0,
                Request::Send {
                    thread: "th-target".into(),
                    text: "Worker finished.".into(),
                    attachments: Vec::new(),
                    wait_for_helpers: false,
                    from_thread: Some("th-worker".into()),
                    from_title: Some("Worker A".into()),
                },
            )
            .unwrap();
        let mut cmds: Vec<RunnerCommand> = Vec::new();
        while let Ok(raw) = rx_runner.try_recv() {
            cmds.push(serde_json::from_str(&raw).unwrap());
        }
        assert!(
            cmds.iter().any(|cmd| matches!(
                cmd,
                RunnerCommand::Send { ref from_thread, ref from_title, .. }
                    if from_thread.as_deref() == Some("th-worker")
                    && from_title.as_deref() == Some("Worker A")
            )),
            "expected attributed RunnerCommand::Send, got {cmds:?}"
        );
        assert_eq!(
            engine.threads["th-target"].draft.as_ref().map(|d| d.text.as_str()),
            Some("human unsent reply"),
            "inter-thread Send must not clear the human's unsent draft"
        );
        assert_eq!(
            engine.threads["th-target"].meta.carried_on, 2,
            "inter-thread Send must not call user_spoke"
        );

        // 2. Inter-thread Request::Steer passes from_thread/from_title and does not call user_spoke.
        engine
            .request(
                0,
                Request::Steer {
                    thread: "th-target".into(),
                    queue_id: None,
                    text: Some("Worker follow-up".into()),
                    attachments: Vec::new(),
                    from_thread: Some("th-worker".into()),
                    from_title: Some("Worker A".into()),
                },
            )
            .unwrap();
        let mut cmds2: Vec<RunnerCommand> = Vec::new();
        while let Ok(raw) = rx_runner.try_recv() {
            cmds2.push(serde_json::from_str(&raw).unwrap());
        }
        assert!(
            cmds2.iter().any(|cmd| matches!(
                cmd,
                RunnerCommand::Steer { ref from_thread, ref from_title, .. }
                    if from_thread.as_deref() == Some("th-worker")
                    && from_title.as_deref() == Some("Worker A")
            )),
            "expected attributed RunnerCommand::Steer, got {cmds2:?}"
        );
        assert_eq!(engine.threads["th-target"].meta.carried_on, 2);

        // 2b. Octet automatic carry-on (`by_octet == true`) preserves the human's unsent draft.
        engine.threads.get_mut("th-target").unwrap().meta.waiting = Some(octet_core::model::Waiting {
            reason: octet_core::model::WaitReason::Limit,
            until: Some(now + chrono::Duration::minutes(10)),
            since: now,
            attempt: 3,
            message: "Waiting for reset.".into(),
            auto_continue: true,
        });
        engine.continue_now("th-target").unwrap();
        let mut cmds_carry: Vec<RunnerCommand> = Vec::new();
        while let Ok(raw) = rx_runner.try_recv() {
            cmds_carry.push(serde_json::from_str(&raw).unwrap());
        }
        assert!(
            cmds_carry.iter().any(|cmd| matches!(cmd, RunnerCommand::Send { by_octet: true, .. })),
            "expected by_octet RunnerCommand::Send, got {cmds_carry:?}"
        );
        assert_eq!(
            engine.threads["th-target"].draft.as_ref().map(|d| d.text.as_str()),
            Some("human unsent reply"),
            "automatic carry-on Send must not clear the human's unsent draft"
        );
        assert_eq!(engine.threads["th-target"].meta.carried_on, 3);

        // 3. Human Request::Send clears the draft and calls user_spoke.
        engine
            .request(
                0,
                Request::Send {
                    thread: "th-target".into(),
                    text: "Human message".into(),
                    attachments: Vec::new(),
                    wait_for_helpers: false,
                    from_thread: None,
                    from_title: None,
                },
            )
            .unwrap();
        assert!(engine.threads["th-target"].draft.is_none(), "human Send must clear unsent draft");
        assert_eq!(engine.threads["th-target"].meta.carried_on, 0, "human Send calls user_spoke");

        drop(engine);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn computer_use_and_sandbox_keep_display_awake_and_engine_alive() {
        let dir = std::env::temp_dir().join(format!("octet-cu-awake-{}", octet_core::new_uuid()));
        let paths = Paths::at(&dir);
        paths.ensure().unwrap();
        let (tx_in, _rx_in) = mpsc::unbounded_channel();
        let mut engine = Engine::load(paths, tx_in).unwrap();
        engine.computer.set_driver(Arc::new(octet_computer::fake::FakeDriver::new(Vec::new())));
        engine.settings.keep_awake = true;
        engine.settings.keep_awake_on_ac_only = false;
        engine.settings.auto_update = false;
        engine.settings.provider_updates = false;
        engine.settings.stay_on = false;
        engine.idle_timeout = Duration::from_secs(1);

        // Idle: awake is Off.
        engine.tick();
        assert_eq!(engine.awake.level(), AwakeLevel::Off);

        // Busy thread without Computer Use -> System awake only.
        let now = Utc::now();
        let snapshot: ThreadSnapshot = serde_json::from_value(serde_json::json!({
            "meta": {
                "id": "th-cu",
                "title": "CU Awake",
                "project_dir": dir.to_string_lossy(),
                "target": { "provider": "claude", "model": "sonnet" },
                "account": null,
                "permission": "ask",
                "status": "running",
                "created_at": now,
                "updated_at": now
            },
            "queue": [],
            "usage": null
        }))
        .unwrap();
        engine.threads.insert("th-cu".into(), snapshot);
        engine.tick();
        assert_eq!(engine.awake.level(), AwakeLevel::System);

        // Active AI Computer Use lock upgrades awake level to Display and keeps engine alive.
        let stale = Instant::now().checked_sub(Duration::from_secs(5)).unwrap_or_else(Instant::now);
        engine.last_busy = stale;
        engine.computer.lock = Some(computer::ControlLock {
            thread: "th-cu".into(),
            holder: octet_core::proto::ComputerHolder::Ai,
            window: None,
            paused_reason: None,
            last_action: None,
            expected_cursor: None,
        });
        engine.tick();
        assert_eq!(engine.awake.level(), AwakeLevel::Display);
        assert!(!engine.stopping, "active Computer Use must keep engine alive");

        // Even when the thread is idle, active Computer Use keeps Display awake and engine alive.
        engine.threads.get_mut("th-cu").unwrap().meta.status = ThreadStatus::Idle;
        engine.last_busy = stale;
        engine.tick();
        assert_eq!(engine.awake.level(), AwakeLevel::Display);
        assert!(!engine.stopping, "active Computer Use must keep engine alive without busy threads");

        // Pausing Computer Use drops back to Off when no thread is busy.
        engine.computer.lock.as_mut().unwrap().holder = octet_core::proto::ComputerHolder::Paused;
        engine.tick();
        assert_eq!(engine.awake.level(), AwakeLevel::Off);

        // User takeover also keeps display awake.
        engine.computer.lock.as_mut().unwrap().holder = octet_core::proto::ComputerHolder::User;
        engine.tick();
        assert_eq!(engine.awake.level(), AwakeLevel::Display);

        // Releasing the lock drops back to Off.
        engine.computer.lock = None;
        engine.tick();
        assert_eq!(engine.awake.level(), AwakeLevel::Off);

        // Active sandbox keeps display awake and prevents idle exit.
        engine.last_busy = stale;
        engine.computer.sandbox_active = true;
        engine.tick();
        assert_eq!(engine.awake.level(), AwakeLevel::Display);
        assert!(!engine.stopping, "active sandbox must keep engine alive");

        // Switching keep_awake off drops awake level to Off while still keeping engine alive.
        engine.last_busy = stale;
        engine.settings.keep_awake = false;
        engine.tick();
        assert_eq!(engine.awake.level(), AwakeLevel::Off);
        assert!(!engine.stopping, "active sandbox keeps engine alive even with keep_awake off");

        // Re-enabling keep_awake restores Display while sandbox is active; keep_awake_on_ac_only
        // on battery drops back to Off.
        engine.settings.keep_awake = true;
        engine.tick();
        assert_eq!(engine.awake.level(), AwakeLevel::Display);
        engine.settings.keep_awake_on_ac_only = true;
        engine.ac_power_cache = Some((Instant::now(), false));
        engine.tick();
        assert_eq!(engine.awake.level(), AwakeLevel::Off);

        // Quitting computer subsystem clears sandbox_active and drops awake to Off.
        engine.settings.keep_awake_on_ac_only = false;
        engine.computer_quit();
        assert!(!engine.computer.sandbox_active);
        engine.tick();
        assert_eq!(engine.awake.level(), AwakeLevel::Off);

        drop(engine);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
