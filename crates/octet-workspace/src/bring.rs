//! Files to bring into a thread's new copy of a project.
//!
//! A copy holds what git keeps. What git ignores and every copy needs
//! anyway (`.env`, `config/local.json`, even `node_modules`) is listed in
//! `.worktreeinclude` in the project's top folder: one path or pattern per
//! line (`*` and `?` within a name, `**` for any number of folders), `#`
//! starts a remark. What matches and is not tracked by git is copied from
//! the project's folder into the copy, to the same place.
//!
//! Nothing outside the project is read (no `..`, no whole paths, no link is
//! followed, nothing of `.git`), nothing outside the copy is written (not
//! through a link in the copy either), and nothing that is already in the
//! copy is overwritten, so a tracked file never is.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use super::git;

/// The list of files to bring, in the project's top folder.
pub const INCLUDE_FILE: &str = ".worktreeinclude";

/// The most that is brought into one copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub bytes: u64,
    pub files: u64,
}

/// 1 GiB, 50 000 files.
pub const BRING_LIMITS: Limits = Limits { bytes: 1 << 30, files: 50_000 };

/// What was brought.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Brought {
    /// The project has a `.worktreeinclude`.
    pub listed: bool,
    pub files: u64,
    pub bytes: u64,
    /// One plain sentence for each thing that was left out, and why.
    pub left: Vec<String>,
}

/// Bring what `project`'s `.worktreeinclude` names, and git does not
/// track, into `copy` (a copy of the same repository; both are top folders).
pub fn bring_ignored(project: &Path, copy: &Path, limits: Limits) -> Result<Brought> {
    let list_file = project.join(INCLUDE_FILE);
    match std::fs::symlink_metadata(&list_file) {
        Err(_) => return Ok(Brought::default()),
        Ok(meta) if !meta.is_file() => {
            bail!("{INCLUDE_FILE} is not a plain file (a link is not followed), so nothing was brought.")
        }
        Ok(_) => {}
    }
    let list =
        std::fs::read_to_string(&list_file).with_context(|| format!("{INCLUDE_FILE} could not be read"))?;
    let tracked: HashSet<String> = git(project, ["ls-files", "-z", "--cached"])?
        .split('\0')
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect();
    let mut brought = Brought { listed: true, ..Brought::default() };
    let mut taken: HashSet<String> = HashSet::new();
    let mut links = 0usize;
    for line in list.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some(parts) = pattern_parts(line) else {
            brought
                .left
                .push(format!("“{line}” in {INCLUDE_FILE} is not inside the project, so it was not used."));
            continue;
        };
        let mut found = BTreeSet::new();
        expand(project, PathBuf::new(), &parts, &mut found);
        // What the line brings, given what earlier lines brought and the limits.
        let room = Limits {
            bytes: limits.bytes.saturating_sub(brought.bytes),
            files: limits.files.saturating_sub(brought.files),
        };
        let mut files: Vec<(String, u64)> = Vec::new();
        let mut over = false;
        for rel in &found {
            if !collect(project, rel, &room, &mut files, &mut links) {
                over = true;
                break;
            }
        }
        files.retain(|(rel, _)| !tracked.contains(rel) && !taken.contains(rel));
        files.sort();
        files.dedup();
        let bytes: u64 = files.iter().map(|(_, size)| size).sum();
        if over || files.len() as u64 > room.files || bytes > room.bytes {
            brought.left.push(format!(
                "“{line}” was not brought into the copy: with it, more than {} or more than {} files would be \
                 copied.",
                size_words(limits.bytes),
                limits.files
            ));
            continue;
        }
        for (rel, size) in files {
            if copy_one(project, copy, &rel) {
                brought.files += 1;
                brought.bytes += size;
                taken.insert(rel);
            }
        }
    }
    if links > 0 {
        brought.left.push(format!(
            "{links} {} in what {INCLUDE_FILE} names {} left out: links are not followed.",
            if links == 1 { "link" } else { "links" },
            if links == 1 { "was" } else { "were" }
        ));
    }
    Ok(brought)
}

/// `1 GiB`, `200 MiB`, `10 bytes`.
fn size_words(bytes: u64) -> String {
    match bytes {
        _ if bytes >= 1 << 30 && bytes.is_multiple_of(1 << 30) => format!("{} GiB", bytes >> 30),
        _ if bytes >= 1 << 20 => format!("{} MiB", bytes >> 20),
        _ => format!("{bytes} bytes"),
    }
}

/// The names of a line, from the project's top folder down; `None` for a
/// line that would reach outside it (a whole path, `..`, `.git`).
fn pattern_parts(line: &str) -> Option<Vec<String>> {
    let line = line.replace('\\', "/");
    if line.starts_with('/') || Path::new(&line).has_root() || line.contains(':') {
        return None;
    }
    let mut parts = Vec::new();
    for part in line.split('/') {
        match part {
            "" | "." => {}
            ".." => return None,
            _ if part.eq_ignore_ascii_case(".git") => return None,
            _ => parts.push(part.to_string()),
        }
    }
    (!parts.is_empty()).then_some(parts)
}

fn wild(part: &str) -> bool {
    part.contains(['*', '?'])
}

/// Whether `name` fits `pattern` (`*`: any characters, `?`: one).
fn fits(pattern: &str, name: &str) -> bool {
    let (pattern, name): (Vec<char>, Vec<char>) = (pattern.chars().collect(), name.chars().collect());
    let (mut p, mut n) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == name[n]) {
            p += 1;
            n += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some((p, n));
            p += 1;
        } else if let Some((at, matched)) = star {
            p = at + 1;
            n = matched + 1;
            star = Some((at, matched + 1));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

/// Every path inside `root` that `parts` names, below `at`. A link is never
/// gone through, and `.git` is never looked into.
fn expand(root: &Path, at: PathBuf, parts: &[String], found: &mut BTreeSet<PathBuf>) {
    let Some((first, rest)) = parts.split_first() else {
        if !at.as_os_str().is_empty() {
            found.insert(at);
        }
        return;
    };
    let folders_in = |at: &Path| -> Vec<(String, std::fs::Metadata)> {
        let Ok(entries) = std::fs::read_dir(root.join(at)) else { return Vec::new() };
        entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                let meta = std::fs::symlink_metadata(entry.path()).ok()?;
                (!name.eq_ignore_ascii_case(".git")).then_some((name, meta))
            })
            .collect()
    };
    if first == "**" {
        expand(root, at.clone(), rest, found);
        for (name, meta) in folders_in(&at) {
            if meta.is_dir() && !meta.file_type().is_symlink() {
                expand(root, at.join(name), parts, found);
            }
        }
        return;
    }
    if wild(first) {
        for (name, meta) in folders_in(&at) {
            if fits(first, &name) && !meta.file_type().is_symlink() && (rest.is_empty() || meta.is_dir()) {
                expand(root, at.join(name), rest, found);
            }
        }
        return;
    }
    let next = at.join(first);
    let Ok(meta) = std::fs::symlink_metadata(root.join(&next)) else { return };
    if meta.file_type().is_symlink() && !rest.is_empty() {
        return;
    }
    if rest.is_empty() || meta.is_dir() {
        expand(root, next, rest, found);
    }
}

/// The files at `rel` (one file, or all in a folder), with their sizes.
/// Links are counted and left out. `false` once more than `room` was found.
fn collect(
    root: &Path,
    rel: &Path,
    room: &Limits,
    files: &mut Vec<(String, u64)>,
    links: &mut usize,
) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(root.join(rel)) else { return true };
    if meta.file_type().is_symlink() {
        *links += 1;
        return true;
    }
    if meta.is_file() {
        files.push((slashed(rel), meta.len()));
        return files.len() as u64 <= room.files;
    }
    if !meta.is_dir() {
        return true;
    }
    let Ok(entries) = std::fs::read_dir(root.join(rel)) else { return true };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.to_string_lossy().eq_ignore_ascii_case(".git") {
            continue;
        }
        if !collect(root, &rel.join(name), room, files, links) {
            return false;
        }
    }
    let bytes: u64 = files.iter().map(|(_, size)| size).sum();
    bytes <= room.bytes
}

/// `a/b/c`, the way git names files.
fn slashed(rel: &Path) -> String {
    rel.components().map(|part| part.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// Copy one file, unless something is at its place in the copy already or
/// a folder on the way there is a link.
fn copy_one(project: &Path, copy: &Path, rel: &str) -> bool {
    let mut at = copy.to_path_buf();
    let parts: Vec<&str> = rel.split('/').collect();
    for (index, part) in parts.iter().enumerate() {
        at.push(part);
        match std::fs::symlink_metadata(&at) {
            // Already there: never overwritten.
            Ok(_) if index + 1 == parts.len() => return false,
            Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => return false,
            Ok(_) => {}
            Err(_) => break,
        }
    }
    let target = copy.join(rel);
    if let Some(parent) = target.parent() {
        if std::fs::create_dir_all(parent).is_err() {
            return false;
        }
    }
    std::fs::copy(project.join(rel), &target).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{create_worktree, remove_worktree};

    fn repo(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("octet-bring-{name}-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, ["init", "--quiet", "--initial-branch=main"]).unwrap();
        git(&dir, ["config", "user.name", "Test"]).unwrap();
        git(&dir, ["config", "user.email", "test@example.com"]).unwrap();
        git(&dir, ["config", "commit.gpgsign", "false"]).unwrap();
        git(&dir, ["config", "core.autocrlf", "false"]).unwrap();
        std::fs::write(dir.join(".gitignore"), ".env\nconfig/local*.json\nsecrets/\nbig/\ntracked.txt\n")
            .unwrap();
        std::fs::create_dir_all(dir.join("config")).unwrap();
        std::fs::write(dir.join("config/app.json"), "{}").unwrap();
        // Tracked although it is ignored now: never brought, never overwritten.
        std::fs::write(dir.join("tracked.txt"), "committed\n").unwrap();
        git(&dir, ["add", "--all"]).unwrap();
        git(&dir, ["add", "--force", "tracked.txt"]).unwrap();
        git(&dir, ["commit", "--quiet", "-m", "first"]).unwrap();
        dir
    }

    fn copy_of(dir: &Path) -> PathBuf {
        let copy = dir.with_file_name(format!("{}-copy", dir.file_name().unwrap().to_string_lossy()));
        create_worktree(dir, &copy, &format!("octet/{}", octet_core::new_id()), None).unwrap();
        copy
    }

    fn read(file: PathBuf) -> String {
        std::fs::read_to_string(file).unwrap().replace("\r\n", "\n")
    }

    #[test]
    fn what_the_list_names_and_git_ignores_is_brought() {
        let dir = repo("named");
        let copy = copy_of(&dir);
        std::fs::write(dir.join(".env"), "KEY=1\n").unwrap();
        // Without a list nothing happens.
        assert_eq!(bring_ignored(&dir, &copy, BRING_LIMITS).unwrap(), Brought::default());
        assert!(!copy.join(".env").exists());
        std::fs::write(dir.join("config/local.json"), "{\"a\":1}").unwrap();
        std::fs::write(dir.join("config/local-dev.json"), "{\"b\":2}").unwrap();
        std::fs::create_dir_all(dir.join("secrets/deep")).unwrap();
        std::fs::write(dir.join("secrets/deep/key.pem"), "pem").unwrap();
        std::fs::write(dir.join("tracked.txt"), "changed in the folder\n").unwrap();
        std::fs::write(dir.join("config/app.json"), "{\"changed\":true}").unwrap();
        std::fs::write(
            dir.join(INCLUDE_FILE),
            "# what every copy needs\n.env\nconfig/local*.json\nsecrets\ntracked.txt\nconfig/app.json\nnot-there\n\n",
        )
        .unwrap();
        let brought = bring_ignored(&dir, &copy, BRING_LIMITS).unwrap();
        assert!(brought.listed);
        assert_eq!(brought.files, 4, "{brought:?}");
        assert!(brought.left.is_empty(), "{brought:?}");
        assert_eq!(read(copy.join(".env")), "KEY=1\n");
        assert_eq!(read(copy.join("config/local.json")), "{\"a\":1}");
        assert_eq!(read(copy.join("config/local-dev.json")), "{\"b\":2}");
        assert_eq!(read(copy.join("secrets/deep/key.pem")), "pem");
        // Tracked files stay as the commit has them.
        assert_eq!(read(copy.join("tracked.txt")), "committed\n");
        assert_eq!(read(copy.join("config/app.json")), "{}");
        // Brought again (the copy came back): what is there stays.
        std::fs::write(copy.join(".env"), "KEY=mine\n").unwrap();
        let again = bring_ignored(&dir, &copy, BRING_LIMITS).unwrap();
        assert_eq!(again.files, 0, "{again:?}");
        assert_eq!(read(copy.join(".env")), "KEY=mine\n");
        remove_worktree(&dir, &copy, true).unwrap();
    }

    #[test]
    fn nothing_outside_the_project_is_read() {
        let dir = repo("outside");
        let copy = copy_of(&dir);
        let outside = dir.with_file_name(format!("{}-outside", dir.file_name().unwrap().to_string_lossy()));
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("secret.txt"), "not yours").unwrap();
        let whole = outside.join("secret.txt");
        std::fs::write(
            dir.join(INCLUDE_FILE),
            format!(
                "../{}/secret.txt\n{}\n/etc/passwd\nC:/Windows/win.ini\n.git/config\nsecrets/../../x\n",
                outside.file_name().unwrap().to_string_lossy(),
                whole.display()
            ),
        )
        .unwrap();
        let brought = bring_ignored(&dir, &copy, BRING_LIMITS).unwrap();
        assert_eq!(brought.files, 0, "{brought:?}");
        assert_eq!(brought.left.len(), 6, "{brought:?}");
        assert!(brought.left.iter().all(|why| why.contains("not inside the project")), "{brought:?}");
        assert!(!copy.join("secret.txt").exists());
        let _ = std::fs::remove_dir_all(&outside);
        remove_worktree(&dir, &copy, true).unwrap();
    }

    #[cfg(unix)]
    fn link(target: &Path, at: &Path) -> bool {
        std::os::unix::fs::symlink(target, at).is_ok()
    }

    /// Windows lets only some people make links: where it refuses, there is
    /// nothing to test.
    #[cfg(windows)]
    fn link(target: &Path, at: &Path) -> bool {
        if target.is_dir() {
            std::os::windows::fs::symlink_dir(target, at).is_ok()
        } else {
            std::os::windows::fs::symlink_file(target, at).is_ok()
        }
    }

    #[test]
    fn a_link_that_points_outside_is_not_followed() {
        let dir = repo("links");
        let copy = copy_of(&dir);
        let outside = dir.with_file_name(format!("{}-far", dir.file_name().unwrap().to_string_lossy()));
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("secret.txt"), "not yours").unwrap();
        std::fs::create_dir_all(dir.join("secrets")).unwrap();
        if !link(&outside.join("secret.txt"), &dir.join(".env")) || !link(&outside, &dir.join("secrets/far"))
        {
            eprintln!("this system does not let the test make links; nothing to check");
            let _ = std::fs::remove_dir_all(&outside);
            remove_worktree(&dir, &copy, true).unwrap();
            return;
        }
        std::fs::write(dir.join("secrets/near.txt"), "mine").unwrap();
        std::fs::write(dir.join(INCLUDE_FILE), ".env\nsecrets\nsecrets/far/secret.txt\n").unwrap();
        let brought = bring_ignored(&dir, &copy, BRING_LIMITS).unwrap();
        assert_eq!(brought.files, 1, "{brought:?}");
        assert_eq!(read(copy.join("secrets/near.txt")), "mine");
        assert!(!copy.join(".env").exists() && !copy.join("secrets/far").exists());
        assert!(brought.left.iter().any(|why| why.contains("links are not followed")), "{brought:?}");

        // A link in the copy is not written through either.
        let other = dir.with_file_name(format!("{}-other", dir.file_name().unwrap().to_string_lossy()));
        std::fs::create_dir_all(&other).unwrap();
        let _ = std::fs::remove_dir_all(copy.join("secrets"));
        assert!(link(&other, &copy.join("secrets")));
        let brought = bring_ignored(&dir, &copy, BRING_LIMITS).unwrap();
        assert_eq!(brought.files, 0, "{brought:?}");
        assert!(!other.join("near.txt").exists(), "written through a link in the copy");
        let _ = std::fs::remove_dir_all(&outside);
        let _ = std::fs::remove_dir_all(&other);
        remove_worktree(&dir, &copy, true).unwrap();
    }

    #[test]
    fn more_than_the_limits_is_not_brought() {
        let dir = repo("limits");
        let copy = copy_of(&dir);
        std::fs::write(dir.join(".env"), "KEY=1\n").unwrap();
        std::fs::create_dir_all(dir.join("big")).unwrap();
        for n in 0..5 {
            std::fs::write(dir.join(format!("big/{n}.bin")), "0123456789").unwrap();
        }
        std::fs::write(dir.join(INCLUDE_FILE), ".env\nbig\n").unwrap();
        // Too many files: the folder is left out, the rest is brought.
        let brought = bring_ignored(&dir, &copy, Limits { bytes: 1 << 20, files: 3 }).unwrap();
        assert_eq!(brought.files, 1, "{brought:?}");
        assert!(copy.join(".env").exists() && !copy.join("big").exists());
        assert_eq!(brought.left.len(), 1, "{brought:?}");
        assert!(brought.left[0].starts_with("“big” was not brought into the copy"), "{brought:?}");
        assert!(brought.left[0].contains("more than 3 files"), "{brought:?}");
        // Too many bytes.
        std::fs::remove_file(copy.join(".env")).unwrap();
        let brought = bring_ignored(&dir, &copy, Limits { bytes: 20, files: 100 }).unwrap();
        assert_eq!(brought.files, 1, "{brought:?}");
        assert!(brought.left[0].contains("more than 20 bytes"), "{brought:?}");
        // Within both: all of it.
        let brought = bring_ignored(&dir, &copy, BRING_LIMITS).unwrap();
        assert_eq!(brought.files, 5, "{brought:?}");
        remove_worktree(&dir, &copy, true).unwrap();
    }

    #[test]
    fn patterns_fit_names() {
        assert!(fits("*.json", "local.json") && fits("local*.json", "local-dev.json"));
        assert!(fits("?.txt", "a.txt") && !fits("?.txt", "ab.txt"));
        assert!(fits("*", ".env") && fits("a*b*c", "aXXbYYc") && !fits("a*b*c", "aXXbYY"));
        assert_eq!(pattern_parts("./config//local.json"), Some(vec!["config".into(), "local.json".into()]));
        assert_eq!(pattern_parts("node_modules/"), Some(vec!["node_modules".into()]));
        for outside in
            ["../x", "/x", "C:/x", "C:x", "a/../../b", ".git", "x/.GIT/config", "\\\\server\\share"]
        {
            assert_eq!(pattern_parts(outside), None, "{outside}");
        }
        let dir = repo("stars");
        std::fs::create_dir_all(dir.join("apps/web/config")).unwrap();
        std::fs::write(dir.join("apps/web/config/local.json"), "x").unwrap();
        let mut found = BTreeSet::new();
        expand(&dir, PathBuf::new(), &pattern_parts("**/local.json").unwrap(), &mut found);
        assert_eq!(
            found.into_iter().collect::<Vec<_>>(),
            [Path::new("apps").join("web").join("config").join("local.json")]
        );
        assert_eq!(size_words(1 << 30), "1 GiB");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
