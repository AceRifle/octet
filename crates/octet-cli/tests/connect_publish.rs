//! `octet connect publish` and `unpublish`: Connect on a name of the user's
//! own domain, through a tunnel of Cloudflare's.
//!
//! Cloudflare's program is the stand-in (the fake agent, which refuses to
//! do anything unless started the way Octet must start the real one,
//! writes down every call, and plays Cloudflare's edge on a port of
//! 127.0.0.1 in front of the hub). Its download comes from a server of the
//! test's own. No internet, no real `cloudflared`, no Cloudflare account.

mod common;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::connect::{free_port, link_in, octet as octet_in, soon, Cleanup};
use common::terminal::{Terminal, ENTER};
use common::*;
use octet_connect::files::{self, HubFile};
use octet_connect::{admin, Invite};
use octet_core::paths::Paths;
use octet_update::cloudflared::testing::{self as download, Serves};
use serde_json::Value;

const NAME: &str = "octet.example.com";
/// What the stand-in's sign-in, tunnel key and `create` answer hold: never
/// in anything Octet prints or logs.
const SECRETS: [&str; 3] =
    ["fake-cloudflare-api-token-7c1d", "fake-tunnel-secret-9b2e", "fake-tunnel-token-5a8f"];

/// A scratch Octet that is to be published, with the stand-in's folder and
/// the port its edge listens on.
struct Site {
    h: Harness,
    port: u16,
    cf: PathBuf,
    edge: u16,
    /// More in the environment of every `octet` this test runs.
    env: Vec<(String, String)>,
    cleanup: Cleanup,
}

impl Site {
    async fn start(name: &str) -> Site {
        let h = Harness::start(name).await;
        let cf = h.scratch().join("cloudflared");
        std::fs::create_dir_all(&cf).unwrap();
        let edge = free_port();
        std::fs::write(cf.join("edge-port"), edge.to_string()).unwrap();
        // The sign-in goes through at once unless a test says otherwise.
        std::fs::write(cf.join("authorised"), "").unwrap();
        let cleanup = Cleanup { homes: vec![h.paths.root().to_path_buf()], done: false };
        let env = vec![
            ("OCTET_FAKE_CLOUDFLARED".to_string(), cf.display().to_string()),
            ("OCTET_CLOUDFLARE_EDGE".to_string(), format!("ws://127.0.0.1:{edge}")),
            ("OCTET_CLOUDFLARE_LOGIN_SECS".to_string(), "30".to_string()),
            ("OCTET_CLOUDFLARE_CONNECT_SECS".to_string(), "20".to_string()),
            ("OCTET_CLOUDFLARE_CHECK_SECS".to_string(), "10".to_string()),
        ];
        Site { h, port: free_port(), cf, edge, env, cleanup }
    }

    fn paths(&self) -> &Paths {
        &self.h.paths
    }

    fn edge_address(&self) -> String {
        format!("ws://127.0.0.1:{}", self.edge)
    }

    fn set(&mut self, name: &str, value: &str) {
        self.env.retain(|(known, _)| known != name);
        self.env.push((name.to_string(), value.to_string()));
    }

    /// Tell the stand-in something (a file in its folder), or not.
    fn cue(&self, file: &str, text: Option<&str>) {
        match text {
            Some(text) => std::fs::write(self.cf.join(file), text).unwrap(),
            None => {
                let _ = std::fs::remove_file(self.cf.join(file));
            }
        }
    }

    async fn run_with(&self, args: &[&str], more: &[(&str, &str)]) -> (bool, String) {
        let mut command = Command::new(octet_binary());
        command
            .args(args)
            .current_dir(&self.h.project)
            .env("OCTET_HOME", self.paths().root())
            .envs(self.env.iter().map(|(name, value)| (name.as_str(), value.as_str())))
            .envs(more.iter().copied())
            .stdin(Stdio::null());
        tokio::task::spawn_blocking(move || {
            let output = command.output().expect("could not run octet");
            let said = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            (output.status.success(), said)
        })
        .await
        .unwrap()
    }

    async fn run(&self, args: &[&str]) -> (bool, String) {
        self.run_with(args, &[]).await
    }

    async fn ok(&self, args: &[&str]) -> String {
        let (ok, said) = self.run(args).await;
        assert!(ok, "octet {args:?} failed:\n{said}");
        said
    }

    async fn fails(&self, args: &[&str]) -> String {
        let (ok, said) = self.run(args).await;
        assert!(!ok, "octet {args:?} worked:\n{said}");
        said
    }

    async fn set_up(&self) -> String {
        let port = self.port.to_string();
        self.ok(&["connect", "setup", "--name", "Server", "--port", &port, "--no-tailscale"]).await
    }

    /// Every call the stand-in got.
    fn calls(&self) -> Vec<Value> {
        let written = std::fs::read_to_string(self.cf.join("calls.jsonl")).unwrap_or_default();
        written.lines().map(|line| serde_json::from_str(line).unwrap()).collect()
    }

    /// The kinds of the calls since `before` many (`login`, `create`, …).
    fn kinds_since(&self, before: usize) -> Vec<String> {
        self.calls()[before..].iter().map(kind).collect()
    }

    /// The pids of every `run` so far.
    fn runs(&self) -> Vec<u32> {
        self.calls()
            .iter()
            .filter(|call| kind(call) == "run")
            .map(|call| call["pid"].as_u64().unwrap() as u32)
            .collect()
    }

    fn folder(&self) -> PathBuf {
        self.paths().root().join("connect").join("cloudflare")
    }

    fn hub(&self) -> HubFile {
        files::read_hub(self.paths()).unwrap().expect("Connect is not set up")
    }

    fn hub_json(&self) -> Value {
        serde_json::from_str(&std::fs::read_to_string(files::hub_file(self.paths())).unwrap()).unwrap()
    }

    /// Nothing of a tunnel is left in Octet's folder (the program and its
    /// empty home folder may be).
    fn nothing_left(&self) {
        for file in
            ["tunnel.json", "config.yml", "cloudflared.log", "cloudflared.pid", "home/.cloudflared/cert.pem"]
        {
            assert!(!self.folder().join(file).exists(), "{file} is left");
        }
        assert!(files::read_cloudflare(self.paths()).unwrap().is_none());
    }

    /// No `cloudflared` of this test runs any more.
    async fn none_running(&self) {
        for pid in self.calls().iter().map(|call| call["pid"].as_u64().unwrap() as u32) {
            soon(&format!("the stand-in {pid} to end"), || async move { !self.runs_still(pid) }).await;
        }
    }

    /// Whether the stand-in this test's calls name as `pid` still runs: as
    /// the lock it holds while it runs says (`alive/<pid>` in its folder).
    /// Not the pid alone: Windows gives an ended program's pid to the next
    /// program started, and that may be any program that runs for long (a
    /// `conhost.exe` was seen with the pid of a `route dns` that had ended).
    fn runs_still(&self, pid: u32) -> bool {
        let file = self.cf.join("alive").join(pid.to_string());
        let file = std::fs::OpenOptions::new().write(true).open(&file);
        match file.map(|file| file.try_lock()) {
            // (Dropping the file lets go of the lock again.)
            Ok(Ok(())) => false,
            Ok(Err(std::fs::TryLockError::WouldBlock)) => true,
            // A stand-in that could not hold its lock: the pid it is.
            Ok(Err(std::fs::TryLockError::Error(_))) | Err(_) => octet_core::proc::is_alive(pid),
        }
    }

    /// Everything Octet printed and logged holds none of the secrets.
    fn no_secrets_in(&self, said: &str) {
        let mut texts = vec![("what was said".to_string(), said.to_string())];
        for log in [self.folder().join("cloudflared.log"), self.paths().logs_dir().join("hub.log")] {
            texts.push((log.display().to_string(), std::fs::read_to_string(&log).unwrap_or_default()));
        }
        for (name, text) in texts {
            for secret in SECRETS {
                assert!(!text.contains(secret), "{name} holds a secret:\n{text}");
            }
        }
    }

    async fn finish(self) {
        let Site { h, mut cleanup, .. } = self;
        let _ = octet_in(&h, &["connect", "stop"]).await;
        let paths = h.paths.clone();
        h.finish().await;
        soon("the hub to end", || async { !admin::is_running(&paths).await }).await;
        cleanup.done = true;
    }
}

/// The kind of a call: the word after `tunnel` and its flags.
fn kind(call: &Value) -> String {
    let args: Vec<&str> = call["args"].as_array().unwrap().iter().map(|arg| arg.as_str().unwrap()).collect();
    for word in ["login", "create", "route", "cleanup", "delete", "run"] {
        if args.contains(&word) {
            return word.to_string();
        }
    }
    args.join(" ")
}

fn kill(pid: u32) {
    let _ = if cfg!(windows) {
        Command::new("taskkill").args(["/F", "/PID", &pid.to_string()]).output()
    } else {
        Command::new("kill").args(["-9", &pid.to_string()]).output()
    };
}

/// An `octet` that keeps running while the test goes on.
struct Running {
    child: Child,
    said: Arc<Mutex<String>>,
}

impl Running {
    fn start(h: &Harness, args: &[&str], env: &[(String, String)]) -> Running {
        let mut child = Command::new(octet_binary())
            .args(args)
            .current_dir(&h.project)
            .env("OCTET_HOME", h.paths.root())
            .envs(env.iter().map(|(name, value)| (name.as_str(), value.as_str())))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("could not run octet");
        let said = Arc::new(Mutex::new(String::new()));
        for mut pipe in [
            Box::new(child.stdout.take().unwrap()) as Box<dyn Read + Send>,
            Box::new(child.stderr.take().unwrap()),
        ] {
            let said = said.clone();
            std::thread::spawn(move || {
                let mut buffer = [0u8; 1024];
                while let Ok(read) = pipe.read(&mut buffer) {
                    if read == 0 {
                        break;
                    }
                    said.lock().unwrap().push_str(&String::from_utf8_lossy(&buffer[..read]));
                }
            });
        }
        Running { child, said }
    }

    fn said(&self) -> String {
        self.said.lock().unwrap().clone()
    }

    async fn says(&self, what: &str) -> String {
        soon(what, || async { self.said().contains(what) }).await;
        self.said()
    }

    async fn ended(mut self) -> (bool, String) {
        let mut waited = 0;
        let status = loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                break status;
            }
            waited += 1;
            assert!(waited < 600, "it never ended:\n{}", self.said());
            tokio::time::sleep(Duration::from_millis(100)).await;
        };
        tokio::time::sleep(Duration::from_millis(200)).await;
        (status.success(), self.said())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Items 1, 2 and 4: the download (each wrong way refused, nothing kept),
/// then the whole of `publish` with Octet's own copy, isolated from the
/// user's own `cloudflared` settings; a second Octet joins through the
/// stand-in's edge, is let in, and reaches a thread; `unpublish`; and
/// `publish` again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn publishing_from_nothing_to_a_device_that_joined_through_the_edge() {
    let mut site = Site::start("publish-flow").await;
    // Octet's own copy, fetched (not the stand-in named directly).
    site.set("OCTET_CLOUDFLARED_BIN", "");
    // The user's own: a decoy `~/.cloudflared` and `TUNNEL_…` variables.
    let user_home = site.h.scratch().join("user");
    let decoy = user_home.join(".cloudflared");
    std::fs::create_dir_all(&decoy).unwrap();
    std::fs::write(decoy.join("config.yml"), "tunnel: decoy\ncredentials-file: decoy.json\n").unwrap();
    std::fs::write(decoy.join("cert.pem"), "decoy certificate").unwrap();
    let user = user_home.display().to_string();
    for (name, value) in [
        ("HOME", user.as_str()),
        ("USERPROFILE", user.as_str()),
        ("HOMEDRIVE", "C:"),
        ("HOMEPATH", "\\decoy"),
        ("TUNNEL_ORIGIN_CERT", &decoy.join("cert.pem").display().to_string()),
        ("TUNNEL_TOKEN", "decoy-token"),
        ("TUNNEL_CRED_FILE", &decoy.join("decoy.json").display().to_string()),
        ("NO_AUTOUPDATE", "false"),
    ] {
        site.set(name, value);
    }
    let set_up = site.set_up().await;
    assert!(set_up.contains("Connect is running"), "{set_up}");

    // The download: every wrong way refused, nothing kept, and Cloudflare's
    // program never run.
    let program_bytes = std::fs::read(fake_agent()).unwrap();
    let program = site.folder().join(if cfg!(windows) { "cloudflared.exe" } else { "cloudflared" });
    let size = program_bytes.len().to_string();
    let right = download::sha256(&program_bytes);
    for (serves, sha256, says) in [
        (Serves::Right, download::sha256(b"another file"), "not the cloudflared"),
        (Serves::TooLong, right.clone(), "not the cloudflared"),
        (Serves::OtherHost, right.clone(), "somewhere Octet does not fetch from"),
        (Serves::TwoHops, right.clone(), "which Octet does not follow"),
    ] {
        let server = download::serve(program_bytes.clone(), serves);
        let env = [
            ("OCTET_CLOUDFLARED_DOWNLOAD_URL", server.url.as_str()),
            ("OCTET_CLOUDFLARED_DOWNLOAD_HOP", server.hop.as_str()),
            ("OCTET_CLOUDFLARED_DOWNLOAD_SHA256", sha256.as_str()),
            ("OCTET_CLOUDFLARED_DOWNLOAD_SIZE", size.as_str()),
        ];
        let (ok, said) = site.run_with(&["connect", "publish", NAME, "--yes"], &env).await;
        assert!(!ok, "{serves:?}: {said}");
        assert!(said.contains(says), "{serves:?}: {said}");
        assert!(!program.exists(), "{serves:?}: the program was kept");
        let left: Vec<_> =
            std::fs::read_dir(site.folder()).map(|dir| dir.flatten().collect()).unwrap_or_default();
        assert!(left.is_empty(), "{serves:?} left {left:?}");
    }
    assert!(site.calls().is_empty(), "{:?}", site.calls());

    // The right file, through one hop: from then on it is the program.
    let server = download::serve(program_bytes.clone(), Serves::Right);
    for (name, value) in [
        ("OCTET_CLOUDFLARED_DOWNLOAD_URL", server.url.clone()),
        ("OCTET_CLOUDFLARED_DOWNLOAD_HOP", server.hop.clone()),
        ("OCTET_CLOUDFLARED_DOWNLOAD_SHA256", right.clone()),
        ("OCTET_CLOUDFLARED_DOWNLOAD_SIZE", size.clone()),
    ] {
        site.set(name, &value);
    }
    let said = site.ok(&["connect", "publish", NAME, "--yes"]).await;
    for line in [
        "Publishing Connect at octet.example.com:",
        "the free plan will do",
        "Cloudflare will see who connects and how much, but not your conversations",
        "every new device has to be let in",
        "Octet needs its own copy of Cloudflare's program cloudflared (version 2026.10.7,",
        "cloudflared 2026.10.7 is fetched and checked.",
        "Open this address on any device, sign in to Cloudflare, and choose the domain that octet.example.com \
         belongs to:\n  https://dash.cloudflare.com/argotunnel?",
        "Signed in to Cloudflare.",
        "octet.example.com now points at the tunnel.",
        "The tunnel is connected.",
        "Checked from outside: octet.example.com reaches this Connect.",
        "Octet deleted its sign-in to Cloudflare (cert.pem)",
        "My Profile → API Tokens",
        &format!("Connect is published: your devices reach it at {}.", site.edge_address()),
        "Devices that joined through another address do not know this one",
        "Next, add a device with: octet connect pair (it then has to be let in).",
    ] {
        assert!(said.contains(line), "missing `{line}` in:\n{said}");
    }
    // (Not on a terminal: no QR code.)
    assert!(!said.contains("Or point a phone's camera"), "{said}");
    assert!(program.is_file());
    // Each run as Octet must make it: none refused, none with the user's
    // files or variables.
    let calls = site.calls();
    assert_eq!(site.kinds_since(0), ["login", "create", "route", "run"], "{calls:?}");
    let home = site.folder().join("home");
    for call in &calls {
        assert!(call["refused"].is_null(), "{call}");
        assert_eq!(call["tunnel_vars"], serde_json::json!([]), "{call}");
        assert_eq!(Path::new(call["home"].as_str().unwrap()), home, "{call}");
    }
    let route = std::fs::read_to_string(site.cf.join("routes.jsonl")).unwrap();
    assert!(
        route.contains(r#""name":"octet.example.com""#) && route.contains(r#""overwrite":false"#),
        "{route}"
    );
    // The decoys are as they were.
    assert_eq!(std::fs::read_to_string(decoy.join("cert.pem")).unwrap(), "decoy certificate");
    assert_eq!(std::fs::read_dir(&decoy).unwrap().count(), 2);
    // The sign-in is gone; the tunnel's key and settings are its owner's.
    assert!(!site.folder().join("home").join(".cloudflared").join("cert.pem").exists());
    let config = std::fs::read_to_string(site.folder().join("config.yml")).unwrap();
    assert!(config.contains(&format!("service: http://127.0.0.1:{}", site.port)), "{config}");
    assert!(config.contains("- service: http_status:404"), "{config}");
    #[cfg(unix)]
    for file in ["tunnel.json", "config.yml", "cloudflared.log"] {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(site.folder().join(file)).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "{file}");
    }
    site.no_secrets_in(&said);

    // What `status` says, and what `hub.json` holds.
    let status = site.ok(&["connect", "status"]).await;
    assert!(
        status.contains("It is published through Cloudflare as octet.example.com: the tunnel is connected (4 connections)."),
        "{status}"
    );
    assert!(status.contains("Its address is public, so new devices always have to be let in."), "{status}");
    let hub = site.hub_json();
    assert_eq!(hub["cloudflare"]["name"], NAME);
    assert!(hub["cloudflare"]["tunnel_name"].as_str().unwrap().starts_with("octet-"), "{hub}");
    assert_eq!(hub["address"], site.edge_address().as_str());
    assert_eq!((hub["public"].clone(), hub["approval"].clone()), (Value::Bool(true), Value::Bool(true)));

    // A second Octet joins through the edge, has to be let in, and reaches
    // a thread of the server.
    let q = Harness::start("publish-flow-q").await;
    let mut q_cleanup = Cleanup { homes: vec![q.paths.root().to_path_buf()], done: false };
    let paired = site.ok(&["connect", "pair", "--no-wait"]).await;
    let link = link_in(&paired);
    assert_eq!(Invite::parse(&link).unwrap().address, site.edge_address());
    let joining = Running::start(&q, &["connect", "join", &link, "--name", "Laptop", "--window-only"], &[]);
    joining.says("check that it shows this code:").await;
    let devices = site.ok(&["connect", "devices"]).await;
    assert!(devices.contains("Laptop") && devices.contains("waiting to be let in"), "{devices}");
    let let_in = site.ok(&["connect", "devices", "--let-in", "Laptop"]).await;
    assert!(let_in.contains("Laptop is in now."), "{let_in}");
    let (worked, joined) = joining.ended().await;
    assert!(worked, "{joined}");
    soon("the server's own link", || async { common::connect::link_up(site.paths()) }).await;
    let threads = common::connect::ok(&q, &["--on", "Server", "threads"]).await;
    assert!(threads.contains("No threads yet"), "{threads}");
    q.finish().await;
    q_cleanup.done = true;

    // `publish` with the same name changes nothing; with another it is refused.
    let again = site.ok(&["connect", "publish", NAME, "--yes"]).await;
    assert!(
        again.contains("Connect is already published at octet.example.com. Nothing was changed."),
        "{again}"
    );
    assert!(again.contains("Checked from outside"), "{again}");
    let other = site.fails(&["connect", "publish", "other.example.com", "--yes"]).await;
    assert!(other.contains("unpublish it first: octet connect unpublish"), "{other}");
    assert_eq!(site.runs().len(), 1);

    // Unpublishing: what goes, what stays, and what is left at Cloudflare.
    let tunnel_name = hub["cloudflare"]["tunnel_name"].as_str().unwrap().to_string();
    let said = site.ok(&["connect", "unpublish", "--yes"]).await;
    for line in [
        "every device but this computer loses its way in",
        "Connect is no longer published at octet.example.com.",
        &format!("the tunnel {tunnel_name} (dashboard: Networking → Tunnels) and the DNS record octet.example.com (your domain's DNS → Records)"),
        "Both do nothing while no tunnel runs",
    ] {
        assert!(said.contains(line), "missing `{line}` in:\n{said}");
    }
    site.nothing_left();
    assert!(program.is_file(), "the program went");
    let hub = site.hub();
    assert_eq!((hub.address, hub.public, hub.approval), (None, false, true));
    site.none_running().await;
    let status = site.ok(&["connect", "status"]).await;
    assert!(!status.contains("Cloudflare"), "{status}");

    // And published again: a new tunnel, from the start.
    let before = site.calls().len();
    let said = site.ok(&["connect", "publish", NAME, "--yes"]).await;
    assert!(!said.contains("Fetching"), "{said}");
    assert_eq!(site.kinds_since(before), ["login", "create", "route", "run"]);
    assert_ne!(site.hub_json()["cloudflare"]["tunnel_name"].as_str().unwrap(), tunnel_name);
    site.ok(&["connect", "unpublish", "--yes"]).await;
    site.none_running().await;
    site.finish().await;
}

/// Item 3: each way a step fails, what is taken back, what is left in the
/// home, and what is said. And item 4: the sign-in is gone after each.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn each_failure_takes_back_what_was_made() {
    let mut site = Site::start("publish-fails").await;
    site.set_up().await;
    let not_published = "octet: Connect was not published at octet.example.com.";

    // The sign-in is never finished.
    site.cue("authorised", None);
    site.set("OCTET_CLOUDFLARE_LOGIN_SECS", "2");
    let said = site.fails(&["connect", "publish", NAME, "--yes"]).await;
    assert!(said.contains("The sign-in to Cloudflare was not finished within 2 seconds."), "{said}");
    assert!(said.contains("No tunnel was made at Cloudflare."), "{said}");
    assert!(said.contains(not_published), "{said}");
    assert_eq!(site.kinds_since(0), ["login"]);
    site.nothing_left();
    site.none_running().await;
    // It does not go through.
    site.cue("login-fails", Some(""));
    let said = site.fails(&["connect", "publish", NAME, "--yes"]).await;
    assert!(said.contains("The sign-in to Cloudflare did not go through."), "{said}");
    site.nothing_left();
    site.cue("login-fails", None);
    site.cue("authorised", Some(""));
    site.set("OCTET_CLOUDFLARE_LOGIN_SECS", "30");

    // The tunnel's name is taken.
    site.cue("name-taken", Some(""));
    let said = site.fails(&["connect", "publish", NAME, "--yes"]).await;
    assert!(said.contains("Cloudflare already has a tunnel called octet-"), "{said}");
    assert!(said.contains("Octet deleted its sign-in to Cloudflare (cert.pem)."), "{said}");
    assert!(!site.cf.join("routes.jsonl").exists());
    site.nothing_left();
    site.cue("name-taken", None);

    // `create` fails otherwise: what the program said as JSON is shown as
    // its message's lines, not as JSON.
    site.cue("create-fails", Some(""));
    let said = site.fails(&["connect", "publish", NAME, "--yes"]).await;
    assert!(
        said.contains(
            "Cloudflare did not make the tunnel. What its program said:\n    Cannot find a valid certificate for \
             your origin at the path:\n        "
        ),
        "{said}"
    );
    assert!(
        said.contains("\n        cloudflared login\n    failed to create tunnel: couldn't create client"),
        "{said}"
    );
    assert!(!said.contains("\"level\"") && !said.contains("originCertPath"), "{said}");
    site.nothing_left();
    site.cue("create-fails", None);

    // The name has a DNS record, and nobody is at a terminal to say yes.
    site.cue("dns-exists", Some(""));
    let before = site.calls().len();
    let said = site.fails(&["connect", "publish", NAME, "--yes"]).await;
    assert!(said.contains("octet.example.com already has a DNS record at Cloudflare"), "{said}");
    assert!(said.contains("octet.example.com would stop pointing at whatever it points at now."), "{said}");
    assert!(said.contains("that needs a yes typed at a terminal"), "{said}");
    assert!(said.contains("was deleted at Cloudflare again."), "{said}");
    assert!(!said.contains("The DNS record octet.example.com is still"), "{said}");
    assert_eq!(site.kinds_since(before), ["login", "create", "route", "cleanup", "delete"]);
    assert!(!site.cf.join("routes.jsonl").exists());
    site.nothing_left();
    site.cue("dns-exists", None);

    // The tunnel never connects.
    site.cue("run-never-connects", Some(""));
    site.set("OCTET_CLOUDFLARE_CONNECT_SECS", "3");
    let before = site.calls().len();
    let said = site.fails(&["connect", "publish", NAME, "--yes"]).await;
    assert!(said.contains("The tunnel did not connect to Cloudflare within 3 seconds."), "{said}");
    assert!(said.contains("(port 7844)"), "{said}");
    assert!(said.contains("was deleted at Cloudflare again."), "{said}");
    assert!(said.contains("The DNS record octet.example.com is still in your Cloudflare account (your domain's DNS → Records)"), "{said}");
    assert_eq!(site.kinds_since(before), ["login", "create", "route", "run", "cleanup", "delete"]);
    site.nothing_left();
    let hub = site.hub();
    assert_eq!((hub.address, hub.public), (None, false));
    site.none_running().await;
    site.cue("run-never-connects", None);
    site.set("OCTET_CLOUDFLARE_CONNECT_SECS", "20");

    // The check from outside fails, in each of its ways: Connect stays
    // published (the tunnel runs), and what was found is said.
    site.set("OCTET_CLOUDFLARE_CHECK_SECS", "2");
    site.cue("edge-status", Some("530"));
    let said = site.fails(&["connect", "publish", NAME, "--yes"]).await;
    assert!(
        said.contains("Cloudflare answers for octet.example.com, but says the tunnel is not connected."),
        "{said}"
    );
    assert!(said.contains("but it does not work from outside yet"), "{said}");
    assert!(said.contains("octet: octet.example.com does not reach Connect from outside yet."), "{said}");
    assert!(!site.folder().join("home").join(".cloudflared").join("cert.pem").exists());
    assert!(files::read_cloudflare(site.paths()).unwrap().is_some());
    site.no_secrets_in(&said);
    // Asked again (the same name): checked, nothing changed.
    site.cue("edge-status", Some("403"));
    let before = site.calls().len();
    let said = site.fails(&["connect", "publish", NAME, "--yes"]).await;
    assert!(said.contains("Nothing was changed."), "{said}");
    assert!(
        said.contains("refuses the kind of connection Connect needs (a WebSocket; answer 403)"),
        "{said}"
    );
    assert!(said.contains("Cloudflare dashboard → your domain → Network → WebSockets"), "{said}");
    assert_eq!(site.calls().len(), before);
    site.cue("edge-status", None);
    site.cue("edge-garbage", Some(""));
    let said = site.fails(&["connect", "publish", NAME, "--yes"]).await;
    assert!(said.contains("Something answered at octet.example.com, but it is not this Connect."), "{said}");
    site.cue("edge-garbage", None);
    // Nothing listens where the edge was.
    site.set("OCTET_CLOUDFLARE_EDGE", &format!("ws://127.0.0.1:{}", free_port()));
    let said = site.fails(&["connect", "publish", NAME, "--yes"]).await;
    assert!(said.contains("octet.example.com was found, but nothing answered there in time."), "{said}");
    site.set("OCTET_CLOUDFLARE_EDGE", &site.edge_address());
    let said = site.ok(&["connect", "publish", NAME, "--yes"]).await;
    assert!(said.contains("Checked from outside: octet.example.com reaches this Connect."), "{said}");

    site.ok(&["connect", "unpublish", "--yes"]).await;
    site.nothing_left();
    site.none_running().await;
    site.finish().await;
}

/// Item 3, at a terminal: the questions, the QR code of the sign-in, the
/// DNS record replaced only on a `y` typed there, and Ctrl+C in the middle
/// of the sign-in.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn at_a_terminal_publish_asks_and_can_be_stopped() {
    let site = Site::start("publish-terminal").await;
    site.set_up().await;
    let open = |site: &Site| {
        Terminal::open_sized(&site.h, 120, 160, |command| {
            command.args(["connect", "publish", NAME]);
            for (name, value) in &site.env {
                command.env(name, value);
            }
        })
    };

    // The record exists: "n" leaves it.
    site.cue("dns-exists", Some(""));
    let mut terminal = open(&site);
    terminal.see("Go ahead? [Y/n]");
    terminal.press(ENTER);
    terminal.see("Or point a phone's camera at this code:");
    terminal.see("Replace the record of octet.example.com? [y/N]");
    terminal.press("n");
    terminal.press(ENTER);
    terminal.see("The record of octet.example.com was left as it is.");
    assert_eq!(terminal.closed(), 1);
    site.nothing_left();
    // "y" replaces it.
    let mut terminal = open(&site);
    terminal.see("Go ahead? [Y/n]");
    terminal.press(ENTER);
    terminal.see("Replace the record of octet.example.com? [y/N]");
    terminal.press("y");
    terminal.press(ENTER);
    terminal.see("Connect is published");
    assert_eq!(terminal.closed(), 0);
    let routes = std::fs::read_to_string(site.cf.join("routes.jsonl")).unwrap();
    assert!(routes.contains(r#""overwrite":true"#), "{routes}");
    site.cue("dns-exists", None);
    // `pair` staying for a device (a published Connect lets in only when
    // asked): Ctrl+C stops waiting there too, whatever started the test.
    let mut terminal = Terminal::open_sized(&site.h, 60, 160, |command| {
        command.args(["connect", "pair", "--no-qr"]);
        for (name, value) in &site.env {
            command.env(name, value);
        }
    });
    terminal.see("(Ctrl+C stops waiting here;");
    terminal.press("\x03");
    assert_ne!(terminal.closed(), 0, "{}", terminal.contents());
    site.ok(&["connect", "unpublish", "--yes"]).await;

    // A "no" to the first question changes nothing.
    let before = site.calls().len();
    let mut terminal = open(&site);
    terminal.see("Go ahead? [Y/n]");
    terminal.press("n");
    terminal.press(ENTER);
    terminal.see("Nothing was changed.");
    assert_eq!(terminal.closed(), 0);
    assert_eq!(site.calls().len(), before);

    // Ctrl+C while the sign-in waits: the stand-in is ended, nothing is left.
    // (The wait it names is the one in force: 30 seconds here.) This holds
    // also when whatever started the test had Ctrl+C ignored (Git Bash).
    site.cue("authorised", None);
    let mut terminal = open(&site);
    terminal.see("Go ahead? [Y/n]");
    terminal.press(ENTER);
    terminal.see("Waiting for the sign-in (up to 30 seconds; Ctrl+C stops)…");
    terminal.press("\x03");
    terminal.see("Publishing was stopped.");
    assert_eq!(terminal.closed(), 1);
    // (All it printed, also what was still on its way when it ended.)
    let screen = terminal.see_all(&["Publishing was stopped."]);
    assert!(!screen.contains("did not go through"), "{screen}");
    site.nothing_left();

    // The same Ctrl+C reaches Cloudflare's program too, which may end of it
    // before Octet sees its own (on Linux it did, now and then): the sign-in
    // has failed by the time Octet's Ctrl+C arrives. That order, made sure
    // of: the stand-in ends first (its sign-in fails), then Ctrl+C, within
    // the moment Octet gives its own Ctrl+C (made long here).
    let mut terminal = Terminal::open_sized(&site.h, 120, 160, |command| {
        command.args(["connect", "publish", NAME]);
        for (name, value) in &site.env {
            command.env(name, value);
        }
        command.env("OCTET_CTRL_C_MOMENT_SECS", "20");
    });
    terminal.see("Go ahead? [Y/n]");
    terminal.press(ENTER);
    terminal.see("Waiting for the sign-in (up to 30 seconds; Ctrl+C stops)…");
    let login =
        site.calls().iter().rev().find(|call| kind(call) == "login").unwrap()["pid"].as_u64().unwrap();
    site.cue("login-fails", Some(""));
    soon("the stand-in's sign-in to end", || async { !site.runs_still(login as u32) }).await;
    terminal.press("\x03");
    terminal.see("Publishing was stopped.");
    assert_eq!(terminal.closed(), 1);
    // (All it printed, also what was still on its way when it ended.)
    let screen = terminal.see_all(&["Publishing was stopped."]);
    assert!(!screen.contains("did not go through"), "{screen}");
    site.cue("login-fails", None);
    site.nothing_left();
    site.none_running().await;
    site.finish().await;
}

/// Item 5: the hub starts the tunnel again when it ends, ends it when the
/// hub stops, and a hub that was killed leaves none behind.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_hub_keeps_the_tunnel_running_and_leaves_none_behind() {
    let site = Site::start("publish-runs").await;
    site.set_up().await;
    site.ok(&["connect", "publish", NAME, "--yes"]).await;
    let first = site.runs();
    assert_eq!(first.len(), 1);

    // Ended from outside: started again.
    kill(first[0]);
    soon("the tunnel to be started again", || async { site.runs().len() == 2 }).await;
    let second = site.runs()[1];
    soon("it to be connected again", || async {
        site.run(&["connect", "status"]).await.1.contains("the tunnel is connected (4 connections)")
    })
    .await;
    // (What says a stand-in has ended sees this one run.)
    assert!(site.runs_still(second));
    let log = std::fs::read_to_string(site.paths().logs_dir().join("hub.log")).unwrap();
    assert!(log.contains("the tunnel ended"), "{log}");

    // The hub stops: so does the tunnel. It starts: so does the tunnel.
    site.ok(&["connect", "stop"]).await;
    soon("the tunnel to end with the hub", || async { !site.runs_still(second) }).await;
    assert!(!site.folder().join("cloudflared.pid").exists());
    site.ok(&["connect", "start"]).await;
    soon("the tunnel to start with the hub", || async { site.runs().len() == 3 }).await;
    let third = site.runs()[2];
    site.ok(&["connect", "stop"]).await;
    soon("that tunnel to end with the hub", || async { !site.runs_still(third) }).await;

    // A hub that is killed: its tunnel does not stay behind, and the next
    // hub runs one of its own.
    let mut hub = Command::new(octet_binary())
        .arg("__hub")
        .env("OCTET_HOME", site.paths().root())
        .envs(site.env.iter().map(|(name, value)| (name.as_str(), value.as_str())))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    soon("the hub's tunnel", || async { site.runs().len() == 4 }).await;
    let orphan = site.runs()[3];
    soon("its pid to be written", || async { site.folder().join("cloudflared.pid").exists() }).await;
    assert!(site.runs_still(orphan));
    let _ = hub.kill();
    let _ = hub.wait();
    soon("the killed hub's tunnel to end", || async { !site.runs_still(orphan) }).await;
    site.ok(&["connect", "start"]).await;
    soon("the new hub's tunnel", || async { site.runs().len() == 5 }).await;
    let status = site.ok(&["connect", "status"]).await;
    assert!(status.contains("It is published through Cloudflare as octet.example.com"), "{status}");

    site.ok(&["connect", "unpublish", "--yes"]).await;
    site.none_running().await;
    site.finish().await;
}

/// Stuck-connection watchdog kills a tunnel that stays at 0 ready connections,
/// and 3 outages within the window switch `cloudflared` from QUIC to HTTP/2.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stuck_tunnel_is_restarted_and_falls_back_to_http2_after_three_outages() {
    let mut site = Site::start("publish-http2-fallback").await;
    site.set("OCTET_CLOUDFLARE_STUCK_SECS", "1");
    site.set("OCTET_CLOUDFLARE_OUTAGE_WINDOW_SECS", "60");
    site.set_up().await;
    site.ok(&["connect", "publish", NAME, "--yes"]).await;
    assert_eq!(site.runs().len(), 1);

    // Make /ready report 0 connections: the watchdog kills and restarts the
    // tunnel 3 times, then switches the 4th run to `--protocol http2`.
    site.cue("run-never-connects", Some(""));
    soon("cloudflared to fall back to HTTP/2", || async { site.runs().len() >= 4 }).await;

    let run_calls: Vec<Value> = site.calls().into_iter().filter(|call| kind(call) == "run").collect();
    assert!(run_calls.len() >= 4, "{run_calls:?}");
    let args_of = |call: &Value| -> Vec<String> {
        call["args"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect()
    };
    for (idx, call) in run_calls[..3].iter().enumerate() {
        let args = args_of(call);
        assert!(call["refused"].is_null(), "run {idx} refused: {call}");
        assert!(!args.iter().any(|a| a == "--protocol"), "run {idx} should use default QUIC: {args:?}");
    }
    let fourth = &run_calls[3];
    assert!(fourth["refused"].is_null(), "run 4 refused: {fourth}");
    let fourth_args = args_of(fourth);
    let proto_pos = fourth_args
        .iter()
        .position(|a| a == "--protocol")
        .unwrap_or_else(|| panic!("run 4 missing --protocol: {fourth_args:?}"));
    assert_eq!(fourth_args.get(proto_pos + 1).map(String::as_str), Some("http2"), "{fourth_args:?}");
    assert_eq!(fourth_args.get(proto_pos + 2).map(String::as_str), Some("run"), "{fourth_args:?}");

    let log = std::fs::read_to_string(site.paths().logs_dir().join("hub.log")).unwrap();
    assert!(log.contains("it stayed disconnected from Cloudflare"), "{log}");
    assert!(
        log.contains("the tunnel dropped 3 times in 5 minutes; switching cloudflared to HTTP/2"),
        "{log}"
    );

    // Allow connections again: the HTTP/2 run connects cleanly.
    site.cue("run-never-connects", None);
    soon("HTTP/2 tunnel to connect", || async {
        site.run(&["connect", "status"]).await.1.contains("the tunnel is connected (4 connections)")
    })
    .await;

    site.ok(&["connect", "unpublish", "--yes"]).await;
    site.none_running().await;
    site.finish().await;
}

/// Item 6: `octet connect remove` and `octet uninstall` take back what is
/// published, say what is left at Cloudflare, and remove the program.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remove_and_uninstall_take_publishing_along() {
    let site = Site::start("publish-remove").await;
    site.set_up().await;
    site.ok(&["connect", "publish", NAME, "--yes"]).await;
    let said = site.ok(&["connect", "remove", "--yes"]).await;
    for line in [
        "It is no longer published at octet.example.com, and Octet's copy of Cloudflare's program is deleted.",
        "Connect is no longer published at octet.example.com.",
        "Two things are left in your Cloudflare account that Octet cannot remove without signing in again",
        "Connect has been removed from this computer.",
    ] {
        assert!(said.contains(line), "missing `{line}` in:\n{said}");
    }
    assert!(!site.folder().exists());
    site.none_running().await;

    // Set up and published again, then Octet itself is uninstalled (the
    // user's data kept).
    site.set_up().await;
    site.ok(&["connect", "publish", NAME, "--yes"]).await;
    let said = site.ok(&["uninstall", "--yes"]).await;
    assert!(
        said.contains("it is no longer published at octet.example.com (the tunnel and the DNS record stay in your Cloudflare account, doing nothing)"),
        "{said}"
    );
    assert!(said.contains("Connect is no longer published at octet.example.com."), "{said}");
    assert!(said.contains("Two things are left in your Cloudflare account"), "{said}");
    soon("the program's folder to go", || async { !site.folder().exists() }).await;
    let hub = site.hub();
    assert_eq!((hub.address, hub.public), (None, false));
    assert!(files::read_cloudflare(site.paths()).unwrap().is_none());
    site.none_running().await;
    let Site { h, mut cleanup, .. } = site;
    let paths = h.paths.clone();
    soon("the hub to end", || async { !admin::is_running(&paths).await }).await;
    let _ = octet_engine::stop_engine(&paths, false).await;
    cleanup.done = true;
}

/// Item 7: `setup` with the new answer at a terminal, and with `--public`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn setup_publishes_when_asked_to() {
    let site = Site::start("publish-setup").await;
    let port = site.port.to_string();
    let said = site
        .ok(&["connect", "setup", "--name", "Server", "--port", &port, "--public", "Octet.Example.com"])
        .await;
    for line in [
        "Publishing Connect at octet.example.com:",
        "Connect is published: your devices reach it at",
        &format!("Your other devices reach Connect at {}.", site.edge_address()),
        "Its address is public, so new devices always have to be let in.",
        "octet connect join octet://join/",
    ] {
        assert!(said.contains(line), "missing `{line}` in:\n{said}");
    }
    assert!(!said.contains("Next, add a device with"), "{said}");
    // Setup again keeps what is published, and refuses another way.
    let before = site.calls().len();
    let again = site.ok(&["connect", "setup", "--port", &port]).await;
    assert!(
        again.contains(&format!("Your other devices reach Connect at {}.", site.edge_address())),
        "{again}"
    );
    assert_eq!(site.calls().len(), before);
    let other =
        site.fails(&["connect", "setup", "--port", &port, "--address", "wss://other.example.com"]).await;
    assert!(
        other.contains(
            "Connect is published at octet.example.com. To reach it another way, unpublish it first"
        ),
        "{other}"
    );
    let bad =
        site.fails(&["connect", "setup", "--port", &port, "--public", "https://octet.example.com"]).await;
    assert!(bad.contains("for example: octet.example.com"), "{bad}");
    site.ok(&["connect", "unpublish", "--yes"]).await;

    // At a terminal: the first answer, a name that is not one, then one.
    let mut terminal = Terminal::open_sized(&site.h, 120, 160, |command| {
        command.args(["connect", "setup", "--port", &port]);
        for (name, value) in &site.env {
            command.env(name, value);
        }
    });
    terminal.see_all(&[
        "Type 1, 2 or 3, then Enter [2]:",
        "1) A name on your own domain (through Cloudflare, nothing opened on your router)",
        "2) Through Tailscale (found on this computer)",
    ]);
    terminal.press("1");
    terminal.press(ENTER);
    terminal.see("The name on your domain for Connect (for example octet.example.com):");
    terminal.press("octet.example.com/x");
    terminal.press(ENTER);
    terminal.see("is not a name Connect can be published at");
    terminal.press("octet.example.com");
    terminal.press(ENTER);
    terminal.see("Go ahead? [Y/n]");
    terminal.press(ENTER);
    terminal.see("Its address is public, so new devices always have to be let in.");
    assert_eq!(terminal.closed(), 0);
    assert_eq!(files::read_cloudflare(site.paths()).unwrap().unwrap().name, NAME);

    site.ok(&["connect", "unpublish", "--yes"]).await;
    site.none_running().await;
    site.finish().await;
}

/// Item 2's other half: the stand-in really refuses a run that Octet must
/// never make (so the runs above passing means something).
#[test]
fn the_stand_in_refuses_a_run_octet_would_not_make() {
    let folder = std::env::temp_dir().join(format!("octet-fake-cloudflared-{}", octet_core::new_id()));
    let home = folder.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let config = folder.join("config.yml");
    std::fs::write(&config, "no-autoupdate: true\n").unwrap();
    let cert = home.join(".cloudflared").join("cert.pem");
    let run = |args: &[&str], env: &[(&str, &str)], remove: &[&str], input: Stdio| -> String {
        let mut command = Command::new(fake_agent());
        command.arg("tunnel").args(args).env("OCTET_FAKE_CLOUDFLARED", &folder);
        for name in ["HOMEDRIVE", "HOMEPATH", "NO_AUTOUPDATE"] {
            command.env_remove(name);
        }
        for (name, _) in std::env::vars() {
            if name.starts_with("TUNNEL_") {
                command.env_remove(name);
            }
        }
        command.env("HOME", &home).env("USERPROFILE", &home).envs(env.iter().copied());
        for name in remove {
            command.env_remove(name);
        }
        let mut child = command.stdin(input).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
        // (An input that is held open, as a terminal's would be.)
        let held = child.stdin.take();
        let mut said = String::new();
        child.stderr.take().unwrap().read_to_string(&mut said).unwrap();
        let status = child.wait().unwrap();
        drop(held);
        assert_eq!(status.code(), Some(97), "{args:?} {env:?}: {said}");
        said
    };
    let config = config.display().to_string();
    let cert = cert.display().to_string();
    let good = ["--config", config.as_str(), "--origincert", cert.as_str(), "cleanup", "id"];
    assert!(
        run(&good, &[("TUNNEL_TOKEN", "x")], &[], Stdio::null()).contains("TUNNEL_ variables: TUNNEL_TOKEN")
    );
    assert!(
        run(&good, &[("NO_AUTOUPDATE", "true")], &[], Stdio::null()).contains("it was given NO_AUTOUPDATE")
    );
    assert!(run(&good, &[("HOME", "/somewhere/else")], &[], Stdio::null()).contains("HOME is not Octet's"));
    assert!(run(&good, &[], &["HOME"], Stdio::null()).contains("there is no HOME"));
    assert!(run(&good, &[], &[], Stdio::piped()).contains("its input is not closed"));
    assert!(run(&["--origincert", &cert, "cleanup", "id"], &[], &[], Stdio::null())
        .contains("there is no --config"));
    assert!(run(&["--config", &config, "cleanup", "id"], &[], &[], Stdio::null())
        .contains("there is no --origincert"));
    let elsewhere = folder.join("cert.pem").display().to_string();
    assert!(run(
        &["--config", &config, "--origincert", &elsewhere, "cleanup", "id"],
        &[],
        &[],
        Stdio::null()
    )
    .contains("--origincert is not Octet's place"));
    let run_args = ["--config", config.as_str(), "--origincert", cert.as_str(), "run", "id"];
    assert!(run(&run_args, &[], &[], Stdio::null()).contains("run without --no-autoupdate"));
    let _ = std::fs::remove_dir_all(&folder);
}
