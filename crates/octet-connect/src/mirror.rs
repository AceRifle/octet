//! The hub's copy of every machine's conversations (the mirror).
//!
//! Under `connect/mirror/<machine's device id>/<thread id>/`:
//! `events.jsonl`, the stored events as the machine sent them, one per
//! line, only ever added to; and `thread.json`, the thread's summary as the
//! machine last sent it.
//!
//! All file work happens here, on a thread of its own with a queue: the
//! hub's loop hands a message over and goes on. The answers (`mirror_have`,
//! `mirror_ack`) are queued on the machine's connection from here.
//!
//! What is checked is what is stored, and nothing more. A machine's and a
//! thread's id become folder names, so they must be plain
//! ([`wire::plain_id`]). Events are numbered the way a thread's own log
//! numbers them (`octet_core::eventlog`): from 1, each one more than the
//! one before. So the copy of a thread with last number `n` has exactly `n`
//! lines, and a batch is taken only when it starts right after the hub's
//! own last number. What does not fit is not stored, and the machine is
//! told what the hub holds; the machine decides what happens then (it is
//! always right).
//!
//! The last number of a thread is found once after a start, the first time
//! its machine lists it, and remembered. Finding it also counts the lines:
//! a copy that does not add up (a line is missing, the end is torn) is
//! dropped and sent again by the machine.
//!
//! Reading the copy for a window ([`Reader`], used by `copy.rs`) does not
//! go through that queue: it reads the files themselves, so that a long
//! read never holds up the storing. That is safe because `events.jsonl`
//! only ever grows and only whole lines count, and `thread.json` is
//! replaced whole.
//!
//! The log gets thread ids and counts, never a word of a conversation.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};

use octet_core::paths::Paths;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use tokio::sync::{broadcast, oneshot, watch};
use tokio::task::JoinHandle;

use crate::wire::{self, Down, MirrorThread, Outbox};

/// How much the mirror holds, for `octet connect status`.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Size {
    /// Machines with at least one thread here.
    pub machines: usize,
    pub threads: usize,
    /// Bytes of all histories and summaries together.
    pub bytes: u64,
}

/// Something in the mirror changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stored {
    /// A thread's summary is new or was replaced.
    Summary { machine: String, thread: String },
    /// Events were added; `last` is the thread's last number now.
    Events { machine: String, thread: String, last: u64 },
    /// A thread's events were dropped; its machine sends them again.
    Reset { machine: String, thread: String },
    /// A thread is gone from the mirror.
    Dropped { machine: String, thread: String },
    /// Everything of a machine is gone.
    Forgotten { machine: String },
}

/// One thread in the mirror.
#[derive(Clone, Debug, PartialEq)]
pub struct Copy {
    pub id: String,
    /// The thread's summary (the engine's `ThreadSnapshot`), as JSON text.
    pub snapshot: String,
    /// The last number of its events here (0: none).
    pub last: u64,
}

enum Job {
    Threads {
        machine: String,
        threads: Vec<MirrorThread>,
        out: Outbox,
    },
    Thread {
        machine: String,
        id: String,
        snapshot: Box<RawValue>,
    },
    Events {
        machine: String,
        thread: String,
        after: u64,
        events: Vec<Box<RawValue>>,
        out: Outbox,
    },
    Reset {
        machine: String,
        thread: String,
    },
    Forget {
        machine: String,
    },
    /// Drop the copies of every machine that is not one of these.
    Keep {
        machines: Vec<String>,
    },
    List {
        machine: String,
        reply: oneshot::Sender<Vec<Copy>>,
    },
    Read {
        machine: String,
        thread: String,
        from: u64,
        reply: oneshot::Sender<Vec<String>>,
    },
}

/// The handle to the mirror. Everything it is asked is done in order, on
/// the mirror's own thread; nothing here waits for a file.
pub struct Mirror {
    jobs: mpsc::Sender<Job>,
    size: Arc<Mutex<Size>>,
    stored: broadcast::Sender<Stored>,
    held: watch::Receiver<BTreeSet<String>>,
    root: PathBuf,
    worker: Option<JoinHandle<()>>,
}

/// A way to read the copies that does not wait for the mirror's own
/// thread: it reads the files. Everything here does file work, so it is
/// called off the runtime's own threads (`spawn_blocking`).
#[derive(Clone)]
pub struct Reader {
    root: PathBuf,
    stored: broadcast::Sender<Stored>,
}

/// A thread's stored events as read from the copy: each with its number,
/// as the JSON text the machine sent.
pub type Numbered = Vec<(u64, String)>;

impl Reader {
    /// Be told whenever something is stored or dropped.
    pub fn watch(&self) -> broadcast::Receiver<Stored> {
        self.stored.subscribe()
    }

    /// Where the copy of a thread's events is. `None` for names that
    /// cannot be folders'.
    pub fn events_file(&self, machine: &str, thread: &str) -> Option<PathBuf> {
        (wire::plain_id(machine) && wire::plain_id(thread))
            .then(|| self.root.join(machine).join(thread).join("events.jsonl"))
    }

    /// A thread's summary as the machine last sent it.
    pub fn summary(&self, machine: &str, thread: &str) -> Option<String> {
        if !wire::plain_id(machine) || !wire::plain_id(thread) {
            return None;
        }
        let text = std::fs::read_to_string(self.root.join(machine).join(thread).join("thread.json")).ok()?;
        text.starts_with('{').then_some(text)
    }

    /// Every thread held of a machine that has a summary: (id, summary),
    /// by id.
    pub fn summaries(&self, machine: &str) -> Vec<(String, String)> {
        if !wire::plain_id(machine) {
            return Vec::new();
        }
        let mut ids: Vec<String> =
            folders(&self.root.join(machine)).into_iter().filter(|name| wire::plain_id(name)).collect();
        ids.sort();
        ids.into_iter()
            .filter_map(|id| {
                let summary = self.summary(machine, &id)?;
                Some((id, summary))
            })
            .collect()
    }

    /// The stored events of a thread that begin at byte `at` of its copy
    /// (0: from the start), and where the next read begins. Only whole
    /// lines are taken: what is being written just now is read next time.
    pub fn events(&self, machine: &str, thread: &str, at: u64) -> (Numbered, u64) {
        let Some(file) = self.events_file(machine, thread) else { return (Vec::new(), at) };
        let mut bytes = Vec::new();
        let read = File::open(file).and_then(|mut file| {
            file.seek(SeekFrom::Start(at))?;
            file.read_to_end(&mut bytes)
        });
        if read.is_err() {
            return (Vec::new(), at);
        }
        let whole = bytes.iter().rposition(|byte| *byte == b'\n').map_or(0, |last| last + 1);
        let events = bytes[..whole]
            .split(|byte| *byte == b'\n')
            .filter_map(|line| std::str::from_utf8(line).ok())
            .filter_map(|line| number_of(line).map(|number| (number, line.to_string())))
            .collect();
        (events, at + whole as u64)
    }
}

fn log(line: std::fmt::Arguments<'_>) {
    crate::log_line("connect", line);
}

impl Mirror {
    /// Start the mirror for this home. Must be called inside a tokio
    /// runtime.
    pub fn start(paths: &Paths) -> Mirror {
        let (jobs, queue) = mpsc::channel();
        let size = Arc::new(Mutex::new(Size::default()));
        let (stored, _) = broadcast::channel(1024);
        let (holding, held) = watch::channel(BTreeSet::new());
        let root = paths.connect_mirror_dir();
        let mut store = Store {
            root: root.clone(),
            machines: HashMap::new(),
            size: size.clone(),
            stored: stored.clone(),
            holding,
        };
        let worker = tokio::task::spawn_blocking(move || {
            store.scan();
            while let Ok(job) = queue.recv() {
                store.job(job);
            }
        });
        Mirror { jobs, size, stored, held, root, worker: Some(worker) }
    }

    fn hand(&self, job: Job) {
        let _ = self.jobs.send(job);
    }

    /// A machine listed all its threads. Answered on `out` with
    /// `mirror_have`.
    pub(crate) fn threads(&self, machine: &str, threads: Vec<MirrorThread>, out: &Outbox) {
        self.hand(Job::Threads { machine: machine.to_string(), threads, out: out.clone() });
    }

    pub(crate) fn thread(&self, machine: &str, id: String, snapshot: Box<RawValue>) {
        self.hand(Job::Thread { machine: machine.to_string(), id, snapshot });
    }

    /// A machine sent events. Answered on `out` with `mirror_ack` or
    /// `mirror_have`.
    pub(crate) fn events(
        &self,
        machine: &str,
        thread: String,
        after: u64,
        events: Vec<Box<RawValue>>,
        out: &Outbox,
    ) {
        self.hand(Job::Events { machine: machine.to_string(), thread, after, events, out: out.clone() });
    }

    pub(crate) fn reset(&self, machine: &str, thread: String) {
        self.hand(Job::Reset { machine: machine.to_string(), thread });
    }

    /// Delete everything kept of this machine (it was removed, or left).
    pub fn forget(&self, machine: &str) {
        self.hand(Job::Forget { machine: machine.to_string() });
    }

    /// Delete the copies of every machine that is not one of these.
    pub(crate) fn keep(&self, machines: Vec<String>) {
        self.hand(Job::Keep { machines });
    }

    /// How much is held right now.
    pub fn size(&self) -> Size {
        self.size.lock().map(|size| *size).unwrap_or_default()
    }

    /// The threads held of a machine, with their summaries. (A thread
    /// whose summary never arrived is not listed.)
    pub async fn list(&self, machine: &str) -> Vec<Copy> {
        let (reply, answer) = oneshot::channel();
        self.hand(Job::List { machine: machine.to_string(), reply });
        answer.await.unwrap_or_default()
    }

    /// A thread's events with numbers from `from` on, each as the JSON
    /// text the machine sent.
    pub async fn read(&self, machine: &str, thread: &str, from: u64) -> Vec<String> {
        let (reply, answer) = oneshot::channel();
        self.hand(Job::Read { machine: machine.to_string(), thread: thread.to_string(), from, reply });
        answer.await.unwrap_or_default()
    }

    /// Be told whenever something is stored or dropped.
    pub fn watch(&self) -> broadcast::Receiver<Stored> {
        self.stored.subscribe()
    }

    /// A way to read the copies beside the mirror's own work.
    pub fn reader(&self) -> Reader {
        Reader { root: self.root.clone(), stored: self.stored.clone() }
    }

    /// The machines of which at least one thread is held, to read now and
    /// to wait on for changes.
    pub fn held(&self) -> watch::Receiver<BTreeSet<String>> {
        self.held.clone()
    }

    /// Finish what was handed over and stop.
    pub async fn stop(mut self) {
        let Some(worker) = self.worker.take() else { return };
        let Mirror { jobs, .. } = self;
        drop(jobs);
        let _ = worker.await;
    }
}

/// What is known of one thread's copy.
#[derive(Default)]
struct Held {
    /// The last number of its events; `None` until it was looked at since
    /// the start.
    last: Option<u64>,
    /// The size of `events.jsonl` and of `thread.json`.
    events: u64,
    summary: u64,
}

#[derive(Deserialize)]
struct Seq {
    seq: u64,
}

/// The number of a stored event, when the text is one: a JSON object with
/// a whole number `seq`, on one line.
pub(crate) fn number_of(text: &str) -> Option<u64> {
    if !text.starts_with('{') || text.contains(['\n', '\r']) {
        return None;
    }
    serde_json::from_str::<Seq>(text).ok().map(|numbered| numbered.seq)
}

struct Store {
    root: PathBuf,
    machines: HashMap<String, HashMap<String, Held>>,
    size: Arc<Mutex<Size>>,
    stored: broadcast::Sender<Stored>,
    /// The machines of which something is held, for whoever watches.
    holding: watch::Sender<BTreeSet<String>>,
}

fn size_of(file: &Path) -> u64 {
    std::fs::metadata(file).map(|file| file.len()).unwrap_or(0)
}

/// The plain names of the folders in a folder.
fn folders(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect()
}

/// Write a small file whole: to a file beside it first, then renamed.
fn write_whole(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let scratch = file.with_extension("new");
    let written =
        octet_core::paths::write_private(&scratch, bytes).and_then(|()| std::fs::rename(&scratch, file));
    if written.is_err() {
        let _ = std::fs::remove_file(&scratch);
    }
    written
}

impl Store {
    fn machine_dir(&self, machine: &str) -> PathBuf {
        self.root.join(machine)
    }

    fn thread_dir(&self, machine: &str, thread: &str) -> PathBuf {
        self.machine_dir(machine).join(thread)
    }

    fn events_file(&self, machine: &str, thread: &str) -> PathBuf {
        self.thread_dir(machine, thread).join("events.jsonl")
    }

    fn summary_file(&self, machine: &str, thread: &str) -> PathBuf {
        self.thread_dir(machine, thread).join("thread.json")
    }

    fn tell(&self, what: Stored) {
        let _ = self.stored.send(what);
    }

    /// Say how much is held now.
    fn count(&self) {
        let mut size = Size::default();
        for threads in self.machines.values().filter(|threads| !threads.is_empty()) {
            size.machines += 1;
            size.threads += threads.len();
            size.bytes += threads.values().map(|held| held.events + held.summary).sum::<u64>();
        }
        if let Ok(mut shown) = self.size.lock() {
            *shown = size;
        }
        let held: BTreeSet<String> = self
            .machines
            .iter()
            .filter(|(_, threads)| !threads.is_empty())
            .map(|(machine, _)| machine.clone())
            .collect();
        self.holding.send_if_modified(|shown| {
            let changed = *shown != held;
            if changed {
                *shown = held;
            }
            changed
        });
    }

    /// After a start: what is there, by the sizes of the files only.
    fn scan(&mut self) {
        for machine in folders(&self.root).into_iter().filter(|name| wire::plain_id(name)) {
            let mut threads = HashMap::new();
            for thread in folders(&self.machine_dir(&machine)).into_iter().filter(|name| wire::plain_id(name))
            {
                let held = Held {
                    last: None,
                    events: size_of(&self.events_file(&machine, &thread)),
                    summary: size_of(&self.summary_file(&machine, &thread)),
                };
                threads.insert(thread, held);
            }
            self.machines.insert(machine, threads);
        }
        self.count();
    }

    fn job(&mut self, job: Job) {
        match job {
            Job::Threads { machine, threads, out } => self.threads(&machine, threads, &out),
            Job::Thread { machine, id, snapshot } => {
                if !wire::plain_id(&machine) || !wire::plain_id(&id) {
                    log(format_args!("mirror: a thread whose name cannot be a folder's was refused"));
                    return;
                }
                self.summary(&machine, &id, snapshot.get());
                self.count();
            }
            Job::Events { machine, thread, after, events, out } => {
                self.events(&machine, &thread, after, &events, &out)
            }
            Job::Reset { machine, thread } => {
                if wire::plain_id(&machine) && wire::plain_id(&thread) {
                    self.reset(&machine, &thread);
                    log(format_args!("mirror: {machine} has thread {thread} sent again from the start"));
                    self.tell(Stored::Reset { machine, thread });
                    self.count();
                }
            }
            Job::Forget { machine } => self.forget(&machine),
            Job::Keep { machines } => {
                let known: HashSet<&str> = machines.iter().map(String::as_str).collect();
                for machine in folders(&self.root) {
                    if !known.contains(machine.as_str()) {
                        self.forget(&machine);
                    }
                }
            }
            Job::List { machine, reply } => {
                let _ = reply.send(self.list(&machine));
            }
            Job::Read { machine, thread, from, reply } => {
                let _ = reply.send(self.read(&machine, &thread, from));
            }
        }
    }

    fn held(&mut self, machine: &str, thread: &str) -> &mut Held {
        self.machines.entry(machine.to_string()).or_default().entry(thread.to_string()).or_default()
    }

    /// Keep a thread's summary as it was sent. True when it is kept.
    fn summary(&mut self, machine: &str, thread: &str, snapshot: &str) -> bool {
        if !snapshot.starts_with('{') {
            log(format_args!(
                "mirror: {machine} sent a summary of thread {thread} that is not one; not kept"
            ));
            return false;
        }
        let file = self.summary_file(machine, thread);
        // Mostly it is what is there already (every connect lists them all).
        if std::fs::read(&file).is_ok_and(|there| there == snapshot.as_bytes()) {
            self.held(machine, thread).summary = snapshot.len() as u64;
            return true;
        }
        let written = std::fs::create_dir_all(self.thread_dir(machine, thread))
            .and_then(|()| write_whole(&file, snapshot.as_bytes()));
        match written {
            Ok(()) => {
                self.held(machine, thread).summary = snapshot.len() as u64;
                self.tell(Stored::Summary { machine: machine.to_string(), thread: thread.to_string() });
                true
            }
            Err(err) => {
                log(format_args!(
                    "mirror: the summary of thread {thread} of {machine} could not be written: {err}"
                ));
                false
            }
        }
    }

    /// A machine's whole list: summaries are kept, what is not listed
    /// goes, and the machine is told the last number of each.
    fn threads(&mut self, machine: &str, threads: Vec<MirrorThread>, out: &Outbox) {
        if !wire::plain_id(machine) {
            return;
        }
        let mut have = BTreeMap::new();
        let mut refused = 0;
        for thread in &threads {
            if !wire::plain_id(&thread.id) {
                refused += 1;
                continue;
            }
            // (A summary that could not be kept does not cost the history.)
            self.summary(machine, &thread.id, thread.snapshot.get());
            have.insert(thread.id.clone(), self.last(machine, &thread.id));
        }
        let mut dropped = 0;
        for there in folders(&self.machine_dir(machine)) {
            if !have.contains_key(&there) {
                self.drop_thread(machine, &there);
                dropped += 1;
            }
        }
        // (Known, but its folder is gone already.)
        if let Some(known) = self.machines.get_mut(machine) {
            known.retain(|thread, _| have.contains_key(thread));
        }
        self.count();
        log(format_args!(
            "mirror: {machine} lists {} threads ({dropped} dropped here, {refused} refused)",
            threads.len()
        ));
        out.send(&Down::MirrorHave { threads: have });
    }

    fn drop_thread(&mut self, machine: &str, thread: &str) {
        let dir = self.thread_dir(machine, thread);
        if let Err(err) = std::fs::remove_dir_all(&dir) {
            if dir.exists() {
                log(format_args!("mirror: a thread's copy could not be deleted: {err}"));
            }
        }
        if let Some(known) = self.machines.get_mut(machine) {
            known.remove(thread);
        }
        self.tell(Stored::Dropped { machine: machine.to_string(), thread: thread.to_string() });
    }

    fn forget(&mut self, machine: &str) {
        let dir = self.machine_dir(machine);
        // Only ever a folder directly under the mirror's own.
        if dir.parent() != Some(self.root.as_path())
            || machine.contains(['/', '\\'])
            || machine.starts_with('.')
        {
            return;
        }
        let had = self.machines.remove(machine).is_some_and(|threads| !threads.is_empty()) || dir.exists();
        if let Err(err) = std::fs::remove_dir_all(&dir) {
            if dir.exists() {
                log(format_args!("mirror: the copies of a removed device could not be deleted: {err}"));
            }
        }
        if had {
            log(format_args!("mirror: the copies of the conversations of {machine} were deleted"));
            self.tell(Stored::Forgotten { machine: machine.to_string() });
        }
        self.count();
    }

    fn reset(&mut self, machine: &str, thread: &str) {
        let _ = std::fs::remove_file(self.events_file(machine, thread));
        if let Some(held) = self.machines.get_mut(machine).and_then(|threads| threads.get_mut(thread)) {
            held.last = Some(0);
            held.events = 0;
        }
    }

    /// The last number held of a thread. Looked up in the file once after
    /// a start, then remembered.
    fn last(&mut self, machine: &str, thread: &str) -> u64 {
        if let Some(last) = self.held(machine, thread).last {
            return last;
        }
        let file = self.events_file(machine, thread);
        let (last, size) = match add_up(&file) {
            Ok(found) => found,
            Err(why) => {
                log(format_args!(
                    "mirror: the copy of thread {thread} of {machine} does not add up ({why}); it is sent again"
                ));
                let _ = std::fs::remove_file(&file);
                self.tell(Stored::Reset { machine: machine.to_string(), thread: thread.to_string() });
                (0, 0)
            }
        };
        let held = self.held(machine, thread);
        held.last = Some(last);
        held.events = size;
        last
    }

    fn events(&mut self, machine: &str, thread: &str, after: u64, events: &[Box<RawValue>], out: &Outbox) {
        if !wire::plain_id(machine) || !wire::plain_id(thread) {
            log(format_args!("mirror: events for a thread whose name cannot be a folder's were refused"));
            return;
        }
        let last = self.last(machine, thread);
        let have = |last: u64| Down::MirrorHave { threads: [(thread.to_string(), last)].into() };
        let bytes: usize = events.iter().map(|event| event.get().len()).sum();
        let why = if events.len() > wire::MIRROR_EVENTS || (events.len() > 1 && bytes > wire::MIRROR_BYTES) {
            Some("too much at once")
        } else if after != last {
            Some("it does not follow what is here")
        } else {
            let mut next = last;
            let in_order = events.iter().all(|event| {
                next += 1;
                number_of(event.get()) == Some(next)
            });
            (!in_order).then_some("not stored events in order")
        };
        if let Some(why) = why {
            log(format_args!(
                "mirror: {} events of thread {thread} of {machine} after {after} were not taken ({why}; {last} are here)",
                events.len()
            ));
            out.send(&have(last));
            return;
        }
        if events.is_empty() {
            out.send(&Down::MirrorAck { thread: thread.to_string(), seq: last });
            return;
        }
        let mut text = String::with_capacity(bytes + events.len());
        for event in events {
            text.push_str(event.get());
            text.push('\n');
        }
        let before = self.held(machine, thread).events;
        match self.append(machine, thread, before, text.as_bytes()) {
            Ok(()) => {
                let now = last + events.len() as u64;
                let held = self.held(machine, thread);
                held.last = Some(now);
                held.events = before + text.len() as u64;
                self.count();
                self.tell(Stored::Events {
                    machine: machine.to_string(),
                    thread: thread.to_string(),
                    last: now,
                });
                out.send(&Down::MirrorAck { thread: thread.to_string(), seq: now });
            }
            Err(err) => {
                log(format_args!(
                    "mirror: events of thread {thread} of {machine} could not be written: {err}"
                ));
                // Whatever is there now is looked at afresh.
                self.held(machine, thread).last = None;
                let last = self.last(machine, thread);
                out.send(&have(last));
            }
        }
    }

    /// Add to a thread's events. A write that fails half-way is taken back.
    fn append(&self, machine: &str, thread: &str, before: u64, bytes: &[u8]) -> std::io::Result<()> {
        std::fs::create_dir_all(self.thread_dir(machine, thread))?;
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(self.events_file(machine, thread))?;
        let written = file.write_all(bytes).and_then(|()| file.flush());
        if written.is_err() {
            let _ = file.set_len(before);
        }
        written
    }

    fn list(&mut self, machine: &str) -> Vec<Copy> {
        if !wire::plain_id(machine) {
            return Vec::new();
        }
        let mut ids: Vec<String> =
            self.machines.get(machine).map(|threads| threads.keys().cloned().collect()).unwrap_or_default();
        ids.sort();
        let mut copies = Vec::new();
        for id in ids {
            let Ok(snapshot) = std::fs::read_to_string(self.summary_file(machine, &id)) else { continue };
            let last = self.last(machine, &id);
            copies.push(Copy { id, snapshot, last });
        }
        self.count();
        copies
    }

    fn read(&mut self, machine: &str, thread: &str, from: u64) -> Vec<String> {
        if !wire::plain_id(machine) || !wire::plain_id(thread) {
            return Vec::new();
        }
        let known = self.machines.get(machine).is_some_and(|threads| threads.contains_key(thread));
        if !known || self.last(machine, thread) == 0 {
            return Vec::new();
        }
        let Ok(file) = File::open(self.events_file(machine, thread)) else { return Vec::new() };
        // Line `n` holds event `n`.
        let skip = from.saturating_sub(1) as usize;
        BufReader::new(file)
            .lines()
            .skip(skip)
            .map_while(Result::ok)
            .filter(|line| !line.is_empty())
            .collect()
    }
}

/// Go through a thread's events once: how many lines there are, and
/// whether the last one carries that number. Gives the last number and the
/// file's size. A torn last line (the hub was stopped while writing) is
/// cut off first. An error says what does not add up.
fn add_up(file: &Path) -> Result<(u64, u64), String> {
    let mut opened = match OpenOptions::new().read(true).write(true).open(file) {
        Ok(opened) => opened,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok((0, 0)),
        Err(err) => return Err(format!("it cannot be opened: {err}")),
    };
    let unreadable = |err: std::io::Error| format!("it cannot be read: {err}");
    let mut reader = BufReader::with_capacity(256 * 1024, &mut opened);
    let (mut lines, mut whole, mut line, mut last) = (0u64, 0u64, Vec::new(), Vec::new());
    loop {
        line.clear();
        let read = reader.read_until(b'\n', &mut line).map_err(unreadable)?;
        if read == 0 || line.last() != Some(&b'\n') {
            break;
        }
        lines += 1;
        whole += read as u64;
        std::mem::swap(&mut line, &mut last);
    }
    drop(reader);
    let size = opened.seek(SeekFrom::End(0)).map_err(unreadable)?;
    if size != whole {
        opened.set_len(whole).map_err(|err| format!("its torn end cannot be cut off: {err}"))?;
    }
    if lines == 0 {
        return Ok((0, 0));
    }
    let number = std::str::from_utf8(&last).ok().and_then(|text| number_of(text.trim_end_matches('\n')));
    match number {
        Some(number) if number == lines => Ok((lines, whole)),
        Some(number) => Err(format!("{lines} events, the last one numbered {number}")),
        None => Err(format!("{lines} lines, the last one not an event")),
    }
}
