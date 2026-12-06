//! The servers a thread's own programs run, with real programs: a pretend
//! worker (this test program again, under another name, marked as the
//! thread's worker the way `octet __runner` marks itself) starts a server
//! itself, and starts a program that starts a server and ends at once (as
//! `npm run dev` may). A server nothing of the thread started runs beside
//! them. Every program of the test ends by itself once a file appears, or
//! after a minute at the latest.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use octet_core::paths::Paths;
use octet_engine::programs;

const ROLE: &str = "OCTET_TEST_PROGRAMS_ROLE";
const HOME: &str = "OCTET_TEST_PROGRAMS_HOME";
const FILES: &str = "OCTET_TEST_PROGRAMS_FILES";
const THREAD: &str = "t-servers";
/// The pretend programs' name: not the test program's own (Octet's own
/// programs are never a thread's servers).
const NAME: &str = "pretend-server";
const PATIENCE: Duration = Duration::from_secs(30);

fn files() -> PathBuf {
    PathBuf::from(std::env::var(FILES).unwrap())
}

/// This program again, as `role`.
fn again(role: &str, write_to: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", "a_pretend_program", "--nocapture", "--test-threads=1"])
        .env(ROLE, role)
        .env("OCTET_TEST_PROGRAMS_WRITE", write_to)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

fn written_to() -> PathBuf {
    files().join(std::env::var("OCTET_TEST_PROGRAMS_WRITE").unwrap())
}

/// Wait for the stop file (or a minute).
fn until_stopped() {
    let began = Instant::now();
    while !files().join("stop").exists() && began.elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Not a test of its own: the programs the test below starts. Run as the
/// test program normally runs, it does nothing.
#[test]
fn a_pretend_program() {
    let Ok(role) = std::env::var(ROLE) else { return };
    match role.as_str() {
        // A server: it says its port and waits.
        "listener" => {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            std::fs::write(written_to(), port.to_string()).unwrap();
            until_stopped();
        }
        // A program that starts a server apart from itself and ends.
        "starter" => {
            let mut command = again("listener", "port-b");
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                const DETACHED_PROCESS: u32 = 0x0000_0008;
                const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
                command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
            }
            // It is not waited for: ending before it is the point.
            #[allow(clippy::zombie_processes)]
            let _server = command.spawn().unwrap();
            std::fs::write(written_to(), std::process::id().to_string()).unwrap();
        }
        // The thread's worker: marked, then it starts both.
        "worker" => {
            let paths = Paths::at(PathBuf::from(std::env::var(HOME).unwrap()));
            let _mark = programs::mark(&paths, THREAD, "runner").unwrap();
            let mut listener = again("listener", "port-a").spawn().unwrap();
            let mut starter = again("starter", "starter").spawn().unwrap();
            let _ = starter.wait();
            std::fs::write(written_to(), std::process::id().to_string()).unwrap();
            until_stopped();
            let _ = listener.wait();
        }
        other => panic!("no such role: {other}"),
    }
}

fn wait_for(file: &Path) -> String {
    let began = Instant::now();
    loop {
        if let Ok(text) = std::fs::read_to_string(file) {
            if !text.is_empty() {
                return text;
            }
        }
        assert!(began.elapsed() < PATIENCE, "{} was not written", file.display());
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_threads_own_servers_are_listed_and_no_other() {
    if std::env::var(ROLE).is_ok() {
        return;
    }
    let root = std::env::temp_dir().join(format!("octet-local-servers-{}", uuid::Uuid::new_v4().simple()));
    let files = root.join("files");
    let home = root.join("home");
    std::fs::create_dir_all(&files).unwrap();
    let paths = Paths::at(home.clone());
    paths.ensure().unwrap();
    // The pretend programs, under a name of their own.
    let exe = root.join(format!("{NAME}{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
    let pretend = |role: &str, write_to: &str| {
        let mut command = Command::new(&exe);
        command
            .args(["--exact", "a_pretend_program", "--nocapture", "--test-threads=1"])
            .env(ROLE, role)
            .env(HOME, &home)
            .env(FILES, &files)
            .env("OCTET_TEST_PROGRAMS_WRITE", write_to)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    };

    // A server the thread did not start: this program's own, and another
    // program's.
    let mine = TcpListener::bind("127.0.0.1:0").unwrap();
    let mine = mine.local_addr().unwrap().port();
    let mut other = pretend("listener", "port-c").spawn().unwrap();

    // The worker is started as the engine starts one (detached; on Linux
    // in a session of its own).
    let log = root.join("worker.log");
    let envs = [
        (ROLE, "worker"),
        (HOME, home.to_str().unwrap()),
        (FILES, files.to_str().unwrap()),
        ("OCTET_TEST_PROGRAMS_WRITE", "worker"),
    ];
    octet_core::proc::spawn_detached(
        &exe,
        &["--exact", "a_pretend_program", "--nocapture", "--test-threads=1"],
        &envs,
        &log,
    )
    .unwrap();

    let port = |name: &str| wait_for(&files.join(name)).trim().parse::<u16>().unwrap();
    let (a, b, c) = (port("port-a"), port("port-b"), port("port-c"));
    let starter: u32 = wait_for(&files.join("starter")).trim().parse().unwrap();
    wait_for(&files.join("worker"));
    // The starter has ended: its server is the thread's all the same.
    let began = Instant::now();
    while octet_core::proc::is_alive(starter) {
        assert!(began.elapsed() < PATIENCE, "the starter did not end");
        std::thread::sleep(Duration::from_millis(50));
    }

    let began = Instant::now();
    let found = loop {
        let found = programs::servers(&paths, THREAD);
        let ports: Vec<u16> = found.iter().map(|server| server.port).collect();
        if ports.contains(&a) && ports.contains(&b) {
            break found;
        }
        assert!(
            began.elapsed() < PATIENCE,
            "the thread's servers were not found: {found:?} (wanted {a} and {b})"
        );
        std::thread::sleep(Duration::from_millis(100));
    };
    let ports: Vec<u16> = found.iter().map(|server| server.port).collect();
    assert!(!ports.contains(&c), "another program's server is listed: {found:?}");
    assert!(!ports.contains(&mine), "a server of the test's own is listed: {found:?}");
    assert_eq!(found.len(), 2, "{found:?}");
    for server in &found {
        assert_eq!(server.program, NAME, "{found:?}");
        let since = server.since.expect("no start time");
        let age = chrono::Utc::now() - since;
        assert!(age < chrono::Duration::minutes(2) && age > chrono::Duration::seconds(-5), "{since}");
    }
    // Another thread runs none of them.
    assert!(programs::servers(&paths, "another").is_empty());

    // What a look costs.
    let mut costs = Vec::new();
    for _ in 0..20 {
        let began = Instant::now();
        let again = programs::servers(&paths, THREAD);
        costs.push(began.elapsed());
        assert_eq!(again.len(), 2);
    }
    costs.sort();
    println!(
        "a look at a thread's servers took {:?} at the least, {:?} in the middle, {:?} at the most",
        costs[0],
        costs[costs.len() / 2],
        costs[costs.len() - 1]
    );

    // Once the programs end, nothing is listed, and their marks go.
    std::fs::write(files.join("stop"), "").unwrap();
    let _ = other.wait();
    let began = Instant::now();
    loop {
        let left = programs::servers(&paths, THREAD);
        let marks =
            std::fs::read_dir(programs::programs_dir(&paths, THREAD)).map(|dir| dir.count()).unwrap_or(0);
        if left.is_empty() && marks == 0 {
            break;
        }
        assert!(began.elapsed() < PATIENCE, "still listed: {left:?}; marks: {marks}");
        std::thread::sleep(Duration::from_millis(200));
    }
    let _ = std::fs::remove_dir_all(&root);
}
