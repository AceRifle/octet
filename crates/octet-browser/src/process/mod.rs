//! Starting the browser's process with its private pipe, and making sure it
//! goes when its owner goes.

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod other;
#[cfg(any(test, target_os = "linux", target_os = "macos"))]
mod temp;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub use other::{Ends, Process};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use unix::{Ends, Process};
#[cfg(windows)]
pub use windows::{Ends, Process};

use std::ffi::OsString;
use std::path::Path;

/// Start `program` with `args`, controlled over a private pipe (the pipe's
/// flags are added here), with a folder for temporary files of its own (so
/// that nothing of it lands in the user's own). On Windows that folder is
/// `temp` (in the profile). On Linux and macOS it is a short, private folder
/// made for this start under the system's temporary folder and removed when
/// the browser has stopped (`temp.rs` says why: a folder in the profile can
/// make the path of the browser's socket too long). `log` is where the
/// browser's own output may go (Unix: its standard output and error; Windows
/// passes nothing on but the pipe, so the browser writes its log there itself).
pub fn start(
    program: &Path,
    args: Vec<OsString>,
    temp: &Path,
    log: &Path,
) -> Result<(Process, Ends), String> {
    #[cfg(windows)]
    {
        let _ = std::fs::create_dir_all(temp);
        let temp = OsString::from(temp);
        let env = [("TEMP".into(), temp.clone()), ("TMP".into(), temp)];
        windows::start(program, args, &env, log)
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let _ = temp;
        let private = temp::Private::make()?;
        let env = [("TMPDIR".into(), OsString::from(private.path()))];
        let output = std::fs::OpenOptions::new().create(true).append(true).open(log).ok();
        unix::start(program, args, &env, output, private, log)
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = (program, args, temp, log);
        Err("Octet starts a browser on Windows, macOS and Linux only.".into())
    }
}

/// How long ending the browser ([`Process::kill`]) waits for its processes
/// to be gone. The system ends a process told to end a moment later, not at
/// once (later still when it was busy), and a browser is stopped only once
/// none of its processes is left: one still there may still hold its
/// profile. It never waits longer; what is still there then is written in
/// the browser's log.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
const KILL_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// The processes of the browser still there [`KILL_WAIT`] after it was
/// ended, written at the end of its log (where the browser writes too).
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn left_after_kill(log: &Path, left: &[u32]) {
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(log) {
        let _ = writeln!(
            file,
            "Octet: {} processes of the browser were still there {} seconds after it was ended: {left:?}",
            left.len(),
            KILL_WAIT.as_secs()
        );
    }
}
