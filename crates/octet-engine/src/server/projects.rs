//! Projects on this computer: fetching one (`ProjectClone`), and where one
//! came from (`ProjectOrigin`).
//!
//! A clone is answered at once with where it goes; git's progress and the
//! end of it come as notices to every window (`ProjectCloneSaid`,
//! `ProjectCloneDone`), as a sign-in's do, so that a window on another
//! device sees its own clone. git runs off the loop through
//! `octet_workspace::clone`, which never lets it wait for a password.
//!
//! git writes into a folder beside the one asked for, and that folder takes
//! its place only once the clone is whole: an engine that stops in the
//! middle leaves no clone that looks whole. A note under `~/.octet/clone`
//! names that folder until the clone is over, so that the next engine
//! removes what one that ended without tidying up left behind.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use chrono::Utc;
use octet_core::paths::{safe_file_name, Paths};
use octet_core::proto::{GithubRepository, Notification, Response};
use octet_workspace as git;

use super::{ready, Engine, Msg, Reply};

/// A clone (or an unpacking project copy) that is under way.
pub(super) struct Clone {
    pub(super) address: String,
    pub(super) path: PathBuf,
    /// Set to stop git.
    pub(super) stop: Arc<AtomicBool>,
    /// Set once git has gone and its folder is tidied away.
    pub(super) over: Arc<AtomicBool>,
    /// The note that names the folder git writes into.
    pub(super) note: PathBuf,
    /// Cloned as a GitHub account: the repository (when the address is on
    /// the account's GitHub) and the account's id, recorded once it is whole.
    pub(super) github: Option<(Option<GithubRepository>, String)>,
}

/// `owner/name` alone, with no account to say which GitHub it is on.
const NEEDS_ACCOUNT: &str =
    "Choose a GitHub account to clone owner/name with, or give the repository's whole address.";

/// The mark in the name of the folder a clone is made in.
const SCRATCH_MARK: &str = ".octet-clone-";
/// How long clones get to stop when the engine leaves.
const STOP_LIMIT: Duration = Duration::from_secs(10);

/// Make the scratch folder path beside `path` (`.{name}.octet-clone-{last 8}`)
/// and write the note at `<home>/clone/<note_id>` so the next engine removes it
/// if this one ends without tidying up.
pub(super) fn clone_scratch(
    paths: &Paths,
    path: &Path,
    name: &str,
    note_id: &str,
    scratch_id: &str,
) -> (PathBuf, PathBuf) {
    let short = &scratch_id[scratch_id.len().saturating_sub(8)..];
    let scratch = path.with_file_name(format!(".{name}{SCRATCH_MARK}{short}"));
    // Should the engine end without tidying up, the next one finds here
    // which folder was a clone's.
    let note = paths.root().join("clone").join(note_id);
    let noted = std::fs::create_dir_all(note.parent().unwrap_or(Path::new(".")))
        .and_then(|()| std::fs::write(&note, scratch.to_string_lossy().as_bytes()));
    if let Err(err) = noted {
        eprintln!("[{}] could not write down a clone: {err}", Utc::now());
    }
    (scratch, note)
}

impl Engine {
    /// The folder new projects go in.
    pub(super) fn projects_dir(&self) -> Option<PathBuf> {
        match &self.settings.projects_dir {
            Some(dir) => Some(dir.clone()),
            None => octet_core::paths::user_home().map(|home| home.join("projects")),
        }
    }

    pub(super) fn project_clone(
        &mut self,
        address: String,
        branch: Option<String>,
        into: Option<PathBuf>,
        account: Option<String>,
    ) -> Result<Response> {
        let address = address.trim().to_string();
        let run_as = match account.as_deref().map(str::trim).filter(|id| !id.is_empty()) {
            Some(id) => Some(self.run_as_id(id)?),
            None => None,
        };
        // `owner/name` alone is a repository on the account's GitHub.
        let address = match (git::github::short_repository(&address), &run_as) {
            (Some((owner, name)), Some(run_as)) => {
                format!("{}/{owner}/{name}.git", git::github::web_base(&run_as.host))
            }
            (Some(_), None) => bail!(NEEDS_ACCOUNT),
            (None, _) => address,
        };
        // Refused before anything is made or started.
        git::check_address(&address)?;
        let branch = branch.map(|branch| branch.trim().to_string()).filter(|branch| !branch.is_empty());
        if let Some(branch) = &branch {
            git::check_branch(branch)?;
        }
        let path = match into {
            Some(into) if into.is_absolute() => into,
            Some(into) => bail!("{} is not the whole path of a folder.", into.display()),
            None => {
                let name = git::project_name(&address)
                    .ok_or_else(|| anyhow!("`{address}` names no project. Give the address of one."))?;
                let projects = self
                    .projects_dir()
                    .ok_or_else(|| anyhow!("Octet could not find the home folder on this computer."))?;
                projects.join(safe_file_name(&name))
            }
        };
        let Some(name) = path.file_name().map(|name| name.to_string_lossy().into_owned()) else {
            bail!("{} cannot be a project's folder.", path.display());
        };
        // The same clone asked for again while it is under way.
        if let Some((id, running)) =
            self.clones.iter().find(|(_, clone)| ready::folder_key(&clone.path) == ready::folder_key(&path))
        {
            if running.address == address {
                return Ok(Response::ProjectClone { id: id.clone(), path: running.path.clone() });
            }
            bail!("Another project is being cloned into {} right now.", path.display());
        }

        let id = octet_core::new_id();
        let (scratch, note) = clone_scratch(&self.paths, &path, &name, &id, &id);
        let stop = Arc::new(AtomicBool::new(false));
        let over = Arc::new(AtomicBool::new(false));
        let inbox = self.inbox.clone();
        let work = {
            let (id, address, path, stop, over) =
                (id.clone(), address.clone(), path.clone(), stop.clone(), over.clone());
            let run_as = run_as.clone();
            move || {
                let said = |text: &str| {
                    let (id, text) = (id.clone(), text.to_string());
                    let _ = inbox.send(Msg::Then(Box::new(move |engine| engine.clone_said(&id, text))));
                };
                // The token is asked for here, off the loop, and only for an
                // address on the account's GitHub.
                let cloned = match run_as.as_ref().map(|run_as| run_as.for_address(&address)).transpose() {
                    Err(err) => Err(err),
                    Ok(account) => {
                        let account = account.flatten();
                        let job = git::Cloning {
                            address: &address,
                            branch: branch.as_deref(),
                            into: &path,
                            scratch: &scratch,
                            account: account.as_ref(),
                        };
                        git::clone(&job, &stop, said)
                    }
                };
                over.store(true, Ordering::SeqCst);
                cloned
            }
        };
        self.off_loop(work, {
            let id = id.clone();
            move |engine, cloned| engine.clone_ended(&id, cloned)
        });
        // What the new project is recorded with once it is whole.
        let github = run_as.map(|run_as| {
            let repository = git::github::parse_remote(&address)
                .filter(|_| git::github::is_on(&address, &run_as.host))
                .map(|pointed| pointed.repository());
            (repository, run_as.id)
        });
        self.clones.insert(id.clone(), Clone { address, path: path.clone(), stop, over, note, github });
        Ok(Response::ProjectClone { id, path })
    }

    pub(super) fn clone_said(&mut self, id: &str, text: String) {
        let Some(clone) = self.clones.get(id) else { return };
        if clone.stop.load(Ordering::SeqCst) {
            return;
        }
        self.broadcast(&Notification::ProjectCloneSaid { id: id.to_string(), text });
    }

    pub(super) fn clone_ended(&mut self, id: &str, cloned: Result<git::Cloned>) {
        let Some(clone) = self.clones.remove(id) else { return };
        let _ = std::fs::remove_file(&clone.note);
        let (path, error) = match cloned {
            Ok(_) => (Some(clone.path), None),
            Err(err) => (None, Some(format!("{err:#}"))),
        };
        // A project cloned as an account is recorded with it (before the
        // end is told, so that a window that looks then finds it).
        if let (Some(path), Some((repository, account))) = (&path, clone.github) {
            let recorded =
                self.project_github_set(super::project_pages::NOBODY, path, repository, Some(account));
            if let Err(err) = recorded {
                eprintln!("[{}] could not record the GitHub account of a clone: {err:#}", Utc::now());
            }
        }
        self.broadcast(&Notification::ProjectCloneDone { id: id.to_string(), path, error });
    }

    /// Stop a clone: git is stopped, and what it made is removed. The end
    /// is told as for any clone (`ProjectCloneDone`, with why). A project
    /// copy still arriving in pieces is dropped without a notice.
    pub(super) fn project_clone_cancel(&mut self, id: &str) -> Response {
        if let Some(clone) = self.clones.get(id) {
            clone.stop.store(true, Ordering::SeqCst);
        } else {
            self.project_take_cancel(id);
        }
        Response::Ok
    }

    /// The engine is leaving: every clone is stopped, and what it made is
    /// removed before the engine goes.
    pub(super) async fn clones_stop(&mut self) {
        for clone in self.clones.values() {
            clone.stop.store(true, Ordering::SeqCst);
        }
        let deadline = Instant::now() + STOP_LIMIT;
        while Instant::now() < deadline
            && self.clones.values().any(|clone| !clone.over.load(Ordering::SeqCst))
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        for (id, clone) in self.clones.drain() {
            // Over: its folder is gone. (One that is not is found by the
            // next engine, by its note.)
            if clone.over.load(Ordering::SeqCst) {
                let _ = std::fs::remove_file(&clone.note);
            }
            eprintln!("[{}] the clone {id} was stopped because Octet stopped", Utc::now());
        }
    }

    /// What an engine that ended in the middle of a clone left behind: the
    /// folder git was writing into (never anything else).
    pub(super) fn clones_sweep(&self) {
        let Ok(left) = std::fs::read_dir(self.paths.root().join("clone")) else { return };
        for entry in left.flatten() {
            let note = entry.path();
            if let Ok(folder) = std::fs::read_to_string(&note) {
                let folder = PathBuf::from(folder.trim());
                let a_clones =
                    folder.file_name().is_some_and(|name| name.to_string_lossy().contains(SCRATCH_MARK));
                if a_clones && folder.is_absolute() {
                    let _ = std::fs::remove_dir_all(&folder);
                }
            }
            let _ = std::fs::remove_file(&note);
        }
    }

    /// Where the project in `cwd` came from, looked up off the loop.
    pub(super) fn project_origin(&mut self, reply: Reply, cwd: PathBuf) -> Result<Option<Response>> {
        if !cwd.is_absolute() {
            bail!("{} is not the whole path of a folder.", cwd.display());
        }
        self.later(
            reply,
            move || {
                if !cwd.is_dir() {
                    bail!("The folder {} is not there.", cwd.display());
                }
                let mut origin = git::origin(&cwd);
                // The set-up command a new copy would start with.
                if let Some(root) = &origin.root {
                    if let Some(head) = git::head(root) {
                        origin.setup = ready::read_setup(root, &head).ok().flatten();
                    }
                }
                Ok(origin)
            },
            |_, origin| origin.map(Response::ProjectOrigin),
        );
        Ok(None)
    }

    /// Move an idle thread (without its own git worktree copy) to another
    /// existing project folder (`Request::ThreadMoveProject`).
    pub(super) fn thread_move_project(&mut self, thread: &str, project_dir: PathBuf) -> Result<Response> {
        if self.deleting(thread) {
            bail!(super::delete::BEING_DELETED);
        }
        let new_dir = super::existing_dir(&project_dir)?;
        let new_key = super::project_pages::key(&new_dir);
        if self.project_is_own(&new_key) {
            bail!("That folder is one of Octet's own, not a project.");
        }
        self.refuse_while_removing(&new_dir)?;

        let meta = self.thread(thread)?.meta.clone();
        if meta.archived {
            bail!("This thread is archived. Unarchive it before moving it to another project.");
        }
        if !self.at_rest(&meta) {
            bail!("Wait for this thread to finish before moving it to another project.");
        }
        if meta.parent.is_some() {
            bail!("A sub-agent thread cannot be moved to another project.");
        }
        if meta.side_of.is_some() {
            bail!("A side question thread cannot be moved to another project.");
        }
        if meta.workspace.is_some() {
            bail!(
                "This thread has its own git copy of its project. Merge or remove its changes first, or start a new thread in the other project."
            );
        }
        if !meta.no_project && super::project_pages::key(&meta.project_dir) == new_key {
            return Ok(Response::Thread(self.thread(thread)?.clone()));
        }

        // Stop any idle runner so the next turn starts cleanly in the new folder.
        self.stop_idle_runner(thread);

        if let Some(snapshot) = self.threads.get_mut(thread) {
            snapshot.meta.project_dir = new_dir;
            snapshot.meta.no_project = false;
            snapshot.meta.backend_sessions.clear();
            snapshot.meta.updated_at = Utc::now();
        }
        self.saved(thread);
        self.refresh_projects_list();
        Ok(Response::Thread(self.thread(thread)?.clone()))
    }

    /// Re-point a project whose folder moved on disk from `from` to `to`
    /// (`Request::ProjectRelocate`).
    pub(super) fn project_relocate(
        &mut self,
        reply: Reply,
        from: PathBuf,
        to: PathBuf,
    ) -> Result<Option<Response>> {
        if !from.is_absolute() {
            bail!("{} is not the whole path of a folder.", from.display());
        }
        let new_dir = super::existing_dir(&to)?;
        let from_key = super::project_pages::key(&from);
        let to_key = super::project_pages::key(&new_dir);
        if from_key == to_key {
            bail!("Choose a different folder to point this project to.");
        }
        if self.project_is_own(&to_key) {
            bail!("That folder is one of Octet's own, not a project.");
        }
        self.refuse_while_removing(&from)?;
        self.refuse_while_removing(&new_dir)?;
        self.refuse_while_merging(&from)?;
        self.refuse_while_merging(&new_dir)?;

        let matching_ids: Vec<String> = self
            .threads
            .values()
            .filter(|t| !t.meta.no_project && super::project_pages::key(&t.meta.project_dir) == from_key)
            .map(|t| t.meta.id.clone())
            .collect();

        for id in &matching_ids {
            if self.deleting(id) {
                bail!(super::delete::BEING_DELETED);
            }
            let meta = &self.threads[id].meta;
            if !self.at_rest(meta) {
                bail!("Wait for all threads in this project to finish before pointing it to a moved folder.");
            }
        }

        let has_settings_refs =
            self.settings.trusted_mcp_projects.iter().any(|p| super::project_pages::key(p) == from_key)
                || self.settings.trusted_setup.keys().any(|p| super::project_pages::key(p) == from_key)
                || self.settings.project_extra_dirs.keys().any(|p| super::project_pages::key(p) == from_key);
        let has_other_refs = has_settings_refs
            || self.has_project_record(&from_key)
            || self.has_servers_for_project(&from_key)
            || self.has_automations_for_project(&from_key);

        if matching_ids.is_empty() && !has_other_refs {
            bail!("No project was found at that folder.");
        }

        let mut worktrees: Vec<PathBuf> = Vec::new();
        for id in &matching_ids {
            if let Some(wt) = self.threads.get(id).and_then(|t| t.meta.workspace.as_ref()) {
                worktrees.push(wt.path.clone());
            }
            self.stop_idle_runner(id);
            if let Some(snapshot) = self.threads.get_mut(id) {
                snapshot.meta.project_dir = new_dir.clone();
                if let Some(ws) = snapshot.meta.workspace.as_mut() {
                    if super::project_pages::key(&ws.repo) == from_key {
                        ws.repo = new_dir.clone();
                    }
                }
                snapshot.meta.updated_at = Utc::now();
            }
            self.saved(id);
        }

        // Migrate per-project settings keys from `from` -> `new_dir`.
        let mut settings_changed = false;
        if self.settings.trusted_mcp_projects.iter().any(|p| super::project_pages::key(p) == from_key) {
            self.settings.trusted_mcp_projects.retain(|p| super::project_pages::key(p) != from_key);
            self.settings.trusted_mcp_projects.insert(new_dir.clone());
            settings_changed = true;
        }

        let setup_keys: Vec<PathBuf> = self
            .settings
            .trusted_setup
            .keys()
            .filter(|p| super::project_pages::key(p) == from_key)
            .cloned()
            .collect();
        if !setup_keys.is_empty() {
            let mut moved_setup = None;
            for k in setup_keys {
                if let Some(cmd) = self.settings.trusted_setup.remove(&k) {
                    moved_setup = Some(cmd);
                }
            }
            if let Some(cmd) = moved_setup {
                let to_already =
                    self.settings.trusted_setup.keys().any(|p| super::project_pages::key(p) == to_key);
                if !to_already {
                    self.settings.trusted_setup.insert(new_dir.clone(), cmd);
                }
            }
            settings_changed = true;
        }

        let extra_keys: Vec<PathBuf> = self
            .settings
            .project_extra_dirs
            .keys()
            .filter(|p| super::project_pages::key(p) == from_key)
            .cloned()
            .collect();
        if !extra_keys.is_empty() {
            let mut moved_dirs = Vec::new();
            for k in extra_keys {
                if let Some(dirs) = self.settings.project_extra_dirs.remove(&k) {
                    moved_dirs.extend(dirs);
                }
            }
            if !moved_dirs.is_empty() {
                let existing_to_key = self
                    .settings
                    .project_extra_dirs
                    .keys()
                    .find(|p| super::project_pages::key(p) == to_key)
                    .cloned();
                let target = match existing_to_key {
                    Some(existing) => self.settings.project_extra_dirs.entry(existing).or_default(),
                    None => self.settings.project_extra_dirs.entry(new_dir.clone()).or_default(),
                };
                for d in moved_dirs {
                    let d_key = super::project_pages::key(&d);
                    if d_key != to_key && !target.iter().any(|e| super::project_pages::key(e) == d_key) {
                        target.push(d);
                    }
                }
            }
            settings_changed = true;
        }

        if settings_changed {
            if let Err(err) = self.store.set_setting("settings", &self.settings) {
                eprintln!("[{}] could not save relocated settings: {err:#}", Utc::now());
            }
            self.broadcast(&Notification::Settings(self.settings.clone()));
        }

        // Migrate project record, servers, and automations.
        self.project_record_relocated(&from_key, &new_dir);
        self.servers_project_relocated(&from, &from_key, &new_dir);
        self.automations_project_relocated(&from_key, &new_dir);
        self.refresh_projects_list();

        let moved = matching_ids.len();
        if worktrees.is_empty() {
            return Ok(Some(Response::ProjectRelocated { moved }));
        }

        // Best-effort git worktree repair off the loop before answering.
        let repo = new_dir;
        self.later(
            reply,
            move || {
                for wt in worktrees {
                    if let Err(err) = git::repair_worktree(&repo, &wt) {
                        eprintln!(
                            "[{}] could not repair git worktree {} for {}: {err:#}",
                            Utc::now(),
                            wt.display(),
                            repo.display()
                        );
                    }
                }
                Ok(moved)
            },
            |_, result| result.map(|moved| Response::ProjectRelocated { moved }),
        );
        Ok(None)
    }
}
