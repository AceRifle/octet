//! The programs a thread runs on this computer, and the servers they run.
//!
//! A thread's own programs are its worker (`octet __runner`: the AI's
//! program and everything it starts, held commands among them) and its
//! terminals (`octet __terminal`: the shell and what is run in it). Each of
//! those two marks itself when it starts ([`mark`]), and the mark is what
//! ties a program to the thread later, also once the program that started
//! it has ended (`npm run dev` leaves; the server it started stays):
//!
//! - On Windows the process makes a job object of its own, with a name no
//!   other program can guess or take first, and goes into it. Everything it
//!   starts from then on is in that job too, wherever its parent went
//!   (a program may leave the job on purpose; then it counts while the
//!   program that started it still runs).
//! - On Linux the worker leads a session of its own (it is started with
//!   `setsid`), and a terminal's shell leads one. Everything started in it
//!   stays in that session unless it starts one of its own.
//!
//! The mark is a small file in the thread's folder,
//! `<home>/threads/<thread>/programs/`, written by Octet alone (held
//! commands cannot write there).
//!
//! [`servers`] answers, from the system at that moment, which TCP ports
//! those programs listen on where this computer's own pages reach them
//! (`127.0.0.1`, `::1`, or every address). Nothing is watched meanwhile.

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
use std::collections::HashMap;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use octet_core::paths::Paths;
use octet_core::proto::LocalServer;
use serde::{Deserialize, Serialize};

/// The folder of a thread's marks.
pub fn programs_dir(paths: &Paths, thread: &str) -> PathBuf {
    paths.thread_dir(thread).join("programs")
}

/// What a mark says.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct Marked {
    /// The marked process.
    pid: u32,
    /// When it started, as the system counts (Linux: clock ticks since the
    /// computer started; Windows: its creation time in 100 ns steps).
    #[serde(default)]
    started: u64,
    /// Windows: the name of its job.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    job: Option<String>,
    /// Linux: the sessions it leads or started (`(leader, its start)`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    sessions: Vec<(u32, u64)>,
}

/// This process's mark, kept while it runs.
pub struct Mark {
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    file: PathBuf,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    marked: Marked,
    #[cfg(windows)]
    _job: windows::Job,
}

impl Mark {
    /// A session a program this process started leads (a terminal's shell):
    /// what runs in it is the thread's too. Linux and macOS (which knows it
    /// by its terminal); on Windows the job holds it already.
    pub fn add_session(&mut self, pid: u32) {
        #[cfg(target_os = "linux")]
        {
            if let Some(start) = linux::stat(pid).map(|stat| stat.start) {
                self.marked.sessions.push((pid, start));
                let _ = write(&self.file, &self.marked);
            }
        }
        #[cfg(target_os = "macos")]
        {
            self.marked.sessions.push((pid, 0));
            let _ = write(&self.file, &self.marked);
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let _ = pid;
    }
}

fn write(file: &Path, marked: &Marked) -> Result<()> {
    let bytes = serde_json::to_vec(marked)?;
    let partial = file.with_extension("partial");
    octet_core::paths::write_private(&partial, &bytes)?;
    std::fs::rename(&partial, file)?;
    Ok(())
}

/// Mark this process as one of the thread's own programs (`role`: `runner`,
/// `terminal-<id>`), before it starts anything.
pub fn mark(paths: &Paths, thread: &str, role: &str) -> Result<Mark> {
    let dir = programs_dir(paths, thread);
    std::fs::create_dir_all(&dir).with_context(|| format!("cannot make {}", dir.display()))?;
    let pid = std::process::id();
    let file = dir.join(format!("{}-{pid}.json", octet_core::paths::safe_file_name(role)));
    #[cfg(windows)]
    {
        let (job, name) = windows::Job::make_and_join()?;
        let marked = Marked {
            pid,
            started: windows::created(pid).unwrap_or(0),
            job: Some(name),
            sessions: Vec::new(),
        };
        write(&file, &marked)?;
        Ok(Mark { file, marked, _job: job })
    }
    #[cfg(not(windows))]
    {
        #[cfg(target_os = "linux")]
        let marked = {
            let stat = linux::stat(pid).context("cannot read this process's state")?;
            let mut sessions = Vec::new();
            // The worker leads a session of its own: what it starts stays in it.
            if stat.session == pid {
                sessions.push((pid, stat.start));
            }
            Marked { pid, started: stat.start, job: None, sessions }
        };
        #[cfg(not(target_os = "linux"))]
        let marked = Marked { pid, ..Marked::default() };
        write(&file, &marked)?;
        Ok(Mark { file, marked })
    }
}

/// The marks of a thread, with their files. When `only_runner` is true, only
/// marks whose filename starts with `runner-` are included (ignoring
/// `terminal-*.json` marks).
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn marks(paths: &Paths, thread: &str, only_runner: bool) -> Vec<(PathBuf, Marked)> {
    let Ok(entries) = std::fs::read_dir(programs_dir(paths, thread)) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        if only_runner
            && !path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("runner-"))
        {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else { continue };
        if let Ok(marked) = serde_json::from_slice::<Marked>(&bytes) {
            out.push((path, marked));
        }
    }
    out
}

/// One listening socket: its port and the process that has it (Windows;
/// Linux finds them by the sockets each process holds).
#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Listening {
    port: u16,
    pid: u32,
}

/// A process as the system lists it.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
#[derive(Clone, Debug)]
struct Process {
    parent: u32,
    name: String,
}

/// The program's name only: `node`, not `node.exe` or its path.
fn program_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let base = base.strip_suffix(".exe").or_else(|| base.strip_suffix(".EXE")).unwrap_or(base);
    base.to_string()
}

/// The names of Octet's own programs, which are not a thread's servers.
fn own_names() -> HashSet<String> {
    let mut names: HashSet<String> = ["octet", "octet-app", "Octet"].iter().map(|n| n.to_string()).collect();
    if let Some(name) =
        std::env::current_exe().ok().and_then(|exe| exe.file_name().map(|n| n.to_string_lossy().into_owned()))
    {
        names.insert(program_name(&name));
    }
    names
}

/// Whether a thread's AI runner (or any process it started) is currently
/// holding a listening TCP socket. Only reads `runner-*.json` marks (not
/// `terminal-*.json` marks, since terminals live independently of the runner).
pub fn has_runner_servers(paths: &Paths, thread: &str) -> bool {
    let found = look(paths, thread, true);
    let own = own_names();
    let me = std::process::id();
    found.into_iter().any(|(_, pid, name, _)| pid != me && !own.contains(&name))
}

/// The servers a thread's own programs are running now, by port.
pub fn servers(paths: &Paths, thread: &str) -> Vec<LocalServer> {
    let found = look(paths, thread, false);
    let own = own_names();
    let me = std::process::id();
    let mut by_port: BTreeMap<u16, LocalServer> = BTreeMap::new();
    for (port, pid, name, since) in found {
        if pid == me || own.contains(&name) {
            continue;
        }
        by_port.entry(port).or_insert(LocalServer { port, program: name, since });
    }
    by_port.into_values().collect()
}

/// Which of `candidates` belong: each is in `members`, or the processes it
/// was started by (the living ones, each started before the one it started)
/// lead to one that is.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn belongs(
    pid: u32,
    members: &HashSet<u32>,
    table: &HashMap<u32, Process>,
    started: &mut dyn FnMut(u32) -> Option<u64>,
) -> bool {
    let mut current = pid;
    for _ in 0..64 {
        if members.contains(&current) {
            return true;
        }
        let Some(process) = table.get(&current) else { return false };
        let parent = process.parent;
        if parent == 0 || parent == current || !table.contains_key(&parent) {
            return false;
        }
        // A parent's number may have been given to a later program once it
        // ended: then it started after its "child" and is not its parent.
        match (started(parent), started(current)) {
            (Some(parent_start), Some(child_start)) if parent_start > child_start => return false,
            _ => {}
        }
        current = parent;
    }
    false
}

#[cfg(windows)]
fn look(paths: &Paths, thread: &str, only_runner: bool) -> Vec<(u16, u32, String, Option<DateTime<Utc>>)> {
    let mut members = HashSet::new();
    for (file, marked) in marks(paths, thread, only_runner) {
        let Some(name) = marked.job.as_deref() else { continue };
        match windows::job_members(name) {
            Some(pids) => members.extend(pids),
            // The job is gone: every program in it has ended.
            None => {
                let _ = std::fs::remove_file(&file);
            }
        }
    }
    if members.is_empty() {
        return Vec::new();
    }
    let listening = windows::listening();
    if listening.is_empty() {
        return Vec::new();
    }
    let table = windows::processes();
    let mut times: HashMap<u32, Option<u64>> = HashMap::new();
    let mut started = |pid: u32| *times.entry(pid).or_insert_with(|| windows::created(pid));
    let mut out = Vec::new();
    for Listening { port, pid } in listening {
        if !belongs(pid, &members, &table, &mut started) {
            continue;
        }
        let name = table.get(&pid).map(|p| program_name(&p.name)).unwrap_or_default();
        let since = started(pid).and_then(windows::to_time);
        out.push((port, pid, name, since));
    }
    out
}

#[cfg(target_os = "linux")]
fn look(paths: &Paths, thread: &str, only_runner: bool) -> Vec<(u16, u32, String, Option<DateTime<Utc>>)> {
    let marks = marks(paths, thread, only_runner);
    if marks.is_empty() {
        return Vec::new();
    }
    let stats = linux::all();
    let alive = |pid: u32, start: u64| stats.get(&pid).is_some_and(|stat| stat.start == start);
    let mut members: HashSet<u32> = HashSet::new();
    let mut sessions: HashSet<u32> = HashSet::new();
    for (file, marked) in &marks {
        let root = alive(marked.pid, marked.started);
        if root {
            members.insert(marked.pid);
        }
        let mut any = root;
        for &(leader, start) in &marked.sessions {
            // A session whose leader's number went to another program is not
            // this one any more.
            if stats.get(&leader).is_some_and(|stat| stat.start != start) {
                continue;
            }
            if stats.values().any(|stat| stat.session == leader) {
                sessions.insert(leader);
                any = true;
            }
        }
        if !any {
            let _ = std::fs::remove_file(file);
        }
    }
    let table: HashMap<u32, Process> = stats
        .iter()
        .map(|(&pid, stat)| (pid, Process { parent: stat.parent, name: stat.name.clone() }))
        .collect();
    let mut started = |pid: u32| stats.get(&pid).map(|stat| stat.start);
    // Everything started by a member (through living parents), and
    // everything in a session one of them leads or that was marked.
    let mut found: HashSet<u32> = HashSet::new();
    for (&pid, stat) in &stats {
        if sessions.contains(&stat.session) || belongs(pid, &members, &table, &mut started) {
            found.insert(pid);
        }
    }
    let led: HashSet<u32> =
        found.iter().copied().filter(|pid| stats.get(pid).is_some_and(|s| s.session == *pid)).collect();
    for (&pid, stat) in &stats {
        if led.contains(&stat.session) {
            found.insert(pid);
        }
    }
    let sockets = linux::listening();
    if sockets.is_empty() {
        return Vec::new();
    }
    let booted = linux::booted();
    let mut out = Vec::new();
    for pid in found {
        for inode in linux::socket_inodes(pid) {
            let Some(&port) = sockets.get(&inode) else { continue };
            let stat = &stats[&pid];
            let since = booted
                .and_then(|booted| DateTime::from_timestamp(booted + (stat.start / linux::TICKS) as i64, 0));
            out.push((port, pid, program_name(&table[&pid].name), since));
        }
    }
    out
}

#[cfg(target_os = "macos")]
fn look(paths: &Paths, thread: &str, only_runner: bool) -> Vec<(u16, u32, String, Option<DateTime<Utc>>)> {
    let marks = marks(paths, thread, only_runner);
    if marks.is_empty() {
        return Vec::new();
    }
    let stats = macos::all_processes();
    if stats.is_empty() {
        return Vec::new();
    }
    let mut members: HashSet<u32> = HashSet::new();
    // The terminals of the shells the marked programs started: what runs in
    // one of them is the thread's too, also when the shell that started it
    // has ended.
    let mut terminals: HashSet<&str> = HashSet::new();
    for (file, marked) in &marks {
        if stats.contains_key(&marked.pid) {
            members.insert(marked.pid);
            for (leader, _) in &marked.sessions {
                if let Some(tty) = stats.get(leader).and_then(|info| info.tty.as_deref()) {
                    terminals.insert(tty);
                }
            }
        } else {
            let _ = std::fs::remove_file(file);
        }
    }
    if members.is_empty() {
        return Vec::new();
    }
    let table: HashMap<u32, Process> = stats
        .iter()
        .map(|(&pid, info)| (pid, Process { parent: info.parent, name: info.name.clone() }))
        .collect();
    let mut started = |_pid: u32| -> Option<u64> { None };
    let mut found: HashSet<u32> = HashSet::new();
    for (&pid, info) in &stats {
        if members.contains(&info.pgid)
            || info.tty.as_deref().is_some_and(|tty| terminals.contains(tty))
            || belongs(pid, &members, &table, &mut started)
        {
            found.insert(pid);
        }
    }
    let listening = macos::listening_ports();
    let now = Utc::now();
    let mut out = Vec::new();
    for (pid, port) in listening {
        if found.contains(&pid) {
            let name = table.get(&pid).map(|p| program_name(&p.name)).unwrap_or_default();
            let since = stats.get(&pid).and_then(|info| info.ran).map(|ran| now - ran);
            out.push((port, pid, name, since));
        }
    }
    out
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn look(_paths: &Paths, _thread: &str, _only_runner: bool) -> Vec<(u16, u32, String, Option<DateTime<Utc>>)> {
    Vec::new()
}

#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod macos {
    use std::collections::HashMap;
    use std::process::{Command, Stdio};

    pub(super) struct PsInfo {
        pub parent: u32,
        pub pgid: u32,
        /// Its terminal (`ttys003`), when it has one.
        pub tty: Option<String>,
        /// How long it has run.
        pub ran: Option<chrono::Duration>,
        pub name: String,
    }

    pub(super) fn all_processes() -> HashMap<u32, PsInfo> {
        let Ok(output) = Command::new("/bin/ps")
            .args(["-axo", "pid=,ppid=,pgid=,stat=,tty=,etime=,comm="])
            .stdin(Stdio::null())
            .output()
        else {
            return HashMap::new();
        };
        if !output.status.success() {
            return HashMap::new();
        }
        parse_ps(&String::from_utf8_lossy(&output.stdout))
    }

    pub(super) fn parse_ps(text: &str) -> HashMap<u32, PsInfo> {
        let mut out = HashMap::new();
        for line in text.lines() {
            let mut parts = line.split_whitespace();
            let (Some(pid), Some(ppid), Some(pgid), Some(state), Some(tty), Some(etime)) =
                (parts.next(), parts.next(), parts.next(), parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            // One that has ended and only waits to be collected runs nothing.
            if state.starts_with('Z') {
                continue;
            }
            let (Ok(pid), Ok(parent), Ok(pgid)) = (pid.parse(), ppid.parse(), pgid.parse()) else {
                continue;
            };
            let tty = (!tty.starts_with('?')).then(|| tty.to_string());
            let name = parts.collect::<Vec<_>>().join(" ");
            out.insert(pid, PsInfo { parent, pgid, tty, ran: parse_etime(etime), name });
        }
        out
    }

    /// `ps`'s time since the start: `[[days-]hours:]minutes:seconds`.
    pub(super) fn parse_etime(text: &str) -> Option<chrono::Duration> {
        let (days, clock) = match text.split_once('-') {
            Some((days, clock)) => (days.parse::<i64>().ok()?, clock),
            None => (0, text),
        };
        let mut seconds = 0i64;
        for part in clock.split(':') {
            seconds = seconds * 60 + part.parse::<i64>().ok()?;
        }
        Some(chrono::Duration::seconds(days * 86_400 + seconds))
    }

    pub(super) fn listening_ports() -> Vec<(u32, u16)> {
        let Ok(output) = Command::new("/usr/sbin/lsof")
            .args(["-nP", "-iTCP", "-sTCP:LISTEN", "-F", "pn"])
            .stdin(Stdio::null())
            .output()
        else {
            return Vec::new();
        };
        if !output.status.success() {
            return Vec::new();
        }
        parse_lsof(&String::from_utf8_lossy(&output.stdout))
    }

    pub(super) fn parse_lsof(text: &str) -> Vec<(u32, u16)> {
        let mut out = Vec::new();
        let mut current_pid: Option<u32> = None;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix('p') {
                current_pid = rest.trim().parse().ok();
            } else if let (Some(pid), Some(addr)) = (current_pid, line.strip_prefix('n')) {
                let addr = addr.trim();
                let Some((host, port_text)) = addr.rsplit_once(':') else { continue };
                let reachable = matches!(host, "127.0.0.1" | "[::1]" | "*" | "0.0.0.0" | "[::]");
                if !reachable {
                    continue;
                }
                if let Ok(port) = port_text.parse::<u16>() {
                    if port > 0 {
                        out.push((pid, port));
                    }
                }
            }
        }
        out
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn parses_macos_ps_and_lsof_output() {
            let ps = super::parse_ps(
                "  101    1  101 Ss   ??       1-02:03:04 /usr/local/bin/node\n  102  101  101 S+   ttys003    05:06 vite \
                 server\n  103  101  101 Z    ??         00:01 (node)\n",
            );
            assert!(!ps.contains_key(&103), "one that has ended is listed");
            assert_eq!(ps[&101].parent, 1);
            assert_eq!(ps[&102].parent, 101);
            assert_eq!(ps[&102].name, "vite server");
            assert_eq!((ps[&101].tty.as_deref(), ps[&102].tty.as_deref()), (None, Some("ttys003")));
            assert_eq!(ps[&101].ran.map(|ran| ran.num_seconds()), Some(86_400 + 2 * 3600 + 3 * 60 + 4));
            assert_eq!(ps[&102].ran.map(|ran| ran.num_seconds()), Some(5 * 60 + 6));

            let ports =
                super::parse_lsof("p101\nn127.0.0.1:5173\nn192.168.1.2:8080\nn*:3000\np102\nn[::1]:4000\n");
            assert_eq!(ports, vec![(101, 5173), (101, 3000), (102, 4000)]);
        }
    }
}

#[cfg(windows)]
mod windows {
    use super::{Listening, Process};
    use anyhow::{anyhow, Result};
    use chrono::{DateTime, Utc};
    use std::collections::HashMap;
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, ERROR_MORE_DATA, FILETIME, HANDLE,
        INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, TCP_TABLE_OWNER_PID_LISTENER,
    };
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicProcessIdList,
        JobObjectExtendedLimitInformation, OpenJobObjectW, QueryInformationJobObject,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_BREAKAWAY_OK,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    /// Reading what a job holds, no more.
    const JOB_OBJECT_QUERY: u32 = 0x0004;
    const AF_INET: u32 = 2;
    const AF_INET6: u32 = 23;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    /// A handle closed when it goes.
    struct Owned(HANDLE);

    impl Drop for Owned {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                // SAFETY: the handle was opened here and is closed once.
                unsafe { CloseHandle(self.0) };
            }
        }
    }

    // SAFETY: a job's handle may be used and closed from any thread.
    unsafe impl Send for Owned {}
    unsafe impl Sync for Owned {}

    /// This process's job, kept open while it runs.
    pub struct Job(#[allow(dead_code)] Owned);

    impl Job {
        /// Make a job with a new name nobody else has, let what is in it
        /// start programs outside it (some installers need that), and go in.
        pub fn make_and_join() -> Result<(Job, String)> {
            for _ in 0..8 {
                let name = format!("Local\\octet-programs-{}", uuid::Uuid::new_v4().simple());
                let wide_name = wide(&name);
                // SAFETY: plain call with a NUL-terminated name.
                let handle = unsafe { CreateJobObjectW(std::ptr::null(), wide_name.as_ptr()) };
                if handle.is_null() {
                    return Err(anyhow!("cannot make a job: {}", std::io::Error::last_os_error()));
                }
                let handle = Owned(handle);
                // A job of that name was there already: someone else's.
                // SAFETY: plain call.
                if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
                    continue;
                }
                // SAFETY: zeroed is a valid value of this plain structure.
                let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_BREAKAWAY_OK;
                // SAFETY: the structure is the one this class takes, with its size.
                let set = unsafe {
                    SetInformationJobObject(
                        handle.0,
                        JobObjectExtendedLimitInformation,
                        &limits as *const _ as *const c_void,
                        std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                    )
                };
                if set == 0 {
                    return Err(anyhow!("cannot set up a job: {}", std::io::Error::last_os_error()));
                }
                // SAFETY: both handles are valid.
                if unsafe { AssignProcessToJobObject(handle.0, GetCurrentProcess()) } == 0 {
                    return Err(anyhow!("cannot join a job: {}", std::io::Error::last_os_error()));
                }
                return Ok((Job(handle), name));
            }
            Err(anyhow!("cannot make a job with a name of its own"))
        }
    }

    /// The processes in the job of that name, or `None` when it is not there
    /// (every program in it has ended).
    pub fn job_members(name: &str) -> Option<Vec<u32>> {
        let wide_name = wide(name);
        // SAFETY: plain call with a NUL-terminated name.
        let handle = unsafe { OpenJobObjectW(JOB_OBJECT_QUERY, 0, wide_name.as_ptr()) };
        if handle.is_null() {
            return None;
        }
        let handle = Owned(handle);
        let mut room = 1024usize;
        // The list: two 32-bit counts (8 bytes), then one number a
        // pointer wide for each process.
        let word = std::mem::size_of::<usize>();
        let first = 8 / word;
        loop {
            let mut buffer = vec![0usize; first + room];
            let size = std::mem::size_of_val(buffer.as_slice()) as u32;
            // SAFETY: the buffer is as large as said and suitably aligned.
            let ok = unsafe {
                QueryInformationJobObject(
                    handle.0,
                    JobObjectBasicProcessIdList,
                    buffer.as_mut_ptr() as *mut c_void,
                    size,
                    std::ptr::null_mut(),
                )
            };
            // SAFETY: the buffer holds at least 8 bytes.
            let counts: [u32; 2] = unsafe { std::ptr::read(buffer.as_ptr() as *const [u32; 2]) };
            let assigned = counts[0] as usize;
            let listed = counts[1] as usize;
            // SAFETY: plain call.
            if ok == 0 && unsafe { GetLastError() } != ERROR_MORE_DATA {
                return Some(Vec::new());
            }
            if ok == 0 || listed < assigned {
                if room > 1 << 16 {
                    return Some(Vec::new());
                }
                room = (assigned + 64).max(room * 2);
                continue;
            }
            return Some(buffer[first..first + listed.min(room)].iter().map(|&pid| pid as u32).collect());
        }
    }

    /// When a process started (100 ns steps since 1601), where it can be read.
    pub fn created(pid: u32) -> Option<u64> {
        // SAFETY: plain call; the handle is closed by `Owned`.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return None;
        }
        let handle = Owned(handle);
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
        // SAFETY: four valid FILETIME places.
        let ok = unsafe { GetProcessTimes(handle.0, &mut created, &mut exited, &mut kernel, &mut user) };
        if ok == 0 {
            return None;
        }
        Some(((created.dwHighDateTime as u64) << 32) | created.dwLowDateTime as u64)
    }

    /// A creation time as a date.
    pub fn to_time(steps: u64) -> Option<DateTime<Utc>> {
        // 1601-01-01 to 1970-01-01 in 100 ns steps.
        const EPOCH: u64 = 116_444_736_000_000_000;
        let since = steps.checked_sub(EPOCH)?;
        DateTime::from_timestamp((since / 10_000_000) as i64, ((since % 10_000_000) * 100) as u32)
    }

    /// Every process: its parent and its program's name.
    pub fn processes() -> HashMap<u32, Process> {
        let mut out = HashMap::new();
        // SAFETY: plain call; the handle is closed by `Owned`.
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot == INVALID_HANDLE_VALUE {
            return out;
        }
        let snapshot = Owned(snapshot);
        // SAFETY: zeroed is a valid value of this plain structure.
        let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        // SAFETY: the entry has its size set.
        let mut ok = unsafe { Process32FirstW(snapshot.0, &mut entry) };
        while ok != 0 {
            let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
            out.insert(entry.th32ProcessID, Process { parent: entry.th32ParentProcessID, name });
            // SAFETY: as above.
            ok = unsafe { Process32NextW(snapshot.0, &mut entry) };
        }
        out
    }

    /// The TCP ports listened on where this computer's own pages reach them
    /// (`127.0.0.1`, `::1`, every address), with the process of each.
    pub fn listening() -> Vec<Listening> {
        let mut out = Vec::new();
        for (family, row_size) in [(AF_INET, 24usize), (AF_INET6, 56usize)] {
            let mut size = 0u32;
            // SAFETY: asks for the size only.
            unsafe {
                GetExtendedTcpTable(
                    std::ptr::null_mut(),
                    &mut size,
                    0,
                    family,
                    TCP_TABLE_OWNER_PID_LISTENER,
                    0,
                )
            };
            let mut buffer: Vec<u8> = Vec::new();
            let mut got = false;
            for _ in 0..4 {
                size += 4096;
                buffer = vec![0u8; size as usize];
                // SAFETY: the buffer is as large as said.
                let code = unsafe {
                    GetExtendedTcpTable(
                        buffer.as_mut_ptr() as *mut c_void,
                        &mut size,
                        0,
                        family,
                        TCP_TABLE_OWNER_PID_LISTENER,
                        0,
                    )
                };
                if code == 0 {
                    got = true;
                    break;
                }
            }
            if !got || buffer.len() < 4 {
                continue;
            }
            let count = u32::from_le_bytes([buffer[0], buffer[1], buffer[2], buffer[3]]) as usize;
            for index in 0..count {
                let start = 4 + index * row_size;
                let Some(row) = buffer.get(start..start + row_size) else { break };
                let (address_ok, port, pid) = if family == AF_INET {
                    // state, local address, local port, remote address, remote port, pid
                    let address = &row[4..8];
                    let ok = address == [127, 0, 0, 1] || address == [0, 0, 0, 0];
                    (
                        ok,
                        u16::from_be_bytes([row[8], row[9]]),
                        u32::from_le_bytes([row[20], row[21], row[22], row[23]]),
                    )
                } else {
                    // local address, its scope, local port, remote address,
                    // its scope, remote port, state, pid
                    let address = &row[0..16];
                    let loopback = address[..15].iter().all(|&b| b == 0) && address[15] == 1;
                    let any = address.iter().all(|&b| b == 0);
                    let mapped = address[..10].iter().all(|&b| b == 0)
                        && address[10..12] == [0xFF, 0xFF]
                        && address[12..16] == [127, 0, 0, 1];
                    (
                        loopback || any || mapped,
                        u16::from_be_bytes([row[20], row[21]]),
                        u32::from_le_bytes([row[52], row[53], row[54], row[55]]),
                    )
                };
                if address_ok && port != 0 && pid != 0 {
                    out.push(Listening { port, pid });
                }
            }
        }
        out
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::HashMap;

    /// Clock ticks a second as the system shows them in `/proc` (fixed).
    pub const TICKS: u64 = 100;

    #[derive(Clone, Debug)]
    pub struct Stat {
        pub name: String,
        /// `R`, `S`, … ; `Z` (or `X`): it has ended, and is only waiting
        /// to be collected by the program that started it.
        pub state: char,
        pub parent: u32,
        pub session: u32,
        pub start: u64,
    }

    impl Stat {
        fn ended(&self) -> bool {
            matches!(self.state, 'Z' | 'X')
        }
    }

    fn parse(text: &str) -> Option<Stat> {
        // pid (name) state ppid pgrp session … starttime (22nd)
        let open = text.find('(')?;
        let close = text.rfind(')')?;
        let name = text.get(open + 1..close)?.to_string();
        let rest: Vec<&str> = text.get(close + 1..)?.split_whitespace().collect();
        Some(Stat {
            name,
            state: rest.first()?.chars().next()?,
            parent: rest.get(1)?.parse().ok()?,
            session: rest.get(3)?.parse().ok()?,
            start: rest.get(19)?.parse().ok()?,
        })
    }

    pub fn stat(pid: u32) -> Option<Stat> {
        parse(&std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
    }

    /// Every process this user can see that still runs: one that has ended
    /// but was not collected yet (a worker the engine started and has not
    /// waited for) runs nothing and listens on nothing.
    pub fn all() -> HashMap<u32, Stat> {
        let mut out = HashMap::new();
        let Ok(entries) = std::fs::read_dir("/proc") else { return out };
        for entry in entries.flatten() {
            let Some(pid) = entry.file_name().to_str().and_then(|name| name.parse::<u32>().ok()) else {
                continue;
            };
            if let Some(stat) = stat(pid).filter(|stat| !stat.ended()) {
                out.insert(pid, stat);
            }
        }
        out
    }

    /// When the computer started (seconds since 1970).
    pub fn booted() -> Option<i64> {
        let text = std::fs::read_to_string("/proc/stat").ok()?;
        text.lines().find_map(|line| line.strip_prefix("btime ")).and_then(|secs| secs.trim().parse().ok())
    }

    /// The listening sockets reached by this computer's own pages, by
    /// their inode: their port.
    pub fn listening() -> HashMap<u64, u16> {
        let mut out = HashMap::new();
        for (file, v6) in [("/proc/net/tcp", false), ("/proc/net/tcp6", true)] {
            let Ok(text) = std::fs::read_to_string(file) else { continue };
            for line in text.lines().skip(1) {
                let fields: Vec<&str> = line.split_whitespace().collect();
                // sl local remote state … inode (10th)
                let (Some(local), Some(state), Some(inode)) = (fields.get(1), fields.get(3), fields.get(9))
                else {
                    continue;
                };
                if *state != "0A" {
                    continue;
                }
                let Some((address, port)) = local.split_once(':') else { continue };
                let reached = if v6 {
                    address == "00000000000000000000000000000000"
                        || address == "00000000000000000000000001000000"
                        || address == "0000000000000000FFFF00000100007F"
                } else {
                    address == "0100007F" || address == "00000000"
                };
                let (Ok(port), Ok(inode)) = (u16::from_str_radix(port, 16), inode.parse::<u64>()) else {
                    continue;
                };
                if reached && port != 0 {
                    out.insert(inode, port);
                }
            }
        }
        out
    }

    /// The sockets a process holds.
    pub fn socket_inodes(pid: u32) -> Vec<u64> {
        let Ok(entries) = std::fs::read_dir(format!("/proc/{pid}/fd")) else { return Vec::new() };
        entries
            .flatten()
            .filter_map(|entry| std::fs::read_link(entry.path()).ok())
            .filter_map(|target| {
                let target = target.to_string_lossy().into_owned();
                target.strip_prefix("socket:[")?.strip_suffix(']')?.parse().ok()
            })
            .collect()
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn a_process_state_is_read_also_with_a_name_that_has_brackets() {
            let stat =
                super::parse("42 (we (ird) name) S 7 42 40 0 -1 4194560 0 0 0 0 0 0 0 0 20 0 1 0 12345 0 0")
                    .unwrap();
            assert_eq!(
                (stat.name.as_str(), stat.state, stat.parent, stat.session, stat.start),
                ("we (ird) name", 'S', 7, 40, 12345)
            );
            assert!(!stat.ended());
            let ended =
                super::parse("42 (sh) Z 7 42 40 0 -1 4194560 0 0 0 0 0 0 0 0 20 0 1 0 12345 0 0").unwrap();
            assert!(ended.ended());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_is_named_without_its_folder_or_ending() {
        assert_eq!(program_name("node.exe"), "node");
        assert_eq!(program_name(r"C:\tools\Python.EXE"), "Python");
        assert_eq!(program_name("/usr/bin/vite"), "vite");
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn a_parent_counts_only_while_it_started_before_its_child() {
        let table: HashMap<u32, Process> = [
            (10, Process { parent: 1, name: "runner".into() }),
            (20, Process { parent: 10, name: "node".into() }),
            (30, Process { parent: 99, name: "node".into() }),
            (99, Process { parent: 1, name: "late".into() }),
        ]
        .into_iter()
        .collect();
        let members: HashSet<u32> = [10, 99].into_iter().collect();
        let starts: HashMap<u32, u64> = [(10, 1), (20, 2), (30, 3), (99, 9)].into_iter().collect();
        let mut started = |pid: u32| starts.get(&pid).copied();
        assert!(belongs(20, &members, &table, &mut started));
        // 99 started after 30: it took the number of 30's real parent.
        assert!(!belongs(30, &members, &table, &mut started));
        assert!(!belongs(42, &members, &table, &mut started));
    }

    #[test]
    fn a_thread_with_no_marks_runs_no_servers() {
        let home = std::env::temp_dir().join(format!("octet-programs-{}", uuid::Uuid::new_v4().simple()));
        let paths = Paths::at(&home);
        assert!(servers(&paths, "nobody").is_empty());
        assert!(!has_runner_servers(&paths, "nobody"));
        let _ = std::fs::remove_dir_all(home);
    }

    #[cfg(windows)]
    #[test]
    fn has_runner_servers_distinguishes_runner_and_terminal_marks() {
        use std::io::{BufRead, BufReader};
        use std::process::{Command, Stdio};

        let home = std::env::temp_dir().join(format!("octet-programs-b1-{}", uuid::Uuid::new_v4().simple()));
        let paths = Paths::at(&home);
        let _mark = mark(&paths, "t-runner", "runner").unwrap();

        let mut child = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "$l=[System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback,0);$l.Start();Write-Output READY;[Console]::In.ReadLine()|Out-Null;$l.Stop()",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn powershell listener");
        let stdout = child.stdout.take().unwrap();
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert_eq!(line.trim(), "READY");

        // Copy the runner mark to a second thread as a terminal mark (same job/pid, different prefix).
        let runner_dir = programs_dir(&paths, "t-runner");
        let runner_mark = std::fs::read_dir(&runner_dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
            .expect("runner mark file");
        let term_dir = programs_dir(&paths, "t-term");
        std::fs::create_dir_all(&term_dir).unwrap();
        std::fs::copy(&runner_mark, term_dir.join(format!("terminal-1-{}.json", std::process::id())))
            .unwrap();

        let runner_has = has_runner_servers(&paths, "t-runner");
        let term_servers = servers(&paths, "t-term");
        let term_has_runner = has_runner_servers(&paths, "t-term");

        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&home);

        assert!(runner_has, "runner mark with listening child should keep runner alive");
        assert!(!term_servers.is_empty(), "terminal mark should still be visible to servers()");
        assert!(!term_has_runner, "terminal mark alone must not count as a runner server");
    }
}
