//! A folder of its own for the temporary files of one start of a program
//! (`ProviderSpec::own_temp`).
//!
//! Antigravity unpacks about a gigabyte into its temporary folder at every
//! start. Left in the system's temporary folder that would pile up, so each
//! start gets `<bin>-XXXXXXXX` in Octet's own folder for these (short, for
//! unix: `~/.octet/tmp/agy-XXXXXXXX`), made new, and removed with what is in
//! it once the program has stopped ([`OwnTemp`]'s drop). While it is in use
//! a file in it, `.octet-lock`, is locked by the process that made it; one
//! left behind by a start that died (its process is gone, so is the lock) is
//! removed when the next start makes its own.

use std::fs::{File, OpenOptions};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use tokio::process::Command;

/// The file a start keeps locked while it uses its folder.
const LOCK: &str = ".octet-lock";
const RANDOM_LEN: usize = 8;
const ALPHABET: &[u8; 36] = b"abcdefghijklmnopqrstuvwxyz0123456789";
const TRIES: usize = 16;
/// A folder without a lock file is younger than this only while its start
/// is making it.
const BEING_MADE: Duration = Duration::from_secs(60);

/// One start's folder for temporary files; removed when dropped.
/// (Also used by a guided sign-in, which starts the same program.)
#[derive(Debug)]
pub struct OwnTemp {
    path: PathBuf,
    /// Locked while this lives (see [`LOCK`]).
    lock: Option<File>,
}

impl OwnTemp {
    /// A new folder `<prefix>-XXXXXXXX` in `root`, after the ones of this
    /// kind left behind there were removed.
    pub fn make(root: &Path, prefix: &str) -> std::io::Result<Self> {
        std::fs::create_dir_all(root)?;
        clear_left_behind(root, prefix);
        for _ in 0..TRIES {
            let path = root.join(new_name(prefix));
            // Makes a new folder or fails: one that is there already is
            // never taken over.
            match std::fs::create_dir(&path) {
                Ok(()) => {}
                Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(err),
            }
            let lock = OpenOptions::new().read(true).write(true).create_new(true).open(path.join(LOCK))?;
            lock.try_lock().map_err(|_| std::io::Error::other("the new folder could not be locked"))?;
            return Ok(Self { path, lock: Some(lock) });
        }
        Err(std::io::Error::other("every name tried was taken"))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Point the program's temporary folder here.
    pub fn hand_to(&self, cmd: &mut Command) {
        if cfg!(windows) {
            cmd.env("TEMP", &self.path).env("TMP", &self.path);
        } else {
            cmd.env("TMPDIR", &self.path);
        }
    }
}

impl Drop for OwnTemp {
    fn drop(&mut self) {
        drop(self.lock.take());
        if std::fs::remove_dir_all(&self.path).is_ok() || !self.path.exists() {
            return;
        }
        // A program that was just stopped may still hold a file in it for a
        // moment (Windows does not remove a file in use): tried again for a
        // few seconds, off the caller's way. What is still left is removed
        // at the next start.
        let path = self.path.clone();
        std::thread::spawn(move || {
            for _ in 0..20 {
                std::thread::sleep(Duration::from_millis(250));
                if std::fs::remove_dir_all(&path).is_ok() || !path.exists() {
                    return;
                }
            }
        });
    }
}

/// A new name: `<prefix>-` and eight random letters or digits (from the
/// standard library's randomly keyed hasher; a name that is taken only
/// means another try).
fn new_name(prefix: &str) -> String {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u64(COUNT.fetch_add(1, Ordering::Relaxed));
    hasher.write_u32(std::process::id());
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    hasher.write_u128(now.as_nanos());
    let mut value = hasher.finish();
    let mut name = format!("{prefix}-");
    for _ in 0..RANDOM_LEN {
        name.push(ALPHABET[(value % 36) as usize] as char);
        value /= 36;
    }
    name
}

/// Whether `name` is one of these folders' names for `prefix`.
fn is_ours(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix).and_then(|rest| rest.strip_prefix('-')).is_some_and(|random| {
        random.len() == RANDOM_LEN && random.bytes().all(|byte| ALPHABET.contains(&byte))
    })
}

/// Whether a folder of this kind is still in use: its lock is held by a
/// living process, or it has no lock file yet and was made a moment ago.
/// Anything unclear counts as in use.
fn in_use(folder: &Path) -> bool {
    let lock = folder.join(LOCK);
    match std::fs::symlink_metadata(&lock) {
        Err(err) if err.kind() == ErrorKind::NotFound => std::fs::symlink_metadata(folder)
            .and_then(|meta| meta.modified())
            .map_or(true, |made| made.elapsed().map_or(true, |age| age < BEING_MADE)),
        Err(_) => true,
        Ok(meta) if !meta.file_type().is_file() => true,
        // Taken here for as long as the check lasts, then let go.
        Ok(_) => match OpenOptions::new().read(true).write(true).open(&lock) {
            Ok(file) => file.try_lock().is_err(),
            Err(_) => true,
        },
    }
}

/// Remove the folders of this kind in `root` that a start left behind:
/// real folders (not links) that nobody uses.
fn clear_left_behind(root: &Path, prefix: &str) {
    let Ok(entries) = std::fs::read_dir(root) else { return };
    for entry in entries.flatten() {
        if !entry.file_name().to_str().is_some_and(|name| is_ours(name, prefix)) {
            continue;
        }
        let folder = entry.path();
        let is_folder = std::fs::symlink_metadata(&folder).is_ok_and(|meta| meta.file_type().is_dir());
        if is_folder && !in_use(&folder) {
            let _ = std::fs::remove_dir_all(&folder);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("octet-own-temp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_folder_is_new_and_goes_with_what_is_in_it() {
        let root = scratch("made");
        let temp = OwnTemp::make(&root, "agy").unwrap();
        assert_eq!(temp.path().parent(), Some(root.as_path()));
        assert!(is_ours(&temp.path().file_name().unwrap().to_string_lossy(), "agy"));
        std::fs::create_dir_all(temp.path().join("unpacked")).unwrap();
        std::fs::write(temp.path().join("unpacked").join("big.bin"), b"x").unwrap();
        // In use while it lives, whoever asks.
        assert!(in_use(temp.path()));
        let other = OwnTemp::make(&root, "agy").unwrap();
        assert_ne!(other.path(), temp.path());
        assert!(temp.path().exists(), "another start leaves a folder in use alone");
        let path = temp.path().to_path_buf();
        drop(temp);
        assert!(!path.exists());
        drop(other);
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_what_nobody_uses_is_cleared_at_the_next_start() {
        let root = scratch("left");
        // Left by a start that died: its lock file is there, nobody holds it.
        let died = root.join("agy-aaaaaaaa");
        std::fs::create_dir_all(died.join("unpacked")).unwrap();
        std::fs::write(died.join(LOCK), b"").unwrap();
        std::fs::write(died.join("unpacked").join("big.bin"), b"x").unwrap();
        // Being made by another start this moment (no lock yet): kept.
        let new = root.join("agy-bbbbbbbb");
        std::fs::create_dir(&new).unwrap();
        // Of another program, or not of this kind at all: kept.
        let other = root.join("kimi-aaaaaaaa");
        std::fs::create_dir(&other).unwrap();
        std::fs::write(other.join(LOCK), b"").unwrap();
        // (Not `agy-AAAAAAAA`: on Windows that is the folder above.)
        let odd = root.join("agy-ZZZZZZZZ");
        std::fs::create_dir(&odd).unwrap();
        std::fs::write(odd.join(LOCK), b"").unwrap();

        let temp = OwnTemp::make(&root, "agy").unwrap();
        assert!(!died.exists(), "a folder left behind is removed");
        assert!(new.exists() && other.exists() && odd.exists());
        drop(temp);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn names_are_of_the_one_kind() {
        let name = new_name("agy");
        assert!(is_ours(&name, "agy"), "{name}");
        assert_ne!(new_name("agy"), new_name("agy"));
        for other in
            ["agy-abc", "agy-abcdefgh1", "agy-ABCDEFGH", "agyabcdefgh", "kimi-abcdefgh", "agy-abcd.fgh"]
        {
            assert!(!is_ours(other, "agy"), "{other}");
        }
    }
}
