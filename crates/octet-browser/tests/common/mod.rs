//! What the browser tests share: finding the browser (or saying there is
//! none), a tiny web server on 127.0.0.1, a scratch folder, and a small
//! runner that runs a program's tests against one browser.
//!
//! The tests run against the real browser found on this computer, never the
//! user's profile and never the internet. "Another site" is `other.test`,
//! which the browser is told is 127.0.0.1 (`--host-resolver-rules`, handed
//! in as a start option).

#![allow(dead_code)]

use std::collections::HashMap;
use std::future::Future;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use octet_browser::{Browser, Found, Options};

/// The rule that makes `other.test` (and `*.other.test`) another name for
/// 127.0.0.1.
pub const OTHER_SITE: &str = "--host-resolver-rules=MAP other.test 127.0.0.1, MAP *.other.test 127.0.0.1";

/// The browser to test against, or `None` (after one line saying so) when
/// there is none, unless `OCTET_BROWSER_REQUIRED=1`.
pub fn browser_or_skip(program: &str) -> Option<Found> {
    let nowhere = scratch(&format!("{program}-home"));
    let found = octet_browser::find(&nowhere);
    let _ = std::fs::remove_dir_all(&nowhere);
    if found.is_none() {
        if std::env::var("OCTET_BROWSER_REQUIRED").is_ok_and(|value| value == "1") {
            panic!("no browser was found on this computer, and OCTET_BROWSER_REQUIRED=1");
        }
        println!("{program}: no browser was found on this computer; its tests pass without running");
    }
    found
}

/// An empty folder of the tests' own, at the same place on every run:
/// `target/tmp/octet-browser/<name>`. Its contents from an earlier run are
/// removed.
///
/// The same place every time, because Edge on Windows keeps a value in the
/// computer's registry for every profile folder it has opened, named by the
/// folder's path (trial findings, question 2): folders named afresh on
/// every run would add to it on every run. Names must differ between the
/// test programs, which may run at the same time.
pub fn scratch(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("octet-browser").join(name);
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).expect("cannot make a scratch folder");
    folder
}

/// How long the browser is kept up before its profile is looked at for a
/// signed-in account. In the early trial runs (before `msImplicitSignin`
/// was switched off) Edge had signed a new profile in to the computer's
/// Microsoft account when it was looked at after 40 s; how much sooner it
/// had done so was not recorded, so the tests wait a little longer than that.
pub const SIGN_IN_WAIT: Duration = Duration::from_secs(45);

/// Whether a text looks like an e-mail address.
fn looks_like_address(text: &str) -> bool {
    text.split_whitespace().any(|word| {
        word.split_once('@').is_some_and(|(name, place)| {
            !name.is_empty() && place.split('.').filter(|part| !part.is_empty()).count() >= 2
        })
    })
}

/// Every text under `value` that looks like an e-mail address, as the field
/// paths it is at (never the text itself).
fn addresses_under(value: &serde_json::Value, path: &str, found: &mut Vec<String>) {
    match value {
        serde_json::Value::String(text) if looks_like_address(text) => found.push(path.to_string()),
        serde_json::Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                addresses_under(item, &format!("{path}.{index}"), found);
            }
        }
        serde_json::Value::Object(fields) => {
            for (key, item) in fields {
                addresses_under(item, &format!("{path}.{key}"), found);
            }
        }
        _ => {}
    }
}

/// Whether a field holds something (a non-empty text, list or object).
fn filled(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Null => false,
        serde_json::Value::String(text) => !text.is_empty(),
        serde_json::Value::Array(items) => !items.is_empty(),
        serde_json::Value::Object(fields) => !fields.is_empty(),
        _ => true,
    }
}

/// The fields of a stopped browser's profile that say it is signed in to an
/// account (only their names: what they hold is never printed or kept), and
/// how many fields were looked at. The fields are those Edge filled when it
/// signed a profile in by itself in the early trial runs, and their
/// neighbours. `Err` when the files are not there to be read.
pub fn signed_in_fields(profile: &Path) -> Result<(Vec<String>, usize), String> {
    let read = |path: PathBuf| -> Result<serde_json::Value, String> {
        let text = std::fs::read_to_string(&path)
            .map_err(|err| format!("{} cannot be read: {err}", path.display()))?;
        serde_json::from_str(&text).map_err(|err| format!("{} is not JSON: {err}", path.display()))
    };
    let preferences = read(profile.join(octet_browser::PROFILE_NAME).join("Preferences"))?;
    let local_state = read(profile.join("Local State"))?;
    let mut found = Vec::new();
    let mut looked = 0;
    let mut field = |document: &serde_json::Value, file: &str, pointer: &str| {
        looked += 1;
        if document.pointer(pointer).is_some_and(filled) {
            found.push(format!("{file}{}", pointer.replace('/', ".")));
        }
    };
    for pointer in [
        "/account_info",
        "/google/services/account_id",
        "/google/services/last_account_id",
        "/google/services/last_username",
        "/google/services/last_signed_in_username",
        "/google/services/last_gaia_id",
        "/edge/services/account_id",
        "/edge/services/last_username",
        "/edge/services/last_account_id",
    ] {
        field(&preferences, "Preferences", pointer);
    }
    let profiles: Vec<String> = local_state
        .pointer("/profile/info_cache")
        .and_then(|cache| cache.as_object())
        .map(|cache| cache.keys().cloned().collect())
        .unwrap_or_default();
    for name in &profiles {
        for key in [
            "user_name",
            "gaia_id",
            "gaia_name",
            "edge_account_cid",
            "edge_account_oid",
            "edge_account_first_name",
            "edge_account_last_name",
            "edge_account_tenant_id",
            "edge_account_binary_login_hint",
        ] {
            field(&local_state, "Local State", &format!("/profile/info_cache/{name}/{key}"));
        }
    }
    // And an address anywhere in the places an account is kept.
    for (document, file, pointer) in [
        (&preferences, "Preferences", "/account_info"),
        (&preferences, "Preferences", "/google"),
        (&preferences, "Preferences", "/edge"),
        (&preferences, "Preferences", "/signin"),
        (&local_state, "Local State", "/profile/info_cache"),
        (&local_state, "Local State", "/signin"),
    ] {
        looked += 1;
        if let Some(value) = document.pointer(pointer) {
            let mut at = Vec::new();
            addresses_under(value, &format!("{file}{}", pointer.replace('/', ".")), &mut at);
            for path in at {
                if !found.contains(&path) {
                    found.push(format!("{path} (an e-mail address)"));
                }
            }
        }
    }
    Ok((found, looked))
}

/// Remove a folder, trying for a moment while the browser lets go of it.
pub fn remove(folder: &Path) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while folder.exists() && std::fs::remove_dir_all(folder).is_err() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub fn options(found: Found, profile: &Path) -> Options {
    let mut options = Options::new(found, profile);
    options.extra_args = vec![OTHER_SITE.to_string()];
    options
}

pub async fn start(found: Found, profile: &Path) -> Browser {
    Browser::start(options(found, profile)).await.expect("the browser does not start")
}

// ---- A tiny web server ----

/// What a page of the test server answers.
pub enum Reply {
    Html(String),
    /// Status, headers and body.
    Raw(u16, Vec<(String, String)>, Vec<u8>),
    /// Headers are sent, then nothing more, for a long while.
    Hang,
    /// Another reply, after a pause.
    After(Duration, Box<Reply>),
    /// Status 200 with this content type and body, which the browser may
    /// keep for an hour (every other reply says `no-store`).
    Cached(String, Vec<u8>),
    /// Status 200, these headers, and `total` bytes sent in `pieces` with
    /// `pause` between them.
    Slowly {
        headers: Vec<(String, String)>,
        total: usize,
        pieces: usize,
        pause: Duration,
    },
}

pub fn html(body: &str) -> Reply {
    Reply::Html(body.to_string())
}

pub type Route = Arc<dyn Fn(&str) -> Reply + Send + Sync>;

/// A web server on 127.0.0.1 that answers each path with what `route`
/// says. It lives as long as the test program.
pub struct Server {
    pub port: u16,
    /// Every path asked for, in order, with the `Host` it was asked of.
    pub asked: Arc<Mutex<Vec<(String, String)>>>,
}

impl Server {
    pub fn start(route: impl Fn(&str) -> Reply + Send + Sync + 'static) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").expect("cannot listen on 127.0.0.1");
        let port = listener.local_addr().unwrap().port();
        let route: Route = Arc::new(route);
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let route = route.clone();
                let log = log.clone();
                std::thread::spawn(move || serve(stream, &route, &log));
            }
        });
        Server { port, asked }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    /// The same page under the other site's name.
    pub fn other(&self, path: &str) -> String {
        format!("http://other.test:{}{path}", self.port)
    }

    pub fn was_asked(&self, path: &str) -> bool {
        self.asked.lock().unwrap().iter().any(|(asked, _)| asked == path)
    }

    /// How many times a path was asked for.
    pub fn times_asked(&self, path: &str) -> usize {
        self.asked.lock().unwrap().iter().filter(|(asked, _)| asked == path).count()
    }
}

fn serve(stream: TcpStream, route: &Route, log: &Mutex<Vec<(String, String)>>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    // Read and write through the stream itself, never a `try_clone` of it:
    // on Windows that copy is a handle every program started meanwhile
    // inherits (the browser, its helpers), and the end of such a program
    // resets the connection, throwing away what the client had received.
    let mut reader = BufReader::new(&stream);
    let mut writer = &stream;
    loop {
        let mut first = String::new();
        if reader.read_line(&mut first).unwrap_or(0) == 0 {
            return;
        }
        let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
        let mut headers = HashMap::new();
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
                headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
            }
        }
        if let Some(length) = headers.get("content-length").and_then(|value| value.parse::<usize>().ok()) {
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
        }
        log.lock().unwrap().push((path.clone(), headers.get("host").cloned().unwrap_or_default()));
        let mut reply = route(&path);
        while let Reply::After(pause, later) = reply {
            std::thread::sleep(pause);
            reply = *later;
        }
        let (status, extra, body) = match reply {
            Reply::Html(text) => (
                200,
                vec![("Content-Type".to_string(), "text/html; charset=utf-8".to_string())],
                text.into_bytes(),
            ),
            Reply::Raw(status, extra, body) => (status, extra, body),
            Reply::Hang => {
                let _ = writer.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: 100000\r\n\r\n",
                );
                std::thread::sleep(Duration::from_secs(60));
                return;
            }
            Reply::Slowly { headers, total, pieces, pause } => {
                let mut head =
                    format!("HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nCache-Control: no-store\r\n");
                for (name, value) in headers {
                    head.push_str(&format!("{name}: {value}\r\n"));
                }
                head.push_str("\r\n");
                if writer.write_all(head.as_bytes()).is_err() {
                    return;
                }
                let piece = total.div_ceil(pieces.max(1));
                let mut sent = 0;
                while sent < total {
                    let now = piece.min(total - sent);
                    if writer.write_all(&vec![b'x'; now]).and_then(|()| writer.flush()).is_err() {
                        return;
                    }
                    sent += now;
                    if sent < total {
                        std::thread::sleep(pause);
                    }
                }
                continue;
            }
            Reply::Cached(kind, body) => {
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nCache-Control: max-age=3600\r\nContent-Type: {kind}\r\n\r\n",
                    body.len()
                );
                if writer.write_all(head.as_bytes()).and_then(|()| writer.write_all(&body)).is_err() {
                    return;
                }
                continue;
            }
            Reply::After(..) => unreachable!(),
        };
        let mut head =
            format!("HTTP/1.1 {status} OK\r\nContent-Length: {}\r\nCache-Control: no-store\r\n", body.len());
        for (name, value) in extra {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        head.push_str("\r\n");
        if writer.write_all(head.as_bytes()).and_then(|()| writer.write_all(&body)).is_err() {
            return;
        }
    }
}

// ---- Running a program's tests ----

pub type TestFn = fn(Arc<Browser>, Arc<Server>) -> Pin<Box<dyn Future<Output = ()> + Send>>;

/// Run `tests` together against one browser and one server, and say how
/// each went, as `cargo test` does. A name given on the command line runs
/// only the tests whose names hold it. Returns whether all passed.
pub fn run<F: Future<Output = bool>>(
    program: &str,
    tests: &[(&str, TestFn)],
    server: Server,
    finish: impl FnOnce(Browser, PathBuf) -> F,
) {
    run_waves(program, &[tests], server, finish)
}

/// [`run`] in waves: the tests of a wave run together, and a wave begins
/// when the one before it has ended (so that tests that need the computer's
/// time to themselves do not all run at once).
pub fn run_waves<F: Future<Output = bool>>(
    program: &str,
    waves: &[&[(&str, TestFn)]],
    server: Server,
    finish: impl FnOnce(Browser, PathBuf) -> F,
) {
    let filter: Vec<String> = std::env::args().skip(1).filter(|arg| !arg.starts_with('-')).collect();
    let wanted = |name: &str| filter.is_empty() || filter.iter().any(|f| name.contains(f.as_str()));
    let total: usize = waves.iter().map(|wave| wave.len()).sum();
    let chosen_waves: Vec<Vec<&(&str, TestFn)>> =
        waves.iter().map(|wave| wave.iter().filter(|(name, _)| wanted(name)).collect()).collect();
    let chosen: Vec<&(&str, TestFn)> = chosen_waves.iter().flatten().copied().collect();
    let Some(found) = browser_or_skip(program) else {
        println!(
            "\ntest result: ok. {} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out",
            chosen.len()
        );
        return;
    };
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let profile = scratch(&format!("{program}-profile"));
    let started = Instant::now();
    let browser = runtime.block_on(start(found, &profile));
    println!(
        "{program}: {} started in {:?} ({})",
        browser.found().kind.name(),
        started.elapsed(),
        browser.found().path.display()
    );
    let browser = Arc::new(browser);
    let server = Arc::new(server);
    println!("\nrunning {} tests", chosen.len());
    let results = runtime.block_on(async {
        let spawn = |test: &TestFn| {
            let future = test(browser.clone(), server.clone());
            tokio::spawn(async move {
                let began = Instant::now();
                let outcome = tokio::time::timeout(Duration::from_secs(60), future).await;
                (outcome, began.elapsed())
            })
        };
        // A wave at a time, all of a wave at once.
        let mut finished = Vec::new();
        for wave in &chosen_waves {
            let handles: Vec<_> = wave.iter().map(|(name, test)| (*name, spawn(test))).collect();
            for (name, handle) in handles {
                finished.push((name, handle.await));
            }
        }
        let mut results = Vec::new();
        for (name, joined) in finished {
            let mut took = Duration::ZERO;
            let outcome = match joined {
                Ok((Ok(()), elapsed)) => {
                    took = elapsed;
                    Ok(())
                }
                Ok((Err(_), _)) => Err("took longer than 60 seconds".to_string()),
                Err(err) if err.is_panic() => {
                    let panic = err.into_panic();
                    Err(panic
                        .downcast_ref::<String>()
                        .cloned()
                        .or_else(|| panic.downcast_ref::<&str>().map(|text| text.to_string()))
                        .unwrap_or_else(|| "it panicked".into()))
                }
                Err(err) => Err(err.to_string()),
            };
            match &outcome {
                Ok(()) => println!("test {name} ... ok ({took:?})"),
                Err(why) => println!("test {name} ... FAILED: {why}"),
            }
            results.push((name, outcome));
        }
        results
    });
    let browser = Arc::try_unwrap(browser).ok().expect("a test kept the browser");
    let finished = if browser.has_stopped() {
        let log = std::fs::read_to_string(octet_browser::log_file(&profile)).unwrap_or_default();
        let tail: Vec<&str> = log.lines().rev().take(40).collect();
        let code = browser.exit_code().map(|code| format!("{code:#x}")).unwrap_or_else(|| "none yet".into());
        println!("the browser stopped during the tests (exit code {code}); the end of its log:");
        for line in tail.into_iter().rev() {
            println!("  {line}");
        }
        // Left for a look (a crash report, the whole log).
        browser.kill();
        drop(browser);
        println!("its profile is kept: {}", profile.display());
        false
    } else {
        runtime.block_on(async {
            let ok = finish(browser, profile.clone()).await;
            remove(&profile);
            ok
        })
    };
    let failed: Vec<_> = results.iter().filter(|(_, outcome)| outcome.is_err()).collect();
    let passed = results.len() - failed.len();
    if !finished {
        println!("the browser's stop, or a check after it, failed (see above)");
    }
    println!(
        "\ntest result: {}. {passed} passed; {} failed; 0 ignored; 0 measured; {} filtered out; finished in {:?}",
        if failed.is_empty() && finished { "ok" } else { "FAILED" },
        failed.len(),
        total - chosen.len(),
        started.elapsed()
    );
    drop(runtime);
    if !failed.is_empty() || !finished {
        std::process::exit(101);
    }
}

/// The processor time (user and kernel) these processes have used so far,
/// each one that is still running; `None` where it cannot be read (other
/// systems than Windows: not measured).
pub fn cpu_time(pids: &[u32]) -> Option<Duration> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
        use windows_sys::Win32::System::Threading::{
            GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        let ticks = |time: &FILETIME| ((time.dwHighDateTime as u64) << 32) | time.dwLowDateTime as u64;
        let mut total = 0u64;
        for &pid in pids {
            // SAFETY: plain calls on a handle of our own, closed again; the
            // four times are written into the structures given.
            unsafe {
                let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                if handle.is_null() {
                    continue;
                }
                let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
                let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
                if GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) != 0 {
                    total += ticks(&kernel) + ticks(&user);
                }
                CloseHandle(handle);
            }
        }
        // In units of 100 ns.
        Some(Duration::from_nanos(total * 100))
    }
    #[cfg(not(windows))]
    {
        let _ = pids;
        None
    }
}

/// A port on 127.0.0.1 where every request is read and its connection
/// then closed without a word: a request there always fails the same way
/// (the browser says `net::ERR_EMPTY_RESPONSE`). This program holds the
/// port for as long as it runs, so no other program can take it meanwhile,
/// as one could a port only found free when it was picked. (The request is
/// read first: a connection closed with what was sent still unread is
/// reset instead, which would make the reason depend on timing.)
pub fn closing_port() -> u16 {
    static PORT: std::sync::OnceLock<u16> = std::sync::OnceLock::new();
    *PORT.get_or_init(|| {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                std::thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    let mut reader = BufReader::new(&stream);
                    let mut line = String::new();
                    // Up to the empty line that ends the request's head.
                    while reader.read_line(&mut line).is_ok_and(|read| read > 0) && line != "\r\n" {
                        line.clear();
                    }
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                });
            }
        });
        port
    })
}

/// Whether a process is still running.
pub fn alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
        use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
        // SAFETY: plain calls; the handle is closed again.
        unsafe {
            let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
            if handle.is_null() {
                return false;
            }
            let running = WaitForSingleObject(handle, 0) == WAIT_TIMEOUT;
            CloseHandle(handle);
            running
        }
    }
    #[cfg(target_os = "linux")]
    {
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(stat) => {
                stat.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().next()) != Some("Z")
            }
            Err(_) => false,
        }
    }
    // (macOS has no `/proc`: `ps` says the state, `Z` for one that has ended
    // and is not yet collected.)
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let state = std::process::Command::new("ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .stdin(std::process::Stdio::null())
            .output()
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
            .unwrap_or_default();
        !state.is_empty() && !state.starts_with('Z')
    }
}

/// A process as far as it can be told, for a failure's message: its
/// number, whether it still runs, and (Linux) its state letter, group,
/// session and the first 100 characters of its command line.
pub fn described(pid: u32) -> String {
    #[cfg(windows)]
    {
        format!("{pid} ({})", if alive(pid) { "running" } else { "gone" })
    }
    #[cfg(not(windows))]
    {
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            return format!("{pid} (gone: no /proc entry)");
        };
        // From the 3rd field on: state, ppid, pgrp, session, …
        let fields: Vec<&str> =
            stat.rsplit_once(')').map(|(_, rest)| rest.split_whitespace().collect()).unwrap_or_default();
        let field = |at: usize| fields.get(at).copied().unwrap_or("?");
        let line = std::fs::read(format!("/proc/{pid}/cmdline"))
            .map(|bytes| String::from_utf8_lossy(&bytes).replace('\0', " "))
            .unwrap_or_default();
        format!(
            "{pid} state {} parent {} group {} session {}: {}",
            field(0),
            field(1),
            field(2),
            field(3),
            line.trim().chars().take(100).collect::<String>()
        )
    }
}

/// The TCP ports any of these processes listens on (Windows: `netstat
/// -ano`; Linux: `/proc/net/tcp*` and the processes' open sockets).
pub fn listening(pids: &[u32]) -> Vec<String> {
    #[cfg(windows)]
    {
        let mut found = Vec::new();
        for protocol in ["TCP", "TCPv6"] {
            let out = std::process::Command::new("netstat").args(["-ano", "-p", protocol]).output().unwrap();
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let fields: Vec<&str> = line.split_whitespace().collect();
                if fields.len() == 5 && fields[3] == "LISTENING" {
                    if let Ok(pid) = fields[4].parse::<u32>() {
                        if pids.contains(&pid) {
                            found.push(line.trim().to_string());
                        }
                    }
                }
            }
        }
        found
    }
    #[cfg(not(windows))]
    {
        let mut inodes = Vec::new();
        for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
            for line in std::fs::read_to_string(table).unwrap_or_default().lines().skip(1) {
                let fields: Vec<&str> = line.split_whitespace().collect();
                if fields.len() > 9 && fields[3] == "0A" {
                    inodes.push((fields[1].to_string(), fields[9].to_string()));
                }
            }
        }
        let mut found = Vec::new();
        for pid in pids {
            let Ok(fds) = std::fs::read_dir(format!("/proc/{pid}/fd")) else { continue };
            for fd in fds.flatten() {
                let Ok(target) = std::fs::read_link(fd.path()) else { continue };
                let target = target.to_string_lossy().to_string();
                for (address, inode) in &inodes {
                    if target == format!("socket:[{inode}]") {
                        found.push(format!("process {pid} listens on {address}"));
                    }
                }
            }
        }
        found
    }
}

/// How many processors the tests may count on, and whether that is a small
/// computer (fewer than 8), where claims about speed are only measured and
/// printed. `OCTET_TEST_SMALL=1` makes any computer a small one: Windows
/// tells a program held to two processors (`start /affinity 3`, as GitHub's
/// Windows machine is tried here) all of the computer's processors.
pub fn processors() -> (usize, bool) {
    let counted = std::thread::available_parallelism().map_or(1, |n| n.get());
    let held = std::env::var("OCTET_TEST_SMALL").is_ok_and(|value| value == "1");
    (counted, held || counted < 8)
}

/// Wait until `check` holds, or fail after `limit`.
pub async fn until(limit: Duration, what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + limit;
    while !check() {
        assert!(Instant::now() < deadline, "waited {limit:?} for {what}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}
