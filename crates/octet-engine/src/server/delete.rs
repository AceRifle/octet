//! Deleting a thread for good (`Request::ThreadDelete`, capability
//! `thread_delete`).
//!
//! What goes: the thread and its sub-agent threads, with everything Octet
//! keeps of them (the row in the database and the requests remembered with
//! it, `threads/<id>/` with the history, queue, pictures and the browser's
//! rules, the worker's log, the browser's downloads and pictures, and every
//! table in memory that names it), the own folder of a thread without a
//! project (`chats/<id>`), Octet's own refs for it in the project's
//! repository (its checkpoints, `refs/octet/checkpoints/<id>/…`), and, when
//! asked and no other thread uses it, the thread's own copy of the project.
//! What never goes: the project's files, its branches and tags (a copy's
//! branch stays), pull requests, and the vendor
//! programs' own session files, which are not Octet's.
//!
//! In this order, so that a stop at any point leaves nothing half done:
//!
//! 1. **Stop.** Waits are called off, every worker of the threads is told
//!    to stop and leave (one waiting for its turn to start is not started),
//!    their terminals are closed. Nothing is changed on disk. Requests that
//!    name one of the threads are refused meanwhile. *A stop here*: the
//!    threads are all there, stopped; deleting again deletes them.
//! 2. **Written down.** Once every worker has left, no terminal is open and
//!    no copy is being made ready (or after [`WAIT`], whichever is first),
//!    what is to be removed on disk is written to the database
//!    (`deleted_threads`), before anything goes. *A stop here*: the next
//!    start finds it and does the rest (3 and 4), as asked.
//! 3. **Forgotten.** The rows go (thread and remembered requests, in one
//!    transaction), then everything in memory; every window is told
//!    (`Notification::ThreadDeleted`, once per thread) and the request is
//!    answered. *A stop here*: the next start deletes any row that is still
//!    there before it reads the threads, so none comes back.
//! 4. **Removed.** Off the engine's loop, once no worker of the thread runs
//!    (after a start: once the workers that were running have had their
//!    chance to come back, and been sent away): its files, then its own
//!    folder, then its copy. Each removal can be done again; what is done
//!    is taken off the list. *A stop here*: the next start removes what is
//!    left. A removal that fails (a program still holds a file) is tried
//!    again a minute later, and at the next start.
//!
//! The own folder is removed only when it is exactly `chats/<thread id>`
//! under the Octet home, and never through a link (`folder_link::
//! remove_tree` unlinks every link it meets instead of following it). The
//! copy is removed with git (`git worktree remove --force`), only when its
//! folder is under `worktrees/`, and only when no other thread names it.

use octet_core::event::{Event, EventKind};
use octet_core::folder_link;
use octet_core::model::{QueuedMessage, Workspace};

use super::*;

/// What is left to remove on disk, kept in the database until it is done.
const SETTING: &str = "deleted_threads";
/// How long a deletion waits for the threads' workers to leave before it
/// goes on without them (their files then wait until they have gone).
const WAIT: Duration = Duration::from_secs(15);
/// A removal that failed is tried again after this long.
const AGAIN: Duration = Duration::from_secs(60);

pub(super) const BEING_DELETED: &str = "This thread is being deleted.";

/// What is still to be removed on disk of a thread whose record is gone.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub(super) struct Gone {
    pub thread: String,
    /// Its own folder (`chats/<thread>`) goes too.
    #[serde(default)]
    pub own_folder: bool,
    /// Its own copy of the project goes too (the branch stays).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy: Option<Workspace>,
    /// The project's repository (a folder in it), where Octet's own refs
    /// for the thread (`refs/octet/checkpoints/<thread>/…`) go too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refs_in: Option<PathBuf>,
    /// Attachment files inside `<home>/attachments/` referenced by this thread,
    /// removed when no remaining thread references them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<PathBuf>,
}

/// A deletion that waits for the threads' workers to leave.
struct Waiting {
    /// The thread that was asked for.
    thread: String,
    /// It and its sub-agent threads, the sub-agents first.
    family: Vec<String>,
    worktree: bool,
    replies: Vec<Reply>,
    since: Instant,
}

#[derive(Default)]
pub(super) struct Deletions {
    waiting: Vec<Waiting>,
    /// What is to be removed on disk, as written down.
    files: Vec<Gone>,
    /// Removals under way.
    removing: HashSet<String>,
    /// Removals that failed, and when they are tried again.
    again: HashMap<String, Instant>,
    /// Left by an earlier engine: not removed before the workers that were
    /// running then have found this engine (and been sent away).
    leftover: HashSet<String>,
}

/// Whether `id` can be a name in a folder: a thread's id always can; this
/// is the guard that no other text ever becomes a path here.
fn plain_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Whether two paths name the same folder (as they are found on disk, or
/// as written when one is not there).
fn same_folder(one: &Path, other: &Path) -> bool {
    match (std::fs::canonicalize(one), std::fs::canonicalize(other)) {
        (Ok(one), Ok(other)) => one == other,
        _ => one == other,
    }
}

/// How many files are in `dir` and below it; links are counted as files
/// and never followed.
fn count_files(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    let mut count = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let is_dir = std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir());
        if is_dir && !folder_link::is_link(&path) {
            count += count_files(&path);
        } else {
            count += 1;
        }
    }
    count
}

/// Try `remove` a few times: a program that has just ended may hold a
/// file a moment longer.
fn with_tries(mut remove: impl FnMut() -> std::io::Result<()>) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match remove() {
            Ok(()) => return Ok(()),
            Err(err) if tries == 12 => return Err(err),
            Err(_) => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    }
}

#[derive(Deserialize, Default)]
struct StoredQueue {
    #[serde(default)]
    items: Vec<QueuedMessage>,
}

/// If `path` is a regular file strictly inside `attachments_dir` (and neither
/// `path` nor any ancestor up to `attachments_dir` is a symlink/junction),
/// return its canonical path.
fn inside_attachments_dir(attachments_dir: &Path, path: &Path) -> Option<PathBuf> {
    if path.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return None;
    }
    let base = std::fs::canonicalize(attachments_dir).ok()?;
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.file_type().is_symlink() || folder_link::is_link(path) {
        return None;
    }
    let mut cur = path.parent();
    while let Some(dir) = cur {
        if folder_link::is_link(dir) {
            return None;
        }
        if same_folder(dir, attachments_dir) {
            break;
        }
        cur = dir.parent();
    }
    let canon = std::fs::canonicalize(path).ok()?;
    if canon.starts_with(&base) && canon != base {
        Some(canon)
    } else {
        None
    }
}

/// Canonical paths of all attachments inside `<home>/attachments/` referenced by
/// a thread's `events.jsonl` or `queue.json`.
fn thread_attachments(paths: &Paths, thread_dir: &Path) -> Vec<PathBuf> {
    use std::io::BufRead;
    let attachments_dir = paths.attachments_dir();
    if !attachments_dir.is_dir() {
        return Vec::new();
    }
    let mut found = HashSet::new();
    let events_path = thread_dir.join("events.jsonl");
    if let Ok(file) = std::fs::File::open(&events_path) {
        for line in std::io::BufReader::new(file).lines().map_while(Result::ok) {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(Event { kind: EventKind::UserMessage { attachments, .. }, .. }) =
                serde_json::from_str::<Event>(trimmed)
            {
                for attachment in attachments {
                    if let Some(canon) = inside_attachments_dir(&attachments_dir, &attachment.path) {
                        found.insert(canon);
                    }
                }
            }
        }
    }
    let queue_path = thread_dir.join("queue.json");
    if let Ok(bytes) = std::fs::read(&queue_path) {
        if let Ok(queue) = serde_json::from_slice::<StoredQueue>(&bytes) {
            for item in queue.items {
                for attachment in item.attachments {
                    if let Some(canon) = inside_attachments_dir(&attachments_dir, &attachment.path) {
                        found.insert(canon);
                    }
                }
            }
        }
    }
    let mut list: Vec<PathBuf> = found.into_iter().collect();
    list.sort();
    list
}

/// Remove unreferenced attachment files strictly inside `<home>/attachments/`
/// and prune any month directories that become empty.
fn remove_unused_attachments(paths: &Paths, deleted_thread: &str, candidates: &[PathBuf]) -> Result<()> {
    if candidates.is_empty() {
        return Ok(());
    }
    let attachments_dir = paths.attachments_dir();
    let Ok(base) = std::fs::canonicalize(&attachments_dir) else {
        return Ok(());
    };
    let mut still_used = HashSet::new();
    if let Ok(entries) = std::fs::read_dir(paths.threads_dir()) {
        for entry in entries.flatten() {
            if entry.file_name().to_str() == Some(deleted_thread) {
                continue;
            }
            let path = entry.path();
            if path.is_dir() && !folder_link::is_link(&path) {
                for used in thread_attachments(paths, &path) {
                    still_used.insert(used);
                }
            }
        }
    }
    let mut seen = HashSet::new();
    for candidate in candidates {
        let Some(canon) = inside_attachments_dir(&attachments_dir, candidate) else {
            continue;
        };
        if !seen.insert(canon.clone()) || still_used.contains(&canon) {
            continue;
        }
        with_tries(|| match std::fs::remove_file(&canon) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            other => other,
        })?;
        if let Some(parent) = canon.parent() {
            if parent.starts_with(&base) && parent != base {
                let _ = std::fs::remove_dir(parent);
            }
        }
    }
    Ok(())
}

/// Remove what is left of a deleted thread on disk. Every step can be done
/// again; a step that cannot be done now is an error, and the whole is
/// tried again later.
fn remove_files(paths: &Paths, gone: &Gone) -> Result<()> {
    let thread = gone.thread.as_str();
    if !plain_id(thread) {
        // Never made into a path; nothing of it can be removed.
        return Ok(());
    }
    let mut attachment_candidates = gone.attachments.clone();
    attachment_candidates.extend(thread_attachments(paths, &paths.thread_dir(thread)));
    let mut failed = Vec::new();
    let mut tree = |dir: PathBuf, what: &str| {
        if let Err(err) = with_tries(|| folder_link::remove_tree(&dir)) {
            failed.push(format!("{what} ({err})"));
        }
    };
    tree(paths.thread_dir(thread), "its record");
    tree(paths.root().join("browser").join("downloads").join(thread), "its browser's downloads");
    tree(paths.root().join("browser").join("shots").join(thread), "its browser's pictures");
    tree(paths.computer_shots_dir(thread), "its Computer Use screenshots");
    if gone.own_folder {
        tree(paths.chat_dir(thread), "its own folder");
    }
    if let Err(err) = remove_unused_attachments(paths, thread, &attachment_candidates) {
        failed.push(format!("its attachments ({err})"));
    }
    let log = paths.logs_dir().join(format!("runner-{thread}.log"));
    let removed = with_tries(|| match std::fs::remove_file(&log) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    });
    if let Err(err) = removed {
        failed.push(format!("its worker's log ({err})"));
    }
    // Octet's own refs in the project (never a branch or a tag); a project
    // that is gone has none to remove.
    if let Some(repo) = &gone.refs_in {
        if let Err(err) = octet_workspace::drop_thread_refs(repo, thread) {
            failed.push(format!("its checkpoints in the project ({err:#})"));
        }
    }
    if let Some(copy) = &gone.copy {
        if let Err(err) = remove_copy(paths, copy) {
            failed.push(format!("its copy of the project ({err:#})"));
        }
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(anyhow!("could not remove {}", failed.join(", ")))
    }
}

/// Remove a thread's own copy of the project, forced: what was not
/// committed in it goes; its branch stays. Only a copy under Octet's own
/// `worktrees/` folder.
fn remove_copy(paths: &Paths, copy: &Workspace) -> Result<()> {
    if !copy.root.starts_with(paths.worktrees_dir()) || copy.root == paths.worktrees_dir() {
        bail!("it is not one of Octet's copies");
    }
    let _turn = workspace::one_at_a_time();
    if !copy.root.exists() && !folder_link::is_link(&copy.root) {
        return Ok(());
    }
    if !copy.repo.is_dir() {
        // The project itself is gone: the copy is only a folder of Octet's.
        return folder_link::remove_tree(&copy.root).map_err(Into::into);
    }
    let mut tries = 0;
    loop {
        match octet_workspace::remove_worktree(&copy.repo, &copy.root, true) {
            Ok(()) => return Ok(()),
            Err(_) if !copy.root.exists() => return Ok(()),
            // Not a copy git knows of any more (what is left of one that
            // was half made or half removed): only a folder of Octet's.
            Err(_) if !copy.root.join(".git").exists() => {
                return folder_link::remove_tree(&copy.root).map_err(Into::into);
            }
            Err(err) if tries == 12 => return Err(err),
            Err(_) => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    }
}

impl Engine {
    /// What an earlier engine left to remove: rows that are still there go
    /// now, before the threads are read (`load`); the files go once the
    /// engine runs.
    pub(super) fn deletions_load(store: &Store) -> Deletions {
        let files = store.setting::<Vec<Gone>>(SETTING).unwrap_or_default();
        for gone in &files {
            if let Err(err) = store.delete_thread(&gone.thread) {
                eprintln!("could not finish deleting thread {}: {err:#}", gone.thread);
            }
        }
        let leftover = files.iter().map(|gone| gone.thread.clone()).collect();
        Deletions { files, leftover, ..Default::default() }
    }

    /// Whether `thread` is being deleted (its workers are being stopped).
    pub(super) fn deleting(&self, thread: &str) -> bool {
        self.deletions.waiting.iter().any(|waiting| waiting.family.iter().any(|id| id == thread))
    }

    /// Whether a deletion is under way: the engine does not leave by itself
    /// meanwhile. (One whose removal failed is not: the next start tries it
    /// again.)
    pub(super) fn deletions_under_way(&self) -> bool {
        !self.deletions.waiting.is_empty()
            || !self.deletions.removing.is_empty()
            || self.deletions.files.iter().any(|gone| !self.deletions.again.contains_key(&gone.thread))
    }

    /// A request that names a thread being deleted is refused (looking at
    /// it, and asking to delete it again, are not).
    pub(super) fn refuse_while_deleting(&self, request: &Request) -> Result<()> {
        if let octet_core::proto::Repeat::Thread(thread) = request.repeat() {
            if self.deleting(thread) {
                bail!(BEING_DELETED);
            }
        }
        Ok(())
    }

    /// The thread and every thread it started (sub-agents and side questions), those first.
    fn descendants(&self, thread: &str) -> Vec<String> {
        let mut all = Vec::new();
        let mut next = vec![thread.to_string()];
        while let Some(id) = next.pop() {
            for child in self.children(&id) {
                if child != thread && !all.contains(&child) && !next.contains(&child) {
                    next.push(child);
                }
            }
            for side in self
                .threads
                .values()
                .filter(|t| t.meta.side_of.as_deref() == Some(id.as_str()))
                .map(|t| t.meta.id.clone())
            {
                if side != thread && !all.contains(&side) && !next.contains(&side) {
                    next.push(side);
                }
            }
            all.push(id);
        }
        // Each thread was found before the threads it started: turned
        // round, each comes after them, and the asked thread last.
        all.reverse();
        all
    }

    /// Whether `root` is the copy of these threads alone (a thread and its
    /// sub-agents, which work in their parent's copy): no other thread, not
    /// even an archived one, has it as its copy or works in it or below it.
    fn copy_alone(&self, family: &[String], root: &Path) -> bool {
        // As written, and as found on disk (the threads' folders are kept
        // as found on disk).
        let mut roots = vec![root.to_path_buf()];
        if let Ok(found) = std::fs::canonicalize(root) {
            roots.push(plain_path(found));
        }
        let within = |dir: &Path| roots.iter().any(|root| dir.starts_with(root));
        !self.threads.values().any(|other| {
            !family.contains(&other.meta.id)
                && (other.meta.workspace.as_ref().is_some_and(|ws| within(&ws.root))
                    || within(&other.meta.project_dir))
        })
    }

    /// Whether a thread without a project works in its own folder, exactly
    /// `chats/<id>` under the Octet home.
    fn own_folder(&self, meta: &ThreadMeta) -> bool {
        meta.no_project
            && meta.side_of.is_none()
            && plain_id(&meta.id)
            && same_folder(&meta.project_dir, &self.paths.chat_dir(&meta.id))
    }

    /// `Request::ThreadDeleteLook`: how many files its own folder holds,
    /// and whether its copy is its alone (both read off this loop).
    pub(super) fn thread_delete_look(&mut self, reply: Reply, thread: &str) -> Result<Option<Response>> {
        let meta = self.thread(thread)?.meta.clone();
        let folder = self.own_folder(&meta).then(|| self.paths.chat_dir(&meta.id));
        let family = self.descendants(thread);
        let copy = meta
            .workspace
            .as_ref()
            .filter(|workspace| meta.side_of.is_none() && self.copy_alone(&family, &workspace.root))
            .map(|workspace| workspace.root.clone());
        self.later(
            reply,
            move || {
                let files = folder.as_deref().map_or(0, count_files);
                // A copy that was put away (archived) has nothing to remove.
                let worktree_alone = copy.is_some_and(|root| root.is_dir());
                Ok(Response::ThreadDeleteLook { files, worktree_alone })
            },
            |_, answer| answer,
        );
        Ok(None)
    }

    /// `Request::ThreadDelete`: stop the thread and its sub-agents; the
    /// rest follows once their workers have left (see the top of this file).
    pub(super) fn thread_delete(
        &mut self,
        reply: Reply,
        thread: &str,
        worktree: bool,
    ) -> Result<Option<Response>> {
        self.thread(thread)?;
        // Asked again while it goes: answered with the first.
        if let Some(waiting) =
            self.deletions.waiting.iter_mut().find(|waiting| waiting.family.iter().any(|id| id == thread))
        {
            waiting.worktree |= worktree && waiting.thread == thread;
            waiting.replies.push(reply);
            return Ok(None);
        }
        let family = self.descendants(thread);
        for id in &family {
            self.cancel_wait(id, None);
            self.carry_forget(id);
            self.send_away(id);
            self.close_terminals(Some(id));
        }
        self.deletions.waiting.push(Waiting {
            thread: thread.to_string(),
            family,
            worktree,
            replies: vec![reply],
            since: Instant::now(),
        });
        self.deletions_go_on();
        Ok(None)
    }

    /// Stop a thread's worker and have it leave, never to be started again
    /// for this thread (as `quit` does for every worker).
    fn send_away(&mut self, thread: &str) {
        let busy = self.threads.get(thread).is_some_and(|snapshot| snapshot.meta.status.is_busy());
        let Some(slot) = self.runners.get_mut(thread) else { return };
        slot.pending.clear();
        slot.handover = false;
        slot.resume_queue = false;
        match &slot.phase {
            // Waiting for its turn to start: it is not started at all.
            Phase::Starting { pid: None, .. } => {
                self.runners.remove(thread);
                self.start_queue.retain(|waiting| waiting != thread);
            }
            // Started, not connected yet: it is sent away when it connects.
            Phase::Starting { .. } => slot.pending.push(RunnerCommand::Shutdown),
            Phase::Connected { conn, tx, .. } => {
                // Stopped as the person's Stop does, then told to leave.
                if busy {
                    push(tx, &RunnerCommand::Interrupt);
                }
                push(tx, &RunnerCommand::Shutdown);
                slot.phase = Phase::Leaving { conn: *conn };
            }
            Phase::Leaving { .. } => {}
        }
    }

    /// Whether anything of the thread is still at work: its worker, a
    /// terminal, a copy being made ready.
    fn still_at_work(&self, thread: &str) -> bool {
        self.runners.contains_key(thread)
            || self.preparing.contains_key(thread)
            || self.has_thread_terminals(thread)
    }

    /// Go on with the deletions that can: those whose threads' workers have
    /// left, and the removals on disk that can start. Called whenever a
    /// worker or a terminal leaves, and every second.
    pub(super) fn deletions_go_on(&mut self) {
        let now = Instant::now();
        let mut ready = Vec::new();
        let mut index = 0;
        while index < self.deletions.waiting.len() {
            let waiting = &self.deletions.waiting[index];
            let at_work = waiting.family.iter().any(|id| self.still_at_work(id));
            if !at_work || now.duration_since(waiting.since) >= WAIT {
                ready.push(self.deletions.waiting.remove(index));
            } else {
                index += 1;
            }
        }
        for waiting in ready {
            self.forget_threads(waiting);
        }
        self.start_removals(now);
        self.project_removals_go_on();
    }

    /// Steps 2 and 3: write down what is to be removed, then forget the
    /// threads and say so.
    fn forget_threads(&mut self, waiting: Waiting) {
        let Waiting { thread, family, worktree, replies, .. } = waiting;
        let family: Vec<String> = family.into_iter().filter(|id| self.threads.contains_key(id)).collect();
        let mut gone = Vec::new();
        for id in &family {
            let Some(meta) = self.threads.get(id).map(|snapshot| snapshot.meta.clone()) else { continue };
            let copy = meta.workspace.clone().filter(|workspace| {
                worktree
                    && *id == thread
                    && meta.side_of.is_none()
                    && workspace.root.starts_with(self.paths.worktrees_dir())
                    && self.copy_alone(&family, &workspace.root)
            });
            // Checkpoints are kept in the project's repository (a copy's
            // repository is the project's); a thread without a project has
            // its checkpoints, if any, in its own folder, which goes whole.
            let refs_in = if meta.side_of.is_some() {
                None
            } else {
                match &meta.workspace {
                    Some(workspace) => Some(workspace.repo.clone()),
                    None if !meta.no_project => Some(meta.project_dir.clone()),
                    None => None,
                }
            };
            let attachments = thread_attachments(&self.paths, &self.paths.thread_dir(id));
            gone.push(Gone {
                thread: id.clone(),
                own_folder: self.own_folder(&meta),
                copy,
                refs_in,
                attachments,
            });
        }
        // Written down before anything goes.
        let mut files = self.deletions.files.clone();
        files.retain(|kept| !gone.iter().any(|new| new.thread == kept.thread));
        files.extend(gone.iter().cloned());
        if let Err(err) = self.store.set_setting(SETTING, &files) {
            let why = anyhow!("Octet could not delete the thread: {err:#}");
            eprintln!("[{}] could not write down a deletion: {err:#}", Utc::now());
            for reply in replies {
                self.answer(reply, Err(anyhow!("{why:#}")));
            }
            return;
        }
        self.deletions.files = files;
        for id in &family {
            if let Err(err) = self.store.delete_thread(id) {
                // (Done at the next start: it is written down.)
                eprintln!("[{}] could not delete thread {id} from the database: {err:#}", Utc::now());
            }
            self.forget_thread(id);
        }
        for id in &family {
            self.broadcast(&Notification::ThreadDeleted { thread: id.clone() });
        }
        // Its project may have gone with it.
        self.browser_kept_sweep();
        eprintln!("[{}] thread {thread} was deleted ({} with its sub-agents)", Utc::now(), family.len());
        for reply in replies {
            self.answer(reply, Ok(Response::Ok));
        }
    }

    /// Everything in memory that names the thread goes.
    fn forget_thread(&mut self, id: &str) {
        self.threads.remove(id);
        for ui in self.uis.values_mut() {
            ui.subscriptions.remove(id);
        }
        // A copy being put away is left as it is now: the deletion decides.
        self.keep_copy(id);
        self.copy_lines.remove(id);
        self.turn_started.remove(id);
        self.helper_watch_forget(id);
        self.force_stopping.remove(id);
        self.out_of_usage.remove(id);
        self.carry_forget(id);
        self.journal_forget(id);
        self.written_forget(id);
        self.pull_request_forget(id);
        self.uploads.forget_thread(id);
        self.automation_thread_deleted(id);
        self.browser_thread_removed(id);
        self.computer_thread_deleted(id);
        self.start_queue.retain(|waiting| waiting != id);
        // A worker that did not leave in time: it is sent away when it goes
        // or comes back (it has no thread any more), never started again.
        if let Some(slot) = self.runners.get_mut(id) {
            slot.pending.clear();
            slot.handover = false;
        }
    }

    /// Step 4: start the removals on disk that can start now.
    fn start_removals(&mut self, now: Instant) {
        let due: Vec<Gone> = self
            .deletions
            .files
            .iter()
            .filter(|gone| {
                let thread = gone.thread.as_str();
                !self.deletions.removing.contains(thread)
                    && !self.deletions.again.get(thread).is_some_and(|at| now < *at)
                    && !(self.deletions.leftover.contains(thread) && !self.reconciled)
                    && !self.still_at_work(thread)
            })
            .cloned()
            .collect();
        for gone in due {
            let thread = gone.thread.clone();
            self.deletions.removing.insert(thread.clone());
            let paths = self.paths.clone();
            self.off_loop(
                move || remove_files(&paths, &gone),
                move |engine, removed| {
                    engine.deletions.removing.remove(&thread);
                    match removed {
                        Ok(()) => {
                            engine.deletions.again.remove(&thread);
                            engine.deletions.leftover.remove(&thread);
                            engine.deletions.files.retain(|gone| gone.thread != thread);
                            if let Err(err) = engine.store.set_setting(SETTING, &engine.deletions.files) {
                                eprintln!(
                                    "[{}] could not write down a finished deletion: {err:#}",
                                    Utc::now()
                                );
                            }
                        }
                        Err(err) => {
                            eprintln!(
                                "[{}] deleting thread {thread}: {err:#}; tried again later",
                                Utc::now()
                            );
                            engine.deletions.again.insert(thread, Instant::now() + AGAIN);
                        }
                    }
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("octet-delete-{name}-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn only_plain_ids_become_folder_names() {
        assert!(plain_id("01JD2Q3R4S5T6V7W8X9YZABCD") && plain_id("t-1_a"));
        for bad in ["", "..", "../x", "a/b", r"a\b", "C:", "a b", &"x".repeat(129)] {
            assert!(!plain_id(bad), "{bad}");
        }
    }

    #[test]
    fn files_are_counted_without_following_links() {
        let dir = scratch("count");
        assert_eq!(count_files(&dir.join("not-there")), 0);
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        std::fs::create_dir_all(dir.join("sub").join("deeper")).unwrap();
        std::fs::write(dir.join("sub").join("b.txt"), "b").unwrap();
        std::fs::write(dir.join("sub").join("deeper").join("c.txt"), "c").unwrap();
        assert_eq!(count_files(&dir), 3);
        // A folder elsewhere, linked in: the link counts as one, what it
        // points at is not looked into.
        let elsewhere = scratch("count-elsewhere");
        for name in ["x", "y", "z", "w"] {
            std::fs::write(elsewhere.join(name), name).unwrap();
        }
        if folder_link::make(&elsewhere, &dir.join("link")).is_ok() {
            assert_eq!(count_files(&dir), 4);
        }
        let _ = folder_link::remove_tree(&dir);
        let _ = std::fs::remove_dir_all(&elsewhere);
    }

    #[test]
    fn removing_a_deleted_thread_takes_its_files_and_never_follows_a_link() {
        let root = scratch("remove");
        let paths = Paths::at(root.join("home"));
        paths.ensure().unwrap();
        let thread = "t1";
        std::fs::create_dir_all(paths.thread_dir(thread)).unwrap();
        std::fs::write(paths.events_file(thread), "{}\n").unwrap();
        std::fs::write(paths.logs_dir().join("runner-t1.log"), "log").unwrap();
        let own = paths.chat_dir(thread);
        std::fs::create_dir_all(own.join("notes")).unwrap();
        std::fs::write(own.join("notes").join("a.txt"), "mine").unwrap();
        // A project of the person's, linked into the thread's own folder:
        // the link goes, the project stays whole.
        let project = root.join("project");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("keep.txt"), "the person's").unwrap();
        let linked = folder_link::make(&project, &own.join("project")).is_ok();
        // Another thread's files are not touched.
        std::fs::create_dir_all(paths.thread_dir("t2")).unwrap();
        std::fs::create_dir_all(paths.chat_dir("t2")).unwrap();

        let gone = Gone {
            thread: thread.into(),
            own_folder: true,
            copy: None,
            refs_in: None,
            attachments: Vec::new(),
        };
        remove_files(&paths, &gone).unwrap();
        assert!(!paths.thread_dir(thread).exists());
        assert!(!own.exists());
        assert!(!paths.logs_dir().join("runner-t1.log").exists());
        assert_eq!(std::fs::read_to_string(project.join("keep.txt")).unwrap(), "the person's", "{linked}");
        assert!(paths.thread_dir("t2").is_dir() && paths.chat_dir("t2").is_dir());
        // Done again, it is done.
        remove_files(&paths, &gone).unwrap();

        // Without `own_folder` the folder stays.
        std::fs::create_dir_all(paths.chat_dir("t3")).unwrap();
        remove_files(
            &paths,
            &Gone {
                thread: "t3".into(),
                own_folder: false,
                copy: None,
                refs_in: None,
                attachments: Vec::new(),
            },
        )
        .unwrap();
        assert!(paths.chat_dir("t3").is_dir());
        // A name that is not plain is never made into a path.
        let sneaky = Gone {
            thread: "../project".into(),
            own_folder: true,
            copy: None,
            refs_in: None,
            attachments: Vec::new(),
        };
        remove_files(&paths, &sneaky).unwrap();
        assert!(project.join("keep.txt").is_file());
        let _ = folder_link::remove_tree(&root);
    }

    #[test]
    fn only_octets_own_copies_are_removed() {
        let root = scratch("copy");
        let paths = Paths::at(root.join("home"));
        paths.ensure().unwrap();
        let outside = root.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let copy = Workspace {
            path: outside.clone(),
            root: outside.clone(),
            branch: "octet/x".into(),
            base: "abc".into(),
            repo: root.join("repo"),
        };
        assert!(remove_copy(&paths, &copy).is_err());
        assert!(outside.is_dir());
        let whole = Workspace { root: paths.worktrees_dir(), ..copy.clone() };
        assert!(remove_copy(&paths, &whole).is_err());
        // One whose project is gone is a folder of Octet's: it goes.
        let mine = paths.worktree_dir("t1");
        std::fs::create_dir_all(&mine).unwrap();
        std::fs::write(mine.join("a.txt"), "a").unwrap();
        remove_copy(&paths, &Workspace { path: mine.clone(), root: mine.clone(), ..copy }).unwrap();
        assert!(!mine.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn what_is_left_to_remove_is_kept_as_written() {
        let gone = Gone {
            thread: "t1".into(),
            own_folder: true,
            copy: None,
            refs_in: None,
            attachments: Vec::new(),
        };
        let written = serde_json::to_value(&gone).unwrap();
        assert_eq!(written, serde_json::json!({ "thread": "t1", "own_folder": true }));
        let read: Gone = serde_json::from_value(serde_json::json!({ "thread": "t2" })).unwrap();
        assert_eq!(
            read,
            Gone {
                thread: "t2".into(),
                own_folder: false,
                copy: None,
                refs_in: None,
                attachments: Vec::new()
            }
        );
    }

    #[test]
    fn remove_files_cleans_unreferenced_attachments_and_respects_queue_refs() {
        let root = scratch("attachments-gc");
        let paths = Paths::at(root.join("home"));
        paths.ensure().unwrap();
        let month = paths.attachments_dir().join("2026-12");
        std::fs::create_dir_all(&month).unwrap();
        let exclusive = month.join("exclusive.png");
        let shared_in_queue = month.join("queued.png");
        std::fs::write(&exclusive, b"a").unwrap();
        std::fs::write(&shared_in_queue, b"b").unwrap();

        // Thread 1 references both in events.jsonl.
        std::fs::create_dir_all(paths.thread_dir("t1")).unwrap();
        let ev1 = Event::ephemeral(EventKind::UserMessage {
            text: "hi".into(),
            steer: false,
            attachments: vec![
                octet_core::model::Attachment::of(&exclusive),
                octet_core::model::Attachment::of(&shared_in_queue),
            ],
            by_octet: false,
            from_thread: None,
            from_title: None,
        });
        std::fs::write(paths.events_file("t1"), format!("{}\n", serde_json::to_string(&ev1).unwrap()))
            .unwrap();

        // Thread 2 references shared_in_queue only in queue.json.
        std::fs::create_dir_all(paths.thread_dir("t2")).unwrap();
        let q2 = serde_json::json!({
            "next_id": 1,
            "items": [{
                "id": 1,
                "text": "queued",
                "attachments": [octet_core::model::Attachment::of(&shared_in_queue)]
            }]
        });
        std::fs::write(paths.queue_file("t2"), serde_json::to_vec(&q2).unwrap()).unwrap();

        let gone1 = Gone {
            thread: "t1".into(),
            own_folder: false,
            copy: None,
            refs_in: None,
            attachments: thread_attachments(&paths, &paths.thread_dir("t1")),
        };
        remove_files(&paths, &gone1).unwrap();
        assert!(!exclusive.exists());
        assert!(shared_in_queue.exists());
        assert!(month.is_dir());
        // Idempotent retry after thread_dir is already gone.
        remove_files(&paths, &gone1).unwrap();
        assert!(shared_in_queue.exists());

        let gone2 = Gone {
            thread: "t2".into(),
            own_folder: false,
            copy: None,
            refs_in: None,
            attachments: thread_attachments(&paths, &paths.thread_dir("t2")),
        };
        remove_files(&paths, &gone2).unwrap();
        assert!(!shared_in_queue.exists());
        assert!(!month.exists());

        let _ = std::fs::remove_dir_all(&root);
    }
}
