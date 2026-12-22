//! Where a command's engine is: on this computer, or, with the general
//! option `--on <machine>`, on another of the user's computers, reached
//! through Octet Connect.
//!
//! This is the one place through which the commands reach an engine
//! ([`connect`]). With `--on` the same typed client talks to the other
//! computer's engine over a channel (`octet_engine::Client::over`), and:
//!
//! - a command that also does something on the computer it runs on is
//!   refused before anything happens (`main.rs`: `here_only`, [`refuse`]);
//! - a folder is a path on that computer: it is passed on as typed, never
//!   made absolute or looked up here, and never taken from the folder the
//!   terminal happens to be in ([`folder`]);
//! - nothing is retried: when the connection is lost the command ends with
//!   "The connection to ‹name› was lost." ([`lost`]). (The app keeps a
//!   connection that survives that, `octet_connect::Remote`.)
//! - a machine that is off, or closed to other devices, is read from the
//!   copy of its conversations Connect keeps, where there is one: a command
//!   that only reads threads says so first ([`only_reads`], [`copy`]), any
//!   other is refused with the copy's own sentence.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use octet_connect::files::{self, Joined};
use octet_connect::{Channel, Kind, Machine, Session, SessionOptions, State, You};
use octet_core::paths::Paths;
use octet_engine::{Client, Notifications};
use tokio::sync::mpsc;

/// How long a command waits for Connect to answer.
const ARRIVE: Duration = Duration::from_secs(15);

pub const NOT_JOINED: &str =
    "This computer has not joined a Connect. Join one with: octet connect join <link>   (the \
                              link comes from `octet connect pair` on the computer Connect runs on)";

/// The machine `--on` named, as it was typed. Not set: this computer.
static ON: OnceLock<String> = OnceLock::new();
/// What that machine is called in the Connect, once it has been looked up.
static CALLED: Mutex<Option<String>> = Mutex::new(None);
/// Whether the command only reads threads, so that Connect's copy of a
/// machine that is off can answer it ([`only_reads`]).
static READS: AtomicU8 = AtomicU8::new(NOT_ONLY_READING);
/// What is said while Connect's copy is read instead of the machine, and
/// what the copy says to anything but reading.
static COPY: Mutex<Option<(String, String)>> = Mutex::new(None);

const NOT_ONLY_READING: u8 = 0;
const READS_AND_SAYS: u8 = 1;
const READS_QUIETLY: u8 = 2;

/// Take the option `--on` (once, before any command runs). This computer's
/// own name or id means the same as no option at all.
pub fn choose(paths: &Paths, on: Option<String>) -> Result<()> {
    let Some(wanted) = on.map(|name| name.trim().to_string()) else { return Ok(()) };
    if wanted.is_empty() {
        bail!("Say which computer: --on <name>   (see them with: octet machines)");
    }
    let joined = files::read_joined(paths)?.ok_or_else(|| anyhow!(NOT_JOINED))?;
    if same_name(&joined.name, &wanted) || joined.device == wanted {
        return Ok(());
    }
    let _ = ON.set(wanted);
    Ok(())
}

fn same_name(one: &str, other: &str) -> bool {
    one.to_lowercase() == other.to_lowercase()
}

/// The other computer this command works with: what it is called (as it
/// was typed, until Connect has said how it is written). `None`: this
/// computer.
pub fn machine() -> Option<String> {
    let typed = ON.get()?;
    Some(CALLED.lock().unwrap().clone().unwrap_or_else(|| typed.clone()))
}

/// The sentence for a command that does something on the computer it runs
/// on, when it was asked to work with another one.
pub fn refuse(command: &str, name: &str) -> anyhow::Error {
    anyhow!("`octet {command}` works on the computer itself. Run it on {name}.")
}

/// As [`refuse`], for something inside a command; nothing when this
/// computer's own engine is used.
pub fn here_only(command: &str) -> Result<()> {
    match machine() {
        Some(name) => Err(refuse(command, &name)),
        None => Ok(()),
    }
}

/// The project folder a command works in. Here: the one given, else the
/// folder the terminal is in. With `--on` it is a folder of that computer:
/// passed on as it was typed, and it has to be given.
pub fn folder(cwd: Option<PathBuf>) -> Result<PathBuf> {
    match (cwd, machine()) {
        (Some(dir), _) => Ok(dir),
        (None, None) => Ok(std::env::current_dir()?),
        (None, Some(name)) => bail!("With --on, say which folder on {name}: --cwd <folder there>"),
    }
}

/// For a hint that names a command which has to be run on the computer
/// itself: " on ‹name›" when this command works with another computer,
/// nothing otherwise. ("Add one{} with: octet account add claude")
pub fn there() -> String {
    machine().map(|name| format!(" on {name}")).unwrap_or_default()
}

/// What a command says when the connection to the other computer is gone.
/// `None`: this computer's own engine is used.
pub fn lost() -> Option<String> {
    machine().map(|name| lost_sentence(&name))
}

fn lost_sentence(name: &str) -> String {
    format!("The connection to {name} was lost.")
}

/// Say that this command only reads threads (the thread list, a search,
/// the screen): a machine that is off, or closed to other devices, is then
/// read from Connect's copy of its conversations. `say`: the command
/// prints [`copy`]'s line first, on the error output; the screen shows it
/// itself.
pub fn only_reads(say: bool) {
    READS.store(if say { READS_AND_SAYS } else { READS_QUIETLY }, Ordering::SeqCst);
}

/// The line for a command that reads Connect's copy instead of the
/// machine: "PC is off. This is Connect's copy of its conversations; it
/// can only be read." `None`: the machine itself answers (or this
/// computer's engine does).
pub fn copy() -> Option<String> {
    COPY.lock().unwrap().as_ref().map(|(line, _)| line.clone())
}

/// While Connect's copy is read: its sentence for anything but reading
/// ("PC is off. Connect's copy of its conversations can only be read.").
pub fn copy_refusal() -> Option<String> {
    COPY.lock().unwrap().as_ref().map(|(_, refusal)| refusal.clone())
}

/// What is said while Connect's copy of `name` is read. `closed`: it is on,
/// but lets no other device in.
pub fn reading_copy(name: &str, closed: bool) -> String {
    match closed {
        true => format!(
            "{name} is closed to other devices right now. This is Connect's copy of its conversations; it can \
             only be read."
        ),
        false => format!("{name} is off. This is Connect's copy of its conversations; it can only be read."),
    }
}

/// The copy's own sentence for anything that is not reading (the same the
/// copy answers with).
pub fn only_read(name: &str, closed: bool) -> String {
    match closed {
        true => format!(
            "{name} is closed to other devices right now. Connect's copy of its conversations can only be read."
        ),
        false => format!("{name} is off. Connect's copy of its conversations can only be read."),
    }
}

/// Whether what answers on a channel is Connect's copy of a machine's
/// conversations, not the machine's engine.
pub fn is_copy(welcome: &octet_core::proto::Welcome) -> bool {
    welcome.capabilities.iter().any(|name| name == octet_connect::wire::MIRROR)
}

/// This computer's own connection to its Connect, as a window, once it is
/// up: who the hub says this device is, and the machines there are.
pub struct Arrived {
    pub session: Session,
    pub joined: Joined,
    pub you: You,
    pub machines: Vec<Machine>,
}

/// Connect to the Connect this computer has joined, and wait until that
/// worked. The errors are sentences: not joined, removed, not reachable.
pub async fn arrive(paths: &Paths) -> Result<Arrived> {
    arrive_within(paths, ARRIVE).await
}

/// The bytes of a file in one piece of `AttachmentPut` (its base64 is at
/// most `ATTACHMENT_PUT_PIECE` characters).
const PIECE_BYTES: usize = octet_core::proto::ATTACHMENT_PUT_PIECE / 4 * 3;

/// Send a file of this computer to the other computer's engine (`name`: what
/// that computer is called), in pieces, so that it can be attached to a
/// message of a thread there: where the file is on that computer.
pub async fn send_file(client: &Client, name: &str, file: &std::path::Path) -> Result<PathBuf> {
    use base64::Engine as _;
    let shown = file.file_name().map(|shown| shown.to_string_lossy().into_owned()).unwrap_or_default();
    if !client.can("attachments") {
        bail!("{name} runs an older Octet that cannot take files from another computer. Update Octet there.");
    }
    let size =
        std::fs::metadata(file).map_err(|err| anyhow!("{} cannot be read: {err}", file.display()))?.len();
    if size > octet_core::proto::ATTACHMENT_MOST {
        bail!("{shown} is larger than 25 MB, which is the most that can be sent to another computer.");
    }
    let bytes =
        tokio::fs::read(file).await.map_err(|err| anyhow!("{} cannot be read: {err}", file.display()))?;
    let id: String =
        format!("up{}", octet_core::new_id()).chars().filter(char::is_ascii_alphanumeric).take(42).collect();
    // (An empty file is one empty piece.)
    let pieces: Vec<&[u8]> = match bytes.is_empty() {
        true => vec![&[]],
        false => bytes.chunks(PIECE_BYTES).collect(),
    };
    let count = pieces.len();
    for (index, piece) in pieces.into_iter().enumerate() {
        let last = index + 1 == count;
        let data = base64::engine::general_purpose::STANDARD.encode(piece);
        let there = client.attachment_put(&id, &shown, index as u32, last, data).await?;
        if last {
            return there.ok_or_else(|| anyhow!("{name} did not say where it put {shown}."));
        }
    }
    unreachable!("there is always a last piece")
}

/// What the machines of the Connect this computer joined are called, by
/// their ids: for naming them in a list. Empty when this computer has not
/// joined one, or Connect does not answer within `wait`.
pub async fn names(paths: &Paths, wait: Duration) -> std::collections::HashMap<String, String> {
    match arrive_within(paths, wait).await {
        Ok(arrived) => arrived.machines.into_iter().map(|machine| (machine.id, machine.name)).collect(),
        Err(_) => Default::default(),
    }
}

async fn arrive_within(paths: &Paths, wait: Duration) -> Result<Arrived> {
    let joined = files::read_joined(paths)?.ok_or_else(|| anyhow!(NOT_JOINED))?;
    let key = crate::connect::stored_key(paths, "device")?.ok_or_else(|| {
        anyhow!("This computer's key for Connect is missing. Leave and join again: octet connect leave")
    })?;
    let session = Session::start(SessionOptions::new(&joined, key, Kind::Window))?;
    let mut state = session.state();
    let reached = tokio::time::timeout(
        wait,
        state.wait_for(|state| {
            matches!(state, State::Up { .. } | State::Stopped { .. } | State::Waiting { .. })
        }),
    )
    .await;
    let now = match reached {
        Ok(Ok(state)) => state.clone(),
        _ => session.now(),
    };
    match now {
        State::Up { you, machines, .. } => Ok(Arrived { session, joined, you, machines }),
        State::Stopped { why } => bail!(why),
        State::Down { why, .. } => bail!("Connect cannot be reached right now. {why}"),
        State::Connecting => bail!("Connect cannot be reached right now. It did not answer."),
        State::Waiting { code } => bail!(not_let_in_yet(&code)),
    }
}

/// Said to a computer that waits to be let in, with its code.
fn not_let_in_yet(code: &str) -> String {
    format!(
        "This computer has not been let in to your Connect yet. On a device that is already in, or at the \
         server, check that it shows this code: {code}"
    )
}

/// Find a machine by its name (without regard to case) or its id.
fn find<'a>(machines: &'a [Machine], wanted: &str) -> Result<&'a Machine> {
    let found: Vec<&Machine> =
        machines.iter().filter(|known| known.id == wanted || same_name(&known.name, wanted)).collect();
    match found.as_slice() {
        [one] => Ok(one),
        [] if machines.is_empty() => {
            bail!("No computer is called `{wanted}`: no computer in your Connect runs threads yet.")
        }
        [] => {
            let names: Vec<&str> = machines.iter().map(|known| known.name.as_str()).collect();
            bail!(
                "No computer in your Connect is called `{wanted}`. There {}: {}.",
                is_are(names.len()),
                names.join(", ")
            )
        }
        several => {
            let ids: Vec<&str> = several.iter().map(|known| known.id.as_str()).collect();
            bail!("More than one computer is called `{wanted}`. Use its id instead: {}", ids.join(", "))
        }
    }
}

fn is_are(count: usize) -> &'static str {
    match count {
        1 => "is",
        _ => "are",
    }
}

/// A live connection to another computer's engine (or Connect's read-only copy
/// of it), opened for a single operation without touching process-global state.
pub struct RemoteConn {
    pub client: Client,
    pub notifications: Notifications,
    pub machine_id: String,
    pub machine_name: String,
    /// `Some(closed)` when answered by Connect's read-only mirror copy
    /// (`true` = online but closed, `false` = off).
    pub copy: Option<bool>,
}

/// Connect to another computer in this computer's Connect by name or device ID.
///
/// Returns `Ok(None)` when `wanted` names this computer itself, so callers can
/// seamlessly fall back to the local engine. Does not touch any process-global
/// `--on` state, making it safe for concurrent tool calls.
pub async fn connect_machine(paths: &Paths, wanted: &str, read_only_op: bool) -> Result<Option<RemoteConn>> {
    let wanted = wanted.trim();
    if wanted.is_empty() {
        bail!("Say which computer: pass its name or ID as `machine`.");
    }
    let joined = files::read_joined(paths)?.ok_or_else(|| anyhow!(NOT_JOINED))?;
    if same_name(&joined.name, wanted) || joined.device == wanted {
        return Ok(None);
    }
    let Arrived { session, joined, machines, .. } = arrive(paths).await?;
    let found = find(&machines, wanted)?;
    if found.id == joined.device {
        return Ok(None);
    }
    let name = found.name.clone();
    let id = found.id.clone();
    if !found.online && !found.copy {
        bail!("{name} is not connected right now.");
    }
    if !read_only_op && found.copy && (!found.online || found.closed) {
        bail!(only_read(&name, found.online));
    }
    let channel = session.open(&id).await?;
    let welcome = channel.welcome.clone();
    if welcome.protocol != octet_core::PROTOCOL {
        bail!(octet_accounts::connect::too_far_apart(&name, &welcome.version));
    }
    let copy = if is_copy(&welcome) {
        let closed = found.online;
        if !read_only_op {
            bail!(only_read(&name, closed));
        }
        Some(closed)
    } else {
        None
    };
    let (client, notifications) = over(session, channel, &name);
    Ok(Some(RemoteConn { client, notifications, machine_id: id, machine_name: name, copy }))
}

/// The engine this command talks to: this computer's (started when it is
/// not running), or the one of the computer `--on` named. A machine that is
/// off, or closed to other devices, is read from Connect's copy of its
/// conversations, where there is one, by a command that only reads.
pub async fn connect(paths: &Paths) -> Result<(Client, Notifications)> {
    *COPY.lock().unwrap() = None;
    let Some(wanted) = ON.get() else { return octet_engine::connect(paths).await };
    let Arrived { session, joined, machines, .. } = arrive(paths).await?;
    let found = find(&machines, wanted)?;
    if found.id == joined.device {
        // (This computer under a name `choose` could not know.)
        return octet_engine::connect(paths).await;
    }
    let name = found.name.clone();
    *CALLED.lock().unwrap() = Some(name.clone());
    let reads = READS.load(Ordering::SeqCst);
    if !found.online && !found.copy {
        bail!("{name} is not connected right now.");
    }
    // What the list says to expect; what answers says it for certain.
    if reads == NOT_ONLY_READING && found.copy && (!found.online || found.closed) {
        bail!(only_read(&name, found.online));
    }
    // (Refused with the hub's or that computer's own sentence.)
    let channel = session.open(&found.id).await?;
    let welcome = channel.welcome.clone();
    if welcome.protocol != octet_core::PROTOCOL {
        // (The same sentence the app says for this.)
        bail!(octet_accounts::connect::too_far_apart(&name, &welcome.version));
    }
    if is_copy(&welcome) {
        // (It went off, or was closed, between the list and the opening:
        // a machine that is on and answered by the copy is closed.)
        let closed = found.online;
        if reads == NOT_ONLY_READING {
            bail!(only_read(&name, closed));
        }
        let line = reading_copy(&name, closed);
        if reads == READS_AND_SAYS {
            eprintln!("{line}");
        }
        *COPY.lock().unwrap() = Some((line, only_read(&name, closed)));
    }
    Ok(over(session, channel, &name))
}

/// A typed client whose lines go through `channel` to a machine's engine
/// (or Connect's copy of it), and back. `keep` (the session the channel
/// belongs to) lives for as long as they do.
pub fn over(keep: impl Send + 'static, mut channel: Channel, name: &str) -> (Client, Notifications) {
    let welcome = channel.welcome.clone();
    let (outgoing, mut lines) = mpsc::unbounded_channel::<String>();
    let (arriving, incoming) = mpsc::unbounded_channel::<String>();
    tokio::spawn(async move {
        let _keep = keep;
        loop {
            tokio::select! {
                line = lines.recv() => match line {
                    Some(line) if channel.send_text(&line).is_ok() => {}
                    _ => break,
                },
                frame = channel.next() => match frame {
                    Some(frame) => {
                        if arriving.send(frame).is_err() {
                            break;
                        }
                    }
                    None => break,
                },
            }
        }
    });
    Client::over(welcome, outgoing, incoming, &lost_sentence(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waiting_to_be_let_in_is_one_sentence_with_single_spaces() {
        let said = not_let_in_yet("ABCD-1234");
        assert!(!said.contains("  "), "{said:?}");
        assert_eq!(
            said,
            "This computer has not been let in to your Connect yet. On a device that is already in, or at the \
             server, check that it shows this code: ABCD-1234"
        );
    }

    fn machine(id: &str, name: &str) -> Machine {
        Machine {
            id: id.to_string(),
            name: name.to_string(),
            online: true,
            version: String::new(),
            capabilities: Vec::new(),
            last_seen: None,
            copy: false,
            closed: false,
        }
    }

    #[test]
    fn a_machine_is_found_by_name_or_id_and_the_names_are_listed_otherwise() {
        let machines = [machine("d_1", "Server"), machine("d_2", "PC"), machine("d_3", "pc")];
        assert_eq!(find(&machines, "server").unwrap().id, "d_1");
        assert_eq!(find(&machines, "SERVER").unwrap().id, "d_1");
        assert_eq!(find(&machines, "d_2").unwrap().name, "PC");
        assert_eq!(
            find(&machines, "Laptop").unwrap_err().to_string(),
            "No computer in your Connect is called `Laptop`. There are: Server, PC, pc."
        );
        assert_eq!(
            find(&machines[..1], "Laptop").unwrap_err().to_string(),
            "No computer in your Connect is called `Laptop`. There is: Server."
        );
        let twice = find(&machines, "Pc").unwrap_err().to_string();
        assert!(
            twice.starts_with("More than one computer is called `Pc`") && twice.ends_with("d_2, d_3"),
            "{twice}"
        );
        assert!(find(&[], "Server").unwrap_err().to_string().contains("runs threads yet"));
        assert_eq!(lost_sentence("Server"), "The connection to Server was lost.");
        assert_eq!(
            reading_copy("PC", false),
            "PC is off. This is Connect's copy of its conversations; it can only be read."
        );
        assert_eq!(
            reading_copy("PC", true),
            "PC is closed to other devices right now. This is Connect's copy of its conversations; it can \
             only be read."
        );
        assert_eq!(
            only_read("PC", false),
            "PC is off. Connect's copy of its conversations can only be read."
        );
        assert_eq!(
            only_read("PC", true),
            "PC is closed to other devices right now. Connect's copy of its conversations can only be read."
        );
        assert_eq!(
            refuse("account add", "Server").to_string(),
            "`octet account add` works on the computer itself. Run it on Server."
        );
    }
}
