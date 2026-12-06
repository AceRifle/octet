//! Changing, adding and removing agents, skills and commands (capability
//! `library_edit`).
//!
//! What Octet comes with is only the starting set. A change is always
//! written as the person's own file in the Octet home (`<home>/agents/x.md`,
//! `<home>/skills/x/SKILL.md`, `<home>/commands/x.md`), which already wins
//! over Octet's own of the same name; nothing is ever written into the
//! program's folder or into a project. Removing one of Octet's own records
//! its name in `Settings::removed_builtins`, which the loaders leave out.
//! A project's own files are the project's: they are read here, never
//! changed.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Result};
use octet_core::model::{LibraryAgent, LibraryItem, LibraryKind, RemovedBuiltins};
use octet_core::paths::Paths;
use octet_core::proto::Settings;

use crate::agents;
use crate::skills::{self, Source, FILE_LIMIT};

/// The refusal for a name that does not follow the rule.
pub const BAD_NAME: &str = "A name has only small letters, digits and dashes.";
/// The refusal for removing a project's own.
pub const PROJECT_ITEM: &str = "This one belongs to the project: remove its file there.";
/// The longest name.
pub const NAME_LIMIT: usize = 64;

/// The refusal for a name the kind already has.
pub fn taken(kind: LibraryKind) -> String {
    format!("Another {} already has this name.", kind.word())
}

fn missing(kind: LibraryKind, name: &str) -> String {
    format!("There is no {} called \"{name}\".", kind.word())
}

/// Whether a name may be given to a new or renamed item: small letters,
/// digits and dashes, 1–64 long, not starting or ending with a dash.
pub fn good_name(name: &str) -> bool {
    (1..=NAME_LIMIT).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-')
}

/// The same name, however it is written (`Code_Review`, `code review`,
/// `code-review`).
fn same(a: &str, b: &str) -> bool {
    agents::same(a, b)
}

/// Octet's own of a name, as it is shipped: its name and its file's text.
fn shipped(kind: LibraryKind, name: &str) -> Option<(&'static str, &'static str)> {
    let list: &[(&str, &str)] = match kind {
        LibraryKind::Agent => &agents::BUILTIN,
        LibraryKind::Skill => &skills::BUILTIN_SKILLS,
        LibraryKind::Command => &skills::BUILTIN_COMMANDS,
    };
    list.iter().find(|(builtin, _)| same(builtin, name)).copied()
}

/// Whether Octet comes with one of this name (removed or not).
pub fn is_builtin(kind: LibraryKind, name: &str) -> bool {
    shipped(kind, name).is_some()
}

/// Octet's own of a name when the person has not removed it.
fn offered(kind: LibraryKind, removed: &RemovedBuiltins, name: &str) -> Option<(&'static str, &'static str)> {
    shipped(kind, name).filter(|(builtin, _)| !removed.of(kind).iter().any(|gone| same(gone, builtin)))
}

/// One item as the lists have it.
struct Entry {
    name: String,
    description: String,
    body: String,
    source: Source,
    agent: Option<LibraryAgent>,
}

/// Every item of a kind a thread in `project` would be offered, as the
/// loaders give them.
fn entries(
    kind: LibraryKind,
    paths: &Paths,
    user_home: Option<&Path>,
    removed: &RemovedBuiltins,
    project: Option<&Path>,
) -> Vec<Entry> {
    match kind {
        LibraryKind::Agent => agents::load(project, &paths.agents_dir(), &removed.agents)
            .into_iter()
            .map(|agent| Entry {
                agent: Some(LibraryAgent {
                    model: agent.model.clone(),
                    effort: agent.effort.clone(),
                    read_only: agent.read_only,
                }),
                name: agent.name,
                description: agent.description,
                body: agent.instructions,
                source: agent.source,
            })
            .collect(),
        LibraryKind::Skill => skills::load(project, &paths.skills_dir(), &removed.skills)
            .into_iter()
            .map(|skill| Entry {
                name: skill.name,
                description: skill.description,
                body: skill.body,
                source: skill.source,
                agent: None,
            })
            .collect(),
        LibraryKind::Command => {
            skills::load_commands(project, &paths.commands_dir(), user_home, &removed.commands)
                .into_iter()
                .map(|command| Entry {
                    name: command.name,
                    description: command.description,
                    body: command.body,
                    source: command.source,
                    agent: None,
                })
                .collect()
        }
    }
}

fn item(kind: LibraryKind, entry: Entry) -> LibraryItem {
    let builtin = is_builtin(kind, &entry.name);
    LibraryItem {
        kind,
        builtin,
        changed: builtin && entry.source == Source::User,
        name: entry.name,
        description: entry.description,
        body: entry.body,
        source: entry.source.label().to_string(),
        agent: entry.agent,
    }
}

/// One agent, skill or command as a thread in `project` (none: outside
/// any project) would be offered it.
pub fn read(
    paths: &Paths,
    user_home: Option<&Path>,
    removed: &RemovedBuiltins,
    kind: LibraryKind,
    name: &str,
    project: Option<&Path>,
) -> Result<LibraryItem> {
    let name = name.trim();
    entries(kind, paths, user_home, removed, project)
        .into_iter()
        .find(|entry| same(&entry.name, name))
        .map(|entry| item(kind, entry))
        .ok_or_else(|| anyhow!(missing(kind, name)))
}

// ───────────────────────── the person's own files ─────────────────────────

/// One of the person's own files in the Octet home.
struct Own {
    /// The name it gives itself.
    name: String,
    /// What goes when it goes: the file, or a skill's folder.
    place: PathBuf,
    /// The file that is read and written.
    file: PathBuf,
}

fn own_dir(kind: LibraryKind, paths: &Paths) -> PathBuf {
    match kind {
        LibraryKind::Agent => paths.agents_dir(),
        LibraryKind::Skill => paths.skills_dir(),
        LibraryKind::Command => paths.commands_dir(),
    }
}

/// Where a new item of a name goes: (what goes when it goes, the file).
fn new_place(kind: LibraryKind, paths: &Paths, name: &str) -> (PathBuf, PathBuf) {
    let dir = own_dir(kind, paths);
    match kind {
        LibraryKind::Skill => (dir.join(name), dir.join(name).join("SKILL.md")),
        LibraryKind::Agent | LibraryKind::Command => {
            let file = dir.join(format!("{name}.md"));
            (file.clone(), file)
        }
    }
}

/// The person's own items of a kind in the Octet home, read as the loaders
/// read them (a file that cannot be understood is passed over).
fn own(kind: LibraryKind, paths: &Paths) -> Vec<Own> {
    let dir = own_dir(kind, paths);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let markdown = |path: &Path| path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("md"));
    entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter_map(|path| {
            let stem = path.file_stem()?.to_str()?.to_string();
            match kind {
                LibraryKind::Agent => {
                    if !markdown(&path) {
                        return None;
                    }
                    let text = std::fs::read_to_string(&path).ok()?;
                    let agent = agents::parse(&stem, &text, Source::User)?;
                    Some(Own { name: agent.name, place: path.clone(), file: path })
                }
                LibraryKind::Skill => {
                    let folder = path.file_name()?.to_str()?.to_string();
                    let file = path.join("SKILL.md");
                    let skill =
                        skills::parse_skill(&folder, &skills::read_capped(&file)?, Source::User, None)?;
                    Some(Own { name: skill.name, place: path, file })
                }
                LibraryKind::Command => {
                    if !markdown(&path) {
                        return None;
                    }
                    let command = skills::parse_command(&stem, &skills::read_capped(&path)?, Source::User)?;
                    Some(Own { name: command.name, place: path.clone(), file: path })
                }
            }
        })
        .collect()
}

/// A command of this name in Codex's prompts folder, which Octet reads as
/// the person's own but does not change.
fn codex_prompt(user_home: Option<&Path>, name: &str) -> Option<PathBuf> {
    let dir = user_home?.join(".codex").join("prompts");
    std::fs::read_dir(&dir).ok()?.filter_map(|entry| entry.ok()).map(|entry| entry.path()).find(|path| {
        path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
            && path.file_stem().and_then(|stem| stem.to_str()).is_some_and(|stem| same(stem, name))
    })
}

/// Remove one of the person's own: the file, or a skill's whole folder —
/// only a real folder directly inside the Octet home's skills folder,
/// never through a link.
fn remove_own(kind: LibraryKind, paths: &Paths, own: &Own) -> Result<()> {
    let gone = |err: std::io::Error| anyhow!("Octet could not remove {}: {err}", own.place.display());
    match kind {
        LibraryKind::Agent | LibraryKind::Command => match std::fs::remove_file(&own.place) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(gone(err)),
        },
        LibraryKind::Skill => {
            let skills_dir = paths.skills_dir();
            let refuse = || {
                anyhow!(
                    "Octet removes only a skill's own folder inside {}; remove {} yourself.",
                    skills_dir.display(),
                    own.place.display()
                )
            };
            if own.place.parent() != Some(skills_dir.as_path()) {
                return Err(refuse());
            }
            let file_type = std::fs::symlink_metadata(&own.place).map_err(gone)?.file_type();
            if file_type.is_symlink() || !file_type.is_dir() {
                return Err(refuse());
            }
            let (Ok(real), Ok(real_dir)) = (own.place.canonicalize(), skills_dir.canonicalize()) else {
                return Err(refuse());
            };
            if real.parent() != Some(real_dir.as_path()) {
                return Err(refuse());
            }
            std::fs::remove_dir_all(&own.place).map_err(gone)
        }
    }
}

/// Whether two paths are the same file or folder (on Windows, `Notes.md`
/// and `notes.md` are).
fn same_place(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Write a file whole or not at all: a file beside it first, then put in
/// its place.
fn write_whole(file: &Path, text: &str) -> Result<()> {
    let folder = file.parent().ok_or_else(|| anyhow!("{} is not in a folder.", file.display()))?;
    std::fs::create_dir_all(folder)
        .map_err(|err| anyhow!("Octet could not make {}: {err}", folder.display()))?;
    let name = file.file_name().and_then(|name| name.to_str()).unwrap_or("item");
    let beside = folder.join(format!(".{name}.saving"));
    let written = std::fs::write(&beside, text).and_then(|()| std::fs::rename(&beside, file));
    if let Err(err) = written {
        let _ = std::fs::remove_file(&beside);
        bail!("Octet could not save {}: {err}", file.display());
    }
    Ok(())
}

// ───────────────────────── the file's header ─────────────────────────

/// The header keys Octet shows for a kind, each with the other spellings
/// it reads. Every other key is kept as it is.
fn shown(kind: LibraryKind) -> &'static [&'static [&'static str]] {
    match kind {
        LibraryKind::Agent => &[
            &["name"],
            &["description"],
            &["model"],
            &["effort", "reasoning_effort", "reasoning-effort"],
            &["sandbox", "access"],
        ],
        LibraryKind::Skill => &[&["name"], &["description"]],
        LibraryKind::Command => &[&["description"]],
    }
}

/// One line, however it was typed.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A value as it is written in a header, quoted when it would otherwise
/// be read differently.
fn header_value(value: &str) -> String {
    let plain = !value
        .starts_with(['"', '\'', '[', '{', '>', '|', '*', '&', '!', '%', '@', '`', '#', '-', '?'])
        && !value.ends_with([':', ']'])
        && !value.contains(" #")
        && !value.contains(": ");
    if plain {
        value.to_string()
    } else if !value.contains('\'') {
        format!("'{value}'")
    } else {
        format!("\"{value}\"")
    }
}

/// The file's text with the shown keys set to `values` (in the order of
/// [`shown`]; `None` leaves a key out), every other key kept where it was,
/// and `body` after the header. `drop_tools`: an agent's `tools` list goes
/// too (it would make the agent read-only).
fn compose(kind: LibraryKind, base: &str, values: &[Option<String>], drop_tools: bool, body: &str) -> String {
    let newline = if base.contains("\r\n") { "\r\n" } else { "\n" };
    let base = base.trim_start_matches('\u{feff}');
    let mut header: Vec<&str> = Vec::new();
    if base.trim_start().starts_with("---") {
        let mut lines = base.lines();
        for line in lines.by_ref() {
            if line.trim() == "---" {
                break;
            }
        }
        for line in lines.by_ref() {
            if line.trim() == "---" {
                break;
            }
            header.push(line);
        }
    }
    let keys = shown(kind);
    let mut placed = vec![false; keys.len()];
    let mut out: Vec<String> = Vec::new();
    // Lines that continue a key that was replaced or left out go with it.
    let mut skipping = false;
    for line in header {
        if line.starts_with([' ', '\t']) {
            if !skipping {
                out.push(line.to_string());
            }
            continue;
        }
        skipping = false;
        if let Some((written, _)) = line.split_once(':') {
            let key = written.trim().to_lowercase();
            if let Some(at) = keys.iter().position(|names| names.contains(&key.as_str())) {
                skipping = true;
                if !placed[at] {
                    placed[at] = true;
                    if let Some(value) = &values[at] {
                        out.push(format!("{}: {}", written.trim(), header_value(value)));
                    }
                }
                continue;
            }
            if key == "tools" && drop_tools {
                skipping = true;
                continue;
            }
        }
        out.push(line.to_string());
    }
    for (at, names) in keys.iter().enumerate() {
        if let (false, Some(value)) = (placed[at], &values[at]) {
            out.push(format!("{}: {}", names[0], header_value(value)));
        }
    }
    let body = body.replace("\r\n", "\n").replace('\n', newline);
    if out.is_empty() && !body.starts_with("---") {
        return format!("{body}{newline}");
    }
    let mut text = format!("---{newline}");
    for line in out {
        text.push_str(&line);
        text.push_str(newline);
    }
    text.push_str(&format!("---{newline}{body}{newline}"));
    text
}

// ───────────────────────── requests ─────────────────────────

/// What `Request::LibrarySave` asks.
#[derive(Clone, Debug)]
pub struct Save<'a> {
    pub kind: LibraryKind,
    pub name: &'a str,
    pub was: Option<&'a str>,
    pub new: bool,
    pub description: &'a str,
    pub body: &'a str,
    pub agent: Option<&'a LibraryAgent>,
}

/// Write the person's own agent, skill or command, and bring `settings`
/// in line (a renamed one of Octet's own is recorded as removed, a removed
/// name taken anew is forgotten, choices made for the old name follow it).
/// Answers the item as saved, outside any project.
pub fn save(
    paths: &Paths,
    user_home: Option<&Path>,
    settings: &mut Settings,
    ask: Save,
) -> Result<LibraryItem> {
    let kind = ask.kind;
    let name = ask.name.trim();
    let body = ask.body.trim();
    if name.is_empty() {
        bail!("Give the {} a name.", kind.word());
    }
    if body.is_empty() {
        bail!("Write its instructions.");
    }
    let removed = settings.removed_builtins.clone();
    let owns = own(kind, paths);
    let own_of = |name: &str| owns.iter().find(|own| same(&own.name, name));
    let renaming = ask.was.map(str::trim).filter(|was| !was.is_empty() && !same(was, name));
    let here = own_of(name);
    let fresh = ask.new || renaming.is_some() || (here.is_none() && offered(kind, &removed, name).is_none());
    if fresh && !good_name(name) {
        bail!(BAD_NAME);
    }
    if (ask.new || renaming.is_some()) && (here.is_some() || offered(kind, &removed, name).is_some()) {
        bail!(taken(kind));
    }

    // What the file is written over (its other keys are kept), where it
    // goes, what it moves from, and whether it is written where the
    // person's own already is.
    let read_text = |file: &Path| {
        std::fs::read_to_string(file).map_err(|err| anyhow!("Octet could not read {}: {err}", file.display()))
    };
    let (base, from, place, file, in_place) = match (renaming, here) {
        (Some(was), _) => {
            let was_own = own_of(was);
            let base = match (was_own, offered(kind, &removed, was)) {
                (Some(own), _) => read_text(&own.file)?,
                (None, Some((_, text))) => text.to_string(),
                (None, None) => bail!(missing(kind, was)),
            };
            let (place, file) = new_place(kind, paths, name);
            match was_own {
                // Its file or folder is called by the new name already (as
                // `Notes.md` for `notes`): it is written where it is.
                Some(own) if same_place(&own.place, &place) => {
                    (base, None, own.place.clone(), own.file.clone(), true)
                }
                _ => (base, was_own.map(|own| own.place.clone()), place, file, false),
            }
        }
        (None, Some(own)) => (read_text(&own.file)?, None, own.place.clone(), own.file.clone(), true),
        (None, None) => {
            let base = offered(kind, &removed, name).map(|(_, text)| text).unwrap_or_default().to_string();
            let (place, file) = new_place(kind, paths, name);
            (base, None, place, file, false)
        }
    };
    if !in_place && std::fs::symlink_metadata(&place).is_ok() {
        bail!("There is already a file or folder at {}. Move it away, then save again.", place.display());
    }

    // The header's values as the person set them.
    let description = Some(one_line(ask.description)).filter(|text| !text.is_empty());
    let before = agents::parse(name, &base, Source::User);
    let agent = match (kind, ask.agent) {
        (LibraryKind::Agent, Some(agent)) => Some(agent.clone()),
        (LibraryKind::Agent, None) => {
            Some(before.as_ref().map_or_else(LibraryAgent::default, |agent| LibraryAgent {
                model: agent.model.clone(),
                effort: agent.effort.clone(),
                read_only: agent.read_only,
            }))
        }
        _ => None,
    };
    let values: Vec<Option<String>> = match (&agent, kind) {
        (Some(agent), _) => {
            let set =
                |value: &Option<String>| value.as_deref().map(one_line).filter(|value| !value.is_empty());
            vec![
                Some(name.to_string()),
                description,
                set(&agent.model),
                set(&agent.effort).map(|effort| effort.to_lowercase()),
                agent.read_only.then(|| "read-only".to_string()),
            ]
        }
        (None, LibraryKind::Skill) => vec![Some(name.to_string()), description],
        (None, _) => vec![description],
    };
    let wanted_read_only = agent.as_ref().is_some_and(|agent| agent.read_only);
    let mut text = compose(kind, &base, &values, false, body);
    if kind == LibraryKind::Agent
        && !wanted_read_only
        && agents::parse(name, &text, Source::User).is_some_and(|agent| agent.read_only)
    {
        // A `tools` list without a writing tool would keep it read-only.
        text = compose(kind, &base, &values, true, body);
    }
    if text.len() > FILE_LIMIT {
        bail!(
            "This {} is too long: Octet reads at most 64 KiB of it. Make its instructions shorter.",
            kind.word()
        );
    }
    let reads_back = match kind {
        LibraryKind::Agent => {
            agents::parse(name, &text, Source::User).is_some_and(|agent| same(&agent.name, name))
        }
        LibraryKind::Skill => {
            skills::parse_skill(name, &text, Source::User, None).is_some_and(|skill| same(&skill.name, name))
        }
        LibraryKind::Command => skills::parse_command(name, &text, Source::User).is_some(),
    };
    if !reads_back {
        bail!("Octet could not write this {} so that it reads back the same.", kind.word());
    }

    // The files.
    match (&from, kind) {
        (Some(old), LibraryKind::Skill) => {
            std::fs::rename(old, &place).map_err(|err| {
                anyhow!("Octet could not rename {} to {}: {err}", old.display(), place.display())
            })?;
            write_whole(&file, &text)?;
        }
        (Some(old), _) => {
            write_whole(&file, &text)?;
            if let Err(err) = std::fs::remove_file(old) {
                if err.kind() != std::io::ErrorKind::NotFound {
                    bail!(
                        "The {} was saved, but Octet could not remove {}: {err}",
                        kind.word(),
                        old.display()
                    );
                }
            }
        }
        (None, _) => write_whole(&file, &text)?,
    }

    // The settings.
    if let Some(was) = renaming {
        if let Some((builtin, _)) = offered(kind, &removed, was) {
            settings.removed_builtins.of_mut(kind).insert(builtin.to_string());
        }
        match kind {
            LibraryKind::Agent => {
                if let Some(key) = settings.agent_models.keys().find(|key| same(key, was)).cloned() {
                    if let Some(model) = settings.agent_models.remove(&key) {
                        settings.agent_models.insert(name.to_string(), model);
                    }
                }
            }
            LibraryKind::Skill => {
                if let Some(key) = settings.disabled_skills.iter().find(|key| same(key, was)).cloned() {
                    settings.disabled_skills.remove(&key);
                    settings.disabled_skills.insert(name.to_string());
                }
            }
            LibraryKind::Command => {}
        }
    }
    // One of Octet's own that was removed, whose name is taken anew: the
    // removal is forgotten and the new one counts as that one, changed.
    settings.removed_builtins.of_mut(kind).retain(|gone| !same(gone, name));

    read(paths, user_home, &settings.removed_builtins, kind, name, None)
}

/// Remove an agent, skill or command: the person's own file goes, and one
/// of Octet's own of the name is recorded as removed, and the choices made
/// for the name go with it (an agent's model in `agent_models`, a skill's
/// switch in `disabled_skills`), so that a later one of that name starts
/// afresh. `project`: the folder the person looks from, where a project's
/// own is refused.
pub fn delete(
    paths: &Paths,
    user_home: Option<&Path>,
    settings: &mut Settings,
    kind: LibraryKind,
    name: &str,
    project: Option<&Path>,
) -> Result<()> {
    let name = name.trim();
    if let Some(project) = project {
        let seen = entries(kind, paths, user_home, &settings.removed_builtins, Some(project));
        if seen.iter().any(|entry| same(&entry.name, name) && entry.source == Source::Project) {
            bail!(PROJECT_ITEM);
        }
    }
    let owns = own(kind, paths);
    let mine = owns.iter().find(|own| same(&own.name, name));
    let builtin = offered(kind, &settings.removed_builtins, name);
    if mine.is_none() && builtin.is_none() {
        if kind == LibraryKind::Command {
            if let Some(file) = codex_prompt(user_home, name) {
                bail!("This one is in Codex's prompts folder: remove its file there ({}).", file.display());
            }
        }
        bail!(missing(kind, name));
    }
    if let Some(own) = mine {
        remove_own(kind, paths, own)?;
    }
    if let Some((builtin, _)) = shipped(kind, name) {
        settings.removed_builtins.of_mut(kind).insert(builtin.to_string());
    }
    match kind {
        LibraryKind::Agent => settings.agent_models.retain(|agent, _| !same(agent, name)),
        LibraryKind::Skill => settings.disabled_skills.retain(|skill| !same(skill, name)),
        LibraryKind::Command => {}
    }
    Ok(())
}

/// Bring back Octet's own: with a name, that one as Octet comes with it
/// (the person's file of the name goes); without, every removed one of the
/// kind (changed ones stay changed).
pub fn restore(paths: &Paths, settings: &mut Settings, kind: LibraryKind, name: Option<&str>) -> Result<()> {
    let Some(name) = name.map(str::trim) else {
        settings.removed_builtins.of_mut(kind).clear();
        return Ok(());
    };
    let Some((builtin, _)) = shipped(kind, name) else {
        bail!("Octet does not come with a {} called \"{name}\".", kind.word());
    };
    if let Some(own) = own(kind, paths).iter().find(|own| same(&own.name, builtin)) {
        remove_own(kind, paths, own)?;
    }
    settings.removed_builtins.of_mut(kind).retain(|gone| !same(gone, builtin));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> (PathBuf, Paths) {
        let dir = std::env::temp_dir().join(format!("octet-library-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let paths = Paths::at(dir.join("home"));
        (dir, paths)
    }

    fn ask<'a>(kind: LibraryKind, name: &'a str, body: &'a str) -> Save<'a> {
        Save { kind, name, was: None, new: false, description: "", body, agent: None }
    }

    #[test]
    fn the_name_rule() {
        for good in ["a", "code-reviewer", "x2", "a--b", &"a".repeat(64)] {
            assert!(good_name(good), "{good}");
        }
        for bad in ["", "-a", "a-", "Code", "a_b", "a b", "a.md", "ä", "../x", &"a".repeat(65)] {
            assert!(!good_name(bad), "{bad}");
        }
    }

    #[test]
    fn the_header_keeps_what_octet_does_not_show() {
        let base = "---\nname: old\nlicense: MIT\ndescription: >\n  two\n  lines\nmetadata:\n  owner: me\nreasoning_effort: low\n---\nOld body.\n";
        let values = vec![
            Some("new".to_string()),
            Some("Checks: everything".to_string()),
            Some("opus".to_string()),
            None,
            Some("read-only".to_string()),
        ];
        let text = compose(LibraryKind::Agent, base, &values, false, "New body.");
        assert_eq!(
            text,
            "---\nname: new\nlicense: MIT\ndescription: 'Checks: everything'\nmetadata:\n  owner: me\nmodel: opus\nsandbox: read-only\n---\nNew body.\n"
        );
        let agent = agents::parse("x", &text, Source::User).unwrap();
        assert_eq!(agent.description, "Checks: everything");
        assert_eq!((agent.model.as_deref(), agent.effort, agent.read_only), (Some("opus"), None, true));

        // A file in CRLF stays in CRLF; a new file gets only what is set.
        let crlf = compose(
            LibraryKind::Command,
            "---\r\nargument-hint: x\r\n---\r\nOld.\r\n",
            &[None],
            false,
            "a\nb",
        );
        assert_eq!(crlf, "---\r\nargument-hint: x\r\n---\r\na\r\nb\r\n");
        assert_eq!(compose(LibraryKind::Command, "", &[None], false, "Do it."), "Do it.\n");
        assert_eq!(compose(LibraryKind::Command, "", &[None], false, "---\nx"), "---\n---\n---\nx\n");
        assert_eq!(
            compose(LibraryKind::Skill, "", &[Some("s".into()), Some("When \"x\" it's".into())], false, "B"),
            "---\nname: s\ndescription: When \"x\" it's\n---\nB\n"
        );
        assert_eq!(header_value("'quoted'"), "\"'quoted'\"");
        assert_eq!(header_value("[a]"), "'[a]'");
    }

    #[test]
    fn changing_one_of_octets_own_and_bringing_it_back() {
        let (dir, paths) = scratch("change");
        let mut settings = Settings::default();
        let none = RemovedBuiltins::default();

        let shipped = read(&paths, None, &none, LibraryKind::Skill, "debug", None).unwrap();
        assert_eq!((shipped.source.as_str(), shipped.builtin, shipped.changed), ("built-in", true, false));
        assert!(!shipped.body.starts_with("---"));

        let changed = save(
            &paths,
            None,
            &mut settings,
            Save { description: "Mine.", ..ask(LibraryKind::Skill, "debug", "My way.") },
        )
        .unwrap();
        assert_eq!((changed.source.as_str(), changed.builtin, changed.changed), ("user", true, true));
        assert_eq!((changed.description.as_str(), changed.body.as_str()), ("Mine.", "My way."));
        assert!(paths.skills_dir().join("debug/SKILL.md").is_file());

        restore(&paths, &mut settings, LibraryKind::Skill, Some("Debug")).unwrap();
        assert!(!paths.skills_dir().join("debug").exists());
        let back = read(&paths, None, &settings.removed_builtins, LibraryKind::Skill, "debug", None).unwrap();
        assert_eq!(back, shipped);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn removing_renaming_and_taking_a_removed_name() {
        let (dir, paths) = scratch("remove");
        let mut settings = Settings::default();
        settings.agent_models.insert("Explorer".into(), "opus".into());

        // Renaming one of Octet's own: the old one is removed.
        let scout = save(
            &paths,
            None,
            &mut settings,
            Save { was: Some("explorer"), ..ask(LibraryKind::Agent, "scout", "Look around.") },
        )
        .unwrap();
        assert_eq!((scout.source.as_str(), scout.builtin, scout.changed), ("user", false, false));
        assert!(scout.agent.as_ref().unwrap().read_only, "the explorer's read-only stays");
        assert!(settings.removed_builtins.agents.contains("explorer"));
        assert_eq!(settings.agent_models.get("scout").map(String::as_str), Some("opus"));
        assert!(!settings.agent_models.contains_key("Explorer"));
        assert!(read(&paths, None, &settings.removed_builtins, LibraryKind::Agent, "explorer", None).is_err());

        // A new one may take the removed name: it counts as Octet's own, changed.
        let taken_back = save(
            &paths,
            None,
            &mut settings,
            Save { new: true, ..ask(LibraryKind::Agent, "explorer", "Mine.") },
        )
        .unwrap();
        assert_eq!((taken_back.builtin, taken_back.changed), (true, true));
        assert!(settings.removed_builtins.is_empty());

        // Names in use are refused for a new one and for a rename.
        for (new, was, name) in
            [(true, None, "planner"), (true, None, "scout"), (false, Some("scout"), "planner")]
        {
            let err =
                save(&paths, None, &mut settings, Save { new, was, ..ask(LibraryKind::Agent, name, "x") })
                    .unwrap_err();
            assert_eq!(err.to_string(), "Another agent already has this name.", "{name}");
        }
        let err =
            save(&paths, None, &mut settings, Save { new: true, ..ask(LibraryKind::Agent, "Big_One", "x") })
                .unwrap_err();
        assert_eq!(err.to_string(), BAD_NAME);

        // Deleting: the person's own goes, Octet's own of the name is removed.
        delete(&paths, None, &mut settings, LibraryKind::Agent, "explorer", None).unwrap();
        assert!(!paths.agents_dir().join("explorer.md").exists());
        assert!(settings.removed_builtins.agents.contains("explorer"));
        delete(&paths, None, &mut settings, LibraryKind::Agent, "scout", None).unwrap();
        assert!(!paths.agents_dir().join("scout.md").exists());
        assert!(delete(&paths, None, &mut settings, LibraryKind::Agent, "scout", None).is_err());
        delete(&paths, None, &mut settings, LibraryKind::Command, "init", None).unwrap();
        assert!(settings.removed_builtins.commands.contains("init"));

        // Back, all of a kind.
        restore(&paths, &mut settings, LibraryKind::Agent, None).unwrap();
        assert!(settings.removed_builtins.agents.is_empty());
        assert!(settings.removed_builtins.commands.contains("init"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deleting_takes_the_choices_made_for_the_name_and_bringing_back_leaves_them() {
        let (dir, paths) = scratch("choices");
        let mut settings = Settings::default();
        for (agent, model) in [("Explorer", "opus"), ("scout", "codex"), ("planner", "gemini")] {
            settings.agent_models.insert(agent.into(), model.into());
        }
        for skill in ["TDD", "my-notes", "plan"] {
            settings.disabled_skills.insert(skill.into());
        }
        save(&paths, None, &mut settings, Save { new: true, ..ask(LibraryKind::Agent, "scout", "Look.") })
            .unwrap();
        save(&paths, None, &mut settings, Save { new: true, ..ask(LibraryKind::Skill, "my-notes", "Note.") })
            .unwrap();

        // The person's own and Octet's own alike; the others stay.
        delete(&paths, None, &mut settings, LibraryKind::Agent, "scout", None).unwrap();
        delete(&paths, None, &mut settings, LibraryKind::Agent, "explorer", None).unwrap();
        assert_eq!(settings.agent_models.keys().collect::<Vec<_>>(), ["planner"]);
        delete(&paths, None, &mut settings, LibraryKind::Skill, "my-notes", None).unwrap();
        delete(&paths, None, &mut settings, LibraryKind::Skill, "tdd", None).unwrap();
        assert_eq!(settings.disabled_skills.iter().collect::<Vec<_>>(), ["plan"]);

        // A later one of a deleted name starts afresh.
        save(&paths, None, &mut settings, Save { new: true, ..ask(LibraryKind::Agent, "scout", "Again.") })
            .unwrap();
        assert!(!settings.agent_models.contains_key("scout"));

        // Bringing back one by name leaves the settings as they are.
        settings.agent_models.insert("explorer".into(), "sonnet".into());
        save(&paths, None, &mut settings, ask(LibraryKind::Skill, "plan", "Mine.")).unwrap();
        let before = (settings.agent_models.clone(), settings.disabled_skills.clone());
        restore(&paths, &mut settings, LibraryKind::Agent, Some("explorer")).unwrap();
        restore(&paths, &mut settings, LibraryKind::Skill, Some("plan")).unwrap();
        assert_eq!((settings.agent_models.clone(), settings.disabled_skills.clone()), before);
        assert!(!paths.skills_dir().join("plan").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_skill_folders_other_files_stay_and_a_project_item_is_refused() {
        let (dir, paths) = scratch("folder");
        let mut settings = Settings::default();
        let folder = paths.skills_dir().join("notes-folder");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("SKILL.md"), "---\nname: notes\nlicense: MIT\n---\nOld.\n").unwrap();
        std::fs::write(folder.join("helper.py"), "print(1)\n").unwrap();

        save(
            &paths,
            None,
            &mut settings,
            Save { was: Some("notes"), ..ask(LibraryKind::Skill, "minutes", "New.") },
        )
        .unwrap();
        let moved = paths.skills_dir().join("minutes");
        assert!(!folder.exists());
        assert_eq!(std::fs::read_to_string(moved.join("helper.py")).unwrap(), "print(1)\n");
        assert_eq!(
            std::fs::read_to_string(moved.join("SKILL.md")).unwrap(),
            "---\nname: minutes\nlicense: MIT\n---\nNew.\n"
        );

        let project = dir.join("project");
        std::fs::create_dir_all(project.join(".octet/skills/minutes")).unwrap();
        std::fs::write(project.join(".octet/skills/minutes/SKILL.md"), "Project minutes.").unwrap();
        let err =
            delete(&paths, None, &mut settings, LibraryKind::Skill, "minutes", Some(&project)).unwrap_err();
        assert_eq!(err.to_string(), PROJECT_ITEM);
        delete(&paths, None, &mut settings, LibraryKind::Skill, "minutes", None).unwrap();
        assert!(!moved.exists());

        // Renamed to the name its file already has: written where it is.
        std::fs::create_dir_all(paths.agents_dir()).unwrap();
        let file = paths.agents_dir().join("sorter.md");
        std::fs::write(&file, "---\nname: tidier\n---\nTidy.\n").unwrap();
        save(
            &paths,
            None,
            &mut settings,
            Save { was: Some("tidier"), ..ask(LibraryKind::Agent, "sorter", "Sort.") },
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "---\nname: sorter\n---\nSort.\n");
        // Something in the way of a new one is never written over.
        std::fs::write(paths.agents_dir().join("broken.md"), "---\nname: broken\nnever closed\n").unwrap();
        let err = save(&paths, None, &mut settings, ask(LibraryKind::Agent, "broken", "x")).unwrap_err();
        assert!(err.to_string().contains("Move it away"), "{err}");
        assert!(std::fs::read_to_string(paths.agents_dir().join("broken.md"))
            .unwrap()
            .contains("never closed"));

        let long = "x".repeat(FILE_LIMIT + 1);
        let err = save(&paths, None, &mut settings, ask(LibraryKind::Skill, "huge", &long)).unwrap_err();
        assert!(err.to_string().contains("too long"), "{err}");
        assert!(!paths.skills_dir().join("huge").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
