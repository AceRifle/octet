//! Starting the browser on Linux (and other unix systems, untried).
//!
//! - Two pipes; the browser reads its descriptor 3 and writes its
//!   descriptor 4 (`--remote-debugging-pipe` with no further names).
//!   Everything else of this process is marked to close when the browser's
//!   program starts, so nothing else of ours stays open in it.
//! - The browser is the leader of a process group of its own, so that a stop
//!   reaches everything it started. When the thread that started it ends
//!   (this process going away, in any manner), Linux sends the browser
//!   `SIGKILL` (`PR_SET_PDEATHSIG`; on macOS a watch does, `EndWatch`); its
//!   helpers (zygote, renderers, GPU)
//!   end by themselves when the browser's end of their channels closes, and
//!   the browser also stops when the control pipe ends.
//! - Standard output and error go to a file in the profile folder, so that
//!   what the system says when the browser cannot start (a missing library,
//!   say) can be told.
//! - Its `TMPDIR` is a short, private folder of its own (`temp.rs`), which
//!   goes when the browser has been ended.
//! - Its processes are those of its group and those seen descending from
//!   it (one may leave the group: the group's signal does not reach it
//!   then, and it is not found by group once the browser's own process has
//!   gone). Each is known by its number and the moment it started, so that
//!   a number the system later gives another process is never taken for
//!   it. A process that has ended and only waits to be collected by its
//!   parent holds nothing and counts as gone.
//!
//! Note: `PR_SET_PDEATHSIG` fires when the *thread* that started the
//! browser ends, not the process; the browser is started from the caller's
//! thread, which on a Tokio runtime is a worker thread that lives as long as
//! the runtime.

use std::ffi::OsString;
use std::fs::File;
use std::os::fd::{FromRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::temp::Private;

pub struct Process {
    child: Mutex<Child>,
    pid: u32,
    pub(crate) pipe_values: (usize, usize),
    /// The browser's folder for temporary files, removed (by being
    /// dropped) once the browser has been ended: [`Process::kill`], which
    /// every way of stopping it ends with.
    temp: Mutex<Option<Private>>,
    /// The processes seen descending from the browser while it ran (number
    /// and start), as long as they run.
    seen: Mutex<Vec<(u32, u64)>>,
    /// The browser's log, for what Octet has to say there.
    log: PathBuf,
    /// macOS: what ends the browser when this process ends ([`EndWatch`]).
    #[cfg(target_os = "macos")]
    watch: Mutex<Option<EndWatch>>,
}

/// macOS has nothing like `PR_SET_PDEATHSIG`. A small shell of the system's
/// waits there for the end of a pipe that only this process holds the other
/// end of, and then ends the browser's whole group: however this process
/// ends, the pipe ends with it. Dropped (the browser was ended here), the
/// watch is taken back and ends nothing.
#[cfg(target_os = "macos")]
struct EndWatch {
    watcher: Child,
    _held: File,
}

#[cfg(target_os = "macos")]
impl EndWatch {
    fn of_group(group: u32) -> Option<EndWatch> {
        // (Both ends close with this process, and in every program it starts.)
        let (reads, held) = pipe().ok()?;
        // SAFETY: the descriptors were made above and are owned from here on.
        let (reads, held) = unsafe { (File::from_raw_fd(reads), File::from_raw_fd(held)) };
        // (A group of its own: what ends this process's group leaves it.)
        let watcher = Command::new("/bin/sh")
            .args(["-c", "read _; kill -KILL \"-$1\"", "octet-end-watch", &group.to_string()])
            .stdin(Stdio::from(reads))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .ok()?;
        Some(EndWatch { watcher, _held: held })
    }
}

#[cfg(target_os = "macos")]
impl Drop for EndWatch {
    fn drop(&mut self) {
        let _ = self.watcher.kill();
        let _ = self.watcher.wait();
    }
}

pub struct Ends {
    pub from_browser: File,
    pub to_browser: File,
}

fn pipe() -> Result<(RawFd, RawFd), String> {
    let mut fds = [0 as RawFd; 2];
    // SAFETY: an array of two descriptors for the call to fill; set CLOEXEC
    // on both ends portably across Linux and macOS.
    unsafe {
        if libc::pipe(fds.as_mut_ptr()) != 0 {
            return Err(format!("making a pipe failed ({})", std::io::Error::last_os_error()));
        }
        for &fd in &fds {
            let flags = libc::fcntl(fd, libc::F_GETFD);
            if flags < 0 || libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) < 0 {
                let err = std::io::Error::last_os_error();
                libc::close(fds[0]);
                libc::close(fds[1]);
                return Err(format!("making a pipe failed ({err})"));
            }
        }
    }
    Ok((fds[0], fds[1]))
}

pub fn start(
    program: &Path,
    mut args: Vec<OsString>,
    env: &[(OsString, OsString)],
    output: Option<File>,
    temp: Private,
    log: &Path,
) -> Result<(Process, Ends), String> {
    let (browser_reads, we_write) = pipe()?;
    let (we_read, browser_writes) = pipe()?;
    args.push("--remote-debugging-pipe".into());
    let parent = std::process::id() as libc::pid_t;
    let mut command = Command::new(program);
    command.args(&args).stdin(Stdio::null()).process_group(0);
    match output {
        Some(file) => {
            let copy = file.try_clone().map_err(|err| err.to_string())?;
            command.stdout(file).stderr(copy);
        }
        None => {
            command.stdout(Stdio::null()).stderr(Stdio::null());
        }
    }
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().to_ascii_uppercase().starts_with("OCTET_") {
            command.env_remove(key);
        }
    }
    command.envs(env.iter().map(|(key, value)| (key, value)));
    // SAFETY: only calls that are safe between fork and exec.
    unsafe {
        command.pre_exec(move || {
            #[cfg(target_os = "linux")]
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            // The parent may have gone before the line above.
            if libc::getppid() != parent {
                libc::_exit(1);
            }
            // Out of the way first, in case one of them is 3 or 4 already.
            let read = libc::fcntl(browser_reads, libc::F_DUPFD_CLOEXEC, 10);
            let write = libc::fcntl(browser_writes, libc::F_DUPFD_CLOEXEC, 10);
            if read < 0 || write < 0 || libc::dup2(read, 3) < 0 || libc::dup2(write, 4) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            // Everything above 4 closes when the browser's program starts.
            #[cfg(target_os = "linux")]
            let closed_fast =
                libc::syscall(libc::SYS_close_range, 5u32, u32::MAX, libc::CLOSE_RANGE_CLOEXEC) == 0;
            #[cfg(not(target_os = "linux"))]
            let closed_fast = false;
            if !closed_fast {
                for fd in 5..4096 {
                    let flags = libc::fcntl(fd, libc::F_GETFD);
                    if flags >= 0 {
                        libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
                    }
                }
            }
            Ok(())
        });
    }
    let spawned = command.spawn();
    // SAFETY: these descriptors were made above and are closed only here.
    unsafe {
        libc::close(browser_reads);
        libc::close(browser_writes);
    }
    let child = match spawned {
        Ok(child) => child,
        Err(err) => {
            // SAFETY: as above.
            unsafe {
                libc::close(we_read);
                libc::close(we_write);
            }
            return Err(match err.kind() {
                std::io::ErrorKind::NotFound => format!("{} is not there.", program.display()),
                std::io::ErrorKind::PermissionDenied => format!("{} may not be started.", program.display()),
                _ => format!("starting {} failed ({err})", program.display()),
            });
        }
    };
    // SAFETY: the descriptors are ours alone from here on.
    let ends =
        unsafe { Ends { from_browser: File::from_raw_fd(we_read), to_browser: File::from_raw_fd(we_write) } };
    let pid = child.id();
    let temp = Mutex::new(Some(temp));
    let process = Process {
        child: Mutex::new(child),
        pid,
        pipe_values: (3, 4),
        temp,
        seen: Mutex::new(Vec::new()),
        log: log.to_path_buf(),
        #[cfg(target_os = "macos")]
        watch: Mutex::new(EndWatch::of_group(pid)),
    };
    Ok((process, ends))
}

impl Process {
    pub fn id(&self) -> u32 {
        self.pid
    }

    pub fn exit_code(&self) -> Option<u32> {
        match self.child.lock().unwrap().try_wait() {
            Ok(Some(status)) => Some(status.code().map_or(1, |code| code as u32)),
            _ => None,
        }
    }

    /// End the browser and everything it started, and wait (up to
    /// [`super::KILL_WAIT`]) until none of it is left: a process told to
    /// end goes a moment later, not at once.
    pub fn kill(&self) {
        // (It is ended here: the watch has nothing left to do, and must
        // not end a later group of the same number.)
        #[cfg(target_os = "macos")]
        drop(self.watch.lock().unwrap().take());
        // What runs now is known (its helpers that left its group too).
        self.ids();
        // SAFETY: the group the browser leads; a group that is gone is harmless.
        unsafe {
            libc::killpg(self.pid as libc::pid_t, libc::SIGKILL);
        }
        let seen = self.seen.lock().unwrap().clone();
        for (pid, start) in seen {
            if stat(pid).is_some_and(|stat| stat.start == start && stat.state != 'Z') {
                // SAFETY: a signal to one process, seen descending from the
                // browser and still that one (it started at the same moment).
                unsafe {
                    libc::kill(pid as libc::pid_t, libc::SIGKILL);
                }
            }
        }
        let mut child = self.child.lock().unwrap();
        let _ = child.kill();
        let _ = child.try_wait();
        drop(child);
        let began = Instant::now();
        loop {
            // (Collects the browser's own process once it has ended.)
            let left = self.ids();
            if left.is_empty() {
                break;
            }
            if began.elapsed() >= super::KILL_WAIT {
                super::left_after_kill(&self.log, &left);
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // Nothing of the browser can write there any more (a folder that
        // is gone takes no new files), so its temporary files go now.
        drop(self.temp.lock().unwrap().take());
    }

    pub fn wait(&self, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        loop {
            if self.exit_code().is_some() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Every process of the browser that is still running: while the
    /// browser's own process runs, it and whatever descends from it (read
    /// from `/proc`); once it has ended, those of its group, and those seen
    /// descending from it before that which still run.
    pub fn ids(&self) -> Vec<u32> {
        let mut found = if self.exit_code().is_some() {
            // Its helpers may linger a moment.
            group_members(self.pid)
        } else {
            descendants(self.pid)
        };
        let mut seen = self.seen.lock().unwrap();
        for &pid in &found {
            if let Some(stat) = stat(pid) {
                if !seen.contains(&(pid, stat.start)) {
                    seen.push((pid, stat.start));
                }
            }
        }
        seen.retain(|&(pid, start)| stat(pid).is_some_and(|stat| stat.start == start && stat.state != 'Z'));
        for &(pid, _) in seen.iter() {
            if !found.contains(&pid) {
                found.push(pid);
            }
        }
        found
    }

    pub fn all_gone(&self) -> bool {
        self.ids().is_empty()
    }
}

/// What `/proc/<pid>/stat` says of a process.
struct Stat {
    state: char,
    ppid: u32,
    pgrp: u32,
    /// When it started (clock ticks since the system started).
    start: u64,
}

#[cfg(target_os = "linux")]
fn stat(pid: u32) -> Option<Stat> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // From the 3rd field on: state, ppid, pgrp, …; the 22nd is the start.
    let fields: Vec<&str> = text.rsplit_once(')')?.1.split_whitespace().collect();
    Some(Stat {
        state: fields.first()?.chars().next()?,
        ppid: fields.get(1)?.parse().ok()?,
        pgrp: fields.get(2)?.parse().ok()?,
        start: fields.get(19)?.parse().ok()?,
    })
}

/// Every process now, with what `/proc` says of it.
#[cfg(target_os = "linux")]
fn processes() -> Vec<(u32, Stat)> {
    let mut all = Vec::new();
    if let Ok(entries) = std::fs::read_dir("/proc") {
        for entry in entries.flatten() {
            let Some(pid) = entry.file_name().to_str().and_then(|name| name.parse::<u32>().ok()) else {
                continue;
            };
            if let Some(stat) = stat(pid) {
                all.push((pid, stat));
            }
        }
    }
    all
}

#[cfg(target_os = "macos")]
fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

#[cfg(target_os = "macos")]
fn stat(pid: u32) -> Option<Stat> {
    processes().into_iter().find(|(other, _)| *other == pid).map(|(_, stat)| stat)
}

#[cfg(target_os = "macos")]
fn processes() -> Vec<(u32, Stat)> {
    let Ok(output) = Command::new("/bin/ps")
        .args(["-axo", "pid=,ppid=,pgid=,state=,lstart="])
        .stdin(Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut all = Vec::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(pid), Some(ppid), Some(pgrp), Some(state)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let (Ok(pid), Ok(ppid), Ok(pgrp)) = (pid.parse(), ppid.parse(), pgrp.parse()) else {
            continue;
        };
        let lstart: String = parts.collect::<Vec<_>>().join(" ");
        let state_char = state.chars().next().unwrap_or('?');
        all.push((pid, Stat { state: state_char, ppid, pgrp, start: fnv1a_64(lstart.as_bytes()) }));
    }
    all
}

/// `pid` and the processes descending from it, those still running.
fn descendants(pid: u32) -> Vec<u32> {
    let all = processes();
    let mut tree = vec![pid];
    let mut index = 0;
    while index < tree.len() {
        let parent = tree[index];
        tree.extend(all.iter().filter(|(_, stat)| stat.ppid == parent).map(|(pid, _)| *pid));
        index += 1;
    }
    tree.retain(|pid| all.iter().any(|(other, stat)| other == pid && stat.state != 'Z'));
    tree
}

/// Processes of the group `pgid` that are still running.
fn group_members(pgid: u32) -> Vec<u32> {
    processes()
        .into_iter()
        .filter(|(_, stat)| stat.pgrp == pgid && stat.state != 'Z')
        .map(|(pid, _)| pid)
        .collect()
}

impl Drop for Process {
    fn drop(&mut self) {
        self.kill();
    }
}
