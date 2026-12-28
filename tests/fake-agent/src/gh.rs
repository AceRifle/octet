//! A stand-in for the GitHub CLI (`gh`), for a test that names a folder
//! for it (`OCTET_FAKE_GH`, or a folder `fake-gh` in the test's Octet home)
//! and starts this program as `gh` (`OCTET_GH_BIN`). Every call is written
//! down in `calls.txt` in that folder, a line each; each `pr view` also in
//! `views.jsonl` (the folder it was asked in, its arguments, and whether
//! it was asked not to look for its own updates).
//!
//! What it knows:
//!
//! - `gh auth status`: signed in when the folder holds a file `signed-in`,
//!   else what `gh` says when nobody is.
//! - `gh pr view --json …`: what the file `pr-view.json` holds (exit 0);
//!   without it, that there is no pull request for the branch (exit 1).
//!   With a file `pr-view-signed-out`, what `gh` says when nobody is signed
//!   in (exit 4). With a file `pr-view-network`, what `gh` says when it
//!   cannot reach GitHub (exit 1); with `pr-view-garbled`, something that is
//!   not the JSON asked for (exit 0). With a file `pr-view-hang`, it never answers: it writes
//!   its process id to `hang.pid`, starts a program of its own that does the
//!   same into `hang-child.pid`, and waits ten minutes.
//! - `gh pr create …`: the address of a new pull request (exit 0).
//! - With a file `logins.json` (`[{"host", "login", "token", "active"}]`):
//!   `gh auth status --json hosts` lists those logins (never a token), and
//!   `gh auth token --hostname <host> --user <login>` prints that login's
//!   token, or fails as `gh` does for a login it does not have. (Without
//!   the file, `auth status --json` answers as a `gh` that is too old for
//!   it: its words, below.)
//!
//! Every call also goes into `env.jsonl`: its arguments, the last six
//! characters of `GH_TOKEN` and `GH_ENTERPRISE_TOKEN` (never a whole token,
//! so that a test can look for a token everywhere in the home), `GH_HOST`,
//! and whether `GITHUB_TOKEN` was there.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The stand-in's folder, when this program was started as `gh` by Octet
/// (which always asks it not to prompt), so that the same test's other
/// stand-ins (`claude auth …`) are not taken for it.
pub fn folder() -> Option<PathBuf> {
    std::env::var_os("GH_PROMPT_DISABLED")?;
    if let Some(named) = std::env::var_os("OCTET_FAKE_GH").filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(named));
    }
    let home = std::env::var_os("OCTET_HOME").filter(|value| !value.is_empty())?;
    Some(Path::new(&home).join("fake-gh")).filter(|folder| folder.is_dir())
}

/// The address `gh pr create` answers with.
pub const CREATED: &str = "https://github.com/octet-test/project/pull/7";

pub fn run(folder: &Path, args: &[String]) -> i32 {
    if let Ok(mut calls) =
        std::fs::OpenOptions::new().create(true).append(true).open(folder.join("calls.txt"))
    {
        let _ = calls.write_all(format!("{}\n", args.join(" ")).as_bytes());
    }
    let tail = |name: &str| {
        std::env::var(name).ok().map(|value| {
            let chars: Vec<char> = value.chars().collect();
            chars[chars.len().saturating_sub(6)..].iter().collect::<String>()
        })
    };
    let seen = serde_json::json!({
        "args": args,
        "token_tail": tail("GH_TOKEN"),
        "enterprise_tail": tail("GH_ENTERPRISE_TOKEN"),
        "host": std::env::var("GH_HOST").ok(),
        "github_token_set": std::env::var_os("GITHUB_TOKEN").is_some(),
    });
    if let Ok(mut env) = std::fs::OpenOptions::new().create(true).append(true).open(folder.join("env.jsonl"))
    {
        let _ = env.write_all(format!("{seen}\n").as_bytes());
    }
    let logins: Option<Vec<serde_json::Value>> = std::fs::read_to_string(folder.join("logins.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok());
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["auth", "status", "--json", "hosts"] if logins.is_some() => {
            let mut hosts = serde_json::Map::new();
            for login in logins.iter().flatten() {
                let host = login["host"].as_str().unwrap_or("github.com").to_string();
                let entry = serde_json::json!({
                    "state": "success",
                    "active": login["active"].as_bool().unwrap_or(false),
                    "host": host,
                    "login": login["login"],
                    "tokenSource": "keyring",
                });
                hosts
                    .entry(host)
                    .or_insert_with(|| serde_json::json!([]))
                    .as_array_mut()
                    .unwrap()
                    .push(entry);
            }
            println!("{}", serde_json::json!({ "hosts": hosts }));
            0
        }
        ["auth", "token", "--hostname", host, "--user", user] => {
            let found = logins.iter().flatten().find(|login| {
                login["host"].as_str().unwrap_or("github.com") == *host
                    && login["login"].as_str() == Some(*user)
            });
            match found.and_then(|login| login["token"].as_str()) {
                Some(token) => {
                    println!("{token}");
                    0
                }
                None => {
                    eprintln!("no oauth token found for {host} account {user}");
                    1
                }
            }
        }
        ["auth", "status", "--json", ..] => {
            eprintln!("unknown flag: --json");
            1
        }
        ["auth", "status", ..] if folder.join("signed-in").exists() => {
            println!("github.com\n  ✓ Logged in to github.com account octet-test (keyring)");
            0
        }
        ["auth", "status", ..] => {
            eprintln!("You are not logged into any GitHub hosts. To log in, run: gh auth login");
            1
        }
        ["pr", "view", ..] => view(folder, args),
        ["pr", "checks", ..] => checks(folder),
        ["pr", "create", ..] => {
            println!("Creating pull request for the branch into main\n\n{CREATED}");
            0
        }
        ["api", endpoint, ..] if endpoint.ends_with("/comments") => {
            match std::fs::read_to_string(folder.join("pr-inline-comments.json")) {
                Ok(json) => {
                    println!("{}", json.trim());
                    0
                }
                Err(_) => {
                    println!("[]");
                    0
                }
            }
        }
        ["run", "rerun", ..] => {
            if folder.join("run-rerun-fail").exists() {
                eprintln!("could not re-run workflow");
                1
            } else {
                0
            }
        }
        // What `pr view` starts when it is to hang (see the top).
        ["hang-child"] => hang(folder, "hang-child.pid"),
        _ => {
            eprintln!("unknown command for the stand-in gh: {}", args.join(" "));
            2
        }
    }
}

fn view(folder: &Path, args: &[String]) -> i32 {
    let seen = serde_json::json!({
        "cwd": std::env::current_dir().map(|dir| dir.to_string_lossy().into_owned()).unwrap_or_default(),
        "args": args,
        "no_update_notifier": std::env::var("GH_NO_UPDATE_NOTIFIER").as_deref() == Ok("1"),
    });
    if let Ok(mut views) =
        std::fs::OpenOptions::new().create(true).append(true).open(folder.join("views.jsonl"))
    {
        let _ = views.write_all(format!("{seen}\n").as_bytes());
    }
    if folder.join("pr-view-hang").exists() {
        if let Ok(me) = std::env::current_exe() {
            let _ = std::process::Command::new(me)
                .arg("hang-child")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
        }
        return hang(folder, "hang.pid");
    }
    if folder.join("pr-view-network").exists() {
        eprintln!("error connecting to api.github.com");
        eprintln!("check your internet connection or https://githubstatus.com");
        return 1;
    }
    if folder.join("pr-view-garbled").exists() {
        println!("this is not what was asked for");
        return 0;
    }
    if folder.join("pr-view-signed-out").exists() {
        eprintln!("To get started with GitHub CLI, please run:  gh auth login");
        eprintln!("Alternatively, populate the GH_TOKEN environment variable with a GitHub API authentication token.");
        return 4;
    }
    if args.windows(2).any(|w| w[0] == "--json" && w[1] == "comments,reviews") {
        return match std::fs::read_to_string(folder.join("pr-comments.json")) {
            Ok(json) => {
                println!("{}", json.trim());
                0
            }
            Err(_) => {
                println!(r#"{{"comments":[],"reviews":[]}}"#);
                0
            }
        };
    }
    match std::fs::read_to_string(folder.join("pr-view.json")) {
        Ok(json) => {
            println!("{}", json.trim());
            0
        }
        Err(_) => {
            eprintln!("no pull requests found for branch \"the-branch\"");
            1
        }
    }
}

fn checks(folder: &Path) -> i32 {
    let code = std::fs::read_to_string(folder.join("pr-checks-exit"))
        .ok()
        .and_then(|s| s.trim().parse::<i32>().ok())
        .unwrap_or(0);
    match std::fs::read_to_string(folder.join("pr-checks.json")) {
        Ok(json) => {
            println!("{}", json.trim());
            code
        }
        Err(_) => {
            eprintln!("no checks reported on the branch");
            1
        }
    }
}

fn hang(folder: &Path, pid_file: &str) -> i32 {
    let _ = std::fs::write(folder.join(pid_file), std::process::id().to_string());
    std::thread::sleep(Duration::from_secs(600));
    0
}
