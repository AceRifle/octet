//! Terminals: shells of the user's own, one or more per thread, open in the
//! folder the thread works in.
//!
//! Each terminal is held by a small program of its own (`octet __terminal`,
//! its "host"), started here. Like a thread's worker it finds the engine
//! itself and finds the next one when this one goes (an update, a stop), so
//! what runs in a terminal carries on through both. The engine only relays:
//! what is typed goes to the host, what the shell prints goes to the windows
//! that follow the terminal, and the last stretch of it is kept for a window
//! that starts following later.
//!
//! A sign-in terminal (`Request::SignInTerminal`) is held the same way but
//! belongs to no thread: it runs `octet account add <provider> --terminal`
//! for the one window that asked, is never listed, and is never taken up
//! again by another engine (its host stops the program when it loses this
//! one).

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use chrono::Utc;
use octet_core::proc;
use octet_core::proto::{
    EngineFrame, Notification, Response, TerminalCommand, TerminalInfo, TerminalMessage,
};

use super::{push, Engine, Reply, Tx};

/// How much of what a terminal printed is kept for a window that starts
/// following it later, in characters of base64 (about 190 KiB of output).
const KEEP: usize = 256 * 1024;
/// A host that has not connected after this long failed to start.
const START_LIMIT: Duration = Duration::from_secs(20);
/// How many terminals may be open at once, over all threads.
const MOST: usize = 24;
/// The "window" a sign-in terminal that is being closed belongs to: none.
const NOBODY: u64 = u64::MAX;

pub(super) struct Terminal {
    info: TerminalInfo,
    /// The connection of its host, once it has one.
    host: Option<(u64, Tx)>,
    /// Who asked for it to be opened, until the host has connected.
    opening: Option<(Reply, Instant)>,
    /// What it printed lately, in the pieces it arrived in.
    kept: VecDeque<String>,
    kept_len: usize,
    /// How many pieces it has printed since this engine first saw it.
    seq: u64,
    /// The windows that follow it.
    watchers: HashSet<u64>,
    /// A sign-in terminal (`Request::SignInTerminal`): the window it
    /// belongs to, the only one that may see it or touch it.
    sign_in: Option<u64>,
    /// The provider whose program a sign-in terminal runs.
    signs_in_to: Option<&'static str>,
    /// How its program ended, once the host has said so.
    exit: Option<Option<i32>>,
}

impl Terminal {
    fn new(info: TerminalInfo, opening: Option<(Reply, Instant)>, sign_in: Option<u64>) -> Self {
        Self {
            info,
            host: None,
            opening,
            kept: VecDeque::new(),
            kept_len: 0,
            seq: 0,
            watchers: HashSet::new(),
            sign_in,
            signs_in_to: None,
            exit: None,
        }
    }

    /// Whether window `conn` may see and touch this terminal: any window a
    /// thread's, only its own window a sign-in terminal.
    fn for_window(&self, conn: u64) -> bool {
        self.sign_in.is_none_or(|owner| owner == conn)
    }

    fn keep(&mut self, data: String) {
        self.kept_len += data.len();
        self.kept.push_back(data);
        // The newest piece always stays, however large.
        while self.kept_len > KEEP && self.kept.len() > 1 {
            if let Some(dropped) = self.kept.pop_front() {
                self.kept_len -= dropped.len();
            }
        }
    }
}

impl Engine {
    pub(super) fn terminal_open(&mut self, reply: Reply, thread: String, cols: u16, rows: u16) -> Result<()> {
        let meta = &self.thread(&thread)?.meta;
        if meta.archived {
            bail!("This thread is archived. Take it out of the archive to open a terminal for it.");
        }
        if self.quitting.is_some() {
            bail!("Octet is being stopped.");
        }
        if self.terminals.len() >= MOST {
            bail!("{MOST} terminals are open already. Close one first.");
        }
        // Where the thread works: its own copy of the project when it has one.
        let cwd = self.owner(meta).work_dir().to_path_buf();
        if !cwd.is_dir() {
            bail!("The folder {} is not there any more.", cwd.display());
        }
        let (cols, rows) = (cols.clamp(20, 500), rows.clamp(5, 200));
        let id = octet_core::new_id();
        let exe = proc::current_binary(&self.paths);
        let log = self.paths.logs_dir().join(format!("terminal-{id}.log"));
        let home = self.paths.root().to_string_lossy().into_owned();
        let (cols_text, rows_text) = (cols.to_string(), rows.to_string());
        let cwd_text = cwd.to_string_lossy().into_owned();
        let args = [
            "__terminal",
            "--id",
            id.as_str(),
            "--thread",
            thread.as_str(),
            "--cwd",
            cwd_text.as_str(),
            "--cols",
            cols_text.as_str(),
            "--rows",
            rows_text.as_str(),
        ];
        #[cfg(target_os = "linux")]
        let browser_wrapper = write_linux_open_url_wrapper(&self.paths.thread_dir(&thread), &exe, &thread);
        #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
        let mut envs: Vec<(&str, &str)> = vec![("OCTET_HOME", &home)];
        #[cfg(target_os = "linux")]
        let browser_wrapper_str = browser_wrapper.as_ref().map(|p| p.to_string_lossy().into_owned());
        #[cfg(target_os = "linux")]
        if let Some(ref wrapper) = browser_wrapper_str {
            envs.push(("BROWSER", wrapper.as_str()));
        }
        proc::spawn_detached(&exe, &args, &envs, &log)
            .map_err(|err| anyhow!("Octet could not open a terminal ({}): {err}", exe.display()))?;
        // Filled in by the host when it connects.
        let info = TerminalInfo {
            id: id.clone(),
            thread,
            cwd,
            shell: String::new(),
            cols,
            rows,
            started_at: Utc::now(),
        };
        self.terminals.insert(id, Terminal::new(info, Some((reply, Instant::now())), None));
        Ok(())
    }

    /// Start a program's own sign-in (`octet account add <provider>
    /// --terminal`) in a terminal that belongs to no thread, for the window
    /// that asked alone (`Request::SignInTerminal`). The host runs this
    /// command line and no other. Its log, like every host's, holds only
    /// what goes wrong with the host itself: what the program prints and
    /// what is typed into it are kept in memory only (the host's and the
    /// engine's last stretch, for a window that follows it late).
    pub(super) fn sign_in_terminal_open(
        &mut self,
        reply: Reply,
        provider: &str,
        cols: u16,
        rows: u16,
    ) -> Result<()> {
        let Some(spec) = octet_backend::provider::resolve_provider(provider) else {
            bail!("Octet does not know a subscription called `{provider}`.");
        };
        if self.quitting.is_some() {
            bail!("Octet is being stopped.");
        }
        if self.held_by_update(spec.id) {
            bail!("{} is being updated. Sign in when that has finished.", spec.name);
        }
        // One per window: a second one takes the place of the first.
        self.close_sign_in_terminals(Some(reply.conn), "Another sign-in was started in its place.");
        if self.terminals.len() >= MOST {
            bail!("{MOST} terminals are open already. Close one first.");
        }
        let cwd = octet_core::paths::user_home()
            .filter(|home| home.is_dir())
            .unwrap_or_else(|| self.paths.root().to_path_buf());
        let (cols, rows) = (cols.clamp(20, 500), rows.clamp(5, 200));
        let id = octet_core::new_id();
        let exe = proc::current_binary(&self.paths);
        let log = self.paths.logs_dir().join(format!("terminal-{id}.log"));
        let home = self.paths.root().to_string_lossy().into_owned();
        let (cols_text, rows_text) = (cols.to_string(), rows.to_string());
        let cwd_text = cwd.to_string_lossy().into_owned();
        let args = [
            "__terminal",
            "--id",
            id.as_str(),
            "--sign-in",
            spec.id,
            "--cwd",
            cwd_text.as_str(),
            "--cols",
            cols_text.as_str(),
            "--rows",
            rows_text.as_str(),
        ];
        proc::spawn_detached(&exe, &args, &[("OCTET_HOME", &home)], &log)
            .map_err(|err| anyhow!("Octet could not open a terminal ({}): {err}", exe.display()))?;
        let info = TerminalInfo {
            id: id.clone(),
            thread: String::new(),
            cwd,
            shell: String::new(),
            cols,
            rows,
            started_at: Utc::now(),
        };
        let mut terminal = Terminal::new(info, Some((reply, Instant::now())), Some(reply.conn));
        terminal.signs_in_to = Some(spec.id);
        self.terminals.insert(id, terminal);
        Ok(())
    }

    /// A sign-in terminal of `provider`'s program is open.
    pub(super) fn sign_in_terminal_of(&self, provider: &str) -> bool {
        self.terminals.values().any(|terminal| terminal.signs_in_to == Some(provider))
    }

    /// Close the sign-in terminals of window `conn`, or every one: with
    /// all that runs in them. One whose host has not connected yet is
    /// forgotten (its host is turned away when it comes) and its request
    /// answered with `why`.
    fn close_sign_in_terminals(&mut self, conn: Option<u64>, why: &str) {
        let theirs: Vec<String> = self
            .terminals
            .iter()
            .filter(|(_, terminal)| {
                terminal.sign_in.is_some_and(|owner| conn.is_none_or(|conn| conn == owner))
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in theirs {
            let Some(terminal) = self.terminals.get_mut(&id) else { continue };
            // Nobody may follow it any more, nor is told of its end.
            terminal.sign_in = Some(NOBODY);
            terminal.watchers.clear();
            if let Some((_, tx)) = &terminal.host {
                push(tx, &TerminalCommand::Close {});
                continue;
            }
            if let Some((reply, _)) = self.terminals.remove(&id).and_then(|terminal| terminal.opening) {
                self.answer(reply, Err(anyhow!("{why}")));
            }
        }
    }

    /// The engine is leaving: no sign-in program is left running.
    pub(super) fn sign_in_terminals_stop(&mut self) {
        self.close_sign_in_terminals(None, "Octet is being stopped.");
    }

    /// The terminals of threads that are open (their shells running),
    /// oldest first. Sign-in terminals are never listed.
    pub(super) fn terminal_list(&self, thread: Option<&str>) -> Vec<TerminalInfo> {
        let mut list: Vec<TerminalInfo> = self
            .terminals
            .values()
            .filter(|terminal| terminal.host.is_some() && terminal.sign_in.is_none())
            .filter(|terminal| thread.is_none_or(|thread| terminal.info.thread == thread))
            .map(|terminal| terminal.info.clone())
            .collect();
        list.sort_by(|a, b| a.started_at.cmp(&b.started_at).then_with(|| a.id.cmp(&b.id)));
        list
    }

    /// A terminal that is open, as window `conn` may touch it. (Another
    /// window's sign-in terminal is "not open" to it.)
    fn terminal(&mut self, conn: u64, id: &str) -> Result<&mut Terminal> {
        self.terminals
            .get_mut(id)
            .filter(|terminal| terminal.host.is_some() && terminal.for_window(conn))
            .ok_or_else(|| anyhow!("That terminal is not open any more."))
    }

    fn tell_host(&mut self, conn: u64, id: &str, command: &TerminalCommand) -> Result<()> {
        if let Some((_, tx)) = &self.terminal(conn, id)?.host {
            push(tx, command);
        }
        Ok(())
    }

    pub(super) fn terminal_attach(&mut self, conn: u64, id: &str) -> Result<Response> {
        let terminal = self.terminal(conn, id)?;
        terminal.watchers.insert(conn);
        Ok(Response::TerminalAttached {
            terminal: terminal.info.clone(),
            output: terminal.kept.iter().cloned().collect(),
            seq: terminal.seq,
        })
    }

    pub(super) fn terminal_detach(&mut self, conn: u64, id: &str) {
        if let Some(terminal) = self.terminals.get_mut(id) {
            terminal.watchers.remove(&conn);
        }
    }

    pub(super) fn terminal_input(&mut self, conn: u64, id: &str, text: String) -> Result<()> {
        self.tell_host(conn, id, &TerminalCommand::Input { text })
    }

    pub(super) fn terminal_resize(&mut self, conn: u64, id: &str, cols: u16, rows: u16) -> Result<()> {
        let (cols, rows) = (cols.clamp(20, 500), rows.clamp(5, 200));
        let terminal = self.terminal(conn, id)?;
        if (terminal.info.cols, terminal.info.rows) == (cols, rows) {
            return Ok(());
        }
        (terminal.info.cols, terminal.info.rows) = (cols, rows);
        self.tell_host(conn, id, &TerminalCommand::Resize { cols, rows })
    }

    pub(super) fn terminal_close(&mut self, conn: u64, id: &str) -> Result<()> {
        self.tell_host(conn, id, &TerminalCommand::Close {})
    }

    /// Close every terminal of a thread (it was archived), or every one.
    pub(super) fn close_terminals(&mut self, thread: Option<&str>) {
        for terminal in self.terminals.values() {
            if thread.is_some_and(|thread| terminal.sign_in.is_some() || terminal.info.thread != thread) {
                continue;
            }
            if let Some((_, tx)) = &terminal.host {
                push(tx, &TerminalCommand::Close {});
            }
        }
    }

    /// A window went away: it follows nothing any more, and its sign-in
    /// terminal is closed.
    pub(super) fn terminal_window_gone(&mut self, conn: u64) {
        for terminal in self.terminals.values_mut() {
            terminal.watchers.remove(&conn);
        }
        self.close_sign_in_terminals(Some(conn), "The window went away.");
    }

    pub(super) fn on_terminal_connected(&mut self, conn: u64, info: TerminalInfo, tx: Tx) {
        // A sign-in terminal is only ever taken when this engine started it
        // and still waits for it: never one from before (an update, a
        // restart), never one it gave up.
        let asked_for_sign_in = self
            .terminals
            .get(&info.id)
            .is_some_and(|terminal| terminal.sign_in.is_some() && terminal.opening.is_some());
        let wanted =
            if info.thread.is_empty() { asked_for_sign_in } else { self.threads.contains_key(&info.thread) };
        if self.quitting.is_some() || !wanted {
            push(&tx, &TerminalCommand::Close {});
            return;
        }
        let id = info.id.clone();
        let thread = info.thread.clone();
        // One that this engine started is waited for; one that was open
        // before this engine started simply shows up.
        let terminal =
            self.terminals.entry(id.clone()).or_insert_with(|| Terminal::new(info.clone(), None, None));
        let sign_in = terminal.sign_in.is_some();
        // The size is the engine's to say when it asked for the terminal
        // (a window may have changed it meanwhile).
        let (cols, rows) = (terminal.info.cols, terminal.info.rows);
        let asked = terminal.opening.take();
        terminal.info = info;
        if asked.is_some() {
            (terminal.info.cols, terminal.info.rows) = (cols, rows);
        }
        terminal.host = Some((conn, tx));
        let info = terminal.info.clone();
        if let Some((reply, _)) = asked {
            self.answer(reply, Ok(Response::Terminal(info)));
        }
        if !sign_in {
            self.terminals_changed(&thread);
        }
    }

    pub(super) fn on_terminal_message(&mut self, conn: u64, id: &str, message: TerminalMessage) {
        let Some(terminal) = self.terminals.get_mut(id) else { return };
        if terminal.host.as_ref().is_none_or(|(host, _)| *host != conn) {
            return;
        }
        let data = match message {
            TerminalMessage::Output { data } => data,
            // What it printed while there was no engine to see it. A window
            // that was quick enough to follow it already is shown it too.
            TerminalMessage::Replay { data } => {
                terminal.kept.clear();
                terminal.kept_len = 0;
                data
            }
            // The host leaves next; the terminal goes when its connection does.
            TerminalMessage::Exited { code } => {
                terminal.exit = Some(code);
                return;
            }
        };
        if data.is_empty() {
            return;
        }
        terminal.seq += 1;
        let frame = EngineFrame::Notify(Notification::TerminalOutput {
            id: id.to_string(),
            data: data.clone(),
            seq: terminal.seq,
        });
        terminal.keep(data);
        let Ok(line) = serde_json::to_string(&frame) else { return };
        for watcher in &terminal.watchers {
            if let Some(ui) = self.uis.get(watcher) {
                let _ = ui.tx.send(line.clone());
            }
        }
    }

    pub(super) fn on_terminal_gone(&mut self, conn: u64, id: &str) {
        let current = self
            .terminals
            .get(id)
            .is_some_and(|terminal| terminal.host.as_ref().is_some_and(|(host, _)| *host == conn));
        if !current {
            return;
        }
        let Some(terminal) = self.terminals.remove(id) else { return };
        match terminal.sign_in {
            // Its window is told how the program ended, and nobody else.
            Some(owner) => {
                let ended = Notification::TerminalEnded { id: id.to_string(), code: terminal.exit.flatten() };
                let Ok(line) = serde_json::to_string(&EngineFrame::Notify(ended)) else { return };
                if let Some(ui) = self.uis.get(&owner) {
                    let _ = ui.tx.send(line);
                }
            }
            // (Nothing more is said of a thread that was deleted.)
            None if self.threads.contains_key(&terminal.info.thread) => {
                self.terminals_changed(&terminal.info.thread)
            }
            None => {}
        }
        // A deletion may have waited for it.
        self.deletions_go_on();
    }

    /// Whether a terminal of `thread` is open, or still being opened.
    pub(super) fn has_thread_terminals(&self, thread: &str) -> bool {
        self.terminals.values().any(|terminal| terminal.sign_in.is_none() && terminal.info.thread == thread)
    }

    /// Give up on terminals whose host never connected.
    pub(super) fn check_terminals(&mut self, now: Instant) {
        let late: Vec<String> = self
            .terminals
            .iter()
            .filter(|(_, terminal)| {
                terminal.opening.as_ref().is_some_and(|(_, since)| now.duration_since(*since) > START_LIMIT)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in late {
            if let Some((reply, _)) = self.terminals.remove(&id).and_then(|terminal| terminal.opening) {
                self.answer(
                    reply,
                    Err(anyhow!("The terminal did not start. Details are in the logs folder.")),
                );
            }
        }
    }

    /// Whether any terminal is open: a reason for the engine to stay.
    pub(super) fn has_terminals(&self) -> bool {
        !self.terminals.is_empty()
    }

    fn terminals_changed(&self, thread: &str) {
        self.broadcast(&Notification::Terminals {
            thread: thread.to_string(),
            terminals: self.terminal_list(Some(thread)),
        });
    }
}

/// Safely single-quote a string for POSIX `/bin/sh` (`'` becomes `'\''`).
#[cfg(any(target_os = "linux", test))]
fn shell_quote_single(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Build the POSIX `/bin/sh` wrapper script used as `BROWSER` in Linux thread
/// terminals so tools opening URLs route into that thread's built-in browser.
#[cfg(any(target_os = "linux", test))]
fn linux_open_url_script(octet_bin: &std::path::Path, thread_id: &str) -> String {
    let bin = shell_quote_single(&octet_bin.to_string_lossy());
    let tid = shell_quote_single(thread_id);
    format!("#!/bin/sh\nexec {bin} __open-url --thread {tid} \"$1\"\n")
}

#[cfg(target_os = "linux")]
fn write_linux_open_url_wrapper(
    thread_dir: &std::path::Path,
    octet_bin: &std::path::Path,
    thread_id: &str,
) -> Option<std::path::PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(thread_dir).ok()?;
    let script_path = thread_dir.join("open-url.sh");
    let content = linux_open_url_script(octet_bin, thread_id);
    std::fs::write(&script_path, content).ok()?;
    std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o700)).ok()?;
    Some(script_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_open_url_script_quotes_paths_and_thread_ids_safely() {
        let script = linux_open_url_script(std::path::Path::new("/home/user/my's app/octet"), "tid-123'abc");
        assert_eq!(
            script,
            "#!/bin/sh\nexec '/home/user/my'\\''s app/octet' __open-url --thread 'tid-123'\\''abc' \"$1\"\n"
        );
    }

    #[test]
    fn what_a_terminal_printed_is_kept_up_to_a_limit() {
        let info = TerminalInfo {
            id: "t".into(),
            thread: "th".into(),
            cwd: "/work".into(),
            shell: "sh".into(),
            cols: 80,
            rows: 24,
            started_at: Utc::now(),
        };
        let mut terminal = Terminal::new(info, None, None);
        assert!(terminal.for_window(1) && terminal.for_window(2), "a thread's is any window's");
        terminal.sign_in = Some(1);
        assert!(
            terminal.for_window(1) && !terminal.for_window(2),
            "a sign-in terminal is its window's alone"
        );
        for n in 0..10 {
            terminal.keep(format!("{n}").repeat(KEEP / 4));
        }
        // The newest pieces stay, in order, within the limit.
        assert!(terminal.kept_len <= KEEP);
        assert_eq!(terminal.kept.len(), 4);
        assert!(terminal.kept.front().unwrap().starts_with('6'));
        assert!(terminal.kept.back().unwrap().starts_with('9'));
        // One piece larger than the limit is kept whole all the same.
        terminal.keep("x".repeat(KEEP * 2));
        assert_eq!(terminal.kept.len(), 1);
        assert_eq!(terminal.kept_len, KEEP * 2);
    }
}
