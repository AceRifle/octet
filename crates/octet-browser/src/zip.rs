//! Unpacking a zip archive: only what Google's "Chrome for Testing" archives
//! use (entries stored as they are or deflated, no encryption), read from
//! the archive's own table of contents.
//!
//! Nothing lands outside the folder it is unpacked into: an entry whose
//! name is absolute, has a drive letter or a `:`, a `\`, a `..` or `.` part,
//! an empty part, or (on Windows) a name Windows treats specially, is
//! refused, and so is any link. Each file's size and CRC-32 are checked as
//! it is written. On Linux a file keeps the permission to run that the
//! archive gives it (when it was made on a Unix system); nothing else of the
//! archive's permissions is taken (no setuid, no setgid).

use std::fs::File;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Why an archive could not be unpacked.
#[derive(Debug)]
pub enum ZipError {
    /// The archive is not one this reader understands, or is damaged.
    Bad(String),
    /// An entry would land outside the folder, or is a link.
    Unsafe(String),
    /// Writing failed.
    Io(io::Error),
    /// It was asked to stop.
    Cancelled,
}

impl From<io::Error> for ZipError {
    fn from(err: io::Error) -> Self {
        ZipError::Io(err)
    }
}

/// One entry of the archive's table of contents.
#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    method: u16,
    crc: u32,
    compressed: u64,
    pub size: u64,
    local: u64,
    /// The Unix mode, when the archive was made on a Unix system.
    pub mode: Option<u32>,
}

impl Entry {
    pub fn is_dir(&self) -> bool {
        self.name.ends_with('/')
    }
}

/// The most an archive may unpack to (its table says how much): 4 GB.
const MOST: u64 = 4_000_000_000;
const EOCD: u32 = 0x0605_4b50;
const ZIP64_LOCATOR: u32 = 0x0706_4b50;
const ZIP64_EOCD: u32 = 0x0606_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const LOCAL: u32 = 0x0403_4b50;
const S_IFMT: u32 = 0o170_000;
const S_IFLNK: u32 = 0o120_000;
const S_IFDIR: u32 = 0o040_000;

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    let mut eight = [0u8; 8];
    eight.copy_from_slice(&bytes[at..at + 8]);
    u64::from_le_bytes(eight)
}

fn bad(why: &str) -> ZipError {
    ZipError::Bad(why.to_string())
}

/// The archive's table of contents.
pub fn entries(file: &mut File) -> Result<Vec<Entry>, ZipError> {
    let length = file.seek(SeekFrom::End(0))?;
    // The end record is in the last 22 bytes plus at most 65535 of comment.
    let tail_length = length.min(22 + 65_535) as usize;
    if tail_length < 22 {
        return Err(bad("it is too short to be an archive"));
    }
    let tail_start = length - tail_length as u64;
    let mut tail = vec![0u8; tail_length];
    file.seek(SeekFrom::Start(tail_start))?;
    file.read_exact(&mut tail)?;
    let at = (0..=tail_length - 22)
        .rev()
        .find(|&at| u32_at(&tail, at) == EOCD)
        .ok_or_else(|| bad("it has no table of contents"))?;
    let mut count = u64::from(u16_at(&tail, at + 10));
    let mut size = u64::from(u32_at(&tail, at + 12));
    let mut offset = u64::from(u32_at(&tail, at + 16));
    if u16_at(&tail, at + 4) != 0 || u16_at(&tail, at + 6) != 0 {
        return Err(bad("it is split over several files"));
    }
    if count == 0xFFFF || size == 0xFFFF_FFFF || offset == 0xFFFF_FFFF {
        // ZIP64: the real numbers are in another record, named by a locator
        // just before the end record.
        if at < 20 || u32_at(&tail, at - 20) != ZIP64_LOCATOR {
            return Err(bad("its table of contents cannot be found"));
        }
        let record = u64_at(&tail, at - 20 + 8);
        let mut fixed = [0u8; 56];
        file.seek(SeekFrom::Start(record))?;
        file.read_exact(&mut fixed)?;
        if u32_at(&fixed, 0) != ZIP64_EOCD {
            return Err(bad("its table of contents cannot be found"));
        }
        count = u64_at(&fixed, 32);
        size = u64_at(&fixed, 40);
        offset = u64_at(&fixed, 48);
    }
    if offset.checked_add(size).is_none_or(|end| end > length) || size > 64 * 1024 * 1024 {
        return Err(bad("its table of contents does not fit in it"));
    }
    let mut table = vec![0u8; size as usize];
    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(&mut table)?;
    let mut list = Vec::new();
    let mut at = 0usize;
    let mut total = 0u64;
    for _ in 0..count {
        if at + 46 > table.len() || u32_at(&table, at) != CENTRAL {
            return Err(bad("its table of contents is damaged"));
        }
        let made_on = (u16_at(&table, at + 4) >> 8) as u8;
        let flags = u16_at(&table, at + 8);
        let method = u16_at(&table, at + 10);
        let crc = u32_at(&table, at + 16);
        let mut compressed = u64::from(u32_at(&table, at + 20));
        let mut unpacked = u64::from(u32_at(&table, at + 24));
        let name_length = usize::from(u16_at(&table, at + 28));
        let extra_length = usize::from(u16_at(&table, at + 30));
        let comment_length = usize::from(u16_at(&table, at + 32));
        let external = u32_at(&table, at + 38);
        let mut local = u64::from(u32_at(&table, at + 42));
        let next = at + 46 + name_length + extra_length + comment_length;
        if next > table.len() {
            return Err(bad("its table of contents is damaged"));
        }
        let name = std::str::from_utf8(&table[at + 46..at + 46 + name_length])
            .map_err(|_| ZipError::Unsafe("an entry's name is not readable text".into()))?
            .to_string();
        // ZIP64 sizes and offset, in the order the fields that need them come.
        let mut extra = &table[at + 46 + name_length..at + 46 + name_length + extra_length];
        while extra.len() >= 4 {
            let (id, length) = (u16_at(extra, 0), usize::from(u16_at(extra, 2)));
            if 4 + length > extra.len() {
                break;
            }
            if id == 0x0001 {
                let mut field = &extra[4..4 + length];
                let mut take = |value: &mut u64, marker: u64| {
                    if *value == marker && field.len() >= 8 {
                        *value = u64_at(field, 0);
                        field = &field[8..];
                    }
                };
                take(&mut unpacked, 0xFFFF_FFFF);
                take(&mut compressed, 0xFFFF_FFFF);
                take(&mut local, 0xFFFF_FFFF);
            }
            extra = &extra[4 + length..];
        }
        if flags & 1 != 0 {
            return Err(bad("it is encrypted"));
        }
        if method != 0 && method != 8 {
            return Err(bad("it is packed in a way Octet does not unpack"));
        }
        total = total.saturating_add(unpacked);
        if total > MOST {
            return Err(bad("it would unpack to more than 4 GB"));
        }
        let mode = (made_on == 3).then_some(external >> 16).filter(|mode| *mode != 0);
        list.push(Entry { name, method, crc, compressed, size: unpacked, local, mode });
        at = next;
    }
    Ok(list)
}

/// Where an entry goes inside `into`, or why it may not be written.
pub fn place(into: &Path, entry: &Entry) -> Result<PathBuf, ZipError> {
    let refuse = |why: &str| ZipError::Unsafe(format!("the entry \"{}\" {why}", entry.name.escape_debug()));
    if let Some(mode) = entry.mode {
        if mode & S_IFMT == S_IFLNK {
            return Err(refuse("is a link"));
        }
    }
    let name = entry.name.strip_suffix('/').unwrap_or(&entry.name);
    if name.is_empty() || name.starts_with('/') {
        return Err(refuse("has no name inside the archive's folder"));
    }
    if name.contains(['\\', ':', '\0']) || name.chars().any(char::is_control) {
        return Err(refuse("has a character that is not allowed in a name"));
    }
    let mut path = into.to_path_buf();
    for part in name.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(refuse("would land outside the folder"));
        }
        if cfg!(windows) && windows_special(part) {
            return Err(refuse("has a name Windows does not allow"));
        }
        path.push(part);
    }
    Ok(path)
}

/// A name Windows treats as a device or changes (a trailing dot or blank).
fn windows_special(part: &str) -> bool {
    if part.ends_with('.') || part.ends_with(' ') {
        return true;
    }
    let stem = part.split('.').next().unwrap_or(part).trim_end().to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit())
}

/// Unpack the whole archive into `into` (which must not exist yet), saying
/// after each entry how many bytes are unpacked of how many. Stops at
/// `cancel`. What was written stays for the caller to remove.
pub fn unpack(
    archive: &Path,
    into: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), ZipError> {
    let mut file = File::open(archive)?;
    let list = entries(&mut file)?;
    // Every name is checked before anything is written.
    let places: Vec<PathBuf> = list.iter().map(|entry| place(into, entry)).collect::<Result<_, _>>()?;
    let total: u64 = list.iter().map(|entry| entry.size).sum();
    std::fs::create_dir(into)?;
    let mut done = 0u64;
    for (entry, path) in list.iter().zip(&places) {
        if cancel.load(Ordering::Relaxed) {
            return Err(ZipError::Cancelled);
        }
        let is_dir = entry.is_dir() || entry.mode.is_some_and(|mode| mode & S_IFMT == S_IFDIR);
        if is_dir {
            std::fs::create_dir_all(path)?;
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        write_entry(&mut file, entry, path, cancel)?;
        done += entry.size;
        progress(done, total);
    }
    Ok(())
}

fn write_entry(file: &mut File, entry: &Entry, path: &Path, cancel: &AtomicBool) -> Result<(), ZipError> {
    let mut head = [0u8; 30];
    file.seek(SeekFrom::Start(entry.local))?;
    file.read_exact(&mut head)?;
    if u32_at(&head, 0) != LOCAL {
        return Err(bad("an entry is not where its table of contents says"));
    }
    let skip = u64::from(u16_at(&head, 26)) + u64::from(u16_at(&head, 28));
    file.seek(SeekFrom::Start(entry.local + 30 + skip))?;
    let packed = (&mut *file).take(entry.compressed);
    let mut reader: Box<dyn Read> = match entry.method {
        0 => Box::new(packed),
        _ => Box::new(flate2::read::DeflateDecoder::new(packed)),
    };
    let output = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    let mut output = BufWriter::with_capacity(256 * 1024, output);
    let mut crc = crc32fast::Hasher::new();
    let mut written = 0u64;
    let mut chunk = vec![0u8; 256 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(ZipError::Cancelled);
        }
        let read = match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => read,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err)
                if err.kind() == io::ErrorKind::InvalidInput || err.kind() == io::ErrorKind::InvalidData =>
            {
                return Err(bad("an entry is damaged"))
            }
            Err(err) => return Err(err.into()),
        };
        written += read as u64;
        if written > entry.size {
            return Err(bad("an entry is longer than its table of contents says"));
        }
        crc.update(&chunk[..read]);
        output.write_all(&chunk[..read])?;
    }
    output.flush()?;
    if written != entry.size || crc.finalize() != entry.crc {
        return Err(bad("an entry is damaged"));
    }
    drop(output);
    keep_mode(path, entry.mode)?;
    Ok(())
}

#[cfg(unix)]
fn keep_mode(path: &Path, mode: Option<u32>) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    // Readable by the owner always; run where the archive says so; never
    // setuid, setgid or sticky, never writable by others.
    let mode = mode.map_or(0o644, |mode| (mode & 0o755) | 0o600);
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn keep_mode(_path: &Path, _mode: Option<u32>) -> io::Result<()> {
    Ok(())
}

/// Making small archives, for the tests (here and the helper's).
#[cfg(any(test, debug_assertions))]
pub mod testing {
    /// One entry of an archive a test makes.
    pub struct Made<'a> {
        pub name: &'a str,
        pub data: &'a [u8],
        /// Its Unix mode (the archive then says it was made on Unix).
        pub mode: Option<u32>,
        pub deflate: bool,
    }

    /// An archive with these entries, as bytes.
    pub fn archive(entries: &[Made<'_>]) -> Vec<u8> {
        use std::io::Write;
        let mut out = Vec::new();
        let mut central = Vec::new();
        for entry in entries {
            let packed = if entry.deflate {
                let mut encoder =
                    flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                encoder.write_all(entry.data).unwrap();
                encoder.finish().unwrap()
            } else {
                entry.data.to_vec()
            };
            let crc = crc32fast::hash(entry.data);
            let method: u16 = if entry.deflate { 8 } else { 0 };
            let offset = out.len() as u32;
            let name = entry.name.as_bytes();
            out.extend_from_slice(&super::LOCAL.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&[0, 0, 0, 0]);
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(packed.len() as u32).to_le_bytes());
            out.extend_from_slice(&(entry.data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name);
            out.extend_from_slice(&packed);

            let made_by: u16 = if entry.mode.is_some() { (3 << 8) | 20 } else { 20 };
            central.extend_from_slice(&super::CENTRAL.to_le_bytes());
            central.extend_from_slice(&made_by.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&method.to_le_bytes());
            central.extend_from_slice(&[0, 0, 0, 0]);
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&(packed.len() as u32).to_le_bytes());
            central.extend_from_slice(&(entry.data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&(entry.mode.unwrap_or(0) << 16).to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name);
        }
        let central_at = out.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&super::EOCD.to_le_bytes());
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&central_at.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    /// A file entry.
    pub fn file<'a>(name: &'a str, data: &'a [u8]) -> Made<'a> {
        Made { name, data, mode: None, deflate: true }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("octet-zip-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(dir: &Path, bytes: &[u8]) -> PathBuf {
        let path = dir.join("a.zip");
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn never() -> AtomicBool {
        AtomicBool::new(false)
    }

    #[test]
    fn an_archive_is_unpacked_with_its_folders_and_its_files_byte_for_byte() {
        let dir = scratch("good");
        let big: Vec<u8> = (0..300_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        let bytes = archive(&[
            Made { name: "top/", data: b"", mode: Some(0o40755), deflate: false },
            file("top/a.txt", b"hello"),
            Made { name: "top/sub/big.bin", data: &big, mode: None, deflate: false },
            Made { name: "top/run", data: b"#!/bin/sh\n", mode: Some(0o104_755), deflate: true },
        ]);
        let into = dir.join("out");
        let mut seen = Vec::new();
        unpack(&write(&dir, &bytes), &into, &never(), &mut |done, of| seen.push((done, of))).unwrap();
        assert_eq!(std::fs::read(into.join("top/a.txt")).unwrap(), b"hello");
        assert_eq!(std::fs::read(into.join("top/sub/big.bin")).unwrap(), big);
        assert_eq!(seen.last(), Some(&(300_015, 300_015)));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(into.join("top/run")).unwrap().permissions().mode() & 0o7777;
            assert_eq!(mode, 0o755, "runnable, and the setuid bit is not taken");
            let mode = std::fs::metadata(into.join("top/a.txt")).unwrap().permissions().mode() & 0o7777;
            assert_eq!(mode, 0o644);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn nothing_is_written_when_an_entry_would_land_outside_or_is_a_link() {
        let dir = scratch("outside");
        for name in [
            "../evil.txt",
            "top/../../evil.txt",
            "/etc/evil",
            "C:/evil.txt",
            "C:evil.txt",
            "top\\..\\evil.txt",
            "top//double",
            "top/./here",
            "",
        ] {
            let bytes = archive(&[file("top/fine.txt", b"fine"), file(name, b"evil")]);
            let into = dir.join("out");
            let err = unpack(&write(&dir, &bytes), &into, &never(), &mut |_, _| {}).unwrap_err();
            assert!(matches!(err, ZipError::Unsafe(_)), "{name:?}: {err:?}");
            assert!(!into.exists(), "{name:?}: nothing is unpacked once one entry is refused");
            assert!(!dir.join("evil.txt").exists());
        }
        // A link, even one that points inside.
        let bytes = archive(&[Made {
            name: "top/link",
            data: b"../../etc/passwd",
            mode: Some(0o120_777),
            deflate: false,
        }]);
        let err = unpack(&write(&dir, &bytes), &dir.join("out"), &never(), &mut |_, _| {}).unwrap_err();
        assert!(matches!(&err, ZipError::Unsafe(why) if why.contains("is a link")), "{err:?}");
        if cfg!(windows) {
            for name in ["top/CON", "top/nul.txt", "top/com1", "top/trailing.", "top/trailing "] {
                let bytes = archive(&[file(name, b"x")]);
                let err =
                    unpack(&write(&dir, &bytes), &dir.join("out"), &never(), &mut |_, _| {}).unwrap_err();
                assert!(matches!(err, ZipError::Unsafe(_)), "{name:?}: {err:?}");
            }
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_damaged_archive_is_said_to_be_damaged() {
        let dir = scratch("damaged");
        let good = archive(&[file("top/a.txt", b"hello hello hello hello")]);
        // Not an archive at all.
        let err = unpack(
            &write(&dir, b"not a zip, not at all, not even close"),
            &dir.join("o1"),
            &never(),
            &mut |_, _| {},
        )
        .unwrap_err();
        assert!(matches!(err, ZipError::Bad(_)), "{err:?}");
        // A byte of the file's data changed: its CRC-32 does not match.
        let mut changed =
            archive(&[Made { name: "top/a.txt", data: b"hello hello", mode: None, deflate: false }]);
        let at = changed.windows(5).position(|five| five == b"hello").unwrap();
        changed[at] = b'j';
        let err = unpack(&write(&dir, &changed), &dir.join("o2"), &never(), &mut |_, _| {}).unwrap_err();
        assert!(matches!(&err, ZipError::Bad(why) if why.contains("damaged")), "{err:?}");
        // Cut short.
        let err = unpack(&write(&dir, &good[..good.len() / 2]), &dir.join("o3"), &never(), &mut |_, _| {})
            .unwrap_err();
        assert!(matches!(err, ZipError::Bad(_)), "{err:?}");
        // Stopped.
        let stop = AtomicBool::new(true);
        let err = unpack(&write(&dir, &good), &dir.join("o4"), &stop, &mut |_, _| {}).unwrap_err();
        assert!(matches!(err, ZipError::Cancelled), "{err:?}");
        let _ = std::fs::remove_dir_all(dir);
    }
}
