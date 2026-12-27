//! The shared set, on this machine: what the person's machines have in
//! common (Model Profiles, the shared switches, the working rules, their
//! own skills, agents and commands), said, handed out and taken in.
//!
//! Octet Connect holds one shared set; this computer's own link carries
//! changes between it and this engine with three requests (`SharedList`,
//! `SharedGet`, `SharedApply`). The engine stays the only thing that writes
//! these files and settings.
//!
//! A kind is one unit of code. The kinds that are files are a [`Files`]
//! each (what there is, read one, check one, write one, remove one) and
//! are read and written off the engine's loop; the kinds that live in the
//! engine's own state (`profile`, `setting`) are the three `state_…`
//! functions, on the loop; the two secret kinds (`account`, `tool_server`)
//! are in `shared_secrets.rs`, and never leave this engine readable.
//! [`place`] says which is which; a new kind is added there and nowhere
//! else.
//!
//! An item given to `SharedApply` may say what it expects to replace
//! (`SharedItem::was`). It is then taken only if that is still so at the
//! moment it is written (file kinds: while the lock a listing holds is
//! held; state kinds and accounts: on the engine's loop) and otherwise
//! fails with `SharedFailure::changed_here`, having changed nothing.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use octet_accounts::sealed::{self, NetworkKey};
use octet_core::proto::{ConnectAccess, SharedEntry, SharedFailure, SharedItem, SharedKey};
use octet_core::shared::{
    hash, plain_name, plain_part, plain_path, ACCOUNT, AGENT, BYTES_MAX, COMMAND, GITHUB_ACCOUNT, PROFILE,
    RULES, RULES_NAME, SETTING, SETTINGS, SIGNED_IN, SKILL, SKILL_FILES_MAX, TOOL_SERVER,
};
use serde::de::DeserializeOwned;
use serde_json::{json, Map, Value};

use super::connect::{read_joined, Joined};
use super::route::{
    bounded_favorite_models, bounded_github_owner_rules, bounded_router_tiers, bounded_shortcuts,
    bounded_voice, bounded_voice_languages,
};
use super::shared_secrets::{self, still, AccountFacts, GithubFacts, GithubStep, KeyStep, Known, Refusal};
use super::*;

const NOT_NOW: &str = "This computer does not take shared settings from Connect right now.";

/// What a file or a folder looked like when it was last read: each file's
/// path, size and time of change. While this is the same, the content is
/// taken to be the same and is not read again.
type Print = Vec<(String, u64, Option<SystemTime>)>;

/// File items by `kind/name`: what each looked like, and its hash.
/// (Its hash, or why it cannot be shared.)
type Seen = HashMap<String, (Print, Result<String, String>)>;

/// What is remembered about the files of the shared set between asks.
#[derive(Default)]
pub(super) struct Shared {
    /// Every file item at the last listing, by `kind/name`: what it looked
    /// like, and its hash (`None`: it is not offered). Whoever reads or
    /// writes the files holds this for as long, so that a listing never
    /// sees a write half done.
    seen: Arc<Mutex<Seen>>,
    /// The person's own skills that are over the limits, by folder name
    /// (for `Skills`).
    too_big: Arc<Mutex<BTreeSet<String>>>,
    /// A `SharedApply` is changing the engine's state right now: what it
    /// changes is not announced with `SharedChanged`.
    applying: bool,
}

/// Why something that is there is not offered to the other machines.
struct Unfit {
    why: String,
    too_big: bool,
}

impl Unfit {
    fn other(why: impl Into<String>) -> Self {
        Self { why: why.into(), too_big: false }
    }
    fn too_big(why: impl Into<String>) -> Self {
        Self { why: why.into(), too_big: true }
    }
}

/// Where a kind lives.
enum Place {
    /// In the engine's own state; read and changed on its loop.
    State,
    /// In files under Octet's home; read and written off the loop.
    Files(&'static dyn Files),
    /// A secret kind (`shared_secrets.rs`): sealed whenever it leaves.
    Secret,
    /// What each machine is signed in to (`signed_in.rs`): in the engine's
    /// state, and only while this computer is part of a Connect.
    SignedIn,
}

/// The kinds this build knows.
fn place(kind: &str) -> Option<Place> {
    match kind {
        PROFILE | SETTING => Some(Place::State),
        ACCOUNT | TOOL_SERVER | GITHUB_ACCOUNT => Some(Place::Secret),
        SIGNED_IN => Some(Place::SignedIn),
        _ => FILE_KINDS.iter().find(|files| files.kind() == kind).map(|files| Place::Files(*files)),
    }
}

static FILE_KINDS: [&dyn Files; 4] = [
    &Rules,
    &Skills,
    &Texts { kind: AGENT, dir: |paths| paths.root().join("agents") },
    &Texts { kind: COMMAND, dir: Paths::commands_dir },
];

fn unknown_kind(kind: &str) -> String {
    format!("This Octet does not know what a shared `{kind}` is; update Octet here.")
}

/// What `SharedApply` says about an item it did not take.
fn failure(item: &SharedItem, refusal: Refusal) -> SharedFailure {
    let (why, changed_here) = match refusal {
        Refusal::Why(why) => (why, false),
        Refusal::ChangedHere => (
            format!(
                "The {} `{}` was changed on this computer in the same moment, so nothing was put in its place.",
                item.kind, item.name
            ),
            true,
        ),
    };
    SharedFailure { kind: item.kind.clone(), name: item.name.clone(), why, changed_here }
}

fn bad_form(kind: &str, name: &str) -> anyhow::Error {
    anyhow!("The {kind} `{name}` came in a form this Octet does not know.")
}

// ───────────────────────── the kinds that are files ─────────────────────────

/// One kind of the shared set that is kept in files.
trait Files: Sync {
    fn kind(&self) -> &'static str;
    /// What there is, with what each looks like (cheap: no file is read).
    fn found(&self, paths: &Paths) -> Vec<(String, Print)>;
    /// Read one. `Ok(None)`: it is not here.
    fn read(&self, paths: &Paths, name: &str) -> Result<Option<Value>, Unfit>;
    /// Check content that arrived, and give it back in the one form it has
    /// when it is read from this machine. Nothing is written.
    fn checked(&self, name: &str, content: &Value) -> Result<Value>;
    /// Write one whose content was checked.
    fn write(&self, paths: &Paths, name: &str, content: &Value) -> Result<()>;
    /// Remove one; false when it was not there.
    fn remove(&self, paths: &Paths, name: &str) -> Result<bool>;
}

fn print_of_file(name: &str, file: &Path) -> Option<Print> {
    let meta = std::fs::metadata(file).ok().filter(|meta| meta.is_file())?;
    Some(vec![(name.to_string(), meta.len(), meta.modified().ok())])
}

fn read_text(file: &Path) -> Result<Option<Value>, Unfit> {
    let Some(meta) = std::fs::metadata(file).ok().filter(|meta| meta.is_file()) else { return Ok(None) };
    if meta.len() > BYTES_MAX {
        return Err(Unfit::too_big("it is larger than 1 MiB"));
    }
    let bytes = match std::fs::read(file) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(Unfit::other(format!("it could not be read ({err})"))),
    };
    // As it is, line endings and all: the bytes are the content.
    String::from_utf8(bytes).map(|text| Some(Value::String(text))).map_err(|_| Unfit::other("it is not text"))
}

fn checked_text(kind: &str, name: &str, content: &Value) -> Result<Value> {
    let text = content.as_str().ok_or_else(|| bad_form(kind, name))?;
    if text.len() as u64 > BYTES_MAX {
        bail!("The {kind} `{name}` is larger than 1 MiB, which is the most a shared one may be.");
    }
    Ok(Value::String(text.to_string()))
}

fn text_of(content: &Value) -> &str {
    content.as_str().unwrap_or_default()
}

fn remove_file(file: &Path, what: &str) -> Result<bool> {
    match std::fs::remove_file(file) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => bail!("Octet could not remove {what}: {err}"),
    }
}

/// The person's own working rules: one file, one item.
struct Rules;

impl Files for Rules {
    fn kind(&self) -> &'static str {
        RULES
    }
    fn found(&self, paths: &Paths) -> Vec<(String, Print)> {
        print_of_file(RULES_NAME, &paths.house_rules_file())
            .map(|print| (RULES_NAME.to_string(), print))
            .into_iter()
            .collect()
    }
    fn read(&self, paths: &Paths, name: &str) -> Result<Option<Value>, Unfit> {
        match name == RULES_NAME {
            true => read_text(&paths.house_rules_file()),
            false => Ok(None),
        }
    }
    fn checked(&self, name: &str, content: &Value) -> Result<Value> {
        if name != RULES_NAME {
            bail!("The working rules have one name, `{RULES_NAME}`.");
        }
        checked_text("working rules", name, content)
    }
    fn write(&self, paths: &Paths, _: &str, content: &Value) -> Result<()> {
        super::skills::put_house_rules(&paths.house_rules_file(), Some(text_of(content)))
    }
    fn remove(&self, paths: &Paths, name: &str) -> Result<bool> {
        if name != RULES_NAME {
            return Ok(false);
        }
        let file = paths.house_rules_file();
        let there = file.is_file();
        super::skills::put_house_rules(&file, None)?;
        Ok(there)
    }
}

/// A kind that is one file of text per item, `<name>.md` in one folder of
/// Octet's home: the person's own agents, and their own commands.
struct Texts {
    kind: &'static str,
    dir: fn(&Paths) -> PathBuf,
}

impl Texts {
    fn file(&self, paths: &Paths, name: &str) -> Option<PathBuf> {
        let file = format!("{name}.md");
        (plain_name(name) && plain_name(&file)).then(|| (self.dir)(paths).join(file))
    }
}

impl Files for Texts {
    fn kind(&self) -> &'static str {
        self.kind
    }
    fn found(&self, paths: &Paths) -> Vec<(String, Print)> {
        let Ok(entries) = std::fs::read_dir((self.dir)(paths)) else { return Vec::new() };
        entries
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| {
                let file = entry.file_name().to_str()?.to_string();
                let name = file.strip_suffix(".md")?;
                let path = self.file(paths, name)?;
                Some((name.to_string(), print_of_file(name, &path)?))
            })
            .collect()
    }
    fn read(&self, paths: &Paths, name: &str) -> Result<Option<Value>, Unfit> {
        match self.file(paths, name) {
            Some(file) => read_text(&file),
            None => Ok(None),
        }
    }
    fn checked(&self, name: &str, content: &Value) -> Result<Value> {
        if self.file(&Paths::at(""), name).is_none() {
            bail!("`{name}` is not a name a shared {} can have.", self.kind);
        }
        checked_text(self.kind, name, content)
    }
    fn write(&self, paths: &Paths, name: &str, content: &Value) -> Result<()> {
        let kind = self.kind;
        let file = self.file(paths, name).ok_or_else(|| bad_form(kind, name))?;
        std::fs::create_dir_all((self.dir)(paths))
            .and_then(|()| std::fs::write(&file, text_of(content)))
            .map_err(|err| anyhow!("Octet could not write the {kind} `{name}`: {err}"))
    }
    fn remove(&self, paths: &Paths, name: &str) -> Result<bool> {
        match self.file(paths, name) {
            Some(file) => remove_file(&file, &format!("the {} `{name}`", self.kind)),
            None => Ok(false),
        }
    }
}

/// The person's own skills: a folder each, shared as one package
/// (`{"files": {"<path inside the folder>": "<its bytes, base64>"}}`).
struct Skills;

const SKILL_FILE: &str = "SKILL.md";
/// Where a skill is written before it takes its place, and where the one
/// it replaces goes until it is deleted: a folder beside the skills whose
/// name no skill can have. (A skill is the folders that hold a `SKILL.md`
/// themselves; nothing reads one level further down.)
const STAGING: &str = ".shared-";
/// A staging folder this old was left behind by an engine that was stopped.
const STAGING_KEPT: Duration = Duration::from_secs(600);

/// The files of a folder, without their content.
#[derive(Default)]
struct Walk {
    /// Path inside the folder (with `/`), where it is, size, time of change.
    files: Vec<(String, PathBuf, u64, Option<SystemTime>)>,
    bytes: u64,
    /// There are more files than a shared skill may have; the rest was
    /// not looked at.
    over: bool,
    /// A file or folder whose name cannot be kept on every system.
    odd: Option<String>,
}

impl Walk {
    fn of(root: &Path) -> Self {
        let base = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let mut walk = Walk::default();
        walk.visit(&base, &base, "");
        walk
    }

    fn visit(&mut self, base: &Path, dir: &Path, prefix: &str) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        // In one order, so that a folder looks the same each time.
        let mut entries: Vec<_> = entries.filter_map(|entry| entry.ok()).collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            if self.over {
                return;
            }
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
            let (path, meta) = if meta.file_type().is_symlink() {
                // A link is followed only to a file inside the skill's own
                // folder; one that leads out of it, or to a folder, is
                // passed over.
                let inside = std::fs::canonicalize(&path).ok().filter(|target| target.starts_with(base));
                let file = inside
                    .and_then(|target| Some((std::fs::metadata(&target).ok()?, target)))
                    .filter(|f| f.0.is_file());
                match file {
                    Some((meta, target)) => (target, meta),
                    None => continue,
                }
            } else {
                (path, meta)
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            let inside = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
            if entry.file_name().to_str().is_none() || !plain_part(&name) || !plain_path(&inside) {
                self.odd.get_or_insert(inside);
                continue;
            }
            if meta.is_dir() {
                self.visit(base, &path, &inside);
            } else if meta.is_file() {
                if self.files.len() >= SKILL_FILES_MAX {
                    self.over = true;
                    return;
                }
                self.bytes += meta.len();
                self.files.push((inside, path, meta.len(), meta.modified().ok()));
            }
        }
    }

    fn print(&self) -> Print {
        let mut print: Print =
            self.files.iter().map(|(inside, _, size, changed)| (inside.clone(), *size, *changed)).collect();
        if self.over {
            print.push((String::new(), 0, None));
        }
        if let Some(odd) = &self.odd {
            print.push((format!("\u{0}{odd}"), 0, None));
        }
        print
    }
}

const TOO_BIG: &str = "a shared skill holds at most 200 files and 1 MiB";

/// A folder as one package. `Ok(None)`: it is no skill (it has no `SKILL.md`).
fn read_folder(root: &Path) -> Result<Option<Value>, Unfit> {
    if !root.join(SKILL_FILE).is_file() {
        return Ok(None);
    }
    let walk = Walk::of(root);
    if walk.over || walk.bytes > BYTES_MAX {
        return Err(Unfit::too_big(format!("its folder is too big ({TOO_BIG})")));
    }
    if let Some(odd) = &walk.odd {
        return Err(Unfit::other(format!("`{odd}` in it has a name that cannot be kept on every system")));
    }
    if !walk.files.iter().any(|(inside, ..)| inside == SKILL_FILE) {
        return Err(Unfit::other(format!(
            "its {SKILL_FILE} is not named exactly that, or is a link out of it"
        )));
    }
    let mut files = BTreeMap::new();
    let mut bytes = 0u64;
    for (inside, path, ..) in walk.files {
        let data = std::fs::read(&path)
            .map_err(|err| Unfit::other(format!("`{inside}` in it could not be read ({err})")))?;
        bytes += data.len() as u64;
        if bytes > BYTES_MAX {
            return Err(Unfit::too_big(format!("its folder is too big ({TOO_BIG})")));
        }
        files.insert(inside, data);
    }
    Ok(Some(package(&files)))
}

fn package(files: &BTreeMap<String, Vec<u8>>) -> Value {
    let files: Map<String, Value> =
        files.iter().map(|(inside, data)| (inside.clone(), Value::String(BASE64.encode(data)))).collect();
    json!({ "files": files })
}

/// The files of a package that arrived, checked: every path stays inside
/// the folder, and the whole is within the limits.
fn unpack(name: &str, content: &Value) -> Result<BTreeMap<String, Vec<u8>>> {
    let packed = content.get("files").and_then(Value::as_object).ok_or_else(|| bad_form(SKILL, name))?;
    if packed.len() > SKILL_FILES_MAX {
        bail!("The skill `{name}` has {} files; {TOO_BIG}.", packed.len());
    }
    let mut files = BTreeMap::new();
    let mut bytes = 0u64;
    for (inside, data) in packed {
        if !plain_path(inside) {
            bail!("The skill `{name}` names `{inside}`, which is not a place inside a skill's folder.");
        }
        let data = data.as_str().ok_or_else(|| bad_form(SKILL, name))?;
        // (Checked before it is unpacked: four characters are three bytes.)
        if data.len() as u64 / 4 * 3 > BYTES_MAX + 3 {
            bail!("The skill `{name}` is too big; {TOO_BIG}.");
        }
        let data = BASE64.decode(data).map_err(|_| bad_form(SKILL, name))?;
        bytes += data.len() as u64;
        if bytes > BYTES_MAX {
            bail!("The skill `{name}` is too big; {TOO_BIG}.");
        }
        files.insert(inside.clone(), data);
    }
    if !files.contains_key(SKILL_FILE) {
        bail!("The skill `{name}` has no {SKILL_FILE}, and a skill needs one.");
    }
    Ok(files)
}

fn staging(paths: &Paths) -> PathBuf {
    paths.skills_dir().join(format!("{STAGING}{}", octet_core::new_id()))
}

/// Delete what an engine that was stopped in the middle left behind.
fn sweep_staging(paths: &Paths) {
    let Ok(entries) = std::fs::read_dir(paths.skills_dir()) else { return };
    for entry in entries.filter_map(|entry| entry.ok()) {
        let old = entry
            .metadata()
            .ok()
            .and_then(|meta| meta.modified().ok())
            .and_then(|changed| changed.elapsed().ok())
            .is_some_and(|age| age > STAGING_KEPT);
        if old && entry.file_name().to_string_lossy().starts_with(STAGING) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Write a skill's files into `new`, then put the folder in the skill's
/// place in one step. Whatever fails, the skill that was there is whole.
fn place_skill(
    target: &Path,
    staging: &Path,
    files: &BTreeMap<String, Vec<u8>>,
    wanted: &str,
) -> std::io::Result<()> {
    let other = |text: &str| std::io::Error::other(text.to_string());
    let new = staging.join("new");
    for (inside, data) in files {
        let file = inside.split('/').fold(new.clone(), |path, part| path.join(part));
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::write(&file, data)?;
    }
    // What was written is what was sent: a system that cannot keep two of
    // the names apart, say, would otherwise go unnoticed.
    match read_folder(&new) {
        Ok(Some(written)) if hash(&written) == wanted => {}
        _ => return Err(other("this computer could not keep the files as they were sent")),
    }
    let old = staging.join("old");
    let had = std::fs::symlink_metadata(target).is_ok();
    if had {
        std::fs::rename(target, &old)?;
    }
    if let Err(err) = std::fs::rename(&new, target) {
        if had {
            // Back where it was.
            let _ = std::fs::rename(&old, target);
        }
        return Err(err);
    }
    Ok(())
}

impl Files for Skills {
    fn kind(&self) -> &'static str {
        SKILL
    }
    fn found(&self, paths: &Paths) -> Vec<(String, Print)> {
        let Ok(entries) = std::fs::read_dir(paths.skills_dir()) else { return Vec::new() };
        entries
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| {
                let name = entry.file_name().to_str()?.to_string();
                let root = entry.path();
                (plain_name(&name) && root.join(SKILL_FILE).is_file())
                    .then(|| (name, Walk::of(&root).print()))
            })
            .collect()
    }
    fn read(&self, paths: &Paths, name: &str) -> Result<Option<Value>, Unfit> {
        if !plain_name(name) {
            return Ok(None);
        }
        let root = paths.skills_dir().join(name);
        // Something of that name that is no skill (a folder without a
        // SKILL.md, a file) is the person's: it is neither replaced by a
        // skill that arrives nor removed for one that was removed elsewhere.
        if std::fs::symlink_metadata(&root).is_ok() && !root.join(SKILL_FILE).is_file() {
            return Err(Unfit::other(format!(
                "there is something of that name in the skills folder that is not a skill (it has no \
                 {SKILL_FILE}), which Octet leaves alone"
            )));
        }
        read_folder(&root)
    }
    fn checked(&self, name: &str, content: &Value) -> Result<Value> {
        if !plain_name(name) {
            bail!("`{name}` is not a name a shared skill can have.");
        }
        Ok(package(&unpack(name, content)?))
    }
    fn write(&self, paths: &Paths, name: &str, content: &Value) -> Result<()> {
        let files = unpack(name, content)?;
        let staging = staging(paths);
        let placed = place_skill(&paths.skills_dir().join(name), &staging, &files, &hash(content));
        // What is left there is the skill that was replaced, or what was
        // written of one that did not make it.
        let _ = std::fs::remove_dir_all(&staging);
        placed.map_err(|err| anyhow!("Octet could not write the skill `{name}`: {err}"))
    }
    fn remove(&self, paths: &Paths, name: &str) -> Result<bool> {
        let target = paths.skills_dir().join(name);
        if !plain_name(name) || std::fs::symlink_metadata(&target).is_err() {
            return Ok(false);
        }
        // Out of the way in one step, deleted after that.
        let staging = staging(paths);
        let moved =
            std::fs::create_dir_all(&staging).and_then(|()| std::fs::rename(&target, staging.join("old")));
        let _ = std::fs::remove_dir_all(&staging);
        moved.map(|()| true).map_err(|err| anyhow!("Octet could not remove the skill `{name}`: {err}"))
    }
}

// ───────────────────────── off the loop ─────────────────────────

fn held<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn key(kind: &str, name: &str) -> String {
    format!("{kind}/{name}")
}

/// The newest time of change among the files a look found (none when the
/// file system gives no times).
fn newest(print: &Print) -> Option<chrono::DateTime<Utc>> {
    print.iter().filter_map(|(_, _, changed)| *changed).max().map(chrono::DateTime::<Utc>::from)
}

fn cannot_be_shared(kind: &str, name: &str, why: &str) -> String {
    format!("The {kind} `{name}` on this computer cannot be shared: {why}.")
}

/// Everything this machine has: `state` (read on the loop), the files,
/// and the secret kinds (`known`: what the loop knows about those).
/// A file or folder that looks as it did at the last ask is not read again.
fn list(
    paths: &Paths,
    shared: &Shared,
    state: Vec<(&'static str, String, Value)>,
    known: &Known,
) -> Result<Vec<SharedEntry>> {
    let mut entries: Vec<SharedEntry> = state
        .into_iter()
        .map(|(kind, name, content)| SharedEntry {
            kind: kind.to_string(),
            name,
            hash: hash(&content),
            unfit: None,
            changed: None,
        })
        .collect();
    let mut seen = held(&shared.seen);
    let mut now = HashMap::new();
    let mut too_big = BTreeSet::new();
    for files in FILE_KINDS {
        let kind = files.kind();
        for (name, print) in files.found(paths) {
            let key = key(kind, &name);
            let known = seen.get(&key).filter(|(before, _)| *before == print).map(|(_, hash)| hash.clone());
            let hashed = match known {
                Some(hashed) => {
                    // As it was: still too big, if it was.
                    if hashed.is_err() && kind == SKILL && held(&shared.too_big).contains(&name) {
                        too_big.insert(name.clone());
                    }
                    hashed
                }
                None => match files.read(paths, &name) {
                    Ok(Some(content)) => Ok(hash(&content)),
                    // Gone since it was found.
                    Ok(None) => continue,
                    Err(unfit) => {
                        // Said once: again only when the folder has changed.
                        eprintln!(
                            "[{}] the {kind} `{name}` is not shared with your other machines: {}",
                            Utc::now(),
                            unfit.why
                        );
                        if unfit.too_big && kind == SKILL {
                            too_big.insert(name.clone());
                        }
                        Err(unfit.why)
                    }
                },
            };
            // What is here but cannot be shared is still listed, and says
            // so: left out, it would look as if it had been removed here.
            let unfit = hashed.as_ref().err().map(|why| cannot_be_shared(kind, &name, why));
            let hash = hashed.clone().unwrap_or_default();
            let changed = newest(&print);
            entries.push(SharedEntry { kind: kind.to_string(), name, hash, unfit, changed });
            now.insert(key, (print, hashed));
        }
    }
    *seen = now;
    *held(&shared.too_big) = too_big;
    // (Still holding what a write holds: never a tool server half written.)
    entries.extend(shared_secrets::listed(paths, known)?);
    drop(seen);
    entries.sort_by(|a, b| (&a.kind, &a.name).cmp(&(&b.kind, &b.name)));
    Ok(entries)
}

/// Take the file items in, and the tool servers (which are a file too:
/// `servers`, with the network key and what the loop knows about them).
/// Gives back the ones that could not be taken (with their place in the
/// request), and whether anything was changed.
fn apply_files(
    paths: &Paths,
    shared: &Shared,
    items: Vec<(usize, &'static dyn Files, SharedItem)>,
    servers: Vec<(usize, SharedItem)>,
    network: Option<&NetworkKey>,
    known: &Known,
) -> (Vec<(usize, SharedFailure)>, bool) {
    let mut seen = held(&shared.seen);
    sweep_staging(paths);
    let mut failed = Vec::new();
    let mut changed = false;
    for (at, item) in servers {
        match shared_secrets::apply_tool_server(paths, network, known, &item) {
            Ok(written) => changed |= written,
            Err(refusal) => failed.push((at, failure(&item, refusal))),
        }
    }
    for (at, files, item) in items {
        let (kind, name) = (files.kind(), item.name.as_str());
        let was = item.was.as_deref();
        let taken: Result<bool, Refusal> = match (files.read(paths, name), &item.content) {
            // What the person has here and could not share is theirs: a
            // version from elsewhere does not replace it, and it is not
            // deleted because it was too big to tell the others about.
            (Err(unfit), Some(_)) => Err(Refusal::Why(format!(
                "The {kind} `{name}` on this computer cannot be shared ({}), so the version from your other \
                 machines was not put in its place.",
                unfit.why
            ))),
            (Err(unfit), None) => Err(Refusal::Why(format!(
                "The {kind} `{name}` on this computer cannot be shared ({}), so it was not removed here.",
                unfit.why
            ))),
            (Ok(here), Some(content)) => (|| {
                let content = files.checked(name, content)?;
                let here = here.map(|here| hash(&here)).unwrap_or_default();
                // What is there already is left alone.
                if here == hash(&content) {
                    return Ok(false);
                }
                // Still what the item says it replaces, now that it is
                // about to be written (a listing cannot run meanwhile).
                still(was, &here)?;
                files.write(paths, name, &content)?;
                Ok(true)
            })(),
            (Ok(None), None) => still(was, "").map(|()| false),
            (Ok(Some(here)), None) => still(was, &hash(&here)).and_then(|()| Ok(files.remove(paths, name)?)),
        };
        match taken {
            Ok(true) => {
                changed = true;
                seen.remove(&key(files.kind(), &item.name));
            }
            Ok(false) => {}
            Err(refusal) => failed.push((at, failure(&item, refusal))),
        }
    }
    (failed, changed)
}

// ───────────────────────── the shared switches ─────────────────────────

/// The value of a shared switch as it is now; `None`: no such switch.
fn setting_value(settings: &Settings, name: &str) -> Option<Value> {
    Some(match name {
        "failover" => json!(settings.failover),
        "failover_return_to_primary" => json!(settings.failover_return_to_primary),
        "notifications" => json!(settings.notifications),
        "alert_prefs" => json!(settings.alert_prefs),
        "keep_awake" => json!(settings.keep_awake),
        "keep_awake_on_ac_only" => json!(settings.keep_awake_on_ac_only),
        "sub_agents" => json!(settings.sub_agents),
        "house_rules" => json!(settings.house_rules),
        "agent_models" => json!(settings.agent_models),
        "router_tiers" => json!(settings.router_tiers),
        "disabled_skills" => json!(settings.disabled_skills),
        "disabled_mcp_servers" => json!(settings.disabled_mcp_servers),
        "voice_words" => json!(settings.voice.words),
        "voice_language" => json!(settings.voice.language),
        "voice_languages" => json!(settings.voice_languages),
        "voice_cleanup" => json!(settings.voice_cleanup),
        "guard" => json!(settings.guard),
        "wait_for_reset" => json!(settings.wait_for_reset),
        "longest_wait" => json!(settings.longest_wait),
        "written_names" => json!(settings.written_names),
        "claude_keeps_memory" => json!(settings.claude_keeps_memory),
        "codex_shared" => json!(settings.codex_shared),
        "provider_updates" => json!(settings.provider_updates),
        "auto_update_providers" => json!(settings.auto_update_providers),
        "auto_update" => json!(settings.auto_update),
        "removed_builtins" => json!(settings.removed_builtins),
        "auto_compact_percent" => json!(settings.auto_compact_percent),
        "auto_compact_by_provider" => json!(settings.auto_compact_by_provider),
        "finish_sound" => json!(settings.finish_sound),
        "enter_steers" => json!(settings.enter_steers),
        "shortcuts" => json!(settings.shortcuts),
        "diff_layout" => json!(settings.diff_layout),
        "list_arrange" => json!(settings.list_arrange),
        "show_archived" => json!(settings.show_archived),
        "search_archived" => json!(settings.search_archived),
        "fast_steer" => json!(settings.fast_steer),
        "github_owner_rules" => json!(settings.github_owner_rules),
        "side_question_target" => json!(settings.side_question_target),
        "favorite_models" => json!(settings.favorite_models),
        "resize_images" => json!(settings.resize_images),
        "tool_search_api" => json!(settings.tool_search_api),
        "claude_tool_search" => json!(settings.claude_tool_search),
        "mcp_tool_gateway" => json!(settings.mcp_tool_gateway),
        _ => return None,
    })
}

/// A switch as an item of the shared set: there only while its value is
/// not the built-in one. A machine that was just set up has no such items,
/// so its built-in values never count as choices of the person's.
fn setting_item(settings: &Settings, name: &str) -> Option<Value> {
    if settings.local_setting_overrides.contains(name) {
        return None;
    }
    let value = setting_value(settings, name)?;
    (Some(&value) != setting_value(&Settings::default(), name).as_ref()).then_some(value)
}

/// Whether two sets of settings differ in a switch that is shared.
fn shared_switches_differ(a: &Settings, b: &Settings) -> bool {
    SETTINGS.iter().any(|name| setting_item(a, name) != setting_item(b, name))
}

/// Set one shared switch: to the value that arrived, or back to the
/// built-in one when the item arrived without content.
fn set_setting(settings: &mut Settings, name: &str, content: Option<&Value>) -> Result<()> {
    fn take<T: DeserializeOwned>(name: &str, content: Option<&Value>, built_in: T) -> Result<T> {
        match content {
            Some(content) => serde_json::from_value(content.clone())
                .map_err(|_| anyhow!("The setting `{name}` came in a form this Octet does not know.")),
            None => Ok(built_in),
        }
    }
    let built_in = Settings::default();
    match name {
        "failover" => settings.failover = take(name, content, built_in.failover)?,
        "failover_return_to_primary" => {
            settings.failover_return_to_primary = take(name, content, built_in.failover_return_to_primary)?
        }
        "notifications" => settings.notifications = take(name, content, built_in.notifications)?,
        "alert_prefs" => settings.alert_prefs = take(name, content, built_in.alert_prefs)?,
        "keep_awake" => settings.keep_awake = take(name, content, built_in.keep_awake)?,
        "keep_awake_on_ac_only" => {
            settings.keep_awake_on_ac_only = take(name, content, built_in.keep_awake_on_ac_only)?
        }
        "sub_agents" => settings.sub_agents = take(name, content, built_in.sub_agents)?,
        "house_rules" => settings.house_rules = take(name, content, built_in.house_rules)?,
        "agent_models" => settings.agent_models = take(name, content, built_in.agent_models)?,
        "router_tiers" => {
            settings.router_tiers = bounded_router_tiers(take(name, content, built_in.router_tiers)?);
        }
        "disabled_skills" => settings.disabled_skills = take(name, content, built_in.disabled_skills)?,
        "disabled_mcp_servers" => {
            settings.disabled_mcp_servers = take(name, content, built_in.disabled_mcp_servers)?
        }
        "voice_words" => settings.voice.words = take(name, content, built_in.voice.words)?,
        "voice_language" => settings.voice.language = take(name, content, built_in.voice.language)?,
        "voice_languages" => {
            settings.voice_languages =
                bounded_voice_languages(take(name, content, built_in.voice_languages)?);
        }
        "voice_cleanup" => settings.voice_cleanup = take(name, content, built_in.voice_cleanup)?,
        "guard" => settings.guard = take(name, content, built_in.guard)?,
        "wait_for_reset" => settings.wait_for_reset = take(name, content, built_in.wait_for_reset)?,
        "longest_wait" => settings.longest_wait = take(name, content, built_in.longest_wait)?,
        "written_names" => settings.written_names = take(name, content, built_in.written_names)?,
        "claude_keeps_memory" => {
            settings.claude_keeps_memory = take(name, content, built_in.claude_keeps_memory)?
        }
        "codex_shared" => settings.codex_shared = take(name, content, built_in.codex_shared)?,
        "provider_updates" => settings.provider_updates = take(name, content, built_in.provider_updates)?,
        "auto_update_providers" => {
            settings.auto_update_providers = take(name, content, built_in.auto_update_providers)?
        }
        "auto_update" => settings.auto_update = take(name, content, built_in.auto_update)?,
        "removed_builtins" => settings.removed_builtins = take(name, content, built_in.removed_builtins)?,
        "auto_compact_percent" => {
            let value: Option<u8> = take(name, content, built_in.auto_compact_percent)?;
            if let Some(p) = value {
                if !(octet_core::proto::AUTO_COMPACT_MIN..=octet_core::proto::AUTO_COMPACT_MAX).contains(&p) {
                    bail!("{}", octet_core::proto::AUTO_COMPACT_RANGE_ERR);
                }
            }
            settings.auto_compact_percent = value;
        }
        "auto_compact_by_provider" => {
            let value: BTreeMap<String, Option<u8>> = take(name, content, built_in.auto_compact_by_provider)?;
            for entry in value.values() {
                if let Some(p) = *entry {
                    if !(octet_core::proto::AUTO_COMPACT_MIN..=octet_core::proto::AUTO_COMPACT_MAX)
                        .contains(&p)
                    {
                        bail!("{}", octet_core::proto::AUTO_COMPACT_RANGE_ERR);
                    }
                }
            }
            settings.auto_compact_by_provider = value;
        }
        "finish_sound" => settings.finish_sound = take(name, content, built_in.finish_sound)?,
        "enter_steers" => settings.enter_steers = take(name, content, built_in.enter_steers)?,
        "shortcuts" => {
            settings.shortcuts = bounded_shortcuts(take(name, content, built_in.shortcuts)?);
        }
        "diff_layout" => settings.diff_layout = take(name, content, built_in.diff_layout)?,
        "list_arrange" => settings.list_arrange = take(name, content, built_in.list_arrange)?,
        "show_archived" => settings.show_archived = take(name, content, built_in.show_archived)?,
        "search_archived" => settings.search_archived = take(name, content, built_in.search_archived)?,
        "fast_steer" => settings.fast_steer = take(name, content, built_in.fast_steer)?,
        "github_owner_rules" => {
            settings.github_owner_rules =
                bounded_github_owner_rules(take(name, content, built_in.github_owner_rules)?);
        }
        "side_question_target" => {
            settings.side_question_target = take(name, content, built_in.side_question_target)?;
        }
        "favorite_models" => {
            settings.favorite_models =
                bounded_favorite_models(take(name, content, built_in.favorite_models)?);
        }
        "resize_images" => {
            settings.resize_images = take(name, content, built_in.resize_images)?;
        }
        "tool_search_api" => {
            settings.tool_search_api = take(name, content, built_in.tool_search_api)?;
        }
        "claude_tool_search" => {
            settings.claude_tool_search = take(name, content, built_in.claude_tool_search)?;
        }
        "mcp_tool_gateway" => {
            settings.mcp_tool_gateway = take(name, content, built_in.mcp_tool_gateway)?;
        }
        // Everything else stays with its machine, whatever arrives.
        _ => bail!("`{name}` is not a setting that is shared between your machines."),
    }
    Ok(())
}

// ───────────────────────── the engine ─────────────────────────

impl Engine {
    /// Tell the windows (the link is one) that something of the shared set
    /// was changed here. Not for what a `SharedApply` changes: that came
    /// from Connect and needs no carrying back.
    pub(super) fn shared_changed(&self) {
        if !self.shared.applying {
            self.broadcast(&Notification::SharedChanged {});
        }
    }

    /// As [`Self::shared_changed`], when the settings were replaced: only
    /// if a switch that is shared is different now.
    pub(super) fn shared_switches_changed(&self, before: &Settings) {
        if shared_switches_differ(before, &self.settings) {
            self.shared_changed();
        }
    }

    /// Whether one of the person's own skills was found to be too big to
    /// share (at the link's last ask; nothing is read for this).
    pub(super) fn too_big_to_share(&self, folder: &str) -> bool {
        held(&self.shared.too_big).contains(folder)
    }

    fn shared_handles(&self) -> Shared {
        Shared { seen: self.shared.seen.clone(), too_big: self.shared.too_big.clone(), applying: false }
    }

    /// What the engine's own state holds of the shared set.
    fn state_list(&self) -> Vec<(&'static str, String, Value)> {
        let profiles = self.profiles.iter().map(|profile| (PROFILE, profile.alias.clone(), json!(profile)));
        let switches = SETTINGS
            .iter()
            .filter_map(|name| Some((SETTING, name.to_string(), setting_item(&self.settings, name)?)));
        profiles.chain(switches).collect()
    }

    fn state_read(&self, kind: &str, name: &str) -> Option<Value> {
        match kind {
            PROFILE => {
                self.profiles.iter().find(|profile| profile.alias == name).map(|profile| json!(profile))
            }
            _ => setting_item(&self.settings, name),
        }
    }

    /// Take in the items that live in the engine's state, through the same
    /// code the windows' requests use. Gives back the ones that could not
    /// be taken, and whether the windows were sent the settings.
    fn state_apply(&mut self, items: Vec<(usize, SharedItem)>) -> (Vec<(usize, SharedFailure)>, bool) {
        let mut failed = Vec::new();
        let mut fail = |at: usize, item: &SharedItem, err: anyhow::Error| {
            failed.push((at, failure(item, Refusal::from(err))));
        };
        // The switches are changed together and stored once.
        let mut settings = self.settings.clone();
        let mut switches = Vec::new();
        let mut changed_here = Vec::new();
        for (at, item) in items {
            // A setting marked as a local override on this computer is kept
            // as-is and never overwritten by incoming shared updates.
            if item.kind == SETTING && settings.local_setting_overrides.contains(&item.name) {
                continue;
            }
            // Still what the item says it replaces? Asked here, on the
            // loop, where nothing can change it before it is written.
            // (A switch set earlier in this same request counts as here.)
            let here = match item.kind.as_str() {
                PROFILE => self.state_read(PROFILE, &item.name),
                _ => setting_item(&settings, &item.name),
            };
            let here_hash = here.as_ref().map(hash).unwrap_or_default();
            let same = match &item.content {
                Some(content) => here.as_ref() == Some(content),
                None => here.is_none(),
            };
            if !same && still(item.was.as_deref(), &here_hash).is_err() {
                changed_here.push((at, failure(&item, Refusal::ChangedHere)));
                continue;
            }
            let taken = match item.kind.as_str() {
                PROFILE => self.apply_profile(&item.name, item.content.as_ref()),
                _ => {
                    let mut next = settings.clone();
                    set_setting(&mut next, &item.name, item.content.as_ref()).map(|()| {
                        settings = next;
                        switches.push((at, item.clone()));
                    })
                }
            };
            if let Err(err) = taken {
                fail(at, &item, err);
            }
        }
        // (Kept as `SetSettings` keeps it, so that "the same" means the same.)
        settings.voice = bounded_voice(settings.voice);
        settings.shortcuts = bounded_shortcuts(settings.shortcuts);
        settings.voice_languages = bounded_voice_languages(settings.voice_languages);
        settings.github_owner_rules = bounded_github_owner_rules(settings.github_owner_rules);
        settings.favorite_models = bounded_favorite_models(settings.favorite_models);
        let mut told = false;
        if settings != self.settings {
            match self.save_settings(settings, false) {
                Ok(_) => told = true,
                Err(err) => {
                    for (at, item) in &switches {
                        fail(*at, item, anyhow!("Octet could not save the settings: {err:#}"));
                    }
                }
            }
        }
        failed.extend(changed_here);
        (failed, told)
    }

    fn apply_profile(&mut self, name: &str, content: Option<&Value>) -> Result<()> {
        let Some(content) = content else {
            // Removing what is not here is done already.
            if self.profiles.iter().any(|profile| profile.alias == name) {
                self.profile_remove(name)?;
            }
            return Ok(());
        };
        let profile: Profile =
            serde_json::from_value(content.clone()).map_err(|_| bad_form("Model Profile", name))?;
        if profile.alias != name {
            bail!("The Model Profile `{name}` came with another name inside (`{}`).", profile.alias);
        }
        // (One from an earlier version may list a row twice; here it is the
        // same profile as the one with each row once.)
        let profile = octet_routing::route::tidy_profile(profile);
        if self.profiles.contains(&profile) {
            return Ok(());
        }
        // A profile that is here under the same name in other capitals
        // takes the spelling that arrived, so that every machine lists it
        // under one name. (`ProfilePut` from a window keeps the old one.)
        let respelled = self
            .profiles
            .iter()
            .position(|existing| existing.alias != name && existing.alias.eq_ignore_ascii_case(name));
        let old = respelled.map(|at| std::mem::replace(&mut self.profiles[at].alias, name.to_string()));
        if let Err(err) = self.profile_put(profile) {
            // It was not taken: the name stays as it was.
            if let (Some(at), Some(old)) = (respelled, old) {
                self.profiles[at].alias = old;
            }
            return Err(err);
        }
        // Threads name their profile by its alias; they are found whatever
        // the capitals, and are given the new spelling all the same.
        if let Some(old) = old {
            let followers: Vec<String> = self
                .threads
                .values()
                .filter(|thread| thread.meta.profile.as_deref() == Some(old.as_str()))
                .map(|thread| thread.meta.id.clone())
                .collect();
            for thread in followers {
                if let Some(snapshot) = self.threads.get_mut(&thread) {
                    snapshot.meta.profile = Some(name.to_string());
                }
                self.settings_changed(&thread);
            }
        }
        Ok(())
    }

    /// What an account's record is, for telling whether it changed while
    /// its key was being written: whether it is there, its kind, and what of
    /// it is shared.
    fn record_of(&self, id: &str) -> Option<(AccountKind, Option<AccountFacts>)> {
        self.accounts
            .iter()
            .find(|account| account.id == id)
            .map(|account| (account.kind, AccountFacts::of(account)))
    }

    /// Take the API-key accounts in (each with its content, opened; none:
    /// remove it), then answer. The key store is read and written off the
    /// loop, in order with all other key-store work (`KeyWork`); each record
    /// follows here, on the loop, only if it is still what it was when the
    /// key was looked at: otherwise the key store is put back and the item
    /// fails as changed here, having changed nothing.
    #[allow(clippy::type_complexity)]
    fn apply_accounts(
        &mut self,
        reply: Reply,
        network: Option<NetworkKey>,
        accounts: Vec<(usize, SharedItem, Result<Option<Value>, Refusal>)>,
        mut failed: Vec<(usize, SharedFailure)>,
    ) {
        let finish = move |engine: &mut Engine, mut failed: Vec<(usize, SharedFailure)>| {
            failed.sort_by_key(|(at, _)| *at);
            let failed = failed.into_iter().map(|(_, failure)| failure).collect();
            engine.answer(reply, Ok(Response::SharedApplied { failed }));
        };
        // What the loop has, for each: a subscription of that id is never
        // replaced, removed or touched by this.
        let mut asked = Vec::new();
        for (at, item, opened) in accounts {
            let record = self.record_of(&item.name);
            if record.as_ref().is_some_and(|(kind, _)| *kind != AccountKind::ApiKey) {
                let why = format!(
                    "The account `{}` on this computer is signed in with a subscription; it is left as it is.",
                    item.name
                );
                failed.push((at, failure(&item, Refusal::Why(why))));
                continue;
            }
            match opened {
                Ok(plain) => asked.push((at, item, plain, record)),
                Err(refusal) => failed.push((at, failure(&item, refusal))),
            }
        }
        if asked.is_empty() {
            finish(self, failed);
            return;
        }
        let paths = self.paths.clone();
        self.key_work(
            move || {
                asked
                    .into_iter()
                    .map(|(at, item, plain, record)| {
                        let facts = record.as_ref().and_then(|(_, facts)| facts.as_ref());
                        let step = shared_secrets::account_key_step(
                            &paths,
                            network.as_ref(),
                            &item.name,
                            facts,
                            plain,
                            item.was.as_deref(),
                        );
                        (at, item, record, step)
                    })
                    .collect::<Vec<_>>()
            },
            move |engine, done| {
                let mut undo = Vec::new();
                engine.shared.applying = true;
                for (at, item, record, step) in done {
                    let step = match step {
                        Ok(KeyStep::Nothing) => continue,
                        Ok(step) => step,
                        Err(refusal) => {
                            failed.push((at, failure(&item, refusal)));
                            continue;
                        }
                    };
                    let id = item.name.as_str();
                    // Changed here while the key was written: nothing of it.
                    if engine.record_of(id) != record {
                        failed.push((at, failure(&item, Refusal::ChangedHere)));
                        undo.push((id.to_string(), step));
                        continue;
                    }
                    let taken = match &step {
                        KeyStep::Nothing => Ok(()),
                        KeyStep::Cleared { .. } => engine.remove_account(id).map(|_| ()),
                        KeyStep::Written { arrived, base_url, .. } => {
                            // The same id as everywhere, so that profiles that
                            // name it work here too. What belongs to this
                            // machine stays as it was.
                            let existing = engine.accounts.iter().find(|account| account.id == id).cloned();
                            let account = match existing {
                                Some(existing) => Account {
                                    provider: arrived.provider.clone(),
                                    label: arrived.label.trim().to_string(),
                                    base_url: base_url.clone(),
                                    ..existing
                                },
                                None => Account {
                                    id: id.to_string(),
                                    provider: arrived.provider.clone(),
                                    kind: AccountKind::ApiKey,
                                    label: arrived.label.trim().to_string(),
                                    profile_dir: None,
                                    identity: None,
                                    usage: Vec::new(),
                                    exhausted_until: None,
                                    paused: false,
                                    base_url: base_url.clone(),
                                    created_at: Utc::now(),
                                    limit_resets_at: None,
                                    sharing: None,
                                    usage_checked_at: None,
                                    usage_check: false,
                                    plan: None,
                                    spend: None,
                                    signed_out: false,
                                    usage_check_failed: false,
                                },
                            };
                            engine.add_account(account).map(|_| ())
                        }
                    };
                    if let Err(err) = taken {
                        failed.push((at, failure(&item, Refusal::from(err))));
                        undo.push((id.to_string(), step));
                    }
                }
                engine.shared.applying = false;
                if !undo.is_empty() {
                    let paths = engine.paths.clone();
                    engine.key_work(
                        move || {
                            for (id, step) in &undo {
                                shared_secrets::undo_key_step(&paths, id, step);
                            }
                        },
                        |_, ()| {},
                    );
                }
                finish(engine, failed);
            },
        );
    }

    // ───────────────────────── requests ─────────────────────────

    /// What the loop knows about the secret kinds, as it is now.
    fn known(&self) -> Known {
        Known::of(&self.accounts, &self.settings.local_mcp_servers).with_github(self.github_facts())
    }

    /// Where this computer is in Connect, read again with work off the
    /// loop (`fresh`): a computer that has just joined is known at once. A
    /// file that cannot be read just now does not count as having left.
    fn joined_after(&mut self, fresh: Option<Joined>) -> Option<Joined> {
        if fresh.is_some() {
            self.joined_now(fresh);
        }
        self.joined.clone()
    }

    /// Shared settings kept locally on this computer: listed as unfit so
    /// Connect's link leaves them completely alone (never pushing a deletion
    /// to other machines and never pulling updates for them).
    fn local_override_entries(&self) -> Vec<SharedEntry> {
        self.settings
            .local_setting_overrides
            .iter()
            .filter(|name| SETTINGS.contains(&name.as_str()))
            .map(|name| SharedEntry {
                kind: SETTING.to_string(),
                name: name.clone(),
                hash: String::new(),
                unfit: Some("kept different on this computer".into()),
                changed: None,
            })
            .collect()
    }

    pub(super) fn shared_list(&mut self, reply: Reply) -> Result<Option<Response>> {
        let (state, known) = (self.state_list(), self.known());
        let (paths, shared) = (self.paths.clone(), self.shared_handles());
        self.later(
            reply,
            move || Ok((list(&paths, &shared, state, &known)?, read_joined(&paths.connect_dir()))),
            |engine, listed| {
                let (mut items, fresh) = listed?;
                let joined = engine.joined_after(fresh);
                items.extend(engine.signed_in_items(joined.as_ref()).into_iter().map(|(name, content)| {
                    SharedEntry {
                        kind: SIGNED_IN.to_string(),
                        name,
                        hash: hash(&content),
                        unfit: None,
                        changed: None,
                    }
                }));
                items.extend(engine.local_override_entries());
                items.sort_by(|a, b| (&a.kind, &a.name).cmp(&(&b.kind, &b.name)));
                Ok(Response::SharedList { items })
            },
        );
        Ok(None)
    }

    pub(super) fn shared_get(&mut self, reply: Reply, keys: Vec<SharedKey>) -> Result<Option<Response>> {
        // What the state holds is read here; the files off the loop, and
        // so are the secret kinds, which are sealed there before anything
        // of them goes anywhere.
        // (What each machine is signed in to is read once the work off the
        // loop has said where this computer is in Connect.)
        enum From {
            State(Option<Value>),
            Files(&'static dyn Files),
            Secret,
            Nowhere,
        }
        let asked: Vec<(SharedKey, From)> = keys
            .into_iter()
            .map(|key| {
                let from = match place(&key.kind) {
                    Some(Place::State) => From::State(self.state_read(&key.kind, &key.name)),
                    Some(Place::Files(files)) => From::Files(files),
                    Some(Place::Secret) => From::Secret,
                    // A kind this build does not know is not here.
                    Some(Place::SignedIn) | None => From::Nowhere,
                };
                (key, from)
            })
            .collect();
        let known = self.known();
        let (paths, shared) = (self.paths.clone(), self.shared_handles());
        self.later(
            reply,
            move || {
                let _reading = held(&shared.seen);
                // The network key is read once, and only when a secret is asked.
                let network = asked
                    .iter()
                    .any(|(_, from)| matches!(from, From::Secret))
                    .then(|| sealed::network_key(&paths))
                    .flatten();
                let items = asked.into_iter().map(|(key, from)| {
                    let content = match from {
                        From::State(content) => content,
                        From::Files(files) => files.read(&paths, &key.name).ok().flatten(),
                        From::Secret => {
                            return shared_secrets::handed(
                                &paths,
                                network.as_ref(),
                                &known,
                                &key.kind,
                                &key.name,
                            )
                        }
                        From::Nowhere => None,
                    };
                    SharedItem { kind: key.kind, name: key.name, content, ..SharedItem::default() }
                });
                Ok((items.collect::<Vec<_>>(), read_joined(&paths.connect_dir())))
            },
            |engine, got| {
                let (mut items, fresh) = got?;
                let joined = engine.joined_after(fresh);
                for item in items.iter_mut().filter(|item| item.kind == SIGNED_IN) {
                    item.content = engine.signed_in_read(joined.as_ref(), &item.name);
                }
                Ok(Response::Shared { items })
            },
        );
        Ok(None)
    }

    pub(super) fn shared_apply(&mut self, reply: Reply, items: Vec<SharedItem>) -> Result<Option<Response>> {
        // Only a computer that lets Connect do everything takes what it
        // brings: a skill is instructions an AI will follow.
        if self.settings.connect != ConnectAccess::Everything {
            bail!(NOT_NOW);
        }
        let mut failed = Vec::new();
        let (mut in_state, mut in_files) = (Vec::new(), Vec::new());
        let (mut servers, mut accounts, mut signed) = (Vec::new(), Vec::new(), Vec::new());
        let mut github = Vec::new();
        for (at, item) in items.into_iter().enumerate() {
            match place(&item.kind) {
                Some(Place::State) => in_state.push((at, item)),
                Some(Place::Files(files)) => in_files.push((at, files, item)),
                Some(Place::Secret) if item.kind == TOOL_SERVER => servers.push((at, item)),
                Some(Place::Secret) if item.kind == GITHUB_ACCOUNT => github.push((at, item)),
                Some(Place::Secret) => accounts.push((at, item)),
                Some(Place::SignedIn) => signed.push((at, item)),
                None => {
                    let why = unknown_kind(&item.kind);
                    failed.push((at, failure(&item, Refusal::Why(why))));
                }
            }
        }
        let known = self.known();
        let (paths, shared) = (self.paths.clone(), self.shared_handles());
        self.off_loop(
            move || {
                // The key is read only when something sealed arrived.
                let key = (!servers.is_empty() || !accounts.is_empty() || !github.is_empty())
                    .then(|| sealed::network_key(&paths))
                    .flatten();
                let (not_written, changed) =
                    apply_files(&paths, &shared, in_files, servers, key.as_ref(), &known);
                // An account is opened here and taken in from the loop,
                // where its record lives.
                let open = |items: Vec<(usize, SharedItem)>| -> Vec<_> {
                    items
                        .into_iter()
                        .map(|(at, item)| {
                            let opened = shared_secrets::opened(key.as_ref(), &item);
                            (at, item, opened)
                        })
                        .collect()
                };
                let accounts = open(accounts);
                let github = open(github);
                Ok((not_written, changed, accounts, github, key, read_joined(&paths.connect_dir())))
            },
            move |engine, done| {
                let (not_written, files_changed, accounts, github, key, fresh) = match done {
                    Ok(done) => done,
                    Err(err) => return engine.answer(reply, Err(err)),
                };
                failed.extend(not_written);
                // (The switch may have been turned meanwhile.)
                if engine.settings.connect != ConnectAccess::Everything {
                    let rest = in_state
                        .into_iter()
                        .chain(signed)
                        .chain(accounts.into_iter().map(|a| (a.0, a.1)))
                        .chain(github.into_iter().map(|a| (a.0, a.1)));
                    for (at, item) in rest {
                        failed.push((at, failure(&item, Refusal::Why(NOT_NOW.to_string()))));
                    }
                    return engine.apply_accounts(reply, None, Vec::new(), failed);
                }
                let joined = engine.joined_after(fresh);
                engine.shared.applying = true;
                // What the other machines have comes first: a profile that
                // arrives with it may name their accounts.
                engine.offered(
                    joined.as_ref(),
                    accounts.iter().map(|(_, item, _)| (item.name.clone(), item.content.is_some())),
                );
                for (at, item) in signed {
                    if let Err(refusal) = engine.apply_signed_in(joined.as_ref(), &item) {
                        failed.push((at, failure(&item, refusal)));
                    }
                }
                let (not_taken, told) = engine.state_apply(in_state);
                engine.shared.applying = false;
                failed.extend(not_taken);
                engine.elsewhere_changed();
                if files_changed && !told {
                    // Skills, commands and rules have no notice of
                    // their own; windows look at them again when the
                    // settings arrive (a skill may have been switched).
                    engine.broadcast(&Notification::Settings(engine.settings.clone()));
                }
                // The GitHub accounts first, then the API-key accounts,
                // which answer.
                let then_key = key.clone();
                engine.apply_github_accounts(then_key, github, failed, move |engine, failed| {
                    engine.apply_accounts(reply, key, accounts, failed)
                });
            },
        );
        Ok(None)
    }

    /// The GitHub accounts of kind `token` (`github`), as their shared facts.
    fn github_facts(&self) -> Vec<GithubFacts> {
        self.github_kept_tokens()
    }

    /// Take the GitHub accounts in (each with its content, opened; none:
    /// remove it), as [`Self::apply_accounts`] takes the API-key accounts:
    /// the key store off the loop, in order (`KeyWork`); each record here,
    /// only if it is still what it was. Then `then`, with what failed.
    #[allow(clippy::type_complexity)]
    fn apply_github_accounts(
        &mut self,
        network: Option<NetworkKey>,
        github: Vec<(usize, SharedItem, Result<Option<Value>, Refusal>)>,
        mut failed: Vec<(usize, SharedFailure)>,
        then: impl FnOnce(&mut Engine, Vec<(usize, SharedFailure)>) + Send + 'static,
    ) {
        let mut asked = Vec::new();
        for (at, item, opened) in github {
            let record = self.github_record(&item.name);
            // A login of this computer's own gh is never replaced or removed.
            if record.as_ref().is_some_and(|facts| facts.is_none()) {
                let why = format!(
                    "The GitHub account `{}` on this computer is a login of its own gh; it is left as it is.",
                    item.name
                );
                failed.push((at, failure(&item, Refusal::Why(why))));
                continue;
            }
            match opened {
                Ok(plain) => asked.push((at, item, plain, record.flatten())),
                Err(refusal) => failed.push((at, failure(&item, refusal))),
            }
        }
        if asked.is_empty() {
            then(self, failed);
            return;
        }
        let paths = self.paths.clone();
        self.key_work(
            move || {
                asked
                    .into_iter()
                    .map(|(at, item, plain, facts)| {
                        let step = shared_secrets::github_key_step(
                            &paths,
                            network.as_ref(),
                            &item.name,
                            facts.as_ref(),
                            plain,
                            item.was.as_deref(),
                        );
                        (at, item, facts, step)
                    })
                    .collect::<Vec<_>>()
            },
            move |engine, done| {
                let mut undo = Vec::new();
                engine.shared.applying = true;
                for (at, item, facts, step) in done {
                    let step = match step {
                        Ok(GithubStep::Nothing) => continue,
                        Ok(step) => step,
                        Err(refusal) => {
                            failed.push((at, failure(&item, refusal)));
                            continue;
                        }
                    };
                    let id = item.name.as_str();
                    // Changed here while the token was written: nothing of it.
                    if engine.github_record(id).flatten() != facts {
                        failed.push((at, failure(&item, Refusal::ChangedHere)));
                        undo.push((id.to_string(), step));
                        continue;
                    }
                    let taken = match &step {
                        GithubStep::Nothing => Ok(()),
                        GithubStep::Cleared { .. } => engine.github_forget(id),
                        GithubStep::Written { arrived, .. } => {
                            engine.github_take(id, &arrived.label, &arrived.host, &arrived.login)
                        }
                    };
                    if let Err(err) = taken {
                        failed.push((at, failure(&item, Refusal::from(err))));
                        undo.push((id.to_string(), step));
                    }
                }
                engine.shared.applying = false;
                if !undo.is_empty() {
                    let paths = engine.paths.clone();
                    engine.key_work(
                        move || {
                            for (id, step) in &undo {
                                shared_secrets::undo_github_step(&paths, id, step);
                            }
                        },
                        |_, ()| {},
                    );
                }
                then(engine, failed);
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_switch_is_an_item_only_while_it_is_not_the_built_in_value() {
        let mut settings = Settings::default();
        for name in SETTINGS {
            assert!(setting_value(&settings, name).is_some(), "{name}");
            assert_eq!(setting_item(&settings, name), None, "{name}: nothing was chosen yet");
        }
        set_setting(&mut settings, "failover", Some(&json!(true))).unwrap();
        set_setting(&mut settings, "notifications", Some(&json!(false))).unwrap();
        set_setting(&mut settings, "disabled_skills", Some(&json!(["tdd", "debug"]))).unwrap();
        set_setting(&mut settings, "agent_models", Some(&json!({ "reviewer": "opus" }))).unwrap();
        set_setting(&mut settings, "voice_words", Some(&json!(["Octet"]))).unwrap();
        set_setting(&mut settings, "guard", Some(&json!(false))).unwrap();
        assert!(!settings.guard);
        assert_eq!(setting_item(&settings, "guard"), Some(json!(false)));
        set_setting(&mut settings, "wait_for_reset", Some(&json!(false))).unwrap();
        assert!(!settings.wait_for_reset);
        assert_eq!(setting_item(&settings, "wait_for_reset"), Some(json!(false)));
        set_setting(&mut settings, "longest_wait", Some(&json!("no_limit"))).unwrap();
        assert_eq!(settings.longest_wait, octet_core::proto::LongestWait::NoLimit);
        assert_eq!(setting_item(&settings, "longest_wait"), Some(json!("no_limit")));
        set_setting(&mut settings, "written_names", Some(&json!(false))).unwrap();
        assert!(!settings.written_names);
        assert_eq!(setting_item(&settings, "written_names"), Some(json!(false)));
        set_setting(&mut settings, "auto_compact_percent", Some(&json!(80))).unwrap();
        assert_eq!(settings.auto_compact_percent, Some(80));
        assert_eq!(setting_item(&settings, "auto_compact_percent"), Some(json!(80)));
        set_setting(&mut settings, "auto_compact_by_provider", Some(&json!({ "claude": 85, "codex": null })))
            .unwrap();
        assert_eq!(settings.auto_compact_by_provider.get("claude"), Some(&Some(85)));
        assert_eq!(settings.auto_compact_by_provider.get("codex"), Some(&None));
        assert_eq!(
            setting_item(&settings, "auto_compact_by_provider"),
            Some(json!({ "claude": 85, "codex": null }))
        );
        set_setting(&mut settings, "keep_awake", Some(&json!(false))).unwrap();
        set_setting(&mut settings, "keep_awake_on_ac_only", Some(&json!(true))).unwrap();
        set_setting(&mut settings, "claude_keeps_memory", Some(&json!(true))).unwrap();
        set_setting(&mut settings, "codex_shared", Some(&json!(false))).unwrap();
        set_setting(&mut settings, "provider_updates", Some(&json!(false))).unwrap();
        set_setting(&mut settings, "auto_update_providers", Some(&json!(true))).unwrap();
        assert!(settings.auto_update_providers);
        assert_eq!(setting_item(&settings, "auto_update_providers"), Some(json!(true)));
        set_setting(&mut settings, "auto_update", Some(&json!(false))).unwrap();
        set_setting(&mut settings, "voice_language", Some(&json!("sv"))).unwrap();
        set_setting(&mut settings, "voice_languages", Some(&json!(["en", "sv"]))).unwrap();
        set_setting(&mut settings, "voice_cleanup", Some(&json!(true))).unwrap();
        set_setting(&mut settings, "tool_search_api", Some(&json!(true))).unwrap();
        set_setting(&mut settings, "claude_tool_search", Some(&json!(true))).unwrap();
        set_setting(&mut settings, "mcp_tool_gateway", Some(&json!(true))).unwrap();
        set_setting(&mut settings, "finish_sound", Some(&json!(false))).unwrap();
        set_setting(&mut settings, "enter_steers", Some(&json!(true))).unwrap();
        set_setting(&mut settings, "shortcuts", Some(&json!({ "new_thread": "Alt+N", "dictation": null })))
            .unwrap();
        set_setting(&mut settings, "diff_layout", Some(&json!("split"))).unwrap();
        set_setting(&mut settings, "list_arrange", Some(&json!("project"))).unwrap();
        set_setting(&mut settings, "show_archived", Some(&json!(true))).unwrap();
        set_setting(&mut settings, "search_archived", Some(&json!(true))).unwrap();
        set_setting(&mut settings, "fast_steer", Some(&json!(true))).unwrap();
        set_setting(&mut settings, "router_tiers", Some(&json!({ "fast": "claude/haiku" }))).unwrap();
        set_setting(&mut settings, "failover_return_to_primary", Some(&json!(true))).unwrap();
        set_setting(&mut settings, "removed_builtins", Some(&json!({ "skills": ["tdd"] }))).unwrap();
        assert_eq!(setting_item(&settings, "finish_sound"), Some(json!(false)));
        assert_eq!(setting_item(&settings, "enter_steers"), Some(json!(true)));
        assert_eq!(setting_item(&settings, "fast_steer"), Some(json!(true)));
        assert_eq!(setting_item(&settings, "router_tiers"), Some(json!({ "fast": "claude/haiku" })));
        assert_eq!(setting_item(&settings, "failover_return_to_primary"), Some(json!(true)));
        assert_eq!(
            setting_item(&settings, "shortcuts"),
            Some(json!({ "dictation": null, "new_thread": "Alt+N" }))
        );
        assert_eq!(setting_item(&settings, "diff_layout"), Some(json!("split")));
        assert_eq!(setting_item(&settings, "list_arrange"), Some(json!("project")));
        assert_eq!(setting_item(&settings, "voice_languages"), Some(json!(["en", "sv"])));
        assert!(settings.voice_cleanup);
        assert_eq!(setting_item(&settings, "voice_cleanup"), Some(json!(true)));
        assert!(settings.tool_search_api);
        assert_eq!(setting_item(&settings, "tool_search_api"), Some(json!(true)));
        assert!(settings.claude_tool_search);
        assert_eq!(setting_item(&settings, "claude_tool_search"), Some(json!(true)));
        assert!(settings.mcp_tool_gateway);
        assert_eq!(setting_item(&settings, "mcp_tool_gateway"), Some(json!(true)));
        assert!(settings.removed_builtins.skills.contains("tdd"));
        assert_eq!(setting_item(&settings, "failover"), Some(json!(true)));
        assert_eq!(setting_item(&settings, "notifications"), Some(json!(false)));
        assert_eq!(setting_item(&settings, "disabled_skills"), Some(json!(["debug", "tdd"])));
        assert_eq!(setting_item(&settings, "agent_models"), Some(json!({ "reviewer": "opus" })));
        assert_eq!(setting_item(&settings, "voice_words"), Some(json!(["Octet"])));
        assert_eq!(setting_item(&settings, "sub_agents"), None);
        assert!(shared_switches_differ(&settings, &Settings::default()));

        // Without content: back to the built-in value, and no item any more.
        for name in SETTINGS {
            set_setting(&mut settings, name, None).unwrap();
        }
        assert_eq!(settings, Settings::default());
    }

    #[test]
    fn only_the_shared_switches_can_be_set_and_only_in_their_own_form() {
        let mut settings = Settings {
            stay_on: true,
            start_with_computer: true,
            connect: ConnectAccess::Look,
            ..Settings::default()
        };
        let before = settings.clone();
        for never in [
            "stay_on",
            "connect",
            "start_with_computer",
            "trusted_mcp_projects",
            "local_mcp_servers",
            "trusted_setup",
            "project_extra_dirs",
            "projects_dir",
            "voice",
            "voice_model",
            "",
        ] {
            for content in [Some(json!(true)), None] {
                let refused = set_setting(&mut settings, never, content.as_ref()).unwrap_err().to_string();
                assert!(refused.contains("not a setting that is shared"), "{never}: {refused}");
            }
            assert_eq!(setting_value(&settings, never), None, "{never}");
        }
        for (name, wrong) in [
            ("failover", json!("yes")),
            ("failover", json!(1)),
            ("failover", Value::Null),
            ("agent_models", json!(["a"])),
            ("agent_models", json!({ "a": 1 })),
            ("disabled_skills", json!("tdd")),
            ("disabled_skills", json!([1])),
            ("voice_words", json!({ "a": "b" })),
            ("voice_languages", json!("en")),
            ("voice_cleanup", json!("yes")),
            ("guard", json!("off")),
            ("wait_for_reset", json!("off")),
            ("longest_wait", json!("forever")),
            ("written_names", json!("on")),
            ("auto_compact_percent", json!("80")),
            ("auto_compact_by_provider", json!(["claude"])),
            ("finish_sound", json!("off")),
            ("enter_steers", json!(1)),
            ("shortcuts", json!(["Mod+N"])),
            ("diff_layout", json!("side_by_side")),
            ("list_arrange", json!("alphabetical")),
            ("show_archived", json!("yes")),
            ("search_archived", json!("yes")),
            ("keep_awake_on_ac_only", json!("yes")),
            ("tool_search_api", json!("yes")),
            ("claude_tool_search", json!(1)),
            ("mcp_tool_gateway", Value::Null),
        ] {
            let refused = set_setting(&mut settings, name, Some(&wrong)).unwrap_err().to_string();
            assert!(refused.contains("came in a form"), "{name} {wrong}: {refused}");
        }
        assert_eq!(settings, before, "nothing was changed by any of it");
        // A switch that is not shared makes no difference to the shared set.
        assert!(!shared_switches_differ(&before, &Settings::default()));
    }

    #[test]
    fn every_kind_of_this_task_has_its_place() {
        for kind in [PROFILE, SETTING] {
            assert!(matches!(place(kind), Some(Place::State)), "{kind}");
        }
        for kind in [RULES, SKILL, AGENT, COMMAND] {
            assert!(matches!(place(kind), Some(Place::Files(files)) if files.kind() == kind), "{kind}");
        }
        for kind in [ACCOUNT, TOOL_SERVER, GITHUB_ACCOUNT] {
            assert!(matches!(place(kind), Some(Place::Secret)), "{kind}");
            assert!(octet_core::shared::is_secret(kind));
        }
        assert!(matches!(place(SIGNED_IN), Some(Place::SignedIn)));
        assert!(!octet_core::shared::is_secret(SIGNED_IN), "it holds nothing secret, by its making");
        for unknown in ["hook", ""] {
            assert!(place(unknown).is_none(), "{unknown}");
        }
        assert!(unknown_kind("hook").contains("update Octet here"));
    }

    #[test]
    fn something_in_the_skills_folder_that_is_no_skill_is_left_alone() {
        let paths =
            Paths::at(std::env::temp_dir().join(format!("octet-shared-noskill-{}", octet_core::new_id())));
        let folder = paths.skills_dir().join("notes");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("mine.txt"), "the person's own").unwrap();
        std::fs::write(paths.skills_dir().join("loose"), "a file, not a folder").unwrap();
        let (seen, shared) = (Shared::default(), &Skills);
        assert!(shared.found(&paths).is_empty(), "neither is offered");
        let said = |name: &str| match shared.read(&paths, name) {
            Err(unfit) => unfit.why,
            Ok(read) => panic!("{name}: read as {read:?}"),
        };
        assert!(said("notes").contains("not a skill (it has no SKILL.md)"), "{}", said("notes"));
        assert!(said("loose").contains("not a skill"));
        assert!(matches!(shared.read(&paths, "absent"), Ok(None)), "nothing of that name: simply not here");

        // A skill of that name arrives, and its removal: neither is taken.
        let data = |bytes: &[u8]| Value::String(BASE64.encode(bytes));
        let skill = json!({ "files": { "SKILL.md": data(b"---\nname: notes\n---\nDo.\n") } });
        let item = |name: &str, content: Option<Value>| SharedItem {
            kind: SKILL.into(),
            name: name.into(),
            content,
            ..SharedItem::default()
        };
        let items = vec![
            (0, &Skills as &'static dyn Files, item("notes", Some(skill.clone()))),
            (1, &Skills as &'static dyn Files, item("loose", None)),
            (2, &Skills as &'static dyn Files, item("fresh", Some(skill))),
        ];
        let (failed, changed) = apply_files(&paths, &seen, items, Vec::new(), None, &Known::default());
        assert!(changed, "the skill of a free name was written");
        let failed: Vec<(usize, &str)> =
            failed.iter().map(|(at, failure)| (*at, failure.why.as_str())).collect();
        assert_eq!(failed.len(), 2, "{failed:?}");
        assert_eq!(failed[0].0, 0);
        assert!(
            failed[0].1.contains("was not put in its place") && failed[0].1.contains("not a skill"),
            "{failed:?}"
        );
        assert_eq!(failed[1].0, 1);
        assert!(failed[1].1.contains("so it was not removed here"), "{failed:?}");
        assert_eq!(std::fs::read_to_string(folder.join("mine.txt")).unwrap(), "the person's own");
        assert!(!folder.join("SKILL.md").exists(), "nothing was written into it");
        assert!(paths.skills_dir().join("loose").is_file());
        assert!(paths.skills_dir().join("fresh").join("SKILL.md").is_file());
        let _ = std::fs::remove_dir_all(paths.root());
    }

    /// (Links need no special rights on Unix; this is not run on Windows.)
    #[cfg(unix)]
    #[test]
    fn a_link_inside_a_skill_is_not_followed_out_of_it() {
        let dir = std::env::temp_dir().join(format!("octet-shared-links-{}", octet_core::new_id()));
        let skill = dir.join("skills").join("linked");
        std::fs::create_dir_all(skill.join("sub")).unwrap();
        std::fs::write(
            skill.join("SKILL.md"),
            "---
name: linked
---
Do.
",
        )
        .unwrap();
        std::fs::write(dir.join("secret.txt"), "not part of the skill").unwrap();
        std::os::unix::fs::symlink("../SKILL.md", skill.join("sub/again.md")).unwrap();
        std::os::unix::fs::symlink("../../secret.txt", skill.join("secret.txt")).unwrap();
        std::os::unix::fs::symlink("../..", skill.join("everything")).unwrap();
        std::os::unix::fs::symlink("sub", skill.join("loop")).unwrap();

        let content = read_folder(&skill).ok().flatten().expect("the skill is offered");
        let files: Vec<&String> = content["files"].as_object().unwrap().keys().collect();
        assert_eq!(
            files,
            ["SKILL.md", "sub/again.md"],
            "a link to a file inside is that file; the rest is passed over"
        );
        assert_eq!(content["files"]["sub/again.md"], content["files"]["SKILL.md"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_package_that_arrives_is_checked_before_anything_is_written() {
        let data = |bytes: &[u8]| Value::String(BASE64.encode(bytes));
        let good =
            json!({ "files": { "SKILL.md": data(b"---\nname: x\n---\nDo.\n"), "bin/a": data(&[0, 255]) } });
        let files = unpack("x", &good).unwrap();
        assert_eq!(files["bin/a"], [0, 255]);
        assert_eq!(hash(&package(&files)), hash(&good), "packed again, it is the same content");
        let refused = |content: Value| unpack("x", &content).unwrap_err().to_string();
        let skill = data(b"x");
        for path in ["../x", "/abs", "C:\\x", "a/../../b", "a\\b", "a//b", ""] {
            let said = refused(json!({ "files": { "SKILL.md": skill, path: skill } }));
            assert!(said.contains("not a place inside a skill's folder"), "{path}: {said}");
        }
        assert!(refused(json!({ "files": { "notes.md": skill } })).contains("no SKILL.md"));
        assert!(refused(json!({ "files": { "SKILL.md": "not base64!" } })).contains("came in a form"));
        assert!(refused(json!({ "files": ["SKILL.md"] })).contains("came in a form"));
        assert!(refused(json!("text")).contains("came in a form"));
        let many: Map<String, Value> = (0..=SKILL_FILES_MAX)
            .map(|n| (if n == 0 { SKILL_FILE.to_string() } else { format!("f{n}") }, skill.clone()))
            .collect();
        assert!(refused(json!({ "files": many })).contains("at most 200 files"));
        let half = data(&vec![7u8; BYTES_MAX as usize / 2 + 1]);
        assert!(refused(json!({ "files": { "SKILL.md": half, "more": half } })).contains("too big"));
        let whole = data(&vec![7u8; BYTES_MAX as usize]);
        assert!(unpack("x", &json!({ "files": { "SKILL.md": whole } })).is_ok(), "1 MiB is still fine");
    }

    #[tokio::test]
    async fn local_setting_overrides_omit_from_list_and_ignore_incoming_apply() {
        let scratch = std::env::temp_dir().join(format!("octet-shared-overrides-{}", octet_core::new_id()));
        let paths = Paths::at(&scratch);
        paths.ensure().unwrap();
        let (inbox, mut rx) = mpsc::unbounded_channel();
        let mut engine = Engine::load(paths, inbox).unwrap();

        // Set finish_sound=false (non-default) and mark it as a local override;
        // set enter_steers=true (non-default, NOT overridden).
        let mut s = engine.settings.clone();
        s.finish_sound = false;
        s.enter_steers = true;
        s.local_setting_overrides.insert("finish_sound".into());
        s.local_setting_overrides.insert("not_a_real_setting".into());
        engine.save_settings(s, true).unwrap();

        // Unknown setting names were sanitized out.
        assert!(engine.settings.local_setting_overrides.contains("finish_sound"));
        assert!(!engine.settings.local_setting_overrides.contains("not_a_real_setting"));

        // Overridden setting is omitted from state_list and state_read; non-overridden is present.
        let listed = engine.state_list();
        assert!(!listed.iter().any(|(k, n, _)| *k == SETTING && n == "finish_sound"));
        assert!(listed.iter().any(|(k, n, _)| *k == SETTING && n == "enter_steers"));
        assert!(engine.state_read(SETTING, "finish_sound").is_none());
        assert!(engine.state_read(SETTING, "enter_steers").is_some());

        // `shared_list` emits an unfit entry (empty hash) for the overridden setting
        // so Connect's link leaves it alone instead of treating it as a deletion.
        let (ui_tx, mut ui_rx) = mpsc::unbounded_channel();
        engine.uis.insert(1, Ui { tx: ui_tx, subscriptions: HashSet::new(), background: false });
        assert!(engine.shared_list(Reply { conn: 1, id: 7, token: 0 }).unwrap().is_none());
        let Some(Msg::Then(finish)) = rx.recv().await else {
            panic!("expected off-loop Msg::Then from shared_list");
        };
        finish(&mut engine);
        let mut list_items = None;
        while let Ok(raw) = ui_rx.try_recv() {
            if let Ok(EngineFrame::Response { id: 7, ok: Some(Response::SharedList { items }), .. }) =
                serde_json::from_str::<EngineFrame>(&raw)
            {
                list_items = Some(items);
            }
        }
        let list_items = list_items.expect("expected SharedList response");
        let overridden_entry = list_items
            .iter()
            .find(|entry| entry.kind == SETTING && entry.name == "finish_sound")
            .expect("overridden setting must be listed as unfit in SharedList");
        assert_eq!(overridden_entry.hash, "");
        assert_eq!(overridden_entry.unfit.as_deref(), Some("kept different on this computer"));
        let synced_entry = list_items
            .iter()
            .find(|entry| entry.kind == SETTING && entry.name == "enter_steers")
            .expect("non-overridden setting present in SharedList");
        assert!(synced_entry.unfit.is_none() && !synced_entry.hash.is_empty());

        // Incoming SharedApply for finish_sound is silently skipped (local value preserved),
        // while non-overridden keep_awake and github_owner_rules apply normally,
        // and local_setting_overrides itself is refused.
        let items = vec![
            (
                0,
                SharedItem {
                    kind: SETTING.into(),
                    name: "finish_sound".into(),
                    hash: None,
                    content: Some(json!(true)),
                    was: None,
                },
            ),
            (
                1,
                SharedItem {
                    kind: SETTING.into(),
                    name: "keep_awake".into(),
                    hash: None,
                    content: Some(json!(false)),
                    was: None,
                },
            ),
            (
                2,
                SharedItem {
                    kind: SETTING.into(),
                    name: "github_owner_rules".into(),
                    hash: None,
                    content: Some(json!({ "Acme": "gh-work" })),
                    was: None,
                },
            ),
            (
                3,
                SharedItem {
                    kind: SETTING.into(),
                    name: "local_setting_overrides".into(),
                    hash: None,
                    content: Some(json!(["keep_awake"])),
                    was: None,
                },
            ),
        ];
        let (failed, told) = engine.state_apply(items);
        assert!(told);
        assert_eq!(failed.len(), 1, "only local_setting_overrides should be refused: {failed:?}");
        assert_eq!(failed[0].0, 3);
        assert_eq!(failed[0].1.name, "local_setting_overrides");
        assert!(!engine.settings.finish_sound, "overridden setting must not be overwritten");
        assert!(!engine.settings.keep_awake, "non-overridden setting synced normally");
        assert_eq!(
            engine.settings.github_owner_rules.get("acme").map(String::as_str),
            Some("gh-work"),
            "github_owner_rules synced and normalized to lowercase"
        );

        drop(engine);
        let _ = std::fs::remove_dir_all(&scratch);
    }
}
