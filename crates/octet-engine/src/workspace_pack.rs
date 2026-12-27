//! Safe cross-platform workspace packing for `server_sync`.
//!
//! Walks a thread's working folder, skips symlinks, Octet's own home folder,
//! `.env*` secret files, heavy build/VCS artifacts, and any user-requested
//! exclusions, and writes a standard POSIX USTAR `.tar.gz` archive (with
//! USTAR `prefix` splitting up to 255 bytes and GNU LongName `'L'` headers
//! for longer paths) into `<octet home>/tmp/sync-<uuid>.tar.gz`.
//!
//! Strict file-count, uncompressed-size, and compressed-size limits prevent
//! runaway memory or disk use, and the returned [`PackedArchive`] removes its
//! temporary archive automatically on drop.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use flate2::write::GzEncoder;
use flate2::Compression;

/// Maximum compressed `.tar.gz` archive size (100 MiB).
pub const MAX_SYNC_BYTES: u64 = 100 * 1024 * 1024;
/// Maximum total uncompressed file bytes packed into one archive (500 MiB).
pub const MAX_SYNC_UNCOMPRESSED_BYTES: u64 = 500 * 1024 * 1024;
/// Maximum number of regular files packed into one archive.
pub const MAX_SYNC_FILES: usize = 25_000;

/// Built-in directory and special file names skipped unconditionally.
pub const DEFAULT_EXCLUDED_NAMES: &[&str] = &[
    ".git",
    ".octet",
    "node_modules",
    "target",
    "dist",
    ".next",
    "build",
    "out",
    "__pycache__",
    ".venv",
    "venv",
    ".turbo",
    ".cache",
];

const TAR_BLOCK: usize = 512;
const ZERO_BLOCK: [u8; TAR_BLOCK] = [0u8; TAR_BLOCK];

/// A packed `.tar.gz` workspace archive on disk. Automatically deletes its
/// temporary file when dropped.
#[derive(Debug)]
pub struct PackedArchive {
    pub path: PathBuf,
    pub file_count: usize,
    pub archive_bytes: u64,
    pub uncompressed_bytes: u64,
    pub skipped_count: usize,
}

impl Drop for PackedArchive {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[derive(Clone, Copy, Debug)]
struct PackLimits {
    max_compressed_bytes: u64,
    max_uncompressed_bytes: u64,
    max_files: usize,
}

impl Default for PackLimits {
    fn default() -> Self {
        Self {
            max_compressed_bytes: MAX_SYNC_BYTES,
            max_uncompressed_bytes: MAX_SYNC_UNCOMPRESSED_BYTES,
            max_files: MAX_SYNC_FILES,
        }
    }
}

/// Removes a partially written temporary archive if packing fails or panics.
struct TempFileGuard {
    path: Option<PathBuf>,
}

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    fn disarm(mut self) -> PathBuf {
        self.path.take().expect("temp file guard already disarmed")
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if let Some(path) = &self.path {
            let _ = fs::remove_file(path);
        }
    }
}

/// Counts compressed bytes written to disk and aborts immediately when `limit`
/// would be exceeded.
struct LimitedWriter<W> {
    inner: W,
    written: u64,
    limit: u64,
    exceeded: Arc<AtomicBool>,
}

impl<W: Write> LimitedWriter<W> {
    fn new(inner: W, limit: u64, exceeded: Arc<AtomicBool>) -> Self {
        Self { inner, written: 0, limit, exceeded }
    }
}

impl<W: Write> Write for LimitedWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.written.saturating_add(buf.len() as u64) > self.limit {
            self.exceeded.store(true, Ordering::Relaxed);
            return Err(io::Error::other("compressed archive limit exceeded"));
        }
        let n = self.inner.write(buf)?;
        self.written += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Pack `work_dir` into a `.tar.gz` archive under `<octet_home>/tmp/`.
pub fn pack_workspace(
    work_dir: &Path,
    octet_home: &Path,
    extra_excludes: &[String],
) -> Result<PackedArchive, String> {
    pack_workspace_with_limits(work_dir, octet_home, extra_excludes, PackLimits::default())
}

fn pack_workspace_with_limits(
    work_dir: &Path,
    octet_home: &Path,
    extra_excludes: &[String],
    limits: PackLimits,
) -> Result<PackedArchive, String> {
    let root = fs::canonicalize(work_dir).map_err(|_| "This thread's folder is not there.".to_string())?;
    if !root.is_dir() {
        return Err("This thread's folder is not a directory.".to_string());
    }
    let home = fs::canonicalize(octet_home).unwrap_or_else(|_| octet_home.to_path_buf());
    let patterns = parse_excludes(extra_excludes);

    let (mut files, skipped_count) = collect_files(work_dir, &root, &home, &patterns, limits.max_files)?;
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let tmp_dir = octet_home.join("tmp");
    fs::create_dir_all(&tmp_dir)
        .map_err(|err| format!("Octet could not prepare its temporary folder: {err}"))?;
    let archive_path = tmp_dir.join(format!("sync-{}.tar.gz", uuid::Uuid::new_v4()));
    let guard = TempFileGuard::new(archive_path.clone());
    let file = create_private_file(&archive_path)
        .map_err(|err| format!("Octet could not create the sync archive: {err}"))?;

    let exceeded = Arc::new(AtomicBool::new(false));
    let limited = LimitedWriter::new(BufWriter::new(file), limits.max_compressed_bytes, exceeded.clone());
    let mut gz = GzEncoder::new(limited, Compression::default());

    let mut uncompressed_bytes = 0u64;
    let mut buf = vec![0u8; 64 * 1024];

    for (rel, real) in &files {
        let added =
            write_tar_entry(&mut gz, rel, real, uncompressed_bytes, limits, &mut buf).map_err(|err| {
                if exceeded.load(Ordering::Relaxed) {
                    compressed_limit_message(limits.max_compressed_bytes)
                } else {
                    err
                }
            })?;
        uncompressed_bytes += added;
    }

    // Standard POSIX tar end-of-archive marker: two 512-byte zero blocks.
    if let Err(err) = gz.write_all(&ZERO_BLOCK).and_then(|()| gz.write_all(&ZERO_BLOCK)) {
        return Err(if exceeded.load(Ordering::Relaxed) {
            compressed_limit_message(limits.max_compressed_bytes)
        } else {
            format!("Octet could not finish writing the sync archive: {err}")
        });
    }

    let mut limited = match gz.finish() {
        Ok(limited) => limited,
        Err(err) => {
            return Err(if exceeded.load(Ordering::Relaxed) {
                compressed_limit_message(limits.max_compressed_bytes)
            } else {
                format!("Octet could not finish compressing the sync archive: {err}")
            });
        }
    };
    limited.flush().map_err(|err| {
        if exceeded.load(Ordering::Relaxed) {
            compressed_limit_message(limits.max_compressed_bytes)
        } else {
            format!("Octet could not save the sync archive: {err}")
        }
    })?;
    let archive_bytes = limited.written;
    drop(limited);

    let path = guard.disarm();
    Ok(PackedArchive { path, file_count: files.len(), archive_bytes, uncompressed_bytes, skipped_count })
}

fn compressed_limit_message(limit: u64) -> String {
    format!(
        "This workspace archive is larger than {} compressed. Pass `exclude` to skip large assets or build outputs.",
        format_limit(limit)
    )
}

fn uncompressed_limit_message(limit: u64) -> String {
    format!(
        "This workspace has more than {} of files to sync. Pass `exclude` to skip large assets or build outputs.",
        format_limit(limit)
    )
}

fn format_limit(bytes: u64) -> String {
    const MIB: u64 = 1024 * 1024;
    if bytes >= MIB && bytes.is_multiple_of(MIB) {
        format!("{} MB", bytes / MIB)
    } else {
        format!("{bytes} bytes")
    }
}

fn create_private_file(path: &Path) -> io::Result<File> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
}

// ───────────────────────── exclusions & walking ─────────────────────────

#[derive(Debug, Clone)]
struct ExcludePattern {
    pattern: String,
    has_slash: bool,
    has_wildcard: bool,
}

fn parse_excludes(raw: &[String]) -> Vec<ExcludePattern> {
    raw.iter()
        .filter_map(|entry| {
            let normalized = entry.trim().replace('\\', "/");
            let normalized = normalized.trim_start_matches("./").trim_matches('/');
            if normalized.is_empty() {
                return None;
            }
            Some(ExcludePattern {
                has_slash: normalized.contains('/'),
                has_wildcard: normalized.contains('*') || normalized.contains('?'),
                pattern: normalized.to_string(),
            })
        })
        .collect()
}

fn is_default_excluded(rel: &str, is_dir: bool) -> bool {
    for component in rel.split('/') {
        if DEFAULT_EXCLUDED_NAMES.contains(&component) {
            return true;
        }
    }
    if !is_dir {
        if let Some(name) = rel.rsplit('/').next() {
            let lower = name.to_ascii_lowercase();
            if lower == ".env" || lower.starts_with(".env.") || lower == ".envrc" || lower.ends_with(".log") {
                return true;
            }
        }
    }
    false
}

fn matches_user_exclude(rel: &str, patterns: &[ExcludePattern]) -> bool {
    for pat in patterns {
        if pat.has_slash {
            if pat.has_wildcard {
                if wildcard_match(&pat.pattern, rel) {
                    return true;
                }
                // Also match any ancestor directory prefix (e.g. `data/cache*` matches `data/cache1/a`).
                for (idx, ch) in rel.char_indices() {
                    if ch == '/' && wildcard_match(&pat.pattern, &rel[..idx]) {
                        return true;
                    }
                }
            } else if rel == pat.pattern
                || (rel.len() > pat.pattern.len()
                    && rel.starts_with(&pat.pattern)
                    && rel.as_bytes()[pat.pattern.len()] == b'/')
            {
                return true;
            }
        } else if pat.has_wildcard {
            if rel.split('/').any(|comp| wildcard_match(&pat.pattern, comp)) {
                return true;
            }
        } else if rel.split('/').any(|comp| comp == pat.pattern) {
            return true;
        }
    }
    false
}

fn is_excluded(rel: &str, is_dir: bool, patterns: &[ExcludePattern]) -> bool {
    is_default_excluded(rel, is_dir) || matches_user_exclude(rel, patterns)
}

/// Linear-time glob matcher supporting `*` (0+ chars) and `?` (1 char).
fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_pi, mut star_ti) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            pi += 1;
            star_ti = ti;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn is_inside_octet_home(real: &Path, root: &Path, home: &Path) -> bool {
    if real.starts_with(home.join("keys"))
        || real.starts_with(home.join("profiles"))
        || real.starts_with(home.join("tmp"))
    {
        return true;
    }
    real.starts_with(home) && !root.starts_with(home)
}

fn validate_rel_path(rel: &str) -> bool {
    if rel.is_empty()
        || rel.starts_with('/')
        || rel.ends_with('/')
        || rel.contains('\\')
        || rel.contains('\0')
    {
        return false;
    }
    rel.split('/').all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

/// Discover workspace files using `git ls-files` when inside a git worktree
/// (so `.gitignore` is respected accurately), falling back to a safe
/// `std::fs::read_dir` walk for non-git folders. Built-in exclusions, user
/// `exclude` patterns, symlink refusal, and canonical workspace containment
/// are enforced in both paths.
fn collect_files(
    raw_work_dir: &Path,
    root: &Path,
    home: &Path,
    patterns: &[ExcludePattern],
    max_files: usize,
) -> Result<(Vec<(String, PathBuf)>, usize), String> {
    if let Some(git_entries) = git_list_files(raw_work_dir) {
        return filter_git_entries(root, home, git_entries, patterns, max_files);
    }
    walk_dir_files(root, home, patterns, max_files)
}

fn git_list_files(raw_work_dir: &Path) -> Option<Vec<Vec<u8>>> {
    // Pass the non-canonical `raw_work_dir` because Git for Windows can reject
    // `\\?\` extended-length paths in `-C`.
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(raw_work_dir)
        .args(["ls-files", "--cached", "--others", "--exclude-standard", "-z"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for dir in DEFAULT_EXCLUDED_NAMES {
        cmd.arg(format!("--exclude={dir}"));
    }
    octet_core::proc::own_group(&mut cmd);
    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let entries = output
        .stdout
        .split(|&b| b == 0)
        .filter(|slice| !slice.is_empty())
        .map(|slice| slice.to_vec())
        .collect();
    Some(entries)
}

fn filter_git_entries(
    root: &Path,
    home: &Path,
    entries: Vec<Vec<u8>>,
    patterns: &[ExcludePattern],
    max_files: usize,
) -> Result<(Vec<(String, PathBuf)>, usize), String> {
    let mut files = Vec::new();
    let mut skipped = 0usize;
    let mut verified_dirs: HashSet<PathBuf> = HashSet::new();
    let mut seen_rel: HashSet<String> = HashSet::new();

    for raw in entries {
        let Ok(rel_str) = std::str::from_utf8(&raw) else {
            skipped += 1;
            continue;
        };
        let rel = rel_str.replace('\\', "/");
        if !validate_rel_path(&rel) {
            skipped += 1;
            continue;
        }
        if !seen_rel.insert(rel.clone()) {
            continue;
        }
        if is_excluded(&rel, false, patterns) {
            skipped += 1;
            continue;
        }
        match has_symlink_ancestor(root, &rel, &mut verified_dirs) {
            Ok(true) => {
                skipped += 1;
                continue;
            }
            Ok(false) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => {
                skipped += 1;
                continue;
            }
        }
        let full = join_rel(root, &rel);
        let meta = match fs::symlink_metadata(&full) {
            Ok(meta) => meta,
            // Tracked file deleted in working tree: ignore cleanly.
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => {
                skipped += 1;
                continue;
            }
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            skipped += 1;
            continue;
        }
        let Ok(real) = fs::canonicalize(&full) else {
            skipped += 1;
            continue;
        };
        if !real.starts_with(root) || is_inside_octet_home(&real, root, home) {
            skipped += 1;
            continue;
        }
        if files.len() >= max_files {
            return Err(format!(
                "This workspace has more than {max_files} files to sync. Pass `exclude` to skip large folders."
            ));
        }
        files.push((rel, real));
    }

    Ok((files, skipped))
}

fn has_symlink_ancestor(
    root: &Path,
    rel: &str,
    verified_dirs: &mut HashSet<PathBuf>,
) -> Result<bool, io::Error> {
    let mut current = root.to_path_buf();
    let parts: Vec<&str> = rel.split('/').collect();
    for dir in &parts[..parts.len().saturating_sub(1)] {
        current.push(dir);
        if verified_dirs.contains(&current) {
            continue;
        }
        let meta = fs::symlink_metadata(&current)?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Ok(true);
        }
        verified_dirs.insert(current.clone());
    }
    Ok(false)
}

fn join_rel(root: &Path, rel: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    for part in rel.split('/') {
        path.push(part);
    }
    path
}

fn walk_dir_files(
    root: &Path,
    home: &Path,
    patterns: &[ExcludePattern],
    max_files: usize,
) -> Result<(Vec<(String, PathBuf)>, usize), String> {
    let mut files = Vec::new();
    let mut skipped = 0usize;
    let mut stack: Vec<(PathBuf, String)> = vec![(root.to_path_buf(), String::new())];

    while let Some((dir, prefix)) = stack.pop() {
        let entries =
            fs::read_dir(&dir).map_err(|err| format!("Octet could not read `{}`: {err}", dir.display()))?;
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(_) => {
                    skipped += 1;
                    continue;
                }
            };
            let Ok(name) = entry.file_name().into_string() else {
                skipped += 1;
                continue;
            };
            let rel = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
            if !validate_rel_path(&rel) {
                skipped += 1;
                continue;
            }
            let Ok(ft) = entry.file_type() else {
                skipped += 1;
                continue;
            };
            if ft.is_symlink() {
                skipped += 1;
                continue;
            }
            let path = entry.path();
            if ft.is_dir() {
                if is_excluded(&rel, true, patterns) {
                    skipped += 1;
                    continue;
                }
                let Ok(real) = fs::canonicalize(&path) else {
                    skipped += 1;
                    continue;
                };
                if !real.starts_with(root) || is_inside_octet_home(&real, root, home) {
                    skipped += 1;
                    continue;
                }
                stack.push((real, rel));
                continue;
            }
            if !ft.is_file() {
                skipped += 1;
                continue;
            }
            if is_excluded(&rel, false, patterns) {
                skipped += 1;
                continue;
            }
            let Ok(real) = fs::canonicalize(&path) else {
                skipped += 1;
                continue;
            };
            if !real.starts_with(root) || is_inside_octet_home(&real, root, home) {
                skipped += 1;
                continue;
            }
            if files.len() >= max_files {
                return Err(format!(
                    "This workspace has more than {max_files} files to sync. Pass `exclude` to skip large folders."
                ));
            }
            files.push((rel, real));
        }
    }

    Ok((files, skipped))
}

// ───────────────────────── POSIX USTAR + GNU LongName tar writer ─────────────────────────

fn write_tar_entry<W: Write>(
    writer: &mut W,
    rel: &str,
    real: &Path,
    uncompressed_so_far: u64,
    limits: PackLimits,
    buf: &mut [u8],
) -> Result<u64, String> {
    if !validate_rel_path(rel) {
        return Err(format!("Refused unsafe archive path `{rel}`."));
    }
    let mut file = File::open(real).map_err(|err| format!("Octet could not read `{rel}`: {err}"))?;
    let meta = file.metadata().map_err(|err| format!("Octet could not inspect `{rel}`: {err}"))?;
    let len = meta.len();
    if uncompressed_so_far.saturating_add(len) > limits.max_uncompressed_bytes {
        return Err(uncompressed_limit_message(limits.max_uncompressed_bytes));
    }
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);

    // Read the first chunk before emitting the header so Windows can detect
    // `#!` scripts for `0755` without reopening the file.
    let first_want = (len as usize).min(buf.len());
    let first_read = read_chunk(&mut file, &mut buf[..first_want])
        .map_err(|err| format!("Octet could not read `{rel}`: {err}"))?;
    if first_read == 0 && len > 0 {
        return Err(format!("`{rel}` changed while Octet was packing the workspace. Try again."));
    }

    let mode = file_mode(&meta, &buf[..first_read]);

    write_entry_headers(writer, rel, mode, len, mtime)
        .map_err(|err| format!("Octet could not write `{rel}` to the sync archive: {err}"))?;

    if first_read > 0 {
        writer
            .write_all(&buf[..first_read])
            .map_err(|err| format!("Octet could not write `{rel}` to the sync archive: {err}"))?;
    }

    let mut written = first_read as u64;
    while written < len {
        let want = ((len - written) as usize).min(buf.len());
        let n = read_chunk(&mut file, &mut buf[..want])
            .map_err(|err| format!("Octet could not read `{rel}`: {err}"))?;
        if n == 0 {
            return Err(format!("`{rel}` changed while Octet was packing the workspace. Try again."));
        }
        writer
            .write_all(&buf[..n])
            .map_err(|err| format!("Octet could not write `{rel}` to the sync archive: {err}"))?;
        written += n as u64;
    }

    let pad = (TAR_BLOCK - (len as usize % TAR_BLOCK)) % TAR_BLOCK;
    if pad > 0 {
        writer
            .write_all(&ZERO_BLOCK[..pad])
            .map_err(|err| format!("Octet could not pad `{rel}` in the sync archive: {err}"))?;
    }

    Ok(len)
}

fn read_chunk(file: &mut File, dst: &mut [u8]) -> io::Result<usize> {
    if dst.is_empty() {
        return Ok(0);
    }
    loop {
        match file.read(dst) {
            Ok(n) => return Ok(n),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
}

fn file_mode(meta: &fs::Metadata, first_bytes: &[u8]) -> u32 {
    #[cfg(unix)]
    {
        let _ = first_bytes;
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 != 0 {
            0o755
        } else {
            0o644
        }
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        if first_bytes.starts_with(b"#!") {
            0o755
        } else {
            0o644
        }
    }
}

fn write_entry_headers<W: Write>(
    writer: &mut W,
    rel: &str,
    mode: u32,
    size: u64,
    mtime: u64,
) -> io::Result<()> {
    if rel.len() <= 100 {
        let header = build_ustar_header("", rel, mode, size, mtime, b'0');
        return writer.write_all(&header);
    }
    if let Some((prefix, name)) = split_ustar_path(rel) {
        let header = build_ustar_header(prefix, name, mode, size, mtime, b'0');
        return writer.write_all(&header);
    }
    // Path cannot fit in USTAR prefix+name (total > 256 bytes or filename > 100 bytes):
    // emit a GNU LongName (`'L'`) header followed by the file's USTAR header.
    let long_len = rel.len() + 1; // NUL-terminated path payload.
    let long_header = build_ustar_header("", "././@LongLink", 0, long_len as u64, 0, b'L');
    writer.write_all(&long_header)?;
    writer.write_all(rel.as_bytes())?;
    writer.write_all(&[0u8])?;
    let pad = (TAR_BLOCK - (long_len % TAR_BLOCK)) % TAR_BLOCK;
    if pad > 0 {
        writer.write_all(&ZERO_BLOCK[..pad])?;
    }
    let fallback_name = truncate_utf8_bytes(rel, 100);
    let file_header = build_ustar_header("", fallback_name, mode, size, mtime, b'0');
    writer.write_all(&file_header)
}

/// Split `path` on `/` into `(prefix, name)` where `prefix.len() <= 155` and
/// `name.len() <= 100` (POSIX USTAR limits).
fn split_ustar_path(path: &str) -> Option<(&str, &str)> {
    if path.len() <= 100 || path.len() > 256 {
        return None;
    }
    for (idx, _) in path.rmatch_indices('/') {
        if idx > 0 && idx <= 155 {
            let rest = &path[idx + 1..];
            if !rest.is_empty() && rest.len() <= 100 {
                return Some((&path[..idx], rest));
            }
        }
    }
    None
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn build_ustar_header(
    prefix: &str,
    name: &str,
    mode: u32,
    size: u64,
    mtime: u64,
    typeflag: u8,
) -> [u8; TAR_BLOCK] {
    let mut header = [0u8; TAR_BLOCK];
    let name_bytes = name.as_bytes();
    header[..name_bytes.len().min(100)].copy_from_slice(&name_bytes[..name_bytes.len().min(100)]);
    write_octal(&mut header[100..108], u64::from(mode));
    header[108..116].copy_from_slice(b"0000000\0");
    header[116..124].copy_from_slice(b"0000000\0");
    write_octal(&mut header[124..136], size);
    write_octal(&mut header[136..148], mtime.min(0o77_777_777_777));
    header[148..156].copy_from_slice(b"        ");
    header[156] = typeflag;
    header[257..263].copy_from_slice(b"ustar\0");
    header[263..265].copy_from_slice(b"00");
    header[329..337].copy_from_slice(b"0000000\0");
    header[337..345].copy_from_slice(b"0000000\0");
    let prefix_bytes = prefix.as_bytes();
    header[345..345 + prefix_bytes.len().min(155)]
        .copy_from_slice(&prefix_bytes[..prefix_bytes.len().min(155)]);

    let checksum: u32 = header.iter().map(|&b| u32::from(b)).sum();
    let check_str = format!("{checksum:06o}\0 ");
    header[148..156].copy_from_slice(check_str.as_bytes());
    header
}

fn write_octal(slot: &mut [u8], value: u64) {
    let digits = slot.len() - 1;
    let formatted = format!("{value:0digits$o}\0");
    slot.copy_from_slice(formatted.as_bytes());
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use flate2::read::GzDecoder;

    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "octet-pack-{name}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    /// Minimal POSIX USTAR + GNU LongName (`'L'`) reader for verifying our
    /// packed `.tar.gz` archives byte-for-byte in tests.
    fn decode_tar_gz(path: &Path) -> BTreeMap<String, (u32, Vec<u8>)> {
        let file = File::open(path).unwrap();
        let mut decoder = GzDecoder::new(file);
        let mut raw = Vec::new();
        decoder.read_to_end(&mut raw).unwrap();
        assert_eq!(raw.len() % TAR_BLOCK, 0, "tar stream must be 512-byte aligned");

        let mut entries = BTreeMap::new();
        let mut pos = 0usize;
        let mut pending_long_name: Option<String> = None;

        while pos + TAR_BLOCK <= raw.len() {
            let header = &raw[pos..pos + TAR_BLOCK];
            pos += TAR_BLOCK;
            if header.iter().all(|&b| b == 0) {
                break;
            }
            // Verify USTAR checksum.
            let stored_cksum = parse_octal(&header[148..156]).unwrap() as u32;
            let mut copy = [0u8; TAR_BLOCK];
            copy.copy_from_slice(header);
            copy[148..156].copy_from_slice(b"        ");
            let calc: u32 = copy.iter().map(|&b| u32::from(b)).sum();
            assert_eq!(stored_cksum, calc, "tar header checksum mismatch");

            let name = cstr(&header[0..100]);
            let prefix = cstr(&header[345..500]);
            let mode = parse_octal(&header[100..108]).unwrap() as u32;
            let size = parse_octal(&header[124..136]).unwrap() as usize;
            let typeflag = header[156];

            let data = raw[pos..pos + size].to_vec();
            let padded = size.div_ceil(TAR_BLOCK) * TAR_BLOCK;
            pos += padded;

            if typeflag == b'L' {
                let s = std::str::from_utf8(&data).unwrap().trim_end_matches('\0').to_string();
                pending_long_name = Some(s);
                continue;
            }
            assert_eq!(typeflag, b'0');
            let full_name = if let Some(long) = pending_long_name.take() {
                long
            } else if prefix.is_empty() {
                name.to_string()
            } else {
                format!("{prefix}/{name}")
            };
            entries.insert(full_name, (mode, data));
        }

        entries
    }

    fn cstr(bytes: &[u8]) -> &str {
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        std::str::from_utf8(&bytes[..end]).unwrap()
    }

    fn parse_octal(bytes: &[u8]) -> Option<u64> {
        let text = cstr(bytes).trim_matches([' ', '\0']);
        u64::from_str_radix(text, 8).ok()
    }

    #[test]
    fn packs_workspace_skips_defaults_secrets_user_excludes_and_cleans_up_on_drop() {
        let root = scratch("basic");
        let work = root.join("project");
        let home = root.join("octet-home");
        fs::create_dir_all(work.join("src")).unwrap();
        fs::create_dir_all(work.join(".git")).unwrap();
        fs::create_dir_all(work.join("node_modules/pkg")).unwrap();
        fs::create_dir_all(work.join("target/debug")).unwrap();
        fs::create_dir_all(work.join("dist")).unwrap();
        fs::create_dir_all(work.join("fixtures/heavy")).unwrap();
        fs::create_dir_all(work.join("scripts")).unwrap();

        fs::write(work.join("src/main.rs"), "fn main() {}\n").unwrap();
        fs::write(work.join("build.rs"), "fn main() { /* build script */ }\n").unwrap();
        fs::write(work.join("scripts/run.sh"), "#!/bin/sh\necho hi\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(work.join("scripts/run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
        }
        // Excluded defaults & secrets.
        fs::write(work.join(".git/config"), "[core]").unwrap();
        fs::write(work.join("node_modules/pkg/index.js"), "module.exports = 1").unwrap();
        fs::write(work.join("target/debug/app"), "bin").unwrap();
        fs::write(work.join("dist/bundle.js"), "bundle").unwrap();
        fs::write(work.join(".env"), "API_KEY=secret").unwrap();
        fs::write(work.join(".env.local"), "TOKEN=secret2").unwrap();
        fs::write(work.join("src/.env.production"), "DB=secret3").unwrap();
        fs::write(work.join("server.log"), "noisy log").unwrap();
        // User excludes.
        fs::write(work.join("fixtures/heavy/data.bin"), "huge").unwrap();
        fs::write(work.join("src/cache.sqlite"), "db").unwrap();

        let packed = pack_workspace(&work, &home, &["fixtures/heavy".into(), "*.sqlite".into()]).unwrap();
        let archive_path = packed.path.clone();
        assert!(archive_path.is_file());
        assert_eq!(packed.file_count, 3);
        assert!(packed.skipped_count >= 9, "skipped={}", packed.skipped_count);

        let entries = decode_tar_gz(&archive_path);
        let keys: Vec<&String> = entries.keys().collect();
        assert_eq!(keys, vec!["build.rs", "scripts/run.sh", "src/main.rs"]);
        assert_eq!(entries["src/main.rs"].1, b"fn main() {}\n");
        assert_eq!(entries["build.rs"].1, b"fn main() { /* build script */ }\n");
        assert_eq!(entries["scripts/run.sh"].0, 0o755);
        assert_eq!(entries["src/main.rs"].0, 0o644);

        drop(packed);
        assert!(!archive_path.exists(), "temp archive must be deleted on drop");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn handles_ustar_prefix_and_gnu_long_filenames_over_100_and_255_bytes() {
        let root = scratch("longnames");
        let work = root.join("project");
        let home = root.join("octet-home");

        // 1) > 100 bytes but <= 255 bytes -> USTAR prefix split.
        let medium_dir = work.join("packages").join("alpha_service_component").join("src").join("modules");
        fs::create_dir_all(&medium_dir).unwrap();
        let medium_rel = "packages/alpha_service_component/src/modules/very_descriptive_handler_implementation_module_for_testing_ustar.rs";
        assert!(medium_rel.len() > 100 && medium_rel.len() <= 255);
        fs::write(work.join(medium_rel), b"medium-path-ok").unwrap();

        // 2) Single filename > 100 bytes -> GNU LongName ('L') header.
        let long_file = format!("{}.txt", "a".repeat(120));
        fs::write(work.join(&long_file), b"long-filename-ok").unwrap();

        // 3) Deep path > 260 bytes (only when OS supports creating it; use moderate depth that works on Windows too).
        let packed = pack_workspace(&work, &home, &[]).unwrap();
        let entries = decode_tar_gz(&packed.path);
        assert_eq!(entries[medium_rel].1, b"medium-path-ok");
        assert_eq!(entries[&long_file].1, b"long-filename-ok");
        assert_eq!(packed.file_count, 2);

        drop(packed);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn skips_symlinks_pointing_outside_workspace() {
        let root = scratch("symlinks");
        let work = root.join("project");
        let home = root.join("octet-home");
        let outside = root.join("secret-outside.txt");
        fs::create_dir_all(&work).unwrap();
        fs::write(&outside, "TOP SECRET").unwrap();
        fs::write(work.join("ok.txt"), "hello").unwrap();

        let link = work.join("escape.txt");
        let created = {
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink(&outside, &link).is_ok()
            }
            #[cfg(windows)]
            {
                std::os::windows::fs::symlink_file(&outside, &link).is_ok()
            }
        };

        if created {
            let packed = pack_workspace(&work, &home, &[]).unwrap();
            let entries = decode_tar_gz(&packed.path);
            assert!(entries.contains_key("ok.txt"));
            assert!(!entries.contains_key("escape.txt"), "symlink must never be packed");
            assert!(packed.skipped_count >= 1);
            drop(packed);
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn skips_nested_octet_home_and_keys() {
        let root = scratch("nested-home");
        let work = root.clone();
        let home = root.join("custom-octet-home");
        fs::create_dir_all(home.join("keys")).unwrap();
        fs::write(home.join("keys").join(".server-1"), "PRIVATE").unwrap();
        fs::write(work.join("app.txt"), "safe").unwrap();

        let packed = pack_workspace(&work, &home, &[]).unwrap();
        let entries = decode_tar_gz(&packed.path);
        assert_eq!(entries.keys().cloned().collect::<Vec<_>>(), vec!["app.txt"]);
        drop(packed);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn respects_gitignore_in_git_repo_and_still_skips_tracked_secrets() {
        let root = scratch("git");
        let work = root.join("repo");
        let home = root.join("octet-home");
        fs::create_dir_all(&work).unwrap();

        let git_ok = Command::new("git")
            .arg("init")
            .arg(&work)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !git_ok {
            let _ = fs::remove_dir_all(&root);
            return;
        }

        fs::write(work.join(".gitignore"), "ignored_dir/\n*.tmp\n").unwrap();
        fs::create_dir_all(work.join("ignored_dir")).unwrap();
        fs::write(work.join("ignored_dir/skip.txt"), "nope").unwrap();
        fs::write(work.join("scratch.tmp"), "nope").unwrap();
        fs::write(work.join("kept.rs"), "fn ok() {}").unwrap();
        fs::write(work.join(".env"), "SECRET=1").unwrap();

        // Force-add `.env` to git index to confirm built-in secret exclusion still wins.
        let _ = Command::new("git")
            .arg("-C")
            .arg(&work)
            .args(["add", "-f", ".env", ".gitignore", "kept.rs"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();

        let packed = pack_workspace(&work, &home, &[]).unwrap();
        let entries = decode_tar_gz(&packed.path);
        assert!(entries.contains_key("kept.rs"));
        assert!(entries.contains_key(".gitignore"));
        assert!(!entries.contains_key("ignored_dir/skip.txt"));
        assert!(!entries.contains_key("scratch.tmp"));
        assert!(!entries.contains_key(".env"), "tracked .env must still be excluded");
        drop(packed);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn enforces_file_count_uncompressed_and_compressed_caps_and_cleans_up() {
        let root = scratch("limits");
        let work = root.join("project");
        let home = root.join("octet-home");
        fs::create_dir_all(&work).unwrap();
        fs::write(work.join("a.txt"), "hello world").unwrap();
        fs::write(work.join("b.txt"), "second file").unwrap();

        // File count limit.
        let err = pack_workspace_with_limits(
            &work,
            &home,
            &[],
            PackLimits {
                max_compressed_bytes: 1024 * 1024,
                max_uncompressed_bytes: 1024 * 1024,
                max_files: 1,
            },
        )
        .unwrap_err();
        assert!(err.contains("more than 1 files"), "{err}");

        // Uncompressed byte limit.
        let err = pack_workspace_with_limits(
            &work,
            &home,
            &[],
            PackLimits { max_compressed_bytes: 1024 * 1024, max_uncompressed_bytes: 10, max_files: 100 },
        )
        .unwrap_err();
        assert!(err.contains("more than 10 bytes"), "{err}");

        // Compressed byte limit (tar header + gzip header is > 20 bytes).
        let err = pack_workspace_with_limits(
            &work,
            &home,
            &[],
            PackLimits { max_compressed_bytes: 20, max_uncompressed_bytes: 1024 * 1024, max_files: 100 },
        )
        .unwrap_err();
        assert!(err.contains("larger than 20 bytes compressed"), "{err}");

        // No leaked temp files under `<home>/tmp`.
        let leftover: Vec<_> =
            fs::read_dir(home.join("tmp")).into_iter().flatten().filter_map(Result::ok).collect();
        assert!(leftover.is_empty(), "temp files leaked: {leftover:?}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn gnu_long_name_works_for_paths_over_256_bytes() {
        let mut out = Vec::new();
        let deep = format!("{}/file.rs", "segment123456789".repeat(18));
        assert!(deep.len() > 260);
        assert!(split_ustar_path(&deep).is_none());
        write_entry_headers(&mut out, &deep, 0o644, 5, 1_700_000_000).unwrap();
        out.extend_from_slice(b"hello");
        out.resize(out.len() + (TAR_BLOCK - 5), 0);
        out.extend_from_slice(&ZERO_BLOCK);
        out.extend_from_slice(&ZERO_BLOCK);

        let root = scratch("deep-long");
        let gz_path = root.join("deep.tar.gz");
        let mut enc = GzEncoder::new(File::create(&gz_path).unwrap(), Compression::default());
        enc.write_all(&out).unwrap();
        enc.finish().unwrap();

        let entries = decode_tar_gz(&gz_path);
        assert_eq!(entries[&deep].1, b"hello");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn wildcard_matching_handles_globs() {
        assert!(wildcard_match("*.log", "debug.log"));
        assert!(wildcard_match("*.sqlite*", "data.sqlite-wal"));
        assert!(wildcard_match("test_?.rs", "test_1.rs"));
        assert!(!wildcard_match("test_?.rs", "test_12.rs"));
        assert!(wildcard_match("a/*/c", "a/bbb/c"));
    }

    #[test]
    fn system_tar_extracts_packed_archive_with_long_names_when_available() {
        let tar_available = Command::new("tar")
            .arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !tar_available {
            return;
        }
        let root = scratch("real-tar");
        let work = root.join("project");
        let home = root.join("octet-home");
        let dest = root.join("extracted");
        fs::create_dir_all(work.join("src")).unwrap();
        fs::create_dir_all(&dest).unwrap();
        fs::write(work.join("src/hello.txt"), "hello remote compute\n").unwrap();
        let long_name = format!("{}.txt", "longname_".repeat(14));
        assert!(long_name.len() > 100);
        fs::write(work.join(&long_name), "long content").unwrap();

        let packed = pack_workspace(&work, &home, &[]).unwrap();
        let status = Command::new("tar")
            .args(["-xzf"])
            .arg(&packed.path)
            .arg("-C")
            .arg(&dest)
            .stdin(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "system tar failed to extract packed archive");
        assert_eq!(fs::read_to_string(dest.join("src/hello.txt")).unwrap(), "hello remote compute\n");
        assert_eq!(fs::read_to_string(dest.join(&long_name)).unwrap(), "long content");

        drop(packed);
        let _ = fs::remove_dir_all(&root);
    }
}
