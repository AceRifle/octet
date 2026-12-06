//! `octet connect setup` and its way back on the computer Connect runs on:
//! the service, the Tailscale step, what is still missing for threads,
//! `octet connect remove`, and `octet uninstall` taking Connect along.
//!
//! Tailscale's program is the stand-in (the fake agent, which writes down
//! every call and answers as the files in the test's folder say), the
//! service is a file in the scratch home (`OCTET_AUTOSTART_DRY`), the hub
//! listens on a free port of 127.0.0.1. No internet, no real Tailscale, no
//! real `systemctl`, no real key store.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::terminal::{Terminal, ENTER};
use common::*;
use octet_accounts::secrets;
use octet_connect::files::{self, TailscaleServe};
use octet_connect::{admin, link, Invite};
use octet_core::paths::Paths;

/// The name the stand-in's computer has in its Tailscale network.
const NAME: &str = "server.tail1234.ts.net";

/// A scratch Octet that is to become the computer Connect runs on.
struct Server {
    h: Harness,
    /// The port its Connect listens on.
    port: u16,
    /// The folder of the stand-in for Tailscale's program.
    tailscale: PathBuf,
    cleanup: Cleanup,
}

/// Stops the hub and the engine when a test does not get to its end.
struct Cleanup {
    home: PathBuf,
    done: bool,
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        for args in [["connect", "stop"], ["engine", "stop"]] {
            let _ = std::process::Command::new(octet_binary())
                .args(args)
                .env("OCTET_HOME", &self.home)
                .stdin(std::process::Stdio::null())
                .output();
        }
    }
}

impl Server {
    async fn start(name: &str) -> Server {
        let h = Harness::start(name).await;
        let port = common::ports::free_port();
        let tailscale = h.paths.root().parent().unwrap().join("tailscale");
        std::fs::create_dir_all(&tailscale).unwrap();
        let cleanup = Cleanup { home: h.paths.root().to_path_buf(), done: false };
        Server { h, port, tailscale, cleanup }
    }

    fn paths(&self) -> &Paths {
        &self.h.paths
    }

    /// Run `octet` for this home with the stand-in for Tailscale, and
    /// `more` in its environment. What it printed, and whether it worked.
    async fn run_with(&self, args: &[&str], more: &[(&str, &str)]) -> (bool, String) {
        let mut command = std::process::Command::new(octet_binary());
        command
            .args(args)
            .current_dir(&self.h.project)
            .env("OCTET_HOME", self.paths().root())
            .env("OCTET_FAKE_TAILSCALE", &self.tailscale)
            .envs(more.iter().copied())
            .stdin(std::process::Stdio::null());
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

    /// Run a command that must work, and give back what it printed.
    async fn ok(&self, args: &[&str]) -> String {
        let (ok, said) = self.run_with(args, &[]).await;
        assert!(ok, "octet {args:?} failed:\n{said}");
        said
    }

    /// `octet connect setup` on this home's port, with more words.
    async fn setup(&self, more: &[&str]) -> String {
        let port = self.port.to_string();
        let mut args = vec!["connect", "setup", "--port", &port];
        args.extend(more);
        self.ok(&args).await
    }

    /// Every call the stand-in for Tailscale got so far, its words joined.
    fn calls(&self) -> Vec<String> {
        let written = std::fs::read_to_string(self.tailscale.join("calls.jsonl")).unwrap_or_default();
        written
            .lines()
            .map(|line| serde_json::from_str::<Vec<String>>(line).expect("not a list of words").join(" "))
            .collect()
    }

    /// The calls since `before` many, and never one for the public internet.
    fn calls_since(&self, before: usize) -> Vec<String> {
        let calls = self.calls();
        assert!(!calls.iter().any(|call| call.contains("funnel")), "{calls:?}");
        calls[before..].to_vec()
    }

    /// Tell the stand-in what to answer (a file in its folder), or not to.
    fn tailscale_says(&self, file: &str, text: Option<&str>) {
        let file = self.tailscale.join(file);
        match text {
            Some(text) => std::fs::write(file, text).unwrap(),
            None => {
                let _ = std::fs::remove_file(file);
            }
        }
    }

    fn hub(&self) -> files::HubFile {
        files::read_hub(self.paths()).unwrap().expect("Connect is not set up")
    }

    /// The file that would have the system start Connect.
    fn service(&self) -> PathBuf {
        let name =
            if cfg!(target_os = "macos") { "app.octet.connect.plist" } else { "octet-connect.service" };
        self.paths().root().join("autostart").join(name)
    }

    /// The words that pass `https_port` on to this home's Connect.
    fn serve(&self, https_port: u16) -> String {
        format!("serve --bg --https={https_port} http://127.0.0.1:{}", self.port)
    }

    /// Stop what this test started.
    async fn finish(self) {
        let Server { h, mut cleanup, .. } = self;
        let _ = std::process::Command::new(octet_binary())
            .args(["connect", "stop"])
            .env("OCTET_HOME", h.paths.root())
            .stdin(std::process::Stdio::null())
            .output();
        let paths = h.paths.clone();
        h.finish().await;
        gone(&paths).await;
        cleanup.done = true;
    }
}

/// Wait until neither a hub nor a link runs for this home.
async fn gone(paths: &Paths) {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        let link = !common::connect::link_gone(paths);
        if !link && !admin::is_running(paths).await {
            return;
        }
        assert!(tokio::time::Instant::now() < deadline, "the hub or the link is still running");
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

/// The pairing link in what a command printed.
fn link_in(said: &str) -> Invite {
    let link = said
        .split_whitespace()
        .find(|word| word.starts_with("octet://join/"))
        .unwrap_or_else(|| panic!("no pairing link in:\n{said}"));
    Invite::parse(link).unwrap()
}

/// Something else that is already passed on through Tailscale.
fn somebody_elses(https_port: u16) -> String {
    serde_json::json!({
        "TCP": {https_port.to_string(): {"HTTPS": true}},
        "Web": {format!("{NAME}:{https_port}"): {"Handlers": {"/": {"Proxy": "http://127.0.0.1:3000"}}}},
    })
    .to_string()
}

fn keys(paths: &Paths) -> (Option<String>, Option<String>) {
    (secrets::connect_key(paths, "hub"), secrets::connect_key(paths, "device"))
}

fn devices(paths: &Paths) -> Vec<(String, String, String)> {
    let devices = files::read_devices(paths).unwrap();
    devices.into_iter().map(|device| (device.id, device.name, device.public_key)).collect()
}

// ───────────────────────── the tests ─────────────────────────

/// Items 1 to 5 on a computer where Tailscale is ready: the service, the
/// address through Tailscale, running setup again, what is missing for
/// threads, and removing all of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn setup_publishes_connect_through_tailscale_and_remove_takes_it_all_back() {
    let server = Server::start("setup-ready").await;
    let paths = server.paths().clone();

    // Nobody is at a terminal: Tailscale is found, so it is used.
    let said = server.setup(&["--name", "Server"]).await;
    assert!(said.contains("Connect is set up on this computer as Server"), "{said}");
    assert!(said.contains(&format!("Connect is running (port {}).", server.port)), "{said}");
    // On a system that has nothing to start Connect with the computer, setup says so.
    let after_restart =
        "On this system Connect is not started with the computer. After a restart, start it with: octet connect start";
    assert_eq!(
        said.contains(after_restart),
        cfg!(not(any(target_os = "linux", target_os = "macos"))),
        "{said}"
    );
    assert!(
        said.contains(&format!(
            "Tailscale now passes https://{NAME} on to Connect, for your own devices only"
        )),
        "{said}"
    );
    assert!(said.contains(&format!("Your other devices reach Connect at wss://{NAME}.")), "{said}");
    assert_eq!(link_in(&said).address, format!("wss://{NAME}"), "{said}");
    assert_eq!(server.calls_since(0), ["status --json", "serve status --json", &server.serve(443)]);
    let hub = server.hub();
    assert_eq!(hub.address.as_deref(), Some(format!("wss://{NAME}").as_str()));
    assert_eq!(hub.tailscale, Some(TailscaleServe { https_port: 443 }));

    // The service: on Linux and macOS the file that would be registered is written
    // into the test's folder (and nothing is registered); elsewhere there
    // is nothing to register.
    if cfg!(target_os = "linux") {
        let text = std::fs::read_to_string(server.service()).unwrap();
        assert!(text.contains(" __hub\n") && text.contains("\nRestart=always\n"), "{text}");
        assert!(text.contains(&format!("OCTET_HOME={}", paths.root().display())), "{text}");
        assert!(text.ends_with("WantedBy=default.target\n"), "{text}");
    } else if cfg!(target_os = "macos") {
        let text = std::fs::read_to_string(server.service()).unwrap();
        assert!(
            text.contains("<string>app.octet.connect</string>") && text.contains("<string>__hub</string>"),
            "{text}"
        );
        assert!(text.contains(&paths.root().display().to_string()), "{text}");
    } else {
        assert!(!server.service().exists());
    }
    // Under the test's switch the system keeps nothing: Connect runs as a
    // background program of its own, and `stop` and `start` are T2's.
    assert!(admin::is_running(&paths).await);
    assert!(server.ok(&["connect", "stop"]).await.contains("Connect is stopped."));
    assert!(!admin::is_running(&paths).await);
    assert!(server.ok(&["connect", "start"]).await.contains("Connect is running on this computer"));

    // What is still missing for threads: both programs are here (the
    // stand-in), neither has an account.
    for (name, id) in [("Claude Code", "claude"), ("Codex", "codex")] {
        let line = format!(
            "  {name} is installed, but Octet has no account for it yet. Add one with: octet account add {id}"
        );
        assert!(said.contains(&line), "{said}");
    }
    assert!(!said.contains("are ready on this computer"), "{said}");

    // Run again, it changes nothing: same keys, same devices, the same
    // one service file, and Tailscale is only asked, not told.
    let (keys_before, devices_before, hub_before) = (keys(&paths), devices(&paths), server.hub());
    let service_before = std::fs::read_to_string(server.service()).ok();
    let asked = server.calls().len();
    let again = server.setup(&[]).await;
    assert!(again.contains("Connect is already set up on this computer as Server"), "{again}");
    assert!(again.contains("Connect is already running"), "{again}");
    assert!(again.contains("This computer is already part of it as Server."), "{again}");
    assert!(again.contains(&format!("Tailscale already passes https://{NAME} on to Connect")), "{again}");
    assert_eq!(link_in(&again).address, format!("wss://{NAME}"));
    assert_eq!(server.calls_since(asked), ["status --json", "serve status --json"]);
    assert_eq!(keys(&paths), keys_before);
    assert!(keys_before.0.is_some() && keys_before.1.is_some());
    assert_eq!(devices(&paths), devices_before);
    assert_eq!(devices_before.len(), 1, "{devices_before:?}");
    assert_eq!(server.hub(), hub_before);
    assert_eq!(std::fs::read_to_string(server.service()).ok(), service_before);
    if let Ok(folder) = std::fs::read_dir(paths.root().join("autostart")) {
        let names: Vec<String> =
            folder.map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names.iter().filter(|name| name.contains("connect")).count(), 1, "{names:?}");
    }

    // With an account for one, and then for both.
    server.h.account("claude", "main").await;
    let one = server.setup(&[]).await;
    assert!(one.contains("  Claude Code is ready."), "{one}");
    assert!(one.contains("Add one with: octet account add codex"), "{one}");
    server.h.account("codex", "work").await;
    let both = server.setup(&[]).await;
    assert!(
        both.contains("Claude Code and Codex are ready on this computer: threads can run here."),
        "{both}"
    );
    assert!(!both.contains("octet account add"), "{both}");

    // Connect wrote down which device is its own computer; that one is
    // not removed as a device, and `connect remove` below still takes
    // everything away.
    let own = files::read_joined(&paths).unwrap().unwrap();
    assert_eq!(hub_before.own_device.as_deref(), Some(own.device.as_str()));
    let (ok, refused) = server.run_with(&["connect", "devices", "--remove", &own.name], &[]).await;
    assert!(!ok && refused.contains("run there: octet connect remove"), "{refused}");

    // Removing it. Nobody is here to say yes: refused, and nothing changed.
    let asked = server.calls().len();
    let (ok, refused) = server.run_with(&["connect", "remove"], &[]).await;
    assert!(!ok && refused.contains("octet connect remove --yes"), "{refused}");
    assert!(refused.contains("What Octet switched on in Tailscale (port 443) is switched off."), "{refused}");
    assert_eq!(server.calls_since(asked), Vec::<String>::new());
    assert_eq!((server.hub(), keys(&paths), devices(&paths)), (hub_before, keys_before, devices_before));
    assert!(files::read_joined(&paths).unwrap().is_some());
    assert!(admin::is_running(&paths).await);
    assert_eq!(std::fs::read_to_string(server.service()).ok(), service_before);

    // Said yes: everything of Connect is gone, and Tailscale was told to
    // switch off exactly the port that was written down. (Also what it
    // held of the shared settings, and what this computer's link had
    // agreed on with it.)
    std::fs::create_dir_all(paths.connect_shared_dir().join("kept")).unwrap();
    std::fs::write(paths.connect_shared_dir().join("kept").join("k1.json"), "{}").unwrap();
    std::fs::write(paths.connect_shared_file(), "{}").unwrap();
    let removed = server.ok(&["connect", "remove", "--yes"]).await;
    assert_eq!(server.calls_since(asked), ["serve status --json", "serve --https=443 off"]);
    assert!(removed.contains("Tailscale no longer passes port 443 on to Connect."), "{removed}");
    assert!(removed.contains("Connect has been removed from this computer. Your threads stay"), "{removed}");
    assert!(removed.contains("`stay-on` was left as it is"), "{removed}");
    assert!(removed.contains("Every device then has to join again."), "{removed}");
    assert!(!admin::is_running(&paths).await, "Connect is still running");
    assert!(!server.service().exists(), "the service's file is still there");
    for file in ["hub.json", "devices.json", "joined.json", "link.json", "link.lock"] {
        assert!(!paths.connect_dir().join(file).exists(), "{file} is still there");
    }
    assert!(!paths.connect_dir().exists(), "the folder of Connect is still there");
    assert_eq!(keys(&paths), (None, None));
    assert!(link::read_status(&paths).is_none());
    let status = server.ok(&["connect", "status"]).await;
    assert!(status.contains("Connect is not set up on this computer"), "{status}");
    // The threads' side is as it was: Octet still stays on.
    assert!(server.h.client.settings().await.unwrap().stay_on);
    // Removing what is not there says so.
    let nothing = server.ok(&["connect", "remove", "--yes"]).await;
    assert!(nothing.contains("Connect is not set up on this computer."), "{nothing}");
    assert_eq!(server.calls_since(asked).len(), 2);

    server.finish().await;
}

/// Item 2, where Tailscale is not ready: not connected, HTTPS off, the
/// port taken by something else, and another port chosen.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn setup_says_what_tailscale_still_needs_and_never_replaces_what_is_served() {
    let server = Server::start("setup-not-ready").await;
    let status = |state: &str, certificates: &[&str]| {
        serde_json::json!({
            "BackendState": state,
            "Self": {"DNSName": format!("{NAME}.")},
            "CertDomains": certificates,
        })
        .to_string()
    };

    // Installed but not connected.
    server.tailscale_says("status.json", Some(&status("Stopped", &[])));
    let said = server.setup(&["--name", "Server"]).await;
    assert!(said.contains("Tailscale is installed on this computer but not connected."), "{said}");
    assert!(said.contains("sudo tailscale up") && said.contains("octet connect setup"), "{said}");
    assert!(!said.contains("octet://join/") && !said.contains("reach Connect at"), "{said}");
    assert_eq!(server.calls_since(0), ["status --json"]);
    assert_eq!((server.hub().address, server.hub().tailscale), (None, None));
    // Connect itself is set up and running all the same.
    assert!(admin::is_running(server.paths()).await);

    // Connected, but HTTPS is not switched on for the account.
    server.tailscale_says("status.json", Some(&status("Running", &[])));
    let asked = server.calls().len();
    let said = server.setup(&[]).await;
    assert!(said.contains("HTTPS is not switched on for your Tailscale account."), "{said}");
    assert!(said.contains("MagicDNS") && said.contains("HTTPS Certificates"), "{said}");
    assert!(said.contains("https://login.tailscale.com/admin/dns"), "{said}");
    assert!(!said.contains("octet://join/"), "{said}");
    assert_eq!(server.calls_since(asked), ["status --json"]);
    assert_eq!(server.hub().address, None);

    // Ready, but the port is passed on to something else already: it is
    // left alone, and nothing is run.
    server.tailscale_says("status.json", None);
    server.tailscale_says("serve.json", Some(&somebody_elses(443)));
    let asked = server.calls().len();
    let said = server.setup(&[]).await;
    assert!(
        said.contains("Port 443 of this computer is already in use through Tailscale by something else"),
        "{said}"
    );
    assert!(said.contains("octet connect setup --https-port 8443"), "{said}");
    assert!(!said.contains("octet://join/"), "{said}");
    assert_eq!(server.calls_since(asked), ["status --json", "serve status --json"]);
    assert_eq!((server.hub().address, server.hub().tailscale), (None, None));

    // Another port.
    let asked = server.calls().len();
    let said = server.setup(&["--https-port", "8443"]).await;
    let address = format!("wss://{NAME}:8443");
    assert!(said.contains(&format!("Tailscale now passes https://{NAME}:8443 on to Connect")), "{said}");
    assert!(said.contains(&format!("Your other devices reach Connect at {address}.")), "{said}");
    assert_eq!(link_in(&said).address, address);
    assert_eq!(server.calls_since(asked), ["status --json", "serve status --json", &server.serve(8443)]);
    assert_eq!(server.hub().address.as_deref(), Some(address.as_str()));
    assert_eq!(server.hub().tailscale, Some(TailscaleServe { https_port: 8443 }));
    // Run again without the port, it keeps the one it has.
    let asked = server.calls().len();
    let said = server.setup(&[]).await;
    assert!(said.contains(&format!("Tailscale already passes https://{NAME}:8443 on to Connect")), "{said}");
    assert_eq!(server.calls_since(asked), ["status --json", "serve status --json"]);

    // Removed: exactly that port is switched off, the other one stays.
    let asked = server.calls().len();
    server.ok(&["connect", "remove", "--yes"]).await;
    assert_eq!(server.calls_since(asked), ["serve status --json", "serve --https=8443 off"]);
    let left: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(server.tailscale.join("serve.json")).unwrap()).unwrap();
    assert_eq!(left["Web"][format!("{NAME}:443")]["Handlers"]["/"]["Proxy"], "http://127.0.0.1:3000");
    assert!(left["Web"].get(format!("{NAME}:8443")).is_none(), "{left}");

    server.finish().await;
}

/// Item 2, the rest: `serve` failing, never ending, Tailscale not found,
/// `--no-tailscale`, an address given by hand. And `remove` where setup
/// switched nothing on in Tailscale.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn setup_shows_what_tailscale_said_and_leaves_it_alone_when_told_to() {
    let server = Server::start("setup-refused").await;
    let port = server.port.to_string();

    // `serve` fails: its own words are shown, and what to do about
    // permission.
    let denied = "Access denied: serve config denied\n\nUse 'sudo tailscale serve --bg --https=443'\n";
    server.tailscale_says("serve-fails", Some(denied));
    let said = server.setup(&["--name", "Server"]).await;
    assert!(said.contains("Tailscale would not pass port 443 on to Connect. It said:"), "{said}");
    assert!(said.contains("    Access denied: serve config denied\n"), "{said}");
    assert!(said.contains("    Use 'sudo tailscale serve --bg --https=443'\n"), "{said}");
    assert!(said.contains("If it speaks of permission, run this once:"), "{said}");
    assert!(said.contains("  sudo tailscale set --operator=$USER\n"), "{said}");
    assert!(!said.contains("octet://join/"), "{said}");
    assert_eq!(server.calls_since(0), ["status --json", "serve status --json", &server.serve(443)]);
    assert_eq!((server.hub().address, server.hub().tailscale), (None, None));

    // `serve` names a page and waits for it to be visited: Octet stops
    // waiting and shows what it said.
    server.tailscale_says("serve-fails", None);
    let waiting = "Serve is not enabled on your tailnet.\nTo enable, visit:\n\n  https://login.tailscale.com/f/serve?node=abc\n";
    server.tailscale_says("serve-hangs", Some(waiting));
    let setup = ["connect", "setup", "--port", &port];
    let (ok, said) = server.run_with(&setup, &[("OCTET_TAILSCALE_WAIT_SECS", "2")]).await;
    assert!(ok, "{said}");
    assert!(said.contains("Tailscale did not finish, so Octet stopped waiting after 2 seconds."), "{said}");
    assert!(said.contains("https://login.tailscale.com/f/serve?node=abc"), "{said}");
    assert!(said.contains("If it names a page, open that page and follow it."), "{said}");
    assert_eq!((server.hub().address, server.hub().tailscale), (None, None));
    server.tailscale_says("serve-hangs", None);

    // From here on the stand-in is never called.
    let asked = server.calls().len();

    // Tailscale is not on this computer. (A program a test names and that
    // is not there is not looked for anywhere else.)
    let nowhere = server.tailscale.join("no-such-program");
    let (ok, said) = server.run_with(&setup, &[("OCTET_TAILSCALE_BIN", nowhere.to_str().unwrap())]).await;
    assert!(ok, "{said}");
    assert!(said.contains("Tailscale was not found on this computer."), "{said}");
    assert!(said.contains("octet connect setup --address wss://"), "{said}");
    assert!(!said.contains("octet://join/"), "{said}");

    // Told to leave Tailscale alone.
    let said = server.setup(&["--no-tailscale"]).await;
    assert!(said.contains("Your other devices need an address to reach this computer."), "{said}");
    assert!(!said.contains("Tailscale"), "{said}");

    // An address given by hand, and setup run again after it.
    let address = format!("ws://127.0.0.1:{port}");
    let said = server.setup(&["--address", &address]).await;
    assert!(said.contains(&format!("Your other devices reach Connect at {address}.")), "{said}");
    assert_eq!(link_in(&said).address, address);
    let said = server.setup(&[]).await;
    assert!(said.contains(&format!("Your other devices reach Connect at {address}.")), "{said}");
    assert_eq!((server.hub().address, server.hub().tailscale), (Some(address), None));
    // The two ways cannot be asked for together.
    let (ok, said) = server.run_with(&["connect", "setup", "--tailscale", "--no-tailscale"], &[]).await;
    assert!(!ok, "{said}");

    // Removing it: setup switched nothing on in Tailscale, so Tailscale
    // is not asked anything.
    let removed = server.ok(&["connect", "remove", "--yes"]).await;
    assert!(!removed.contains("Tailscale"), "{removed}");
    assert!(!server.paths().connect_dir().exists());
    assert_eq!(server.calls_since(asked), Vec::<String>::new());

    server.finish().await;
}

/// An address given by hand faces the internet unless it is on this
/// computer or Tailscale's own: a public one always lets in, and says why;
/// another address afterwards clears it (letting in stays on).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_address_given_by_hand_is_public_unless_it_is_here_or_on_tailscale() {
    let server = Server::start("setup-public").await;
    const PUBLIC: &str = "Its address is public, so new devices always have to be let in.";
    const WHY: &str =
        "Octet cannot tell who can reach octet.example.com, so it treats it as public. An address \
                       through Tailscale, or on this computer, would not be.";
    const LET_IN: &str = "New devices have to be let in after their pairing link.";

    // Somebody's own name (a reverse proxy, a port on the router): public.
    let said = server.setup(&["--name", "Server", "--address", "wss://octet.example.com"]).await;
    assert!(said.contains("Your other devices reach Connect at wss://octet.example.com."), "{said}");
    assert!(said.contains(&format!("{PUBLIC}\n{WHY}\n")), "{said}");
    let hub = server.hub();
    assert!(hub.public && hub.approval, "{hub:?}");
    let status = server.ok(&["connect", "status"]).await;
    assert!(status.contains(PUBLIC), "{status}");
    let (ok, refused) = server.run_with(&["connect", "approval", "off"], &[]).await;
    assert!(!ok, "{refused}");
    assert!(
        refused.contains("Connect is on a public address, so new devices always have to be let in."),
        "{refused}"
    );
    assert!(server.hub().approval);
    // Set up by an Octet that did not tell public addresses apart: setup
    // run again (keeping the address) holds it to the rule.
    server.ok(&["connect", "stop"]).await;
    let old = files::HubFile { public: false, approval: false, ..server.hub() };
    files::write_hub(server.paths(), &old).unwrap();
    let said = server.setup(&[]).await;
    assert!(said.contains(&format!("{PUBLIC}\n{WHY}\n")), "{said}");
    let hub = server.hub();
    assert!(hub.public && hub.approval, "{hub:?}");

    // This computer: not public any more; letting in stays on.
    let here = format!("ws://127.0.0.1:{}", server.port);
    let said = server.setup(&["--address", &here]).await;
    assert!(said.contains(LET_IN), "{said}");
    assert!(!said.contains(PUBLIC) && !said.contains("Octet cannot tell"), "{said}");
    let hub = server.hub();
    assert!(!hub.public && hub.approval, "{hub:?}");
    let status = server.ok(&["connect", "status"]).await;
    assert!(status.contains(LET_IN) && !status.contains(PUBLIC), "{status}");

    // Public again, then Tailscale's own name: not public.
    server.setup(&["--address", "wss://octet.example.com"]).await;
    assert!(server.hub().public);
    let tailnet = format!("wss://{NAME}:8443");
    let said = server.setup(&["--address", &tailnet]).await;
    assert!(said.contains(&format!("Your other devices reach Connect at {tailnet}.")), "{said}");
    assert!(said.contains(LET_IN) && !said.contains("Octet cannot tell"), "{said}");
    let hub = server.hub();
    assert!(!hub.public && hub.approval, "{hub:?}");
    // …and now letting in can be switched off.
    server.ok(&["connect", "approval", "off"]).await;
    let status = server.ok(&["connect", "status"]).await;
    assert!(status.contains("New devices are in as soon as they use their pairing link."), "{status}");
    // The stand-in for Tailscale was never asked: these were all by hand.
    assert_eq!(server.calls(), Vec::<String>::new());

    server.finish().await;
}

/// The two questions of `setup`, asked of somebody at a terminal: the
/// name (Enter takes the computer's own; here one is typed), and how the
/// devices reach this computer.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn at_a_terminal_setup_asks_for_the_name_and_about_tailscale() {
    let server = Server::start("setup-asks").await;
    let port = server.port.to_string();
    let tailscale = server.tailscale.clone();
    let mut terminal = Terminal::open_with(&server.h, |command| {
        command.args(["connect", "setup", "--port", &port]);
        command.env("OCTET_FAKE_TAILSCALE", &tailscale);
    });
    terminal.see("What should this computer be called on your devices? [");
    terminal.press("Den");
    terminal.press(ENTER);
    terminal.see_all(&[
        "Type 1, 2 or 3, then Enter [2]:",
        "1) A name on your own domain (through Cloudflare",
        "2) Through Tailscale (found on this computer)",
        "3) Later",
        "I will set it up myself",
    ]);
    terminal.press("3");
    terminal.press(ENTER);
    terminal.see("Connect is set up on this computer as Den");
    terminal.see("Your other devices need an address to reach this computer.");
    assert_eq!(terminal.closed(), 0);
    assert_eq!(server.hub().name, "Den");
    assert_eq!(server.calls_since(0), Vec::<String>::new());

    // Asked again there is a name already, so only the second question
    // comes; Enter takes Tailscale. (Tall enough for the first pairing
    // link's QR code under everything else.)
    let mut terminal = Terminal::open_sized(&server.h, 100, 120, |command| {
        command.args(["connect", "setup", "--port", &port]);
        command.env("OCTET_FAKE_TAILSCALE", &tailscale);
    });
    let screen = terminal.see_all(&["How should your devices reach this computer?"]);
    assert!(!screen.contains("What should this computer be called"), "{screen}");
    terminal.press(ENTER);
    terminal.see("Tailscale now passes");
    assert_eq!(terminal.closed(), 0);
    assert_eq!(server.hub().address.as_deref(), Some(format!("wss://{NAME}").as_str()));
    assert_eq!(server.calls_since(0), ["status --json", "serve status --json", &server.serve(443)]);

    server.finish().await;
}

/// What a terminal cell holds of the QR code: the upper half block, its
/// colour the upper square and its background the lower one, both black or
/// white (the 256-colour black and white, or the same as red, green and
/// blue, as the virtual terminal may pass them on). `None`: not a part of
/// the code.
fn halves(cell: &(String, vt100::Color, vt100::Color)) -> Option<(bool, bool)> {
    let dark = |colour: vt100::Color| match colour {
        vt100::Color::Idx(16) | vt100::Color::Rgb(0, 0, 0) => Some(true),
        vt100::Color::Idx(231) | vt100::Color::Rgb(255, 255, 255) => Some(false),
        other => panic!("a colour of the code that is not black or white: {other:?}"),
    };
    (cell.0 == "\u{2580}").then(|| (dark(cell.1).unwrap(), dark(cell.2).unwrap()))
}

/// The squares a terminal shows, border and all, as rows from the top.
fn drawn_code(terminal: &Terminal) -> Vec<Vec<bool>> {
    let mut rows = Vec::new();
    for line in terminal.cells() {
        let cells: Vec<(bool, bool)> = line.iter().filter_map(halves).collect();
        if cells.is_empty() {
            continue;
        }
        rows.push(cells.iter().map(|(upper, _)| *upper).collect());
        rows.push(cells.iter().map(|(_, lower)| *lower).collect::<Vec<bool>>());
    }
    rows
}

/// A pairing link at a terminal comes with its QR code under it (setup's
/// first one too); for a pipe nothing changes, and `--no-qr` leaves it out.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn at_a_terminal_a_pairing_link_comes_with_its_qr_code() {
    let server = Server::start("setup-qr").await;
    let address = format!("ws://127.0.0.1:{}", server.port);
    const POINT: &str = "Or point Octet on your phone at this code:";

    // To a pipe: exactly what was printed before there was a code.
    let set_up = server.setup(&["--name", "Den", "--address", &address]).await;
    assert!(!set_up.contains('\x1b') && !set_up.contains(POINT), "{set_up}");
    for args in [&["connect", "pair"][..], &["connect", "pair", "--no-qr"]] {
        let paired = server.ok(args).await;
        let link = link_in(&paired).link();
        assert_eq!(
            paired,
            format!("{link}\n\nOn the new device: octet connect join <this link>\nIt works once, for 5 minutes.\n")
        );
    }

    // At a terminal: the line, then the code, which is the link's.
    let mut terminal = Terminal::open_sized(&server.h, 100, 120, |command| {
        command.args(["connect", "pair", "--look"]);
    });
    assert_eq!(terminal.closed(), 0);
    let screen =
        terminal.see_all(&["It works once, for 5 minutes.", "That device will only be able to look"]);
    let link = link_in(&screen).link();
    let lines: Vec<&str> = screen.lines().map(str::trim_end).collect();
    let point = lines.iter().position(|line| *line == POINT).unwrap_or_else(|| panic!("{screen}"));
    assert_eq!(lines[point - 1], "On the new device: octet connect join <this link>");
    assert!(lines[point + 1].starts_with('\u{2580}'), "the code comes right under it:\n{screen}");
    let squares = octet_connect::qr::squares(&link).unwrap();
    let size = squares.len();
    let quiet = octet_connect::qr::QUIET;
    let drawn = drawn_code(&terminal);
    // (The lower half of the last line is border too, when the rows are odd.)
    assert_eq!(drawn.len(), (size + 2 * quiet).div_ceil(2) * 2);
    for (row, line) in drawn.iter().enumerate() {
        assert_eq!(line.len(), size + 2 * quiet, "one square per column, with the border");
        for (column, dark) in line.iter().enumerate() {
            let inside = (quiet..quiet + size).contains(&row) && (quiet..quiet + size).contains(&column);
            let wanted = inside && squares[row - quiet][column - quiet];
            assert_eq!(*dark, wanted, "the square at {row},{column}");
        }
    }

    // `--no-qr` at a terminal: the link and the words, no code.
    let mut terminal = Terminal::open_sized(&server.h, 100, 120, |command| {
        command.args(["connect", "pair", "--no-qr"]);
    });
    assert_eq!(terminal.closed(), 0);
    let screen = terminal.see_all(&["It works once, for 5 minutes."]);
    assert!(!screen.contains(POINT) && !screen.contains('\u{2580}'), "{screen}");
    link_in(&screen);

    // Setup at a terminal: its first link comes with the code too.
    let port = server.port.to_string();
    let mut terminal = Terminal::open_sized(&server.h, 100, 120, |command| {
        command.args(["connect", "setup", "--port", &port, "--address", &address]);
    });
    assert_eq!(terminal.closed(), 0);
    let screen = terminal.see_all(&["For another device: octet connect pair", POINT]);
    let link = link_in(&screen).link();
    assert_eq!(
        drawn_code(&terminal).len(),
        (octet_connect::qr::squares(&link).unwrap().len() + 2 * quiet).div_ceil(2) * 2
    );

    server.finish().await;
}

/// Item 6: `octet uninstall` in a test home stops Connect, takes its
/// service along and switches off what setup switched on in Tailscale.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn uninstalling_octet_takes_connect_along() {
    let server = Server::start("setup-uninstall").await;
    let paths = server.paths().clone();
    server.setup(&["--name", "Server"]).await;
    assert!(admin::is_running(&paths).await);
    assert_eq!(server.service().exists(), cfg!(any(target_os = "linux", target_os = "macos")));
    let asked = server.calls().len();

    let said = server.ok(&["uninstall", "--yes"]).await;
    assert!(
        said.contains(
            "Octet Connect is stopped on this computer and no longer started with it; what Octet switched on \
             in Tailscale (port 443) is switched off."
        ),
        "{said}"
    );
    assert!(said.contains("Octet has been removed."), "{said}");
    assert!(!admin::is_running(&paths).await, "Connect is still running");
    assert_eq!(server.calls_since(asked), ["serve status --json", "serve --https=443 off"]);
    // (On Windows what was in use goes a moment later.)
    let deadline = std::time::Instant::now() + PATIENCE;
    while server.service().exists() || paths.root().join("autostart").exists() {
        assert!(std::time::Instant::now() < deadline, "the service's file is still there");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // What the person made stays: who may come in, and the address. That
    // Tailscale passes anything on is no longer written down.
    assert_eq!(devices(&paths).len(), 1);
    assert_eq!(server.hub().tailscale, None);
    assert_eq!(server.hub().address.as_deref(), Some(format!("wss://{NAME}").as_str()));

    // With everything, Connect's files and keys go too.
    let said = server.ok(&["uninstall", "--yes", "--everything"]).await;
    assert!(said.contains("Its list of devices and its keys are deleted"), "{said}");
    let deadline = std::time::Instant::now() + PATIENCE;
    while paths.connect_dir().exists() || paths.root().join("keys").exists() {
        assert!(std::time::Instant::now() < deadline, "Connect's files are still there");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(!said.contains("Tailscale"), "{said}");
    assert_eq!(server.calls_since(asked).len(), 2);

    let Server { mut cleanup, .. } = server;
    gone(&paths).await;
    assert!(octet_engine::connect_existing(&paths).await.unwrap().is_none(), "the engine is still running");
    cleanup.done = true;
}

/// Beside the vendors' programs, setup says whether projects can be
/// fetched here: git, and the GitHub CLI when it is installed (both
/// stand-ins: a git that is not there, and the fake agent as `gh`).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn setup_says_whether_git_and_the_github_cli_are_ready() {
    let server = Server::start("setup-git").await;
    server.tailscale_says("status.json", Some(r#"{"BackendState": "Stopped"}"#));
    let port = server.port.to_string();
    let args = ["connect", "setup", "--port", &port, "--name", "Server"];

    // git is there; the GitHub CLI is not (as for every test).
    let (ok, said) = server.run_with(&args, &[]).await;
    assert!(ok, "{said}");
    assert!(said.contains("git is ready to fetch projects onto this computer (git version "), "{said}");
    assert!(!said.contains("GitHub CLI"), "{said}");

    // The GitHub CLI is there and nobody is signed in to it.
    let gh = server.h.scratch().join("gh");
    std::fs::create_dir_all(&gh).unwrap();
    let agent = fake_agent();
    let stand_in = [("OCTET_GH_BIN", agent.to_str().unwrap()), ("OCTET_FAKE_GH", gh.to_str().unwrap())];
    let (ok, said) = server.run_with(&args, &stand_in).await;
    assert!(ok, "{said}");
    assert!(
        said.contains(
            "The GitHub CLI is not signed in, so private GitHub projects cannot be fetched yet. Sign this \
             computer in once with: gh auth login"
        ),
        "{said}"
    );
    assert_eq!(std::fs::read_to_string(gh.join("calls.txt")).unwrap().trim(), "auth status");
    // Signed in.
    std::fs::write(gh.join("signed-in"), "").unwrap();
    let (ok, said) = server.run_with(&args, &stand_in).await;
    assert!(ok, "{said}");
    assert!(said.contains("The GitHub CLI is signed in to GitHub."), "{said}");

    // No git: said, with how to install it.
    let no_git = server.h.scratch().join("no-git-here");
    let (ok, said) = server.run_with(&args, &[("OCTET_GIT_BIN", no_git.to_str().unwrap())]).await;
    assert!(ok, "{said}");
    assert!(
        said.contains("git is not installed, so no project can be fetched onto this computer."),
        "{said}"
    );
    assert!(said.contains("Install it with: "), "{said}");

    server.finish().await;
}

/// Where the stand-in is given no folder, it is not Tailscale's program
/// at all: a test that forgets the folder gets a sentence, never the real
/// program of this computer.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_test_can_never_reach_the_real_tailscale() {
    setup(&[]);
    let named = std::env::var_os("OCTET_TAILSCALE_BIN").map(PathBuf::from);
    assert_eq!(named.as_deref(), Some(fake_agent().as_path()));
    // Asked without a folder, the stand-in refuses.
    let output = std::process::Command::new(fake_agent())
        .args(["status", "--json"])
        .env_remove("OCTET_FAKE_TAILSCALE")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(Path::new(&fake_agent()).is_file());
    // Asked for the public internet, it refuses too, and writes it down.
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("tailscale-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let output = std::process::Command::new(fake_agent())
        .args(["funnel", "443"])
        .env("OCTET_FAKE_TAILSCALE", &folder)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success());
    let calls = std::fs::read_to_string(folder.join("calls.jsonl")).unwrap();
    assert_eq!(calls.trim(), r#"["funnel","443"]"#);
}
