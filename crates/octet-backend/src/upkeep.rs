//! Keeping the subscriptions' programs up to date (capability
//! `provider_updates`): which version is installed, the newest one its
//! maker has out, and the command that updates it.
//!
//! How a program was installed is told from where its file is, by T3
//! Code's rules (`maintenanceResolver.ts`): the maker's own installer, npm,
//! winget, Homebrew, or something Octet does not update (another package
//! manager, or a place it cannot tell). Only what the maker documents is
//! run (the facts are in `provider::Upkeep`); a program installed any other
//! way gets no command. Nothing here is elevated, asks for an account, or
//! sends a key or a cookie.
//!
//! A program that is missing can be installed with its maker's own
//! installer (capability `provider_install`, see `prepare_install`).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use anyhow::{anyhow, Context, Result};
use regex::Regex;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

use crate::process::{self, Program};
use crate::provider::ProviderSpec;

/// Where npm's registry is (`OCTET_NPM_REGISTRY_URL` in a debug build).
const NPM_REGISTRY: &str = "https://registry.npmjs.org";
/// The most of a page about the newest version that is read.
const MOST_PAGE: usize = 64 * 1024;
/// The most of what `--version` prints that is read.
const MOST_VERSION_TEXT: u64 = 16 * 1024;
/// The longest line of an update's output that is passed on, in characters.
const LONGEST_LINE: usize = 2000;

/// How a program was installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Install {
    /// By its maker's own installer (Claude Code's native install, Codex's
    /// standalone one).
    Native,
    /// With npm, into the global folder `prefix`.
    Npm { prefix: PathBuf },
    /// With winget.
    Winget,
    /// As the Homebrew cask `cask`, which follows the maker's `channel`;
    /// `prefix` is Homebrew's own folder.
    Homebrew { cask: String, channel: &'static str, prefix: PathBuf },
    /// Another way (a package manager Octet does not update), or one it
    /// cannot tell.
    Other,
}

/// A provider's program as it is installed here.
#[derive(Clone, Debug)]
pub struct Found {
    /// Its file, as it was found (on `PATH`, or where its variable says).
    pub path: PathBuf,
    /// What starts it.
    pub program: Program,
    pub install: Install,
    /// What its version is kept by: it is read again when this changes.
    pub stamp: Stamp,
}

/// The files of an install and when each was last changed: a new version
/// changes at least one of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamp(Vec<(PathBuf, Option<SystemTime>, Option<SystemTime>, u64)>);

impl Stamp {
    /// A stable, serializable fingerprint of this install's files so cached
    /// model catalogs can tell when a vendor CLI was updated outside Octet.
    pub fn signature(&self) -> String {
        use std::fmt::Write as _;
        let mut out = String::new();
        let fmt_time = |time: Option<SystemTime>, out: &mut String| match time
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        {
            Some(d) => {
                let _ = write!(out, "{}.{}", d.as_secs(), d.subsec_nanos());
            }
            None => out.push('-'),
        };
        for (index, (path, modified, created, len)) in self.0.iter().enumerate() {
            if index > 0 {
                out.push('\n');
            }
            let _ = write!(out, "{}|", path.to_string_lossy());
            fmt_time(*modified, &mut out);
            out.push('|');
            fmt_time(*created, &mut out);
            let _ = write!(out, "|{len}");
        }
        out
    }
}

/// Find `spec`'s program and tell how it was installed. None when it is not
/// installed.
pub fn find(spec: &ProviderSpec) -> Option<Found> {
    let path = if spec.is_acp() && !spec.acp_bin.is_empty() {
        process::locate_acp(spec).ok()?
    } else {
        process::locate(spec).ok()?
    };
    if process::is_macos_app_bundle_or_target(&path) {
        return None;
    }
    let program = process::resolve(path.clone());
    let real = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
    let install = classify(spec, &path, &real, &|file| file.is_file());
    let stamp = stamp(&path, &program);
    Some(Found { path, program, install, stamp })
}

/// The stamp of an install: its file, the file that file leads to, and the
/// script an npm wrapper starts, with the folder each is in (an npm
/// package's files keep the date of its archive; its folder is made anew).
pub fn stamp(found: &Path, program: &Program) -> Stamp {
    let mut files = vec![found.to_path_buf()];
    if let Ok(real) = std::fs::canonicalize(found) {
        files.push(real);
    }
    files.push(program.exe.clone());
    if let Some(script) = program.prefix_args.first() {
        files.push(PathBuf::from(script));
    }
    let mut seen: Vec<(PathBuf, Option<SystemTime>, Option<SystemTime>, u64)> = Vec::new();
    for file in files {
        for place in [Some(file.clone()), file.parent().map(Path::to_path_buf)].into_iter().flatten() {
            if seen.iter().any(|(known, ..)| known == &place) {
                continue;
            }
            let meta = std::fs::metadata(&place).ok();
            let modified = meta.as_ref().and_then(|meta| meta.modified().ok());
            let created = meta.as_ref().and_then(|meta| meta.created().ok());
            seen.push((place, modified, created, meta.map_or(0, |meta| meta.len())));
        }
    }
    Stamp(seen)
}

/// A path as the rules below read it (forward slashes, lower case), and as
/// it was written (forward slashes).
struct Place {
    plain: String,
    written: String,
}

impl Place {
    fn of(path: &Path) -> Self {
        let written = path.to_string_lossy().replace('\\', "/");
        Place { plain: written.to_lowercase(), written }
    }

    /// The part before `at` of the plain path, as it was written.
    fn before(&self, at: usize) -> PathBuf {
        let text = if self.written.len() == self.plain.len() { &self.written } else { &self.plain };
        PathBuf::from(text.get(..at).unwrap_or(&self.plain[..at]))
    }
}

/// Tell how a program was installed from where its file is (`found`) and
/// the file that leads to (`real`). `is_file` looks at the disk (an npm
/// install on Windows is told by the package next to its wrapper).
pub fn classify(spec: &ProviderSpec, found: &Path, real: &Path, is_file: &dyn Fn(&Path) -> bool) -> Install {
    let Some(upkeep) = &spec.upkeep else { return Install::Other };
    let places = [Place::of(found), Place::of(real)];
    let any = |test: &dyn Fn(&str) -> bool| places.iter().any(|place| test(&place.plain));

    // Winget: its links folder, or the package's own folder (T3 Code).
    if !upkeep.winget_id.is_empty() {
        let package = regex::escape(&upkeep.winget_id.to_lowercase());
        let pattern = format!(
            r"/microsoft/winget/(?:links|packages/{package}_[^/]+)/{}\.exe$",
            regex::escape(&spec.bin.to_lowercase())
        );
        if let Ok(winget) = Regex::new(&pattern) {
            if any(&|place| winget.is_match(place)) {
                return Install::Winget;
            }
        }
    }
    // Package managers Octet does not update (T3 Code leaves them to the
    // person too): Chocolatey, mise, Nix, Bun, pnpm, Yarn, Volta.
    const OTHERS: [&str; 13] = [
        "/chocolatey/",
        "/mise/installs/",
        "/.local/share/mise/",
        "/nix/store/",
        "/.nix-profile/",
        "/.bun/",
        "/pnpm/",
        "/.pnpm/",
        "/yarn/global/",
        "/yarn/data/global/",
        "/.yarn/",
        "/.volta/",
        "/volta/",
    ];
    if any(&|place| OTHERS.iter().any(|other| place.contains(other))) {
        return Install::Other;
    }
    // Homebrew: `<prefix>/Caskroom/<cask>/<version>/…`; only a cask the
    // maker names.
    static BREW: OnceLock<Regex> = OnceLock::new();
    let brew =
        BREW.get_or_init(|| Regex::new(r"^(.*)/(cellar|caskroom)/([^/]+)/[^/]+/").expect("a valid pattern"));
    for place in &places {
        if let Some(found) = brew.captures(&place.plain) {
            let cask = &found[3];
            return match upkeep.brew_casks.iter().find(|(name, _)| *name == cask) {
                Some(&(name, channel)) if &found[2] == "caskroom" => Install::Homebrew {
                    cask: name.to_string(),
                    channel,
                    prefix: place.before(found[1].len()),
                },
                _ => Install::Other,
            };
        }
    }
    // npm: `<prefix>/lib/node_modules/<package>/…`, or on Windows the
    // package next to the wrapper (`%APPDATA%\npm\node_modules\<package>`).
    if !upkeep.npm_package.is_empty() {
        let package = upkeep.npm_package.to_lowercase();
        let marker = format!("/lib/node_modules/{package}/");
        for place in &places {
            if let Some(at) = place.plain.rfind(&marker) {
                if !place.plain[..at].contains("/node_modules/") {
                    return Install::Npm { prefix: place.before(at) };
                }
            }
        }
        if let Some(dir) = found.parent() {
            let manifest = package.split('/').fold(dir.join("node_modules"), |path, part| path.join(part));
            if is_file(&manifest.join("package.json")) {
                return Install::Npm { prefix: dir.to_path_buf() };
            }
        }
    }
    // The maker's own installer: where it puts the program (Claude Code's
    // `~/.local/bin/claude.exe`, Codex's `/packages/standalone/`).
    let bin = spec.bin.to_lowercase();
    let marks: Vec<String> = upkeep.own_install.iter().map(|mark| mark.replace("{bin}", &bin)).collect();
    if any(&|place| marks.iter().any(|mark| place.contains(mark.as_str()))) {
        return Install::Native;
    }
    Install::Other
}

/// A program that runs: one of the provider's own, or a package manager
/// found when it is needed.
#[derive(Clone, Debug)]
enum Tool {
    Program(Program),
    /// `name` on `PATH`, `near` first when it is there, or what the
    /// variable `env` names (in a debug build, for the tests).
    Named {
        name: &'static str,
        env: &'static str,
        near: Option<PathBuf>,
    },
}

/// The command that updates an install, as its maker documents it.
#[derive(Clone, Debug)]
pub struct Way {
    /// What runs, word for word, as it is shown to the person.
    pub shown: String,
    /// `native`, `npm`, `winget` or `homebrew` (`installer` for an install).
    pub kind: &'static str,
    tool: Tool,
    args: Vec<OsString>,
    /// Variables set after the scrub.
    env: Vec<(&'static str, &'static str)>,
}

/// How `found` is updated; None when its maker documents no way Octet runs.
pub fn way(spec: &ProviderSpec, found: &Found) -> Option<Way> {
    let upkeep = spec.upkeep.as_ref()?;
    let (kind, tool, args): (&'static str, Tool, Vec<String>) = match &found.install {
        Install::Native if !upkeep.self_update.is_empty() => (
            "native",
            Tool::Program(found.program.clone()),
            upkeep.self_update.iter().map(|arg| arg.to_string()).collect(),
        ),
        Install::Npm { prefix } if !upkeep.npm_package.is_empty() => {
            let near = if cfg!(windows) { prefix.join("npm.cmd") } else { prefix.join("bin").join("npm") };
            (
                "npm",
                Tool::Named { name: "npm", env: "OCTET_NPM_BIN", near: Some(near) },
                vec!["install".into(), "-g".into(), format!("{}@latest", upkeep.npm_package)],
            )
        }
        Install::Winget if !upkeep.winget_id.is_empty() => (
            "winget",
            Tool::Named { name: "winget", env: "OCTET_WINGET_BIN", near: None },
            vec!["upgrade".into(), upkeep.winget_id.into()],
        ),
        Install::Homebrew { cask, prefix, .. } => (
            "homebrew",
            Tool::Named { name: "brew", env: "OCTET_BREW_BIN", near: Some(prefix.join("bin").join("brew")) },
            vec!["upgrade".into(), cask.clone()],
        ),
        _ => return None,
    };
    let first = match &tool {
        Tool::Program(_) => spec.bin,
        Tool::Named { name, .. } => name,
    };
    let shown = std::iter::once(first.to_string()).chain(args.iter().cloned()).collect::<Vec<_>>().join(" ");
    Some(Way { shown, kind, tool, args: args.into_iter().map(OsString::from).collect(), env: Vec::new() })
}

/// What the newest version is read from, and how.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Source {
    pub url: String,
    read: Reading,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Reading {
    /// The page is the version alone.
    Plain,
    /// JSON whose `tag_name` is the version after this text.
    Tag(&'static str),
    /// npm's JSON for one version, `version`.
    Npm,
}

/// Where the newest version of `found`'s kind of install is read; None for
/// an install Octet does not update.
pub fn source(spec: &ProviderSpec, install: &Install) -> Option<Source> {
    source_with(spec, install, debug_env)
}

/// [`source`], with the tests' stand-in addresses read by `env` (the tests
/// give one that reads none, to see the makers' own addresses even inside
/// the fence of `.cargo/config.toml`).
fn source_with(spec: &ProviderSpec, install: &Install, env: fn(&str) -> Option<String>) -> Option<Source> {
    let upkeep = spec.upkeep.as_ref()?;
    let releases = |channel: &str| {
        let address = env(upkeep.releases_env).unwrap_or_else(|| upkeep.releases.to_string());
        (!address.is_empty()).then(|| Source {
            url: address.replace("{channel}", channel),
            read: if upkeep.tag_prefix.is_empty() { Reading::Plain } else { Reading::Tag(upkeep.tag_prefix) },
        })
    };
    match install {
        // (Claude Code's own channel is `latest` unless its settings say
        // otherwise; Octet does not read the person's settings.)
        Install::Native | Install::Winget => releases("latest"),
        Install::Homebrew { channel, .. } => releases(channel),
        Install::Npm { .. } if !upkeep.npm_package.is_empty() => {
            let registry = env("OCTET_NPM_REGISTRY_URL").unwrap_or_else(|| NPM_REGISTRY.to_string());
            let package = upkeep.npm_package.replace('@', "%40").replace('/', "%2F");
            Some(Source {
                url: format!("{}/{package}/latest", registry.trim_end_matches('/')),
                read: Reading::Npm,
            })
        }
        _ => None,
    }
}

/// The value of `name`, in a debug build only (for the tests' stand-ins).
fn debug_env(name: &str) -> Option<String> {
    #[cfg(debug_assertions)]
    if !name.is_empty() {
        if let Some(value) = std::env::var(name).ok().filter(|value| !value.is_empty()) {
            return Some(value);
        }
    }
    let _ = name;
    None
}

/// Whether `text` is a version as the makers write them: `2.1.400`, maybe
/// with a pre-release (`0.170.0-alpha.1`).
pub fn is_version(text: &str) -> bool {
    static VERSION: OnceLock<Regex> = OnceLock::new();
    let version =
        VERSION.get_or_init(|| Regex::new(r"^\d+\.\d+\.\d+(?:-[0-9A-Za-z.]+)?$").expect("a valid pattern"));
    text.len() <= 64 && version.is_match(text)
}

/// The version in what `--version` printed: the first thing that looks
/// like one, of three numbers as both makers write theirs
/// (`2.1.332 (Claude Code)`, `codex-cli 0.169.0`).
pub fn version_in(text: &str) -> Option<String> {
    static FIRST: OnceLock<Regex> = OnceLock::new();
    let first =
        FIRST.get_or_init(|| Regex::new(r"\b(\d+\.\d+\.\d+(?:-[0-9A-Za-z.]+)?)").expect("a valid pattern"));
    first.captures(text).map(|found| found[1].to_string()).filter(|version| version.len() <= 64)
}

/// Read the installed version: the program's own `--version`, given
/// `limit` to answer; it is ended, with what it started, when it takes
/// longer. None when it could not be read.
pub async fn read_version(spec: &ProviderSpec, program: &Program, limit: Duration) -> Option<String> {
    version_of(program, spec.upkeep.as_ref()?.version_args, limit).await
}

/// The version of a program its maker's installer has just put in place,
/// for the sentence that ends the install: as [`read_version`], and for a
/// program Octet does not keep up to date (no `Upkeep`: Antigravity, which
/// updates itself) its own `--version`, the check its maker's page names
/// after an install. Asked this once; it is not kept.
pub async fn installed_version(spec: &ProviderSpec, program: &Program, limit: Duration) -> Option<String> {
    let args = spec.upkeep.as_ref().map_or(&["--version"][..], |upkeep| upkeep.version_args);
    version_of(program, args, limit).await
}

async fn version_of(program: &Program, args: &[&str], limit: Duration) -> Option<String> {
    if process::is_macos_app_bundle_or_target(&program.exe) {
        return None;
    }
    let mut cmd = program.command();
    cmd.args(args).stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn().ok()?;
    let pid = child.id();
    let mut stdout = child.stdout.take()?;
    let ran = tokio::time::timeout(limit, async {
        let mut text = String::new();
        let _ = (&mut stdout).take(MOST_VERSION_TEXT).read_to_string(&mut text).await;
        (text, child.wait().await)
    })
    .await;
    match ran {
        Ok((text, Ok(status))) if status.success() => version_in(&text),
        Ok(_) => None,
        Err(_) => {
            process::kill_tree(pid, &mut child).await;
            None
        }
    }
}

/// Ask `source` for the newest version, with `limit` for all of it: a plain
/// GET with no account, key or cookie, and a user agent that names Octet.
pub async fn newest(source: &Source, limit: Duration) -> Result<String> {
    let mut builder = reqwest::Client::builder()
        .timeout(limit)
        .redirect(reqwest::redirect::Policy::limited(3))
        .user_agent(format!("Octet/{}", octet_core::version()));
    if ["http://127.0.0.1", "http://localhost", "http://[::1]"]
        .iter()
        .any(|local| source.url.starts_with(local))
    {
        builder = builder.no_proxy();
    }
    let client = builder.build().context("could not set up the connection")?;
    let accept = if source.read == Reading::Plain { "text/plain" } else { "application/json" };
    let mut response = client.get(&source.url).header(reqwest::header::ACCEPT, accept).send().await?;
    if !response.status().is_success() {
        return Err(anyhow!("the page answered {}", response.status()));
    }
    let mut body = Vec::new();
    while let Some(piece) = response.chunk().await? {
        body.extend_from_slice(&piece);
        if body.len() > MOST_PAGE {
            return Err(anyhow!("the page is too long"));
        }
    }
    let text = String::from_utf8_lossy(&body);
    let version = match source.read {
        Reading::Plain => text.trim().to_string(),
        Reading::Tag(prefix) => {
            let json: serde_json::Value = serde_json::from_str(&text)?;
            let tag = json["tag_name"].as_str().unwrap_or_default();
            tag.strip_prefix(prefix).unwrap_or(tag).to_string()
        }
        Reading::Npm => {
            let json: serde_json::Value = serde_json::from_str(&text)?;
            json["version"].as_str().unwrap_or_default().to_string()
        }
    };
    if !is_version(&version) {
        return Err(anyhow!("the page did not say a version"));
    }
    Ok(version)
}

/// How an update's command ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ended {
    /// It ran to its end, with this exit code (None: ended by a signal).
    Exited(Option<i32>),
    /// It took longer than its limit and was ended, with what it started.
    TimedOut,
    /// It was stopped (`Stop`), with what it started.
    Stopped,
    /// It could not be started: why.
    NotStarted(String),
}

/// What stops a running update or install: it is stopped once the value
/// is `true` (a sender that is gone stops nothing).
pub type Stop = tokio::sync::watch::Receiver<bool>;

/// Wait until `stop` says so; forever when its sender is gone.
async fn stopped(mut stop: Stop) {
    loop {
        if *stop.borrow_and_update() {
            return;
        }
        if stop.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

/// Run the update, with the engine's usual scrub, no window and nothing on
/// its input, passing each line it prints to `line` (both of its outputs,
/// as they come). After `limit`, or once `stop` says so, it is ended with
/// everything it started; so it is when this is dropped before its end.
pub async fn run(way: &Way, limit: Duration, stop: Stop, mut line: impl FnMut(String) + Send) -> Ended {
    let mut cmd = match &way.tool {
        Tool::Program(program) => program.command(),
        Tool::Named { name, env, near } => {
            let Some(exe) = package_manager(name, env, near.as_deref()) else {
                return Ended::NotStarted(format!("`{name}` was not found on this computer."));
            };
            Program { exe, prefix_args: Vec::new() }.command()
        }
    };
    cmd.args(&way.args).stdin(Stdio::null());
    // (After the scrub of `Program::command`.)
    for (name, value) in &way.env {
        cmd.env(name, value);
    }
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) => return Ended::NotStarted(format!("It could not be started: {err}.")),
    };
    let pid = child.id();
    let tree = process::EndsTree::new(pid);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    for output in
        [child.stdout.take().map(Output::Out), child.stderr.take().map(Output::Err)].into_iter().flatten()
    {
        let tx = tx.clone();
        tokio::spawn(async move { output.read_lines(tx).await });
    }
    drop(tx);
    let followed = async {
        while let Some(text) = rx.recv().await {
            line(text);
        }
        child.wait().await
    };
    let ran = tokio::select! {
        ran = tokio::time::timeout(limit, followed) => Some(ran),
        () = stopped(stop) => None,
    };
    let ended = match ran {
        Some(Ok(Ok(status))) => Ended::Exited(status.code()),
        Some(Ok(Err(err))) => Ended::NotStarted(format!("It could not be followed: {err}.")),
        Some(Err(_)) => {
            process::kill_tree(pid, &mut child).await;
            Ended::TimedOut
        }
        None => {
            process::kill_tree(pid, &mut child).await;
            Ended::Stopped
        }
    };
    tree.ended();
    ended
}

/// A package manager: what the variable says (debug builds), the one next
/// to the install, or the one on `PATH`.
fn package_manager(name: &str, env: &str, near: Option<&Path>) -> Option<PathBuf> {
    if let Some(given) = debug_env(env) {
        return Some(PathBuf::from(given));
    }
    if let Some(near) = near.filter(|near| near.is_file()) {
        return Some(near.to_path_buf());
    }
    if let Some(found) = process::which(name) {
        return Some(found);
    }
    // winget is an alias of the Store's, which is not an ordinary file.
    #[cfg(windows)]
    if name == "winget" {
        let alias = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Microsoft/WindowsApps/winget.exe");
        if std::fs::symlink_metadata(&alias).is_ok() {
            return Some(alias);
        }
    }
    None
}

// ───────────────── installing a program that is missing ─────────────────
//
// Only a program whose maker has an installer of their own in the table
// (`ProviderSpec::installer`: Claude Code, Codex and Antigravity). The
// script is fetched with Octet's own client from the maker's address into
// a file of Octet's home, checked, and run with the system's shell for it
// through `run`, as an update is; the file is removed when the install is
// over. It is never piped into a shell, and nothing of it is run when it
// was not received whole.

/// The most of an installer script that is fetched (Codex's is about 71 KB).
const MOST_SCRIPT: usize = 1024 * 1024;

/// What a person is shown of an install before it is done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallFacts {
    /// Whose installer it is ("Anthropic").
    pub maker: &'static str,
    /// The maker's own command, word for word.
    pub command: &'static str,
    /// The address the script is fetched from.
    pub from: String,
    /// Where the program lands, as a person reads it.
    pub lands: &'static str,
    /// What else it changes, in one sentence.
    pub changes: Option<&'static str>,
}

/// How `spec`'s program is installed on this system; None when Octet does
/// not install it.
pub fn install_facts(spec: &ProviderSpec) -> Option<InstallFacts> {
    install_facts_with(spec, debug_env)
}

/// [`install_facts`], with the tests' stand-in address read by `env` (see
/// [`source_with`]).
fn install_facts_with(spec: &ProviderSpec, env: fn(&str) -> Option<String>) -> Option<InstallFacts> {
    let installer = spec.installer.as_ref()?;
    let (script, command, lands, changes) = installer.here();
    Some(InstallFacts {
        maker: installer.maker,
        command,
        from: env(installer.script_env).unwrap_or_else(|| script.to_string()),
        lands,
        changes: (!changes.is_empty()).then_some(changes),
    })
}

/// An install made ready: the maker's script, fetched into a file of
/// Octet's own, and how it is run. The file is removed when this goes.
#[derive(Debug)]
pub struct Prepared {
    pub way: Way,
    pub script: PathBuf,
}

impl Drop for Prepared {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.script);
    }
}

/// The shell an installer of `spec` is run with here: Windows PowerShell,
/// or the one the script is written for.
fn installer_shell(installer: &crate::provider::Installer) -> Tool {
    if cfg!(windows) {
        let near = std::env::var_os("SystemRoot")
            .map(|root| PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
        Tool::Named { name: "powershell", env: "", near }
    } else {
        let near = Some(PathBuf::from("/bin").join(installer.shell));
        Tool::Named { name: installer.shell, env: "", near }
    }
}

/// Make `spec`'s install ready: find the shell, fetch the maker's script
/// (given `limit`, and stopped by `stop`) and write it into `dir`. Err: why
/// not, in one sentence.
pub async fn prepare_install(
    spec: &ProviderSpec,
    dir: &Path,
    limit: Duration,
    stop: Stop,
) -> std::result::Result<Prepared, String> {
    let name = spec.name;
    let (Some(installer), Some(facts)) = (spec.installer.as_ref(), install_facts(spec)) else {
        return Err(format!("Octet does not install {name} itself. Install it from {}", spec.page));
    };
    let shell = installer_shell(installer);
    let Tool::Named { name: shell_name, env, near } = &shell else {
        unreachable!("a shell is a named program")
    };
    if package_manager(shell_name, env, near.as_deref()).is_none() {
        let shell_name = if cfg!(windows) { "Windows PowerShell" } else { shell_name };
        return Err(format!(
            "{name}'s installer needs `{shell_name}`, which was not found on this computer."
        ));
    }
    let overridden = debug_env(installer.script_env).is_some();
    let fetched = tokio::select! {
        fetched = fetch_script(&facts.from, installer.hosts, overridden, limit) => fetched,
        () = stopped(stop) => return Err("The install was stopped.".to_string()),
    };
    let mut body = fetched
        .map_err(|why| format!("Octet could not fetch {name}'s installer from {}: {why}.", facts.from))?;
    // Windows PowerShell reads a file without a byte order mark in the
    // system's own code page: the mark keeps what is not ASCII as it is.
    let extension = if cfg!(windows) { "ps1" } else { "sh" };
    if cfg!(windows) && !body.starts_with(b"\xEF\xBB\xBF") {
        body.splice(0..0, *b"\xEF\xBB\xBF");
    }
    let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|at| at.as_nanos()).unwrap_or(0);
    let script = dir.join(format!("{}-{}-{nanos}.{extension}", spec.id, std::process::id()));
    std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&script, &body))
        .map_err(|err| format!("Octet could not keep {name}'s installer in {}: {err}.", dir.display()))?;
    let args: Vec<OsString> = if cfg!(windows) {
        ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]
            .into_iter()
            .map(OsString::from)
            .chain(std::iter::once(script.clone().into_os_string()))
            .collect()
    } else {
        vec![script.clone().into_os_string()]
    };
    let way = Way {
        shown: facts.command.to_string(),
        kind: "installer",
        tool: shell,
        args,
        env: installer.env.to_vec(),
    };
    Ok(Prepared { way, script })
}

/// Fetch an installer script from `url`: over HTTPS from one of `hosts`
/// only (each redirect too), at most `MOST_SCRIPT`, and refused when it is
/// not a script. With a stand-in's address (`overridden`, debug builds
/// only) a local server or a `file:` is taken as well. Err: why, as the
/// end of a sentence.
async fn fetch_script(
    url: &str,
    hosts: &'static [&'static str],
    overridden: bool,
    limit: Duration,
) -> std::result::Result<Vec<u8>, String> {
    if overridden {
        if let Some(path) = url.strip_prefix("file:") {
            let path = path.trim_start_matches('/');
            let path = if cfg!(windows) { path.to_string() } else { format!("/{path}") };
            let body = std::fs::read(&path).map_err(|err| format!("it could not be read ({err})"))?;
            return checked_script(body);
        }
    }
    let parsed = reqwest::Url::parse(url).map_err(|_| "it is not an address".to_string())?;
    let allowed: Vec<String> = match overridden {
        true => parsed.host_str().map(str::to_string).into_iter().collect(),
        false => hosts.iter().map(|host| host.to_string()).collect(),
    };
    let fits = move |url: &reqwest::Url| {
        (url.scheme() == "https" || overridden)
            && url.host_str().is_some_and(|host| allowed.iter().any(|allowed| allowed == host))
    };
    if !fits(&parsed) {
        return Err("it is not the maker's own address".to_string());
    }
    let elsewhere = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
    let refused = elsewhere.clone();
    let policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() > 3 {
            attempt.error("too many redirects")
        } else if fits(attempt.url()) {
            attempt.follow()
        } else {
            if let Ok(mut refused) = refused.lock() {
                *refused = Some(attempt.url().to_string());
            }
            attempt.error("an address of somebody else's")
        }
    });
    let mut builder = reqwest::Client::builder()
        .timeout(limit)
        .redirect(policy)
        .user_agent(format!("Octet/{}", octet_core::version()));
    if overridden {
        builder = builder.no_proxy();
    }
    let client = builder.build().map_err(|err| format!("the connection could not be set up ({err})"))?;
    let why = |err: reqwest::Error| {
        if let Some(to) = elsewhere.lock().ok().and_then(|to| to.clone()) {
            format!("it led to another address ({to})")
        } else if err.is_timeout() {
            format!("it took longer than {} seconds", limit.as_secs())
        } else if err.is_connect() {
            "it did not answer".to_string()
        } else if err.is_redirect() {
            "it led on too many times".to_string()
        } else {
            format!("{}", err.without_url())
        }
    };
    let mut response = client.get(parsed).send().await.map_err(&why)?;
    if !response.status().is_success() {
        return Err(format!("it answered {}", response.status()));
    }
    let html = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|kind| kind.to_str().ok())
        .is_some_and(|kind| kind.to_ascii_lowercase().contains("html"));
    if html {
        return Err("it answered with a web page, not a script".to_string());
    }
    let mut body = Vec::new();
    while let Some(piece) = response.chunk().await.map_err(&why)? {
        body.extend_from_slice(&piece);
        if body.len() > MOST_SCRIPT {
            return Err(format!("it is larger than {} MB", MOST_SCRIPT / (1024 * 1024)));
        }
    }
    checked_script(body)
}

/// A script as it was received, when it is one: text, not empty, not a web
/// page or data.
fn checked_script(body: Vec<u8>) -> std::result::Result<Vec<u8>, String> {
    if body.len() > MOST_SCRIPT {
        return Err(format!("it is larger than {} MB", MOST_SCRIPT / (1024 * 1024)));
    }
    let text = body.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&body);
    let Ok(text) = std::str::from_utf8(text) else { return Err("it is not text".to_string()) };
    if text.contains('\0') {
        return Err("it is not text".to_string());
    }
    let start = text.trim_start().to_ascii_lowercase();
    if start.is_empty() {
        return Err("it is empty".to_string());
    }
    if ["<!doctype", "<html", "<head", "<body", "<?xml"].iter().any(|page| start.starts_with(page)) {
        return Err("it answered with a web page, not a script".to_string());
    }
    if start.starts_with('{') {
        return Err("it answered with data, not a script".to_string());
    }
    Ok(body)
}

/// One of a running command's outputs.
enum Output {
    Out(tokio::process::ChildStdout),
    Err(tokio::process::ChildStderr),
}

impl Output {
    /// Pass on each line, readable: without colours and cursor moves, the
    /// last state of a line that redraws itself, cut to a sane length.
    async fn read_lines(self, tx: tokio::sync::mpsc::UnboundedSender<String>) {
        let reader: Box<dyn tokio::io::AsyncRead + Unpin + Send> = match self {
            Output::Out(out) => Box::new(out),
            Output::Err(err) => Box::new(err),
        };
        let mut reader = BufReader::new(reader);
        let mut raw = Vec::new();
        loop {
            raw.clear();
            match reader.read_until(b'\n', &mut raw).await {
                Ok(0) | Err(_) => return,
                Ok(_) => {
                    if let Some(text) = readable(&String::from_utf8_lossy(&raw)) {
                        if tx.send(text).is_err() {
                            return;
                        }
                    }
                }
            }
        }
    }
}

/// A line of output as a person reads it; None when nothing is left of it.
pub fn readable(raw: &str) -> Option<String> {
    static ESCAPES: OnceLock<Regex> = OnceLock::new();
    let escapes = ESCAPES.get_or_init(|| {
        Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07]*\x07|\x1b.").expect("a valid pattern")
    });
    let line = raw.trim_end_matches(['\n', '\r']);
    let line = line.rsplit('\r').find(|part| !part.trim().is_empty()).unwrap_or("");
    let line = escapes.replace_all(line, "");
    let line: String = line.chars().filter(|c| !c.is_control() || *c == '\t').take(LONGEST_LINE).collect();
    let line = line.trim_end().to_string();
    (!line.trim().is_empty()).then_some(line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{ANTIGRAVITY, CLAUDE, CODEX, COPILOT, CURSOR, GROK, KIMI, OPENCODE};

    fn told(spec: &ProviderSpec, found: &str, real: &str) -> Install {
        classify(spec, Path::new(found), Path::new(real), &|_| false)
    }

    fn told_same(spec: &ProviderSpec, found: &str) -> Install {
        told(spec, found, found)
    }

    #[test]
    fn claude_codes_install_is_told_from_where_its_file_is() {
        // Anthropic's own installer, on Windows and elsewhere.
        assert_eq!(told_same(&CLAUDE, r"C:\Users\me\.local\bin\claude.exe"), Install::Native);
        assert_eq!(
            told(&CLAUDE, "/home/me/.local/bin/claude", "/home/me/.local/share/claude/versions/2.1.332"),
            Install::Native
        );
        // winget: its links folder and its package's folder.
        assert_eq!(
            told_same(&CLAUDE, r"C:\Users\me\AppData\Local\Microsoft\WinGet\Links\claude.exe"),
            Install::Winget
        );
        assert_eq!(
            told_same(
                &CLAUDE,
                r"C:\Users\me\AppData\Local\Microsoft\WinGet\Packages\Anthropic.ClaudeCode_Microsoft.Winget.Source_8wekyb3d8bbwe\claude.exe"
            ),
            Install::Winget
        );
        // npm, by the package in the path.
        assert_eq!(
            told(
                &CLAUDE,
                "/usr/local/bin/claude",
                "/usr/local/lib/node_modules/@anthropic-ai/claude-code/cli.js"
            ),
            Install::Npm { prefix: PathBuf::from("/usr/local") }
        );
        // Homebrew: the two casks Anthropic names, each with its channel.
        assert_eq!(
            told(&CLAUDE, "/opt/homebrew/bin/claude", "/opt/homebrew/Caskroom/claude-code/2.1.300/claude"),
            Install::Homebrew {
                cask: "claude-code".into(),
                channel: "stable",
                prefix: "/opt/homebrew".into()
            }
        );
        assert_eq!(
            told(
                &CLAUDE,
                "/opt/homebrew/bin/claude",
                "/opt/homebrew/Caskroom/claude-code@latest/2.1.332/claude"
            ),
            Install::Homebrew {
                cask: "claude-code@latest".into(),
                channel: "latest",
                prefix: "/opt/homebrew".into()
            }
        );
        // A cask or formula of somebody else's, and package managers Octet
        // leaves to the person.
        assert_eq!(told_same(&CLAUDE, "/opt/homebrew/Cellar/claude-code/2.1.300/bin/claude"), Install::Other);
        for other in [
            r"C:\ProgramData\chocolatey\bin\claude.exe",
            "/home/me/.local/share/mise/installs/claude/2.1.0/bin/claude",
            "/nix/store/abc-claude-code-2.1.0/bin/claude",
            "/home/me/.bun/bin/claude",
            "/home/me/.local/share/pnpm/claude",
            "/home/me/.config/yarn/global/node_modules/.bin/claude",
            "/home/me/.volta/bin/claude",
            r"D:\tools\claude.exe",
            "/usr/bin/claude",
        ] {
            assert_eq!(told_same(&CLAUDE, other), Install::Other, "{other}");
        }
    }

    #[test]
    fn codexs_install_is_told_from_where_its_file_is() {
        assert_eq!(
            told(&CODEX, "/usr/local/bin/codex", "/usr/local/lib/node_modules/@openai/codex/bin/codex.js"),
            Install::Npm { prefix: PathBuf::from("/usr/local") }
        );
        // On Windows npm puts the package next to its wrapper.
        let prefix = Path::new("C:/Users/me/AppData/Roaming/npm");
        let wrapper = prefix.join("codex.cmd");
        let package = prefix.join("node_modules").join("@openai").join("codex").join("package.json");
        let npm = classify(&CODEX, &wrapper, &wrapper, &|file| file == package);
        assert_eq!(npm, Install::Npm { prefix: prefix.to_path_buf() });
        // A package inside another package is not the install.
        assert_eq!(
            told_same(&CODEX, "/home/me/app/node_modules/x/lib/node_modules/@openai/codex/bin/codex"),
            Install::Other
        );
        // OpenAI's own installer: `~/.local/bin/codex` leads into its
        // packages; on Windows its own folder.
        assert_eq!(
            told(
                &CODEX,
                "/home/me/.local/bin/codex",
                "/home/me/.codex/packages/standalone/current/bin/codex"
            ),
            Install::Native
        );
        assert_eq!(
            told_same(&CODEX, r"C:\Users\me\AppData\Local\Programs\OpenAI\Codex\bin\codex.exe"),
            Install::Native
        );
        // On Windows OpenAI's installer does not use `~/.local/bin`.
        assert_eq!(told_same(&CODEX, r"C:\Users\me\.local\bin\codex.exe"), Install::Other);
        // Nor is Claude Code's own folder Codex's.
        assert_eq!(told_same(&CODEX, "/home/me/.local/share/codex/versions/1/codex"), Install::Other);
        assert_eq!(told_same(&CODEX, "/opt/homebrew/Caskroom/codex/0.169.0/codex"), Install::Other);
    }

    #[test]
    fn each_install_gets_the_command_its_maker_documents_and_no_other() {
        let found = |install: Install| Found {
            path: PathBuf::from("claude"),
            program: Program { exe: PathBuf::from("claude"), prefix_args: Vec::new() },
            install,
            stamp: Stamp(Vec::new()),
        };
        let shown = |spec: &ProviderSpec, install: Install| {
            way(spec, &found(install)).map(|way| (way.shown, way.kind))
        };
        let npm = || Install::Npm { prefix: PathBuf::from("/usr/local") };
        assert_eq!(shown(&CLAUDE, Install::Native), Some(("claude update".into(), "native")));
        assert_eq!(
            shown(&CLAUDE, npm()),
            Some(("npm install -g @anthropic-ai/claude-code@latest".into(), "npm"))
        );
        assert_eq!(
            shown(&CLAUDE, Install::Winget),
            Some(("winget upgrade Anthropic.ClaudeCode".into(), "winget"))
        );
        let cask = Install::Homebrew {
            cask: "claude-code".into(),
            channel: "stable",
            prefix: "/opt/homebrew".into(),
        };
        assert_eq!(shown(&CLAUDE, cask), Some(("brew upgrade claude-code".into(), "homebrew")));
        assert_eq!(shown(&CLAUDE, Install::Other), None);
        assert_eq!(shown(&CODEX, npm()), Some(("npm install -g @openai/codex@latest".into(), "npm")));
        // A standalone Codex updates itself (OpenAI's CLI reference).
        assert_eq!(shown(&CODEX, Install::Native), Some(("codex update".into(), "native")));
        assert_eq!(shown(&CODEX, Install::Other), None);
        // Antigravity updates itself; the five untried programs document nothing.
        assert_eq!(shown(&ANTIGRAVITY, Install::Native), None);
        assert_eq!(shown(&CURSOR, npm()), None);
        assert_eq!(told_same(&CURSOR, "/usr/local/lib/node_modules/cursor/bin/agent"), Install::Other);
    }

    #[test]
    fn the_newest_version_is_read_where_each_install_is_updated_from() {
        // The makers' own addresses, whatever stand-ins the environment
        // names (the fence of `.cargo/config.toml` names some for every test).
        let url = |spec: &ProviderSpec, install: Install| {
            source_with(spec, &install, |_| None).map(|source| source.url)
        };
        assert_eq!(
            url(&CLAUDE, Install::Native).as_deref(),
            Some("https://downloads.claude.ai/claude-code-releases/latest")
        );
        let stable = Install::Homebrew {
            cask: "claude-code".into(),
            channel: "stable",
            prefix: "/opt/homebrew".into(),
        };
        assert_eq!(
            url(&CLAUDE, stable).as_deref(),
            Some("https://downloads.claude.ai/claude-code-releases/stable")
        );
        assert_eq!(
            url(&CLAUDE, Install::Npm { prefix: "/usr/local".into() }).as_deref(),
            Some("https://registry.npmjs.org/%40anthropic-ai%2Fclaude-code/latest")
        );
        assert_eq!(
            url(&CODEX, Install::Npm { prefix: "/usr/local".into() }).as_deref(),
            Some("https://registry.npmjs.org/%40openai%2Fcodex/latest")
        );
        assert_eq!(
            url(&CODEX, Install::Native).as_deref(),
            Some("https://releases.openai.com/codex/channels/latest")
        );
        assert_eq!(url(&CLAUDE, Install::Other), None);
        assert_eq!(url(&ANTIGRAVITY, Install::Native), None);
    }

    #[test]
    fn versions_are_read_from_what_the_programs_print() {
        assert_eq!(version_in("2.1.332 (Claude Code)\n").as_deref(), Some("2.1.332"));
        assert_eq!(version_in("codex-cli 0.169.0\n").as_deref(), Some("0.169.0"));
        assert_eq!(version_in("codex-cli 0.170.0-alpha.2").as_deref(), Some("0.170.0-alpha.2"));
        assert_eq!(version_in("no version here"), None);
        assert_eq!(version_in("octet-fake-agent 1.0"), None);
        assert!(is_version("2.1.400"));
        assert!(is_version("0.170.0-alpha.1"));
        assert!(!is_version("2.1"));
        assert!(!is_version("<html>"));
        assert!(!is_version(" 2.1.400"));
    }

    #[test]
    fn claude_code_codex_and_antigravity_are_installed_with_their_makers_own_installer() {
        // The makers' own addresses, whatever stand-ins the environment names.
        let facts = |spec: &ProviderSpec| install_facts_with(spec, |_| None).unwrap();
        let (claude, codex, agy) = (facts(&CLAUDE), facts(&CODEX), facts(&ANTIGRAVITY));
        assert_eq!((claude.maker, codex.maker, agy.maker), ("Anthropic", "OpenAI", "Google"));
        // Google's own words and places (its Quickstart and its scripts,
        // read on 2026-12-02).
        if cfg!(windows) {
            assert_eq!(agy.command, "irm https://antigravity.google/cli/install.ps1 | iex");
            assert_eq!(agy.from, "https://antigravity.google/cli/install.ps1");
            assert_eq!(agy.lands, r"%LOCALAPPDATA%\agy\bin");
            assert_eq!(
                agy.changes,
                Some(
                    "It adds that folder to PATH in your shell's profile, and removes or updates old agy and \
                     antigravity aliases there."
                )
            );
        } else {
            assert_eq!(agy.command, "curl -fsSL https://antigravity.google/cli/install.sh | bash");
            assert_eq!(agy.from, "https://antigravity.google/cli/install.sh");
            assert_eq!(agy.lands, "~/.local/bin");
            assert_eq!(
                agy.changes,
                Some(
                    "It adds ~/.local/bin to PATH in your shell's profile, and removes or updates old agy and \
                     antigravity aliases there."
                )
            );
        }
        let google = ANTIGRAVITY.installer.as_ref().unwrap();
        assert_eq!(
            (google.shell, google.hosts, google.low_memory),
            ("bash", &["antigravity.google"][..], "")
        );
        assert_eq!((google.script_env, google.env), ("OCTET_AGY_INSTALL_URL", &[][..]));
        assert_eq!(google.docs, "antigravity.google/docs/getting-started?tab=cli (2026-12-02)");
        if cfg!(windows) {
            assert_eq!(claude.command, "irm https://claude.ai/install.ps1 | iex");
            assert_eq!(claude.from, "https://claude.ai/install.ps1");
            assert_eq!(claude.lands, r"%USERPROFILE%\.local\bin");
            assert_eq!(
                codex.command,
                r#"powershell -ExecutionPolicy ByPass -c "irm https://chatgpt.com/codex/install.ps1 | iex""#
            );
            assert_eq!(codex.from, "https://chatgpt.com/codex/install.ps1");
            assert_eq!(codex.lands, r"%LOCALAPPDATA%\Programs\OpenAI\Codex\bin");
            assert_eq!(codex.changes, Some("It adds that folder to your user Path."));
        } else {
            assert_eq!(claude.command, "curl -fsSL https://claude.ai/install.sh | bash");
            assert_eq!(claude.from, "https://claude.ai/install.sh");
            assert_eq!(codex.command, "curl -fsSL https://chatgpt.com/codex/install.sh | sh");
            assert_eq!(codex.from, "https://chatgpt.com/codex/install.sh");
            assert_eq!((claude.lands, codex.lands), ("~/.local/bin", "~/.local/bin"));
            assert!(codex.changes.unwrap().contains("~/.bashrc"));
        }
        assert_eq!(claude.changes, None, "Claude Code's installer changes nothing else");
        for other in [&CURSOR, &OPENCODE, &COPILOT, &KIMI, &GROK] {
            assert_eq!(install_facts(other), None);
        }
    }

    #[test]
    fn only_a_whole_script_is_taken() {
        let ok = |text: &str| checked_script(text.as_bytes().to_vec()).is_ok();
        let why = |text: &[u8]| checked_script(text.to_vec()).unwrap_err();
        assert!(ok("#!/bin/sh\necho hello\n"));
        assert!(ok("<#\n.SYNOPSIS\nInstalls Codex.\n#>\nWrite-Output hi\n"), "a PowerShell comment");
        assert!(ok("[CmdletBinding()]\nparam()\n"));
        assert!(ok("\u{feff}Write-Output hi\n"), "with a byte order mark");
        assert_eq!(
            why(b"<!DOCTYPE html><html><body>Sign in</body></html>"),
            "it answered with a web page, not a script"
        );
        assert_eq!(why(b"\n  <html lang=\"en\">"), "it answered with a web page, not a script");
        assert_eq!(why(br#"{"error":"not found"}"#), "it answered with data, not a script");
        assert_eq!(why(b"   \n"), "it is empty");
        assert_eq!(why(b"\x7fELF\x02\x01\x00\x00"), "it is not text");
        assert_eq!(why(&[0xff, 0xfe, 0x41]), "it is not text");
        assert_eq!(why(&vec![b'#'; MOST_SCRIPT + 1]), "it is larger than 1 MB");
    }

    #[test]
    fn output_lines_are_passed_on_as_a_person_reads_them() {
        assert_eq!(readable("\x1b[32mUpdated\x1b[0m to 2.1.400\r\n").as_deref(), Some("Updated to 2.1.400"));
        assert_eq!(readable("10%\r50%\r100%\n").as_deref(), Some("100%"));
        assert_eq!(readable("   \r\n"), None);
        assert_eq!(readable(&"x".repeat(5000)).map(|line| line.len()), Some(LONGEST_LINE));
    }

    #[tokio::test]
    async fn version_of_refuses_macos_app_bundle_binary() {
        let dir = std::env::temp_dir().join(format!("octet-b7-{}", octet_core::new_id()));
        let macos = dir.join("Codex.app").join("Contents").join("MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        let fake_bin = macos.join("Codex");
        std::fs::write(&fake_bin, "not executed").unwrap();
        let program = Program { exe: fake_bin, prefix_args: Vec::new() };
        assert_eq!(version_of(&program, &["--version"], Duration::from_secs(2)).await, None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
