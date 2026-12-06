//! Linux: Landlock. The helper restricts itself and then becomes the
//! command, so the command and everything it starts are held the same way
//! and can never get the rights back.

use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::path::Path;

use landlock::{
    path_beneath_rules, Access, AccessFs, CompatLevel, Compatible, Ruleset, RulesetAttr, RulesetCreatedAttr,
    RulesetStatus, ABI,
};

use crate::Walls;

/// The oldest Landlock that is enough. Before it a held command could
/// still empty a file anywhere (truncating was not covered), which would
/// make the walls a pretence.
const NEEDED: ABI = ABI::V3;
const NEEDED_NUMBER: i64 = 3;

/// Things under `/dev` that programs write to as a matter of course.
const DEVICES: [&str; 8] = [
    "/dev/null",
    "/dev/zero",
    "/dev/full",
    "/dev/random",
    "/dev/urandom",
    "/dev/tty",
    "/dev/ptmx",
    "/dev/pts",
];

/// Which Landlock the running system has; below 1 when it has none.
fn version() -> i64 {
    const VERSION: libc::c_ulong = 1; // LANDLOCK_CREATE_RULESET_VERSION
                                      // SAFETY: asks for a number only; no memory is passed.
    unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<libc::c_void>(),
            0 as libc::size_t,
            VERSION,
        ) as i64
    }
}

pub fn available() -> Result<(), String> {
    match version() {
        version if version >= NEEDED_NUMBER => Ok(()),
        version if version >= 1 => {
            Err("This Linux is too old to hold commands to the project (that takes Linux 6.2 or newer)."
                .into())
        }
        _ => {
            Err("This Linux cannot hold commands to the project (Landlock is missing or switched off)."
                .into())
        }
    }
}

fn restrict(walls: &Walls) -> Result<(), String> {
    let everything = AccessFs::from_all(NEEDED);
    let looking = AccessFs::from_read(NEEDED);
    let device = looking | AccessFs::WriteFile | AccessFs::Truncate;
    let writable: Vec<&Path> =
        walls.writable.iter().map(|folder| folder.as_path()).chain([walls.scratch.as_path()]).collect();
    let said = |err: landlock::RulesetError| err.to_string();
    let status = Ruleset::default()
        // All of it or nothing: a half-built wall is not reported as one.
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(everything)
        .map_err(said)?
        .create()
        .map_err(said)?
        .add_rules(path_beneath_rules(["/"], looking))
        .map_err(said)?
        .add_rules(path_beneath_rules(writable, everything))
        .map_err(said)?
        .add_rules(path_beneath_rules(DEVICES, device))
        .map_err(said)?
        .restrict_self()
        .map_err(said)?;
    if status.ruleset != RulesetStatus::FullyEnforced || !status.no_new_privs {
        return Err("the system did not put up all of the walls".into());
    }
    Ok(())
}

pub fn start(walls: &Walls, command: &[OsString]) -> Result<i32, String> {
    restrict(walls)?;
    // Only returns when the command could not be started.
    let err =
        std::process::Command::new(&command[0]).args(&command[1..]).env("TMPDIR", &walls.scratch).exec();
    Err(format!("{} could not be started: {err}", command[0].to_string_lossy()))
}
