//! Packing a project folder into one git bundle so it can travel to another
//! computer, and unpacking that bundle into a new folder there.
//!
//! Packing never writes to the source repository: it builds a temporary bare
//! repository that borrows the source's objects through `alternates`, copies
//! its refs, records the working folder as it is into one temporary commit
//! (`refs/octet/sent`), and bundles everything into one file. Unpacking
//! restores the repository (or plain files) in a scratch folder and renames it
//! into place only when whole.

use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use octet_core::proc::{own_group, stop_tree};
use octet_core::proto::ProjectSent;

use crate::clone::{check_address, check_branch, progress_of, read_lines, remove_all, SAID_EVERY};
use crate::together::quiet_command;
use crate::{git_dir, head, locate, run};

/// What the copy was told to stop with.
pub const SEND_STOPPED: &str = "The copy was stopped, and nothing of it was kept.";

/// The most text of `.git/info/exclude` that travels (64 KiB); a longer one is
/// left behind.
pub const EXCLUDE_MOST: usize = 64 * 1024;

/// How often a long git step checks whether it was stopped.
const LOOK_EVERY: Duration = Duration::from_millis(50);

/// How many stderr lines are kept for the error sentence when git fails.
const KEPT_LINES: usize = 40;

/// The temporary ref carrying the working folder's snapshot inside the bundle.
const SENT_REF: &str = "refs/octet/sent";

/// Source settings carried over to `git add` so line endings and file modes
/// agree with the source repository.
const CARRIED_CONFIG: &[&str] =
    &["core.autocrlf", "core.eol", "core.filemode", "core.symlinks", "core.ignorecase", "core.longpaths"];

/// A project folder to pack into one file.
pub struct Packing<'a> {
    /// The folder to send (whole path; it is there).
    pub folder: &'a Path,
    /// A folder that is not there yet, for the temporary repository. `pack`
    /// makes it and removes it before it returns, however it ends.
    pub work: &'a Path,
    /// The file to write (its parent is made). Removed again when `pack` fails
    /// or is stopped.
    pub out: &'a Path,
    /// The most bytes `out` may have (and the most the uncommitted new files
    /// may have together).
    pub most: u64,
}

/// A packed file to unpack into a folder.
pub struct Unpacking<'a> {
    /// The file `pack` wrote.
    pub file: &'a Path,
    pub about: &'a ProjectSent,
    /// Where the project goes: a folder that is not there, or is empty.
    pub into: &'a Path,
    /// Beside `into`, not there yet; it becomes `into` at the very end (as
    /// `Cloning::scratch`).
    pub scratch: &'a Path,
}

/// Whether a project can be put into `into`: `Ok(false)` it is not there,
/// `Ok(true)` it is an empty folder; an error sentence otherwise. Touches
/// nothing.
pub fn check_place(into: &Path) -> Result<bool> {
    match std::fs::symlink_metadata(into) {
        Ok(found) if found.is_dir() => {
            let empty = std::fs::read_dir(into)
                .with_context(|| format!("Octet could not look into {}", into.display()))?
                .next()
                .is_none();
            if empty {
                Ok(true)
            } else {
                bail!(
                    "{} is already there and holds something, so nothing was copied into it. Rename or \
                     remove that folder there first, or use it as it is.",
                    into.display()
                );
            }
        }
        Ok(_) => bail!("{} is a file, so a project cannot be copied there.", into.display()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err).with_context(|| format!("Octet could not look at {}", into.display())),
    }
}

/// Pack `job.folder` into one bundle at `job.out`, leaving `job.folder`
/// untouched. Always removes `job.work` before returning, and removes
/// `job.out` if anything fails or is stopped.
pub fn pack(job: &Packing, stop: &AtomicBool, mut said: impl FnMut(&str)) -> Result<ProjectSent> {
    check_stopped(stop)?;
    if !job.folder.is_absolute() || !job.folder.is_dir() {
        bail!("The folder {} is not there.", job.folder.display());
    }
    let name = job
        .folder
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .ok_or_else(|| anyhow!("The folder {} is not there.", job.folder.display()))?
        .to_string();

    if std::fs::symlink_metadata(job.work).is_ok() {
        bail!("{} is in the way of packing {name}.", job.work.display());
    }
    std::fs::create_dir_all(job.work)
        .with_context(|| format!("Octet could not make the folder {}", job.work.display()))?;

    let result = pack_inner(job, &name, stop, &mut said);
    remove_all(job.work);
    if result.is_err() {
        let _ = std::fs::remove_file(job.out);
    }
    result
}

fn pack_inner(
    job: &Packing,
    name: &str,
    stop: &AtomicBool,
    said: &mut impl FnMut(&str),
) -> Result<ProjectSent> {
    check_stopped(stop)?;

    let is_git = matches!(locate(job.folder), Some((_, below)) if below.as_os_str().is_empty());

    let repo = abs_path(job.work)?.join("t.git");
    let mut init = quiet_command(job.work);
    init.args(["init", "-q", "--bare", "--template="]).arg(&repo);
    run_git(init, "pack", name)?;

    let mut about = ProjectSent { name: name.to_string(), git: is_git, ..Default::default() };
    let mut carried: Vec<(String, String)> = Vec::new();

    if is_git {
        check_stopped(stop)?;
        said(&format!("Gathering what git knows of {name}…"));

        let common_dir = git_dir(job.folder)
            .ok_or_else(|| anyhow!("Octet could not pack {name}: could not find its git folder"))?;
        let alternates = repo.join("objects").join("info").join("alternates");
        if let Some(parent) = alternates.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("Octet could not make the folder {}", parent.display()))?;
        }
        std::fs::write(&alternates, format!("{}\n", git_path(&common_dir.join("objects"))))
            .with_context(|| format!("Octet could not pack {name}: could not write alternates"))?;

        check_stopped(stop)?;
        let mut fetch = bare_git(job.work, &repo, None);
        fetch.args(["fetch", "-q", "--no-tags", "--"]).arg(job.folder).args([
            "+refs/heads/*:refs/heads/*",
            "+refs/tags/*:refs/tags/*",
            "+refs/remotes/origin/*:refs/remotes/origin/*",
        ]);
        run_git(fetch, "pack", name)?;

        about.branch = read_optional_git(job.folder, &["symbolic-ref", "--short", "-q", "HEAD"]);
        about.head = head(job.folder);
        about.origin = read_optional_git(job.folder, &["config", "--get", "remote.origin.url"]);
        if let Some(ref branch) = about.branch {
            let remote =
                read_optional_git(job.folder, &["config", "--get", &format!("branch.{branch}.remote")]);
            if remote.as_deref() == Some("origin") {
                if let Some(merge) =
                    read_optional_git(job.folder, &["config", "--get", &format!("branch.{branch}.merge")])
                {
                    if let Some(upstream) = merge.strip_prefix("refs/heads/") {
                        if !upstream.is_empty() {
                            about.upstream = Some(upstream.to_string());
                        }
                    }
                }
            }
        }
        about.exclude = read_exclude(&common_dir.join("info").join("exclude"));

        if let Some(ref sha) = about.head {
            check_stopped(stop)?;
            let mut rt = bare_git(job.work, &repo, Some(job.folder));
            rt.args(["read-tree", sha]);
            run_git(rt, "pack", name)?;
        }

        for key in CARRIED_CONFIG {
            if let Some(val) = read_optional_git(job.folder, &["config", "--get", key]) {
                carried.push(((*key).to_string(), val));
            }
        }
    }

    check_stopped(stop)?;
    said("Taking the files as they are now…");

    let mut ls = bare_git(job.work, &repo, Some(job.folder));
    ls.args(["ls-files", "--others", "--exclude-standard", "-z"]);
    let ls_out = ls
        .output()
        .context("could not run git. Is git installed?")
        .map_err(|err| anyhow!("Octet could not pack {name}: {err}"))?;
    if !ls_out.status.success() {
        bail!("Octet could not pack {name}: {}", stderr_message(&ls_out.stderr, &ls_out.stdout));
    }

    let mut exclusions: Vec<String> = Vec::new();
    let mut untracked_bytes: u64 = 0;
    for raw in ls_out.stdout.split(|&b| b == 0) {
        if raw.is_empty() {
            continue;
        }
        let entry = String::from_utf8_lossy(raw);
        if let Some(nested) = entry.strip_suffix('/') {
            said(&format!("{nested} is a project of its own inside {name}, so it was not copied."));
            exclusions.push(format!(":(exclude,literal,top){nested}"));
        } else {
            let path = job.folder.join(entry.as_ref());
            if let Ok(meta) = std::fs::symlink_metadata(&path) {
                if meta.is_file() {
                    untracked_bytes = untracked_bytes.saturating_add(meta.len());
                    if untracked_bytes > job.most {
                        bail!(
                            "The files of {name} that are not committed are larger than {} GB together, \
                             which is the most that can be copied this way.",
                            limit_gb(job.most)
                        );
                    }
                }
            }
        }
    }

    check_stopped(stop)?;
    let mut add = bare_git(job.work, &repo, Some(job.folder));
    if is_git {
        for (k, v) in &carried {
            add.args(["-c", &format!("{k}={v}")]);
        }
    } else {
        add.args(["-c", "core.autocrlf=false"]);
    }
    add.args(["-c", "core.safecrlf=false", "add", "-A", "--", "."]);
    for excl in &exclusions {
        add.arg(excl);
    }
    run_stoppable(add, stop, said, "pack", name)?;

    check_stopped(stop)?;
    let mut wt = bare_git(job.work, &repo, None);
    wt.arg("write-tree");
    let tree = run_git(wt, "pack", name)?;

    check_stopped(stop)?;
    let mut ct = bare_git(job.work, &repo, None);
    ct.args(["commit-tree", &tree]);
    if let Some(ref sha) = about.head {
        ct.args(["-p", sha]);
    }
    ct.args(["-m", "Octet: the folder as it was"])
        .env("GIT_AUTHOR_NAME", "Octet")
        .env("GIT_AUTHOR_EMAIL", "octet@localhost")
        .env("GIT_COMMITTER_NAME", "Octet")
        .env("GIT_COMMITTER_EMAIL", "octet@localhost");
    let commit = run_git(ct, "pack", name)?;

    check_stopped(stop)?;
    let mut ur = bare_git(job.work, &repo, None);
    ur.args(["update-ref", SENT_REF, &commit]);
    run_git(ur, "pack", name)?;

    check_stopped(stop)?;
    said("Packing…");
    if let Some(parent) = job.out.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Octet could not make the folder {}", parent.display()))?;
    }
    let mut bundle = bare_git(job.work, &repo, None);
    let out_path = abs_path(job.out)?;
    bundle.args(["bundle", "create"]).arg(&out_path).arg("--all");
    run_stoppable(bundle, stop, said, "pack", name)?;

    check_stopped(stop)?;
    let size = std::fs::metadata(job.out)
        .with_context(|| format!("Octet could not pack {name}: could not read the packed file"))?
        .len();
    if size > job.most {
        bail!(
            "{name} is larger than {} GB, which is the most that can be copied this way.",
            limit_gb(job.most)
        );
    }
    about.size = size;
    Ok(about)
}

/// Unpack `job.file` into `job.into` via `job.scratch`. Leaves `job.file`
/// untouched. On any failure or stop, removes `job.scratch` and leaves
/// `job.into` as it was.
pub fn unpack(job: &Unpacking, stop: &AtomicBool, mut said: impl FnMut(&str)) -> Result<()> {
    check_stopped(stop)?;
    check_about(job.about)?;

    let was_empty = check_place(job.into)?;
    let parent = job.scratch.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)
        .with_context(|| format!("Octet could not make the folder {}", parent.display()))?;
    if std::fs::symlink_metadata(job.scratch).is_ok() {
        bail!("{} is in the way of the copy.", job.scratch.display());
    }

    let result = unpack_into_scratch(job, parent, stop, &mut said);
    if let Err(err) = result {
        remove_all(job.scratch);
        return Err(err);
    }

    if stop.load(Ordering::SeqCst) {
        remove_all(job.scratch);
        bail!(SEND_STOPPED);
    }

    if was_empty {
        let _ = std::fs::remove_dir(job.into);
    }
    if let Err(err) = std::fs::rename(job.scratch, job.into) {
        remove_all(job.scratch);
        if was_empty {
            let _ = std::fs::create_dir(job.into);
        }
        bail!("The project was unpacked, but could not be put into {}: {err}", job.into.display());
    }
    Ok(())
}

fn unpack_into_scratch(
    job: &Unpacking,
    parent: &Path,
    stop: &AtomicBool,
    said: &mut impl FnMut(&str),
) -> Result<()> {
    let about = job.about;
    let name = &about.name;

    check_stopped(stop)?;
    said("Unpacking…");

    let scratch_path = abs_path(job.scratch)?;
    let file_path = abs_path(job.file)?;
    let mut init = quiet_command(parent);
    init.args(["init", "-q"]).arg(&scratch_path);
    run_git(init, "unpack", name)?;

    check_stopped(stop)?;
    let mut fetch = quiet_command(&scratch_path);
    fetch.args(["fetch", "-q", "--update-head-ok", "--no-tags", "--"]).arg(&file_path).args([
        "+refs/heads/*:refs/heads/*",
        "+refs/tags/*:refs/tags/*",
        "+refs/remotes/origin/*:refs/remotes/origin/*",
        "+refs/octet/sent:refs/octet/sent",
    ]);
    run_stoppable(fetch, stop, said, "unpack", name)?;

    if about.git {
        check_stopped(stop)?;
        if let Some(ref branch) = about.branch {
            let mut sr = quiet_command(job.scratch);
            sr.args(["symbolic-ref", "HEAD", &format!("refs/heads/{branch}")]);
            run_git(sr, "unpack", name)?;
        } else if let Some(ref sha) = about.head {
            let mut ur = quiet_command(job.scratch);
            ur.args(["update-ref", "--no-deref", "HEAD", sha]);
            run_git(ur, "unpack", name)?;
        }

        let valid_origin = about.origin.as_deref().map(str::trim).filter(|o| check_address(o).is_ok());
        if let Some(origin) = valid_origin {
            let mut cfg = quiet_command(job.scratch);
            cfg.args(["config", "--", "remote.origin.url", origin]);
            run_git(cfg, "unpack", name)?;
            let mut cfg = quiet_command(job.scratch);
            cfg.args(["config", "--", "remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"]);
            run_git(cfg, "unpack", name)?;
        }

        if let (Some(ref branch), Some(ref upstream), Some(_)) =
            (&about.branch, &about.upstream, valid_origin)
        {
            let mut cfg = quiet_command(job.scratch);
            cfg.args(["config", "--", &format!("branch.{branch}.remote"), "origin"]);
            run_git(cfg, "unpack", name)?;
            let mut cfg = quiet_command(job.scratch);
            cfg.args(["config", "--", &format!("branch.{branch}.merge"), &format!("refs/heads/{upstream}")]);
            run_git(cfg, "unpack", name)?;
        }

        if let Some(exclude) =
            about.exclude.as_deref().filter(|e| e.len() <= EXCLUDE_MOST && !e.contains('\0'))
        {
            let info = job.scratch.join(".git").join("info");
            std::fs::create_dir_all(&info)
                .with_context(|| format!("Octet could not unpack {name}: could not write exclude"))?;
            std::fs::write(info.join("exclude"), exclude)
                .with_context(|| format!("Octet could not unpack {name}: could not write exclude"))?;
        }
    }

    check_stopped(stop)?;
    said("Putting the files in place…");

    let protect = ["-c", "core.protectNTFS=true", "-c", "core.protectHFS=true"];
    let no_crlf: &[&str] = if about.git { &[] } else { &["-c", "core.autocrlf=false"] };
    if about.head.is_some() {
        let mut reset = quiet_command(job.scratch);
        reset.args(protect).args(no_crlf).args(["reset", "-q", "--hard"]);
        run_stoppable(reset, stop, said, "unpack", name)?;
    }

    check_stopped(stop)?;
    let mut rt = quiet_command(job.scratch);
    rt.args(protect).args(no_crlf).args(["read-tree", "--reset", "-u", SENT_REF]);
    run_stoppable(rt, stop, said, "unpack", name)?;

    check_stopped(stop)?;
    if about.head.is_some() {
        let mut reset = quiet_command(job.scratch);
        reset.args(protect).args(["reset", "-q"]);
        run_git(reset, "unpack", name)?;
    } else {
        let mut empty = quiet_command(job.scratch);
        empty.args(protect).args(["read-tree", "--empty"]);
        run_git(empty, "unpack", name)?;
    }

    check_stopped(stop)?;
    let mut del = quiet_command(job.scratch);
    del.args(["update-ref", "-d", SENT_REF]);
    run_git(del, "unpack", name)?;

    if !about.git {
        remove_all(&job.scratch.join(".git"));
    }

    Ok(())
}

// ───────────────────────── helpers ─────────────────────────

fn check_stopped(stop: &AtomicBool) -> Result<()> {
    if stop.load(Ordering::SeqCst) {
        bail!(SEND_STOPPED);
    }
    Ok(())
}

fn check_about(about: &ProjectSent) -> Result<()> {
    const BAD: &str = "That copy does not say rightly what it is, so nothing was unpacked.";
    if about.name.trim().is_empty() {
        bail!(BAD);
    }
    if let Some(ref branch) = about.branch {
        if check_branch(branch).is_err() {
            bail!(BAD);
        }
    }
    if let Some(ref upstream) = about.upstream {
        if check_branch(upstream).is_err() {
            bail!(BAD);
        }
    }
    if let Some(ref sha) = about.head {
        if !is_hex_oid(sha) {
            bail!(BAD);
        }
    }
    if !about.git
        && (about.branch.is_some()
            || about.head.is_some()
            || about.origin.is_some()
            || about.upstream.is_some()
            || about.exclude.is_some())
    {
        bail!(BAD);
    }
    Ok(())
}

fn is_hex_oid(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn limit_gb(most: u64) -> u64 {
    const GIB: u64 = 1024 * 1024 * 1024;
    (most / GIB).max(1)
}

fn kv_arg(prefix: &str, path: &Path) -> OsString {
    let mut arg = OsString::from(prefix);
    arg.push(path.as_os_str());
    arg
}

fn abs_path(path: &Path) -> Result<std::path::PathBuf> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        Ok(std::env::current_dir()?.join(path))
    }
}

fn bare_git(cwd: &Path, git_dir: &Path, work_tree: Option<&Path>) -> Command {
    let mut command = quiet_command(cwd);
    command.arg(kv_arg("--git-dir=", git_dir));
    if let Some(wt) = work_tree {
        command.arg(kv_arg("--work-tree=", wt));
    }
    command
}

fn git_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    #[cfg(windows)]
    let text = if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!("//{rest}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        text.into_owned()
    };
    #[cfg(not(windows))]
    let text = text.into_owned();
    text.replace('\\', "/")
}

fn read_optional_git(dir: &Path, args: &[&str]) -> Option<String> {
    let mut command = quiet_command(dir);
    command.args(args);
    run(command).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn read_exclude(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() > EXCLUDE_MOST {
        return None;
    }
    let text = String::from_utf8(bytes).ok()?;
    if text.contains('\0') {
        return None;
    }
    let has_rule = text.lines().any(|line| {
        let trimmed = line.trim();
        !trimmed.is_empty() && !trimmed.starts_with('#')
    });
    has_rule.then_some(text)
}

fn run_git(command: Command, verb: &str, name: &str) -> Result<String> {
    run(command).map_err(|err| anyhow!("Octet could not {verb} {name}: {err}"))
}

fn stderr_message(stderr: &[u8], stdout: &[u8]) -> String {
    let said = String::from_utf8_lossy(stderr);
    let said = said.trim();
    let said =
        if said.is_empty() { String::from_utf8_lossy(stdout).trim().to_string() } else { said.to_string() };
    said.trim_start_matches("fatal: ").trim_start_matches("error: ").to_string()
}

fn run_stoppable(
    mut command: Command,
    stop: &AtomicBool,
    said: &mut impl FnMut(&str),
    verb: &str,
    name: &str,
) -> Result<()> {
    check_stopped(stop)?;
    command.stdout(Stdio::null()).stderr(Stdio::piped());
    own_group(&mut command);
    let mut child = command
        .spawn()
        .context("could not run git. Is git installed?")
        .map_err(|err| anyhow!("Octet could not {verb} {name}: {err}"))?;

    let (lines, heard) = mpsc::channel::<String>();
    let reader = child.stderr.take().map(|stderr| std::thread::spawn(move || read_lines(stderr, &lines)));
    let mut kept: Vec<String> = Vec::new();
    let mut last_said: Option<Instant> = None;
    let mut keep = |line: String, said: &mut dyn FnMut(&str), last: &mut Option<Instant>| {
        let line = line.trim().to_string();
        if line.is_empty() {
            return;
        }
        if progress_of(&line).is_some() && last.is_none_or(|at| at.elapsed() >= SAID_EVERY) {
            said(&line);
            *last = Some(Instant::now());
        }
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
            keep(line, said, &mut last_said);
        }
        if stop.load(Ordering::SeqCst) {
            stop_tree(&mut child);
            if let Some(reader) = reader {
                let _ = reader.join();
            }
            bail!(SEND_STOPPED);
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(LOOK_EVERY),
            Err(err) => {
                stop_tree(&mut child);
                if let Some(reader) = reader {
                    let _ = reader.join();
                }
                bail!("Octet could not {verb} {name}: {err}");
            }
        }
    };
    if let Some(reader) = reader {
        let _ = reader.join();
    }
    while let Ok(line) = heard.try_recv() {
        keep(line, &mut |_| {}, &mut last_said);
    }
    if stop.load(Ordering::SeqCst) {
        bail!(SEND_STOPPED);
    }
    if !status.success() {
        bail!("Octet could not {verb} {name}: {}", failure_reason(&kept));
    }
    Ok(())
}

fn failure_reason(kept: &[String]) -> String {
    let mut lines: Vec<&str> = kept
        .iter()
        .rev()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && progress_of(l).is_none())
        .take(3)
        .map(|l| l.trim_start_matches("fatal: ").trim_start_matches("error: "))
        .collect();
    if lines.is_empty() {
        return "git failed".to_string();
    }
    lines.reverse();
    lines.join(" ")
}

// ───────────────────────── tests ─────────────────────────

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use octet_core::proto::PROJECT_SEND_MOST;

    use super::*;
    use crate::git;

    /// An empty folder of this test's own, removed when dropped.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("octet-send-{name}-{}", octet_core::new_id()));
            remove_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            remove_all(&self.0);
        }
    }

    fn init_repo(dir: &Path, branch: &str) {
        std::fs::create_dir_all(dir).unwrap();
        git(dir, ["init", "-q", "-b", branch]).unwrap();
        git(dir, ["config", "user.name", "Tester"]).unwrap();
        git(dir, ["config", "user.email", "tester@example.com"]).unwrap();
        git(dir, ["config", "core.autocrlf", "false"]).unwrap();
    }

    fn sorted_status(dir: &Path) -> Vec<String> {
        let out = git(dir, ["status", "--porcelain"]).unwrap();
        let mut lines: Vec<String> = out.lines().filter(|l| !l.is_empty()).map(str::to_string).collect();
        lines.sort();
        lines
    }

    fn read_text(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap().replace("\r\n", "\n")
    }

    #[test]
    fn a_project_arrives_as_it_was() {
        let root = TempDir::new("full");
        let src = root.path().join("myproj");
        init_repo(&src, "main");

        std::fs::write(src.join(".gitignore"), "ignored/\n*.key\n").unwrap();
        std::fs::write(src.join("a.txt"), "one\n").unwrap();
        std::fs::write(src.join("gone.txt"), "bye\n").unwrap();
        git(&src, ["add", "-A"]).unwrap();
        git(&src, ["commit", "-q", "-m", "first"]).unwrap();

        git(&src, ["branch", "other"]).unwrap();
        std::fs::write(src.join("a.txt"), "two\n").unwrap();
        git(&src, ["add", "-A"]).unwrap();
        git(&src, ["commit", "-q", "-m", "second"]).unwrap();
        git(&src, ["tag", "v1"]).unwrap();

        let main_sha = head(&src).unwrap();
        let other_sha = git(&src, ["rev-parse", "other"]).unwrap();
        let tag_sha = git(&src, ["rev-parse", "v1"]).unwrap();

        git(&src, ["remote", "add", "origin", "https://github.com/me/myproj.git"]).unwrap();
        git(&src, ["update-ref", "refs/remotes/origin/main", &main_sha]).unwrap();
        git(&src, ["config", "branch.main.remote", "origin"]).unwrap();
        git(&src, ["config", "branch.main.merge", "refs/heads/main"]).unwrap();

        // Working-tree differences.
        std::fs::write(src.join("a.txt"), "changed\n").unwrap();
        std::fs::remove_file(src.join("gone.txt")).unwrap();
        std::fs::write(src.join("new.txt"), "brand new\n").unwrap();
        std::fs::write(src.join("AGENTS.md"), "local rules\n").unwrap();
        std::fs::write(src.join(".git").join("info").join("exclude"), "AGENTS.md\n").unwrap();

        // Ignored files.
        std::fs::create_dir_all(src.join("ignored")).unwrap();
        std::fs::write(src.join("ignored").join("cache.bin"), "skip").unwrap();
        std::fs::write(src.join("secret.key"), "skip").unwrap();

        // Nested repository without commits.
        let nested = src.join("nested");
        init_repo(&nested, "main");
        std::fs::write(nested.join("inside.txt"), "nested").unwrap();

        let work = root.path().join("work");
        let bundle = root.path().join("out").join("myproj.bundle");
        let stop = AtomicBool::new(false);
        let mut pack_said = Vec::new();
        let about = pack(
            &Packing { folder: &src, work: &work, out: &bundle, most: PROJECT_SEND_MOST },
            &stop,
            |line| pack_said.push(line.to_string()),
        )
        .unwrap();

        assert!(!work.exists());
        assert_eq!(about.name, "myproj");
        assert!(about.git);
        assert_eq!(about.branch.as_deref(), Some("main"));
        assert_eq!(about.head.as_deref(), Some(main_sha.as_str()));
        assert_eq!(about.origin.as_deref(), Some("https://github.com/me/myproj.git"));
        assert_eq!(about.upstream.as_deref(), Some("main"));
        assert_eq!(about.exclude.as_deref(), Some("AGENTS.md\n"));
        assert_eq!(about.size, std::fs::metadata(&bundle).unwrap().len());
        assert!(
            pack_said
                .iter()
                .any(|s| s == "nested is a project of its own inside myproj, so it was not copied."),
            "{pack_said:?}"
        );
        assert_eq!(pack_said[0], "Gathering what git knows of myproj…");
        assert_eq!(pack_said[1], "Taking the files as they are now…");
        assert!(pack_said.iter().any(|s| s == "Packing…"), "{pack_said:?}");

        let dst = root.path().join("dest");
        let scratch = root.path().join("dest.scratch");
        let mut unpack_said = Vec::new();
        unpack(&Unpacking { file: &bundle, about: &about, into: &dst, scratch: &scratch }, &stop, |line| {
            unpack_said.push(line.to_string())
        })
        .unwrap();

        assert!(!scratch.exists());
        assert!(unpack_said.iter().any(|s| s == "Unpacking…"), "{unpack_said:?}");
        assert!(unpack_said.iter().any(|s| s == "Putting the files in place…"), "{unpack_said:?}");

        // The copied .git/info/exclude hides AGENTS.md, so git status has three lines while AGENTS.md is still on disk.
        assert_eq!(read_text(&dst.join("a.txt")), "changed\n");
        assert!(!dst.join("gone.txt").exists());
        assert_eq!(read_text(&dst.join("new.txt")), "brand new\n");
        assert_eq!(read_text(&dst.join("AGENTS.md")), "local rules\n");
        assert!(!dst.join("ignored").exists());
        assert!(!dst.join("secret.key").exists());
        assert!(!dst.join("nested").exists());

        // Compare status with source (both have AGENTS.md in .git/info/exclude).
        let src_status: Vec<String> = sorted_status(&src).into_iter().filter(|l| l != "?? nested/").collect();
        let dst_status = sorted_status(&dst);
        assert_eq!(dst_status, vec![" D gone.txt", " M a.txt", "?? new.txt"]);
        assert_eq!(dst_status, src_status);

        // Verify branches, tag, remote, upstream, exclude, and no refs/octet/*.
        assert_eq!(git(&dst, ["symbolic-ref", "--short", "HEAD"]).unwrap(), "main");
        assert_eq!(git(&dst, ["rev-parse", "main"]).unwrap(), main_sha);
        assert_eq!(git(&dst, ["rev-parse", "other"]).unwrap(), other_sha);
        assert_eq!(git(&dst, ["rev-parse", "v1"]).unwrap(), tag_sha);
        assert_eq!(git(&dst, ["rev-parse", "refs/remotes/origin/main"]).unwrap(), main_sha);
        assert_eq!(git(&dst, ["remote", "get-url", "origin"]).unwrap(), "https://github.com/me/myproj.git");
        assert_eq!(git(&dst, ["config", "--get", "branch.main.remote"]).unwrap(), "origin");
        assert_eq!(git(&dst, ["config", "--get", "branch.main.merge"]).unwrap(), "refs/heads/main");
        let exclude = std::fs::read_to_string(dst.join(".git").join("info").join("exclude")).unwrap();
        assert!(exclude.contains("AGENTS.md"), "{exclude}");
        let octet_refs = git(&dst, ["for-each-ref", "refs/octet/"]).unwrap();
        assert!(octet_refs.is_empty(), "{octet_refs}");
    }

    #[test]
    fn the_source_is_never_written() {
        let root = TempDir::new("readonly");
        let src = root.path().join("proj");
        init_repo(&src, "main");
        std::fs::write(src.join("a.txt"), "hello\n").unwrap();
        git(&src, ["add", "-A"]).unwrap();
        git(&src, ["commit", "-q", "-m", "init"]).unwrap();
        std::fs::write(src.join("a.txt"), "edited\n").unwrap();
        std::fs::write(src.join("extra.txt"), "new\n").unwrap();

        let refs_before = git(&src, ["for-each-ref"]).unwrap();
        let status_before = git(&src, ["status", "--porcelain"]).unwrap();
        let objects_before = git(&src, ["count-objects", "-v"]).unwrap();
        let index_before = std::fs::read(src.join(".git").join("index")).unwrap();

        let work = root.path().join("work");
        let bundle = root.path().join("proj.bundle");
        let stop = AtomicBool::new(false);
        pack(&Packing { folder: &src, work: &work, out: &bundle, most: PROJECT_SEND_MOST }, &stop, |_| {})
            .unwrap();

        assert!(!work.exists());
        assert_eq!(git(&src, ["for-each-ref"]).unwrap(), refs_before);
        assert_eq!(git(&src, ["status", "--porcelain"]).unwrap(), status_before);
        assert_eq!(git(&src, ["count-objects", "-v"]).unwrap(), objects_before);
        assert_eq!(std::fs::read(src.join(".git").join("index")).unwrap(), index_before);
    }

    #[test]
    fn line_ends_do_not_show_as_changes() {
        let root = TempDir::new("crlf");
        let src = root.path().join("crlfproj");
        std::fs::create_dir_all(&src).unwrap();
        git(&src, ["init", "-q", "-b", "main"]).unwrap();
        git(&src, ["config", "user.name", "Tester"]).unwrap();
        git(&src, ["config", "user.email", "tester@example.com"]).unwrap();
        git(&src, ["config", "core.autocrlf", "true"]).unwrap();

        std::fs::write(src.join("readme.txt"), "line1\r\nline2\r\n").unwrap();
        git(&src, ["add", "-A"]).unwrap();
        git(&src, ["commit", "-q", "-m", "init"]).unwrap();
        // Ensure working copy has CRLF and is clean in source.
        std::fs::write(src.join("readme.txt"), "line1\r\nline2\r\n").unwrap();
        assert!(git(&src, ["status", "--porcelain"]).unwrap().is_empty());

        let work = root.path().join("work");
        let bundle = root.path().join("crlf.bundle");
        let stop = AtomicBool::new(false);
        let about = pack(
            &Packing { folder: &src, work: &work, out: &bundle, most: PROJECT_SEND_MOST },
            &stop,
            |_| {},
        )
        .unwrap();

        let dst = root.path().join("dest");
        let scratch = root.path().join("dest.scratch");
        unpack(&Unpacking { file: &bundle, about: &about, into: &dst, scratch: &scratch }, &stop, |_| {})
            .unwrap();

        let dst_status = git(&dst, ["status", "--porcelain"]).unwrap();
        assert!(!dst_status.contains("readme.txt"), "unexpected status: {dst_status}");
    }

    #[test]
    fn a_plain_folder_arrives_without_a_repository() {
        let root = TempDir::new("plain");
        let src = root.path().join("notes");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join(".gitignore"), "skip.txt\n").unwrap();
        std::fs::write(src.join("keep.txt"), "keep me\n").unwrap();
        std::fs::write(src.join("win.txt"), "line1\r\nline2\r\n").unwrap();
        std::fs::write(src.join("skip.txt"), "ignore me\n").unwrap();

        let work = root.path().join("work");
        let bundle = root.path().join("notes.bundle");
        let stop = AtomicBool::new(false);
        let about = pack(
            &Packing { folder: &src, work: &work, out: &bundle, most: PROJECT_SEND_MOST },
            &stop,
            |_| {},
        )
        .unwrap();

        assert!(!about.git);
        assert_eq!(about.branch, None);
        assert_eq!(about.head, None);

        let dst = root.path().join("dest");
        let scratch = root.path().join("dest.scratch");
        unpack(&Unpacking { file: &bundle, about: &about, into: &dst, scratch: &scratch }, &stop, |_| {})
            .unwrap();

        assert!(!dst.join(".git").exists());
        assert_eq!(std::fs::read(dst.join("keep.txt")).unwrap(), b"keep me\n");
        assert_eq!(std::fs::read(dst.join("win.txt")).unwrap(), b"line1\r\nline2\r\n");
        assert!(!dst.join("skip.txt").exists());
    }

    #[test]
    fn a_project_without_commits_keeps_its_branch() {
        let root = TempDir::new("empty-commits");
        let src = root.path().join("fresh");
        init_repo(&src, "first");
        std::fs::write(src.join("hello.txt"), "hi\n").unwrap();

        let work = root.path().join("work");
        let bundle = root.path().join("fresh.bundle");
        let stop = AtomicBool::new(false);
        let about = pack(
            &Packing { folder: &src, work: &work, out: &bundle, most: PROJECT_SEND_MOST },
            &stop,
            |_| {},
        )
        .unwrap();

        assert!(about.git);
        assert_eq!(about.branch.as_deref(), Some("first"));
        assert_eq!(about.head, None);

        let dst = root.path().join("dest");
        let scratch = root.path().join("dest.scratch");
        unpack(&Unpacking { file: &bundle, about: &about, into: &dst, scratch: &scratch }, &stop, |_| {})
            .unwrap();

        assert!(dst.join(".git").is_dir());
        assert_eq!(git(&dst, ["symbolic-ref", "--short", "HEAD"]).unwrap(), "first");
        assert_eq!(head(&dst), None);
        assert_eq!(read_text(&dst.join("hello.txt")), "hi\n");
        assert_eq!(sorted_status(&dst), vec!["?? hello.txt"]);
    }

    #[test]
    fn a_detached_head_on_no_branch_arrives() {
        let root = TempDir::new("detached");
        let src = root.path().join("det");
        init_repo(&src, "main");
        std::fs::write(src.join("f.txt"), "v1\n").unwrap();
        git(&src, ["add", "-A"]).unwrap();
        git(&src, ["commit", "-q", "-m", "v1"]).unwrap();
        let first_sha = head(&src).unwrap();

        std::fs::write(src.join("f.txt"), "v2\n").unwrap();
        git(&src, ["add", "-A"]).unwrap();
        git(&src, ["commit", "-q", "-m", "v2"]).unwrap();
        let detached_sha = head(&src).unwrap();

        git(&src, ["checkout", "-q", "--detach", &detached_sha]).unwrap();
        git(&src, ["branch", "-f", "main", &first_sha]).unwrap();
        std::fs::write(src.join("extra.txt"), "untracked\n").unwrap();

        let work = root.path().join("work");
        let bundle = root.path().join("det.bundle");
        let stop = AtomicBool::new(false);
        let about = pack(
            &Packing { folder: &src, work: &work, out: &bundle, most: PROJECT_SEND_MOST },
            &stop,
            |_| {},
        )
        .unwrap();

        assert!(about.git);
        assert_eq!(about.branch, None);
        assert_eq!(about.head.as_deref(), Some(detached_sha.as_str()));

        let dst = root.path().join("dest");
        let scratch = root.path().join("dest.scratch");
        unpack(&Unpacking { file: &bundle, about: &about, into: &dst, scratch: &scratch }, &stop, |_| {})
            .unwrap();

        assert_eq!(git(&dst, ["rev-parse", "HEAD"]).unwrap(), detached_sha);
        assert_eq!(read_text(&dst.join("f.txt")), "v2\n");
        assert_eq!(read_text(&dst.join("extra.txt")), "untracked\n");
    }

    #[test]
    fn nothing_is_put_where_something_is() {
        let root = TempDir::new("place");
        let src = root.path().join("proj");
        init_repo(&src, "main");
        std::fs::write(src.join("a.txt"), "ok\n").unwrap();
        git(&src, ["add", "-A"]).unwrap();
        git(&src, ["commit", "-q", "-m", "init"]).unwrap();

        let work = root.path().join("work");
        let bundle = root.path().join("proj.bundle");
        let stop = AtomicBool::new(false);
        let about = pack(
            &Packing { folder: &src, work: &work, out: &bundle, most: PROJECT_SEND_MOST },
            &stop,
            |_| {},
        )
        .unwrap();

        // Non-empty folder is refused and left untouched.
        let occupied = root.path().join("occupied");
        std::fs::create_dir_all(&occupied).unwrap();
        std::fs::write(occupied.join("mine.txt"), "keep").unwrap();
        let scratch = root.path().join("occupied.scratch");
        let err = unpack(
            &Unpacking { file: &bundle, about: &about, into: &occupied, scratch: &scratch },
            &stop,
            |_| {},
        )
        .unwrap_err()
        .to_string();
        assert_eq!(
            err,
            format!(
                "{} is already there and holds something, so nothing was copied into it. Rename or \
                 remove that folder there first, or use it as it is.",
                occupied.display()
            )
        );
        assert_eq!(std::fs::read_to_string(occupied.join("mine.txt")).unwrap(), "keep");
        assert!(!scratch.exists());

        // Empty folder works.
        let empty = root.path().join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        assert!(check_place(&empty).unwrap());
        let scratch2 = root.path().join("empty.scratch");
        unpack(&Unpacking { file: &bundle, about: &about, into: &empty, scratch: &scratch2 }, &stop, |_| {})
            .unwrap();
        assert_eq!(read_text(&empty.join("a.txt")), "ok\n");
        assert!(!scratch2.exists());

        // File is refused with its exact sentence.
        let file = root.path().join("afile");
        std::fs::write(&file, "hi").unwrap();
        let err = check_place(&file).unwrap_err().to_string();
        assert_eq!(err, format!("{} is a file, so a project cannot be copied there.", file.display()));
    }

    #[test]
    fn a_stop_leaves_nothing() {
        let root = TempDir::new("stop");
        let src = root.path().join("proj");
        init_repo(&src, "main");
        std::fs::write(src.join("a.txt"), "ok\n").unwrap();
        git(&src, ["add", "-A"]).unwrap();
        git(&src, ["commit", "-q", "-m", "init"]).unwrap();

        let work = root.path().join("work");
        let out = root.path().join("proj.bundle");
        let stopped = AtomicBool::new(true);
        let err = pack(
            &Packing { folder: &src, work: &work, out: &out, most: PROJECT_SEND_MOST },
            &stopped,
            |_| {},
        )
        .unwrap_err()
        .to_string();
        assert_eq!(err, SEND_STOPPED);
        assert!(!work.exists());
        assert!(!out.exists());

        // Make a real bundle, then stop before unpack.
        let run_flag = AtomicBool::new(false);
        let about = pack(
            &Packing { folder: &src, work: &work, out: &out, most: PROJECT_SEND_MOST },
            &run_flag,
            |_| {},
        )
        .unwrap();
        let into = root.path().join("into");
        let scratch = root.path().join("into.scratch");
        let err = unpack(
            &Unpacking { file: &out, about: &about, into: &into, scratch: &scratch },
            &stopped,
            |_| {},
        )
        .unwrap_err()
        .to_string();
        assert_eq!(err, SEND_STOPPED);
        assert!(!scratch.exists());
        assert!(!into.exists());
    }

    #[test]
    fn what_is_too_big_is_said_before_it_is_packed() {
        let root = TempDir::new("big");
        let src = root.path().join("huge");
        init_repo(&src, "main");
        std::fs::write(src.join("big.bin"), vec![b'x'; 256]).unwrap();

        let work = root.path().join("work");
        let out = root.path().join("huge.bundle");
        let stop = AtomicBool::new(false);
        let err = pack(&Packing { folder: &src, work: &work, out: &out, most: 100 }, &stop, |_| {})
            .unwrap_err()
            .to_string();
        assert_eq!(
            err,
            "The files of huge that are not committed are larger than 1 GB together, which is the most \
             that can be copied this way."
        );
        assert!(!work.exists());
        assert!(!out.exists());
    }

    #[test]
    fn a_file_that_is_no_copy_is_refused_and_leaves_nothing() {
        let root = TempDir::new("junk");
        let junk = root.path().join("not-a-bundle");
        std::fs::write(&junk, b"this is definitely not a git bundle 1234567890").unwrap();

        let about = ProjectSent { name: "junk".into(), git: false, size: 46, ..Default::default() };
        let into = root.path().join("into");
        let scratch = root.path().join("into.scratch");
        let stop = AtomicBool::new(false);
        let err =
            unpack(&Unpacking { file: &junk, about: &about, into: &into, scratch: &scratch }, &stop, |_| {})
                .unwrap_err()
                .to_string();
        assert!(err.starts_with("Octet could not unpack junk: "), "{err}");
        assert!(!scratch.exists());
        assert!(!into.exists());
    }

    #[test]
    fn what_a_copy_says_of_itself_is_checked() {
        let root = TempDir::new("check-about");
        let src = root.path().join("proj");
        init_repo(&src, "main");
        std::fs::write(src.join("a.txt"), "ok\n").unwrap();
        git(&src, ["add", "-A"]).unwrap();
        git(&src, ["commit", "-q", "-m", "init"]).unwrap();

        let work = root.path().join("work");
        let bundle = root.path().join("proj.bundle");
        let stop = AtomicBool::new(false);
        let good = pack(
            &Packing { folder: &src, work: &work, out: &bundle, most: PROJECT_SEND_MOST },
            &stop,
            |_| {},
        )
        .unwrap();

        let bad_cases = [
            ProjectSent { branch: Some("-x".into()), ..good.clone() },
            ProjectSent { branch: Some("../x".into()), ..good.clone() },
            ProjectSent { branch: Some("a b".into()), ..good.clone() },
            ProjectSent { head: Some("HEAD".into()), ..good.clone() },
            ProjectSent { head: Some("--all".into()), ..good.clone() },
            ProjectSent { head: Some("0123456789abcdef0123456789abcdef0123456".into()), ..good.clone() },
            ProjectSent {
                name: "proj".into(),
                git: false,
                branch: Some("main".into()),
                ..Default::default()
            },
            ProjectSent { name: String::new(), ..good.clone() },
        ];
        for (i, bad) in bad_cases.iter().enumerate() {
            let into = root.path().join(format!("bad-{i}"));
            let scratch = root.path().join(format!("bad-{i}.scratch"));
            let err = unpack(
                &Unpacking { file: &bundle, about: bad, into: &into, scratch: &scratch },
                &stop,
                |_| {},
            )
            .unwrap_err()
            .to_string();
            assert_eq!(err, "That copy does not say rightly what it is, so nothing was unpacked.");
            assert!(!into.exists());
            assert!(!scratch.exists());
        }

        // Unsafe origin is ignored rather than failing, and not written.
        for (i, bad_origin) in ["ext::sh -c x", "--upload-pack=x"].iter().enumerate() {
            let mut about = good.clone();
            about.origin = Some((*bad_origin).to_string());
            let into = root.path().join(format!("origin-{i}"));
            let scratch = root.path().join(format!("origin-{i}.scratch"));
            unpack(
                &Unpacking { file: &bundle, about: &about, into: &into, scratch: &scratch },
                &stop,
                |_| {},
            )
            .unwrap();
            assert!(git(&into, ["config", "--get", "remote.origin.url"]).is_err());
        }
    }

    #[test]
    fn failure_reason_keeps_the_last_three_non_progress_lines() {
        let kept: Vec<String> = [
            "warning: earlier line that should be dropped",
            "Counting objects: 100% (3/3), done.",
            "error: open(\"x.db\"): Permission denied",
            "error: unable to index file 'x.db'",
            "Writing objects: 50% (1/2)",
            "fatal: adding files failed",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        assert_eq!(
            failure_reason(&kept),
            "open(\"x.db\"): Permission denied unable to index file 'x.db' adding files failed"
        );
        assert_eq!(failure_reason(&[]), "git failed");
        assert_eq!(failure_reason(&["Counting objects: 100% (3/3), done.".to_string()]), "git failed");
    }
}
