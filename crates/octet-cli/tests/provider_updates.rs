//! The subscriptions' programs: their versions, the newest ones, and
//! updating them (capability `provider_updates`). Stand-ins only: the
//! programs are copies of the fake agent put where a real install would be
//! (`tests/fake-agent/src/upkeep.rs` says how they are cued), the package
//! managers are copies too, and the makers' pages are a small server on
//! this computer. Nothing here reaches the internet or a real program.
//!
//! Where the programs are, and the pages' addresses, are given to the
//! engine in its environment when it starts; each test sets them under one
//! lock, so tests that run at once do not start an engine with another's.

mod common;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::process::Seen;
use common::*;
use octet_core::proto::{Notification, ProviderUpdateEnd, ProviderVersion};

/// One engine starts at a time, with the environment its test set.
static STARTING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const EXE: &str = std::env::consts::EXE_SUFFIX;

/// The stand-in for the makers' pages and npm's registry: what each path
/// answers, and every request it was sent.
#[derive(Clone, Default)]
struct Pages {
    answers: Arc<Mutex<HashMap<String, (u16, String)>>>,
    asked: Arc<Mutex<Vec<Asked>>>,
    port: u16,
}

#[derive(Clone, Debug)]
struct Asked {
    path: String,
    /// The request's headers, names in lower case.
    headers: HashMap<String, String>,
}

impl Pages {
    fn start() -> Pages {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let pages = Pages { port: listener.local_addr().unwrap().port(), ..Default::default() };
        let served = pages.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let served = served.clone();
                std::thread::spawn(move || served.answer(stream));
            }
        });
        pages
    }

    fn answer(&self, mut stream: std::net::TcpStream) {
        let mut reader = BufReader::new(&stream);
        let mut first = String::new();
        if reader.read_line(&mut first).is_err() {
            return;
        }
        let path = first.split_whitespace().nth(1).unwrap_or("").to_string();
        let mut headers = HashMap::new();
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                headers.insert(name.trim().to_lowercase(), value.trim().to_string());
            }
        }
        self.asked.lock().unwrap().push(Asked { path: path.clone(), headers });
        let (status, body) =
            self.answers.lock().unwrap().get(&path).cloned().unwrap_or((404, "not here".to_string()));
        let _ = write!(
            stream,
            "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        http::finish(&stream);
    }

    fn set(&self, path: &str, status: u16, body: &str) {
        self.answers.lock().unwrap().insert(path.to_string(), (status, body.to_string()));
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    /// How often `path` was asked for.
    fn count(&self, path: &str) -> usize {
        self.asked.lock().unwrap().iter().filter(|asked| asked.path == path).count()
    }

    fn all(&self) -> Vec<Asked> {
        self.asked.lock().unwrap().clone()
    }
}

/// The paths the stand-in answers on.
const CLAUDE_LATEST: &str = "/claude/latest";
const CLAUDE_STABLE: &str = "/claude/stable";
const CODEX_LATEST: &str = "/codex/latest";
const CODEX_NPM: &str = "/npm/%40openai%2Fcodex/latest";

/// A copy of the fake agent at `path`, saying `version` to `--version`.
fn program(path: &Path, version: &str) -> PathBuf {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::copy(fake_agent(), path).unwrap();
    std::fs::write(cue(path, "version"), version).unwrap();
    // (Made now: a file that is new to its folder changes the folder, and
    // that is the program's stamp.)
    for what in ["calls", "pids"] {
        if !cue(path, what).exists() {
            std::fs::write(cue(path, what), "").unwrap();
        }
    }
    path.to_path_buf()
}

/// The copy at `path` taken out and put back, as an update replaces a
/// program's file, now saying `version`.
fn replace(path: &Path, version: &str) {
    std::fs::remove_file(path).unwrap();
    program(path, version);
    let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_modified(std::time::SystemTime::now()).unwrap();
}

/// A cue file of a copy (`<copy>.<what>`).
fn cue(path: &Path, what: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{what}"));
    PathBuf::from(name)
}

/// Every start of a copy that was its own (`--version`, an update), with
/// its arguments.
fn calls(path: &Path) -> Vec<Vec<String>> {
    std::fs::read_to_string(cue(path, "calls"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

fn version_reads(path: &Path) -> usize {
    calls(path).iter().filter(|args| args.as_slice() == ["--version"]).count()
}

/// Where Claude Code's own installer puts it.
fn native_claude(root: &Path) -> PathBuf {
    if cfg!(windows) {
        root.join("home/.local/bin/claude.exe")
    } else {
        root.join("home/.local/share/claude/versions/claude")
    }
}

/// Codex installed with npm, in the npm folder `root/npm`.
fn npm_codex(root: &Path) -> PathBuf {
    let prefix = root.join("npm");
    if cfg!(windows) {
        let manifest = prefix.join("node_modules/@openai/codex/package.json");
        std::fs::create_dir_all(manifest.parent().unwrap()).unwrap();
        std::fs::write(manifest, r#"{"name":"@openai/codex"}"#).unwrap();
        prefix.join("codex.exe")
    } else {
        prefix.join("lib/node_modules/@openai/codex/bin/codex")
    }
}

/// A package manager's stand-in, `name`, in `root/tools`.
fn tool(root: &Path, name: &str) -> PathBuf {
    let path = root.join("tools").join(format!("{name}{EXE}"));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::copy(fake_agent(), &path).unwrap();
    path
}

/// How the next update of the copy at `path` goes (see the stand-in).
fn updates_as(path: &Path, cues: &str) {
    std::fs::write(cue(path, "update"), cues).unwrap();
}

/// A scratch folder of the test's own, made empty.
fn scratch(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("upkeep-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// Start an engine with `env` on top of the tests' usual environment, the
/// stand-in pages for the makers' addresses, and Claude Code and Codex at
/// `claude` and `codex`.
async fn start(name: &str, pages: &Pages, claude: &Path, codex: &Path, env: &[(&str, &str)]) -> Harness {
    setup(&[]);
    let _one = STARTING.lock().await;
    let mut all: Vec<(String, String)> = vec![
        ("OCTET_CLAUDE_BIN".into(), claude.display().to_string()),
        ("OCTET_CODEX_BIN".into(), codex.display().to_string()),
        ("OCTET_CLAUDE_RELEASES_URL".into(), pages.url("/claude/{channel}")),
        ("OCTET_CODEX_RELEASES_URL".into(), pages.url("/codex/{channel}")),
        ("OCTET_NPM_REGISTRY_URL".into(), pages.url("/npm")),
    ];
    for name in [
        "OCTET_NPM_BIN",
        "OCTET_WINGET_BIN",
        "OCTET_BREW_BIN",
        "OCTET_PROVIDER_KEEP_SECS",
        "OCTET_PROVIDER_FRESH_SECS",
        "OCTET_PROVIDER_REST_SECS",
        "OCTET_PROVIDER_UPDATE_SECS",
        "OCTET_PROVIDER_SOAK_SECS",
    ] {
        all.push((name.into(), String::new()));
    }
    for (key, value) in env {
        all.retain(|(known, _)| known != key);
        all.push((key.to_string(), value.to_string()));
    }
    // (The harness's own value for what a test does not set.)
    let usual: Vec<(String, Option<std::ffi::OsString>)> =
        all.iter().map(|(key, _)| (key.clone(), std::env::var_os(key))).collect();
    for (key, value) in &all {
        if value.is_empty() {
            if key.starts_with("OCTET_PROVIDER_") {
                std::env::remove_var(key);
            } else {
                std::env::set_var(
                    key,
                    Path::new(env!("CARGO_TARGET_TMPDIR")).join("no-package-manager-here"),
                );
            }
        } else {
            std::env::set_var(key, value);
        }
    }
    let h = Harness::start(name).await;
    for (key, value) in usual {
        match value {
            Some(value) => std::env::set_var(&key, value),
            None => std::env::remove_var(&key),
        }
    }
    h
}

/// What the engine says now, and once more after what it reads beside.
async fn versions(h: &Harness, fresh: bool) -> Vec<ProviderVersion> {
    h.client.provider_versions(fresh).await.unwrap()
}

/// Ask until `provider`'s entry looks the way `ready` wants (what is read
/// beside is told by notices, which the tests also check elsewhere).
async fn wait_version(
    h: &Harness,
    provider: &str,
    ready: impl Fn(&ProviderVersion) -> bool,
) -> ProviderVersion {
    let deadline = std::time::Instant::now() + PATIENCE;
    loop {
        let found = versions(h, false).await;
        if let Some(version) = found.iter().find(|version| version.provider == provider && ready(version)) {
            return version.clone();
        }
        assert!(std::time::Instant::now() < deadline, "{provider} never got there: {found:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn until(what: &str, ready: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + PATIENCE;
    while !ready() {
        assert!(std::time::Instant::now() < deadline, "{what} never happened");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The lines an update printed and how it ended, as its window is told.
async fn update_told(h: &mut Harness, provider: &str) -> (Vec<String>, ProviderUpdateEnd) {
    let mut lines = Vec::new();
    loop {
        let notice = h
            .notice(|notice| matches!(notice, Notification::ProviderUpdate(progress) if progress.provider == provider))
            .await;
        let Notification::ProviderUpdate(progress) = notice else { unreachable!() };
        lines.extend(progress.lines);
        if let Some(end) = progress.end {
            return (lines, end);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn versions_are_read_and_kept_and_the_newest_is_found_every_so_often() {
    let pages = Pages::start();
    pages.set(CLAUDE_LATEST, 200, "2.1.400\n");
    // Codex's page fails at first.
    pages.set(CODEX_NPM, 500, "down");
    let root = scratch("versions");
    let claude = program(&native_claude(&root), "2.1.326 (Claude Code)");
    let codex = program(&npm_codex(&root), "codex-cli 0.169.0");
    // Kept for 6 s here (six hours for real); `fresh` looks again after 2 s
    // (five minutes); a page that failed rests 4 s (a quarter of an hour).
    let times = [
        ("OCTET_PROVIDER_KEEP_SECS", "6"),
        ("OCTET_PROVIDER_FRESH_SECS", "2"),
        ("OCTET_PROVIDER_REST_SECS", "4"),
    ];
    let mut h = start("upkeep-versions", &pages, &claude, &codex, &times).await;

    // Answered at once (nothing is known yet); what is read is told.
    let first = versions(&h, false).await;
    assert!(first.is_empty(), "{first:?}");
    let told = h
        .notice(|notice| {
            matches!(notice, Notification::ProviderVersion(version) if version.provider == "claude" && version.newest.is_some())
        })
        .await;
    let found_at = std::time::Instant::now();
    let Notification::ProviderVersion(found) = told else { unreachable!() };
    assert_eq!(found.installed.as_deref(), Some("2.1.326"));
    assert_eq!(found.newest.as_deref(), Some("2.1.400"));
    assert!(
        found.behind() && !found.busy && found.in_use.is_none() && found.checked_at.is_some(),
        "{found:?}"
    );
    let way = found.update.clone().expect("a way to update it");
    assert_eq!((way.command.as_str(), way.kind.as_str()), ("claude update", "native"));

    // Within two seconds: a fresh ask does not look again.
    versions(&h, true).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    if found_at.elapsed() < Duration::from_millis(1900) {
        assert_eq!(pages.count(CLAUDE_LATEST), 1);
        // Nor at Codex's page, which failed a moment ago and rests.
        assert_eq!(pages.count(CODEX_NPM), 1);
    }
    let codex_now = versions(&h, false).await.into_iter().find(|version| version.provider == "codex");
    let codex_now = codex_now.expect("Codex is listed");
    assert_eq!(codex_now.installed.as_deref(), Some("0.169.0"));
    assert_eq!(codex_now.newest, None, "its page failed, and that says nothing");
    let way = codex_now.update.clone().expect("a way to update it");
    assert_eq!((way.command.as_str(), way.kind.as_str()), ("npm install -g @openai/codex@latest", "npm"));
    // After two seconds: an ask that is not fresh does not look...
    tokio::time::sleep(Duration::from_millis(2500).saturating_sub(found_at.elapsed())).await;
    versions(&h, false).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    if found_at.elapsed() < Duration::from_millis(5800) {
        assert_eq!(pages.count(CLAUDE_LATEST), 1);
    }
    // ...a fresh one does.
    pages.set(CLAUDE_LATEST, 200, "2.1.401");
    versions(&h, true).await;
    until("a fresh look", || pages.count(CLAUDE_LATEST) == 2).await;
    let fresh_at = std::time::Instant::now();
    wait_version(&h, "claude", |version| version.newest.as_deref() == Some("2.1.401")).await;
    // After six seconds, without `fresh`.
    tokio::time::sleep(Duration::from_millis(6500).saturating_sub(fresh_at.elapsed())).await;
    versions(&h, false).await;
    until("a look after the keep time", || pages.count(CLAUDE_LATEST) == 3).await;

    // Codex's page was tried again after its rest, and is right now.
    pages.set(CODEX_NPM, 200, r#"{"name":"@openai/codex","version":"0.170.0"}"#);
    let codex_now = wait_version(&h, "codex", |version| version.newest.is_some()).await;
    assert_eq!(codex_now.newest.as_deref(), Some("0.170.0"));
    assert!(pages.count(CODEX_NPM) >= 2);

    // Antigravity and the programs nobody has tried are there, without a
    // version: Octet does not start them to read it.
    let listed = versions(&h, false).await;
    let agy =
        listed.iter().find(|version| version.provider == "antigravity").expect("Antigravity is installed");
    assert_eq!((agy.installed.as_ref(), agy.update.as_ref(), agy.newest.as_ref()), (None, None, None));
    assert_eq!(listed[0].provider, "claude", "in the providers' order: {listed:?}");

    // The version was read once, and is kept while the program's files stay.
    assert_eq!(version_reads(&claude), 1, "{:?}", calls(&claude));
    assert_eq!(version_reads(&codex), 1, "{:?}", calls(&codex));
    // A new program file is read again.
    replace(&claude, "2.1.327 (Claude Code)");
    wait_version(&h, "claude", |version| version.installed.as_deref() == Some("2.1.327")).await;
    // (Replacing takes a few steps here, and a look in between may read
    // it once more; then it is kept again.)
    let reads = version_reads(&claude);
    assert!((2..=3).contains(&reads), "{:?}", calls(&claude));
    versions(&h, false).await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    versions(&h, false).await;
    assert_eq!(version_reads(&claude), reads, "{:?}", calls(&claude));

    // Every page was asked plainly, naming Octet, with no cookie, key or
    // account.
    for asked in pages.all() {
        let agent = asked.headers.get("user-agent").cloned().unwrap_or_default();
        assert_eq!(agent, format!("Octet/{}", octet_core::version()), "{asked:?}");
        for secret in ["cookie", "authorization", "x-api-key"] {
            assert!(!asked.headers.contains_key(secret), "{asked:?}");
        }
    }

    // `octet account list` says them.
    let (ok, listed) = h.octet(&["account", "list"]);
    assert!(ok, "{listed}");
    assert!(listed.contains("The AI programs:"), "{listed}");
    let claude_line =
        listed.lines().find(|line| line.contains("Claude Code")).expect("Claude Code is listed");
    assert!(claude_line.contains("2.1.327") && claude_line.contains("2.1.401 is out"), "{listed}");
    assert!(claude_line.contains("`claude update`"), "{listed}");
    let codex_line = listed.lines().find(|line| line.contains("Codex")).expect("Codex is listed");
    assert!(codex_line.contains("0.169.0") && codex_line.contains("0.170.0 is out"), "{listed}");
    assert!(!listed.contains("Antigravity"), "a program without a version is not listed: {listed}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn switched_off_nothing_is_looked_for_and_the_version_is_still_shown() {
    let pages = Pages::start();
    pages.set(CLAUDE_LATEST, 200, "2.1.400");
    pages.set(CODEX_NPM, 200, r#"{"version":"0.170.0"}"#);
    let root = scratch("off");
    let claude = program(&native_claude(&root), "2.1.326 (Claude Code)");
    let codex = program(&npm_codex(&root), "codex-cli 0.169.0");
    let mut h = start("upkeep-off", &pages, &claude, &codex, &[]).await;
    let (ok, said) = h.octet(&["settings", "provider-updates", "off"]);
    assert!(ok, "{said}");
    assert!(!h.client.settings().await.unwrap().provider_updates);

    versions(&h, true).await;
    let found = wait_version(&h, "claude", |version| version.installed.is_some()).await;
    assert_eq!((found.installed.as_deref(), found.newest.as_ref()), (Some("2.1.326"), None));
    assert!(found.update.is_some(), "how it is updated is still known");
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(pages.all().is_empty(), "a page was asked: {:?}", pages.all());

    // On again: it looks, and every window is told.
    let mut settings = h.client.settings().await.unwrap();
    settings.provider_updates = true;
    h.client.set_settings(settings.clone()).await.unwrap();
    let told = h
        .notice(|notice| {
            matches!(notice, Notification::ProviderVersion(version) if version.provider == "claude" && version.newest.is_some())
        })
        .await;
    assert!(
        matches!(told, Notification::ProviderVersion(version) if version.newest.as_deref() == Some("2.1.400"))
    );
    // Off: what was found is no longer said.
    settings.provider_updates = false;
    h.client.set_settings(settings).await.unwrap();
    let told = h
        .notice(
            |notice| matches!(notice, Notification::ProviderVersion(version) if version.provider == "claude"),
        )
        .await;
    assert!(matches!(told, Notification::ProviderVersion(version) if version.newest.is_none()));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_says_what_it_prints_reads_the_version_again_and_new_starts_wait_for_it() {
    let pages = Pages::start();
    pages.set(CLAUDE_LATEST, 200, "2.1.400");
    let root = scratch("update");
    let claude = program(&native_claude(&root), "2.1.326 (Claude Code)");
    let codex = program(&root.join("elsewhere").join(format!("codex{EXE}")), "codex-cli 0.169.0");
    let mut h = start("upkeep-update", &pages, &claude, &codex, &[]).await;
    h.account("claude", "work").await;
    let thread = h.thread().await;
    versions(&h, false).await;
    let found = wait_version(&h, "claude", |version| version.newest.is_some()).await;
    assert!(found.in_use.is_none(), "{found:?}");
    // Codex, installed in a place Octet cannot tell, gets no command.
    let codex_now = wait_version(&h, "codex", |version| version.installed.is_some()).await;
    assert_eq!((codex_now.update.as_ref(), codex_now.newest.as_ref()), (None, None));
    let refused = h.client.provider_update("codex").await.unwrap_err().to_string();
    assert!(refused.contains("Octet knows no way to update Codex as it is installed here"), "{refused}");

    updates_as(&claude, "say=Checking for updates to latest version...\nwait_ms=3000\nto=2.1.400\n");
    h.client.provider_update("claude").await.unwrap();
    // One at a time.
    let again = h.client.provider_update("claude").await.unwrap_err().to_string();
    assert_eq!(again, "Claude Code is being updated already.");
    let busy = wait_version(&h, "claude", |version| version.busy).await;
    assert!(busy.busy);
    // A message sent meanwhile waits: its program is not started.
    h.client.send(&thread, "hello there").await.unwrap();
    tokio::time::sleep(Duration::from_millis(1000)).await;
    let runner_log = h.paths.logs_dir().join(format!("runner-{thread}.log"));
    assert!(!runner_log.exists(), "the thread's program was started during the update");
    // Nor can it be signed in to.
    let refused = h.client.sign_in_start("claude", None, false).await.unwrap_err().to_string();
    assert_eq!(refused, "Claude Code is being updated. Sign in when that has finished.");

    let (lines, end) = update_told(&mut h, "claude").await;
    assert!(lines.contains(&"Checking for updates to latest version...".to_string()), "{lines:?}");
    assert!(lines.contains(&"Successfully updated to version 2.1.400".to_string()), "{lines:?}");
    assert_eq!(
        end,
        ProviderUpdateEnd { ok: true, version: Some("2.1.400".into()), text: "Updated to 2.1.400.".into() }
    );
    assert_eq!(
        calls(&claude).iter().filter(|args| args.as_slice() == ["update"]).count(),
        1,
        "{:?} / {:?}",
        calls(&claude),
        std::fs::read_to_string(cue(&claude, "calls"))
    );
    let after = wait_version(&h, "claude", |version| !version.busy).await;
    assert_eq!(after.installed.as_deref(), Some("2.1.400"));
    assert!(!after.behind());
    // What waited carries on now.
    let events = h.turn(&thread).await;
    assert!(answer(&events).contains("hello there"), "{events:?}");

    // Its runner keeps the program for the next turn: the thread is idle,
    // which does not hold an update up.
    h.client.send(&thread, "[session]").await.unwrap();
    let before = answer(&h.turn(&thread).await);
    let session = before
        .split_whitespace()
        .find_map(|word| word.strip_prefix("session="))
        .expect("the program says its session")
        .to_string();
    let kept = wait_version(&h, "claude", |version| version.idle_threads == 1).await;
    assert!(kept.in_use.is_none(), "{kept:?}");
    assert!(
        std::fs::read_to_string(cue(&claude, "pids")).unwrap().lines().count() >= 1,
        "the thread's program was not started from the copy: {:?} {}",
        calls(&claude),
        std::fs::read_to_string(h.paths.logs_dir().join(format!("runner-{thread}.log"))).unwrap_or_default()
    );

    // The update puts the idle thread to rest first: the stand-in finds no
    // program of it running when it starts (`alone=1`), and goes through.
    updates_as(&claude, "alone=1\nsay=Checking for updates to latest version...\nto=2.1.401\n");
    h.client.provider_update("claude").await.unwrap();
    let (lines, end) = update_told(&mut h, "claude").await;
    assert!(!lines.iter().any(|line| line.starts_with("still running")), "{lines:?}");
    assert_eq!(
        end,
        ProviderUpdateEnd { ok: true, version: Some("2.1.401".into()), text: "Updated to 2.1.401.".into() }
    );
    let rested = wait_version(&h, "claude", |version| !version.busy).await;
    assert_eq!(rested.idle_threads, 0, "{rested:?}");
    // It wakes on its next message, in the same conversation.
    h.client.send(&thread, "[session]").await.unwrap();
    let after = answer(&h.turn(&thread).await);
    assert!(after.contains(&format!("session={session} resumed=true")), "{before} / {after}");

    // (The stand-in does tell a program that runs: here the test itself.)
    std::fs::write(cue(&claude, "pids"), format!("{}\n", std::process::id())).unwrap();
    h.client.send(&thread, "hello again").await.unwrap();
    h.turn(&thread).await;
    // (The thread is idle once the engine has heard so, a moment after the turn's end.)
    wait_version(&h, "claude", |version| version.in_use.is_none() && version.idle_threads == 1).await;
    h.client.provider_update("claude").await.unwrap();
    let (lines, end) = update_told(&mut h, "claude").await;
    assert!(lines.contains(&format!("still running: {}", std::process::id())), "{lines:?}");
    assert_eq!(end.text, "The update did not work (it ended with code 9). What it printed is above.");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_is_refused_while_a_thread_of_it_works() {
    let pages = Pages::start();
    let root = scratch("working");
    let claude = program(&native_claude(&root), "2.1.326 (Claude Code)");
    let codex = program(&npm_codex(&root), "codex-cli 0.169.0");
    let mut h = start("upkeep-working", &pages, &claude, &codex, &[]).await;
    h.account("claude", "work").await;
    let thread = h.thread().await;
    wait_version(&h, "claude", |version| version.installed.is_some()).await;
    h.hold(true);
    h.client.send(&thread, "[slow] take your time").await.unwrap();
    h.wait_for(&thread, |snapshot| snapshot.meta.status.is_busy()).await;
    let refused = h.client.provider_update("claude").await.unwrap_err().to_string();
    assert_eq!(refused, "Claude Code is working in a thread. Update it when the thread has finished.");
    let told = wait_version(&h, "claude", |version| version.in_use.is_some()).await;
    assert_eq!(told.in_use.as_deref(), Some(refused.as_str()));
    // Codex is not in use: its own update is not held up by Claude Code's thread.
    let codex_now = wait_version(&h, "codex", |version| version.installed.is_some()).await;
    assert!(codex_now.in_use.is_none(), "{codex_now:?}");
    h.hold(false);
    h.turn(&thread).await;
    assert_eq!(
        calls(&claude).iter().filter(|args| args.first().map(String::as_str) == Some("update")).count(),
        0
    );
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_update_and_one_that_hangs_are_told_and_the_hanging_one_is_ended() {
    let pages = Pages::start();
    let root = scratch("failing");
    let claude = program(&native_claude(&root), "2.1.326 (Claude Code)");
    let codex = program(&npm_codex(&root), "codex-cli 0.169.0");
    let npm = tool(&root, "npm");
    let npm_text = npm.display().to_string();
    let mut h = start(
        "upkeep-failing",
        &pages,
        &claude,
        &codex,
        &[("OCTET_NPM_BIN", npm_text.as_str()), ("OCTET_PROVIDER_UPDATE_SECS", "3")],
    )
    .await;
    wait_version(&h, "codex", |version| version.installed.is_some()).await;

    // npm fails: its own words, and the version as it was.
    updates_as(&npm, "say=npm error code EACCES\nfail=243\n");
    h.client.provider_update("codex").await.unwrap();
    let (lines, end) = update_told(&mut h, "codex").await;
    assert!(lines.contains(&"npm error code EACCES".to_string()), "{lines:?}");
    assert!(lines.contains(&"Error: the stand-in was told to fail".to_string()), "{lines:?}");
    assert!(!end.ok, "{end:?}");
    assert_eq!(end.version.as_deref(), Some("0.169.0"));
    assert_eq!(end.text, "The update did not work (it ended with code 243). What it printed is above.");
    assert_eq!(calls(&npm), [["install", "-g", "@openai/codex@latest"]]);

    // npm hangs, with a child of its own: both are ended after the limit.
    updates_as(&npm, "say=reify: timing\nhang=1\n");
    let began = std::time::Instant::now();
    h.client.provider_update("codex").await.unwrap();
    until("the stand-in's child started", || cue(&npm, "child").is_file()).await;
    let child: u32 = std::fs::read_to_string(cue(&npm, "child")).unwrap().trim().parse().unwrap();
    let child = Seen::now(child);
    assert!(child.runs());
    let (_, end) = update_told(&mut h, "codex").await;
    assert!(began.elapsed() >= Duration::from_secs(3), "{:?}", began.elapsed());
    assert!(!end.ok);
    assert_eq!(
        end.text,
        "The update took longer than 3 seconds and was stopped, with everything it started."
    );
    until("the stand-in's child ended", || !child.runs()).await;
    let after = wait_version(&h, "codex", |version| !version.busy).await;
    assert_eq!(after.installed.as_deref(), Some("0.169.0"));

    // An npm that does what it says: the version read again is the new one.
    let written = cue(&codex, "version").display().to_string();
    updates_as(&npm, &format!("say=added 1 package in 2s\nto=0.170.0\nwrite={written}\n"));
    h.client.provider_update("codex").await.unwrap();
    let (lines, end) = update_told(&mut h, "codex").await;
    assert!(lines.contains(&"added 1 package in 2s".to_string()), "{lines:?}");
    assert_eq!(
        end,
        ProviderUpdateEnd { ok: true, version: Some("0.170.0".into()), text: "Updated to 0.170.0.".into() }
    );
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn winget_and_homebrew_installs_are_updated_with_their_package_managers() {
    let pages = Pages::start();
    pages.set(CLAUDE_LATEST, 200, "2.1.400");
    pages.set(CLAUDE_STABLE, 200, "2.1.380");
    pages.set(CODEX_LATEST, 200, r#"{"tag_name":"rust-v0.170.0"}"#);
    let root = scratch("managers");
    let winget = tool(&root, "winget");
    let brew = tool(&root, "brew");
    let (winget_text, brew_text) = (winget.display().to_string(), brew.display().to_string());
    let managers = [("OCTET_WINGET_BIN", winget_text.as_str()), ("OCTET_BREW_BIN", brew_text.as_str())];

    // winget: its links folder. Codex from its own installer: the newest
    // version from its channel, and its own `codex update`.
    let claude =
        program(&root.join("AppData/Local/Microsoft/WinGet/Links/claude.exe"), "2.1.326 (Claude Code)");
    let codex = program(
        &root.join(".codex/packages/standalone/0.169.0").join(format!("codex{EXE}")),
        "codex-cli 0.169.0",
    );
    let mut h = start("upkeep-winget", &pages, &claude, &codex, &managers).await;
    versions(&h, false).await;
    let found = wait_version(&h, "claude", |version| version.newest.is_some()).await;
    let way = found.update.clone().unwrap();
    assert_eq!((way.command.as_str(), way.kind.as_str()), ("winget upgrade Anthropic.ClaudeCode", "winget"));
    assert_eq!(found.newest.as_deref(), Some("2.1.400"));
    let codex_now = wait_version(&h, "codex", |version| version.newest.is_some()).await;
    assert_eq!(codex_now.newest.as_deref(), Some("0.170.0"));
    let codex_way = codex_now.update.clone().expect("a way to update Codex");
    assert_eq!((codex_way.command.as_str(), codex_way.kind.as_str()), ("codex update", "native"));
    // winget that has nothing newer yet: said so, plainly.
    updates_as(&winget, "say=No available upgrade found.\n");
    h.client.provider_update("claude").await.unwrap();
    let (lines, end) = update_told(&mut h, "claude").await;
    assert_eq!(lines, ["No available upgrade found."]);
    assert!(end.ok);
    assert_eq!(
        end.text,
        "Claude Code is still 2.1.326. The new version may not be out for this kind of install yet; try again later."
    );
    assert_eq!(calls(&winget), [["upgrade", "Anthropic.ClaudeCode"]]);
    h.finish().await;

    // Homebrew: the cask that follows the stable channel.
    let claude = program(
        &root.join("homebrew/Caskroom/claude-code/2.1.300").join(format!("claude{EXE}")),
        "2.1.300 (Claude Code)",
    );
    let mut h = start("upkeep-brew", &pages, &claude, &codex, &managers).await;
    versions(&h, false).await;
    let found = wait_version(&h, "claude", |version| version.newest.is_some()).await;
    let way = found.update.clone().unwrap();
    assert_eq!((way.command.as_str(), way.kind.as_str()), ("brew upgrade claude-code", "homebrew"));
    assert_eq!(found.newest.as_deref(), Some("2.1.380"), "the stable channel");
    let written = cue(&claude, "version").display().to_string();
    updates_as(&brew, &format!("say===> Upgrading claude-code\nto=2.1.380\nwrite={written}\n"));
    h.client.provider_update("claude").await.unwrap();
    let (lines, end) = update_told(&mut h, "claude").await;
    assert_eq!(lines.first().map(String::as_str), Some("==> Upgrading claude-code"), "{lines:?}");
    assert_eq!(end.text, "Updated to 2.1.380.");
    assert_eq!(calls(&brew), [["upgrade", "claude-code"]]);
    assert_eq!(pages.count(CLAUDE_STABLE), 1);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_claude_thread_with_background_work_is_not_put_to_rest() {
    let pages = Pages::start();
    pages.set(CLAUDE_LATEST, 200, "2.1.400");
    pages.set(CODEX_LATEST, 200, r#"{"tag_name":"rust-v0.170.0"}"#);
    let root = scratch("background-rest");
    let claude = program(&root.join(".local/bin").join(format!("claude{EXE}")), "2.1.326 (Claude Code)");
    let codex = program(&root.join("other").join(format!("codex{EXE}")), "codex-cli 0.169.0");
    let mut h = start("upkeep-bg", &pages, &claude, &codex, &[]).await;
    h.account("claude", "mine").await;

    let thread = h.thread().await;
    h.client.send(&thread, "[background]").await.unwrap();
    let events = h.turn(&thread).await;
    assert!(answer(&events).contains("Left a command running."), "{events:?}");

    // The turn finished, but Claude Code still has background work running:
    // provider_updates must treat the thread as working (not idle) and refuse to update.
    versions(&h, false).await;
    let during = wait_version(&h, "claude", |v| v.newest.is_some()).await;
    assert!(during.in_use.is_some(), "background work should keep thread in use: {during:?}");
    assert_eq!(during.idle_threads, 0, "background work must not count as idle: {during:?}");
    let refused = h.client.provider_update("claude").await.unwrap_err().to_string();
    assert!(refused.contains("is working"), "{refused}");

    // Once the background work finishes, the thread becomes idle and can be rested for an update.
    std::fs::write(h.paths.root().join("fake-background-done"), "").unwrap();
    let after = wait_version(&h, "claude", |v| v.in_use.is_none() && v.idle_threads == 1).await;
    assert!(after.in_use.is_none(), "{after:?}");
    assert_eq!(after.idle_threads, 1, "{after:?}");

    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_idle_engine_with_auto_update_providers_updates_after_the_soak_window() {
    let pages = Pages::start();
    pages.set(CLAUDE_LATEST, 200, "2.1.400");
    pages.set(CODEX_LATEST, 200, r#"{"tag_name":"rust-v0.169.0"}"#);
    let root = scratch("auto-soak");
    let claude = program(&native_claude(&root), "2.1.326 (Claude Code)");
    let codex = program(&npm_codex(&root), "codex-cli 0.169.0");
    let written = cue(&claude, "version").display().to_string();
    updates_as(&claude, &format!("say=Updating Claude Code...\nto=2.1.400\nwrite={written}\n"));

    let h = start(
        "upkeep-auto-soak",
        &pages,
        &claude,
        &codex,
        &[("OCTET_PROVIDER_SOAK_SECS", "1"), ("OCTET_PROVIDER_KEEP_SECS", "1")],
    )
    .await;
    h.account("claude", "mine").await;

    // Strictly opt-in by default: disabled until explicitly switched on.
    let mut settings = h.client.settings().await.unwrap();
    assert!(!settings.auto_update_providers, "auto_update_providers must default to false");

    // Opt in: passive check discovers installed + newest, waits the 1s soak, and
    // updates the stand-in CLI automatically without a manual ProviderUpdate request.
    settings.auto_update_providers = true;
    h.client.set_settings(settings).await.unwrap();

    let updated = wait_version(&h, "claude", |v| v.installed.as_deref() == Some("2.1.400")).await;
    assert_eq!(updated.installed.as_deref(), Some("2.1.400"));
    assert!(
        calls(&claude).iter().any(|args| args.as_slice() == ["update"]),
        "expected stand-in `claude update` to run automatically, saw {:?}",
        calls(&claude)
    );

    h.finish().await;
}
