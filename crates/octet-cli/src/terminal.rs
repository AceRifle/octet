//! Terminals: `octet terminals` for the user, and the small program that
//! holds one terminal open (`octet __terminal`, started by the engine).
//!
//! The host starts a shell behind a pseudo-terminal in the folder a thread
//! works in, and stands between it and the engine: what the shell prints
//! goes to the engine (which passes it to the windows), what is typed comes
//! back. Like a thread's worker it is a process of its own that looks for
//! the engine again whenever the engine goes away, so a terminal, and
//! whatever runs in it, stays open when a window closes and when Octet is
//! updated. It ends when its shell ends, when it is told to close, or when
//! there has been no engine for ten minutes.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use base64::Engine as _;
use clap::{Args, Subcommand};
use octet_core::ipc::{self, FrameReader, FrameWriter};
use octet_core::paths::Paths;
use octet_core::proto::{Hello, Role, TerminalCommand, TerminalInfo, TerminalMessage, Welcome};
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use tokio::sync::mpsc;

use crate::common::{find_thread, short_id};

/// How much of what the shell printed the host keeps, for an engine that
/// was not there to see it.
const KEEP_BYTES: usize = 192 * 1024;
/// How long the host waits between two tries to find the engine.
const RETRY: Duration = Duration::from_millis(500);
/// A terminal whose engine has been gone for this long closes: an update
/// brings a new engine within seconds, so by then Octet was stopped on
/// purpose (or removed), and nothing would ever show this terminal again.
/// `OCTET_TERMINAL_ORPHAN_SECS` changes it (the tests make it short).
const ORPHAN_SECS: u64 = 600;
/// A sign-in terminal that has not reached its engine by then stops (the
/// engine gives up waiting for it as soon).
const SIGN_IN_START: Duration = Duration::from_secs(20);
/// The most that goes to the engine in one message.
const BATCH_BYTES: usize = 64 * 1024;
/// What Windows asks a terminal before it lets the shell start ("where is
/// your cursor?"), and the answer of a terminal that has just opened.
const CURSOR_QUERY: &[u8] = b"\x1b[6n";
const CURSOR_ANSWER: &[u8] = b"\x1b[1;1R";

fn encode(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn decode(text: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD.decode(text).unwrap_or_default()
}

// ───────────────────────── the commands ─────────────────────────

#[derive(Subcommand)]
pub enum TerminalAction {
    /// List the terminals that are open.
    List {
        /// Only those of this thread (its id or title).
        #[arg(long)]
        thread: Option<String>,
    },
    /// Print what a terminal has printed lately.
    Show {
        /// The terminal, as `octet terminals` lists it.
        id: String,
    },
    /// Close a terminal. What runs in it is stopped.
    Close {
        /// The terminal, as `octet terminals` lists it.
        id: String,
    },
}

/// Find a terminal by its id or the short form of it (its end, as listed).
fn find<'a>(terminals: &'a [TerminalInfo], wanted: &str) -> Result<&'a TerminalInfo> {
    let wanted = wanted.trim();
    let found: Vec<&TerminalInfo> = terminals
        .iter()
        .filter(|terminal| {
            terminal.id == wanted
                || (wanted.len() >= 4 && (terminal.id.ends_with(wanted) || terminal.id.starts_with(wanted)))
        })
        .collect();
    match found.as_slice() {
        [one] => Ok(one),
        [] => bail!("No terminal `{wanted}` is open. See them with: octet terminals"),
        _ => bail!("More than one terminal matches `{wanted}`. Give more of its id."),
    }
}

pub async fn run(paths: &Paths, action: Option<TerminalAction>) -> Result<()> {
    let (client, _notifications) = crate::reach::connect(paths).await?;
    match action.unwrap_or(TerminalAction::List { thread: None }) {
        TerminalAction::List { thread } => {
            let threads = client.threads(true).await?;
            let only = match thread {
                Some(wanted) => Some(find_thread(&threads, &wanted)?.meta.id.clone()),
                None => None,
            };
            let terminals = client.terminals(only.as_deref()).await?;
            if terminals.is_empty() {
                println!("No terminals are open. They are opened in the app, from a thread.");
                return Ok(());
            }
            for terminal in terminals {
                let title = threads
                    .iter()
                    .find(|thread| thread.meta.id == terminal.thread)
                    .map(|thread| thread.meta.title.as_str())
                    .unwrap_or("(a thread that is gone)");
                println!(
                    "{}  {:<12} {}  ({})",
                    short_id(&terminal.id),
                    terminal.shell,
                    terminal.cwd.display(),
                    title
                );
            }
        }
        TerminalAction::Show { id } => {
            let terminals = client.terminals(None).await?;
            let terminal = find(&terminals, &id)?;
            let (_, output) = client.terminal_attach(&terminal.id).await?;
            let mut out = std::io::stdout().lock();
            for piece in output {
                out.write_all(&decode(&piece))?;
            }
            out.write_all(b"\n")?;
            out.flush()?;
        }
        TerminalAction::Close { id } => {
            let terminals = client.terminals(None).await?;
            let terminal = find(&terminals, &id)?;
            client.terminal_close(&terminal.id).await?;
            println!("Closed the terminal {}.", short_id(&terminal.id));
        }
    }
    Ok(())
}

// ───────────────────────── the host ─────────────────────────

#[derive(Args)]
pub struct HostArgs {
    #[arg(long)]
    id: String,
    /// The thread it belongs to; none for a sign-in terminal.
    #[arg(long, default_value = "")]
    thread: String,
    /// Instead of a shell, run this subscription's own sign-in (`octet
    /// account add <provider> --terminal`), for one window: the program and
    /// all it started are stopped when it is closed and when the engine
    /// goes, and it is never taken up by another engine.
    #[arg(long)]
    sign_in: Option<String>,
    #[arg(long)]
    cwd: PathBuf,
    #[arg(long, default_value_t = 80)]
    cols: u16,
    #[arg(long, default_value_t = 24)]
    rows: u16,
}

/// The shell a terminal runs: (program, arguments, the name it is shown by).
/// `OCTET_TERMINAL_SHELL` names another program.
fn shell() -> (PathBuf, Vec<&'static str>, String) {
    let named = |path: &PathBuf| {
        path.file_stem().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| "shell".into())
    };
    if let Some(program) = std::env::var_os("OCTET_TERMINAL_SHELL").filter(|shell| !shell.is_empty()) {
        let program = PathBuf::from(program);
        let name = named(&program);
        return (program, Vec::new(), name);
    }
    if cfg!(windows) {
        return ("powershell.exe".into(), vec!["-NoLogo"], "PowerShell".into());
    }
    let program = std::env::var_os("SHELL")
        .filter(|shell| !shell.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| "/bin/sh".into());
    let name = named(&program);
    (program, Vec::new(), name)
}

/// The last stretch of what the shell printed.
#[derive(Default)]
struct Kept {
    bytes: VecDeque<u8>,
}

impl Kept {
    fn push(&mut self, bytes: &[u8]) {
        self.bytes.extend(bytes);
        let over = self.bytes.len().saturating_sub(KEEP_BYTES);
        self.bytes.drain(..over);
    }

    fn all(&self) -> Vec<u8> {
        self.bytes.iter().copied().collect()
    }
}

/// `bytes` without the first `needle` in it, when it is there.
fn without(bytes: &[u8], needle: &[u8]) -> Option<Vec<u8>> {
    let at = bytes.windows(needle.len()).position(|window| window == needle)?;
    let mut rest = bytes[..at].to_vec();
    rest.extend_from_slice(&bytes[at + needle.len()..]);
    Some(rest)
}

struct Link {
    reader: FrameReader,
    writer: FrameWriter,
}

async fn connect(addr: &str, info: &TerminalInfo) -> std::io::Result<Link> {
    let mut conn = ipc::connect(addr).await?;
    conn.writer
        .write(&Hello {
            role: Role::Terminal,
            version: octet_core::version().to_string(),
            protocol: octet_core::PROTOCOL,
            thread: Some(info.thread.clone()),
            terminal: Some(info.clone()),
            background: false,
        })
        .await?;
    let welcome = tokio::time::timeout(Duration::from_secs(5), conn.reader.read::<Welcome>()).await;
    match welcome {
        Ok(Ok(Some(Ok(_)))) => Ok(Link { reader: conn.reader, writer: conn.writer }),
        _ => Err(std::io::Error::other("the engine did not answer")),
    }
}

/// Hold one terminal open until its shell ends or it is told to close.
pub async fn host(paths: &Paths, args: HostArgs) -> Result<()> {
    // A sign-in terminal runs this one command line, for a subscription.
    let sign_in = match args.sign_in.as_deref() {
        Some(provider) => Some(
            octet_backend::provider::resolve_provider(provider)
                .ok_or_else(|| anyhow!("Octet does not know a subscription called `{provider}`."))?,
        ),
        None => None,
    };
    // What is run in a thread's terminal is the thread's: its servers are
    // listed by it, also once the shell that started them has ended.
    let mut mark = match sign_in {
        Some(_) => None,
        None => octet_engine::programs::mark(paths, &args.thread, &format!("terminal-{}", args.id))
            .map_err(|err| eprintln!("could not mark this terminal's programs: {err:#}"))
            .ok(),
    };
    let size = |cols: u16, rows: u16| PtySize { rows, cols, pixel_width: 0, pixel_height: 0 };
    let pty = native_pty_system()
        .openpty(size(args.cols, args.rows))
        .map_err(|err| anyhow!("cannot open a terminal: {err}"))?;
    let (program, shell_args, shell_name) = match sign_in {
        Some(spec) => (
            std::env::current_exe().context("cannot find the octet program")?,
            vec!["account", "add", spec.id, "--terminal"],
            format!("{} sign-in", spec.name),
        ),
        None => shell(),
    };
    let mut command = CommandBuilder::new(&program);
    command.args(shell_args);
    command.cwd(&args.cwd);
    // The shell is the user's own: what another AI's program left in the
    // environment Octet was started from, and the keys Octet was given, are
    // not for whatever is run in it.
    for name in octet_backend::process::leaked_vars() {
        command.env_remove(name);
    }
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().to_uppercase().starts_with("OCTET_API_KEY_") {
            command.env_remove(name);
        }
    }
    if cfg!(unix) {
        command.env("TERM", "xterm-256color");
    }
    let mut child = pty
        .slave
        .spawn_command(command)
        .map_err(|err| anyhow!("cannot start {}: {err}", program.display()))?;
    // The shell leads a session of its own (Linux): what runs in it stays there.
    if let (Some(mark), Some(pid)) = (mark.as_mut(), child.process_id()) {
        mark.add_session(pid);
    }
    drop(pty.slave);
    let mut killer = child.clone_killer();
    // A sign-in program is stopped with everything it started (the
    // vendor's program, its helpers), not only itself.
    let tree = sign_in.and(child.process_id());
    let mut reader = pty.master.try_clone_reader().map_err(|err| anyhow!("{err}"))?;
    let mut writer = pty.master.take_writer().map_err(|err| anyhow!("{err}"))?;
    let master = pty.master;

    // The pseudo-terminal is read and written with calls that wait, each
    // in a thread of its own.
    let (printed_tx, mut printed) = mpsc::unbounded_channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut buffer = [0u8; 8192];
        while let Ok(read) = reader.read(&mut buffer) {
            if read == 0 || printed_tx.send(buffer[..read].to_vec()).is_err() {
                break;
            }
        }
    });
    let (typed_tx, typed) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        for bytes in typed {
            if writer.write_all(&bytes).and_then(|()| writer.flush()).is_err() {
                break;
            }
        }
    });
    let (ended_tx, mut ended) = mpsc::unbounded_channel::<Option<i32>>();
    std::thread::spawn(move || {
        let code = child.wait().ok().map(|status| status.exit_code() as i32);
        let _ = ended_tx.send(code);
    });

    let info = TerminalInfo {
        id: args.id,
        thread: args.thread,
        cwd: args.cwd,
        shell: shell_name,
        cols: args.cols,
        rows: args.rows,
        started_at: chrono::Utc::now(),
    };
    let addr = paths.socket();
    let mut kept = Kept::default();
    let mut link: Option<Link> = None;
    // Windows' own question to a new terminal is answered here, once: no
    // window may be looking yet, and the shell does not start without it.
    let mut answer_query = cfg!(windows);
    let mut retry = Duration::ZERO;
    let orphan_limit = match sign_in {
        // Only the engine that started it may take it, and only now.
        Some(_) => SIGN_IN_START,
        None => Duration::from_secs(
            std::env::var("OCTET_TERMINAL_ORPHAN_SECS")
                .ok()
                .and_then(|secs| secs.parse().ok())
                .unwrap_or(ORPHAN_SECS)
                .max(1),
        ),
    };
    let mut alone_since = tokio::time::Instant::now();
    let mut had_link = false;

    let code = loop {
        if link.is_none() {
            // A sign-in terminal is the window's that asked for it: once its
            // engine has gone, nobody will see it again.
            if alone_since.elapsed() > orphan_limit || (sign_in.is_some() && had_link) {
                // Nobody will come for this terminal any more.
                stop(tree, &mut *killer).await;
                return Ok(());
            }
            // (While there is no engine, what is printed is only kept.)
            let wait = tokio::time::sleep(retry);
            tokio::pin!(wait);
            let connected = loop {
                tokio::select! {
                    _ = &mut wait => break connect(&addr, &info).await.ok(),
                    Some(bytes) = printed.recv() => {
                        take(bytes, &mut kept, &mut answer_query, &typed_tx);
                    }
                    Some(code) = ended.recv() => return finish(None, &mut printed, &mut kept, code).await,
                }
            };
            retry = RETRY;
            if let Some(mut fresh) = connected {
                // What this engine has not seen.
                if fresh.writer.write(&TerminalMessage::Replay { data: encode(&kept.all()) }).await.is_ok() {
                    link = Some(fresh);
                    had_link = true;
                }
            }
            continue;
        }
        let Some(Link { reader, writer }) = link.as_mut() else { continue };
        tokio::select! {
            Some(first) = printed.recv() => {
                // Take what is already waiting in one go.
                let mut bytes = first;
                while bytes.len() < BATCH_BYTES {
                    match printed.try_recv() {
                        Ok(more) => bytes.extend(more),
                        Err(_) => break,
                    }
                }
                let shown = take(bytes, &mut kept, &mut answer_query, &typed_tx);
                if !shown.is_empty() && writer.write(&TerminalMessage::Output { data: encode(&shown) }).await.is_err() {
                    link = None;
                }
            }
            Some(code) = ended.recv() => break code,
            incoming = reader.read::<TerminalCommand>() => match incoming {
                Ok(Some(Ok(TerminalCommand::Input { text }))) => {
                    let _ = typed_tx.send(text.into_bytes());
                }
                Ok(Some(Ok(TerminalCommand::Resize { cols, rows }))) => {
                    let _ = master.resize(size(cols, rows));
                }
                Ok(Some(Ok(TerminalCommand::Close {}))) => {
                    // The shell ends, which is noticed above.
                    stop(tree, &mut *killer).await;
                }
                // Something a newer engine says that this build does not know.
                Ok(Some(Err(_))) => {}
                Ok(None) | Err(_) => link = None,
            },
        }
        if link.is_none() {
            alone_since = tokio::time::Instant::now();
        }
    };
    finish(link, &mut printed, &mut kept, code).await
}

/// Stop what runs in the terminal: with everything it started when `tree`
/// names it (a sign-in program), else the shell itself.
async fn stop(tree: Option<u32>, killer: &mut (dyn portable_pty::ChildKiller + Send + Sync)) {
    if let Some(pid) = tree {
        let _ = tokio::task::spawn_blocking(move || octet_backend::process::kill_tree_now(pid)).await;
    }
    let _ = killer.kill();
}

/// Take in what the shell printed: answer Windows' first question, keep the
/// rest. Returns what is to be shown.
fn take(
    bytes: Vec<u8>,
    kept: &mut Kept,
    answer_query: &mut bool,
    typed: &std::sync::mpsc::Sender<Vec<u8>>,
) -> Vec<u8> {
    let bytes = match answer_query.then(|| without(&bytes, CURSOR_QUERY)).flatten() {
        Some(rest) => {
            *answer_query = false;
            let _ = typed.send(CURSOR_ANSWER.to_vec());
            rest
        }
        None => bytes,
    };
    kept.push(&bytes);
    bytes
}

/// The shell has ended: pass on the last of what it printed, say that it
/// ended, and leave.
async fn finish(
    link: Option<Link>,
    printed: &mut mpsc::UnboundedReceiver<Vec<u8>>,
    kept: &mut Kept,
    code: Option<i32>,
) -> Result<()> {
    // Its last words may still be on their way through the pseudo-terminal.
    tokio::time::sleep(Duration::from_millis(150)).await;
    let mut last = Vec::new();
    while let Ok(bytes) = printed.try_recv() {
        last.extend(bytes);
    }
    kept.push(&last);
    if let Some(mut link) = link {
        if !last.is_empty() {
            let _ = link.writer.write(&TerminalMessage::Output { data: encode(&last) }).await;
        }
        link.writer.write(&TerminalMessage::Exited { code }).await.context("the engine has gone")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_stretch_of_what_was_printed_is_kept() {
        let mut kept = Kept::default();
        kept.push(b"hello ");
        kept.push(b"world");
        assert_eq!(kept.all(), b"hello world");
        kept.push(&vec![b'x'; KEEP_BYTES]);
        kept.push(b"the end");
        let all = kept.all();
        assert_eq!(all.len(), KEEP_BYTES);
        assert!(all.ends_with(b"xxthe end") && all.starts_with(b"xx"));
    }

    #[test]
    fn windows_first_question_is_answered_once_and_not_shown() {
        let (typed_tx, typed) = std::sync::mpsc::channel();
        let mut kept = Kept::default();
        let mut pending = true;
        let shown = take(b"\x1b[?25l\x1b[6nPS C:\\> ".to_vec(), &mut kept, &mut pending, &typed_tx);
        assert_eq!(shown, b"\x1b[?25lPS C:\\> ");
        assert_eq!(typed.try_recv().unwrap(), CURSOR_ANSWER);
        assert!(!pending);
        // A later one is the window's to answer.
        let shown = take(b"again \x1b[6n".to_vec(), &mut kept, &mut pending, &typed_tx);
        assert_eq!(shown, b"again \x1b[6n");
        assert!(typed.try_recv().is_err());
        assert_eq!(kept.all(), b"\x1b[?25lPS C:\\> again \x1b[6n");
    }

    #[test]
    fn a_terminal_is_found_by_its_id_or_the_short_form_of_it() {
        let terminal = |id: &str| TerminalInfo {
            id: id.into(),
            thread: "t".into(),
            cwd: "/work".into(),
            shell: "sh".into(),
            cols: 80,
            rows: 24,
            started_at: chrono::Utc::now(),
        };
        let open = [terminal("0195aaaa-1111"), terminal("0195aabb-2222")];
        assert_eq!(find(&open, "1111").unwrap().id, "0195aaaa-1111");
        assert_eq!(find(&open, short_id("0195aabb-2222")).unwrap().id, "0195aabb-2222");
        assert_eq!(find(&open, "0195aabb-2222").unwrap().id, "0195aabb-2222");
        assert!(find(&open, "0195").unwrap_err().to_string().contains("More than one"));
        assert!(find(&open, "22").is_err(), "too short to go by");
        assert!(find(&open, "ffff").unwrap_err().to_string().contains("octet terminals"));
        assert!(find(&open, "").is_err());
    }

    #[test]
    fn what_is_printed_survives_the_trip_as_text() {
        // Half a character at the end of a piece is still bytes.
        let bytes = [b'a', 0xc3];
        assert_eq!(decode(&encode(&bytes)), bytes);
        assert_eq!(decode("not base64 !"), Vec::<u8>::new());
    }
}
