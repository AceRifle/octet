//! Where a thread works, and what it changed there.
//!
//! A thread works in the project folder itself or in a copy of its own (a
//! git worktree on its own branch, under `~/.octet/worktrees`), so that two
//! threads never overwrite each other's files. Which of the two is decided
//! when the thread gets its first message and never changes afterwards.
//!
//! Everything that runs git is slow, so it happens off the engine's loop
//! (see `Engine::later`) and only through `octet_workspace`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use octet_core::model::{Isolation, Workspace};
use octet_core::proto::{DiffStep, DiffView, FileChange};
use octet_workspace as git;
use octet_workspace::together;

use super::ready::Ready;
use super::*;

/// The most of a diff that is sent to a window.
const PATCH_LIMIT: usize = 1024 * 1024;

pub(super) const NOT_GIT: &str =
    "This project is not a git repository, so Octet cannot show or save changes here.";
pub(super) const PUT_AWAY: &str =
    "This thread's copy of the project was put away when the thread was archived. \
                        Send it a message to bring the copy back.";
pub(super) const BUSY: &str = "Wait until the AI has finished, or stop it first.";
const STARTED: &str = "This thread has already started work, so where it works can no longer be changed.";

/// Copies are made, brought back and removed one at a time, so that a copy
/// is never removed while it is being made ready for a message.
static COPIES: Mutex<()> = Mutex::new(());

pub(super) fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    COPIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// What has to happen to a thread's folder before it can take a message.
pub(super) enum Prepare {
    /// Make the thread its own copy. When it is not `required` (the thread
    /// is on `auto`), a project that cannot be copied is simply worked in.
    Copy { project_dir: PathBuf, root: PathBuf, branch: String, required: bool, ready: Ready },
    /// The copy's folder is gone: make it again from its branch.
    Restore(Workspace, Ready),
}

/// What was done, with the lines the thread shows about making a copy
/// ready (see `ready`).
pub(super) enum Prepared {
    Folder,
    Copy(Workspace, Vec<EventKind>),
    Restored(Vec<EventKind>),
}

impl Prepare {
    fn run(self) -> Result<Prepared> {
        match self {
            Prepare::Copy { project_dir, root, branch, required, ready } => {
                match create_copy(&project_dir, &root, &branch, &ready) {
                    Ok((workspace, lines)) => Ok(Prepared::Copy(workspace, lines)),
                    Err(err) if required => Err(err),
                    Err(_) => Ok(Prepared::Folder),
                }
            }
            Prepare::Restore(workspace, ready) => {
                let made = {
                    let _turn = one_at_a_time();
                    let missing = !workspace.root.is_dir();
                    if missing {
                        git::restore_worktree(&workspace.repo, &workspace.root, &workspace.branch)?;
                        std::fs::create_dir_all(&workspace.path)?;
                    }
                    missing
                };
                // Made again from its branch: what git does not keep is
                // brought again, and the set-up command (of the commit the
                // copy first started from) runs again.
                let lines = if made { ready.make(&workspace) } else { Vec::new() };
                Ok(Prepared::Restored(lines))
            }
        }
    }
}

/// Create a git worktree copy for a thread, returning the attached
/// [`Workspace`] and any setup-command lines to note in the thread log.
pub(super) fn create_copy(
    project_dir: &Path,
    root: &Path,
    branch: &str,
    ready: &Ready,
) -> Result<(Workspace, Vec<EventKind>)> {
    let workspace = {
        let _turn = one_at_a_time();
        let (repo, below) = can_copy(project_dir)?;
        let made = git::create_worktree(&repo, root, branch, None)?;
        let path = root.join(below);
        // A project folder that git does not know yet is not in the copy.
        std::fs::create_dir_all(&path)?;
        Workspace { path, root: root.to_path_buf(), branch: made.branch, base: made.base, repo }
    };
    // Bringing files and a set-up command can take minutes:
    // other copies are not held up meanwhile.
    let lines = ready.make(&workspace);
    Ok((workspace, lines))
}

/// Whether the project in `project_dir` can be copied: its repository's top
/// folder, and the way from there down to `project_dir`.
pub(super) fn can_copy(project_dir: &Path) -> Result<(PathBuf, PathBuf)> {
    let Some((repo, below)) = git::locate(project_dir) else {
        bail!(
            "{} is not a git repository (or git is not installed), so a thread cannot have its own \
             copy of it. Let the thread work in the project folder instead.",
            project_dir.display()
        );
    };
    if git::head(&repo).is_none() {
        bail!(
            "This project has no commits yet, so it cannot be copied. Make a first commit, or let the \
             thread work in the project folder."
        );
    }
    Ok((repo, below))
}

/// Whether a thread on `auto` needs its own copy: another thread of the
/// same project is working in the project folder itself right now. `others`
/// are all threads, each with whether it is working.
fn shares_folder<'a>(thread: &ThreadMeta, others: impl IntoIterator<Item = (&'a ThreadMeta, bool)>) -> bool {
    others.into_iter().any(|(other, working)| {
        working
            && other.id != thread.id
            && other.parent.is_none()
            && !other.archived
            && other.workspace.is_none()
            && other.project_dir == thread.project_dir
    })
}

/// Keep at most `limit` bytes of a diff, ending on a whole line. True when
/// something was cut off.
fn cap_patch(mut patch: String, limit: usize) -> (String, bool) {
    if patch.len() <= limit {
        return (patch, false);
    }
    let mut end = limit;
    while !patch.is_char_boundary(end) {
        end -= 1;
    }
    let end = patch[..end].rfind('\n').map_or(end, |newline| newline + 1);
    patch.truncate(end);
    (patch, true)
}

const NOT_A_STEP: &str = "That is not a step of this thread.";
const STEPS_BACKWARDS: &str = "The first step shown has to come before the last one.";
/// Why a thread has no steps to show one by one.
const NO_STEPS_YET: &str = "This thread has no messages yet, so it has no steps.";
const NO_RECORDS: &str = "Octet did not record this thread's files before each message (it was brought in \
                          from elsewhere, or it started before Octet kept such records), so its steps cannot \
                          be shown one by one.";
/// The most of a message shown as a step's name.
const STEP_TEXT: usize = 120;

/// One step as the review needs it: what is shown, and the commit that
/// recorded the files when it began.
struct Step {
    shown: DiffStep,
    commit: String,
}

/// The thread's steps, oldest first: each of the user's messages (`events`
/// are the ones that still count) before which the files were recorded, by
/// a commit `trees` still knows. `number` counts all of the user's
/// messages, recorded or not. The second value: whether there is any
/// message at all.
fn steps_of(events: &[Event], trees: &HashMap<String, String>) -> (Vec<Step>, bool) {
    let recorded: HashMap<u64, &str> = events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::Checkpoint { commit, message_seq } => Some((*message_seq, commit.as_str())),
            _ => None,
        })
        .collect();
    let mut steps = Vec::new();
    let mut number = 0u32;
    for event in events {
        let (EventKind::UserMessage { text, steer: false, .. }, Some(seq)) = (&event.kind, event.seq) else {
            continue;
        };
        number += 1;
        let Some(commit) = recorded.get(&seq).filter(|commit| trees.contains_key(**commit)) else { continue };
        let first = text.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default();
        let text = match first.char_indices().nth(STEP_TEXT) {
            Some((end, _)) => format!("{}…", first[..end].trim_end()),
            None => first.to_string(),
        };
        steps.push(Step {
            shown: DiffStep { seq, number, text, ts: event.ts, changed: false },
            commit: commit.to_string(),
        });
    }
    (steps, number > 0)
}

/// The commits that hold the files at the start and at the end of the steps
/// `from` to `to` (by the `seq` of their messages), and the two steps' seqs.
/// `now` is the files as they are now, the end of the last step.
fn step_range(
    steps: &[Step],
    from: Option<u64>,
    to: Option<u64>,
    now: &str,
) -> Result<(String, String, u64, u64)> {
    let find =
        |seq: u64| steps.iter().position(|step| step.shown.seq == seq).ok_or_else(|| anyhow!(NOT_A_STEP));
    let first = match from {
        Some(seq) => find(seq)?,
        None => 0,
    };
    let last = match to {
        Some(seq) => find(seq)?,
        None => steps.len() - 1,
    };
    if first > last {
        bail!(STEPS_BACKWARDS);
    }
    let end = steps.get(last + 1).map_or(now, |next| next.commit.as_str());
    Ok((steps[first].commit.clone(), end.to_string(), steps[first].shown.seq, steps[last].shown.seq))
}

/// A git action on what a thread changed.
pub(super) enum Git {
    /// What changed: all of it, or from the start of step `from` to the end
    /// of step `to` (see `Request::Diff`).
    Diff {
        from: Option<u64>,
        to: Option<u64>,
    },
    Commit(String),
    Push,
    PullRequest(String),
    Merge,
}

struct GitJob {
    /// The thread whose folder this is about.
    thread: String,
    work_dir: PathBuf,
    workspace: Option<Workspace>,
    /// That thread's log, which says how the files were when it started.
    events_file: PathBuf,
    action: Git,
    /// Behave as with a git that cannot say beforehand what would clash
    /// (see `project_merge`).
    old_git: bool,
    /// The GitHub account of the thread's project, for a push and a pull
    /// request (its token is asked for off the loop, just before git or
    /// `gh` starts; see `github`). `None`: the person's own setup.
    run_as: Option<super::github::RunAs>,
}

impl GitJob {
    fn run(self) -> Result<Response> {
        self.act().map(|(response, _)| response)
    }

    /// Run it. With the answer, the commit the copy is to be compared with
    /// from now on, when that moved: a commit that concluded bringing in
    /// the project's branch makes the copy's own work what it has beyond it.
    fn act(self) -> Result<(Response, Option<String>)> {
        let dir = &self.work_dir;
        let put_away = self.workspace.as_ref().is_some_and(|workspace| !workspace.root.is_dir());
        // A branch can be merged without its folder; everything else needs it.
        if put_away && !matches!(self.action, Git::Merge) {
            bail!(PUT_AWAY);
        }
        if !put_away && git::repo_root(dir).is_none() {
            bail!(NOT_GIT);
        }
        let done = |text: String| Ok((Response::Done { text }, None));
        match self.action {
            Git::Diff { from, to } => {
                // The steps: the user's messages that still count, each
                // with the files as they were before it.
                let events = live(eventlog::read(&self.events_file, 0).unwrap_or_default());
                let commits: Vec<String> = events
                    .iter()
                    .filter_map(|event| match &event.kind {
                        EventKind::Checkpoint { commit, .. } => Some(commit.clone()),
                        _ => None,
                    })
                    .collect();
                let trees = git::trees(dir, &commits)?;
                let (mut steps, any_message) = steps_of(&events, &trees);
                if steps.is_empty() && (from.is_some() || to.is_some()) {
                    bail!(if any_message { NO_RECORDS } else { NO_STEPS_YET });
                }
                let keep_as = format!("{}/{}/review", git::CHECKPOINT_REFS, self.thread);
                let now = git::snapshot(dir, "octet: review", &keep_as)?;
                // A step changed something when the files at its end are
                // not the ones at its start.
                let now_tree = git::trees(dir, std::slice::from_ref(&now))?.remove(&now);
                for index in 0..steps.len() {
                    let start = trees.get(&steps[index].commit);
                    let end = match steps.get(index + 1) {
                        Some(next) => trees.get(&next.commit),
                        None => now_tree.as_ref(),
                    };
                    steps[index].shown.changed = start != end;
                }
                let (base, end, shown) = if from.is_some() || to.is_some() {
                    let (start, end, first, last) = step_range(&steps, from, to, &now)?;
                    (start, end, Some((first, last)))
                } else {
                    // A copy is compared with the commit it was made from.
                    // A thread in the project folder is compared with the
                    // files as they were before its first message, so that
                    // only what the thread did shows; one from before
                    // checkpoints, with the last commit.
                    let base = match &self.workspace {
                        Some(workspace) => workspace.base.clone(),
                        None => rewind::first_checkpoint(&self.events_file)
                            .filter(|commit| git::commit_exists(dir, commit))
                            .or_else(|| git::head(dir))
                            .ok_or_else(|| {
                                anyhow!(
                                "This project has no commits yet, so there is nothing to compare its files with."
                            )
                            })?,
                    };
                    (base, now, None)
                };
                let (changes, patch) = git::changes_between(dir, &base, &end)?;
                let (patch, truncated) = cap_patch(patch, PATCH_LIMIT);
                let no_steps = match (steps.is_empty(), any_message) {
                    (false, _) => None,
                    (true, true) => Some(NO_RECORDS.to_string()),
                    (true, false) => Some(NO_STEPS_YET.to_string()),
                };
                let view = Response::Diff(DiffView {
                    steps: steps.into_iter().map(|step| step.shown).collect(),
                    from: shown.map(|(first, _)| first),
                    to: shown.map(|(_, last)| last),
                    no_steps,
                    files: changes
                        .into_iter()
                        .map(|change| FileChange { path: change.path, status: change.status.to_string() })
                        .collect(),
                    patch,
                    truncated,
                    work_dir: self.work_dir.clone(),
                    branch: self.workspace.map(|workspace| workspace.branch),
                    base: Some(base),
                    uncommitted: git::has_changes(dir)?,
                });
                Ok((view, None))
            }
            Git::Commit(message) => {
                if let Some(files) = together::combining(dir)?.filter(|files| !files.is_empty()) {
                    bail!(
                        "These files still have both versions in them: {}. Finish them (or undo the combining) \
                         first.",
                        project_merge::listed(&files)
                    );
                }
                let brought = together::merge_head(dir);
                let made = git::commit_all(dir, &message)?;
                // What was concluded came from the project's branch.
                let base = match (brought, &self.workspace) {
                    (Some(brought), Some(workspace)) => together::branch_of(&workspace.repo)
                        .filter(|branch| together::is_part_of(&workspace.repo, &brought, branch))
                        .map(|_| brought),
                    _ => None,
                };
                Ok((Response::Done { text: format!("Committed as {made}.") }, base))
            }
            Git::Push => {
                let account = super::github::token_for(self.run_as.as_ref(), dir, Some("origin"))?;
                done(format!("Pushed the branch {}.", git::push_as(dir, account.as_ref())?))
            }
            Git::PullRequest(title) => {
                let account = super::github::token_for(self.run_as.as_ref(), dir, None)?;
                done(format!("Pull request opened: {}", git::pull_request_as(dir, &title, account.as_ref())?))
            }
            Git::Merge => {
                let Some(workspace) = &self.workspace else { bail!(NO_COPY) };
                if !put_away && git::has_changes(&workspace.root)? {
                    bail!(
                        "This thread's copy has changes that are not committed. Commit them first, then merge."
                    );
                }
                let Some(project_branch) = together::branch_of(&workspace.repo) else {
                    bail!(project_merge::DETACHED)
                };
                if together::tracked_changes(&workspace.repo)? > 0 {
                    bail!(git::PROJECT_UNCOMMITTED);
                }
                // Refused before anything is touched when files would clash.
                let clashing = match self.old_git {
                    true => None,
                    false => together::clashes(&workspace.repo, &project_branch, &workspace.branch),
                };
                if let Some(files) = clashing.filter(|files| !files.is_empty()) {
                    bail!(
                        "This thread and {project_branch} changed the same files: {}. Bring the project's work into \
                         the thread first (Update), then merge.",
                        project_merge::listed(&files)
                    );
                }
                git::merge_into(&workspace.repo, &workspace.branch)?;
                let into = git::current_branch(&workspace.repo)?;
                done(format!("Merged {} into {into}.", workspace.branch))
            }
        }
    }
}

const NO_COPY: &str = "This thread works in the project folder itself, so there is nothing to merge.";

impl Engine {
    /// The thread whose folder `meta`'s thread works in: a sub-agent works
    /// where the thread that started it works.
    pub(super) fn owner<'a>(&'a self, meta: &'a ThreadMeta) -> &'a ThreadMeta {
        meta.parent.as_ref().and_then(|parent| self.threads.get(parent)).map_or(meta, |parent| &parent.meta)
    }

    /// A thread and the sub-agents it started.
    fn family(&self, owner: &str) -> Vec<String> {
        let mut all = self.children(owner);
        all.push(owner.to_string());
        all
    }

    /// Whether the thread or one of its sub-agents is working.
    pub(super) fn family_busy(&self, owner: &str) -> bool {
        let busy = |id: &String| self.threads.get(id).is_some_and(|thread| thread.meta.status.is_busy());
        self.family(owner).iter().any(busy)
    }

    /// Whether the thread is working, or was just handed a message that its
    /// worker has not picked up yet.
    pub(super) fn working(&self, meta: &ThreadMeta) -> bool {
        meta.status.is_busy()
            || self
                .runners
                .get(&meta.id)
                .is_some_and(|slot| matches!(slot.phase, Phase::Starting { .. }) && !slot.pending.is_empty())
    }

    /// Whether anything has been said in the thread yet.
    pub(super) fn has_history(&self, thread: &str) -> bool {
        std::fs::metadata(self.paths.events_file(thread)).is_ok_and(|file| file.len() > 0)
    }

    /// A thread's place of work can be chosen until it gets its first message.
    fn started(&self, meta: &ThreadMeta) -> bool {
        meta.workspace.is_some() || self.preparing.contains_key(&meta.id) || self.has_history(&meta.id)
    }

    // ───────────────────────── before a message ─────────────────────────

    /// A message for a thread: handed over at once when the thread's folder
    /// is ready, else once it has been made ready off this loop.
    pub(super) fn message(
        &mut self,
        reply: Reply,
        thread: String,
        request: Request,
    ) -> Result<Option<Response>> {
        // Messages sent while the folder is being made ready follow in order.
        if let Some(held) = self.preparing.get_mut(&thread) {
            held.push((reply, request));
            return Ok(None);
        }
        // Whatever would refuse the message is found out first, so that a
        // refused message leaves no copy behind.
        if matches!(&request, Request::Send { text, .. } if text.trim().is_empty()) {
            bail!("There is nothing to send.");
        }
        // Nothing starts working while its project is being merged; a
        // message for a thread that works already waits for the merge.
        if self.merge_gate(reply, &thread, &request)? {
            return Ok(None);
        }
        self.route(&thread)?;
        // Files that go with it are looked at off this loop; messages sent
        // meanwhile follow in order.
        let attached = tools::attached(&request).to_vec();
        if attached.is_empty() {
            return self.message_checked(reply, thread, request);
        }
        self.preparing.insert(thread.clone(), Vec::new());
        self.off_loop(
            move || tools::check_attachments(&attached),
            move |engine, checked| {
                let held = engine.preparing.remove(&thread).unwrap_or_default();
                match checked.and_then(|()| engine.message_checked(reply, thread, request)) {
                    Ok(Some(response)) => engine.answer(reply, Ok(response)),
                    // The answer follows once the thread's folder is ready.
                    Ok(None) => {}
                    Err(err) => engine.answer(reply, Err(err)),
                }
                for (reply, request) in held {
                    engine.dispatch(reply, request);
                }
            },
        );
        Ok(None)
    }

    /// The rest of [`Self::message`], once the message is known to be one
    /// that can be sent.
    fn message_checked(
        &mut self,
        reply: Reply,
        thread: String,
        request: Request,
    ) -> Result<Option<Response>> {
        let Some(job) = self.preparation(&thread, &request)? else {
            return self.request(reply.conn, request).map(Some);
        };
        self.preparing.insert(thread.clone(), Vec::new());
        self.later(
            reply,
            move || job.run(),
            move |engine, prepared| {
                let held = engine.preparing.remove(&thread).unwrap_or_default();
                let result = prepared.and_then(|prepared| {
                    engine.prepared(&thread, prepared);
                    engine.request(reply.conn, request)
                });
                // A window is told why in the answer to its message. A
                // message nobody sent has only the thread to say it in.
                if let Err(err) = &result {
                    engine.unanswered(reply, &thread, err);
                }
                for (reply, request) in held {
                    engine.dispatch(reply, request);
                }
                result
            },
        );
        Ok(None)
    }

    /// What must be done to the thread's folder before it takes a message.
    /// `None` when it is ready as it is.
    fn preparation(&mut self, thread: &str, request: &Request) -> Result<Option<Prepare>> {
        let meta = self.thread(thread)?.meta.clone();
        let owner = self.owner(&meta).clone();
        if let Some(workspace) = owner.workspace {
            // A copy that was (or is just being) put away comes back.
            let being_removed = self.keep_copy(&owner.id);
            let ready = workspace.root.is_dir() && !being_removed;
            let make_ready = Ready::new(&self.settings.trusted_setup);
            return Ok((!ready).then_some(Prepare::Restore(workspace, make_ready)));
        }
        if meta.parent.is_some() || meta.isolation == Isolation::Folder {
            return Ok(None);
        }
        // A thread from before threads had copies stays where it has worked.
        let copy = if self.has_history(thread) {
            None
        } else {
            match meta.isolation {
                Isolation::Copy => Some(true),
                _ => {
                    let others = self.threads.values().map(|other| (&other.meta, self.working(&other.meta)));
                    shares_folder(&meta, others).then_some(false)
                }
            }
        };
        let Some(required) = copy else {
            self.prepared(thread, Prepared::Folder);
            return Ok(None);
        };
        // The branch is named after the thread, which its first message names.
        let title = match request {
            Request::Send { text, .. } if meta.title == DEFAULT_TITLE => title_from(text),
            Request::Steer { text: Some(text), .. } if meta.title == DEFAULT_TITLE => title_from(text),
            _ => meta.title.clone(),
        };
        let short_id = &meta.id[meta.id.len().saturating_sub(8)..];
        Ok(Some(Prepare::Copy {
            project_dir: meta.project_dir.clone(),
            root: self.paths.worktree_dir(&meta.id),
            branch: git::branch_name(&title, short_id),
            required,
            ready: Ready::new(&self.settings.trusted_setup),
        }))
    }

    /// Write down where the thread works from now on.
    fn prepared(&mut self, thread: &str, prepared: Prepared) {
        let Some(snapshot) = self.threads.get_mut(thread) else { return };
        let lines = match prepared {
            Prepared::Folder => {
                snapshot.meta.isolation = Isolation::Folder;
                Vec::new()
            }
            Prepared::Copy(workspace, lines) => {
                snapshot.meta.isolation = Isolation::Copy;
                snapshot.meta.workspace = Some(workspace);
                lines
            }
            Prepared::Restored(lines) => {
                self.ready_lines(thread, lines);
                return;
            }
        };
        self.ready_lines(thread, lines);
        self.settings_changed(thread);
        // It may work on a branch of its own from now on.
        self.pull_request_place_changed(thread);
    }

    /// Lines about making the thread's copy ready: the thread's worker
    /// writes them with the next message it is handed.
    fn ready_lines(&mut self, thread: &str, lines: Vec<EventKind>) {
        if !lines.is_empty() {
            self.copy_lines.entry(thread.to_string()).or_default().extend(lines);
        }
    }

    // ───────────────────────── choosing ─────────────────────────

    /// A new thread that is to have its own copy: refused straight away when
    /// its project cannot be copied.
    pub(super) fn create_with_copy(&mut self, reply: Reply, request: Request) -> Result<Option<Response>> {
        let Request::ThreadCreate { project_dir, .. } = &request else {
            return self.request(reply.conn, request).map(Some);
        };
        let project_dir = existing_dir(project_dir)?;
        self.later(
            reply,
            move || can_copy(&project_dir),
            move |engine, possible| {
                possible?;
                engine.request(reply.conn, request)
            },
        );
        Ok(None)
    }

    pub(super) fn set_isolation(
        &mut self,
        reply: Reply,
        thread: String,
        isolation: Isolation,
    ) -> Result<Option<Response>> {
        let meta = self.thread(&thread)?.meta.clone();
        if meta.parent.is_some() {
            bail!("A sub-agent works where the thread that started it works.");
        }
        // Its folder is its own and starts empty: there is nothing to copy.
        if meta.no_project && isolation != Isolation::Folder {
            bail!("A thread without a project folder always works in its own folder.");
        }
        if meta.isolation == isolation {
            return Ok(Some(Response::Thread(self.thread(&thread)?.clone())));
        }
        if self.started(&meta) {
            bail!(STARTED);
        }
        let apply = move |engine: &mut Engine| {
            // A message may have arrived while the project was looked at.
            let snapshot = engine.thread(&thread)?;
            if engine.started(&snapshot.meta) {
                bail!(STARTED);
            }
            let no_project = snapshot.meta.no_project;
            engine.thread_mut(&thread)?.meta.isolation = isolation;
            if !no_project {
                let _ = engine.store.set_setting("default_isolation", &isolation);
            }
            engine.saved(&thread);
            Ok(Response::Thread(engine.thread(&thread)?.clone()))
        };
        if isolation != Isolation::Copy {
            return apply(self).map(Some);
        }
        let project_dir = meta.project_dir;
        self.later(
            reply,
            move || can_copy(&project_dir),
            move |engine, possible| {
                possible?;
                apply(engine)
            },
        );
        Ok(None)
    }

    /// Move an idle folder-mode thread into its own git worktree copy even
    /// after messages have been exchanged (`Request::ThreadPromoteWorktree`).
    pub(super) fn promote_worktree(&mut self, reply: Reply, thread: String) -> Result<Option<Response>> {
        if self.deleting(&thread) {
            bail!(super::delete::BEING_DELETED);
        }
        let meta = self.thread(&thread)?.meta.clone();
        if meta.archived {
            bail!("This thread is archived. Unarchive it before moving it to its own copy.");
        }
        if meta.no_project {
            bail!("A thread without a project folder always works in its own folder.");
        }
        if meta.parent.is_some() {
            bail!("A sub-agent works where the thread that started it works.");
        }
        if meta.side_of.is_some() {
            bail!("A side question thread cannot be moved to its own copy.");
        }
        if meta.workspace.is_some() {
            bail!("This thread already has its own copy of the project.");
        }
        if !self.at_rest(&meta) || self.family_busy(&meta.id) || self.preparing.contains_key(&meta.id) {
            bail!(BUSY);
        }
        self.refuse_while_merging(&meta.project_dir)?;
        self.refuse_while_removing(&meta.project_dir)?;

        // Stop any idle runner so the next turn starts cleanly inside the new worktree.
        self.stop_idle_runner(&thread);

        let project_dir = meta.project_dir.clone();
        let root = self.paths.worktree_dir(&meta.id);
        let short_id = &meta.id[meta.id.len().saturating_sub(8)..];
        let branch = git::branch_name(&meta.title, short_id);
        let ready = Ready::new(&self.settings.trusted_setup);

        self.preparing.insert(thread.clone(), Vec::new());
        self.later(
            reply,
            move || create_copy(&project_dir, &root, &branch, &ready),
            move |engine, made| {
                let held = engine.preparing.remove(&thread).unwrap_or_default();
                let result = made.and_then(|(ws, lines)| {
                    let snapshot = engine.thread_mut(&thread)?;
                    snapshot.meta.workspace = Some(ws);
                    snapshot.meta.isolation = Isolation::Copy;
                    snapshot.meta.backend_sessions.clear();
                    engine.ready_lines(&thread, lines);
                    engine.saved(&thread);
                    engine.pull_request_place_changed(&thread);
                    engine.project_work_changed_for(&thread);
                    Ok(Response::Thread(engine.thread(&thread)?.clone()))
                });
                for (reply, request) in held {
                    engine.dispatch(reply, request);
                }
                result
            },
        );
        Ok(None)
    }

    // ───────────────────────── review and git actions ─────────────────────────

    pub(super) fn git(&mut self, reply: Reply, thread: &str, action: Git) -> Result<Option<Response>> {
        let asked = &self.thread(thread)?.meta;
        let owner = self.owner(asked);
        // Looking is always allowed; changing waits for the AI.
        if !matches!(action, Git::Diff { .. }) && self.family_busy(&owner.id) {
            bail!(BUSY);
        }
        let action = match action {
            Git::Commit(message) if message.trim().is_empty() => bail!("A commit needs a message."),
            Git::Commit(message) => Git::Commit(message.trim().to_string()),
            Git::PullRequest(title) if title.trim().is_empty() => Git::PullRequest(asked.title.clone()),
            Git::PullRequest(title) => Git::PullRequest(title.trim().to_string()),
            Git::Merge if owner.workspace.is_none() => bail!(NO_COPY),
            other => other,
        };
        if matches!(action, Git::Merge) {
            self.refuse_while_merging(&owner.project_dir)?;
            self.refuse_while_folder_works(&owner.project_dir)?;
        }
        let looks = matches!(action, Git::Diff { .. });
        // While it runs nothing may start working where it changes things:
        // a merge changes the project folder (all of its threads wait), the
        // others the thread's own folder.
        let merged_into = matches!(action, Git::Merge).then(|| super::project_pages::key(&owner.project_dir));
        // After Octet's own push or pull request, the branch's pull request
        // is looked for again at once.
        let moved = match &action {
            Git::Push => Some(super::pull_requests::Why::Pushed),
            Git::PullRequest(_) => Some(super::pull_requests::Why::Opened),
            _ => None,
        };
        let run_as = match &action {
            Git::Push | Git::PullRequest(_) => self.run_as(&owner.project_dir),
            _ => None,
        };
        let job = GitJob {
            thread: owner.id.clone(),
            work_dir: owner.work_dir().to_path_buf(),
            workspace: owner.workspace.clone(),
            events_file: self.paths.events_file(&owner.id),
            action,
            old_git: self.old_git(),
            run_as,
        };
        let asked = thread.to_string();
        let owner = owner.id.clone();
        match &merged_into {
            Some(project) => self.merge_begins(project),
            None if !looks => self.copy_busy(&owner, true),
            None => {}
        }
        self.later(
            reply,
            move || job.act(),
            move |engine, done| {
                match &merged_into {
                    Some(project) => engine.merge_over(project),
                    None if !looks => engine.copy_busy(&owner, false),
                    None => {}
                }
                if let (Some(why), Ok(_)) = (moved, &done) {
                    engine.pull_request_moved(&asked, why);
                }
                let (response, base) = done?;
                if let Some(base) = base {
                    engine.new_base(&owner, base);
                }
                // What it has to merge (or the project's branch) changed.
                if !looks {
                    engine.project_work_changed_for(&owner);
                }
                Ok(response)
            },
        );
        Ok(None)
    }

    /// What a suggestion is written from (see `written`), to be found off
    /// this loop: what the thread changed, exactly as the Changes pane shows
    /// it, and the messages of at most `commits` commits on its branch since
    /// it started (newest first).
    pub(super) fn changes_job(
        &self,
        thread: &str,
        commits: usize,
    ) -> Result<impl FnOnce() -> Result<(DiffView, Vec<String>)> + Send + 'static> {
        let owner = self.owner(&self.thread(thread)?.meta).clone();
        let job = GitJob {
            thread: owner.id.clone(),
            work_dir: owner.work_dir().to_path_buf(),
            workspace: owner.workspace.clone(),
            events_file: self.paths.events_file(&owner.id),
            action: Git::Diff { from: None, to: None },
            old_git: false,
            run_as: None,
        };
        Ok(move || {
            let work_dir = job.work_dir.clone();
            let Response::Diff(diff) = job.run()? else { bail!("no diff") };
            let messages = match &diff.base {
                Some(base) if commits > 0 => {
                    git::commit_messages(&work_dir, base, commits).unwrap_or_default()
                }
                _ => Vec::new(),
            };
            Ok((diff, messages))
        })
    }

    // ───────────────────────── putting copies away ─────────────────────────

    /// The thread was archived: its copy's folder can go once nothing works
    /// in it any more. The branch stays, and so does `meta.workspace`, so
    /// the copy can be made again.
    pub(super) fn put_away(&mut self, thread: &str) {
        let has_copy = self.threads.get(thread).is_some_and(|snapshot| snapshot.meta.workspace.is_some());
        // A copy that is being worked in stays where it is.
        if !has_copy || self.family_busy(thread) {
            return;
        }
        self.cleanups.insert(thread.to_string());
        self.clean_up(thread);
    }

    /// The copy is wanted after all. True when its removal was already under
    /// way (the folder may or may not be gone).
    pub(super) fn keep_copy(&mut self, thread: &str) -> bool {
        self.cleanups.remove(thread);
        match self.removals.remove(thread) {
            Some(cancelled) => {
                cancelled.store(true, Ordering::SeqCst);
                true
            }
            None => false,
        }
    }

    /// Remove the copy of an archived thread, if that is still wanted and
    /// every worker that had it open has left. Called when a worker leaves.
    pub(super) fn clean_up(&mut self, thread: &str) {
        let Some(owner) = self.threads.get(thread).map(|snapshot| self.owner(&snapshot.meta).id.clone())
        else {
            return;
        };
        if !self.cleanups.contains(&owner)
            || self.family(&owner).iter().any(|id| self.runners.contains_key(id))
        {
            return;
        }
        self.cleanups.remove(&owner);
        let Some(workspace) = self.threads.get(&owner).and_then(|snapshot| snapshot.meta.workspace.clone())
        else {
            return;
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        self.removals.insert(owner.clone(), cancelled.clone());
        let flag = cancelled.clone();
        self.off_loop(
            move || {
                let _turn = one_at_a_time();
                if flag.load(Ordering::SeqCst) || !workspace.root.is_dir() {
                    return Ok(());
                }
                // Work that was not committed is not Octet's to throw away.
                if git::has_changes(&workspace.root)? {
                    return Ok(());
                }
                // The AI's program may need a moment to let go of the folder.
                let mut tries = 0;
                loop {
                    match git::remove_worktree(&workspace.repo, &workspace.root, false) {
                        Ok(()) => return Ok(()),
                        Err(err) if tries == 5 => return Err(err),
                        Err(_) => {
                            tries += 1;
                            std::thread::sleep(Duration::from_millis(300));
                        }
                    }
                }
            },
            move |engine, removed| {
                if engine.removals.get(&owner).is_some_and(|current| Arc::ptr_eq(current, &cancelled)) {
                    engine.removals.remove(&owner);
                }
                if let Err(err) = removed {
                    eprintln!("could not remove the copy of thread {owner}: {err:#}");
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seq: u64, kind: EventKind) -> Event {
        Event { seq: Some(seq), ts: Utc::now(), kind }
    }

    fn said(seq: u64, text: &str, steer: bool) -> Event {
        at(
            seq,
            EventKind::UserMessage {
                text: text.into(),
                steer,
                attachments: Vec::new(),
                by_octet: false,
                from_thread: None,
                from_title: None,
            },
        )
    }

    fn recorded(seq: u64, commit: &str, message_seq: u64) -> Event {
        at(seq, EventKind::Checkpoint { commit: commit.into(), message_seq })
    }

    #[test]
    fn the_steps_are_the_recorded_messages_and_each_runs_to_the_next() {
        let events = vec![
            said(1, "\n  Fix the login page\nand the rest", false),
            recorded(2, "c1", 1),
            said(3, "pushed in", true),
            // Before checkpoints, or one whose commit is gone: counted, not a step.
            said(4, "unrecorded", false),
            said(5, "gone", false),
            recorded(6, "c5", 5),
            said(7, &"long ".repeat(40), false),
            recorded(8, "c7", 7),
        ];
        let trees: HashMap<String, String> =
            [("c1", "t1"), ("c7", "t7")].into_iter().map(|(c, t)| (c.into(), t.into())).collect();
        let (steps, any) = steps_of(&events, &trees);
        assert!(any);
        let shown: Vec<(u64, u32, &str)> =
            steps.iter().map(|step| (step.shown.seq, step.shown.number, step.commit.as_str())).collect();
        assert_eq!(shown, [(1, 1, "c1"), (7, 4, "c7")]);
        assert_eq!(steps[0].shown.text, "Fix the login page");
        assert!(steps[1].shown.text.ends_with('…') && steps[1].shown.text.chars().count() <= STEP_TEXT + 1);

        // One step: from its start to the next; the last one runs to now.
        assert_eq!(step_range(&steps, Some(1), Some(1), "now").unwrap(), ("c1".into(), "c7".into(), 1, 1));
        assert_eq!(step_range(&steps, Some(7), Some(7), "now").unwrap(), ("c7".into(), "now".into(), 7, 7));
        assert_eq!(step_range(&steps, None, Some(1), "now").unwrap(), ("c1".into(), "c7".into(), 1, 1));
        assert_eq!(step_range(&steps, Some(1), None, "now").unwrap(), ("c1".into(), "now".into(), 1, 7));
        assert_eq!(step_range(&steps, Some(4), None, "now").unwrap_err().to_string(), NOT_A_STEP);
        assert_eq!(step_range(&steps, Some(7), Some(1), "now").unwrap_err().to_string(), STEPS_BACKWARDS);

        // No message at all, or none recorded.
        assert!(!steps_of(&[], &trees).1);
        let (none, any) = steps_of(&events[..1], &HashMap::new());
        assert!(none.is_empty() && any);
    }

    fn thread(id: &str, project: &str) -> ThreadMeta {
        ThreadMeta {
            id: id.into(),
            title: id.into(),
            project_dir: project.into(),
            target: Target::new("claude", "opus"),
            account: None,
            permission: PermissionMode::default(),
            status: ThreadStatus::Idle,
            backend_sessions: BTreeMap::new(),
            archived: false,
            parent: None,
            profile: None,
            agent: None,
            read_only: false,
            isolation: Isolation::Auto,
            workspace: None,
            pinned: false,
            automation: None,
            unread: false,
            created_at: Utc::now(),
            updated_at: Utc::now(),
            carried_on: 0,
            waiting: None,
            title_auto: false,
            no_project: false,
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
        }
    }

    #[test]
    fn auto_means_a_copy_only_next_to_a_thread_working_in_the_same_folder() {
        let new = thread("new", "/work/app");
        let shares =
            |other: &ThreadMeta, working: bool| shares_folder(&new, [(&new, true), (other, working)]);

        let other = thread("other", "/work/app");
        assert!(shares(&other, true));
        assert!(!shares(&other, false), "an idle thread is in nobody's way");
        assert!(!shares(&thread("elsewhere", "/work/site"), true), "another project");
        assert!(!shares_folder(&new, [(&new, true)]), "a thread is not in its own way");

        let mut in_copy = other.clone();
        in_copy.workspace = Some(Workspace {
            path: "/home/copies/other".into(),
            root: "/home/copies/other".into(),
            branch: "octet/other".into(),
            base: "abc".into(),
            repo: "/work/app".into(),
        });
        assert!(!shares(&in_copy, true), "a thread in its own copy is not in the folder");

        let mut helper = other.clone();
        helper.parent = Some("someone".into());
        assert!(!shares(&helper, true), "sub-agents do not count; the thread that started them does");

        let mut archived = other.clone();
        archived.archived = true;
        assert!(!shares(&archived, true));
    }

    #[test]
    fn a_large_diff_is_cut_at_a_line() {
        assert_eq!(cap_patch("one\ntwo\n".into(), 100), ("one\ntwo\n".into(), false));
        assert_eq!(cap_patch("one\ntwo\n".into(), 8), ("one\ntwo\n".into(), false));
        assert_eq!(cap_patch("one\ntwo\nthree\n".into(), 10), ("one\ntwo\n".into(), true));
        assert_eq!(cap_patch("one\ntwo\n".into(), 4), ("one\n".into(), true));
        // One endless line is cut where it must be, never inside a character.
        assert_eq!(cap_patch("ääää".into(), 3), ("ä".into(), true));
        let (patch, cut) = cap_patch("x".repeat(PATCH_LIMIT + 10), PATCH_LIMIT);
        assert!(cut && patch.len() == PATCH_LIMIT);
    }

    #[tokio::test]
    async fn promote_worktree_moves_idle_folder_thread_and_refuses_invalid_states() {
        let scratch = std::env::temp_dir().join(format!("octet-promote-wt-{}", octet_core::new_id()));
        let repo = scratch.join("repo");
        let non_git = scratch.join("plain");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&non_git).unwrap();
        let run_git = |args: &[&str]| {
            let out = std::process::Command::new("git").arg("-C").arg(&repo).args(args).output().unwrap();
            assert!(out.status.success(), "git {:?} failed: {}", args, String::from_utf8_lossy(&out.stderr));
        };
        run_git(&["init", "--quiet"]);
        run_git(&["config", "user.email", "test@example.com"]);
        run_git(&["config", "user.name", "Test"]);
        std::fs::write(repo.join("README.md"), "hello\n").unwrap();
        run_git(&["add", "README.md"]);
        run_git(&["commit", "--quiet", "-m", "init"]);

        let paths = Paths::at(scratch.join("home"));
        paths.ensure().unwrap();
        let (inbox, mut rx) = mpsc::unbounded_channel();
        let mut engine = Engine::load(paths.clone(), inbox).unwrap();

        let make_snap = |id: &str, dir: &Path, status: ThreadStatus| -> ThreadSnapshot {
            let mut snap: ThreadSnapshot = serde_json::from_value(serde_json::json!({
                "meta": {
                    "id": id,
                    "title": id,
                    "project_dir": dir,
                    "target": { "provider": "claude", "model": "claude-fake" },
                    "permission": "full_auto",
                    "status": "idle",
                    "created_at": Utc::now(),
                    "updated_at": Utc::now(),
                }
            }))
            .unwrap();
            snap.meta.status = status;
            snap.meta.isolation = Isolation::Folder;
            snap.meta.backend_sessions.insert("claude".into(), "sess-old".into());
            snap
        };

        // 1. Idle folder-mode thread with existing history promotes into Isolation::Copy.
        engine.threads.insert("t-idle".into(), make_snap("t-idle", &repo, ThreadStatus::Idle));
        let events_file = paths.events_file("t-idle");
        std::fs::create_dir_all(events_file.parent().unwrap()).unwrap();
        std::fs::write(&events_file, "{\"seq\":1}\n").unwrap();

        let (ui_tx, mut ui_rx) = mpsc::unbounded_channel();
        engine.uis.insert(1, Ui { tx: ui_tx, subscriptions: HashSet::new(), background: false });
        let reply = Reply { conn: 1, id: 10, token: 0 };
        assert!(engine.promote_worktree(reply, "t-idle".into()).unwrap().is_none());
        let Some(Msg::Then(finish)) = rx.recv().await else {
            panic!("expected off-loop Msg::Then");
        };
        finish(&mut engine);

        let mut got_thread = None;
        while let Ok(raw) = ui_rx.try_recv() {
            if let Ok(EngineFrame::Response { id: 10, ok: Some(Response::Thread(snap)), .. }) =
                serde_json::from_str::<EngineFrame>(&raw)
            {
                got_thread = Some(snap);
            }
        }
        let promoted = got_thread.expect("expected Thread response from promote_worktree");
        assert_eq!(promoted.meta.isolation, Isolation::Copy);
        let ws = promoted.meta.workspace.as_ref().expect("workspace attached");
        assert!(ws.root.is_dir(), "worktree folder exists on disk");
        assert!(promoted.meta.backend_sessions.is_empty(), "backend_sessions cleared on worktree move");

        // 2. Refuses if already a worktree.
        let err = engine.promote_worktree(Reply { conn: 1, id: 11, token: 0 }, "t-idle".into()).unwrap_err();
        assert!(err.to_string().contains("already has its own copy"), "{err}");

        // 3. Refuses if busy.
        engine.threads.insert("t-busy".into(), make_snap("t-busy", &repo, ThreadStatus::Running));
        let err = engine.promote_worktree(Reply { conn: 1, id: 12, token: 0 }, "t-busy".into()).unwrap_err();
        assert!(err.to_string().contains(BUSY), "{err}");

        // 4. Refuses if project_dir is not a git repo.
        engine.threads.insert("t-plain".into(), make_snap("t-plain", &non_git, ThreadStatus::Idle));
        assert!(engine
            .promote_worktree(Reply { conn: 1, id: 13, token: 0 }, "t-plain".into())
            .unwrap()
            .is_none());
        let Some(Msg::Then(finish_plain)) = rx.recv().await else {
            panic!("expected off-loop Msg::Then for non-git");
        };
        finish_plain(&mut engine);
        let mut plain_err = None;
        while let Ok(raw) = ui_rx.try_recv() {
            if let Ok(EngineFrame::Response { id: 13, err: Some(msg), .. }) =
                serde_json::from_str::<EngineFrame>(&raw)
            {
                plain_err = Some(msg);
            }
        }
        let plain_err = plain_err.expect("expected error response for non-git folder");
        assert!(plain_err.contains("not a git repository"), "{plain_err}");

        // Clean up worktree before removing scratch dir.
        let _ = git::remove_worktree(&ws.repo, &ws.root, true);
        drop(engine);
        let _ = std::fs::remove_dir_all(&scratch);
    }
}
