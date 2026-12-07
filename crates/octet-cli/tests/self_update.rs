//! Engine self-update, automatic background updates, Connect hub handover,
//! and remote updates through Octet Connect (`self_update` capability).
//!
//! Every test talks only to a local HTTP stand-in release server on 127.0.0.1
//! with a fresh test Ed25519 signing key — never GitHub or the real `~/.octet`.

mod common;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use common::connect::{free_port, joined, link_in, link_up, soon};
use common::*;
use octet_connect::admin::{self, Question, Reply};
use octet_core::event::{EventKind, StopReason};
use octet_core::paths::Paths;
use octet_core::proc;
use octet_core::proto::{ConnectAccess, OctetUpdatePhase};
use octet_engine::NewAccount;
use octet_update::{asset_name, sign, TARGET};

const NEW_VERSION: &str = "9.9.9";

/// Read the compiled `octet` binary once for the whole test program.
fn binary_bytes() -> &'static [u8] {
    static BYTES: OnceLock<Vec<u8>> = OnceLock::new();
    BYTES.get_or_init(|| std::fs::read(octet_binary()).expect("cannot read octet binary"))
}

/// A local HTTP stand-in for GitHub Releases, serving one release and its
/// signed asset for the current target.
struct StandIn {
    api: String,
    public_key: String,
    stop: Arc<AtomicBool>,
}

impl StandIn {
    fn start(version: &str, bad_signature: bool) -> Self {
        let (secret, public_key) = sign::generate_keypair();
        let sign_secret = if bad_signature { sign::generate_keypair().0 } else { secret };
        let sig = sign::sign_release_file(&sign_secret, &octet_binary(), version, TARGET).unwrap();
        let asset = asset_name(TARGET);
        let sig_name = format!("{asset}.sig");

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();

        let api = format!("http://{addr}");
        let release_json = serde_json::json!({
            "tag_name": format!("v{version}"),
            "assets": [
                { "name": asset, "url": format!("{api}/files/{asset}") },
                { "name": sig_name, "url": format!("{api}/files/{sig_name}") },
            ]
        })
        .to_string()
        .into_bytes();
        let asset_path = format!("/files/{asset}");
        let sig_path = format!("/files/{sig_name}");
        let sig_bytes = sig.into_bytes();

        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);
        std::thread::spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let release_json = release_json.clone();
                        let asset_path = asset_path.clone();
                        let sig_path = sig_path.clone();
                        let sig_bytes = sig_bytes.clone();
                        std::thread::spawn(move || {
                            // On macOS/BSD, accepted streams inherit non-blocking mode from the listener.
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                            let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
                            let mut buf = [0u8; 4096];
                            let n = stream.read(&mut buf).unwrap_or(0);
                            let req = String::from_utf8_lossy(&buf[..n]);
                            let path = req
                                .lines()
                                .next()
                                .and_then(|line| line.split_whitespace().nth(1))
                                .unwrap_or("");
                            let body: Option<&[u8]> = if path.ends_with("/releases/latest") {
                                Some(&release_json)
                            } else if path == asset_path {
                                Some(binary_bytes())
                            } else if path == sig_path {
                                Some(&sig_bytes)
                            } else {
                                None
                            };
                            match body {
                                Some(bytes) => {
                                    let head = format!(
                                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                        bytes.len()
                                    );
                                    let _ = stream.write_all(head.as_bytes());
                                    let _ = stream.write_all(bytes);
                                }
                                None => {
                                    let _ = stream.write_all(
                                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                                    );
                                }
                            }
                        });
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    Err(_) => break,
                }
            }
        });

        Self { api, public_key, stop }
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Ensures scratch engines/hubs stop even if a test fails mid-way.
struct Guard {
    homes: Vec<PathBuf>,
    done: bool,
}

impl Guard {
    fn new(homes: Vec<PathBuf>) -> Self {
        Self { homes, done: false }
    }
}

impl Drop for Guard {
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

fn scratch_home(name: &str) -> (PathBuf, Paths) {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "selfupd-{name}-{}-{}",
        std::process::id(),
        octet_core::new_id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    let project = root.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let paths = Paths::at(root.join("home"));
    paths.ensure().unwrap();
    (project, paths)
}

fn spawn_engine(paths: &Paths, extra: &[(&str, &str)]) {
    let home = paths.root().to_string_lossy().into_owned();
    let mut env: Vec<(&str, &str)> = vec![("OCTET_HOME", &home)];
    env.extend_from_slice(extra);
    let log = paths.logs_dir().join("engine.log");
    proc::spawn_detached(&octet_binary(), &["__engine"], &env, &log).expect("could not start engine");
}

async fn probe_version(paths: &Paths) -> Option<String> {
    let mut conn = octet_core::ipc::connect(&paths.socket()).await.ok()?;
    conn.writer
        .write(&octet_core::proto::Hello {
            role: octet_core::proto::Role::Ui,
            version: octet_core::version().to_string(),
            protocol: octet_core::PROTOCOL,
            thread: None,
            terminal: None,
            background: true,
        })
        .await
        .ok()?;
    let welcome =
        tokio::time::timeout(Duration::from_secs(2), conn.reader.read::<octet_core::proto::Welcome>())
            .await
            .ok()?
            .ok()??
            .ok()?;
    Some(welcome.version)
}

async fn wait_engine(
    paths: &Paths,
    want_version: Option<&str>,
) -> (octet_engine::Client, octet_engine::Notifications) {
    let deadline = Instant::now() + PATIENCE;
    loop {
        if let Some(version) = probe_version(paths).await {
            if want_version.is_none_or(|want| version == want) {
                if let Ok(Some((client, notifications))) = octet_engine::connect_existing(paths).await {
                    if want_version.is_none_or(|want| client.engine_version() == want) {
                        return (client, notifications);
                    }
                }
            }
        }
        assert!(
            Instant::now() < deadline,
            "waited in vain for engine (want_version={want_version:?}) in {}",
            paths.root().display()
        );
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

async fn run_octet(home: &Path, dir: &Path, args: &[&str], extra: &[(&str, &str)]) -> (bool, String) {
    let home = home.to_path_buf();
    let dir = dir.to_path_buf();
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let extra: Vec<(String, String)> = extra.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    tokio::task::spawn_blocking(move || {
        let mut cmd = std::process::Command::new(octet_binary());
        cmd.args(&args).current_dir(&dir).env("OCTET_HOME", &home).stdin(std::process::Stdio::null());
        for (k, v) in &extra {
            cmd.env(k, v);
        }
        let output = cmd.output().expect("could not run octet");
        let text =
            format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        (output.status.success(), text)
    })
    .await
    .unwrap()
}

async fn stop_home(paths: &Paths) {
    let _ = octet_engine::stop_engine(paths, false).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if matches!(octet_engine::connect_existing(paths).await, Ok(None)) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn local_check_and_update_hands_over_without_interrupting_threads() {
    let _init = Harness::start("selfupd-init").await;
    _init.finish().await;

    let server = StandIn::start(NEW_VERSION, false);
    let (project, paths) = scratch_home("local");
    let mut guard = Guard::new(vec![paths.root().to_path_buf()]);

    spawn_engine(
        &paths,
        &[
            ("OCTET_UPDATE_API", &server.api),
            ("OCTET_UPDATE_PUBLIC_KEY", &server.public_key),
            ("OCTET_AUTO_UPDATE_FIRST_SECS", "3600"),
        ],
    );
    let (client, mut notifications) = wait_engine(&paths, None).await;
    let old_version = client.engine_version().to_string();
    assert_ne!(old_version, NEW_VERSION);
    assert!(client.can("self_update"));

    // Start a running thread that waits on a hold file while the update runs.
    let acct = client
        .add_account(NewAccount {
            provider: "claude".into(),
            kind: octet_core::model::AccountKind::Subscription,
            label: "main".into(),
            id: None,
            profile_dir: None,
            identity: None,
            base_url: None,
        })
        .await
        .unwrap();
    let catalog = client.catalog(false).await.unwrap();
    let entry = catalog.iter().find(|c| c.provider == "claude").unwrap();
    let hold = project.join("octet-fake-hold");
    std::fs::write(&hold, "").unwrap();
    let thread =
        client.create_thread(&project, entry.default_target(), Some(acct.id), None).await.unwrap().meta.id;
    client.subscribe(&thread, 0).await.unwrap();
    client.send(&thread, "[slow] long job").await.unwrap();
    loop {
        let notice = tokio::time::timeout(PATIENCE, notifications.recv()).await.unwrap().unwrap();
        if matches!(
            notice,
            octet_core::proto::Notification::Event { thread: ref id, ref event }
                if id == &thread && matches!(event.kind, EventKind::AssistantDelta { .. })
        ) {
            break;
        }
    }

    // Check against our stand-in release server.
    let checked = client.octet_update_check(true).await.unwrap();
    assert_eq!(checked.current, old_version);
    assert_eq!(checked.available.as_deref(), Some(NEW_VERSION));
    assert_eq!(checked.installed, None);
    assert_eq!(checked.phase, OctetUpdatePhase::Idle);

    // Trigger self-update through the engine protocol.
    let updating = client.octet_update().await.unwrap();
    assert_eq!(updating.installed.as_deref(), Some(NEW_VERSION));
    assert_eq!(updating.phase, OctetUpdatePhase::Restarting);
    drop(client);
    drop(notifications);

    // The engine hands over to the newly installed binary on its own.
    let (client, mut notifications) = wait_engine(&paths, Some(NEW_VERSION)).await;
    assert_eq!(client.engine_version(), NEW_VERSION);
    let after = client.octet_update_check(false).await.unwrap();
    assert_eq!(after.current, NEW_VERSION);
    assert_eq!(after.available, None);
    assert_eq!(after.installed, None);

    // Release the hold file and confirm the running thread finished cleanly.
    std::fs::remove_file(&hold).unwrap();
    let (_, mut events) = client.subscribe(&thread, 0).await.unwrap();
    while !events.iter().any(|e| matches!(e.kind, EventKind::TurnCompleted { .. })) {
        let notice = tokio::time::timeout(PATIENCE, notifications.recv()).await.unwrap().unwrap();
        if let octet_core::proto::Notification::Event { thread: id, event } = notice {
            if id == thread {
                events.push(event);
            }
        }
    }
    assert!(
        events.iter().any(|e| matches!(e.kind, EventKind::TurnCompleted { stop: StopReason::Completed, .. })),
        "thread did not finish cleanly after engine handover: {events:?}"
    );
    let answers: Vec<&str> = events
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::AssistantMessage { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(answers.iter().any(|a| a.ends_with("step 20")), "{answers:?}");

    drop(client);
    drop(notifications);
    stop_home(&paths).await;
    guard.done = true;
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_signature_is_refused_and_changes_nothing() {
    let _init = Harness::start("selfupd-bad-init").await;
    _init.finish().await;

    let server = StandIn::start(NEW_VERSION, true);
    let (_project, paths) = scratch_home("badsig");
    let mut guard = Guard::new(vec![paths.root().to_path_buf()]);

    spawn_engine(
        &paths,
        &[
            ("OCTET_UPDATE_API", &server.api),
            ("OCTET_UPDATE_PUBLIC_KEY", &server.public_key),
            ("OCTET_AUTO_UPDATE_FIRST_SECS", "3600"),
        ],
    );
    let (client, _notifications) = wait_engine(&paths, None).await;
    let old_version = client.engine_version().to_string();

    let err = client.octet_update().await.expect_err("bad signature must be refused");
    assert!(!err.to_string().is_empty());
    assert!(!paths.version_dir(NEW_VERSION).exists(), "refused update left files behind");
    assert_eq!(proc::current_version(&paths), None);
    assert_eq!(client.status().await.unwrap().version, old_version);

    drop(client);
    stop_home(&paths).await;
    guard.done = true;
}

#[tokio::test(flavor = "multi_thread")]
async fn auto_update_runs_when_on_and_stays_put_when_off() {
    let _init = Harness::start("selfupd-auto-init").await;
    _init.finish().await;

    let server = StandIn::start(NEW_VERSION, false);

    // 1. Default (`auto_update: true`): headless engine updates and hands over on its own.
    let (_proj_a, paths_a) = scratch_home("auto-on");
    let mut guard_a = Guard::new(vec![paths_a.root().to_path_buf()]);
    spawn_engine(
        &paths_a,
        &[
            ("OCTET_UPDATE_API", &server.api),
            ("OCTET_UPDATE_PUBLIC_KEY", &server.public_key),
            ("OCTET_AUTO_UPDATE_FIRST_SECS", "1"),
            ("OCTET_AUTO_UPDATE_EVERY_SECS", "3600"),
        ],
    );
    let (client_a, _notif_a) = wait_engine(&paths_a, Some(NEW_VERSION)).await;
    assert_eq!(client_a.engine_version(), NEW_VERSION);
    assert_eq!(proc::current_version(&paths_a).as_deref(), Some(NEW_VERSION));
    drop(client_a);
    stop_home(&paths_a).await;
    guard_a.done = true;

    // 2. Switched off (`auto_update: false`): does not install until turned back on.
    let (proj_b, paths_b) = scratch_home("auto-off");
    let mut guard_b = Guard::new(vec![paths_b.root().to_path_buf()]);
    spawn_engine(
        &paths_b,
        &[
            ("OCTET_UPDATE_API", &server.api),
            ("OCTET_UPDATE_PUBLIC_KEY", &server.public_key),
            ("OCTET_AUTO_UPDATE_FIRST_SECS", "3"),
            ("OCTET_AUTO_UPDATE_EVERY_SECS", "3600"),
        ],
    );
    let (client_b, _notif_b) = wait_engine(&paths_b, None).await;
    let old_version = client_b.engine_version().to_string();
    let (ok, said) = run_octet(paths_b.root(), &proj_b, &["settings", "auto-update", "off"], &[]).await;
    assert!(ok, "auto-update off failed: {said}");
    assert!(said.contains("auto-update is now off"), "{said}");
    assert!(!client_b.settings().await.unwrap().auto_update);
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(proc::current_version(&paths_b), None, "auto-update ran while switched off");
    assert_eq!(client_b.status().await.unwrap().version, old_version);

    // Turning it back on via the CLI nudges auto-update to run promptly.
    let (ok, said) = run_octet(paths_b.root(), &proj_b, &["settings", "auto-update", "on"], &[]).await;
    assert!(ok, "auto-update on failed: {said}");
    assert!(said.contains("auto-update is now on"), "{said}");
    drop(client_b);
    let (client_b, _notif_b) = wait_engine(&paths_b, Some(NEW_VERSION)).await;
    assert_eq!(client_b.engine_version(), NEW_VERSION);
    drop(client_b);
    stop_home(&paths_b).await;
    guard_b.done = true;
}

#[cfg(any(windows, target_os = "macos"))]
#[tokio::test(flavor = "multi_thread")]
async fn desktop_auto_update_waits_for_open_window_to_close() {
    let _init = Harness::start("selfupd-desk-init").await;
    _init.finish().await;

    let (_proj, paths) = scratch_home("desk-wait");
    let mut guard = Guard::new(vec![paths.root().to_path_buf()]);

    // Mark the desktop app as installed on this computer.
    if let Some(parent) = paths.app_exe().parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(paths.app_exe(), b"pretend-desktop-app").unwrap();

    // Start the old engine first (before writing versions/current), then
    // connect an interactive window (`Window` drops its pipe cleanly when
    // closed, unlike `Client`) and stage 9.9.9 side-by-side on disk before
    // the auto-update tick fires.
    spawn_engine(
        &paths,
        &[
            ("OCTET_UPDATE_API", "http://127.0.0.1:9"),
            ("OCTET_AUTO_UPDATE_FIRST_SECS", "2"),
            ("OCTET_AUTO_UPDATE_RETRY_SECS", "1"),
            ("OCTET_AUTO_UPDATE_EVERY_SECS", "3600"),
        ],
    );
    // Wait until the engine socket is accepting, then connect only via Window.
    let deadline = Instant::now() + PATIENCE;
    while octet_core::ipc::connect(&paths.socket()).await.is_err() {
        assert!(Instant::now() < deadline, "engine did not start");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let mut window = common::browser::Window::open(&paths).await;
    octet_update::install::install_unchecked(&paths, NEW_VERSION, &octet_binary()).unwrap();

    // While the interactive window is open, the engine spots 9.9.9 on disk,
    // reports `installed: Some("9.9.9")`, and does NOT restart out from under it.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let resp = window.ask(octet_core::proto::Request::OctetUpdateCheck { now: false }).await;
    let Ok(octet_core::proto::Response::OctetUpdate(status)) = resp else {
        panic!("unexpected response: {resp:?}");
    };
    assert_ne!(status.current, NEW_VERSION);
    assert_eq!(status.installed.as_deref(), Some(NEW_VERSION));
    assert_eq!(status.phase, OctetUpdatePhase::Idle);

    // Once the window closes, the engine hands over automatically to 9.9.9.
    drop(window);
    let (client_new, _notif_new) = wait_engine(&paths, Some(NEW_VERSION)).await;
    assert_eq!(client_new.engine_version(), NEW_VERSION);
    drop(client_new);
    stop_home(&paths).await;
    guard.done = true;
}

#[tokio::test(flavor = "multi_thread")]
async fn remote_update_over_connect_and_hub_auto_restart_and_look_only_refusal() {
    let _init = Harness::start("selfupd-conn-init").await;
    _init.finish().await;

    let server = StandIn::start(NEW_VERSION, false);
    let (proj_s, paths_s) = scratch_home("conn-s");
    let (proj_p, paths_p) = scratch_home("conn-p");
    let mut guard = Guard::new(vec![paths_s.root().to_path_buf(), paths_p.root().to_path_buf()]);

    // Server engine sees the stand-in release server (auto-update delayed so
    // we drive it remotely from PC); PC engine stays fenced.
    let server_env = [
        ("OCTET_UPDATE_API", server.api.as_str()),
        ("OCTET_UPDATE_PUBLIC_KEY", server.public_key.as_str()),
        ("OCTET_AUTO_UPDATE_FIRST_SECS", "3600"),
        ("OCTET_HUB_UPDATE_POLL_SECS", "1"),
    ];
    spawn_engine(&paths_s, &server_env);
    spawn_engine(
        &paths_p,
        &[("OCTET_UPDATE_API", "http://127.0.0.1:9"), ("OCTET_AUTO_UPDATE_FIRST_SECS", "3600")],
    );
    let (client_s, _ns) = wait_engine(&paths_s, None).await;
    let (_client_p, _np) = wait_engine(&paths_p, None).await;
    let old_version = client_s.engine_version().to_string();

    // Set up Connect hub on Server and join PC.
    let port = free_port();
    let address = format!("ws://127.0.0.1:{port}");
    let (ok, said) = run_octet(
        paths_s.root(),
        &proj_s,
        &["connect", "setup", "--name", "Server", "--port", &port.to_string(), "--address", &address],
        &server_env,
    )
    .await;
    assert!(ok, "connect setup failed: {said}");
    let (ok, paired) = run_octet(paths_s.root(), &proj_s, &["connect", "pair"], &server_env).await;
    assert!(ok, "connect pair failed: {paired}");
    let (ok, joining) =
        run_octet(paths_p.root(), &proj_p, &["connect", "join", &link_in(&paired), "--name", "PC"], &[])
            .await;
    assert!(ok, "connect join failed: {joining}");
    soon("server link up", || async { link_up(&paths_s) }).await;
    soon("pc link up", || async { link_up(&paths_p) }).await;

    // Confirm the hub starts on the old version so we can prove it auto-restarts onto 9.9.9.
    match admin::ask(&paths_s, &Question::Status).await.unwrap() {
        Reply::Status(status) => assert_eq!(status.version, old_version),
        other => panic!("unexpected hub status: {other:?}"),
    }

    // 1. Remote `--check` works even when Server is set to look-only, while
    //    actual remote update is refused (`Access::Act`).
    let mut settings = client_s.settings().await.unwrap();
    settings.connect = ConnectAccess::Look;
    client_s.set_settings(settings.clone()).await.unwrap();
    // Give Server's link a moment to observe the settings notification.
    tokio::time::sleep(Duration::from_millis(400)).await;

    let (ok, checked_look) =
        run_octet(paths_p.root(), &proj_p, &["--on", "Server", "update", "--check"], &[]).await;
    assert!(ok, "remote check while look-only failed: {checked_look}");
    assert!(
        checked_look.contains(&format!("Update available on Server: {old_version} → {NEW_VERSION}")),
        "{checked_look}"
    );

    let (ok, refused) = run_octet(paths_p.root(), &proj_p, &["--on", "Server", "update"], &[]).await;
    assert!(!ok, "look-only update should have been refused: {refused}");

    // 2. Restore full access and update Server remotely from PC.
    settings.connect = ConnectAccess::Everything;
    client_s.set_settings(settings).await.unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    drop(client_s);

    let (ok, updated) = run_octet(paths_p.root(), &proj_p, &["--on", "Server", "update"], &[]).await;
    assert!(ok, "remote update failed: {updated}");
    assert!(updated.contains("Updating Octet on Server") && updated.contains(NEW_VERSION), "{updated}");

    // Server's engine restarts onto 9.9.9, its link reconnects, AND its hub
    // watches `versions/current` and restarts itself onto 9.9.9!
    let (client_s_new, _ns2) = wait_engine(&paths_s, Some(NEW_VERSION)).await;
    assert_eq!(client_s_new.engine_version(), NEW_VERSION);
    soon("hub restarts on new version", || async {
        match admin::ask(&paths_s, &Question::Status).await {
            Ok(Reply::Status(status)) => status.version == NEW_VERSION,
            _ => false,
        }
    })
    .await;
    soon("server link reconnected", || async { link_up(&paths_s) }).await;
    soon("pc link reconnected", || async { link_up(&paths_p) }).await;

    // Wait until PC can reach Server's new engine via Connect and sees 9.9.9.
    let deadline = Instant::now() + PATIENCE;
    loop {
        let (ok, text) =
            run_octet(paths_p.root(), &proj_p, &["--on", "Server", "update", "--check"], &[]).await;
        if ok && text.contains(&format!("Octet on Server is up to date (version {NEW_VERSION})")) {
            break;
        }
        assert!(Instant::now() < deadline, "Server never reported {NEW_VERSION} over Connect: {text}");
        tokio::time::sleep(Duration::from_millis(300)).await;
    }

    // Confirm PC itself was never touched.
    assert_eq!(proc::current_version(&paths_p), None);
    let _ = joined(&paths_s);

    drop(client_s_new);
    let _ = run_octet(paths_s.root(), &proj_s, &["connect", "stop"], &[]).await;
    stop_home(&paths_p).await;
    stop_home(&paths_s).await;
    guard.done = true;
}
