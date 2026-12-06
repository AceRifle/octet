//! A project's servers and the AI's server tools, end to end: `octet server
//! …`, the engine, Octet's tool server and the stand-in AI, against a
//! stand-in SSH server of the test's own (`common::ssh`, on 127.0.0.1 and a
//! free port). No test reaches a real server, the system's `ssh`, or
//! anything under the person's own `~/.ssh`.
//!
//! **Fenced from the person's key store:** every process of this test
//! program, the test itself included, runs with `OCTET_SECRET_STORE=file`
//! (`common::setup`, before anything else), so every key goes into the
//! test's scratch home as files; `fenced()` checks it before a key is
//! touched. (`project_servers_system.rs` is the same with
//! `file-as-system`.)

mod common;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::ssh::StandIn;
use common::*;
use octet_core::event::{ApprovalDecision, Event, EventKind};
use octet_core::model::PermissionMode;
use octet_core::proto::{ServerInfo, ServerRule};
use serde_json::Value;
use ssh_key::{Algorithm, LineEnding, PrivateKey};

/// The passphrase of the tests' locked keys.
const PASSPHRASE: &str = "correct horse battery";

/// The key store of every process here is files in the scratch home.
pub fn fenced() {
    let store = std::env::var("OCTET_SECRET_STORE").unwrap_or_default();
    assert!(store == "file" || store == "file-as-system", "the key store is not fenced: {store:?}");
}

/// Run `octet` with these arguments in the test's project, typing `input`
/// into it (a passphrase is read as a line when the input is no terminal).
fn octet_typed(h: &Harness, args: &[&str], input: &str) -> (bool, String) {
    let mut child = std::process::Command::new(octet_binary())
        .args(args)
        .current_dir(&h.project)
        .env("OCTET_HOME", h.paths.root())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("could not run octet");
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let output = child.wait_with_output().unwrap();
    let said =
        format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    (output.status.success(), said)
}

/// The questions in some events: (id, tool, summary, detail).
fn questions(events: &[Event]) -> Vec<(String, String, String, String)> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::ApprovalRequest { id, tool, summary, detail } => Some((
                id.clone(),
                tool.clone(),
                summary.clone(),
                detail.as_str().unwrap_or_default().to_string(),
            )),
            _ => None,
        })
        .collect()
}

/// What the one tool of a turn said, and whether it failed.
fn tool_said(events: &[Event]) -> (bool, String) {
    let said = answer(events);
    for (marker, failed) in [(" failed:\n", true), (" said:\n", false)] {
        if let Some(at) = said.find(marker) {
            return (failed, said[at + marker.len()..].trim().to_string());
        }
    }
    panic!("no tool answered: {said}");
}

/// A command's result, as the AI is told it.
fn ran(events: &[Event]) -> Value {
    let (failed, text) = tool_said(events);
    let value: Value = serde_json::Deserializer::from_str(&text)
        .into_iter::<Value>()
        .next()
        .unwrap_or_else(|| panic!("not a result: {text}"))
        .unwrap_or_else(|err| panic!("not a result ({err}): {text}"));
    assert_eq!(failed, value["timed_out"] == true, "{text}");
    value
}

/// Ask the AI to use a tool, and wait for Octet's question about it.
async fn asked(h: &mut Harness, thread: &str, cue: &str) -> (Vec<Event>, (String, String, String, String)) {
    h.client.send(thread, cue).await.unwrap();
    let events = h.until(thread, |kind| matches!(kind, EventKind::ApprovalRequest { .. })).await;
    let question = questions(&events).pop().unwrap();
    (events, question)
}

/// Answer the question, and the rest of the turn.
async fn answered(h: &mut Harness, thread: &str, mut events: Vec<Event>, id: &str, yes: bool) -> Vec<Event> {
    let decision = if yes { ApprovalDecision::Allow } else { ApprovalDecision::Deny };
    h.client.approve(thread, id, decision).await.unwrap();
    events.extend(h.turn(thread).await);
    events
}

fn cue(tool: &str, input: Value) -> String {
    format!("[server:{tool} {input}]")
}

async fn server(h: &Harness, folder: &Path, name: &str) -> ServerInfo {
    h.client
        .servers(folder)
        .await
        .unwrap()
        .into_iter()
        .find(|server| server.name == name)
        .expect("no such server")
}

/// The lines of a private key's body (between its first and last line).
fn body_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("-----") && line.len() >= 20)
        .map(str::to_string)
        .collect()
}

/// Every file under `root` (but under `skip`) that holds one of `needles`:
/// (file, needle).
pub fn found_in_files(root: &Path, skip: &[PathBuf], needles: &[String]) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if skip.iter().any(|skipped| path.starts_with(skipped)) {
                continue;
            }
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_file() {
                let Ok(bytes) = std::fs::read(&path) else { continue };
                let text = String::from_utf8_lossy(&bytes);
                for needle in needles {
                    if text.contains(needle.as_str()) {
                        found.push((path.clone(), needle.clone()));
                    }
                }
            }
        }
    }
    found
}

/// A new key made here, written as a key file outside Octet's home (as a
/// person's own key is): (its file, its text, its public line).
fn own_key(h: &Harness) -> (PathBuf, String, String) {
    let mut key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
    key.set_comment("someone@laptop");
    let text = key.to_openssh(LineEnding::LF).unwrap().to_string();
    let public = key.public_key().to_openssh().unwrap();
    let folder = h.scratch().join("given");
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("id_ed25519");
    std::fs::write(&file, &text).unwrap();
    (file, text, public)
}

async fn eventually(what: &str, done: impl Fn() -> bool) {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while !done() {
        assert!(tokio::time::Instant::now() < deadline, "{what} did not happen");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_ai_uses_a_server_only_after_asking_and_never_sees_its_key() {
    let mut h = Harness::start("servers-use").await;
    fenced();
    h.account("claude", "main").await;
    let project = h.project.display().to_string();
    let stand_in = StandIn::start(&h.scratch().join("server-root"), "deploy").await;
    let port = stand_in.port.to_string();

    // The person's own key, locked here with a passphrase typed twice.
    let (key_file, key_text, public) = own_key(&h);
    stand_in.accept(&public);
    let typed = format!("{PASSPHRASE}\n{PASSPHRASE}\n");
    let (ok, said) = octet_typed(
        &h,
        &[
            "server",
            "add",
            &project,
            "staging",
            "--host",
            "127.0.0.1",
            "--port",
            &port,
            "--user",
            "deploy",
            "--note",
            "the staging box",
            "--key-file",
            &key_file.display().to_string(),
        ],
        &typed,
    );
    assert!(ok, "{said}");
    assert!(said.contains(&format!("Added the server staging (deploy@127.0.0.1:{port}).")), "{said}");
    assert!(said.contains("Put this line into ~/.ssh/authorized_keys of deploy on the server:"), "{said}");
    assert!(said.contains(public.split(' ').nth(1).unwrap()), "{said}");
    let staging = server(&h, &h.project, "staging").await;
    assert!(staging.locked && staging.unlocked && staging.host_key.is_none(), "{staging:?}");
    assert_eq!(staging.note, "the staging box");
    // What the engine tells about it holds no private key.
    let shown = serde_json::to_string(&h.client.servers(&h.project).await.unwrap()).unwrap();
    assert!(
        !shown.contains("PRIVATE") && !body_lines(&key_text).iter().any(|line| shown.contains(line)),
        "{shown}"
    );
    let (ok, listed) = h.octet(&["server", "list", &project]);
    assert!(ok, "{listed}");
    assert_eq!(
        listed.trim(),
        format!("staging  deploy@127.0.0.1:{port}  key unlocked  asks every use  — the staging box")
    );
    let (ok, line) = h.octet(&["server", "public", &project, "staging"]);
    assert!(ok && line.trim() == staging.key.public, "{line}");
    // What is in the key store is locked.
    let stored =
        std::fs::read_to_string(h.paths.root().join("keys").join(format!(".server-{}", staging.id))).unwrap();
    assert!(octet_accounts::server_key::is_locked(stored.split_once(':').unwrap().1).unwrap());

    // The thread's program is handed the tools; the list is not asked about.
    let thread = h.thread().await;
    let tools = answer(&h.ask(&thread, "[tools]").await);
    for tool in octet_backend::SERVER_TOOLS {
        assert!(tools.contains(tool), "{tools}");
    }
    let events = h.ask(&thread, "[server:list {}]").await;
    assert!(questions(&events).is_empty());
    let (failed, text) = tool_said(&events);
    let list: Value = serde_json::from_str(&text).unwrap();
    assert!(!failed);
    assert_eq!(list[0]["name"], "staging");
    assert_eq!(list[0]["address"], format!("deploy@127.0.0.1:{port}"));
    assert_eq!(list[0]["unlocked"], true);

    // The first use: asked, with the command and the server's fingerprint.
    let run = |command: &str| cue("run", serde_json::json!({ "server": "staging", "command": command }));
    let (events, (id, tool, summary, detail)) = asked(&mut h, &thread, &run("echo hi")).await;
    assert!(id.starts_with("octet-server-"), "{id}");
    assert_eq!(
        (tool.as_str(), summary.as_str()),
        ("server_run", "Run a command on staging (deploy@127.0.0.1)")
    );
    assert_eq!(detail, format!("echo hi\n\nFirst time: its fingerprint is {}", stand_in.fingerprint()));
    assert!(stand_in.seen().commands.is_empty(), "nothing runs before the answer");
    let events = answered(&mut h, &thread, events, &id, true).await;
    let result = ran(&events);
    assert_eq!(
        (result["exit_code"].as_i64(), result["stdout"].as_str()),
        (Some(0), Some("hi\n")),
        "{result}"
    );
    let staging = server(&h, &h.project, "staging").await;
    assert_eq!(staging.host_key.as_ref().unwrap().fingerprint, stand_in.fingerprint());
    assert!(staging.last_used.is_some());

    // Each use is asked again (rule "ask"); a no runs nothing.
    let (events, (id, _, _, detail)) = asked(&mut h, &thread, &run("both")).await;
    assert_eq!(detail, "both");
    let events = answered(&mut h, &thread, events, &id, false).await;
    assert_eq!(tool_said(&events), (true, "The user said no.".to_string()));
    assert!(!stand_in.seen().commands.contains(&"both".to_string()));
    let (events, (id, ..)) = asked(&mut h, &thread, &run("both")).await;
    let result = ran(&answered(&mut h, &thread, events, &id, true).await);
    assert_eq!(result["exit_code"], 3);
    assert_eq!((result["stdout"].as_str(), result["stderr"].as_str()), (Some("to out\n"), Some("to err\n")));

    // Full auto still asks.
    h.client.set_permission(&thread, PermissionMode::FullAuto).await.unwrap();
    let (events, (id, ..)) = asked(&mut h, &thread, &run("echo again")).await;
    assert_eq!(ran(&answered(&mut h, &thread, events, &id, true).await)["stdout"], "again\n");

    // A command that never ends is ended at its time; a long output is cut.
    let forever =
        cue("run", serde_json::json!({ "server": "staging", "command": "forever", "timeout_secs": 1 }));
    let (events, (id, ..)) = asked(&mut h, &thread, &forever).await;
    let result = ran(&answered(&mut h, &thread, events, &id, true).await);
    assert_eq!((result["timed_out"].as_bool(), result["exit_code"].as_i64()), (Some(true), None), "{result}");
    assert_eq!(result["note"], "The command was still running after 1 seconds; Octet ended it.");
    let ended = stand_in.seen().ended;
    assert!(ended.iter().any(|line| line.starts_with("signal TERM")), "{ended:?}");
    let (events, (id, ..)) = asked(&mut h, &thread, &run("big")).await;
    let result = ran(&answered(&mut h, &thread, events, &id, true).await);
    let stdout = result["stdout"].as_str().unwrap();
    assert!(
        result["cut"] == true && stdout.len() == 64 * 1024 && stdout.ends_with("xEND\n"),
        "{}",
        stdout.len()
    );
    assert_eq!(result["note"], "Only the last 64 KiB of each output is shown.");
    // Too long a time is refused before anything is asked.
    let events = h
        .ask(
            &thread,
            &cue("run", serde_json::json!({ "server": "staging", "command": "x", "timeout_secs": 601 })),
        )
        .await;
    assert!(questions(&events).is_empty());
    assert_eq!(
        tool_said(&events),
        (true, "`timeout_secs` is a number of seconds from 1 to 600.".to_string())
    );
    // A secret is never given to a command on a server.
    let events = h.ask(&thread, &run("echo \"$secret(api-token)\"")).await;
    assert!(questions(&events).is_empty());
    assert_eq!(tool_said(&events), (true, "Secrets cannot be used in a command on a server.".to_string()));

    // Files: inside the thread's folder they go and come, after asking.
    std::fs::create_dir_all(h.project.join("dist")).unwrap();
    std::fs::write(h.project.join("dist").join("app.txt"), "the app").unwrap();
    let upload = cue(
        "upload",
        serde_json::json!({ "server": "staging", "from": "dist/app.txt", "to": "/srv/app.txt" }),
    );
    let (events, (id, tool, summary, detail)) = asked(&mut h, &thread, &upload).await;
    assert_eq!(
        (tool.as_str(), summary.as_str(), detail.as_str()),
        ("server_upload", "Send a file to staging (deploy@127.0.0.1)", "Send dist/app.txt to /srv/app.txt")
    );
    let events = answered(&mut h, &thread, events, &id, true).await;
    assert_eq!(tool_said(&events), (false, "Sent dist/app.txt to /srv/app.txt (7 bytes).".to_string()));
    assert_eq!(std::fs::read_to_string(stand_in.root.join("srv").join("app.txt")).unwrap(), "the app");
    let download = cue(
        "download",
        serde_json::json!({ "server": "staging", "from": "/srv/app.txt", "to": "fetched.txt" }),
    );
    let (events, (id, tool, summary, detail)) = asked(&mut h, &thread, &download).await;
    assert_eq!(
        (tool.as_str(), summary.as_str(), detail.as_str()),
        (
            "server_download",
            "Fetch a file from staging (deploy@127.0.0.1)",
            "Fetch /srv/app.txt into fetched.txt"
        )
    );
    let events = answered(&mut h, &thread, events, &id, true).await;
    assert_eq!(tool_said(&events), (false, "Fetched /srv/app.txt into fetched.txt (7 bytes).".to_string()));
    assert_eq!(std::fs::read_to_string(h.project.join("fetched.txt")).unwrap(), "the app");

    // Outside the folder, or through a link out of it: refused, not asked.
    std::fs::write(h.scratch().join("outside.txt"), "not the project's").unwrap();
    let outside = h.scratch().join("outside.txt").display().to_string();
    let refused = "That path is outside this thread's folder; Octet sends and fetches files only there.";
    for (tool, input) in [
        ("upload", serde_json::json!({ "server": "staging", "from": "../outside.txt", "to": "/srv/x" })),
        ("upload", serde_json::json!({ "server": "staging", "from": outside, "to": "/srv/x" })),
        (
            "download",
            serde_json::json!({ "server": "staging", "from": "/srv/app.txt", "to": "../stolen.txt" }),
        ),
    ] {
        let events = h.ask(&thread, &cue(tool, input)).await;
        assert!(questions(&events).is_empty());
        assert_eq!(tool_said(&events), (true, refused.to_string()));
    }
    assert!(!h.scratch().join("stolen.txt").exists());
    let link = h.project.join("out");
    let linked = {
        #[cfg(windows)]
        {
            std::os::windows::fs::symlink_dir(h.scratch(), &link).is_ok()
        }
        #[cfg(not(windows))]
        {
            std::os::unix::fs::symlink(h.scratch(), &link).is_ok()
        }
    };
    if linked {
        let events = h
            .ask(
                &thread,
                &cue(
                    "upload",
                    serde_json::json!({ "server": "staging", "from": "out/outside.txt", "to": "/srv/x" }),
                ),
            )
            .await;
        assert_eq!(tool_said(&events), (true, refused.to_string()));
        let events = h
            .ask(&thread, &cue("download", serde_json::json!({ "server": "staging", "from": "/srv/app.txt", "to": "out/stolen.txt" })))
            .await;
        assert_eq!(tool_said(&events), (true, refused.to_string()));
        assert!(!h.scratch().join("stolen.txt").exists());
    } else {
        println!(
            "This computer does not let a test make a link to a folder: the link out was not tried here."
        );
    }
    // The largest file is 200 MB, both ways.
    let huge = std::fs::File::create(h.project.join("huge.bin")).unwrap();
    huge.set_len(200 * 1024 * 1024 + 1).unwrap();
    drop(huge);
    let events = h
        .ask(
            &thread,
            &cue("upload", serde_json::json!({ "server": "staging", "from": "huge.bin", "to": "/srv/huge" })),
        )
        .await;
    assert!(questions(&events).is_empty());
    assert_eq!(tool_said(&events), (true, "huge.bin is larger than 200 MB.".to_string()));
    std::fs::remove_file(h.project.join("huge.bin")).unwrap();
    let remote = std::fs::File::create(stand_in.root.join("huge.bin")).unwrap();
    remote.set_len(200 * 1024 * 1024 + 1).unwrap();
    drop(remote);
    let fetch =
        cue("download", serde_json::json!({ "server": "staging", "from": "/huge.bin", "to": "huge.bin" }));
    let (events, (id, ..)) = asked(&mut h, &thread, &fetch).await;
    let events = answered(&mut h, &thread, events, &id, true).await;
    assert_eq!(
        tool_said(&events),
        (true, "Octet could not use staging: the file is larger than 200 MB.".to_string())
    );
    assert!(!h.project.join("huge.bin").exists());
    let left: Vec<_> = std::fs::read_dir(&h.project)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().contains("octet-part"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
    std::fs::remove_file(stand_in.root.join("huge.bin")).unwrap();

    // Rule "thread": the first use in each thread is asked, no more.
    h.client.server_set(&staging.id, None, None, None, None, None, Some(ServerRule::Thread)).await.unwrap();
    let (events, (id, ..)) = asked(&mut h, &thread, &run("echo one")).await;
    assert_eq!(ran(&answered(&mut h, &thread, events, &id, true).await)["stdout"], "one\n");
    let events = h.ask(&thread, &run("echo two")).await;
    assert!(questions(&events).is_empty());
    assert_eq!(ran(&events)["stdout"], "two\n");
    let second = h.thread().await;
    let (events, (id, ..)) = asked(&mut h, &second, &run("echo three")).await;
    assert_eq!(ran(&answered(&mut h, &second, events, &id, true).await)["stdout"], "three\n");

    // Another project's thread is not handed the tools, nor sees the server.
    let other = h.scratch().join("other");
    std::fs::create_dir_all(&other).unwrap();
    let elsewhere = h.client.create_thread(&other, None, None, None).await.unwrap().meta.id;
    h.client.subscribe(&elsewhere, 0).await.unwrap();
    let tools = answer(&h.ask(&elsewhere, "[tools]").await);
    assert!(tools.starts_with("tools=") && !tools.contains("server_"), "{tools}");
    let events = h.ask(&elsewhere, &run("echo nope")).await;
    assert!(questions(&events).is_empty());
    assert_eq!(tool_said(&events), (true, "This thread's project has no servers.".to_string()));
    let events = h.ask(&elsewhere, "[server:list {}]").await;
    assert_eq!(tool_said(&events), (true, "This thread's project has no servers.".to_string()));

    // Without a turn, the tools say so.
    h.wait_idle(&thread).await;
    let idle =
        h.client.server_tool(&thread, "server_list", serde_json::json!({})).await.unwrap_err().to_string();
    assert_eq!(idle, "The server tools work only while this thread's AI is working.");

    // The key, in the clear, and the passphrase are in no file of Octet's
    // home (logs, events, settings), nor in what the AI's program was
    // started with (`fake-record.jsonl` holds its arguments and variables).
    let mut needles = body_lines(&key_text);
    needles.push(PASSPHRASE.to_string());
    let leaks = found_in_files(&h.scratch(), &[key_file.parent().unwrap().to_path_buf()], &needles);
    assert!(leaks.is_empty(), "{leaks:?}");
    assert!(!h.fake_record().is_empty());

    // Removed: the server and its key-store entry go.
    let (ok, said) = h.octet(&["server", "remove", &project, "staging"]);
    assert!(ok && said.contains("Removed the server staging and its key."), "{said}");
    assert!(h.client.servers(&h.project).await.unwrap().is_empty());
    assert!(!h.paths.root().join("keys").join(format!(".server-{}", staging.id)).exists());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_locked_key_works_only_while_open_and_a_new_identity_is_refused() {
    let mut h = Harness::start("servers-locked").await;
    fenced();
    h.account("claude", "main").await;
    let project = h.project.display().to_string();
    let stand_in = StandIn::start(&h.scratch().join("server-root"), "deploy").await;
    let port = stand_in.port.to_string();

    // A key made by `octet server add`, locked with the passphrase typed.
    let add = ["server", "add", &project, "box", "--host", "127.0.0.1", "--port", &port, "--user", "deploy"];
    let (ok, said) = octet_typed(&h, &add, &format!("{PASSPHRASE}\nsomething else\n"));
    assert!(!ok && said.contains("The two passphrases differ, so no server was added."), "{said}");
    let (ok, said) = octet_typed(&h, &add, "short\nshort\n");
    assert!(!ok, "{said}");
    assert!(h.client.servers(&h.project).await.unwrap().is_empty());
    let (ok, said) = octet_typed(&h, &add, &format!("{PASSPHRASE}\n{PASSPHRASE}\n"));
    assert!(ok, "{said}");
    let public =
        said.lines().find(|line| line.starts_with("ssh-ed25519 ")).expect("the public line").to_string();
    assert!(public.ends_with(" octet-box"), "{public}");
    stand_in.accept(&public);
    let boxed = server(&h, &h.project, "box").await;
    assert_eq!(boxed.key.public, public);
    assert!(boxed.locked && boxed.unlocked);

    // Locked: the AI is told where to unlock it, the person once per thread.
    let (ok, said) = h.octet(&["server", "lock", &project, "box"]);
    assert!(ok && said.contains("Locked the key of box."), "{said}");
    assert!(!server(&h, &h.project, "box").await.unlocked);
    let thread = h.thread().await;
    let run = |command: &str| cue("run", serde_json::json!({ "server": "box", "command": command }));
    let mut events = h.ask(&thread, &run("echo hi")).await;
    events.extend(h.ask(&thread, &run("echo hi")).await);
    assert!(questions(&events).is_empty());
    let (failed, text) = tool_said(&events);
    assert!(
        failed && text.starts_with("The key for box is locked. Ask the person to unlock it on "),
        "{text}"
    );
    let told: Vec<&String> = events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::Info { text } if text.contains("whose key is locked") => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0].starts_with("The AI asked to use the server box, whose key is locked. Unlock it on "),
        "{}",
        told[0]
    );
    let unlock_line = format!("octet server unlock \"{}\" box", boxed.project.display());
    assert!(told[0].contains(&unlock_line), "{}", told[0]);
    assert!(stand_in.seen().connections == 0, "a locked key reaches nothing");

    // A wrong passphrase is refused; the right one opens it.
    let (ok, said) = octet_typed(&h, &["server", "unlock", &project, "box"], "not the passphrase\n");
    assert!(!ok && said.contains("That passphrase does not open this key."), "{said}");
    let (ok, said) = octet_typed(&h, &["server", "unlock", &project, "box"], &format!("{PASSPHRASE}\n"));
    assert!(ok && said.contains("Unlocked the key of box."), "{said}");
    assert!(server(&h, &h.project, "box").await.unlocked);
    let (events, (id, ..)) = asked(&mut h, &thread, &run("echo open")).await;
    assert_eq!(ran(&answered(&mut h, &thread, events, &id, true).await)["stdout"], "open\n");

    // Another identity: refused, nothing sent; until it is forgotten.
    stand_in.new_identity();
    let ran_before = stand_in.seen().commands.len();
    let (events, (id, ..)) = asked(&mut h, &thread, &run("echo changed")).await;
    let events = answered(&mut h, &thread, events, &id, true).await;
    let changed = "box answered with a different identity than before. Nothing was sent. If the server was \
                   reinstalled, forget its identity on the project's page.";
    assert_eq!(tool_said(&events), (true, changed.to_string()));
    assert!(server(&h, &h.project, "box").await.host_key_changed.is_some());
    let events = h.ask(&thread, &run("echo changed")).await;
    assert!(questions(&events).is_empty());
    assert_eq!(tool_said(&events), (true, changed.to_string()));
    assert_eq!(stand_in.seen().commands.len(), ran_before);
    let (ok, listed) = h.octet(&["server", "list", &project]);
    assert!(ok && listed.contains("(answered with a different identity!)"), "{listed}");
    let (ok, said) = h.octet(&["server", "forget-host", &project, "box"]);
    assert!(ok && said.contains("Octet forgot the identity of box."), "{said}");
    let (events, (id, _, _, detail)) = asked(&mut h, &thread, &run("echo anew")).await;
    assert_eq!(detail, format!("echo anew\n\nFirst time: its fingerprint is {}", stand_in.fingerprint()));
    assert_eq!(ran(&answered(&mut h, &thread, events, &id, true).await)["stdout"], "anew\n");

    // A server that wants a password: nothing is typed into it.
    let asks_password = StandIn::password_only(&h.scratch().join("pw-root"), "deploy").await;
    let pw_port = asks_password.port.to_string();
    let (ok, said) = octet_typed(
        &h,
        &["server", "add", &project, "pw", "--host", "127.0.0.1", "--port", &pw_port, "--user", "deploy"],
        &format!("{PASSPHRASE}\n{PASSPHRASE}\n"),
    );
    assert!(ok, "{said}");
    let pw = cue("run", serde_json::json!({ "server": "pw", "command": "echo hi" }));
    let (events, (id, ..)) = asked(&mut h, &thread, &pw).await;
    let events = answered(&mut h, &thread, events, &id, true).await;
    assert_eq!(
        tool_said(&events),
        (
            true,
            "pw did not accept Octet's key for deploy. Its public line must be in ~/.ssh/authorized_keys of deploy \
             on the server (the project's page shows it)."
                .to_string()
        )
    );
    let methods = asks_password.seen().methods;
    assert!(
        !methods.iter().any(|method| method.starts_with("password") || method.starts_with("keyboard")),
        "{methods:?}"
    );
    assert!(asks_password.seen().commands.is_empty());

    // Five wrong passphrases in a row: asking stops for a minute.
    h.client.server_lock(&boxed.id).await.unwrap();
    for _ in 0..5 {
        let refused = h.client.server_unlock(&boxed.id, "wrong passphrase").await.unwrap_err().to_string();
        assert_eq!(refused, "That passphrase does not open this key.");
    }
    let waited = h.client.server_unlock(&boxed.id, PASSPHRASE).await.unwrap_err().to_string();
    assert_eq!(waited, "Five wrong passphrases in a row: try again in a minute.");

    // The passphrase is in no file, log or event.
    let leaks = found_in_files(&h.scratch(), &[], &[PASSPHRASE.to_string()]);
    assert!(leaks.is_empty(), "{leaks:?}");

    // The project goes: its servers and their keys go with it.
    let ids: Vec<String> =
        h.client.servers(&h.project).await.unwrap().into_iter().map(|server| server.id).collect();
    assert_eq!(ids.len(), 2);
    h.wait_idle(&thread).await;
    let project_dir = h.snapshot(&thread).await.meta.project_dir;
    h.client.project_remove(&project_dir).await.unwrap();
    let keys = h.paths.root().join("keys");
    eventually("the removal of the servers' keys", || {
        ids.iter().all(|id| !keys.join(format!(".server-{id}")).exists())
    })
    .await;
    assert!(h.client.servers(&h.project).await.unwrap().is_empty());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_files_store_never_keeps_a_key_without_a_passphrase_and_a_looking_thread_cannot_use_a_server() {
    let mut h = Harness::start("servers-files").await;
    fenced();
    h.account("claude", "main").await;
    h.account("codex", "work").await;
    let project = h.project.display().to_string();
    let needs =
        "On this computer a server's key must have a passphrase: an AI program could otherwise read it \
                 from Octet's own folder.";

    // Made by the engine, or the person's own: never without a passphrase.
    let (ok, said) =
        h.octet(&["server", "add", &project, "s1", "--host", "127.0.0.1", "--user", "u", "--no-passphrase"]);
    assert!(!ok && said.contains(needs), "{said}");
    let (key_file, ..) = own_key(&h);
    let (ok, said) = h.octet(&[
        "server",
        "add",
        &project,
        "s1",
        "--host",
        "127.0.0.1",
        "--user",
        "u",
        "--no-passphrase",
        "--key-file",
        &key_file.display().to_string(),
    ]);
    assert!(!ok && said.contains(needs), "{said}");
    assert!(h.client.servers(&h.project).await.unwrap().is_empty());
    let keys = h.paths.root().join("keys");
    let left: Vec<_> = std::fs::read_dir(&keys)
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| entry.file_name().to_string_lossy().starts_with(".server-"))
                .collect()
        })
        .unwrap_or_default();
    assert!(left.is_empty(), "{left:?}");

    // A locked one is kept; a sub-agent that may only look cannot use it.
    let stand_in = StandIn::start(&h.scratch().join("server-root"), "u").await;
    let port = stand_in.port.to_string();
    let (ok, said) = octet_typed(
        &h,
        &[
            "server",
            "add",
            &project,
            "s1",
            "--host",
            "127.0.0.1",
            "--port",
            &port,
            "--user",
            "u",
            "--rule",
            "thread",
        ],
        &format!("{PASSPHRASE}\n{PASSPHRASE}\n"),
    );
    assert!(ok, "{said}");
    let s1 = server(&h, &h.project, "s1").await;
    assert_eq!(s1.rule, ServerRule::Thread);
    let catalog = h.client.catalog(false).await.unwrap();
    let parent =
        h.client.create_thread(&h.project, catalog[0].default_target(), None, None).await.unwrap().meta.id;
    h.client.subscribe(&parent, 0).await.unwrap();
    let said = answer(&h.ask(&parent, "[delegate:code-reviewer:codex] [server:list {}]").await);
    assert!(said.contains("This thread may only look, so it cannot use a server."), "{said}");
    assert_eq!(stand_in.seen().connections, 0);

    // Changing where it is forgets what was pinned; the name stays unique.
    h.client.server_set(&s1.id, None, None, Some(2222), None, None, None).await.unwrap();
    assert!(server(&h, &h.project, "s1").await.host_key.is_none());
    let refused = h
        .client
        .server_set(&s1.id, Some("bad name".into()), None, None, None, None, None)
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(refused, "A server's name is 1 to 40 letters, digits, - and _.");
    let refused = h
        .client
        .server_set(&s1.id, None, None, None, None, Some("two\nlines".into()), None)
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(refused, "A server's note is one line.");
    h.finish().await;
}
