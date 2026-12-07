//! A thread's browser in the tests.
//!
//! - [`PretendHelper`] stands in for `octet __browser` before a real engine
//!   (whose part alone is then tested): set `OCTET_BROWSER_NO_START=1`, so
//!   that the engine waits for a helper instead of starting the real one.
//! - [`PretendEngine`] stands in for the engine before the real helper: what
//!   the AI's tools ask (which no window can) is asked directly.
//! - [`Site`] is a small web server on 127.0.0.1 for the real browser.
//!
//! Tests with a real browser use folders with the same names on every run
//! (see [`super::Harness::start_kept`]) and say in one line that they pass
//! without running when no browser is found here, unless
//! `OCTET_BROWSER_REQUIRED=1`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use octet_core::ipc;
use octet_core::paths::Paths;
use octet_core::proto::{
    BrowserAnswer, BrowserCall, BrowserCommand, BrowserMessage, BrowserOp, BrowserWho, EngineFrame, Hello,
    Notification, Request, Response, Role, UiFrame, Welcome,
};

use super::process::Seen;
use super::{octet_binary, PATIENCE};

/// The folder of a real-browser test: the same on every run.
pub fn kept(name: &str) -> PathBuf {
    let folder = kept_folder(name);
    stop_leftovers(&folder, false);
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

/// Where the kept folder `name` is (its Octet home is `home` in it).
pub fn kept_folder(name: &str) -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("octet-browser-cli").join(name)
}

/// Stop what an earlier run of the same test left running in the kept
/// folder `folder` (a run that failed half way stops nothing), before the
/// folder is emptied: a browser still open there holds its profile folder,
/// and the next one started on it would stop at once. Octet of that home is
/// told to quit; then the helpers and browsers that home's own
/// `logs/browser.log` names are waited for (each known by its number and
/// the time of its line there, [`logged`]), and those still alive after a
/// short while are ended, but only the ones whose command line names that
/// home (a browser is named by its profile folder there): never any other
/// process. A helper whose engine is gone is told too when `may_start` (the
/// test's scratch folders are set up, [`super::setup`]): an engine is
/// started there for a moment, which the helper finds, and is told to quit
/// (`quit_all`). Otherwise nothing is started.
pub fn stop_leftovers(folder: &Path, may_start: bool) {
    let home = folder.join("home");
    if !home.exists() {
        return;
    }
    let paths = Paths::at(&home);
    let (helpers, browsers) = logged(&paths);
    let orphans = helpers.iter().any(Seen::runs);
    // On a runtime of its own: this is called from within the tests' own.
    let quitting = paths.clone();
    let told = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let Ok(Some((client, _notifications))) = octet_engine::connect_existing(&quitting).await else {
                if may_start && orphans {
                    return octet_engine::quit_all(&quitting).await.is_ok();
                }
                return false;
            };
            let _ = client.request(Request::Quit {}).await;
            drop(client);
            // The engine gives its workers a few seconds, then leaves: wait
            // for it, or the next one would be this one.
            let deadline = tokio::time::Instant::now() + PATIENCE;
            while tokio::time::Instant::now() < deadline {
                match octet_core::ipc::connect(&quitting.socket()).await {
                    Err(err) if octet_core::ipc::is_absent(&err) => break,
                    _ => tokio::time::sleep(Duration::from_millis(100)).await,
                }
            }
            true
        })
    })
    .join()
    .unwrap_or(false);
    let alive =
        |seen: &[Seen]| -> Vec<u32> { seen.iter().filter(|seen| seen.runs()).map(|seen| seen.pid).collect() };
    let logged = [helpers, browsers].concat();
    let wait = |limit: Duration| {
        let deadline = std::time::Instant::now() + limit;
        while !alive(&logged).is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    if alive(&logged).is_empty() {
        return;
    }
    wait(Duration::from_secs(if told { 15 } else { 3 }));
    let left = alive(&logged);
    if left.is_empty() {
        return;
    }
    // The home's folder as a command line names it, ending in a separator
    // (so that `browser-ai` is not taken for `browser-ai-check`).
    let named = format!("{}{}", home.display(), std::path::MAIN_SEPARATOR);
    let naming = running_with(&[&named]);
    for pid in left.iter().filter(|pid| naming.contains(pid)) {
        println!("stopping process {pid}, which an earlier run left in {}", home.display());
        let _ = end(*pid);
    }
    wait(Duration::from_secs(15));
}

/// End one process (one an earlier run of a test left), without failing.
fn end(pid: u32) -> bool {
    #[cfg(windows)]
    let status =
        Command::new("taskkill").args(["/F", "/PID", &pid.to_string()]).stdout(Stdio::null()).status();
    #[cfg(not(windows))]
    let status = Command::new("kill").args(["-KILL", &pid.to_string()]).status();
    status.is_ok_and(|status| status.success())
}

/// Whether there is a browser to test with. When there is none, one line
/// says so (and the test passes without running), unless
/// `OCTET_BROWSER_REQUIRED=1`.
pub fn browser_or_skip(test: &str) -> bool {
    let nowhere = kept(&format!("{test}-nowhere"));
    let found = octet_browser::find(&nowhere).is_some();
    let _ = std::fs::remove_dir_all(&nowhere);
    if !found {
        if std::env::var("OCTET_BROWSER_REQUIRED").is_ok_and(|value| value == "1") {
            panic!("no browser was found on this computer, and OCTET_BROWSER_REQUIRED=1");
        }
        println!("{test}: no browser was found on this computer; it passes without running");
    }
    found
}

/// The real-browser tests of one program run one at a time.
pub static ONE_BROWSER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Wait until `check` holds, or fail after [`PATIENCE`].
pub async fn until(what: &str, mut check: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while !check() {
        assert!(tokio::time::Instant::now() < deadline, "waited {PATIENCE:?} for {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The process numbers a helper wrote into its log: its own, and those of
/// the browsers it started.
pub fn logged_pids(home: &Paths) -> (Vec<u32>, Vec<u32>) {
    let pids = |seen: Vec<Seen>| seen.into_iter().map(|seen| seen.pid).collect();
    let (helpers, browsers) = logged(home);
    (pids(helpers), pids(browsers))
}

/// The processes a helper wrote into its log, as [`logged_pids`], each with
/// the time of its line: the helper writes its own once it runs, and a
/// browser's once it has started it.
pub fn logged(home: &Paths) -> (Vec<Seen>, Vec<Seen>) {
    let log = std::fs::read_to_string(home.logs_dir().join("browser.log")).unwrap_or_default();
    // `[2026-11-24 13:40:39.835953700 UTC] browser: started … (pid 12228)`
    let seen = |line: &str| {
        let pid = line.rsplit_once("(pid ")?.1.trim_end_matches(')').parse::<u32>().ok()?;
        let at = line.strip_prefix('[')?.split_once(" UTC]")?.0;
        let at = chrono::NaiveDateTime::parse_from_str(at, "%Y-%m-%d %H:%M:%S%.f").ok()?.and_utc();
        Some(Seen::new(pid, at))
    };
    let mut helpers = Vec::new();
    let mut browsers = Vec::new();
    for line in log.lines() {
        if line.contains("browser: started (pid") {
            helpers.extend(seen(line));
        } else if line.contains("browser: started ") {
            browsers.extend(seen(line));
        }
    }
    (helpers, browsers)
}

pub fn browser_log(home: &Paths) -> String {
    std::fs::read_to_string(home.logs_dir().join("browser.log")).unwrap_or_default()
}

/// Wait until none of these processes runs.
pub async fn all_gone(what: &str, seen: &[Seen]) {
    until(what, || !seen.iter().any(Seen::runs)).await;
}

/// The processes whose command line names both these words (a browser of
/// the tests' own is named by its profile folder): only looked at, never
/// touched.
pub fn running_with(words: &[&str]) -> Vec<u32> {
    #[cfg(windows)]
    {
        let wanted: Vec<String> = words
            .iter()
            .map(|word| format!("$_.CommandLine.Contains('{}')", word.replace('\'', "''")))
            .collect();
        let script = format!(
            "Get-CimInstance Win32_Process | Where-Object {{ $_.CommandLine -and $_.ProcessId -ne $PID -and {} }} \
             | ForEach-Object {{ $_.ProcessId }}",
            wanted.join(" -and ")
        );
        let out = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .stdin(Stdio::null())
            .output()
            .expect("the processes cannot be listed");
        String::from_utf8_lossy(&out.stdout).lines().filter_map(|line| line.trim().parse().ok()).collect()
    }
    #[cfg(not(windows))]
    {
        let mut found = Vec::new();
        let me = std::process::id();
        for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
            let Some(pid) = entry.file_name().to_str().and_then(|name| name.parse::<u32>().ok()) else {
                continue;
            };
            let line = std::fs::read(entry.path().join("cmdline")).unwrap_or_default();
            let line = String::from_utf8_lossy(&line).replace('\0', " ");
            if pid != me && words.iter().all(|word| line.contains(word)) {
                found.push(pid);
            }
        }
        found
    }
}

/// Kill one process of ours from outside (a browser this test started).
pub fn kill(pid: u32) {
    #[cfg(windows)]
    let status =
        Command::new("taskkill").args(["/F", "/PID", &pid.to_string()]).stdout(Stdio::null()).status();
    #[cfg(not(windows))]
    let status = Command::new("kill").args(["-KILL", &pid.to_string()]).status();
    assert!(status.unwrap().success(), "process {pid} could not be killed");
}

// ───────────────────────── a pretend helper ─────────────────────────

/// A helper of the test's own, connected to a real engine.
pub struct PretendHelper {
    reader: ipc::FrameReader,
    writer: ipc::FrameWriter,
}

impl PretendHelper {
    pub async fn connect(paths: &Paths) -> PretendHelper {
        let ipc::Conn { mut reader, mut writer } =
            ipc::connect(&paths.socket()).await.expect("the engine cannot be reached");
        let hello = Hello {
            role: Role::Browser,
            version: octet_core::version().to_string(),
            protocol: octet_core::PROTOCOL,
            thread: None,
            terminal: None,
            background: false,
        };
        writer.write(&hello).await.unwrap();
        let welcome = tokio::time::timeout(PATIENCE, reader.read::<Welcome>()).await;
        assert!(matches!(welcome, Ok(Ok(Some(Ok(_))))), "the engine did not welcome the helper");
        PretendHelper { reader, writer }
    }

    /// The next thing the engine asks, within `limit` (`None`: nothing).
    pub async fn command_within(&mut self, limit: Duration) -> Option<BrowserCommand> {
        match tokio::time::timeout(limit, self.reader.read::<BrowserCommand>()).await {
            Ok(Ok(Some(Ok(command)))) => Some(command),
            Ok(Ok(Some(Err(err)))) => panic!("the engine sent something that is no command: {err}"),
            Ok(_) => panic!("the engine closed the helper's connection"),
            Err(_) => None,
        }
    }

    pub async fn command(&mut self) -> BrowserCommand {
        self.command_within(PATIENCE).await.expect("the engine asked the helper nothing")
    }

    /// The next command that `wanted` accepts (the others are passed over).
    pub async fn command_where(&mut self, wanted: impl Fn(&BrowserOp) -> bool) -> BrowserCommand {
        loop {
            let command = self.command().await;
            if wanted(&command.op) {
                return command;
            }
        }
    }

    pub async fn send(&mut self, message: &BrowserMessage) {
        self.writer.write(message).await.expect("the engine went away");
    }

    pub async fn answer(&mut self, id: u64, result: Result<BrowserAnswer, &str>) {
        let message = match result {
            Ok(answer) => BrowserMessage::Answer { id, ok: Some(answer), err: None },
            Err(err) => BrowserMessage::Answer { id, ok: None, err: Some(err.to_string()) },
        };
        self.send(&message).await;
    }

    /// Whether the engine closes this connection within `limit`.
    pub async fn closed_within(&mut self, limit: Duration) -> bool {
        let closing = async {
            loop {
                match self.reader.line().await {
                    Ok(Some(_)) => continue,
                    _ => return,
                }
            }
        };
        tokio::time::timeout(limit, closing).await.is_ok()
    }
}

// ───────────────────────── a window that can go ─────────────────────────

/// A window's connection of the test's own: unlike a `Client`, dropping it
/// closes the connection, as a window that is closed does.
pub struct Window {
    reader: ipc::FrameReader,
    writer: ipc::FrameWriter,
    next_id: u64,
    /// Notifications that came while an answer was waited for.
    pub told: Vec<Notification>,
}

impl Window {
    pub async fn open(paths: &Paths) -> Window {
        let ipc::Conn { mut reader, mut writer } =
            ipc::connect(&paths.socket()).await.expect("the engine cannot be reached");
        let hello = Hello {
            role: Role::Ui,
            version: octet_core::version().to_string(),
            protocol: octet_core::PROTOCOL,
            thread: None,
            terminal: None,
            background: false,
        };
        writer.write(&hello).await.unwrap();
        let welcome = tokio::time::timeout(PATIENCE, reader.read::<Welcome>()).await;
        assert!(matches!(welcome, Ok(Ok(Some(Ok(_))))), "the engine did not welcome the window");
        Window { reader, writer, next_id: 0, told: Vec::new() }
    }

    async fn frame(&mut self, limit: Duration) -> Option<EngineFrame> {
        loop {
            match tokio::time::timeout(limit, self.reader.read::<EngineFrame>()).await {
                Ok(Ok(Some(Ok(frame)))) => return Some(frame),
                Ok(Ok(Some(Err(_)))) => continue,
                Ok(_) => panic!("the engine closed the window's connection"),
                Err(_) => return None,
            }
        }
    }

    pub async fn ask(&mut self, req: Request) -> Result<Response, String> {
        self.next_id += 1;
        let id = self.next_id;
        self.writer.write(&UiFrame { id, req, request_id: None }).await.unwrap();
        loop {
            match self.frame(PATIENCE).await.expect("the engine did not answer") {
                EngineFrame::Response { id: answered, ok, err } if answered == id => {
                    return match (ok, err) {
                        (Some(response), _) => Ok(response),
                        (None, err) => Err(err.unwrap_or_default()),
                    };
                }
                EngineFrame::Response { .. } => {}
                EngineFrame::Notify(notification) => self.told.push(notification),
            }
        }
    }

    /// Everything the engine tells this window until it has said nothing
    /// for `quiet`, with what came while answers were waited for.
    pub async fn notices_for(&mut self, quiet: Duration) -> Vec<Notification> {
        let mut told = std::mem::take(&mut self.told);
        while let Some(frame) = self.frame(quiet).await {
            if let EngineFrame::Notify(notification) = frame {
                told.push(notification);
            }
        }
        told
    }

    /// The first notice `wanted` accepts.
    pub async fn notice(&mut self, wanted: impl Fn(&Notification) -> bool) -> Notification {
        if let Some(at) = self.told.iter().position(&wanted) {
            return self.told.drain(..=at).next_back().unwrap();
        }
        self.told.clear();
        loop {
            if let EngineFrame::Notify(notification) =
                self.frame(PATIENCE).await.expect("the engine did not say what was waited for")
            {
                if wanted(&notification) {
                    return notification;
                }
            }
        }
    }
}

// ───────────────────────── a pretend engine ─────────────────────────

/// An engine of the test's own, with the real helper connected to it.
pub struct PretendEngine {
    pub paths: Paths,
    listener: Option<ipc::Listener>,
    link: Option<(ipc::FrameReader, ipc::FrameWriter)>,
    pub helper: Child,
    /// What the helper said that nobody has looked at yet.
    held: Vec<BrowserMessage>,
    next_id: u64,
}

impl PretendEngine {
    /// Listen where the engine of `paths` would, start the real helper, and
    /// wait for it to connect.
    pub async fn start(paths: &Paths) -> PretendEngine {
        Self::start_with(paths, &[]).await
    }

    /// The same, with these settings for the helper (`OCTET_BROWSER_ARGS`).
    pub async fn start_with(paths: &Paths, env: &[(&str, &str)]) -> PretendEngine {
        paths.ensure().unwrap();
        let listener = ipc::Listener::bind(&paths.socket()).expect("cannot listen where the engine would");
        let helper = start_helper_with(paths, env);
        let mut engine = PretendEngine {
            paths: paths.clone(),
            listener: Some(listener),
            link: None,
            helper,
            held: Vec::new(),
            next_id: 0,
        };
        engine.accept().await;
        engine
    }

    /// Wait for the helper to connect.
    pub async fn accept(&mut self) {
        if self.listener.is_none() {
            self.listener = Some(ipc::Listener::bind(&self.paths.socket()).expect("cannot listen again"));
        }
        let listener = self.listener.as_mut().unwrap();
        let ipc::Conn { mut reader, mut writer } = tokio::time::timeout(PATIENCE, listener.accept())
            .await
            .expect("the helper did not connect")
            .unwrap();
        let hello = tokio::time::timeout(PATIENCE, reader.read::<Hello>()).await;
        let Ok(Ok(Some(Ok(hello)))) = hello else { panic!("the helper said no hello") };
        assert_eq!(hello.role, Role::Browser);
        let welcome = Welcome {
            version: octet_core::version().to_string(),
            protocol: octet_core::PROTOCOL,
            pid: std::process::id(),
            capabilities: Vec::new(),
        };
        writer.write(&welcome).await.unwrap();
        self.link = Some((reader, writer));
    }

    /// The engine goes away (as when it is replaced): its connection and
    /// its address both, and what the helper had told it (so that what the
    /// next engine is told is read, not what this one kept).
    pub fn go(&mut self) {
        self.link = None;
        self.listener = None;
        self.held.clear();
    }

    /// Ask the helper and wait for its answer; what else it says meanwhile
    /// is kept for [`Self::said`].
    pub async fn ask(&mut self, op: BrowserOp) -> Result<BrowserAnswer, String> {
        self.next_id += 1;
        let id = self.next_id;
        let (_, writer) = self.link.as_mut().expect("the helper is not connected");
        writer.write(&BrowserCommand { id, op }).await.expect("the helper went away");
        loop {
            match self.next().await {
                BrowserMessage::Answer { id: answered, ok, err } if answered == id => {
                    return match (ok, err) {
                        (Some(answer), _) => Ok(answer),
                        (None, err) => Err(err.unwrap_or_default()),
                    };
                }
                other => self.held.push(other),
            }
        }
    }

    /// Send the helper a command without waiting for its answer: its
    /// number, for [`Self::answer`].
    pub async fn send(&mut self, op: BrowserOp) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        let (_, writer) = self.link.as_mut().expect("the helper is not connected");
        writer.write(&BrowserCommand { id, op }).await.expect("the helper went away");
        id
    }

    /// Wait for the answer to the command `id` sent with [`Self::send`];
    /// what else the helper says meanwhile is kept for [`Self::said`].
    pub async fn answer(&mut self, id: u64) -> Result<BrowserAnswer, String> {
        let answered =
            |message: &BrowserMessage| matches!(message, BrowserMessage::Answer { id: of, .. } if *of == id);
        let message = match self.held.iter().position(answered) {
            Some(at) => self.held.remove(at),
            None => loop {
                let message = self.next().await;
                if answered(&message) {
                    break message;
                }
                self.held.push(message);
            },
        };
        let BrowserMessage::Answer { ok, err, .. } = message else { unreachable!() };
        match (ok, err) {
            (Some(answer), _) => Ok(answer),
            (None, err) => Err(err.unwrap_or_default()),
        }
    }

    pub async fn call(
        &mut self,
        thread: &str,
        who: BrowserWho,
        call: BrowserCall,
    ) -> Result<BrowserAnswer, String> {
        self.ask(BrowserOp::Call { thread: thread.to_string(), who, call }).await
    }

    pub async fn ai(&mut self, thread: &str, call: BrowserCall) -> Result<BrowserAnswer, String> {
        self.call(thread, BrowserWho::Ai, call).await
    }

    pub async fn person(
        &mut self,
        thread: &str,
        conn: u64,
        call: BrowserCall,
    ) -> Result<BrowserAnswer, String> {
        self.call(thread, BrowserWho::Person { conn }, call).await
    }

    async fn next(&mut self) -> BrowserMessage {
        let (reader, _) = self.link.as_mut().expect("the helper is not connected");
        match tokio::time::timeout(PATIENCE, reader.read::<BrowserMessage>()).await {
            Ok(Ok(Some(Ok(message)))) => message,
            Ok(Ok(Some(Err(err)))) => panic!("the helper said something that is no message: {err}"),
            Ok(_) => panic!("the helper closed its connection"),
            Err(_) => panic!("the helper said nothing for {PATIENCE:?}"),
        }
    }

    /// The first thing the helper says (or said) that `wanted` accepts;
    /// what comes before it is passed over.
    pub async fn said(&mut self, wanted: impl Fn(&BrowserMessage) -> bool) -> BrowserMessage {
        if let Some(at) = self.held.iter().position(&wanted) {
            let found = self.held.remove(at);
            self.held.drain(..at);
            return found;
        }
        self.held.clear();
        loop {
            let message = self.next().await;
            if wanted(&message) {
                return message;
            }
        }
    }

    /// Whether the helper's process has ended within `limit`.
    pub async fn helper_ended_within(&mut self, limit: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + limit;
        loop {
            if self.helper.try_wait().unwrap().is_some() {
                return true;
            }
            if tokio::time::Instant::now() > deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

impl Drop for PretendEngine {
    fn drop(&mut self) {
        // A test that failed half-way leaves no helper of its own behind
        // (nor, with it, a browser).
        if self.helper.try_wait().ok().flatten().is_none() {
            let _ = self.helper.kill();
            let _ = self.helper.wait();
        }
    }
}

/// Start the real helper for this home, as the engine would, writing to its
/// log.
pub fn start_helper(paths: &Paths) -> Child {
    start_helper_with(paths, &[])
}

pub fn start_helper_with(paths: &Paths, env: &[(&str, &str)]) -> Child {
    std::fs::create_dir_all(paths.logs_dir()).unwrap();
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(paths.logs_dir().join("browser.log"))
        .unwrap();
    Command::new(octet_binary())
        .arg("__browser")
        .envs(env.iter().copied())
        .env("OCTET_HOME", paths.root())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log)
        .spawn()
        .expect("the helper does not start")
}

// ───────────────────────── a web site ─────────────────────────

/// A small web server on 127.0.0.1 for the real browser, for as long as the
/// test program runs:
/// - `/` a page with a text box over its top left corner (0,0 to 400,60)
///   whose text becomes the page's title, and a line in the console;
/// - `/set-<word>` sets the cookie `flavor=<word>`;
/// - `/keep-<word>` sets it to last a day (it outlives the browser);
/// - `/show` puts the page's cookies in its title;
/// - `/hang` a page whose picture (`/never`) is not sent for 90 seconds:
///   it is still loading until then.
pub struct Site {
    pub port: u16,
}

pub const FORM: &str = "<!doctype html><title>start</title>\
<input id=box aria-label=box style='position:absolute;left:0;top:0;width:400px;height:60px;font-size:30px;\
border:0;margin:0;padding:0' oninput=\"document.title='typed: '+this.value\">\
<p style='margin-top:100px'>A page to type into.</p><script>console.log('hello console')</script>";

impl Site {
    pub fn start() -> Site {
        let listener = TcpListener::bind("127.0.0.1:0").expect("cannot listen on 127.0.0.1");
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                std::thread::spawn(move || serve(stream));
            }
        });
        Site { port }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }
}

fn serve(stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    // Through the stream itself, never a copy of it (see `common::http`).
    let mut reader = BufReader::new(&stream);
    let mut writer = &stream;
    loop {
        let mut first = String::new();
        if reader.read_line(&mut first).unwrap_or(0) == 0 {
            return;
        }
        let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
        let mut length = 0;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                return;
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                if name.eq_ignore_ascii_case("content-length") {
                    length = value.trim().parse().unwrap_or(0);
                }
            }
        }
        let mut body = vec![0; length];
        let _ = reader.read_exact(&mut body);
        let (extra, page) = if let Some(word) = path.strip_prefix("/keep-") {
            // A cookie that lasts (a session cookie goes with the browser).
            (
                format!("Set-Cookie: flavor={word}; Max-Age=86400; Path=/\r\n"),
                format!("<!doctype html><title>kept {word}</title><p>The cookie is set to last.</p>"),
            )
        } else if let Some(word) = path.strip_prefix("/set-") {
            (
                format!("Set-Cookie: flavor={word}; Path=/\r\n"),
                format!("<!doctype html><title>set {word}</title><p>The cookie is set.</p>"),
            )
        } else if path == "/show" {
            (
                String::new(),
                "<!doctype html><title>cookie</title><script>document.title='cookie: '+document.cookie</script>"
                    .to_string(),
            )
        } else if path == "/never" {
            // Never answered while the test needs it: a page that waits for
            // it never finishes loading (until it is stopped).
            std::thread::sleep(Duration::from_secs(90));
            return;
        } else if path == "/hang" {
            (
                String::new(),
                "<!doctype html><title>half</title><p>Half a page.</p><img src='/never' alt=''>".to_string(),
            )
        } else if path == "/favicon.ico" {
            let _ = writer.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
            continue;
        } else {
            (String::new(), FORM.to_string())
        };
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\n{extra}\
             Content-Length: {}\r\n\r\n",
            page.len()
        );
        if writer.write_all(head.as_bytes()).and_then(|()| writer.write_all(page.as_bytes())).is_err() {
            return;
        }
    }
}
