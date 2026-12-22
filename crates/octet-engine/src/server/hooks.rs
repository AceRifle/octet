//! Hooks: the user's own commands, run when something happens in a thread.
//!
//! `~/.octet/hooks.json` lists them:
//!
//! ```json
//! { "hooks": [ { "on": "thread_finished", "run": "notify-send Octet done" } ] }
//! ```
//!
//! `on` is one of `thread_finished`, `thread_failed`, `approval_needed` and
//! `out_of_usage`. The command runs through the shell in the thread's
//! project folder and is told what happened through `OCTET_EVENT`,
//! `OCTET_THREAD`, `OCTET_THREAD_TITLE`, `OCTET_PROJECT_DIR` and
//! `OCTET_TEXT`. Hooks do not depend on the notifications switch, and
//! sub-agents' threads fire none.

use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;

use super::*;

pub(super) const THREAD_FINISHED: &str = "thread_finished";
pub(super) const THREAD_FAILED: &str = "thread_failed";
pub(super) const APPROVAL_NEEDED: &str = "approval_needed";
pub(super) const OUT_OF_USAGE: &str = "out_of_usage";

#[derive(Deserialize, Default)]
struct HooksFile {
    #[serde(default)]
    hooks: Vec<Hook>,
}

#[derive(Deserialize)]
struct Hook {
    #[serde(default)]
    on: String,
    #[serde(default)]
    run: String,
}

/// A hooks file that cannot be understood is said so once, not at every event.
static COMPLAINED: AtomicBool = AtomicBool::new(false);

/// The commands to run for `event`, as the file lists them right now.
fn commands_for(file: &Path, event: &str) -> Vec<String> {
    let Ok(bytes) = std::fs::read(file) else { return Vec::new() };
    match serde_json::from_slice::<HooksFile>(&bytes) {
        Ok(listed) => {
            COMPLAINED.store(false, Ordering::Relaxed);
            listed
                .hooks
                .into_iter()
                .filter(|hook| hook.on.trim() == event && !hook.run.trim().is_empty())
                .map(|hook| hook.run)
                .collect()
        }
        Err(err) => {
            if !COMPLAINED.swap(true, Ordering::Relaxed) {
                eprintln!("[{}] {} cannot be read, so no hook runs: {err}", Utc::now(), file.display());
            }
            Vec::new()
        }
    }
}

/// `run`, handed to the shell.
pub(super) fn shell(run: &str) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut command = Command::new("cmd");
        // `cmd` reads the code page once per command line, so a `chcp 65001`
        // on the hook's own line would not change how that line prints. The
        // outer `cmd` switches to UTF-8 and then starts an inner
        // `cmd /S /C "…"` that runs the line exactly as it was written; every
        // special character is caret-escaped so the outer `cmd` passes it on
        // untouched. The inner `cmd`'s exit code (the hook's) is the outer's.
        let escaped: String = run
            .chars()
            .flat_map(|c| {
                let caret = matches!(c, '^' | '&' | '|' | '<' | '>' | '(' | ')' | '"').then_some('^');
                caret.into_iter().chain(std::iter::once(c))
            })
            .collect();
        command
            .raw_arg("/D")
            .raw_arg("/S")
            .raw_arg("/C")
            .raw_arg(format!("\"chcp 65001 >nul & cmd /S /C ^\"{escaped}^\"\""))
            .creation_flags(CREATE_NO_WINDOW);
        command
    }
    #[cfg(not(windows))]
    {
        let mut command = Command::new("sh");
        command.arg("-c").arg(run);
        command
    }
}

impl Engine {
    /// Run the user's hooks for something that happened in `thread`. The
    /// file is read and the commands are started away from the loop, and
    /// nobody waits for them.
    pub(super) fn hook(&self, event: &'static str, thread: &str, text: &str) {
        let Some(meta) = self.threads.get(thread).map(|snapshot| &snapshot.meta) else { return };
        // A sub-agent reports to the thread that started it, not to the user.
        if meta.parent.is_some() {
            return;
        }
        let file = self.paths.hooks_file();
        let (thread, title) = (meta.id.clone(), meta.title.clone());
        let (project_dir, text) = (meta.project_dir.clone(), text.to_string());
        std::thread::spawn(move || {
            for run in commands_for(&file, event) {
                let mut command = shell(&run);
                command
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .env("OCTET_EVENT", event)
                    .env("OCTET_THREAD", &thread)
                    .env("OCTET_THREAD_TITLE", &title)
                    .env("OCTET_PROJECT_DIR", &project_dir)
                    .env("OCTET_TEXT", &text);
                // A secret's value is only ever the one command's it was given to.
                for name in octet_backend::process::secret_vars() {
                    command.env_remove(name);
                }
                if project_dir.is_dir() {
                    command.current_dir(&project_dir);
                }
                match command.spawn() {
                    // Collect it when it is done, so no finished process is
                    // left behind.
                    Ok(mut child) => {
                        std::thread::spawn(move || {
                            let _ = child.wait();
                        });
                    }
                    Err(err) => eprintln!("[{}] the hook `{run}` could not be started: {err}", Utc::now()),
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_hooks_for_what_happened_are_run() {
        let dir = std::env::temp_dir().join(format!("octet-hooks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("hooks.json");
        assert!(commands_for(&file, THREAD_FINISHED).is_empty(), "no file, no hooks");

        std::fs::write(
            &file,
            r#"{ "hooks": [
                { "on": "thread_finished", "run": "echo done" },
                { "on": "thread_failed", "run": "echo failed" },
                { "on": "thread_finished", "run": "  " },
                { "on": "thread_finished", "run": "echo again", "later": "ignored" },
                { "on": "something_new" }
            ] }"#,
        )
        .unwrap();
        assert_eq!(commands_for(&file, THREAD_FINISHED), ["echo done", "echo again"]);
        assert_eq!(commands_for(&file, THREAD_FAILED), ["echo failed"]);
        assert!(commands_for(&file, OUT_OF_USAGE).is_empty());

        std::fs::write(&file, "{ not json").unwrap();
        assert!(commands_for(&file, THREAD_FINISHED).is_empty(), "a broken file runs nothing");
        std::fs::write(&file, "{}").unwrap();
        assert!(commands_for(&file, APPROVAL_NEEDED).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn windows_hook_handles_non_ascii_project_dir_and_preserves_exit_code() {
        let base = std::env::temp_dir().join(format!("octet-hook-utf8-{}", octet_core::new_id()));
        let project = base.join("プロジェクト");
        std::fs::create_dir_all(&project).unwrap();

        let out = shell("echo %OCTET_PROJECT_DIR% & exit /b 7")
            .env("OCTET_PROJECT_DIR", &project)
            .current_dir(&project)
            .output()
            .expect("hook cmd should run");
        assert_eq!(out.status.code(), Some(7), "exit code must be preserved");
        let stdout = String::from_utf8(out.stdout).expect("stdout should be valid UTF-8");
        assert!(stdout.contains("プロジェクト"), "stdout={stdout:?}");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(windows)]
    #[test]
    fn windows_hook_line_runs_exactly_as_written() {
        let run = |line: &str| {
            let out = shell(line).output().expect("hook cmd should run");
            (out.status.code(), String::from_utf8_lossy(&out.stdout).into_owned())
        };
        assert_eq!(run(r#"echo "a & b" | findstr b"#), (Some(0), "\"a & b\" \r\n".to_string()));
        assert_eq!(run("(echo one) & (echo two)"), (Some(0), "one\r\ntwo\r\n".to_string()));
        assert_eq!(run("echo caret^^x"), (Some(0), "caret^x\r\n".to_string()));
        assert_eq!(run("if 1==1 (echo yes) else (echo no)"), (Some(0), "yes\r\n".to_string()));
        assert_eq!(run("exit /b 3"), (Some(3), String::new()));
    }
}
