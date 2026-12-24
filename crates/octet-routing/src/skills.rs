//! Skills, the user's own `/commands`, the house rules and a project's
//! memory: text that Octet itself hands to whichever AI a thread runs on,
//! so that none of it depends on what a vendor supports.
//!
//! A skill is a folder with a `SKILL.md` in it:
//!
//! ```markdown
//! ---
//! name: debug
//! description: Find and fix the real cause of a failure
//! ---
//! Work through the five stages in order…
//! ```
//!
//! The AI is told the names and descriptions and loads the instructions
//! when it does that kind of work. A `/command` is a single markdown file
//! whose text is sent in place of what the user typed.

use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};

pub use crate::agents::Source;
use crate::frontmatter;

/// No file handed to an AI is larger than this; what is beyond is left out.
pub const FILE_LIMIT: usize = 64 * 1024;
const CUT_NOTE: &str = "\n\n[Octet] The rest of this file was left out: it is larger than 64 KiB.";
/// The longest description made from the first line of a file.
const DESCRIPTION_LIMIT: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skill {
    pub name: String,
    pub description: String,
    /// The instructions the AI gets when it loads the skill.
    pub body: String,
    pub source: Source,
    /// The file it was read from; `None` for a built-in.
    pub path: Option<PathBuf>,
}

/// Something the user can type as `/name`: its text is what the AI is sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub name: String,
    pub description: String,
    pub body: String,
    pub source: Source,
}

pub(crate) const BUILTIN_SKILLS: [(&str, &str); 10] = [
    ("brainstorm", include_str!("../../../builtin/skills/brainstorm/SKILL.md")),
    ("create-skill", include_str!("../../../builtin/skills/create-skill/SKILL.md")),
    ("debug", include_str!("../../../builtin/skills/debug/SKILL.md")),
    ("docs", include_str!("../../../builtin/skills/docs/SKILL.md")),
    ("frontend-design", include_str!("../../../builtin/skills/frontend-design/SKILL.md")),
    ("plan", include_str!("../../../builtin/skills/plan/SKILL.md")),
    ("review", include_str!("../../../builtin/skills/review/SKILL.md")),
    ("ship", include_str!("../../../builtin/skills/ship/SKILL.md")),
    ("tdd", include_str!("../../../builtin/skills/tdd/SKILL.md")),
    ("verify", include_str!("../../../builtin/skills/verify/SKILL.md")),
];

pub(crate) const BUILTIN_COMMANDS: [(&str, &str); 2] = [
    ("init", include_str!("../../../builtin/commands/init.md")),
    ("swarm", include_str!("../../../builtin/commands/swarm.md")),
];

/// The working rules every AI is given unless the user wrote their own.
pub const HOUSE_RULES: &str = include_str!("../../../builtin/house-rules.md");

/// Read a text file, at most [`FILE_LIMIT`] of it. `None` when it is not
/// there or is not text.
pub fn read_capped(path: &Path) -> Option<String> {
    let mut bytes = Vec::new();
    std::fs::File::open(path).ok()?.take(FILE_LIMIT as u64 + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() <= FILE_LIMIT {
        return String::from_utf8(bytes).ok();
    }
    // Cut where a character ends, so that what is left is still text.
    let mut end = FILE_LIMIT;
    while end > 0 && (bytes[end] & 0b1100_0000) == 0b1000_0000 {
        end -= 1;
    }
    bytes.truncate(end);
    let mut text = String::from_utf8(bytes).ok()?;
    text.push_str(CUT_NOTE);
    Some(text)
}

/// The same name, however it is written (`Code_Review`, `code-review`).
pub fn same(a: &str, b: &str) -> bool {
    let tidy = |name: &str| name.trim().to_lowercase().replace('_', "-");
    tidy(a) == tidy(b)
}

/// Whether a name can be typed as `/name`.
pub(crate) fn typable(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The start of a text, as a description of it.
fn first_line(body: &str) -> String {
    let line = body
        .lines()
        .map(|line| line.trim().trim_start_matches('#').trim())
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let mut short: String = line.chars().take(DESCRIPTION_LIMIT).collect();
    if line.chars().count() > DESCRIPTION_LIMIT {
        short.push('…');
    }
    short
}

// ───────────────────────── skills ─────────────────────────

/// Read one `SKILL.md`. `folder` (the name of the folder it is in) names
/// the skill when the file does not name itself.
pub fn parse_skill(folder: &str, text: &str, source: Source, path: Option<PathBuf>) -> Option<Skill> {
    let file = frontmatter::read(text)?;
    let name = file.field("name").unwrap_or(folder).trim().to_string();
    if name.is_empty() || name.contains(char::is_whitespace) || file.body.is_empty() {
        return None;
    }
    let description = match file.field("description") {
        Some(description) => description.to_string(),
        None => first_line(&file.body),
    };
    Some(Skill { name, description, body: file.body, source, path })
}

pub fn builtin_skills() -> Vec<Skill> {
    BUILTIN_SKILLS.iter().filter_map(|(name, text)| parse_skill(name, text, Source::BuiltIn, None)).collect()
}

/// Whether Octet comes with a skill of this name (removed or not).
pub fn is_builtin_skill(name: &str) -> bool {
    BUILTIN_SKILLS.iter().any(|(builtin, _)| same(builtin, name))
}

/// Whether a name is among `removed`, however either is written.
fn is_removed(removed: &BTreeSet<String>, name: &str) -> bool {
    removed.iter().any(|gone| same(gone, name))
}

fn read_skills(dir: &Path, source: Source) -> Vec<Skill> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<Skill> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter_map(|folder| {
            let name = folder.file_name()?.to_str()?.to_string();
            let file = folder.join("SKILL.md");
            // A file that cannot be read or understood is passed over.
            let text = read_capped(&file)?;
            parse_skill(&name, &text, source, Some(file))
        })
        .collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

/// Where Claude Code's org-synced skills live: `<claude_dir>/skills/synced`,
/// where `<claude_dir>` is `OCTET_CLAUDE_SKILLS_DIR` when set, else
/// `<home>/.claude`. Never written to by Octet.
fn claude_synced_skills_dir() -> Option<PathBuf> {
    if let Some(override_dir) = std::env::var_os("OCTET_CLAUDE_SKILLS_DIR") {
        let path = PathBuf::from(override_dir);
        return (!path.as_os_str().is_empty()).then(|| path.join("skills").join("synced"));
    }
    #[cfg(test)]
    {
        None
    }
    #[cfg(not(test))]
    {
        octet_core::paths::user_home().map(|home| home.join(".claude").join("skills").join("synced"))
    }
}

/// Every skill a thread in `project_dir` can use: the built-ins, then org-synced
/// Claude skills (`~/.claude/skills/synced`, read-only), then the user's own
/// (`user_dir`, normally `~/.octet/skills`), then the project's
/// (`.agents/skills`, `.claude/skills`, `.octet/skills`). A skill replaces
/// an earlier one with the same name. Octet's own that the person removed
/// (`removed`, by name) are left out.
pub fn load(project_dir: Option<&Path>, user_dir: &Path, removed: &BTreeSet<String>) -> Vec<Skill> {
    let synced_dir = claude_synced_skills_dir();
    load_with_synced(project_dir, user_dir, synced_dir.as_deref(), removed)
}

/// Same as [`load`], with an explicit read-only Claude synced skills folder
/// (`<claude_dir>/skills/synced`) for deterministic testing.
pub fn load_with_synced(
    project_dir: Option<&Path>,
    user_dir: &Path,
    claude_synced_dir: Option<&Path>,
    removed: &BTreeSet<String>,
) -> Vec<Skill> {
    let mut skills: Vec<Skill> =
        builtin_skills().into_iter().filter(|skill| !is_removed(removed, &skill.name)).collect();
    let mut layers = Vec::new();
    if let Some(synced) = claude_synced_dir {
        layers.push(read_skills(synced, Source::User));
    }
    layers.push(read_skills(user_dir, Source::User));
    if let Some(project) = project_dir {
        for folder in [".agents", ".claude", ".octet"] {
            layers.push(read_skills(&project.join(folder).join("skills"), Source::Project));
        }
    }
    for skill in layers.into_iter().flatten() {
        match skills.iter_mut().find(|existing| same(&existing.name, &skill.name)) {
            Some(existing) => *existing = skill,
            None => skills.push(skill),
        }
    }
    skills
}

pub fn find<'a>(skills: &'a [Skill], name: &str) -> Option<&'a Skill> {
    skills.iter().find(|skill| same(&skill.name, name))
}

/// Whether the user switched this skill off.
pub fn is_disabled(disabled: &BTreeSet<String>, name: &str) -> bool {
    disabled.iter().any(|off| same(off, name))
}

/// The skills that are switched on.
pub fn enabled<'a>(skills: &'a [Skill], disabled: &BTreeSet<String>) -> Vec<&'a Skill> {
    skills.iter().filter(|skill| !is_disabled(disabled, &skill.name)).collect()
}

impl Skill {
    /// What the AI is sent when the user types `/<skill> <arguments>`.
    pub fn expand(&self, arguments: &str) -> String {
        let arguments = arguments.trim();
        let request = if arguments.is_empty() {
            "The user gave no further request: apply the skill to the work at hand.".to_string()
        } else {
            format!("The request:\n{arguments}")
        };
        format!(
            "Use the \"{}\" skill for this request. Its instructions follow.\n\n{}\n\n{request}",
            self.name, self.body
        )
    }
}

// ───────────────────────── commands ─────────────────────────

/// Read one command file. `name` is the file's name without `.md`.
pub fn parse_command(name: &str, text: &str, source: Source) -> Option<Command> {
    let name = name.trim();
    if !typable(name) {
        return None;
    }
    let file = frontmatter::read(text)?;
    if file.body.is_empty() {
        return None;
    }
    let description = match file.field("description") {
        Some(description) => description.to_string(),
        None => first_line(&file.body),
    };
    Some(Command { name: name.to_string(), description, body: file.body, source })
}

pub fn builtin_commands() -> Vec<Command> {
    BUILTIN_COMMANDS.iter().filter_map(|(name, text)| parse_command(name, text, Source::BuiltIn)).collect()
}

/// Whether Octet comes with a command of this name (removed or not).
pub fn is_builtin_command(name: &str) -> bool {
    BUILTIN_COMMANDS.iter().any(|(builtin, _)| same(builtin, name))
}

fn read_commands(dir: &Path, source: Source) -> Vec<Command> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<Command> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("md")))
        .filter_map(|path| {
            let name = path.file_stem()?.to_str()?.to_string();
            parse_command(&name, &read_capped(&path)?, source)
        })
        .collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

/// Every `/command` a thread in `project_dir` can use: the built-in ones,
/// then the user's (`~/.codex/prompts` under `user_home`, then
/// `octet_dir`, normally `~/.octet/commands`), then the project's
/// (`.claude/commands`, `.octet/commands`). A command replaces an earlier
/// one with the same name. Octet's own that the person removed (`removed`,
/// by name) are left out.
pub fn load_commands(
    project_dir: Option<&Path>,
    octet_dir: &Path,
    user_home: Option<&Path>,
    removed: &BTreeSet<String>,
) -> Vec<Command> {
    let mut commands: Vec<Command> =
        builtin_commands().into_iter().filter(|command| !is_removed(removed, &command.name)).collect();
    let mut layers = Vec::new();
    if let Some(home) = user_home {
        layers.push(read_commands(&home.join(".codex").join("prompts"), Source::User));
    }
    layers.push(read_commands(octet_dir, Source::User));
    if let Some(project) = project_dir {
        for folder in [".claude", ".octet"] {
            layers.push(read_commands(&project.join(folder).join("commands"), Source::Project));
        }
    }
    for command in layers.into_iter().flatten() {
        match commands.iter_mut().find(|existing| same(&existing.name, &command.name)) {
            Some(existing) => *existing = command,
            None => commands.push(command),
        }
    }
    commands
}

pub fn find_command<'a>(commands: &'a [Command], name: &str) -> Option<&'a Command> {
    commands.iter().find(|command| same(&command.name, name))
}

impl Command {
    /// What the AI is sent when the user types `/<command> <arguments>`:
    /// the command's text with the arguments where it says `$ARGUMENTS`,
    /// or after it when it does not say.
    pub fn expand(&self, arguments: &str) -> String {
        let arguments = arguments.trim();
        if self.body.contains("$ARGUMENTS") {
            self.body.replace("$ARGUMENTS", arguments).trim().to_string()
        } else if arguments.is_empty() {
            self.body.clone()
        } else {
            format!("{}\n\n{arguments}", self.body)
        }
    }
}

/// One `/name` token found in a message (leading or inline), with its byte
/// range in the source string and whether it sits at the very start of the
/// trimmed message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlashToken<'a> {
    pub name: &'a str,
    pub start: usize,
    pub end: usize,
    pub at_start: bool,
}

/// Every `/name` mention in `text` (leading or inline), excluding file paths
/// and URLs (`/etc/hosts`, `/debug/more`, `/debug.md`, `https://.../debug`,
/// `src/debug`).
pub fn slash_tokens(text: &str) -> Vec<SlashToken<'_>> {
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut prev: Option<char> = None;
    let mut only_ws = true;
    for (start, ch) in text.char_indices() {
        if ch == '/' && prev.is_none_or(char::is_whitespace) {
            let mut end = start + 1;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'-' || bytes[end] == b'_')
            {
                end += 1;
            }
            if end > start + 1 {
                let next = bytes.get(end).copied();
                let blocked = next == Some(b'/')
                    || (next == Some(b'.') && bytes.get(end + 1).is_some_and(u8::is_ascii_alphanumeric));
                if !blocked {
                    tokens.push(SlashToken { name: &text[start + 1..end], start, end, at_start: only_ws });
                }
            }
        }
        if only_ws && !ch.is_whitespace() {
            only_ws = false;
        }
        prev = Some(ch);
    }
    tokens
}

/// What the AI is sent when a message mentions one or more skills anywhere
/// in the text. Preserves the exact legacy `Skill::expand` format for a
/// single leading skill.
pub fn expand_skills(skills: &[&Skill], text: &str) -> String {
    let trimmed = text.trim();
    match skills {
        [] => trimmed.to_string(),
        [skill] => {
            let repeated = slash_tokens(trimmed).iter().skip(1).any(|token| same(token.name, &skill.name));
            if !repeated {
                if let Some((lead, arguments)) = slash(trimmed) {
                    if same(lead, &skill.name) {
                        return skill.expand(arguments);
                    }
                }
            }
            format!(
                "Use the \"{}\" skill for this request. Its instructions follow.\n\n{}\n\nThe request:\n{trimmed}",
                skill.name, skill.body
            )
        }
        many => {
            let sections: Vec<String> =
                many.iter().map(|skill| format!("## Skill: {}\n\n{}", skill.name, skill.body)).collect();
            format!(
                "Use these skills for this request. Their instructions follow.\n\n{}\n\nThe request:\n{trimmed}",
                sections.join("\n\n")
            )
        }
    }
}

/// `/name the rest` → (`name`, `the rest`), when the text begins with a
/// name that could be a skill or a command. `/etc/hosts is wrong` is not.
pub fn slash(text: &str) -> Option<(&str, &str)> {
    let body = text.strip_prefix('/')?;
    let (name, rest) = match body.find(char::is_whitespace) {
        Some(at) => (&body[..at], &body[at..]),
        None => (body, ""),
    };
    typable(name).then_some((name, rest.trim()))
}

// ───────────────────────── house rules and memory ─────────────────────────

/// The working rules: the user's own (`user_file`, normally
/// `~/.octet/house-rules.md`) when they wrote some, else the built-in ones.
pub fn house_rules(user_file: &Path) -> String {
    match read_capped(user_file).map(|text| text.trim().to_string()) {
        Some(text) if !text.is_empty() => text,
        _ => HOUSE_RULES.trim().to_string(),
    }
}

/// Where a project's memory is kept.
pub fn memory_file(project_dir: &Path) -> PathBuf {
    project_dir.join(".octet").join("memory.md")
}

/// What Octet remembers for a project, when there is anything.
pub fn memory(project_dir: &Path) -> Option<String> {
    let text = read_capped(&memory_file(project_dir))?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// The instruction files a project may have for any AI.
const INSTRUCTION_FILES: [&str; 2] = ["AGENTS.md", "CLAUDE.md"];

/// The ones among them that exist in `project_dir`.
pub fn instruction_files(project_dir: &Path) -> Vec<&'static str> {
    INSTRUCTION_FILES.into_iter().filter(|name| project_dir.join(name).is_file()).collect()
}

/// What goes into the standing instructions of a thread.
#[derive(Default)]
pub struct Standing<'a> {
    pub house_rules: Option<&'a str>,
    pub memory: Option<&'a str>,
    /// The skills the AI can load (none when it has no way to load them).
    pub skills: Vec<&'a Skill>,
    pub instruction_files: Vec<&'a str>,
}

impl Standing<'_> {
    /// The text an AI is given at the start of every fresh session; `None`
    /// when there is nothing to say.
    pub fn text(&self) -> Option<String> {
        let mut parts: Vec<String> = Vec::new();
        if let Some(rules) = self.house_rules.map(str::trim).filter(|rules| !rules.is_empty()) {
            parts.push(rules.to_string());
        }
        if let Some(memory) = self.memory.map(str::trim).filter(|memory| !memory.is_empty()) {
            parts.push(format!(
                "# Project memory\n\nNotes kept for this project from earlier work (the file \
                 `.octet/memory.md`). Treat them as things you already know.\n\n{memory}"
            ));
        }
        if !self.skills.is_empty() {
            let mut list = String::from(
                "# Skills\n\nA skill is a set of instructions for one kind of work. Load a skill by calling \
                 the `skill` tool of the `octet` tool server with its name, and do so before you do the kind \
                 of work it describes.\n",
            );
            for skill in &self.skills {
                list.push_str(&format!("\n- {}: {}", skill.name, skill.description));
            }
            parts.push(list);
        }
        if !self.instruction_files.is_empty() {
            parts.push(format!(
                "This project has instruction files in its top folder: {}. Read them if you have not been \
                 given them.",
                self.instruction_files.join(", ")
            ));
        }
        (!parts.is_empty()).then(|| parts.join("\n\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("octet-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: PathBuf, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn the_built_ins_are_all_there() {
        let skills = builtin_skills();
        let names: Vec<&str> = skills.iter().map(|skill| skill.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "brainstorm",
                "create-skill",
                "debug",
                "docs",
                "frontend-design",
                "plan",
                "review",
                "ship",
                "tdd",
                "verify"
            ]
        );
        for skill in &skills {
            assert!(skill.description.len() > 20, "{} needs a description", skill.name);
            assert!(skill.body.len() > 200, "{} needs instructions", skill.name);
            assert!(!skill.body.starts_with("---"), "{} still has its header", skill.name);
        }
        let commands = builtin_commands();
        assert_eq!(commands.len(), 2);
        assert_eq!(commands[0].name, "init");
        assert_eq!(commands[0].description, "Study this project and write its AGENTS.md");
        let words = commands[0].body.split_whitespace().count();
        assert!((150..=250).contains(&words), "init is {words} words long");
        assert_eq!(commands[1].name, "swarm");
        assert!(commands[1].description.contains("sub-agent"));
        assert!(HOUSE_RULES.contains("House rules"));
        assert!(is_builtin_skill("Create_Skill") && !is_builtin_skill("poem"));
        assert!(is_builtin_command("init") && is_builtin_command("swarm") && !is_builtin_command("debug"));
    }

    #[test]
    fn the_working_rules_leave_sub_agents_to_the_ai() {
        // Point 6 ("Do not start sub-agents unless the user asked.") is
        // gone; saying plainly what could not be done is 6 now, and last.
        assert!(!HOUSE_RULES.to_lowercase().contains("sub-agent"));
        let points: Vec<&str> = HOUSE_RULES
            .lines()
            .filter(|line| line.split_once(". ").is_some_and(|(n, _)| n.parse::<u32>().is_ok()))
            .collect();
        assert_eq!(points.len(), 6, "{points:?}");
        assert!(points[5].starts_with("6. **Say plainly what you could not do or check"), "{}", points[5]);
        let create = builtin_skills().into_iter().find(|skill| skill.name == "create-skill").unwrap();
        assert!(!create.body.contains("only the user decides"), "{}", create.body);
    }

    #[test]
    fn reads_a_skill_file() {
        let named = parse_skill(
            "folder",
            "---\nname: tidy\ndescription: Tidy up\n---\n# Tidy\n\nDo it.",
            Source::User,
            None,
        )
        .unwrap();
        assert_eq!((named.name.as_str(), named.description.as_str()), ("tidy", "Tidy up"));
        assert_eq!(named.body, "# Tidy\n\nDo it.");

        // Without a name it is called after its folder; without a
        // description its first line stands in.
        let bare = parse_skill(
            "from-folder",
            "---\nlicense: MIT\n---\n\n# Sweep the floor\n\nNow.",
            Source::User,
            None,
        )
        .unwrap();
        assert_eq!((bare.name.as_str(), bare.description.as_str()), ("from-folder", "Sweep the floor"));
        let plain = parse_skill("plain", "No header at all.", Source::User, None).unwrap();
        assert_eq!((plain.name.as_str(), plain.body.as_str()), ("plain", "No header at all."));

        assert!(parse_skill("x", "---\nname: x\nnever closed", Source::User, None).is_none());
        assert!(parse_skill("x", "---\nname: two words\n---\nBody", Source::User, None).is_none());
        assert!(parse_skill("x", "---\nname: x\n---\n\n", Source::User, None).is_none(), "nothing to load");
    }

    #[test]
    fn project_skills_win_over_user_and_built_in_and_broken_files_are_skipped() {
        let dir = scratch("skills");
        let (user, project) = (dir.join("user"), dir.join("project"));
        write(user.join("debug/SKILL.md"), "---\ndescription: mine\n---\nUser debug.");
        write(user.join("poem/SKILL.md"), "Write verse.");
        write(user.join("broken/SKILL.md"), "---\nname: broken\nno end");
        write(user.join("not-text/SKILL.md"), "");
        std::fs::write(user.join("not-text/SKILL.md"), [0xff, 0xfe, 0x00]).unwrap();
        std::fs::create_dir_all(user.join("empty-folder")).unwrap();
        write(project.join(".agents/skills/poem/SKILL.md"), "Agents poem.");
        write(project.join(".claude/skills/poem/SKILL.md"), "Claude poem.");
        write(project.join(".octet/skills/poem/SKILL.md"), "---\nname: Poem\n---\nOctet poem.");
        write(project.join(".claude/skills/review/SKILL.md"), "Project review.");

        let none = BTreeSet::new();
        let skills = load(Some(&project), &user, &none);
        assert_eq!(skills.len(), 11, "{:?}", skills.iter().map(|s| &s.name).collect::<Vec<_>>());
        let debug = find(&skills, "Debug").unwrap();
        assert_eq!(
            (debug.source, debug.description.as_str(), debug.body.as_str()),
            (Source::User, "mine", "User debug.")
        );
        let poem = find(&skills, "poem").unwrap();
        assert_eq!((poem.source, poem.body.as_str()), (Source::Project, "Octet poem."));
        assert_eq!(poem.path.as_deref(), Some(project.join(".octet/skills/poem/SKILL.md").as_path()));
        assert_eq!(find(&skills, "review").unwrap().source, Source::Project);
        assert_eq!(find(&skills, "create_skill").unwrap().source, Source::BuiltIn);
        assert!(find(&skills, "broken").is_none() && find(&skills, "not-text").is_none());

        // Outside the project only the user's own and the built-ins count.
        let elsewhere = load(None, &user, &none);
        assert_eq!(find(&elsewhere, "poem").unwrap().body, "Write verse.");
        assert_eq!(find(&elsewhere, "review").unwrap().source, Source::BuiltIn);

        let disabled: BTreeSet<String> = ["Poem".to_string(), "ship".to_string()].into();
        let on = enabled(&skills, &disabled);
        assert_eq!(on.len(), 9);
        assert!(on.iter().all(|skill| skill.name != "ship" && !same(&skill.name, "poem")));

        // Removed ones of Octet's own are gone; the person's own of a
        // removed name stays.
        let removed: BTreeSet<String> = ["TDD".to_string(), "debug".to_string()].into();
        let fewer = load(None, &user, &removed);
        assert!(find(&fewer, "tdd").is_none());
        assert_eq!(find(&fewer, "debug").unwrap().source, Source::User);
        assert_eq!(fewer.len(), 10, "nine of Octet's own and the person's poem and debug, less tdd");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn commands_come_from_every_folder_in_order() {
        let dir = scratch("commands");
        let (home, octet, project) = (dir.join("home"), dir.join("octet"), dir.join("project"));
        write(home.join(".codex/prompts/fix.md"), "Codex fix.");
        write(
            home.join(".codex/prompts/explain.md"),
            "---\ndescription: Explain a thing\n---\nExplain $ARGUMENTS simply.",
        );
        write(octet.join("fix.md"), "Octet fix: $ARGUMENTS and $ARGUMENTS");
        write(octet.join("notes.txt"), "not a command");
        write(octet.join("two words.md"), "cannot be typed");
        write(octet.join("broken.md"), "---\ndescription: x\n");
        write(project.join(".claude/commands/fix.md"), "Claude fix.");
        write(project.join(".octet/commands/init.md"), "Project init.");

        let none = BTreeSet::new();
        let commands = load_commands(Some(&project), &octet, Some(&home), &none);
        let names: Vec<&str> = commands.iter().map(|command| command.name.as_str()).collect();
        assert_eq!(names, ["init", "swarm", "explain", "fix"]);
        let fix = find_command(&commands, "FIX").unwrap();
        assert_eq!((fix.source, fix.body.as_str()), (Source::Project, "Claude fix."));
        let init = find_command(&commands, "init").unwrap();
        assert_eq!((init.source, init.description.as_str()), (Source::Project, "Project init."));
        let explain = find_command(&commands, "explain").unwrap();
        assert_eq!((explain.source, explain.description.as_str()), (Source::User, "Explain a thing"));

        // Without the project, and without a home folder to look in.
        let user_only = load_commands(None, &octet, Some(&home), &none);
        assert_eq!(find_command(&user_only, "fix").unwrap().body, "Octet fix: $ARGUMENTS and $ARGUMENTS");
        assert_eq!(find_command(&user_only, "init").unwrap().source, Source::BuiltIn);
        let no_home = load_commands(None, &octet, None, &none);
        assert!(find_command(&no_home, "explain").is_none());
        let removed: BTreeSet<String> = ["init".to_string()].into();
        assert!(find_command(&load_commands(None, &octet, None, &removed), "init").is_none());
        let kept = load_commands(Some(&project), &octet, None, &removed);
        assert_eq!(find_command(&kept, "init").unwrap().source, Source::Project, "a project's own stays");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn arguments_go_where_the_command_says_or_after_it() {
        let command = |body: &str| parse_command("c", body, Source::User).unwrap();
        assert_eq!(
            command("Fix $ARGUMENTS now. ($ARGUMENTS)").expand(" the bug "),
            "Fix the bug now. (the bug)"
        );
        assert_eq!(command("Review this.\n\n$ARGUMENTS").expand(""), "Review this.");
        assert_eq!(command("Review this.").expand("the login page"), "Review this.\n\nthe login page");
        assert_eq!(command("Review this.").expand("  "), "Review this.");

        let skill = parse_skill("tidy", "Tidy up.", Source::User, None).unwrap();
        assert_eq!(
            skill.expand(" the kitchen "),
            "Use the \"tidy\" skill for this request. Its instructions follow.\n\nTidy up.\n\nThe request:\nthe kitchen"
        );
        assert!(skill
            .expand("")
            .ends_with("Tidy up.\n\nThe user gave no further request: apply the skill to the work at hand."));
    }

    #[test]
    fn tells_a_slash_name_from_a_path() {
        assert_eq!(slash("/debug the login is broken"), Some(("debug", "the login is broken")));
        assert_eq!(slash("/code-review_2"), Some(("code-review_2", "")));
        assert_eq!(slash("/plan\n  several\nlines "), Some(("plan", "several\nlines")));
        assert_eq!(slash("/etc/hosts is wrong"), None);
        assert_eq!(slash("/"), None);
        assert_eq!(slash("/ debug"), None);
        assert_eq!(slash("debug this"), None);
        assert_eq!(slash(" /debug"), None);
    }

    #[test]
    fn finds_inline_and_multiple_slash_tokens_without_paths() {
        assert_eq!(
            slash_tokens("/debug"),
            vec![SlashToken { name: "debug", start: 0, end: 6, at_start: true }]
        );
        assert_eq!(
            slash_tokens("  \n/debug"),
            vec![SlashToken { name: "debug", start: 3, end: 9, at_start: true }]
        );
        assert_eq!(
            slash_tokens("Do this using /plan\nAnd this using /verify"),
            vec![
                SlashToken { name: "plan", start: 14, end: 19, at_start: false },
                SlashToken { name: "verify", start: 35, end: 42, at_start: false },
            ]
        );
        assert_eq!(
            slash_tokens("Run /plan, then /debug."),
            vec![
                SlashToken { name: "plan", start: 4, end: 9, at_start: false },
                SlashToken { name: "debug", start: 16, end: 22, at_start: false },
            ]
        );
        assert_eq!(
            slash_tokens("Use /debug. Next line"),
            vec![SlashToken { name: "debug", start: 4, end: 10, at_start: false }]
        );
        assert_eq!(
            slash_tokens("First /plan then /plan"),
            vec![
                SlashToken { name: "plan", start: 6, end: 11, at_start: false },
                SlashToken { name: "plan", start: 17, end: 22, at_start: false },
            ]
        );

        for rejected in [
            "/etc/hosts",
            "/debug/more",
            "/debug.md",
            "https://example.com/debug",
            "src/debug",
            "Use (/debug)?",
            "/",
            "/ debug",
        ] {
            assert!(slash_tokens(rejected).is_empty(), "should reject {rejected:?}");
        }
    }

    #[test]
    fn expands_single_leading_inline_and_multiple_skills() {
        let plan = parse_skill("plan", "Make a plan.", Source::User, None).unwrap();
        let verify = parse_skill("verify", "Check the result.", Source::User, None).unwrap();

        // Single leading skill keeps exact legacy `Skill::expand` format.
        assert_eq!(expand_skills(&[&plan], "/plan the login"), plan.expand("the login"));
        assert_eq!(expand_skills(&[&plan], "  /plan  "), plan.expand(""));

        // Single inline skill keeps the full request intact.
        assert_eq!(
            expand_skills(&[&plan], "Do this using /plan please"),
            "Use the \"plan\" skill for this request. Its instructions follow.\n\nMake a plan.\n\nThe request:\nDo this using /plan please"
        );

        // Repeated leading skill keeps the full request intact so the later mention is not stranded.
        assert_eq!(
            expand_skills(&[&plan], "/plan step one and /plan step two"),
            "Use the \"plan\" skill for this request. Its instructions follow.\n\nMake a plan.\n\nThe request:\n/plan step one and /plan step two"
        );

        // Multiple skills get `## Skill: <name>` sections in order with the full request intact.
        assert_eq!(
            expand_skills(&[&plan, &verify], "Do this using /plan\nAnd this using /verify"),
            "Use these skills for this request. Their instructions follow.\n\n## Skill: plan\n\nMake a plan.\n\n## Skill: verify\n\nCheck the result.\n\nThe request:\nDo this using /plan\nAnd this using /verify"
        );
    }

    #[test]
    fn large_files_are_cut_with_a_note() {
        let dir = scratch("capped");
        let file = dir.join("big.md");
        std::fs::write(&file, "é".repeat(FILE_LIMIT)).unwrap();
        let text = read_capped(&file).unwrap();
        assert!(text.ends_with(CUT_NOTE));
        assert!(text.len() <= FILE_LIMIT + CUT_NOTE.len());
        std::fs::write(&file, "small").unwrap();
        assert_eq!(read_capped(&file).as_deref(), Some("small"));
        assert_eq!(read_capped(&dir.join("missing.md")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn house_rules_and_memory_come_from_their_files() {
        let dir = scratch("rules");
        assert!(house_rules(&dir.join("house-rules.md")).starts_with("# House rules"));
        std::fs::write(dir.join("house-rules.md"), "  \n").unwrap();
        assert!(
            house_rules(&dir.join("house-rules.md")).starts_with("# House rules"),
            "an empty file is no rules"
        );
        std::fs::write(dir.join("house-rules.md"), "\nBe brief.\n").unwrap();
        assert_eq!(house_rules(&dir.join("house-rules.md")), "Be brief.");

        assert_eq!(memory(&dir), None);
        write(memory_file(&dir), "- uses pnpm\n");
        assert_eq!(memory(&dir).as_deref(), Some("- uses pnpm"));
        assert!(instruction_files(&dir).is_empty());
        std::fs::write(dir.join("CLAUDE.md"), "x").unwrap();
        assert_eq!(instruction_files(&dir), ["CLAUDE.md"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn standing_instructions_have_each_part_only_when_it_applies() {
        assert_eq!(Standing::default().text(), None);
        let skill = parse_skill("tidy", "---\ndescription: Tidy up\n---\nBody", Source::User, None).unwrap();
        let all = Standing {
            house_rules: Some("Rules."),
            memory: Some("- uses pnpm"),
            skills: vec![&skill],
            instruction_files: vec!["AGENTS.md", "CLAUDE.md"],
        }
        .text()
        .unwrap();
        let order: Vec<usize> = [
            "Rules.",
            "# Project memory",
            "- uses pnpm",
            "# Skills",
            "- tidy: Tidy up",
            "AGENTS.md, CLAUDE.md",
        ]
        .iter()
        .map(|part| all.find(part).unwrap_or_else(|| panic!("missing {part}: {all}")))
        .collect();
        assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "{all}");
        assert!(all.contains("the `skill` tool of the `octet` tool server"));
        assert!(all.ends_with("Read them if you have not been given them."));
        assert!(!all.contains("Body"), "a skill's instructions are loaded, not listed");

        let rules_only = Standing { house_rules: Some("Rules."), ..Default::default() }.text().unwrap();
        assert_eq!(rules_only, "Rules.");
    }

    #[test]
    fn synced_claude_skills_are_discovered_read_only_and_overridden_by_user_and_project() {
        let dir = scratch("synced-skills");
        let synced = dir.join("claude").join("skills").join("synced");
        let user = dir.join("user");
        let project = dir.join("project");

        write(synced.join("org-only/SKILL.md"), "---\ndescription: Org synced\n---\nOrg body.");
        write(synced.join("shared/SKILL.md"), "---\ndescription: Synced shared\n---\nSynced body.");
        write(synced.join("proj-override/SKILL.md"), "Synced proj body.");
        write(user.join("shared/SKILL.md"), "---\ndescription: User shared\n---\nUser body.");
        write(project.join(".octet/skills/proj-override/SKILL.md"), "Project body.");

        let none = BTreeSet::new();
        let skills = load_with_synced(Some(&project), &user, Some(&synced), &none);

        // Org-only synced skill is discovered at Source::User.
        let org = find(&skills, "org-only").expect("org-only synced skill");
        assert_eq!(
            (org.source, org.description.as_str(), org.body.as_str()),
            (Source::User, "Org synced", "Org body.")
        );
        assert_eq!(org.path.as_deref(), Some(synced.join("org-only/SKILL.md").as_path()));

        // User's own ~/.octet/skills overrides same-named synced skill.
        let shared = find(&skills, "shared").expect("shared skill");
        assert_eq!(
            (shared.source, shared.description.as_str(), shared.body.as_str()),
            (Source::User, "User shared", "User body.")
        );
        assert_eq!(shared.path.as_deref(), Some(user.join("shared/SKILL.md").as_path()));

        // Project skill overrides synced skill too.
        let proj = find(&skills, "proj-override").expect("proj-override skill");
        assert_eq!((proj.source, proj.body.as_str()), (Source::Project, "Project body."));

        // Missing synced directory does not error and is never created.
        let missing = dir.join("nonexistent-claude").join("skills").join("synced");
        let without = load_with_synced(None, &user, Some(&missing), &none);
        assert!(!missing.exists(), "load must never create the synced skills directory");
        assert!(find(&without, "org-only").is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn builtin_swarm_command_is_loaded_and_removable() {
        assert!(BUILTIN_COMMANDS.iter().any(|(name, _)| *name == "swarm"));
        let dir = scratch("swarm-cmd");
        let commands = load_commands(None, &dir, None, &BTreeSet::new());
        let swarm = commands.iter().find(|c| c.name == "swarm").expect("built-in swarm command");
        assert_eq!(swarm.source, Source::BuiltIn);
        assert!(swarm.description.contains("sub-agent"));
        assert!(swarm.body.contains("$ARGUMENTS"));

        let removed = BTreeSet::from(["swarm".to_string()]);
        let after = load_commands(None, &dir, None, &removed);
        assert!(after.iter().all(|c| c.name != "swarm"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
