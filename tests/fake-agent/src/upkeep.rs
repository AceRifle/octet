//! A program that prints its version and updates itself, for the tests of
//! Octet's updates of the subscriptions' programs (`provider_updates`).
//!
//! It is the stand-in copied to where a real program would be installed
//! (`<home>/.local/bin/claude.exe`, an npm folder, …) and to where a
//! package manager would be (`npm`, `winget`, `brew`). What it does is cued
//! by files next to the copy, named after it:
//!
//! - `<copy>.version`: the version it says to `--version`, word for word
//!   (`2.1.326 (Claude Code)`). Without it the stand-in is not this one.
//! - `<copy>.update`: how `update`, `install` and `upgrade` go, one
//!   `key=value` a line: `say=<line>` (printed, as many as given),
//!   `to=<version>` (written into `write`'s file, by default its own
//!   `.version`, keeping what follows the number), `write=<file>`,
//!   `wait_ms=<n>` (before it ends), `fail=<code>` (says so on its error
//!   output and ends with that code, changing nothing), `hang=1` (starts a
//!   child of its own that sleeps, writes its id to `<copy>.child`, and
//!   sleeps itself, never ending), `env=<prefix>` (prints `env: NAME=value`
//!   for each variable it has whose name starts with the prefix, in any
//!   letter case), `install_to=<file>` with `install_version=<text>` (the
//!   stand-in of a maker's installer: copies itself to that file, with a
//!   `.version` cue saying the text, as the real program lands there).
//! - `<copy>.calls`: every start is written down here, its arguments as a
//!   JSON list, one start a line.
//! - `<copy>.pids`: every other start of the copy (as the program a
//!   thread runs) writes its process id here, one a line. With `alone=1`
//!   among the cues an update first looks whether any of them still runs:
//!   if one does it says `still running: <id>` and ends with code 9,
//!   changing nothing (a running program cannot be replaced on Windows).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Handle a start that is this stand-in's, and say how it ended; None for
/// a start that is not.
pub fn run(args: &[String]) -> Option<i32> {
    if args.first().map(String::as_str) == Some("__upkeep-sleep") {
        std::thread::sleep(Duration::from_secs(600));
        return Some(0);
    }
    let me = std::env::current_exe().ok()?;
    let version = cue(&me, "version");
    let update = cue(&me, "update");
    if !version.is_file() && !update.is_file() {
        return None;
    }
    let first = args.first().map(String::as_str);
    let ours = match first {
        Some("--version") => version.is_file(),
        Some("update" | "install" | "upgrade") => update.is_file(),
        _ => false,
    };
    if !ours {
        // The copy run as the program itself: its id is written down.
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(cue(&me, "pids")) {
            let _ = file.write_all(format!("{}\n", std::process::id()).as_bytes());
        }
        return None;
    }
    record(&me, args);
    if first == Some("--version") {
        let text = std::fs::read_to_string(&version).unwrap_or_default();
        println!("{}", text.trim());
        return Some(0);
    }
    Some(update_itself(&me, &std::fs::read_to_string(&update).unwrap_or_default()))
}

fn cue(me: &Path, what: &str) -> PathBuf {
    let mut name = me.as_os_str().to_owned();
    name.push(format!(".{what}"));
    PathBuf::from(name)
}

fn record(me: &Path, args: &[String]) {
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(cue(me, "calls")) {
        // One write for the whole line: starts that write at the same
        // moment (an update, and Octet reading the version) do not mix.
        let _ = file.write_all(format!("{}\n", serde_json::to_string(args).unwrap_or_default()).as_bytes());
    }
}

fn update_itself(me: &Path, cues: &str) -> i32 {
    let mut write = cue(me, "version");
    let (mut to, mut wait, mut fail, mut hang, mut alone) = (None, 0u64, None, false, false);
    let (mut install_to, mut install_version) = (None::<PathBuf>, String::new());
    for line in cues.lines() {
        let Some((key, value)) = line.split_once('=') else { continue };
        match key.trim() {
            "say" => {
                println!("{value}");
                let _ = std::io::stdout().flush();
            }
            "to" => to = Some(value.trim().to_string()),
            "write" => write = PathBuf::from(value.trim()),
            "wait_ms" => wait = value.trim().parse().unwrap_or(0),
            "fail" => fail = value.trim().parse::<i32>().ok(),
            "hang" => hang = value.trim() == "1",
            "alone" => alone = value.trim() == "1",
            "env" => {
                let prefix = value.trim().to_uppercase();
                let mut seen: Vec<(String, String)> = std::env::vars_os()
                    .map(|(name, value)| {
                        (name.to_string_lossy().into_owned(), value.to_string_lossy().into_owned())
                    })
                    .filter(|(name, _)| name.to_uppercase().starts_with(&prefix))
                    .collect();
                seen.sort();
                for (name, value) in seen {
                    println!("env: {name}={value}");
                }
                let _ = std::io::stdout().flush();
            }
            "install_to" => install_to = Some(PathBuf::from(value.trim())),
            "install_version" => install_version = value.trim().to_string(),
            _ => {}
        }
    }
    if alone {
        let ids = std::fs::read_to_string(cue(me, "pids")).unwrap_or_default();
        let me_now = std::process::id();
        let running = ids
            .lines()
            .filter_map(|line| line.trim().parse::<u32>().ok())
            .find(|&pid| pid != me_now && octet_core::proc::is_alive(pid));
        if let Some(pid) = running {
            println!("still running: {pid}");
            return 9;
        }
    }
    if hang {
        if let Ok(child) = std::process::Command::new(me).arg("__upkeep-sleep").spawn() {
            let _ = std::fs::write(cue(me, "child"), child.id().to_string());
        }
        std::thread::sleep(Duration::from_secs(600));
        return 0;
    }
    std::thread::sleep(Duration::from_millis(wait));
    if let Some(code) = fail {
        eprintln!("Error: the stand-in was told to fail");
        return code;
    }
    if let Some(dest) = install_to {
        let copied = dest
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::copy(me, &dest).map(|_| ()))
            .and_then(|()| std::fs::write(cue(&dest, "version"), &install_version));
        if let Err(err) = copied {
            eprintln!("Error: could not install to {}: {err}", dest.display());
            return 1;
        }
        println!("Installed to {}", dest.display());
    }
    if let Some(to) = to {
        let before = std::fs::read_to_string(&write).unwrap_or_default();
        let rest = before.trim().split_once(' ').map(|(_, rest)| format!(" {rest}")).unwrap_or_default();
        let _ = std::fs::write(&write, format!("{to}{rest}"));
        println!("Successfully updated to version {to}");
    }
    0
}
