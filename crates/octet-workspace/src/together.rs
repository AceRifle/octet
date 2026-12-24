//! A project's threads seen together: what each thread's branch has that
//! the project's branch has not (and the other way round), whether merging
//! it now would clash, bringing the project's work into a thread's copy, a
//! combining left open there, and what the project's branch has to push.
//!
//! **Git that Octet runs by itself never asks.** Everything here but the
//! push the person asked for (see [`push`](crate::push)) runs with the five
//! variables of [`NO_PROMPT`], as Cloudroom's background git does
//! (`gui/plugins/environment-git-worktree/host/base-refresh.ts`): no
//! terminal prompt, no askpass program, no credential manager window.
//!
//! Whether two branches would clash is found without touching any folder:
//! `git merge-tree --write-tree` (git 2.38 or newer), which writes only
//! objects into the repository. An older git cannot say, and [`clashes`]
//! answers `None`.

use std::path::Path;
use std::process::Command;

use anyhow::{bail, Result};

use crate::{git_command, run};

/// The environment every git child of the looks and fetches gets, so that
/// none of them can ever wait for a person.
pub const NO_PROMPT: [(&str, &str); 5] = [
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_ASKPASS", "false"),
    ("SSH_ASKPASS", "false"),
    ("SSH_ASKPASS_REQUIRE", "never"),
    ("GCM_INTERACTIVE", "never"),
];

/// A git command in `dir` that can never ask anything.
pub fn quiet_command(dir: &Path) -> Command {
    let mut command = git_command(dir);
    #[cfg(target_os = "macos")]
    command.args(["-c", "credential.helper="]);
    for (name, value) in NO_PROMPT {
        command.env(name, value);
    }
    command
}

fn quiet<I, S>(dir: &Path, args: I) -> Result<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    let mut command = quiet_command(dir);
    command.args(args);
    run(command)
}

/// The top folder of the repository `dir` is in, if it is in one.
pub fn top(dir: &Path) -> Option<std::path::PathBuf> {
    if !dir.is_dir() {
        return None;
    }
    let top = quiet(dir, ["rev-parse", "--show-toplevel"]).ok()?;
    let top = top.trim();
    (!top.is_empty()).then(|| std::path::PathBuf::from(top))
}

/// Whether the folder `dir` has anything not committed, new files included.
pub fn has_changes(dir: &Path) -> Result<bool> {
    Ok(!quiet(dir, ["status", "--porcelain"])?.trim().is_empty())
}

/// The branch the folder `dir` is on. `None` outside git, on a detached
/// head, and for a folder that is gone.
pub fn branch_of(dir: &Path) -> Option<String> {
    if !dir.is_dir() {
        return None;
    }
    let branch = quiet(dir, ["symbolic-ref", "--quiet", "--short", "HEAD"]).ok()?;
    let branch = branch.trim();
    (!branch.is_empty()).then(|| branch.to_string())
}

/// How many tracked files in the repository `dir` is in have changes that
/// are not committed (new files git does not know are not counted).
pub fn tracked_changes(dir: &Path) -> Result<u32> {
    let said = quiet(dir, ["status", "--porcelain", "--untracked-files=no", "-z"])?;
    let mut count = 0;
    let mut fields = said.split('\0').filter(|field| !field.is_empty());
    while let Some(entry) = fields.next() {
        count += 1;
        // A rename or copy carries the old name as a field of its own.
        if matches!(entry.as_bytes().first(), Some(b'R' | b'C')) {
            fields.next();
        }
    }
    Ok(count)
}

/// What the branch `branch` of the repository `dir` is in follows on a
/// remote: how many commits it has that its remote branch has not (`None`
/// when it follows none), and the remote's name (the one it follows; else
/// `origin` when there is one, else the first remote; `None` without any).
pub fn upstream(dir: &Path, branch: &str) -> (Option<u32>, Option<String>) {
    let remotes: Vec<String> = quiet(dir, ["remote"])
        .map(|said| said.lines().map(str::trim).filter(|line| !line.is_empty()).map(str::to_string).collect())
        .unwrap_or_default();
    let follows = quiet(dir, ["config", "--get", &format!("branch.{branch}.remote")])
        .ok()
        .map(|said| said.trim().to_string())
        .filter(|remote| !remote.is_empty() && remote != ".");
    let remote = follows
        .clone()
        .or_else(|| remotes.iter().find(|remote| *remote == "origin").cloned())
        .or_else(|| remotes.first().cloned());
    let ahead = follows.and_then(|_| {
        let range = format!("{branch}@{{upstream}}..{branch}");
        quiet(dir, ["rev-list", "--count", &range]).ok()?.trim().parse::<u32>().ok()
    });
    (ahead, remote)
}

/// How many commits `branch` has that `base` has not, and how many `base`
/// has that `branch` has not (both names of the repository `dir` is in).
pub fn ahead_behind(dir: &Path, base: &str, branch: &str) -> Result<(u32, u32)> {
    let range = format!("{base}...{branch}");
    let said = quiet(dir, ["rev-list", "--left-right", "--count", &range, "--"])?;
    let mut numbers = said.split_whitespace().map(|number| number.parse::<u32>().unwrap_or(0));
    let behind = numbers.next().unwrap_or(0);
    let ahead = numbers.next().unwrap_or(0);
    Ok((ahead, behind))
}

/// The files that would clash if `branch` were merged into `into` now, as
/// both are committed: `Some(vec![])` when none would, `None` when this git
/// cannot say (older than 2.38, or it failed). Nothing but objects in the
/// repository is written; no folder is touched.
pub fn clashes(dir: &Path, into: &str, branch: &str) -> Option<Vec<String>> {
    let mut command = quiet_command(dir);
    command.args(["merge-tree", "--write-tree", "--name-only", "--no-messages", "-z", into, branch]);
    let output = command.output().ok()?;
    // Its documented exit codes: 0 combines cleanly, 1 has clashes; any
    // other (129 for an option it does not know) is a failure.
    let clean = match output.status.code() {
        Some(0) => true,
        Some(1) => false,
        _ => return None,
    };
    let said = String::from_utf8_lossy(&output.stdout);
    Some(if clean { Vec::new() } else { clashed_names(&said) })
}

/// The files in what `merge-tree --write-tree --name-only -z` printed for a
/// merge that clashes: the tree's id first, then each file once, ending at
/// an empty field (the messages, when there are any, follow it).
fn clashed_names(said: &str) -> Vec<String> {
    let mut names = Vec::new();
    for name in said.split('\0').skip(1) {
        if name.is_empty() {
            break;
        }
        if !names.iter().any(|known| known == name) {
            names.push(name.to_string());
        }
    }
    names
}

/// What is open in a folder: something git began combining and that waits
/// for the person (or the AI) to finish it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Combining {
    Merge,
    CherryPick,
    Revert,
    Rebase,
}

/// What is being combined in the folder `dir`, if anything (Cloudroom's
/// detection, `gui/packages/host-workspace/src/git.ts`).
pub fn combining_kind(dir: &Path) -> Option<Combining> {
    if !dir.is_dir() {
        return None;
    }
    let has = |name: &str| quiet(dir, ["rev-parse", "-q", "--verify", name]).is_ok_and(|sha| !sha.is_empty());
    if has("MERGE_HEAD") {
        return Some(Combining::Merge);
    }
    if has("CHERRY_PICK_HEAD") {
        return Some(Combining::CherryPick);
    }
    if has("REVERT_HEAD") {
        return Some(Combining::Revert);
    }
    let rebasing = ["rebase-merge", "rebase-apply"].iter().any(|name| {
        quiet(dir, ["rev-parse", "--path-format=absolute", "--git-path", name])
            .is_ok_and(|path| Path::new(path.trim()).is_dir())
    });
    rebasing.then_some(Combining::Rebase)
}

/// The commit a merge left open in `dir` brings in (`MERGE_HEAD`).
pub fn merge_head(dir: &Path) -> Option<String> {
    quiet(dir, ["rev-parse", "-q", "--verify", "MERGE_HEAD"]).ok().filter(|sha| !sha.is_empty())
}

/// The files of a combining left open in `dir` that still have both
/// versions in them: `None` when nothing is being combined there. A file git
/// still lists as clashing counts while it holds git's marks (`<<<<<<<` and
/// `>>>>>>>` at the start of a line) or is not text; one written over by
/// hand (or deleted) is finished, and the next commit takes it as it is.
pub fn combining(dir: &Path) -> Result<Option<Vec<String>>> {
    let Some(root) = top(dir) else { return Ok(None) };
    if combining_kind(&root).is_none() {
        return Ok(None);
    }
    let listed = quiet(&root, ["diff", "--name-only", "--diff-filter=U", "-z"])?;
    let mut files = Vec::new();
    for name in listed.split('\0').filter(|name| !name.is_empty()) {
        if !files.iter().any(|known| known == name) && both_versions(&root.join(name)) {
            files.push(name.to_string());
        }
    }
    Ok(Some(files))
}

/// Whether the file still has both versions in it, as git left them.
fn both_versions(file: &Path) -> bool {
    let Ok(bytes) = std::fs::read(file) else { return false };
    // Not text: git cannot mark it, so it is finished only by staging it.
    if bytes.iter().take(8000).any(|byte| *byte == 0) {
        return true;
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut began = false;
    for line in text.lines() {
        if line.starts_with("<<<<<<<") {
            began = true;
        } else if began && line.starts_with(">>>>>>>") {
            return true;
        }
    }
    false
}

/// What bringing a branch into a copy came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Brought {
    /// It combined: this many commits came in.
    Commits(u32),
    /// The copy has every commit of the branch already.
    Already,
    /// These files were changed on both sides. Left open in the copy when
    /// that was asked for, else undone.
    Clash(Vec<String>),
}

/// Bring `branch` into the copy `dir` (`git merge --no-edit`). When files
/// clash the combining is undone (`git merge --abort`), unless `leave_open`.
pub fn bring_in(dir: &Path, branch: &str, leave_open: bool) -> Result<Brought> {
    let range = format!("HEAD..{branch}");
    let missing = quiet(dir, ["rev-list", "--count", &range, "--"])?.trim().parse::<u32>().unwrap_or(0);
    if missing == 0 {
        return Ok(Brought::Already);
    }
    let mut command = quiet_command(dir);
    command.args(["merge", "--no-edit", branch]);
    let Err(err) = run(command) else { return Ok(Brought::Commits(missing)) };
    let clashed: Vec<String> = quiet(dir, ["diff", "--name-only", "--diff-filter=U", "-z"])
        .unwrap_or_default()
        .split('\0')
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect();
    if clashed.is_empty() {
        // It stopped for another reason: nothing is left half-done.
        if merge_head(dir).is_some() {
            let _ = quiet(dir, ["merge", "--abort"]);
        }
        if err.to_string().contains("tell me who you are") {
            bail!("git does not know your name yet. Set it once with:\n  git config --global user.name \"Your Name\"\n  git config --global user.email you@example.com");
        }
        return Err(err);
    }
    if !leave_open {
        quiet(dir, ["merge", "--abort"])?;
    }
    let mut files = Vec::new();
    for name in clashed {
        if !files.contains(&name) {
            files.push(name);
        }
    }
    Ok(Brought::Clash(files))
}

/// Undo what is being combined in `dir`, putting the folder back as it was
/// before. False when nothing was being combined.
pub fn undo_combining(dir: &Path) -> Result<bool> {
    let Some(root) = top(dir) else { return Ok(false) };
    let what = match combining_kind(&root) {
        Some(Combining::Merge) => "merge",
        Some(Combining::CherryPick) => "cherry-pick",
        Some(Combining::Revert) => "revert",
        Some(Combining::Rebase) => "rebase",
        None => return Ok(false),
    };
    quiet(&root, [what, "--abort"])?;
    Ok(true)
}

/// Whether the commit `commit` is part of `branch` (or is its tip).
pub fn is_part_of(dir: &Path, commit: &str, branch: &str) -> bool {
    quiet(dir, ["merge-base", "--is-ancestor", commit, branch]).is_ok()
}

/// The commit a name stands for in the repository `dir` is in.
pub fn commit_of(dir: &Path, name: &str) -> Option<String> {
    quiet(dir, ["rev-parse", "-q", "--verify", &format!("{name}^{{commit}}")])
        .ok()
        .filter(|sha| !sha.is_empty())
}

/// How many commits of `branch` a push to `remote` would send: those it
/// has that the branch it follows has not, or, when it follows none, those
/// no branch of `remote` has.
pub fn to_send(dir: &Path, branch: &str, remote: &str) -> u32 {
    let count = |args: &[&str]| quiet(dir, args).ok().and_then(|said| said.trim().parse::<u32>().ok());
    if let (Some(ahead), _) = upstream(dir, branch) {
        return ahead;
    }
    count(&["rev-list", "--count", branch, "--not", &format!("--remotes={remote}"), "--"]).unwrap_or(0)
}

/// The remote `branch` follows (`None`: it follows none, or a branch of
/// this repository itself).
pub fn follows(dir: &Path, branch: &str) -> Option<String> {
    quiet(dir, ["config", "--get", &format!("branch.{branch}.remote")])
        .ok()
        .map(|said| said.trim().to_string())
        .filter(|remote| !remote.is_empty() && remote != ".")
}

/// How many commits the branch `branch` follows on its remote has that
/// `branch` has not, as last fetched. `None` when it follows none.
pub fn to_pull(dir: &Path, branch: &str) -> Option<u32> {
    follows(dir, branch)?;
    let range = format!("{branch}..{branch}@{{upstream}}");
    quiet(dir, ["rev-list", "--count", &range, "--"]).ok()?.trim().parse::<u32>().ok()
}

/// What bringing in the remote's work refused.
pub const PULL_UNCOMMITTED: &str =
    "This folder has changes that are not committed. Commit them first, then bring in the new work.";
pub const PULL_BOTH: &str =
    "This folder and GitHub both have new work. Push or merge yours first, or combine them yourself.";
pub const PULL_NO_UPSTREAM: &str =
    "This folder's branch follows no branch on a remote, so there is nothing to bring in.";

/// Bring the work of the branch `branch` follows into it, as last fetched:
/// `git merge --ff-only`, only when the folder has no changes not committed
/// and `branch` has no work of its own the remote has not. How many
/// commits came in (0: there was nothing new).
pub fn pull_ff(dir: &Path, branch: &str) -> Result<u32> {
    if follows(dir, branch).is_none() {
        bail!(PULL_NO_UPSTREAM);
    }
    if tracked_changes(dir)? > 0 {
        bail!(PULL_UNCOMMITTED);
    }
    let upstream = format!("{branch}@{{upstream}}");
    let (ahead, behind) = ahead_behind(dir, &upstream, branch)?;
    if behind == 0 {
        return Ok(0);
    }
    if ahead > 0 {
        bail!(PULL_BOTH);
    }
    quiet(dir, ["merge", "--ff-only", "--quiet", &upstream])?;
    Ok(behind)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{commit_all, create_worktree, git, head, remove_worktree};
    use std::path::PathBuf;

    fn repo(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("octet-together-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for args in [
            &["init", "--quiet", "--initial-branch=main"][..],
            &["config", "user.name", "Test"],
            &["config", "user.email", "test@example.com"],
            &["config", "commit.gpgsign", "false"],
            &["config", "core.autocrlf", "false"],
        ] {
            git(&dir, args).unwrap();
        }
        std::fs::write(dir.join("a.txt"), "one\ntwo\nthree\n").unwrap();
        std::fs::write(dir.join("b.txt"), "bee\n").unwrap();
        commit_all(&dir, "first").unwrap();
        dir
    }

    fn copy_of(dir: &Path, branch: &str) -> PathBuf {
        let copy = dir.with_file_name(format!(
            "{}-{}",
            dir.file_name().unwrap().to_string_lossy(),
            branch.replace('/', "-")
        ));
        let _ = std::fs::remove_dir_all(&copy);
        create_worktree(dir, &copy, branch, None).unwrap();
        copy
    }

    #[test]
    fn no_git_of_the_looks_can_ask_anything() {
        let command = quiet_command(Path::new("."));
        let set: Vec<(String, Option<String>)> = command
            .get_envs()
            .map(|(name, value)| {
                (name.to_string_lossy().into_owned(), value.map(|value| value.to_string_lossy().into_owned()))
            })
            .collect();
        for (name, value) in NO_PROMPT {
            assert!(
                set.contains(&(name.to_string(), Some(value.to_string()))),
                "{name} is not {value}: {set:?}"
            );
        }
        assert_eq!(
            NO_PROMPT.map(|(name, _)| name),
            ["GIT_TERMINAL_PROMPT", "GIT_ASKPASS", "SSH_ASKPASS", "SSH_ASKPASS_REQUIRE", "GCM_INTERACTIVE"]
        );
    }

    /// The project's page looks at each thread's copy while the person, or an
    /// AI program, may be running git in it. Found in stage 15: the look's
    /// `git status` wrote the copy's index back, holding `index.lock` for a
    /// moment, and a git command of the person's own in the copy failed
    /// ("Unable to create … index.lock: File exists"). A look takes no lock.
    #[test]
    fn a_look_at_a_threads_copy_never_takes_gits_lock() {
        let dir = repo("no-lock");
        let copy = copy_of(&dir, "octet/look");
        let index = PathBuf::from(
            git(&copy, ["rev-parse", "--path-format=absolute", "--git-path", "index"]).unwrap().trim(),
        );
        let lock = index.with_file_name("index.lock");
        let look = |copy: &Path| {
            (
                has_changes(copy).unwrap(),
                tracked_changes(copy).unwrap(),
                branch_of(copy),
                combining(copy).unwrap(),
                ahead_behind(&dir, "main", "octet/look").unwrap(),
            )
        };
        let nothing = (false, 0, Some("octet/look".to_string()), None, (0, 0));

        // Someone else's git holds the lock: the look still answers, and the
        // lock is left exactly as it was.
        std::fs::write(&lock, "held by the test\n").unwrap();
        assert_eq!(look(&copy), nothing);
        assert_eq!(std::fs::read_to_string(&lock).unwrap(), "held by the test\n", "the lock was touched");
        std::fs::remove_file(&lock).unwrap();

        // A file touched but not changed: git status would bring the index
        // up to date and write it back, under the lock. The look does not.
        let touched = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
        std::fs::File::options().write(true).open(copy.join("a.txt")).unwrap().set_modified(touched).unwrap();
        let before = std::fs::read(&index).unwrap();
        assert_eq!(look(&copy), nothing);
        assert!(std::fs::read(&index).unwrap() == before, "a look wrote the index, so it took git's lock");
        assert!(!lock.exists());

        // The same git status with optional locks on does write it: what the
        // looks would do without the switch.
        let mut status = quiet_command(&copy);
        status.env("GIT_OPTIONAL_LOCKS", "1").args(["status", "--porcelain"]);
        assert_eq!(run(status).unwrap(), "");
        assert!(std::fs::read(&index).unwrap() != before, "this test no longer sees a write of the index");

        remove_worktree(&dir, &copy, true).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_merge_tree_prints_is_read_as_the_files_that_clash() {
        assert_eq!(clashed_names("abc123\0a.txt\0c d.txt\0"), ["a.txt", "c d.txt"]);
        assert_eq!(clashed_names("abc123\0a.txt\0\0Auto-merging a.txt\0"), ["a.txt"]);
        assert_eq!(clashed_names("abc123\0a.txt\0a.txt\0"), ["a.txt"]);
        assert!(clashed_names("abc123\0").is_empty());
    }

    #[test]
    fn branches_are_compared_and_their_clashes_found_without_touching_a_folder() {
        let dir = repo("compare");
        assert_eq!(branch_of(&dir).as_deref(), Some("main"));
        let one = copy_of(&dir, "octet/one");
        let two = copy_of(&dir, "octet/two");
        // One changes the first line, the other a different file; then the
        // project changes the first line too.
        std::fs::write(one.join("a.txt"), "ONE\ntwo\nthree\n").unwrap();
        commit_all(&one, "one").unwrap();
        std::fs::write(two.join("b.txt"), "BEE\n").unwrap();
        commit_all(&two, "two").unwrap();
        assert_eq!(ahead_behind(&dir, "main", "octet/one").unwrap(), (1, 0));
        assert_eq!(clashes(&dir, "main", "octet/one"), Some(Vec::new()));
        std::fs::write(dir.join("a.txt"), "main\ntwo\nthree\n").unwrap();
        commit_all(&dir, "main").unwrap();
        assert_eq!(ahead_behind(&dir, "main", "octet/one").unwrap(), (1, 1));
        let before = git(&dir, ["status", "--porcelain"]).unwrap();
        assert_eq!(clashes(&dir, "main", "octet/one"), Some(vec!["a.txt".to_string()]));
        assert_eq!(clashes(&dir, "main", "octet/two"), Some(Vec::new()));
        assert_eq!(git(&dir, ["status", "--porcelain"]).unwrap(), before, "the folder was touched");
        assert_eq!(tracked_changes(&dir).unwrap(), 0);
        std::fs::write(dir.join("b.txt"), "changed\n").unwrap();
        std::fs::write(dir.join("new.txt"), "untracked\n").unwrap();
        assert_eq!(tracked_changes(&dir).unwrap(), 1, "new files are not counted");

        // Detached: no branch.
        git(&one, ["checkout", "--quiet", "--detach"]).unwrap();
        assert_eq!(branch_of(&one), None);
        assert_eq!(branch_of(&dir.join("gone")), None);
        for copy in [one, two] {
            remove_worktree(&dir, &copy, true).unwrap();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_projects_work_is_brought_into_a_copy_or_left_open_or_undone() {
        let dir = repo("bring");
        let copy = copy_of(&dir, "octet/bring");
        std::fs::write(copy.join("a.txt"), "copy\ntwo\nthree\n").unwrap();
        commit_all(&copy, "copy").unwrap();
        assert_eq!(bring_in(&copy, "main", false).unwrap(), Brought::Already);
        // The project moves on elsewhere: it comes in.
        std::fs::write(dir.join("b.txt"), "later\n").unwrap();
        commit_all(&dir, "later").unwrap();
        assert_eq!(bring_in(&copy, "main", false).unwrap(), Brought::Commits(1));
        assert_eq!(std::fs::read_to_string(copy.join("b.txt")).unwrap(), "later\n");
        assert_eq!(ahead_behind(&dir, "main", "octet/bring").unwrap().1, 0);

        // Both change the same line: undone, the copy as it was.
        std::fs::write(dir.join("a.txt"), "main\ntwo\nthree\n").unwrap();
        commit_all(&dir, "main again").unwrap();
        let before = head(&copy).unwrap();
        assert_eq!(bring_in(&copy, "main", false).unwrap(), Brought::Clash(vec!["a.txt".into()]));
        assert_eq!(git(&copy, ["status", "--porcelain"]).unwrap(), "");
        assert_eq!(head(&copy).unwrap(), before);
        assert_eq!(combining(&copy).unwrap(), None);
        assert!(!undo_combining(&copy).unwrap());

        // Left open: the file is listed until it no longer has both versions.
        assert_eq!(bring_in(&copy, "main", true).unwrap(), Brought::Clash(vec!["a.txt".into()]));
        assert_eq!(combining_kind(&copy), Some(Combining::Merge));
        assert_eq!(combining(&copy).unwrap(), Some(vec!["a.txt".to_string()]));
        assert!(merge_head(&copy).is_some());
        assert!(undo_combining(&copy).unwrap());
        assert_eq!(combining(&copy).unwrap(), None);
        assert_eq!(git(&copy, ["status", "--porcelain"]).unwrap(), "");
        assert_eq!(head(&copy).unwrap(), before);

        // Open again, written over by hand, committed: it is concluded.
        bring_in(&copy, "main", true).unwrap();
        let merging = merge_head(&copy).unwrap();
        std::fs::write(copy.join("a.txt"), "both\ntwo\nthree\n").unwrap();
        assert_eq!(combining(&copy).unwrap(), Some(Vec::new()));
        commit_all(&copy, "Combined").unwrap();
        assert_eq!(combining(&copy).unwrap(), None);
        assert!(is_part_of(&copy, &merging, "HEAD"));
        assert_eq!(ahead_behind(&dir, "main", "octet/bring").unwrap().1, 0);
        assert_eq!(clashes(&dir, "main", "octet/bring"), Some(Vec::new()));
        assert_eq!(commit_of(&dir, "main"), head(&dir));
        remove_worktree(&dir, &copy, true).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_a_branch_has_to_push_is_counted_against_its_remote() {
        let dir = repo("push");
        let remote = dir.with_file_name(format!("{}-remote", dir.file_name().unwrap().to_string_lossy()));
        let _ = std::fs::remove_dir_all(&remote);
        std::fs::create_dir_all(&remote).unwrap();
        git(&remote, ["init", "--quiet", "--bare"]).unwrap();
        assert_eq!(upstream(&dir, "main"), (None, None));
        git(&dir, ["remote", "add", "origin", &remote.to_string_lossy()]).unwrap();
        assert_eq!(upstream(&dir, "main"), (None, Some("origin".to_string())));
        assert_eq!(to_send(&dir, "main", "origin"), 1);
        crate::push(&dir).unwrap();
        assert_eq!(upstream(&dir, "main"), (Some(0), Some("origin".to_string())));
        std::fs::write(dir.join("b.txt"), "more\n").unwrap();
        commit_all(&dir, "more").unwrap();
        assert_eq!(upstream(&dir, "main").0, Some(1));
        assert_eq!(to_send(&dir, "main", "origin"), 1);
        let _ = std::fs::remove_dir_all(&remote);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_the_remote_got_meanwhile_is_counted_and_brought_in_only_forward() {
        let dir = repo("pull");
        let remote = dir.with_file_name(format!("{}-remote", dir.file_name().unwrap().to_string_lossy()));
        let other = dir.with_file_name(format!("{}-other", dir.file_name().unwrap().to_string_lossy()));
        for folder in [&remote, &other] {
            let _ = std::fs::remove_dir_all(folder);
        }
        std::fs::create_dir_all(&remote).unwrap();
        git(&remote, ["init", "--quiet", "--bare", "--initial-branch=main"]).unwrap();
        assert_eq!(to_pull(&dir, "main"), None, "it follows nothing yet");
        assert_eq!(pull_ff(&dir, "main").unwrap_err().to_string(), PULL_NO_UPSTREAM);
        git(&dir, ["remote", "add", "origin", &remote.to_string_lossy()]).unwrap();
        crate::push(&dir).unwrap();
        assert_eq!(to_pull(&dir, "main"), Some(0));
        // Somebody else pushes two commits.
        git(
            other.parent().unwrap(),
            ["clone", "--quiet", &remote.to_string_lossy(), &other.to_string_lossy()],
        )
        .unwrap();
        for (name, value) in
            [("user.name", "Other"), ("user.email", "o@example.com"), ("commit.gpgsign", "false")]
        {
            git(&other, ["config", name, value]).unwrap();
        }
        for n in 1..=2 {
            std::fs::write(other.join("b.txt"), format!("other {n}\n")).unwrap();
            commit_all(&other, &format!("other {n}")).unwrap();
        }
        git(&other, ["push", "--quiet", "origin", "main"]).unwrap();
        assert_eq!(to_pull(&dir, "main"), Some(0), "not fetched yet");
        crate::github::fetch(&dir, "origin", None, std::time::Duration::from_secs(10)).unwrap();
        assert_eq!(to_pull(&dir, "main"), Some(2));
        // Changes not committed: refused, nothing touched.
        std::fs::write(dir.join("a.txt"), "mine\n").unwrap();
        assert_eq!(pull_ff(&dir, "main").unwrap_err().to_string(), PULL_UNCOMMITTED);
        git(&dir, ["checkout", "--quiet", "--", "a.txt"]).unwrap();
        assert_eq!(pull_ff(&dir, "main").unwrap(), 2);
        assert_eq!(std::fs::read_to_string(dir.join("b.txt")).unwrap(), "other 2\n");
        assert_eq!(to_pull(&dir, "main"), Some(0));
        assert_eq!(pull_ff(&dir, "main").unwrap(), 0, "nothing new");
        // Both sides have new work: refused.
        std::fs::write(other.join("b.txt"), "other 3\n").unwrap();
        commit_all(&other, "other 3").unwrap();
        git(&other, ["push", "--quiet", "origin", "main"]).unwrap();
        std::fs::write(dir.join("a.txt"), "mine\n").unwrap();
        commit_all(&dir, "mine").unwrap();
        crate::github::fetch(&dir, "origin", None, std::time::Duration::from_secs(10)).unwrap();
        let before = head(&dir);
        assert_eq!(pull_ff(&dir, "main").unwrap_err().to_string(), PULL_BOTH);
        assert_eq!(head(&dir), before);
        // A remote that is not there: the fetch fails in words.
        assert!(crate::github::fetch(&dir, "nowhere", None, std::time::Duration::from_secs(10)).is_err());
        for folder in [&remote, &other, &dir] {
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}
