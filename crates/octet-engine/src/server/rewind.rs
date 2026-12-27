//! Going back, and starting again from an earlier point.
//!
//! A thread's log is never cut: going back appends a `rewound` event, and
//! everyone who needs "the conversation as it stands" reads the log through
//! `octet_core::event::live`. The thread's runner is the one that goes back
//! (it owns the log and the vendor CLI); the engine only checks that it may.
//!
//! A fork is a new thread whose log the engine writes itself, before any
//! runner exists for it, from what is left of the source's conversation. In
//! a git repository it gets its own copy of the project, holding the files
//! as they were at that point.

use std::io::Write;

use octet_core::event::live;
use octet_core::model::Workspace;
use octet_core::proto::RewindPoint;
use octet_workspace as git;

use super::workspace::{one_at_a_time, BUSY, PUT_AWAY};
use super::*;

const NOT_A_POINT: &str = "That is not a message this thread can go back to.";

/// The messages a conversation can go back to, newest first: what the user
/// sent to begin a turn. `events` are the ones that still count.
fn points(events: &[Event]) -> Vec<RewindPoint> {
    let recorded: HashSet<u64> = events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::Checkpoint { message_seq, .. } => Some(*message_seq),
            _ => None,
        })
        .collect();
    let mut points: Vec<RewindPoint> = events
        .iter()
        .filter_map(|event| match (&event.kind, event.seq) {
            (EventKind::UserMessage { text, steer: false, .. }, Some(seq)) => {
                Some(RewindPoint { seq, text: text.clone(), ts: event.ts, files: recorded.contains(&seq) })
            }
            _ => None,
        })
        .collect();
    points.reverse();
    points
}

/// The commit that recorded the files before the message stored at `seq`.
fn checkpoint_of(events: &[Event], seq: u64) -> Option<String> {
    events.iter().find_map(|event| match &event.kind {
        EventKind::Checkpoint { commit, message_seq } if *message_seq == seq => Some(commit.clone()),
        _ => None,
    })
}

/// The files as they were when the thread got its very first message: the
/// first checkpoint in its log, undone or not.
pub(super) fn first_checkpoint(events_file: &Path) -> Option<String> {
    eventlog::read(events_file, 0).ok()?.into_iter().find_map(|event| match event.kind {
        EventKind::Checkpoint { commit, .. } => Some(commit),
        _ => None,
    })
}

/// The log a fork starts with: what is left of the source's conversation
/// before `point` (all of it when `None`), numbered from 1, without what
/// belongs to the source alone (its checkpoints, its vendor sessions, its
/// account's usage, how its next start was to pick its program's
/// conversation up), and a line saying where it came from. `cut` is how the
/// fork's first start picks the program's own conversation up
/// (`octet_core::session_cut`). Where the messages stood in the program's
/// conversation is kept, numbered as the fork numbers its messages.
fn fork_log(
    events: Vec<Event>,
    point: Option<u64>,
    source_title: &str,
    cut: Option<EventKind>,
) -> Vec<Event> {
    let mut log: Vec<Event> = events
        .into_iter()
        .filter(|event| match (event.seq, point) {
            (Some(seq), Some(point)) => seq < point,
            (Some(_), None) => true,
            (None, _) => false,
        })
        .filter(|event| {
            !matches!(
                event.kind,
                EventKind::Checkpoint { .. }
                    | EventKind::BackendSession { .. }
                    | EventKind::RateLimit { .. }
                    | EventKind::UsageWindows { .. }
                    | EventKind::SessionCut { .. }
                    | EventKind::Rewound { .. }
                    // (How the source ran: the fork's own runs say it again.)
                    | EventKind::Note { .. }
                    | EventKind::Unknown
            )
        })
        .collect();
    // (A point always comes after its message, which the fork has.)
    let carried: HashSet<u64> = log.iter().filter_map(|event| event.seq).collect();
    log.retain(|event| match &event.kind {
        EventKind::SessionPoint { message_seq, .. } => carried.contains(message_seq),
        _ => true,
    });
    let now = Utc::now();
    log.extend(cut.map(|kind| Event { seq: None, ts: now, kind }));
    log.push(Event {
        seq: None,
        ts: now,
        kind: EventKind::Info { text: format!("Forked from “{source_title}”.") },
    });
    let mut renumbered = HashMap::new();
    for (index, event) in log.iter_mut().enumerate() {
        if let Some(seq) = event.seq {
            renumbered.insert(seq, index as u64 + 1);
        }
        event.seq = Some(index as u64 + 1);
    }
    for event in &mut log {
        if let EventKind::SessionPoint { message_seq, .. } = &mut event.kind {
            if let Some(seq) = renumbered.get(message_seq) {
                *message_seq = *seq;
            }
        }
    }
    log
}

/// Everything a fork needs that takes time: reading the source's log,
/// writing the new one, and making the copy of the files.
struct ForkJob {
    source_events: PathBuf,
    source_title: String,
    /// Where the source works, and its own copy when it has one.
    source_dir: PathBuf,
    source_copy: Option<Workspace>,
    point: Option<u64>,
    /// The source's provider and account (`model::session_key`), and the
    /// program's conversation it has for them now.
    key: String,
    current: Option<String>,
    /// A fork at a point may be cut inside the program's own conversation
    /// (`Settings::claude_keeps_memory`); otherwise it is told, as before.
    keeps_memory: bool,
    fork: String,
    fork_dir: PathBuf,
    fork_events: PathBuf,
    /// Where the fork's own copy goes, and the branch it gets.
    root: PathBuf,
    branch: String,
    /// A fork of a thread without a project: the empty folder of its own it
    /// gets (the source's files are not copied).
    own_folder: Option<PathBuf>,
}

impl ForkJob {
    /// Writes the fork's log and makes its copy. `None`: it works in the
    /// same folder as the source (the project is not in git, or has no
    /// commits yet).
    fn run(self) -> Result<Option<Workspace>> {
        let events = live(eventlog::read(&self.source_events, 0)?);
        if let Some(point) = self.point {
            if !points(&events).iter().any(|known| known.seq == point) {
                bail!("That is not a message this thread can be forked at.");
            }
        }
        let recorded = self.point.and_then(|point| checkpoint_of(&events, point));
        // How the fork's program picks its own conversation up, when it can.
        // At a point only with the switch on: the cut rests on an option
        // Claude Code does not document. Off, the fork is told, as before.
        let cut = match self.point {
            Some(point) if self.keeps_memory => octet_core::session_cut::at_message(&events, point),
            Some(_) => None,
            None => octet_core::session_cut::whole(&events, &self.key, self.current.as_deref()),
        };
        let log = fork_log(events, self.point, &self.source_title, cut);

        std::fs::create_dir_all(&self.fork_dir)?;
        let written = (|| -> Result<Option<Workspace>> {
            let mut file =
                std::fs::OpenOptions::new().write(true).create_new(true).open(&self.fork_events)?;
            for event in &log {
                let mut line = serde_json::to_string(event)?;
                line.push('\n');
                file.write_all(line.as_bytes())?;
            }
            file.flush()?;
            if let Some(folder) = &self.own_folder {
                std::fs::create_dir_all(folder)?;
                return Ok(None);
            }
            self.copy_files(recorded)
        })();
        if written.is_err() {
            let _ = std::fs::remove_dir_all(&self.fork_dir);
        }
        written
    }

    fn copy_files(&self, recorded: Option<String>) -> Result<Option<Workspace>> {
        // Where the source's files are: the repository's top folder, and the
        // way from there down to the folder the source works in.
        let (top, below) = match (git::locate(&self.source_dir), &self.source_copy) {
            (Some(found), _) => found,
            // The source's copy was put away; what was recorded is still there.
            (None, Some(copy)) if recorded.is_some() => {
                let below = copy.path.strip_prefix(&copy.root).unwrap_or(Path::new("")).to_path_buf();
                (copy.repo.clone(), below)
            }
            (None, Some(_)) => bail!(PUT_AWAY),
            (None, None) => return Ok(None),
        };
        let _turn = one_at_a_time();
        let snapshot = match recorded.filter(|commit| git::commit_exists(&top, commit)) {
            Some(commit) => commit,
            None => {
                let keep_as = format!("{}/{}/fork", git::CHECKPOINT_REFS, self.fork);
                git::snapshot(&self.source_dir, "octet: fork", &keep_as)?
            }
        };
        let repo = self.source_copy.as_ref().map_or(top, |copy| copy.repo.clone());
        let Some(made) = git::worktree_from_snapshot(&repo, &self.root, &self.branch, &snapshot)? else {
            return Ok(None);
        };
        let path = self.root.join(below);
        std::fs::create_dir_all(&path)?;
        Ok(Some(Workspace { path, root: self.root.clone(), branch: made.branch, base: made.base, repo }))
    }
}

impl Engine {
    /// Whether nothing is happening in the thread: neither it nor a
    /// sub-agent of it is working, and no message is on its way to it.
    pub(super) fn at_rest(&self, meta: &ThreadMeta) -> bool {
        !(self.family_busy(&meta.id) || self.working(meta) || self.preparing.contains_key(&meta.id))
    }

    pub(super) fn rewind_points(&self, thread: &str) -> Result<Vec<RewindPoint>> {
        self.thread(thread)?;
        Ok(points(&live(eventlog::read(&self.paths.events_file(thread), 0)?)))
    }

    /// Check that the thread may go back to `seq`, then tell its runner to.
    /// The windows see the outcome as events.
    pub(super) fn rewind(&mut self, thread: &str, seq: u64, files: bool) -> Result<Response> {
        let meta = self.thread(thread)?.meta.clone();
        if meta.parent.is_some() {
            bail!("A sub-agent cannot go back by itself. Go back in the thread that started it.");
        }
        if !self.at_rest(&meta) {
            bail!(BUSY);
        }
        if !self.rewind_points(thread)?.iter().any(|point| point.seq == seq) {
            bail!(NOT_A_POINT);
        }
        // The vendors' own sessions remember what is about to be undone.
        // (The runner says the same once it has gone back; forgetting them
        // here as well means no settings sent meanwhile can bring them back.)
        self.thread_mut(thread)?.meta.backend_sessions.clear();
        self.saved(thread);
        self.command_runner(thread, RunnerCommand::Rewind { seq, files }, true)?;
        Ok(Response::Ok)
    }

    /// Start a new thread from `thread`: its conversation before the message
    /// stored at `seq` (all of it when `None`), and the files as they were.
    pub(super) fn fork(&mut self, reply: Reply, thread: &str, seq: Option<u64>) -> Result<Option<Response>> {
        let source = self.thread(thread)?.meta.clone();
        // Everything so far is only known once the AI has stopped adding to it.
        if seq.is_none() && !self.at_rest(&source) {
            bail!(BUSY);
        }
        let owner = self.owner(&source).clone();
        let fork = octet_core::new_id();
        let title = format!("{} (fork)", source.title);
        let job = ForkJob {
            source_events: self.paths.events_file(thread),
            source_title: source.title.clone(),
            source_dir: owner.work_dir().to_path_buf(),
            source_copy: owner.workspace.clone(),
            point: seq,
            key: source.session_key(),
            current: source.backend_session().map(str::to_string),
            keeps_memory: self.settings.claude_keeps_memory,
            fork_dir: self.paths.thread_dir(&fork),
            fork_events: self.paths.events_file(&fork),
            root: self.paths.worktree_dir(&fork),
            branch: git::branch_name(&title, &fork[fork.len().saturating_sub(8)..]),
            own_folder: source.no_project.then(|| self.paths.chat_dir(&fork)),
            fork: fork.clone(),
        };
        let own_folder = job.own_folder.clone();
        self.later(
            reply,
            move || job.run(),
            move |engine, made| {
                let workspace = made?;
                let now = Utc::now();
                let meta = ThreadMeta {
                    id: fork.clone(),
                    title,
                    project_dir: match own_folder {
                        Some(folder) => existing_dir(&folder)?,
                        None => source.project_dir,
                    },
                    target: source.target,
                    account: source.account,
                    permission: source.permission,
                    status: ThreadStatus::Idle,
                    // No vendor session knows this conversation: the first
                    // message briefs a fresh one with it.
                    backend_sessions: BTreeMap::new(),
                    archived: false,
                    parent: None,
                    profile: source.profile,
                    agent: None,
                    read_only: false,
                    isolation: if workspace.is_some() { Isolation::Copy } else { Isolation::Folder },
                    workspace,
                    pinned: false,
                    automation: None,
                    unread: false,
                    created_at: now,
                    updated_at: now,
                    carried_on: 0,
                    waiting: None,
                    title_auto: false,
                    no_project: source.no_project,
                    asks_question: false,
                    last_stop: None,
                    extra_dirs: Vec::new(),
                    side_of: None,
                    side_history_seq: None,
                    muted: false,
                    failed_over_from: None,
                    last_turn_completed_at: None,
                    compacting_since: None,
                    remote_helpers: Vec::new(),
                };
                engine.threads.insert(
                    fork.clone(),
                    ThreadSnapshot { meta, queue: Vec::new(), usage: None, queue_held: false, draft: None },
                );
                engine.saved(&fork);
                Ok(Response::Thread(engine.thread(&fork)?.clone()))
            },
        );
        Ok(None)
    }

    /// Open a read-only side question thread beside `thread`, snapshotting its
    /// live conversation history (even while `thread` is currently running).
    pub(super) fn create_side_thread(
        &mut self,
        reply: Reply,
        thread: &str,
        target: Option<Target>,
        account: Option<String>,
        profile: Option<String>,
    ) -> Result<Option<Response>> {
        let source = self.thread(thread)?.meta.clone();
        if source.archived {
            bail!("This thread is archived. Unarchive it before opening a side question.");
        }
        if source.side_of.is_some() {
            bail!("Cannot open a side question from another side question.");
        }
        let (target, account, profile) = match profile {
            Some(alias) => {
                let alias = self.profile(&alias)?.alias.clone();
                let start = self.profile_start(&alias)?;
                (start.target, Some(start.account), Some(alias))
            }
            None => match (target, account) {
                (Some(target), account) => {
                    let account = match account {
                        Some(id) => {
                            let found = self.account_here(&id)?;
                            if found.provider != target.provider {
                                bail!("That account belongs to {}, not {}.", found.provider, target.provider);
                            }
                            Some(found.id.clone())
                        }
                        None if source.target.provider == target.provider => source.account.clone(),
                        None => self.last_account_for(&target.provider),
                    };
                    (target, account, None)
                }
                (None, Some(id)) => {
                    let found = self.account_here(&id)?;
                    if found.provider != source.target.provider {
                        bail!("That account belongs to {}, not {}.", found.provider, source.target.provider);
                    }
                    (source.target.clone(), Some(found.id.clone()), None)
                }
                (None, None) => (source.target.clone(), source.account.clone(), source.profile.clone()),
            },
        };
        let owner_workspace = self.owner(&source).workspace.clone();
        let side = octet_core::new_id();
        let source_events = self.paths.events_file(thread);
        let side_dir = self.paths.thread_dir(&side);
        let side_events = self.paths.events_file(&side);
        let title = format!("Side question: {}", source.title);

        self.later(
            reply,
            move || -> Result<u64> {
                let raw = match eventlog::read(&source_events, 0) {
                    Ok(events) => events,
                    Err(_) if !source_events.exists() => Vec::new(),
                    Err(err) => return Err(err.into()),
                };
                let log = side_log(live(raw));
                let copied_last_seq = log.len() as u64;
                std::fs::create_dir_all(&side_dir)?;
                let written = (|| -> Result<()> {
                    let mut file =
                        std::fs::OpenOptions::new().write(true).create_new(true).open(&side_events)?;
                    for event in &log {
                        let mut line = serde_json::to_string(event)?;
                        line.push('\n');
                        file.write_all(line.as_bytes())?;
                    }
                    file.flush()?;
                    Ok(())
                })();
                if written.is_err() {
                    let _ = std::fs::remove_dir_all(&side_dir);
                }
                written?;
                Ok(copied_last_seq)
            },
            move |engine, copied| {
                let copied_last_seq = copied?;
                let now = Utc::now();
                let meta = ThreadMeta {
                    id: side.clone(),
                    title,
                    project_dir: source.project_dir,
                    target,
                    account,
                    permission: source.permission,
                    status: ThreadStatus::Idle,
                    backend_sessions: BTreeMap::new(),
                    archived: false,
                    parent: None,
                    profile,
                    agent: None,
                    read_only: true,
                    isolation: Isolation::Folder,
                    workspace: owner_workspace,
                    pinned: false,
                    automation: None,
                    unread: false,
                    created_at: now,
                    updated_at: now,
                    carried_on: 0,
                    waiting: None,
                    title_auto: false,
                    no_project: source.no_project,
                    asks_question: false,
                    last_stop: None,
                    extra_dirs: source.extra_dirs,
                    side_of: Some(source.id),
                    side_history_seq: Some(copied_last_seq),
                    muted: false,
                    failed_over_from: None,
                    last_turn_completed_at: None,
                    compacting_since: None,
                    remote_helpers: Vec::new(),
                };
                engine.threads.insert(
                    side.clone(),
                    ThreadSnapshot { meta, queue: Vec::new(), usage: None, queue_held: false, draft: None },
                );
                engine.saved(&side);
                Ok(Response::Thread(engine.thread(&side)?.clone()))
            },
        );
        Ok(None)
    }
}

/// Snapshot a thread's live conversation log for a read-only side question:
/// renumbered from 1, stripping vendor session markers and checkpoints so the
/// side thread never touches or resumes the parent thread's vendor session.
fn side_log(events: Vec<Event>) -> Vec<Event> {
    let mut log: Vec<Event> = events
        .into_iter()
        .filter(|event| event.seq.is_some())
        .filter(|event| {
            !matches!(
                event.kind,
                EventKind::Checkpoint { .. }
                    | EventKind::BackendSession { .. }
                    | EventKind::RateLimit { .. }
                    | EventKind::UsageWindows { .. }
                    | EventKind::SessionCut { .. }
                    | EventKind::SessionPoint { .. }
                    | EventKind::Rewound { .. }
                    | EventKind::Note { .. }
                    | EventKind::Unknown
            )
        })
        .collect();
    for (index, event) in log.iter_mut().enumerate() {
        event.seq = Some(index as u64 + 1);
    }
    log
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored(seq: u64, kind: EventKind) -> Event {
        Event { seq: Some(seq), ts: Utc::now(), kind }
    }

    fn user(seq: u64, text: &str) -> Event {
        stored(
            seq,
            EventKind::UserMessage {
                text: text.into(),
                steer: false,
                attachments: Vec::new(),
                by_octet: false,
                from_thread: None,
                from_title: None,
            },
        )
    }

    fn conversation() -> Vec<Event> {
        let target = Target::new("claude", "opus");
        let done = EventKind::TurnCompleted { stop: StopReason::Completed, usage: None };
        vec![
            user(1, "first"),
            stored(2, EventKind::TurnStarted { target: target.clone(), account: None }),
            stored(3, EventKind::Checkpoint { commit: "c1".into(), message_seq: 1 }),
            stored(4, EventKind::BackendSession { provider: "claude".into(), session_id: "s".into() }),
            stored(5, EventKind::AssistantMessage { text: "first answer".into() }),
            stored(6, EventKind::RateLimit { windows: Vec::new(), limited: false }),
            stored(7, done.clone()),
            user(8, "second"),
            stored(9, EventKind::TurnStarted { target, account: None }),
            stored(
                10,
                EventKind::UserMessage {
                    text: "pushed in".into(),
                    steer: true,
                    attachments: Vec::new(),
                    by_octet: false,
                    from_thread: None,
                    from_title: None,
                },
            ),
            stored(11, EventKind::Unknown),
            stored(12, EventKind::AssistantMessage { text: "second answer".into() }),
            stored(13, done),
        ]
    }

    #[test]
    fn the_messages_that_began_a_turn_can_be_gone_back_to() {
        let found = points(&conversation());
        let brief: Vec<(u64, &str, bool)> =
            found.iter().map(|point| (point.seq, point.text.as_str(), point.files)).collect();
        assert_eq!(brief, [(8, "second", false), (1, "first", true)], "newest first, steered ones left out");
        assert!(points(&[]).is_empty());
        assert_eq!(checkpoint_of(&conversation(), 1).as_deref(), Some("c1"));
        assert_eq!(checkpoint_of(&conversation(), 8), None);
    }

    #[test]
    fn a_fork_starts_with_the_conversation_and_nothing_of_the_sources_own() {
        let texts = |log: &[Event]| -> Vec<String> {
            log.iter()
                .map(|event| match &event.kind {
                    EventKind::UserMessage { text, .. }
                    | EventKind::AssistantMessage { text }
                    | EventKind::Info { text } => text.clone(),
                    EventKind::TurnStarted { .. } => "started".into(),
                    EventKind::TurnCompleted { .. } => "done".into(),
                    other => panic!("{other:?} does not belong in a fork"),
                })
                .collect()
        };
        let numbered = |log: &[Event]| log.iter().map(|event| event.seq.unwrap()).collect::<Vec<_>>();

        let at_second = fork_log(conversation(), Some(8), "Fix it", None);
        assert_eq!(texts(&at_second), ["first", "started", "first answer", "done", "Forked from “Fix it”."]);
        assert_eq!(numbered(&at_second), [1, 2, 3, 4, 5]);

        let whole = fork_log(conversation(), None, "Fix it", None);
        assert_eq!(
            texts(&whole),
            [
                "first",
                "started",
                "first answer",
                "done",
                "second",
                "started",
                "pushed in",
                "second answer",
                "done",
                "Forked from “Fix it”."
            ]
        );
        assert_eq!(numbered(&whole), (1..=10).collect::<Vec<u64>>());

        // At the first message there is nothing to carry but the line.
        assert_eq!(texts(&fork_log(conversation(), Some(1), "Fix it", None)), ["Forked from “Fix it”."]);
    }

    #[test]
    fn a_fork_keeps_where_its_messages_stood_and_says_how_to_pick_the_conversation_up() {
        let point = |seq: u64, message: u64| {
            stored(
                seq,
                EventKind::SessionPoint {
                    message_seq: message,
                    key: "claude".into(),
                    session_id: "s".into(),
                    before: None,
                    after: Some(format!("a{message}")),
                },
            )
        };
        let mut events = conversation();
        // Where each message stood, and a cut the source had not used yet.
        events.insert(6, point(60, 1));
        events.push(point(130, 8));
        events.push(stored(
            140,
            EventKind::SessionCut { key: "claude".into(), session_id: None, at: None, whole: false },
        ));
        let cut = EventKind::SessionCut {
            key: "claude".into(),
            session_id: Some("s".into()),
            at: Some("a8".into()),
            whole: true,
        };

        let log = fork_log(events, None, "Fix it", Some(cut.clone()));
        let numbers: Vec<u64> = log.iter().map(|event| event.seq.unwrap()).collect();
        assert_eq!(numbers, (1..=log.len() as u64).collect::<Vec<_>>());
        // Each point names its message as the fork numbers it.
        let points: Vec<(u64, String)> = log
            .iter()
            .filter_map(|event| match &event.kind {
                EventKind::SessionPoint { message_seq, after, .. } => {
                    let message = log.iter().find(|other| other.seq == Some(*message_seq)).unwrap();
                    assert!(
                        matches!(message.kind, EventKind::UserMessage { steer: false, .. }),
                        "{message:?}"
                    );
                    Some((*message_seq, after.clone().unwrap()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(points, [(1, "a1".to_string()), (6, "a8".to_string())]);
        // The source's own cut is not carried; the fork's comes just before the last line.
        let cuts: Vec<&EventKind> = log
            .iter()
            .map(|event| &event.kind)
            .filter(|kind| matches!(kind, EventKind::SessionCut { .. }))
            .collect();
        assert_eq!(cuts, [&cut]);
        assert_eq!(log[log.len() - 2].kind, cut);
        assert!(matches!(&log.last().unwrap().kind, EventKind::Info { .. }));
    }
}
