//! The browser's folder for temporary files on Linux: a short, private one
//! of its own.
//!
//! Chrome makes the socket through which a second start of the same profile
//! hands over to the first (`SingletonSocket`) in a fresh folder
//! `com.google.Chrome.XXXXXX` under the temporary folder it is given, and a
//! unix socket's path may be at most 107 bytes; a longer one ends the
//! browser at once ("Socket path too long"). A folder under the profile, as
//! on Windows (`<profile>/temp`), is too long with a deep home folder or a
//! long thread id. So on Linux each start of the browser gets a folder
//! `octet-b-XXXXXXXX` of its own directly under the system's temporary
//! folder (`TMPDIR`, else `/tmp`; `/tmp` also when the other would leave
//! Chrome too little room): made new, never one that was there already,
//! open to its owner only (0700), and removed with what is in it when the
//! browser has stopped ([`Private`]'s drop). One left behind by a start
//! that died (the whole program killed, say) is removed at a later start,
//! once it is older than a day and nothing of Octet's holds it.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// The start of every such folder's name; eight letters or digits follow.
pub(crate) const PREFIX: &str = "octet-b-";
const RANDOM_LEN: usize = 8;
const NAME_LEN: usize = PREFIX.len() + RANDOM_LEN;
/// What Chrome adds to the folder for its socket.
pub(crate) const CHROME_ADDS: usize = "/com.google.Chrome.XXXXXX/SingletonSocket".len();
/// The longest the socket's path may be here (the system allows 107 bytes;
/// a little is kept in hand).
pub(crate) const MOST: usize = 100;
/// Where the folder goes when the system's temporary folder is too deep.
pub(crate) const FALLBACK: &str = "/tmp";
const ALPHABET: &[u8; 36] = b"abcdefghijklmnopqrstuvwxyz0123456789";

/// Whether a folder `octet-b-XXXXXXXX` directly in `base` leaves Chrome room
/// for its socket.
pub(crate) fn fits(base: &Path) -> bool {
    base.as_os_str().len() + 1 + NAME_LEN + CHROME_ADDS <= MOST
}

/// Where the folder is made: the system's temporary folder `system` when it
/// fits, else `/tmp`.
pub(crate) fn base(system: &Path) -> PathBuf {
    if fits(system) {
        system.to_path_buf()
    } else {
        PathBuf::from(FALLBACK)
    }
}

/// Whether `name` is one of these folders' names (`octet-b-` and eight
/// lowercase letters or digits, nothing else).
pub(crate) fn is_ours(name: &OsStr) -> bool {
    let Some(name) = name.to_str() else { return false };
    name.len() == NAME_LEN
        && name.starts_with(PREFIX)
        && name.as_bytes()[PREFIX.len()..].iter().all(|byte| ALPHABET.contains(byte))
}

/// A new name: `octet-b-` and eight random letters or digits. (Taken from
/// the standard library's randomly keyed hasher; a name that is taken only
/// means another try, see [`Private::make`].)
pub(crate) fn new_name() -> String {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u64(COUNT.fetch_add(1, Ordering::Relaxed));
    hasher.write_u32(std::process::id());
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    hasher.write_u128(now.as_nanos());
    let mut value = hasher.finish();
    let mut name = String::from(PREFIX);
    for _ in 0..RANDOM_LEN {
        name.push(ALPHABET[(value % 36) as usize] as char);
        value /= 36;
    }
    name
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use private::Private;

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod private {
    use super::{base, is_ours, new_name, FALLBACK};
    use std::fs::{DirBuilder, File, OpenOptions};
    use std::io::ErrorKind;
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
    use std::path::{Path, PathBuf};
    use std::time::{Duration, SystemTime};

    /// The file inside the folder that its owner keeps locked while the
    /// browser runs, so that a later start knows it is in use.
    const LOCK: &str = ".octet-lock";
    /// How old a folder left behind must be before a start removes it.
    const LEFT_FOR: Duration = Duration::from_secs(24 * 60 * 60);
    const TRIES: usize = 16;

    /// The browser's own folder for temporary files, removed with what is in
    /// it when this is dropped.
    pub struct Private {
        path: PathBuf,
        /// Locked while this lives (see [`LOCK`]).
        _lock: Option<File>,
    }

    impl Private {
        /// A new folder, under the system's temporary folder or `/tmp`.
        /// Folders of this kind left behind there are removed first (see the
        /// module's notes). The error is a sentence for "The browser could
        /// not be started: …".
        pub fn make() -> Result<Private, String> {
            let system = std::env::temp_dir();
            let system = std::path::absolute(&system).unwrap_or(system);
            let first = base(&system);
            match make_in(&first) {
                Ok(private) => Ok(private),
                Err(err) if first == Path::new(FALLBACK) => Err(cannot(&first, &err)),
                Err(err) => make_in(Path::new(FALLBACK)).map_err(|again| {
                    format!(
                        "a folder for its temporary files cannot be made in {} ({err}), nor in {FALLBACK} ({again}).",
                        first.display()
                    )
                }),
            }
        }

        pub fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for Private {
        fn drop(&mut self) {
            // Does not follow links: a link put in its place is removed, not
            // what it points to.
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn cannot(base: &Path, err: &str) -> String {
        format!("a folder for its temporary files cannot be made in {} ({err}).", base.display())
    }

    fn make_in(base: &Path) -> Result<Private, String> {
        clear_left_behind(base);
        for _ in 0..TRIES {
            let path = base.join(new_name());
            // `mkdir` makes a new folder or fails: a folder, file or link of
            // that name already there is never used.
            match DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => {}
                Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(err.to_string()),
            }
            let mut private = Private { path, _lock: None };
            // Exactly 0700, whatever the process's mask left of it.
            std::fs::set_permissions(&private.path, std::fs::Permissions::from_mode(0o700))
                .map_err(|err| err.to_string())?;
            private._lock = lock(&private.path.join(LOCK), true);
            return Ok(private);
        }
        Err("every name tried was taken".into())
    }

    /// The lock file at `path`, locked; `None` when it cannot be opened or
    /// someone else holds it. Never follows a link.
    fn lock(path: &Path, create: bool) -> Option<File> {
        let file = OpenOptions::new()
            .read(true)
            .write(create)
            .create(create)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(path)
            .ok()?;
        // SAFETY: a descriptor this function owns.
        let locked = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0;
        locked.then_some(file)
    }

    /// Whether a folder left behind is still held: its lock is taken, or
    /// a living process of this user was given it as `TMPDIR`. Anything
    /// unclear counts as held.
    fn held(folder: &Path, temps: &[Vec<u8>]) -> bool {
        if temps.iter().any(|temp| temp == folder.as_os_str().as_bytes()) {
            return true;
        }
        let path = folder.join(LOCK);
        match std::fs::symlink_metadata(&path) {
            // No lock file: the start died before it made one.
            Err(err) if err.kind() == ErrorKind::NotFound => false,
            Err(_) => true,
            Ok(meta) if !meta.file_type().is_file() => true,
            // Taken by this check while the folder is removed, then let go.
            Ok(_) => lock(&path, false).is_none(),
        }
    }

    /// Remove the folders of this kind directly in `base` that a start
    /// left behind: owned by this user, real folders (not links), older
    /// than a day and not held.
    fn clear_left_behind(base: &Path) {
        let Ok(entries) = std::fs::read_dir(base) else { return };
        // SAFETY: no arguments, cannot fail.
        let me = unsafe { libc::geteuid() };
        let Some(day_ago) = SystemTime::now().checked_sub(LEFT_FOR) else { return };
        let mut temps: Option<Option<Vec<Vec<u8>>>> = None;
        for entry in entries.flatten() {
            if !is_ours(&entry.file_name()) {
                continue;
            }
            let folder = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&folder) else { continue };
            if !meta.file_type().is_dir() || meta.uid() != me {
                continue;
            }
            if !meta.modified().is_ok_and(|modified| modified < day_ago) {
                continue;
            }
            // What every living process was given as TMPDIR, read once.
            let Some(temps) = temps.get_or_insert_with(living_temps) else { return };
            if !held(&folder, temps) {
                let _ = std::fs::remove_dir_all(&folder);
            }
        }
    }

    /// The `TMPDIR` each living process of this user was started with (from
    /// `/proc/<pid>/environ` on Linux; on macOS, `flock` handles active checks).
    /// `None` when `/proc` cannot be read at all on Linux.
    #[cfg(target_os = "linux")]
    fn living_temps() -> Option<Vec<Vec<u8>>> {
        let mut temps = Vec::new();
        for entry in std::fs::read_dir("/proc").ok()?.flatten() {
            if !entry.file_name().as_bytes().iter().all(u8::is_ascii_digit) {
                continue;
            }
            let Ok(environ) = std::fs::read(entry.path().join("environ")) else { continue };
            for pair in environ.split(|byte| *byte == 0) {
                if let Some(value) = pair.strip_prefix(b"TMPDIR=") {
                    temps.push(value.to_vec());
                }
            }
        }
        Some(temps)
    }

    #[cfg(target_os = "macos")]
    fn living_temps() -> Option<Vec<Vec<u8>>> {
        Some(Vec::new())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn scratch(name: &str) -> PathBuf {
            let dir = std::env::temp_dir().join(format!("octet-temp-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            dir
        }

        fn set_old(path: &Path) {
            let old = SystemTime::now() - LEFT_FOR - Duration::from_secs(60);
            File::open(path).unwrap().set_modified(old).unwrap();
        }

        #[test]
        fn a_folder_is_new_private_and_goes_when_dropped() {
            let base = scratch("made");
            let private = make_in(&base).unwrap();
            let meta = std::fs::symlink_metadata(private.path()).unwrap();
            assert!(meta.is_dir());
            assert_eq!(meta.mode() & 0o777, 0o700);
            assert!(is_ours(private.path().file_name().unwrap()));
            std::fs::write(private.path().join("x"), b"x").unwrap();
            let path = private.path().to_path_buf();
            drop(private);
            assert!(!path.exists());
            let _ = std::fs::remove_dir_all(&base);
        }

        #[test]
        fn only_old_unheld_folders_of_this_kind_are_cleared() {
            let base = scratch("left");
            // Old and not held: removed.
            let old = base.join("octet-b-aaaaaaaa");
            std::fs::create_dir(&old).unwrap();
            std::fs::write(old.join("x"), b"x").unwrap();
            set_old(&old);
            // Young: kept.
            let young = base.join("octet-b-bbbbbbbb");
            std::fs::create_dir(&young).unwrap();
            // Old but held by its lock: kept.
            let holder = make_in(&scratch("held")).unwrap();
            let kept = base.join("octet-b-cccccccc");
            std::fs::rename(holder.path(), &kept).unwrap();
            set_old(&kept);
            // Another name: kept. (Other letters than above: macOS takes
            // names that differ only in case for the same one.)
            let other = base.join("octet-b-ZZZZZZZZ");
            std::fs::create_dir(&other).unwrap();
            set_old(&other);
            // A link of the right name: neither followed nor removed.
            let target = scratch("target");
            std::fs::write(target.join("keep"), b"x").unwrap();
            let link = base.join("octet-b-dddddddd");
            std::os::unix::fs::symlink(&target, &link).unwrap();

            clear_left_behind(&base);
            assert!(!old.exists());
            assert!(young.exists());
            assert!(kept.exists());
            assert!(other.exists());
            assert!(std::fs::symlink_metadata(&link).is_ok());
            assert!(target.join("keep").exists());
            drop(holder);
            for dir in [&base, &target] {
                let _ = std::fs::remove_dir_all(dir);
            }
            let _ = std::fs::remove_dir_all(scratch("held"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_temporary_folder_is_used_as_it_is() {
        assert_eq!(base(Path::new("/tmp")), PathBuf::from("/tmp"));
        assert_eq!(base(Path::new("/run/user/1000")), PathBuf::from("/run/user/1000"));
    }

    #[test]
    fn a_long_one_falls_back_to_tmp() {
        let long = "/home/runner/work/octet/octet/target/tmp/octet-browser/browser-profile";
        assert_eq!(base(Path::new(long)), PathBuf::from(FALLBACK));
        let deep = format!("/{}", "a".repeat(200));
        assert_eq!(base(Path::new(&deep)), PathBuf::from(FALLBACK));
    }

    #[test]
    fn the_result_always_leaves_chrome_its_room() {
        assert_eq!(CHROME_ADDS, 41);
        for length in 1..160 {
            let system = format!("/{}", "t".repeat(length));
            let folder = base(Path::new(&system)).join(new_name());
            assert!(folder.as_os_str().len() + CHROME_ADDS <= MOST, "{}", folder.display());
        }
        // Right at the edge: still used as it is.
        let edge = format!("/{}", "t".repeat(MOST - CHROME_ADDS - 1 - NAME_LEN - 1));
        assert!(fits(Path::new(&edge)));
        assert_eq!(base(Path::new(&edge)), PathBuf::from(&edge));
    }

    #[test]
    fn names_are_of_the_one_kind() {
        let name = new_name();
        assert!(is_ours(OsStr::new(&name)), "{name}");
        assert_ne!(new_name(), new_name());
        for other in
            ["octet-b-abc", "octet-b-abcdefgh1", "octet-b-ABCDEFGH", "octet-c-abcdefgh", "octet-b-abcd.fgh"]
        {
            assert!(!is_ours(OsStr::new(other)), "{other}");
        }
    }
}
