//! Cloudflare's `cloudflared`, as Octet runs it: Octet's own copy, with
//! Octet's own files only, for `octet connect publish` and for the hub that
//! runs the tunnel.
//!
//! Every run of it is made by [`command`], and only there: a cleaned
//! environment (no `TUNNEL_…`, no `NO_AUTOUPDATE`, none of the user's
//! `HOME`, `USERPROFILE`, `HOMEDRIVE`, `HOMEPATH`; `HOME`, and on Windows
//! `USERPROFILE`, set to `connect/cloudflare/home`), `--config` naming
//! Octet's `config.yml` (which exists before the first run), `--origincert`
//! naming Octet's own place for the sign-in, and nothing on its input. So
//! `~/.cloudflared`, `/etc/cloudflared` and a `cloudflared` service of
//! anything else are never read, changed or relied on.
//!
//! [`Runner`] is the tunnel the hub is handed ([`octet_connect::tunnel`]):
//! it runs `cloudflared … run <id>` in a thread of its own, starts it again
//! when it ends, asks its `/ready` how many connections it holds, writes
//! what it says to a log that never grows past two megabytes, and ends it
//! when it is stopped. On Windows the program is tied to the hub's life
//! (a job object); on Linux the system ends it with the thread that
//! started it, its pid is written down, and a hub that starts ends a
//! leftover of its own first.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use chrono::Utc;
use octet_connect::tunnel::{Cloudflare, Tunnel, TunnelState};
use octet_core::paths::Paths;

/// Where everything of `cloudflared` lives: `<home>/connect/cloudflare/`.
#[derive(Clone, Debug)]
pub struct Place {
    pub folder: PathBuf,
    /// Its own home folder (`HOME`): the sign-in lands below it.
    pub home: PathBuf,
    /// The sign-in `tunnel login` writes (`home/.cloudflared/cert.pem`).
    pub cert: PathBuf,
    pub config: PathBuf,
    /// The tunnel's own key (`tunnel.json`).
    pub credentials: PathBuf,
    pub log: PathBuf,
    pub pid: PathBuf,
}

impl Place {
    pub fn of(paths: &Paths) -> Self {
        let folder = octet_update::cloudflared::folder(paths.root());
        let home = folder.join("home");
        Place {
            cert: home.join(".cloudflared").join("cert.pem"),
            home,
            config: folder.join("config.yml"),
            credentials: folder.join("tunnel.json"),
            log: folder.join("cloudflared.log"),
            pid: folder.join("cloudflared.pid"),
            folder,
        }
    }

    /// The log's older half.
    pub fn old_log(&self) -> PathBuf {
        self.folder.join("cloudflared.log.1")
    }

    /// The files of what is published (everything but the program and its
    /// home folder).
    pub fn published_files(&self) -> [PathBuf; 5] {
        [self.credentials.clone(), self.config.clone(), self.log.clone(), self.old_log(), self.pid.clone()]
    }

    /// The sign-in and the folder it is in.
    pub fn forget_sign_in(&self) {
        let _ = std::fs::remove_file(&self.cert);
        if let Some(folder) = self.cert.parent() {
            let _ = std::fs::remove_dir_all(folder);
        }
    }

    /// Whether there is a sign-in (a file with something in it).
    pub fn signed_in(&self) -> bool {
        std::fs::metadata(&self.cert).is_ok_and(|meta| meta.len() > 0)
    }

    /// The home folder, and a `config.yml` that names nothing yet (so that
    /// `--config` names a file that exists before there is a tunnel).
    pub fn prepare(&self) -> Result<()> {
        std::fs::create_dir_all(&self.home)?;
        owner_only_folder(&self.folder);
        owner_only_folder(&self.home);
        if !self.config.exists() {
            write_owner_only(&self.config, &config_text(None))?;
        }
        Ok(())
    }
}

/// What `config.yml` says: for a tunnel `(id, name, port)`, its key, the
/// one name passed on to the hub, and nothing for anything else.
pub fn config_text(tunnel: Option<(&str, &Path, &str, u16)>) -> String {
    let mut text = String::from(
        "# Octet's own settings for Cloudflare's cloudflared (octet connect publish). Octet writes this file.\n\
         no-autoupdate: true\n",
    );
    if let Some((id, credentials, name, port)) = tunnel {
        // (Single quotes: nothing in them is an escape, a Windows path stays.)
        let credentials = credentials.display().to_string().replace('\'', "''");
        text.push_str(&format!(
            "tunnel: {id}\ncredentials-file: '{credentials}'\ningress:\n  - hostname: {name}\n    service: \
             http://127.0.0.1:{port}\n  - service: http_status:404\n"
        ));
    }
    text
}

/// Write a file only its owner may read (where the system has that).
pub fn write_owner_only(file: &Path, text: &str) -> Result<()> {
    let part = file.with_extension("part");
    std::fs::write(&part, text)?;
    owner_only(&part);
    std::fs::rename(&part, file)?;
    Ok(())
}

/// Only the owner may read or write `file` (on unix; elsewhere the user's
/// own folder already keeps others out).
pub fn owner_only(file: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = file;
}

fn owner_only_folder(folder: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    let _ = folder;
}

/// The program Octet runs: in a development build the one a test names
/// (`OCTET_CLOUDFLARED_BIN`), else Octet's own copy (which may not be
/// fetched yet).
pub fn program(paths: &Paths) -> PathBuf {
    #[cfg(debug_assertions)]
    if let Some(named) = std::env::var_os("OCTET_CLOUDFLARED_BIN").filter(|value| !value.is_empty()) {
        return PathBuf::from(named);
    }
    octet_update::cloudflared::program(paths.root())
}

/// Whether a development build was told to run another program.
pub fn stood_in() -> bool {
    cfg!(debug_assertions) && std::env::var_os("OCTET_CLOUDFLARED_BIN").is_some_and(|value| !value.is_empty())
}

/// One run of `cloudflared`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// `tunnel login`: the sign-in, written to `Place::cert`.
    Login,
    /// `tunnel create -o json --credentials-file … <name>`.
    Create { name: String },
    /// `tunnel route dns [--overwrite-dns] <id> <name>`.
    Route { id: String, name: String, overwrite: bool },
    /// `tunnel cleanup <id>`: Cloudflare forgets the tunnel's old connections.
    Cleanup { id: String },
    /// `tunnel delete --credentials-file … <id>`.
    Delete { id: String },
    /// The tunnel itself, with `/ready` on this port of 127.0.0.1.
    Run { id: String, metrics: u16, http2: bool },
}

/// The only way Octet starts `cloudflared` (see the module's text).
pub fn command(place: &Place, program: &Path, step: &Step) -> Command {
    let mut command = Command::new(program);
    command.arg("tunnel");
    if matches!(step, Step::Run { .. }) {
        command.arg("--no-autoupdate");
    }
    command.arg("--config").arg(&place.config).arg("--origincert").arg(&place.cert);
    match step {
        Step::Login => {
            command.arg("login");
        }
        Step::Create { name } => {
            command.args(["create", "-o", "json", "--credentials-file"]).arg(&place.credentials).arg(name);
        }
        Step::Route { id, name, overwrite } => {
            command.args(["route", "dns"]);
            if *overwrite {
                command.arg("--overwrite-dns");
            }
            command.args([id, name]);
        }
        Step::Cleanup { id } => {
            command.args(["cleanup", id]);
        }
        Step::Delete { id } => {
            command.args(["delete", "--credentials-file"]).arg(&place.credentials).arg(id);
        }
        Step::Run { id, metrics, http2 } => {
            command.args(["--metrics", &format!("127.0.0.1:{metrics}"), "--loglevel", "info"]);
            if *http2 {
                command.args(["--protocol", "http2"]);
            }
            command.args(["run", id]);
        }
    }
    for (name, _) in std::env::vars_os() {
        if name.to_str().is_some_and(|name| name.to_ascii_uppercase().starts_with("TUNNEL_")) {
            command.env_remove(&name);
        }
    }
    for name in ["NO_AUTOUPDATE", "HOME", "USERPROFILE", "HOMEDRIVE", "HOMEPATH"] {
        command.env_remove(name);
    }
    command.env("HOME", &place.home);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.env("USERPROFILE", &place.home);
        // No console window of its own.
        command.creation_flags(0x0800_0000);
    }
    command.current_dir(&place.folder);
    command.stdin(Stdio::null());
    command
}

// ───────────────────────── the tunnel the hub runs ─────────────────────────

/// How long the hub waits before it starts the tunnel again, at first, and
/// at most; and how long it must have stayed connected for the wait to
/// start at the first one again.
const FIRST_WAIT: Duration = Duration::from_secs(1);
const LONGEST_WAIT: Duration = Duration::from_secs(60);
const SETTLED: Duration = Duration::from_secs(60);
/// How often `/ready` is asked (more often just after a start).
const ASK_EVERY: Duration = Duration::from_secs(3);
const ASK_EARLY: Duration = Duration::from_millis(500);
/// How long a running `cloudflared` may stay at 0 ready connections before the
/// supervisor kills and restarts it.
const STUCK_LIMIT: Duration = Duration::from_secs(90);
/// Window and outage count for falling back from default QUIC to HTTP/2.
const OUTAGE_WINDOW: Duration = Duration::from_secs(5 * 60);
const OUTAGE_THRESHOLD: usize = 3;
/// Where the log is cut in two.
const LOG_LIMIT: u64 = 1024 * 1024;

fn stuck_limit() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(secs) = std::env::var("OCTET_CLOUDFLARE_STUCK_SECS").ok().and_then(|v| v.parse::<u64>().ok())
    {
        return Duration::from_secs(secs.max(1));
    }
    STUCK_LIMIT
}

fn outage_window() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(secs) =
        std::env::var("OCTET_CLOUDFLARE_OUTAGE_WINDOW_SECS").ok().and_then(|v| v.parse::<u64>().ok())
    {
        return Duration::from_secs(secs.max(1));
    }
    OUTAGE_WINDOW
}

/// Tracks recent non-stopped tunnel outages and permanently flips from default
/// QUIC to HTTP/2 once `OUTAGE_THRESHOLD` outages occur within `window`.
struct ProtocolTracker {
    outages: VecDeque<Instant>,
    window: Duration,
    use_http2: bool,
}

impl ProtocolTracker {
    fn new(window: Duration) -> Self {
        Self { outages: VecDeque::new(), window, use_http2: false }
    }

    fn use_http2(&self) -> bool {
        self.use_http2
    }

    /// Record a non-stopped outage at `now`. Returns `true` on the exact
    /// outage that flips from default QUIC to HTTP/2.
    fn record_outage(&mut self, now: Instant) -> bool {
        if self.use_http2 {
            return false;
        }
        while self.outages.front().is_some_and(|&at| now.saturating_duration_since(at) > self.window) {
            self.outages.pop_front();
        }
        self.outages.push_back(now);
        if self.outages.len() >= OUTAGE_THRESHOLD {
            self.use_http2 = true;
            self.outages.clear();
            return true;
        }
        false
    }
}

/// The tunnel the hub runs while it is published.
#[derive(Debug)]
pub struct Runner {
    paths: Paths,
    state: Arc<Mutex<TunnelState>>,
    running: Mutex<Option<Running>>,
}

#[derive(Debug)]
struct Running {
    stop: Arc<AtomicBool>,
    /// Set when the thread is done: the program has ended.
    done: Arc<(Mutex<bool>, Condvar)>,
}

impl Runner {
    pub fn new(paths: Paths) -> Self {
        Self { paths, state: Arc::new(Mutex::new(TunnelState::default())), running: Mutex::new(None) }
    }

    fn end_running(&self) {
        let Some(running) = self.running.lock().unwrap().take() else { return };
        running.stop.store(true, Ordering::SeqCst);
        // (The program is ended at once; this is a moment, not a wait.)
        let (done, ended) = &*running.done;
        let guard = done.lock().unwrap();
        let _ = ended.wait_timeout_while(guard, Duration::from_secs(5), |done| !*done);
    }
}

impl Tunnel for Runner {
    fn start(&self, published: &Cloudflare, port: u16) {
        self.end_running();
        let stop = Arc::new(AtomicBool::new(false));
        let done = Arc::new((Mutex::new(false), Condvar::new()));
        *self.state.lock().unwrap() =
            TunnelState { connected: false, connections: 0, since: Some(Utc::now()), why: None };
        let supervisor = Supervisor {
            place: Place::of(&self.paths),
            program: program(&self.paths),
            published: published.clone(),
            port,
            state: self.state.clone(),
            stop: stop.clone(),
        };
        let finished = done.clone();
        let spawned = std::thread::Builder::new().name("cloudflared".into()).spawn(move || {
            supervisor.run();
            let (done, ended) = &*finished;
            *done.lock().unwrap() = true;
            ended.notify_all();
        });
        match spawned {
            Ok(_) => *self.running.lock().unwrap() = Some(Running { stop, done }),
            Err(err) => {
                self.state.lock().unwrap().why = Some(format!("The tunnel could not be started ({err})."));
            }
        }
    }

    fn stop(&self) {
        self.end_running();
        *self.state.lock().unwrap() = TunnelState {
            connected: false,
            connections: 0,
            since: Some(Utc::now()),
            why: Some("It is stopped.".into()),
        };
    }

    fn state(&self) -> TunnelState {
        self.state.lock().unwrap().clone()
    }
}

struct Supervisor {
    place: Place,
    program: PathBuf,
    published: Cloudflare,
    port: u16,
    state: Arc<Mutex<TunnelState>>,
    stop: Arc<AtomicBool>,
}

fn hub_log(line: std::fmt::Arguments<'_>) {
    eprintln!("[{}] hub: {line}", Utc::now());
}

impl Supervisor {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// Sleep for `wait`, or less when it is stopped meanwhile. True when
    /// it was stopped.
    fn rest(&self, wait: Duration) -> bool {
        let until = Instant::now() + wait;
        while Instant::now() < until {
            if self.stopped() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50).min(until - Instant::now()));
        }
        self.stopped()
    }

    fn say(&self, connected: bool, connections: u32, why: Option<String>) {
        let mut state = self.state.lock().unwrap();
        let changed = state.connected != connected || state.since.is_none();
        state.connections = connections;
        if changed {
            state.connected = connected;
            state.since = Some(Utc::now());
        }
        if connected {
            state.why = None;
        } else if why.is_some() {
            state.why = why;
        }
    }

    fn run(self) {
        if let Err(err) = self.place.prepare().and_then(|()| {
            let text = config_text(Some((
                &self.published.tunnel,
                &self.place.credentials,
                &self.published.name,
                self.port,
            )));
            write_owner_only(&self.place.config, &text)
        }) {
            self.say(false, 0, Some(format!("Its settings could not be written ({err:#}).")));
            return;
        }
        end_leftover(&self.place, &self.program);
        let mut wait = FIRST_WAIT;
        let mut log = Log::open(&self.place);
        let mut protocol = ProtocolTracker::new(outage_window());
        while !self.stopped() {
            let started = Instant::now();
            let mut connected_at: Option<Instant> = None;
            match self.once(&mut log, &mut connected_at, protocol.use_http2()) {
                Ended::Stopped => break,
                Ended::Exited(why) => {
                    let switched = protocol.record_outage(Instant::now());
                    if switched {
                        wait = FIRST_WAIT;
                        hub_log(format_args!(
                            "the tunnel dropped 3 times in 5 minutes; switching cloudflared to HTTP/2"
                        ));
                    } else if connected_at.is_some_and(|at| at.elapsed() >= SETTLED) {
                        wait = FIRST_WAIT;
                    }
                    hub_log(format_args!(
                        "the tunnel ended ({why}) after {}s; it is started again in {}s",
                        started.elapsed().as_secs(),
                        wait.as_secs()
                    ));
                    self.say(false, 0, Some(format!("It ended ({why}); it is started again in a moment.")));
                }
            }
            if self.rest(wait) {
                break;
            }
            wait = (wait * 2).min(LONGEST_WAIT);
        }
        // (Each run removed its own pid file; what is there now is another
        // hub's.)
    }

    /// One run of the program, until it ends or is stopped.
    fn once(&self, log: &mut Log, connected_at: &mut Option<Instant>, http2: bool) -> Ended {
        let metrics = match free_port() {
            Some(port) => port,
            None => return Ended::Exited("no free port for its status".into()),
        };
        let step = Step::Run { id: self.published.tunnel.clone(), metrics, http2 };
        let mut command = command(&self.place, &self.program, &step);
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        die_with_this_thread(&mut command);
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(err) => return Ended::Exited(format!("it could not be started: {err}")),
        };
        #[cfg(windows)]
        if !octet_core::proc::end_with_this_process(&child) {
            hub_log(format_args!("the tunnel could not be tied to the hub's life"));
        }
        // (Kept until this run of the program is over.)
        #[cfg(target_os = "macos")]
        let watch = octet_core::proc::end_watch(child.id());
        #[cfg(target_os = "macos")]
        if watch.is_none() {
            hub_log(format_args!("the tunnel could not be tied to the hub's life"));
        }
        let _ = std::fs::write(&self.place.pid, format!("{}\n", child.id()));
        let readers = log.read_from(&mut child);
        let started = Instant::now();
        let stuck_limit = stuck_limit();
        let mut disconnected_since: Option<Instant> = Some(started);
        let mut asked = Instant::now() - ASK_EVERY;
        let ended = loop {
            if self.stopped() {
                let _ = child.kill();
                let _ = child.wait();
                break Ended::Stopped;
            }
            match child.try_wait() {
                Ok(Some(status)) => {
                    let why = match status.code() {
                        Some(code) => format!("exit code {code}"),
                        None => "it was ended".to_string(),
                    };
                    break Ended::Exited(why);
                }
                Ok(None) => {}
                Err(err) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Ended::Exited(err.to_string());
                }
            }
            let every = if started.elapsed() < Duration::from_secs(15) { ASK_EARLY } else { ASK_EVERY };
            if asked.elapsed() >= every {
                asked = Instant::now();
                match ready(metrics) {
                    Some(connections) if connections > 0 => {
                        connected_at.get_or_insert_with(Instant::now);
                        disconnected_since = None;
                        self.say(true, connections, None);
                    }
                    _ => {
                        *connected_at = None;
                        disconnected_since.get_or_insert_with(Instant::now);
                        self.say(false, 0, Some("It holds no connection to Cloudflare yet.".into()));
                    }
                }
            }
            if disconnected_since.is_some_and(|since| since.elapsed() >= stuck_limit) {
                let _ = child.kill();
                let _ = child.wait();
                break Ended::Exited("it stayed disconnected from Cloudflare".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        for reader in readers {
            let _ = reader.join();
        }
        forget_pid(&self.place, child.id());
        ended
    }
}

/// The pid file goes when it names `pid`, and only then: a hub that started
/// while this one was still stopping may have written its own tunnel's
/// there already, and its tunnel must not lose it.
fn forget_pid(place: &Place, pid: u32) {
    let written = std::fs::read_to_string(&place.pid).ok().and_then(|text| text.trim().parse::<u32>().ok());
    if written == Some(pid) {
        let _ = std::fs::remove_file(&place.pid);
    }
}

enum Ended {
    Stopped,
    Exited(String),
}

/// A port of 127.0.0.1 that nothing listens on now.
fn free_port() -> Option<u16> {
    std::net::TcpListener::bind("127.0.0.1:0").ok()?.local_addr().ok().map(|addr| addr.port())
}

/// How many connections to Cloudflare the program holds, as its `/ready`
/// says: `None` when it does not answer (yet), `Some(0)` when it holds none.
pub fn ready(port: u16) -> Option<u32> {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    stream.write_all(b"GET /ready HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").ok()?;
    let mut answer = Vec::new();
    let _ = stream.take(64 * 1024).read_to_end(&mut answer);
    let text = String::from_utf8_lossy(&answer);
    let (head, body) = text.split_once("\r\n\r\n")?;
    let status = head.split_whitespace().nth(1)?;
    if status != "200" {
        return Some(0);
    }
    let body: serde_json::Value = serde_json::from_str(body.trim()).ok()?;
    Some(body["readyConnections"].as_u64().unwrap_or(0) as u32)
}

/// What the program writes, into `cloudflared.log`; past a megabyte the
/// log becomes `cloudflared.log.1` (the one before is dropped) and a new
/// one is started, so the two never hold more than two.
#[derive(Clone)]
struct Log {
    inner: Arc<Mutex<LogFile>>,
}

struct LogFile {
    place: Place,
    file: Option<std::fs::File>,
    size: u64,
}

impl Log {
    fn open(place: &Place) -> Self {
        let file = std::fs::OpenOptions::new().create(true).append(true).open(&place.log).ok();
        let size = std::fs::metadata(&place.log).map(|meta| meta.len()).unwrap_or(0);
        if file.is_some() {
            owner_only(&place.log);
        }
        Log { inner: Arc::new(Mutex::new(LogFile { place: place.clone(), file, size })) }
    }

    fn line(&self, line: &str) {
        let mut log = self.inner.lock().unwrap();
        if log.size >= LOG_LIMIT {
            log.file = None;
            let _ = std::fs::rename(&log.place.log, log.place.old_log());
            log.file = std::fs::OpenOptions::new().create(true).append(true).open(&log.place.log).ok();
            owner_only(&log.place.log);
            log.size = 0;
        }
        if let Some(file) = log.file.as_mut() {
            if writeln!(file, "{line}").is_ok() {
                log.size += line.len() as u64 + 1;
            }
        }
    }

    /// Threads that write what `child` says to the log, until it ends.
    fn read_from(&self, child: &mut Child) -> Vec<std::thread::JoinHandle<()>> {
        let mut readers = Vec::new();
        let mut add = |pipe: Option<Box<dyn Read + Send>>| {
            let Some(pipe) = pipe else { return };
            let log = self.clone();
            readers.push(std::thread::spawn(move || {
                for line in BufReader::new(pipe).lines() {
                    let Ok(line) = line else { break };
                    log.line(line.trim_end());
                }
            }));
        };
        add(child.stdout.take().map(|pipe| Box::new(pipe) as Box<dyn Read + Send>));
        add(child.stderr.take().map(|pipe| Box::new(pipe) as Box<dyn Read + Send>));
        readers
    }
}

/// On Linux: the system ends the program when the thread that started it
/// ends, however the hub ends. (Elsewhere: nothing to do here; Windows ties
/// it to the hub with a job object once it runs, macOS with a watch.)
#[cfg(target_os = "linux")]
fn die_with_this_thread(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: `prctl` is async-signal-safe and touches nothing of this
    // process's memory; it runs in the child between fork and exec.
    unsafe {
        command.pre_exec(|| {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

#[cfg(not(target_os = "linux"))]
fn die_with_this_thread(_command: &mut Command) {}

/// On Linux: a `cloudflared` of Octet's own (the pid written down, the
/// program at Octet's path) that is still alive from a hub that was killed
/// is ended before a new one starts.
#[cfg(target_os = "linux")]
fn end_leftover(place: &Place, program: &Path) {
    let Some(pid) = std::fs::read_to_string(&place.pid).ok().and_then(|text| text.trim().parse::<i32>().ok())
    else {
        return;
    };
    let ours = std::fs::read_link(format!("/proc/{pid}/exe")).ok().is_some_and(|exe| {
        let exe = exe.to_string_lossy().trim_end_matches(" (deleted)").to_string();
        let program = std::fs::canonicalize(program).unwrap_or_else(|_| program.to_path_buf());
        Path::new(&exe) == program
    });
    if ours && pid > 1 {
        hub_log(format_args!("a tunnel left from before (pid {pid}) is ended first"));
        // SAFETY: a plain signal to a process that is Octet's own program.
        unsafe {
            libc::kill(pid, libc::SIGTERM);
        }
        for _ in 0..50 {
            if !octet_core::proc::is_alive(pid as u32) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if octet_core::proc::is_alive(pid as u32) {
            // SAFETY: as above.
            unsafe {
                libc::kill(pid, libc::SIGKILL);
            }
        }
    }
    let _ = std::fs::remove_file(&place.pid);
}

#[cfg(not(target_os = "linux"))]
fn end_leftover(place: &Place, _program: &Path) {
    // (Windows ends it with the hub that ran it: nothing is left.)
    let _ = std::fs::remove_file(&place.pid);
}

/// What a run said, as lines to show under a sentence: at most 12, and
/// nothing that holds the sign-in or the tunnel's key (`cloudflared` never
/// prints them on its error output; its standard output is never shown).
/// With `-o json` its errors are JSON objects, one a line: such a line is
/// shown as its `message` alone, a line of the message a line, without
/// the empty ones.
pub fn said_lines(err: &str) -> String {
    let secret = |line: &str| {
        line.contains("ARGO TUNNEL TOKEN") || line.contains("TunnelSecret") || line.contains("apiToken")
    };
    let mut shown = Vec::new();
    for raw in err.lines().filter(|raw| !secret(raw)) {
        let message = match serde_json::from_str::<serde_json::Value>(raw.trim()) {
            Ok(serde_json::Value::Object(object)) => {
                object.get("message").and_then(|m| m.as_str()).map(str::to_string)
            }
            _ => None,
        };
        let lines: Vec<String> = match message {
            Some(message) => message.lines().map(|line| line.replace('\t', "    ")).collect(),
            None => vec![raw.to_string()],
        };
        for line in lines {
            let line = line.trim_end();
            if line.trim().is_empty() || secret(line) {
                continue;
            }
            shown.push(format!("\n    {line}"));
            if shown.len() == 12 {
                return shown.concat();
            }
        }
    }
    shown.concat()
}

/// The error of a step that could not even be started.
pub fn not_started(program: &Path, err: &std::io::Error) -> anyhow::Error {
    anyhow!("Cloudflare's program could not be started ({}: {err}).", program.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place() -> Place {
        Place::of(&Paths::at(PathBuf::from("/octet-home")))
    }

    fn words(command: &Command) -> Vec<String> {
        command.get_args().map(|arg| arg.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn every_run_names_octets_own_files_and_nothing_of_the_user() {
        let place = place();
        let steps = [
            Step::Login,
            Step::Create { name: "octet-ab12cd34".into() },
            Step::Route { id: "id".into(), name: "octet.example.com".into(), overwrite: false },
            Step::Route { id: "id".into(), name: "octet.example.com".into(), overwrite: true },
            Step::Cleanup { id: "id".into() },
            Step::Delete { id: "id".into() },
            Step::Run { id: "id".into(), metrics: 4242, http2: false },
            Step::Run { id: "id".into(), metrics: 4242, http2: true },
        ];
        std::env::set_var("TUNNEL_ORIGIN_CERT", "/elsewhere/cert.pem");
        for step in steps {
            let command = command(&place, Path::new("cloudflared"), &step);
            let args = words(&command);
            assert_eq!(args[0], "tunnel", "{step:?}");
            let at = |flag: &str| args.iter().position(|arg| arg == flag);
            assert_eq!(args[at("--config").unwrap() + 1], place.config.to_string_lossy(), "{step:?}");
            assert_eq!(args[at("--origincert").unwrap() + 1], place.cert.to_string_lossy(), "{step:?}");
            assert_eq!(matches!(step, Step::Run { .. }), at("--no-autoupdate").is_some(), "{step:?}");
            let envs: Vec<(String, Option<String>)> = command
                .get_envs()
                .map(|(name, value)| {
                    (
                        name.to_string_lossy().into_owned(),
                        value.map(|value| value.to_string_lossy().into_owned()),
                    )
                })
                .collect();
            let set = |name: &str| envs.iter().find(|(n, _)| n == name).map(|(_, value)| value.clone());
            assert_eq!(set("HOME"), Some(Some(place.home.to_string_lossy().into_owned())), "{step:?}");
            assert_eq!(set("TUNNEL_ORIGIN_CERT"), Some(None), "{step:?}");
            for name in ["NO_AUTOUPDATE", "HOMEDRIVE", "HOMEPATH"] {
                assert_eq!(set(name), Some(None), "{name} {step:?}");
            }
            #[cfg(windows)]
            assert_eq!(set("USERPROFILE"), Some(Some(place.home.to_string_lossy().into_owned())));
            #[cfg(not(windows))]
            assert_eq!(set("USERPROFILE"), Some(None));
        }
        std::env::remove_var("TUNNEL_ORIGIN_CERT");
        let run = words(&command(
            &place,
            Path::new("cloudflared"),
            &Step::Run { id: "id".into(), metrics: 4242, http2: false },
        ));
        assert_eq!(&run[run.len() - 6..], ["--metrics", "127.0.0.1:4242", "--loglevel", "info", "run", "id"]);
        let run_http2 = words(&command(
            &place,
            Path::new("cloudflared"),
            &Step::Run { id: "id".into(), metrics: 4242, http2: true },
        ));
        assert_eq!(
            &run_http2[run_http2.len() - 8..],
            ["--metrics", "127.0.0.1:4242", "--loglevel", "info", "--protocol", "http2", "run", "id"]
        );
        let create =
            words(&command(&place, Path::new("cloudflared"), &Step::Create { name: "octet-x".into() }));
        assert!(create.ends_with(&[
            "create".into(),
            "-o".into(),
            "json".into(),
            "--credentials-file".into(),
            place.credentials.to_string_lossy().into_owned(),
            "octet-x".into()
        ]));
    }

    #[test]
    fn the_config_names_one_tunnel_and_refuses_everything_else() {
        let text = config_text(Some((
            "6ff4",
            Path::new(r"C:\Users\me\.octet\connect\cloudflare\tunnel.json"),
            "octet.example.com",
            47600,
        )));
        assert!(text.contains("no-autoupdate: true\n"));
        assert!(text.contains("tunnel: 6ff4\n"));
        assert!(text.contains(r"credentials-file: 'C:\Users\me\.octet\connect\cloudflare\tunnel.json'"));
        assert!(text.contains("  - hostname: octet.example.com\n    service: http://127.0.0.1:47600\n"));
        assert!(text.ends_with("  - service: http_status:404\n"));
        assert!(!config_text(None).contains("tunnel:"));
    }

    #[test]
    fn a_run_removes_its_own_pid_file_and_no_other() {
        let root = std::env::temp_dir().join(format!("octet-pid-{}", std::process::id()));
        let place = Place::of(&Paths::at(root.clone()));
        std::fs::create_dir_all(&place.folder).unwrap();
        // A hub that started meanwhile wrote its tunnel's: it stays.
        std::fs::write(&place.pid, "4242\n").unwrap();
        forget_pid(&place, 4141);
        assert_eq!(std::fs::read_to_string(&place.pid).unwrap(), "4242\n");
        // Its own goes.
        forget_pid(&place, 4242);
        assert!(!place.pid.exists());
        // None there: nothing happens.
        forget_pid(&place, 4242);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn what_a_run_said_never_carries_its_keys() {
        let said = said_lines("ERR one\n-----BEGIN ARGO TUNNEL TOKEN-----\n{\"apiToken\":\"x\"}\n\nERR two");
        assert_eq!(said, "\n    ERR one\n    ERR two");
    }

    #[test]
    fn an_error_said_as_json_is_shown_as_its_message() {
        // As the real cloudflared 2026.10.7 says it for `create -o json`.
        let err = concat!(
            r#"{"level":"error","message":"Cannot find a valid certificate for your origin at the path:\n\n    C:\\o\\cert.pem\n\nIf the path above is wrong, specify the path with the -origincert option.\nIf you don't have a certificate signed by Cloudflare, run the command:\n\n\tcloudflared login\n","originCertPath":"C:\\o\\cert.pem","time":"2026-11-24T07:11:52Z"}"#,
            "\nfailed to create tunnel: couldn't create client to talk to Cloudflare Tunnel backend: Error locating \
             origin cert: cannot find a valid certificate at the path C:\\o\\cert.pem\n"
        );
        assert_eq!(
            said_lines(err),
            concat!(
                "\n    Cannot find a valid certificate for your origin at the path:",
                "\n        C:\\o\\cert.pem",
                "\n    If the path above is wrong, specify the path with the -origincert option.",
                "\n    If you don't have a certificate signed by Cloudflare, run the command:",
                "\n        cloudflared login",
                "\n    failed to create tunnel: couldn't create client to talk to Cloudflare Tunnel backend: Error \
                 locating origin cert: cannot find a valid certificate at the path C:\\o\\cert.pem",
            )
        );
        // A JSON line without a message, or not an object, stays as it is;
        // the secret filter holds for the raw line and for what is shown.
        assert_eq!(said_lines(r#"{"level":"error"}"#), "\n    {\"level\":\"error\"}");
        assert_eq!(said_lines("[1, 2]"), "\n    [1, 2]");
        // (A raw line with a secret's name goes whole; one that names it only
        // once read, here through `S`, loses that line of its message.)
        assert_eq!(said_lines(r#"{"message":"one\nTunnelSecret two\nthree"}"#), "");
        assert_eq!(said_lines(r#"{"message":"x","apiToken":"y"}"#), "");
        let escaped = concat!(r#"{"message":"one\nTunnel\"#, "u0053", r#"ecret two\nthree"}"#);
        assert!(!escaped.contains("TunnelSecret"), "{escaped}");
        assert_eq!(said_lines(escaped), "\n    one\n    three");
        // At most 12 lines, also from the lines of messages.
        let many = format!("{{\"message\":\"{}\"}}", vec!["m"; 20].join("\\n"));
        assert_eq!(said_lines(&many).matches('\n').count(), 12);
    }

    #[test]
    fn protocol_tracker_flips_to_http2_only_on_three_outages_within_window() {
        let base = Instant::now();
        let window = Duration::from_secs(5 * 60);

        // Two outages stay on default QUIC.
        let mut tracker = ProtocolTracker::new(window);
        assert!(!tracker.use_http2());
        assert!(!tracker.record_outage(base));
        assert!(!tracker.record_outage(base + Duration::from_secs(60)));
        assert!(!tracker.use_http2());

        // Third outage inside the 5-minute window flips permanently to HTTP/2.
        assert!(tracker.record_outage(base + Duration::from_secs(299)));
        assert!(tracker.use_http2());
        // Subsequent outages keep HTTP/2 and do not report a second switch.
        assert!(!tracker.record_outage(base + Duration::from_secs(300)));
        assert!(tracker.use_http2());

        // Three outages spread more than 5 minutes apart stay on QUIC.
        let mut spread = ProtocolTracker::new(window);
        assert!(!spread.record_outage(base));
        assert!(!spread.record_outage(base + Duration::from_secs(180)));
        assert!(!spread.record_outage(base + Duration::from_secs(301)));
        assert!(!spread.use_http2());
    }
}
