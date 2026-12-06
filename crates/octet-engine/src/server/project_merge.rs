//! A project's threads merged together (`Request::ProjectWork`,
//! `ThreadUpdate`, `ThreadUpdateUndo`, `ProjectMergeAll`, `ProjectPush`,
//! `Notification::ProjectWork`; capability `project_merge`).
//!
//! The project's branch is the branch the project folder is on; a folder on
//! no branch (detached) refuses every merge and push. Each thread with a
//! copy of its own (archived ones too, never a sub-agent) is compared with
//! that branch: what it has to merge, what it is behind, and whether
//! merging it now would clash (`git merge-tree --write-tree`, which touches
//! no folder). Everything here runs git off the engine's loop, and only
//! through `octet_workspace`; the git of the looks never asks anything
//! (`together::NO_PROMPT`).
//!
//! A window that asked for a project's work is told again
//! (`Notification::ProjectWork`) after a commit, an update, a merge, a
//! Merge all, a push, or the end of a turn of one of its threads.
//!
//! A debug build reads the file `fake-old-git` in Octet's home: while it is
//! there, the engine behaves as with a git older than 2.38 (no clashes are
//! known beforehand), for the tests.

use octet_core::model::Workspace;
use octet_core::proto::{
    MergeCheck, MergeSkipped, MergeStopped, MergedAll, ProjectWork, ThreadWork, PROJECT_CHECK_SAID,
};
use octet_workspace::{self as git, together};

use super::project_pages::{key, top_level};
use super::workspace::{BUSY, NOT_GIT, PUT_AWAY};
use super::*;

pub(super) const DETACHED: &str =
    "The project folder is not on a branch. Put it on one (for example main) and try again.";
pub(super) const MERGING: &str = "This project is being merged already.";
/// Why a thread may not start working now (see [`Engine::merge_gate`]).
pub(super) const MERGING_NOW: &str = "This project is being merged. Send it again in a moment.";
const NO_REMOTE: &str = "This project has no repository to push to yet.";
const UPDATE_NO_COPY: &str =
    "This thread works in the project folder itself, so there is nothing to bring in.";
const COMMIT_FIRST: &str = "Commit this thread's changes first, then bring in the project's.";
const NOTHING_OPEN: &str = "Nothing is being combined in this thread's copy.";
const UNDONE: &str = "Undone: the copy is as it was before.";

/// Why Merge all passed a thread over (each follows the thread's name).
const SKIP_WORKING: &str = "is still working";
const SKIP_COMBINING: &str = "is in the middle of combining";
const SKIP_NOTHING: &str = "has nothing to merge";
const SKIP_NOT_OURS: &str = "is not a thread of this project with a copy of its own";

/// How many files a sentence names before it says how many more there are.
const NAMED: usize = 5;

/// What the engine keeps for this, in memory only.
#[derive(Default)]
pub(super) struct ProjectMerge {
    /// The projects each connection asked for (as it named the folder, and
    /// as compared): only they are told.
    asked: HashMap<u64, Vec<(PathBuf, String)>>,
    /// The latest look taken at each project (as compared), counted: the
    /// looks run side by side and may end in any order, and only the
    /// latest is told, so that an older one never comes after it.
    looks: HashMap<String, u64>,
    /// The projects a Merge all (or a single thread's merge) runs for, as
    /// compared: none of their threads may start working meanwhile.
    merging: HashSet<String>,
    /// The threads whose copy a short git action (a commit, an update, …)
    /// is changing: they may not start working meanwhile.
    threads: HashSet<String>,
    /// Messages for threads that were already working when they came, held
    /// until their project's merge is over (with the project, as compared).
    held: Vec<(String, Reply, Request)>,
}

/// A thread of a project that has a copy of its own, as taken on the loop.
#[derive(Clone)]
struct CopyOf {
    thread: String,
    title: String,
    workspace: Workspace,
    working: bool,
    updated: DateTime<Utc>,
}

/// Files in a sentence: the first few, then how many more.
pub(super) fn listed(files: &[String]) -> String {
    let shown = files.iter().take(NAMED).cloned().collect::<Vec<_>>().join(", ");
    match files.len().saturating_sub(NAMED) {
        0 => shown,
        more => format!("{shown} (and {more} more)"),
    }
}

fn commits(count: u32) -> String {
    if count == 1 {
        "1 commit".to_string()
    } else {
        format!("{count} commits")
    }
}

/// The branch the project folder `dir` is on, or why there is none.
fn project_branch(dir: &Path) -> Result<String> {
    if !dir.is_dir() || together::top(dir).is_none() {
        bail!(NOT_GIT);
    }
    together::branch_of(dir).ok_or_else(|| anyhow!(DETACHED))
}

/// The files that would clash if `copy`'s branch were merged into `into`
/// now: empty when none would or nothing is to merge; `None` when this
/// computer's git cannot say.
fn clashes_with(
    repo: &Path,
    into: &str,
    branch: &str,
    ahead: u32,
    behind: u32,
    old_git: bool,
) -> Option<Vec<String>> {
    if old_git {
        return None;
    }
    // Nothing to merge, or a merge that only moves the branch forward.
    if ahead == 0 || behind == 0 {
        return Some(Vec::new());
    }
    together::clashes(repo, into, branch)
}

/// The project in `dir` and its threads `copies`, as they are now.
fn project_work(dir: &Path, copies: &[CopyOf], old_git: bool) -> ProjectWork {
    if !dir.is_dir() || together::top(dir).is_none() {
        return ProjectWork::default();
    }
    let branch = together::branch_of(dir);
    // On no branch the threads are compared with what the folder has.
    let base = branch.clone().unwrap_or_else(|| "HEAD".to_string());
    let (to_push, remote) = together::upstream(dir, &base);
    let threads = copies
        .iter()
        .map(|copy| {
            let workspace = &copy.workspace;
            let put_away = !workspace.root.is_dir();
            let (ahead, behind) =
                together::ahead_behind(&workspace.repo, &base, &workspace.branch).unwrap_or((0, 0));
            // Nothing left to merge, and something was: the branch moved
            // on from the commit its copy started from.
            let merged = ahead == 0
                && together::ahead_behind(&workspace.repo, &workspace.base, &workspace.branch)
                    .is_ok_and(|(own, _)| own > 0);
            ThreadWork {
                thread: copy.thread.clone(),
                branch: workspace.branch.clone(),
                ahead,
                behind,
                uncommitted: !put_away && together::has_changes(&workspace.root).unwrap_or(false),
                clashes: clashes_with(&workspace.repo, &base, &workspace.branch, ahead, behind, old_git),
                combining: if put_away { None } else { together::combining(&workspace.root).ok().flatten() },
                working: copy.working,
                put_away,
                merged,
            }
        })
        .collect();
    ProjectWork {
        branch,
        uncommitted: together::tracked_changes(dir).unwrap_or(0),
        to_push,
        remote,
        to_pull: None,
        threads,
    }
}

/// Fetch the remote the project folder's branch follows, for its work (as
/// `run_as`, when the project has an account): whether it went through;
/// `None` when there was nothing to fetch (a branch that follows none).
fn fetch_for_work(dir: &Path, run_as: Option<&super::github::RunAs>) -> Option<bool> {
    let branch = together::branch_of(dir)?;
    let remote = together::follows(dir, &branch)?;
    let Ok(account) = super::github::token_for(run_as, dir, Some(&remote)) else { return Some(false) };
    Some(git::github::fetch(dir, &remote, account.as_ref(), FETCH_LIMIT).is_ok())
}

/// How long the fetch for a project's work may take.
const FETCH_LIMIT: Duration = Duration::from_secs(10);

/// One step of a Merge all, as planned on the loop.
enum Step {
    Thread(CopyOf),
    NotOurs(String),
}

/// Merge `steps` into the project in `dir` one after the other (see
/// `Request::ProjectMergeAll`); then the check command, when everything
/// that was to merge did.
fn merge_all(
    dir: &Path,
    steps: Vec<Step>,
    chosen: bool,
    check: Option<String>,
    old_git: bool,
) -> Result<MergedAll> {
    let branch = project_branch(dir)?;
    if together::tracked_changes(dir)? > 0 {
        bail!(git::PROJECT_UNCOMMITTED);
    }
    let mut all = MergedAll::default();
    for step in steps {
        let copy = match step {
            _ if all.stopped.is_some() => {
                all.left.push(match step {
                    Step::Thread(copy) => copy.thread,
                    Step::NotOurs(thread) => thread,
                });
                continue;
            }
            Step::NotOurs(thread) => {
                all.skipped.push(MergeSkipped { thread, why: SKIP_NOT_OURS.into() });
                continue;
            }
            Step::Thread(copy) => copy,
        };
        let skip = |all: &mut MergedAll, why: &str| {
            all.skipped.push(MergeSkipped { thread: copy.thread.clone(), why: why.into() })
        };
        let workspace = &copy.workspace;
        let put_away = !workspace.root.is_dir();
        let uncommitted = !put_away && together::has_changes(&workspace.root).unwrap_or(false);
        let (ahead, _) =
            together::ahead_behind(&workspace.repo, &branch, &workspace.branch).unwrap_or((0, 0));
        if ahead == 0 && !uncommitted {
            // Left out without a word when the threads were not chosen.
            if chosen {
                skip(&mut all, SKIP_NOTHING);
            }
            continue;
        }
        if copy.working {
            skip(&mut all, SKIP_WORKING);
            continue;
        }
        if !put_away && together::combining_kind(&workspace.root).is_some() {
            skip(&mut all, SKIP_COMBINING);
            continue;
        }
        let stop = |all: &mut MergedAll, files: Vec<String>, why: String| {
            all.stopped = Some(MergeStopped { thread: copy.thread.clone(), files, why })
        };
        if uncommitted {
            if let Err(err) = git::commit_all(&workspace.root, &format!("Changes from \"{}\"", copy.title)) {
                stop(&mut all, Vec::new(), format!("{err:#}"));
                continue;
            }
        }
        if let Some(files) = clashes_with(&workspace.repo, &branch, &workspace.branch, 1, 1, old_git) {
            if !files.is_empty() {
                let why = format!(
                    "These files were changed both in this thread and in {branch}: {}. Bring the project's work \
                     into the thread first (Update), then merge.",
                    listed(&files)
                );
                stop(&mut all, files, why);
                continue;
            }
        }
        match git::merge_into(dir, &workspace.branch) {
            Ok(()) => all.merged.push(copy.thread.clone()),
            Err(err) => stop(&mut all, Vec::new(), format!("{err:#}")),
        }
    }
    if let (false, None, Some(check)) = (all.merged.is_empty(), &all.stopped, check) {
        let (ok, said) = ready::run_check(dir, &check, ready::setup_limit(), PROJECT_CHECK_SAID);
        all.check = Some(MergeCheck { ok, said });
    }
    Ok(all)
}

impl Engine {
    /// The engine behaves as with a git that cannot say what would clash
    /// (see the module's notes).
    pub(super) fn old_git(&self) -> bool {
        cfg!(debug_assertions) && self.paths.root().join("fake-old-git").exists()
    }

    /// The threads of the project `key` that have a copy of its own, newest
    /// activity first.
    fn project_copies(&self, key: &str) -> Vec<CopyOf> {
        let mut copies: Vec<CopyOf> = self
            .threads
            .values()
            .filter(|thread| {
                top_level(&thread.meta, &self.threads) && self::key(&thread.meta.project_dir) == key
            })
            .filter_map(|thread| {
                Some(CopyOf {
                    thread: thread.meta.id.clone(),
                    title: thread.meta.title.clone(),
                    workspace: thread.meta.workspace.clone()?,
                    working: self.family_busy(&thread.meta.id) || self.working(&thread.meta),
                    updated: thread.meta.updated_at,
                })
            })
            .collect();
        copies.sort_by(|a, b| b.updated.cmp(&a.updated).then_with(|| a.thread.cmp(&b.thread)));
        copies
    }

    /// The work of looking at the project in `dir` now, to be done off the
    /// loop. What its branch has to pull is counted from what was last
    /// fetched, unless that fetch failed.
    fn project_work_job(&self, dir: &Path) -> impl FnOnce() -> Result<ProjectWork> + Send + 'static {
        let copies = self.project_copies(&key(dir));
        let old_git = self.old_git();
        let pull_known = !self.fetch_failed(&key(dir));
        let dir = dir.to_path_buf();
        move || {
            let mut work = project_work(&dir, &copies, old_git);
            if pull_known {
                work.to_pull = work.branch.as_deref().and_then(|branch| together::to_pull(&dir, branch));
            }
            Ok(work)
        }
    }

    /// `Request::ProjectWork`: when the last fetch of the project is older
    /// than five minutes, its remote is fetched first (as its GitHub account,
    /// never asking, ten seconds), so that what it has to pull is known.
    pub(super) fn project_work(&mut self, reply: Reply, dir: PathBuf) -> Result<Option<Response>> {
        let (_, wanted) = self.project_dir_asked(&dir)?;
        let asked = self.merge.asked.entry(reply.conn).or_default();
        if !asked.iter().any(|(_, key)| *key == wanted) {
            asked.push((dir.clone(), wanted.clone()));
        }
        let (due, _) = self.fetch_due(&wanted);
        let run_as = due.then(|| self.run_as(&dir)).flatten();
        let job = self.project_work_job(&dir);
        self.later(
            reply,
            move || {
                let fetched = due.then(|| fetch_for_work(&dir, run_as.as_ref()));
                let mut work = job()?;
                match fetched {
                    Some(Some(false)) => work.to_pull = None,
                    Some(Some(true)) => {
                        work.to_pull =
                            work.branch.as_deref().and_then(|branch| together::to_pull(&dir, branch))
                    }
                    Some(None) | None => {}
                }
                Ok((work, fetched))
            },
            move |engine, done| {
                let (work, fetched) = done?;
                if let Some(ok) = fetched {
                    engine.fetched(&wanted, ok);
                }
                Ok(Response::ProjectWork(work))
            },
        );
        Ok(None)
    }

    /// Something of the project in `project_dir` changed through the
    /// engine: the windows that asked for it are told again.
    pub(super) fn project_work_changed(&mut self, project_dir: &Path) {
        let uis = &self.uis;
        self.merge.asked.retain(|conn, _| uis.contains_key(conn));
        let wanted = key(project_dir);
        let told: Vec<(u64, PathBuf)> = self
            .merge
            .asked
            .iter()
            .flat_map(|(conn, dirs)| {
                dirs.iter().filter(|(_, key)| *key == wanted).map(|(dir, _)| (*conn, dir.clone()))
            })
            .collect();
        if told.is_empty() {
            return;
        }
        let look = self.next_look(&wanted);
        self.off_loop(self.project_work_job(project_dir), move |engine, work| {
            let Ok(work) = work else { return };
            if engine.merge.looks.get(&wanted) != Some(&look) {
                return;
            }
            for (conn, dir) in told {
                if let Some(ui) = engine.uis.get(&conn) {
                    push(&ui.tx, &EngineFrame::Notify(Notification::ProjectWork { dir, work: work.clone() }));
                }
            }
        });
    }

    /// A new look at the project `wanted` (as compared): its number.
    fn next_look(&mut self, wanted: &str) -> u64 {
        let look = self.merge.looks.entry(wanted.to_string()).or_default();
        *look += 1;
        *look
    }

    /// As [`Self::project_work_changed`], for the project `thread` works for.
    pub(super) fn project_work_changed_for(&mut self, thread: &str) {
        let Some(snapshot) = self.threads.get(thread) else { return };
        let owner = self.owner(&snapshot.meta);
        if owner.no_project || self.merge.asked.is_empty() {
            return;
        }
        let dir = owner.project_dir.clone();
        self.project_work_changed(&dir);
    }

    /// A Merge all runs for the project `project_dir`: nothing else is merged
    /// into it, brought from it or pushed meanwhile.
    pub(super) fn refuse_while_merging(&self, project_dir: &Path) -> Result<()> {
        if self.merge.merging.contains(&key(project_dir)) {
            bail!(MERGING);
        }
        Ok(())
    }

    /// Whether the thread `thread` works for a project being merged, or in a
    /// copy a git action is changing: the project (as compared) in the first
    /// case, `Some(None)` in the second; `None` when neither: it may start.
    fn merge_holds(&self, thread: &str) -> Option<Option<String>> {
        let snapshot = self.threads.get(thread)?;
        let owner = self.owner(&snapshot.meta);
        if !owner.no_project {
            let project = key(&owner.project_dir);
            if self.merge.merging.contains(&project) {
                return Some(Some(project));
            }
        }
        self.merge.threads.contains(&owner.id).then_some(None)
    }

    /// A message for `thread` while its project is being merged (or its
    /// copy changed by a git action): nothing may start working then. A
    /// message for a thread that works already waits until the merge is
    /// over and goes on then (true: it is held); a steer goes into the turn
    /// that runs. Any other is refused.
    pub(super) fn merge_gate(&mut self, reply: Reply, thread: &str, request: &Request) -> Result<bool> {
        let Some(project) = self.merge_holds(thread) else { return Ok(false) };
        let working = self.threads.get(thread).is_some_and(|snapshot| self.working(&snapshot.meta));
        match (working, project) {
            (true, _) if matches!(request, Request::Steer { .. }) => Ok(false),
            (true, Some(project)) => {
                self.merge.held.push((project, reply, request.clone()));
                Ok(true)
            }
            _ => bail!(MERGING_NOW),
        }
    }

    /// Nothing may start working in `thread` now (its held queue let go,
    /// a sub-agent started).
    pub(super) fn refuse_start_while_merging(&self, thread: &str) -> Result<()> {
        if self.merge_holds(thread).is_some() {
            bail!(MERGING_NOW);
        }
        Ok(())
    }

    /// No new thread starts working for the project `project_dir` while it
    /// is being merged (an automation's run).
    pub(super) fn refuse_run_while_merging(&self, project_dir: &Path) -> Result<()> {
        if !project_dir.as_os_str().is_empty() && self.merge.merging.contains(&key(project_dir)) {
            bail!(MERGING_NOW);
        }
        Ok(())
    }

    /// Nothing is merged into the project folder of `project_dir` while a
    /// thread (or a sub-agent of one) works in that folder itself: it would
    /// go on writing there, and what it queued could start, mid-merge.
    /// Threads working in copies of their own do not count.
    pub(super) fn refuse_while_folder_works(&self, project_dir: &Path) -> Result<()> {
        let wanted = key(project_dir);
        let working = self.threads.values().find(|thread| {
            let meta = &thread.meta;
            top_level(meta, &self.threads)
                && meta.workspace.is_none()
                && key(&meta.project_dir) == wanted
                && (self.family_busy(&meta.id) || self.working(meta))
        });
        if let Some(thread) = working {
            bail!(
                "A thread is working in the project folder itself: \"{}\". Wait until it has finished, or stop \
                 it, then merge.",
                thread.meta.title
            );
        }
        Ok(())
    }

    /// A merge of the project `project` begins: its threads may not start.
    pub(super) fn merge_begins(&mut self, project: &str) {
        self.merge.merging.insert(project.to_string());
    }

    /// The merge of the project `project` is over: the messages held for its
    /// threads go on, in order, once its answer has gone.
    pub(super) fn merge_over(&mut self, project: &str) {
        self.merge.merging.remove(project);
        let (held, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.merge.held)
            .into_iter()
            .partition(|(waits_for, ..)| waits_for == project);
        self.merge.held = kept;
        if held.is_empty() {
            return;
        }
        self.off_loop(
            || Ok(()),
            move |engine, _| {
                for (_, reply, request) in held {
                    engine.dispatch(reply, request);
                }
            },
        );
    }

    /// A short git action begins in `thread`'s copy (or is over): the
    /// thread may not start working meanwhile.
    pub(super) fn copy_busy(&mut self, thread: &str, busy: bool) {
        if busy {
            self.merge.threads.insert(thread.to_string());
        } else {
            self.merge.threads.remove(thread);
        }
    }

    /// The commit a thread's copy is compared with from now on.
    pub(super) fn new_base(&mut self, thread: &str, base: String) {
        let Ok(snapshot) = self.thread_mut(thread) else { return };
        let Some(workspace) = &mut snapshot.meta.workspace else { return };
        if workspace.base == base {
            return;
        }
        workspace.base = base;
        self.saved(thread);
    }

    /// `Request::ThreadUpdate`.
    pub(super) fn thread_update(
        &mut self,
        reply: Reply,
        thread: &str,
        leave_open: bool,
    ) -> Result<Option<Response>> {
        let owner = self.owner(&self.thread(thread)?.meta).clone();
        if self.family_busy(&owner.id) {
            bail!(BUSY);
        }
        let Some(workspace) = owner.workspace.clone() else { bail!(UPDATE_NO_COPY) };
        self.refuse_while_merging(&owner.project_dir)?;
        let project_dir = owner.project_dir.clone();
        let dir = project_dir.clone();
        self.copy_busy(&owner.id, true);
        self.later(
            reply,
            move || {
                if !workspace.root.is_dir() {
                    bail!(PUT_AWAY);
                }
                let branch = project_branch(&dir)?;
                if together::has_changes(&workspace.root)? {
                    bail!(COMMIT_FIRST);
                }
                let brought = together::bring_in(&workspace.root, &branch, leave_open)?;
                let tip = together::commit_of(&workspace.root, &branch);
                Ok((branch, brought, tip))
            },
            move |engine, done| {
                engine.copy_busy(&owner.id, false);
                let (branch, brought, tip) = done?;
                engine.project_work_changed(&project_dir);
                match brought {
                    together::Brought::Commits(count) => {
                        // The copy's own work is what it has beyond the
                        // project's branch now.
                        if let Some(tip) = tip {
                            engine.new_base(&owner.id, tip);
                        }
                        Ok(Response::Done { text: format!("Brought in {} from {branch}.", commits(count)) })
                    }
                    together::Brought::Already => {
                        Ok(Response::Done { text: format!("Already has everything from {branch}.") })
                    }
                    together::Brought::Clash(files) if leave_open => Ok(Response::Clash { files }),
                    together::Brought::Clash(files) => Err(anyhow!(
                        "These files were changed both here and in {branch}: {}. Nothing was changed.",
                        listed(&files)
                    )),
                }
            },
        );
        Ok(None)
    }

    /// `Request::ThreadUpdateUndo`.
    pub(super) fn thread_update_undo(&mut self, reply: Reply, thread: &str) -> Result<Option<Response>> {
        let owner = self.owner(&self.thread(thread)?.meta).clone();
        if self.family_busy(&owner.id) {
            bail!(BUSY);
        }
        let Some(workspace) = owner.workspace.clone() else { bail!(NOTHING_OPEN) };
        let project_dir = owner.project_dir.clone();
        let id = owner.id.clone();
        self.copy_busy(&id, true);
        self.later(
            reply,
            move || {
                if !workspace.root.is_dir() {
                    bail!(PUT_AWAY);
                }
                if !together::undo_combining(&workspace.root)? {
                    bail!(NOTHING_OPEN);
                }
                Ok(())
            },
            move |engine, done| {
                engine.copy_busy(&id, false);
                done?;
                engine.project_work_changed(&project_dir);
                Ok(Response::Done { text: UNDONE.to_string() })
            },
        );
        Ok(None)
    }

    /// `Request::ProjectMergeAll`.
    pub(super) fn project_merge_all(
        &mut self,
        reply: Reply,
        dir: PathBuf,
        threads: Option<Vec<String>>,
    ) -> Result<Option<Response>> {
        let (_, wanted) = self.project_dir_asked(&dir)?;
        self.refuse_while_merging(&dir)?;
        self.refuse_while_folder_works(&dir)?;
        let copies = self.project_copies(&wanted);
        let chosen = threads.is_some();
        let steps: Vec<Step> = match threads {
            Some(asked) => {
                let mut seen = HashSet::new();
                asked
                    .into_iter()
                    .filter(|thread| seen.insert(thread.clone()))
                    .map(|thread| match copies.iter().find(|copy| copy.thread == thread) {
                        Some(copy) => Step::Thread(copy.clone()),
                        None => Step::NotOurs(thread),
                    })
                    .collect()
            }
            // The one last active longest ago first.
            None => copies.into_iter().rev().map(Step::Thread).collect(),
        };
        let check = self.projects.check_of(&wanted);
        let old_git = self.old_git();
        self.merge_begins(&wanted);
        let project_dir = dir.clone();
        self.later(
            reply,
            move || merge_all(&dir, steps, chosen, check, old_git),
            move |engine, done| {
                engine.merge_over(&wanted);
                engine.project_work_changed(&project_dir);
                done.map(Response::MergedAll)
            },
        );
        Ok(None)
    }

    /// `Request::ProjectPush`.
    pub(super) fn project_push(&mut self, reply: Reply, dir: PathBuf) -> Result<Option<Response>> {
        self.project_dir_asked(&dir)?;
        self.refuse_while_merging(&dir)?;
        let project_dir = dir.clone();
        let run_as = self.run_as(&dir);
        self.later(
            reply,
            move || {
                let branch = project_branch(&dir)?;
                let (_, remote) = together::upstream(&dir, &branch);
                if remote.is_none() {
                    bail!(NO_REMOTE);
                }
                let sent = together::to_send(&dir, &branch, "origin");
                let account = super::github::token_for(run_as.as_ref(), &dir, Some("origin"))?;
                let branch = git::push_as(&dir, account.as_ref())?;
                Ok(match sent {
                    0 => format!("Pushed {branch}: no new commits."),
                    sent => format!("Pushed {branch}: {}.", commits(sent)),
                })
            },
            move |engine, done| {
                let text = done?;
                engine.project_work_changed(&project_dir);
                Ok(Response::Done { text })
            },
        );
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_named_up_to_five_then_counted() {
        let files = |count: usize| (1..=count).map(|n| format!("f{n}.rs")).collect::<Vec<_>>();
        assert_eq!(listed(&files(2)), "f1.rs, f2.rs");
        assert_eq!(listed(&files(5)), "f1.rs, f2.rs, f3.rs, f4.rs, f5.rs");
        assert_eq!(listed(&files(8)), "f1.rs, f2.rs, f3.rs, f4.rs, f5.rs (and 3 more)");
        assert_eq!(commits(1), "1 commit");
        assert_eq!(commits(7), "7 commits");
    }

    #[test]
    fn a_folder_outside_git_has_no_branch_and_no_threads() {
        let dir = std::env::temp_dir().join(format!("octet-project-merge-plain-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ceiling = dir.parent().unwrap().to_path_buf();
        // Only meaningful when no repository is above the temporary folder.
        if git::repo_root(&ceiling).is_none() {
            assert_eq!(project_work(&dir, &[], false), ProjectWork::default());
            assert_eq!(project_branch(&dir).unwrap_err().to_string(), NOT_GIT);
        }
        assert_eq!(project_work(&dir.join("gone"), &[], false), ProjectWork::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
