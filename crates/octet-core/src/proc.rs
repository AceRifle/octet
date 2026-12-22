//! Starting Octet's own background processes (the engine and the runners).
//!
//! They must outlive whatever started them: closing a terminal, dropping an
//! SSH session or replacing the window during an update must not stop a
//! running thread.

use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::paths::Paths;

/// Start `exe args…` detached from this process, with its output appended to
/// `log`. Returns the new process id.
pub fn spawn_detached(exe: &Path, args: &[&str], envs: &[(&str, &str)], log: &Path) -> std::io::Result<u32> {
    if let Some(parent) = log.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let build = |extra_flags: u32| -> std::io::Result<Command> {
        let out = OpenOptions::new().create(true).append(true).open(log)?;
        let err = out.try_clone()?;
        let mut cmd = Command::new(exe);
        cmd.args(args).stdin(Stdio::null()).stdout(out).stderr(err);
        // Do not pass Windows compatibility shims (e.g. `DetectorsAppHealth`,
        // attached when an app is launched from a browser's downloads) into
        // Octet's long-lived background processes: Chromium/Edge exits with
        // code 0 when it inherits one.
        #[cfg(windows)]
        cmd.env_remove("__COMPAT_LAYER");
        for (key, value) in envs {
            cmd.env(key, value);
        }
        detach(&mut cmd, extra_flags);
        Ok(cmd)
    };

    #[cfg(windows)]
    {
        keep_own_output_private();
        // Leave the starter's job object when allowed, so a terminal that
        // kills its job on close cannot take the thread down with it.
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        if let Ok(child) = build(CREATE_BREAKAWAY_FROM_JOB)?.spawn() {
            return Ok(child.id());
        }
    }
    Ok(build(0)?.spawn()?.id())
}

#[cfg(windows)]
fn detach(cmd: &mut Command, extra_flags: u32) {
    use std::os::windows::process::CommandExt;
    // A hidden console of its own: nothing flashes on screen, and the vendor
    // CLIs this process starts inherit the hidden console instead of opening
    // visible ones.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP | extra_flags);
}

/// Windows hands every inheritable handle to a new process, including the
/// pipes this process writes its own output to. A background process holding
/// those would keep whoever is reading them (a script capturing `octet run`,
/// say) waiting until that background process exits. Marking them as not to
/// be inherited prevents that; programs started normally still get them,
/// because the standard library passes those on explicitly.
///
/// The stable launcher (`bin/octet`) calls this too before it hands over:
/// the program it starts gets the output passed on explicitly, and would
/// otherwise receive a second, stray copy that the background processes it
/// starts in turn would hold open.
#[cfg(windows)]
pub fn keep_own_output_private() {
    use std::ffi::c_void;
    extern "system" {
        fn GetStdHandle(which: u32) -> *mut c_void;
        fn SetHandleInformation(handle: *mut c_void, mask: u32, flags: u32) -> i32;
    }
    const HANDLE_FLAG_INHERIT: u32 = 1;
    const INVALID_HANDLE_VALUE: isize = -1;
    // STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE
    for which in [-10i32 as u32, -11i32 as u32, -12i32 as u32] {
        // SAFETY: plain Win32 calls on this process's own standard handles;
        // a missing or invalid handle is skipped and failure is harmless.
        unsafe {
            let handle = GetStdHandle(which);
            if !handle.is_null() && handle as isize != INVALID_HANDLE_VALUE {
                SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0);
            }
        }
    }
}

#[cfg(unix)]
fn detach(cmd: &mut Command, _extra_flags: u32) {
    use std::os::unix::process::CommandExt;
    // A session of its own: no controlling terminal, so no hang-up signal
    // when the terminal or SSH connection goes away.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// File name of the Octet program on this platform.
pub fn binary_name() -> &'static str {
    if cfg!(windows) {
        "octet.exe"
    } else {
        "octet"
    }
}

/// Whether `name` matches Octet's own binary name (`octet.exe` on Windows,
/// matched ASCII case-insensitively; `octet` on Unix, matched exactly).
fn is_same_binary_name(name: &std::ffi::OsStr) -> bool {
    #[cfg(windows)]
    {
        name.to_str().is_some_and(|text| text.eq_ignore_ascii_case(binary_name()))
    }
    #[cfg(not(windows))]
    {
        name == binary_name()
    }
}

/// The program to start for new background processes: the installed version
/// that is marked current, or this very program when Octet was not installed
/// through its installer (for example when run from a build folder).
pub fn current_binary(paths: &Paths) -> PathBuf {
    if let Some(version) = current_version(paths) {
        let candidate = paths.version_dir(&version).join(binary_name());
        if candidate.is_file() {
            return candidate;
        }
    }
    // Tests drive Octet's library code from a test program, which is not
    // itself `octet`; they say where the real one is.
    if let Some(path) = std::env::var_os("OCTET_BIN").filter(|path| !path.is_empty()) {
        return PathBuf::from(path);
    }
    let me = std::env::current_exe().unwrap_or_else(|_| PathBuf::from(binary_name()));
    // The desktop app is a different program: it uses the `octet` beside it.
    if me.file_name().is_some_and(|name| !is_same_binary_name(name)) {
        let beside = me.with_file_name(binary_name());
        if beside.is_file() {
            return beside;
        }
    }
    me
}

/// The version the `current` pointer names, if Octet is installed that way.
pub fn current_version(paths: &Paths) -> Option<String> {
    let text = std::fs::read_to_string(paths.current_pointer()).ok()?;
    let version = text.trim();
    (!version.is_empty()).then(|| version.to_string())
}

/// The state letter in the text of `/proc/<pid>/stat` (`R` running,
/// `S` sleeping, `Z` ended and waiting to be collected, …): the field after
/// the program's name, which stands in brackets and may itself hold
/// brackets and blanks, hence "after the last `)`".
#[cfg(any(unix, test))]
fn state_in_stat(stat: &str) -> Option<char> {
    stat.rsplit_once(')')?.1.trim_start().chars().next()
}

/// Whether a process with this id is still alive.
///
/// A process that has ended but has not been collected by the one that
/// started it (a "zombie") still has its id, and the system answers for it
/// as for a living one. Where the system tells the two apart (Linux, in
/// `/proc`) such a process counts as gone, which is what a caller means:
/// nothing of it runs any more. Elsewhere on unix it counts as alive until
/// it is collected.
///
/// It starts no program anywhere: windows ask it every few seconds (the
/// Connect check), and on Windows a program started from a window opens a
/// console window of its own.
pub fn is_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        // SAFETY: signal 0 sends nothing; it only asks whether the id is in use.
        if unsafe { libc::kill(pid as i32, 0) } != 0 {
            return false;
        }
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(stat) => !matches!(state_in_stat(&stat), Some('Z' | 'X')),
            // No `/proc` here (or the process left this very moment).
            Err(_) => unsafe { libc::kill(pid as i32, 0) == 0 },
        }
    }
    #[cfg(windows)]
    {
        is_alive_windows(pid)
    }
}

/// The system itself is asked: the process is opened with the least right
/// that lets one ask whether it has ended, asked, and let go.
///
/// - An id that names no process cannot be opened: gone.
/// - A process that exists but may not be opened (another user's, or one
///   of the system's own) is refused: alive, since it is there.
/// - A process that has ended but is still held open by someone has an
///   exit code: gone. (One that ended with the code `STILL_ACTIVE`, 259,
///   reads as alive; no program of Octet's ends so.)
#[cfg(windows)]
fn is_alive_windows(pid: u32) -> bool {
    use std::ffi::c_void;
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn GetExitCodeProcess(process: *mut c_void, code: *mut u32) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn GetLastError() -> u32;
    }
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;
    const ERROR_ACCESS_DENIED: u32 = 5;
    // SAFETY: plain Win32 calls. The handle is used only while it is open
    // and closed exactly once; `code` is a valid place for the answer.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let mut code = 0u32;
        let asked = GetExitCodeProcess(process, &mut code) != 0;
        CloseHandle(process);
        // (Not answered although opened: it is there.)
        !asked || code == STILL_ACTIVE
    }
}

/// Tie a started program to this process: when this process ends, however
/// it ends, the system stops that program too (and whatever it started).
/// Used by the launcher of a tool server, which stands between a vendor's
/// program and the server: the server must not outlive it.
///
/// Windows only, with a job object that is closed with this process; on
/// other systems the launcher becomes the program instead (`exec`), so
/// there is nothing to tie. `false` when the system refused.
#[cfg(windows)]
pub fn end_with_this_process(child: &std::process::Child) -> bool {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;

    #[repr(C)]
    #[derive(Default)]
    struct BasicLimits {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }
    #[repr(C)]
    #[derive(Default)]
    struct ExtendedLimits {
        basic: BasicLimits,
        io_counters: [u64; 6],
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }
    extern "system" {
        fn CreateJobObjectW(attributes: *mut c_void, name: *const u16) -> *mut c_void;
        fn SetInformationJobObject(job: *mut c_void, class: i32, info: *const c_void, size: u32) -> i32;
        fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
    }
    const EXTENDED_LIMIT_INFORMATION: i32 = 9;
    const KILL_ON_JOB_CLOSE: u32 = 0x2000;

    let limits = ExtendedLimits {
        basic: BasicLimits { limit_flags: KILL_ON_JOB_CLOSE, ..Default::default() },
        ..Default::default()
    };
    // SAFETY: plain Win32 calls. The job's handle is never closed by this
    // process on purpose: it lives exactly as long as the process does, and
    // the system closes it (ending the job's programs) when the process ends.
    // `limits` is the structure the call expects, with its true size, and
    // the child's handle is valid while `child` is.
    unsafe {
        let job = CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
        if job.is_null() {
            return false;
        }
        let size = std::mem::size_of::<ExtendedLimits>() as u32;
        SetInformationJobObject(job, EXTENDED_LIMIT_INFORMATION, (&raw const limits).cast(), size) != 0
            && AssignProcessToJobObject(job, child.as_raw_handle().cast()) != 0
    }
}

/// A watch that ends a started program when this process ends, however it
/// ends. macOS has nothing of its own for that (Linux has
/// `PR_SET_PDEATHSIG`, Windows its job objects): a small shell of the
/// system's waits for the end of a pipe that only this process holds the
/// other end of, and then ends the program. Dropped, the watch is taken
/// back and ends nothing.
#[cfg(target_os = "macos")]
pub struct EndWatch {
    watcher: std::process::Child,
    _held: std::fs::File,
}

/// Have `pid` ended when this process ends. `None` when the watch could not
/// be set up.
#[cfg(target_os = "macos")]
pub fn end_watch(pid: u32) -> Option<EndWatch> {
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::process::CommandExt;

    let mut ends: [libc::c_int; 2] = [0; 2];
    // SAFETY: an array of two descriptors for the call to fill; each is
    // owned by the file made of it right away.
    let (reads, held) = unsafe {
        if libc::pipe(ends.as_mut_ptr()) != 0 {
            return None;
        }
        (std::fs::File::from_raw_fd(ends[0]), std::fs::File::from_raw_fd(ends[1]))
    };
    // No program started here may hold the writing end: the pipe must end
    // with this process alone.
    // SAFETY: a flag set on a descriptor owned here.
    if unsafe { libc::fcntl(held.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
        return None;
    }
    // (A group of its own: what ends this process's group leaves it.)
    let watcher = Command::new("/bin/sh")
        .args(["-c", "read _; kill -KILL \"$1\"", "octet-end-watch", &pid.to_string()])
        .stdin(Stdio::from(reads))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .ok()?;
    Some(EndWatch { watcher, _held: held })
}

#[cfg(target_os = "macos")]
impl Drop for EndWatch {
    fn drop(&mut self) {
        let _ = self.watcher.kill();
        let _ = self.watcher.wait();
    }
}
/// Start `command` so that [`stop_tree`] can stop it together with what it
/// starts: on unix in a process group of its own (Windows finds a
/// program's children by itself). Also: no console window on Windows.
pub fn own_group(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
}

/// Immediately kill a process and its entire process tree by PID.
/// Only used for explicit force-stop escape hatches when a runner or child
/// fails to respond to a stop request.
pub fn kill_tree(pid: u32) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut kill = Command::new("taskkill");
        kill.args(["/T", "/F", "/PID", &pid.to_string()]).creation_flags(CREATE_NO_WINDOW);
        let _ = kill.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    #[cfg(not(windows))]
    {
        let mut group = Command::new("kill");
        group.args(["-KILL", "--", &format!("-{pid}")]);
        let _ = group.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
        let mut single = Command::new("kill");
        single.args(["-KILL", "--", &pid.to_string()]);
        let _ = single.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
}

/// Stop a program started with [`own_group`], and everything it started,
/// then collect it. Waits for nothing else.
pub fn stop_tree(child: &mut std::process::Child) {
    let pid = child.id();
    kill_tree(pid);
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_state_of_a_process_is_read_after_its_name() {
        assert_eq!(state_in_stat("4242 (octet) S 1 4242 4242 0 -1 4194560"), Some('S'));
        assert_eq!(state_in_stat("4242 (octet) Z 1 4242"), Some('Z'));
        // A name may hold blanks and brackets of its own.
        assert_eq!(state_in_stat("7 (my (odd) name) R) Z 1 7"), Some('Z'));
        assert_eq!(state_in_stat("7 (tmux: server) R 1"), Some('R'));
        assert_eq!(state_in_stat("no brackets"), None);
        assert_eq!(state_in_stat("7 (cut off)"), None);
    }

    #[test]
    fn this_process_is_alive_and_a_made_up_one_is_not() {
        assert!(is_alive(std::process::id()));
        // (Far above any id a system hands out.)
        assert!(!is_alive(0x7fff_fff0));
    }

    /// It asks the system and starts no program: a hundred answers in a row
    /// take a few milliseconds. (Starting a program even once each time, as
    /// `tasklist` was, takes tens of milliseconds, and opened a console
    /// window from a window.)
    #[test]
    fn it_answers_at_once_and_starts_no_program() {
        use std::time::{Duration, Instant};
        let (me, began) = (std::process::id(), Instant::now());
        for _ in 0..100 {
            assert!(is_alive(me));
            assert!(!is_alive(0x7fff_fff0));
        }
        let took = began.elapsed();
        assert!(took < Duration::from_millis(500), "200 answers took {took:?}");
    }

    /// A process that has ended is gone, also while this process still
    /// holds it open; one of the system's own that may not be opened is
    /// alive.
    #[cfg(windows)]
    #[test]
    fn an_ended_program_is_gone_and_one_that_may_not_be_opened_is_alive() {
        use std::os::windows::process::CommandExt;
        let mut child = Command::new("cmd")
            .args(["/C", "exit 3"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .expect("cannot start cmd");
        let pid = child.id();
        child.wait().expect("cannot wait for cmd");
        // (`child` still holds it open here.)
        assert!(!is_alive(pid), "an ended program counts as alive");
        drop(child);
        assert!(!is_alive(pid));
        // The id 4 is always the system's own process, which nobody opens.
        assert!(is_alive(4));
        // The id 0 is the idle process's, which is no process to open.
        assert!(!is_alive(0));
    }

    #[cfg(windows)]
    #[test]
    fn binary_name_comparison_is_case_insensitive_on_windows() {
        use std::ffi::OsStr;
        assert!(is_same_binary_name(OsStr::new("octet.exe")));
        assert!(is_same_binary_name(OsStr::new("Octet.exe")));
        assert!(is_same_binary_name(OsStr::new("OCTET.EXE")));
        assert!(!is_same_binary_name(OsStr::new("octet-desktop.exe")));
    }

    /// A process that has ended counts as gone, also while the one that
    /// started it has not collected it yet.
    #[cfg(unix)]
    #[test]
    fn a_process_that_ended_is_not_alive_even_before_it_is_collected() {
        let mut child = Command::new("sh").args(["-c", "exit 0"]).spawn().expect("cannot start sh");
        let pid = child.id();
        // Not waited for: it ends and stays as an entry of the system's.
        #[cfg(target_os = "linux")]
        {
            use std::time::{Duration, Instant};
            let deadline = Instant::now() + Duration::from_secs(20);
            while is_alive(pid) {
                assert!(Instant::now() < deadline, "an ended process still counts as alive");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        child.wait().expect("cannot wait for sh");
        assert!(!is_alive(pid), "a collected process counts as alive");
    }
}
