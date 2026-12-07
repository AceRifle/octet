//! Starting the browser on Windows.
//!
//! - Two anonymous pipes; the browser's ends are named to it with
//!   `--remote-debugging-io-pipes=<read>,<write>` (the handle values as
//!   decimal numbers, its reading end first; Chromium's own ChromeDriver does
//!   the same in `chrome/test/chromedriver/net/pipe_builder.cc`).
//! - Exactly those two handles are passed on: `CreateProcessW` with an
//!   explicit list (`PROC_THREAD_ATTRIBUTE_HANDLE_LIST`), and no standard
//!   input, output or error. Rust's `Command` would pass on every handle of
//!   this process that may be inherited.
//! - The browser starts suspended, is put into a job object of its own that
//!   kills everything in it when its last handle closes, and only then runs:
//!   every process it starts is in the job from the beginning. The job's
//!   handle is held by this process alone (it cannot be inherited), so when
//!   this process ends, however it ends, Windows closes the handle and the
//!   whole browser goes.

use std::ffi::{c_void, OsStr, OsString};
use std::fs::File;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    GetLastError, SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicProcessIdList,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
    TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess, InitializeProcThreadAttributeList,
    ResumeThread, TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject, CREATE_NO_WINDOW,
    CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, EXTENDED_STARTUPINFO_PRESENT, LPPROC_THREAD_ATTRIBUTE_LIST,
    PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, STARTF_USESTDHANDLES, STARTUPINFOEXW,
};

/// A started browser: its process and the job that holds it and all it
/// started.
pub struct Process {
    pid: u32,
    process: OwnedHandle,
    job: OwnedHandle,
    /// The values the browser was given for its two pipe ends (for the
    /// trial's check of what it holds).
    pub(crate) pipe_values: (usize, usize),
    /// The browser's log, for what Octet has to say there.
    log: PathBuf,
}

/// The browser's pipe, from this side.
pub struct Ends {
    pub from_browser: File,
    pub to_browser: File,
}

fn last_error(what: &str) -> String {
    format!("{what} failed ({})", std::io::Error::last_os_error())
}

/// An anonymous pipe: (read, write), neither inheritable.
fn pipe() -> Result<(OwnedHandle, OwnedHandle), String> {
    let mut read: HANDLE = null_mut();
    let mut write: HANDLE = null_mut();
    // SAFETY: two out-pointers to handles; null attributes make handles that
    // are not inherited.
    if unsafe { CreatePipe(&mut read, &mut write, null(), 0) } == 0 {
        return Err(last_error("making a pipe"));
    }
    // SAFETY: both handles were just made and belong to nobody else.
    Ok(unsafe { (OwnedHandle::from_raw_handle(read), OwnedHandle::from_raw_handle(write)) })
}

fn raw(handle: &OwnedHandle) -> HANDLE {
    use std::os::windows::io::AsRawHandle;
    handle.as_raw_handle()
}

/// Quote one argument the way the C runtime reads a command line back.
pub(crate) fn quote(arg: &OsStr, line: &mut Vec<u16>) {
    let wide: Vec<u16> = arg.encode_wide().collect();
    let needs =
        wide.is_empty() || wide.iter().any(|&c| c == b' ' as u16 || c == b'\t' as u16 || c == b'"' as u16);
    if !needs {
        line.extend_from_slice(&wide);
        return;
    }
    line.push(b'"' as u16);
    let mut backslashes = 0usize;
    for &c in &wide {
        if c == b'\\' as u16 {
            backslashes += 1;
        } else {
            if c == b'"' as u16 {
                line.extend(std::iter::repeat_n(b'\\' as u16, backslashes + 1));
            }
            backslashes = 0;
        }
        line.push(c);
    }
    line.extend(std::iter::repeat_n(b'\\' as u16, backslashes));
    line.push(b'"' as u16);
}

fn command_line(program: &Path, args: &[OsString]) -> Vec<u16> {
    let mut line = Vec::new();
    quote(program.as_os_str(), &mut line);
    for arg in args {
        line.push(b' ' as u16);
        quote(arg, &mut line);
    }
    line.push(0);
    line
}

/// Whether an environment variable of this process is kept from the browser.
///
/// - `OCTET_*`: nothing of Octet's own settings is the browser's business.
/// - `__COMPAT_LAYER`: Windows' Program Compatibility Assistant attaches shims
///   such as `DetectorsAppHealth` when an app is launched from a browser's
///   downloads or an installer; Chromium/Edge exits immediately with code 0
///   when it inherits one.
fn stripped(key: &OsStr) -> bool {
    key.to_string_lossy().to_ascii_uppercase().starts_with("OCTET_")
        || key.eq_ignore_ascii_case(OsStr::new("__COMPAT_LAYER"))
}

/// Build a Windows `CREATE_UNICODE_ENVIRONMENT` block from `entries`, sorted
/// by variable name (case-insensitive Unicode order, as `CreateProcessW`
/// requires).
fn build_environment(entries: impl IntoIterator<Item = (OsString, OsString)>) -> Vec<u16> {
    let mut pairs: Vec<(Vec<u16>, Vec<u16>)> = entries
        .into_iter()
        .map(|(key, value)| (key.encode_wide().collect(), value.encode_wide().collect()))
        .collect();
    pairs.sort_by(|(a, _), (b, _)| {
        a.iter()
            .map(|&c| if c <= 0x7f { (c as u8).to_ascii_uppercase() as u16 } else { c })
            .cmp(b.iter().map(|&c| if c <= 0x7f { (c as u8).to_ascii_uppercase() as u16 } else { c }))
    });
    let mut block = Vec::new();
    for (key, value) in pairs {
        block.extend_from_slice(&key);
        block.push(b'=' as u16);
        block.extend_from_slice(&value);
        block.push(0);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    block
}

/// This process's environment, without Octet's own variables or inherited
/// Windows compatibility shims, with `set` put in.
fn environment(set: &[(OsString, OsString)]) -> Vec<u16> {
    let replaced = |key: &OsStr| set.iter().any(|(name, _)| name.eq_ignore_ascii_case(key));
    let own = std::env::vars_os().filter(|(key, _)| !stripped(key) && !replaced(key));
    build_environment(own.chain(set.iter().cloned()))
}

/// Start `program` with `args` and the two pipe flags added at the end.
pub fn start(
    program: &Path,
    mut args: Vec<OsString>,
    env: &[(OsString, OsString)],
    log: &Path,
) -> Result<(Process, Ends), String> {
    let (browser_reads, we_write) = pipe()?;
    let (we_read, browser_writes) = pipe()?;
    let values = (raw(&browser_reads) as usize, raw(&browser_writes) as usize);
    args.push("--remote-debugging-pipe".into());
    args.push(format!("--remote-debugging-io-pipes={},{}", values.0, values.1).into());
    let mut line = command_line(program, &args);
    let program_wide: Vec<u16> = program.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut environment = environment(env);

    // SAFETY: plain Win32 calls with structures of their true sizes. The
    // attribute list lives in `list` until it is deleted below; the handle
    // list it points to (`inherit`) lives until after `CreateProcessW`.
    unsafe {
        let job = CreateJobObjectW(null(), null());
        if job.is_null() {
            return Err(last_error("making a job object"));
        }
        let job = OwnedHandle::from_raw_handle(job);
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            raw(&job),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        ) == 0
        {
            return Err(last_error("setting up the job object"));
        }

        // The two ends must be inheritable to be put on the list; the list
        // makes sure nothing else is.
        for end in [&browser_reads, &browser_writes] {
            if SetHandleInformation(raw(end), HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) == 0 {
                return Err(last_error("handing over the pipe"));
            }
        }
        let inherit: [HANDLE; 2] = [raw(&browser_reads), raw(&browser_writes)];

        let mut size = 0usize;
        InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size);
        let mut list = vec![0u8; size];
        let list_ptr: LPPROC_THREAD_ATTRIBUTE_LIST = list.as_mut_ptr().cast();
        if InitializeProcThreadAttributeList(list_ptr, 1, 0, &mut size) == 0 {
            return Err(last_error("preparing the start"));
        }
        let started = (|| {
            if UpdateProcThreadAttribute(
                list_ptr,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                inherit.as_ptr().cast::<c_void>(),
                std::mem::size_of_val(&inherit),
                null_mut(),
                null(),
            ) == 0
            {
                return Err(last_error("naming the handles to pass on"));
            }
            let mut startup: STARTUPINFOEXW = std::mem::zeroed();
            startup.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
            // No standard input, output or error at all: what the browser
            // says goes to its log file.
            startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            startup.lpAttributeList = list_ptr;
            let mut info: PROCESS_INFORMATION = std::mem::zeroed();
            let ok = CreateProcessW(
                program_wide.as_ptr(),
                line.as_mut_ptr(),
                null(),
                null(),
                1,
                CREATE_SUSPENDED
                    | EXTENDED_STARTUPINFO_PRESENT
                    | CREATE_UNICODE_ENVIRONMENT
                    | CREATE_NO_WINDOW,
                environment.as_mut_ptr().cast(),
                null(),
                &raw const startup.StartupInfo,
                &mut info,
            );
            if ok == 0 {
                let code = GetLastError();
                return Err(match code {
                    2 | 3 => format!("{} is not there.", program.display()),
                    5 => format!("Windows did not allow {} to be started.", program.display()),
                    _ => {
                        format!("starting {} failed ({})", program.display(), std::io::Error::last_os_error())
                    }
                });
            }
            Ok(info)
        })();
        DeleteProcThreadAttributeList(list_ptr);
        let info = started?;
        let process = OwnedHandle::from_raw_handle(info.hProcess);
        let thread = OwnedHandle::from_raw_handle(info.hThread);
        if AssignProcessToJobObject(raw(&job), raw(&process)) == 0 {
            let why = last_error("tying the browser to Octet");
            TerminateProcess(raw(&process), 1);
            return Err(why);
        }
        if ResumeThread(raw(&thread)) == u32::MAX {
            let why = last_error("letting the browser run");
            TerminateJobObject(raw(&job), 1);
            return Err(why);
        }
        drop(thread);
        // The browser holds its ends now; ours are closed, so that the pipe
        // ends for us when the browser goes.
        drop(browser_reads);
        drop(browser_writes);
        let ends = Ends { from_browser: File::from(we_read), to_browser: File::from(we_write) };
        Ok((
            Process { pid: info.dwProcessId, process, job, pipe_values: values, log: log.to_path_buf() },
            ends,
        ))
    }
}

impl Process {
    pub fn id(&self) -> u32 {
        self.pid
    }

    /// The exit code once the browser has ended; `None` while it runs.
    pub fn exit_code(&self) -> Option<u32> {
        // SAFETY: a valid process handle owned by `self`.
        unsafe {
            if WaitForSingleObject(raw(&self.process), 0) != WAIT_OBJECT_0 {
                return None;
            }
            let mut code = 0u32;
            GetExitCodeProcess(raw(&self.process), &mut code);
            Some(code)
        }
    }

    /// Stop the browser and everything it started, now, and wait (up to
    /// [`super::KILL_WAIT`]) until none of it is left: Windows only begins
    /// to end the job's processes when asked, and a process stays in the
    /// job's list until it has ended.
    pub fn kill(&self) {
        // SAFETY: a valid job handle owned by `self`.
        unsafe {
            TerminateJobObject(raw(&self.job), 1);
        }
        let began = std::time::Instant::now();
        loop {
            let left = self.ids();
            if left.is_empty() {
                return;
            }
            if began.elapsed() >= super::KILL_WAIT {
                super::left_after_kill(&self.log, &left);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// Wait up to `limit` for the browser's own process to end.
    pub fn wait(&self, limit: std::time::Duration) -> bool {
        // SAFETY: a valid process handle owned by `self`.
        unsafe {
            WaitForSingleObject(raw(&self.process), limit.as_millis().min(u32::MAX as u128 - 1) as u32) == 0
        }
    }

    /// Every process of the browser that is still running.
    pub fn ids(&self) -> Vec<u32> {
        #[repr(C)]
        struct List {
            assigned: u32,
            in_list: u32,
            ids: [usize; 512],
        }
        let mut list = List { assigned: 0, in_list: 0, ids: [0; 512] };
        // SAFETY: the structure has the layout of JOBOBJECT_BASIC_PROCESS_ID_LIST
        // with room for 512 ids, and its true size is given.
        let ok = unsafe {
            QueryInformationJobObject(
                raw(&self.job),
                JobObjectBasicProcessIdList,
                (&raw mut list).cast(),
                std::mem::size_of::<List>() as u32,
                null_mut(),
            )
        };
        if ok == 0 {
            return Vec::new();
        }
        list.ids[..list.in_list as usize].iter().map(|&id| id as u32).collect()
    }

    /// Whether every process of the browser has ended.
    pub fn all_gone(&self) -> bool {
        self.ids().is_empty()
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.kill();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quoted(arg: &str) -> String {
        let mut line = Vec::new();
        quote(OsStr::new(arg), &mut line);
        String::from_utf16(&line).unwrap()
    }

    #[test]
    fn arguments_are_quoted_as_the_c_runtime_reads_them() {
        assert_eq!(quoted("--headless"), "--headless");
        assert_eq!(quoted(""), "\"\"");
        assert_eq!(quoted(r"--user-data-dir=C:\Users\a b\p"), r#""--user-data-dir=C:\Users\a b\p""#);
        assert_eq!(quoted(r"C:\a b\"), r#""C:\a b\\""#);
        assert_eq!(quoted(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(quoted(r#"a\"b c"#), r#""a\\\"b c""#);
        assert_eq!(quoted(r"no\space"), r"no\space");
    }

    #[test]
    fn environment_block_is_sorted_and_strips_octet_and_compat_shims() {
        assert!(stripped(OsStr::new("OCTET_HOME")));
        assert!(stripped(OsStr::new("octet_secret_store")));
        assert!(stripped(OsStr::new("__COMPAT_LAYER")));
        assert!(stripped(OsStr::new("__compat_layer")));
        assert!(!stripped(OsStr::new("TEMP")));

        let block = build_environment([
            (OsString::from("windir"), OsString::from(r"C:\Windows")),
            (OsString::from("TEMP"), OsString::from(r"C:\tmp")),
            (OsString::from("AppData"), OsString::from(r"C:\app")),
        ]);
        let entries: Vec<String> = block
            .split(|&c| c == 0)
            .filter(|part| !part.is_empty())
            .map(|part| String::from_utf16(part).unwrap())
            .collect();
        assert_eq!(entries, [r"AppData=C:\app", r"TEMP=C:\tmp", r"windir=C:\Windows"]);
        assert!(block.ends_with(&[0, 0]));
    }
}
