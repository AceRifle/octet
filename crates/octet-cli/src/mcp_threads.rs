//! Cross-thread MCP tools for Octet's built-in tool server (`octet __mcp`).
//!
//! Gives an AI inside a thread the ability to list, read, inspect diffs of,
//! create, message, and stop other Octet threads by ID. Read-only tools are
//! always offered; action tools (`thread_create`, `thread_send`, `thread_stop`)
//! are offered only when the calling thread is not read-only, and new threads
//! inherit the calling thread's permission mode rather than escalating it.

use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::{anyhow, bail, Result};
use octet_core::event::{live, tool_summary, Event, EventKind};
use octet_core::model::{Isolation, ThreadStatus};
use octet_core::paths::Paths;
use octet_core::proto::{DiffView, ThreadSnapshot};
use octet_engine::client::NewThread;
use octet_routing::resolve::{resolve_choice, with_effort, Choice};
use serde_json::{json, Value};

use crate::mcp::{lock, watch_from, Out, Running};

/// Maximum characters returned by `thread_read` or `thread_diff` so a single
/// tool call never floods the calling model's context window.
const MAX_OUTPUT_CHARS: usize = 24_000;
const DEFAULT_READ_LIMIT: usize = 40;
const MAX_READ_LIMIT: usize = 200;
const MAX_TOOL_OUTPUT_CHARS: usize = 800;

/// Tool schemas exposed in `tools/list`. Read-only threads receive only
/// `thread_list`, `thread_read`, and `thread_diff`.
pub fn thread_tools(read_only: bool) -> Vec<Value> {
    let mut tools = vec![
        json!({
            "name": "thread_list",
            "title": "List threads",
            "description": "List Octet threads with their IDs, titles, statuses, models, and branches. \
                Shows your own thread ID at the top. Defaults to threads in this project; set `project` \
                to false to list threads across all projects, or pass `query` to search titles and messages.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": {
                        "type": "boolean",
                        "description": "Optional, true when left out. Only list threads in this project folder.",
                    },
                    "include_archived": {
                        "type": "boolean",
                        "description": "Optional, false when left out. Also include archived threads.",
                    },
                    "include_sub_agents": {
                        "type": "boolean",
                        "description": "Optional, false when left out. Also include child sub-agent threads.",
                    },
                    "query": {
                        "type": "string",
                        "description": "Optional. Search threads by words in titles or messages.",
                    },
                },
                "additionalProperties": false,
            },
            "annotations": { "title": "List threads", "readOnlyHint": true, "destructiveHint": false,
                             "idempotentHint": true, "openWorldHint": false },
        }),
        json!({
            "name": "thread_read",
            "title": "Read a thread",
            "description": "Read another thread's metadata and recent messages by its thread ID (full ID or \
                unique prefix from `thread_list`). Only reads text and changes nothing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "thread": {
                        "type": "string",
                        "description": "The target thread's ID (or a unique prefix of at least 6 characters).",
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": MAX_READ_LIMIT,
                        "description": "Optional, 40 when left out. How many recent conversation items to return.",
                    },
                    "include_tools": {
                        "type": "boolean",
                        "description": "Optional, false when left out. Also include tool call and result summaries.",
                    },
                },
                "required": ["thread"],
                "additionalProperties": false,
            },
            "annotations": { "title": "Read a thread", "readOnlyHint": true, "destructiveHint": false,
                             "idempotentHint": true, "openWorldHint": false },
        }),
        json!({
            "name": "thread_diff",
            "title": "Inspect a thread's changes",
            "description": "Read the git diff (changed files, branch, and patch) of another thread by ID. \
                Only reads git state and changes nothing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "thread": {
                        "type": "string",
                        "description": "The target thread's ID (or a unique prefix of at least 6 characters).",
                    },
                    "stat_only": {
                        "type": "boolean",
                        "description": "Optional, false when left out. Only return the list of changed files without the full patch.",
                    },
                },
                "required": ["thread"],
                "additionalProperties": false,
            },
            "annotations": { "title": "Inspect a thread's changes", "readOnlyHint": true, "destructiveHint": false,
                             "idempotentHint": true, "openWorldHint": false },
        }),
    ];

    if !read_only {
        tools.extend([
            json!({
                "name": "thread_create",
                "title": "Create a thread",
                "description": "Create a new top-level Octet thread (optionally starting it right away with `prompt`). \
                    Inherits this thread's permission mode and defaults to this thread's project folder and model. \
                    Returns the new thread's ID immediately unless `wait` is true.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "prompt": {
                            "type": "string",
                            "description": "Optional. First message to send to the new thread immediately.",
                        },
                        "project_dir": {
                            "type": "string",
                            "description": "Optional. Absolute path to the project folder (defaults to this thread's project).",
                        },
                        "model": {
                            "type": "string",
                            "description": "Optional. Model or profile choice (e.g. `codex`, `sonnet high`, `profile/fast`). Defaults to this thread's model.",
                        },
                        "effort": {
                            "type": "string",
                            "description": "Optional. Reasoning effort (`low`, `medium`, `high`).",
                        },
                        "isolation": {
                            "type": "string",
                            "enum": ["auto", "copy", "folder"],
                            "description": "Optional. Where the new thread works: `copy` (its own git worktree), `folder` (shared folder), or `auto`.",
                        },
                        "title": {
                            "type": "string",
                            "description": "Optional. Initial title for the new thread.",
                        },
                        "wait": {
                            "type": "boolean",
                            "description": "Optional, false when left out. When `prompt` is set and `wait` is true, wait for its turn to finish and return its reply.",
                        },
                    },
                    "additionalProperties": false,
                },
                "annotations": { "title": "Create a thread", "readOnlyHint": false, "destructiveHint": false,
                                 "openWorldHint": false },
            }),
            json!({
                "name": "thread_send",
                "title": "Message another thread",
                "description": "Send a message to another existing Octet thread by ID. Cannot target your own thread. \
                    Returns immediately unless `wait` is true, in which case it waits for that thread's turn to finish \
                    and returns its reply.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "thread": {
                            "type": "string",
                            "description": "The target thread's ID (or unique prefix). Cannot be the current thread.",
                        },
                        "message": {
                            "type": "string",
                            "description": "The message to send to the target thread.",
                        },
                        "steer": {
                            "type": "boolean",
                            "description": "Optional, false when left out. Inject mid-turn if the target thread is currently busy.",
                        },
                        "wait": {
                            "type": "boolean",
                            "description": "Optional, false when left out. Wait for the target thread's turn to finish and return its answer.",
                        },
                    },
                    "required": ["thread", "message"],
                    "additionalProperties": false,
                },
                "annotations": { "title": "Message another thread", "readOnlyHint": false, "destructiveHint": false,
                                 "openWorldHint": false },
            }),
            json!({
                "name": "thread_stop",
                "title": "Stop another thread",
                "description": "Interrupt a currently running Octet thread by ID. Cannot stop your own thread.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "thread": {
                            "type": "string",
                            "description": "The target thread's ID (or unique prefix). Cannot be the current thread.",
                        },
                    },
                    "required": ["thread"],
                    "additionalProperties": false,
                },
                "annotations": { "title": "Stop another thread", "readOnlyHint": false, "destructiveHint": false,
                                 "openWorldHint": false },
            }),
        ]);
    }

    tools
}

/// Normalize a thread ID pasted from Octet, T3 Code (`t3-context://v1/thread/…`
/// or `thread_<id>`), or MCP references so lookups never fail on harmless
/// prefixes.
pub fn normalize_thread_ref(raw: &str) -> &str {
    let mut s = raw.trim();
    for prefix in ["t3-context://v1/thread/", "octet://thread/", "thread:", "mcp:"] {
        if let Some(rest) = strip_prefix_ignore_ascii_case(s, prefix) {
            s = rest.trim();
        }
    }
    if let Some(rest) = strip_prefix_ignore_ascii_case(s, "thread_") {
        s = rest.trim();
    }
    s
}

fn strip_prefix_ignore_ascii_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() >= prefix.len() && s[..prefix.len()].eq_ignore_ascii_case(prefix) {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

/// Resolve a user/AI-supplied thread ID (exact or unique >=6-char prefix)
/// against the known threads.
pub fn resolve_thread_id<'a>(raw: &str, threads: &'a [ThreadSnapshot]) -> Result<&'a ThreadSnapshot> {
    let want = normalize_thread_ref(raw);
    if want.is_empty() {
        bail!("Pass the target thread's ID as `thread`. Use `thread_list` to see thread IDs.");
    }
    if let Some(exact) = threads.iter().find(|t| t.meta.id.eq_ignore_ascii_case(want)) {
        return Ok(exact);
    }
    if want.len() >= 6 {
        let lower = want.to_ascii_lowercase();
        let matches: Vec<&ThreadSnapshot> =
            threads.iter().filter(|t| t.meta.id.to_ascii_lowercase().starts_with(&lower)).collect();
        match matches.as_slice() {
            [only] => return Ok(only),
            [] => {}
            many => {
                let ids: Vec<&str> = many.iter().take(5).map(|t| t.meta.id.as_str()).collect();
                bail!(
                    "Thread prefix `{want}` matches multiple threads: {}. Pass the full ID.",
                    ids.join(", ")
                );
            }
        }
    }
    bail!("No thread found matching `{raw}`. Use `thread_list` to see available threads and their IDs.");
}

/// Dispatch one of [`octet_backend::THREAD_TOOLS`].
pub async fn call_thread_tool(
    paths: &Paths,
    current_thread: &str,
    tool: &str,
    params: &Value,
    request_id: &Value,
    running: &Running,
    out: &Out,
) -> Result<(String, bool)> {
    let arguments = &params["arguments"];
    let progress = &params["_meta"]["progressToken"];
    let text = |name: &str| {
        arguments[name].as_str().map(str::trim).filter(|text| !text.is_empty()).map(str::to_string)
    };
    let flag = |name: &str, default: bool| arguments[name].as_bool().unwrap_or(default);

    let (client, mut notifications) = octet_engine::connect(paths).await?;
    let all_threads = client.threads(true).await?;
    let current = all_threads.iter().find(|t| t.meta.id == current_thread);
    let read_only = current.is_some_and(|t| t.meta.read_only);

    match tool {
        "thread_list" => {
            let include_archived = flag("include_archived", false);
            let include_sub_agents = flag("include_sub_agents", false);
            let query = text("query");
            // When searching with a query, default to searching all projects
            // unless `project: true` was explicitly passed.
            let same_project = arguments["project"].as_bool().unwrap_or(query.is_none());
            let my_project = current.map(|t| t.meta.project_dir.as_path());

            let snippets: HashMap<String, String> = match &query {
                Some(q) => {
                    let mut map = HashMap::new();
                    for hit in client.search(q, include_archived).await? {
                        map.entry(hit.thread).or_insert(hit.snippet);
                    }
                    map
                }
                None => HashMap::new(),
            };

            let mut list: Vec<&ThreadSnapshot> = all_threads
                .iter()
                .filter(|t| include_archived || !t.meta.archived)
                .filter(|t| include_sub_agents || t.meta.parent.is_none())
                .filter(|t| {
                    if !same_project {
                        return true;
                    }
                    match my_project {
                        Some(dir) => same_path(&t.meta.project_dir, dir),
                        None => true,
                    }
                })
                .filter(|t| query.is_none() || snippets.contains_key(&t.meta.id))
                .collect();
            list.sort_by_key(|a| std::cmp::Reverse(a.meta.updated_at));

            Ok((format_thread_list(current_thread, &list, &snippets), false))
        }
        "thread_read" => {
            let Some(wanted) = text("thread") else {
                bail!("Pass the target thread's ID as `thread`.");
            };
            let target = resolve_thread_id(&wanted, &all_threads)?;
            let limit = arguments["limit"]
                .as_u64()
                .map(|n| (n as usize).clamp(1, MAX_READ_LIMIT))
                .unwrap_or(DEFAULT_READ_LIMIT);
            let include_tools = flag("include_tools", false);

            let (snapshot, events) = client.subscribe(&target.meta.id, 0).await?;
            let _ = client.unsubscribe(&target.meta.id).await;
            Ok((format_thread_transcript(&snapshot, events, limit, include_tools), false))
        }
        "thread_diff" => {
            let Some(wanted) = text("thread") else {
                bail!("Pass the target thread's ID as `thread`.");
            };
            let target = resolve_thread_id(&wanted, &all_threads)?;
            let stat_only = flag("stat_only", false);
            let diff = client.diff(&target.meta.id).await?;
            Ok((format_thread_diff(target, &diff, stat_only), false))
        }
        "thread_create" => {
            if read_only {
                bail!("A read-only thread cannot create other threads.");
            }
            let caller =
                current.ok_or_else(|| anyhow!("Could not find the calling thread `{current_thread}`."))?;
            let project_dir = match text("project_dir") {
                Some(path) => PathBuf::from(path),
                None => caller.meta.project_dir.clone(),
            };
            let isolation = match text("isolation").as_deref() {
                None | Some("auto") => Some(Isolation::Auto),
                Some("copy") => Some(Isolation::Copy),
                Some("folder") => Some(Isolation::Folder),
                Some(other) => bail!("Unknown isolation `{other}`. Use `auto`, `copy`, or `folder`."),
            };
            let (profile, target, account) =
                resolve_thread_model(&client, caller, text("model"), text("effort")).await?;

            let created = client
                .start_thread(NewThread {
                    project_dir: project_dir.clone(),
                    target,
                    account,
                    // Never escalate permissions beyond the calling thread.
                    permission: Some(caller.meta.permission),
                    profile,
                    isolation,
                })
                .await?;
            let id = created.meta.id.clone();
            if let Some(title) = text("title") {
                let _ = client.rename(&id, &title).await;
            }
            let shown_title = text("title").unwrap_or_else(|| created.meta.title.clone());
            if let Some(prompt) = text("prompt") {
                let wait = flag("wait", false);
                client.send(&id, &prompt).await?;
                if wait {
                    let key = request_id.to_string();
                    lock(running).insert(key.clone(), id.clone());
                    let report = watch_from(paths, client, &mut notifications, &id, 0, progress, out).await;
                    lock(running).remove(&key);
                    let (reply, failed) = report?;
                    return Ok((format!("Thread `{id}` ({shown_title}) finished:\n\n{reply}"), failed));
                }
                return Ok((
                    format!(
                        "Started thread `{id}` (\"{shown_title}\") in {}.\n\
                         Use `thread_read` or `thread_diff` with thread `{id}` to inspect it.",
                        project_dir.display()
                    ),
                    false,
                ));
            }
            Ok((
                format!(
                    "Created thread `{id}` (\"{shown_title}\") in {}.\n\
                     Use `thread_send` with thread `{id}` to give it a task.",
                    project_dir.display()
                ),
                false,
            ))
        }
        "thread_send" => {
            if read_only {
                bail!("A read-only thread cannot send messages to other threads.");
            }
            let Some(wanted) = text("thread") else {
                bail!("Pass the target thread's ID as `thread`.");
            };
            let Some(message) = text("message") else {
                bail!("Pass the message to send as `message`.");
            };
            let target = resolve_thread_id(&wanted, &all_threads)?;
            if target.meta.id == current_thread {
                bail!("A thread cannot send messages to itself.");
            }
            if target.meta.archived {
                bail!("Thread `{}` is archived and cannot receive messages.", target.meta.id);
            }
            let target_id = target.meta.id.clone();
            let title = target.meta.title.clone();
            let steer = flag("steer", false);
            let wait = flag("wait", false);

            let start_seq = if wait {
                let (_, existing) = client.subscribe(&target_id, 0).await?;
                existing.last().and_then(|e| e.seq).map_or(0, |s| s + 1)
            } else {
                0
            };

            if steer {
                client.steer_text(&target_id, &message).await?;
            } else {
                client.send(&target_id, &message).await?;
            }

            if wait {
                let key = request_id.to_string();
                lock(running).insert(key.clone(), target_id.clone());
                let report =
                    watch_from(paths, client, &mut notifications, &target_id, start_seq, progress, out).await;
                lock(running).remove(&key);
                let (reply, failed) = report?;
                return Ok((format!("Thread `{target_id}` (\"{title}\") replied:\n\n{reply}"), failed));
            }
            Ok((format!("Sent message to thread `{target_id}` (\"{title}\")."), false))
        }
        "thread_stop" => {
            if read_only {
                bail!("A read-only thread cannot stop other threads.");
            }
            let Some(wanted) = text("thread") else {
                bail!("Pass the target thread's ID as `thread`.");
            };
            let target = resolve_thread_id(&wanted, &all_threads)?;
            if target.meta.id == current_thread {
                bail!("A thread cannot stop itself.");
            }
            client.interrupt(&target.meta.id).await?;
            Ok((format!("Stopped thread `{}` (\"{}\").", target.meta.id, target.meta.title), false))
        }
        _ => bail!("Unknown thread tool `{tool}`."),
    }
}

async fn resolve_thread_model(
    client: &octet_engine::Client,
    caller: &ThreadSnapshot,
    model: Option<String>,
    effort: Option<String>,
) -> Result<(Option<String>, Option<octet_core::model::Target>, Option<String>)> {
    let Some(model_text) = model else {
        let mut target = caller.meta.target.clone();
        if let Some(effort) = effort {
            let catalogs = client.catalog(false).await.unwrap_or_default();
            target = with_effort(target, &catalogs, Some(&effort));
        }
        return Ok((caller.meta.profile.clone(), Some(target), caller.meta.account.clone()));
    };
    let catalogs = client.catalog(false).await?;
    let profiles = client.profiles().await.unwrap_or_default();
    match resolve_choice(&catalogs, &profiles, &model_text)? {
        Choice::Profile(alias) => Ok((Some(alias), None, None)),
        Choice::Target(target) => {
            let target = with_effort(target, &catalogs, effort.as_deref());
            let accounts = client.accounts().await.unwrap_or_default();
            let account = if target.provider == caller.meta.target.provider {
                caller.meta.account.clone()
            } else {
                accounts.iter().find(|a| a.provider == target.provider && !a.paused).map(|a| a.id.clone())
            };
            Ok((None, Some(target), account))
        }
    }
}

fn same_path(a: &std::path::Path, b: &std::path::Path) -> bool {
    if cfg!(windows) {
        a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
    } else {
        a == b
    }
}

fn status_word(status: ThreadStatus) -> &'static str {
    match status {
        ThreadStatus::Idle => "idle",
        ThreadStatus::Running => "running",
        ThreadStatus::WaitingApproval => "waiting_approval",
        ThreadStatus::Error => "error",
    }
}

pub fn format_thread_list(
    current_thread: &str,
    threads: &[&ThreadSnapshot],
    snippets: &HashMap<String, String>,
) -> String {
    let mut out = format!("Current thread: {current_thread}\n");
    if threads.is_empty() {
        out.push_str("\nNo matching threads found.");
        return out;
    }
    out.push_str(&format!("\nThreads ({}):\n", threads.len()));
    for thread in threads {
        let meta = &thread.meta;
        let current_tag = if meta.id == current_thread { " (current)" } else { "" };
        let archived_tag = if meta.archived { " [archived]" } else { "" };
        let parent_tag = match &meta.parent {
            Some(parent) => format!(" [sub-agent of {parent}]"),
            None => String::new(),
        };
        let branch_part =
            meta.workspace.as_ref().map(|w| format!(", branch {}", w.branch)).unwrap_or_default();
        out.push_str(&format!(
            "- {} [{}]{}{}{} \"{}\" — {} ({}{}, updated {})\n",
            meta.id,
            status_word(meta.status),
            current_tag,
            archived_tag,
            parent_tag,
            meta.title,
            meta.target.label(),
            meta.project_dir.display(),
            branch_part,
            meta.updated_at.format("%Y-%m-%d %H:%M UTC"),
        ));
        if let Some(snippet) = snippets.get(&meta.id) {
            if !snippet.trim().is_empty() {
                out.push_str(&format!("    match: {}\n", snippet.trim()));
            }
        }
    }
    clip(&out, MAX_OUTPUT_CHARS)
}

pub fn format_thread_transcript(
    snapshot: &ThreadSnapshot,
    events: Vec<Event>,
    limit: usize,
    include_tools: bool,
) -> String {
    let meta = &snapshot.meta;
    let mut header = format!(
        "Thread: {}\nTitle: {}\nStatus: {}\nProject: {}\nModel: {}",
        meta.id,
        meta.title,
        status_word(meta.status),
        meta.project_dir.display(),
        meta.target.label(),
    );
    if let Some(ws) = &meta.workspace {
        header.push_str(&format!("\nBranch: {} (work dir: {})", ws.branch, ws.path.display()));
    }
    if let Some(parent) = &meta.parent {
        header.push_str(&format!("\nParent thread: {parent}"));
    }

    let mut items: Vec<String> = Vec::new();
    for event in live(events) {
        match event.kind {
            EventKind::UserMessage { text, .. } => {
                let text = text.trim();
                if !text.is_empty() {
                    items.push(format!("User:\n{text}"));
                }
            }
            EventKind::AssistantMessage { text } => {
                let text = text.trim();
                if !text.is_empty() {
                    items.push(format!("Assistant:\n{text}"));
                }
            }
            EventKind::ToolCall { name, input, .. } if include_tools => {
                let summary = tool_summary(&name, &input);
                items.push(format!("Tool call [{name}]: {summary}"));
            }
            EventKind::ToolResult { output, is_error, .. } if include_tools => {
                let tag = if is_error { "Tool error" } else { "Tool result" };
                let body = clip(output.trim(), MAX_TOOL_OUTPUT_CHARS);
                if !body.is_empty() {
                    items.push(format!("{tag}:\n{body}"));
                }
            }
            EventKind::Compacted { summary } => {
                if summary.trim().is_empty() {
                    items.push("--- Conversation compacted ---".into());
                } else {
                    items.push(format!("--- Conversation compacted ---\nSummary:\n{}", summary.trim()));
                }
            }
            EventKind::Cleared => items.push("--- New conversation from here ---".into()),
            EventKind::Error { message, .. } => items.push(format!("Error: {}", message.trim())),
            _ => {}
        }
    }

    let total = items.len();
    if total == 0 {
        return format!("{header}\n\n(No messages yet.)");
    }
    let start = total.saturating_sub(limit);
    let shown = &items[start..];

    let mut body = String::new();
    if start > 0 {
        body.push_str(&format!(
            "({start} earlier items omitted; showing the last {} of {total})\n\n",
            shown.len()
        ));
    }
    body.push_str(&shown.join("\n\n"));

    let full = format!("{header}\n\n{body}");
    clip(&full, MAX_OUTPUT_CHARS)
}

pub fn format_thread_diff(target: &ThreadSnapshot, diff: &DiffView, stat_only: bool) -> String {
    let mut out = format!(
        "Thread: {} (\"{}\")\nWork dir: {}",
        target.meta.id,
        target.meta.title,
        diff.work_dir.display()
    );
    if let Some(branch) = &diff.branch {
        out.push_str(&format!("\nBranch: {branch}"));
    }
    if let Some(base) = &diff.base {
        out.push_str(&format!("\nBase: {base}"));
    }
    if diff.uncommitted {
        out.push_str("\nUncommitted changes: yes");
    }
    if diff.files.is_empty() {
        out.push_str("\n\nNo changed files.");
        return out;
    }
    out.push_str(&format!("\n\nChanged files ({}):\n", diff.files.len()));
    for file in &diff.files {
        out.push_str(&format!("- [{}] {}\n", file.status, file.path));
    }
    if !stat_only && !diff.patch.trim().is_empty() {
        out.push_str("\nPatch:\n");
        out.push_str(&diff.patch);
        if diff.truncated {
            out.push_str("\n\n(Patch was truncated by git diff limit.)");
        }
    }
    clip(&out, MAX_OUTPUT_CHARS)
}

fn clip(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n\n… (truncated to {} bytes)", &text[..end], max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use octet_core::model::{PermissionMode, Target, ThreadMeta};
    use std::collections::BTreeMap;

    fn sample_thread(id: &str, title: &str) -> ThreadSnapshot {
        let now = Utc::now();
        ThreadSnapshot {
            meta: ThreadMeta {
                id: id.into(),
                title: title.into(),
                project_dir: PathBuf::from("/work/app"),
                target: Target::new("claude", "sonnet"),
                account: None,
                permission: PermissionMode::Ask,
                status: ThreadStatus::Idle,
                backend_sessions: BTreeMap::new(),
                archived: false,
                parent: None,
                profile: None,
                agent: None,
                read_only: false,
                isolation: Isolation::Auto,
                workspace: None,
                pinned: false,
                automation: None,
                unread: false,
                created_at: now,
                updated_at: now,
                carried_on: 0,
                waiting: None,
                title_auto: false,
                no_project: false,
                asks_question: false,
            },
            queue: Vec::new(),
            usage: None,
            queue_held: false,
        }
    }

    #[test]
    fn thread_tools_hide_action_tools_for_read_only_threads() {
        let full_tools = thread_tools(false);
        let full: Vec<&str> = full_tools.iter().filter_map(|t| t["name"].as_str()).collect();
        assert_eq!(full, octet_backend::THREAD_TOOLS);

        let ro_tools = thread_tools(true);
        let ro: Vec<&str> = ro_tools.iter().filter_map(|t| t["name"].as_str()).collect();
        assert_eq!(ro, octet_backend::THREAD_READ_TOOLS);
    }

    #[test]
    fn resolves_exact_prefixed_and_short_thread_ids() {
        let threads = vec![
            sample_thread("abcdef12-3456-7890-abcd-ef1234567890", "First"),
            sample_thread("abcdef99-0000-1111-2222-333333333333", "Second"),
        ];
        assert_eq!(
            resolve_thread_id("abcdef12-3456-7890-abcd-ef1234567890", &threads).unwrap().meta.title,
            "First"
        );
        assert_eq!(
            resolve_thread_id("thread_abcdef12-3456-7890-abcd-ef1234567890", &threads).unwrap().meta.title,
            "First"
        );
        assert_eq!(
            resolve_thread_id("t3-context://v1/thread/thread_abcdef12-3456-7890-abcd-ef1234567890", &threads)
                .unwrap()
                .meta
                .title,
            "First"
        );
        // Unique >=6 char prefix resolves cleanly.
        assert_eq!(resolve_thread_id("abcdef12", &threads).unwrap().meta.title, "First");
        // Ambiguous prefix returns an error naming the conflict.
        let err = resolve_thread_id("abcdef", &threads).unwrap_err().to_string();
        assert!(err.contains("matches multiple threads"), "{err}");
    }

    #[test]
    fn transcript_formatter_omits_rewound_events_and_respects_limit() {
        let thread = sample_thread("t-1", "Test thread");
        let ev = |seq, kind| Event { seq: Some(seq), ts: Utc::now(), kind };
        let events = vec![
            ev(1, EventKind::said("first", false, Vec::new())),
            ev(2, EventKind::AssistantMessage { text: "answer 1".into() }),
            ev(3, EventKind::said("mistake", false, Vec::new())),
            ev(4, EventKind::Rewound { to_seq: 3, files: false }),
            ev(5, EventKind::said("second", false, Vec::new())),
            ev(6, EventKind::AssistantMessage { text: "answer 2".into() }),
        ];
        let text = format_thread_transcript(&thread, events, 2, false);
        assert!(text.contains("2 earlier items omitted"), "{text}");
        assert!(text.contains("second") && text.contains("answer 2"), "{text}");
        assert!(!text.contains("mistake"), "{text}");
    }
}
