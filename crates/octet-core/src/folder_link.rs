//! A link to a folder: what lets several Codex accounts see one store of
//! conversations (`octet_backend::codex_store`).
//!
//! On Windows it is a directory junction, which anybody may make (a symbolic
//! link needs Developer Mode or an administrator there); on unix it is a
//! symbolic link to a directory. Both are removed as links, never by walking
//! into them: [`remove`] takes the link away and leaves what it points at.

use std::io;
use std::path::{Path, PathBuf};

/// Make `link` (which must not exist yet) a link to the folder `target`
/// (which must exist). `target` is made absolute first.
pub fn make(target: &Path, link: &Path) -> io::Result<()> {
    let target = plain(&std::path::absolute(target)?);
    if !target.is_dir() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "the folder to link to is not there"));
    }
    make_link(&target, link)
}

#[cfg(unix)]
fn make_link(target: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

/// A junction: an empty folder that is given a reparse point of the kind
/// "mount point" naming the target (`\??\C:\…`).
#[cfg(windows)]
fn make_link(target: &Path, link: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Ioctl::FSCTL_SET_REPARSE_POINT;
    use windows_sys::Win32::System::IO::DeviceIoControl;
    const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;

    let print: Vec<u16> = target.as_os_str().encode_wide().collect();
    let substitute: Vec<u16> = r"\??\".encode_utf16().chain(print.iter().copied()).collect();
    // The names, each ended by a NUL that is not counted in its length.
    let (substitute_bytes, print_bytes) = (substitute.len() * 2, print.len() * 2);
    let data_length = 8 + substitute_bytes + 2 + print_bytes + 2;
    if data_length > 16 * 1024 - 8 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "the folder's name is too long for a link"));
    }
    let mut buffer: Vec<u8> = Vec::with_capacity(8 + data_length);
    buffer.extend_from_slice(&IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes());
    buffer.extend_from_slice(&(data_length as u16).to_le_bytes());
    buffer.extend_from_slice(&0u16.to_le_bytes());
    // Where each name is in the path buffer, and how long it is.
    for value in [0, substitute_bytes, substitute_bytes + 2, print_bytes] {
        buffer.extend_from_slice(&(value as u16).to_le_bytes());
    }
    for unit in substitute.iter().chain([&0]).chain(print.iter()).chain([&0]) {
        buffer.extend_from_slice(&unit.to_le_bytes());
    }

    std::fs::create_dir(link)?;
    let wide: Vec<u16> = link.as_os_str().encode_wide().chain([0]).collect();
    let done = unsafe {
        let handle = CreateFileW(
            wide.as_ptr(),
            GENERIC_WRITE,
            0,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            Err(io::Error::last_os_error())
        } else {
            let mut returned = 0u32;
            let ok = DeviceIoControl(
                handle,
                FSCTL_SET_REPARSE_POINT,
                buffer.as_ptr().cast(),
                buffer.len() as u32,
                std::ptr::null_mut(),
                0,
                &mut returned,
                std::ptr::null_mut(),
            );
            let result = if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) };
            CloseHandle(handle);
            result
        }
    };
    if done.is_err() {
        // Nothing half made is left behind: the folder was empty.
        let _ = std::fs::remove_dir(link);
    }
    done
}

/// Whether `path` is a link (to a folder or not), without following it. A
/// Windows junction counts.
pub fn is_link(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return false };
    meta.file_type().is_symlink() || reparse_point(&meta)
}

/// A Windows reparse point (a junction is one).
#[cfg(windows)]
fn reparse_point(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn reparse_point(_meta: &std::fs::Metadata) -> bool {
    false
}

/// Where the link `path` points, as an absolute path in its usual form;
/// `None` when it is not a link.
pub fn target(path: &Path) -> Option<PathBuf> {
    if !is_link(path) {
        return None;
    }
    let target = std::fs::read_link(path).ok()?;
    let target = if target.is_absolute() { target } else { path.parent()?.join(target) };
    Some(plain(&target))
}

/// Whether `path` is a link to the folder `folder`.
pub fn points_at(path: &Path, folder: &Path) -> bool {
    let wanted = std::path::absolute(folder).map(|folder| plain(&folder)).unwrap_or_else(|_| folder.into());
    target(path).is_some_and(|target| same_path(&target, &wanted))
}

/// Take the link `path` away. What it points at is left as it is. An error
/// when `path` is not a link.
pub fn remove(path: &Path) -> io::Result<()> {
    if !is_link(path) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "that is not a link"));
    }
    #[cfg(windows)]
    {
        // A junction (or a link to a folder) is a folder to Windows; a link
        // to a file is a file.
        std::fs::remove_dir(path).or_else(|_| std::fs::remove_file(path))
    }
    #[cfg(not(windows))]
    {
        std::fs::remove_file(path)
    }
}

/// Remove the folder `dir` and everything in it, taking every link in it
/// away as a link first, so that nothing a link points at can be reached
/// by the removal. A `dir` that is itself a link is only unlinked.
pub fn remove_tree(dir: &Path) -> io::Result<()> {
    if is_link(dir) {
        return remove(dir);
    }
    if !dir.exists() {
        return Ok(());
    }
    unlink_inside(dir)?;
    std::fs::remove_dir_all(dir)
}

fn unlink_inside(dir: &Path) -> io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if is_link(&path) {
            remove(&path)?;
        } else if std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir()) {
            unlink_inside(&path)?;
        }
    }
    Ok(())
}

/// A path without Windows' `\\?\` or `\??\` in front, when it has one.
fn plain(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    for prefix in [r"\\?\UNC\", r"\??\UNC\"] {
        if let Some(rest) = text.strip_prefix(prefix) {
            return PathBuf::from(format!(r"\\{rest}"));
        }
    }
    for prefix in [r"\\?\", r"\??\"] {
        if let Some(rest) = text.strip_prefix(prefix) {
            return PathBuf::from(rest);
        }
    }
    path.to_path_buf()
}

/// Two absolute paths that name the same place (Windows: in any case).
fn same_path(one: &Path, other: &Path) -> bool {
    if cfg!(windows) {
        let fold = |path: &Path| path.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase();
        fold(one) == fold(other)
    } else {
        one.components().eq(other.components())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("octet-folder-link-{name}-{}", std::process::id()));
        let _ = remove_tree(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_link_is_made_seen_followed_and_taken_away_without_its_folder() {
        let dir = scratch("made");
        let store = dir.join("store");
        std::fs::create_dir_all(store.join("2026")).unwrap();
        std::fs::write(store.join("2026").join("rollout.jsonl"), "kept").unwrap();
        let link = dir.join("home").join("sessions");
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        make(&store, &link).unwrap();

        assert!(is_link(&link));
        assert!(!is_link(&store), "the folder itself is no link");
        assert!(!is_link(&dir.join("nothing-here")));
        // What std says of a junction (written down for the notes): a link.
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert!(points_at(&link, &store));
        assert!(!points_at(&link, &dir));
        assert_eq!(target(&link).unwrap().file_name().unwrap(), "store");
        // Followed like a folder.
        assert_eq!(std::fs::read_to_string(link.join("2026").join("rollout.jsonl")).unwrap(), "kept");
        std::fs::write(link.join("new.jsonl"), "written through").unwrap();
        assert!(store.join("new.jsonl").is_file());
        // A second link cannot be made over the first.
        assert!(make(&store, &link).is_err());

        remove(&link).unwrap();
        assert!(!link.exists() && std::fs::symlink_metadata(&link).is_err());
        assert_eq!(std::fs::read_to_string(store.join("2026").join("rollout.jsonl")).unwrap(), "kept");
        assert!(remove(&store).is_err(), "a real folder is not taken for a link");
        assert!(store.is_dir());
        // A link to a folder that is not there is not made.
        assert!(make(&dir.join("gone"), &dir.join("dangling")).is_err());
        assert!(!dir.join("dangling").exists());
        let _ = remove_tree(&dir);
    }

    #[test]
    fn removing_a_folder_that_holds_links_leaves_what_they_point_at() {
        let dir = scratch("tree");
        let store = dir.join("store");
        std::fs::create_dir_all(store.join("deep")).unwrap();
        std::fs::write(store.join("deep").join("a.jsonl"), "a").unwrap();
        let account = dir.join("account");
        std::fs::create_dir_all(account.join("log")).unwrap();
        std::fs::write(account.join("auth.json"), "private").unwrap();
        make(&store, &account.join("sessions")).unwrap();
        make(&store.join("deep"), &account.join("log").join("deeper")).unwrap();
        remove_tree(&account).unwrap();
        assert!(!account.exists());
        assert_eq!(std::fs::read_to_string(store.join("deep").join("a.jsonl")).unwrap(), "a");

        // Rust's own `remove_dir_all` does not walk into a link either
        // (checked so that a removal Octet does not make itself is safe).
        let other = dir.join("other");
        std::fs::create_dir_all(&other).unwrap();
        make(&store, &other.join("sessions")).unwrap();
        std::fs::remove_dir_all(&other).unwrap();
        assert!(!other.exists());
        assert_eq!(std::fs::read_to_string(store.join("deep").join("a.jsonl")).unwrap(), "a");

        // A folder that is a link itself is only unlinked.
        let alias = dir.join("alias");
        make(&store, &alias).unwrap();
        remove_tree(&alias).unwrap();
        assert!(!alias.exists() && store.join("deep").join("a.jsonl").is_file());
        // Nothing there: nothing to do.
        remove_tree(&dir.join("never")).unwrap();
        let _ = remove_tree(&dir);
    }

    #[test]
    fn verbatim_prefixes_are_taken_off() {
        assert_eq!(plain(Path::new(r"\\?\C:\Users\a")), PathBuf::from(r"C:\Users\a"));
        assert_eq!(plain(Path::new(r"\??\C:\Users\a")), PathBuf::from(r"C:\Users\a"));
        assert_eq!(plain(Path::new(r"\\?\UNC\server\share")), PathBuf::from(r"\\server\share"));
        assert_eq!(plain(Path::new("/home/a")), PathBuf::from("/home/a"));
    }
}
