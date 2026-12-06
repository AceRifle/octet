//! What the engine does for Octet Connect: it lists the folders of this
//! computer for a window that is somewhere else, and it starts and watches
//! the link (`octet __link`), the small program that connects this computer
//! outward to the user's Connect.
//!
//! The engine knows nothing else about Connect (and does not depend on
//! `octet-connect`): it only looks whether `<home>/connect/joined.json` says
//! that this computer runs threads for the others. The link ends by itself
//! when its engine goes or the computer leaves.

use std::path::{Path, PathBuf};

use octet_core::proto::{FolderEntry, FolderList, FOLDERS_MAX};

use super::*;

/// The link is looked after this often, and so started this often at most.
const LINK_EVERY: Duration = Duration::from_secs(5);
/// A link that the hub turned away for good (this device was removed, or
/// the versions cannot talk) is tried again after this long, not at once.
const STOPPED_FOR: chrono::Duration = chrono::Duration::minutes(10);

/// What the engine remembers about the link.
#[derive(Default)]
pub(super) struct LinkWatch {
    /// The process id of the link this engine started last.
    pid: Option<u32>,
    /// When it was last looked after.
    checked: Option<Instant>,
    /// A look is under way (off the loop).
    checking: bool,
}

/// This computer as it is part of a Connect (`connect/joined.json`): its
/// device id and its name there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Joined {
    pub device: String,
    pub name: String,
}

/// Whether, and as what, this computer is part of a Connect. (A small file,
/// read off the loop.)
pub(super) fn read_joined(connect_dir: &Path) -> Option<Joined> {
    let joined = read_json(&connect_dir.join("joined.json"))?;
    let device = joined["device"].as_str()?.trim();
    if device.is_empty() || device.contains('.') {
        return None;
    }
    let name = joined["name"].as_str().unwrap_or_default().trim().to_string();
    Some(Joined { device: device.to_string(), name })
}

impl Engine {
    /// The folders inside a folder of this computer. Reading a folder can
    /// take a while (a network drive, a very full folder), so it is done
    /// off the loop.
    pub(super) fn folders(&mut self, reply: Reply, path: Option<PathBuf>) -> Result<Option<Response>> {
        let start = self.projects_dir();
        self.later(reply, move || list_folders(path, start), |_, list| list.map(Response::Folders));
        Ok(None)
    }

    /// From the tick: when this computer is joined to a Connect as one that
    /// runs threads and no link is running, start one.
    pub(super) fn check_link(&mut self, now: Instant) {
        let due = self.link.checked.is_none_or(|last| now.duration_since(last) >= LINK_EVERY);
        if self.link.checking || !due {
            return;
        }
        self.link.checking = true;
        self.link.checked = Some(now);
        let (dir, pid) = (self.paths.connect_dir(), self.link.pid);
        // Reading the files and trying the link's lock are done off the loop.
        self.off_loop(
            move || Ok((link_wanted(&dir, pid, Utc::now()), read_joined(&dir))),
            |engine, looked| {
                engine.link.checking = false;
                let Ok((wanted, joined)) = looked else { return };
                // What this computer is in Connect decides what it says it
                // is signed in to, and which of the others' it keeps.
                engine.joined_now(joined);
                if wanted && !engine.stopping && engine.quitting.is_none() {
                    engine.start_link();
                }
            },
        );
    }

    fn start_link(&mut self) {
        let exe = proc::current_binary(&self.paths);
        let log = self.paths.logs_dir().join("link.log");
        let home = self.paths.root().to_string_lossy().into_owned();
        match proc::spawn_detached(&exe, &["__link"], &[("OCTET_HOME", &home)], &log) {
            Ok(pid) => self.link.pid = Some(pid),
            Err(err) => {
                eprintln!("[{}] could not start the link to Connect ({}): {err}", Utc::now(), exe.display())
            }
        }
    }
}

fn read_json(file: &Path) -> Option<serde_json::Value> {
    serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()
}

/// Whether a link runs for this home. A link holds `connect/link.lock` for
/// as long as it lives, and the system lets go of it when the link ends,
/// however it ends: so the lock is tried, without waiting, and let go of
/// at once. Only where the file system has no locks does the process the
/// engine started last (`pid`) decide.
fn link_running(connect_dir: &Path, pid: Option<u32>) -> bool {
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(connect_dir.join("link.lock"));
    let Ok(lock) = lock else { return pid.is_some_and(proc::is_alive) };
    match lock.try_lock() {
        // Nobody had it. (It is let go of here, before a link is started.)
        Ok(()) => {
            let _ = lock.unlock();
            false
        }
        Err(std::fs::TryLockError::WouldBlock) => true,
        Err(std::fs::TryLockError::Error(_)) => pid.is_some_and(proc::is_alive),
    }
}

/// Whether a link should be started now: this computer is joined as one
/// that runs threads, no link is running, and the hub did not just turn
/// this device away for good.
fn link_wanted(connect_dir: &Path, pid: Option<u32>, now: DateTime<Utc>) -> bool {
    let Some(joined) = read_json(&connect_dir.join("joined.json")) else { return false };
    if joined["machine"] != true {
        return false;
    }
    if link_running(connect_dir, pid) {
        return false;
    }
    // What the last link left behind when the hub said no for good.
    if let Some(left) = read_json(&connect_dir.join("link.json")) {
        let lately = left["since"]
            .as_str()
            .and_then(|since| since.parse::<DateTime<Utc>>().ok())
            .is_some_and(|since| now.signed_duration_since(since) < STOPPED_FOR);
        if left["state"] == "stopped" && left["device"] == joined["device"] && lately {
            return false;
        }
    }
    true
}

/// The folders inside `path`: no files, nothing whose name starts with a
/// dot, sorted without regard to upper and lower case, 2000 at most.
/// `path` left out: the projects folder (`projects`, `~/projects` unless
/// the setting says otherwise) when it is there, else the home folder.
pub(super) fn list_folders(path: Option<PathBuf>, projects: Option<PathBuf>) -> Result<FolderList> {
    let path = match path {
        Some(path) if path.is_absolute() => path,
        Some(path) => bail!("{} is not the whole path of a folder.", path.display()),
        None => match projects.filter(|projects| projects.is_dir()) {
            Some(projects) => projects,
            None => octet_core::paths::user_home()
                .ok_or_else(|| anyhow!("Octet could not find the home folder on this computer."))?,
        },
    };
    let entries = std::fs::read_dir(&path).map_err(|err| {
        let why = match err.kind() {
            std::io::ErrorKind::NotFound => "It is not there.",
            std::io::ErrorKind::PermissionDenied => "Octet may not read it.",
            _ if path.is_file() => "It is a file, not a folder.",
            _ => "It may not be a folder, or Octet may not read it.",
        };
        anyhow!("The folder {} cannot be opened. {why}", path.display())
    })?;
    let mut names: Vec<String> = Vec::new();
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else { continue };
        if name.starts_with('.') {
            continue;
        }
        // A link to a folder counts as a folder.
        let is_folder = match entry.file_type() {
            Ok(kind) if kind.is_dir() => true,
            Ok(kind) if kind.is_symlink() => entry.path().is_dir(),
            _ => false,
        };
        if is_folder {
            names.push(name);
        }
    }
    names.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b)));
    names.truncate(FOLDERS_MAX);
    let folders = names
        .into_iter()
        .map(|name| {
            let git = path.join(&name).join(".git").exists();
            FolderEntry { name, git }
        })
        .collect();
    let parent = path.parent().filter(|parent| !parent.as_os_str().is_empty()).map(Path::to_path_buf);
    Ok(FolderList { path, parent, roots: roots(), folders })
}

/// Where a folder list starts from: the drives on Windows, `/` elsewhere.
#[cfg(not(windows))]
fn roots() -> Vec<PathBuf> {
    vec![PathBuf::from("/")]
}

/// Where a folder list starts from: the drive letters Windows knows. The
/// system is asked which letters there are; no drive is touched, so a
/// letter whose network share has gone cannot hold the answer up.
#[cfg(windows)]
fn roots() -> Vec<PathBuf> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetLogicalDrives() -> u32;
    }
    // SAFETY: takes nothing and gives back a set of bits, one per letter.
    drive_letters(unsafe { GetLogicalDrives() })
}

/// The drives named by Windows' set of bits: bit 0 is `A:`, bit 25 `Z:`.
#[cfg(any(windows, test))]
fn drive_letters(bits: u32) -> Vec<PathBuf> {
    ('A'..='Z')
        .enumerate()
        .filter(|(at, _)| bits & (1 << at) != 0)
        .map(|(_, letter)| PathBuf::from(format!("{letter}:\\")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("octet-folders-{name}-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn folders_are_listed_without_files_and_dot_folders_in_order() {
        let dir = scratch("list");
        for name in ["beta", "Alpha", "alpha2", ".hidden", "Zed"] {
            std::fs::create_dir_all(dir.join(name)).unwrap();
        }
        std::fs::create_dir_all(dir.join("beta").join(".git")).unwrap();
        // A file called `.git` (a copy of a repository has one) counts too.
        std::fs::write(dir.join("Zed").join(".git"), "gitdir: elsewhere").unwrap();
        std::fs::write(dir.join("a-file.txt"), "x").unwrap();
        std::fs::write(dir.join("Makefile"), "x").unwrap();

        let list = list_folders(Some(dir.clone()), None).unwrap();
        assert_eq!(list.path, dir);
        assert_eq!(list.parent.as_deref(), dir.parent());
        let names: Vec<(&str, bool)> = list.folders.iter().map(|f| (f.name.as_str(), f.git)).collect();
        assert_eq!(names, [("Alpha", false), ("alpha2", false), ("beta", true), ("Zed", true)]);
        assert!(!list.roots.is_empty());
        if cfg!(windows) {
            assert!(
                list.roots.iter().all(|root| root.to_string_lossy().ends_with(":\\")),
                "{:?}",
                list.roots
            );
        } else {
            assert_eq!(list.roots, [PathBuf::from("/")]);
        }
        // The top has nothing above it.
        let top = list_folders(Some(list.roots[0].clone()), None).unwrap();
        assert_eq!(top.parent, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_drives_are_the_letters_windows_names() {
        assert!(drive_letters(0).is_empty());
        assert_eq!(drive_letters(0b100), [PathBuf::from("C:\\")]);
        assert_eq!(
            drive_letters(0b1 | 0b1000 | 1 << 25),
            [PathBuf::from("A:\\"), PathBuf::from("D:\\"), PathBuf::from("Z:\\")]
        );
        // Bits beyond `Z` name nothing.
        assert!(drive_letters(1 << 26 | 1 << 31).is_empty());
    }

    #[test]
    fn a_very_full_folder_is_cut_at_the_limit() {
        let dir = scratch("many");
        for n in 0..FOLDERS_MAX + 5 {
            std::fs::create_dir(dir.join(format!("f{n:05}"))).unwrap();
        }
        let list = list_folders(Some(dir.clone()), None).unwrap();
        assert_eq!(list.folders.len(), FOLDERS_MAX);
        assert_eq!(list.folders[0].name, "f00000");
        assert_eq!(list.folders[FOLDERS_MAX - 1].name, format!("f{:05}", FOLDERS_MAX - 1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_that_cannot_be_read_is_answered_with_a_sentence() {
        let dir = scratch("none");
        let missing = list_folders(Some(dir.join("not-there")), None).unwrap_err().to_string();
        assert!(missing.starts_with("The folder ") && missing.ends_with("It is not there."), "{missing}");
        std::fs::write(dir.join("file.txt"), "x").unwrap();
        let file = list_folders(Some(dir.join("file.txt")), None).unwrap_err().to_string();
        assert!(file.contains("cannot be opened"), "{file}");
        let relative = list_folders(Some(PathBuf::from("some/where")), None).unwrap_err().to_string();
        assert!(relative.contains("not the whole path"), "{relative}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_link_is_wanted_only_for_a_computer_that_joined_as_a_machine() {
        let dir = scratch("link");
        let now = Utc::now();
        // Not joined.
        assert!(!link_wanted(&dir, None, now));
        // Joined as a window only.
        let joined = |machine: bool| {
            let text = serde_json::json!({ "address": "wss://x.example", "hub_key": "k", "device": "d_1",
                "name": "PC", "machine": machine });
            std::fs::write(dir.join("joined.json"), text.to_string()).unwrap();
        };
        joined(false);
        assert!(!link_wanted(&dir, None, now));
        joined(true);
        assert!(link_wanted(&dir, None, now));
        // A link is running: it holds the lock. Whatever process the engine
        // remembers changes nothing, alive (this very one) or long gone.
        let held = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("link.lock"))
            .unwrap();
        held.try_lock().expect("the lock was free");
        for pid in [None, Some(std::process::id()), Some(u32::MAX - 7)] {
            assert!(link_running(&dir, pid) && !link_wanted(&dir, pid, now), "{pid:?}");
        }
        // The link has ended: the lock is free, and one is wanted again,
        // though the process the engine remembers is still there.
        drop(held);
        for pid in [None, Some(std::process::id()), Some(u32::MAX - 7)] {
            assert!(!link_running(&dir, pid) && link_wanted(&dir, pid, now), "{pid:?}");
        }
        // Looking did not keep the lock.
        assert!(link_wanted(&dir, None, now));

        // The hub turned this device away for good a moment ago: not again at once.
        let left = |device: &str, state: &str, since: DateTime<Utc>| {
            let text = serde_json::json!({ "pid": 1, "state": state, "device": device, "since": since });
            std::fs::write(dir.join("link.json"), text.to_string()).unwrap();
        };
        left("d_1", "stopped", now - chrono::Duration::minutes(1));
        assert!(!link_wanted(&dir, None, now));
        // Later it is tried again; so is a computer that joined anew, and a
        // link that merely lost its connection.
        left("d_1", "stopped", now - chrono::Duration::minutes(11));
        assert!(link_wanted(&dir, None, now));
        left("d_0", "stopped", now);
        assert!(link_wanted(&dir, None, now));
        left("d_1", "down", now);
        assert!(link_wanted(&dir, None, now));
        // A file that is not what Octet wrote is as good as none.
        std::fs::write(dir.join("joined.json"), "not json").unwrap();
        assert!(!link_wanted(&dir, None, now));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
