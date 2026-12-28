//! Client-side on-demand tool search for OpenAI-compatible APIs.
//!
//! Non-core tools are withheld from the top-level `tools` array and accessed
//! through two static meta-tools (`octet_find_tools` and `octet_call_tool`),
//! so the top-level tool list never mutates mid-session and prompt caching
//! stays intact.

use std::collections::BTreeSet;

use serde_json::{json, Value};

use super::wire::ToolDef;

pub const FIND_TOOLS: &str = "octet_find_tools";
pub const CALL_TOOL: &str = "octet_call_tool";
pub const DEFAULT_LIMIT: usize = 5;
pub const MAX_LIMIT: usize = 10;

pub fn is_meta_tool(name: &str) -> bool {
    matches!(name, FIND_TOOLS | CALL_TOOL)
}

/// Tools that are always sent upfront (never deferred).
pub fn is_core_tool(name: &str) -> bool {
    super::tools::is_builtin(name)
        || matches!(name, crate::SKILL_TOOL | crate::ASK_TOOL | crate::NOTIFY_USER_TOOL)
}

/// Concise, deterministic list of deferred tool groups and user MCP servers.
fn deferred_groups(deferred: &[ToolDef]) -> Vec<String> {
    let mut groups = BTreeSet::new();
    for tool in deferred {
        let group = if let Some((server, _)) = tool.name.split_once("__") {
            server.to_string()
        } else if tool.name.starts_with("browser_") {
            "browser".to_string()
        } else if tool.name.starts_with("computer_") {
            "computer".to_string()
        } else if tool.name.starts_with("thread_") {
            "threads".to_string()
        } else if tool.name.starts_with("server_") {
            "servers".to_string()
        } else if tool.name.starts_with("secret_") {
            "secrets".to_string()
        } else {
            tool.name.clone()
        };
        groups.insert(group);
    }
    groups.into_iter().collect()
}

/// Static meta-tool definitions for OpenAI-compatible client-side tool search.
pub fn meta_tool_defs(deferred: &[ToolDef]) -> Vec<ToolDef> {
    let groups = deferred_groups(deferred);
    let find_description = if groups.is_empty() {
        "Search deferred tools by keywords, tool name, or `*` to list available tools and their input \
         schemas before calling them with octet_call_tool."
            .to_string()
    } else {
        format!(
            "Search deferred tools by keywords, tool name, or `*` to inspect their input schemas before \
             calling them with octet_call_tool. Available groups/servers: {}.",
            groups.join(", ")
        )
    };
    vec![
        ToolDef {
            name: FIND_TOOLS.into(),
            description: find_description,
            schema: json!({
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Keywords, a tool or server name, or `*` to list available deferred tools."
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": MAX_LIMIT,
                        "description": "Maximum number of matching tools to return (default 5, at most 10)."
                    }
                },
                "required": ["query"]
            }),
            deferred: false,
        },
        ToolDef {
            name: CALL_TOOL.into(),
            description:
                "Call a deferred tool discovered via octet_find_tools. Pass the exact tool name and \
                          an arguments object matching its input schema."
                    .into(),
            schema: json!({
                "type": "object",
                "properties": {
                    "name": {
                        "type": "string",
                        "description": "Exact name of the deferred tool returned by octet_find_tools."
                    },
                    "arguments": {
                        "type": "object",
                        "description": "JSON object of arguments matching the tool's input schema."
                    }
                },
                "required": ["name"]
            }),
            deferred: false,
        },
    ]
}

/// Short static system-prompt note for OpenAI-compatible sessions with deferred tools.
pub fn system_hint(deferred: &[ToolDef]) -> Option<String> {
    if deferred.is_empty() {
        return None;
    }
    let groups = deferred_groups(deferred);
    Some(format!(
        "Additional tools ({}) are loaded on demand. Use {FIND_TOOLS} to search them and inspect their input \
         schemas, then use {CALL_TOOL} with the exact tool name and arguments to invoke them.",
        groups.join(", ")
    ))
}

fn tokenize(text: &str) -> Vec<String> {
    text.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(str::to_string)
        .collect()
}

/// Deterministic keyword search over deferred tools.
pub fn search<'a>(catalog: &'a [ToolDef], query: &str, limit: usize) -> Vec<&'a ToolDef> {
    let limit = limit.clamp(1, MAX_LIMIT);
    let trimmed = query.trim();
    if trimmed.is_empty() || trimmed == "*" {
        let mut all: Vec<&ToolDef> = catalog.iter().collect();
        all.sort_by(|a, b| a.name.cmp(&b.name));
        all.truncate(limit);
        return all;
    }

    let query_lower = trimmed.to_ascii_lowercase();
    let tokens = tokenize(&query_lower);
    let mut scored: Vec<(i32, bool, &ToolDef)> = catalog
        .iter()
        .filter_map(|tool| {
            let name_lower = tool.name.to_ascii_lowercase();
            let name_segments = tokenize(&name_lower);
            let desc_words = tokenize(&tool.description);
            let prop_keys: Vec<String> = tool
                .schema
                .get("properties")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .map(|(key, _)| key.to_ascii_lowercase())
                .collect();

            let mut score: i32 = 0;
            let mut matched_name_or_param = false;
            if name_lower == query_lower {
                score += 100;
                matched_name_or_param = true;
            }
            if name_lower.contains(&query_lower) {
                score += 40;
                matched_name_or_param = true;
            }
            for token in &tokens {
                if name_segments.iter().any(|seg| seg == token) {
                    score += 20;
                    matched_name_or_param = true;
                } else if name_lower.starts_with(token.as_str())
                    || name_segments.iter().any(|seg| seg.starts_with(token.as_str()))
                {
                    score += 12;
                    matched_name_or_param = true;
                } else if name_lower.contains(token.as_str()) {
                    score += 8;
                    matched_name_or_param = true;
                }
                if desc_words.iter().any(|word| word == token) {
                    score += 5;
                }
                if prop_keys.iter().any(|key| key.contains(token.as_str())) {
                    score += 3;
                    matched_name_or_param = true;
                }
            }
            (score > 0).then_some((score, matched_name_or_param, tool))
        })
        .collect();

    if scored.iter().any(|(_, strong, _)| *strong) {
        scored.retain(|(_, strong, _)| *strong);
    }

    scored.sort_by(|(score_a, _, tool_a), (score_b, _, tool_b)| {
        score_b.cmp(score_a).then_with(|| tool_a.name.cmp(&tool_b.name))
    });
    scored.into_iter().take(limit).map(|(_, _, tool)| tool).collect()
}

/// Format matching deferred tools with their descriptions and full input schemas.
pub fn format_search_result(catalog: &[ToolDef], query: &str, limit: usize) -> String {
    let matches = search(catalog, query, limit);
    if matches.is_empty() {
        let groups = deferred_groups(catalog);
        if groups.is_empty() {
            return "No deferred tools are available in this session.".into();
        }
        return format!(
            "No deferred tools matched `{}`. Available groups/servers: {}. Try a broader query or `*` to \
             list available tools.",
            query.trim(),
            groups.join(", ")
        );
    }

    let mut out = String::new();
    for (index, tool) in matches.iter().enumerate() {
        if index > 0 {
            out.push_str("\n\n");
        }
        out.push_str(&format!("Tool: {}\n", tool.name));
        if !tool.description.trim().is_empty() {
            out.push_str(&format!("Description: {}\n", tool.description.trim()));
        }
        out.push_str(&format!("Input schema: {}", tool.schema));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def(name: &str, description: &str, properties: Value) -> ToolDef {
        ToolDef {
            name: name.into(),
            description: description.into(),
            schema: json!({ "type": "object", "properties": properties }),
            deferred: true,
        }
    }

    fn catalog() -> Vec<ToolDef> {
        vec![
            def("browser_open", "Open a web page in the browser", json!({ "url": { "type": "string" } })),
            def("browser_snapshot", "Capture the accessibility tree of the current tab", json!({})),
            def(
                "github__create_issue",
                "Create a new issue in a repository",
                json!({ "repo": { "type": "string" }, "title": { "type": "string" } }),
            ),
            def(
                "notes__echo",
                "Echo a message back",
                json!({ "text": { "type": "string" }, "uppercase": { "type": "boolean" } }),
            ),
            def(
                "delegate",
                "Hand a self-contained job to a sub-agent",
                json!({ "prompt": { "type": "string" } }),
            ),
        ]
    }

    #[test]
    fn core_tools_match_builtins_and_essential_octet_tools() {
        for name in [
            "read_file",
            "write_file",
            "edit_file",
            "list_files",
            "search",
            "run_command",
            crate::SKILL_TOOL,
            crate::ASK_TOOL,
            crate::NOTIFY_USER_TOOL,
        ] {
            assert!(is_core_tool(name), "{name}");
        }
        for name in [
            crate::DELEGATE_TOOL,
            "browser_open",
            "computer_screenshot",
            "server_list",
            "secret_run",
            "thread_list",
            "github__create_issue",
        ] {
            assert!(!is_core_tool(name), "{name}");
        }
        assert!(is_meta_tool(FIND_TOOLS));
        assert!(is_meta_tool(CALL_TOOL));
        assert!(!is_meta_tool("read_file"));
    }

    #[test]
    fn exact_and_server_prefix_queries_rank_matches_first() {
        let tools = catalog();
        let exact = search(&tools, "notes__echo", DEFAULT_LIMIT);
        assert_eq!(exact[0].name, "notes__echo");

        let server = search(&tools, "github", DEFAULT_LIMIT);
        assert_eq!(server.len(), 1);
        assert_eq!(server[0].name, "github__create_issue");

        let browser = search(&tools, "browser", DEFAULT_LIMIT);
        let names: Vec<&str> = browser.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["browser_open", "browser_snapshot"]);

        // Incidental description-only hits are excluded when name/param hits exist.
        let mut noisy = catalog();
        noisy.push(def("computer_windows", "List desktop windows", json!({})));
        noisy.push(def("other_tool", "Runs on another computer", json!({})));
        let computer = search(&noisy, "computer", DEFAULT_LIMIT);
        let names: Vec<&str> = computer.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["computer_windows"]);
    }

    #[test]
    fn description_and_schema_property_queries_find_tools() {
        let tools = catalog();
        let by_desc = search(&tools, "accessibility", DEFAULT_LIMIT);
        assert_eq!(by_desc.len(), 1);
        assert_eq!(by_desc[0].name, "browser_snapshot");

        let by_schema = search(&tools, "uppercase", DEFAULT_LIMIT);
        assert_eq!(by_schema.len(), 1);
        assert_eq!(by_schema[0].name, "notes__echo");
    }

    #[test]
    fn wildcard_empty_query_and_limit_clamping_work() {
        let tools = catalog();
        let all_star = search(&tools, "*", 2);
        assert_eq!(all_star.len(), 2);
        assert_eq!(all_star[0].name, "browser_open");
        assert_eq!(all_star[1].name, "browser_snapshot");

        let all_empty = search(&tools, "   ", 0);
        assert_eq!(all_empty.len(), 1, "limit 0 clamps to 1");
        assert_eq!(all_empty[0].name, "browser_open");

        let many: Vec<ToolDef> =
            (0..15).map(|i| def(&format!("srv__tool_{i:02}"), "desc", json!({}))).collect();
        assert_eq!(search(&many, "*", 50).len(), MAX_LIMIT, "limit clamps to MAX_LIMIT");
    }

    #[test]
    fn formatted_results_include_schemas_and_no_match_hints() {
        let tools = catalog();
        let found = format_search_result(&tools, "notes__echo", DEFAULT_LIMIT);
        assert!(found.contains("Tool: notes__echo"), "{found}");
        assert!(found.contains("Echo a message back"), "{found}");
        assert!(found.contains("\"uppercase\""), "{found}");

        let missing = format_search_result(&tools, "nonexistent_xyz", DEFAULT_LIMIT);
        assert!(missing.contains("No deferred tools matched `nonexistent_xyz`"), "{missing}");
        assert!(missing.contains("browser"), "{missing}");
        assert!(missing.contains("github"), "{missing}");
        assert!(missing.contains("notes"), "{missing}");
        assert!(missing.contains("`*`"), "{missing}");
    }

    #[test]
    fn meta_tool_defs_and_system_hint_list_deferred_groups() {
        let tools = catalog();
        let defs = meta_tool_defs(&tools);
        assert_eq!(defs.len(), 2);
        assert_eq!(defs[0].name, FIND_TOOLS);
        assert_eq!(defs[1].name, CALL_TOOL);
        assert!(defs[0].description.contains("browser, delegate, github, notes"), "{}", defs[0].description);

        let hint = system_hint(&tools).unwrap();
        assert!(hint.contains("browser, delegate, github, notes"), "{hint}");
        assert!(hint.contains(FIND_TOOLS), "{hint}");
        assert!(hint.contains(CALL_TOOL), "{hint}");
        assert_eq!(system_hint(&[]), None);
    }
}
