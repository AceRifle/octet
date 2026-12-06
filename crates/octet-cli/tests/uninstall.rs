//! Removing Octet from the computer again, run the way a person does it:
//! installed into a scratch home, used, and removed with `octet uninstall`.
//! (A scratch home leaves this computer's PATH, shortcuts and list of
//! installed apps alone; the entry that starts Octet with the computer is a
//! file in the scratch home, as in every test.)

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Instant;

use common::*;

struct Home {
    home: PathBuf,
    project: PathBuf,
}

impl Home {
    fn new(name: &str) -> Self {
        setup(&[]);
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let project = root.join("project");
        std::fs::create_dir_all(&project).unwrap();
        Self { home: root.join("home"), project }
    }

    /// The installed `octet`: the front door in `bin`.
    fn installed(&self) -> PathBuf {
        self.home.join("bin").join(if cfg!(windows) { "octet.exe" } else { "octet" })
    }

    fn run(&self, program: &Path, args: &[&str]) -> Output {
        Command::new(program)
            .args(args)
            .current_dir(&self.project)
            .env("OCTET_HOME", &self.home)
            // The installed copy is what runs here, engine and workers too.
            .env_remove("OCTET_BIN")
            .stdin(Stdio::null())
            .output()
            .expect("could not run octet")
    }

    fn ok(&self, program: &Path, args: &[&str]) -> String {
        let output = self.run(program, args);
        let (out, err) = (String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        assert!(output.status.success(), "octet {args:?} failed:\n{out}\n{err}");
        out.into_owned()
    }

    /// Wait until none of these are left in Octet's home. (On Windows the
    /// programs that were running go a moment after `uninstall` returns.)
    fn wait_gone(&self, names: &[&str]) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let left: Vec<&&str> = names.iter().filter(|name| self.home.join(name).exists()).collect();
            if left.is_empty() {
                return;
            }
            assert!(Instant::now() < deadline, "still there after uninstalling: {left:?}");
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}

/// The name of a project's folder of kept sign-ins, made as the engine
/// makes it (the engine forgets one whose project no thread is of).
fn project_key(dir: &Path) -> String {
    let dir = std::path::absolute(dir).unwrap();
    let mut text = dir.to_string_lossy().into_owned();
    if cfg!(windows) {
        text = text.replace('/', "\\").to_lowercase();
    }
    while text.len() > 1 && (text.ends_with('\\') || text.ends_with('/')) {
        text.pop();
    }
    octet_core::shared::hash(&serde_json::Value::String(text))[..24].to_string()
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = self.run(&octet_binary(), &["engine", "stop"]);
    }
}

#[test]
fn octet_is_removed_and_the_chats_stay_unless_everything_goes() {
    let home = Home::new("uninstall");
    home.ok(&octet_binary(), &["install"]);
    let octet = home.installed();
    assert!(octet.is_file());

    // Use it: an account, a conversation, and the start-up entry. (A
    // command whose output is collected, as here, comes back when it is
    // done: the engine it started in the background does not hold it up.
    // The engine stays for 30 seconds in these tests.)
    let started = Instant::now();
    home.ok(&octet, &["account", "add", "claude"]);
    assert_eq!(home.ok(&octet, &["run", "hello", "there"]), "You said: hello there\n");
    assert!(started.elapsed() < std::time::Duration::from_secs(25), "waited for the engine to leave");
    home.ok(&octet, &["settings", "start-with-computer", "on"]);
    let autostart = home.home.join("autostart");
    assert!(autostart.is_dir() && std::fs::read_dir(&autostart).unwrap().count() == 1);

    // The browser's folder: a downloaded browser and the threads' profile
    // (the program's), sign-ins kept for a project, closed to held commands
    // the way Octet keeps them, and a page's download (the person's).
    let browser = home.home.join("browser");
    let kept = browser.join("kept").join(project_key(&home.project));
    for dir in [browser.join("chrome-win64"), browser.join("profile").join("Default"), kept.join("Default")] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::create_dir_all(browser.join("downloads").join("t1")).unwrap();
    for (file, text) in [
        (browser.join("chrome-win64").join("chrome.exe"), "x"),
        (browser.join("downloaded.json"), "{}"),
        (browser.join("profile").join("Default").join("Cookies"), "x"),
        (browser.join("helper.lock"), ""),
        (kept.join("Default").join("Cookies"), "a sign-in"),
        (browser.join("downloads").join("t1").join("report.txt"), "x"),
    ] {
        std::fs::write(file, text).unwrap();
    }
    // (Marked as the helper marks it: the whole folder of kept sign-ins.)
    let closed = octet_sandbox::close_to_commands(&browser.join("kept")).unwrap();
    assert_eq!(closed, cfg!(windows), "only Windows can close a folder to held commands");

    // Nobody is here to say yes: nothing happens.
    let refused = home.run(&octet, &["uninstall"]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("octet uninstall --yes"));
    assert!(octet.is_file() && home.home.join("versions").is_dir());

    // Removed: the program goes, what was made with it stays.
    let said = home.ok(&octet, &["uninstall", "--yes"]);
    assert!(said.contains("Threads that are working are stopped."), "{said}");
    assert!(
        said.contains("Octet has been removed. Your chats, accounts and settings are still in"),
        "{said}"
    );
    assert!(said.contains("the sign-ins the browser kept for projects"), "{said}");
    home.wait_gone(&["bin", "versions", "logs", "autostart", "app"]);
    for kept in ["octet.db", "threads", "profiles"] {
        assert!(home.home.join(kept).exists(), "{kept} went with the program");
    }
    home.wait_gone(&[
        "browser/chrome-win64",
        "browser/downloaded.json",
        "browser/profile",
        "browser/helper.lock",
    ]);
    assert!(kept.join("Default").join("Cookies").is_file(), "the kept sign-ins went with the program");
    assert!(browser.join("downloads").join("t1").join("report.txt").is_file());
    // Nothing of it runs any more.
    let status = home.ok(&octet_binary(), &["engine", "status"]);
    assert!(status.contains("not running"), "{status}");

    // Installed again, the chats are there as before.
    home.ok(&octet_binary(), &["install"]);
    let threads = home.ok(&octet, &["threads"]);
    assert!(threads.contains("hello there"), "{threads}");

    // Removed with everything: nothing is left, the folder included.
    let said = home.ok(&octet, &["uninstall", "--yes", "--everything"]);
    assert_eq!(said.lines().last(), Some("Octet has been removed."), "{said}");
    home.wait_gone(&["bin", "versions", "logs", "octet.db", "threads", "profiles", "attachments"]);
    // The kept sign-ins too, closed to held commands as they were.
    home.wait_gone(&["browser"]);
    home.wait_gone(&["."]);
}
