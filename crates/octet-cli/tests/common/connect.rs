//! Two Octets on one computer, joined through Octet Connect: a scratch home
//! that plays the server (S: the hub and a machine) and one that plays the
//! PC (P: a machine that joined). The hub listens on a free port of
//! 127.0.0.1 and the commands are the real `octet connect …`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use octet_accounts::secrets;
use octet_connect::files::{self, Joined};
use octet_connect::{admin, link, Kind, PrivateKey, Session, SessionOptions};
use octet_core::paths::Paths;

use super::process::Seen;
use super::{octet_binary, Harness, PATIENCE};

// ───────────────────────── two Octets ─────────────────────────

/// Run `octet` for a scratch home, away from the test's own thread (the
/// sessions of the test keep talking meanwhile).
pub async fn octet_at(home: &Path, folder: &Path, args: &[&str]) -> (bool, String) {
    let (home, folder) = (home.to_path_buf(), folder.to_path_buf());
    let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
    tokio::task::spawn_blocking(move || {
        let output = std::process::Command::new(octet_binary())
            .args(&args)
            .current_dir(&folder)
            .env("OCTET_HOME", &home)
            .stdin(std::process::Stdio::null())
            .output()
            .expect("could not run octet");
        let said =
            format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        (output.status.success(), said)
    })
    .await
    .unwrap()
}

pub async fn octet(h: &Harness, args: &[&str]) -> (bool, String) {
    octet_at(h.paths.root(), &h.project, args).await
}

/// Run a command that must work, and give back what it printed.
pub async fn ok(h: &Harness, args: &[&str]) -> String {
    let (ok, said) = octet(h, args).await;
    assert!(ok, "octet {args:?} failed:\n{said}");
    said
}

/// The pairing link in what a command printed.
pub fn link_in(said: &str) -> String {
    said.split_whitespace()
        .find(|word| word.starts_with("octet://join/"))
        .unwrap_or_else(|| panic!("no pairing link in:\n{said}"))
        .to_string()
}

pub use super::ports::free_port;

/// Wait until `ready` says yes.
pub async fn soon<F, Fut>(what: &str, mut ready: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while !ready().await {
        assert!(tokio::time::Instant::now() < deadline, "waited in vain for {what}");
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

pub fn joined(paths: &Paths) -> Joined {
    files::read_joined(paths).unwrap().expect("this home has not joined")
}

/// Whether the link of this home is connected to the hub.
pub fn link_up(paths: &Paths) -> bool {
    link::read_status(paths).is_some_and(|status| status.state == "up" && link_seen(&status).runs())
}

/// Whether no link runs for this home (any more).
pub fn link_gone(paths: &Paths) -> bool {
    link::read_status(paths).is_none_or(|status| !link_seen(&status).runs())
}

/// The link that wrote this status: its process, which ran when it wrote
/// it (a status file a link left behind names a number that may have been
/// handed on since).
pub fn link_seen(status: &link::LinkStatus) -> Seen {
    Seen::new(status.pid, status.since)
}

/// The link of this home as its status names it now.
pub fn link_now(paths: &Paths) -> Seen {
    link_seen(&link::read_status(paths).expect("no link runs for this home"))
}

/// A session of the test's own, with the identity of a scratch home.
pub fn window(paths: &Paths) -> Session {
    let key = secrets::connect_key(paths, "device").expect("this home has no device key");
    let key = PrivateKey::from_text(&key).unwrap();
    Session::start(SessionOptions::new(&joined(paths), key, Kind::Window)).unwrap()
}

/// Stops what a test started when the test does not get to its end: the
/// hub and the engines (and with them the links) of its scratch homes.
pub struct Cleanup {
    pub homes: Vec<PathBuf>,
    pub done: bool,
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        for home in &self.homes {
            for args in [["connect", "stop"], ["engine", "stop"]] {
                let _ = std::process::Command::new(octet_binary())
                    .args(args)
                    .env("OCTET_HOME", home)
                    .stdin(std::process::Stdio::null())
                    .output();
            }
        }
    }
}

/// S (the server) and P (the PC), joined, both links up.
pub struct Two {
    pub s: Harness,
    pub p: Harness,
    pub port: u16,
    /// The device id of S, which is what a window opens.
    pub server: String,
    pub cleanup: Cleanup,
}

impl Two {
    pub async fn start(name: &str) -> Two {
        let s = Harness::start(&format!("{name}-s")).await;
        let p = Harness::start(&format!("{name}-p")).await;
        let cleanup =
            Cleanup { homes: vec![s.paths.root().to_path_buf(), p.paths.root().to_path_buf()], done: false };
        let port = free_port();
        let address = format!("ws://127.0.0.1:{port}");
        let set_up = ok(
            &s,
            &["connect", "setup", "--name", "Server", "--port", &port.to_string(), "--address", &address],
        )
        .await;
        assert!(set_up.contains("Connect is set up on this computer as Server"), "{set_up}");
        assert!(set_up.contains("This computer is part of it as Server"), "{set_up}");
        assert!(set_up.contains(&format!("reach Connect at {address}")), "{set_up}");
        // Setting up gives the first pairing link; `pair` gives the next.
        link_in(&set_up);
        let paired = ok(&s, &["connect", "pair"]).await;
        assert!(paired.contains("It works once, for 5 minutes."), "{paired}");
        let joining = ok(&p, &["connect", "join", &link_in(&paired), "--name", "PC"]).await;
        assert!(joining.contains("This computer joined Server as PC."), "{joining}");
        assert!(joining.contains("connects within a few seconds"), "{joining}");
        // The engines start the links by themselves.
        soon("the server's link", || async { link_up(&s.paths) }).await;
        soon("the PC's link", || async { link_up(&p.paths) }).await;
        let server = joined(&s.paths).device;
        Two { s, p, port, server, cleanup }
    }

    /// Stop everything this test started: the hub, both engines, and with
    /// them both links.
    pub async fn finish(self) {
        let Two { s, p, mut cleanup, .. } = self;
        let _ = octet(&s, &["connect", "stop"]).await;
        let (server, pc) = (s.paths.clone(), p.paths.clone());
        p.finish().await;
        s.finish().await;
        soon("the links to end", || async { link_gone(&server) && link_gone(&pc) }).await;
        assert!(!admin::is_running(&server).await, "the hub is still running");
        cleanup.done = true;
    }
}
