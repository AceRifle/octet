//! The projects the engine keeps (`Request::ProjectList`, `ProjectSet`,
//! `ProjectRemove`, `Notification::Projects`; capability `project_pages`).
//!
//! A project is a folder on this computer, named by its full path as the
//! threads name theirs. The projects are every folder a thread works for
//! (not a sub-agent's, not a thread without a project's own folder) and
//! every folder recorded by `ProjectSet`; Octet's own folders (`worktrees/`,
//! `chats/`) never are. Folders are compared as the engine compares them
//! elsewhere (`ready::folder_key`): by their parts, so a separator at the
//! end does not count, and on Windows without regard to case or to `/`
//! and `\`. Nothing on disk is looked at to compare.
//!
//! The record of each (the person's name for it, its pin, its check
//! command, its repository on GitHub and the GitHub account it runs as; see
//! `github`) is the setting `projects` in the database. A project's
//! repository is shown as recorded, else as its remotes name it, read in
//! the same look as whether its folder is there. Whether a folder is there is looked at when
//! the list is asked, off the loop, each folder given two seconds: one
//! that does not answer (a network drive) is taken to be there.
//!
//! Removing a project deletes its threads with `ThreadDelete`'s own
//! machinery (`delete.rs`), each with its own copy when that is its alone,
//! and then forgets the record. The project's folder and its files are
//! never touched, unless the removal asks for them too (`files`, capability
//! `project_files`): then, once every thread is gone, the folder is deleted
//! for good, off the loop, before the record is forgotten. Only a real
//! folder (not a link) directly inside this computer's projects folder is
//! ever deleted ([`may_delete`]); anything else is refused before anything
//! is touched, and so is a folder that holds another project or a clone
//! under way. A folder that could not be deleted whole leaves the project
//! listed (`Notification::ProjectFilesKept`). That the project goes is
//! written down (`removing`, and `files`, in its record) before any thread
//! is asked to go: an engine that stops at any point leaves it to the next
//! start, which finishes it (the threads that are left are deleted once the
//! workers that were running have found the new engine; a record whose
//! threads are all gone is forgotten at once, or once its folder is
//! deleted when that was asked).

use octet_core::proto::{GithubRepository, ProjectInfo};
use octet_workspace::github as hub;

use super::*;

/// Where the records are kept.
const SETTING: &str = "projects";
/// How long the look at one folder may take before it is taken to be there.
const LOOK_LIMIT: Duration = Duration::from_secs(2);
/// For the deletions a removal asks for: no window waits for their answers.
pub(super) const NOBODY: Reply = Reply { conn: 0, id: 0, token: 0 };

pub(super) const BEING_REMOVED: &str = "This project is being removed.";
const NOT_FULL_PATH: &str = "That is not a folder's full path.";
const OCTETS_OWN: &str = "That folder is one of Octet's own, not a project.";
const NOT_REMOVED: &str =
    "Octet could not remove every thread of the project. Details are in the logs folder.";
const CLONE_UNDER_WAY: &str =
    "A project is being cloned or copied into this folder right now. Nothing was removed.";

/// What the engine keeps of a project.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Record {
    dir: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pinned: bool,
    /// The command run after a Merge all (`project_merge`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    check: Option<String>,
    /// Its removal was asked for and is not over yet.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    removing: bool,
    /// That removal also deletes its folder and files.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    files: bool,
    /// Its repository on GitHub, as named (`github`); this computer's own,
    /// never shared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    repository: Option<GithubRepository>,
    /// The GitHub account git and `gh` act on it as (`github`); this
    /// computer's own, never shared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    github_account: Option<String>,
}

impl Record {
    fn new(dir: PathBuf) -> Self {
        Record {
            dir,
            name: None,
            pinned: false,
            check: None,
            removing: false,
            files: false,
            repository: None,
            github_account: None,
        }
    }
}

/// A removal under way.
struct Removal {
    key: String,
    /// The folder, as written down.
    dir: PathBuf,
    /// The threads asked to go (their sub-agents go with them).
    threads: Vec<String>,
    replies: Vec<Reply>,
    /// Its threads were asked to go. One an earlier engine left is started
    /// once the workers that were running then have found this engine.
    started: bool,
    /// The folder and its files go too, once the threads have.
    files: bool,
    /// The folder is being deleted (off the loop).
    deleting: bool,
}

#[derive(Default)]
pub(super) struct Projects {
    records: Vec<Record>,
    removals: Vec<Removal>,
    /// The windows that asked for the projects: only they are told.
    asked: HashSet<u64>,
    /// Octet's own folders, as compared: never projects.
    own: Vec<String>,
}

/// A project as found before the look at the disk: its folder, the
/// person's name for it, its pin, its check command, its repository and
/// account as recorded.
#[derive(Clone, Debug, Default)]
struct Entry {
    dir: PathBuf,
    name: Option<String>,
    pinned: bool,
    check: Option<String>,
    repository: Option<GithubRepository>,
    github_account: Option<String>,
    /// Its folder may be deleted with it, as far as its path goes
    /// ([`may_delete`]).
    deletable: bool,
}

/// What the look at one folder found: whether it is there, its remotes,
/// and whether it is a real folder (not a link).
type Looked = (bool, Vec<hub::Remote>, bool);

/// The look at one folder: whether it is there, (when it is) the remotes
/// of the repository it is in, and whether it is a real folder.
fn look_at(dir: &Path) -> Looked {
    let there = is_folder(dir);
    let real = there && matches!(kind_of(dir), Ok(Kind::Folder));
    (there, if there { hub::remotes(dir) } else { Vec::new() }, real)
}

/// Whether a project's folder may be deleted with it, by its path alone: it
/// is directly inside this computer's projects folder (`projects`, as
/// compared), never that folder itself, nothing deeper, nothing elsewhere,
/// and never a path with a `..` in it or when the projects folder is not
/// known. (That it is a real folder, not a link, is looked at on the disk.)
fn may_delete(dir: &Path, projects: Option<&Path>) -> bool {
    let Some(projects) = projects else { return false };
    if !dir.is_absolute() || dir.components().any(|part| matches!(part, std::path::Component::ParentDir)) {
        return false;
    }
    match (dir.parent(), dir.file_name()) {
        (Some(parent), Some(_)) => key(parent) == key(projects),
        _ => false,
    }
}

/// Why a project's folder may not be deleted where it is ([`may_delete`]),
/// as part of a sentence; `None` when it may.
fn outside_why(dir: &Path, projects: Option<&Path>) -> Option<String> {
    if may_delete(dir, projects) {
        return None;
    }
    Some(match projects {
        Some(projects) => {
            format!("it is not in this computer's projects folder ({})", projects.display())
        }
        None => "it is not in this computer's projects folder".to_string(),
    })
}

/// What is at a folder's path, looked at without following a link.
#[derive(Debug, PartialEq)]
enum Kind {
    Gone,
    Folder,
    /// A symbolic link, or on Windows a junction.
    Link,
    /// A file, or anything else that is not a folder.
    Other,
}

fn kind_of(dir: &Path) -> std::io::Result<Kind> {
    match std::fs::symlink_metadata(dir) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Kind::Gone),
        Err(err) => Err(err),
        Ok(meta) if meta.file_type().is_symlink() => Ok(Kind::Link),
        Ok(meta) if meta.is_dir() => Ok(Kind::Folder),
        Ok(_) => Ok(Kind::Other),
    }
}

/// What the system said, as part of a sentence: without its number.
fn reason(err: &std::io::Error) -> String {
    let said = err.to_string();
    let said = match said.find(" (os error") {
        Some(at) => &said[..at],
        None => said.as_str(),
    };
    said.trim().trim_end_matches('.').to_string()
}

/// Delete a removed project's folder for good (off the loop). A folder
/// already gone counts as deleted; a link is never followed or deleted
/// through. `Err`: why it is not gone, as part of a sentence.
fn delete_folder(dir: &Path) -> std::result::Result<(), String> {
    match kind_of(dir) {
        Ok(Kind::Gone) => return Ok(()),
        Ok(Kind::Folder) => {}
        Ok(Kind::Link) => {
            return Err("it is a link to another folder, and Octet never deletes through a link".into())
        }
        Ok(Kind::Other) => return Err("it is not a folder".into()),
        Err(err) => return Err(reason(&err)),
    }
    octet_workspace::remove_folder(dir).map_err(|err| reason(&err))
}

/// A project as it is shown, from what was recorded and what the look found.
fn info(entry: Entry, (exists, remotes, real): Looked) -> ProjectInfo {
    let (repository, remote, over_ssh) = match &entry.repository {
        Some(recorded) => match hub::remote_for(&remotes, recorded) {
            Some((pointed, remote)) => (Some(recorded.clone()), Some(remote), pointed.over_ssh()),
            None => (Some(recorded.clone()), None, false),
        },
        None => match hub::resolve(&remotes) {
            Some((pointed, remote)) => (Some(pointed.repository()), Some(remote), pointed.over_ssh()),
            None => (None, None, false),
        },
    };
    ProjectInfo {
        dir: entry.dir,
        name: entry.name,
        pinned: entry.pinned,
        exists,
        check: entry.check,
        repository,
        remote,
        over_ssh,
        github_account: entry.github_account,
        files_removable: entry.deletable && exists && real,
    }
}

/// A folder as it is compared.
pub(super) fn key(dir: &Path) -> String {
    ready::folder_key(&plain_path(dir.to_path_buf()))
}

/// Whether the folder of `key` is `own` or inside it.
fn within(key: &str, own: &str) -> bool {
    key == own || key.strip_prefix(own).is_some_and(|rest| rest.starts_with('/'))
}

/// A project's thread: one that is not a sub-agent (or whose parent is
/// gone) and has a project.
pub(super) fn top_level(meta: &ThreadMeta, threads: &BTreeMap<String, ThreadSnapshot>) -> bool {
    !meta.no_project && meta.parent.as_ref().is_none_or(|parent| !threads.contains_key(parent))
}

/// A check command the person gave, as it is kept: trimmed, empty is none.
fn tidy_check(check: &str) -> Result<Option<String>> {
    let check = check.trim();
    if check.chars().count() > octet_core::proto::PROJECT_CHECK_MAX {
        bail!(
            "A project's check command can be at most {} characters.",
            octet_core::proto::PROJECT_CHECK_MAX
        );
    }
    Ok((!check.is_empty()).then(|| check.to_string()))
}

/// A name the person gave, as it is kept: trimmed, empty is none.
fn tidy_name(name: &str) -> Result<Option<String>> {
    let name = name.trim();
    if name.chars().count() > octet_core::proto::PROJECT_NAME_MAX {
        bail!("A project's name can be at most {} characters.", octet_core::proto::PROJECT_NAME_MAX);
    }
    Ok((!name.is_empty()).then(|| name.to_string()))
}

/// The name a project is shown with.
fn shown(dir: &Path, name: Option<&String>) -> String {
    match name {
        Some(name) => name.clone(),
        None => {
            dir.file_name().map_or_else(|| dir.display().to_string(), |name| name.to_string_lossy().into())
        }
    }
}

/// Look whether each folder is there, each given `limit` (all at once);
/// one that does not answer in time is taken to be there. Then the order
/// they are shown in: pinned first, then by the name shown.
fn look(
    found: Vec<Entry>,
    probe: impl Fn(&Path) -> Looked + Send + Sync + 'static,
    limit: Duration,
) -> Vec<ProjectInfo> {
    let probe = Arc::new(probe);
    let (tx, rx) = std::sync::mpsc::channel();
    for (index, entry) in found.iter().enumerate() {
        let (tx, dir, probe) = (tx.clone(), entry.dir.clone(), probe.clone());
        // A look that hangs is left to end by itself.
        let _ = std::thread::Builder::new().name("octet-project-look".into()).spawn(move || {
            let _ = tx.send((index, probe(&dir)));
        });
    }
    drop(tx);
    let mut there: Vec<Looked> = vec![(true, Vec::new(), false); found.len()];
    let deadline = Instant::now() + limit;
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok((index, is)) => there[index] = is,
            // Every look has answered, or the time is up.
            Err(_) => break,
        }
    }
    let mut projects: Vec<ProjectInfo> =
        found.into_iter().zip(there).map(|(entry, looked)| info(entry, looked)).collect();
    projects.sort_by_cached_key(|project| {
        (!project.pinned, shown(&project.dir, project.name.as_ref()).to_lowercase(), key(&project.dir))
    });
    projects
}

fn is_folder(dir: &Path) -> bool {
    std::fs::metadata(dir).is_ok_and(|meta| meta.is_dir())
}

impl Projects {
    /// The records, and what an earlier engine left: a removal whose
    /// threads are all gone is over (its record is forgotten now); one
    /// whose threads are not is finished by this engine.
    pub(super) fn load(store: &Store, paths: &Paths, threads: &BTreeMap<String, ThreadSnapshot>) -> Projects {
        let mut own = Vec::new();
        for dir in [paths.worktrees_dir(), paths.chats_dir()] {
            own.push(key(&dir));
            if let Ok(found) = std::fs::canonicalize(&dir) {
                own.push(key(&found));
            }
        }
        let mut projects =
            Projects { records: store.setting(SETTING).unwrap_or_default(), own, ..Default::default() };
        let before = projects.records.len();
        let mut removals = Vec::new();
        projects.records.retain(|record| {
            if !record.removing {
                return true;
            }
            let wanted = key(&record.dir);
            let left = threads
                .values()
                .any(|thread| top_level(&thread.meta, threads) && key(&thread.meta.project_dir) == wanted);
            // One that deletes its folder too is not over until that is.
            if left || record.files {
                removals.push(Removal {
                    key: wanted,
                    dir: record.dir.clone(),
                    threads: Vec::new(),
                    replies: Vec::new(),
                    started: false,
                    files: record.files,
                    deleting: false,
                });
            }
            left || record.files
        });
        projects.removals = removals;
        if projects.records.len() != before {
            if let Err(err) = store.set_setting(SETTING, &projects.records) {
                eprintln!("could not forget a removed project: {err:#}");
            }
        }
        projects
    }

    fn is_own(&self, key: &str) -> bool {
        self.own.iter().any(|own| within(key, own))
    }

    fn removing(&self, key: &str) -> bool {
        self.removals.iter().any(|removal| removal.key == key)
    }

    fn record(&self, key: &str) -> Option<usize> {
        self.records.iter().position(|record| self::key(&record.dir) == key)
    }

    /// The check command of the project whose folder is `key`, if it has one.
    pub(super) fn check_of(&self, key: &str) -> Option<String> {
        self.record(key).and_then(|index| self.records[index].check.clone())
    }

    /// The GitHub account (its id) the project whose folder is `key` runs as.
    pub(super) fn github_account_of(&self, key: &str) -> Option<String> {
        self.record(key).and_then(|index| self.records[index].github_account.clone())
    }

    /// The repository recorded for the project whose folder is `key`.
    pub(super) fn repository_of(&self, key: &str) -> Option<GithubRepository> {
        self.record(key).and_then(|index| self.records[index].repository.clone())
    }

    #[cfg(test)]
    pub(super) fn set_github_for_test(
        &mut self,
        dir: &Path,
        repository: Option<GithubRepository>,
        github_account: Option<String>,
    ) {
        let project_key = self::key(dir);
        if let Some(index) = self.record(&project_key) {
            self.records[index].repository = repository;
            self.records[index].github_account = github_account;
        } else {
            let mut rec = Record::new(dir.to_path_buf());
            rec.repository = repository;
            rec.github_account = github_account;
            self.records.push(rec);
        }
    }
}

impl Engine {
    /// The projects as they are now, without the look at the disk: each
    /// folder once, as its threads name it (else as recorded).
    fn project_entries(&self) -> Vec<Entry> {
        let projects = self.projects_dir();
        // Each with its folder as compared, and whether a thread named it.
        let mut found: Vec<(String, bool, Entry)> = self
            .projects
            .records
            .iter()
            .map(|record| {
                let entry = Entry {
                    dir: record.dir.clone(),
                    name: record.name.clone(),
                    pinned: record.pinned,
                    check: record.check.clone(),
                    repository: record.repository.clone(),
                    github_account: record.github_account.clone(),
                    deletable: false,
                };
                (key(&record.dir), false, entry)
            })
            .collect();
        for thread in self.threads.values() {
            if !top_level(&thread.meta, &self.threads) {
                continue;
            }
            let wanted = key(&thread.meta.project_dir);
            if self.projects.is_own(&wanted) {
                continue;
            }
            match found.iter_mut().find(|found| found.0 == wanted) {
                // The threads' own way of writing it (they all write it as
                // found on disk when they began).
                Some(found) if !found.1 => {
                    found.2.dir = thread.meta.project_dir.clone();
                    found.1 = true;
                }
                Some(_) => {}
                None => found.push((
                    wanted,
                    true,
                    Entry { dir: thread.meta.project_dir.clone(), ..Entry::default() },
                )),
            }
        }
        found
            .into_iter()
            .map(|(_, _, entry)| Entry { deletable: may_delete(&entry.dir, projects.as_deref()), ..entry })
            .collect()
    }

    /// The list, with each folder looked at off the loop; then `then`.
    fn projects_now(&self, then: impl FnOnce(&mut Engine, Result<Vec<ProjectInfo>>) + Send + 'static) {
        let found = self.project_entries();
        self.off_loop(move || Ok(look(found, look_at, LOOK_LIMIT)), then);
    }

    /// Tell the windows that asked for the projects.
    fn tell_projects(&mut self, projects: &[ProjectInfo]) {
        let uis = &self.uis;
        self.projects.asked.retain(|conn| uis.contains_key(conn));
        let frame = EngineFrame::Notify(Notification::Projects(projects.to_vec()));
        for conn in &self.projects.asked {
            if let Some(ui) = self.uis.get(conn) {
                push(&ui.tx, &frame);
            }
        }
    }

    /// A folder a window named for a project: its full path, tidied.
    pub(super) fn project_dir_asked(&self, dir: &Path) -> Result<(PathBuf, String)> {
        if !dir.is_absolute() {
            bail!(NOT_FULL_PATH);
        }
        let dir: PathBuf = plain_path(dir.to_path_buf()).components().collect();
        let key = key(&dir);
        if self.projects.is_own(&key) {
            bail!(OCTETS_OWN);
        }
        Ok((dir, key))
    }

    /// The threads a removal asks to go: the project's own threads,
    /// archived ones too (their sub-agents go with them).
    fn removal_threads(&self, key: &str) -> Vec<String> {
        self.threads
            .values()
            .filter(|thread| {
                top_level(&thread.meta, &self.threads) && self::key(&thread.meta.project_dir) == key
            })
            .map(|thread| thread.meta.id.clone())
            .collect()
    }

    fn keep_project_records(&self) -> Result<()> {
        self.store.set_setting(SETTING, &self.projects.records)
    }

    /// No new thread for a project that is being removed.
    pub(super) fn refuse_while_removing(&self, dir: &Path) -> Result<()> {
        if !dir.as_os_str().is_empty() && self.projects.removing(&key(dir)) {
            bail!(BEING_REMOVED);
        }
        Ok(())
    }

    pub(super) fn project_is_own(&self, project_key: &str) -> bool {
        self.projects.is_own(project_key)
    }

    pub(super) fn has_project_record(&self, project_key: &str) -> bool {
        self.projects.record(project_key).is_some()
    }

    /// A project's folder moved on disk: migrate its recorded metadata
    /// (name, pin, check command, GitHub repository & account) to `to`.
    pub(super) fn project_record_relocated(&mut self, from_key: &str, to: &Path) {
        let to_key = key(to);
        let Some(from_idx) = self.projects.record(from_key) else { return };
        if let Some(to_idx) = self.projects.record(&to_key) {
            let old = self.projects.records.remove(from_idx);
            let target_idx = if from_idx < to_idx { to_idx - 1 } else { to_idx };
            let target = &mut self.projects.records[target_idx];
            if target.name.is_none() {
                target.name = old.name;
            }
            if !target.pinned {
                target.pinned = old.pinned;
            }
            if target.check.is_none() {
                target.check = old.check;
            }
            if target.repository.is_none() {
                target.repository = old.repository;
            }
            if target.github_account.is_none() {
                target.github_account = old.github_account;
            }
        } else {
            self.projects.records[from_idx].dir = to.to_path_buf();
        }
        self.fetch_forgotten(from_key);
        if let Err(err) = self.keep_project_records() {
            eprintln!("[{}] could not save relocated project record: {err:#}", Utc::now());
        }
    }

    /// Re-scan and broadcast the updated project list to windows that asked for it.
    pub(super) fn refresh_projects_list(&self) {
        self.projects_now(|engine, listed| {
            if let Ok(listed) = listed {
                engine.tell_projects(&listed);
            }
        });
    }

    /// As [`Self::refuse_while_removing`], for a window's request.
    pub(super) fn refuse_new_thread_while_removing(&self, request: &Request) -> Result<()> {
        match request {
            Request::ThreadCreate { project_dir, .. } | Request::ThreadAdopt { project_dir, .. } => {
                self.refuse_while_removing(project_dir)
            }
            _ => Ok(()),
        }
    }

    /// `Request::ProjectList`.
    pub(super) fn project_list(&mut self, reply: Reply) -> Result<Option<Response>> {
        self.projects.asked.insert(reply.conn);
        self.projects_now(move |engine, listed| engine.answer(reply, listed.map(Response::Projects)));
        Ok(None)
    }

    /// `Request::ProjectSet`.
    pub(super) fn project_set(
        &mut self,
        reply: Reply,
        dir: PathBuf,
        name: Option<String>,
        pinned: Option<bool>,
        check: Option<String>,
    ) -> Result<Option<Response>> {
        self.projects.asked.insert(reply.conn);
        let (dir, key) = self.project_dir_asked(&dir)?;
        if self.projects.removing(&key) {
            bail!(BEING_REMOVED);
        }
        let name = name.as_deref().map(tidy_name).transpose()?;
        let check = check.as_deref().map(tidy_check).transpose()?;
        let before = self.projects.records.clone();
        let index = match self.projects.record(&key) {
            Some(index) => index,
            None => {
                // Written as its threads write it, when it has any.
                let dir = self
                    .threads
                    .values()
                    .find(|thread| {
                        top_level(&thread.meta, &self.threads) && self::key(&thread.meta.project_dir) == key
                    })
                    .map_or(dir, |thread| thread.meta.project_dir.clone());
                self.projects.records.push(Record::new(dir));
                self.projects.records.len() - 1
            }
        };
        let record = &mut self.projects.records[index];
        if let Some(name) = name {
            record.name = name;
        }
        if let Some(pinned) = pinned {
            record.pinned = pinned;
        }
        if let Some(check) = check {
            record.check = check;
        }
        let changed = self.projects.records != before;
        if changed {
            if let Err(err) = self.keep_project_records() {
                self.projects.records = before;
                bail!("Octet could not keep that: {err:#}");
            }
        }
        self.projects_now(move |engine, listed| {
            if let (true, Ok(listed)) = (changed, &listed) {
                engine.tell_projects(listed);
            }
            engine.answer(reply, listed.map(Response::Projects));
        });
        Ok(None)
    }

    /// Record a project's repository and account (`github`), recording its
    /// folder if it was not; then the new list, as the answer to `reply`
    /// (none for [`NOBODY`]), and the windows that asked for the projects
    /// are told. `Err`: it could not be kept, and nothing changed.
    pub(super) fn project_github_set(
        &mut self,
        reply: Reply,
        dir: &Path,
        repository: Option<GithubRepository>,
        account: Option<String>,
    ) -> Result<()> {
        let (dir, key) = self.project_dir_asked(dir)?;
        if self.projects.removing(&key) {
            bail!(BEING_REMOVED);
        }
        let before = self.projects.records.clone();
        let index = match self.projects.record(&key) {
            Some(index) => index,
            None => {
                let dir = self
                    .threads
                    .values()
                    .find(|thread| {
                        top_level(&thread.meta, &self.threads) && self::key(&thread.meta.project_dir) == key
                    })
                    .map_or(dir, |thread| thread.meta.project_dir.clone());
                self.projects.records.push(Record::new(dir));
                self.projects.records.len() - 1
            }
        };
        let record = &mut self.projects.records[index];
        record.repository = repository;
        record.github_account = account;
        // Fetched afresh, as the account it now has.
        self.fetch_forgotten(&key);
        let changed = self.projects.records != before;
        if changed {
            if let Err(err) = self.keep_project_records() {
                self.projects.records = before;
                bail!("Octet could not keep that: {err:#}");
            }
        }
        let answered = reply.conn != NOBODY.conn || reply.id != NOBODY.id;
        if answered {
            self.projects.asked.insert(reply.conn);
        }
        self.projects_now(move |engine, listed| {
            if let (true, Ok(listed)) = (changed, &listed) {
                engine.tell_projects(listed);
            }
            if answered {
                engine.answer(reply, listed.map(Response::Projects));
            }
        });
        Ok(())
    }

    /// A GitHub account is gone: the projects that named it name none.
    pub(super) fn github_account_forgotten(&mut self, id: &str) {
        let before = self.projects.records.clone();
        for record in &mut self.projects.records {
            if record.github_account.as_deref() == Some(id) {
                record.github_account = None;
            }
        }
        if self.projects.records == before {
            return;
        }
        if let Err(err) = self.keep_project_records() {
            eprintln!("[{}] could not forget a GitHub account in the projects: {err:#}", Utc::now());
        }
        self.projects_now(|engine, listed| {
            if let Ok(listed) = listed {
                engine.tell_projects(&listed);
            }
        });
    }

    /// `Request::ProjectRemove`: written down, then its threads are asked
    /// to go as `ThreadDelete` does; answered once they have (and, with
    /// `files`, once its folder is deleted too). With `files`, a folder that
    /// may not be deleted is refused first, its look at the disk off the
    /// loop, before anything is touched.
    pub(super) fn project_remove(
        &mut self,
        reply: Reply,
        dir: PathBuf,
        files: bool,
    ) -> Result<Option<Response>> {
        self.projects.asked.insert(reply.conn);
        let (dir, key) = self.project_dir_asked(&dir)?;
        if self.projects.removing(&key) {
            bail!(BEING_REMOVED);
        }
        if !files {
            return self.project_remove_now(reply, dir, key, false);
        }
        self.project_files_refusal(&dir, &key)?;
        let looked = dir.clone();
        self.off_loop(
            move || Ok(kind_of(&looked)),
            move |engine, kind| {
                // Asked again: things may have changed meanwhile.
                let go = kind
                    .and_then(|kind| kind.map_err(|err| anyhow!("{}", reason(&err))))
                    .and_then(|kind| match kind {
                        Kind::Link => bail!(
                            "{} is a link to another folder, and Octet never deletes through a link. Nothing \
                             was removed.",
                            dir.display()
                        ),
                        Kind::Other => bail!("{} is not a folder. Nothing was removed.", dir.display()),
                        Kind::Gone | Kind::Folder => Ok(()),
                    })
                    .and_then(|()| {
                        if engine.projects.removing(&key) {
                            bail!(BEING_REMOVED);
                        }
                        engine.project_files_refusal(&dir, &key)
                    })
                    .and_then(|()| engine.project_remove_now(reply, dir, key, true));
                match go {
                    Ok(Some(answer)) => engine.answer(reply, Ok(answer)),
                    Ok(None) => {}
                    Err(err) => engine.answer(reply, Err(err)),
                }
            },
        );
        Ok(None)
    }

    /// Why a project's folder may not be deleted with it, as far as can be
    /// told without the disk: not directly inside the projects folder,
    /// holding another project, or a clone or copy going into it.
    fn project_files_refusal(&self, dir: &Path, key: &str) -> Result<()> {
        let projects = self.projects_dir();
        if !may_delete(dir, projects.as_deref()) {
            match projects {
                Some(projects) => bail!(
                    "Octet only deletes a project's files when its folder is in this computer's projects folder \
                     ({}). Nothing was removed.",
                    projects.display()
                ),
                None => bail!(
                    "Octet only deletes a project's files when its folder is in this computer's projects folder. \
                     Nothing was removed."
                ),
            }
        }
        let inside = self
            .projects
            .records
            .iter()
            .map(|record| &record.dir)
            .chain(
                self.threads
                    .values()
                    .filter(|thread| top_level(&thread.meta, &self.threads))
                    .map(|thread| &thread.meta.project_dir),
            )
            .find(|other| {
                let other = self::key(other);
                other != key && within(&other, key)
            });
        if let Some(other) = inside {
            bail!(
                "The project in {} is inside this folder. Remove that project first. Nothing was removed.",
                other.display()
            );
        }
        if self.clones.values().any(|clone| within(&self::key(&clone.path), key)) {
            bail!(CLONE_UNDER_WAY);
        }
        Ok(())
    }

    /// The removal itself, once it may go.
    fn project_remove_now(
        &mut self,
        reply: Reply,
        dir: PathBuf,
        key: String,
        files: bool,
    ) -> Result<Option<Response>> {
        let threads = self.removal_threads(&key);
        let record = self.projects.record(&key);
        if threads.is_empty() && !files {
            // Its servers go with it, and their keys.
            self.servers_project_removed(&key);
            // Nothing to delete: the record (if any) is simply forgotten.
            let Some(index) = record else {
                self.projects_now(move |engine, listed| engine.answer(reply, listed.map(Response::Projects)));
                return Ok(None);
            };
            let forgotten = self.projects.records.remove(index);
            if let Err(err) = self.keep_project_records() {
                self.projects.records.insert(index, forgotten);
                bail!("Octet could not remove the project: {err:#}");
            }
            eprintln!("[{}] the project {} was removed (it had no threads)", Utc::now(), dir.display());
            self.project_removed_tell(vec![reply]);
            return Ok(None);
        }
        // Written down before anything goes.
        let before = self.projects.records.clone();
        let index = match record {
            Some(index) => index,
            None => {
                let dir = threads
                    .first()
                    .and_then(|thread| self.threads.get(thread))
                    .map_or(dir, |thread| thread.meta.project_dir.clone());
                self.projects.records.push(Record::new(dir));
                self.projects.records.len() - 1
            }
        };
        let written = &mut self.projects.records[index];
        written.removing = true;
        written.files = files;
        let dir = written.dir.clone();
        if let Err(err) = self.keep_project_records() {
            self.projects.records = before;
            bail!("Octet could not remove the project: {err:#}");
        }
        let threads = self.project_removal_start(&key);
        self.projects.removals.push(Removal {
            key,
            dir,
            threads,
            replies: vec![reply],
            started: true,
            files,
            deleting: false,
        });
        self.project_removals_go_on();
        Ok(None)
    }

    /// Ask every thread of the project to go, as `ThreadDelete` with
    /// `worktree` does; the threads asked.
    fn project_removal_start(&mut self, key: &str) -> Vec<String> {
        let threads = self.removal_threads(key);
        for thread in &threads {
            if let Err(err) = self.thread_delete(NOBODY, thread, true) {
                eprintln!("[{}] could not delete thread {thread} with its project: {err:#}", Utc::now());
            }
        }
        threads
    }

    /// Go on with the removals: start those an earlier engine left (once
    /// the workers that were running have found this one), and finish those
    /// whose threads have all gone. Called whenever the deletions go on.
    pub(super) fn project_removals_go_on(&mut self) {
        if self.projects.removals.is_empty() {
            return;
        }
        if self.reconciled && self.projects.removals.iter().any(|removal| !removal.started) {
            let (left, started): (Vec<Removal>, Vec<Removal>) =
                std::mem::take(&mut self.projects.removals).into_iter().partition(|removal| !removal.started);
            self.projects.removals = started;
            for mut removal in left {
                eprintln!("[{}] finishing the removal of a project an earlier engine began", Utc::now());
                removal.threads = self.project_removal_start(&removal.key);
                removal.started = true;
                self.projects.removals.push(removal);
            }
        }
        let mut index = 0;
        while index < self.projects.removals.len() {
            let removal = &self.projects.removals[index];
            let left: Vec<&String> =
                removal.threads.iter().filter(|id| self.threads.contains_key(*id)).collect();
            if removal.deleting || !removal.started || left.iter().any(|id| self.deleting(id)) {
                index += 1;
                continue;
            }
            let gone = left.is_empty();
            if gone && removal.files {
                // Every thread is gone: now the folder, and the removal
                // stays under way meanwhile.
                let (key, dir) = (removal.key.clone(), removal.dir.clone());
                self.projects.removals[index].deleting = true;
                self.project_folder_delete(key, dir);
                index += 1;
                continue;
            }
            let removal = self.projects.removals.remove(index);
            if gone {
                self.project_removed(removal);
            } else {
                self.project_not_removed(removal);
            }
        }
    }

    /// Every thread of the project has gone: its record goes, and the
    /// windows are told.
    fn project_removed(&mut self, removal: Removal) {
        // Its servers go with it, and their keys.
        self.servers_project_removed(&removal.key);
        if let Some(index) = self.projects.record(&removal.key) {
            self.projects.records.remove(index);
            if let Err(err) = self.keep_project_records() {
                // (Forgotten at the next start: its threads are gone.)
                eprintln!("[{}] could not forget a removed project: {err:#}", Utc::now());
            }
        }
        eprintln!("[{}] a project was removed with {} threads", Utc::now(), removal.threads.len());
        self.project_removed_tell(removal.replies);
    }

    /// Delete the folder of a project whose threads are all gone, off the
    /// loop; then the removal is over, or the project stays. The folder
    /// must be directly inside the projects folder as it is now, also for
    /// a removal an earlier engine left; else nothing is deleted.
    fn project_folder_delete(&mut self, key: String, dir: PathBuf) {
        if let Some(why) = outside_why(&dir, self.projects_dir().as_deref()) {
            if let Some(index) = self.projects.removals.iter().position(|removal| removal.key == key) {
                let removal = self.projects.removals.remove(index);
                self.project_files_kept(removal, why);
            }
            return;
        }
        let deleted = dir.clone();
        self.off_loop(
            move || Ok(delete_folder(&deleted)),
            move |engine, outcome| {
                let Some(index) = engine.projects.removals.iter().position(|removal| removal.key == key)
                else {
                    return;
                };
                let removal = engine.projects.removals.remove(index);
                match outcome {
                    Ok(Ok(())) => {
                        eprintln!(
                            "[{}] the folder {} of a removed project was deleted",
                            Utc::now(),
                            dir.display()
                        );
                        engine.project_removed(removal);
                    }
                    Ok(Err(why)) => engine.project_files_kept(removal, why),
                    Err(err) => engine.project_files_kept(removal, format!("{err:#}")),
                }
            },
        );
    }

    /// The project's threads are gone but its folder could not be deleted
    /// whole: the project stays, and the windows are told why.
    fn project_files_kept(&mut self, removal: Removal, why: String) {
        if let Some(index) = self.projects.record(&removal.key) {
            let record = &mut self.projects.records[index];
            record.removing = false;
            record.files = false;
            if let Err(err) = self.keep_project_records() {
                eprintln!("[{}] could not write down a project's folder that was kept: {err:#}", Utc::now());
            }
        }
        eprintln!(
            "[{}] the folder {} of a removed project could not be deleted: {why}",
            Utc::now(),
            removal.dir.display()
        );
        let error = format!(
            "Octet could not delete all of {}: {why}. The project is still listed, so you can try again.",
            removal.dir.display()
        );
        let uis = &self.uis;
        self.projects.asked.retain(|conn| uis.contains_key(conn));
        let frame = EngineFrame::Notify(Notification::ProjectFilesKept { dir: removal.dir, error });
        for conn in &self.projects.asked {
            if let Some(ui) = self.uis.get(conn) {
                push(&ui.tx, &frame);
            }
        }
        self.project_removed_tell(removal.replies);
    }

    fn project_removed_tell(&mut self, replies: Vec<Reply>) {
        self.projects_now(move |engine, listed| {
            if let Ok(listed) = &listed {
                engine.tell_projects(listed);
            }
            for reply in replies {
                let answer = match &listed {
                    Ok(listed) => Ok(Response::Projects(listed.clone())),
                    Err(err) => Err(anyhow!("{err:#}")),
                };
                engine.answer(reply, answer);
            }
        });
    }

    /// A thread of the project could not be deleted (it could not be
    /// written down): the project stays, with what is left of it.
    fn project_not_removed(&mut self, removal: Removal) {
        if let Some(index) = self.projects.record(&removal.key) {
            self.projects.records[index].removing = false;
            self.projects.records[index].files = false;
            if let Err(err) = self.keep_project_records() {
                eprintln!("[{}] could not write down a project's removal that failed: {err:#}", Utc::now());
            }
        }
        for reply in removal.replies {
            self.answer(reply, Err(anyhow!(NOT_REMOVED)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_are_compared_by_their_parts() {
        let base = std::env::temp_dir();
        let one = base.join("Work").join("site");
        let mut with_end = one.clone().into_os_string();
        with_end.push(std::path::MAIN_SEPARATOR_STR);
        assert_eq!(key(&one), key(Path::new(&with_end)));
        assert_ne!(key(&one), key(&base.join("Work").join("site2")));
        if cfg!(windows) {
            assert_eq!(key(Path::new(r"C:\Work\Site")), key(Path::new("c:/work/site")));
            assert_eq!(key(Path::new(r"\\?\C:\Work\Site")), key(Path::new(r"C:\Work\Site")));
        } else {
            assert_ne!(key(Path::new("/work/Site")), key(Path::new("/work/site")));
        }
        let own = key(&base.join("home").join("worktrees"));
        assert!(within(&key(&base.join("home").join("worktrees").join("t1")), &own));
        assert!(within(&own, &own));
        assert!(!within(&key(&base.join("home").join("worktrees-not")), &own));
    }

    #[test]
    fn only_a_folder_directly_in_the_projects_folder_may_be_deleted() {
        let base = std::env::temp_dir().join("Work");
        let projects = base.join("projects");
        let here = Some(projects.as_path());
        assert!(may_delete(&projects.join("shop"), here));
        // A separator at the end does not count, nor (on Windows) case.
        let mut with_end = projects.join("shop").into_os_string();
        with_end.push(std::path::MAIN_SEPARATOR_STR);
        assert!(may_delete(Path::new(&with_end), here));
        if cfg!(windows) {
            let upper = PathBuf::from(projects.to_string_lossy().to_uppercase()).join("shop");
            assert!(may_delete(&upper, here));
        }
        // Not the projects folder itself, nothing deeper, nothing elsewhere.
        assert!(!may_delete(&projects, here));
        assert!(!may_delete(&projects.join("shop").join("src"), here));
        assert!(!may_delete(&base.join("shop"), here));
        assert!(!may_delete(&base.join("projects-old").join("shop"), here));
        // Never with a `..`, never a path that is not whole, never without
        // a projects folder.
        assert!(!may_delete(&projects.join("..").join("projects").join("shop"), here));
        assert!(!may_delete(&projects.join("shop").join(".."), here));
        assert!(!may_delete(Path::new("projects/shop"), Some(Path::new("projects"))));
        assert!(!may_delete(&projects.join("shop"), None));
    }

    #[test]
    fn the_reason_a_folder_is_kept_names_the_projects_folder() {
        let base = std::env::temp_dir().join("Work");
        let projects = base.join("projects");
        let here = Some(projects.as_path());
        assert_eq!(outside_why(&projects.join("shop"), here), None);
        assert_eq!(
            outside_why(&base.join("shop"), here).unwrap(),
            format!("it is not in this computer's projects folder ({})", projects.display())
        );
        assert_eq!(
            outside_why(&projects.join("shop"), None).unwrap(),
            "it is not in this computer's projects folder"
        );
    }

    #[test]
    fn a_link_is_never_a_folder_to_delete() {
        let dir = std::env::temp_dir().join(format!("octet-kind-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(kind_of(&dir).unwrap(), Kind::Folder);
        assert_eq!(kind_of(&dir.join("none")).unwrap(), Kind::Gone);
        std::fs::write(dir.join("file"), "x").unwrap();
        assert_eq!(kind_of(&dir.join("file")).unwrap(), Kind::Other);
        assert_eq!(delete_folder(&dir.join("none")), Ok(()));
        #[cfg(unix)]
        {
            let target = dir.join("target");
            std::fs::create_dir_all(&target).unwrap();
            std::fs::write(target.join("kept.txt"), "kept").unwrap();
            let link = dir.join("link");
            std::os::unix::fs::symlink(&target, &link).unwrap();
            assert_eq!(kind_of(&link).unwrap(), Kind::Link);
            assert!(!look_at(&link).2, "a link was taken for a real folder");
            assert!(delete_folder(&link).unwrap_err().contains("link"));
            assert!(target.join("kept.txt").is_file() && link.exists());
        }
        assert!(look_at(&dir).2);
        assert_eq!(delete_folder(&dir), Ok(()));
        assert!(!dir.exists());
    }

    #[test]
    fn what_the_system_said_loses_its_number() {
        let err = std::io::Error::from_raw_os_error(2);
        let said = reason(&err);
        assert!(!said.contains("os error") && !said.ends_with('.'), "{said}");
    }

    #[test]
    fn names_are_trimmed_limited_and_taken_away_when_empty() {
        assert_eq!(tidy_name("  Site  ").unwrap(), Some("Site".into()));
        assert_eq!(tidy_name("   ").unwrap(), None);
        assert_eq!(tidy_name("").unwrap(), None);
        let longest = "é".repeat(80);
        assert_eq!(tidy_name(&format!(" {longest} ")).unwrap(), Some(longest.clone()));
        let err = tidy_name(&format!("{longest}x")).unwrap_err().to_string();
        assert_eq!(err, "A project's name can be at most 80 characters.");
        assert_eq!(tidy_check("  cargo test  ").unwrap(), Some("cargo test".into()));
        assert_eq!(tidy_check(" ").unwrap(), None);
        assert_eq!(tidy_check(&"x".repeat(500)).unwrap().map(|check| check.len()), Some(500));
        let err = tidy_check(&"x".repeat(501)).unwrap_err().to_string();
        assert_eq!(err, "A project's check command can be at most 500 characters.");
    }

    #[test]
    fn a_folder_that_does_not_answer_is_taken_to_be_there_and_the_list_is_ordered() {
        let entry = |dir: &str| Entry { dir: dir.into(), ..Entry::default() };
        let found = vec![
            entry("/w/zeta"),
            entry("/w/slow"),
            entry("/w/gone"),
            Entry { name: Some("Zoo".into()), ..entry("/w/alpha") },
            Entry { pinned: true, check: Some("cargo test".into()), ..entry("/w/pinned") },
            entry("/w/Beta"),
        ];
        let started = Instant::now();
        let listed = look(
            found,
            |dir| {
                if dir.ends_with("slow") {
                    std::thread::sleep(Duration::from_secs(5));
                }
                (!dir.ends_with("gone"), Vec::new(), true)
            },
            Duration::from_millis(300),
        );
        assert!(started.elapsed() < Duration::from_secs(3), "the look waited for the slow folder");
        assert_eq!(listed[0].check.as_deref(), Some("cargo test"));
        let order: Vec<(String, bool)> = listed
            .iter()
            .map(|project| (project.dir.file_name().unwrap().to_string_lossy().into_owned(), project.exists))
            .collect();
        assert_eq!(
            order,
            [
                ("pinned".to_string(), true),
                ("Beta".to_string(), true),
                ("gone".to_string(), false),
                ("slow".to_string(), true),
                ("zeta".to_string(), true),
                ("alpha".to_string(), true),
            ]
        );
    }

    #[test]
    fn records_are_kept_as_written() {
        let record = Record::new("/w/site".into());
        assert_eq!(serde_json::to_value(&record).unwrap(), serde_json::json!({ "dir": "/w/site" }));
        let with_files = Record { removing: true, files: true, ..Record::new("/w/site".into()) };
        assert_eq!(
            serde_json::to_value(&with_files).unwrap(),
            serde_json::json!({ "dir": "/w/site", "removing": true, "files": true })
        );
        let read: Record = serde_json::from_value(
            serde_json::json!({ "dir": "/w", "name": "W", "pinned": true, "check": "make", "removing": true }),
        )
        .unwrap();
        assert_eq!(
            read,
            Record {
                dir: "/w".into(),
                name: Some("W".into()),
                pinned: true,
                check: Some("make".into()),
                removing: true,
                files: false,
                repository: None,
                github_account: None,
            }
        );
        let with_github = Record {
            repository: Some(GithubRepository {
                host: "github.com".into(),
                owner: "me".into(),
                name: "w".into(),
            }),
            github_account: Some("g1".into()),
            ..Record::new("/w".into())
        };
        assert_eq!(
            serde_json::to_value(&with_github).unwrap(),
            serde_json::json!({
                "dir": "/w",
                "repository": { "host": "github.com", "owner": "me", "name": "w" },
                "github_account": "g1"
            })
        );
    }

    #[test]
    fn a_projects_repository_is_the_recorded_one_else_the_one_its_remotes_name() {
        let remote = |name: &str, url: &str| hub::Remote { name: name.into(), url: url.into() };
        let remotes = vec![
            remote("origin", "git@github.com:me/fork.git"),
            remote("upstream", "https://github.com/them/site.git"),
        ];
        let read = info(Entry { dir: "/w".into(), ..Entry::default() }, (true, remotes.clone(), true));
        let repository = read.repository.unwrap();
        assert_eq!((repository.owner.as_str(), repository.name.as_str()), ("them", "site"));
        assert_eq!((read.remote.as_deref(), read.over_ssh), (Some("upstream"), false));
        let recorded =
            GithubRepository { host: "github.com".into(), owner: "me".into(), name: "fork".into() };
        let entry = Entry {
            dir: "/w".into(),
            repository: Some(recorded.clone()),
            github_account: Some("g1".into()),
            ..Entry::default()
        };
        let read = info(entry, (true, remotes, true));
        assert_eq!(read.repository, Some(recorded));
        assert_eq!((read.remote.as_deref(), read.over_ssh), (Some("origin"), true));
        assert_eq!(read.github_account.as_deref(), Some("g1"));
        let none = info(Entry { dir: "/w".into(), ..Entry::default() }, (true, Vec::new(), true));
        assert_eq!((none.repository, none.remote, none.over_ssh), (None, None, false));
    }
}
