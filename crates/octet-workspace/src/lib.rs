//! A thread's working copy of a project.
//!
//! Everything here goes through the `git` program, so it behaves exactly
//! like git does for the user and needs nothing else installed:
//!
//! - **Isolated copies** are git worktrees on a branch of their own, so two
//!   threads never overwrite each other's files.
//! - **Checkpoints** are commits that record every file in the folder
//!   (including new ones, minus what `.gitignore` excludes) without touching
//!   the user's branch, staging area or history. They are kept alive by refs
//!   under `refs/octet/`.
//! - **Rewinding** puts the files back as a checkpoint recorded them.
//! - **Diffs, commits, push, pull requests and merging** are the ordinary git
//!   (and GitHub CLI) commands, run only when the user asks for them.
//! - **Cloning** a project onto this computer, where a project came from,
//!   and whether git and the GitHub CLI are ready (`clone.rs`).
//! - **Files to bring** into a new copy: what `.worktreeinclude` names and
//!   git does not keep (`bring.rs`).
//! - **A project's threads together**: what each branch has to merge,
//!   whether it would clash, bringing the project's work into a copy, a
//!   combining left open, what the project has to push (`together.rs`; git
//!   that never asks).

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{anyhow, bail, Context, Result};

mod bring;
mod clone;
pub mod github;
pub mod send;
pub mod together;

pub use github::{
    extract_actions_run_id, pr_check_log, pull_request_details, rerun_failed_checks, AsAccount,
};

pub use bring::{bring_ignored, Brought, Limits, BRING_LIMITS, INCLUDE_FILE};
pub use clone::{
    check_address, check_branch, clone, gh_status, git_version, is_clone_of, origin, project_name,
    remove_folder, Cloned, Cloning, GhStatus, SAID_EVERY, STOPPED,
};
pub use send::{check_place, pack, unpack, Packing, Unpacking, EXCLUDE_MOST, SEND_STOPPED};

/// Where checkpoint refs live.
pub const CHECKPOINT_REFS: &str = "refs/octet/checkpoints";

/// The git program: `git` as the system finds it, or the one
/// `OCTET_GIT_BIN` names (for tests; one that is not there means that git
/// is not installed).
fn git_program() -> OsString {
    std::env::var_os("OCTET_GIT_BIN").filter(|named| !named.is_empty()).unwrap_or_else(|| "git".into())
}

/// The GitHub CLI: `gh` as the system finds it, or the one `OCTET_GH_BIN`
/// names (for tests; one that is not there means that it is not installed,
/// and the PATH is not looked at). Once the variable is there at all, even
/// empty, it is the only `gh` there is: an empty one cannot be started, so
/// it is not installed, and the `gh` on the PATH is never reached.
fn gh_program() -> OsString {
    std::env::var_os("OCTET_GH_BIN").unwrap_or_else(|| "gh".into())
}

fn git_command(dir: &Path) -> Command {
    let mut command = Command::new(git_program());
    command.arg("-C").arg(dir).args(["-c", "core.quotepath=false"]);
    // Settings from whatever started Octet must not point git elsewhere.
    for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_OBJECT_DIRECTORY", "GIT_PREFIX"] {
        command.env_remove(name);
    }
    command.env("GIT_TERMINAL_PROMPT", "0").stdin(Stdio::null());
    command.envs(NO_OPTIONAL_LOCKS);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// Every git Octet starts, and every git the GitHub CLI starts when Octet
/// asks it to look, runs with git's optional locks off (git 2.15 and newer;
/// an older git ignores the variable). A look (`git status`, above all)
/// then never writes the index back, so it never holds `index.lock` while
/// the person's own git, or an AI program's, needs it in the same folder.
/// What Octet changes (commit, merge, checkout, worktrees, fetch, push)
/// still takes every lock it needs: git skips only the optional ones.
const NO_OPTIONAL_LOCKS: [(&str, &str); 1] = [("GIT_OPTIONAL_LOCKS", "0")];

/// Run git in `dir`; its output, or its own words when it fails.
fn run(mut command: Command) -> Result<String> {
    let output = command.output().context("could not run git. Is git installed?")?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        let said = said.trim();
        let said = if said.is_empty() {
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        } else {
            said.to_string()
        };
        bail!("{}", said.trim_start_matches("fatal: ").trim_start_matches("error: "));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim_end().to_string())
}

fn git<I, S>(dir: &Path, args: I) -> Result<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut command = git_command(dir);
    command.args(args);
    run(command)
}

/// The top folder of the git repository `dir` is in, if it is in one.
pub fn repo_root(dir: &Path) -> Option<PathBuf> {
    let top = git(dir, ["rev-parse", "--show-toplevel"]).ok()?;
    Some(PathBuf::from(top))
}

/// The folder git keeps the repository of `dir` in (its `.git`, as a rule).
/// For a copy of a project made with `create_worktree` this is the one of
/// the project it was copied from: the commits of the copy are kept there.
pub fn git_dir(dir: &Path) -> Option<PathBuf> {
    let said = git(dir, ["rev-parse", "--git-common-dir"]).ok()?;
    let said = said.lines().next().filter(|line| !line.is_empty())?;
    let path = Path::new(said).components().collect::<PathBuf>();
    let path = if path.is_absolute() { path } else { dir.join(path) };
    path.canonicalize().ok()
}

/// Where `dir` sits in its repository: the repository's top folder, and the
/// way from there down to `dir` (empty when `dir` is the top folder).
/// `None` when `dir` is not in a git repository.
pub fn locate(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let said = git(dir, ["rev-parse", "--show-toplevel", "--show-prefix"]).ok()?;
    let mut lines = said.lines();
    // git writes `/` everywhere; these are the system's own spelling.
    let native = |text: &str| Path::new(text).components().collect::<PathBuf>();
    let top = native(lines.next().filter(|top| !top.is_empty())?);
    let below = native(lines.next().unwrap_or_default());
    Some((top, below))
}

/// The commit the folder's branch is on. `None` in a repository without commits.
pub fn head(dir: &Path) -> Option<String> {
    git(dir, ["rev-parse", "--verify", "--quiet", "HEAD"]).ok().filter(|sha| !sha.is_empty())
}

pub fn current_branch(dir: &Path) -> Result<String> {
    git(dir, ["rev-parse", "--abbrev-ref", "HEAD"])
}

/// Whether the folder has changes that are not committed (new files included).
pub fn has_changes(dir: &Path) -> Result<bool> {
    Ok(!git(dir, ["status", "--porcelain"])?.is_empty())
}

/// The most of a file [`file_at`] reads.
const FILE_AT_MAX: u64 = 64 * 1024;

/// The text of the file `path` (from the repository's top folder, with `/`)
/// as the commit `commit` holds it. `None` when the commit has no such file,
/// or when it is not a small text file. The working folder is not looked at.
pub fn file_at(dir: &Path, commit: &str, path: &str) -> Result<Option<String>> {
    let spec = format!("{commit}:{path}");
    let Ok(size) = git(dir, ["cat-file", "-s", &spec]) else { return Ok(None) };
    if size.trim().parse::<u64>().map_or(true, |size| size > FILE_AT_MAX) {
        return Ok(None);
    }
    if git(dir, ["cat-file", "-t", &spec])?.trim() != "blob" {
        return Ok(None);
    }
    git(dir, ["cat-file", "blob", &spec]).map(Some)
}

// ───────────────────────── isolated copies ─────────────────────────

/// A thread's own copy of the project, on its own branch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worktree {
    pub path: PathBuf,
    pub branch: String,
    /// The commit it started from.
    pub base: String,
}

/// A branch name for a thread: `octet/<a few words of the title>-<id>`.
pub fn branch_name(title: &str, short_id: &str) -> String {
    let mut words = String::new();
    for word in title.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty()).take(5) {
        if words.len() + word.len() > 40 {
            break;
        }
        if !words.is_empty() {
            words.push('-');
        }
        words.push_str(&word.to_ascii_lowercase());
    }
    if words.is_empty() {
        format!("octet/thread-{short_id}")
    } else {
        format!("octet/{words}-{short_id}")
    }
}

/// Make an isolated copy of the repository at `path`, on a new branch that
/// starts at `start` (a commit; the current one when `None`).
pub fn create_worktree(repo: &Path, path: &Path, branch: &str, start: Option<&str>) -> Result<Worktree> {
    let base = match start {
        Some(commit) => git(repo, ["rev-parse", "--verify", commit])?,
        None => head(repo).ok_or_else(|| {
            anyhow!("This project has no commits yet, so it cannot be copied. Make a first commit, or work in the project folder.")
        })?,
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut command = git_command(repo);
    command.args(["worktree", "add", "--quiet", "-b", branch]).arg(path).arg(&base);
    run(command).context("could not make an isolated copy of the project")?;
    Ok(Worktree { path: path.to_path_buf(), branch: branch.to_string(), base })
}

/// Make an isolated copy again at `path` from the branch it was on, after
/// its folder was removed (by [`remove_worktree`], or by hand).
pub fn restore_worktree(repo: &Path, path: &Path, branch: &str) -> Result<()> {
    // A copy whose folder was deleted by hand is still on git's list.
    git(repo, ["worktree", "prune"])?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut command = git_command(repo);
    command.args(["worktree", "add", "--quiet"]).arg(path).arg(branch);
    run(command).context("could not bring back this thread's copy of the project")?;
    Ok(())
}

/// Remove an isolated copy. Its branch, and so its commits, are kept.
pub fn remove_worktree(repo: &Path, path: &Path, force: bool) -> Result<()> {
    let mut command = git_command(repo);
    command.args(["worktree", "remove"]);
    if force {
        command.arg("--force");
    }
    command.arg(path);
    run(command)?;
    Ok(())
}

/// Repair git's links between a moved repository (`repo`) and an existing
/// worktree (`path`). Best-effort after a project folder moves on disk.
pub fn repair_worktree(repo: &Path, path: &Path) -> Result<()> {
    let mut command = git_command(repo);
    command.args(["worktree", "repair"]).arg(path);
    run(command)?;
    Ok(())
}

// ───────────────────────── checkpoints ─────────────────────────

/// A private staging area, so the user's own is never touched.
struct ScratchIndex {
    path: PathBuf,
}

impl ScratchIndex {
    fn new(dir: &Path) -> Result<Self> {
        let git_dir = PathBuf::from(git(dir, ["rev-parse", "--absolute-git-dir"])?);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = git_dir.join(format!("octet-index-{}-{nanos}", std::process::id()));
        // Starting from the real staging area makes looking for changes fast.
        let real = PathBuf::from(git(dir, ["rev-parse", "--path-format=absolute", "--git-path", "index"])?);
        if real.is_file() {
            std::fs::copy(&real, &path)?;
        }
        Ok(Self { path })
    }

    fn git<I, S>(&self, dir: &Path, args: I) -> Result<String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let mut command = git_command(dir);
        command.env("GIT_INDEX_FILE", &self.path).args(args);
        run(command)
    }
}

impl Drop for ScratchIndex {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Record every file in the folder as a commit, kept as `keep_as` (a ref
/// name under [`CHECKPOINT_REFS`]). The branch, staging area and files are
/// left exactly as they were. Returns the commit.
pub fn snapshot(dir: &Path, message: &str, keep_as: &str) -> Result<String> {
    let root = repo_root(dir).ok_or_else(|| anyhow!("{} is not in a git repository", dir.display()))?;
    let index = ScratchIndex::new(&root)?;
    if !index.path.is_file() {
        if head(&root).is_some() {
            index.git(&root, ["read-tree", "HEAD"])?;
        } else {
            index.git(&root, ["read-tree", "--empty"])?;
        }
    }
    index.git(&root, ["add", "--all", "--", "."])?;
    let tree = index.git(&root, ["write-tree"])?;
    let mut command = git_command(&root);
    // Checkpoints are Octet's, not the user's: they get a name of their own
    // and work even where no git identity is set up.
    command.args([
        "-c",
        "user.name=Octet",
        "-c",
        "user.email=octet@localhost",
        "commit-tree",
        &tree,
        "-m",
        message,
    ]);
    if let Some(parent) = head(&root) {
        command.args(["-p", &parent]);
    }
    let commit = run(command)?;
    git(&root, ["update-ref", keep_as, &commit])?;
    Ok(commit)
}

/// Put the folder's files back the way `commit` recorded them: changed files
/// are restored, deleted ones come back and new ones are removed. Files git
/// ignores are left alone. `current` is a snapshot of the folder as it is now.
pub fn restore(dir: &Path, commit: &str, current: &str) -> Result<()> {
    let root = repo_root(dir).ok_or_else(|| anyhow!("{} is not in a git repository", dir.display()))?;
    // Files that exist now but did not then.
    let added =
        git(&root, ["diff", "--name-only", "-z", "--no-renames", "--diff-filter=A", commit, current])?;
    for name in added.split('\0').filter(|name| !name.is_empty()) {
        let file = root.join(name);
        let _ = std::fs::remove_file(&file);
        // Folders left empty go too.
        let mut parent = file.parent();
        while let Some(folder) = parent.filter(|folder| *folder != root) {
            if std::fs::remove_dir(folder).is_err() {
                break;
            }
            parent = folder.parent();
        }
    }
    let index = ScratchIndex::new(&root)?;
    index.git(&root, ["read-tree", commit])?;
    index.git(&root, ["checkout-index", "--all", "--force"])?;
    Ok(())
}

/// Whether the repository `dir` is in still has `commit`.
pub fn commit_exists(dir: &Path, commit: &str) -> bool {
    git(dir, ["cat-file", "-e", &format!("{commit}^{{commit}}")]).is_ok()
}

/// The commit a snapshot was taken on top of: where the branch stood at the
/// time. `None` for a snapshot of a repository that had no commits yet.
pub fn parent_of(dir: &Path, commit: &str) -> Option<String> {
    git(dir, ["rev-parse", "--verify", "--quiet", &format!("{commit}^")]).ok().filter(|sha| !sha.is_empty())
}

/// Make an isolated copy of the repository at `path`, on the new branch
/// `branch`, holding the files exactly as `snapshot` (a commit made by
/// [`snapshot`]) recorded them: the branch starts where the snapshot's own
/// branch stood, and whatever was not committed then is not committed in the
/// copy either. `None`, and nothing is made, when the snapshot has nothing
/// under it (it was taken in a repository without commits).
pub fn worktree_from_snapshot(
    repo: &Path,
    path: &Path,
    branch: &str,
    snapshot: &str,
) -> Result<Option<Worktree>> {
    let Some(base) = parent_of(repo, snapshot) else { return Ok(None) };
    let made = create_worktree(repo, path, branch, Some(&base))?;
    if let Err(err) = restore(path, snapshot, &base) {
        let _ = remove_worktree(repo, path, true);
        let _ = git(repo, ["branch", "-D", branch]);
        return Err(err.context("could not put the files into the copy"));
    }
    Ok(Some(made))
}

/// Forget the checkpoints kept under `prefix` (a thread's refs).
pub fn drop_checkpoints(dir: &Path, prefix: &str) -> Result<()> {
    let refs = git(dir, ["for-each-ref", "--format=%(refname)", prefix])?;
    for name in refs.lines().filter(|line| !line.is_empty()) {
        git(dir, ["update-ref", "-d", name])?;
    }
    Ok(())
}

/// Forget every ref Octet keeps in the repository `dir` is in for this
/// thread (its checkpoints, `refs/octet/checkpoints/<thread>/…`), because the
/// thread was deleted. Only refs under `refs/octet/` that carry exactly this
/// thread's id go; branches and tags are never touched. Nothing to do when
/// `dir` is gone or not in a repository. Can be done again.
pub fn drop_thread_refs(dir: &Path, thread: &str) -> Result<()> {
    let plain =
        !thread.is_empty() && thread.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !plain || !dir.is_dir() || repo_root(dir).is_none() {
        return Ok(());
    }
    let prefix = format!("{CHECKPOINT_REFS}/{thread}/");
    let refs = git(dir, ["for-each-ref", "--format=%(refname)", "refs/octet/"])?;
    for name in refs.lines().filter(|name| name.starts_with(&prefix)) {
        git(dir, ["update-ref", "-d", name])?;
    }
    Ok(())
}

// ───────────────────────── review ─────────────────────────

/// One changed file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// `added`, `modified`, `deleted` or `renamed`.
    pub status: &'static str,
    pub path: String,
}

/// What changed between `base` and the folder as it is now: the files, and
/// the changes themselves in the usual diff format.
pub fn diff(dir: &Path, base: &str, keep_as: &str) -> Result<(Vec<Change>, String)> {
    let now = snapshot(dir, "octet: review", keep_as)?;
    changes_between(dir, base, &now)
}

/// What changed between the commits `from` and `to` (checkpoints or
/// snapshots, as a rule): the files, and the changes themselves in the
/// usual diff format. Both empty when nothing did.
pub fn changes_between(dir: &Path, from: &str, to: &str) -> Result<(Vec<Change>, String)> {
    let root = repo_root(dir).ok_or_else(|| anyhow!("not in a git repository"))?;
    let listed = git(&root, ["diff", "--name-status", "-z", "--find-renames", from, to])?;
    let mut changes = Vec::new();
    let mut fields = listed.split('\0').filter(|field| !field.is_empty());
    while let Some(code) = fields.next() {
        let status = match code.chars().next() {
            Some('A') => "added",
            Some('D') => "deleted",
            Some('R') => "renamed",
            _ => "modified",
        };
        if status == "renamed" {
            fields.next(); // the old name
        }
        let Some(path) = fields.next() else { break };
        changes.push(Change { status, path: path.to_string() });
    }
    let patch = git(&root, ["diff", "--no-color", "--find-renames", from, to])?;
    Ok((changes, patch))
}

/// The tree (the files as recorded) of each of `commits`, by commit, in a
/// few calls to git however many there are. A commit the repository no
/// longer has is left out. Two commits with the same tree recorded the same
/// files.
pub fn trees(dir: &Path, commits: &[String]) -> Result<std::collections::HashMap<String, String>> {
    let mut found = std::collections::HashMap::new();
    // Each name is 41 characters on the command line; a few hundred at a
    // time stays well inside what Windows allows.
    for some in commits.chunks(400) {
        let mut args = vec![
            "log".to_string(),
            "--no-walk=unsorted".into(),
            "--ignore-missing".into(),
            "--format=%H %T".into(),
        ];
        args.extend(some.iter().cloned());
        let listed = git(dir, &args)?;
        for line in listed.lines() {
            if let Some((commit, tree)) = line.split_once(' ') {
                found.insert(commit.to_string(), tree.to_string());
            }
        }
    }
    Ok(found)
}

/// The messages of the commits on the folder's branch since `base`, newest
/// first, at most `most` of them. Empty when there are none (or `base` is
/// not known to the repository).
pub fn commit_messages(dir: &Path, base: &str, most: usize) -> Result<Vec<String>> {
    let range = format!("{base}..HEAD");
    let listed =
        git(dir, ["log", "--no-color", "-z", &format!("--max-count={most}"), "--format=%B", &range])?;
    Ok(listed.split('\0').map(str::trim).filter(|message| !message.is_empty()).map(str::to_string).collect())
}

// ───────────────────────── git actions ─────────────────────────

/// Commit everything in the folder on its current branch. Returns the short
/// commit id. A merge left open there is concluded by it, as git does (also
/// when nothing differs from the branch any more).
pub fn commit_all(dir: &Path, message: &str) -> Result<String> {
    if !has_changes(dir)? && together::merge_head(dir).is_none() {
        bail!("There is nothing to commit: no file has changed.");
    }
    git(dir, ["add", "--all"])?;
    git(dir, ["commit", "--quiet", "-m", message]).map_err(|err| {
        if err.to_string().contains("tell me who you are") {
            anyhow!("git does not know your name yet. Set it once with:\n  git config --global user.name \"Your Name\"\n  git config --global user.email you@example.com")
        } else {
            err
        }
    })?;
    git(dir, ["rev-parse", "--short", "HEAD"])
}

/// Send the folder's branch to GitHub (or wherever `origin` is).
pub fn push(dir: &Path) -> Result<String> {
    push_as(dir, None)
}

/// [`push`], as a GitHub account when one is given (see
/// [`AsAccount::git_env`]): git then never asks and uses no credential
/// helper, and GitHub's refusal is told naming the account.
pub fn push_as(dir: &Path, account: Option<&AsAccount>) -> Result<String> {
    let branch = current_branch(dir)?;
    if git(dir, ["remote"])?.is_empty() {
        bail!("This project is not connected to GitHub or another server (it has no remote), so there is nowhere to push to.");
    }
    match account {
        None => git(dir, ["push", "--quiet", "--set-upstream", "origin", &branch])
            .map_err(|err| behind_the_remote(&branch, err))?,
        Some(account) => {
            github::git_run_as(dir, Some(account), &["push", "--quiet", "--set-upstream", "origin", &branch])
                .map_err(|err| behind_the_remote(&branch, github::refused("push", Some(account), err)))?
        }
    };
    Ok(branch)
}

/// A push the remote turned down because it has commits the branch has
/// not, in one plain sentence (git's own words are hints for its
/// command line); any other failure as it was.
fn behind_the_remote(branch: &str, err: anyhow::Error) -> anyhow::Error {
    let said = format!("{err:#}");
    let behind =
        said.contains("[rejected]") && (said.contains("fetch first") || said.contains("non-fast-forward"));
    if !behind {
        return err;
    }
    anyhow!(
        "Nothing was pushed: {branch} on the remote has commits that are not here yet. Bring them in first, then push again."
    )
}

/// Open a pull request for the folder's branch with the GitHub CLI. The
/// branch is pushed first. Returns the pull request's address.
pub fn pull_request(dir: &Path, title: &str) -> Result<String> {
    pull_request_as(dir, title, None)
}

/// [`pull_request`], as a GitHub account when one is given: the push as in
/// [`push_as`], and `gh` with the account's token ([`AsAccount::gh_env`]).
pub fn pull_request_as(dir: &Path, title: &str, account: Option<&AsAccount>) -> Result<String> {
    push_as(dir, account)?;
    let mut command = Command::new(gh_program());
    command
        .current_dir(dir)
        .args(["pr", "create", "--fill", "--title", title])
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(Stdio::null());
    if let Some(account) = account {
        command.envs(account.gh_env());
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let output = command.output().map_err(|_| {
        anyhow!("Opening a pull request needs the GitHub CLI. Install it from https://cli.github.com and sign in with `gh auth login`.")
    })?;
    let said = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let err = anyhow!("{}", if err.is_empty() { said } else { err });
        return Err(github::refused("pull request", account, err));
    }
    Ok(said.lines().last().unwrap_or_default().to_string())
}

// ───────────────────────── a branch's pull request ─────────────────────────

/// The branch a folder is on, as far as looking for its pull request goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OnBranch {
    /// The folder git keeps the repository in: the same for a project and
    /// every copy of it, so it tells repositories apart.
    pub repo: PathBuf,
    pub branch: String,
    /// The repository has a remote to push to.
    pub has_remote: bool,
    /// The branch is the remote's default branch (`origin/HEAD` when that
    /// is known, else `main` or `master`).
    pub is_default: bool,
}

impl OnBranch {
    /// Whether a pull request is worth looking for: only a branch that can
    /// be pushed somewhere and is not the one pull requests go into.
    pub fn worth_a_look(&self) -> bool {
        self.has_remote && !self.is_default
    }
}

/// The branch `dir` is on. `None` outside git and on a detached head.
pub fn on_branch(dir: &Path) -> Option<OnBranch> {
    let branch = git(dir, ["symbolic-ref", "--quiet", "--short", "HEAD"]).ok()?;
    let branch = branch.trim();
    if branch.is_empty() {
        return None;
    }
    branch_in(dir, branch)
}

/// What [`on_branch`] says of `branch` in the repository `dir` is in,
/// whatever branch `dir` itself is on (for a copy whose folder was put away:
/// its branch is still in the project). `None` outside git.
pub fn branch_in(dir: &Path, branch: &str) -> Option<OnBranch> {
    let repo = git_dir(dir)?;
    let has_remote = git(dir, ["remote"]).is_ok_and(|said| !said.trim().is_empty());
    let default = if has_remote {
        git(dir, ["symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"])
            .ok()
            .and_then(|said| said.trim().strip_prefix("origin/").map(str::to_string))
            .filter(|default| !default.is_empty())
    } else {
        None
    };
    let is_default = match default {
        Some(default) => default == branch,
        None => branch == "main" || branch == "master",
    };
    Some(OnBranch { repo, branch: branch.to_string(), has_remote, is_default })
}

/// What looking for a branch's pull request came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PullRequestLook {
    Found(octet_core::proto::PullRequestInfo),
    /// The GitHub CLI says there is none: no pull request for the branch,
    /// the project is not on GitHub, or the folder is not a repository.
    None,
    /// It could not tell this time: it did not answer in time, it failed in
    /// some other way (the network is down, GitHub answered an error), or
    /// what it printed was not what was asked for. What was known before
    /// still holds.
    Unknown,
    /// The GitHub CLI could not be started (it is not installed, as a rule).
    Missing,
    /// The GitHub CLI says nobody is signed in to it.
    SignedOut,
    /// GitHub's API rate limit (primary or secondary) was reached.
    RateLimited,
}

/// The most of a pull request's title that is kept, in characters.
const TITLE_MOST: usize = 300;
/// The most of what the GitHub CLI prints that is read.
const SAID_MOST: u64 = 64 * 1024;

/// Ask the GitHub CLI, in `dir`, for the pull request of the branch `dir` is
/// on (`gh pr view`). It is given `limit` to answer, and then stopped with
/// everything it started. It never prompts, opens no window and is given
/// nothing to read.
pub fn look_for_pull_request(dir: &Path, limit: std::time::Duration) -> PullRequestLook {
    look_with(&gh_program(), dir, limit, None)
}

/// [`look_for_pull_request`], as a GitHub account when one is given (`gh`
/// gets the account's token, [`AsAccount::gh_env`]).
pub fn look_for_pull_request_as(
    dir: &Path,
    limit: std::time::Duration,
    account: Option<&AsAccount>,
) -> PullRequestLook {
    look_with(&gh_program(), dir, limit, account)
}

fn look_with(
    program: &OsStr,
    dir: &Path,
    limit: std::time::Duration,
    account: Option<&AsAccount>,
) -> PullRequestLook {
    use std::io::Read;
    use std::time::Instant;

    if !dir.is_dir() {
        return PullRequestLook::None;
    }
    let mut command = pr_view_command(program, dir, account);
    let Ok(mut child) = command.spawn() else { return PullRequestLook::Missing };
    // Both outputs are read beside the wait, so that a full pipe never
    // holds the program up.
    let reader = |pipe: Option<Box<dyn Read + Send>>| {
        let (tx, rx) = std::sync::mpsc::channel();
        if let Some(pipe) = pipe {
            std::thread::spawn(move || {
                let _ = tx.send(read_capped(pipe, SAID_MOST));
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
            Ok(None) if Instant::now() < deadline => std::thread::sleep(std::time::Duration::from_millis(25)),
            _ => {
                octet_core::proc::stop_tree(&mut child);
                return PullRequestLook::Unknown;
            }
        }
    };
    // Something it started may still hold its output open: not for long.
    let grace = std::time::Duration::from_secs(2);
    let said = out.recv_timeout(grace).unwrap_or_default();
    let complained = err.recv_timeout(grace).unwrap_or_default();
    if status.success() {
        return read_pull_request(&said).map_or(PullRequestLook::Unknown, PullRequestLook::Found);
    }
    after_failure(status.code(), &complained)
}

/// Read at most `limit` bytes from `pipe` and decode as UTF-8 without
/// splitting a multi-byte character at the cap boundary.
pub(crate) fn read_capped(pipe: impl std::io::Read, limit: u64) -> String {
    use std::io::Read;
    let mut said = Vec::new();
    let _ = pipe.take(limit).read_to_end(&mut said);
    let slice = if said.len() as u64 == limit {
        octet_core::text::trim_trailing_incomplete_utf8(&said)
    } else {
        &said
    };
    String::from_utf8_lossy(slice).into_owned()
}

/// `gh pr view` in `dir`, as [`look_with`] starts it. The git it runs to
/// find the branch only looks, so it takes no optional lock.
fn pr_view_command(program: &OsStr, dir: &Path, account: Option<&AsAccount>) -> Command {
    let mut command = Command::new(program);
    command
        .current_dir(dir)
        .args(["pr", "view", "--json", "number,url,title,state,isDraft"])
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .envs(NO_OPTIONAL_LOCKS)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(account) = account {
        command.envs(account.gh_env());
    }
    // No window, and stopped together with what it starts.
    octet_core::proc::own_group(&mut command);
    command
}

/// What the GitHub CLI's failure (`code`, and what it said on its error
/// output) comes to. "There is none" is told first: gh's words for a
/// project that is not on GitHub also tell how to sign in to another host.
fn after_failure(code: Option<i32>, complained: &str) -> PullRequestLook {
    if says_there_is_none(complained) {
        PullRequestLook::None
    } else if github::looks_like_rate_limit(complained) {
        PullRequestLook::RateLimited
    } else if code == Some(4) || signed_out(complained) {
        PullRequestLook::SignedOut
    } else {
        PullRequestLook::Unknown
    }
}

/// What the GitHub CLI says (in lower case) when there is no pull request to
/// be found, in its own words, as its source has them:
/// `pkg/cmd/pr/shared/finder.go` ("no pull requests found for branch %q",
/// "no pull requests found"), `pkg/cmd/factory/remote_resolver.go` ("none of
/// the git remotes configured for this repository point to a known GitHub
/// host. …", "… correspond to the %s environment variable …", "no git
/// remotes found"), and git's own, passed on, for a folder that is not a
/// repository ("fatal: not a git repository …").
const THERE_IS_NONE: [&str; 4] = [
    "no pull requests found",
    "none of the git remotes configured for this repository",
    "no git remotes found",
    "not a git repository",
];

/// Whether what the GitHub CLI said is that there is no pull request to find.
fn says_there_is_none(said: &str) -> bool {
    let said = said.to_lowercase();
    THERE_IS_NONE.iter().any(|words| said.contains(words))
}

/// Whether what the GitHub CLI said is that nobody is signed in to it.
/// (It also ends with the code 4 then.)
fn signed_out(said: &str) -> bool {
    let said = said.to_lowercase();
    ["gh auth login", "not logged in", "not logged into", "authentication required"]
        .iter()
        .any(|words| said.contains(words))
}

/// The pull request in what `gh pr view --json number,url,title,state,isDraft`
/// printed. `None` when it is not that, or its page is not a web address.
fn read_pull_request(said: &str) -> Option<octet_core::proto::PullRequestInfo> {
    use octet_core::proto::{PullRequestInfo, PullRequestState};

    let value: serde_json::Value = serde_json::from_str(said.trim()).ok()?;
    let number = value.get("number")?.as_u64()?;
    let url = value.get("url")?.as_str()?.trim();
    if !(url.starts_with("https://") || url.starts_with("http://")) || url.chars().any(char::is_whitespace) {
        return None;
    }
    let title: String = value
        .get("title")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(TITLE_MOST)
        .collect();
    let draft = value.get("isDraft").and_then(serde_json::Value::as_bool).unwrap_or(false);
    let state = match value.get("state").and_then(serde_json::Value::as_str).unwrap_or_default() {
        "OPEN" if draft => PullRequestState::Draft,
        "OPEN" => PullRequestState::Open,
        "MERGED" => PullRequestState::Merged,
        "CLOSED" => PullRequestState::Closed,
        _ => PullRequestState::Other,
    };
    Some(PullRequestInfo { number, url: url.to_string(), title, state })
}

/// Why nothing is merged into a project folder that has uncommitted
/// changes to tracked files.
pub const PROJECT_UNCOMMITTED: &str =
    "The project folder has changes that are not committed. Commit or put them away first, then try again.";

/// Bring `branch` into the branch the project folder is on. Refused while the
/// folder has uncommitted changes to tracked files; undone again if the two
/// cannot be combined automatically.
pub fn merge_into(project: &Path, branch: &str) -> Result<()> {
    if !git(project, ["status", "--porcelain", "--untracked-files=no"])?.is_empty() {
        bail!(PROJECT_UNCOMMITTED);
    }
    let message = format!("Merge {branch}");
    if let Err(err) = git(project, ["merge", "--no-ff", "--no-edit", "-m", &message, branch]) {
        let _ = git(project, ["merge", "--abort"]);
        bail!("The changes could not be combined automatically, so nothing was changed. ({err})");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fence of `.cargo/config.toml`: under cargo the GitHub CLI is a
    /// file that is not there, so the owner's own `gh` (on the PATH) is never
    /// started by a test, and GitHub's API is nowhere. A shell may set its own
    /// such values (the fence has no `force`); they must be as harmless.
    #[test]
    fn under_cargo_gh_is_the_fenced_program_that_is_not_there() {
        let config =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../.cargo/config.toml"))
                .expect("the fence's .cargo/config.toml");
        for line in [
            r#"OCTET_GH_BIN = { value = "target/fenced/no-gh-here", relative = true }"#,
            r#"OCTET_GITHUB_API = "http://127.0.0.1:9""#,
        ] {
            assert!(config.contains(line), "`.cargo/config.toml` must keep: {line}");
        }
        let gh = PathBuf::from(gh_program());
        let shown = gh.to_string_lossy().replace('\\', "/");
        assert!(
            gh.is_absolute() && !gh.exists(),
            "the gh program is {shown}: under cargo it must be a file that is not there"
        );
        let api = std::env::var("OCTET_GITHUB_API").unwrap_or_default();
        assert!(
            api.starts_with("http://127.0.0.1:"),
            "GitHub's API is {api}: under cargo it must be nowhere"
        );
    }

    /// A look at a repository must never hold git's lock while the person's
    /// own git needs it: every git Octet starts (a look in a thread's copy,
    /// the quiet looks of a project's page) and the git the GitHub CLI
    /// starts for a pull request's look run with optional locks off.
    #[test]
    fn every_git_octet_starts_and_the_pull_request_look_take_no_optional_lock() {
        fn locks_off(command: &Command) -> bool {
            command
                .get_envs()
                .any(|(name, value)| name == "GIT_OPTIONAL_LOCKS" && value.is_some_and(|value| value == "0"))
        }
        let here = Path::new(".");
        assert!(locks_off(&git_command(here)), "git");
        assert!(locks_off(&together::quiet_command(here)), "the quiet git of a project's page");
        assert!(locks_off(&pr_view_command(OsStr::new("gh"), here, None)), "the pull request's look");
        assert_eq!(NO_OPTIONAL_LOCKS, [("GIT_OPTIONAL_LOCKS", "0")]);
    }

    fn repo(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("octet-ws-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, ["init", "--quiet", "--initial-branch=main"]).unwrap();
        git(&dir, ["config", "user.name", "Test"]).unwrap();
        git(&dir, ["config", "user.email", "test@example.com"]).unwrap();
        git(&dir, ["config", "commit.gpgsign", "false"]).unwrap();
        // Files are written here as-is; no line-ending conversion.
        git(&dir, ["config", "core.autocrlf", "false"]).unwrap();
        std::fs::write(dir.join("a.txt"), "one\n").unwrap();
        std::fs::write(dir.join(".gitignore"), "ignored/\n").unwrap();
        git(&dir, ["add", "--all"]).unwrap();
        git(&dir, ["commit", "--quiet", "-m", "first"]).unwrap();
        dir
    }

    /// Found in stage 13's trial: a push the remote turned down showed git's
    /// own lines, hints for its command line and all.
    #[test]
    fn a_push_behind_the_remote_is_said_plainly() {
        let dir = repo("push-behind");
        let remote = dir.with_file_name(format!("{}-remote.git", dir.file_name().unwrap().to_string_lossy()));
        let other = dir.with_file_name(format!("{}-other", dir.file_name().unwrap().to_string_lossy()));
        let _ = std::fs::remove_dir_all(&remote);
        let _ = std::fs::remove_dir_all(&other);
        git(&dir, ["init", "--quiet", "--bare", "--initial-branch=main", &remote.to_string_lossy()]).unwrap();
        git(&dir, ["remote", "add", "origin", &remote.to_string_lossy()]).unwrap();
        assert_eq!(push_as(&dir, None).unwrap(), "main");
        git(&dir, ["clone", "--quiet", &remote.to_string_lossy(), &other.to_string_lossy()]).unwrap();
        for (folder, file) in [(&other, "theirs.txt"), (&dir, "ours.txt")] {
            git(folder, ["config", "user.name", "Test"]).unwrap();
            git(folder, ["config", "user.email", "test@example.com"]).unwrap();
            git(folder, ["config", "commit.gpgsign", "false"]).unwrap();
            std::fs::write(folder.join(file), "x\n").unwrap();
            git(folder, ["add", "--all"]).unwrap();
            git(folder, ["commit", "--quiet", "-m", file]).unwrap();
        }
        git(&other, ["push", "--quiet"]).unwrap();
        let said = push_as(&dir, None).unwrap_err().to_string();
        assert_eq!(
            said,
            "Nothing was pushed: main on the remote has commits that are not here yet. Bring them in first, then push again."
        );
        // Any other failure is said as it was.
        let other_failure =
            behind_the_remote("main", anyhow!("fatal: could not read from remote repository"));
        assert_eq!(other_failure.to_string(), "fatal: could not read from remote repository");
        for folder in [&dir, &other, &remote] {
            let _ = std::fs::remove_dir_all(folder);
        }
    }

    #[test]
    fn the_folder_git_keeps_a_repository_in_is_found_from_anywhere_in_it() {
        let dir = repo("git-dir");
        let kept = dir.join(".git").canonicalize().unwrap();
        assert_eq!(git_dir(&dir), Some(kept.clone()));
        std::fs::create_dir_all(dir.join("sub").join("deeper")).unwrap();
        assert_eq!(git_dir(&dir.join("sub").join("deeper")), Some(kept.clone()));
        // A copy keeps its commits in the project it was copied from.
        let copy = dir.with_file_name(format!("{}-copy", dir.file_name().unwrap().to_string_lossy()));
        let _ = std::fs::remove_dir_all(&copy);
        create_worktree(&dir, &copy, "octet/copy", None).unwrap();
        assert_eq!(git_dir(&copy), Some(kept));
        // A folder that is not in a repository has none.
        assert_eq!(git_dir(&std::env::temp_dir()), None);
        remove_worktree(&dir, &copy, true).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_messages_of_a_branchs_own_commits_are_read() {
        let dir = repo("messages");
        let base = head(&dir).unwrap();
        assert!(commit_messages(&dir, &base, 10).unwrap().is_empty());
        for (file, message) in [("b.txt", "Add b\n\nIt was missing."), ("c.txt", "Add c")] {
            std::fs::write(dir.join(file), "x\n").unwrap();
            commit_all(&dir, message).unwrap();
        }
        assert_eq!(commit_messages(&dir, &base, 10).unwrap(), ["Add c", "Add b\n\nIt was missing."]);
        assert_eq!(commit_messages(&dir, &base, 1).unwrap(), ["Add c"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_branch_of_a_folder_and_whether_its_pull_request_is_worth_a_look() {
        let dir = repo("on-branch");
        let kept = dir.join(".git").canonicalize().unwrap();
        // `main` with nowhere to push to.
        let main = on_branch(&dir).unwrap();
        assert_eq!((main.repo.clone(), main.branch.as_str()), (kept.clone(), "main"));
        assert!(!main.has_remote && main.is_default && !main.worth_a_look());
        git(&dir, ["checkout", "--quiet", "-b", "octet/fix"]).unwrap();
        let fix = on_branch(&dir).unwrap();
        assert!(fix.branch == "octet/fix" && !fix.is_default && !fix.worth_a_look(), "{fix:?}");

        // With a remote whose default branch is not known: main or master.
        let remote = dir.with_file_name(format!("{}-remote", dir.file_name().unwrap().to_string_lossy()));
        let _ = std::fs::remove_dir_all(&remote);
        std::fs::create_dir_all(&remote).unwrap();
        git(&remote, ["init", "--quiet", "--bare"]).unwrap();
        git(&dir, ["remote", "add", "origin", &remote.to_string_lossy()]).unwrap();
        assert!(on_branch(&dir).unwrap().worth_a_look());
        assert!(branch_in(&dir, "main").unwrap().is_default);
        assert!(branch_in(&dir, "master").unwrap().is_default);
        // Known: only that one is.
        git(&dir, ["push", "--quiet", "origin", "main:trunk"]).unwrap();
        git(&dir, ["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/trunk"]).unwrap();
        assert!(branch_in(&dir, "trunk").unwrap().is_default);
        let main = branch_in(&dir, "main").unwrap();
        assert!(!main.is_default && main.worth_a_look(), "{main:?}");

        // A copy is of the same repository, on its own branch.
        let copy = dir.with_file_name(format!("{}-copy", dir.file_name().unwrap().to_string_lossy()));
        let _ = std::fs::remove_dir_all(&copy);
        create_worktree(&dir, &copy, "octet/copy", None).unwrap();
        let in_copy = on_branch(&copy).unwrap();
        assert!(in_copy.worth_a_look());
        assert_eq!((in_copy.repo, in_copy.branch.as_str()), (kept, "octet/copy"));
        remove_worktree(&dir, &copy, true).unwrap();

        // No branch: a detached head, and a folder outside git.
        git(&dir, ["checkout", "--quiet", "--detach"]).unwrap();
        assert_eq!(on_branch(&dir), None);
        let outside = std::env::temp_dir().join(format!("octet-ws-outside-{}", std::process::id()));
        std::fs::create_dir_all(&outside).unwrap();
        assert_eq!(on_branch(&outside), None);
        let _ = std::fs::remove_dir_all(&outside);
        let _ = std::fs::remove_dir_all(&remote);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_pull_request_is_read_from_what_the_github_cli_prints() {
        use octet_core::proto::{PullRequestInfo, PullRequestState};
        let read = |state: &str, draft: bool| {
            read_pull_request(&format!(
                r#"{{"isDraft":{draft},"number":12,"state":"{state}","title":"Fix the login page","url":"https://github.com/me/app/pull/12"}}"#
            ))
        };
        assert_eq!(
            read("OPEN", false),
            Some(PullRequestInfo {
                number: 12,
                url: "https://github.com/me/app/pull/12".into(),
                title: "Fix the login page".into(),
                state: PullRequestState::Open,
            })
        );
        let state = |state: &str, draft: bool| read(state, draft).unwrap().state;
        assert_eq!(state("OPEN", true), PullRequestState::Draft);
        assert_eq!(state("MERGED", false), PullRequestState::Merged);
        assert_eq!(state("CLOSED", false), PullRequestState::Closed);
        assert_eq!(state("SOMETHING_NEW", false), PullRequestState::Other);
        // Not a pull request, or not a page that can be opened.
        assert_eq!(read_pull_request(""), None);
        assert_eq!(read_pull_request("no pull requests found"), None);
        assert_eq!(read_pull_request(r#"{"number":1,"url":"file:///etc/passwd","state":"OPEN"}"#), None);
        assert_eq!(read_pull_request(r#"{"url":"https://github.com/me/app/pull/1","state":"OPEN"}"#), None);
        // A long title is cut, and nothing in it moves the cursor.
        let long = read_pull_request(&format!(
            r#"{{"number":3,"url":"https://github.com/me/app/pull/3","state":"OPEN","title":"a\u001b[2Jb{}"}}"#,
            "x".repeat(400)
        ))
        .unwrap();
        assert!(
            long.title.starts_with("a[2Jb") && long.title.chars().count() == TITLE_MOST,
            "{}",
            long.title
        );
    }

    #[test]
    fn nobody_signed_in_to_the_github_cli_is_told_from_its_words() {
        assert!(signed_out("To get started with GitHub CLI, please run:  gh auth login"));
        assert!(signed_out("You are not logged into any GitHub hosts. To log in, run: gh auth login"));
        assert!(!signed_out("no pull requests found for branch \"octet/fix\""));
        assert!(!signed_out(
            "none of the git remotes configured for this repository point to a known GitHub host"
        ));
    }

    #[test]
    fn that_there_is_no_pull_request_is_told_from_the_github_clis_own_words() {
        assert!(says_there_is_none("no pull requests found for branch \"octet/fix\""));
        assert!(says_there_is_none("No Pull Requests Found"));
        assert!(says_there_is_none(
            "none of the git remotes configured for this repository point to a known GitHub host. \
             To tell gh about a new GitHub host, please use `gh auth login`"
        ));
        assert!(says_there_is_none(
            "none of the git remotes configured for this repository correspond to the GH_HOST environment variable. \
             Try adding a matching remote or unsetting the variable"
        ));
        assert!(says_there_is_none("no git remotes found"));
        assert!(says_there_is_none(
            "failed to run git: fatal: not a git repository (or any of the parent directories): .git"
        ));
        for other in [
            "",
            "error connecting to api.github.com\ncheck your internet connection or https://githubstatus.com",
            "HTTP 502: Bad Gateway (https://api.github.com/graphql)",
            "GraphQL: API rate limit exceeded for user ID 1.",
            "To get started with GitHub CLI, please run:  gh auth login",
        ] {
            assert!(!says_there_is_none(other), "{other}");
        }
    }

    #[test]
    fn a_failed_look_is_none_only_when_the_github_cli_says_so() {
        // There is none, even where its words mention signing in to another host.
        assert_eq!(
            after_failure(Some(1), "no pull requests found for branch \"fix\""),
            PullRequestLook::None
        );
        assert_eq!(
            after_failure(
                Some(1),
                "none of the git remotes configured for this repository point to a known GitHub host. \
                 To tell gh about a new GitHub host, please use `gh auth login`"
            ),
            PullRequestLook::None
        );
        // Nobody is signed in.
        assert_eq!(after_failure(Some(4), ""), PullRequestLook::SignedOut);
        assert_eq!(
            after_failure(Some(1), "To get started with GitHub CLI, please run:  gh auth login"),
            PullRequestLook::SignedOut
        );
        // Rate limit exceeded.
        assert_eq!(
            after_failure(Some(1), "HTTP 403: API rate limit exceeded for user ID 123."),
            PullRequestLook::RateLimited
        );
        assert_eq!(after_failure(Some(1), "HTTP 429: Too Many Requests"), PullRequestLook::RateLimited);
        // Anything else: it could not tell this time.
        for said in ["error connecting to api.github.com", "HTTP 502: Bad Gateway", ""] {
            assert_eq!(after_failure(Some(1), said), PullRequestLook::Unknown, "{said}");
        }
        assert_eq!(after_failure(None, ""), PullRequestLook::Unknown);
    }

    #[test]
    fn a_github_cli_that_cannot_be_started_is_missing() {
        let dir = repo("no-gh");
        let nowhere = dir.join("there-is-no-gh-here");
        let limit = std::time::Duration::from_secs(5);
        assert_eq!(look_with(nowhere.as_os_str(), &dir, limit, None), PullRequestLook::Missing);
        // A folder that is gone is not looked in at all.
        assert_eq!(look_with(nowhere.as_os_str(), &dir.join("gone"), limit, None), PullRequestLook::None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_deleted_threads_refs_go_and_nothing_else() {
        let dir = repo("drop-thread-refs");
        let refs = |dir: &Path| -> Vec<String> {
            let listed = git(dir, ["for-each-ref", "--format=%(refname)"]).unwrap();
            let mut names: Vec<String> = listed.lines().map(str::to_string).collect();
            names.sort();
            names
        };
        snapshot(&dir, "one", "refs/octet/checkpoints/t1/c1").unwrap();
        snapshot(&dir, "undo", "refs/octet/checkpoints/t1/undo").unwrap();
        // Another thread whose id starts the same, and the person's own.
        snapshot(&dir, "other", "refs/octet/checkpoints/t10/c1").unwrap();
        git(&dir, ["branch", "octet/t1-work"]).unwrap();
        git(&dir, ["tag", "t1"]).unwrap();
        let before = refs(&dir);
        drop_thread_refs(&dir, "t1").unwrap();
        let after = refs(&dir);
        let gone: Vec<&String> = before.iter().filter(|name| !after.contains(name)).collect();
        assert_eq!(gone, ["refs/octet/checkpoints/t1/c1", "refs/octet/checkpoints/t1/undo"]);
        assert!(after.contains(&"refs/octet/checkpoints/t10/c1".to_string()));
        assert!(
            after.contains(&"refs/heads/octet/t1-work".to_string())
                && after.contains(&"refs/tags/t1".to_string())
        );
        // Again: nothing to do. A name that is not plain, a folder that is
        // gone or not a repository: nothing either.
        drop_thread_refs(&dir, "t1").unwrap();
        drop_thread_refs(&dir, "").unwrap();
        drop_thread_refs(&dir, "../t10").unwrap();
        drop_thread_refs(&dir.join("gone"), "t10").unwrap();
        assert_eq!(refs(&dir), after);
        let plain = std::env::temp_dir().join(format!("octet-ws-not-a-repo-{}", std::process::id()));
        std::fs::create_dir_all(&plain).unwrap();
        drop_thread_refs(&plain, "t10").unwrap();
        let _ = std::fs::remove_dir_all(&plain);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn branch_names_are_short_and_safe() {
        assert_eq!(branch_name("Fix the login bug, please!", "ab12"), "octet/fix-the-login-bug-please-ab12");
        assert_eq!(branch_name("???", "ab12"), "octet/thread-ab12");
        assert!(branch_name(&"word ".repeat(30), "x").len() < 60);
    }

    #[test]
    fn a_checkpoint_brings_files_back_without_touching_the_branch() {
        let dir = repo("checkpoint");
        let start = snapshot(&dir, "start", "refs/octet/checkpoints/t/1").unwrap();
        let before = head(&dir).unwrap();

        std::fs::write(dir.join("a.txt"), "changed\n").unwrap();
        std::fs::create_dir_all(dir.join("new/deep")).unwrap();
        std::fs::write(dir.join("new/deep/b.txt"), "new\n").unwrap();
        std::fs::create_dir_all(dir.join("ignored")).unwrap();
        std::fs::write(dir.join("ignored/c.txt"), "keep me\n").unwrap();

        let (changes, patch) = diff(&dir, &start, "refs/octet/checkpoints/t/review").unwrap();
        assert_eq!(
            changes,
            [
                Change { status: "modified", path: "a.txt".into() },
                Change { status: "added", path: "new/deep/b.txt".into() }
            ]
        );
        assert!(patch.contains("+changed"), "{patch}");

        let now = snapshot(&dir, "now", "refs/octet/checkpoints/t/2").unwrap();
        restore(&dir, &start, &now).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap().replace("\r\n", "\n"), "one\n");
        assert!(!dir.join("new").exists(), "new files and their folders must go");
        assert!(dir.join("ignored/c.txt").exists(), "ignored files are not Octet's to remove");
        assert_eq!(head(&dir).unwrap(), before, "the branch must not move");
        assert!(
            !has_changes(&dir).unwrap(),
            "the folder should look untouched: {}",
            git(&dir, ["status", "--porcelain"]).unwrap()
        );

        // And forward again.
        restore(&dir, &now, &start).unwrap();
        assert!(dir.join("new/deep/b.txt").exists());
        drop_checkpoints(&dir, "refs/octet/checkpoints/t").unwrap();
        assert!(git(&dir, ["for-each-ref", "refs/octet"]).unwrap().is_empty());
    }

    #[test]
    fn what_changed_between_two_checkpoints_is_only_what_changed_between_them() {
        let dir = repo("between");
        let first = snapshot(&dir, "first", "refs/octet/checkpoints/t/c1").unwrap();
        std::fs::write(dir.join("b.txt"), "bee\n").unwrap();
        let second = snapshot(&dir, "second", "refs/octet/checkpoints/t/c2").unwrap();
        std::fs::write(dir.join("a.txt"), "changed\n").unwrap();
        let third = snapshot(&dir, "third", "refs/octet/checkpoints/t/c3").unwrap();
        // Nothing changes after the third.
        let fourth = snapshot(&dir, "fourth", "refs/octet/checkpoints/t/c4").unwrap();

        let (changes, patch) = changes_between(&dir, &first, &second).unwrap();
        assert_eq!(changes, [Change { status: "added", path: "b.txt".into() }]);
        assert!(patch.contains("+bee") && !patch.contains("a.txt"), "{patch}");
        let (changes, patch) = changes_between(&dir, &second, &third).unwrap();
        assert_eq!(changes, [Change { status: "modified", path: "a.txt".into() }]);
        assert!(patch.contains("+changed") && !patch.contains("b.txt"), "{patch}");
        let (changes, patch) = changes_between(&dir, &third, &fourth).unwrap();
        assert!(changes.is_empty() && patch.is_empty(), "{patch}");
        // Over more than one step, all of it.
        assert_eq!(changes_between(&dir, &first, &third).unwrap().0.len(), 2);

        // The same files are the same tree; a commit that is gone is left out.
        let gone = "0123456789012345678901234567890123456789".to_string();
        let found =
            trees(&dir, &[first.clone(), second.clone(), third.clone(), fourth.clone(), gone.clone()])
                .unwrap();
        assert_eq!(found.len(), 4, "{found:?}");
        assert_ne!(found[&first], found[&second]);
        assert_ne!(found[&second], found[&third]);
        assert_eq!(found[&third], found[&fourth]);
        assert!(!found.contains_key(&gone));
        assert!(trees(&dir, &[]).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_isolated_copy_has_its_own_branch_and_can_be_merged_back() {
        let dir = repo("worktree");
        let copy = dir.with_file_name(format!("{}-copy", dir.file_name().unwrap().to_string_lossy()));
        let _ = std::fs::remove_dir_all(&copy);
        let tree = create_worktree(&dir, &copy, "octet/test-1", None).unwrap();
        assert_eq!(current_branch(&copy).unwrap(), "octet/test-1");
        assert_eq!(tree.base, head(&dir).unwrap());

        std::fs::write(copy.join("a.txt"), "from the copy\n").unwrap();
        assert!(
            std::fs::read_to_string(dir.join("a.txt")).unwrap().starts_with("one"),
            "the original changed"
        );
        commit_all(&copy, "change in copy").unwrap();
        assert!(commit_all(&copy, "again").unwrap_err().to_string().contains("nothing to commit"));
        assert!(push(&copy).unwrap_err().to_string().contains("no remote"));

        merge_into(&dir, "octet/test-1").unwrap();
        assert!(std::fs::read_to_string(dir.join("a.txt")).unwrap().starts_with("from the copy"));

        remove_worktree(&dir, &copy, false).unwrap();
        assert!(!copy.exists());
        assert!(
            git(&dir, ["branch", "--list", "octet/test-1"]).unwrap().contains("octet/test-1"),
            "the branch must stay"
        );
    }

    #[test]
    fn a_removed_copy_comes_back_from_its_branch() {
        let dir = repo("restore");
        let copy = dir.with_file_name(format!("{}-copy", dir.file_name().unwrap().to_string_lossy()));
        let _ = std::fs::remove_dir_all(&copy);
        create_worktree(&dir, &copy, "octet/test-3", None).unwrap();
        std::fs::write(copy.join("b.txt"), "kept\n").unwrap();
        commit_all(&copy, "work in the copy").unwrap();

        // Put away properly, then brought back.
        remove_worktree(&dir, &copy, false).unwrap();
        assert!(!copy.exists());
        restore_worktree(&dir, &copy, "octet/test-3").unwrap();
        assert_eq!(current_branch(&copy).unwrap(), "octet/test-3");
        assert_eq!(std::fs::read_to_string(copy.join("b.txt")).unwrap().replace("\r\n", "\n"), "kept\n");

        // Deleted by hand, behind git's back.
        std::fs::remove_dir_all(&copy).unwrap();
        restore_worktree(&dir, &copy, "octet/test-3").unwrap();
        assert!(copy.join("b.txt").exists());
        assert!(!dir.join("b.txt").exists(), "the project folder must not change");
        remove_worktree(&dir, &copy, true).unwrap();
    }

    #[test]
    fn a_copy_made_from_a_snapshot_holds_the_files_as_they_were() {
        let dir = repo("fork");
        let copy = dir.with_file_name(format!("{}-copy", dir.file_name().unwrap().to_string_lossy()));
        let _ = std::fs::remove_dir_all(&copy);
        std::fs::write(dir.join("gone.txt"), "committed\n").unwrap();
        commit_all(&dir, "second").unwrap();
        let tip = head(&dir).unwrap();

        // Work that is not committed: a change, a new file and a deletion.
        std::fs::write(dir.join("a.txt"), "changed\n").unwrap();
        std::fs::create_dir_all(dir.join("new")).unwrap();
        std::fs::write(dir.join("new/b.txt"), "new\n").unwrap();
        std::fs::remove_file(dir.join("gone.txt")).unwrap();
        let then = snapshot(&dir, "then", "refs/octet/checkpoints/f/c1").unwrap();
        assert_eq!(parent_of(&dir, &then).as_deref(), Some(tip.as_str()));
        assert!(commit_exists(&dir, &then) && !commit_exists(&dir, &"0".repeat(40)));

        // The folder moves on; the copy is of how it was.
        std::fs::write(dir.join("a.txt"), "changed again\n").unwrap();
        std::fs::write(dir.join("later.txt"), "later\n").unwrap();
        let before = git(&dir, ["status", "--porcelain"]).unwrap();

        let tree = worktree_from_snapshot(&dir, &copy, "octet/fork-1", &then).unwrap().unwrap();
        assert_eq!(tree.base, tip);
        assert_eq!(head(&copy).unwrap(), tip, "the copy's branch starts where the branch stood");
        assert_eq!(current_branch(&copy).unwrap(), "octet/fork-1");
        let read = |file: &str| std::fs::read_to_string(copy.join(file)).unwrap().replace("\r\n", "\n");
        assert_eq!(read("a.txt"), "changed\n");
        assert_eq!(read("new/b.txt"), "new\n");
        assert!(!copy.join("gone.txt").exists() && !copy.join("later.txt").exists());
        let mut status: Vec<String> = git(&copy, ["status", "--porcelain"])
            .unwrap()
            .lines()
            .map(|line| line.trim().to_string())
            .collect();
        status.sort();
        assert_eq!(status, ["?? new/", "D gone.txt", "M a.txt"], "the work is carried over uncommitted");

        // Nothing changed where the snapshot came from.
        assert_eq!(git(&dir, ["status", "--porcelain"]).unwrap(), before);
        assert_eq!(head(&dir).unwrap(), tip);
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "changed again\n");
        remove_worktree(&dir, &copy, true).unwrap();
    }

    #[test]
    fn a_snapshot_of_a_repository_without_commits_cannot_become_a_copy() {
        let dir = std::env::temp_dir().join(format!("octet-ws-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, ["init", "--quiet", "--initial-branch=main"]).unwrap();
        std::fs::write(dir.join("a.txt"), "one\n").unwrap();
        let only = snapshot(&dir, "first", "refs/octet/checkpoints/e/c1").unwrap();
        assert_eq!(parent_of(&dir, &only), None);
        let copy = dir.with_file_name(format!("{}-copy", dir.file_name().unwrap().to_string_lossy()));
        assert!(worktree_from_snapshot(&dir, &copy, "octet/fork-2", &only).unwrap().is_none());
        assert!(!copy.exists(), "nothing may be made");
    }

    #[test]
    fn a_folder_is_found_inside_its_repository() {
        let dir = repo("locate");
        std::fs::create_dir_all(dir.join("apps/web")).unwrap();
        let same =
            |a: &Path, b: &Path| std::fs::canonicalize(a).unwrap() == std::fs::canonicalize(b).unwrap();
        let (top, below) = locate(&dir).unwrap();
        assert!(same(&top, &dir), "{}", top.display());
        assert_eq!(below, PathBuf::new());
        let (top, below) = locate(&dir.join("apps/web")).unwrap();
        assert!(same(&top, &dir), "{}", top.display());
        assert_eq!(below, Path::new("apps").join("web"));
    }

    #[test]
    fn a_merge_that_would_conflict_changes_nothing() {
        let dir = repo("conflict");
        let copy = dir.with_file_name(format!("{}-copy", dir.file_name().unwrap().to_string_lossy()));
        let _ = std::fs::remove_dir_all(&copy);
        create_worktree(&dir, &copy, "octet/test-2", None).unwrap();
        std::fs::write(copy.join("a.txt"), "theirs\n").unwrap();
        commit_all(&copy, "theirs").unwrap();
        std::fs::write(dir.join("a.txt"), "ours\n").unwrap();
        assert!(merge_into(&dir, "octet/test-2").unwrap_err().to_string().contains("not committed"));
        commit_all(&dir, "ours").unwrap();
        assert!(merge_into(&dir, "octet/test-2").unwrap_err().to_string().contains("could not be combined"));
        assert!(!has_changes(&dir).unwrap(), "a failed merge must be undone");
        remove_worktree(&dir, &copy, true).unwrap();
    }

    #[test]
    fn folders_outside_git_are_recognised() {
        let dir = std::env::temp_dir().join(format!("octet-ws-plain-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // The temp folder itself is not expected to be inside a repository.
        if repo_root(&dir).is_none() {
            assert!(snapshot(&dir, "x", "refs/octet/checkpoints/x").is_err());
        }
    }

    #[test]
    fn read_capped_never_splits_multibyte_utf8() {
        for sample in ["é", "你好", "🚀"] {
            let full = sample.repeat(10);
            for limit in 1..=12u64 {
                let text = read_capped(std::io::Cursor::new(full.as_bytes()), limit);
                assert!(!text.contains('\u{FFFD}'), "sample={sample:?} limit={limit} text={text:?}");
            }
        }
    }
}
