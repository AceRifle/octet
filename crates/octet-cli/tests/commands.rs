//! The `octet` commands, run the way a person or a script runs them.

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use common::*;

struct Home {
    root: PathBuf,
    project: PathBuf,
}

impl Home {
    fn new(name: &str) -> Self {
        setup(&[]);
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let project = root.join("project");
        std::fs::create_dir_all(&project).unwrap();
        Self { root, project }
    }

    fn octet(&self, args: &[&str]) -> Output {
        Command::new(octet_binary())
            .args(args)
            .current_dir(&self.project)
            .env("OCTET_HOME", self.root.join("home"))
            .stdin(Stdio::null())
            .output()
            .expect("could not run octet")
    }

    fn ok(&self, args: &[&str]) -> String {
        let output = self.octet(args);
        let (out, err) = text(&output);
        assert!(output.status.success(), "octet {args:?} failed:\n{out}\n{err}");
        out
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = self.octet(&["engine", "stop"]);
    }
}

fn text(output: &Output) -> (String, String) {
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn a_first_session_from_sign_in_to_answer() {
    let home = Home::new("commands");

    // Before any account exists the way forward is spelled out.
    let refused = home.octet(&["run", "hello"]);
    assert!(!refused.status.success());
    assert!(text(&refused).1.contains("octet account add"), "{}", text(&refused).1);
    assert!(home.ok(&["threads"]).contains("No threads yet"), "a refused run must not leave a thread");
    assert!(home.ok(&["models"]).contains("octet account add"));

    // Sign in to both providers (the fake agent plays the browser part).
    let added = home.ok(&["account", "add", "claude"]);
    assert!(added.contains("Connected") && added.contains("fake@example.com"), "{added}");
    home.ok(&["account", "add", "codex", "--label", "work"]);
    let accounts = home.ok(&["account", "list"]);
    assert!(accounts.contains("claude") && accounts.contains("codex") && accounts.contains("work"));

    let models = home.ok(&["models", "--refresh"]);
    for expected in
        ["Claude", "sonnet", "haiku", "gpt-fake-sol", "gpt-fake-luna", "effort: low, medium, high"]
    {
        assert!(models.contains(expected), "`{expected}` missing from:\n{models}");
    }

    // One task, answer on standard output, nothing else there.
    assert_eq!(home.ok(&["run", "hello", "there"]), "You said: hello there\n");
    assert_eq!(home.ok(&["run", "--model", "sonnet high", "[model]"]), "model=sonnet effort=high\n");
    assert_eq!(home.ok(&["run", "-m", "codex luna", "[model]"]), "model=gpt-fake-luna effort=low\n");

    // Continuing a thread by the id that `run` reports.
    let first = home.octet(&["run", "--provider", "claude", "[session]"]);
    let (out, err) = text(&first);
    let id = err.lines().find_map(|line| line.strip_prefix("thread ")).expect("no thread id reported");
    let session = out.split_whitespace().next().unwrap().to_string();
    let again = home.ok(&["run", "--thread", id, "[session]"]);
    assert!(again.starts_with(&session), "a different conversation answered: {again}");

    // Exit codes a script can rely on.
    let failed = home.octet(&["run", "[limit] too much"]);
    assert_eq!(failed.status.code(), Some(1));
    assert!(text(&failed).1.contains("error:"), "{}", text(&failed).1);
    // Nobody can answer a question here: it is refused, and said so.
    let asked = home.octet(&["run", "--permission", "ask", "[tool] run it"]);
    assert_eq!(asked.status.code(), Some(0));
    assert_eq!(text(&asked).0, "I did not run the command.\n");
    assert!(text(&asked).1.contains("--permission full_auto"), "{}", text(&asked).1);
    assert_eq!(home.ok(&["run", "--permission", "full_auto", "[tool] run it"]), "The command printed hi.\n");

    // Machine-readable output: one event per line.
    let json = home.ok(&["run", "--json", "hi"]);
    let kinds: Vec<String> = json
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).expect("not JSON"))
        .map(|event| event["kind"]["type"].as_str().unwrap_or_default().to_string())
        .collect();
    assert_eq!(kinds.first().map(String::as_str), Some("user_message"));
    assert_eq!(kinds.last().map(String::as_str), Some("turn_completed"));
    assert!(kinds.iter().any(|kind| kind == "assistant_message"));

    let threads = home.ok(&["threads"]);
    assert!(threads.contains("hello there") && threads.contains("idle"), "{threads}");
    assert!(home.ok(&["engine", "status"]).contains("Engine"));

    // Removing an account forgets its sign-in folder too.
    home.ok(&["account", "remove", "work"]);
    assert!(!home.ok(&["account", "list"]).contains("work"));
    let profiles = std::fs::read_dir(home.root.join("home/profiles")).unwrap().count();
    assert_eq!(profiles, 1, "the removed account's folder is still there");

    assert!(home.ok(&["engine", "stop"]).contains("stopped"));
    assert!(home.ok(&["engine", "status"]).contains("not running"));
}

#[test]
fn version_and_help_work_without_any_setup() {
    let home = Home::new("version");
    assert!(home.ok(&["version"]).starts_with("octet "));
    let help = home.ok(&["--help"]);
    for command in ["run", "threads", "account", "models", "update", "install"] {
        assert!(help.contains(command), "`{command}` missing from help");
    }
    assert!(!help.contains("__"), "internal commands must stay hidden");
    assert!(!home.root.join("home").join("octet.db").exists(), "asking for help must not start anything");
}

#[test]
fn profiles_settings_agents_and_antigravity_from_the_command_line() {
    let home = Home::new("routing-commands");
    home.ok(&["account", "add", "claude"]);
    home.ok(&["account", "add", "codex", "--label", "work"]);
    home.ok(&["models", "--refresh"]);

    // Model Profiles.
    assert!(home.ok(&["profile"]).contains("No Model Profiles yet"));
    let set = home.ok(&["profile", "set", "coder", "sonnet high", "codex luna"]);
    assert!(set.contains("coder") && set.contains("1. ") && set.contains("gpt-fake-luna"), "{set}");
    assert!(home.ok(&["profile", "list"]).contains("coder"));
    assert_eq!(home.ok(&["run", "--profile", "coder", "[model]"]), "model=sonnet effort=high\n");
    let refused = home.octet(&["profile", "set", "claude", "sonnet"]);
    assert!(!refused.status.success(), "a profile may not take a provider's name");
    assert!(home.ok(&["threads"]).contains("coder:"), "the thread does not show its profile");

    // Switches.
    let switches = home.ok(&["settings"]);
    assert!(switches.contains("failover") && switches.contains("sub-agents"), "{switches}");
    assert_eq!(home.ok(&["settings", "failover"]), "off\n");
    assert!(home.ok(&["settings", "failover", "on"]).contains("failover is now on"));
    assert_eq!(home.ok(&["settings", "failover"]), "on\n");
    assert!(!home.octet(&["settings", "nonsense", "on"]).status.success());

    // Agents and their models.
    let agents = home.ok(&["agents"]);
    for name in ["explorer", "planner", "code-reviewer", "security-reviewer", "debugger", "test-writer"] {
        assert!(agents.contains(name), "`{name}` missing from:\n{agents}");
    }
    assert!(home
        .ok(&["agents", "model", "code-reviewer", "codex", "luna"])
        .contains("now runs on codex luna"));
    assert!(home.ok(&["agents"]).contains("codex luna (your setting)"));
    assert!(home.ok(&["agents", "model", "code-reviewer", "default"]).contains("follows its own file"));
    assert!(!home.octet(&["agents", "model", "nobody", "codex"]).status.success());

    // Setting an account aside and taking it back.
    assert!(home.ok(&["account", "pause", "work"]).contains("Set work aside"));
    assert!(home.ok(&["account", "list"]).contains("set aside"));
    assert!(home.ok(&["account", "resume", "work"]).contains("in use again"));
    assert!(home.ok(&["profile", "remove", "coder"]).contains("Removed the profile coder"));

    // Antigravity: one sign-in for the whole computer.
    let added = home.ok(&["account", "add", "antigravity"]);
    assert!(added.contains("Connected Antigravity account"), "{added}");
    home.ok(&["models", "--refresh"]);
    let again = home.octet(&["account", "add", "gemini"]);
    assert!(!again.status.success());
    assert!(text(&again).1.contains("connected already"), "{}", text(&again).1);
    assert_eq!(
        home.ok(&["run", "-m", "gemini flash high", "[model]"]),
        "model=gemini-fake-flash effort=high\n"
    );
    assert_eq!(home.ok(&["run", "-m", "antigravity", "hi"]), "You said: hi\n");
}
