//! The conversations the Codex accounts on this computer share.
//!
//! Each Codex account Octet signed in keeps its own folder (`CODEX_HOME`)
//! with everything private in it: its login (`auth.json`, or the system's
//! key store), `config.toml`, its model list, its logs. Codex can reopen a
//! conversation only where it can see the conversation's file, so a thread
//! that moves to another account could not carry on in the same Codex
//! conversation. A *joined* account therefore has three of its entries as
//! folder links (`octet_core::folder_link`: a junction on Windows) into one
//! store of Octet's own, `<octet home>/codex-shared/`:
//!
//! - `sessions/` and `archived_sessions/`: the conversations themselves;
//! - `thread-writer-locks/`: Codex's lock that lets one program at a time
//!   write to a conversation;
//!
//! and every Codex started for it is given `-c sqlite_home=<store>/sqlite`
//! (`sqlite_args`), where Codex keeps its databases. Nothing else is shared:
//! never a login, a key-store entry or a token. Octet never reads, moves,
//! copies or links `auth.json`.
//!
//! Joining an account moves its conversations into the store. It is
//! written down first in a journal (`joining.json`), so that a stop at any
//! point is finished, or undone, at the next start of the engine
//! ([`Store::recover`]); an account is never left without its
//! conversations. Only the engine joins, and only while no Codex of that
//! account runs (the runners it knows, and the Codex this process starts:
//! [`in_use`], [`hold_for_join`]).

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use octet_core::folder_link;
use serde::{Deserialize, Serialize};

/// The layout of the store this build makes and understands.
pub const LAYOUT: u32 = 1;
/// The entries of an account's folder that are links into the store.
pub const LINKED: [&str; 3] = ["sessions", "archived_sessions", "thread-writer-locks"];
/// The two of them that hold conversations.
const CONVERSATIONS: [&str; 2] = ["sessions", "archived_sessions"];
/// The store's own description.
const STORE_FILE: &str = "store.json";
/// What a join that is under way has done and has still to do.
const JOURNAL: &str = "joining.json";
/// The folder for Codex's databases.
const SQLITE: &str = "sqlite";
/// Made and taken away again to find out whether a link can be made here.
const PROBE: &str = ".octet-link-check";
/// In an account's folder while the engine is about to join it, or is
/// joining it: a Codex that is to start for it waits.
const MARK: &str = ".octet-joining";

/// The store of shared conversations at `root`.
#[derive(Clone, Debug)]
pub struct Store {
    root: PathBuf,
}

/// What joining an account came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Joined {
    /// It shares its conversations now (or already did).
    Yes,
    /// It was left as it was, and why (the end of a sentence).
    No(String),
}

/// What finishing a join that was stopped came to (`Store::recover`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Recovered {
    /// No join was under way.
    Nothing,
    /// The stopped join was finished (a line for the log).
    Finished(String),
    /// It could not be: undone, or its record left as it was (why).
    Failed(String),
}

#[derive(Serialize, Deserialize)]
struct StoreFile {
    layout: u32,
}

/// One step of a join: a file or folder moved into the store.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
struct Move {
    from: PathBuf,
    to: PathBuf,
    /// A whole folder renamed (into a store that had none of its kind yet).
    #[serde(default)]
    whole: bool,
}

/// A join under way, written before anything is moved.
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Journal {
    layout: u32,
    /// The account's folder.
    profile: PathBuf,
    moves: Vec<Move>,
}

impl Store {
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn of(paths: &octet_core::paths::Paths) -> Self {
        Self::at(paths.codex_shared_dir())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Where Codex keeps its databases for a joined account.
    pub fn sqlite_dir(&self) -> PathBuf {
        self.root.join(SQLITE)
    }

    fn journal_file(&self) -> PathBuf {
        self.root.join(JOURNAL)
    }

    /// Whether the store's folders are there (it was made once).
    pub fn exists(&self) -> bool {
        self.root.join(STORE_FILE).is_file()
    }

    /// Make the store when it is not there yet. `Err`: why it cannot be
    /// used (the end of a sentence).
    pub fn ensure(&self) -> Result<(), String> {
        let file = self.root.join(STORE_FILE);
        match std::fs::read_to_string(&file) {
            Ok(text) => match serde_json::from_str::<StoreFile>(&text) {
                Ok(found) if found.layout > LAYOUT => {
                    return Err("the store of shared conversations was made by a newer Octet".into())
                }
                Ok(_) => {}
                Err(_) => return Err(format!("the store's description ({}) cannot be read", file.display())),
            },
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(format!("the store's description cannot be read ({err})")),
        }
        let made = (|| -> io::Result<()> {
            for name in LINKED.iter().chain([&SQLITE]) {
                let folder = self.root.join(name);
                if folder_link::is_link(&folder) || folder.is_file() {
                    return Err(io::Error::other(format!("{} is not a folder", folder.display())));
                }
                std::fs::create_dir_all(&folder)?;
            }
            if !file.is_file() {
                write_atomically(&file, &serde_json::to_vec_pretty(&StoreFile { layout: LAYOUT })?)?;
            }
            Ok(())
        })();
        made.map_err(|err| format!("the store of shared conversations could not be made ({err})"))
    }

    /// Whether the account whose folder is `profile` shares its
    /// conversations through this store (its three links point here).
    pub fn shares(&self, profile: &Path) -> bool {
        self.exists()
            && LINKED.iter().all(|name| folder_link::points_at(&profile.join(name), &self.root.join(name)))
    }

    /// Join the account whose folder is `profile` (see the module). The
    /// caller makes sure that no Codex of it runs. `stop` is called at each
    /// step with its name (a debug build's stop point, `OCTET_CODEX_JOIN_STOP`).
    pub fn join(&self, profile: &Path, stop: &dyn Fn(&str)) -> Joined {
        if let Err(why) = self.ensure() {
            return Joined::No(why);
        }
        // (The engine finishes a stopped join when it starts; one left
        // since is finished first, and then this account's is done.)
        if let Recovered::Failed(why) = self.recover() {
            return Joined::No(why);
        }
        let plan = match self.plan(profile) {
            Ok(plan) => plan,
            Err(why) => return Joined::No(why),
        };
        if plan.is_none() {
            return Joined::Yes;
        }
        let moves = plan.unwrap_or_default();
        let journal = Journal { layout: LAYOUT, profile: profile.to_path_buf(), moves };
        if let Err(err) = self.write_journal(&journal) {
            return Joined::No(format!("Octet could not write down the move ({err})"));
        }
        stop("journal");
        match self.carry_out(&journal, stop) {
            Ok(()) => Joined::Yes,
            Err(why) => Joined::No(why),
        }
    }

    /// What joining `profile` takes: `Ok(None)` when it is joined already,
    /// else the moves (perhaps none: a fresh account only gets its links).
    /// `Err` (the end of a sentence) when it is not to be joined, and then
    /// nothing was changed.
    fn plan(&self, profile: &Path) -> Result<Option<Vec<Move>>, String> {
        if !profile.is_dir() {
            return Err("its folder is not there".into());
        }
        let mut linked = 0;
        let mut moves = Vec::new();
        for name in LINKED {
            let entry = profile.join(name);
            let store = self.root.join(name);
            if folder_link::is_link(&entry) {
                if folder_link::points_at(&entry, &store) {
                    linked += 1;
                    continue;
                }
                return Err(format!("its `{name}` is a link to another folder, which Octet leaves alone"));
            }
            let Ok(meta) = std::fs::symlink_metadata(&entry) else { continue };
            if !meta.is_dir() {
                return Err(format!("its `{name}` is a file, not a folder"));
            }
            if CONVERSATIONS.contains(&name) {
                moves.extend(conversation_moves(&entry, &store)?);
            }
        }
        if linked == LINKED.len() {
            return Ok(None);
        }
        // The first account joined brings its databases along; a later
        // one's stay where they are, unused (they cannot be merged).
        let sqlite = self.sqlite_dir();
        if !has_databases(&sqlite) {
            for file in databases(profile) {
                let to = sqlite.join(file.file_name().unwrap_or_default());
                if to.exists() {
                    return Err(format!("the store already has a database called {}", to.display()));
                }
                moves.push(Move { from: file, to, whole: false });
            }
        }
        // Whether a link can be made here at all, before anything moves.
        let probe = profile.join(PROBE);
        if folder_link::is_link(&probe) {
            let _ = folder_link::remove(&probe);
        }
        folder_link::make(&self.root.join("sessions"), &probe)
            .and_then(|()| folder_link::remove(&probe))
            .map_err(|err| format!("Octet could not link its folder to the shared store ({err})"))?;
        Ok(Some(moves))
    }

    /// Do (or finish) what the journal says, then make the links. When a
    /// link cannot be made, everything moved is moved back.
    fn carry_out(&self, journal: &Journal, stop: &dyn Fn(&str)) -> Result<(), String> {
        let profile = &journal.profile;
        let moved = (|| -> io::Result<()> {
            for (number, step) in journal.moves.iter().enumerate() {
                move_forward(step)?;
                stop(if number == 0 { "first-move" } else { "move" });
            }
            // The folders the conversations came out of, now empty.
            for name in CONVERSATIONS {
                let entry = profile.join(name);
                if !folder_link::is_link(&entry) && entry.is_dir() {
                    remove_empty_folders(&entry)?;
                }
            }
            stop("moved");
            // No Codex runs: whatever lock is left guards nothing.
            let locks = profile.join("thread-writer-locks");
            if !folder_link::is_link(&locks) && locks.is_dir() {
                std::fs::remove_dir_all(&locks)?;
            }
            Ok(())
        })();
        let linked = moved.and_then(|()| {
            for name in LINKED {
                let entry = profile.join(name);
                if folder_link::is_link(&entry) {
                    continue;
                }
                folder_link::make(&self.root.join(name), &entry)?;
                stop(name);
            }
            Ok(())
        });
        match linked {
            Ok(()) => {
                let _ = std::fs::remove_file(self.journal_file());
                Ok(())
            }
            Err(err) => {
                let undone = self.undo(journal);
                let _ = std::fs::remove_file(self.journal_file());
                match undone {
                    Ok(()) => Err(format!("Octet could not link its folder to the shared store ({err})")),
                    Err(again) => Err(format!(
                        "Octet could not link its folder to the shared store ({err}), nor put everything \
                         back ({again}); its conversations are in {}",
                        self.root.display()
                    )),
                }
            }
        }
    }

    /// Put back what a join moved: the account keeps its conversations in
    /// its own folder again, as before.
    fn undo(&self, journal: &Journal) -> io::Result<()> {
        for name in LINKED {
            let entry = journal.profile.join(name);
            if folder_link::is_link(&entry) {
                folder_link::remove(&entry)?;
            }
        }
        for step in journal.moves.iter().rev() {
            let back = Move { from: step.to.clone(), to: step.from.clone(), whole: step.whole };
            move_forward(&back)?;
            if step.whole {
                std::fs::create_dir_all(&step.to)?;
            }
        }
        Ok(())
    }

    /// Finish a join that was stopped half-way (or undo it, when it cannot
    /// be finished). Done when the engine starts, before any Codex is.
    pub fn recover(&self) -> Recovered {
        let file = self.journal_file();
        let Ok(text) = std::fs::read_to_string(&file) else { return Recovered::Nothing };
        let Ok(journal) = serde_json::from_str::<Journal>(&text) else {
            return Recovered::Failed(format!(
                "the record of a join in {} cannot be read; it was left there",
                file.display()
            ));
        };
        match self.carry_out(&journal, &|_| {}) {
            Ok(()) => Recovered::Finished(format!(
                "finished joining the Codex account in {} after a stop",
                journal.profile.display()
            )),
            Err(why) => Recovered::Failed(format!(
                "the Codex account in {} was not joined: {why}",
                journal.profile.display()
            )),
        }
    }

    fn write_journal(&self, journal: &Journal) -> io::Result<()> {
        write_atomically(&self.journal_file(), &serde_json::to_vec_pretty(journal)?)
    }

    /// Whether a join of the account in `profile` is under way (perhaps in
    /// another process, perhaps stopped).
    fn joining(&self, profile: &Path) -> bool {
        std::fs::read_to_string(self.journal_file())
            .ok()
            .and_then(|text| serde_json::from_str::<Journal>(&text).ok())
            .is_some_and(|journal| journal.profile == profile)
    }

    /// Take an account's links away (before its folder is removed). The
    /// store and everything in it stay.
    pub fn detach(profile: &Path) -> io::Result<()> {
        for name in LINKED {
            let entry = profile.join(name);
            if folder_link::is_link(&entry) {
                folder_link::remove(&entry)?;
            }
        }
        Ok(())
    }
}

/// The store an account's folder shares through, when it is joined: where
/// its `sessions` link points.
pub fn store_of(profile: &Path) -> Option<Store> {
    let target = folder_link::target(&profile.join("sessions"))?;
    if target.file_name()? != "sessions" {
        return None;
    }
    let store = Store::at(target.parent()?);
    store.exists().then_some(store)
}

/// The settings that point a Codex started for this account at the shared
/// databases (`-c sqlite_home=…`), when it is joined; none otherwise.
pub fn sqlite_args(profile: Option<&Path>) -> Vec<String> {
    let Some(store) = profile.and_then(store_of) else { return Vec::new() };
    let folder = store.sqlite_dir();
    vec![
        "-c".into(),
        format!("sqlite_home={}", serde_json::to_string(&folder.to_string_lossy()).unwrap_or_default()),
    ]
}

/// Whether the account in `profile` sees the shared store.
pub fn is_joined(profile: Option<&Path>) -> bool {
    profile.and_then(store_of).is_some()
}

/// The store beside an account's folder: `<home>/profiles/<id>` has its
/// store at `<home>/codex-shared`.
fn store_beside(profile: &Path) -> Option<Store> {
    Some(Store::at(profile.parent()?.parent()?.join("codex-shared")))
}

/// Wait while the account in `profile` is being joined, by this process or
/// another (at most `limit`), so that no Codex starts on it half-way.
pub async fn wait_while_joining(profile: Option<&Path>, limit: Duration) {
    let Some(profile) = profile else { return };
    let Some(store) = store_beside(profile) else { return };
    let deadline = tokio::time::Instant::now() + limit;
    let joining =
        || store.joining(profile) || profile.join(MARK).exists() || holds().joining.contains(profile);
    while joining() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Say in the account's folder that it is about to be joined (by the
/// engine, on its loop, before the join itself runs elsewhere): a Codex
/// that is to start for it from now on waits (`wait_while_joining`).
pub fn mark_joining(profile: &Path) -> io::Result<()> {
    std::fs::write(profile.join(MARK), b"")
}

/// The join is over (or was stopped and has been seen to).
pub fn unmark_joining(profile: &Path) {
    let _ = std::fs::remove_file(profile.join(MARK));
}

// ───────────────────────── who uses an account's folder ─────────────────────────

#[derive(Default)]
struct Holds {
    /// The Codex this process runs right now, by account folder.
    using: HashMap<PathBuf, usize>,
    /// The folders being joined.
    joining: HashSet<PathBuf>,
}

static HOLDS: std::sync::LazyLock<Mutex<Holds>> = std::sync::LazyLock::new(Mutex::default);

fn holds() -> std::sync::MutexGuard<'static, Holds> {
    HOLDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A Codex of an account runs in this process while this is held.
pub struct InUse(Option<PathBuf>);

impl Drop for InUse {
    fn drop(&mut self) {
        let Some(profile) = self.0.take() else { return };
        let mut holds = holds();
        if let Some(count) = holds.using.get_mut(&profile) {
            *count -= 1;
            if *count == 0 {
                holds.using.remove(&profile);
            }
        }
    }
}

/// Say that a Codex of the account in `profile` is about to run in this
/// process (a model list, an identity check, a one-off answer), waiting
/// first while it is being joined.
pub async fn in_use(profile: Option<&Path>) -> InUse {
    let Some(profile) = profile else { return InUse(None) };
    wait_while_joining(Some(profile), Duration::from_secs(30)).await;
    *holds().using.entry(profile.to_path_buf()).or_insert(0) += 1;
    InUse(Some(profile.to_path_buf()))
}

/// While this is held, no Codex of the account starts in this process.
pub struct JoinHold(PathBuf);

impl Drop for JoinHold {
    fn drop(&mut self) {
        holds().joining.remove(&self.0);
    }
}

/// Hold the account in `profile` for joining: `None` while a Codex of it
/// runs in this process.
pub fn hold_for_join(profile: &Path) -> Option<JoinHold> {
    let mut holds = holds();
    if holds.using.get(profile).is_some_and(|count| *count > 0) || holds.joining.contains(profile) {
        return None;
    }
    holds.joining.insert(profile.to_path_buf());
    Some(JoinHold(profile.to_path_buf()))
}

// ───────────────────────── moving files ─────────────────────────

/// The moves that bring the conversation files of `from` (a real folder)
/// into `to`: the folder as a whole when the store has none of its own yet,
/// else file by file, keeping their places. A file of the same name in the
/// store refuses the join.
fn conversation_moves(from: &Path, to: &Path) -> Result<Vec<Move>, String> {
    let mut files = Vec::new();
    collect_files(from, from, &mut files)
        .map_err(|err| format!("its conversations cannot be read ({err})"))?;
    if files.is_empty() {
        return Ok(Vec::new());
    }
    if is_empty_folder(to) {
        return Ok(vec![Move { from: from.to_path_buf(), to: to.to_path_buf(), whole: true }]);
    }
    let mut moves = Vec::new();
    for relative in files {
        let target = to.join(&relative);
        if std::fs::symlink_metadata(&target).is_ok() {
            return Err(format!(
                "the shared store already has a conversation file called {}",
                relative.file_name().unwrap_or_default().to_string_lossy()
            ));
        }
        moves.push(Move { from: from.join(&relative), to: target, whole: false });
    }
    Ok(moves)
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if folder_link::is_link(&path) {
            return Err(io::Error::other(format!("{} is a link", path.display())));
        }
        if path.is_dir() {
            collect_files(root, &path, out)?;
        } else {
            out.push(path.strip_prefix(root).map_err(io::Error::other)?.to_path_buf());
        }
    }
    Ok(())
}

/// Do one move, or nothing when it was done already (a join finished after
/// a stop). A file is renamed: on one volume nothing is copied.
fn move_forward(step: &Move) -> io::Result<()> {
    let there = std::fs::symlink_metadata(&step.to).is_ok();
    // (Seen through a link made already, the file in the store is no file
    // of the account's own.)
    let same = there && std::fs::canonicalize(&step.from).ok() == std::fs::canonicalize(&step.to).ok();
    let here = std::fs::symlink_metadata(&step.from).is_ok() && !folder_link::is_link(&step.from) && !same;
    if !here {
        return if there {
            Ok(())
        } else {
            Err(io::Error::other(format!("{} is missing", step.from.display())))
        };
    }
    if step.whole {
        if there {
            if !is_empty_folder(&step.to) {
                return Err(io::Error::other(format!("{} is not empty", step.to.display())));
            }
            std::fs::remove_dir(&step.to)?;
        }
    } else if there {
        return Err(io::Error::other(format!("{} is there already", step.to.display())));
    }
    if let Some(parent) = step.to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::rename(&step.from, &step.to)
}

fn is_empty_folder(dir: &Path) -> bool {
    !folder_link::is_link(dir) && std::fs::read_dir(dir).is_ok_and(|mut entries| entries.next().is_none())
}

/// Remove `dir` when only empty folders are left in it.
fn remove_empty_folders(dir: &Path) -> io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() && !folder_link::is_link(&path) {
            remove_empty_folders(&path)?;
        }
    }
    std::fs::remove_dir(dir)
}

/// Codex's databases in a folder, with their `-wal` and `-shm` files.
fn databases(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut found: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_file())
        .filter(|path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
            [".sqlite", ".sqlite-wal", ".sqlite-shm"].iter().any(|end| name.ends_with(end))
        })
        .collect();
    found.sort();
    found
}

fn has_databases(dir: &Path) -> bool {
    databases(dir).iter().any(|path| path.extension().is_some_and(|end| end == "sqlite"))
}

fn write_atomically(file: &Path, bytes: &[u8]) -> io::Result<()> {
    let part = file.with_extension("part");
    std::fs::write(&part, bytes)?;
    std::fs::rename(&part, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch {
        dir: PathBuf,
    }

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("octet-codex-store-{name}-{}", std::process::id()));
            let _ = folder_link::remove_tree(&dir);
            std::fs::create_dir_all(dir.join("profiles")).unwrap();
            Self { dir }
        }
        fn store(&self) -> Store {
            Store::at(self.dir.join("codex-shared"))
        }
        /// An account's folder as Codex leaves it: a login, a setting, one
        /// conversation, its databases and a lock folder.
        fn account(&self, id: &str, conversation: Option<&str>) -> PathBuf {
            let profile = self.dir.join("profiles").join(id);
            std::fs::create_dir_all(profile.join("log")).unwrap();
            std::fs::write(profile.join("auth.json"), format!("login of {id}")).unwrap();
            std::fs::write(profile.join("config.toml"), "model = \"x\"").unwrap();
            if let Some(name) = conversation {
                let day = profile.join("sessions").join("2026").join("11").join("25");
                std::fs::create_dir_all(&day).unwrap();
                std::fs::write(day.join(format!("rollout-2026-11-25T10-00-00-{name}.jsonl")), name).unwrap();
                std::fs::create_dir_all(profile.join("archived_sessions")).unwrap();
                std::fs::write(profile.join("archived_sessions").join(format!("old-{name}.jsonl")), "old")
                    .unwrap();
                for file in ["state_5.sqlite", "state_5.sqlite-wal", "logs_2.sqlite"] {
                    std::fs::write(profile.join(file), format!("{file} of {id}")).unwrap();
                }
                std::fs::create_dir_all(profile.join("thread-writer-locks")).unwrap();
                std::fs::write(profile.join("thread-writer-locks").join(".coordination.lock"), "").unwrap();
            }
            profile
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = folder_link::remove_tree(&self.dir);
        }
    }

    fn rollout(root: &Path, name: &str) -> PathBuf {
        root.join("sessions")
            .join("2026")
            .join("11")
            .join("25")
            .join(format!("rollout-2026-11-25T10-00-00-{name}.jsonl"))
    }

    fn never(_: &str) {}

    #[test]
    fn the_first_account_brings_its_conversations_and_databases_and_a_later_one_its_conversations() {
        let scratch = Scratch::new("join");
        let store = scratch.store();
        let a = scratch.account("a", Some("one"));
        assert_eq!(store.join(&a, &never), Joined::Yes);
        assert!(store.shares(&a));
        for name in LINKED {
            assert!(folder_link::points_at(&a.join(name), &store.root().join(name)), "{name}");
        }
        // Seen through the link, kept in the store.
        assert_eq!(std::fs::read_to_string(rollout(&a, "one")).unwrap(), "one");
        assert!(rollout(store.root(), "one").is_file());
        assert!(store.root().join("archived_sessions").join("old-one.jsonl").is_file());
        assert_eq!(
            std::fs::read_to_string(store.sqlite_dir().join("state_5.sqlite")).unwrap(),
            "state_5.sqlite of a"
        );
        assert!(
            store.sqlite_dir().join("state_5.sqlite-wal").is_file() && !a.join("state_5.sqlite").exists()
        );
        // What is private stayed, untouched.
        assert_eq!(std::fs::read_to_string(a.join("auth.json")).unwrap(), "login of a");
        assert!(a.join("config.toml").is_file() && a.join("log").is_dir());
        assert_eq!(
            sqlite_args(Some(&a))[1],
            format!("sqlite_home={}", serde_json::to_string(&store.sqlite_dir().to_string_lossy()).unwrap())
        );
        assert!(is_joined(Some(&a)) && store_of(&a).is_some());

        // A later account with a conversation of its own: its file moves,
        // its databases stay.
        let b = scratch.account("b", Some("two"));
        assert_eq!(store.join(&b, &never), Joined::Yes);
        assert!(rollout(store.root(), "two").is_file() && rollout(&a, "two").is_file());
        assert_eq!(std::fs::read_to_string(b.join("state_5.sqlite")).unwrap(), "state_5.sqlite of b");
        assert_eq!(
            std::fs::read_to_string(store.sqlite_dir().join("state_5.sqlite")).unwrap(),
            "state_5.sqlite of a"
        );
        assert_eq!(std::fs::read_to_string(b.join("auth.json")).unwrap(), "login of b");
        // A fresh one only gets its links.
        let c = scratch.account("c", None);
        assert_eq!(store.join(&c, &never), Joined::Yes);
        assert!(store.shares(&c) && rollout(&c, "one").is_file());
        // Joining again does nothing.
        assert_eq!(store.join(&a, &never), Joined::Yes);
        assert!(!store.journal_file().exists());
        // Nothing is joined for a folder Octet did not make.
        assert!(sqlite_args(None).is_empty() && sqlite_args(Some(&scratch.dir.join("x"))).is_empty());
    }

    #[test]
    fn a_sessions_folder_that_came_back_is_merged_in() {
        let scratch = Scratch::new("again");
        let store = scratch.store();
        let a = scratch.account("a", Some("one"));
        assert_eq!(store.join(&a, &never), Joined::Yes);
        // A Codex started without the link put a real folder in its place.
        folder_link::remove(&a.join("sessions")).unwrap();
        let day = a.join("sessions").join("2026").join("11").join("26");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::write(day.join("rollout-2026-11-26T10-00-00-three.jsonl"), "three").unwrap();
        assert!(!store.shares(&a));
        assert_eq!(store.join(&a, &never), Joined::Yes);
        assert!(store.shares(&a));
        assert!(store.root().join("sessions/2026/11/26/rollout-2026-11-26T10-00-00-three.jsonl").is_file());
        assert!(rollout(store.root(), "one").is_file());
    }

    #[test]
    fn what_is_not_as_expected_is_left_alone() {
        let scratch = Scratch::new("odd");
        let store = scratch.store();
        let a = scratch.account("a", Some("one"));
        assert_eq!(store.join(&a, &never), Joined::Yes);

        // The same conversation file in two accounts.
        let b = scratch.account("b", Some("one"));
        let said = store.join(&b, &never);
        assert!(
            matches!(&said, Joined::No(why) if why.contains("already has a conversation file")),
            "{said:?}"
        );
        assert!(rollout(&b, "one").is_file() && !folder_link::is_link(&b.join("sessions")));
        assert!(b.join("state_5.sqlite").is_file() && !store.journal_file().exists());

        // `sessions` is a file.
        let c = scratch.account("c", None);
        std::fs::write(c.join("sessions"), "a file").unwrap();
        assert!(matches!(store.join(&c, &never), Joined::No(why) if why.contains("is a file")));
        assert_eq!(std::fs::read_to_string(c.join("sessions")).unwrap(), "a file");

        // A link pointing elsewhere.
        let d = scratch.account("d", None);
        let elsewhere = scratch.dir.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        folder_link::make(&elsewhere, &d.join("sessions")).unwrap();
        assert!(matches!(store.join(&d, &never), Joined::No(why) if why.contains("another folder")));
        assert!(folder_link::points_at(&d.join("sessions"), &elsewhere));
        assert!(!d.join("archived_sessions").exists());

        // A store of a newer layout.
        let e = scratch.account("e", Some("five"));
        std::fs::write(store.root().join(STORE_FILE), r#"{"layout": 99}"#).unwrap();
        assert!(matches!(store.join(&e, &never), Joined::No(why) if why.contains("newer Octet")));
        assert!(rollout(&e, "five").is_file() && !folder_link::is_link(&e.join("sessions")));
    }

    /// A stop at every step of a join: the next start finishes it, and no
    /// conversation is lost.
    #[test]
    fn a_join_stopped_at_any_step_is_finished_at_the_next_start() {
        let steps = [
            "journal",
            "first-move",
            "move",
            "moved",
            "sessions",
            "archived_sessions",
            "thread-writer-locks",
        ];
        for (case, step) in steps.into_iter().enumerate() {
            for later in [false, true] {
                let scratch = Scratch::new(&format!("stop-{case}-{later}"));
                let store = scratch.store();
                if later {
                    let first = scratch.account("first", Some("zero"));
                    assert_eq!(store.join(&first, &never), Joined::Yes);
                }
                let a = scratch.account("a", Some("one"));
                // A second file, so that there is a move after the first.
                std::fs::write(a.join("archived_sessions").join("old-also.jsonl"), "also").unwrap();
                let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    store.join(&a, &|at| {
                        if at == step {
                            panic!("stopped at {at}")
                        }
                    })
                }));
                assert!(stopped.is_err(), "{step}: the stop point was reached");
                assert!(store.journal_file().is_file(), "{step}: the journal is left");
                let Recovered::Finished(said) = store.recover() else { panic!("{step}: not finished") };
                assert!(said.starts_with("finished joining"), "{step}: {said}");
                assert!(store.shares(&a), "{step} ({later})");
                assert!(!store.journal_file().exists());
                assert_eq!(std::fs::read_to_string(rollout(&a, "one")).unwrap(), "one", "{step}");
                assert!(a.join("archived_sessions").join("old-also.jsonl").is_file(), "{step}");
                assert_eq!(a.join("state_5.sqlite").exists(), later, "{step}");
                assert_eq!(store.recover(), Recovered::Nothing, "done once");
            }
        }
    }

    /// A stopped join found by the next join (not by a start): finished,
    /// and then the account asked for is joined too. One whose record
    /// cannot be read keeps the next one from joining, with the reason.
    #[test]
    fn a_stopped_join_found_by_the_next_one_is_finished_and_that_one_joins() {
        let scratch = Scratch::new("stop-next");
        let store = scratch.store();
        let a = scratch.account("a", Some("one"));
        let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            store.join(&a, &|at| {
                if at == "moved" {
                    panic!("stopped at {at}")
                }
            })
        }));
        assert!(stopped.is_err() && store.journal_file().is_file());
        let b = scratch.account("b", Some("two"));
        assert_eq!(store.join(&b, &never), Joined::Yes);
        assert!(store.shares(&a) && store.shares(&b));
        assert!(!store.journal_file().exists());
        assert_eq!(std::fs::read_to_string(rollout(&a, "one")).unwrap(), "one");
        assert_eq!(std::fs::read_to_string(rollout(&b, "two")).unwrap(), "two");

        std::fs::write(store.journal_file(), "not a record").unwrap();
        let c = scratch.account("c", Some("three"));
        let said = store.join(&c, &never);
        assert!(matches!(&said, Joined::No(why) if why.contains("cannot be read")), "{said:?}");
        assert!(!folder_link::is_link(&c.join("sessions")) && rollout(&c, "three").is_file());
        assert!(matches!(store.recover(), Recovered::Failed(_)));
    }

    #[test]
    fn a_join_whose_links_cannot_be_made_is_undone() {
        let scratch = Scratch::new("undo");
        let store = scratch.store();
        store.ensure().unwrap();
        let a = scratch.account("a", Some("one"));
        let moves = store.plan(&a).unwrap().unwrap();
        let journal = Journal { layout: LAYOUT, profile: a.clone(), moves };
        store.write_journal(&journal).unwrap();
        // The store's `thread-writer-locks` is gone: that link cannot be made.
        std::fs::remove_dir_all(store.root().join("thread-writer-locks")).unwrap();
        let said = store.carry_out(&journal, &never).unwrap_err();
        assert!(said.contains("could not link"), "{said}");
        // Back as it was: a real folder with its conversation, its databases.
        assert!(!folder_link::is_link(&a.join("sessions")));
        assert_eq!(std::fs::read_to_string(rollout(&a, "one")).unwrap(), "one");
        assert!(a.join("archived_sessions").join("old-one.jsonl").is_file());
        assert!(a.join("state_5.sqlite").is_file() && !store.sqlite_dir().join("state_5.sqlite").exists());
        assert!(!store.journal_file().exists());
    }

    #[test]
    fn a_removed_accounts_links_go_and_the_store_stays() {
        let scratch = Scratch::new("detach");
        let store = scratch.store();
        let a = scratch.account("a", Some("one"));
        let b = scratch.account("b", None);
        assert_eq!(store.join(&a, &never), Joined::Yes);
        assert_eq!(store.join(&b, &never), Joined::Yes);
        Store::detach(&a).unwrap();
        folder_link::remove_tree(&a).unwrap();
        assert!(!a.exists());
        assert!(rollout(store.root(), "one").is_file() && rollout(&b, "one").is_file());
        assert!(store.sqlite_dir().join("state_5.sqlite").is_file());
    }

    #[test]
    fn a_hold_for_joining_waits_for_codex_and_keeps_it_from_starting() {
        let profile = std::env::temp_dir().join("octet-hold-check").join("profiles").join("x");
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let using = runtime.block_on(in_use(Some(&profile)));
        assert!(hold_for_join(&profile).is_none(), "a Codex of it runs");
        drop(using);
        let hold = hold_for_join(&profile).expect("nothing runs");
        assert!(hold_for_join(&profile).is_none(), "one join at a time");
        let started = std::time::Instant::now();
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(hold);
        });
        let _later = runtime.block_on(in_use(Some(&profile)));
        assert!(started.elapsed() >= Duration::from_millis(150), "it waited for the join");
        release.join().unwrap();
    }
}
