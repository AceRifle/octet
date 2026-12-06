//! Holding a command to the folders it may change.
//!
//! A command the AI runs through Octet's own agent (the threads that use an
//! API key) is started behind walls the operating system keeps up: it can
//! read what the user can read, but it can only change files in the folders
//! it was given (the project the thread works in, as a rule) and in a
//! scratch folder for its temporary files. Everything the command starts is
//! held the same way.
//!
//! What this is not: the command still reaches the internet, still reads
//! every file the user can read, and can change anything inside the folders
//! it was given, build scripts and Git settings included. The walls keep a
//! mistake (or a model that was talked into something) from damaging the
//! rest of the computer; they do not make it safe to run a project nobody
//! trusts.
//!
//! How it is done:
//! - **Windows**: the command runs with less trust than the user has, and
//!   Octet marks the folders it may change as open to such programs (one
//!   entry in the folder's permissions, which stays). Windows does not
//!   tell one marked folder from another: a command could change another
//!   folder marked the same way.
//! - **Linux**: Landlock, from Linux 6.2 on. Older systems cannot do this,
//!   and [`available`] says so; Octet never pretends. Landlock holds back
//!   changes to what is in files and folders, not to their permissions and
//!   dates.
//!
//! The walls are put up by a small helper: `octet __confined …` (see
//! [`Walls::helper_args`]) calls [`run`], which starts the real command
//! behind them and ends with its exit code.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod macos;
#[cfg(windows)]
mod windows;

/// The first argument of the helper that starts a command behind walls.
pub const HELPER: &str = "__confined";

/// What the helper ends with when the walls could not be put up, so the
/// command was not started at all.
pub const SETUP_FAILED: i32 = 126;

/// Set to `off` to run commands without walls (for trying things out).
pub const SWITCH: &str = "OCTET_SANDBOX";

/// Where a command may change things.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Walls {
    /// Folders the command may change files in (and in everything below).
    pub writable: Vec<PathBuf>,
    /// A folder of the command's own for temporary files. It is made when
    /// it is not there, and is always writable.
    pub scratch: PathBuf,
}

impl Walls {
    /// What goes between the `octet` program and the command to run:
    /// `octet <these> <program> <arguments…>`.
    pub fn helper_args(&self) -> Vec<OsString> {
        let mut args: Vec<OsString> = vec![HELPER.into()];
        for folder in &self.writable {
            args.push("--write".into());
            args.push(folder.into());
        }
        args.push("--scratch".into());
        args.push((&self.scratch).into());
        args.push("--".into());
        args
    }
}

/// Whether this computer can hold a command back. `Err` is one sentence
/// saying why not, for the user.
pub fn available() -> Result<(), String> {
    if std::env::var(SWITCH).is_ok_and(|value| value.eq_ignore_ascii_case("off")) {
        return Err(format!("Holding commands to the project is switched off ({SWITCH}=off)."));
    }
    #[cfg(windows)]
    {
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        linux::available()
    }
    #[cfg(target_os = "macos")]
    {
        macos::available()
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        Err("Octet cannot hold commands to the project on this kind of computer yet.".into())
    }
}

/// The helper's whole job: start `command` behind `walls`, wait for it and
/// end with its exit code. Ends with [`SETUP_FAILED`], after saying why on
/// the error output, when the walls could not be put up.
pub fn run(walls: &Walls, command: &[OsString]) -> ! {
    let code = match start(walls, command) {
        Ok(code) => code,
        Err(why) => {
            eprintln!("Octet could not hold this command to the project, so it was not started: {why}");
            SETUP_FAILED
        }
    };
    std::process::exit(code)
}

/// Whether `folder` is too much to open to a command: a whole disk, the
/// user's home folder or something above it. Walls around that would hold
/// nothing in.
fn too_broad(folder: &Path, home: Option<&Path>) -> bool {
    folder.parent().is_none() || home.is_some_and(|home| home.starts_with(folder))
}

/// The user's home folder, and the folder that stands in for it where one
/// was set (`OCTET_USER_HOME`).
fn homes() -> Vec<PathBuf> {
    let system = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    [system, "OCTET_USER_HOME"]
        .into_iter()
        .filter_map(std::env::var_os)
        .filter(|home| !home.is_empty())
        .filter_map(|home| PathBuf::from(home).canonicalize().ok())
        .collect()
}

/// The walls with every folder made sure of: there, written the way the
/// system resolves it, and not too much to open.
fn resolved(walls: &Walls) -> Result<Walls, String> {
    std::fs::create_dir_all(&walls.scratch)
        .map_err(|err| format!("the folder {} could not be made: {err}", walls.scratch.display()))?;
    let homes = homes();
    let resolve = |folder: &PathBuf| {
        let real = folder
            .canonicalize()
            .map_err(|err| format!("the folder {} cannot be used: {err}", folder.display()))?;
        if too_broad(&real, None) || homes.iter().any(|home| too_broad(&real, Some(home))) {
            return Err(format!(
                "{} is your home folder, or a whole disk: holding a command to that would hold nothing in",
                folder.display()
            ));
        }
        Ok(real)
    };
    Ok(Walls {
        writable: walls.writable.iter().map(resolve).collect::<Result<_, _>>()?,
        scratch: resolve(&walls.scratch)?,
    })
}

/// Keep held commands out of `folder`, reading included, with everything
/// in it now and later (it must be there). `Ok(true)`: done; `Ok(false)`:
/// this kind of computer cannot.
///
/// - **Windows**: the folder is marked as asking the user's own trust of a
///   program that reads it, and a held command has less.
/// - **Linux**: not possible with these walls. Landlock only ever adds
///   what a command may do, and every held command may read all of `/`;
///   it cannot take one folder below that away again.
pub fn close_to_commands(folder: &Path) -> Result<bool, String> {
    #[cfg(windows)]
    {
        let real = folder
            .canonicalize()
            .map_err(|err| format!("the folder {} cannot be used: {err}", folder.display()))?;
        windows::close_folder(&real).map(|()| true)
    }
    #[cfg(not(windows))]
    {
        let _ = folder;
        Ok(false)
    }
}

/// Make ready for commands behind `walls`, and find out now whether they
/// can be put up at all: `Err` is why not, as part of a sentence. (On
/// Windows this is where the folders are opened to the commands, which
/// takes a moment the first time for a folder with very many files.)
pub fn prepare(walls: &Walls) -> Result<(), String> {
    let walls = resolved(walls)?;
    #[cfg(windows)]
    {
        windows::open_folders(&walls)
    }
    #[cfg(not(windows))]
    {
        let _ = walls;
        available()
    }
}

fn start(walls: &Walls, command: &[OsString]) -> Result<i32, String> {
    if command.is_empty() {
        return Err("no command was given".into());
    }
    let walls = resolved(walls)?;
    #[cfg(windows)]
    {
        windows::start(&walls, command)
    }
    #[cfg(target_os = "linux")]
    {
        linux::start(&walls, command)
    }
    #[cfg(target_os = "macos")]
    {
        macos::start(&walls, command)
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = walls;
        Err("this kind of computer is not supported yet".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_helper_is_told_where_the_command_may_write() {
        let walls = Walls {
            writable: vec!["/work/project".into(), "/work/repo/.git".into()],
            scratch: "/tmp/s".into(),
        };
        let args: Vec<String> =
            walls.helper_args().iter().map(|arg| arg.to_string_lossy().into_owned()).collect();
        assert_eq!(
            args,
            [
                "__confined",
                "--write",
                "/work/project",
                "--write",
                "/work/repo/.git",
                "--scratch",
                "/tmp/s",
                "--"
            ]
        );
        // A command that may change nothing still gets its scratch folder.
        let none = Walls { writable: vec![], scratch: "/tmp/s".into() };
        assert_eq!(none.helper_args().len(), 4);
    }

    #[test]
    fn the_home_folder_and_whole_disks_are_too_much_to_open() {
        let (root, home) = if cfg!(windows) {
            (Path::new(r"C:\"), Path::new(r"C:\Users\sam"))
        } else {
            (Path::new("/"), Path::new("/home/sam"))
        };
        assert!(too_broad(root, Some(home)));
        assert!(too_broad(root, None));
        assert!(too_broad(home, Some(home)));
        assert!(too_broad(home.parent().unwrap(), Some(home)));
        assert!(!too_broad(&home.join("Projects").join("shop"), Some(home)));
        assert!(!too_broad(&root.join("work"), Some(home)));
        // A folder that merely starts with the same letters is another folder.
        assert!(!too_broad(&home.with_file_name("sa"), Some(home)));
    }
}
