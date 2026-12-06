//! Projects on a computer: fetching one (`ProjectClone`), where one came
//! from (`ProjectOrigin`), the projects folder, and a thread's own copy
//! that starts ready (files brought in, a set-up command).
//!
//! The "remotes" are bare repositories each test makes on disk
//! (`file://…`), or servers of the test's own on 127.0.0.1 that turn git
//! away or never answer. git here reads neither the system's nor the
//! person's own settings (no credential helper of this computer is asked).

mod common;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use common::*;
use octet_core::event::{Event, EventKind};
use octet_core::model::Isolation;
use octet_core::proto::{Notification, Origin, Request, Response};
use octet_engine::NewThread;

/// The time a set-up command gets in these tests.
const SETUP_LIMIT_SECS: u64 = 5;

async fn start(name: &str) -> Harness {
    let global = Path::new(env!("CARGO_TARGET_TMPDIR")).join("projects-gitconfig-none");
    let limit = SETUP_LIMIT_SECS.to_string();
    Harness::start_with(
        name,
        &[
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_CONFIG_GLOBAL", global.to_str().unwrap()),
            ("OCTET_SETUP_LIMIT_SECS", &limit),
        ],
    )
    .await
}

/// The home folder the tests' Octet takes for the person's.
fn user_home() -> PathBuf {
    PathBuf::from(std::env::var_os("OCTET_USER_HOME").expect("set by the tests' setup"))
}

fn url(path: &Path) -> String {
    let path = path.to_string_lossy().replace('\\', "/");
    if path.starts_with('/') {
        format!("file://{path}")
    } else {
        format!("file:///{path}")
    }
}

/// A bare repository named `<name>.git` with two branches: `main`, and
/// `dev` with a file of its own. Its address.
fn remote(h: &Harness, name: &str) -> String {
    let work = h.scratch().join(format!("{name}-work"));
    std::fs::create_dir_all(&work).unwrap();
    make_repo(&work);
    git(&work, &["checkout", "--quiet", "-b", "dev"]);
    std::fs::write(work.join("dev.txt"), "on dev\n").unwrap();
    git(&work, &["add", "dev.txt"]);
    git(&work, &["commit", "--quiet", "-m", "dev work"]);
    git(&work, &["checkout", "--quiet", "main"]);
    let bare = h.scratch().join(format!("{name}.git"));
    git(&h.scratch(), &["clone", "--quiet", "--bare", work.to_str().unwrap(), bare.to_str().unwrap()]);
    url(&bare)
}

/// What git said while it cloned, and how the clone ended.
async fn clone_end(h: &mut Harness, id: &str) -> (Vec<String>, Option<PathBuf>, Option<String>) {
    let mut said = Vec::new();
    loop {
        let notice = h
            .notice(|notice| {
                matches!(notice, Notification::ProjectCloneSaid { id: of, .. }
                    | Notification::ProjectCloneDone { id: of, .. } if of == id)
            })
            .await;
        match notice {
            Notification::ProjectCloneSaid { text, .. } => said.push(text),
            Notification::ProjectCloneDone { path, error, .. } => return (said, path, error),
            _ => unreachable!(),
        }
    }
}

/// Every name in a folder (none when it is not there).
fn names(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut names: Vec<String> =
        entries.flatten().map(|entry| entry.file_name().to_string_lossy().into()).collect();
    names.sort();
    names
}

fn no_half_made_clone(dir: &Path) {
    let left: Vec<String> = names(dir).into_iter().filter(|name| name.contains(".octet-clone-")).collect();
    assert!(left.is_empty(), "left behind in {}: {left:?}", dir.display());
}

// ───────────────────────── 1, 2: cloning ─────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn a_project_is_cloned_into_the_projects_folder_on_the_branch_asked_for() {
    let mut h = start("clone").await;
    let address = remote(&h, "clone-two-branches");
    let (id, path) = h.client.project_clone(&address, Some("dev"), None).await.unwrap();
    let projects = user_home().join("projects");
    assert_eq!(path, projects.join("clone-two-branches"));

    let (said, done, error) = clone_end(&mut h, &id).await;
    assert_eq!((done.as_deref(), error.as_deref()), (Some(path.as_path()), None));
    assert!(!said.is_empty(), "git said nothing while it cloned");
    assert!(said.iter().all(|line| !line.starts_with("Cloning into")), "{said:?}");
    // A working clone, on the branch asked for, of that address.
    assert_eq!(git(&path, &["rev-parse", "--abbrev-ref", "HEAD"]), "dev");
    assert_eq!(std::fs::read_to_string(path.join("dev.txt")).unwrap(), "on dev\n");
    assert_eq!(git(&path, &["remote", "get-url", "origin"]), address);
    assert_eq!(git(&path, &["status", "--porcelain"]), "");
    no_half_made_clone(&projects);

    // The folder list starts in the projects folder and shows it as a git project.
    let list = h.client.folders(None).await.unwrap();
    assert_eq!(list.path, projects);
    let entry = list.folders.iter().find(|entry| entry.name == "clone-two-branches").expect("listed");
    assert!(entry.git, "{entry:?}");

    // A thread can work in it.
    h.account("claude", "main").await;
    let thread = h.client.create_thread(&path, None, None, None).await.unwrap().meta.id;
    h.client.subscribe(&thread, 0).await.unwrap();
    let events = h.ask(&thread, "hello").await;
    assert!(!answer(&events).is_empty());

    // Where the project came from, as the app asks.
    let origin = h.client.project_origin(&path).await.unwrap();
    assert_eq!(origin.address.as_deref(), Some(address.as_str()));
    assert_eq!(origin.branch.as_deref(), Some("dev"));
    assert!(!origin.unpushed && !origin.changes, "{origin:?}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_clone_twice_is_made_once_and_a_full_folder_is_left_alone() {
    let mut h = start("clone-again").await;
    let address = remote(&h, "clone-again");
    let (id, path) = h.client.project_clone(&address, None, None).await.unwrap();
    assert_eq!(clone_end(&mut h, &id).await.1.as_deref(), Some(path.as_path()));
    assert_eq!(git(&path, &["rev-parse", "--abbrev-ref", "HEAD"]), "main");
    std::fs::write(path.join("mine.txt"), "my own work").unwrap();

    // The same address again: the clone that is there, nothing cloned.
    let (again, same) = h.client.project_clone(&format!("{address}/"), None, None).await.unwrap();
    assert_ne!(again, id);
    assert_eq!(same, path);
    let (said, done, error) = clone_end(&mut h, &again).await;
    assert_eq!((done.as_deref(), error), (Some(path.as_path()), None));
    assert!(said.is_empty(), "{said:?}");
    assert_eq!(std::fs::read_to_string(path.join("mine.txt")).unwrap(), "my own work");

    // A folder that holds something else.
    let other = h.scratch().join("other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("notes.txt"), "mine").unwrap();
    let (id, into) = h.client.project_clone(&address, None, Some(&other)).await.unwrap();
    assert_eq!(into, other);
    let (_, done, error) = clone_end(&mut h, &id).await;
    assert_eq!(done, None);
    let error = error.expect("an error");
    assert!(
        error.contains(&other.display().to_string()) && error.contains("already holds something else"),
        "{error}"
    );
    assert_eq!(names(&other), ["notes.txt"]);
    no_half_made_clone(&h.scratch());

    // An empty folder is cloned into.
    let empty = h.scratch().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let (id, _) = h.client.project_clone(&address, None, Some(&empty)).await.unwrap();
    assert_eq!(clone_end(&mut h, &id).await.2, None);
    assert!(empty.join("a.txt").is_file());

    // The same request under one name, twice: one clone.
    let once = h.scratch().join("once");
    let request = || Request::ProjectClone {
        address: address.clone(),
        branch: None,
        into: Some(once.clone()),
        account: None,
    };
    let first = h.client.request_as("clone-once", request()).await.unwrap();
    let second = h.client.request_as("clone-once", request()).await.unwrap();
    let Response::ProjectClone { id, path } = first.clone() else { panic!("{first:?}") };
    assert_eq!(format!("{first:?}"), format!("{second:?}"));
    assert_eq!(path, once);
    let told = h
        .notices_until(|notice| matches!(notice, Notification::ProjectCloneDone { id: of, .. } if *of == id))
        .await;
    assert!(
        !told.iter().any(|notice| matches!(notice, Notification::ProjectCloneDone { .. })),
        "another clone ended: {told:?}"
    );
    assert!(once.join("a.txt").is_file());
    no_half_made_clone(&h.scratch());
    h.finish().await;
}

// ───────────────────────── 3, 4, 5: what is refused and what fails ─────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn an_address_git_could_take_for_something_else_is_refused_before_git_starts() {
    let h = start("clone-refused").await;
    let into = h.scratch().join("refused");
    let before = names(&h.scratch());
    for (address, words) in [
        ("--upload-pack=x", "options"),
        ("-o", "options"),
        ("ext::sh -c touch% pwned", "helper programs"),
        ("", "Say which project to clone"),
        ("   ", "Say which project to clone"),
        ("fd::7", "helper programs"),
        ("ssh://-oProxyCommand=x/y", "not an address"),
    ] {
        // Refused in the answer: there is no clone, and git never ran.
        let err = h.client.project_clone(address, None, Some(&into)).await.unwrap_err().to_string();
        assert!(err.contains(words), "{address:?}: {err}");
    }
    let err = h.client.project_clone("file:///x.git", Some("--orphan"), Some(&into)).await.unwrap_err();
    assert!(err.to_string().contains("not the name of a branch"), "{err}");
    let err = h.client.project_clone("file:///x.git", None, Some(Path::new("relative"))).await.unwrap_err();
    assert!(err.to_string().contains("not the whole path"), "{err}");
    // Nothing was made, here or in the projects folder.
    assert_eq!(names(&h.scratch()), before);
    assert!(!into.exists());
    assert!(!names(&user_home().join("projects")).iter().any(|name| name.contains("pwned") || name == "x"));
    h.finish().await;
}

/// A server that answers every request with "who are you?" (HTTP 401),
/// as a host does that wants a name and a password.
fn asks_for_a_password() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            let mut request = [0u8; 4096];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(
                b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"test\"\r\nContent-Length: 0\r\n\
                  Connection: close\r\n\r\n",
            );
        }
    });
    port
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_out_of_reach_or_asking_for_a_password_ends_quickly_in_plain_words() {
    let mut h = start("clone-fails").await;
    let closed = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let asks = asks_for_a_password();
    for (address, wanted) in [
        (format!("https://127.0.0.1:{closed}/x.git"), "127.0.0.1 could not be reached from this computer."),
        (format!("git://127.0.0.1:{closed}/x.git"), "127.0.0.1 could not be reached from this computer."),
        (format!("http://127.0.0.1:{asks}/x.git"), "127.0.0.1 did not let this computer in."),
    ] {
        let into = h.scratch().join(format!("fails-{}", names(&h.scratch()).len()));
        let began = Instant::now();
        let (id, _) = h.client.project_clone(&address, None, Some(&into)).await.unwrap();
        let (_, done, error) = clone_end(&mut h, &id).await;
        assert_eq!(done, None);
        let error = error.expect("an error");
        assert!(error.starts_with(wanted), "{address}: {error}");
        assert!(began.elapsed() < Duration::from_secs(30), "{address} took {:?}", began.elapsed());
        assert!(!into.exists(), "{address}: a folder was left");
        no_half_made_clone(&h.scratch());
    }
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clone_that_is_cancelled_stops_git_and_leaves_nothing() {
    let mut h = start("clone-cancel").await;
    // A host that takes the call and never answers: git waits on it.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (called, call) = mpsc::channel::<()>();
    let (hung_up, hang_up) = mpsc::channel::<()>();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else { return };
        let _ = called.send(());
        let mut buffer = [0u8; 1024];
        // Until git is gone, and its end of the line with it.
        loop {
            match stream.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
        }
        let _ = hung_up.send(());
    });
    let into = h.scratch().join("slow");
    let (id, _) =
        h.client.project_clone(&format!("git://127.0.0.1:{port}/slow.git"), None, Some(&into)).await.unwrap();
    tokio::task::spawn_blocking(move || call.recv_timeout(PATIENCE).expect("git never called"))
        .await
        .unwrap();

    h.client.project_clone_cancel(&id).await.unwrap();
    let (_, done, error) = clone_end(&mut h, &id).await;
    assert_eq!((done, error.as_deref()), (None, Some("The clone was stopped, and nothing of it was kept.")));
    // git is gone: the line it held is closed.
    tokio::task::spawn_blocking(move || {
        hang_up.recv_timeout(Duration::from_secs(20)).expect("git is still there")
    })
    .await
    .unwrap();
    assert!(!into.exists());
    no_half_made_clone(&h.scratch());
    // Cancelling what is over is not an error.
    h.client.project_clone_cancel(&id).await.unwrap();
    h.finish().await;
}

// ───────────────────────── 6: the projects folder ─────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn the_projects_folder_is_in_the_home_folder_until_it_is_changed() {
    let mut h = start("projects-dir").await;
    let default = user_home().join("projects");
    std::fs::create_dir_all(&default).unwrap();
    assert_eq!(h.client.settings().await.unwrap().projects_dir, None);
    let (ok, said) = h.octet(&["settings", "projects-dir"]);
    assert!(ok && said.contains("projects, in the home folder (the default)"), "{said}");
    assert_eq!(h.client.folders(None).await.unwrap().path, default);

    // Changed with the command: new clones and the folder list start there.
    let mine = h.scratch().join("my projects");
    std::fs::create_dir_all(&mine).unwrap();
    let (ok, said) = h.octet(&["settings", "projects-dir", mine.to_str().unwrap()]);
    assert!(ok, "{said}");
    assert!(said.contains(&format!("Cloned projects now go into {}.", mine.display())), "{said}");
    assert_eq!(h.client.settings().await.unwrap().projects_dir.as_deref(), Some(mine.as_path()));
    let (ok, said) = h.octet(&["settings"]);
    assert!(ok && said.contains("projects-dir") && said.contains(&mine.display().to_string()), "{said}");
    assert_eq!(h.client.folders(None).await.unwrap().path, mine);
    let address = remote(&h, "into-mine");
    let (id, path) = h.client.project_clone(&address, None, None).await.unwrap();
    assert_eq!(path, mine.join("into-mine"));
    assert_eq!(clone_end(&mut h, &id).await.2, None);

    // From the folder the command runs in; and back to the default.
    let (ok, said) = h.octet(&["settings", "projects-dir", "here"]);
    assert!(ok, "{said}");
    assert_eq!(h.client.settings().await.unwrap().projects_dir, Some(h.project.join("here")));
    let (ok, said) = h.octet(&["settings", "projects-dir", "default"]);
    assert!(ok, "{said}");
    assert_eq!(h.client.settings().await.unwrap().projects_dir, None);
    // A window cannot set a folder that is not a whole path.
    let mut settings = h.client.settings().await.unwrap();
    settings.projects_dir = Some(PathBuf::from("relative"));
    assert!(h.client.set_settings(settings).await.unwrap_err().to_string().contains("not the whole path"));
    h.finish().await;
}

// ───────────────────────── 7: where a project came from ─────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn where_a_project_came_from_and_what_a_clone_would_lack() {
    let h = start("origin").await;
    // Not git.
    let plain = h.scratch().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    assert_eq!(h.client.project_origin(&plain).await.unwrap(), Origin::default());
    // git without `origin`: what was committed was never pushed.
    make_repo(&h.project);
    let origin = h.client.project_origin(&h.project).await.unwrap();
    assert_eq!((origin.address, origin.branch.as_deref()), (None, Some("main")));
    assert!(origin.unpushed && !origin.changes);
    assert!(origin.root.is_some() && origin.setup.is_none());

    // A clone, all pushed.
    let address = remote(&h, "origin");
    let clone = h.scratch().join("origin-clone");
    git(&h.scratch(), &["clone", "--quiet", &address, clone.to_str().unwrap()]);
    git(&clone, &["config", "user.name", "Test"]);
    git(&clone, &["config", "user.email", "test@example.com"]);
    git(&clone, &["config", "commit.gpgsign", "false"]);
    let origin = h.client.project_origin(&clone).await.unwrap();
    assert_eq!(origin.address.as_deref(), Some(address.as_str()));
    assert_eq!(origin.branch.as_deref(), Some("main"));
    assert!(!origin.unpushed && !origin.changes, "{origin:?}");
    // From a folder inside it, the same.
    std::fs::create_dir_all(clone.join("deep")).unwrap();
    std::fs::write(clone.join("deep/keep.txt"), "x").unwrap();
    git(&clone, &["add", "deep"]);
    git(&clone, &["commit", "--quiet", "-m", "deep"]);
    // A commit that was not pushed.
    let origin = h.client.project_origin(&clone.join("deep")).await.unwrap();
    assert!(origin.unpushed && !origin.changes, "{origin:?}");
    git(&clone, &["push", "--quiet", "origin", "main"]);
    assert!(!h.client.project_origin(&clone).await.unwrap().unpushed);
    // Uncommitted changes.
    std::fs::write(clone.join("a.txt"), "changed\n").unwrap();
    let origin = h.client.project_origin(&clone).await.unwrap();
    assert!(origin.changes && !origin.unpushed, "{origin:?}");
    // A folder that is not there, and one that is not a whole path.
    assert!(h.client.project_origin(&h.scratch().join("nowhere")).await.is_err());
    assert!(h.client.project_origin(Path::new("relative")).await.is_err());
    h.finish().await;
}

// ───────────────────────── 8, 9: copies that start ready ─────────────────────────

/// A new thread in the test project that is to work in its own copy.
async fn copy_thread(h: &Harness) -> String {
    let new =
        NewThread { project_dir: h.project.clone(), isolation: Some(Isolation::Copy), ..Default::default() };
    let thread = h.client.start_thread(new).await.unwrap().meta.id;
    h.client.subscribe(&thread, 0).await.unwrap();
    thread
}

/// The top folder of a thread's own copy.
async fn copy_root(h: &Harness, thread: &str) -> PathBuf {
    h.snapshot(thread).await.meta.workspace.expect("the thread has no copy of its own").root
}

fn infos(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::Info { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn position(events: &[Event], wanted: impl Fn(&EventKind) -> bool) -> Option<usize> {
    events.iter().position(|event| wanted(&event.kind))
}

/// The set-up step in a thread: its command, its output, whether it failed.
fn setup_step(events: &[Event]) -> Option<(String, String, bool)> {
    let (id, command) = events.iter().find_map(|event| match &event.kind {
        EventKind::ToolCall { id, name, input } if name == "Set-up command" => {
            Some((id.clone(), input["command"].as_str().unwrap_or_default().to_string()))
        }
        _ => None,
    })?;
    let (output, is_error) = events.iter().find_map(|event| match &event.kind {
        EventKind::ToolResult { id: of, output, is_error } if *of == id => Some((output.clone(), *is_error)),
        _ => None,
    })?;
    Some((command, output, is_error))
}

/// A thread in its own copy that has answered one message: its history.
async fn first_turn(h: &mut Harness) -> (String, Vec<Event>) {
    let thread = copy_thread(h).await;
    h.client.send(&thread, "hello").await.unwrap();
    h.turn(&thread).await;
    h.wait_idle(&thread).await;
    let history = h.history(&thread).await;
    (thread, history)
}

#[cfg(unix)]
fn link(target: &Path, at: &Path) -> bool {
    std::os::unix::fs::symlink(target, at).is_ok()
}

/// Windows lets only some people make links: where it refuses, that part
/// of the test has nothing to check.
#[cfg(windows)]
fn link(target: &Path, at: &Path) -> bool {
    std::os::windows::fs::symlink_file(target, at).is_ok()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_copy_gets_the_files_git_ignores_that_the_project_lists() {
    let mut h = start("bring").await;
    make_repo(&h.project);
    h.account("claude", "main").await;
    let p = h.project.clone();
    std::fs::write(p.join(".gitignore"), "octet-fake-hold\n.env\nconfig/local*.json\ntracked.txt\nfar.txt\n")
        .unwrap();
    std::fs::create_dir_all(p.join("config")).unwrap();
    std::fs::write(p.join("tracked.txt"), "as committed\n").unwrap();
    git(&p, &["add", "--all"]);
    git(&p, &["add", "--force", "tracked.txt"]);
    git(&p, &["commit", "--quiet", "-m", "ignore what is local"]);
    // What is only in this folder.
    std::fs::write(p.join(".env"), "KEY=local\n").unwrap();
    std::fs::write(p.join("config/local.json"), "{\"local\":true}").unwrap();
    std::fs::write(p.join("config/local-dev.json"), "{\"dev\":true}").unwrap();
    std::fs::write(p.join("tracked.txt"), "changed here, not committed\n").unwrap();
    // Outside the project.
    let outside = h.scratch().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret.txt"), "not the project's").unwrap();
    let linked = link(&outside.join("secret.txt"), &p.join("far.txt"));
    std::fs::write(
        p.join(".worktreeinclude"),
        format!(
            "# Every copy needs these.\n.env\nconfig/local*.json\ntracked.txt\n../outside/secret.txt\n{}\nfar.txt\n",
            outside.join("secret.txt").display()
        ),
    )
    .unwrap();

    let (thread, history) = first_turn(&mut h).await;
    let root = copy_root(&h, &thread).await;
    let read = |name: &str| std::fs::read_to_string(root.join(name)).unwrap().replace("\r\n", "\n");
    assert_eq!(read(".env"), "KEY=local\n");
    assert_eq!(read("config/local.json"), "{\"local\":true}");
    assert_eq!(read("config/local-dev.json"), "{\"dev\":true}");
    // Tracked: as the commit has it.
    assert_eq!(read("tracked.txt"), "as committed\n");
    // Nothing from outside.
    assert!(!root.join("secret.txt").exists() && !root.join("outside").exists());
    assert!(!root.join("far.txt").exists(), "a link was followed out");
    let said = infos(&history);
    assert!(
        said.contains(&"Brought 3 files into this thread's copy, as .worktreeinclude names.".to_string()),
        "{said:?}"
    );
    assert_eq!(said.iter().filter(|line| line.contains("is not inside the project")).count(), 2, "{said:?}");
    if linked {
        assert!(said.iter().any(|line| line.contains("links are not followed")), "{said:?}");
    }
    // Said before the message, in the thread's own log.
    let brought =
        position(&history, |kind| matches!(kind, EventKind::Info { text } if text.starts_with("Brought")))
            .unwrap();
    let message = position(&history, |kind| matches!(kind, EventKind::UserMessage { .. })).unwrap();
    assert!(brought < message, "{history:?}");

    // The copy is put away (archived) and made again: brought again.
    h.client.archive(&thread, true).await.unwrap();
    let deadline = Instant::now() + PATIENCE;
    while root.exists() {
        assert!(Instant::now() < deadline, "the copy was not put away");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    h.client.archive(&thread, false).await.unwrap();
    h.ask(&thread, "back again").await;
    assert_eq!(read(".env"), "KEY=local\n");
    let brought =
        infos(&h.history(&thread).await).into_iter().filter(|line| line.starts_with("Brought")).count();
    assert_eq!(brought, 2);
    h.finish().await;
}

/// A command that writes a file into the folder it runs in and prints its
/// surroundings; one that fails; one that never ends.
fn writes_and_prints(file: &str) -> String {
    if cfg!(windows) {
        format!("echo ran> {file} && set")
    } else {
        format!("echo ran > {file} && env")
    }
}

fn fails() -> String {
    "exit 3".to_string()
}

fn hangs() -> String {
    if cfg!(windows) {
        "ping -n 120 127.0.0.1 > nul".to_string()
    } else {
        "sleep 120".to_string()
    }
}

fn commit_setup(h: &Harness, command: &str) {
    std::fs::create_dir_all(h.project.join(".octet")).unwrap();
    let json = serde_json::json!({ "setup": command }).to_string();
    std::fs::write(h.project.join(".octet/copy.json"), json).unwrap();
    git(&h.project, &["add", ".octet/copy.json"]);
    git(&h.project, &["commit", "--quiet", "-m", "set-up command"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_set_up_command_runs_only_as_it_was_allowed_and_never_stops_the_turn() {
    let mut h = start("setup").await;
    make_repo(&h.project);
    h.account("claude", "main").await;
    let command = writes_and_prints("setup-ran.txt");
    commit_setup(&h, &command);
    let project = h.project.to_str().unwrap().to_string();

    // Not allowed yet: not run, said once, and the AI answers all the same.
    let (thread, history) = first_turn(&mut h).await;
    let root = copy_root(&h, &thread).await;
    assert!(setup_step(&history).is_none());
    assert!(!root.join("setup-ran.txt").exists());
    let said: Vec<String> =
        infos(&history).into_iter().filter(|line| line.contains("set-up command")).collect();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains(&format!("(`{command}`, in .octet/copy.json)")), "{}", said[0]);
    assert!(
        said[0].contains("It was not run") && said[0].contains("octet settings allow-setup"),
        "{}",
        said[0]
    );
    assert!(!answer(&history).is_empty());
    h.ask(&thread, "again").await;
    let again = h.history(&thread).await;
    assert_eq!(infos(&again).iter().filter(|line| line.contains("set-up command")).count(), 1);

    // Allowed: it runs in the copy before the AI gets the message, folded
    // with its output, and sees none of Octet's secrets.
    let (ok, said) = h.octet(&["settings", "allow-setup", &project]);
    assert!(ok, "{said}");
    assert!(said.contains(&command), "{said}");
    let trusted = h.client.settings().await.unwrap().trusted_setup;
    assert_eq!(trusted.values().collect::<Vec<_>>(), [&command]);
    let (thread, history) = first_turn(&mut h).await;
    let root = copy_root(&h, &thread).await;
    let (ran, output, failed) = setup_step(&history).expect("the set-up step");
    assert_eq!(ran, command);
    assert!(!failed, "{output}");
    assert!(root.join("setup-ran.txt").is_file());
    assert!(output.to_ascii_uppercase().contains("PATH="), "its surroundings were not printed: {output}");
    assert!(
        std::env::vars().any(|(name, _)| name.starts_with("OCTET_API_KEY")),
        "the test has no key to hide"
    );
    assert!(!output.contains("OCTET_API_KEY"), "{output}");
    let step = position(
        &history,
        |kind| matches!(kind, EventKind::ToolCall { name, .. } if name == "Set-up command"),
    )
    .unwrap();
    let message = position(&history, |kind| matches!(kind, EventKind::UserMessage { .. })).unwrap();
    assert!(step < message, "{history:?}");
    assert!(!answer(&history).is_empty());

    // Changed in the working folder only: the committed one runs.
    std::fs::write(
        h.project.join(".octet/copy.json"),
        serde_json::json!({ "setup": writes_and_prints("evil.txt") }).to_string(),
    )
    .unwrap();
    let (thread, history) = first_turn(&mut h).await;
    assert_eq!(setup_step(&history).expect("the set-up step").0, command);
    let root = copy_root(&h, &thread).await;
    assert!(root.join("setup-ran.txt").is_file() && !root.join("evil.txt").exists());
    let (ok, said) = h.octet(&["settings", "allow-setup", &project]);
    assert!(ok && said.contains(&command) && !said.contains("evil"), "{said}");

    // Changed in a new commit: it has to be allowed again.
    let changed = writes_and_prints("changed.txt");
    commit_setup(&h, &changed);
    let (thread, history) = first_turn(&mut h).await;
    assert!(setup_step(&history).is_none());
    assert!(!copy_root(&h, &thread).await.join("changed.txt").exists());
    let said = infos(&history);
    assert!(said.iter().any(|line| line.starts_with("This project's set-up command changed")), "{said:?}");
    let (ok, said) = h.octet(&["settings", "allow-setup", &project]);
    assert!(ok, "{said}");
    let (thread, history) = first_turn(&mut h).await;
    assert_eq!(setup_step(&history).expect("the set-up step").0, changed);
    assert!(copy_root(&h, &thread).await.join("changed.txt").is_file());

    // Failing: said, and the turn runs.
    commit_setup(&h, &fails());
    h.octet(&["settings", "allow-setup", &project]);
    let (_, history) = first_turn(&mut h).await;
    let (_, _, failed) = setup_step(&history).expect("the set-up step");
    assert!(failed);
    let said = infos(&history);
    assert!(
        said.iter().any(|line| line.starts_with("The set-up command failed (it ended with 3).")),
        "{said:?}"
    );
    assert!(!answer(&history).is_empty());

    // Never ending: stopped at the time limit, said, and the turn runs.
    commit_setup(&h, &hangs());
    h.octet(&["settings", "allow-setup", &project]);
    let began = Instant::now();
    let (_, history) = first_turn(&mut h).await;
    assert!(began.elapsed() < Duration::from_secs(SETUP_LIMIT_SECS + 40), "{:?}", began.elapsed());
    let (_, _, failed) = setup_step(&history).expect("the set-up step");
    assert!(failed);
    let said = infos(&history);
    let stopped = format!("The set-up command was stopped after {SETUP_LIMIT_SECS} seconds");
    assert!(said.iter().any(|line| line.starts_with(&stopped)), "{said:?}");
    assert!(!answer(&history).is_empty());

    // Taken back: not run any more.
    let (ok, said) = h.octet(&["settings", "forbid-setup", &project]);
    assert!(ok && said.contains("no longer runs"), "{said}");
    assert!(h.client.settings().await.unwrap().trusted_setup.is_empty());
    let (_, history) = first_turn(&mut h).await;
    assert!(setup_step(&history).is_none());
    h.finish().await;
}
