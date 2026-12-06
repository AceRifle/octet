//! Installing a program that is not installed, after a yes (capability
//! `provider_install`). Stand-ins only: the makers' addresses are a small
//! server on this computer (or one that does not answer), their scripts are
//! the test's own, and what a script "installs" is a copy of the fake agent,
//! put where the real program lands, in a scratch home of the test's own
//! (`tests/fake-agent/src/upkeep.rs`: `install_to`). The scripts are run by
//! this computer's own shell (Windows PowerShell; `bash` or `sh`), as the
//! real ones are. No test reaches the internet, the real home or a real
//! installer.
//!
//! Where the programs are, and the addresses, are given to the engine in
//! its environment when it starts; each test sets them under one lock, so
//! tests that run at once do not start an engine with another's.

mod common;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::connect::{joined, link_in, octet_at, ok, window, Two};
use common::process::Seen;
use common::terminal::{Terminal, ENTER};
use common::*;
use octet_core::paths::Paths;
use octet_core::proto::{
    EngineFrame, Notification, ProviderUpdateEnd, ProviderUpdateProgress, ProviderVersion, Request, Response,
    UiFrame,
};

/// One engine starts at a time, with the environment its test set.
static STARTING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const EXE: &str = std::env::consts::EXE_SUFFIX;

/// What a path answers: status, type, body.
type Answer = (u16, String, String);
/// A request the stand-in was sent: its path and its headers.
type Asked = (String, HashMap<String, String>);

/// The stand-in for the makers' addresses: what each path answers, and
/// every request it was sent.
#[derive(Clone, Default)]
struct Pages {
    answers: Arc<Mutex<HashMap<String, Answer>>>,
    asked: Arc<Mutex<Vec<Asked>>>,
    port: u16,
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
        self.asked.lock().unwrap().push((path.clone(), headers));
        let (status, kind, body) = self.answers.lock().unwrap().get(&path).cloned().unwrap_or((
            404,
            "text/plain".into(),
            "not here".into(),
        ));
        let _ = write!(
            stream,
            "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nContent-Type: {kind}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        http::finish(&stream);
    }

    fn set(&self, path: &str, status: u16, kind: &str, body: &str) {
        self.answers.lock().unwrap().insert(path.to_string(), (status, kind.to_string(), body.to_string()));
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    fn count(&self, path: &str) -> usize {
        self.asked.lock().unwrap().iter().filter(|(asked, _)| asked == path).count()
    }

    fn all(&self) -> Vec<Asked> {
        self.asked.lock().unwrap().clone()
    }
}

/// The paths the makers' stand-in answers on: a script for this system.
fn script_path(provider: &str) -> String {
    format!("/{provider}/install.{}", if cfg!(windows) { "ps1" } else { "sh" })
}

/// A test's scratch folder, made empty: the user's home where programs
/// land is `home` in it.
fn scratch(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("install-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// Where each maker's installer puts its program, in the scratch home.
fn lands(root: &Path, provider: &str) -> PathBuf {
    let home = root.join("home");
    match (provider, cfg!(windows)) {
        ("claude", true) => home.join(".local/bin/claude.exe"),
        ("codex", true) => home.join("AppData/Local/Programs/OpenAI/Codex/bin/codex.exe"),
        ("antigravity", true) => home.join("AppData/Local/agy/bin/agy.exe"),
        ("antigravity", false) => home.join(".local/bin/agy"),
        (bin, _) => home.join(".local/bin").join(bin),
    }
}

/// A cue file of a copy of the fake agent (`<copy>.<what>`).
fn cue(path: &Path, what: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{what}"));
    PathBuf::from(name)
}

/// The stand-in installer for `provider`: a copy of the fake agent that
/// does what `cues` say when the script starts it with `install`, and the
/// script itself, served at [`script_path`]. The script says where it is,
/// then hands over to the copy and ends as it ends.
fn installer(root: &Path, pages: &Pages, provider: &str, cues: &str) -> PathBuf {
    let helper = root.join("tools").join(format!("{provider}-installer{EXE}"));
    std::fs::create_dir_all(helper.parent().unwrap()).unwrap();
    if !helper.exists() {
        std::fs::copy(fake_agent(), &helper).unwrap();
    }
    std::fs::write(cue(&helper, "update"), cues).unwrap();
    let _ = std::fs::remove_file(cue(&helper, "child"));
    let script = if cfg!(windows) {
        format!(
            "Write-Output \"script: $PSCommandPath\"\r\n& '{}' install\r\nexit $LASTEXITCODE\r\n",
            helper.display()
        )
    } else {
        format!("#!/bin/sh\necho \"script: $0\"\n'{}' install\nexit $?\n", helper.display())
    };
    pages.set(&script_path(provider), 200, "text/plain", &script);
    helper
}

/// The cues that install `provider`'s program at version `version`.
fn installs(root: &Path, provider: &str, version: &str) -> String {
    format!(
        "say=Setting up {provider}...\nenv=CODEX_\ninstall_to={}\ninstall_version={version}\n",
        lands(root, provider).display()
    )
}

/// The environment of an engine (and of a command run next to it) whose
/// Claude Code, Codex and Antigravity are where their installers put them,
/// and whose installers' addresses are the stand-in's.
fn environment(root: &Path, pages: &Pages) -> Vec<(String, String)> {
    vec![
        ("OCTET_CLAUDE_BIN".into(), lands(root, "claude").display().to_string()),
        ("OCTET_CODEX_BIN".into(), lands(root, "codex").display().to_string()),
        ("OCTET_AGY_BIN".into(), lands(root, "antigravity").display().to_string()),
        ("OCTET_CLAUDE_INSTALL_URL".into(), pages.url(&script_path("claude"))),
        ("OCTET_CODEX_INSTALL_URL".into(), pages.url(&script_path("codex"))),
        ("OCTET_AGY_INSTALL_URL".into(), pages.url(&script_path("antigravity"))),
        // Cursor is not installed either: Octet links to its page.
        ("OCTET_CURSOR_BIN".into(), root.join("nowhere").join(format!("agent{EXE}")).display().to_string()),
        // Variables of Codex's the engine has: none of them reaches an installer.
        ("CODEX_HOME".into(), root.join("codex-home-of-the-engine").display().to_string()),
        ("CODEX_OCTET_TEST_LEAK".into(), "leaked".into()),
    ]
}

/// Run `start` with `env` set for it, under the lock.
async fn with_env<T>(env: &[(String, String)], start: impl std::future::Future<Output = T>) -> T {
    setup(&[]);
    let _one = STARTING.lock().await;
    let usual: Vec<(String, Option<std::ffi::OsString>)> =
        env.iter().map(|(key, _)| (key.clone(), std::env::var_os(key))).collect();
    for (key, value) in env {
        std::env::set_var(key, value);
    }
    let started = start.await;
    for (key, value) in usual {
        match value {
            Some(value) => std::env::set_var(&key, value),
            None => std::env::remove_var(&key),
        }
    }
    started
}

async fn start(name: &str, env: &[(String, String)]) -> Harness {
    with_env(env, Harness::start(name)).await
}

/// Run `octet` with these arguments next to the engine of `h`, with `env`,
/// nobody at its input: (whether it succeeded, everything it printed).
fn octet_with(h: &Harness, env: &[(String, String)], args: &[&str]) -> (bool, String) {
    let mut command = std::process::Command::new(octet_binary());
    command.args(args).current_dir(&h.project).env("OCTET_HOME", h.paths.root());
    for (key, value) in env {
        command.env(key, value);
    }
    let output = command.stdin(std::process::Stdio::null()).output().expect("could not run octet");
    let said =
        format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    (output.status.success(), said)
}

async fn versions(h: &Harness) -> Vec<ProviderVersion> {
    h.client.provider_versions(false).await.unwrap()
}

/// Ask until `provider`'s entry looks the way `ready` wants.
async fn wait_version(
    h: &Harness,
    provider: &str,
    ready: impl Fn(&ProviderVersion) -> bool,
) -> ProviderVersion {
    let deadline = std::time::Instant::now() + PATIENCE;
    loop {
        let found = versions(h).await;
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

/// The lines an install printed and how it ended, as its window is told.
async fn told(h: &mut Harness, provider: &str) -> (Vec<String>, ProviderUpdateEnd) {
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

/// The script's file, as it said itself.
fn script_in(lines: &[String]) -> PathBuf {
    let said =
        lines.iter().find_map(|line| line.strip_prefix("script: ")).expect("the script said where it is");
    PathBuf::from(said.trim())
}

/// The files left in the engine's folder of installers.
fn left_over(h: &Harness) -> Vec<PathBuf> {
    std::fs::read_dir(h.paths.root().join("installers"))
        .map(|files| files.flatten().map(|file| file.path()).collect())
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_list_names_a_missing_program_with_its_makers_installer_or_its_page() {
    let pages = Pages::start();
    let root = scratch("list");
    let env = environment(&root, &pages);
    let h = start("install-list", &env).await;
    assert!(h.client.can("provider_install"));

    let claude = wait_version(&h, "claude", ProviderVersion::missing).await;
    let codex = wait_version(&h, "codex", ProviderVersion::missing).await;
    let agy = wait_version(&h, "antigravity", ProviderVersion::missing).await;
    let cursor = wait_version(&h, "cursor", ProviderVersion::missing).await;
    let (claude_way, codex_way) = (claude.install.clone().unwrap(), codex.install.clone().unwrap());
    let agy_way = agy.install.clone().unwrap();
    // The makers' own commands, as they print them; the address the engine
    // fetches (here the stand-in's); where it lands; what else it changes.
    assert_eq!(claude_way.from, pages.url(&script_path("claude")));
    assert_eq!(codex_way.from, pages.url(&script_path("codex")));
    assert_eq!(agy_way.from, pages.url(&script_path("antigravity")));
    if cfg!(windows) {
        assert_eq!(agy_way.command, "irm https://antigravity.google/cli/install.ps1 | iex");
        assert_eq!(agy_way.lands, r"%LOCALAPPDATA%\agy\bin");
        assert_eq!(
            agy_way.changes.as_deref(),
            Some(
                "It adds that folder to PATH in your shell's profile, and removes or updates old agy and \
                 antigravity aliases there."
            )
        );
    } else {
        assert_eq!(agy_way.command, "curl -fsSL https://antigravity.google/cli/install.sh | bash");
        assert_eq!(agy_way.lands, "~/.local/bin");
        assert!(agy_way.changes.as_deref().unwrap().contains("~/.local/bin to PATH"), "{agy_way:?}");
    }
    if cfg!(windows) {
        assert_eq!(claude_way.command, "irm https://claude.ai/install.ps1 | iex");
        assert_eq!(claude_way.lands, r"%USERPROFILE%\.local\bin");
        assert_eq!(
            codex_way.command,
            r#"powershell -ExecutionPolicy ByPass -c "irm https://chatgpt.com/codex/install.ps1 | iex""#
        );
        assert_eq!(codex_way.lands, r"%LOCALAPPDATA%\Programs\OpenAI\Codex\bin");
        assert_eq!(codex_way.changes.as_deref(), Some("It adds that folder to your user Path."));
    } else {
        assert_eq!(claude_way.command, "curl -fsSL https://claude.ai/install.sh | bash");
        assert_eq!(codex_way.command, "curl -fsSL https://chatgpt.com/codex/install.sh | sh");
        assert_eq!((claude_way.lands.as_str(), codex_way.lands.as_str()), ("~/.local/bin", "~/.local/bin"));
        assert!(codex_way.changes.as_deref().unwrap().contains("~/.bashrc"), "{codex_way:?}");
    }
    assert_eq!(claude_way.changes, None);
    for missing in [&claude, &codex, &agy, &cursor] {
        assert_eq!((missing.installed.as_ref(), missing.update.as_ref(), missing.busy), (None, None, false));
    }
    assert_eq!(
        (claude.page.as_ref(), codex.page.as_ref(), agy.page.as_ref()),
        (None, None, None),
        "an installer, not a link"
    );
    assert_eq!(cursor.install, None);
    assert_eq!(cursor.page.as_deref(), Some("https://cursor.com/docs/cli/installation"));
    // A program that is there (the fake agent) is not missing.
    let kimi = wait_version(&h, "kimi", |_| true).await;
    assert!(!kimi.missing(), "{kimi:?}");
    // Nothing was fetched for a list.
    assert!(pages.all().is_empty(), "{:?}", pages.all());

    // `octet account list` says them, with the command for each.
    let (worked, listed) = octet_with(&h, &env, &["account", "list"]);
    assert!(worked, "{listed}");
    let line =
        |name: &str| listed.lines().find(|line| line.trim_start().starts_with(name)).unwrap_or_default();
    assert!(
        line("Claude Code").contains("not installed: install it and sign in with: octet account add claude"),
        "{listed}"
    );
    assert!(line("Codex").contains("octet account add codex"), "{listed}");
    assert!(
        line("Antigravity")
            .contains("not installed: install it and sign in with: octet account add antigravity"),
        "{listed}"
    );
    assert!(
        line("Cursor").contains("not installed: see https://cursor.com/docs/cli/installation"),
        "{listed}"
    );
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_install_runs_the_makers_script_and_the_program_is_found_at_once() {
    let pages = Pages::start();
    let root = scratch("install");
    let env = environment(&root, &pages);
    let mut h = start("install-claude", &env).await;
    wait_version(&h, "claude", ProviderVersion::missing).await;
    let helper = installer(
        &root,
        &pages,
        "claude",
        &format!("wait_ms=1500\n{}", installs(&root, "claude", "2.1.400 (Claude Code)")),
    );

    h.client.provider_install("claude").await.unwrap();
    // Held while it runs: busy, and asked again it is refused.
    let busy = wait_version(&h, "claude", |version| version.busy).await;
    assert!(busy.missing(), "{busy:?}");
    let again = h.client.provider_install("claude").await.unwrap_err().to_string();
    assert_eq!(again, "Claude Code is being installed already.");
    let update = h.client.provider_update("claude").await.unwrap_err().to_string();
    assert_eq!(update, "Claude Code is being installed. Update it when that has finished.");

    let (lines, end) = told(&mut h, "claude").await;
    assert!(lines.contains(&"Setting up claude...".to_string()), "{lines:?}");
    assert!(lines.iter().any(|line| line.starts_with("Installed to ")), "{lines:?}");
    assert_eq!(
        end,
        ProviderUpdateEnd {
            ok: true,
            version: Some("2.1.400".into()),
            text: "Installed Claude Code 2.1.400.".into()
        }
    );
    // Claude Code's installer gets no variable of Codex's.
    assert!(!lines.iter().any(|line| line.starts_with("env: ")), "{lines:?}");
    // The script was run from a file of Octet's own, which is gone now.
    let script = script_in(&lines);
    assert!(script.starts_with(h.paths.root().join("installers")), "{script:?}");
    assert!(!script.exists(), "the script was left at {script:?}");
    assert!(left_over(&h).is_empty(), "{:?}", left_over(&h));
    // Fetched once, plainly, naming Octet.
    assert_eq!(pages.count(&script_path("claude")), 1);
    for (_, headers) in pages.all() {
        assert_eq!(headers.get("user-agent"), Some(&format!("Octet/{}", octet_core::version())));
        for secret in ["cookie", "authorization", "x-api-key"] {
            assert!(!headers.contains_key(secret), "{headers:?}");
        }
    }

    // Found where it landed, without a restart, with its version.
    let found = wait_version(&h, "claude", |version| version.installed.is_some()).await;
    assert_eq!(found.installed.as_deref(), Some("2.1.400"));
    assert!(!found.missing() && !found.busy, "{found:?}");
    if cfg!(windows) {
        // Where Anthropic's installer puts it: its own update command.
        let way = found.update.clone().expect("a way to update it");
        assert_eq!((way.command.as_str(), way.kind.as_str()), ("claude update", "native"));
    }
    assert!(lands(&root, "claude").is_file());
    // And it is there now: not again.
    let refused = h.client.provider_install("claude").await.unwrap_err().to_string();
    assert_eq!(refused, "Claude Code is installed already.");
    assert_eq!(pages.count(&script_path("claude")), 1);
    // A thread can use it now.
    h.account("claude", "work").await;
    let thread = h.thread().await;
    h.client.send(&thread, "hello there").await.unwrap();
    assert!(answer(&h.turn(&thread).await).contains("hello there"));
    let _ = helper;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn codexs_installer_is_told_not_to_ask_and_gets_no_other_variable_of_codexs() {
    let pages = Pages::start();
    let root = scratch("codex");
    let env = environment(&root, &pages);
    let mut h = start("install-codex", &env).await;
    installer(&root, &pages, "codex", &installs(&root, "codex", "codex-cli 0.172.0"));
    h.client.provider_install("codex").await.unwrap();
    let (lines, end) = told(&mut h, "codex").await;
    assert_eq!(end.text, "Installed Codex 0.172.0.", "{lines:?}");
    // `CODEX_NON_INTERACTIVE=1`, set after the scrub; the engine's own
    // `CODEX_HOME` and the rest of `CODEX_*` are not passed on.
    let codex_env: Vec<&String> = lines.iter().filter(|line| line.starts_with("env: ")).collect();
    assert_eq!(codex_env, ["env: CODEX_NON_INTERACTIVE=1"], "{lines:?}");
    let found = wait_version(&h, "codex", |version| version.installed.is_some()).await;
    assert_eq!(found.installed.as_deref(), Some("0.172.0"));
    if cfg!(windows) {
        // In OpenAI's own folder, which Octet looks in: `codex update`.
        let way = found.update.clone().expect("a way to update it");
        assert_eq!((way.command.as_str(), way.kind.as_str()), ("codex update", "native"));
    }
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn antigravity_is_installed_with_googles_own_installer_after_asking() {
    let pages = Pages::start();
    let root = scratch("antigravity");
    let env = environment(&root, &pages);
    let mut h = start("install-antigravity", &env).await;
    wait_version(&h, "antigravity", ProviderVersion::missing).await;
    installer(&root, &pages, "antigravity", &installs(&root, "antigravity", "1.5.17"));

    // At a terminal: Google's own installer, its command word for word,
    // where it comes from and where it lands; "n" installs nothing.
    let open = |args: &'static [&'static str]| {
        Terminal::open_sized(&h, 60, 200, |command| {
            command.args(args);
            for (key, value) in &env {
                command.env(key, value);
            }
        })
    };
    let mut terminal = open(&["account", "add", "antigravity"]);
    let question = terminal.see_all(&["Install it now? [Y/n]"]);
    assert!(question.contains("Antigravity is not installed on this computer."), "{question}");
    assert!(question.contains("Google's own installer"), "{question}");
    let (command, folder) = if cfg!(windows) {
        ("irm https://antigravity.google/cli/install.ps1 | iex", r"%LOCALAPPDATA%\agy\bin")
    } else {
        ("curl -fsSL https://antigravity.google/cli/install.sh | bash", "~/.local/bin")
    };
    assert!(question.contains(command), "{question}");
    assert!(
        question.contains(&format!("It is fetched from {}", pages.url(&script_path("antigravity")))),
        "{question}"
    );
    assert!(question.contains(&format!("Antigravity lands in {folder}.")), "{question}");
    assert!(question.contains("without administrator rights"), "{question}");
    terminal.press("n");
    terminal.press(ENTER);
    terminal.see("Antigravity was not installed, so no account was added.");
    assert_eq!(terminal.closed(), 1);
    // Nobody to ask: nothing either.
    let (worked, said) = octet_with(&h, &env, &["account", "add", "antigravity"]);
    assert!(!worked && said.contains("octet account add antigravity --install"), "{said}");
    assert_eq!(pages.count(&script_path("antigravity")), 0, "nothing was fetched");

    // The app's yes: Google's script runs, the program is found at once,
    // and its version is read from its own `--version` this once.
    h.client.provider_install("antigravity").await.unwrap();
    let (lines, end) = told(&mut h, "antigravity").await;
    assert!(lines.contains(&"Setting up antigravity...".to_string()), "{lines:?}");
    assert_eq!(
        end,
        ProviderUpdateEnd {
            ok: true,
            version: Some("1.5.17".into()),
            text: "Installed Antigravity 1.5.17.".into()
        }
    );
    // Its script gets nothing set for it.
    assert!(!lines.iter().any(|line| line.starts_with("env: ")), "{lines:?}");
    let script = script_in(&lines);
    assert!(script.starts_with(h.paths.root().join("installers")) && !script.exists(), "{script:?}");
    assert!(lands(&root, "antigravity").is_file());
    let found = wait_version(&h, "antigravity", |version| !version.missing() && !version.busy).await;
    // It updates itself: no version kept, no update offered.
    assert_eq!((found.installed.as_ref(), found.update.as_ref()), (None, None), "{found:?}");
    assert_eq!(
        h.client.provider_install("antigravity").await.unwrap_err().to_string(),
        "Antigravity is installed already."
    );
    assert_eq!(pages.count(&script_path("antigravity")), 1);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_install_is_refused_with_one_sentence_and_one_under_way_can_be_stopped() {
    let pages = Pages::start();
    let root = scratch("refused");
    let mut env = environment(&root, &pages);
    // Codex's address answers nobody.
    env.retain(|(key, _)| key != "OCTET_CODEX_INSTALL_URL");
    env.push(("OCTET_CODEX_INSTALL_URL".into(), "http://127.0.0.1:9/codex/install".into()));
    let mut h = start("install-refused", &env).await;
    wait_version(&h, "claude", ProviderVersion::missing).await;
    let refused = |result: anyhow::Result<()>| result.unwrap_err().to_string();

    // A program Octet does not install, and one it does not know.
    assert_eq!(
        refused(h.client.provider_install("cursor").await),
        "Octet does not install Cursor itself. Install it from https://cursor.com/docs/cli/installation"
    );
    assert_eq!(
        refused(h.client.provider_install("nobody").await),
        "Octet does not know a subscription called `nobody`."
    );
    // One that is installed (Kimi Code is the fake agent) and has no installer.
    assert!(refused(h.client.provider_install("kimi").await).starts_with("Octet does not install Kimi Code"));
    // An address that does not answer.
    assert_eq!(
        refused(h.client.provider_install("codex").await),
        "Octet could not fetch Codex's installer from http://127.0.0.1:9/codex/install: it did not answer."
    );
    // An address that answers a web page, or an error.
    let from = pages.url(&script_path("claude"));
    pages.set(
        &script_path("claude"),
        200,
        "text/plain",
        "<!DOCTYPE html>\n<html><body>Sign in</body></html>",
    );
    assert_eq!(
        refused(h.client.provider_install("claude").await),
        format!("Octet could not fetch Claude Code's installer from {from}: it answered with a web page, not a script.")
    );
    pages.set(&script_path("claude"), 200, "text/html; charset=utf-8", "echo hello");
    assert_eq!(
        refused(h.client.provider_install("claude").await),
        format!("Octet could not fetch Claude Code's installer from {from}: it answered with a web page, not a script.")
    );
    pages.set(&script_path("claude"), 404, "text/plain", "not here");
    assert_eq!(
        refused(h.client.provider_install("claude").await),
        format!("Octet could not fetch Claude Code's installer from {from}: it answered 404 Not Found.")
    );
    // Nothing was run or kept, and it is not held.
    assert!(left_over(&h).is_empty(), "{:?}", left_over(&h));
    let after = wait_version(&h, "claude", |version| !version.busy).await;
    assert!(after.missing(), "{after:?}");

    // One under way, whose script hangs with a child of its own: stopped,
    // with everything it started.
    let helper = installer(&root, &pages, "claude", "say=Downloading...\nhang=1\n");
    h.client.provider_install("claude").await.unwrap();
    until("the stand-in's child started", || cue(&helper, "child").is_file()).await;
    let child: u32 = std::fs::read_to_string(cue(&helper, "child")).unwrap().trim().parse().unwrap();
    let child = Seen::now(child);
    assert!(child.runs());
    h.client.provider_install_cancel("claude").await.unwrap();
    let (lines, end) = told(&mut h, "claude").await;
    assert!(lines.contains(&"Downloading...".to_string()), "{lines:?}");
    assert_eq!(
        end,
        ProviderUpdateEnd {
            ok: false,
            version: None,
            text: "The install was stopped, with everything it started.".into()
        }
    );
    until("the stand-in's child ended", || !child.runs()).await;
    let script = script_in(&lines);
    until("the script's file is gone", || !script.exists()).await;
    assert!(left_over(&h).is_empty(), "{:?}", left_over(&h));
    // Stopping again stops nothing, and says nothing against it.
    h.client.provider_install_cancel("claude").await.unwrap();
    let after = wait_version(&h, "claude", |version| !version.busy).await;
    assert!(after.missing(), "{after:?}");

    // A script that fails: its words, and its code.
    installer(&root, &pages, "claude", "say=Something went wrong\nfail=3\n");
    h.client.provider_install("claude").await.unwrap();
    let (lines, end) = told(&mut h, "claude").await;
    assert!(lines.contains(&"Something went wrong".to_string()), "{lines:?}");
    assert!(lines.contains(&"Error: the stand-in was told to fail".to_string()), "{lines:?}");
    assert_eq!(end.text, "The install did not work (it ended with code 3). What it printed is above.");
    assert!(!end.ok);
    // One that ends well without putting the program anywhere.
    installer(&root, &pages, "claude", "say=All done\n");
    h.client.provider_install("claude").await.unwrap();
    let (_, end) = told(&mut h, "claude").await;
    assert_eq!(
        end.text,
        "The installer ended, but Octet did not find Claude Code afterwards. What it printed is above."
    );
    assert!(!end.ok);
    assert!(left_over(&h).is_empty(), "{:?}", left_over(&h));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn octet_quitting_stops_an_install_with_everything_it_started() {
    let pages = Pages::start();
    let root = scratch("quit");
    let env = environment(&root, &pages);
    let mut h = start("install-quit", &env).await;
    let helper = installer(&root, &pages, "codex", "say=Downloading...\nhang=1\n");
    h.client.provider_install("codex").await.unwrap();
    until("the stand-in's child started", || cue(&helper, "child").is_file()).await;
    let child: u32 = std::fs::read_to_string(cue(&helper, "child")).unwrap().trim().parse().unwrap();
    let child = Seen::now(child);
    h.client.request(Request::Quit {}).await.unwrap();
    let (lines, end) = told(&mut h, "codex").await;
    assert_eq!(end.text, "The install was stopped, with everything it started.", "{lines:?}");
    until("the stand-in's child ended", || !child.runs()).await;
    let script = script_in(&lines);
    until("the script's file is gone", || !script.exists()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn account_add_asks_before_it_installs_and_then_signs_in() {
    let pages = Pages::start();
    let root = scratch("ask");
    let env = environment(&root, &pages);
    let h = start("install-ask", &env).await;
    installer(&root, &pages, "claude", &installs(&root, "claude", "2.1.400 (Claude Code)"));
    installer(&root, &pages, "codex", &installs(&root, "codex", "codex-cli 0.172.0"));

    // Nobody to ask: the hint, as before, and how to say yes in advance.
    let (worked, said) = octet_with(&h, &env, &["account", "add", "claude"]);
    assert!(!worked, "{said}");
    // First what was not found (here the test's own place for it), as before.
    assert!(said.contains(&lands(&root, "claude").display().to_string()), "{said}");
    assert!(said.contains("Nobody is here to say yes."), "{said}");
    assert!(said.contains("octet account add claude --install"), "{said}");
    assert_eq!(pages.count(&script_path("claude")), 0, "nothing was fetched");

    // At a terminal, "n": not installed, the hint, no account.
    let open = |args: &'static [&'static str]| {
        Terminal::open_sized(&h, 60, 200, |command| {
            command.args(args);
            for (key, value) in &env {
                command.env(key, value);
            }
        })
    };
    let mut terminal = open(&["account", "add", "claude"]);
    let question = terminal.see_all(&["Install it now? [Y/n]"]);
    assert!(question.contains("Claude Code is not installed on this computer."), "{question}");
    assert!(question.contains("Anthropic's own installer"), "{question}");
    let command = if cfg!(windows) {
        "irm https://claude.ai/install.ps1 | iex"
    } else {
        "curl -fsSL https://claude.ai/install.sh | bash"
    };
    assert!(question.contains(command), "{question}");
    assert!(
        question.contains(&format!("It is fetched from {}", pages.url(&script_path("claude")))),
        "{question}"
    );
    assert!(question.contains("without administrator rights"), "{question}");
    terminal.press("n");
    terminal.press(ENTER);
    terminal.see("Claude Code was not installed, so no account was added.");
    assert_eq!(terminal.closed(), 1);
    assert_eq!(pages.count(&script_path("claude")), 0, "nothing was fetched");

    // At a terminal, Enter: installed, what it printed shown, then the sign-in.
    let mut terminal = open(&["account", "add", "claude"]);
    terminal.see("Install it now? [Y/n]");
    terminal.press(ENTER);
    terminal.see("Setting up claude...");
    terminal.see("Installed Claude Code 2.1.400.");
    terminal.see("Connected Claude Code account");
    assert_eq!(terminal.closed(), 0, "{}", terminal.contents());

    // `--install`: yes in advance, also with nobody to ask.
    let (worked, said) = octet_with(&h, &env, &["account", "add", "codex", "--install"]);
    assert!(worked, "{said}");
    assert!(said.contains("OpenAI's own installer"), "{said}");
    assert!(said.contains("Installed Codex 0.172.0."), "{said}");
    assert!(said.contains("Connected Codex account"), "{said}");
    let accounts = h.client.accounts().await.unwrap();
    assert_eq!(accounts.len(), 2, "{accounts:?}");
    // Installed: nothing is asked any more.
    let (worked, said) = octet_with(&h, &env, &["account", "add", "codex", "--label", "second"]);
    assert!(worked && !said.contains("Install it"), "{said}");
    assert_eq!(pages.count(&script_path("codex")), 1);
    h.finish().await;
}

// ───────────────────────── from another device ─────────────────────────

/// A window on another device, through Connect.
struct Remote {
    channel: octet_connect::Channel,
    next_id: u64,
    progress: Vec<ProviderUpdateProgress>,
}

impl Remote {
    async fn open(session: &octet_connect::Session, machine: &str) -> Remote {
        session.up().await.expect("the session did not come up");
        let channel = session.open(machine).await.expect("the machine was not opened");
        Remote { channel, next_id: 100, progress: Vec::new() }
    }

    async fn frame(&mut self) -> EngineFrame {
        loop {
            let text = tokio::time::timeout(PATIENCE, self.channel.next())
                .await
                .unwrap_or_else(|_| panic!("nothing came through the channel for {PATIENCE:?}"))
                .expect("the channel closed");
            if let Ok(frame) = serde_json::from_str(&text) {
                return frame;
            }
        }
    }

    async fn ask(&mut self, req: Request) -> Result<Response, String> {
        self.next_id += 1;
        let id = self.next_id;
        self.channel.send(&UiFrame { id, req, request_id: None }).expect("the channel is closed");
        loop {
            match self.frame().await {
                EngineFrame::Response { id: answered, ok, err } if answered == id => {
                    return ok.ok_or_else(|| err.unwrap_or_default());
                }
                EngineFrame::Notify(Notification::ProviderUpdate(progress)) => self.progress.push(progress),
                _ => {}
            }
        }
    }

    /// The lines of `provider`'s install and how it ended.
    async fn told(&mut self, provider: &str) -> (Vec<String>, ProviderUpdateEnd) {
        let mut lines = Vec::new();
        loop {
            while !self.progress.is_empty() {
                let progress = self.progress.remove(0);
                if progress.provider != provider {
                    continue;
                }
                lines.extend(progress.lines);
                if let Some(end) = progress.end {
                    return (lines, end);
                }
            }
            if let EngineFrame::Notify(Notification::ProviderUpdate(progress)) = self.frame().await {
                self.progress.push(progress);
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn another_device_may_install_when_it_may_act_and_not_when_it_may_only_look() {
    let pages = Pages::start();
    let root = scratch("connect");
    let env = environment(&root, &pages);
    let two = with_env(&env, Two::start("install-connect")).await;
    let (s, p) = (&two.s, &two.p);
    installer(&root, &pages, "codex", &installs(&root, "codex", "codex-cli 0.172.0"));

    // A phone that may only look.
    let phone = s.scratch().join("phone-home");
    std::fs::create_dir_all(&phone).unwrap();
    let paired = ok(s, &["connect", "pair", "--look"]).await;
    let (joined_it, said) =
        octet_at(&phone, &phone, &["connect", "join", &link_in(&paired), "--name", "Phone", "--window-only"])
            .await;
    assert!(joined_it, "{said}");
    let phone_paths = Paths::at(&phone);
    let phone_session = window(&phone_paths);
    let mut looking = Remote::open(&phone_session, &two.server).await;
    // It sees what is missing...
    let Ok(Response::ProviderVersions { .. }) = looking.ask(Request::ProviderVersions { fresh: false }).await
    else {
        panic!("a device that may look could not see the programs")
    };
    // ...and may not install, update or stop anything.
    for asked in [
        Request::ProviderInstall { provider: "codex".into() },
        Request::ProviderInstall { provider: "antigravity".into() },
        Request::ProviderUpdate { provider: "claude".into() },
        Request::ProviderInstallCancel { provider: "codex".into() },
    ] {
        assert_eq!(looking.ask(asked).await.unwrap_err(), "This device may only look at Server.");
    }
    assert_eq!(pages.count(&script_path("codex")), 0);
    assert_eq!(pages.count(&script_path("antigravity")), 0);

    // The PC, which may do everything: installed on the server, told there.
    let pc = window(&p.paths);
    let mut acting = Remote::open(&pc, &two.server).await;
    let asked = acting.ask(Request::ProviderInstall { provider: "codex".into() }).await;
    assert!(matches!(asked, Ok(Response::Ok)), "{asked:?}");
    let (lines, end) = acting.told("codex").await;
    assert!(lines.contains(&"Setting up codex...".to_string()), "{lines:?}");
    assert_eq!(end.text, "Installed Codex 0.172.0.");
    assert!(lands(&root, "codex").is_file());
    // Antigravity, with Google's installer, the same way.
    installer(&root, &pages, "antigravity", &installs(&root, "antigravity", "1.5.17"));
    let asked = acting.ask(Request::ProviderInstall { provider: "antigravity".into() }).await;
    assert!(matches!(asked, Ok(Response::Ok)), "{asked:?}");
    let (lines, end) = acting.told("antigravity").await;
    assert!(lines.contains(&"Setting up antigravity...".to_string()), "{lines:?}");
    assert_eq!(end.text, "Installed Antigravity 1.5.17.");
    assert!(lands(&root, "antigravity").is_file());
    // Stopping is for it too (nothing runs now: nothing to stop).
    let stopped = acting.ask(Request::ProviderInstallCancel { provider: "codex".into() }).await;
    assert!(matches!(stopped, Ok(Response::Ok)), "{stopped:?}");
    let _ = joined(&s.paths);
    drop(acting);
    drop(pc);
    drop(looking);
    drop(phone_session);
    two.finish().await;
}
