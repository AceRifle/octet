//! Agents: named roles a thread can hand a job to.
//!
//! An agent is a markdown file. The part between the `---` lines says who it
//! is and what it runs on; the rest is its instructions:
//!
//! ```markdown
//! ---
//! name: security-reviewer
//! description: Reviews changes for vulnerabilities
//! model: codex gpt-6.1-sol     # any model, or profile/<alias>
//! effort: high
//! sandbox: read-only
//! ---
//! You review changes for security problems…
//! ```
//!
//! Claude Code agent files (`.claude/agents`) are read as they are.

use std::collections::BTreeSet;
use std::path::Path;

use octet_core::model::AgentInfo;

use crate::frontmatter;

/// Where an agent comes from. Later ones win over earlier ones by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    BuiltIn,
    User,
    Project,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Self::BuiltIn => "built-in",
            Self::User => "user",
            Self::Project => "project",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Agent {
    pub name: String,
    pub description: String,
    /// As written in the file; resolved when the agent is started.
    pub model: Option<String>,
    pub effort: Option<String>,
    pub read_only: bool,
    pub instructions: String,
    pub source: Source,
}

pub(crate) const BUILTIN: [(&str, &str); 6] = [
    ("explorer", include_str!("../../../builtin/agents/explorer.md")),
    ("planner", include_str!("../../../builtin/agents/planner.md")),
    ("code-reviewer", include_str!("../../../builtin/agents/code-reviewer.md")),
    ("security-reviewer", include_str!("../../../builtin/agents/security-reviewer.md")),
    ("debugger", include_str!("../../../builtin/agents/debugger.md")),
    ("test-writer", include_str!("../../../builtin/agents/test-writer.md")),
];

/// Tools that change things. A Claude agent file whose `tools:` list has none
/// of these is treated as read-only.
const WRITING_TOOLS: [&str; 5] = ["edit", "write", "multiedit", "notebookedit", "bash"];

pub fn builtin() -> Vec<Agent> {
    BUILTIN.iter().filter_map(|(name, text)| parse(name, text, Source::BuiltIn)).collect()
}

/// Whether Octet comes with an agent of this name (removed or not).
pub fn is_builtin(name: &str) -> bool {
    BUILTIN.iter().any(|(builtin, _)| same(builtin, name))
}

/// Read one agent file. `fallback_name` (the file name without `.md`) is
/// used when the file does not name itself.
pub fn parse(fallback_name: &str, text: &str, source: Source) -> Option<Agent> {
    let file = frontmatter::read(text)?;
    let mut agent = Agent {
        name: fallback_name.trim().to_string(),
        description: String::new(),
        model: None,
        effort: None,
        read_only: false,
        instructions: file.body,
        source,
    };
    for (key, value) in file.fields {
        match key.as_str() {
            "name" => agent.name = value,
            "description" => agent.description = value,
            "model" if !value.eq_ignore_ascii_case("inherit") => agent.model = Some(value),
            "effort" | "reasoning_effort" | "reasoning-effort" => agent.effort = Some(value.to_lowercase()),
            "sandbox" | "access" => {
                agent.read_only =
                    matches!(value.to_lowercase().as_str(), "read-only" | "readonly" | "read_only")
            }
            "tools" => {
                let writes = value
                    .split([',', ' '])
                    .map(|tool| tool.trim().to_lowercase())
                    .any(|tool| WRITING_TOOLS.contains(&tool.as_str()));
                if !writes {
                    agent.read_only = true;
                }
            }
            _ => {}
        }
    }
    if agent.name.is_empty() || agent.name.contains(char::is_whitespace) {
        return None;
    }
    Some(agent)
}

fn read_dir(dir: &Path, source: Source) -> Vec<Agent> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<Agent> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("md")))
        .filter_map(|path| {
            let name = path.file_stem()?.to_str()?.to_string();
            let text = std::fs::read_to_string(&path).ok()?;
            parse(&name, &text, source)
        })
        .collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

pub(crate) fn same(a: &str, b: &str) -> bool {
    let tidy = |name: &str| name.trim().to_lowercase().replace(['_', ' '], "-");
    tidy(a) == tidy(b)
}

/// Every agent a thread in `project_dir` can use: the built-ins, then the
/// user's own (`<user_dir>`, normally `~/.octet/agents`), then the project's
/// (`.claude/agents`, then `.octet/agents`). An agent replaces an earlier
/// one with the same name. Octet's own that the person removed (`removed`,
/// by name) are left out.
pub fn load(project_dir: Option<&Path>, user_dir: &Path, removed: &BTreeSet<String>) -> Vec<Agent> {
    let mut agents: Vec<Agent> =
        builtin().into_iter().filter(|agent| !removed.iter().any(|gone| same(gone, &agent.name))).collect();
    let mut layers = vec![read_dir(user_dir, Source::User)];
    if let Some(project) = project_dir {
        layers.push(read_dir(&project.join(".claude").join("agents"), Source::Project));
        layers.push(read_dir(&project.join(".octet").join("agents"), Source::Project));
    }
    for agent in layers.into_iter().flatten() {
        match agents.iter_mut().find(|existing| same(&existing.name, &agent.name)) {
            Some(existing) => *existing = agent,
            None => agents.push(agent),
        }
    }
    agents
}

pub fn find<'a>(agents: &'a [Agent], name: &str) -> Option<&'a Agent> {
    agents.iter().find(|agent| same(&agent.name, name))
}

impl Agent {
    pub fn info(&self, model_setting: Option<&String>) -> AgentInfo {
        AgentInfo {
            name: self.name.clone(),
            description: self.description.clone(),
            model: self.model.clone(),
            effort: self.effort.clone(),
            read_only: self.read_only,
            source: self.source.label().to_string(),
            model_setting: model_setting.cloned(),
            builtin: is_builtin(&self.name),
            changed: self.source == Source::User && is_builtin(&self.name),
        }
    }
}

/// The marker that ends Octet's framing of a sub-agent's job. What follows
/// it is the task as the other AI wrote it.
pub const TASK_MARKER: &str = "Your task:\n\n";

/// The first message of a sub-agent's thread.
pub fn brief(agent: Option<&Agent>, prompt: &str) -> String {
    let mut text = String::new();
    match agent {
        Some(agent) => {
            text.push_str(&format!(
                "[Octet] You are working as the `{}` sub-agent. Another AI handed you this job.",
                agent.name
            ));
            if agent.read_only {
                text.push_str(" You may read anything but must not change any files.");
            }
            if !agent.instructions.is_empty() {
                text.push_str("\n\n");
                text.push_str(&agent.instructions);
            }
        }
        None => text.push_str("[Octet] You are working as a sub-agent. Another AI handed you this job."),
    }
    text.push_str(
        "\n\n[Octet] Work on your own: nobody can answer questions while you work. Your final message is \
         the only thing the other AI will see, so put everything it needs in it: what you found or did, \
         with file paths and line numbers, and anything you could not check. ",
    );
    text.push_str(TASK_MARKER);
    text.push_str(prompt.trim());
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_agents_are_all_there() {
        let agents = builtin();
        let names: Vec<&str> = agents.iter().map(|agent| agent.name.as_str()).collect();
        assert_eq!(
            names,
            ["explorer", "planner", "code-reviewer", "security-reviewer", "debugger", "test-writer"]
        );
        for agent in &agents {
            assert!(!agent.description.is_empty(), "{} needs a description", agent.name);
            assert!(agent.instructions.len() > 200, "{} needs instructions", agent.name);
            assert_eq!(agent.model, None, "{} follows the thread unless the user chooses", agent.name);
        }
        let read_only: Vec<bool> = agents.iter().map(|agent| agent.read_only).collect();
        assert_eq!(read_only, [true, true, true, true, false, false]);
    }

    #[test]
    fn reads_an_octet_agent_file() {
        let text = "---\nname: sec\ndescription: \"Finds holes: all of them\"\nmodel: codex gpt-6.1-sol  # the big one\neffort: High\nsandbox: read-only\n---\n\nYou review.\nCarefully.\n";
        let agent = parse("file-name", text, Source::User).unwrap();
        assert_eq!(agent.name, "sec");
        assert_eq!(agent.description, "Finds holes: all of them");
        assert_eq!(agent.model.as_deref(), Some("codex gpt-6.1-sol"));
        assert_eq!(agent.effort.as_deref(), Some("high"));
        assert!(agent.read_only);
        assert_eq!(agent.instructions, "You review.\nCarefully.");
    }

    #[test]
    fn reads_a_claude_code_agent_file() {
        let text = "---\r\nname: finder\r\ndescription: >\r\n  Finds things\r\n  in code\r\ntools: Read, Grep, Glob\r\nmodel: inherit\r\n---\r\nLook around.\r\n";
        let agent = parse("finder", text, Source::Project).unwrap();
        assert_eq!(agent.description, "Finds things in code");
        assert_eq!(agent.model, None);
        assert!(agent.read_only, "no editing tools listed");

        let writer = parse("w", "---\ntools:\n  - Read\n  - Edit\n---\nFix it.", Source::Project).unwrap();
        assert!(!writer.read_only);
        assert_eq!(writer.name, "w");
    }

    #[test]
    fn a_file_without_a_header_is_all_instructions() {
        let agent = parse("helper", "Just help.\n", Source::User).unwrap();
        assert_eq!((agent.name.as_str(), agent.instructions.as_str()), ("helper", "Just help."));
        assert!(parse("bad", "---\nname: x\nnever closed", Source::User).is_none());
    }

    #[test]
    fn project_agents_win_over_user_and_built_in() {
        let dir = std::env::temp_dir().join(format!("octet-agents-{}", std::process::id()));
        let user = dir.join("user");
        let project = dir.join("project");
        std::fs::create_dir_all(&user).unwrap();
        std::fs::create_dir_all(project.join(".octet/agents")).unwrap();
        std::fs::create_dir_all(project.join(".claude/agents")).unwrap();
        std::fs::write(user.join("explorer.md"), "---\ndescription: mine\n---\nUser explorer.").unwrap();
        std::fs::write(user.join("poet.md"), "Write verse.").unwrap();
        std::fs::write(project.join(".claude/agents/poet.md"), "Claude poet.").unwrap();
        std::fs::write(project.join(".octet/agents/Poet.md"), "Octet poet.").unwrap();

        let none = BTreeSet::new();
        let agents = load(Some(&project), &user, &none);
        assert_eq!(agents.len(), 7);
        let explorer = find(&agents, "Explorer").unwrap();
        assert_eq!((explorer.source, explorer.description.as_str()), (Source::User, "mine"));
        let poet = find(&agents, "poet").unwrap();
        assert_eq!((poet.source, poet.instructions.as_str()), (Source::Project, "Octet poet."));
        assert_eq!(find(&agents, "code_reviewer").unwrap().source, Source::BuiltIn);
        assert_eq!(load(None, &user, &none).len(), 7);
        let info = explorer.info(None);
        assert!(info.builtin && info.changed, "the person's own explorer replaces Octet's");
        let poet_info = poet.info(None);
        assert!(!poet_info.builtin && !poet_info.changed);
        let reviewer = find(&agents, "code-reviewer").unwrap().info(None);
        assert!(reviewer.builtin && !reviewer.changed);

        // Octet's own that were removed are gone; a removed name that the
        // person has a file of stays as theirs.
        let removed: BTreeSet<String> = ["code_reviewer".to_string(), "explorer".to_string()].into();
        let fewer = load(None, &user, &removed);
        assert!(find(&fewer, "code-reviewer").is_none());
        assert_eq!(find(&fewer, "explorer").unwrap().source, Source::User);
        assert_eq!(fewer.len(), 6);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_brief_frames_the_task() {
        let agents = builtin();
        let text = brief(find(&agents, "explorer"), "  Where is the login code?  ");
        assert!(text.starts_with("[Octet] You are working as the `explorer` sub-agent."));
        assert!(text.contains("must not change any files"));
        assert!(text.ends_with("Your task:\n\nWhere is the login code?"));
        assert!(brief(None, "x").ends_with("Your task:\n\nx"));
        // An AI may hand a job on when it judges that right: the sub-agent
        // is not told that the person asked for it.
        assert!(text.contains("Another AI handed you this job."));
        assert!(!text.contains("instruction") && !brief(None, "x").contains("instruction"));
    }
}
