//! Shared scaffolding for the end-to-end tests.
//!
//! Each test gets a private Octet home, the real `octet` binary as engine and
//! runners, and the scripted fake agent standing in for the vendor CLIs (and,
//! as a small server on this computer, for the services reached with an API
//! key). No account, network or subscription is involved.

#![allow(dead_code)]

pub mod browser;
pub mod connect;
pub mod http;
pub mod ports;
pub mod process;
pub mod ssh;
pub mod terminal;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Once;
use std::time::Duration;

use octet_core::event::{Event, EventKind, StopReason};
use octet_core::model::{Account, AccountKind, ThreadStatus};
use octet_core::paths::Paths;
use octet_core::proto::{Notification, ThreadSnapshot};
use octet_engine::{Client, NewAccount, Notifications};

/// How long anything may take before a test gives up.
pub const PATIENCE: Duration = Duration::from_secs(60);

/// The key of the fake API accounts. It reaches Octet through the
/// environment, never through a key store.
pub const API_KEY: &str = "sk-octet-test-key-0123456789";
/// The key of the one fake API account that never runs out of credit.
pub const FUNDED_API_KEY: &str = "sk-octet-test-key-0123456789-funded";
/// The names a fake API account can have (its id is `acct-<name>`), each
/// with the key it gets.
pub const API_ACCOUNTS: [(&str, &str); 3] =
    [("api-a", API_KEY), ("api-b", API_KEY), ("api-funded", FUNDED_API_KEY)];

static SETUP: Once = Once::new();
static COUNTER: AtomicU32 = AtomicU32::new(0);

pub fn octet_binary() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_octet"))
}

/// The fake agent lives in another package, so cargo does not build it for
/// these tests by itself.
pub fn fake_agent() -> PathBuf {
    let name = if cfg!(windows) { "octet-fake-agent.exe" } else { "octet-fake-agent" };
    let path = octet_binary().with_file_name(name);
    if !path.is_file() {
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut build = std::process::Command::new(cargo);
        build.args(["build", "-p", "fake-agent"]).current_dir(workspace);
        if path.parent().and_then(Path::file_name).is_some_and(|dir| dir == "release") {
            build.arg("--release");
        }
        let status = build.status().expect("could not run cargo to build the fake agent");
        assert!(status.success() && path.is_file(), "building the fake agent failed");
    }
    path
}

/// Point every Octet process started from this test binary at the freshly
/// built `octet` and at the fake agent. `extra` adds settings for one file.
pub fn setup(extra: &[(&str, &str)]) {
    SETUP.call_once(|| {
        let agent = fake_agent();
        std::env::set_var("OCTET_BIN", octet_binary());
        std::env::set_var("OCTET_CLAUDE_BIN", &agent);
        std::env::set_var("OCTET_CODEX_BIN", &agent);
        std::env::set_var("OCTET_AGY_BIN", &agent);
        std::env::set_var("OCTET_PI_BIN", &agent);
        // The programs behind the ACP adapter.
        for spec in octet_backend::provider::ACP_PROVIDERS {
            std::env::set_var(spec.bin_env, &agent);
        }
        std::env::remove_var("OCTET_FAKE_ACP");
        std::env::remove_var("OCTET_FAKE_ACP_HOME");
        std::env::remove_var("KIMI_CODE_HOME");
        let run_id = octet_core::new_id();
        // Alerts are written down rather than shown on the desktop.
        let alerts = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("alerts-{run_id}.jsonl"));
        std::env::set_var("OCTET_NOTIFY_FILE", alerts);
        // Anything a failed test leaves behind goes away by itself.
        std::env::set_var("OCTET_ENGINE_IDLE_SECS", "30");
        std::env::set_var("OCTET_RUNNER_IDLE_SECS", "30");
        std::env::set_var("OCTET_TERMINAL_ORPHAN_SECS", "20");
        std::env::remove_var("OCTET_VERSION_OVERRIDE");
        // A Connect looks for a newer phone app on GitHub by itself. In the
        // tests GitHub is nowhere (port 9 of this computer answers nobody),
        // unless a test starts a stand-in and says where it is.
        std::env::set_var("OCTET_UPDATE_API", "http://127.0.0.1:9");
        // So is GitHub's API for the GitHub accounts, unless a test starts
        // a stand-in (`github`). The time between two fetches is the real one.
        std::env::set_var("OCTET_GITHUB_API", "http://127.0.0.1:9");
        std::env::remove_var("OCTET_FETCH_EVERY_SECS");
        std::env::remove_var("OCTET_UPDATE_REPO");
        std::env::remove_var("OCTET_UPDATE_TOKEN");
        // Octet reads the user's own prompts from `~/.codex/prompts`. The
        // tests have a home folder of their own, never the real one.
        let user_home = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("user-home-{run_id}"));
        std::env::set_var("OCTET_USER_HOME", user_home);
        // The test projects live inside this repository's build folder. git
        // must not take them for a part of this repository: a thread that
        // gets its own copy would otherwise copy Octet itself.
        std::env::set_var("GIT_CEILING_DIRECTORIES", env!("CARGO_TARGET_TMPDIR"));
        // Keys of API accounts: given in the environment, and anything
        // Octet stores goes into the scratch home, never the real key store.
        std::env::set_var("OCTET_SECRET_STORE", "file");
        // "Start with the computer" is written into the scratch home as a
        // file, never registered with the system.
        std::env::set_var("OCTET_AUTOSTART_DRY", "1");
        // Computer Use always runs against the deterministic in-memory
        // FakeDriver in tests, never the real desktop UI Automation / CGEvent
        // / xdotool APIs.
        std::env::set_var("OCTET_COMPUTER_DRIVER", "fake");
        // Tailscale's program is the stand-in, always: no test may reach
        // the real one. (It only answers a test that gives it a folder,
        // `OCTET_FAKE_TAILSCALE`; see the stand-in's `tailscale`.)
        std::env::set_var("OCTET_TAILSCALE_BIN", &agent);
        std::env::remove_var("OCTET_FAKE_TAILSCALE");
        std::env::remove_var("OCTET_TAILSCALE_WAIT_SECS");
        // Nor Cloudflare's `cloudflared`: it is the stand-in (which refuses
        // to do anything without a folder, `OCTET_FAKE_CLOUDFLARED`), and
        // its download is from nowhere unless a test starts a server.
        std::env::set_var("OCTET_CLOUDFLARED_BIN", &agent);
        std::env::set_var("OCTET_CLOUDFLARED_DOWNLOAD_URL", "http://127.0.0.1:9/cloudflared");
        std::env::set_var("OCTET_CLOUDFLARED_DOWNLOAD_HOP", "http://127.0.0.1:9/");
        for name in [
            "OCTET_FAKE_CLOUDFLARED",
            "OCTET_CLOUDFLARE_EDGE",
            "OCTET_CLOUDFLARED_DOWNLOAD_SHA256",
            "OCTET_CLOUDFLARED_DOWNLOAD_SIZE",
            "OCTET_CLOUDFLARE_LOGIN_SECS",
            "OCTET_CLOUDFLARE_CONNECT_SECS",
            "OCTET_CLOUDFLARE_CHECK_SECS",
        ] {
            std::env::remove_var(name);
        }
        // Nor the real GitHub CLI: as far as the tests go it is not
        // installed, unless one starts the stand-in (`OCTET_FAKE_GH`).
        std::env::set_var("OCTET_GH_BIN", Path::new(env!("CARGO_TARGET_TMPDIR")).join("no-gh-here"));
        std::env::remove_var("OCTET_FAKE_GH");
        std::env::remove_var("OCTET_GIT_BIN");
        std::env::remove_var("OCTET_SETUP_LIMIT_SECS");
        for (name, key) in API_ACCOUNTS {
            std::env::set_var(format!("OCTET_API_KEY_ACCT_{}", name.to_uppercase().replace('-', "_")), key);
        }
        // Chats of the vendors' own programs are looked for in folders of
        // the tests' own, never in the real `~/.claude` and `~/.codex`.
        let (claude, codex) = import_dirs();
        for (variable, dir) in [("OCTET_IMPORT_CLAUDE_DIR", claude), ("OCTET_IMPORT_CODEX_DIR", codex)] {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::env::set_var(variable, dir);
        }
        // Waiting for a lost connection to come back tries the service's
        // host; in the tests it is nowhere (port 9 of this computer answers
        // nobody), unless a test says where to try.
        std::env::set_var("OCTET_REACH_ADDRESS", "127.0.0.1:9");
        std::env::remove_var("OCTET_WAIT_UNIT_MS");
        std::env::remove_var("OCTET_API_RETRY_MS");
        // Two Codex accounts of a test stay apart, as they always were,
        // unless the test is about their sharing (`codex_shared`).
        std::env::set_var("OCTET_CODEX_JOINS", "off");
        std::env::remove_var("OCTET_CODEX_JOIN_STOP");
        // The makers' pages that say the newest version of their programs
        // are nowhere (port 9 of this computer answers nobody), and so are
        // the package managers that update them, unless a test starts
        // stand-ins (`provider_updates`).
        for name in ["OCTET_CLAUDE_RELEASES_URL", "OCTET_CODEX_RELEASES_URL"] {
            std::env::set_var(name, "http://127.0.0.1:9/{channel}");
        }
        std::env::set_var("OCTET_NPM_REGISTRY_URL", "http://127.0.0.1:9");
        for name in ["OCTET_NPM_BIN", "OCTET_WINGET_BIN", "OCTET_BREW_BIN"] {
            std::env::set_var(name, Path::new(env!("CARGO_TARGET_TMPDIR")).join("no-package-manager-here"));
        }
        for (key, value) in extra {
            std::env::set_var(key, value);
        }
    });
}

/// The folders standing in for `~/.claude` and `~/.codex`: empty unless a
/// test puts chats there. One pair per test program.
pub fn import_dirs() -> (PathBuf, PathBuf) {
    let folder =
        |name: &str| Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
    (folder("import-claude"), folder("import-codex"))
}

pub struct Harness {
    pub paths: Paths,
    pub client: Client,
    pub project: PathBuf,
    notifications: Notifications,
    /// Events received for threads nobody has asked about yet.
    backlog: Vec<(String, Event)>,
    /// The newest stored event seen per thread. An event that lands while a
    /// thread is being subscribed to arrives twice (in the history and
    /// live); like every window, the tests drop the second copy by number.
    seen: std::collections::HashMap<String, u64>,
    /// Alerts the engine raised so far: (thread, title, text).
    pub alerts: Vec<(Option<String>, String, String)>,
    /// What vendors' programs said to a person signing in: (sign-in, text).
    pub said: Vec<(String, String)>,
}

impl Harness {
    pub async fn start(name: &str) -> Self {
        Self::start_with(name, &[]).await
    }

    pub async fn start_with(name: &str, extra: &[(&str, &str)]) -> Self {
        setup(extra);
        let unique = format!("{name}-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed));
        Self::start_in(Path::new(env!("CARGO_TARGET_TMPDIR")).join(unique)).await
    }

    /// A harness whose folder has the same name on every run (`name` must
    /// differ between tests that may run at once). For the tests with a real
    /// browser: Edge on Windows keeps a value in the computer's registry for
    /// every profile folder it has opened, named by the folder's path, so
    /// folders named afresh on every run would add to it on every run.
    pub async fn start_kept(name: &str, extra: &[(&str, &str)]) -> Self {
        setup(extra);
        let root = browser::kept_folder(name);
        // What an earlier run of this test left running is not this one's
        // (and its browser would hold the profile folder).
        browser::stop_leftovers(&root, true);
        Self::start_in(root).await
    }

    async fn start_in(root: PathBuf) -> Self {
        let _ = std::fs::remove_dir_all(&root);
        let project = root.join("project");
        std::fs::create_dir_all(&project).unwrap();
        let paths = Paths::at(root.join("home"));
        let (client, notifications) = octet_engine::connect(&paths).await.expect("engine did not start");
        Self {
            paths,
            client,
            project,
            notifications,
            backlog: Vec::new(),
            seen: Default::default(),
            alerts: Vec::new(),
            said: Vec::new(),
        }
    }

    /// Follow a thread: its history from `from_seq` on, then `next_event`.
    /// The history is returned and not given again by `next_event`: for a
    /// thread that may have said something already, see `follow`.
    pub async fn subscribe(&mut self, thread: &str, from_seq: u64) -> (ThreadSnapshot, Vec<Event>) {
        let (snapshot, events) = self.client.subscribe(thread, from_seq).await.unwrap();
        for event in &events {
            self.is_new(thread, event);
        }
        (snapshot, events)
    }

    /// Follow a thread that may be working already (a sub-agent found by
    /// the list): what it said before is given by `next_event` like what it
    /// says next, in order, each event once. With `subscribe` an event
    /// stored before the subscription would only be in the history it
    /// returns, and a wait for it with `next_event` would never end.
    pub async fn follow(&mut self, thread: &str) -> ThreadSnapshot {
        let (snapshot, events) = self.client.subscribe(thread, 0).await.unwrap();
        for event in events {
            if self.is_new(thread, &event) {
                self.backlog.push((thread.to_string(), event));
            }
        }
        snapshot
    }

    /// Whether this event has not been seen before; remembers it if so.
    fn is_new(&mut self, thread: &str, event: &Event) -> bool {
        let Some(seq) = event.seq else { return true };
        if self.seen.get(thread).is_some_and(|last| seq <= *last) {
            return false;
        }
        self.seen.insert(thread.to_string(), seq);
        true
    }

    /// Connect again, starting a new engine when none is running.
    pub async fn reconnect(&mut self) {
        let (client, notifications) = octet_engine::connect(&self.paths).await.expect("engine did not start");
        self.client = client;
        self.notifications = notifications;
        self.backlog.clear();
    }

    /// Register an account whose (fake) sign-in is already done.
    pub async fn account(&self, provider: &str, label: &str) -> Account {
        self.add_account(provider, label, true).await
    }

    pub async fn signed_out_account(&self, provider: &str, label: &str) -> Account {
        self.add_account(provider, label, false).await
    }

    async fn add_account(&self, provider: &str, label: &str, signed_in: bool) -> Account {
        let id = format!("acct-{label}");
        // Antigravity, and most of the ACP programs, have one sign-in for
        // the whole computer, not a folder per account.
        let shared = octet_backend::provider::provider(provider).is_some_and(|spec| !spec.has_profiles());
        let profile = match provider {
            _ if !shared => self.paths.profile_dir(&id),
            "antigravity" => self.agy_home(),
            _ => self.acp_home(),
        };
        std::fs::create_dir_all(&profile).unwrap();
        if signed_in {
            std::fs::write(profile.join("fake-login.json"), r#"{"email":"fake@example.com"}"#).unwrap();
        }
        let profile_dir = (!shared).then_some(profile);
        self.client
            .add_account(NewAccount {
                provider: provider.to_string(),
                kind: AccountKind::Subscription,
                label: label.to_string(),
                id: Some(id),
                profile_dir,
                identity: Some(format!("{label}@example.com")),
                base_url: None,
            })
            .await
            .expect("could not add the account")
    }

    /// Start the stand-in for the services reached with an API key. It
    /// listens on this computer only and stops when dropped.
    pub fn fake_api(&self) -> FakeApi {
        let folder = self.paths.root().parent().expect("the scratch folder").join("fake-api");
        std::fs::create_dir_all(&folder).unwrap();
        let (port_file, record) = (folder.join("port"), folder.join("requests.jsonl"));
        let _ = std::fs::remove_file(&port_file);
        let child = std::process::Command::new(fake_agent())
            .arg("api-server")
            .arg("--port-file")
            .arg(&port_file)
            .arg("--record")
            .arg(&record)
            .stdin(std::process::Stdio::null())
            .spawn()
            .expect("could not start the fake API server");
        let deadline = std::time::Instant::now() + PATIENCE;
        let port = loop {
            if let Some(port) =
                std::fs::read_to_string(&port_file).ok().and_then(|text| text.trim().parse().ok())
            {
                break port;
            }
            assert!(std::time::Instant::now() < deadline, "the fake API server did not start");
            std::thread::sleep(Duration::from_millis(20));
        };
        FakeApi { child, port, record }
    }

    /// Register an API-key account that talks to the fake server. `name` is
    /// one of [`API_ACCOUNTS`]. Waits until Octet has the fake's model list.
    pub async fn api_account(&self, api: &FakeApi, provider: &str, name: &str) -> Account {
        assert!(API_ACCOUNTS.iter().any(|(known, _)| *known == name), "no key is set up for `{name}`");
        let account = self
            .client
            .add_account(NewAccount {
                provider: provider.to_string(),
                kind: AccountKind::ApiKey,
                label: name.to_string(),
                id: Some(format!("acct-{name}")),
                profile_dir: None,
                identity: None,
                base_url: Some(api.base(provider)),
            })
            .await
            .expect("could not add the API account");
        let deadline = tokio::time::Instant::now() + PATIENCE;
        loop {
            let catalog = self.client.catalog(false).await.unwrap();
            let listed = catalog.iter().any(|entry| {
                entry.provider == provider
                    && entry.models.iter().any(|model| model.id == "gpt-4o" || model.id == "claude-haiku-4-5")
            });
            if listed {
                return account;
            }
            assert!(tokio::time::Instant::now() < deadline, "Octet never got the fake's model list");
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }

    /// Stop the thread's runner and let a new one take over at the next
    /// message, the way it happens when Octet is restarted.
    pub async fn restart_runner(&self, thread: &str) {
        self.wait_idle(thread).await;
        // An archived thread needs no runner standing by: it is told to leave.
        self.client.archive(thread, true).await.unwrap();
        let deadline = tokio::time::Instant::now() + PATIENCE;
        while self.client.status().await.unwrap().runners.iter().any(|runner| runner.thread == thread) {
            assert!(tokio::time::Instant::now() < deadline, "the runner did not leave");
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        self.client.archive(thread, false).await.unwrap();
    }

    /// Where the fake Antigravity keeps its one sign-in for this test.
    pub fn agy_home(&self) -> PathBuf {
        self.paths.root().join("fake-agy")
    }

    /// Where the fake ACP programs keep their one sign-in for this test,
    /// their switches and the record of what they were sent.
    pub fn acp_home(&self) -> PathBuf {
        self.paths.root().join("fake-acp")
    }

    /// Change what the fake ACP programs are like from now on: `auth`,
    /// `load`, `replay`, `resume`, `old`, `newer` (see the fake's `acp`).
    pub fn acp_switches(&self, words: &str) {
        std::fs::create_dir_all(self.acp_home()).unwrap();
        std::fs::write(self.acp_home().join("switches"), words).unwrap();
    }

    /// Everything the fake ACP programs of this test were sent so far.
    pub fn acp_record(&self) -> Vec<serde_json::Value> {
        std::fs::read_to_string(self.acp_home().join("acp-record.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }

    /// What the fake Claude Code and Codex of this test were started with
    /// and sent so far (see the fake agent's `record`).
    pub fn fake_record(&self) -> Vec<serde_json::Value> {
        let file = self.paths.root().parent().expect("the scratch folder").join("fake-record.jsonl");
        std::fs::read_to_string(file)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }

    /// The scratch folder of this test: beside Octet's home and the
    /// project, part of neither.
    pub fn scratch(&self) -> PathBuf {
        self.paths.root().parent().expect("the scratch folder").to_path_buf()
    }

    /// Run `octet` with these arguments in the test's project, the way it
    /// is typed in a terminal: (whether it succeeded, everything it printed).
    pub fn octet(&self, args: &[&str]) -> (bool, String) {
        let output = std::process::Command::new(octet_binary())
            .args(args)
            .current_dir(&self.project)
            .env("OCTET_HOME", self.paths.root())
            .stdin(std::process::Stdio::null())
            .output()
            .expect("could not run octet");
        let said =
            format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        (output.status.success(), said)
    }

    /// The folder the fake agent looks in for this account's login.
    pub fn login_folder(&self, account: &Account) -> PathBuf {
        account.profile_dir.clone().unwrap_or_else(|| match account.provider.as_str() {
            "antigravity" => self.agy_home(),
            _ => self.acp_home(),
        })
    }

    /// Make the fake agent say this account has run out of usage (or not).
    pub fn set_limited(&self, account: &Account, limited: bool) {
        let file = self.login_folder(account).join("fake-limited");
        if limited {
            std::fs::write(file, "").unwrap();
        } else {
            let _ = std::fs::remove_file(file);
        }
    }

    /// Make the fake Claude Code or Codex end this account's turns as `cue`
    /// says (`limit <epoch>`, `quiet <epoch>`, `unknown`, `billing`, `blip`,
    /// `overloaded`, `offline`: see the stand-in's `failing`), or as usual
    /// again with `None`.
    pub fn set_failing(&self, account: &Account, cue: Option<&str>) {
        let file = self.login_folder(account).join("fake-fail");
        match cue {
            Some(cue) => std::fs::write(file, cue).unwrap(),
            None => {
                let _ = std::fs::remove_file(file);
            }
        }
    }

    /// From now on the fake Claude Code and Codex sign in the way the real
    /// ones do with nobody at the terminal: they say where to go and wait.
    pub fn sign_ins_wait(&self) {
        std::fs::write(self.paths.root().join("fake-sign-in"), "").unwrap();
    }

    /// The person approves the sign-in "in the browser".
    pub fn approve_sign_in(&self) {
        std::fs::write(self.paths.root().join("fake-approve"), "").unwrap();
    }

    /// Wait for the vendor's program to say something to the person
    /// signing in (sign-in `id`) while it goes on.
    pub async fn sign_in_said(&mut self, id: &str) -> String {
        loop {
            if let Some(at) = self.said.iter().position(|(about, _)| about == id) {
                return self.said.remove(at).1;
            }
            let notification = tokio::time::timeout(PATIENCE, self.notifications.recv())
                .await
                .unwrap_or_else(|_| panic!("the vendor's program said nothing within {PATIENCE:?}"))
                .expect("the engine went away");
            match notification {
                Notification::SignInSaid { id: about, text, .. } => self.said.push((about, text)),
                Notification::SignInDone { id: ended, error, .. } if ended == id => {
                    panic!("the sign-in ended instead: {error:?}")
                }
                Notification::Event { thread, event } => {
                    if self.is_new(&thread, &event) {
                        self.backlog.push((thread, event));
                    }
                }
                Notification::Alert { thread, title, text, .. } => self.alerts.push((thread, title, text)),
                _ => {}
            }
        }
    }

    /// Follow terminal `id` until what it printed (from `so_far` on) holds
    /// `needle`, or it ended: (everything it printed, its exit code once it
    /// ended). `None` for the code while it runs.
    pub async fn terminal_until(
        &mut self,
        id: &str,
        mut so_far: String,
        needle: &str,
    ) -> (String, Option<Option<i32>>) {
        use base64::Engine as _;
        loop {
            if !needle.is_empty() && so_far.contains(needle) {
                return (so_far, None);
            }
            let notification = tokio::time::timeout(PATIENCE, self.notifications.recv())
                .await
                .unwrap_or_else(|_| {
                    panic!("the terminal did not print `{needle}` within {PATIENCE:?}: {so_far}")
                })
                .expect("the engine went away");
            match notification {
                Notification::TerminalOutput { id: about, data, .. } if about == id => {
                    let bytes = base64::engine::general_purpose::STANDARD.decode(data).unwrap_or_default();
                    so_far.push_str(&String::from_utf8_lossy(&bytes));
                }
                Notification::TerminalEnded { id: ended, code } if ended == id => {
                    return (so_far, Some(code))
                }
                Notification::Event { thread, event } if self.is_new(&thread, &event) => {
                    self.backlog.push((thread, event));
                }
                _ => {}
            }
        }
    }

    /// Wait for what to show for the sign-in `id` to change
    /// (`Notification::SignInChanged`: a sign-in without a code that turned
    /// into the code way).
    pub async fn sign_in_changed(&mut self, id: &str) -> octet_core::proto::SignInStep {
        loop {
            let notification = tokio::time::timeout(PATIENCE, self.notifications.recv())
                .await
                .unwrap_or_else(|_| panic!("the sign-in did not change within {PATIENCE:?}"))
                .expect("the engine went away");
            match notification {
                Notification::SignInChanged(step) if step.id == id => return step,
                Notification::SignInDone { id: ended, error, .. } if ended == id => {
                    panic!("the sign-in ended instead: {error:?}")
                }
                Notification::SignInSaid { id: about, text, .. } => self.said.push((about, text)),
                Notification::Event { thread, event } => {
                    if self.is_new(&thread, &event) {
                        self.backlog.push((thread, event));
                    }
                }
                Notification::Alert { thread, title, text, .. } => self.alerts.push((thread, title, text)),
                _ => {}
            }
        }
    }

    /// Wait for the sign-in `id` to end: with the account it added, or
    /// with the sentence saying why it did not work.
    pub async fn sign_in_done(&mut self, id: &str) -> Result<Account, String> {
        loop {
            let notification = tokio::time::timeout(PATIENCE, self.notifications.recv())
                .await
                .unwrap_or_else(|_| panic!("the sign-in did not end within {PATIENCE:?}"))
                .expect("the engine went away");
            match notification {
                Notification::SignInDone { id: ended, account, error, .. } if ended == id => {
                    return account.ok_or_else(|| error.unwrap_or_default());
                }
                Notification::SignInSaid { id: about, text, .. } => self.said.push((about, text)),
                Notification::Event { thread, event } => {
                    if self.is_new(&thread, &event) {
                        self.backlog.push((thread, event));
                    }
                }
                Notification::Alert { thread, title, text, .. } => self.alerts.push((thread, title, text)),
                _ => {}
            }
        }
    }

    /// While held, a `[slow]` answer waits half-way.
    pub fn hold(&self, held: bool) {
        let file = self.project.join("octet-fake-hold");
        if held {
            std::fs::write(file, "").unwrap();
        } else {
            let _ = std::fs::remove_file(file);
        }
    }

    /// A new thread in the test project, already being followed.
    pub async fn thread(&self) -> String {
        let thread = self.client.create_thread(&self.project, None, None, None).await.unwrap();
        self.client.subscribe(&thread.meta.id, 0).await.unwrap();
        thread.meta.id
    }

    /// The next event of `thread`, live fragments included.
    pub async fn next_event(&mut self, thread: &str) -> Event {
        if let Some(index) = self.backlog.iter().position(|(from, _)| from == thread) {
            return self.backlog.remove(index).1;
        }
        loop {
            let notification = tokio::time::timeout(PATIENCE, self.notifications.recv())
                .await
                .unwrap_or_else(|_| panic!("nothing happened in thread {thread} for {PATIENCE:?}"))
                .expect("the engine went away");
            match notification {
                Notification::Event { thread: from, event } => {
                    if !self.is_new(&from, &event) {
                        continue;
                    }
                    if from == thread {
                        return event;
                    }
                    self.backlog.push((from, event));
                }
                Notification::Alert { thread, title, text, .. } => self.alerts.push((thread, title, text)),
                _ => {}
            }
        }
    }

    /// Everything the engine told this window, in order, up to (and
    /// without) the first notice `done` accepts. Events of threads are
    /// kept for `next_event` as usual.
    pub async fn notices_until(&mut self, done: impl Fn(&Notification) -> bool) -> Vec<Notification> {
        let mut told = Vec::new();
        loop {
            let notification = tokio::time::timeout(PATIENCE, self.notifications.recv())
                .await
                .unwrap_or_else(|_| panic!("the engine did not say what was waited for within {PATIENCE:?}"))
                .expect("the engine went away");
            if done(&notification) {
                return told;
            }
            match notification {
                Notification::Event { thread, event } => {
                    if self.is_new(&thread, &event) {
                        self.backlog.push((thread, event));
                    }
                }
                Notification::Alert { thread, title, text, .. } => self.alerts.push((thread, title, text)),
                other => told.push(other),
            }
        }
    }

    /// Everything the engine tells this window until it has said nothing
    /// for `quiet` (events of threads kept as usual).
    pub async fn notices_for(&mut self, quiet: Duration) -> Vec<Notification> {
        let mut told = Vec::new();
        while let Ok(Some(notification)) = tokio::time::timeout(quiet, self.notifications.recv()).await {
            match notification {
                Notification::Event { thread, event } => {
                    if self.is_new(&thread, &event) {
                        self.backlog.push((thread, event));
                    }
                }
                Notification::Alert { thread, title, text, .. } => self.alerts.push((thread, title, text)),
                other => told.push(other),
            }
        }
        told
    }

    /// The first notice `wanted` accepts (what comes before it is passed
    /// over, events of threads kept as usual).
    pub async fn notice(&mut self, wanted: impl Fn(&Notification) -> bool) -> Notification {
        let found = std::sync::Mutex::new(None);
        self.notices_until(|notice| {
            let yes = wanted(notice);
            if yes {
                *found.lock().unwrap() = Some(notice.clone());
            }
            yes
        })
        .await;
        found.into_inner().unwrap().expect("the notice was waited for")
    }

    /// Collect events up to and including the first one `done` accepts.
    pub async fn until(&mut self, thread: &str, done: impl Fn(&EventKind) -> bool) -> Vec<Event> {
        let mut events = Vec::new();
        loop {
            let event = self.next_event(thread).await;
            let finished = done(&event.kind);
            events.push(event);
            if finished {
                return events;
            }
        }
    }

    /// Everything up to the end of the turn that is running or about to run.
    pub async fn turn(&mut self, thread: &str) -> Vec<Event> {
        self.until(thread, |kind| matches!(kind, EventKind::TurnCompleted { .. })).await
    }

    /// Send a message and wait for the answer.
    pub async fn ask(&mut self, thread: &str, text: &str) -> Vec<Event> {
        self.client.send(thread, text).await.unwrap();
        self.turn(thread).await
    }

    pub async fn snapshot(&self, thread: &str) -> ThreadSnapshot {
        self.client
            .threads(true)
            .await
            .unwrap()
            .into_iter()
            .find(|snapshot| snapshot.meta.id == thread)
            .expect("the thread is gone")
    }

    /// Wait until the thread looks the way `ready` wants.
    pub async fn wait_for(&self, thread: &str, ready: impl Fn(&ThreadSnapshot) -> bool) -> ThreadSnapshot {
        let deadline = tokio::time::Instant::now() + PATIENCE;
        loop {
            let snapshot = self.snapshot(thread).await;
            if ready(&snapshot) {
                return snapshot;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "thread never reached the expected state; last seen: {snapshot:?}"
            );
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }

    pub async fn wait_idle(&self, thread: &str) -> ThreadSnapshot {
        self.wait_for(thread, |snapshot| snapshot.meta.status == ThreadStatus::Idle).await
    }

    /// The stored history of a thread, as a window opening it later sees it.
    pub async fn history(&self, thread: &str) -> Vec<Event> {
        self.client.subscribe(thread, 0).await.unwrap().1
    }

    /// Stop the engine and every runner so nothing lingers after the test.
    pub async fn finish(self) {
        if let Ok(threads) = self.client.threads(true).await {
            for thread in threads {
                let _ = self.client.archive(&thread.meta.id, true).await;
            }
        }
        let _ = octet_engine::stop_engine(&self.paths, false).await;
    }
}

/// The stand-in for the services reached with an API key (see the fake
/// agent's `api_server`).
pub struct FakeApi {
    child: std::process::Child,
    pub port: u16,
    record: PathBuf,
}

impl FakeApi {
    /// The address an account of `provider` is given.
    pub fn base(&self, provider: &str) -> String {
        match provider {
            "anthropic-api" => format!("http://127.0.0.1:{}", self.port),
            _ => format!("http://127.0.0.1:{}/v1", self.port),
        }
    }

    /// Every request received so far: `method`, `path`, `key`, `body`.
    pub fn requests(&self) -> Vec<serde_json::Value> {
        std::fs::read_to_string(&self.record)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }

    /// The requests to the model received so far (not the model lists, and
    /// not the one-off questions for a thread's name: see `one_shots`).
    pub fn chats(&self) -> Vec<serde_json::Value> {
        self.requests()
            .into_iter()
            .filter(|request| request["method"] == "POST" && request["one_shot"] != true)
            .collect()
    }

    /// The one-off questions to a small model received so far (a thread's
    /// name, a suggested commit message).
    pub fn one_shots(&self) -> Vec<serde_json::Value> {
        self.requests().into_iter().filter(|request| request["one_shot"] == true).collect()
    }
}

impl Drop for FakeApi {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Run git in `dir` and give back what it printed.
pub fn git(dir: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("could not run git");
    assert!(
        output.status.success(),
        "git {args:?} failed in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim_end().to_string()
}

/// Turn `dir` into a scratch git repository with one commit on `main`.
pub fn make_repo(dir: &Path) {
    git(dir, &["init", "--quiet", "--initial-branch=main"]);
    git(dir, &["config", "user.name", "Test"]);
    git(dir, &["config", "user.email", "test@example.com"]);
    git(dir, &["config", "commit.gpgsign", "false"]);
    // Files are written here as they are; no line-ending conversion.
    git(dir, &["config", "core.autocrlf", "false"]);
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    // What the tests themselves put in the folder is not the thread's work.
    std::fs::write(dir.join(".gitignore"), "octet-fake-hold\n").unwrap();
    git(dir, &["add", "--all"]);
    git(dir, &["commit", "--quiet", "-m", "first"]);
}

/// The answer text of a turn.
pub fn answer(events: &[Event]) -> String {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::AssistantMessage { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The streamed fragments of a turn, joined.
pub fn streamed(events: &[Event]) -> String {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::AssistantDelta { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

pub fn stop_reason(events: &[Event]) -> StopReason {
    events
        .iter()
        .rev()
        .find_map(|event| match &event.kind {
            EventKind::TurnCompleted { stop, .. } => Some(*stop),
            _ => None,
        })
        .expect("the turn did not finish")
}

pub fn errors(events: &[Event]) -> Vec<(octet_core::event::ErrorKind, String)> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::Error { message, kind, .. } => Some((*kind, message.clone())),
            _ => None,
        })
        .collect()
}

pub fn count(events: &[Event], wanted: impl Fn(&EventKind) -> bool) -> usize {
    events.iter().filter(|event| wanted(&event.kind)).count()
}
