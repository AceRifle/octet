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
//! paths: crates/**, *.rs       # optional file-match triggers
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
    /// Optional file-match glob patterns restricting when this specialist
    /// agent applies (e.g. `["apps/desktop/**", "*.tsx"]`).
    pub paths: Vec<String>,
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
        paths: Vec::new(),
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
            "paths" | "files" | "globs" => {
                for pattern in parse_paths(&value) {
                    if !agent.paths.contains(&pattern) {
                        agent.paths.push(pattern);
                    }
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

/// Split a `paths` / `files` / `globs` frontmatter value into deduplicated,
/// unquoted glob patterns while preserving order.
fn parse_paths(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    let unwrapped = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')).unwrap_or(trimmed);
    let mut out = Vec::new();
    for piece in unwrapped.split(|c: char| c == ',' || c.is_whitespace()) {
        let pattern = piece.trim().trim_matches(['"', '\'']).trim();
        if !pattern.is_empty() && !out.iter().any(|existing| existing == pattern) {
            out.push(pattern.to_string());
        }
    }
    out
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

pub fn same(a: &str, b: &str) -> bool {
    let tidy = |name: &str| name.trim().to_lowercase().replace(['_', ' '], "-");
    tidy(a) == tidy(b)
}

fn normalize_rel_path(raw: &str) -> String {
    let replaced = raw.trim().replace('\\', "/");
    let mut s = replaced.as_str();
    loop {
        if let Some(rest) = s.strip_prefix("./") {
            s = rest;
        } else if let Some(rest) = s.strip_prefix('/') {
            s = rest;
        } else {
            break;
        }
    }
    s.to_string()
}

/// Match one path segment against a glob segment (`*` = zero or more chars,
/// `?` = one char).
fn segment_matches(segment: &str, pattern: &str) -> bool {
    let seg: Vec<char> = segment.chars().collect();
    let pat: Vec<char> = pattern.chars().collect();
    let (mut si, mut pi) = (0usize, 0usize);
    let (mut star_pi, mut star_si) = (None, 0usize);
    while si < seg.len() {
        if pi < pat.len() && (pat[pi] == '?' || pat[pi] == seg[si]) {
            si += 1;
            pi += 1;
        } else if pi < pat.len() && pat[pi] == '*' {
            star_pi = Some(pi);
            star_si = si;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_si += 1;
            si = star_si;
        } else {
            return false;
        }
    }
    while pi < pat.len() && pat[pi] == '*' {
        pi += 1;
    }
    pi == pat.len()
}

/// Match a repository-relative file path against a glob pattern.
///
/// Supports `*` (single segment), `**` (zero or more segments), `?` (single
/// character), normalized `/` separators (including Windows `\`), and bare
/// filename globs without `/` (such as `*.tsx` or `Cargo.toml`) matching at
/// any directory depth.
pub fn path_matches_glob(path: &str, pattern: &str) -> bool {
    let path = normalize_rel_path(path);
    let mut pattern = normalize_rel_path(pattern);
    if path.is_empty() || pattern.is_empty() {
        return false;
    }
    if pattern.ends_with('/') {
        pattern.push_str("**");
    }
    let path_segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if path_segs.is_empty() {
        return false;
    }
    if !pattern.contains('/') {
        if pattern == "**" {
            return true;
        }
        return path_segs.last().is_some_and(|name| segment_matches(name, &pattern));
    }
    let pat_segs: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
    if pat_segs.is_empty() {
        return false;
    }
    let m = pat_segs.len();
    let n = path_segs.len();
    let mut dp = vec![vec![false; n + 1]; m + 1];
    dp[0][0] = true;
    for pi in 1..=m {
        if pat_segs[pi - 1] == "**" {
            dp[pi][0] = dp[pi - 1][0];
            for si in 1..=n {
                dp[pi][si] = dp[pi - 1][si] || dp[pi][si - 1];
            }
        } else {
            for si in 1..=n {
                dp[pi][si] = dp[pi - 1][si - 1] && segment_matches(path_segs[si - 1], pat_segs[pi - 1]);
            }
        }
    }
    dp[m][n]
}

/// Whether a path-scoped agent applies to `changed_files`.
///
/// Returns `None` when the agent has no `paths` (general-purpose) or when
/// `changed_files` is empty; `Some(true)` when any changed file matches any
/// pattern in `agent.paths`; `Some(false)` when `changed_files` is non-empty
/// and none match.
pub fn agent_matches_files(agent: &AgentInfo, changed_files: &[&str]) -> Option<bool> {
    if agent.paths.is_empty() || changed_files.is_empty() {
        return None;
    }
    let matched =
        changed_files.iter().any(|file| agent.paths.iter().any(|pattern| path_matches_glob(file, pattern)));
    Some(matched)
}

/// Minimum fuzzy score required for `find` to select a unique winner.
pub const MIN_MATCH_SCORE: u32 = 6;
const EXACT_MATCH_SCORE: u32 = 1_000;

/// Generic filler words ignored when matching natural-language agent queries.
const FILLER_WORDS: &[&str] = &[
    "the",
    "a",
    "an",
    "for",
    "to",
    "of",
    "with",
    "in",
    "on",
    "at",
    "by",
    "from",
    "my",
    "our",
    "this",
    "that",
    "it",
    "me",
    "and",
    "or",
    "use",
    "run",
    "call",
    "ask",
    "have",
    "let",
    "start",
    "please",
    "agent",
    "agents",
    "subagent",
    "subagents",
    "helper",
    "helpers",
];

/// Generic role/action stems that still contribute score and break ties, but
/// cannot match an agent by themselves when a specific query subject missed.
const GENERIC_ROLE_STEMS: &[&str] = &[
    "review",
    "check",
    "writ",
    "edit",
    "fix",
    "build",
    "find",
    "search",
    "audit",
    "inspect",
    "analyz",
    "analys",
    "scan",
    "lint",
    "expert",
    "specialist",
    "assistant",
    "runner",
    "worker",
    "creat",
    "generat",
];

/// Lightweight English stem normalization for agent matching.
fn stem(word: &str) -> String {
    let mut w = word.to_string();
    if w.len() > 4 && w.ends_with("ies") {
        w.truncate(w.len() - 3);
        w.push('y');
    } else if w.len() > 4
        && (w.ends_with("ches")
            || w.ends_with("shes")
            || w.ends_with("xes")
            || w.ends_with("zes")
            || w.ends_with("sses"))
    {
        w.truncate(w.len() - 2);
    } else if w.len() > 3
        && w.ends_with('s')
        && !w.ends_with("ss")
        && !w.ends_with("us")
        && !w.ends_with("is")
    {
        w.pop();
    }

    let stripped_suffix = if w.len() > 5 && w.ends_with("ing") {
        w.truncate(w.len() - 3);
        true
    } else if w.len() > 4 && (w.ends_with("er") || w.ends_with("ed")) {
        w.truncate(w.len() - 2);
        true
    } else {
        false
    };

    if stripped_suffix {
        let bytes = w.as_bytes();
        if bytes.len() >= 4 {
            let last = bytes[bytes.len() - 1];
            let prev = bytes[bytes.len() - 2];
            if last == prev
                && last.is_ascii_alphabetic()
                && !matches!(last, b'a' | b'e' | b'i' | b'o' | b'u' | b's' | b'l' | b'f' | b'z')
            {
                w.pop();
            }
        }
    }

    if w.len() > 3 && w.ends_with('e') && !w.ends_with("ee") {
        w.pop();
    }
    w
}

fn tokenize_text(text: &str, skip_fillers: bool) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .filter_map(|part| {
            let lower = part.to_lowercase();
            if skip_fillers && FILLER_WORDS.contains(&lower.as_str()) {
                return None;
            }
            let stemmed = stem(&lower);
            (!stemmed.is_empty()).then_some(stemmed)
        })
        .collect()
}

fn tokenize_query(query: &str) -> Vec<String> {
    let lower = query
        .to_lowercase()
        .replace("sub-agents", "subagents")
        .replace("sub_agents", "subagents")
        .replace("sub-agent", "subagent")
        .replace("sub_agent", "subagent");
    let mut out = Vec::new();
    for raw in lower.split(|c: char| !c.is_alphanumeric()) {
        if raw.is_empty() || FILLER_WORDS.contains(&raw) {
            continue;
        }
        let stemmed = stem(raw);
        if !stemmed.is_empty() && !out.contains(&stemmed) {
            out.push(stemmed);
        }
    }
    out
}

enum TokenHit {
    None,
    Partial,
    Exact,
}

fn match_token(query_tok: &str, field_tokens: &[String], min_reverse_prefix: usize) -> TokenHit {
    if field_tokens.iter().any(|tok| tok == query_tok) {
        return TokenHit::Exact;
    }
    if query_tok.len() >= 3
        && field_tokens.iter().any(|tok| {
            tok.len() >= 3
                && (tok.starts_with(query_tok)
                    || tok.contains(query_tok)
                    || (tok.len() >= min_reverse_prefix && query_tok.starts_with(tok.as_str())))
        })
    {
        return TokenHit::Partial;
    }
    TokenHit::None
}

fn score_fields(name: &str, description: &str, paths: &[String], query: &str) -> u32 {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return 0;
    }
    if same(name, trimmed) {
        return EXACT_MATCH_SCORE;
    }
    let query_tokens = tokenize_query(trimmed);
    if query_tokens.is_empty() {
        return 0;
    }
    let name_tokens = tokenize_text(name, false);
    let desc_tokens = tokenize_text(description, true);
    let path_tokens: Vec<String> = paths.iter().flat_map(|p| tokenize_text(p, false)).collect();

    let mut score = 0u32;
    let mut matched_count = 0usize;
    let mut matched_specific = false;
    let mut unmatched_specific = false;

    for q in &query_tokens {
        let name_hit = match_token(q, &name_tokens, 3);
        let desc_hit = match_token(q, &desc_tokens, 4);
        let path_hit = match_token(q, &path_tokens, 4);

        let mut tok_score = 0u32;
        tok_score += match name_hit {
            TokenHit::Exact => 10,
            TokenHit::Partial => 5,
            TokenHit::None => 0,
        };
        tok_score += match desc_hit {
            TokenHit::Exact => 4,
            TokenHit::Partial => 2,
            TokenHit::None => 0,
        };
        if !matches!(path_hit, TokenHit::None) {
            tok_score += 2;
        }

        let is_specific = !GENERIC_ROLE_STEMS.contains(&q.as_str());
        if tok_score > 0 {
            matched_count += 1;
            if is_specific {
                matched_specific = true;
            }
            score += tok_score;
        } else if is_specific {
            unmatched_specific = true;
        }
    }

    if matched_count == 0 {
        return 0;
    }
    if unmatched_specific && !matched_specific {
        return 0;
    }
    if matched_count == query_tokens.len() {
        score += 8;
    }
    score
}

/// Score how well `agent` matches a name or natural-language `query`.
pub fn score_agent(agent: &Agent, query: &str) -> u32 {
    score_fields(&agent.name, &agent.description, &agent.paths, query)
}

/// Score how well an [`AgentInfo`] matches a name or natural-language `query`.
pub fn score_agent_info(agent: &AgentInfo, query: &str) -> u32 {
    score_fields(&agent.name, &agent.description, &agent.paths, query)
}

/// Return all agents with a positive score for `query`, highest score first.
pub fn find_matches<'a>(agents: &'a [Agent], query: &str) -> Vec<(&'a Agent, u32)> {
    let mut scored: Vec<(&'a Agent, u32)> = agents
        .iter()
        .filter_map(|agent| {
            let score = score_agent(agent, query);
            (score > 0).then_some((agent, score))
        })
        .collect();
    scored.sort_by_key(|a| std::cmp::Reverse(a.1));
    scored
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

/// Resolve `query` to a single agent: exact normalized name wins immediately;
/// otherwise a unique clear winner across name, description, and paths is
/// returned (`score >= MIN_MATCH_SCORE` and strictly above any runner-up).
pub fn find<'a>(agents: &'a [Agent], query: &str) -> Option<&'a Agent> {
    if let Some(exact) = agents.iter().find(|agent| same(&agent.name, query)) {
        return Some(exact);
    }
    let matches = find_matches(agents, query);
    let (best, best_score) = *matches.first()?;
    if best_score < MIN_MATCH_SCORE {
        return None;
    }
    if matches.get(1).is_some_and(|(_, runner_up)| *runner_up >= best_score) {
        return None;
    }
    Some(best)
}

/// Same resolution rules as [`find`], operating on [`AgentInfo`] lists (for
/// example, agents reported by a remote Connect engine).
pub fn find_info<'a>(agents: &'a [AgentInfo], query: &str) -> Option<&'a AgentInfo> {
    if let Some(exact) = agents.iter().find(|agent| same(&agent.name, query)) {
        return Some(exact);
    }
    let mut matches: Vec<(&'a AgentInfo, u32)> = agents
        .iter()
        .filter_map(|agent| {
            let score = score_agent_info(agent, query);
            (score > 0).then_some((agent, score))
        })
        .collect();
    matches.sort_by_key(|a| std::cmp::Reverse(a.1));
    let (best, best_score) = *matches.first()?;
    if best_score < MIN_MATCH_SCORE {
        return None;
    }
    if matches.get(1).is_some_and(|(_, runner_up)| *runner_up >= best_score) {
        return None;
    }
    Some(best)
}

fn format_agent_summary(name: &str, description: &str, paths: &[String]) -> String {
    let mut line = format!("- {name}");
    if !paths.is_empty() {
        line.push_str(&format!(" (paths: {})", paths.join(", ")));
    }
    if !description.is_empty() {
        line.push_str(&format!(": {description}"));
    }
    line
}

/// Human- and AI-readable list of available agents with their descriptions and
/// optional file-match `paths` (for error messages when a query does not match
/// a unique agent).
pub fn describe_available(agents: &[Agent]) -> String {
    if agents.is_empty() {
        return "No agents are available.".to_string();
    }
    let lines: Vec<String> =
        agents.iter().map(|a| format_agent_summary(&a.name, &a.description, &a.paths)).collect();
    format!("Available agents:\n{}", lines.join("\n"))
}

/// Same as [`describe_available`] for [`AgentInfo`] lists.
pub fn describe_available_info(agents: &[AgentInfo]) -> String {
    if agents.is_empty() {
        return "No agents are available.".to_string();
    }
    let lines: Vec<String> =
        agents.iter().map(|a| format_agent_summary(&a.name, &a.description, &a.paths)).collect();
    format!("Available agents:\n{}", lines.join("\n"))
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
            paths: self.paths.clone(),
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

    #[test]
    fn parses_paths_files_and_globs_in_all_frontmatter_formats() {
        let comma = "---\nname: ui-consistency\ndescription: Reviews website UI\npaths: apps/desktop/src/**, *.tsx, *.css\nsandbox: read-only\n---\nCheck UI.";
        let a = parse("ui", comma, Source::Project).unwrap();
        assert_eq!(a.paths, ["apps/desktop/src/**", "*.tsx", "*.css"]);
        assert_eq!(a.info(None).paths, ["apps/desktop/src/**", "*.tsx", "*.css"]);

        let bracket = "---\nname: rust-check\nfiles: [\"crates/*/src/*.rs\", 'Cargo.toml', \"crates/*/src/*.rs\"]\n---\nCheck Rust.";
        let b = parse("rust", bracket, Source::Project).unwrap();
        assert_eq!(b.paths, ["crates/*/src/*.rs", "Cargo.toml"]);

        let multiline = "---\nname: web\nglobs:\n  - \"apps/desktop/src/**\"\n  - '*.tsx'\n  - *.css\n  - *.tsx\n---\nCheck web.";
        let c = parse("web", multiline, Source::User).unwrap();
        assert_eq!(c.paths, ["apps/desktop/src/**", "*.tsx", "*.css"]);

        let quoted_comma = "---\nname: quoted\npaths: \"*.tsx\", \"*.css\"\n---\nCheck quoted.";
        let d = parse("quoted", quoted_comma, Source::User).unwrap();
        assert_eq!(d.paths, ["*.tsx", "*.css"]);
    }

    #[test]
    fn glob_matching_handles_stars_double_stars_question_marks_windows_and_bare_globs() {
        assert!(path_matches_glob("apps/desktop/src/App.tsx", "apps/desktop/src/**"));
        assert!(path_matches_glob("apps/desktop/src/components/Button.tsx", "apps/desktop/src/**"));
        assert!(!path_matches_glob("apps/desktop/other/App.tsx", "apps/desktop/src/**"));

        // Bare filename globs match at any depth.
        assert!(path_matches_glob("App.tsx", "*.tsx"));
        assert!(path_matches_glob("apps/desktop/src/App.tsx", "*.tsx"));
        assert!(!path_matches_glob("apps/desktop/src/App.ts", "*.tsx"));
        assert!(path_matches_glob("crates/octet-core/Cargo.toml", "Cargo.toml"));

        // Single-segment `*` does not cross directory separators.
        assert!(path_matches_glob("crates/octet-core/src/model.rs", "crates/*/src/*.rs"));
        assert!(!path_matches_glob("crates/a/b/src/model.rs", "crates/*/src/*.rs"));
        assert!(!path_matches_glob("crates/octet-core/src/nested/model.rs", "crates/*/src/*.rs"));

        // `**` matches zero or more segments in the middle or at the start.
        assert!(path_matches_glob("apps/App.tsx", "apps/**/App.tsx"));
        assert!(path_matches_glob("apps/desktop/src/App.tsx", "apps/**/App.tsx"));
        assert!(path_matches_glob("tests/foo.rs", "**/tests/*.rs"));
        assert!(path_matches_glob("crates/a/tests/foo.rs", "**/tests/*.rs"));

        // `?` matches a single character.
        assert!(path_matches_glob("src/file1.rs", "src/file?.rs"));
        assert!(!path_matches_glob("src/file10.rs", "src/file?.rs"));

        // Windows backslashes and leading `./` normalize cleanly.
        assert!(path_matches_glob(r"apps\desktop\src\App.tsx", "apps/desktop/src/**"));
        assert!(path_matches_glob(r".\apps\desktop\src\App.tsx", r"apps\desktop\src\**"));
        assert!(path_matches_glob("apps/desktop/src/App.tsx", "apps/desktop/"));

        // Empty path or pattern never matches.
        assert!(!path_matches_glob("", "*.tsx"));
        assert!(!path_matches_glob("App.tsx", ""));
    }

    #[test]
    fn agent_matches_files_distinguishes_general_empty_match_and_mismatch() {
        let general = AgentInfo { name: "code-reviewer".into(), ..AgentInfo::default() };
        assert_eq!(agent_matches_files(&general, &["apps/desktop/src/App.tsx"]), None);

        let ui = AgentInfo {
            name: "ui-consistency".into(),
            paths: vec!["apps/desktop/src/**".into(), "*.tsx".into()],
            ..AgentInfo::default()
        };
        assert_eq!(agent_matches_files(&ui, &[]), None);
        assert_eq!(agent_matches_files(&ui, &["crates/octet-core/src/model.rs"]), Some(false));
        assert_eq!(
            agent_matches_files(&ui, &["crates/octet-core/src/model.rs", "web/Button.tsx"]),
            Some(true)
        );
        assert_eq!(agent_matches_files(&ui, &[r"apps\desktop\src\styles.css"]), Some(true));
    }

    #[test]
    fn smart_find_matches_natural_language_names_descriptions_and_paths() {
        let mut agents = builtin();
        agents.push(
            parse(
                "ui-consistency",
                "---\nname: ui-consistency\ndescription: Reviews website UI components, layout, and styling\npaths: apps/desktop/src/**, *.tsx, *.css\nsandbox: read-only\n---\nCheck UI.",
                Source::Project,
            )
            .unwrap(),
        );

        // Natural-language role phrases match description + stem normalization.
        assert_eq!(find(&agents, "website reviewer").unwrap().name, "ui-consistency");
        assert_eq!(find(&agents, "use website reviewer to review").unwrap().name, "ui-consistency");
        assert_eq!(find(&agents, "please run the website reviewer agent").unwrap().name, "ui-consistency");

        // Name & stem matching on built-ins.
        assert_eq!(find(&agents, "security").unwrap().name, "security-reviewer");
        assert_eq!(find(&agents, "security checker").unwrap().name, "security-reviewer");
        assert_eq!(find(&agents, "bug fixer").unwrap().name, "debugger");

        // Paths tokens help resolve file-scoped specialists.
        assert_eq!(find(&agents, "tsx").unwrap().name, "ui-consistency");
        assert_eq!(find(&agents, "desktop styling").unwrap().name, "ui-consistency");

        // `find_info` produces the exact same resolution on `AgentInfo` lists.
        let infos: Vec<AgentInfo> = agents.iter().map(|a| a.info(None)).collect();
        assert_eq!(find_info(&infos, "website reviewer").unwrap().name, "ui-consistency");
        assert_eq!(find_info(&infos, "security checker").unwrap().name, "security-reviewer");

        // Exact normalized name ALWAYS wins over description overlap.
        let exact_vs_desc = vec![
            parse("review", "---\nname: review\ndescription: General notes\n---\nNote.", Source::Project)
                .unwrap(),
            parse(
                "code-reviewer",
                "---\nname: code-reviewer\ndescription: Reviews code changes thoroughly\n---\nReview.",
                Source::BuiltIn,
            )
            .unwrap(),
        ];
        assert_eq!(find(&exact_vs_desc, "review").unwrap().name, "review");
        assert_eq!(find(&exact_vs_desc, "code reviewer").unwrap().name, "code-reviewer");

        // Ambiguous ties return None instead of silently guessing!
        assert!(find(&agents, "reviewer").is_none());
        let tied = vec![
            parse("web-a", "---\nname: web-a\ndescription: Reviews website layout\n---\nA.", Source::Project)
                .unwrap(),
            parse("web-b", "---\nname: web-b\ndescription: Reviews website layout\n---\nB.", Source::Project)
                .unwrap(),
        ];
        assert!(find(&tied, "website reviewer").is_none());
        assert_eq!(find_matches(&tied, "website reviewer").len(), 2);

        // Generic role word alone does not hijack an unrelated domain query.
        assert!(find(&agents, "database reviewer").is_none());
        assert!(find(&agents, "").is_none());
        assert!(find(&agents, "use the agent please").is_none());

        // `describe_available` includes descriptions and paths when present.
        let summary = describe_available(&agents);
        assert!(
            summary.contains("ui-consistency (paths: apps/desktop/src/**, *.tsx, *.css): Reviews website UI"),
            "{summary}"
        );
        assert!(summary.contains("security-reviewer: Reviews changes for vulnerabilities"), "{summary}");
    }
}
