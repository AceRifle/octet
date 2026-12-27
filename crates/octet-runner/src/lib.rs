//! The runner: one process per working thread.
//!
//! It owns the thread's vendor CLI, is the only writer of the thread's event
//! log and queue, and keeps going when windows close or the engine is
//! replaced. A crash here affects this one thread and nothing else.

mod history;
mod link;
mod queue;

use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use octet_backend::codex::{SHARED_KEY, SHARED_PREFIX};
use octet_backend::{
    ApiAccess, Backend, BackendOut, CompactOutcome, SessionConfig, SteerOutcome, ToolServer,
};
use octet_core::event::{live, ApprovalDecision, ErrorKind, Event, EventKind, Question, StopReason, Usage};
use octet_core::eventlog::{self, EventLog};
use octet_core::model::{session_key, AccountId, Attachment, PermissionMode, Target, ThreadStatus};
use octet_core::paths::Paths;
use octet_core::proto::{OpenQuestion, RunnerCommand, RunnerConfig, RunnerMessage, RunnerState};
use tokio::sync::{mpsc, oneshot};

use history::History;
use link::{LinkEvent, Out};
use queue::{Message, Queue};

/// How long a backend gets to stop after an interrupt before it is killed.
const INTERRUPT_GRACE: Duration = Duration::from_secs(10);
/// How long the engine gets to answer a request to leave.
const IDLE_ANSWER: Duration = Duration::from_secs(30);
/// How long a runner stays for work that is going on without a turn (the
/// vendor program says it runs something in the background, or messages
/// are held in the queue) when nothing else happens at all. A program that
/// never reports the end of its background work must not keep its process,
/// and this runner, for ever; after this long the runner may leave anyway,
/// as after any quiet time.
const LINGER_LIMIT: Duration = Duration::from_secs(12 * 3600);
/// How long the engine gets to say where a thread that ran out of usage
/// carries on. It normally answers at once; this covers an engine restart.
const ROUTE_ANSWER: Duration = Duration::from_secs(120);
/// How long a program started at a cut, gone before it was handed the
/// message, gets to say whether it went to refuse the cut. Its output ends
/// with it, so the answer normally comes at once.
const REFUSAL_WAIT: Duration = Duration::from_secs(5);

/// What a thread says when a Codex account that shares its conversations
/// carries on in the conversation that another one had.
fn carried_over(label: &str) -> String {
    format!("Carrying on in the same Codex conversation, now on {label}.")
}

/// Run the thread until there is nothing left to do.
pub async fn run(paths: Paths, thread: String) -> Result<()> {
    std::fs::create_dir_all(paths.thread_dir(&thread))?;
    let _lock = lock_thread(&paths, &thread).await?;

    let (link_tx, link_rx) = mpsc::unbounded_channel();
    let (out_tx, out_rx) = mpsc::unbounded_channel();
    tokio::spawn(link::run(paths.socket(), thread.clone(), link_tx, out_rx));

    Runner::open(&paths, &thread, out_tx)?.run(link_rx).await;
    Ok(())
}

/// Only one runner may own a thread. A runner of an older version that is
/// still handing the thread over gets a moment to leave.
async fn lock_thread(paths: &Paths, thread: &str) -> Result<File> {
    let path = paths.thread_dir(thread).join("runner.lock");
    let file = File::create(&path).with_context(|| format!("cannot create {}", path.display()))?;
    for _ in 0..75 {
        if file.try_lock().is_ok() {
            return Ok(file);
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    bail!("another runner already owns thread {thread}")
}

/// Where a thread stands, read from the events that still count.
struct Replay {
    history: History,
    /// How much of the conversation each vendor session has seen.
    seen: BTreeMap<String, usize>,
    /// Usage after the latest turn that reported any.
    usage: Option<Usage>,
    /// The events end in the middle of a turn.
    open_turn: bool,
    /// How the next start picks the program's own conversation up, when a
    /// going back or a fork said so and no turn has begun since.
    cut: Option<Cut>,
    /// Each program's latest conversation and its last answer, when known.
    answers: Answers,
    /// The Codex accounts that ran the thread in their shared conversation.
    shared: Shared,
}

/// Which Codex accounts of the thread ran it in the conversation the Codex
/// accounts on this computer share (`octet_backend::codex_store`), read
/// from the conversation ids they named (`SHARED_PREFIX`; each account
/// names its id once at least), and which of them did so last.
#[derive(Clone, Debug, Default)]
struct Shared {
    accounts: HashSet<AccountId>,
    last: Option<AccountId>,
}

/// Whether two kept conversation ids are the same conversation: an id
/// marked as one of the shared store is the account's own id of before.
fn same_conversation(one: &str, other: &str) -> bool {
    let plain = |id: &str| id.strip_prefix(SHARED_PREFIX).unwrap_or(id).to_string();
    plain(one) == plain(other)
}

/// For each session key: the program's conversation and the id of its last
/// answer, when Octet knows it (Claude Code: `EventKind::SessionPoint`).
type Answers = BTreeMap<String, (String, Option<String>)>;

/// How the next start of the program for `key` picks its own conversation
/// up (`EventKind::SessionCut`), with how much of the thread's conversation
/// that conversation has seen (`History::mark`).
#[derive(Clone, Debug)]
struct Cut {
    key: String,
    /// `None`: it cannot, and is told what was said instead.
    session_id: Option<String>,
    at: Option<String>,
    whole: bool,
    seen: Option<usize>,
}

impl Cut {
    fn of(kind: &EventKind, seen: &BTreeMap<String, usize>) -> Option<Self> {
        match kind {
            EventKind::SessionCut { key, session_id, at, whole } => Some(Self {
                key: key.clone(),
                session_id: session_id.clone(),
                at: at.clone(),
                whole: *whole,
                seen: seen.get(key).copied(),
            }),
            _ => None,
        }
    }
}

/// The questions with choices in `events` that were never resolved, in the
/// order they were asked.
fn open_questions(events: &[Event]) -> Vec<String> {
    let mut open: Vec<String> = Vec::new();
    for event in events {
        match &event.kind {
            EventKind::QuestionRequest { id, .. } => open.push(id.clone()),
            EventKind::QuestionResolved { id, .. } => open.retain(|asked| asked != id),
            _ => {}
        }
    }
    open
}

fn replay(events: &[Event]) -> Replay {
    let mut history = History::default();
    let mut usage = None;
    let mut open_turn = false;
    let mut seen = BTreeMap::new();
    let mut cut = None;
    let mut answers = Answers::new();
    let mut shared = Shared::default();
    // The turn being read said where its message stood.
    let mut pointed = false;
    // Who was doing the turn being read: provider and account.
    let mut worker: Option<(String, Option<AccountId>)> = None;
    for event in events {
        history.note(&event.kind);
        match &event.kind {
            EventKind::TurnStarted { target, account } => {
                open_turn = true;
                pointed = false;
                cut = None;
                worker = Some((target.provider.clone(), account.clone()));
            }
            EventKind::SessionPoint { key, session_id, after, .. } => {
                pointed = true;
                answers.insert(key.clone(), (session_id.clone(), after.clone()));
            }
            EventKind::SessionCut { .. } => cut = Some(event.kind.clone()),
            EventKind::BackendSession { session_id, .. } if session_id.starts_with(SHARED_PREFIX) => {
                if let Some((_, Some(account))) = &worker {
                    shared.accounts.insert(account.clone());
                }
            }
            EventKind::TargetChanged { target } => {
                if let Some(worker) = worker.as_mut() {
                    worker.0 = target.provider.clone();
                }
            }
            EventKind::AccountChanged { account } => {
                if let Some(worker) = worker.as_mut() {
                    worker.1 = account.clone();
                }
            }
            EventKind::TurnCompleted { usage: turn_usage, .. } => {
                open_turn = false;
                if let Some((provider, account)) = worker.take() {
                    let in_store = provider == octet_backend::provider::CODEX.id
                        && account.as_ref().is_some_and(|account| shared.accounts.contains(account));
                    let key = if in_store {
                        shared.last = account.clone();
                        SHARED_KEY.to_string()
                    } else {
                        session_key(&provider, account.as_deref())
                    };
                    // A turn that did not say where it ended (it died half
                    // way): its conversation's last answer is not known.
                    if !pointed {
                        answers.remove(&key);
                    }
                    seen.insert(key, history.mark());
                }
                if turn_usage.is_some() {
                    usage = turn_usage.clone();
                }
            }
            // A new conversation: no session has seen any of it, and the
            // context meter starts again (`history` forgot by itself).
            EventKind::Cleared => {
                seen.clear();
                usage = None;
                cut = None;
                answers.clear();
            }
            EventKind::Compacted { summary } => {
                cut = None;
                if !summary.trim().is_empty() {
                    usage = None;
                }
            }
            _ => {}
        }
    }
    let cut = cut.and_then(|kind| Cut::of(&kind, &seen));
    Replay { history, seen, usage, open_turn, cut, answers, shared }
}

/// What decides whether the running vendor process can be reused.
#[derive(Clone, PartialEq)]
struct BackendKey {
    target: Target,
    account: Option<AccountId>,
    permission: PermissionMode,
    read_only: bool,
    delegate: bool,
    // (The standing instructions are left out on purpose: changing them
    // never restarts the vendor's program.)
    /// The folder the vendor CLI works in.
    work_dir: std::path::PathBuf,
    /// Which of the user's tool servers are switched off, and whether the
    /// project's own are allowed: a program that was started with other
    /// tool servers is started again.
    disabled_mcp_servers: std::collections::BTreeSet<String>,
    mcp_trusted: bool,
    extra_dirs: Vec<std::path::PathBuf>,
    omit_entrypoint: bool,
    computer_use: bool,
    tool_search_api: bool,
    claude_tool_search: bool,
    mcp_tool_gateway: bool,
}

impl BackendKey {
    fn of(config: &RunnerConfig) -> Self {
        Self {
            target: config.target.clone(),
            account: config.account.as_ref().map(|account| account.id.clone()),
            permission: config.permission,
            read_only: config.read_only,
            delegate: config.delegate,
            work_dir: work_dir(config),
            disabled_mcp_servers: config.disabled_mcp_servers.clone(),
            mcp_trusted: config.mcp_trusted,
            extra_dirs: config.extra_dirs.clone(),
            omit_entrypoint: config.omit_entrypoint,
            computer_use: config.computer_use,
            tool_search_api: config.tool_search_api,
            claude_tool_search: config.claude_tool_search,
            mcp_tool_gateway: config.mcp_tool_gateway,
        }
    }
}

/// Where the thread works: its own copy of the project when it has one.
/// What a thread says when the commands of Octet's own agent cannot be
/// held to its folder. `why` is a sentence, or the end of one.
fn unheld_notice(why: &str) -> String {
    let why = why.trim().trim_end_matches('.');
    let mut why: String = why.to_string();
    if let Some(first) = why.chars().next() {
        why.replace_range(..first.len_utf8(), &first.to_lowercase().to_string());
    }
    format!(
        "Commands in this thread are not held to the project: {why}. They run with your own rights, so what \
         a command may do rests on the permission mode and on your yes or no."
    )
}

fn work_dir(config: &RunnerConfig) -> std::path::PathBuf {
    config.work_dir.clone().unwrap_or_else(|| config.project_dir.clone())
}

struct Live {
    backend: Box<dyn Backend>,
    rx: mpsc::UnboundedReceiver<BackendOut>,
    key: BackendKey,
    session_key: String,
}

/// Prompt given to a backend without native compaction (ACP, or when no
/// native session exists yet) so the AI summarises the conversation concisely
/// before Octet starts a fresh session from that summary.
const COMPACT_PROMPT: &str = "Summarise this conversation so far so you can carry on in a fresh session \
    with minimal context. Cover: the user's goals, key decisions made, files touched and what changed, \
    anything important learned, and what is still left to do. Be concise and specific (file paths, \
    names, commands). Do not run any tools, read or edit files, or reply conversationally — output \
    only the summary.";

/// What a compaction turn is doing.
enum CompactMode {
    /// Backend is compacting its own live session in place (Claude `/compact`,
    /// Codex `thread/compact/start`, API-key `Worker::compact_now`).
    Native {
        /// Whether the backend already emitted `EventKind::Compacted`.
        emitted: bool,
    },
    /// Runner is asking the AI to write a concise summary, capturing its
    /// output internally rather than printing it as a chat reply, then
    /// recording `EventKind::Compacted { summary }` and dropping the old
    /// vendor session so the next turn starts fresh from the summary.
    Summarize {
        /// True when we asked the existing live/resumed vendor session;
        /// false when we asked a fresh session briefed from `History`.
        used_live: bool,
        /// Full assistant message text captured during the summary turn.
        captured: String,
        /// Streamed deltas captured in case no final `AssistantMessage` arrives.
        deltas: String,
    },
}

fn summary_prompt_from_history(history: &History) -> String {
    match history.for_summary() {
        Some(transcript) => format!(
            "[Octet] Here is the conversation so far:\n\n{transcript}\n\n\
             [Octet] End of the conversation so far.\n\n{COMPACT_PROMPT}"
        ),
        None => COMPACT_PROMPT.to_string(),
    }
}

/// Whether an error message indicates Claude Code could not rewind/fork to
/// the requested `--resume-session-at` UUID (for instance after a
/// `compact_boundary` pruned that message from the session transcript).
fn is_resume_at_error(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("no message found with message.uuid") || lower.contains("resumesessionat")
}

struct Turn {
    text: String,
    /// The files that go with the turn's message.
    attachments: Vec<Attachment>,
    /// The vendor session was continued rather than started fresh.
    resumed: bool,
    /// This turn was started at a `--resume-session-at` / `--fork-session` cut.
    forked: bool,
    /// A `--resume-session-at` UUID error arrived on the first turn of a cut.
    resume_at_failed: bool,
    /// The AI has said or done something in this turn.
    produced: bool,
    retried: bool,
    /// The vendor session that is doing this turn.
    session: Option<String>,
    /// Where the conversation stood right after this turn's message.
    mark: usize,
    /// Where this turn's message is stored in the log.
    message_seq: u64,
    /// The program said where the message stood in its own conversation.
    pointed: bool,
    /// Set when this turn is compacting the conversation rather than
    /// answering a user message.
    compact: Option<CompactMode>,
    /// True when this turn was started (or steered) by the human user rather
    /// than by Octet carry-on or another thread's `thread_send`.
    is_human_turn: bool,
}

/// The account ran out of usage in the middle of a turn, and the engine has
/// been asked what to carry on with.
struct Waiting {
    account: Option<AccountId>,
    /// What the vendor said.
    message: String,
    /// A limit that does not pass by itself (credit, spending).
    lasting: bool,
    deadline: Instant,
}

impl Waiting {
    /// The limit, written down after all: nobody carried the turn on.
    fn error(self) -> EventKind {
        EventKind::Error { message: self.message, kind: ErrorKind::Limit, lasting: self.lasting }
    }
}

/// How a turn's message is handed to the vendor CLI.
#[derive(Clone, Copy, PartialEq)]
enum Start {
    /// Continue the vendor's own session when there is one.
    Normal,
    /// The vendor could not continue its session: start a new one.
    Fresh,
    /// Another model or account takes over a turn that was already under way.
    Takeover,
}

enum Flow {
    Continue,
    Exit { handover: bool },
}

enum Step {
    Link(Option<LinkEvent>),
    Backend(BackendOut),
    Tick,
}

struct Runner {
    paths: Paths,
    thread: String,
    out: mpsc::UnboundedSender<Out>,
    connected: bool,
    log: EventLog,
    config: Option<RunnerConfig>,
    queue: Queue,
    history: History,
    sessions: BTreeMap<String, String>,
    /// How much of the conversation each vendor session has seen (see
    /// `History::mark`), so one that was away is told what it missed.
    seen: BTreeMap<String, usize>,
    usage: Option<Usage>,
    status: ThreadStatus,
    live: Option<Live>,
    turn: Option<Turn>,
    /// A "limit reached" message held back until it is known whether the
    /// turn can carry on elsewhere.
    limit: Option<(String, bool)>,
    waiting: Option<Waiting>,
    approvals: HashSet<String>,
    /// Those of `approvals` that are Octet's own questions
    /// (`RunnerCommand::Ask`): their answers go to the engine, never to the
    /// AI's program.
    own: HashSet<String>,
    /// The questions with choices open right now, in the order they were
    /// asked: the AI's program's own and Octet's (`RunnerCommand::Question`).
    /// While one is, the thread waits for the person as for an approval.
    questions: Vec<OpenQuestion>,
    /// Those of `questions` that are Octet's own: their answers go to the
    /// engine, never to the AI's program.
    own_questions: HashSet<String>,
    /// The queue waits for the user (after a stop or a failure).
    paused: bool,
    /// Leave at the next turn boundary so a newer version can take over.
    retiring: bool,
    /// A steered message waiting for the interrupted turn to end.
    steer_next: Option<Message>,
    /// The thread has said that its commands are not held to the project.
    said_unheld: bool,
    interrupt_deadline: Option<Instant>,
    idle_since: Instant,
    idle_timeout: Duration,
    idle_asked: bool,
    /// The vendor program says it runs something in the background (a
    /// command left running): while it does, the quiet time does not run.
    background: bool,
    /// How the next start picks the program's own conversation up, after
    /// going back or in a fork (see `octet_core::session_cut`).
    cut: Option<Cut>,
    /// The programs' latest conversations and their last answers.
    answers: Answers,
    /// The Codex accounts that ran this thread in their shared conversation.
    shared: Shared,
    /// Whether any child sub-agent of this thread is currently busy.
    helpers_busy: bool,
    /// When the current compaction turn began (`None` outside compaction).
    compacting_since: Option<chrono::DateTime<chrono::Utc>>,
}

impl Runner {
    fn open(paths: &Paths, thread: &str, out: mpsc::UnboundedSender<Out>) -> Result<Self> {
        let events_file = paths.events_file(thread);
        // What a rewind undid is still in the log, but no longer counts.
        let stored = live(eventlog::read(&events_file, 0)?);
        let left_open = open_questions(&stored);
        let Replay { history, seen, usage, open_turn, cut, answers, shared } = replay(&stored);
        let mut log = EventLog::open(&events_file)?;
        // A question the previous runner left open belonged to a turn that
        // is gone: nobody can answer it now.
        for id in left_open {
            log.append(EventKind::QuestionResolved { id, answers: Vec::new(), dismissed: true })?;
        }
        if open_turn {
            // The previous runner died in the middle of a turn. Close it, so
            // the history is not left hanging.
            log.append(EventKind::Error {
                message: "Octet stopped unexpectedly while the AI was working on this.".into(),
                kind: ErrorKind::Other,
                lasting: false,
            })?;
            log.append(EventKind::TurnCompleted { stop: StopReason::Failed, usage: None })?;
        }
        let queue = Queue::load(&paths.queue_file(thread));
        let idle_secs =
            std::env::var("OCTET_RUNNER_IDLE_SECS").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(600);
        Ok(Self {
            paths: paths.clone(),
            thread: thread.to_string(),
            out,
            connected: false,
            log,
            config: None,
            // Messages left over from before wait until the engine says to
            // carry on (a hand-over) or the user sends something.
            paused: !queue.is_empty(),
            queue,
            history,
            sessions: BTreeMap::new(),
            seen,
            usage,
            status: if open_turn { ThreadStatus::Error } else { ThreadStatus::Idle },
            live: None,
            turn: None,
            limit: None,
            waiting: None,
            approvals: HashSet::new(),
            own: HashSet::new(),
            questions: Vec::new(),
            own_questions: HashSet::new(),
            retiring: false,
            steer_next: None,
            said_unheld: false,
            interrupt_deadline: None,
            idle_since: Instant::now(),
            idle_timeout: Duration::from_secs(idle_secs.max(1)),
            idle_asked: false,
            background: false,
            // (A runner that died half-way through a turn closed it above,
            // and the cut was for that turn.)
            cut: cut.filter(|_| !open_turn),
            answers,
            shared,
            helpers_busy: false,
            compacting_since: None,
        })
    }

    async fn run(mut self, mut link: mpsc::UnboundedReceiver<LinkEvent>) {
        loop {
            let wait = self.next_wait();
            let step = tokio::select! {
                event = link.recv() => Step::Link(event),
                out = next_backend(&mut self.live) => Step::Backend(out),
                _ = tokio::time::sleep(wait) => Step::Tick,
            };
            let flow = match step {
                Step::Link(None) => Flow::Exit { handover: false },
                Step::Link(Some(LinkEvent::Connected)) => {
                    self.connected = true;
                    self.idle_asked = false;
                    self.send_state();
                    // A question asked while the engine was away was lost.
                    self.send_exhausted();
                    Flow::Continue
                }
                Step::Link(Some(LinkEvent::Disconnected)) => {
                    self.connected = false;
                    Flow::Continue
                }
                Step::Link(Some(LinkEvent::Command(command))) => Box::pin(self.on_command(command)).await,
                Step::Backend(out) => Box::pin(self.on_backend(out)).await,
                Step::Tick => self.on_tick().await,
            };
            if let Flow::Exit { handover } = flow {
                self.exit(handover).await;
                return;
            }
        }
    }

    // ───────────────────────── commands from the engine ─────────────────────────

    async fn on_command(&mut self, command: RunnerCommand) -> Flow {
        self.touch();
        match command {
            RunnerCommand::Configure(config) => {
                for (key, session) in &config.sessions {
                    self.sessions.entry(key.clone()).or_insert_with(|| session.clone());
                }
                if config.resume_queue {
                    self.paused = false;
                }
                self.helpers_busy = config.helpers_busy;
                let prev_compact = self.config.as_ref().and_then(|c| c.auto_compact_percent);
                let prev_fast_steer = self.config.as_ref().is_some_and(|c| c.fast_steer);
                let new_compact = config.auto_compact_percent;
                let new_fast_steer = config.fast_steer;
                self.config = Some(*config);
                if let Some(live) = self.live.as_mut() {
                    if prev_compact != new_compact {
                        live.backend.set_auto_compact_percent(new_compact).await;
                    }
                    if prev_fast_steer != new_fast_steer {
                        live.backend.set_fast_steer(new_fast_steer);
                    }
                }
                self.pump().await
            }
            RunnerCommand::Send {
                text,
                prompt,
                attachments,
                lines,
                note,
                by_octet,
                hold,
                wait_for_helpers,
                from_thread,
                from_title,
            } => {
                // What the engine did to make the thread's copy ready
                // (files brought, a set-up command and its output): plain
                // lines and folded steps, nothing that speaks for the AI.
                for kind in lines {
                    if matches!(
                        kind,
                        EventKind::Info { .. } | EventKind::ToolCall { .. } | EventKind::ToolResult { .. }
                    ) {
                        self.append(kind);
                    }
                }
                // What the engine had to say about where this turn runs
                // (what a profile passed over on this machine), once.
                if let Some(note) = note {
                    self.append(EventKind::Info { text: note });
                }
                let message = Message {
                    text,
                    prompt,
                    attachments,
                    by_octet,
                    wait_for_helpers,
                    from_thread,
                    from_title,
                };
                if by_octet {
                    // Octet carrying on by itself goes first: messages held
                    // in the queue follow it, as they would have followed
                    // the turn that stopped.
                    self.queue.push_front(message);
                } else {
                    self.queue.push(message);
                }
                if hold {
                    self.paused = true;
                    self.queue.save();
                    self.send_state();
                    return Flow::Continue;
                }
                self.paused = false;
                self.pump().await
            }
            RunnerCommand::Steer { queue_id, text, attachments, from_thread, from_title } => {
                // A queued message goes in as what it was written out as,
                // with the files it was queued with.
                let message = match queue_id {
                    Some(id) => self.queue.remove(id).map(|mut msg| {
                        if msg.from_thread.is_none() {
                            msg.from_thread = from_thread;
                            msg.from_title = from_title;
                        }
                        msg
                    }),
                    None => text.map(|text| Message {
                        text,
                        prompt: None,
                        attachments,
                        by_octet: false,
                        wait_for_helpers: false,
                        from_thread,
                        from_title,
                    }),
                };
                match message.filter(|message| !message.text.trim().is_empty()) {
                    Some(message) => self.steer(message).await,
                    None => self.pump().await,
                }
            }
            RunnerCommand::Dequeue { queue_id } => {
                self.queue.remove(queue_id);
                self.pump().await
            }
            RunnerCommand::ResumeQueue => {
                self.paused = false;
                self.pump().await
            }
            RunnerCommand::EditQueued { queue_id, text, prompt } => {
                if !self.queue.edit(queue_id, text, prompt) {
                    // It was sent while the change was on its way.
                    self.refuse("That message was sent before your change reached it, so it went as it was.");
                }
                self.queue.save();
                self.send_state();
                Flow::Continue
            }
            RunnerCommand::Interrupt => {
                if self.turn.is_some() {
                    if let Some(waiting) = self.waiting.take() {
                        self.append(waiting.error());
                    }
                    // Stop means stop: a steered message that was waiting for
                    // this turn goes back to the front of the queue.
                    if let Some(message) = self.steer_next.take() {
                        self.queue.push_front(message);
                    }
                    // Octet's own questions are answered no at once: the
                    // tool that asked gives up while the AI is stopped.
                    self.deny_own();
                    self.request_interrupt().await
                } else {
                    Flow::Continue
                }
            }
            RunnerCommand::ForceStop => {
                if let Some(waiting) = self.waiting.take() {
                    self.append(waiting.error());
                }
                if let Some(message) = self.steer_next.take() {
                    self.queue.push_front(message);
                }
                self.interrupt_deadline = None;
                self.deny_own();
                self.approvals.clear();
                self.force_stop_backend().await;
                self.compacting_since = None;
                if self.turn.is_some() {
                    self.close_turn(StopReason::Interrupted, None);
                    self.queue.save();
                    self.send_state();
                } else if self.status.is_busy() {
                    self.status = ThreadStatus::Idle;
                    self.touch();
                    self.send_state();
                }
                Flow::Continue
            }
            RunnerCommand::HelpersBusy { busy } => {
                self.helpers_busy = busy;
                if !busy {
                    return self.pump().await;
                }
                Flow::Continue
            }
            RunnerCommand::AgentNotice { title, text, urgent } => {
                self.append(EventKind::AgentNotice { title, text, urgent });
                Flow::Continue
            }
            RunnerCommand::Ask { id, tool, summary, detail } => {
                if self.turn.is_none() {
                    // Nothing is working that could be waiting for it.
                    self.send(RunnerMessage::Answered { id, decision: ApprovalDecision::Deny });
                    return Flow::Continue;
                }
                if self.approvals.contains(&id) {
                    // Asked again (the engine reconnected): the card is there.
                    return Flow::Continue;
                }
                self.own.insert(id.clone());
                self.record(EventKind::ApprovalRequest { id, tool, summary, detail });
                Flow::Continue
            }
            RunnerCommand::Approve { approval_id, decision } => {
                if !self.approvals.remove(&approval_id) {
                    return Flow::Continue;
                }
                if self.own.remove(&approval_id) {
                    // Octet's own question: the engine acts on the answer.
                    self.append(EventKind::ApprovalResolved { id: approval_id.clone(), decision });
                    self.send(RunnerMessage::Answered { id: approval_id, decision });
                    self.waited();
                    self.send_state();
                    return Flow::Continue;
                }
                if let Some(live) = self.live.as_mut() {
                    if let Err(err) = live.backend.approve(&approval_id, decision).await {
                        self.record(EventKind::Error {
                            message: format!("Could not pass your answer on: {err:#}"),
                            kind: ErrorKind::Backend,
                            lasting: false,
                        });
                    }
                }
                self.append(EventKind::ApprovalResolved { id: approval_id, decision });
                self.waited();
                self.send_state();
                Flow::Continue
            }
            RunnerCommand::Question { id, questions } => {
                if self.turn.is_none() {
                    // Nothing is working that could be waiting for it.
                    let dismissed =
                        RunnerMessage::QuestionAnswered { id, answers: Vec::new(), dismissed: true };
                    self.send(dismissed);
                    return Flow::Continue;
                }
                if self.questions.iter().any(|open| open.id == id) {
                    // Asked again (the engine reconnected): it is there.
                    return Flow::Continue;
                }
                self.own_questions.insert(id.clone());
                self.open_question(id, questions);
                Flow::Continue
            }
            RunnerCommand::Answer { question_id, answers, dismissed } => {
                let Some(at) = self.questions.iter().position(|open| open.id == question_id) else {
                    // Resolved already (the turn ended, or another window
                    // answered first).
                    return Flow::Continue;
                };
                self.questions.remove(at);
                let answers = if dismissed { Vec::new() } else { answers };
                if self.own_questions.remove(&question_id) {
                    // Octet's own: the engine hands the answer to the tool.
                    self.send(RunnerMessage::QuestionAnswered {
                        id: question_id.clone(),
                        answers: answers.clone(),
                        dismissed,
                    });
                } else if let Some(live) = self.live.as_mut() {
                    if let Err(err) = live.backend.answer(&question_id, &answers, dismissed).await {
                        self.record(EventKind::Error {
                            message: format!("Could not pass your answer on: {err:#}"),
                            kind: ErrorKind::Backend,
                            lasting: false,
                        });
                    }
                }
                self.append(EventKind::QuestionResolved { id: question_id, answers, dismissed });
                self.waited();
                self.send_state();
                Flow::Continue
            }
            RunnerCommand::Retire => {
                if self.turn.is_some() || self.background {
                    self.retiring = true;
                    Flow::Continue
                } else {
                    self.retire()
                }
            }
            RunnerCommand::Shutdown => Flow::Exit { handover: false },
            RunnerCommand::Reroute { config, note } => {
                for (key, session) in &config.sessions {
                    self.sessions.entry(key.clone()).or_insert_with(|| session.clone());
                }
                let before = self.config.replace(*config);
                if self.turn.is_some() {
                    self.take_over(before, note).await
                } else {
                    self.pump().await
                }
            }
            RunnerCommand::NoRoute { message } => {
                let Some(waiting) = self.waiting.take() else { return Flow::Continue };
                self.append(waiting.error());
                self.append(EventKind::Info { text: message });
                self.finish_turn(StopReason::Failed, None).await
            }
            RunnerCommand::Rewind { seq, files } => self.rewind(seq, files).await,
            RunnerCommand::Compact => self.compact().await,
            RunnerCommand::Clear => self.clear().await,
            RunnerCommand::Say { text } => {
                self.append(EventKind::Info { text });
                Flow::Continue
            }
            // The engine wants this runner to stay for now: like every
            // command, it started the quiet time again (`touch` above).
            RunnerCommand::Stay => Flow::Continue,
        }
    }

    // ───────────────────────── going back ─────────────────────────

    /// Record the files as they are, before the AI starts on the message
    /// stored at `message_seq`. A folder that is not in a git repository
    /// simply has no checkpoints.
    async fn checkpoint(&mut self, config: &RunnerConfig, message_seq: u64) {
        let dir = work_dir(config);
        let keep_as = format!("{}/{}/c{message_seq}", octet_workspace::CHECKPOINT_REFS, self.thread);
        let message = format!("octet: before message {message_seq}");
        let taken =
            tokio::task::spawn_blocking(move || octet_workspace::snapshot(&dir, &message, &keep_as)).await;
        match taken {
            Ok(Ok(commit)) => self.append(EventKind::Checkpoint { commit, message_seq }),
            Ok(Err(err)) => eprintln!("no checkpoint before message {message_seq}: {err:#}"),
            Err(err) => eprintln!("no checkpoint before message {message_seq}: {err}"),
        }
    }

    /// Tell the windows something that is not part of the conversation.
    fn refuse(&self, message: &str) {
        self.send(RunnerMessage::Event(Event::ephemeral(EventKind::Error {
            message: message.to_string(),
            kind: ErrorKind::Other,
            lasting: false,
        })));
    }

    /// Go back to just before the user message stored at `seq`: undo the
    /// conversation from there on, and put the files back when asked to and
    /// they were recorded. Nothing is removed from the log.
    async fn rewind(&mut self, seq: u64, files: bool) -> Flow {
        if self.turn.is_some() {
            self.refuse("The AI is still working. Wait until it has finished, or stop it first.");
            return Flow::Continue;
        }
        let mut stored = match eventlog::read(&self.paths.events_file(&self.thread), 0) {
            Ok(events) => live(events),
            Err(err) => {
                self.refuse(&format!("Octet could not read this thread's history: {err}"));
                return Flow::Continue;
            }
        };
        let is_point = |event: &Event| {
            event.seq == Some(seq) && matches!(event.kind, EventKind::UserMessage { steer: false, .. })
        };
        if !stored.iter().any(is_point) {
            self.refuse("That is not a message this thread can go back to.");
            return Flow::Continue;
        }
        let recorded = stored.iter().find_map(|event| match &event.kind {
            EventKind::Checkpoint { commit, message_seq } if *message_seq == seq => Some(commit.clone()),
            _ => None,
        });
        // The vendor's own session remembers what is about to be undone, so
        // its program is stopped. It must not be in the files while they are
        // put back: then first. Otherwise only once going back is written
        // down, so that the windows show it without waiting for the program
        // to end (that can take seconds).
        let puts_back = files && recorded.is_some();
        if puts_back {
            self.stop_backend().await;
        }

        let mut restored = false;
        if let (true, Some(commit)) = (files, recorded) {
            let Some(dir) = self.config.as_ref().map(work_dir) else {
                self.refuse("This thread is not ready yet. Try again in a moment.");
                return Flow::Continue;
            };
            // The folder as it is now is recorded first, so nothing is lost.
            let undo = format!("{}/{}/undo", octet_workspace::CHECKPOINT_REFS, self.thread);
            let put_back = tokio::task::spawn_blocking(move || {
                let now = octet_workspace::snapshot(&dir, "octet: before going back", &undo)?;
                octet_workspace::restore(&dir, &commit, &now)
            })
            .await;
            let failed = match put_back {
                Ok(Ok(())) => None,
                Ok(Err(err)) => Some(format!("{err:#}")),
                Err(err) => Some(err.to_string()),
            };
            if let Some(why) = failed {
                self.append(EventKind::Error {
                    message: format!("The files could not be put back, so nothing was undone. ({why})"),
                    kind: ErrorKind::Other,
                    lasting: false,
                });
                self.send_state();
                return Flow::Continue;
            }
            restored = true;
        }

        // Where the program's own conversation can be cut, while what is
        // about to be undone is still there to say. Only with the switch on:
        // the cut rests on an option Claude Code does not document, and off,
        // going back is exactly what it was before (a new conversation that
        // is told what was said).
        let cut = self.keeps_memory().then(|| octet_core::session_cut::at_message(&stored, seq)).flatten();
        let rewound = EventKind::Rewound { to_seq: seq, files: restored };
        self.append(rewound.clone());
        if !puts_back {
            self.stop_backend().await;
        }
        // What is left of the conversation, exactly as a runner started
        // after this would read it from the log.
        stored.push(Event::ephemeral(rewound));
        let Replay { history, usage, seen, answers, .. } = replay(&live(stored));
        self.history = history;
        self.usage = usage;
        self.answers = answers;
        self.forget_sessions();
        // The next message picks the program's conversation up just before
        // that message, inside the program, when it can (written down, so
        // that a runner started later does the same).
        if let Some(cut) = cut {
            self.cut = Cut::of(&cut, &seen);
            self.append(cut);
        }
        Flow::Continue
    }

    /// Compact the conversation: use native in-place compaction where the
    /// backend supports it on an existing session (Claude Code `/compact`,
    /// Codex `thread/compact/start`, API-key `Worker::compact_now`), and
    /// otherwise ask the AI to summarise the conversation concisely before
    /// starting a fresh session from that summary.
    async fn compact(&mut self) -> Flow {
        if self.turn.is_some() {
            self.refuse("The AI is still working. Wait until it has finished, or stop it first.");
            return Flow::Continue;
        }
        let Some(config) = self.config.clone() else {
            self.refuse("The thread has no settings yet.");
            self.send_state();
            return Flow::Continue;
        };
        // Mark the thread as compacting right away so windows show live
        // progress even while the vendor CLI starts up or resumes its session.
        self.status = ThreadStatus::Running;
        self.compacting_since = Some(chrono::Utc::now());
        self.send_state();

        let key = BackendKey::of(&config);
        let profile_dir = config.account.as_ref().and_then(|account| account.profile_dir.clone());
        let own_key = session_key(&config.target.provider, key.account.as_deref());
        let session_key = octet_backend::codex::session_key(
            &config.target.provider,
            key.account.as_deref(),
            profile_dir.as_deref(),
        );
        let has_session = self.live.as_ref().is_some_and(|live| live.key == key)
            || self.sessions.contains_key(&session_key)
            || (session_key != own_key && self.sessions.contains_key(&own_key));

        if has_session {
            if let Ok(true) = self.ensure_backend_for_compact(&config, &key, &session_key, &own_key).await {
                let outcome = match self.live.as_mut() {
                    Some(live) => live.backend.compact().await,
                    None => Ok(CompactOutcome::Unsupported),
                };
                match outcome {
                    Ok(CompactOutcome::Started) => {
                        let session = self.live.as_ref().map(|live| live.session_key.clone());
                        self.status = ThreadStatus::Running;
                        self.compacting_since.get_or_insert_with(chrono::Utc::now);
                        self.turn = Some(Turn {
                            text: String::new(),
                            attachments: Vec::new(),
                            resumed: true,
                            forked: false,
                            resume_at_failed: false,
                            produced: false,
                            retried: false,
                            session,
                            mark: self.history.mark(),
                            message_seq: self.log.last_seq(),
                            pointed: false,
                            compact: Some(CompactMode::Native { emitted: false }),
                            is_human_turn: false,
                        });
                        self.send_state();
                        return Flow::Continue;
                    }
                    Ok(CompactOutcome::Unsupported) => {}
                    Err(err) => {
                        eprintln!("native compact failed, falling back to summary: {err:#}");
                        self.stop_backend().await;
                    }
                }
            }
        }

        self.start_summary_compact(has_session).await
    }

    /// Ensure the current provider's existing session is running so native
    /// compaction (or live-session summarisation) can run against it.
    /// Returns `Ok(true)` when a matching live backend is ready with its
    /// existing conversation resumed.
    async fn ensure_backend_for_compact(
        &mut self,
        config: &RunnerConfig,
        key: &BackendKey,
        session_key: &str,
        own_key: &str,
    ) -> Result<bool> {
        if self.live.as_ref().is_some_and(|live| &live.key == key) {
            return Ok(true);
        }
        let shared = session_key != own_key;
        let resume =
            self.sessions.get(session_key).or_else(|| self.sessions.get(own_key).filter(|_| shared)).cloned();
        let Some(resume) = resume else { return Ok(false) };
        self.stop_backend().await;
        let last_answer = self
            .answers
            .get(session_key)
            .filter(|(session, _)| session == &resume)
            .and_then(|(_, answer)| answer.clone());
        let api = self.api_access(config).await;
        let confine = if api.is_some() { self.confine(config).await } else { None };
        let mcp_servers = self.mcp_servers(config).await;
        let deferred = config.mcp_tool_gateway
            && config.target.provider != octet_backend::provider::CLAUDE.id
            && !octet_backend::provider::is_api(&config.target.provider);
        let (tx, rx) = mpsc::unbounded_channel();
        let backend = Box::pin(octet_backend::spawn(
            SessionConfig {
                cwd: work_dir(config),
                target: config.target.clone(),
                permission: config.permission,
                resume: Some(resume.clone()),
                profile_dir: config.account.as_ref().and_then(|account| account.profile_dir.clone()),
                read_only: config.read_only,
                tools: Some(self.tool_server(config.delegate, deferred)),
                api,
                state_dir: self.paths.thread_dir(&self.thread),
                temp_root: Some(self.paths.program_temp_dir()),
                mcp_servers,
                mcp_launcher: Some(self.mcp_launcher(config)),
                confine,
                guard: Some(octet_backend::Guard {
                    program: octet_core::proc::current_binary(&self.paths),
                    switch: self.paths.guard_off_file(),
                }),
                fork: None,
                last_answer,
                instructions: config.instructions.clone().filter(|text| !text.trim().is_empty()),
                extra_dirs: config.extra_dirs.clone(),
                omit_entrypoint: config.omit_entrypoint,
                auto_compact_percent: config.auto_compact_percent,
                fast_steer: config.fast_steer,
                tool_search_api: config.tool_search_api,
                claude_tool_search: config.claude_tool_search,
                mcp_tool_gateway: config.mcp_tool_gateway,
            },
            tx,
        ))
        .await?;
        self.live = Some(Live { backend, rx, key: key.clone(), session_key: session_key.to_string() });
        while let Some(out) = self.live.as_mut().and_then(|live| live.rx.try_recv().ok()) {
            match out {
                BackendOut::Event(kind) => self.record(kind),
                BackendOut::Notice(kind) => self.notice(kind),
                BackendOut::Background { running } => self.background = running,
                BackendOut::NewConversation => self.forget_live_session(),
                BackendOut::Point { .. } | BackendOut::ForkRefused => {}
                BackendOut::Exited { .. } => {
                    self.live = None;
                    self.background = false;
                    return Ok(false);
                }
            }
        }
        let continued = self.sessions.get(session_key).is_some_and(|kept| same_conversation(kept, &resume));
        Ok(continued)
    }

    /// Last-resort safety net when summarisation fails even on a fresh
    /// session: drop the overflowed vendor session and let the next turn
    /// carry on from recent `History` so the user is never stuck.
    async fn fallback_drop_compact(&mut self) -> Flow {
        self.turn = None;
        self.waiting = None;
        self.limit = None;
        self.interrupt_deadline = None;
        self.stop_backend().await;
        self.append(EventKind::Info {
            text: "Could not summarise the conversation; carrying on from the recent part of it instead."
                .into(),
        });
        self.usage = None;
        self.forget_sessions();
        if self.retiring && !self.background {
            return self.retire();
        }
        self.pump().await
    }

    /// Ask the AI to write a concise summary of the conversation, capturing
    /// its text internally rather than adding a fake turn to the transcript.
    async fn start_summary_compact(&mut self, use_live: bool) -> Flow {
        let mut try_live = use_live;
        loop {
            let prompt = if try_live {
                COMPACT_PROMPT.to_string()
            } else {
                summary_prompt_from_history(&self.history)
            };
            let start = if try_live { Start::Normal } else { Start::Fresh };
            self.status = ThreadStatus::Running;
            self.compacting_since.get_or_insert_with(chrono::Utc::now);
            self.turn = Some(Turn {
                text: prompt.clone(),
                attachments: Vec::new(),
                resumed: try_live,
                forked: false,
                resume_at_failed: false,
                produced: false,
                retried: !try_live,
                session: None,
                mark: self.history.mark(),
                message_seq: self.log.last_seq(),
                pointed: false,
                compact: Some(CompactMode::Summarize {
                    used_live: try_live,
                    captured: String::new(),
                    deltas: String::new(),
                }),
                is_human_turn: false,
            });
            self.send_state();
            match self.dispatch(&prompt, &[], start).await {
                Ok(()) => return Flow::Continue,
                Err(err) => {
                    eprintln!("summary compact dispatch failed: {err:#}");
                    self.stop_backend().await;
                    if try_live && !self.history.is_empty() {
                        try_live = false;
                        continue;
                    }
                    return self.fallback_drop_compact().await;
                }
            }
        }
    }

    /// Complete a compaction turn (`CompactMode::Native` or `CompactMode::Summarize`).
    async fn finish_compact(&mut self, stop: StopReason, usage: Option<Usage>) -> Flow {
        let Some(turn) = self.turn.take() else { return Flow::Continue };
        let Some(mode) = turn.compact else { return Flow::Continue };
        self.waiting = None;
        self.limit = None;
        self.interrupt_deadline = None;
        self.deny_own();
        self.approvals.clear();

        match mode {
            CompactMode::Native { emitted } => {
                match stop {
                    StopReason::Completed => {
                        if !emitted {
                            self.append(EventKind::Compacted { summary: String::new() });
                            self.append(EventKind::Info { text: octet_core::event::COMPACTED_TEXT.into() });
                        }
                        if let Some(session) = turn.session {
                            self.seen.insert(session, self.history.mark());
                        }
                        if usage.is_some() {
                            self.usage = usage;
                        }
                        self.status = ThreadStatus::Idle;
                        self.compacting_since = None;
                        self.touch();
                        self.send_state();
                    }
                    StopReason::Interrupted => {
                        self.append(EventKind::Info { text: "Compaction was stopped.".into() });
                        self.status = ThreadStatus::Idle;
                        self.compacting_since = None;
                        self.touch();
                        self.send_state();
                    }
                    StopReason::Failed => {
                        // Native compaction failed (e.g. session overflowed):
                        // fall back to summarising on a fresh session from
                        // History when we have one, otherwise drop cleanly.
                        if !self.history.is_empty() {
                            self.stop_backend().await;
                            return self.start_summary_compact(false).await;
                        }
                        self.status = ThreadStatus::Error;
                        self.compacting_since = None;
                        self.touch();
                        self.send_state();
                    }
                }
            }
            CompactMode::Summarize { used_live, captured, deltas } => {
                let summary = if !captured.trim().is_empty() {
                    captured.trim().to_string()
                } else {
                    deltas.trim().to_string()
                };
                match stop {
                    StopReason::Completed if !summary.is_empty() => {
                        self.stop_backend().await;
                        self.append(EventKind::Compacted { summary });
                        self.append(EventKind::Info { text: octet_core::event::COMPACTED_TEXT.into() });
                        self.usage = None;
                        self.forget_sessions();
                    }
                    StopReason::Interrupted => {
                        self.append(EventKind::Info { text: "Compaction was stopped.".into() });
                        self.status = ThreadStatus::Idle;
                        self.compacting_since = None;
                        self.touch();
                        self.send_state();
                    }
                    _ => {
                        if used_live && !self.history.is_empty() {
                            // The live session may have been too full to
                            // answer; retry once on a fresh session with
                            // `History`.
                            self.stop_backend().await;
                            return self.start_summary_compact(false).await;
                        }
                        return self.fallback_drop_compact().await;
                    }
                }
            }
        }
        if self.retiring && !self.background {
            return self.retire();
        }
        self.pump().await
    }

    /// Start a new conversation: the vendors' sessions are dropped and the
    /// next message starts a fresh one that is told nothing of what was said
    /// before (`History` forgets it at `Cleared`). The conversation, the
    /// checkpoints and the queue stay as they are.
    async fn clear(&mut self) -> Flow {
        if self.turn.is_some() {
            self.refuse("The AI is still working. Wait until it has finished, or stop it first.");
            return Flow::Continue;
        }
        self.stop_backend().await;
        self.append(EventKind::Cleared);
        // What windows from before `Cleared` show in its place.
        self.append(EventKind::Info { text: octet_core::event::CLEARED_TEXT.into() });
        // The context meter described the session that is now gone.
        self.usage = None;
        self.forget_sessions();
        Flow::Continue
    }

    /// Drop every vendor session of this thread and tell the engine to do
    /// the same. The next message starts fresh ones, briefed from the
    /// conversation as it now stands.
    fn forget_sessions(&mut self) {
        self.sessions.clear();
        self.seen.clear();
        self.cut = None;
        self.deny_own();
        self.approvals.clear();
        self.limit = None;
        self.status = ThreadStatus::Idle;
        self.compacting_since = None;
        self.touch();
        self.send(RunnerMessage::State(RunnerState { reset_sessions: true, ..self.state() }));
    }

    /// The running program did not take over the conversation kept for its
    /// session (`BackendOut::NewConversation`): forget it, so that the start
    /// counts as a new conversation and is briefed. (The engine keeps the
    /// old id until the program names its new one.)
    fn forget_live_session(&mut self) {
        if let Some(live) = self.live.as_ref() {
            self.sessions.remove(&live.session_key);
            self.seen.remove(&live.session_key);
        }
    }

    /// Going back or forking at a point may be cut inside Claude Code's own
    /// conversation (`Settings::claude_keeps_memory`).
    fn keeps_memory(&self) -> bool {
        self.config.as_ref().is_some_and(|config| config.claude_keeps_memory)
    }

    /// The program said where the turn's message stood in its own
    /// conversation: kept with the message, for going back to it later.
    fn note_point(&mut self, session_id: String, before: Option<String>, after: Option<String>) {
        let (Some(turn), Some(live)) = (self.turn.as_mut(), self.live.as_ref()) else { return };
        turn.pointed = true;
        let (key, message_seq) = (live.session_key.clone(), turn.message_seq);
        self.answers.insert(key.clone(), (session_id.clone(), after.clone()));
        self.append(EventKind::SessionPoint { message_seq, key, session_id, before, after });
    }

    /// The program did not pick its own conversation up where it was asked
    /// to (`BackendOut::ForkRefused`): nothing it did was passed on. It
    /// starts a new conversation that is told what was said, as before,
    /// and the thread says so.
    async fn fork_refused(&mut self, text: &str, attachments: &[Attachment]) -> Result<()> {
        self.cut = None;
        self.stop_backend().await;
        self.append(EventKind::Info { text: octet_core::session_cut::FALLBACK.into() });
        if let Some(turn) = self.turn.as_mut() {
            turn.resumed = false;
            turn.forked = false;
            turn.resume_at_failed = false;
        }
        Box::pin(self.dispatch(text, attachments, Start::Fresh)).await
    }

    /// The message could not be written to a program started at a cut: it
    /// had already stopped. Whether it stopped to refuse the cut (its output
    /// says so once it has ended), in which case the turn is told after all,
    /// as for any refusal.
    async fn refused_after_all(&mut self) -> bool {
        let deadline = tokio::time::Instant::now() + REFUSAL_WAIT;
        loop {
            let Some(live) = self.live.as_mut() else { return false };
            let Ok(Some(out)) = tokio::time::timeout_at(deadline, live.rx.recv()).await else { return false };
            match out {
                BackendOut::ForkRefused => return true,
                BackendOut::Event(kind) => self.record(kind),
                BackendOut::Notice(kind) => self.notice(kind),
                BackendOut::Background { running } => self.background = running,
                BackendOut::NewConversation => self.forget_live_session(),
                BackendOut::Point { .. } => {}
                BackendOut::Exited { .. } => {
                    self.live = None;
                    self.background = false;
                    return false;
                }
            }
        }
    }

    /// The thread's effort is all that changed, and the running program
    /// took the new one without starting again.
    async fn effort_taken(&mut self, key: &BackendKey) -> bool {
        let Some(live) = self.live.as_mut() else { return false };
        let mut same = live.key.clone();
        same.target.effort = key.target.effort.clone();
        if same != *key || live.key.target.effort == key.target.effort {
            return false;
        }
        if !live.backend.set_effort(key.target.effort.as_deref()).await {
            return false;
        }
        live.key = key.clone();
        true
    }

    /// The account in use ran out in the middle of a turn: stop the vendor
    /// CLI and ask the engine what to carry on with.
    async fn ask_route(&mut self) -> Flow {
        let limit = self.limit.take().unwrap_or_default();
        self.stop_backend().await;
        self.deny_own();
        self.approvals.clear();
        self.status = ThreadStatus::Running;
        self.waiting = Some(Waiting {
            account: self.config.as_ref().and_then(|config| config.account.as_ref()).map(|a| a.id.clone()),
            message: limit.0,
            lasting: limit.1,
            deadline: Instant::now() + ROUTE_ANSWER,
        });
        self.send_exhausted();
        self.send_state();
        Flow::Continue
    }

    fn send_exhausted(&self) {
        if let Some(waiting) = &self.waiting {
            self.send(RunnerMessage::Exhausted {
                account: waiting.account.clone(),
                message: waiting.message.clone(),
            });
        }
    }

    /// Carry the turn that is under way on with the model and account the
    /// engine just chose.
    async fn take_over(&mut self, before: Option<RunnerConfig>, note: String) -> Flow {
        let Some(config) = self.config.clone() else { return Flow::Continue };
        self.waiting = None;
        self.limit = None;
        self.stop_backend().await;
        self.interrupt_deadline = None;
        self.deny_own();
        self.approvals.clear();

        self.append(EventKind::Info { text: note });
        let account_of = |config: &RunnerConfig| config.account.as_ref().map(|account| account.id.clone());
        if before.as_ref().map(|before| &before.target) != Some(&config.target) {
            self.append(EventKind::TargetChanged { target: config.target.clone() });
        }
        if before.as_ref().and_then(account_of) != account_of(&config) {
            self.append(EventKind::AccountChanged { account: account_of(&config) });
        }
        self.status = ThreadStatus::Running;

        let mark = self.history.mark();
        let Some(turn) = self.turn.as_mut() else { return Flow::Continue };
        // When nothing had been done yet, this is no different from the user
        // sending the message to the new model in the first place.
        let start = if turn.produced || turn.mark != mark { Start::Takeover } else { Start::Normal };
        turn.resumed = false;
        turn.produced = false;
        turn.retried = false;
        let (text, attachments) = (turn.text.clone(), turn.attachments.clone());
        if let Err(err) = self.dispatch(&text, &attachments, start).await {
            self.record(backend_error(&err));
            return self.finish_turn(StopReason::Failed, None).await;
        }
        self.send_state();
        Flow::Continue
    }

    /// For an API-key account: its key, read from where the window that
    /// added the account stored it, and the address of its service. The key
    /// goes from here to the backend and nowhere else.
    async fn api_access(&self, config: &RunnerConfig) -> Option<ApiAccess> {
        let account = config.account.as_ref()?;
        if !octet_backend::provider::is_api(&config.target.provider) {
            return None;
        }
        let (paths, id) = (self.paths.clone(), account.id.clone());
        // (Off the loop: the key store of the system may take a moment.)
        let key = tokio::task::spawn_blocking(move || octet_accounts::secrets::api_key(&paths, &id))
            .await
            .ok()
            .flatten()
            .unwrap_or_default();
        Some(ApiAccess { key, base_url: account.base_url.clone() })
    }

    /// The user's own tool servers this thread's AI is offered: read from
    /// their files each time a backend starts (they may hold secrets, so
    /// the engine never sends them; it only says which are switched off and
    /// whether the project's own are allowed).
    async fn mcp_servers(&self, config: &RunnerConfig) -> Vec<octet_backend::McpServer> {
        let (paths, config) = (self.paths.clone(), config.clone());
        tokio::task::spawn_blocking(move || offered_servers(&paths, &config)).await.unwrap_or_default()
    }

    /// How a vendor's program starts those of them that are programs:
    /// through this same `octet`, which reads the entry from its file.
    fn mcp_launcher(&self, config: &RunnerConfig) -> octet_backend::McpLauncher {
        octet_backend::McpLauncher {
            command: octet_core::proc::current_binary(&self.paths),
            home: self.paths.root().to_path_buf(),
            project_dir: config.project_dir.clone(),
        }
    }

    /// How the commands of Octet's own agent are held to the folder the
    /// thread works in. `None` where that cannot be done, which the thread
    /// then says, once: Octet does not pretend.
    async fn confine(&mut self, config: &RunnerConfig) -> Option<octet_backend::Confine> {
        let cwd = work_dir(config);
        let (launcher, scratch) = (
            octet_core::proc::current_binary(&self.paths),
            self.paths.root().join("sandbox").join(&self.thread),
        );
        // Built the one way the engine builds them for a command with
        // secrets (`octet_backend::Confine::build`).
        let made = tokio::task::spawn_blocking(move || {
            octet_backend::Confine::build(launcher, scratch, &cwd, octet_workspace::git_dir)
        })
        .await
        .unwrap_or_else(|err| Err(err.to_string()));
        match made {
            Ok(confine) => Some(confine),
            Err(why) => {
                if !self.said_unheld {
                    self.said_unheld = true;
                    self.record(EventKind::Info { text: unheld_notice(&why) });
                }
                None
            }
        }
    }

    /// Show something from the backend that is not part of the conversation:
    /// it reaches the open windows and is not stored.
    fn notice(&self, kind: EventKind) {
        self.send(RunnerMessage::Event(Event::ephemeral(kind)));
    }

    /// Octet's own tools for the AI. Every thread gets them; `delegate`
    /// says whether starting sub-agents is among them. (It is always said
    /// one way or the other: a tool server started without it was started
    /// by a runner from before skills, which only ever meant "yes".)
    /// When `deferred` is true, appends `--deferred` so non-core Octet tools
    /// are loaded on demand via `tool_search` / `tool_call`.
    fn tool_server(&self, delegate: bool, deferred: bool) -> ToolServer {
        let mut args = vec![
            "__mcp".into(),
            "--thread".into(),
            self.thread.clone(),
            "--home".into(),
            self.paths.root().to_string_lossy().into_owned(),
            "--delegate".into(),
            delegate.to_string(),
        ];
        if deferred {
            args.push("--deferred".into());
        }
        ToolServer {
            command: octet_core::proc::current_binary(&self.paths),
            args,
            config_file: self.paths.thread_dir(&self.thread).join("tools.json"),
        }
    }

    async fn steer(&mut self, message: Message) -> Flow {
        if message.from_thread.is_some()
            && self
                .turn
                .as_ref()
                .is_some_and(|turn| turn.is_human_turn || self.status == ThreadStatus::WaitingApproval)
        {
            // Never interrupt or mid-turn hijack an active human turn (or a
            // turn waiting for the person's approval/answer): queue the
            // inter-thread message politely until the turn finishes.
            self.queue.push(message);
            self.queue.save();
            self.send_state();
            return Flow::Continue;
        }
        self.paused = false;
        if self.turn.is_none() {
            // Nothing is running, so "now" simply means next.
            self.queue.push_front(message);
            return self.pump().await;
        }
        if self.turn.as_ref().is_some_and(|turn| turn.compact.is_some()) {
            // Never inject a user message into a compaction turn: queue it
            // right behind compaction so it runs immediately afterwards.
            self.queue.push_front(message);
            self.queue.save();
            self.send_state();
            return Flow::Continue;
        }
        let outcome = match self.live.as_mut() {
            Some(live) => live
                .backend
                .steer(message.for_ai(), &message.attachments)
                .await
                .unwrap_or(SteerOutcome::Unsupported),
            None => SteerOutcome::Unsupported,
        };
        match outcome {
            SteerOutcome::Injected => {
                if message.from_thread.is_none() {
                    if let Some(turn) = self.turn.as_mut() {
                        turn.is_human_turn = true;
                    }
                }
                self.append(EventKind::UserMessage {
                    text: message.text,
                    steer: true,
                    attachments: message.attachments,
                    by_octet: false,
                    from_thread: message.from_thread,
                    from_title: message.from_title,
                });
                self.queue.save();
                self.send_state();
                Flow::Continue
            }
            SteerOutcome::Unsupported => {
                // This backend cannot take input mid-turn: stop the turn and
                // send the message the moment it has stopped.
                if let Some(previous) = self.steer_next.replace(message) {
                    self.queue.push_front(previous);
                }
                self.request_interrupt().await
            }
        }
    }

    async fn request_interrupt(&mut self) -> Flow {
        let asked = match self.live.as_mut() {
            Some(live) => live.backend.interrupt().await.is_ok(),
            None => false,
        };
        if asked {
            self.interrupt_deadline.get_or_insert(Instant::now() + INTERRUPT_GRACE);
            self.queue.save();
            self.send_state();
            Flow::Continue
        } else {
            self.stop_backend().await;
            self.finish_turn(StopReason::Interrupted, None).await
        }
    }

    // ───────────────────────── output from the vendor CLI ─────────────────────────

    async fn on_backend(&mut self, out: BackendOut) -> Flow {
        match out {
            BackendOut::Event(EventKind::TurnCompleted { stop, usage }) => {
                if self.turn.as_ref().is_some_and(|turn| turn.compact.is_some()) {
                    return self.finish_compact(stop, usage).await;
                }
                if stop == StopReason::Failed
                    && self.turn.as_ref().is_some_and(|turn| turn.resume_at_failed && !turn.retried)
                {
                    let (text, attachments) = {
                        let turn = self.turn.as_mut().unwrap();
                        turn.retried = true;
                        turn.forked = false;
                        turn.resume_at_failed = false;
                        (turn.text.clone(), turn.attachments.clone())
                    };
                    return match Box::pin(self.fork_refused(&text, &attachments)).await {
                        Ok(()) => Flow::Continue,
                        Err(err) => {
                            self.record(backend_error(&err));
                            self.finish_turn(StopReason::Failed, None).await
                        }
                    };
                }
                if stop == StopReason::Failed && self.can_ask_route() {
                    return self.ask_route().await;
                }
                self.flush_limit();
                self.finish_turn(stop, usage).await
            }
            BackendOut::Event(kind) => {
                if self.turn.as_ref().is_some_and(|turn| turn.compact.is_some()) {
                    self.record_compact_event(kind).await;
                    return Flow::Continue;
                }
                self.record(kind);
                Flow::Continue
            }
            BackendOut::Notice(kind) => {
                self.notice(kind);
                Flow::Continue
            }
            BackendOut::NewConversation => {
                self.forget_live_session();
                Flow::Continue
            }
            BackendOut::Point { session_id, before, after } => {
                if !self.turn.as_ref().is_some_and(|turn| turn.compact.is_some()) {
                    self.note_point(session_id, before, after);
                }
                Flow::Continue
            }
            BackendOut::ForkRefused => {
                let Some(turn) = self.turn.as_ref() else {
                    self.stop_backend().await;
                    return Flow::Continue;
                };
                let (text, attachments) = (turn.text.clone(), turn.attachments.clone());
                match Box::pin(self.fork_refused(&text, &attachments)).await {
                    Ok(()) => Flow::Continue,
                    Err(err) => {
                        self.record(backend_error(&err));
                        self.finish_turn(StopReason::Failed, None).await
                    }
                }
            }
            BackendOut::Background { running } => {
                if self.background != running {
                    self.background = running;
                    // When the list empties, the quiet time starts from now.
                    self.touch();
                    self.send_state();
                    if !self.background && self.retiring && self.turn.is_none() {
                        return self.retire();
                    }
                }
                Flow::Continue
            }
            BackendOut::Exited { error } => {
                self.live = None;
                // What it ran in the background went with it.
                let was_background = std::mem::replace(&mut self.background, false);
                if self.turn.as_ref().is_some_and(|turn| turn.compact.is_some()) {
                    return self.finish_compact(StopReason::Failed, None).await;
                }
                if self.can_ask_route() {
                    return self.ask_route().await;
                }
                self.flush_limit();
                let Some(turn) = self.turn.as_mut() else {
                    if was_background {
                        self.send_state();
                        if self.retiring {
                            return self.retire();
                        }
                    }
                    return Flow::Continue;
                };
                if turn.forked
                    && !turn.produced
                    && !turn.retried
                    && (turn.resume_at_failed || error.as_deref().is_some_and(is_resume_at_error))
                {
                    turn.retried = true;
                    turn.forked = false;
                    turn.resume_at_failed = false;
                    let (text, attachments) = (turn.text.clone(), turn.attachments.clone());
                    match Box::pin(self.fork_refused(&text, &attachments)).await {
                        Ok(()) => return Flow::Continue,
                        Err(err) => self.record(backend_error(&err)),
                    }
                } else if turn.resumed && !turn.produced && !turn.retried {
                    // The vendor could not pick its session up again (it may
                    // have been cleaned away). Start a fresh one and brief it.
                    turn.retried = true;
                    let (text, attachments) = (turn.text.clone(), turn.attachments.clone());
                    match self.dispatch(&text, &attachments, Start::Fresh).await {
                        Ok(()) => return Flow::Continue,
                        Err(err) => self.record(backend_error(&err)),
                    }
                } else {
                    let message = error.unwrap_or_else(|| "The AI's program stopped unexpectedly.".into());
                    self.record(EventKind::Error { message, kind: ErrorKind::Backend, lasting: false });
                }
                self.finish_turn(StopReason::Failed, None).await
            }
        }
    }

    /// Handle events emitted by a backend while a compaction turn is running:
    /// capture the AI's summary text silently without polluting the visible
    /// conversation, and automatically decline any unexpected tool/question
    /// prompts so compaction never stalls.
    async fn record_compact_event(&mut self, kind: EventKind) {
        let Some(turn) = self.turn.as_mut() else { return };
        let Some(mode) = turn.compact.as_mut() else { return };
        match mode {
            CompactMode::Native { emitted } => match kind {
                EventKind::Compacted { .. } => {
                    *emitted = true;
                    self.record(kind);
                }
                EventKind::AssistantDelta { .. }
                | EventKind::AssistantMessage { .. }
                | EventKind::ReasoningDelta { .. }
                | EventKind::Reasoning { .. }
                | EventKind::ToolCall { .. }
                | EventKind::ToolResult { .. } => {
                    turn.produced = true;
                }
                EventKind::ApprovalRequest { id, .. } => {
                    if let Some(live) = self.live.as_mut() {
                        let _ = live.backend.approve(&id, ApprovalDecision::Deny).await;
                    }
                }
                EventKind::QuestionRequest { id, .. } => {
                    if let Some(live) = self.live.as_mut() {
                        let _ = live.backend.answer(&id, &[], true).await;
                    }
                }
                other => self.record(other),
            },
            CompactMode::Summarize { captured, deltas, .. } => match kind {
                EventKind::AssistantDelta { text } => {
                    turn.produced = true;
                    deltas.push_str(&text);
                }
                EventKind::AssistantMessage { text } => {
                    turn.produced = true;
                    let trimmed = text.trim();
                    if !trimmed.is_empty() {
                        if !captured.is_empty() {
                            captured.push_str("\n\n");
                        }
                        captured.push_str(trimmed);
                    }
                }
                EventKind::ReasoningDelta { .. }
                | EventKind::Reasoning { .. }
                | EventKind::ToolCall { .. }
                | EventKind::ToolResult { .. } => {
                    turn.produced = true;
                }
                EventKind::ApprovalRequest { id, .. } => {
                    if let Some(live) = self.live.as_mut() {
                        let _ = live.backend.approve(&id, ApprovalDecision::Deny).await;
                    }
                }
                EventKind::QuestionRequest { id, .. } => {
                    if let Some(live) = self.live.as_mut() {
                        let _ = live.backend.answer(&id, &[], true).await;
                    }
                }
                EventKind::BackendSession { .. }
                | EventKind::RateLimit { .. }
                | EventKind::UsageWindows { .. }
                | EventKind::Plan { .. } => self.record(kind),
                // Errors during a summary attempt are handled in `finish_compact`
                // (which retries on a fresh session or falls back cleanly).
                _ => {}
            },
        }
    }

    /// A limit was hit in a turn that may be carried on elsewhere, and the
    /// user has not asked for it to stop.
    fn can_ask_route(&self) -> bool {
        self.turn.as_ref().is_some_and(|turn| turn.compact.is_none())
            && self.limit.is_some()
            && self.interrupt_deadline.is_none()
    }

    /// The held-back limit message turned out to be an ordinary error.
    fn flush_limit(&mut self) {
        if let Some((message, lasting)) = self.limit.take() {
            self.append(EventKind::Error { message, kind: ErrorKind::Limit, lasting });
        }
    }

    /// Store and forward one event from the backend, updating live state.
    fn record(&mut self, kind: EventKind) {
        if kind.is_ephemeral() {
            if let Some(turn) = self.turn.as_mut() {
                turn.produced = true;
            }
            self.send(RunnerMessage::Event(Event::ephemeral(kind)));
            return;
        }
        if let EventKind::Error { message, .. } = &kind {
            if let Some(turn) = self.turn.as_mut() {
                if turn.forked && !turn.produced && !turn.retried && is_resume_at_error(message) {
                    turn.resume_at_failed = true;
                    return;
                }
            }
        }
        if let EventKind::Error { kind: ErrorKind::Limit, message, lasting } = &kind {
            // With a list of models or accounts to fall back on, running out
            // is not an error yet: wait and see how the turn ends.
            if self.turn.is_some() && self.config.as_ref().is_some_and(|config| config.reroute) {
                self.limit = Some((message.clone(), *lasting));
                return;
            }
        }
        let mut state_changed = false;
        match &kind {
            EventKind::Unknown => return,
            EventKind::BackendSession { session_id, .. } => {
                let Some(live) = self.live.as_ref() else { return };
                // An account that carries the shared conversation on names
                // it in the log all the same, once, so that a later runner
                // knows that the account shares (see `Shared`).
                let newly_shared = session_id.starts_with(SHARED_PREFIX)
                    && live
                        .key
                        .account
                        .as_ref()
                        .is_some_and(|account| !self.shared.accounts.contains(account));
                if newly_shared {
                    self.shared.accounts.extend(live.key.account.clone());
                }
                let known = self.sessions.get(&live.session_key) == Some(session_id);
                if known && !newly_shared {
                    return;
                }
                if !known {
                    self.sessions.insert(live.session_key.clone(), session_id.clone());
                    state_changed = true;
                }
            }
            EventKind::ApprovalRequest { id, .. } => {
                self.approvals.insert(id.clone());
                self.status = ThreadStatus::WaitingApproval;
                state_changed = true;
            }
            // The program's own question with choices.
            EventKind::QuestionRequest { .. } => {
                let EventKind::QuestionRequest { id, questions } = kind else { unreachable!() };
                if !self.questions.iter().any(|open| open.id == id) {
                    self.open_question(id, questions);
                }
                return;
            }
            EventKind::AssistantMessage { .. } | EventKind::Reasoning { .. } | EventKind::ToolCall { .. } => {
                if let Some(turn) = self.turn.as_mut() {
                    turn.produced = true;
                }
            }
            _ => {}
        }
        self.append(kind);
        if state_changed {
            self.send_state();
        }
    }

    // ───────────────────────── turns ─────────────────────────

    /// Start the next piece of work if nothing is running, then report state.
    async fn pump(&mut self) -> Flow {
        while self.turn.is_none() && !self.paused && self.config.is_some() {
            let (message, steer) = match self.steer_next.take() {
                Some(message) => (message, true),
                None => {
                    if self.helpers_busy && self.queue.front_waits_for_helpers() {
                        break;
                    }
                    match self.queue.pop_front() {
                        Some(message) => (message, false),
                        None => break,
                    }
                }
            };
            self.begin_turn(message, steer).await;
        }
        self.queue.save();
        self.send_state();
        Flow::Continue
    }

    async fn begin_turn(&mut self, message: Message, steer: bool) {
        let Some(config) = self.config.clone() else { return };
        // The conversation shows what the user typed; the AI is given what
        // that was written out as, when it was (a `/command`, a `/skill`).
        let text = message.for_ai().to_string();
        let attachments = message.attachments;
        let is_human_turn = !message.by_octet && message.from_thread.is_none();
        self.append(EventKind::UserMessage {
            text: message.text,
            steer,
            attachments: attachments.clone(),
            by_octet: message.by_octet,
            from_thread: message.from_thread,
            from_title: message.from_title,
        });
        let message_seq = self.log.last_seq();
        self.append(EventKind::TurnStarted {
            target: config.target.clone(),
            account: config.account.as_ref().map(|account| account.id.clone()),
        });
        self.status = ThreadStatus::Running;
        self.turn = Some(Turn {
            text: text.clone(),
            attachments: attachments.clone(),
            resumed: false,
            forked: false,
            resume_at_failed: false,
            produced: false,
            retried: false,
            session: None,
            mark: self.history.mark(),
            message_seq,
            pointed: false,
            compact: None,
            is_human_turn,
        });
        self.queue.save();
        self.send_state();
        // A message that was steered into work already under way belongs to
        // the turn before it and gets no checkpoint of its own.
        if config.checkpoints && !steer {
            self.checkpoint(&config, message_seq).await;
        }
        if let Err(err) = self.dispatch(&text, &attachments, Start::Normal).await {
            self.record(backend_error(&err));
            self.close_turn(StopReason::Failed, None);
        }
    }

    /// Hand the message to the vendor CLI, starting or restarting it when the
    /// model, account, permission mode or working folder changed since the
    /// last turn.
    async fn dispatch(&mut self, text: &str, attachments: &[Attachment], start: Start) -> Result<()> {
        let config = self.config.clone().ok_or_else(|| anyhow!("the thread has no settings yet"))?;
        let key = BackendKey::of(&config);
        let fresh = start != Start::Normal;
        // A cut (after going back, in a fork) is for the first start after
        // it, of a message of the user's. One at a point counts only while
        // the switch is on (it may have been switched off since): without
        // it, the program starts anew and is told, as before, and nothing
        // is said of a cut that was never tried.
        let keeps_memory = self.keeps_memory();
        let cut = self.cut.take().filter(|cut| start == Start::Normal && (cut.whole || keeps_memory));
        let changed = self.live.as_ref().is_some_and(|live| live.key != key);
        // Only the effort changed: a program that can take it running keeps going.
        let kept = changed && !fresh && self.effort_taken(&key).await;
        if fresh || (changed && !kept) {
            self.stop_backend().await;
        }

        let mut prompt = text.to_string();
        // Started here at a cut (it may still refuse it).
        let mut forked = false;
        if self.live.is_none() {
            let profile_dir = config.account.as_ref().and_then(|account| account.profile_dir.clone());
            let own_key = session_key(&config.target.provider, key.account.as_deref());
            let session_key = octet_backend::codex::session_key(
                &config.target.provider,
                key.account.as_deref(),
                profile_dir.as_deref(),
            );
            // A Codex account that shares its conversations: the thread's
            // conversation is the one its Codex accounts share, or (kept
            // from before the account shared) the account's own.
            let shared = session_key != own_key;
            let account_id = key.account.clone();
            // With the switch off, the conversation is carried on only by
            // the account that had it last; another is told what was said.
            let elsewhere = self.shared.last.as_ref().is_some_and(|last| Some(last) != account_id.as_ref());
            let hand_over = config.codex_shared || !elsewhere;
            // Another of the sharing accounts takes over the turn its
            // conversation was doing: it carries on in that conversation
            // (or, when that cannot be reopened, is told what was said, as
            // in any takeover).
            let in_place = start == Start::Takeover
                && shared
                && hand_over
                && self.turn.as_ref().and_then(|turn| turn.session.as_deref()) == Some(session_key.as_str())
                && self.sessions.contains_key(&session_key);
            if fresh && !in_place {
                for key in [&session_key, &own_key] {
                    self.sessions.remove(key);
                    self.seen.remove(key);
                }
            }
            // The program's own conversation, picked up at the cut: only
            // when all of it is known; otherwise it is told, and that is said.
            let native =
                match cut.filter(|cut| cut.key == session_key && !self.sessions.contains_key(&session_key)) {
                    Some(Cut { session_id: Some(session), at, whole, seen: Some(seen), .. })
                        if whole || at.is_some() =>
                    {
                        Some((session, at, whole, seen))
                    }
                    Some(_) => {
                        self.append(EventKind::Info { text: octet_core::session_cut::FALLBACK.into() });
                        None
                    }
                    None => None,
                };
            let resume = match &native {
                Some((session, ..)) => Some(session.clone()),
                None if shared && !hand_over => None,
                None => self
                    .sessions
                    .get(&session_key)
                    .or_else(|| self.sessions.get(&own_key).filter(|_| shared))
                    .cloned(),
            };
            // How much of the thread that conversation has seen.
            let seen_key = if shared && !self.seen.contains_key(&session_key) {
                own_key.clone()
            } else {
                session_key.clone()
            };
            let fork = native.as_ref().map(|(_, at, whole, _)| octet_backend::SessionFork {
                session_id: octet_core::new_uuid(),
                at: if *whole { None } else { at.clone() },
            });
            let last_answer = match &native {
                Some((_, at, ..)) => at.clone(),
                None => self
                    .answers
                    .get(&session_key)
                    .filter(|(session, _)| Some(session) == resume.as_ref())
                    .and_then(|(_, answer)| answer.clone()),
            };
            let api = self.api_access(&config).await;
            let confine = if api.is_some() { self.confine(&config).await } else { None };
            let mcp_servers = self.mcp_servers(&config).await;
            let deferred = config.mcp_tool_gateway
                && config.target.provider != octet_backend::provider::CLAUDE.id
                && !octet_backend::provider::is_api(&config.target.provider);
            let (tx, rx) = mpsc::unbounded_channel();
            let backend = match Box::pin(octet_backend::spawn(
                SessionConfig {
                    cwd: work_dir(&config),
                    target: config.target.clone(),
                    permission: config.permission,
                    resume: resume.clone(),
                    profile_dir: config.account.as_ref().and_then(|account| account.profile_dir.clone()),
                    read_only: config.read_only,
                    tools: Some(self.tool_server(config.delegate, deferred)),
                    api,
                    state_dir: self.paths.thread_dir(&self.thread),
                    temp_root: Some(self.paths.program_temp_dir()),
                    mcp_servers,
                    mcp_launcher: Some(self.mcp_launcher(&config)),
                    confine,
                    guard: Some(octet_backend::Guard {
                        program: octet_core::proc::current_binary(&self.paths),
                        switch: self.paths.guard_off_file(),
                    }),
                    fork,
                    last_answer,
                    instructions: config.instructions.clone().filter(|text| !text.trim().is_empty()),
                    extra_dirs: config.extra_dirs.clone(),
                    omit_entrypoint: config.omit_entrypoint,
                    auto_compact_percent: config.auto_compact_percent,
                    fast_steer: config.fast_steer,
                    tool_search_api: config.tool_search_api,
                    claude_tool_search: config.claude_tool_search,
                    mcp_tool_gateway: config.mcp_tool_gateway,
                },
                tx,
            ))
            .await
            {
                Ok(backend) => backend,
                Err(_) if native.is_some() => return Box::pin(self.fork_refused(text, attachments)).await,
                Err(err) => return Err(err),
            };
            self.live = Some(Live { backend, rx, key, session_key: session_key.clone() });
            forked = native.is_some();
            if let Some(turn) = self.turn.as_mut() {
                turn.forked = forked;
            }

            // Some backends name their session straight away; take that in
            // before deciding whether the model already knows the conversation.
            let mut refused = false;
            while let Some(out) = self.live.as_mut().and_then(|live| live.rx.try_recv().ok()) {
                match out {
                    BackendOut::Event(kind) => self.record(kind),
                    BackendOut::Notice(kind) => self.notice(kind),
                    BackendOut::Background { running } => self.background = running,
                    // The kept conversation was not handed over: this one is
                    // new, and is told what was said (below).
                    BackendOut::NewConversation => self.forget_live_session(),
                    // (Only at the end of a turn.)
                    BackendOut::Point { .. } => {}
                    BackendOut::ForkRefused => {
                        refused = true;
                        break;
                    }
                    BackendOut::Exited { error } => {
                        self.live = None;
                        self.background = false;
                        if forked && error.as_deref().is_some_and(is_resume_at_error) {
                            refused = true;
                            break;
                        }
                        bail!(
                            error.unwrap_or_else(|| "The AI's program stopped as soon as it started.".into())
                        );
                    }
                }
            }
            if refused {
                return Box::pin(self.fork_refused(text, attachments)).await;
            }
            // Picked up at the cut, it has seen the conversation as far as
            // its own conversation went, and is told what came after.
            if let Some((.., seen)) = &native {
                self.seen.insert(session_key.clone(), *seen);
            }
            // (The program names the conversation it opened as soon as it
            // has: the same as the one asked for, or another.)
            let continued = native.is_some()
                || resume.as_ref().is_some_and(|resume| {
                    self.sessions.get(&session_key).is_some_and(|kept| same_conversation(kept, resume))
                });
            if let Some(turn) = self.turn.as_mut() {
                turn.resumed = continued;
            }
            if shared {
                let account = account_id;
                if continued && elsewhere {
                    let label = config
                        .account
                        .as_ref()
                        .and_then(|account| account.label.clone())
                        .unwrap_or_else(|| "another account".into());
                    self.append(EventKind::Info { text: carried_over(&label) });
                }
                self.shared.last = account;
            }
            let compacting = self.turn.as_ref().is_some_and(|turn| turn.compact.is_some());
            if compacting {
                if !continued {
                    // Fresh session during summary compaction: include every
                    // message in `History` (unlike `handoff`, which omits the
                    // newest user message because `begin_turn` already pushed it).
                    prompt = summary_prompt_from_history(&self.history);
                }
            } else {
                let briefing = match start {
                    // The same conversation: only the request to carry on with.
                    Start::Takeover if in_place && continued => Some(history::carry_on_here()),
                    Start::Takeover => Some(self.history.takeover()),
                    // A session that sat out part of the conversation, because
                    // another model or account had it, is told what it missed.
                    _ if continued => self.seen.get(&seen_key).and_then(|seen| self.history.handoff(*seen)),
                    _ => self.history.handoff(0),
                };
                if let Some(briefing) = briefing {
                    prompt = format!("{briefing}{text}");
                }
            }
            // A session that starts fresh knows nothing of Octet's standing
            // instructions (working rules, project notes, skills) yet, unless
            // its program took them as its system prompt (Antigravity).
            let in_system_prompt = self.live.as_ref().is_some_and(|live| live.backend.takes_instructions());
            if let Some(instructions) =
                config.instructions.as_deref().filter(|_| !continued && !in_system_prompt)
            {
                if !instructions.trim().is_empty() {
                    prompt = format!("{}{prompt}", history::standing(instructions));
                }
            }
        }
        if let (Some(turn), Some(live)) = (self.turn.as_mut(), self.live.as_ref()) {
            turn.session = Some(live.session_key.clone());
        }
        let sent = match self.live.as_mut() {
            Some(live) => live.backend.send(&prompt, attachments).await,
            None => bail!("the AI's program is not running"),
        };
        match sent {
            // A refusal that stops the program can come before the message
            // reaches it (an option it does not know): told all the same.
            Err(_) if forked && self.refused_after_all().await => {
                Box::pin(self.fork_refused(text, attachments)).await
            }
            sent => sent,
        }
    }

    async fn finish_turn(&mut self, stop: StopReason, usage: Option<Usage>) -> Flow {
        if self.turn.is_none() {
            return Flow::Continue;
        }
        if self.turn.as_ref().is_some_and(|turn| turn.compact.is_some()) {
            return self.finish_compact(stop, usage).await;
        }
        self.close_turn(stop, usage);
        if self.retiring && !self.background {
            return self.retire();
        }
        self.pump().await
    }

    fn close_turn(&mut self, stop: StopReason, usage: Option<Usage>) {
        if let Some(turn) = self.turn.take() {
            if let Some(session) = turn.session {
                // It did not say where it ended (it died half-way): its
                // conversation's last answer is no longer known.
                if !turn.pointed {
                    self.answers.remove(&session);
                }
                self.seen.insert(session, self.history.mark());
            }
        }
        self.waiting = None;
        self.limit = None;
        self.interrupt_deadline = None;
        self.deny_own();
        self.approvals.clear();
        if let Some(mut next_usage) = usage.clone() {
            if let Some(prev) = &self.usage {
                if next_usage.context_used.is_none() {
                    next_usage.context_used = prev.context_used;
                }
                if next_usage.context_window.is_none() {
                    next_usage.context_window = prev.context_window;
                }
            }
            self.usage = Some(next_usage);
        }
        self.append(EventKind::TurnCompleted { stop, usage });
        self.status = if stop == StopReason::Failed { ThreadStatus::Error } else { ThreadStatus::Idle };
        self.compacting_since = None;
        let carry_on = match stop {
            StopReason::Completed => true,
            // Interrupted on purpose, to make room for a steered message.
            StopReason::Interrupted => self.steer_next.is_some(),
            StopReason::Failed => false,
        };
        if !carry_on {
            if let Some(message) = self.steer_next.take() {
                self.queue.push_front(message);
            }
            self.paused = !self.queue.is_empty();
        }
        self.touch();
    }

    fn retire(&mut self) -> Flow {
        if let Some(message) = self.steer_next.take() {
            self.queue.push_front(message);
        }
        Flow::Exit { handover: !self.queue.is_empty() && !self.paused }
    }

    // ───────────────────────── timers ─────────────────────────

    fn touch(&mut self) {
        self.idle_since = Instant::now();
        self.idle_asked = false;
    }

    /// When this runner asks to leave because it is quiet (or, once it has
    /// asked, leaves without an answer). Never while a turn runs (an open
    /// question is part of its turn). While messages are held in the queue,
    /// or the vendor program runs something in the background, only after
    /// `LINGER_LIMIT` without anything happening.
    fn idle_deadline(&self) -> Option<Instant> {
        if self.turn.is_some() || self.steer_next.is_some() {
            return None;
        }
        let quiet = if self.idle_asked {
            IDLE_ANSWER
        } else if self.background || !self.queue.is_empty() {
            LINGER_LIMIT
        } else {
            self.idle_timeout
        };
        Some(self.idle_since + quiet)
    }

    fn next_wait(&self) -> Duration {
        let now = Instant::now();
        [self.interrupt_deadline, self.idle_deadline(), self.waiting.as_ref().map(|waiting| waiting.deadline)]
            .into_iter()
            .flatten()
            .map(|deadline| deadline.saturating_duration_since(now))
            .min()
            .unwrap_or(Duration::from_secs(3600))
            .max(Duration::from_millis(20))
    }

    async fn on_tick(&mut self) -> Flow {
        let now = Instant::now();
        if self.waiting.as_ref().is_some_and(|waiting| now >= waiting.deadline) {
            // Nobody said where to carry on: it stops here after all.
            if let Some(waiting) = self.waiting.take() {
                self.append(waiting.error());
            }
            return self.finish_turn(StopReason::Failed, None).await;
        }
        if self.turn.is_some() && self.interrupt_deadline.is_some_and(|deadline| now >= deadline) {
            // It was asked to stop and did not: stop it the hard way.
            self.stop_backend().await;
            return self.finish_turn(StopReason::Interrupted, None).await;
        }
        if self.idle_deadline().is_some_and(|deadline| now >= deadline) {
            if self.connected && !self.idle_asked {
                // Ask first: the engine may be about to send work.
                self.idle_asked = true;
                self.idle_since = now;
                self.send(RunnerMessage::IdleExit);
            } else {
                return Flow::Exit { handover: false };
            }
        }
        Flow::Continue
    }

    // ───────────────────────── plumbing ─────────────────────────

    fn append(&mut self, mut kind: EventKind) {
        octet_core::event::cap_tool_event(&mut kind);
        self.history.note(&kind);
        match self.log.append(kind.clone()) {
            Ok(event) => self.send(RunnerMessage::Event(event)),
            Err(err) => {
                eprintln!("could not write to the event log: {err}");
                self.send(RunnerMessage::Event(Event::ephemeral(kind)));
            }
        }
    }

    fn send(&self, message: RunnerMessage) {
        let _ = self.out.send(Out::Message(message));
    }

    fn state(&self) -> RunnerState {
        RunnerState {
            status: self.status,
            queue: self.queue.items(),
            sessions: self.sessions.clone(),
            usage: self.usage.clone(),
            reset_sessions: false,
            queue_held: self.paused && !self.queue.is_empty(),
            questions: self.questions.clone(),
            background: self.background,
            compacting_since: self.compacting_since,
        }
    }

    /// Answer every one of Octet's own questions that is still open with
    /// no, and close its card; and close every question with choices that
    /// is still open, without an answer: the turn that asked is over,
    /// stopped, or moved elsewhere.
    fn deny_own(&mut self) {
        let mut open: Vec<String> = self.own.drain().collect();
        open.sort();
        for id in open {
            self.approvals.remove(&id);
            self.append(EventKind::ApprovalResolved { id: id.clone(), decision: ApprovalDecision::Deny });
            self.send(RunnerMessage::Answered { id, decision: ApprovalDecision::Deny });
        }
        self.dismiss_questions();
    }

    /// Close every open question with choices without an answer. Octet's
    /// own are answered so (the tool that asked gives up); the program that
    /// asked one of its own, still running, is given the reply T3 Code gives
    /// for a cancelled question (`Backend::question_cancelled`).
    fn dismiss_questions(&mut self) {
        let open = std::mem::take(&mut self.questions);
        if open.is_empty() {
            return;
        }
        for question in open {
            let id = question.id;
            self.append(EventKind::QuestionResolved { id: id.clone(), answers: Vec::new(), dismissed: true });
            if self.own_questions.remove(&id) {
                self.send(RunnerMessage::QuestionAnswered { id, answers: Vec::new(), dismissed: true });
            } else if let Some(live) = self.live.as_mut() {
                // The program's own: told it was cancelled, without waiting.
                live.backend.question_cancelled(&id);
            }
        }
        self.own_questions.clear();
        self.waited();
        self.send_state();
    }

    /// A question with choices opens: the thread waits for the person. The
    /// engine is told first (the state carries it), so that an answer to it
    /// is taken as soon as a window can see it.
    fn open_question(&mut self, id: String, questions: Vec<Question>) {
        self.questions.push(OpenQuestion { id: id.clone(), questions: questions.clone() });
        self.status = ThreadStatus::WaitingApproval;
        self.send_state();
        self.append(EventKind::QuestionRequest { id, questions });
    }

    /// Something the thread waited on was answered: it works again once
    /// nothing else is waiting.
    fn waited(&mut self) {
        if self.approvals.is_empty() && self.questions.is_empty() && self.turn.is_some() {
            self.status = ThreadStatus::Running;
        }
    }

    fn send_state(&self) {
        self.send(RunnerMessage::State(self.state()));
    }

    async fn stop_backend(&mut self) {
        if let Some(mut live) = self.live.take() {
            live.backend.shutdown().await;
        }
        self.background = false;
    }

    async fn force_stop_backend(&mut self) {
        if let Some(mut live) = self.live.take() {
            live.backend.force_kill().await;
        }
        self.background = false;
    }

    async fn exit(&mut self, handover: bool) {
        // No new connection from here on (see `Out::Leaving`).
        let _ = self.out.send(Out::Leaving);
        if self.turn.is_some() {
            self.close_turn(StopReason::Interrupted, None);
        }
        self.stop_backend().await;
        self.queue.save();
        self.send_state();
        self.send(RunnerMessage::Exiting { handover });
        let (done, flushed) = oneshot::channel();
        if self.out.send(Out::Flush(done)).is_ok() {
            let _ = tokio::time::timeout(Duration::from_secs(2), flushed).await;
        }
    }
}

fn backend_error(err: &anyhow::Error) -> EventKind {
    EventKind::Error { message: format!("{err:#}"), kind: ErrorKind::Backend, lasting: false }
}

/// The next thing the vendor CLI says; waits forever while none is running.
async fn next_backend(live: &mut Option<Live>) -> BackendOut {
    match live {
        Some(live) => match live.rx.recv().await {
            Some(out) => out,
            // The backend dropped its sender without a word: treat as gone.
            None => BackendOut::Exited { error: None },
        },
        None => std::future::pending().await,
    }
}

/// The user's and the project's tool servers the AI of a thread is offered:
/// none for a provider that cannot be told about any, and none for a thread
/// that may only look (a tool of the user's may change things, and on a
/// vendor's program in full auto nobody would be asked first).
fn offered_servers(paths: &Paths, config: &RunnerConfig) -> Vec<octet_backend::McpServer> {
    if config.read_only || !octet_backend::offers_tools(&config.target.provider) {
        return Vec::new();
    }
    octet_routing::mcp::offered(
        paths,
        Some(&config.project_dir),
        &config.disabled_mcp_servers,
        config.mcp_trusted,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_whose_commands_are_not_held_says_so_in_one_piece() {
        let said = unheld_notice(
            "This Linux is too old to hold commands to the project (that takes Linux 6.2 or newer).",
        );
        assert_eq!(
            said,
            "Commands in this thread are not held to the project: this Linux is too old to hold commands to \
             the project (that takes Linux 6.2 or newer). They run with your own rights, so what a command \
             may do rests on the permission mode and on your yes or no."
        );
        assert!(unheld_notice("the folder X cannot be used")
            .contains("project: the folder X cannot be used. They"));
    }

    #[test]
    fn a_conversation_kept_from_before_an_account_shared_is_the_same_one() {
        assert!(same_conversation("shared:abc", "abc"));
        assert!(same_conversation("abc", "shared:abc"));
        assert!(same_conversation("shared:abc", "shared:abc"));
        assert!(!same_conversation("shared:abc", "abd"));
        assert_eq!(carried_over("work"), "Carrying on in the same Codex conversation, now on work.");
    }

    #[test]
    fn the_codex_accounts_that_shared_a_thread_are_read_from_its_log() {
        let codex = Target::new("codex", "gpt");
        let event = Event::ephemeral;
        let turn = |account: &str, session: &str| {
            vec![
                event(EventKind::TurnStarted { target: codex.clone(), account: Some(account.into()) }),
                event(EventKind::BackendSession { provider: "codex".into(), session_id: session.into() }),
                event(EventKind::TurnCompleted { stop: StopReason::Completed, usage: None }),
            ]
        };
        // A before it shared, then A and B in the shared conversation.
        let mut events = turn("a", "own-1");
        events.extend(turn("a", "shared:t1"));
        events.extend(turn("b", "shared:t1"));
        let replayed = replay(&events);
        assert_eq!(replayed.shared.accounts, HashSet::from(["a".to_string(), "b".to_string()]));
        assert_eq!(replayed.shared.last.as_deref(), Some("b"));
        assert!(replayed.seen.contains_key(SHARED_KEY));
        assert!(replayed.seen.contains_key("codex:a"), "{:?}", replayed.seen);
        // A thread whose accounts never shared keeps one key per account.
        let replayed = replay(&turn("c", "own-2"));
        assert!(replayed.shared.accounts.is_empty() && replayed.shared.last.is_none());
        assert!(!replayed.seen.contains_key(SHARED_KEY));
    }

    #[test]
    fn a_question_the_log_left_open_is_found_to_be_closed_at_the_next_start() {
        let at = Event::ephemeral;
        let asked = |id: &str| at(EventKind::QuestionRequest { id: id.into(), questions: Vec::new() });
        let closed = |id: &str| {
            at(EventKind::QuestionResolved { id: id.into(), answers: Vec::new(), dismissed: true })
        };
        assert!(open_questions(&[]).is_empty());
        let events = [asked("q-1"), asked("ask-1"), closed("q-1"), asked("q-2")];
        assert_eq!(open_questions(&events), ["ask-1", "q-2"]);
        assert!(open_questions(&[asked("q-1"), closed("q-1")]).is_empty());
    }

    #[test]
    fn a_thread_that_may_only_look_is_offered_none_of_the_users_tool_servers() {
        let root = std::env::temp_dir().join(format!("octet-runner-offered-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let project = root.join("project");
        std::fs::create_dir_all(&project).unwrap();
        let paths = Paths::at(root.join("home"));
        std::fs::create_dir_all(paths.root()).unwrap();
        std::fs::write(paths.mcp_file(), r#"{ "mcpServers": { "notes": { "command": "run" } } }"#).unwrap();
        std::fs::write(project.join(".mcp.json"), r#"{ "mcpServers": { "db": { "command": "run" } } }"#)
            .unwrap();

        let config = |provider: &str, read_only: bool| -> RunnerConfig {
            serde_json::from_value(serde_json::json!({
                "thread": "t1", "project_dir": project, "target": { "provider": provider, "model": "m" },
                "read_only": read_only, "mcp_trusted": true,
            }))
            .unwrap()
        };
        let names = |config: &RunnerConfig| -> Vec<String> {
            offered_servers(&paths, config).into_iter().map(|server| server.name).collect()
        };
        // Antigravity too, now that it is run over ACP.
        for provider in ["claude", "codex", "cursor", "anthropic-api", "antigravity"] {
            assert_eq!(names(&config(provider, false)), ["db", "notes"], "{provider}");
            assert!(names(&config(provider, true)).is_empty(), "{provider}, read only");
        }
        // Switched off whatever the letters' case, and a project's only with a yes.
        let mut some = config("claude", false);
        some.disabled_mcp_servers.insert("NOTES".into());
        some.mcp_trusted = false;
        assert!(names(&some).is_empty());
    }

    #[tokio::test]
    async fn retire_waits_until_background_work_finishes() {
        let root = std::env::temp_dir().join(format!("octet-runner-retire-{}", octet_core::new_uuid()));
        let paths = Paths::at(&root);
        paths.ensure().unwrap();
        let (out_tx, mut out_rx) = mpsc::unbounded_channel();
        let mut runner = Runner::open(&paths, "t-retire", out_tx).unwrap();

        // Vendor reports background work running.
        let flow = runner.on_backend(BackendOut::Background { running: true }).await;
        assert!(matches!(flow, Flow::Continue));
        assert!(runner.background);
        assert!(runner.state().background);

        // State was published immediately so the engine knows about background work.
        let mut saw_bg_true = false;
        while let Ok(msg) = out_rx.try_recv() {
            if let Out::Message(RunnerMessage::State(state)) = msg {
                if state.background {
                    saw_bg_true = true;
                }
            }
        }
        assert!(saw_bg_true, "Runner must publish state when background flips true");

        // Retire arrives while background work is active: must be deferred.
        let flow = runner.on_command(RunnerCommand::Retire).await;
        assert!(matches!(flow, Flow::Continue), "Retire must wait while background is active");
        assert!(runner.retiring);

        // Background work finishes: deferred retire completes immediately.
        let flow = runner.on_backend(BackendOut::Background { running: false }).await;
        assert!(
            matches!(flow, Flow::Exit { handover: false }),
            "Deferred retire should exit once background ends"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn close_turn_preserves_prior_context_used_when_new_turn_has_none() {
        let root = std::env::temp_dir().join(format!("octet-runner-ctx-{}", octet_core::new_uuid()));
        let paths = Paths::at(&root);
        paths.ensure().unwrap();
        let (out_tx, _out_rx) = mpsc::unbounded_channel();
        let mut runner = Runner::open(&paths, "t-ctx", out_tx).unwrap();
        runner.usage = Some(Usage {
            input_tokens: 500,
            output_tokens: 100,
            context_used: Some(12_000),
            context_window: Some(200_000),
            cost_usd: Some(0.05),
        });

        runner.close_turn(
            StopReason::Failed,
            Some(Usage {
                input_tokens: 0,
                output_tokens: 0,
                context_used: None,
                context_window: None,
                cost_usd: None,
            }),
        );

        let usage = runner.usage.as_ref().expect("usage should remain present");
        assert_eq!(usage.context_used, Some(12_000));
        assert_eq!(usage.context_window, Some(200_000));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn rewind_past_compact_error_clears_cut_and_falls_back_with_info_note() {
        assert!(is_resume_at_error("Error: No message found with message.uuid abc-123"));
        assert!(is_resume_at_error("invalid resumeSessionAt target"));
        assert!(!is_resume_at_error("network timeout"));

        let root = std::env::temp_dir().join(format!("octet-runner-cut-{}", octet_core::new_uuid()));
        let paths = Paths::at(&root);
        paths.ensure().unwrap();
        let (out_tx, _out_rx) = mpsc::unbounded_channel();
        let mut runner = Runner::open(&paths, "t-cut", out_tx).unwrap();
        runner.cut = Some(Cut {
            key: "claude:a1".into(),
            session_id: Some("sess-old".into()),
            at: Some("uuid-pruned".into()),
            whole: false,
            seen: Some(2),
        });
        runner.turn = Some(Turn {
            text: "continue".into(),
            attachments: Vec::new(),
            resumed: true,
            forked: true,
            resume_at_failed: false,
            produced: false,
            retried: false,
            session: Some("claude:a1".into()),
            mark: 2,
            message_seq: 1,
            pointed: false,
            compact: None,
            is_human_turn: true,
        });

        // First-turn error matching "No message found with message.uuid" is
        // intercepted rather than emitted as a failed user-visible error.
        runner.record(EventKind::Error {
            message: "No message found with message.uuid uuid-pruned".into(),
            kind: ErrorKind::Backend,
            lasting: false,
        });
        assert!(runner.turn.as_ref().unwrap().resume_at_failed);

        // When TurnCompleted(Failed) arrives, Runner clears `cut` and invokes
        // `fork_refused` (emitting the Info fallback note before fresh dispatch).
        let _ = runner
            .on_backend(BackendOut::Event(EventKind::TurnCompleted { stop: StopReason::Failed, usage: None }))
            .await;
        assert!(runner.cut.is_none(), "cut must be cleared on fallback");
        let events = eventlog::read(&paths.events_file("t-cut"), 0).unwrap();
        assert!(
            events.iter().any(
                |e| matches!(&e.kind, EventKind::Info { text } if text == octet_core::session_cut::FALLBACK)
            ),
            "expected Info fallback note in event log: {events:?}"
        );
        assert!(
            !events.iter().any(|e| matches!(&e.kind, EventKind::Error { message, .. } if message.contains("No message found with message.uuid"))),
            "spurious resume-session-at error should not be recorded: {events:?}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn hard_queue_holds_until_helpers_finish_while_regular_messages_dispatch() {
        let root = std::env::temp_dir().join(format!("octet-runner-hq-{}", octet_core::new_uuid()));
        let paths = Paths::at(&root);
        paths.ensure().unwrap();
        let (out_tx, _out_rx) = mpsc::unbounded_channel();
        let mut runner = Runner::open(&paths, "t-hq", out_tx).unwrap();

        let config = RunnerConfig {
            thread: "t-hq".into(),
            project_dir: root.clone(),
            target: Target::new("fake", "fake"),
            account: None,
            permission: PermissionMode::FullAuto,
            sessions: BTreeMap::new(),
            resume_queue: false,
            reroute: false,
            read_only: false,
            delegate: false,
            work_dir: None,
            checkpoints: false,
            instructions: None,
            disabled_mcp_servers: Default::default(),
            mcp_trusted: false,
            claude_keeps_memory: false,
            codex_shared: true,
            extra_dirs: Vec::new(),
            omit_entrypoint: false,
            auto_compact_percent: None,
            fast_steer: false,
            helpers_busy: true,
            computer_use: false,
            tool_search_api: false,
            claude_tool_search: false,
            mcp_tool_gateway: false,
        };
        let _ = runner.on_command(RunnerCommand::Configure(Box::new(config))).await;
        assert!(runner.helpers_busy);

        // 1. Hard-queued message (`wait_for_helpers: true`) stays queued while helpers are busy.
        let _ = runner
            .on_command(RunnerCommand::Send {
                text: "summarize workers".into(),
                prompt: None,
                attachments: Vec::new(),
                lines: Vec::new(),
                note: None,
                by_octet: false,
                hold: false,
                wait_for_helpers: true,
                from_thread: None,
                from_title: None,
            })
            .await;
        assert!(runner.turn.is_none(), "hard-queued message must not start while helpers are busy");
        assert_eq!(runner.queue.items().len(), 1);
        assert!(runner.queue.items()[0].wait_for_helpers);

        // 2. Once HelpersBusy { busy: false } arrives, it dispatches immediately.
        let _ = runner.on_command(RunnerCommand::HelpersBusy { busy: false }).await;
        assert!(runner.queue.is_empty(), "hard-queued message should pop and dispatch once helpers finish");
        let events = eventlog::read(&paths.events_file("t-hq"), 0).unwrap();
        assert!(
            events.iter().any(
                |e| matches!(&e.kind, EventKind::UserMessage { text, .. } if text == "summarize workers")
            ),
            "hard-queued message should be recorded as UserMessage once dispatched"
        );

        // Close the fake turn so we can test regular message behavior while helpers are busy.
        runner.turn = None;
        runner.status = ThreadStatus::Idle;
        let _ = runner.on_command(RunnerCommand::HelpersBusy { busy: true }).await;

        // 3. Regular message (`wait_for_helpers: false`) dispatches normally even while helpers are busy.
        let _ = runner
            .on_command(RunnerCommand::Send {
                text: "regular follow-up".into(),
                prompt: None,
                attachments: Vec::new(),
                lines: Vec::new(),
                note: None,
                by_octet: false,
                hold: false,
                wait_for_helpers: false,
                from_thread: None,
                from_title: None,
            })
            .await;
        assert!(runner.queue.is_empty(), "regular message should not wait for helpers");
        let events = eventlog::read(&paths.events_file("t-hq"), 0).unwrap();
        assert!(
            events.iter().any(
                |e| matches!(&e.kind, EventKind::UserMessage { text, .. } if text == "regular follow-up")
            ),
            "regular message should dispatch immediately"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn agent_notice_command_appends_event_to_log() {
        let root = std::env::temp_dir().join(format!("octet-runner-notice-{}", octet_core::new_id()));
        let paths = Paths::at(&root);
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut runner = Runner::open(&paths, "t-notice", tx).unwrap();

        let flow = runner
            .on_command(RunnerCommand::AgentNotice {
                title: "Build ready".into(),
                text: "Preview is up.".into(),
                urgent: true,
            })
            .await;
        assert!(matches!(flow, Flow::Continue));

        let events = eventlog::read(&paths.events_file("t-notice"), 0).unwrap();
        assert!(events.iter().any(|e| matches!(
            &e.kind,
            EventKind::AgentNotice { title, text, urgent: true }
                if title == "Build ready" && text == "Preview is up."
        )));
        let emitted = rx.try_recv().ok();
        assert!(matches!(
            emitted,
            Some(Out::Message(RunnerMessage::Event(Event {
                kind: EventKind::AgentNotice { urgent: true, .. },
                ..
            })))
        ));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn inter_thread_steer_queues_instead_of_interrupting_active_human_turn() {
        let root = std::env::temp_dir().join(format!("octet-runner-priority-{}", octet_core::new_id()));
        let paths = Paths::at(&root);
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut runner = Runner::open(&paths, "t-prio", tx).unwrap();
        runner.status = ThreadStatus::Running;
        runner.turn = Some(Turn {
            text: "human prompt".into(),
            attachments: Vec::new(),
            resumed: false,
            forked: false,
            resume_at_failed: false,
            produced: false,
            retried: false,
            session: None,
            mark: 0,
            message_seq: 1,
            pointed: false,
            compact: None,
            is_human_turn: true,
        });

        let flow = runner
            .on_command(RunnerCommand::Steer {
                queue_id: None,
                text: Some("worker finished".into()),
                attachments: Vec::new(),
                from_thread: Some("t-worker".into()),
                from_title: Some("Worker 1".into()),
            })
            .await;
        assert!(matches!(flow, Flow::Continue));
        assert!(runner.turn.is_some(), "human turn must keep running without interruption");
        assert!(runner.steer_next.is_none(), "inter-thread steer must not set steer_next");
        assert!(runner.interrupt_deadline.is_none(), "inter-thread steer must not interrupt");
        let queued = runner.queue.items();
        assert_eq!(queued.len(), 1);
        assert_eq!(queued[0].text, "worker finished");
        assert_eq!(queued[0].from_thread.as_deref(), Some("t-worker"));
        assert_eq!(queued[0].from_title.as_deref(), Some("Worker 1"));

        // WaitingApproval on a non-human turn is also protected from inter-thread steer.
        runner.turn.as_mut().unwrap().is_human_turn = false;
        runner.status = ThreadStatus::WaitingApproval;
        let _ = runner
            .on_command(RunnerCommand::Steer {
                queue_id: None,
                text: Some("second worker ping".into()),
                attachments: Vec::new(),
                from_thread: Some("t-worker-2".into()),
                from_title: Some("Worker 2".into()),
            })
            .await;
        assert!(runner.turn.is_some());
        assert_eq!(runner.queue.items().len(), 2);
        assert_eq!(runner.queue.items()[1].from_thread.as_deref(), Some("t-worker-2"));

        // Human steer (`from_thread: None`) is NOT deferred by the inter-thread guard.
        runner.status = ThreadStatus::Running;
        runner.turn.as_mut().unwrap().is_human_turn = true;
        let _ = runner
            .on_command(RunnerCommand::Steer {
                queue_id: None,
                text: Some("human correction".into()),
                attachments: Vec::new(),
                from_thread: None,
                from_title: None,
            })
            .await;
        // Without a live backend, human steer interrupts and closes the turn
        // (then starts/fails with no config), proving it was NOT merely deferred behind the guard.
        assert!(
            runner.turn.is_none(),
            "human steer must interrupt an active turn when live backend cannot inject"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn backend_key_detects_computer_use_and_tool_search_changes() {
        let base: RunnerConfig = serde_json::from_value(serde_json::json!({
            "thread": "t1",
            "project_dir": "/work/app",
            "target": { "provider": "codex", "model": "gpt-5" }
        }))
        .unwrap();
        let base_key = BackendKey::of(&base);

        let mut with_computer = base.clone();
        with_computer.computer_use = true;
        assert!(BackendKey::of(&with_computer) != base_key);

        let mut with_api = base.clone();
        with_api.tool_search_api = true;
        assert!(BackendKey::of(&with_api) != base_key);

        let mut with_claude = base.clone();
        with_claude.claude_tool_search = true;
        assert!(BackendKey::of(&with_claude) != base_key);

        let mut with_gateway = base.clone();
        with_gateway.mcp_tool_gateway = true;
        assert!(BackendKey::of(&with_gateway) != base_key);
    }

    #[test]
    fn tool_server_appends_deferred_flag_only_when_requested() {
        let root = std::env::temp_dir().join(format!("octet-runner-ts-{}", octet_core::new_id()));
        let paths = Paths::at(&root);
        let (tx, _rx) = mpsc::unbounded_channel();
        let runner = Runner::open(&paths, "t-ts", tx).unwrap();

        let plain = runner.tool_server(true, false);
        assert!(!plain.args.iter().any(|arg| arg == "--deferred"), "{:?}", plain.args);
        assert_eq!(plain.args.last().map(String::as_str), Some("true"));

        let deferred = runner.tool_server(false, true);
        assert_eq!(deferred.args.last().map(String::as_str), Some("--deferred"));
        assert!(deferred.args.contains(&"false".to_string()));

        let _ = std::fs::remove_dir_all(&root);
    }
}
