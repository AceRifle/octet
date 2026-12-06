//! The link's side of the mirror: it follows this computer's threads and
//! sends their summaries and stored events to the hub, which keeps a copy
//! (`mirror.rs`).
//!
//! It reads the threads' own files (`threads/<id>/events.jsonl`) and never
//! subscribes to a thread: subscribing marks a thread as read. From its
//! engine connection the link hands over the list of all threads once and
//! every changed summary after that ([`Heard`]). A thread that is deleted
//! is followed no more and the list is sent again: the hub drops the copy
//! of every thread a list leaves out.
//!
//! After every connect to a hub that says it mirrors: all threads are
//! listed (`mirror_threads`), the hub says the last number it holds of
//! each, and each thread's events after that number follow in batches, the
//! next batch of a thread only once the one before was acknowledged, and
//! only a handful of threads at a time. While connected, a changed summary
//! is sent and that thread's file looked at; the files of threads that are
//! working are looked at every second, and every thread's file now and
//! then.
//!
//! Only whole lines are read (the runner may be in the middle of one), and
//! only lines that are stored events: a JSON object with the next number.
//! How far each thread was read is remembered here, in memory: the place in
//! the file and the number.
//!
//! The machine is always right. When the hub holds a number this
//! computer's file does not reach, or what it holds cannot be continued,
//! the hub is told to drop its copy of that thread (`mirror_reset`) and
//! gets it whole.
//!
//! Nothing here may slow or break the channels: files are read off the
//! runtime's own threads, a batch goes out only while the connection is
//! not behind, and whatever goes wrong is written to the log (thread ids
//! and counts, never a word of a conversation) and tried again in a while,
//! and after the next connect.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

use octet_core::paths::Paths;
use octet_core::proto::ThreadSnapshot;
use serde_json::value::RawValue;
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::client::{MirrorLine, MirrorSaid};
use crate::mirror::number_of;
use crate::wire::{self, MirrorThread, Up};

/// What the link's engine connection hands over.
pub(crate) enum Heard {
    /// Every thread there is, archived ones and sub-agents' included.
    Threads(Vec<ThreadSnapshot>),
    /// A thread is new or its summary changed.
    Thread(Box<ThreadSnapshot>),
    /// A thread was deleted (`Notification::ThreadDeleted`).
    Deleted(String),
}

/// The times and sizes of following.
#[derive(Clone, Debug)]
pub(crate) struct Pace {
    /// How often there is a turn: batches that had to wait go out then.
    pub turn: Duration,
    /// How often the file of a thread that is working is looked at.
    pub working: Duration,
    /// How long after a thread stopped its file is looked at once more.
    pub once_more: Duration,
    /// How often every thread's file is looked at, whatever its state.
    pub everything: Duration,
    /// How long a thread that could not be copied is left alone before it
    /// is tried again.
    pub again: Duration,
    /// How many threads have a batch under way at once.
    pub at_once: usize,
    /// A batch goes out only while no more than this is queued on the
    /// connection (which is closed when it falls `Transport::behind` behind).
    pub room: usize,
    /// The most events and the most text in one batch.
    pub events: usize,
    pub bytes: usize,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            turn: Duration::from_millis(200),
            working: Duration::from_secs(1),
            once_more: Duration::from_millis(1500),
            everything: Duration::from_secs(15),
            again: Duration::from_secs(10 * 60),
            at_once: 4,
            room: 8 * 1024 * 1024,
            events: wire::MIRROR_EVENTS,
            bytes: wire::MIRROR_BYTES,
        }
    }
}

/// The longest line that is sent. (A message to the hub can be 64 MiB.)
const LONGEST: u64 = 48 * 1024 * 1024;

fn log(line: std::fmt::Arguments<'_>) {
    crate::log_line("link", line);
}

/// A place in a thread's file: right behind the event with this number.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Mark {
    pos: u64,
    seq: u64,
}

struct Thread {
    /// The summary as it was last sent (or will be, with the list).
    snapshot: String,
    working: bool,
    /// Up to where its events were sent.
    sent: Mark,
    /// Up to where the hub said it stored them.
    stored: Mark,
    /// The batch that is under way ends here.
    under_way: Option<Mark>,
    /// The hub said what it holds of this thread on this connection.
    known: bool,
    /// Its file is to be looked at.
    look: bool,
    once_more: Option<Instant>,
    /// How often the hub did not take a batch on this connection.
    refused: u8,
    /// Not sent for now: until it is tried again, or the next connect.
    stuck: bool,
}

impl Thread {
    fn new(snapshot: String, working: bool) -> Thread {
        Thread {
            snapshot,
            working,
            sent: Mark::default(),
            stored: Mark::default(),
            under_way: None,
            known: false,
            look: true,
            once_more: None,
            refused: 0,
            stuck: false,
        }
    }
}

struct Follow {
    paths: Paths,
    pace: Pace,
    threads: HashMap<String, Thread>,
    /// The engine's list has arrived.
    listed: bool,
    /// The connection to a hub that mirrors, while there is one.
    line: Option<MirrorLine>,
    /// The list was sent on this connection.
    announced: bool,
    under_way: usize,
    /// Since the last connect not everything has been at the hub yet.
    catching_up: bool,
    /// Threads were deleted: the list is sent again at the next turn, and
    /// the hub drops what is no longer listed.
    relist: bool,
}

/// Follow this computer's threads for as long as the link lives.
pub(crate) async fn run(
    paths: Paths,
    mut engine: mpsc::UnboundedReceiver<Heard>,
    mut hub: mpsc::UnboundedReceiver<MirrorSaid>,
    pace: Pace,
) {
    let mut turn = tokio::time::interval(pace.turn);
    turn.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut follow = Follow {
        paths,
        pace,
        threads: HashMap::new(),
        listed: false,
        line: None,
        announced: false,
        under_way: 0,
        catching_up: false,
        relist: false,
    };
    let (mut working, mut everything, mut again) = (Instant::now(), Instant::now(), Instant::now());
    loop {
        tokio::select! {
            heard = engine.recv() => match heard {
                Some(Heard::Threads(list)) => follow.list(list),
                Some(Heard::Thread(snapshot)) => follow.changed(&snapshot),
                Some(Heard::Deleted(thread)) => follow.deleted(&thread),
                None => break,
            },
            said = hub.recv() => match said {
                Some(MirrorSaid::Connected { capabilities, line }) => follow.connected(&capabilities, line),
                Some(MirrorSaid::Have(threads)) => follow.have(threads).await,
                Some(MirrorSaid::Ack { thread, seq }) => follow.ack(&thread, seq).await,
                Some(MirrorSaid::Lost) => follow.lost(),
                None => break,
            },
            _ = turn.tick() => {
                if std::mem::take(&mut follow.relist) && follow.announced {
                    // (Several deleted at once are listed once.)
                    follow.announce();
                }
                let now = Instant::now();
                let all = now.duration_since(everything) >= follow.pace.everything;
                let busy = now.duration_since(working) >= follow.pace.working;
                if all {
                    everything = now;
                }
                if busy {
                    working = now;
                }
                if now.duration_since(again) >= follow.pace.again {
                    again = now;
                    // What could not be copied is tried once more (and
                    // not from the start again when it was the hub that
                    // would not take it).
                    for thread in follow.threads.values_mut().filter(|thread| thread.stuck) {
                        thread.stuck = false;
                        thread.refused = thread.refused.min(2);
                        thread.look = true;
                    }
                }
                for thread in follow.threads.values_mut() {
                    let again = thread.once_more.is_some_and(|at| at <= now);
                    if again {
                        thread.once_more = None;
                    }
                    if all || again || (busy && thread.working) {
                        thread.look = true;
                    }
                }
            }
        }
        follow.send().await;
    }
}

fn summary(snapshot: &ThreadSnapshot) -> Option<String> {
    serde_json::to_string(snapshot).ok()
}

fn raw(text: String) -> Option<Box<RawValue>> {
    RawValue::from_string(text).ok()
}

impl Follow {
    fn file(&self, thread: &str) -> PathBuf {
        self.paths.events_file(thread)
    }

    /// The engine's whole list: these are the threads, and no others.
    fn list(&mut self, list: Vec<ThreadSnapshot>) {
        let mut before = std::mem::take(&mut self.threads);
        for snapshot in &list {
            let Some(text) = summary(snapshot) else { continue };
            let working = snapshot.meta.status.is_busy();
            let thread = match before.remove(&snapshot.meta.id) {
                Some(mut thread) => {
                    thread.snapshot = text;
                    thread.working = working;
                    thread
                }
                None => Thread::new(text, working),
            };
            self.threads.insert(snapshot.meta.id.clone(), thread);
        }
        self.listed = true;
        if self.line.is_some() {
            self.announce();
        }
    }

    /// One thread is new or its summary changed.
    fn changed(&mut self, snapshot: &ThreadSnapshot) {
        let Some(text) = summary(snapshot) else { return };
        let id = snapshot.meta.id.as_str();
        let working = snapshot.meta.status.is_busy();
        let announced = self.announced;
        let (new, tell) = match self.threads.get_mut(id) {
            Some(thread) => {
                let tell = thread.snapshot != text;
                if thread.working && !working {
                    thread.once_more = Some(Instant::now() + self.pace.once_more);
                }
                thread.snapshot = text.clone();
                thread.working = working;
                thread.look = true;
                (false, tell)
            }
            None => {
                let mut thread = Thread::new(text.clone(), working);
                // The hub cannot hold anything of a thread that is new.
                thread.known = announced;
                self.threads.insert(id.to_string(), thread);
                (true, true)
            }
        };
        if !announced || !tell || !wire::plain_id(id) {
            return;
        }
        let Some(snapshot) = raw(text) else { return };
        if let Some(line) = &self.line {
            line.send(&Up::MirrorThread { id: id.to_string(), snapshot });
        }
        if new {
            self.catching_up = true;
        }
    }

    /// A thread was deleted: it is followed no more, and the hub is told by
    /// the list it gets next (sent at the next turn; a hub drops the copy of
    /// every thread a list leaves out, so no new message is needed).
    fn deleted(&mut self, id: &str) {
        let Some(thread) = self.threads.remove(id) else { return };
        if thread.under_way.is_some() {
            self.under_way = self.under_way.saturating_sub(1);
        }
        self.relist = true;
    }

    fn connected(&mut self, capabilities: &[String], line: MirrorLine) {
        self.lost();
        if !capabilities.iter().any(|capability| capability == wire::MIRROR) {
            log(format_args!("mirror: this Connect keeps no copies of conversations; none are sent"));
            return;
        }
        self.line = Some(line);
        if self.listed {
            self.announce();
        }
    }

    fn lost(&mut self) {
        self.line = None;
        self.announced = false;
        self.under_way = 0;
        for thread in self.threads.values_mut() {
            thread.under_way = None;
            thread.known = false;
        }
    }

    /// Say which threads there are. The hub answers what it holds of each.
    fn announce(&mut self) {
        let Some(line) = &self.line else { return };
        self.relist = false;
        let mut threads = Vec::new();
        for (id, thread) in &mut self.threads {
            thread.under_way = None;
            thread.known = false;
            thread.refused = 0;
            thread.stuck = false;
            thread.look = true;
            if !wire::plain_id(id) {
                continue;
            }
            if let Some(snapshot) = raw(thread.snapshot.clone()) {
                threads.push(MirrorThread { id: id.clone(), snapshot });
            }
        }
        self.under_way = 0;
        log(format_args!("mirror: {} threads are listed to Connect", threads.len()));
        self.announced = line.send(&Up::MirrorThreads { threads });
        self.catching_up = self.announced;
    }

    /// The hub says what it holds: of every thread after the list, or of
    /// one whose batch it did not take.
    async fn have(&mut self, held: BTreeMap<String, u64>) {
        for (id, number) in held {
            let Some(thread) = self.threads.get_mut(&id) else { continue };
            if thread.under_way.take().is_some() {
                self.under_way = self.under_way.saturating_sub(1);
                thread.refused += 1;
                match thread.refused {
                    1 => self.start_at(&id, number).await,
                    2 => self.whole(&id, number, "Connect could not continue what it holds"),
                    _ => self.stuck(&id, "Connect does not take its events"),
                }
            } else if !thread.known {
                thread.known = true;
                self.start_at(&id, number).await;
            }
        }
    }

    async fn ack(&mut self, id: &str, seq: u64) {
        let Some(thread) = self.threads.get_mut(id) else { return };
        let Some(mark) = thread.under_way.take() else { return };
        self.under_way = self.under_way.saturating_sub(1);
        if mark.seq == seq {
            thread.stored = mark;
            thread.look = true;
        } else {
            // Not what was sent: go by what the hub says it has.
            self.start_at(id, seq).await;
        }
    }

    /// Go on right behind the event numbered `number`, which is the last
    /// one the hub holds. When this computer's file has no such place, the
    /// hub's copy is dropped and sent whole.
    async fn start_at(&mut self, id: &str, number: u64) {
        let Some(thread) = self.threads.get_mut(id) else { return };
        thread.look = true;
        let mark = if number == 0 {
            Some(Mark::default())
        } else if thread.stored.seq == number {
            Some(thread.stored)
        } else if thread.sent.seq == number {
            Some(thread.sent)
        } else {
            let file = self.file(id);
            tokio::task::spawn_blocking(move || place_of(&file, number)).await.ok().flatten()
        };
        match mark {
            Some(mark) => {
                if let Some(thread) = self.threads.get_mut(id) {
                    thread.sent = mark;
                    thread.stored = mark;
                }
            }
            None => self.whole(id, number, "Connect holds more than is here"),
        }
    }

    /// Have the hub drop its copy of this thread, and send it whole.
    fn whole(&mut self, id: &str, held: u64, why: &str) {
        let Some(thread) = self.threads.get_mut(id) else { return };
        thread.sent = Mark::default();
        thread.stored = Mark::default();
        thread.look = true;
        log(format_args!("mirror: thread {id} is sent again from the start ({why}; it held {held} events)"));
        if let Some(line) = &self.line {
            line.send(&Up::MirrorReset { thread: id.to_string() });
        }
    }

    fn stuck(&mut self, id: &str, why: &str) {
        let Some(thread) = self.threads.get_mut(id) else { return };
        // Whatever went out and was not taken is not counted as sent.
        thread.sent = thread.stored;
        if !thread.stuck {
            thread.stuck = true;
            log(format_args!(
                "mirror: thread {id} is not copied for now ({why}, after event {}); it is tried again in a while",
                thread.sent.seq
            ));
        }
    }

    /// Send what there is to send: for each thread whose file is to be
    /// looked at, the next batch, a handful of threads at a time.
    async fn send(&mut self) {
        if !self.announced {
            return;
        }
        let Some(line) = self.line.clone() else { return };
        let waiting: Vec<String> = self
            .threads
            .iter()
            .filter(|(id, thread)| {
                thread.known
                    && thread.look
                    && !thread.stuck
                    && thread.under_way.is_none()
                    && wire::plain_id(id)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in waiting {
            if self.under_way >= self.pace.at_once || !line.is_open() {
                break;
            }
            // The connection is the channels' first.
            let behind = line.behind();
            if behind > self.pace.room {
                break;
            }
            let Some(from) = self.threads.get(&id).map(|thread| thread.sent) else { continue };
            let (file, events, bytes) = (self.file(&id), self.pace.events, self.pace.bytes);
            let read = tokio::task::spawn_blocking(move || read_batch(&file, from, events, bytes)).await;
            let batch = match read {
                Ok(Ok(batch)) => batch,
                Ok(Err(err)) => {
                    self.stuck(&id, &format!("its file cannot be read: {}", err.kind()));
                    continue;
                }
                Err(_) => continue,
            };
            if batch.shrunk {
                self.whole(&id, from.seq, "its file here is shorter than it was");
                continue;
            }
            let Some(thread) = self.threads.get_mut(&id) else { continue };
            if batch.events.is_empty() {
                thread.look = false;
                // (What was passed over was not an event; it is not read again.)
                if thread.sent.seq == batch.end.seq {
                    thread.sent.pos = batch.end.pos;
                }
                if let Some(odd) = batch.odd {
                    self.stuck(&id, &odd);
                }
                continue;
            }
            // More than fits beside what is queued waits for the queue to
            // empty (one very long event travels alone).
            if behind > 0 && behind + batch.bytes > self.pace.room {
                break;
            }
            let message = Up::MirrorEvents { thread: id.clone(), after: from.seq, events: batch.events };
            if !line.send(&message) {
                break;
            }
            thread.sent = batch.end;
            thread.under_way = Some(batch.end);
            self.under_way += 1;
        }
        if self.catching_up && self.under_way == 0 {
            let open = |thread: &Thread| thread.known && !thread.stuck && thread.look;
            if self.threads.values().all(|thread| !open(thread)) && self.threads.values().any(|t| t.known) {
                self.catching_up = false;
                let stuck = self.threads.values().filter(|thread| thread.stuck).count();
                log(format_args!(
                    "mirror: Connect's copy is up to date ({} threads, {stuck} not copied)",
                    self.threads.len()
                ));
            }
        }
    }
}

// ───────────────────────── reading a thread's file ─────────────────────────

/// What comes next in a thread's file.
enum Next {
    /// The stored event with the next number.
    Event,
    /// A whole line that is no stored event (torn, or without a number).
    Other,
    /// Nothing more for now: the end, or a line that is still being written.
    End,
    /// Something that cannot be sent; what, for the log (numbers only).
    Odd(String),
}

/// A thread's file, read line by line from a place in it.
struct Lines {
    reader: BufReader<File>,
    at: Mark,
    line: Vec<u8>,
}

impl Lines {
    /// `None`: there is no file (yet).
    fn open(file: &Path, from: Mark) -> std::io::Result<Option<Lines>> {
        let mut file = match File::open(file) {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err),
        };
        file.seek(SeekFrom::Start(from.pos))?;
        Ok(Some(Lines { reader: BufReader::with_capacity(256 * 1024, file), at: from, line: Vec::new() }))
    }

    /// Read the next line and say what it is. [`Lines::text`] is its text
    /// until the next call; [`Lines::pass`] goes past it.
    fn next(&mut self) -> std::io::Result<Next> {
        self.line.clear();
        let read = (&mut self.reader).take(LONGEST + 1).read_until(b'\n', &mut self.line)?;
        if read == 0 {
            return Ok(Next::End);
        }
        if self.line.last() != Some(&b'\n') {
            return Ok(match read as u64 > LONGEST {
                true => Next::Odd(format!("event {} is too long to be sent", self.at.seq + 1)),
                false => Next::End,
            });
        }
        Ok(match self.text().and_then(number_of) {
            None => Next::Other,
            Some(number) if number == self.at.seq + 1 => Next::Event,
            Some(number) => Next::Odd(format!("an event numbered {number} follows event {}", self.at.seq)),
        })
    }

    fn text(&self) -> Option<&str> {
        std::str::from_utf8(&self.line).ok().map(str::trim)
    }

    /// Go past the line that was just read; `event`: it was the next event.
    fn pass(&mut self, event: bool) {
        self.at.pos += self.line.len() as u64;
        if event {
            self.at.seq += 1;
        }
    }
}

struct Batch {
    events: Vec<Box<RawValue>>,
    /// The text of the events together.
    bytes: usize,
    /// Where reading stopped.
    end: Mark,
    /// Why the thread cannot be sent beyond `end`, when it cannot.
    odd: Option<String>,
    /// The file is shorter than the place reading was to start from.
    shrunk: bool,
}

/// The next stored events of a thread after `from`: `most` events or
/// `most_bytes` of text, whichever comes first; one event that is longer
/// comes alone.
fn read_batch(file: &Path, from: Mark, most: usize, most_bytes: usize) -> std::io::Result<Batch> {
    let mut batch = Batch { events: Vec::new(), bytes: 0, end: from, odd: None, shrunk: false };
    let size = match std::fs::metadata(file) {
        Ok(found) => found.len(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => 0,
        Err(err) => return Err(err),
    };
    if size < from.pos {
        batch.shrunk = true;
        return Ok(batch);
    }
    if size == from.pos {
        return Ok(batch);
    }
    let Some(mut lines) = Lines::open(file, from)? else { return Ok(batch) };
    loop {
        match lines.next()? {
            Next::End => break,
            Next::Other => lines.pass(false),
            Next::Odd(what) => {
                batch.odd = Some(what);
                break;
            }
            Next::Event => {
                let Some(text) = lines.text() else { break };
                let full = batch.events.len() >= most || batch.bytes + text.len() > most_bytes;
                if full && !batch.events.is_empty() {
                    break;
                }
                let Some(event) = raw(text.to_string()) else { break };
                batch.bytes += text.len();
                batch.events.push(event);
                lines.pass(true);
            }
        }
        batch.end = lines.at;
    }
    Ok(batch)
}

/// The place right behind the event numbered `number`, when this file has
/// the events 1 to `number`.
fn place_of(file: &Path, number: u64) -> Option<Mark> {
    // Mostly the hub holds all there is: then the file's last line says so.
    if let Some(end) = end_of(file) {
        if end.seq == number {
            return Some(end);
        }
        if end.seq < number {
            return None;
        }
    }
    let mut lines = Lines::open(file, Mark::default()).ok()??;
    while lines.at.seq < number {
        match lines.next().ok()? {
            Next::Event => lines.pass(true),
            Next::Other => lines.pass(false),
            Next::End | Next::Odd(_) => return None,
        }
    }
    Some(lines.at)
}

/// The place behind the last whole line, when that line is a stored event
/// (found in the last stretch of the file, without reading all of it).
fn end_of(file: &Path) -> Option<Mark> {
    const STRETCH: u64 = 256 * 1024;
    let mut file = File::open(file).ok()?;
    let size = file.metadata().ok()?.len();
    let start = size.saturating_sub(STRETCH);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut tail = Vec::new();
    file.take(STRETCH).read_to_end(&mut tail).ok()?;
    let whole = tail.iter().rposition(|byte| *byte == b'\n')? + 1;
    let begins = tail[..whole - 1].iter().rposition(|byte| *byte == b'\n').map(|at| at + 1);
    // (A last line longer than the stretch is found by reading from the start.)
    let begins = match begins {
        Some(begins) => begins,
        None if start == 0 => 0,
        None => return None,
    };
    let seq = number_of(std::str::from_utf8(&tail[begins..whole]).ok()?.trim())?;
    Some(Mark { pos: start + whole as u64, seq })
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn scratch() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("octet-follow-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("events.jsonl")
    }

    fn add(file: &Path, text: &str) {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(file)
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    }

    fn numbers(batch: &Batch) -> Vec<u64> {
        batch.events.iter().map(|event| number_of(event.get()).unwrap()).collect()
    }

    #[test]
    fn only_whole_lines_that_are_stored_events_are_read() {
        let file = scratch();
        let start = Mark::default();
        // No file yet: nothing, and nothing wrong.
        let batch = read_batch(&file, start, 256, 1 << 20).unwrap();
        assert!(batch.events.is_empty() && batch.odd.is_none() && !batch.shrunk);
        assert_eq!(place_of(&file, 0), None, "(nothing is asked of a file for 0)");

        add(&file, "{\"seq\":1,\"ts\":\"t\",\"kind\":{\"type\":\"info\",\"text\":\"é\"}}\n");
        // A fragment (no number), a torn line and an empty one are passed over.
        add(&file, "{\"ts\":\"t\",\"kind\":{\"type\":\"assistant_delta\",\"text\":\"x\"}}\n");
        add(&file, "{\"seq\":2,\"ts\"\n\n");
        add(&file, "{\"seq\":2,\"ts\":\"t\"}\n");
        // The runner is in the middle of this one.
        add(&file, "{\"seq\":3,\"ts\":");
        let batch = read_batch(&file, start, 256, 1 << 20).unwrap();
        assert_eq!(numbers(&batch), [1, 2]);
        assert_eq!(
            batch.events[0].get(),
            "{\"seq\":1,\"ts\":\"t\",\"kind\":{\"type\":\"info\",\"text\":\"é\"}}"
        );
        assert_eq!(batch.end.seq, 2);
        assert!(batch.odd.is_none());
        let again = read_batch(&file, batch.end, 256, 1 << 20).unwrap();
        assert!(again.events.is_empty());
        assert_eq!(again.end, batch.end, "the unfinished line is not passed");
        // It is finished: now it is read, from where reading stopped.
        add(&file, "\"t\"}\n");
        let more = read_batch(&file, batch.end, 256, 1 << 20).unwrap();
        assert_eq!(numbers(&more), [3]);
        let size = std::fs::metadata(&file).unwrap().len();
        assert_eq!(more.end, Mark { pos: size, seq: 3 });

        // Places: behind any number the file has; none beyond.
        assert_eq!(place_of(&file, 3), Some(more.end));
        assert_eq!(place_of(&file, 2), Some(batch.end));
        let first = place_of(&file, 1).unwrap();
        assert_eq!(numbers(&read_batch(&file, first, 256, 1 << 20).unwrap()), [2, 3]);
        assert_eq!(place_of(&file, 4), None);
        // A file that is shorter than where reading was says so.
        let far = Mark { pos: size + 10, seq: 9 };
        assert!(read_batch(&file, far, 256, 1 << 20).unwrap().shrunk);
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    #[test]
    fn batches_have_a_most_and_numbers_must_follow() {
        let file = scratch();
        let line = |seq: u64, text: &str| format!("{{\"seq\":{seq},\"text\":\"{text}\"}}\n");
        for seq in 1..=10 {
            add(&file, &line(seq, "0123456789"));
        }
        // By count.
        let batch = read_batch(&file, Mark::default(), 4, 1 << 20).unwrap();
        assert_eq!(numbers(&batch), [1, 2, 3, 4]);
        // By size: each line is 29 bytes of text.
        let batch = read_batch(&file, batch.end, 256, 70).unwrap();
        assert_eq!(numbers(&batch), [5, 6]);
        assert_eq!(batch.bytes, 58);
        // One that is longer than a batch comes alone.
        add(&file, &line(11, &"x".repeat(500)));
        add(&file, &line(12, "y"));
        let batch = read_batch(&file, place_of(&file, 10).unwrap(), 256, 70).unwrap();
        assert_eq!(numbers(&batch), [11]);
        let batch = read_batch(&file, batch.end, 256, 70).unwrap();
        assert_eq!(numbers(&batch), [12]);
        // A number that does not follow is not sent, and said (by numbers).
        add(&file, &line(14, "z"));
        let batch = read_batch(&file, batch.end, 256, 70).unwrap();
        assert!(batch.events.is_empty());
        assert_eq!(batch.odd.as_deref(), Some("an event numbered 14 follows event 12"));
        assert_eq!(place_of(&file, 13), None);
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }
}
