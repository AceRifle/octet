//! Fetching a project onto this computer (`git clone`), where a project in
//! a folder came from, and whether git and the GitHub CLI are ready.
//!
//! A clone never waits for a person: git is told not to ask for a name or
//! a password (and no helper program of the system's may ask either, nor
//! open a window), and `ssh` is run so that it never asks. When the host
//! turns this computer away, the answer says what to do in plain words.

use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use octet_core::proc::{own_group, stop_tree};
use octet_core::proto::Origin;

use super::{gh_program, git, git_command, git_program, has_changes, head, locate};

/// The shortest time between two lines of git's progress that are passed
/// on: a few a second at most.
pub const SAID_EVERY: Duration = Duration::from_millis(250);
/// How often a clone looks whether it was stopped.
const LOOK_EVERY: Duration = Duration::from_millis(50);
/// How much of what git said is kept for the sentence when it fails.
const KEPT_LINES: usize = 40;

/// What the clone was told to stop with.
pub const STOPPED: &str = "The clone was stopped, and nothing of it was kept.";

const EXAMPLES: &str =
    "https://github.com/you/project.git, git@github.com:you/project.git, ssh://… or file://…";

// ───────────────────────── the address ─────────────────────────

/// Whether `address` is one git may be handed to clone from. Only plain
/// addresses are taken: `https://`, `http://`, `ssh://`, `git://`,
/// `file://` and `user@host:path`. Nothing that git could read as one of
/// its options (it starts with `-`, or names a computer or a user that
/// does), and none of git's `<transport>::<address>` forms (`ext::…` runs
/// a command).
pub fn check_address(address: &str) -> Result<()> {
    let address = address.trim();
    if address.is_empty() {
        bail!("Say which project to clone: its address, such as {EXAMPLES}");
    }
    if address.chars().any(char::is_control) {
        bail!("That is not an address Octet can clone from. Give one like {EXAMPLES}");
    }
    if address.starts_with('-') {
        bail!("`{address}` is not an address but looks like one of git's options, so it was not used. Give one like {EXAMPLES}");
    }
    if let Some((transport, _)) = address.split_once("::") {
        let mut letters = transport.chars();
        let named = letters.next().is_some_and(|first| first.is_ascii_alphabetic())
            && letters.all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c));
        if named {
            bail!(
                "Octet does not clone through one of git's helper programs (`{transport}::…`). Give an address like {EXAMPLES}"
            );
        }
    }
    let lower = address.to_ascii_lowercase();
    for scheme in ["https://", "http://", "ssh://", "git://", "file://"] {
        if !lower.starts_with(scheme) {
            continue;
        }
        let rest = &address[scheme.len()..];
        let place = rest.split(['/', '?', '#']).next().unwrap_or_default();
        if scheme != "file://" && place.is_empty() {
            bail!("`{address}` names no computer to clone from. Give an address like {EXAMPLES}");
        }
        if place.split(['@', ':']).any(|part| part.starts_with('-')) {
            bail!("`{address}` is not an address Octet can clone from. Give one like {EXAMPLES}");
        }
        if scheme == "file://" && rest.trim_matches('/').is_empty() {
            bail!("`{address}` names no folder to clone from.");
        }
        return Ok(());
    }
    // `git@github.com:you/project.git`
    if let Some((who, path)) = address.split_once(':') {
        if let Some((user, host)) = who.split_once('@') {
            let plain = |part: &str| {
                !part.is_empty() && !part.starts_with('-') && !part.contains(['/', '\\', ' ', '@'])
            };
            if plain(user) && plain(host) && !path.trim().is_empty() {
                return Ok(());
            }
        }
    }
    bail!("`{address}` is not an address Octet can clone from. Give one like {EXAMPLES}")
}

/// Whether `branch` can be the name of a branch to check out (and cannot
/// be taken for anything else).
pub fn check_branch(branch: &str) -> Result<()> {
    let plain = !branch.is_empty()
        && !branch.starts_with(['-', '/', '.'])
        && !branch.ends_with(['/', '.'])
        && !branch.ends_with(".lock")
        && !branch.contains("..")
        && !branch.contains("@{")
        && !branch.chars().any(|c| c.is_control() || c.is_whitespace() || "~^:?*[\\".contains(c));
    if !plain {
        bail!("`{branch}` is not the name of a branch.");
    }
    Ok(())
}

/// The name a project's folder gets, taken from its address
/// (`…/octet.git` → `octet`). `None` when the address names none.
pub fn project_name(address: &str) -> Option<String> {
    let trimmed = address.trim().trim_end_matches(['/', '\\']);
    // `https://github.com` names a computer, not a project on it.
    if let Some((_, rest)) = trimmed.split_once("://") {
        if !rest.contains(['/', '\\']) {
            return None;
        }
    }
    let last = trimmed.rsplit(['/', '\\', ':']).next()?;
    let name = last.strip_suffix(".git").unwrap_or(last).trim();
    (!name.is_empty() && name != "." && name != "..").then(|| name.to_string())
}

/// The computer an address names, for sentences: `github.com`, or "this
/// computer" for a folder of its own.
fn host_of(address: &str) -> String {
    let address = address.trim();
    let lower = address.to_ascii_lowercase();
    if lower.starts_with("file://") {
        return "This computer".to_string();
    }
    let place = match address.split_once("://") {
        Some((_, rest)) => rest.split(['/', '?', '#']).next().unwrap_or_default(),
        None => address.split_once(':').map_or(address, |(who, _)| who),
    };
    let host = place.rsplit('@').next().unwrap_or(place);
    // A port, but not the inside of `[::1]`.
    let host = match host.rsplit_once(':') {
        Some((name, port)) if !name.ends_with(':') && port.chars().all(|c| c.is_ascii_digit()) => name,
        _ => host,
    };
    if host.is_empty() {
        "The computer it is on".to_string()
    } else {
        host.to_string()
    }
}

fn same_address(one: &str, other: &str) -> bool {
    let plain = |address: &str| {
        let address = address.trim().trim_end_matches('/');
        address.strip_suffix(".git").unwrap_or(address).to_ascii_lowercase()
    };
    plain(one) == plain(other)
}

/// Whether `dir` is the top folder of a clone of `address`.
pub fn is_clone_of(dir: &Path, address: &str) -> bool {
    let Some((_, below)) = locate(dir) else { return false };
    below.as_os_str().is_empty()
        && git(dir, ["remote", "get-url", "origin"]).is_ok_and(|said| same_address(&said, address))
}

// ───────────────────────── cloning ─────────────────────────

/// A clone to make.
pub struct Cloning<'a> {
    /// Already checked with [`check_address`].
    pub address: &'a str,
    pub branch: Option<&'a str>,
    /// Where the project goes: a folder that is not there or is empty.
    pub into: &'a Path,
    /// The folder git writes into until the clone is whole: beside `into`,
    /// not there yet. It becomes `into` at the very end, so a clone that
    /// was cut off never looks like a whole one.
    pub scratch: &'a Path,
    /// The GitHub account the clone runs as (its token for the address's
    /// host over https, [`crate::AsAccount::git_env`]); `None`: the
    /// person's own setup.
    pub account: Option<&'a crate::AsAccount>,
}

/// How a clone ended well.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cloned {
    /// The project was cloned.
    Fresh,
    /// The folder was a clone of the same address already: nothing was done.
    There,
}

/// Clone the project. `said` hears git's progress, a line at a time and
/// not more often than [`SAID_EVERY`]. Setting `stop` stops git (and what
/// it started) and removes what it had made; the answer is then
/// [`STOPPED`]. Nothing that was there before is ever removed.
pub fn clone(job: &Cloning, stop: &AtomicBool, said: impl FnMut(&str)) -> Result<Cloned> {
    // GitHub refusing the account is told as that.
    clone_as(job, stop, said).map_err(|err| crate::github::refused("clone", job.account, err))
}

fn clone_as(job: &Cloning, stop: &AtomicBool, mut said: impl FnMut(&str)) -> Result<Cloned> {
    check_address(job.address)?;
    if let Some(branch) = job.branch {
        check_branch(branch)?;
    }
    let into = job.into;
    let mut was_empty = false;
    match std::fs::symlink_metadata(into) {
        Ok(found) if found.is_dir() => {
            let empty = std::fs::read_dir(into)
                .with_context(|| format!("Octet could not look into {}", into.display()))?
                .next()
                .is_none();
            if empty {
                was_empty = true;
            } else if is_clone_of(into, job.address) {
                return Ok(Cloned::There);
            } else {
                bail!(
                    "{} already holds something else, so the project was not cloned there. Choose another \
                     folder, or empty this one first.",
                    into.display()
                );
            }
        }
        Ok(_) => bail!("{} is a file, so the project cannot be cloned there.", into.display()),
        Err(_) => {}
    }
    let parent = job.scratch.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)
        .with_context(|| format!("Octet could not make the folder {}", parent.display()))?;
    if job.scratch.exists() {
        bail!("{} is in the way of the clone.", job.scratch.display());
    }

    let mut command = git_command(parent);
    // No helper program may ask (or open a window), and neither may ssh.
    command.args(["-c", "core.askPass=", "-c", "credential.interactive=never"]);
    command.env_remove("GIT_ASKPASS").env_remove("SSH_ASKPASS");
    command.env("GCM_INTERACTIVE", "never").env("SSH_ASKPASS_REQUIRE", "never");
    if std::env::var_os("GIT_SSH_COMMAND").is_none()
        && std::env::var_os("GIT_SSH").is_none()
        && git(parent, ["config", "--get", "core.sshCommand"]).is_err()
    {
        command.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
    }
    if let Some(account) = job.account {
        command.envs(account.git_env());
    }
    command.args(["clone", "--progress"]);
    if let Some(branch) = job.branch {
        command.arg(format!("--branch={branch}"));
    }
    // The address is an address and nothing else.
    command.arg("--").arg(job.address).arg(job.scratch);
    command.stdout(Stdio::null()).stderr(Stdio::piped());
    own_group(&mut command);
    let mut child = command.spawn().context("could not run git. Is git installed?")?;

    let (lines, heard) = mpsc::channel::<String>();
    let reader = child.stderr.take().map(|stderr| std::thread::spawn(move || read_lines(stderr, &lines)));
    let mut kept: Vec<String> = Vec::new();
    let mut last_said: Option<Instant> = None;
    let mut keep = |line: String, said: &mut dyn FnMut(&str), last: &mut Option<Instant>| {
        let line = line.trim().to_string();
        if line.is_empty() || line.starts_with("Cloning into") {
            return;
        }
        if last.is_none_or(|at| at.elapsed() >= SAID_EVERY) {
            said(&line);
            *last = Some(Instant::now());
        }
        // Progress is said again and again; only its newest form is kept.
        if let Some(previous) = kept.last() {
            if progress_of(previous).is_some() && progress_of(previous) == progress_of(&line) {
                kept.pop();
            }
        }
        kept.push(line);
        if kept.len() > KEPT_LINES {
            kept.remove(0);
        }
    };
    let status: ExitStatus = loop {
        while let Ok(line) = heard.try_recv() {
            keep(line, &mut said, &mut last_said);
        }
        if stop.load(Ordering::SeqCst) {
            stop_tree(&mut child);
            if let Some(reader) = reader {
                let _ = reader.join();
            }
            remove_all(job.scratch);
            bail!(STOPPED);
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(LOOK_EVERY),
            Err(err) => {
                stop_tree(&mut child);
                remove_all(job.scratch);
                bail!("Octet lost track of git while it was cloning: {err}");
            }
        }
    };
    if let Some(reader) = reader {
        let _ = reader.join();
    }
    while let Ok(line) = heard.try_recv() {
        keep(line, &mut |_| {}, &mut last_said);
    }
    if !status.success() {
        remove_all(job.scratch);
        bail!("{}", plain_words(&kept.join("\n"), job.address, job.branch));
    }
    if stop.load(Ordering::SeqCst) {
        remove_all(job.scratch);
        bail!(STOPPED);
    }
    // Whole: it takes its place.
    if was_empty {
        let _ = std::fs::remove_dir(into);
    }
    if let Err(err) = std::fs::rename(job.scratch, into) {
        remove_all(job.scratch);
        if was_empty {
            let _ = std::fs::create_dir(into);
        }
        bail!("The project was cloned, but could not be put into {}: {err}", into.display());
    }
    Ok(Cloned::Fresh)
}

/// What git writes, cut into lines at line ends and at the returns its
/// progress uses.
pub(crate) fn read_lines(mut from: impl Read, to: &mpsc::Sender<String>) {
    let mut buffer = [0u8; 4096];
    let mut line: Vec<u8> = Vec::new();
    loop {
        match from.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                for &byte in &buffer[..read] {
                    if byte == b'\n' || byte == b'\r' {
                        if !line.is_empty() {
                            let _ = to.send(String::from_utf8_lossy(&line).into_owned());
                            line.clear();
                        }
                    } else {
                        line.push(byte);
                    }
                }
            }
        }
    }
    if !line.is_empty() {
        let _ = to.send(String::from_utf8_lossy(&line).into_owned());
    }
}

/// The step a line of progress is about (`Receiving objects`), if it is one.
pub(crate) fn progress_of(line: &str) -> Option<&str> {
    let (step, rest) = line.split_once(':')?;
    rest.trim_start().chars().next().filter(char::is_ascii_digit).map(|_| step)
}

/// Remove a folder that a clone made, also when git left files in it that
/// may not be written to, and also when a program lets go of it late.
pub(crate) fn remove_all(dir: &Path) {
    let _ = remove_folder(dir);
}

/// Remove a folder and everything in it, as [`remove_all`] does: tried for
/// about four seconds (`OCTET_REMOVE_TRIES` tries a tenth of a second
/// apart, 40 unless the tests say fewer). `Ok` when the folder is gone (or
/// was never there); otherwise the last error. A link is removed itself,
/// never followed.
pub fn remove_folder(dir: &Path) -> std::io::Result<()> {
    let tries = std::env::var("OCTET_REMOVE_TRIES").ok().and_then(|tries| tries.parse::<u32>().ok());
    let tries = tries.unwrap_or(40).max(1);
    let mut last = None;
    for attempt in 0..tries {
        if std::fs::symlink_metadata(dir).is_err() {
            return Ok(());
        }
        match std::fs::remove_dir_all(dir) {
            Ok(()) => return Ok(()),
            Err(err) => last = Some(err),
        }
        if attempt == 0 {
            allow_writing(dir);
        }
        if attempt + 1 < tries {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    match std::fs::symlink_metadata(dir) {
        Err(_) => Ok(()),
        Ok(_) => Err(last.unwrap_or_else(|| std::io::Error::other("the folder is still there"))),
    }
}

fn allow_writing(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            allow_writing(&path);
        } else if kind.is_file() {
            if let Ok(meta) = entry.metadata() {
                let mut permissions = meta.permissions();
                if permissions.readonly() {
                    #[allow(clippy::permissions_set_readonly_false)]
                    permissions.set_readonly(false);
                    let _ = std::fs::set_permissions(&path, permissions);
                }
            }
        }
    }
}

/// What went wrong, in plain words, from what git said.
fn plain_words(said: &str, address: &str, branch: Option<&str>) -> String {
    let host = host_of(address);
    let has = |words: &[&str]| words.iter().any(|word| said.to_lowercase().contains(&word.to_lowercase()));
    let github = host.to_ascii_lowercase().ends_with("github.com");
    if let Some(branch) = branch {
        if has(&["remote branch", "not found in upstream"]) && said.contains(branch) {
            return format!("The project has no branch called “{branch}”.");
        }
    }
    if has(&["host key verification failed"]) {
        return format!(
            "This computer does not know {host} yet, so git did not connect to it. Connect to it once in a \
             terminal on this computer and accept its key (for example: ssh -T git@{host}), then try again."
        );
    }
    let turned_away = has(&[
        "could not read username",
        "could not read password",
        "unable to get password",
        "unable to get username",
        "authentication failed",
        "terminal prompts disabled",
        "permission denied (publickey",
        "returned error: 401",
        "returned error: 403",
        "access denied",
        "invalid username or password",
        "cannot prompt because user interactivity has been disabled",
    ]);
    if turned_away {
        return if github {
            format!(
                "{host} did not let this computer in. Sign this computer in to GitHub once: gh auth login"
            )
        } else {
            format!(
                "{host} did not let this computer in. Give this computer access to the project there (sign in \
                 once with git in a terminal on this computer), then try again."
            )
        };
    }
    if has(&["repository not found", "does not appear to be a git repository", "returned error: 404"]) {
        return if github {
            format!(
                "There is no project at {address}, or {host} does not let this computer see it. Check the \
                 address; for a private project, sign this computer in to GitHub once: gh auth login"
            )
        } else {
            format!("There is no project at {address}. Check the address, then try again.")
        };
    }
    let unreachable = has(&[
        "could not resolve host",
        "failed to connect",
        "couldn't connect",
        "connection refused",
        "connection timed out",
        "timed out",
        "network is unreachable",
        "no route to host",
        "could not connect",
        "unable to access",
        "could not read from remote repository",
    ]);
    if unreachable {
        return format!(
            "{host} could not be reached from this computer. Check the address and the network, then try again."
        );
    }
    let last = said.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or("it stopped");
    let last = last.trim().trim_start_matches("fatal: ").trim_start_matches("error: ");
    format!("git could not clone {address}: {last}")
}

// ───────────────────────── where a project came from ─────────────────────────

/// Where the project in `dir` came from: its remote `origin`, the branch it
/// is on, and whether work there would be missing from a fresh clone. All
/// empty for a folder that is not in a git project. (`setup` is left for
/// the caller, which reads it with [`super::file_at`].)
pub fn origin(dir: &Path) -> Origin {
    let Some((root, _)) = locate(dir) else { return Origin::default() };
    let filled =
        |said: Result<String>| said.ok().map(|said| said.trim().to_string()).filter(|said| !said.is_empty());
    let address = filled(git(dir, ["remote", "get-url", "origin"]));
    let branch = filled(git(dir, ["symbolic-ref", "--quiet", "--short", "HEAD"]));
    let changes = has_changes(dir).unwrap_or(false);
    let count =
        |args: &[&str]| git(dir, args).ok().and_then(|said| said.trim().parse::<u64>().ok()).unwrap_or(0);
    let unpushed = head(dir).is_some()
        && match filled(git(dir, ["rev-parse", "--verify", "--quiet", "@{upstream}"])) {
            Some(_) => count(&["rev-list", "--count", "@{upstream}..HEAD"]) > 0,
            // No upstream: whatever is on no remote branch was never pushed.
            None => count(&["rev-list", "--count", "HEAD", "--not", "--remotes"]) > 0,
        };
    Origin { address, branch, unpushed, changes, root: Some(root), setup: None }
}

// ───────────────────────── git and the GitHub CLI ─────────────────────────

fn quiet(command: &mut Command) -> &mut Command {
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    own_group(command);
    command
}

/// Wait for a program for `limit` at most; stopped after that.
fn finish(mut child: Child, limit: Duration) -> Option<(bool, String)> {
    let deadline = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut said = String::new();
                if let Some(mut out) = child.stdout.take() {
                    let _ = out.read_to_string(&mut said);
                }
                if let Some(mut err) = child.stderr.take() {
                    let _ = err.read_to_string(&mut said);
                }
                return Some((status.success(), said));
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(LOOK_EVERY),
            _ => {
                stop_tree(&mut child);
                return None;
            }
        }
    }
}

/// git's own words for its version (`git version 2.47.1`), or `None` when
/// git is not installed.
pub fn git_version() -> Option<String> {
    let child = quiet(Command::new(git_program()).arg("--version")).spawn().ok()?;
    let (ok, said) = finish(child, Duration::from_secs(20))?;
    let line = said.lines().next().unwrap_or_default().trim().to_string();
    (ok && !line.is_empty()).then_some(line)
}

/// Whether the GitHub CLI is here and signed in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GhStatus {
    /// Not installed.
    Missing,
    SignedIn,
    /// Installed, not signed in (or it did not answer): what it said.
    SignedOut(String),
}

/// Ask the GitHub CLI whether it is signed in (`gh auth status`).
pub fn gh_status() -> GhStatus {
    let mut command = Command::new(gh_program());
    command.args(["auth", "status"]).env("GH_PROMPT_DISABLED", "1").env("GH_NO_UPDATE_NOTIFIER", "1");
    let Ok(child) = quiet(&mut command).spawn() else { return GhStatus::Missing };
    match finish(child, Duration::from_secs(20)) {
        Some((true, _)) => GhStatus::SignedIn,
        Some((false, said)) => GhStatus::SignedOut(
            said.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default().into(),
        ),
        None => GhStatus::SignedOut("The GitHub CLI did not answer.".into()),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// An empty folder of this test's own.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("octet-clone-{name}-{}", octet_core::new_id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_folder_is_removed_with_read_only_files_and_says_so() {
        let dir = scratch("remove-folder");
        std::fs::create_dir_all(dir.join(".git").join("objects")).unwrap();
        let locked = dir.join(".git").join("objects").join("pack");
        std::fs::write(&locked, "kept by git").unwrap();
        let mut permissions = std::fs::metadata(&locked).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&locked, permissions).unwrap();
        assert!(remove_folder(&dir).is_ok());
        assert!(std::fs::symlink_metadata(&dir).is_err(), "the folder is still there");
        // A folder that is not there is gone already.
        assert!(remove_folder(&dir).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_cannot_be_removed_says_why() {
        use std::os::unix::fs::PermissionsExt;
        std::env::set_var("OCTET_REMOVE_TRIES", "2");
        let dir = scratch("remove-folder-held");
        let shut = dir.join("shut");
        std::fs::create_dir_all(&shut).unwrap();
        std::fs::write(shut.join("inside.txt"), "x").unwrap();
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o555)).unwrap();
        let held = remove_folder(&dir);
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o755)).unwrap();
        // (Run as root, nothing is ever refused.)
        if held.is_ok() {
            return;
        }
        assert_eq!(held.unwrap_err().kind(), std::io::ErrorKind::PermissionDenied);
        assert!(dir.join("shut").join("inside.txt").exists());
        assert!(remove_folder(&dir).is_ok());
    }

    #[test]
    fn only_plain_addresses_are_taken() {
        for good in [
            "https://github.com/me/octet.git",
            "http://127.0.0.1:8080/x.git",
            "ssh://git@github.com/me/octet.git",
            "ssh://git@[::1]:22/x.git",
            "git@github.com:me/octet.git",
            "git://example.com/x.git",
            "file:///C:/work/remote.git",
            "file:///srv/remote.git",
        ] {
            check_address(good).unwrap_or_else(|err| panic!("{good}: {err}"));
        }
        for bad in [
            "",
            "   ",
            "--upload-pack=x",
            "-o",
            "-oProxyCommand=x",
            "ext::sh -c touch% /tmp/pwned",
            "fd::17",
            "https://",
            "ssh://-oProxyCommand=x/y",
            "ssh://git@-host/x",
            "file://",
            "C:\\work\\remote",
            "/srv/remote.git",
            "github.com/me/octet",
            "git@:x",
            "line\nbreak",
        ] {
            assert!(check_address(bad).is_err(), "{bad:?} was taken");
        }
        let said = check_address("ext::sh -c x").unwrap_err().to_string();
        assert!(said.contains("helper programs"), "{said}");
        let said = check_address("--upload-pack=x").unwrap_err().to_string();
        assert!(said.contains("options"), "{said}");
    }

    #[test]
    fn branches_cannot_be_taken_for_anything_else() {
        for good in ["main", "dev", "feature/login", "v1.2"] {
            check_branch(good).unwrap();
        }
        for bad in ["", "-x", "--orphan", "a..b", "a b", "a:b", "x.lock", "/x", "x/", "@{-1}"] {
            assert!(check_branch(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_project_is_named_after_its_address() {
        assert_eq!(project_name("https://github.com/me/octet.git").as_deref(), Some("octet"));
        assert_eq!(project_name("https://github.com/me/octet/").as_deref(), Some("octet"));
        assert_eq!(project_name("git@github.com:me/site.git").as_deref(), Some("site"));
        assert_eq!(project_name("git@github.com:site.git").as_deref(), Some("site"));
        assert_eq!(project_name("file:///C:/work/remote.git").as_deref(), Some("remote"));
        assert_eq!(project_name("https://github.com/"), None);
        assert_eq!(host_of("https://user@github.com:443/me/x.git"), "github.com");
        assert_eq!(host_of("git@github.com:me/x.git"), "github.com");
        assert_eq!(host_of("ssh://git@[::1]:22/x.git"), "[::1]");
        assert_eq!(host_of("file:///srv/x.git"), "This computer");
        assert!(same_address("https://github.com/me/x.git", "https://github.com/Me/x/"));
        assert!(!same_address("https://github.com/me/x.git", "https://github.com/me/y.git"));
    }

    #[test]
    fn what_git_said_is_put_in_plain_words() {
        let github = "https://github.com/me/secret.git";
        let said = plain_words(
            "fatal: could not read Username for 'https://github.com': terminal prompts disabled",
            github,
            None,
        );
        assert_eq!(
            said,
            "github.com did not let this computer in. Sign this computer in to GitHub once: gh auth login"
        );
        let said = plain_words(
            "git@gitlab.example: Permission denied (publickey).",
            "git@gitlab.example:x.git",
            None,
        );
        assert!(said.starts_with("gitlab.example did not let this computer in."), "{said}");
        let said = plain_words("fatal: unable to get password from user", "http://127.0.0.1:8/x.git", None);
        assert!(said.starts_with("127.0.0.1 did not let this computer in."), "{said}");
        let said = plain_words(
            "fatal: unable to access 'https://127.0.0.1:9/x.git/': Failed to connect",
            "https://127.0.0.1:9/x.git",
            None,
        );
        assert!(said.starts_with("127.0.0.1 could not be reached"), "{said}");
        let said = plain_words("warning: Could not find remote branch nope to clone.\nfatal: Remote branch nope not found in upstream origin", "file:///x.git", Some("nope"));
        assert_eq!(said, "The project has no branch called “nope”.");
        let said = plain_words("remote: Repository not found.", github, None);
        assert!(said.contains("gh auth login") && said.contains("no project"), "{said}");
        let said = plain_words("fatal: something odd", "file:///x.git", None);
        assert_eq!(said, "git could not clone file:///x.git: something odd");
    }

    #[test]
    fn a_folder_with_something_else_in_it_is_left_alone() {
        let dir = scratch("other");
        std::fs::write(dir.join("notes.txt"), "mine").unwrap();
        let stop = AtomicBool::new(false);
        let scratch = dir.with_extension("cloning");
        let job = Cloning {
            address: "file:///nowhere/x.git",
            branch: None,
            into: &dir,
            scratch: &scratch,
            account: None,
        };
        let said = clone(&job, &stop, |_| {}).unwrap_err().to_string();
        assert!(said.contains("already holds something else"), "{said}");
        assert_eq!(std::fs::read_to_string(dir.join("notes.txt")).unwrap(), "mine");
        assert!(!scratch.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_plain_folder_has_no_origin() {
        let dir = scratch("plain");
        if locate(&dir).is_none() {
            assert_eq!(origin(&dir), Origin::default());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
