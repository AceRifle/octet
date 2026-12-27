//! GitHub: the repository a project's remotes point at, git and `gh` run as
//! a GitHub account, the logins the person's own `gh` has, and GitHub's own
//! API (the account's login, its repositories, a new repository).
//!
//! **A token goes to one child and nowhere else.** An account's token is
//! handed to the git or `gh` child that acts on the project, in its
//! environment only ([`AsAccount::git_env`], [`AsAccount::gh_env`]), and to
//! GitHub's API in a request's header. It is never put in an argument, a
//! remote's address, git's settings, a file or a sentence; `AsAccount`
//! does not even print it in a debug line.
//!
//! **Octet never changes `gh`'s state.** It only asks it: `gh auth token
//! --hostname <host> --user <login>` for one login's token (never the
//! active one in its place) and `gh auth status` for the logins it has,
//! each with ten seconds, never prompting, and without the token variables
//! of Octet's own surroundings (so that `gh` answers from its own store).

use std::collections::HashMap;
use std::ffi::OsStr;
use std::io::Read;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Result};
use base64::Engine as _;
use octet_core::proto::{
    GithubLogin, GithubRepo, GithubRepository, PrCheck, PrComment, PullRequestDetails, GITHUB_COM,
};
use serde_json::Value;

use crate::{gh_program, git, run};

/// What GitHub said of a token it did not take.
pub const NOT_ACCEPTED: &str = "GitHub did not accept this token.";
/// How long `gh` is given to answer.
pub const GH_LIMIT: Duration = Duration::from_secs(10);
/// How long GitHub's API is given, for all the pages of one ask together.
pub const API_LIMIT: Duration = Duration::from_secs(15);
/// The most repositories one page of GitHub's list holds.
const PAGE: usize = 100;
/// The most pages read when looking for a name.
const SEARCH_PAGES: usize = 3;
/// What `gh` is never given from Octet's own surroundings when it is asked
/// for a login's token or its logins: it answers from its own store.
const GH_TOKEN_VARIABLES: [&str; 5] =
    ["GH_TOKEN", "GITHUB_TOKEN", "GH_ENTERPRISE_TOKEN", "GITHUB_ENTERPRISE_TOKEN", "GH_HOST"];
/// The most of what a program prints that is read.
const SAID_MOST: u64 = 256 * 1024;

// ───────────────────────── an account's token ─────────────────────────

/// A GitHub account's token, for one child that acts on a project's
/// repository. Made just before the child starts and dropped after it.
#[derive(Clone)]
pub struct AsAccount {
    label: String,
    host: String,
    token: String,
}

impl std::fmt::Debug for AsAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AsAccount")
            .field("label", &self.label)
            .field("host", &self.host)
            .finish_non_exhaustive()
    }
}

impl AsAccount {
    pub fn new(label: &str, host: &str, token: &str) -> Self {
        Self { label: label.to_string(), host: host.to_string(), token: token.trim().to_string() }
    }

    /// The person's name for the account.
    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    /// What git is given to act as the account: the token as the header of
    /// every request to the account's host over https (and only there:
    /// git sends a header set for `http.<address>.extraheader` only to
    /// addresses that begin so), no credential helper for this command, and
    /// no prompt. (As T3 Code's `githubStackRebase.ts` does it.)
    pub fn git_env(&self) -> Vec<(String, String)> {
        let basic =
            base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{}", self.token));
        vec![
            ("GIT_CONFIG_COUNT".into(), "2".into()),
            ("GIT_CONFIG_KEY_0".into(), format!("http.{}/.extraheader", web_base(&self.host))),
            ("GIT_CONFIG_VALUE_0".into(), format!("AUTHORIZATION: basic {basic}")),
            ("GIT_CONFIG_KEY_1".into(), "credential.helper".into()),
            ("GIT_CONFIG_VALUE_1".into(), String::new()),
            ("GIT_TERMINAL_PROMPT".into(), "0".into()),
        ]
    }

    /// What `gh` is given to act as the account: the token (for a host
    /// other than github.com also as the token of that host, which `gh`
    /// reads for GitHub Enterprise), the host, and no prompt.
    pub fn gh_env(&self) -> Vec<(String, String)> {
        let mut env = vec![("GH_TOKEN".to_string(), self.token.clone())];
        if !self.host.eq_ignore_ascii_case(GITHUB_COM) {
            env.push(("GH_HOST".into(), self.host.clone()));
            env.push(("GH_ENTERPRISE_TOKEN".into(), self.token.clone()));
        }
        env.push(("GH_PROMPT_DISABLED".into(), "1".into()));
        env
    }

    /// Whether `address` is reached over https on the account's host: only
    /// then is the token of any use to git (and only then is it given).
    pub fn reaches(&self, address: &str) -> bool {
        is_on(address, &self.host)
    }
}

/// A debug build's stand-in for GitHub (`OCTET_GITHUB_API`, for the tests):
/// its API's address, which also takes the place of `https://<host>` for
/// the host it names. A release build always talks to GitHub itself.
fn stand_in() -> Option<String> {
    #[cfg(debug_assertions)]
    {
        std::env::var("OCTET_GITHUB_API")
            .ok()
            .map(|api| api.trim().trim_end_matches('/').to_string())
            .filter(|api| !api.is_empty())
    }
    #[cfg(not(debug_assertions))]
    {
        None
    }
}

/// `https://<host>`; in a debug build, `http://<host>` for the host of a
/// stand-in that is reached over http (the tests' own server).
pub fn web_base(host: &str) -> String {
    if let Some(api) = stand_in() {
        if let Some(rest) = api.strip_prefix("http://") {
            let place = rest.split('/').next().unwrap_or_default();
            if place.eq_ignore_ascii_case(host) {
                return format!("http://{host}");
            }
        }
    }
    format!("https://{host}")
}

/// The address of GitHub's API for `host`: `https://api.github.com` for
/// github.com, `https://<host>/api/v3` for GitHub Enterprise.
pub fn api_base(host: &str) -> String {
    if let Some(api) = stand_in() {
        return api;
    }
    if host.eq_ignore_ascii_case(GITHUB_COM) {
        "https://api.github.com".to_string()
    } else {
        format!("https://{host}/api/v3")
    }
}

// ───────────────────────── a project's remotes ─────────────────────────

/// A remote of a repository: its name and its address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remote {
    pub name: String,
    pub url: String,
}

/// What a remote's address points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pointed {
    /// `https`, `http`, or `ssh` (the `git@host:` form too).
    pub scheme: String,
    /// In lower case; with its port for http(s).
    pub host: String,
    pub owner: String,
    pub name: String,
}

impl Pointed {
    pub fn over_ssh(&self) -> bool {
        self.scheme == "ssh"
    }

    pub fn repository(&self) -> GithubRepository {
        GithubRepository { host: self.host.clone(), owner: self.owner.clone(), name: self.name.clone() }
    }

    /// Whether this is `repository` (names are told apart without regard to
    /// case, as GitHub does).
    pub fn is(&self, repository: &GithubRepository) -> bool {
        self.host.eq_ignore_ascii_case(&repository.host)
            && self.owner.eq_ignore_ascii_case(&repository.owner)
            && self.name.eq_ignore_ascii_case(&repository.name)
    }
}

/// The remotes of the repository `dir` is in, in the order git keeps them.
/// Empty outside git and without any.
pub fn remotes(dir: &Path) -> Vec<Remote> {
    let Ok(said) = git(dir, ["config", "--get-regexp", r"^remote\..*\.url$"]) else { return Vec::new() };
    said.lines()
        .filter_map(|line| {
            let (key, url) = line.split_once(' ')?;
            let name = key.strip_prefix("remote.")?.strip_suffix(".url")?;
            (!name.is_empty() && !url.trim().is_empty())
                .then(|| Remote { name: name.to_string(), url: url.trim().to_string() })
        })
        .collect()
}

/// What a remote's address points at: `https://host/owner/name(.git)`,
/// `ssh://[user@]host[:port]/owner/name(.git)` or `[user@]host:owner/name(.git)`.
/// `None` for anything else (a folder, `file://`, a path deeper than two).
pub fn parse_remote(url: &str) -> Option<Pointed> {
    let url = url.trim();
    let (scheme, host, path) = match url.split_once("://") {
        Some((scheme, rest)) => {
            let scheme = match scheme.to_ascii_lowercase().as_str() {
                "https" => "https",
                "http" => "http",
                "ssh" | "git+ssh" | "ssh+git" => "ssh",
                _ => return None,
            };
            let (place, path) = rest.split_once('/')?;
            let host = place.rsplit('@').next()?;
            // The port of an SSH address is no part of which GitHub it is.
            let host = if scheme == "ssh" { host.split(':').next()? } else { host };
            (scheme, host, path)
        }
        None => {
            let (who, path) = url.split_once(':')?;
            if who.contains(['/', '\\']) {
                return None;
            }
            let host = who.rsplit('@').next()?;
            // `C:\…` and `C:/…` are folders of this computer.
            if host.len() < 2 || path.starts_with(['/', '\\']) {
                return None;
            }
            ("ssh", host, path)
        }
    };
    if host.is_empty() || host.contains(['/', '\\', ' ']) {
        return None;
    }
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, name) = path.split_once('/')?;
    let plain = |part: &str| !part.is_empty() && !part.contains(['/', '\\', ' ', '?', '#']);
    if !plain(owner) || !plain(name) {
        return None;
    }
    Some(Pointed {
        scheme: scheme.to_string(),
        host: host.to_ascii_lowercase(),
        owner: owner.to_string(),
        name: name.to_string(),
    })
}

/// The repository the remotes point at, as T3 Code resolves it
/// (`gitHubRepositoryResolution.ts`): `upstream`, `github`, `origin`, then
/// any other in git's order; the first that points at one. With the
/// remote's name.
pub fn resolve(remotes: &[Remote]) -> Option<(Pointed, String)> {
    let first = ["upstream", "github", "origin"];
    let named = first.iter().filter_map(|wanted| remotes.iter().find(|remote| remote.name == *wanted));
    let rest = remotes.iter().filter(|remote| !first.contains(&remote.name.as_str()));
    named
        .chain(rest)
        .find_map(|remote| parse_remote(&remote.url).map(|pointed| (pointed, remote.name.clone())))
}

/// The remote that points at `repository`, if one does (in the same order).
pub fn remote_for(remotes: &[Remote], repository: &GithubRepository) -> Option<(Pointed, String)> {
    let first = ["upstream", "github", "origin"];
    let named = first.iter().filter_map(|wanted| remotes.iter().find(|remote| remote.name == *wanted));
    let rest = remotes.iter().filter(|remote| !first.contains(&remote.name.as_str()));
    named.chain(rest).find_map(|remote| {
        parse_remote(&remote.url)
            .filter(|pointed| pointed.is(repository))
            .map(|pointed| (pointed, remote.name.clone()))
    })
}

/// Whether `address` is reached over https on `host` (in a debug build, over
/// http for the tests' stand-in): the only addresses an account's token is
/// given for.
pub fn is_on(address: &str, host: &str) -> bool {
    let Some(pointed) = parse_remote(address).or_else(|| parse_any_https(address)) else { return false };
    let base = web_base(host);
    let scheme = base.split("://").next().unwrap_or("https");
    pointed.scheme == scheme && pointed.host.eq_ignore_ascii_case(host)
}

/// The scheme and host of an http(s) address whose path is not
/// `owner/name` (enough to tell where git would send the header).
fn parse_any_https(address: &str) -> Option<Pointed> {
    let (scheme, rest) = address.trim().split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "https" && scheme != "http" {
        return None;
    }
    let place = rest.split(['/', '?', '#']).next()?;
    let host = place.rsplit('@').next()?;
    (!host.is_empty()).then(|| Pointed {
        scheme,
        host: host.to_ascii_lowercase(),
        owner: String::new(),
        name: String::new(),
    })
}

/// The sentence for a repository's name that is not one.
const NOT_A_REPOSITORY: &str =
    "Name a repository as owner/name, with letters, digits, '-', '_' and '.' only.";

/// A repository's name as the person gave it (`owner/name`, GitHub's
/// characters only): its owner and its name.
pub fn check_repository(text: &str) -> Result<(String, String)> {
    let text = text.trim().trim_end_matches('/');
    let text = text.strip_suffix(".git").unwrap_or(text);
    let Some((owner, name)) = text.split_once('/') else { bail!(NOT_A_REPOSITORY) };
    check_owner(owner)?;
    check_name(name)?;
    Ok((owner.to_string(), name.to_string()))
}

/// `text` is a repository named as `owner/name` alone (no address, no
/// folder): its owner and its name.
pub fn short_repository(text: &str) -> Option<(String, String)> {
    let text = text.trim();
    if text.contains("://") || text.contains([':', '\\', '@']) || text.starts_with(['.', '/', '~']) {
        return None;
    }
    check_repository(text).ok()
}

fn check_owner(owner: &str) -> Result<()> {
    let fits = !owner.is_empty()
        && owner.len() <= 39
        && !owner.starts_with('-')
        && owner.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !fits {
        bail!(NOT_A_REPOSITORY);
    }
    Ok(())
}

/// A repository's own name (the part after `owner/`), GitHub's characters only.
pub fn check_name(name: &str) -> Result<()> {
    let fits = !name.is_empty()
        && name.len() <= 100
        && name != "."
        && name != ".."
        && !name.starts_with('-')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    if !fits {
        bail!("A repository's name can have letters, digits, '-', '_' and '.' only.");
    }
    Ok(())
}

/// A GitHub host as the person gave it: `github.com`, or a GitHub
/// Enterprise host (with its port, if it has one). In lower case.
pub fn check_host(text: &str) -> Result<String> {
    let host = text.trim();
    let host = host.strip_prefix("https://").unwrap_or(host).trim_end_matches('/');
    let fits = !host.is_empty()
        && host.len() <= 253
        && !host.starts_with(['-', '.'])
        && host.chars().all(|c| c.is_ascii_alphanumeric() || "-.:".contains(c));
    if !fits {
        bail!("That is not the name of a GitHub host, such as github.com.");
    }
    Ok(host.to_ascii_lowercase())
}

/// Give the repository `dir` is in the remote `origin`,
/// `https://<host>/<owner>/<name>.git`. Nothing is fetched or pushed.
pub fn add_origin(dir: &Path, host: &str, owner: &str, name: &str) -> Result<()> {
    let address = format!("{}/{owner}/{name}.git", web_base(host));
    git(dir, ["remote", "add", "origin", &address]).map(|_| ())
}

// ───────────────────────── the person's own gh ─────────────────────────

/// How a program given a time limit ended.
enum Ran {
    Done {
        status: ExitStatus,
        out: String,
        err: String,
    },
    /// It could not be started (it is not installed, as a rule).
    Missing,
    /// It did not end in time, and was stopped with what it started.
    TooSlow,
}

/// Run `command` (its output read beside the wait), given `limit`.
fn run_limited(mut command: Command, limit: Duration) -> Ran {
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // No window, and stopped together with what it starts.
    octet_core::proc::own_group(&mut command);
    let Ok(mut child) = command.spawn() else { return Ran::Missing };
    let reader = |pipe: Option<Box<dyn Read + Send>>| {
        let (tx, rx) = std::sync::mpsc::channel();
        if let Some(pipe) = pipe {
            std::thread::spawn(move || {
                let _ = tx.send(crate::read_capped(pipe, SAID_MOST));
            });
        }
        rx
    };
    let out = reader(child.stdout.take().map(|pipe| Box::new(pipe) as Box<dyn Read + Send>));
    let err = reader(child.stderr.take().map(|pipe| Box::new(pipe) as Box<dyn Read + Send>));
    let deadline = Instant::now() + limit;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                octet_core::proc::stop_tree(&mut child);
                return Ran::TooSlow;
            }
        }
    };
    let grace = Duration::from_secs(2);
    Ran::Done {
        status,
        out: out.recv_timeout(grace).unwrap_or_default(),
        err: err.recv_timeout(grace).unwrap_or_default(),
    }
}

/// `gh`, asked something about its own logins: never prompting, never
/// looking for its own updates, and without the token variables of Octet's
/// surroundings.
fn gh_asked(program: &OsStr) -> Command {
    let mut command = Command::new(program);
    for name in GH_TOKEN_VARIABLES {
        command.env_remove(name);
    }
    command.env("GH_PROMPT_DISABLED", "1").env("GH_NO_UPDATE_NOTIFIER", "1");
    // No window (`run_limited` sets it again; this is where it is made).
    octet_core::proc::own_group(&mut command);
    command
}

/// The token the person's own `gh` has for `login` on `host`, asked afresh
/// (`gh auth token --hostname <host> --user <login>`, ten seconds). Never
/// the token of another login in its place.
pub fn gh_token(host: &str, login: &str) -> Result<String> {
    gh_token_with(&gh_program(), host, login)
}

fn gh_token_with(program: &OsStr, host: &str, login: &str) -> Result<String> {
    if login.trim().is_empty() || login.starts_with('-') || host.starts_with('-') {
        bail!("The GitHub account has no login to ask gh for.");
    }
    let mut command = gh_asked(program);
    command.args(["auth", "token", "--hostname", host, "--user", login]);
    match run_limited(command, GH_LIMIT) {
        Ran::Done { status, out, .. } if status.success() => {
            let token = out.trim();
            if token.is_empty() || token.contains(char::is_whitespace) {
                bail!("The gh program gave no token for {login} on {host}.");
            }
            Ok(token.to_string())
        }
        Ran::Done { err, .. } if err.contains("unknown flag") => bail!(
            "The gh program on this computer is too old to give the token of one login (it needs version 2.40 \
             or newer)."
        ),
        Ran::Done { .. } => bail!("The gh program on this computer has no login {login} on {host} any more."),
        Ran::Missing => bail!("The gh program is not installed on this computer."),
        Ran::TooSlow => bail!("The gh program did not give the token of {login} in time."),
    }
}

/// The logins the person's own `gh` has now (`gh auth status --json hosts`,
/// else its words): never a token. Empty when there is no `gh`.
pub fn gh_logins() -> Vec<GithubLogin> {
    gh_logins_with(&gh_program())
}

fn gh_logins_with(program: &OsStr) -> Vec<GithubLogin> {
    let mut command = gh_asked(program);
    command.args(["auth", "status", "--json", "hosts"]);
    match run_limited(command, GH_LIMIT) {
        Ran::Missing | Ran::TooSlow => return Vec::new(),
        Ran::Done { out, .. } => {
            if let Some(found) = read_status_json(&out) {
                return found;
            }
        }
    }
    // A `gh` from before `--json`: its words.
    let mut command = gh_asked(program);
    command.args(["auth", "status"]);
    match run_limited(command, GH_LIMIT) {
        Ran::Done { out, err, .. } => read_status_text(&format!("{out}\n{err}")),
        Ran::Missing | Ran::TooSlow => Vec::new(),
    }
}

/// The logins in what `gh auth status --json hosts` printed: `{"hosts":
/// {"<host>": [{"login", "active", …}]}}`. Only the host, the login and
/// whether it is the active one are read.
fn read_status_json(said: &str) -> Option<Vec<GithubLogin>> {
    let value: Value = serde_json::from_str(said.trim()).ok()?;
    let hosts = value.get("hosts")?.as_object()?;
    let mut found = Vec::new();
    for (host, logins) in hosts {
        for entry in logins.as_array().into_iter().flatten() {
            let Some(login) = entry.get("login").and_then(Value::as_str).filter(|login| !login.is_empty())
            else {
                continue;
            };
            let host = entry.get("host").and_then(Value::as_str).unwrap_or(host);
            let active = entry.get("active").and_then(Value::as_bool).unwrap_or(false);
            found.push(GithubLogin { host: host.to_ascii_lowercase(), login: login.to_string(), active });
        }
    }
    Some(found)
}

/// The logins in what `gh auth status` says: "Logged in to <host> account
/// <login>" (or "as <login>", before gh 2.40), each followed by whether it
/// is the active one. A host without that line has its first login active.
fn read_status_text(said: &str) -> Vec<GithubLogin> {
    let mut found: Vec<GithubLogin> = Vec::new();
    let mut said_active = false;
    for line in said.lines() {
        let line = line.trim();
        if let Some(rest) = line.split_once("Logged in to ").map(|(_, rest)| rest) {
            let mut words = rest.split_whitespace();
            let (Some(host), Some(how), Some(login)) = (words.next(), words.next(), words.next()) else {
                continue;
            };
            if how != "account" && how != "as" {
                continue;
            }
            found.push(GithubLogin {
                host: host.to_ascii_lowercase(),
                login: login.to_string(),
                active: false,
            });
        } else if let Some(answer) = line.split_once("Active account:").map(|(_, answer)| answer.trim()) {
            said_active = true;
            if let Some(last) = found.last_mut() {
                last.active = answer.eq_ignore_ascii_case("true");
            }
        }
    }
    if !said_active {
        let mut hosts_seen: Vec<String> = Vec::new();
        for login in &mut found {
            if !hosts_seen.contains(&login.host) {
                hosts_seen.push(login.host.clone());
                login.active = true;
            }
        }
    }
    found
}

// ───────────────────────── git as an account ─────────────────────────

/// The words of a git or `gh` failure that are GitHub refusing the account.
fn is_refusal(said: &str) -> bool {
    let said = said.to_lowercase();
    [
        "403",
        "401",
        "permission",
        "denied",
        "authentication",
        "could not read username",
        "not accepted",
        "bad credentials",
        "requires authentication",
        "resource not accessible",
    ]
    .iter()
    .any(|words| said.contains(words))
}

/// A failure of `what` ("push", "pull request") as `account`: GitHub's own
/// refusal said in one sentence that names the account, anything else as it
/// was.
pub(crate) fn refused(what: &str, account: Option<&AsAccount>, err: anyhow::Error) -> anyhow::Error {
    let Some(account) = account else { return err };
    let said = format!("{err:#}");
    if !is_refusal(&said) {
        return err;
    }
    let reason = said.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or("it gave no reason");
    let reason = reason.trim_start_matches("fatal: ").trim_start_matches("error: ").trim_end_matches('.');
    anyhow!("GitHub refused the {what} as {}: {reason}.", account.label())
}

/// git in `dir` that never asks anything, acting as `account` when one is
/// given (see [`AsAccount::git_env`]); SSH is the person's own, in batch mode.
pub(crate) fn git_as(dir: &Path, account: Option<&AsAccount>) -> Command {
    let mut command = crate::together::quiet_command(dir);
    if std::env::var_os("GIT_SSH_COMMAND").is_none()
        && std::env::var_os("GIT_SSH").is_none()
        && git(dir, ["config", "--get", "core.sshCommand"]).is_err()
    {
        command.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
    }
    if let Some(account) = account {
        command.envs(account.git_env());
    }
    command
}

/// Fetch `remote` into the repository `dir` is in, as `account` when one is
/// given, given `limit` (then stopped with what it started).
pub fn fetch(dir: &Path, remote: &str, account: Option<&AsAccount>, limit: Duration) -> Result<()> {
    if remote.starts_with('-') {
        bail!("That is not a remote's name.");
    }
    let mut command = git_as(dir, account);
    command.args(["fetch", "--quiet", "--no-write-fetch-head", "--", remote]);
    match run_limited(command, limit) {
        Ran::Done { status, .. } if status.success() => Ok(()),
        Ran::Done { out, err, .. } => {
            let said = if err.trim().is_empty() { out } else { err };
            let said = said.trim().trim_start_matches("fatal: ").trim_start_matches("error: ").to_string();
            Err(refused("fetch", account, anyhow!("{said}")))
        }
        Ran::Missing => bail!("could not run git. Is git installed?"),
        Ran::TooSlow => bail!("The fetch from {remote} did not end in time."),
    }
}

/// Run git (with `args`) as `account`; its output, or its own words.
pub(crate) fn git_run_as(dir: &Path, account: Option<&AsAccount>, args: &[&str]) -> Result<String> {
    let mut command = git_as(dir, account);
    command.args(args);
    run(command)
}

// ───────────────────────── GitHub's API ─────────────────────────

/// Maximum number of conditional ETag GET entries kept in memory.
const ETAG_CACHE_MAX: usize = 64;

/// One cached GitHub REST GET response keyed by account tag + URL.
#[derive(Clone)]
struct CachedGet {
    etag: String,
    body: String,
    used_at: Instant,
}

static ETAG_CACHE: OnceLock<Mutex<HashMap<String, CachedGet>>> = OnceLock::new();

fn etag_cache() -> &'static Mutex<HashMap<String, CachedGet>> {
    ETAG_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Non-reversible 128-bit fingerprint of a token so separate GitHub accounts
/// never share cached ETag responses and the raw token is never stored in the
/// cache map.
fn token_tag(token: &str) -> String {
    let mut a: u64 = 0xcbf2_9ce4_8422_2325;
    let mut b: u64 = 0x8422_2325_cbf2_9ce4;
    for &byte in token.as_bytes() {
        a ^= u64::from(byte);
        a = a.wrapping_mul(0x0000_0100_0000_01b3);
        b = b.wrapping_mul(0x0000_0100_0000_01b3);
        b ^= u64::from(byte).wrapping_add(0x9e);
    }
    format!("{a:016x}{b:016x}")
}

fn etag_cache_key(token: &str, url: &str) -> String {
    format!("{}|{url}", token_tag(token))
}

/// Whether `stderr_or_err` indicates a GitHub primary or secondary API rate
/// limit (HTTP 403/429 or GraphQL `RATE_LIMITED` / `API rate limit exceeded`).
pub fn looks_like_rate_limit(stderr_or_err: &str) -> bool {
    let lower = stderr_or_err.to_ascii_lowercase();
    [
        "api rate limit",
        "rate limit exceeded",
        "secondary rate limit",
        "abuse detection mechanism",
        "x-ratelimit-remaining: 0",
        "x-ratelimit-remaining:0",
        "http 429",
        "status 429",
        "(429)",
        "too many requests",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// Parse how long to wait from GitHub rate-limit response headers
/// (`Retry-After`, `X-RateLimit-Remaining`, `X-RateLimit-Reset`).
///
/// Returns `Some(wait)` when `Retry-After` is set or when
/// `X-RateLimit-Remaining` is `"0"` (or absent) and `X-RateLimit-Reset` gives
/// a Unix timestamp. Returns `None` when `X-RateLimit-Remaining` is non-zero
/// (not exhausted) or no reset header is present.
pub fn parse_rate_limit_reset<'a, I>(headers: I) -> Option<Duration>
where
    I: IntoIterator<Item = (&'a str, &'a str)>,
{
    let now_epoch_secs = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    parse_rate_limit_reset_at(headers, now_epoch_secs)
}

fn parse_rate_limit_reset_at<'a, I>(headers: I, now_epoch_secs: u64) -> Option<Duration>
where
    I: IntoIterator<Item = (&'a str, &'a str)>,
{
    let mut retry_after: Option<u64> = None;
    let mut remaining: Option<&str> = None;
    let mut reset: Option<u64> = None;
    for (name, value) in headers {
        let value = value.trim();
        if name.eq_ignore_ascii_case("retry-after") {
            if let Ok(secs) = value.parse::<u64>() {
                retry_after = Some(secs);
            }
        } else if name.eq_ignore_ascii_case("x-ratelimit-remaining") {
            remaining = Some(value);
        } else if name.eq_ignore_ascii_case("x-ratelimit-reset") {
            if let Ok(epoch) = value.parse::<u64>() {
                reset = Some(epoch);
            }
        }
    }
    if let Some(secs) = retry_after {
        return Some(Duration::from_secs(secs));
    }
    if remaining.is_some_and(|rem| rem != "0") {
        return None;
    }
    reset.map(|epoch| Duration::from_secs(epoch.saturating_sub(now_epoch_secs)))
}

enum GetError {
    Http(Box<ureq::Error>),
    Io(std::io::Error),
}

fn lock_cache(
    cache: &Mutex<HashMap<String, CachedGet>>,
) -> std::sync::MutexGuard<'_, HashMap<String, CachedGet>> {
    cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Conditional GET using `If-None-Match` against `cache`: returns the cached
/// JSON body on `304 Not Modified` (0 GitHub API points) and stores `ETag` +
/// body on `200 OK` (LRU-capped at [`ETAG_CACHE_MAX`]).
fn get_cached_in(
    cache: &Mutex<HashMap<String, CachedGet>>,
    url: &str,
    token: &str,
    limit: Duration,
) -> Result<String, GetError> {
    let key = etag_cache_key(token, url);
    let cached = {
        let guard = lock_cache(cache);
        guard.get(&key).cloned()
    };
    let mut req = asked(agent(limit).get(url), token);
    if let Some(entry) = &cached {
        req = req.set("If-None-Match", &entry.etag);
    }
    let response = req.call().map_err(|err| GetError::Http(Box::new(err)))?;
    let status = response.status();
    if status == 304 {
        if let Some(entry) = cached {
            let mut guard = lock_cache(cache);
            if let Some(slot) = guard.get_mut(&key) {
                slot.used_at = Instant::now();
            }
            return Ok(entry.body);
        }
        // Defensively re-fetch without If-None-Match if the entry vanished.
        let fresh =
            asked(agent(limit).get(url), token).call().map_err(|err| GetError::Http(Box::new(err)))?;
        return fresh.into_string().map_err(GetError::Io);
    }
    let etag = response.header("etag").map(str::trim).filter(|value| !value.is_empty()).map(str::to_string);
    let body = response.into_string().map_err(GetError::Io)?;
    if status == 200 {
        if let Some(etag) = etag {
            let mut guard = lock_cache(cache);
            if guard.len() >= ETAG_CACHE_MAX && !guard.contains_key(&key) {
                if let Some(oldest) =
                    guard.iter().min_by_key(|(_, entry)| entry.used_at).map(|(k, _)| k.clone())
                {
                    guard.remove(&oldest);
                }
            }
            guard.insert(key, CachedGet { etag, body: body.clone(), used_at: Instant::now() });
        }
    }
    Ok(body)
}

fn agent(limit: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        // A token is never carried to another address.
        .redirects(0)
        .timeout_connect(Duration::from_secs(10).min(limit))
        .timeout(limit)
        .user_agent("octet")
        .build()
}

fn asked(request: ureq::Request, token: &str) -> ureq::Request {
    request
        .set("Authorization", &format!("Bearer {token}"))
        .set("Accept", "application/vnd.github+json")
        .set("X-GitHub-Api-Version", "2022-11-28")
}

/// GitHub's own reason in an answer that is not a success: the first of
/// its `errors` that says something, else its `message`.
fn github_reason(body: &str) -> String {
    let value: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let from_errors = value.get("errors").and_then(Value::as_array).and_then(|errors| {
        errors.iter().find_map(|error| match error {
            Value::String(said) => Some(said.clone()),
            other => other.get("message").and_then(Value::as_str).map(str::to_string),
        })
    });
    let reason = from_errors
        .or_else(|| value.get("message").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| "it gave no reason".to_string());
    // One sentence, whatever GitHub wrote.
    let reason: String = reason.split_whitespace().collect::<Vec<_>>().join(" ");
    reason.trim_end_matches('.').chars().take(300).collect()
}

/// An answer that is not a success, as one sentence.
fn failure(err: ureq::Error, host: &str, doing: &str) -> anyhow::Error {
    match err {
        ureq::Error::Status(401, _) => anyhow!(NOT_ACCEPTED),
        ureq::Error::Status(code, response) => {
            let remaining = response.header("x-ratelimit-remaining").map(str::to_string);
            let reset = response.header("x-ratelimit-reset").map(str::to_string);
            let retry_after = response.header("retry-after").map(str::to_string);
            let body = response.into_string().unwrap_or_default();
            let mut headers: Vec<(&str, &str)> = Vec::new();
            if let Some(v) = remaining.as_deref() {
                headers.push(("x-ratelimit-remaining", v));
            }
            if let Some(v) = reset.as_deref() {
                headers.push(("x-ratelimit-reset", v));
            }
            if let Some(v) = retry_after.as_deref() {
                headers.push(("retry-after", v));
            }
            let rate_limited = code == 429
                || remaining.as_deref().is_some_and(|v| v.trim() == "0")
                || looks_like_rate_limit(&body);
            if rate_limited {
                let wait = parse_rate_limit_reset(headers);
                let hint = wait
                    .filter(|d| !d.is_zero())
                    .map(|d| format!(" (resets in about {} min)", d.as_secs().div_ceil(60)))
                    .unwrap_or_default();
                return anyhow!("GitHub API rate limit exceeded while trying to {doing}{hint} ({code}).");
            }
            anyhow!("GitHub refused to {doing}: {} ({code}).", github_reason(&body))
        }
        ureq::Error::Transport(transport) => {
            let kind = transport.kind();
            anyhow!("Octet could not reach GitHub at {host} ({kind}).")
        }
    }
}

/// The login a token belongs to (`GET <api>/user`). A token GitHub does
/// not take: [`NOT_ACCEPTED`].
pub fn user(host: &str, token: &str) -> Result<String> {
    let url = format!("{}/user", api_base(host));
    let raw = get_cached_in(etag_cache(), &url, token, API_LIMIT).map_err(|err| match err {
        GetError::Http(boxed) => match *boxed {
            ureq::Error::Status(403, response) => {
                let remaining = response.header("x-ratelimit-remaining").map(str::to_string);
                let retry_after = response.header("retry-after").map(str::to_string);
                let is_rate = remaining.as_deref().is_some_and(|v| v.trim() == "0") || retry_after.is_some();
                if is_rate {
                    failure(ureq::Error::Status(403, response), host, "read the token's login")
                } else {
                    let body = response.into_string().unwrap_or_default();
                    if looks_like_rate_limit(&body) {
                        anyhow!(
                            "GitHub API rate limit exceeded while trying to read the token's login (403)."
                        )
                    } else {
                        anyhow!(NOT_ACCEPTED)
                    }
                }
            }
            other => failure(other, host, "read the token's login"),
        },
        GetError::Io(io) => anyhow!(io),
    })?;
    let body: Value = serde_json::from_str(&raw)
        .map_err(|_| anyhow!("GitHub's answer about the token could not be read."))?;
    body.get("login")
        .and_then(Value::as_str)
        .filter(|login| !login.is_empty())
        .map(str::to_string)
        .ok_or_else(|| anyhow!("GitHub's answer about the token named no login."))
}

/// Make the repository `<login>/<name>` as `account` (`POST <api>/user/repos`).
/// Nothing is pushed.
pub fn create_repository(account: &AsAccount, name: &str, private: bool) -> Result<GithubRepository> {
    check_name(name)?;
    let url = format!("{}/user/repos", api_base(account.host()));
    let body = serde_json::json!({ "name": name, "private": private }).to_string();
    let response = asked(agent(API_LIMIT).post(&url), &account.token)
        .set("Content-Type", "application/json")
        .send_string(&body)
        .map_err(|err| failure(err, account.host(), "make the repository"))?;
    let made: Value = serde_json::from_str(&response.into_string()?)
        .map_err(|_| anyhow!("GitHub's answer about the new repository could not be read."))?;
    let owner = made.pointer("/owner/login").and_then(Value::as_str);
    let made_name = made.get("name").and_then(Value::as_str);
    match (owner, made_name) {
        (Some(owner), Some(made_name)) => Ok(GithubRepository {
            host: account.host().to_string(),
            owner: owner.to_string(),
            name: made_name.to_string(),
        }),
        _ => bail!("GitHub's answer about the new repository named none."),
    }
}

/// The repositories `account` can reach, the one pushed to most recently
/// first (`GET <api>/user/repos?sort=pushed&…`): one page; with `search`,
/// those whose name holds it (without regard to case), over at most three
/// pages. All of it within fifteen seconds; nothing is kept.
pub fn repositories(account: &AsAccount, search: Option<&str>) -> Result<Vec<GithubRepo>> {
    let search = search.map(str::trim).filter(|search| !search.is_empty()).map(str::to_lowercase);
    let pages = if search.is_some() { SEARCH_PAGES } else { 1 };
    let deadline = Instant::now() + API_LIMIT;
    let mut found = Vec::new();
    for page in 1..=pages {
        let Some(left) = deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero())
        else {
            bail!("GitHub did not give the list of repositories in time.");
        };
        let url = format!(
            "{}/user/repos?sort=pushed&per_page={PAGE}&affiliation=owner,collaborator,organization_member&page={page}",
            api_base(account.host())
        );
        let raw = get_cached_in(etag_cache(), &url, &account.token, left).map_err(|err| match err {
            GetError::Http(boxed) => failure(*boxed, account.host(), "list the repositories"),
            GetError::Io(io) => anyhow!(io),
        })?;
        let listed: Value = serde_json::from_str(&raw)
            .map_err(|_| anyhow!("GitHub's list of repositories could not be read."))?;
        let listed = listed.as_array().cloned().unwrap_or_default();
        let count = listed.len();
        for repo in listed {
            let Some(repo) = read_repo(&repo) else { continue };
            if search.as_ref().is_none_or(|search| repo.name.to_lowercase().contains(search.as_str())) {
                found.push(repo);
            }
        }
        if count < PAGE {
            break;
        }
    }
    // Newest pushed first, whatever order the pages came in.
    found.sort_by(|a, b| b.pushed_at.cmp(&a.pushed_at));
    Ok(found)
}

fn read_repo(repo: &Value) -> Option<GithubRepo> {
    let text = |field: &str| repo.get(field).and_then(Value::as_str).map(str::to_string);
    Some(GithubRepo {
        owner: repo.pointer("/owner/login").and_then(Value::as_str)?.to_string(),
        name: text("name")?,
        private: repo.get("private").and_then(Value::as_bool).unwrap_or(false),
        description: text("description").filter(|description| !description.trim().is_empty()),
        pushed_at: text("pushed_at"),
        default_branch: text("default_branch"),
    })
}

/// The most comments kept for one pull request (`pull_request_details`).
const PR_COMMENTS_MAX: usize = 100;
/// The most bytes kept of one pull request comment's body (UTF-8 safe).
const PR_COMMENT_BODY_MAX: usize = 2000;

/// Extract a numeric GitHub Actions workflow run id from a check's link
/// (e.g. `https://github.com/owner/repo/actions/runs/123456/job/789` -> `Some("123456")`).
pub fn extract_actions_run_id(link: &str) -> Option<String> {
    let (_, after) = link.split_once("/actions/runs/")?;
    let id = after.split(['/', '?', '#']).next()?;
    is_valid_run_id(id).then(|| id.to_string())
}

/// Whether `id` is a non-empty ASCII-digit workflow run id.
pub fn is_valid_run_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())
}

/// Truncate `text` to at most `max_bytes` UTF-8 bytes without splitting a
/// multi-byte character, appending `…` when truncated.
fn truncate_body(text: &str, max_bytes: usize) -> String {
    let trimmed = text.trim();
    if trimmed.len() <= max_bytes {
        return trimmed.to_string();
    }
    let prefix = octet_core::text::trim_trailing_incomplete_utf8(&trimmed.as_bytes()[..max_bytes]);
    let head = String::from_utf8_lossy(prefix);
    format!("{}…", head.trim_end())
}

/// `gh` in `dir`, acting as `account` when given, never prompting and with no
/// console window.
fn gh_in_dir(program: &OsStr, dir: &Path, account: Option<&AsAccount>) -> Command {
    let mut command = Command::new(program);
    command
        .current_dir(dir)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GIT_OPTIONAL_LOCKS", "0");
    if let Some(account) = account {
        command.envs(account.gh_env());
    }
    octet_core::proc::own_group(&mut command);
    command
}

/// Parse `gh pr checks <number> --json name,state,bucket,link,workflow`.
fn parse_pr_checks(said: &str) -> Option<Vec<PrCheck>> {
    let value: Value = serde_json::from_str(said.trim()).ok()?;
    let entries = value.as_array()?;
    let mut checks = Vec::with_capacity(entries.len());
    for entry in entries {
        let name = entry.get("name").and_then(Value::as_str).unwrap_or_default().trim().to_string();
        if name.is_empty() {
            continue;
        }
        let state = entry.get("state").and_then(Value::as_str).unwrap_or_default().trim().to_string();
        let bucket =
            entry.get("bucket").and_then(Value::as_str).unwrap_or_default().trim().to_ascii_lowercase();
        let link = entry
            .get("link")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let workflow = entry
            .get("workflow")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let run_id = link.as_deref().and_then(extract_actions_run_id);
        checks.push(PrCheck { name, state, bucket, link, workflow, run_id });
    }
    Some(checks)
}

/// Parse `gh pr view <number> --json comments,reviews` (general comments and
/// non-empty review summary comments).
fn parse_pr_view_comments(said: &str) -> Vec<PrComment> {
    let Ok(value) = serde_json::from_str::<Value>(said.trim()) else { return Vec::new() };
    let mut out = Vec::new();
    for entry in value.get("comments").and_then(Value::as_array).into_iter().flatten() {
        let body = entry.get("body").and_then(Value::as_str).unwrap_or_default();
        if body.trim().is_empty() {
            continue;
        }
        let id = entry
            .get("id")
            .and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_u64().map(|n| n.to_string())))
            .unwrap_or_else(|| format!("comment-{}", out.len() + 1));
        let author = entry
            .get("author")
            .and_then(|a| a.get("login"))
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        let created_at =
            entry.get("createdAt").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
        let url = entry.get("url").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
        out.push(PrComment {
            id,
            author,
            body: truncate_body(body, PR_COMMENT_BODY_MAX),
            path: None,
            line: None,
            created_at,
            url,
        });
    }
    for entry in value.get("reviews").and_then(Value::as_array).into_iter().flatten() {
        let body = entry.get("body").and_then(Value::as_str).unwrap_or_default();
        if body.trim().is_empty() {
            continue;
        }
        let id = entry
            .get("id")
            .and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_u64().map(|n| n.to_string())))
            .unwrap_or_else(|| format!("review-{}", out.len() + 1));
        let author = entry
            .get("author")
            .and_then(|a| a.get("login"))
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        let created_at = entry
            .get("submittedAt")
            .or_else(|| entry.get("createdAt"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let url = entry.get("url").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
        out.push(PrComment {
            id,
            author,
            body: truncate_body(body, PR_COMMENT_BODY_MAX),
            path: None,
            line: None,
            created_at,
            url,
        });
    }
    out
}

/// Parse `gh api repos/{owner}/{repo}/pulls/<number>/comments` (inline diff
/// review comments).
fn parse_pr_inline_comments(said: &str) -> Vec<PrComment> {
    let Ok(value) = serde_json::from_str::<Value>(said.trim()) else { return Vec::new() };
    let Some(entries) = value.as_array() else { return Vec::new() };
    let mut out = Vec::new();
    for entry in entries {
        let body = entry.get("body").and_then(Value::as_str).unwrap_or_default();
        if body.trim().is_empty() {
            continue;
        }
        let id = entry
            .get("id")
            .and_then(|v| v.as_u64().map(|n| n.to_string()).or_else(|| v.as_str().map(str::to_string)))
            .unwrap_or_else(|| format!("inline-{}", out.len() + 1));
        let author = entry
            .get("user")
            .and_then(|u| u.get("login"))
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        let path = entry
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let line = entry
            .get("line")
            .and_then(Value::as_u64)
            .or_else(|| entry.get("original_line").and_then(Value::as_u64))
            .and_then(|n| u32::try_from(n).ok());
        let created_at =
            entry.get("created_at").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
        let url = entry.get("html_url").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
        out.push(PrComment {
            id,
            author,
            body: truncate_body(body, PR_COMMENT_BODY_MAX),
            path,
            line,
            created_at,
            url,
        });
    }
    out
}

/// Fetch checks and review comments for pull request `number` in `dir` using
/// the person's own `gh` CLI (with `account`'s token when configured).
pub fn pull_request_details(
    dir: &Path,
    number: u64,
    account: Option<&AsAccount>,
) -> Result<PullRequestDetails> {
    pull_request_details_with(&gh_program(), dir, number, account)
}

fn pull_request_details_with(
    program: &OsStr,
    dir: &Path,
    number: u64,
    account: Option<&AsAccount>,
) -> Result<PullRequestDetails> {
    let num = number.to_string();

    // 1. Checks (`gh pr checks <number> --json name,state,bucket,link,workflow`).
    // `gh pr checks` returns exit code 8 when checks are pending and 1 when
    // checks are failing, while still printing valid JSON to stdout.
    let mut checks_cmd = gh_in_dir(program, dir, account);
    checks_cmd.args(["pr", "checks", &num, "--json", "name,state,bucket,link,workflow"]);
    let checks = match run_limited(checks_cmd, GH_LIMIT) {
        Ran::Missing => bail!("The gh program is not installed on this computer."),
        Ran::TooSlow => bail!("The gh program did not return pull request checks in time."),
        Ran::Done { status, out, err } => {
            let code = status.code();
            if status.success() || code == Some(1) || code == Some(8) {
                if let Some(parsed) = parse_pr_checks(&out) {
                    parsed
                } else if err.to_ascii_lowercase().contains("no checks reported") {
                    Vec::new()
                } else if !status.success() {
                    let msg = err.trim();
                    let err = anyhow!("{}", if msg.is_empty() { out.trim() } else { msg });
                    return Err(refused("pull request checks", account, err));
                } else {
                    Vec::new()
                }
            } else {
                let msg = err.trim();
                let err = anyhow!("{}", if msg.is_empty() { out.trim() } else { msg });
                return Err(refused("pull request checks", account, err));
            }
        }
    };

    // 2. General PR comments and review summaries (`gh pr view <number> --json comments,reviews`).
    let mut view_cmd = gh_in_dir(program, dir, account);
    view_cmd.args(["pr", "view", &num, "--json", "comments,reviews"]);
    let mut comments = match run_limited(view_cmd, GH_LIMIT) {
        Ran::Done { status, out, .. } if status.success() => parse_pr_view_comments(&out),
        Ran::Missing => bail!("The gh program is not installed on this computer."),
        Ran::TooSlow => bail!("The gh program did not return pull request comments in time."),
        Ran::Done { out, err, .. } => {
            let msg = err.trim();
            let err = anyhow!("{}", if msg.is_empty() { out.trim() } else { msg });
            return Err(refused("pull request comments", account, err));
        }
    };

    // 3. Inline diff review comments (`gh api repos/{owner}/{repo}/pulls/<number>/comments`).
    // If `gh api` fails (e.g. unsupported or empty), keep the comments from `gh pr view`,
    // unless GitHub returned a rate-limit error (which must trigger backoff).
    let mut api_cmd = gh_in_dir(program, dir, account);
    let endpoint = format!("repos/{{owner}}/{{repo}}/pulls/{num}/comments");
    api_cmd.args(["api", &endpoint]);
    if let Ran::Done { status, out, err } = run_limited(api_cmd, GH_LIMIT) {
        if status.success() {
            comments.extend(parse_pr_inline_comments(&out));
        } else if looks_like_rate_limit(&err) || looks_like_rate_limit(&out) {
            let msg = err.trim();
            let err = anyhow!("{}", if msg.is_empty() { out.trim() } else { msg });
            return Err(refused("pull request comments", account, err));
        }
    }

    comments.sort_by(|a, b| a.created_at.cmp(&b.created_at).then_with(|| a.id.cmp(&b.id)));
    if comments.len() > PR_COMMENTS_MAX {
        comments.truncate(PR_COMMENTS_MAX);
    }

    Ok(PullRequestDetails { number, checks, comments })
}

/// Re-run failed jobs of each GitHub Actions workflow run in `run_ids` via
/// `gh run rerun <run_id> --failed`. Every id is validated to be non-empty
/// ASCII digits before `gh` is ever invoked. Returns the number of distinct
/// workflow runs re-run.
pub fn rerun_failed_checks(dir: &Path, run_ids: &[String], account: Option<&AsAccount>) -> Result<usize> {
    rerun_failed_checks_with(&gh_program(), dir, run_ids, account)
}

fn rerun_failed_checks_with(
    program: &OsStr,
    dir: &Path,
    run_ids: &[String],
    account: Option<&AsAccount>,
) -> Result<usize> {
    let mut unique: Vec<&str> = Vec::new();
    for raw in run_ids {
        let id = raw.as_str();
        if !is_valid_run_id(id) {
            bail!("Invalid workflow run id: expected digits only.");
        }
        if !unique.contains(&id) {
            unique.push(id);
        }
    }
    if unique.is_empty() {
        bail!("No failed workflow runs to re-run.");
    }
    let mut count = 0usize;
    for id in unique {
        let mut cmd = gh_in_dir(program, dir, account);
        cmd.args(["run", "rerun", id, "--failed"]);
        match run_limited(cmd, GH_LIMIT) {
            Ran::Done { status, .. } if status.success() => {
                count += 1;
            }
            Ran::Missing => bail!("The gh program is not installed on this computer."),
            Ran::TooSlow => bail!("The gh program did not answer in time when re-running workflow {id}."),
            Ran::Done { out, err, .. } => {
                let msg = err.trim();
                let err = anyhow!("{}", if msg.is_empty() { out.trim() } else { msg });
                return Err(refused("workflow re-run", account, err));
            }
        }
    }
    Ok(count)
}

/// Maximum number of lines kept from a failing CI check log (`pr_check_log`).
pub const PR_CHECK_LOG_MAX_LINES: usize = 200;
/// Maximum number of bytes kept from a failing CI check log (`pr_check_log`).
pub const PR_CHECK_LOG_MAX_BYTES: usize = 32 * 1024;

/// Keep at most the last `max_lines` lines and at most the last `max_bytes`
/// bytes of `raw` (always on a UTF-8 char boundary). Returns `(trimmed, truncated)`.
pub fn cap_pr_check_log(raw: &str, max_lines: usize, max_bytes: usize) -> (String, bool) {
    let mut truncated = false;
    let lines: Vec<&str> = raw.lines().collect();
    let mut text = if lines.len() > max_lines {
        truncated = true;
        lines[lines.len() - max_lines..].join("\n")
    } else {
        raw.trim_end_matches(['\r', '\n']).to_string()
    };
    if text.len() > max_bytes {
        truncated = true;
        let mut start = text.len() - max_bytes;
        while start < text.len() && !text.is_char_boundary(start) {
            start += 1;
        }
        text = text[start..].to_string();
    }
    (text, truncated)
}

/// Fetch failing CI check log output for GitHub Actions workflow run `run_id`
/// in `dir` via `gh run view <run_id> --log-failed`, capped to the last
/// 200 lines / 32 KiB.
pub fn pr_check_log(dir: &Path, run_id: u64, account: Option<&AsAccount>) -> Result<(String, bool)> {
    pr_check_log_with(&gh_program(), dir, run_id, account)
}

fn pr_check_log_with(
    program: &OsStr,
    dir: &Path,
    run_id: u64,
    account: Option<&AsAccount>,
) -> Result<(String, bool)> {
    let id = run_id.to_string();
    let mut cmd = gh_in_dir(program, dir, account);
    cmd.args(["run", "view", &id, "--log-failed"]);
    match run_limited(cmd, GH_LIMIT) {
        Ran::Done { status, out, err } if status.success() => {
            let source = if out.trim().is_empty() && !err.trim().is_empty() { &err } else { &out };
            Ok(cap_pr_check_log(source, PR_CHECK_LOG_MAX_LINES, PR_CHECK_LOG_MAX_BYTES))
        }
        Ran::Missing => bail!("The gh program is not installed on this computer."),
        Ran::TooSlow => bail!("The gh program did not return the log for workflow {id} in time."),
        Ran::Done { out, err, .. } => {
            let msg = err.trim();
            let err = anyhow!("{}", if msg.is_empty() { out.trim() } else { msg });
            Err(refused("workflow log", account, err))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_token_is_handed_in_the_environment_only_and_never_printed() {
        let account = AsAccount::new("Work", "github.com", " ghp_secret123 ");
        let env = account.git_env();
        let basic = base64::engine::general_purpose::STANDARD.encode("x-access-token:ghp_secret123");
        assert_eq!(
            env,
            vec![
                ("GIT_CONFIG_COUNT".to_string(), "2".to_string()),
                ("GIT_CONFIG_KEY_0".to_string(), "http.https://github.com/.extraheader".to_string()),
                ("GIT_CONFIG_VALUE_0".to_string(), format!("AUTHORIZATION: basic {basic}")),
                ("GIT_CONFIG_KEY_1".to_string(), "credential.helper".to_string()),
                ("GIT_CONFIG_VALUE_1".to_string(), String::new()),
                ("GIT_TERMINAL_PROMPT".to_string(), "0".to_string()),
            ]
        );
        assert_eq!(
            account.gh_env(),
            vec![
                ("GH_TOKEN".to_string(), "ghp_secret123".to_string()),
                ("GH_PROMPT_DISABLED".to_string(), "1".to_string())
            ]
        );
        let other = AsAccount::new("Job", "ghe.example.com", "t");
        let names: Vec<String> = other.gh_env().into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["GH_TOKEN", "GH_HOST", "GH_ENTERPRISE_TOKEN", "GH_PROMPT_DISABLED"]);
        assert_eq!(other.git_env()[1].1, "http.https://ghe.example.com/.extraheader");
        let printed = format!("{account:?}");
        assert!(!printed.contains("ghp_secret123") && printed.contains("Work"), "{printed}");
    }

    #[test]
    fn a_remote_is_read_in_every_form_github_gives() {
        let https = parse_remote("https://github.com/Octet/Site.git").unwrap();
        assert_eq!((https.scheme.as_str(), https.host.as_str()), ("https", "github.com"));
        assert_eq!((https.owner.as_str(), https.name.as_str()), ("Octet", "Site"));
        assert!(!https.over_ssh());
        let ssh = parse_remote("git@github.com:octet/site.git").unwrap();
        assert!(ssh.over_ssh());
        assert_eq!((ssh.owner.as_str(), ssh.name.as_str()), ("octet", "site"));
        let ssh_url = parse_remote("ssh://git@GitHub.com:22/octet/site").unwrap();
        assert!(ssh_url.over_ssh() && ssh_url.host == "github.com");
        let user = parse_remote("https://me@github.com/octet/site/").unwrap();
        assert_eq!(user.name, "site");
        assert_eq!(parse_remote("http://127.0.0.1:4000/o/n.git").unwrap().host, "127.0.0.1:4000");
        for not in [
            r"C:\work\remote.git",
            "C:/work/remote.git",
            "/srv/git/remote.git",
            "file:///srv/remote.git",
            "https://github.com/only-owner",
            "https://github.com/a/b/c",
            "../remote",
        ] {
            assert_eq!(parse_remote(not), None, "{not}");
        }
        // upstream, github, origin, then any.
        let remotes = |names: &[(&str, &str)]| {
            names
                .iter()
                .map(|(name, url)| Remote { name: name.to_string(), url: url.to_string() })
                .collect::<Vec<_>>()
        };
        let found = remotes(&[
            ("zz", "https://github.com/z/z"),
            ("origin", "git@github.com:me/fork.git"),
            ("upstream", "https://github.com/them/site.git"),
        ]);
        let (pointed, name) = resolve(&found).unwrap();
        assert_eq!((pointed.owner.as_str(), name.as_str()), ("them", "upstream"));
        let only = remotes(&[("mine", "/srv/x.git"), ("other", "https://github.com/a/b")]);
        assert_eq!(resolve(&only).unwrap().1, "other");
        assert_eq!(resolve(&remotes(&[("origin", "/srv/x.git")])), None);
        let wanted = GithubRepository { host: "github.com".into(), owner: "ME".into(), name: "Fork".into() };
        assert_eq!(remote_for(&found, &wanted).unwrap().1, "origin");
    }

    #[test]
    fn the_token_goes_only_to_https_on_the_accounts_host() {
        let account = AsAccount::new("Work", "github.com", "t");
        assert!(account.reaches("https://github.com/o/n.git"));
        assert!(account.reaches("https://x@github.com/o/n.git"));
        assert!(!account.reaches("git@github.com:o/n.git"));
        assert!(!account.reaches("ssh://git@github.com/o/n.git"));
        assert!(!account.reaches("https://gitlab.com/o/n.git"));
        assert!(!account.reaches("https://github.com.evil.example/o/n.git"));
        assert!(!account.reaches("/srv/x.git"));
    }

    #[test]
    fn names_and_hosts_are_checked() {
        assert_eq!(check_repository(" me/site.git ").unwrap(), ("me".into(), "site".into()));
        assert_eq!(check_repository("my-org/a_b.c").unwrap(), ("my-org".into(), "a_b.c".into()));
        for bad in ["site", "me/", "/site", "me/si te", "me/../x", "-me/site", "me/si;te", "a/b/c"] {
            let err = check_repository(bad).unwrap_err().to_string();
            assert!(
                err.starts_with("Name a repository as owner/name") || err.starts_with("A repository's name"),
                "{bad}: {err}"
            );
        }
        assert_eq!(check_host(" GitHub.com ").unwrap(), "github.com");
        assert_eq!(check_host("https://ghe.example.com/").unwrap(), "ghe.example.com");
        assert!(
            check_host("ghe.example.com/x").is_err() && check_host("").is_err() && check_host("-x").is_err()
        );
    }

    #[test]
    fn the_logins_of_gh_are_read_from_its_json_and_from_its_words() {
        let json = r#"{"hosts":{"github.com":[
            {"state":"success","active":true,"host":"github.com","login":"work-me","tokenSource":"keyring"},
            {"state":"success","active":false,"host":"github.com","login":"home-me","tokenSource":"keyring"}
        ]}}"#;
        let read = read_status_json(json).unwrap();
        assert_eq!(
            read,
            vec![
                GithubLogin { host: "github.com".into(), login: "work-me".into(), active: true },
                GithubLogin { host: "github.com".into(), login: "home-me".into(), active: false },
            ]
        );
        assert_eq!(read_status_json("unknown flag: --json"), None);
        let words = "github.com\n  ✓ Logged in to github.com account work-me (keyring)\n  - Active account: true\n  \
                     - Token: gho_****\n\n  ✓ Logged in to github.com account home-me (keyring)\n  - Active account: \
                     false\nghe.example.com\n  ✓ Logged in to ghe.example.com as old-me (oauth_token)\n";
        let read = read_status_text(words);
        assert_eq!(read.len(), 3);
        assert!(read[0].active && !read[1].active && !read[2].active);
        assert_eq!(read[2].login, "old-me");
        let old = "github.com\n  ✓ Logged in to github.com as me (keyring)\n";
        assert!(read_status_text(old)[0].active, "a host without the line has its first active");
        assert!(read_status_text("You are not logged into any GitHub hosts.").is_empty());
    }

    #[test]
    fn a_gh_that_is_not_there_has_no_logins_and_no_token() {
        let nowhere = std::env::temp_dir().join("octet-no-gh-here-at-all").join("gh");
        assert!(gh_logins_with(nowhere.as_os_str()).is_empty());
        let err = gh_token_with(nowhere.as_os_str(), "github.com", "me").unwrap_err().to_string();
        assert_eq!(err, "The gh program is not installed on this computer.");
        assert!(gh_token_with(nowhere.as_os_str(), "github.com", "--x").is_err());
    }

    #[test]
    fn githubs_refusal_names_the_account() {
        let account = AsAccount::new("Work", "github.com", "t");
        let err = refused(
            "push",
            Some(&account),
            anyhow!("unable to access 'https://github.com/o/n.git/': The requested URL returned error: 403"),
        );
        assert_eq!(
            err.to_string(),
            "GitHub refused the push as Work: unable to access 'https://github.com/o/n.git/': The requested URL \
             returned error: 403."
        );
        let other = refused("push", Some(&account), anyhow!("src refspec main does not match any"));
        assert_eq!(other.to_string(), "src refspec main does not match any");
        let nobody = refused("push", None, anyhow!("403"));
        assert_eq!(nobody.to_string(), "403");
        assert_eq!(
            github_reason(
                r#"{"message":"Repository creation failed.","errors":[{"resource":"Repository","code":"custom","field":"name","message":"name already exists on this account"}]}"#
            ),
            "name already exists on this account"
        );
        assert_eq!(github_reason(r#"{"message":"Bad credentials."}"#), "Bad credentials");
        assert_eq!(github_reason("not json"), "it gave no reason");
    }

    #[test]
    fn extracts_actions_run_ids_only_from_actions_urls() {
        assert_eq!(
            extract_actions_run_id("https://github.com/org/repo/actions/runs/123456789/job/987654"),
            Some("123456789".into())
        );
        assert_eq!(extract_actions_run_id("https://github.com/org/repo/actions/runs/42"), Some("42".into()));
        assert_eq!(
            extract_actions_run_id("https://ghe.example.com/org/repo/actions/runs/555/attempts/2?pr=1"),
            Some("555".into())
        );
        assert_eq!(extract_actions_run_id("https://circleci.com/gh/org/repo/123"), None);
        assert_eq!(extract_actions_run_id("https://github.com/org/repo/pull/12"), None);
        assert_eq!(extract_actions_run_id("https://github.com/org/repo/actions/runs/abc/job/1"), None);
        assert_eq!(extract_actions_run_id("https://github.com/org/repo/actions/runs/"), None);
    }

    #[test]
    fn rerun_failed_checks_rejects_empty_and_non_numeric_run_ids() {
        let nowhere = std::env::temp_dir().join("octet-no-gh-here-at-all").join("gh");
        let dir = std::env::temp_dir();

        let empty_err =
            rerun_failed_checks_with(nowhere.as_os_str(), &dir, &[], None).unwrap_err().to_string();
        assert_eq!(empty_err, "No failed workflow runs to re-run.");

        for bad in ["--all", "123; rm -rf /", "", "-1", "12a3", "123 456"] {
            let err = rerun_failed_checks_with(nowhere.as_os_str(), &dir, &[bad.to_string()], None)
                .unwrap_err()
                .to_string();
            assert!(err.contains("Invalid workflow run id"), "bad={bad:?} err={err}");
        }
    }

    #[test]
    fn parses_pr_checks_and_comments_with_utf8_safe_truncation() {
        let checks_json = r#"[
            {"name":"test","state":"FAILURE","bucket":"fail","link":"https://github.com/o/r/actions/runs/888/job/1","workflow":"CI"},
            {"name":"lint","state":"SUCCESS","bucket":"pass","link":"https://ci.example.com/1","workflow":null}
        ]"#;
        let checks = parse_pr_checks(checks_json).unwrap();
        assert_eq!(checks.len(), 2);
        assert_eq!(checks[0].run_id.as_deref(), Some("888"));
        assert_eq!(checks[0].bucket, "fail");
        assert_eq!(checks[1].run_id, None);

        let view_json = r#"{
            "comments": [
                {"id":"IC_1","author":{"login":"bob"},"body":"General note","createdAt":"2026-12-15T10:05:00Z","url":"https://github.com/o/r/pull/1#ic1"}
            ],
            "reviews": [
                {"id":"PRR_1","author":{"login":"carol"},"body":"   ","submittedAt":"2026-12-15T10:01:00Z"},
                {"id":"PRR_2","author":{"login":"carol"},"body":"Please fix","submittedAt":"2026-12-15T10:06:00Z","url":"https://github.com/o/r/pull/1#prr2"}
            ]
        }"#;
        let view_comments = parse_pr_view_comments(view_json);
        assert_eq!(view_comments.len(), 2);
        assert_eq!(view_comments[0].author, "bob");
        assert_eq!(view_comments[1].author, "carol");

        let inline_json = r#"[
            {"id":101,"user":{"login":"alice"},"body":"Check this","path":"src/main.rs","line":42,"created_at":"2026-12-15T10:00:00Z","html_url":"https://github.com/o/r/pull/1#r101"},
            {"id":102,"user":{"login":"dan"},"body":"Old line","path":"src/lib.rs","line":null,"original_line":9,"created_at":"2026-12-15T10:02:00Z"}
        ]"#;
        let inline_comments = parse_pr_inline_comments(inline_json);
        assert_eq!(inline_comments.len(), 2);
        assert_eq!(inline_comments[0].path.as_deref(), Some("src/main.rs"));
        assert_eq!(inline_comments[0].line, Some(42));
        assert_eq!(inline_comments[1].line, Some(9));

        // UTF-8 safe truncation on multi-byte characters
        let emojis = "🚀".repeat(600); // 2400 bytes
        let truncated = truncate_body(&emojis, PR_COMMENT_BODY_MAX);
        assert!(truncated.ends_with('…'));
        assert!(truncated.len() <= PR_COMMENT_BODY_MAX + "…".len());
    }

    #[test]
    fn cap_pr_check_log_enforces_line_and_byte_caps_utf8_safely() {
        // Short log stays intact and untruncated.
        let (log, trunc) = cap_pr_check_log("line 1\nline 2\n", 200, 32 * 1024);
        assert_eq!(log, "line 1\nline 2");
        assert!(!trunc);

        // More than 200 lines keeps the last 200 lines.
        let many_lines = (1..=250).map(|i| format!("line-{i}")).collect::<Vec<_>>().join("\n");
        let (log, trunc) = cap_pr_check_log(&many_lines, PR_CHECK_LOG_MAX_LINES, PR_CHECK_LOG_MAX_BYTES);
        assert!(trunc);
        let kept: Vec<&str> = log.lines().collect();
        assert_eq!(kept.len(), PR_CHECK_LOG_MAX_LINES);
        assert_eq!(kept[0], "line-51");
        assert_eq!(kept[199], "line-250");

        // Multi-byte UTF-8 exceeding 32 KiB trims on a valid char boundary.
        let utf8_heavy = "🔥".repeat(10_000); // 40,000 bytes, 1 line
        let (log, trunc) = cap_pr_check_log(&utf8_heavy, PR_CHECK_LOG_MAX_LINES, PR_CHECK_LOG_MAX_BYTES);
        assert!(trunc);
        assert!(log.len() <= PR_CHECK_LOG_MAX_BYTES);
        assert!(log.chars().all(|c| c == '🔥'));
    }

    #[test]
    fn rate_limit_detection_and_header_parsing() {
        for hit in [
            "HTTP 403: API rate limit exceeded for user ID 123.",
            "You have exceeded a secondary rate limit. Please wait a few minutes.",
            "HTTP 429: Too Many Requests",
            "GitHub returned status 429",
            "X-RateLimit-Remaining: 0",
            "Triggered an abuse detection mechanism",
        ] {
            assert!(looks_like_rate_limit(hit), "expected rate limit: {hit}");
        }
        for miss in [
            "HTTP 403: Resource not accessible by integration",
            "HTTP 502: Bad Gateway",
            "no pull requests found for branch \"fix-rate-limit\"",
            "",
        ] {
            assert!(!looks_like_rate_limit(miss), "unexpected rate limit: {miss}");
        }

        let now = 1_700_000_000u64;
        assert_eq!(parse_rate_limit_reset_at([("Retry-After", "120")], now), Some(Duration::from_secs(120)));
        assert_eq!(
            parse_rate_limit_reset_at(
                [("x-ratelimit-remaining", "0"), ("x-ratelimit-reset", "1700000300")],
                now
            ),
            Some(Duration::from_secs(300))
        );
        // Non-zero remaining means quota is not exhausted.
        assert_eq!(
            parse_rate_limit_reset_at(
                [("X-RateLimit-Remaining", "42"), ("X-RateLimit-Reset", "1700000300")],
                now
            ),
            None
        );
        // Reset timestamp in the past clamps cleanly to 0s.
        assert_eq!(
            parse_rate_limit_reset_at(
                [("X-RateLimit-Remaining", "0"), ("X-RateLimit-Reset", "1699999900")],
                now
            ),
            Some(Duration::from_secs(0))
        );
    }

    #[test]
    fn etag_cache_sends_if_none_match_serves_304_and_isolates_tokens() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let mut seen_headers: Vec<Option<String>> = Vec::new();
            for step in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut if_none_match = None;
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap() > 0 {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = trimmed.split_once(':') {
                        if k.eq_ignore_ascii_case("if-none-match") {
                            if_none_match = Some(v.trim().to_string());
                        }
                    }
                    line.clear();
                }
                seen_headers.push(if_none_match.clone());
                let response = match step {
                    0 => {
                        let body = r#"{"login":"alice"}"#;
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nETag: \"v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                    }
                    1 if if_none_match.as_deref() == Some("\"v1\"") => {
                        "HTTP/1.1 304 Not Modified\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n".to_string()
                    }
                    _ => {
                        let body = r#"{"login":"bob"}"#;
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nETag: \"v2\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                    }
                };
                stream.write_all(response.as_bytes()).unwrap();
            }
            seen_headers
        });

        let cache = Mutex::new(HashMap::new());
        let url = format!("http://{addr}/user");
        // 1st call for alice: 200 OK, stores ETag "v1" + body.
        let body1 = get_cached_in(&cache, &url, "token-alice", Duration::from_secs(5))
            .ok()
            .expect("first GET succeeds");
        assert_eq!(body1, r#"{"login":"alice"}"#);
        // 2nd call for alice: sends If-None-Match: "v1", server answers 304, returns cached body!
        let body2 = get_cached_in(&cache, &url, "token-alice", Duration::from_secs(5))
            .ok()
            .expect("304 GET serves cached body");
        assert_eq!(body2, r#"{"login":"alice"}"#);
        // Call for bob (different token): does NOT send alice's ETag or receive alice's body.
        let body3 = get_cached_in(&cache, &url, "token-bob", Duration::from_secs(5))
            .ok()
            .expect("separate token GET succeeds");
        assert_eq!(body3, r#"{"login":"bob"}"#);

        let seen = server.join().unwrap();
        assert_eq!(seen, vec![None, Some("\"v1\"".to_string()), None]);
        assert!(!etag_cache_key("token-alice", &url).contains("token-alice"));
    }
}
