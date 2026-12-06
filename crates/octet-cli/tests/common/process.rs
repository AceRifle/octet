//! Whether a process the tests know only by its number still runs.
//!
//! A number alone cannot say: once a process has ended, the system hands
//! its number to the next one (Windows within moments, and to anything: a
//! `conhost.exe` was seen with the number of a stand-in that had just
//! ended). So a process is known by its number together with a moment it
//! is known to have run already ([`Seen`]): the time its own log line or
//! status file was written, or a moment while the test still held it. The
//! process under that number now is the same one only if it started no
//! later than that; one that started afterwards is another.

use std::time::{Duration, SystemTime};

/// How much later than [`Seen::at`] a process may seem to have started and
/// still be the one seen: the clocks the system keeps a start in are not
/// the one a test reads to the nanosecond. Short against how soon a number
/// is handed on: a process would have to end and its number be taken again
/// within this time of being seen.
#[cfg(windows)]
const SLACK: Duration = Duration::from_millis(250);
/// Linux keeps a start in ticks since the computer started, which is turned
/// into a time of day here (ticks of 10 ms, and a clock that may have been
/// put right since). Numbers are handed on in turn there, not soon again.
#[cfg(target_os = "linux")]
const SLACK: Duration = Duration::from_secs(1);
/// macOS is asked through `ps`, which says how long a process has run in
/// whole seconds.
#[cfg(not(any(windows, target_os = "linux")))]
const SLACK: Duration = Duration::from_secs(2);

/// A process known by its number and a moment it was known to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seen {
    pub pid: u32,
    /// A moment the process ran already (it started before it).
    pub at: SystemTime,
}

impl Seen {
    pub fn new(pid: u32, at: impl Into<SystemTime>) -> Seen {
        Seen { pid, at: at.into() }
    }

    /// Seen now: for a number the test has just been given by the process
    /// itself, or one of a child it still holds (a number is not handed on
    /// while its process is held).
    pub fn now(pid: u32) -> Seen {
        Seen::new(pid, SystemTime::now())
    }

    /// Whether the process seen still runs: one runs under its number that
    /// started no later than it was seen.
    pub fn runs(&self) -> bool {
        started(self.pid).is_some_and(|start| start <= self.at + SLACK)
    }
}

/// When the process that runs under this number started; `None` when none
/// runs under it (or one that has ended and is not yet collected), or it is
/// not one of this user's.
#[cfg(windows)]
pub fn started(pid: u32) -> Option<SystemTime> {
    use std::ffi::c_void;

    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
        fn GetProcessTimes(
            handle: *mut c_void,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const WAIT_TIMEOUT: u32 = 0x102;
    // From 1601-01-01 (the system's count of 100 ns) to 1970-01-01.
    const TO_UNIX: u64 = 11_644_473_600 * 10_000_000;

    // SAFETY: plain Win32 calls on a handle opened here and closed before
    // returning; the times are written into values owned here.
    unsafe {
        let handle = OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let running = WaitForSingleObject(handle, 0) == WAIT_TIMEOUT;
        let (mut creation, mut exit, mut kernel, mut user) =
            (FileTime::default(), FileTime::default(), FileTime::default(), FileTime::default());
        let read = GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) != 0;
        CloseHandle(handle);
        if !running || !read {
            return None;
        }
        let ticks = (u64::from(creation.high) << 32 | u64::from(creation.low)).checked_sub(TO_UNIX)?;
        Some(SystemTime::UNIX_EPOCH + Duration::from_nanos(ticks.saturating_mul(100)))
    }
}

/// When the process that runs under this number started; `None` when none
/// runs under it, or one that has ended and is not yet collected.
#[cfg(target_os = "linux")]
pub fn started(pid: u32) -> Option<SystemTime> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // After the program's name (in brackets, which may hold brackets and
    // blanks): the state (field 3), …, the start in ticks since the
    // computer started (field 22).
    let fields: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
    if matches!(fields.first(), Some(&("Z" | "X")) | None) {
        return None;
    }
    let ticks: u64 = fields.get(19)?.parse().ok()?;
    let uptime: f64 =
        std::fs::read_to_string("/proc/uptime").ok()?.split_whitespace().next()?.parse().ok()?;
    let now = SystemTime::now();
    // SAFETY: sysconf only reads a setting of the system.
    let per_second = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    let per_second = if per_second > 0 { per_second as f64 } else { 100.0 };
    let ago = (uptime - ticks as f64 / per_second).max(0.0);
    now.checked_sub(Duration::from_secs_f64(ago))
}

/// When the process that runs under this number started (to the second, as
/// `ps` says how long it has run); `None` when none runs under it, or one
/// that has ended and is not yet collected.
#[cfg(not(any(windows, target_os = "linux")))]
pub fn started(pid: u32) -> Option<SystemTime> {
    let output = std::process::Command::new("ps")
        .args(["-o", "stat=,etime=", "-p", &pid.to_string()])
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    let now = SystemTime::now();
    let text = String::from_utf8_lossy(&output.stdout);
    let mut fields = text.split_whitespace();
    let (state, ran) = (fields.next()?, fields.next()?);
    if state.starts_with('Z') {
        return None;
    }
    // `[[days-]hours:]minutes:seconds`.
    let (days, clock) = match ran.split_once('-') {
        Some((days, clock)) => (days.parse::<u64>().ok()?, clock),
        None => (0, ran),
    };
    let mut seconds = 0u64;
    for part in clock.split(':') {
        seconds = seconds * 60 + part.parse::<u64>().ok()?;
    }
    now.checked_sub(Duration::from_secs(days * 86_400 + seconds))
}
