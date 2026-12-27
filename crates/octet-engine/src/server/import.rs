//! Bringing in chats from the vendors' own programs.
//!
//! Claude Code keeps one `.jsonl` file per conversation in
//! `~/.claude/projects/<folder>/<session id>.jsonl`; Codex keeps
//! `rollout-*.jsonl` files under `~/.codex/sessions/YYYY/MM/DD/`. Octet only
//! ever reads them. A chat that is brought in becomes an ordinary thread
//! whose log the engine writes before any runner exists for it (as a fork's
//! is): what the person typed and what the AI answered, in order. No vendor
//! session comes with it, so the first message sent here briefs the model
//! from that conversation, exactly as after a switch of model.
//!
//! The readers are forgiving: a line that does not parse, or that is of a
//! kind they do not know, is skipped.

use std::io::{BufRead, BufReader, Write};
use std::time::SystemTime;

use octet_core::proto::{AdoptedMessage, ImportableChat, ADOPT_MESSAGES, ADOPT_TEXT};
use serde_json::Value;

use super::*;

pub(super) const CLAUDE: &str = "claude";
pub(super) const CODEX: &str = "codex";
pub(super) const CURSOR: &str = "cursor";
pub(super) const OPENCODE: &str = "opencode";
pub(super) const ANTIGRAVITY: &str = "antigravity";
pub(super) const PI: &str = "pi";
pub(super) const T3CODE: &str = "t3code";

pub(super) const ALL_SOURCES: [&str; 7] = [CLAUDE, CODEX, CURSOR, OPENCODE, ANTIGRAVITY, PI, T3CODE];

/// Tests (and anyone who keeps these folders elsewhere) say where they are.
const CLAUDE_DIR: &str = "OCTET_IMPORT_CLAUDE_DIR";
const CODEX_DIR: &str = "OCTET_IMPORT_CODEX_DIR";
const CURSOR_DIR: &str = "OCTET_IMPORT_CURSOR_DIR";
const OPENCODE_DIR: &str = "OCTET_IMPORT_OPENCODE_DIR";
const ANTIGRAVITY_DIR: &str = "OCTET_IMPORT_ANTIGRAVITY_DIR";
const PI_DIR: &str = "OCTET_IMPORT_PI_DIR";
const T3CODE_DIR: &str = "OCTET_IMPORT_T3CODE_DIR";

/// The most chats listed.
const LISTED: usize = 200;
/// A file larger than this is listed by its name and time only.
const READ_UP_TO: u64 = 50 * 1024 * 1024;
const TITLE_CHARS: usize = 80;

/// What Claude Code wraps around things the person did not type as a message.
const CLAUDE_NOT_TYPED: [&str; 6] = [
    "<command-name>",
    "<command-message>",
    "<command-args>",
    "<local-command-stdout>",
    "<local-command-stderr>",
    "<system-reminder>",
];
/// What Codex puts in the user's place itself.
const CODEX_NOT_TYPED: [&str; 2] = ["<environment_context>", "<user_instructions>"];

fn source_name(source: &str) -> &'static str {
    match source {
        CODEX => "Codex",
        CURSOR => "Cursor",
        OPENCODE => "OpenCode",
        ANTIGRAVITY => "Antigravity",
        PI => "Pi",
        T3CODE => "T3 Code",
        _ => "Claude Code",
    }
}

/// Something that was said in a chat.
#[derive(Debug, PartialEq)]
struct Said {
    user: bool,
    text: String,
    ts: Option<DateTime<Utc>>,
}

/// What a chat's file holds.
#[derive(Debug, Default)]
struct Chat {
    /// The vendor's own id of the conversation, when the file says.
    id: Option<String>,
    /// The vendor's own name for the conversation, when it has one.
    summary: Option<String>,
    /// The first thing the person typed.
    first: Option<String>,
    project_dir: Option<PathBuf>,
    /// The latest moment any line carries.
    latest: Option<DateTime<Utc>>,
    /// How many messages and answers there are.
    count: u32,
    /// The messages and answers themselves, when they were asked for.
    said: Vec<Said>,
}

impl Chat {
    fn note(&mut self, said: Said, keep: bool) {
        self.count += 1;
        if said.user && self.first.is_none() {
            self.first = Some(said.text.clone());
        }
        if keep {
            self.said.push(said);
        }
    }

    /// The vendor's name for the chat, else the start of its first message.
    fn title(&self) -> Option<String> {
        let line = |text: &String| title_line(text);
        self.summary.as_ref().and_then(line).or_else(|| self.first.as_ref().and_then(line))
    }
}

/// The first line of `text` that is not empty, as a title: cut to a
/// sensible length.
fn title_line(text: &str) -> Option<String> {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    let mut title: String = line.chars().take(TITLE_CHARS).collect();
    if line.chars().count() > TITLE_CHARS {
        title.push('…');
    }
    Some(title)
}

fn moment(value: &Value) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value.as_str()?).ok().map(|ts| ts.with_timezone(&Utc))
}

/// Parse an RFC3339 string or a Unix epoch timestamp (seconds or milliseconds).
fn moment_any(value: &Value) -> Option<DateTime<Utc>> {
    if let Some(ts) = moment(value) {
        return Some(ts);
    }
    let raw = value.as_i64().or_else(|| value.as_f64().map(|n| n as i64))?;
    if raw <= 0 {
        return None;
    }
    // Values >= 10^12 are treated as milliseconds; smaller values as seconds.
    if raw >= 1_000_000_000_000 {
        DateTime::from_timestamp_millis(raw)
    } else {
        DateTime::from_timestamp(raw, 0)
    }
}

/// Extract plain text from a message content value (string or array of content blocks).
fn loose_text(content: &Value) -> Option<String> {
    text_of(content, &["text", "input_text", "output_text", "markdown"], &[]).or_else(|| {
        let blocks = content.as_array()?;
        let parts: Vec<String> = blocks
            .iter()
            .filter_map(|block| {
                block
                    .as_str()
                    .or_else(|| block["text"].as_str())
                    .or_else(|| block["content"].as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            })
            .collect();
        (!parts.is_empty()).then(|| parts.join("\n\n"))
    })
}

fn first_str<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|key| value.get(*key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()))
}

fn first_ts(value: &Value, keys: &[&str]) -> Option<DateTime<Utc>> {
    keys.iter().find_map(|key| value.get(*key).and_then(moment_any))
}

fn role_is_user(role: &str) -> Option<bool> {
    match role.trim().to_ascii_lowercase().as_str() {
        "user" | "human" => Some(true),
        "assistant" | "model" | "ai" | "agent" => Some(false),
        _ => None,
    }
}

fn note_metadata(chat: &mut Chat, obj: &Value) {
    if chat.id.is_none() {
        chat.id =
            first_str(obj, &["sessionId", "session_id", "threadId", "thread_id", "id"]).map(str::to_string);
    }
    if chat.summary.is_none() {
        chat.summary = first_str(obj, &["title", "summary", "name"]).map(str::to_string);
    }
    if chat.project_dir.is_none() {
        chat.project_dir =
            first_str(obj, &["cwd", "project_dir", "projectDir", "directory", "workspace", "workspacePath"])
                .map(PathBuf::from);
    }
    let ts = first_ts(obj, &["updatedAt", "updated_at", "timestamp", "ts", "createdAt", "created_at"])
        .or_else(|| obj.get("time").and_then(|t| first_ts(t, &["updated", "created"])));
    if ts > chat.latest {
        chat.latest = ts;
    }
}

/// Parse one generic message object (used by Cursor, OpenCode, Antigravity, Pi, T3 Code).
fn generic_message(chat: &mut Chat, obj: &Value, keep: bool) {
    let ts = first_ts(obj, &["timestamp", "ts", "createdAt", "created_at", "updatedAt"])
        .or_else(|| obj.get("time").and_then(|t| first_ts(t, &["created", "updated"])));
    if ts > chat.latest {
        chat.latest = ts;
    }
    // Pi / Claude-like wrapper: `{ type: "message", message: { role, content } }`
    let inner = obj.get("message").filter(|m| m.is_object()).unwrap_or(obj);
    let role = first_str(inner, &["role", "sender", "author"]).or_else(|| {
        // Sometimes `type` itself is `"user"` or `"assistant"`.
        first_str(obj, &["type"]).filter(|t| role_is_user(t).is_some())
    });
    let Some(user) = role.and_then(role_is_user) else { return };
    let text = inner
        .get("content")
        .and_then(loose_text)
        .or_else(|| inner.get("parts").and_then(loose_text))
        .or_else(|| first_str(inner, &["text", "body"]).map(str::to_string))
        .or_else(|| obj.get("content").and_then(loose_text))
        .or_else(|| first_str(obj, &["text"]).map(str::to_string));
    if let Some(text) = text {
        chat.note(Said { user, text, ts }, keep);
    }
}

/// One line of a Cursor, OpenCode, Antigravity, Pi, or T3 Code JSONL transcript.
fn generic_jsonl_line(chat: &mut Chat, line: &Value, keep: bool) {
    if !line.is_object() {
        return;
    }
    note_metadata(chat, line);
    if let Some(meta) = line.get("metadata").or_else(|| line.get("session")).filter(|v| v.is_object()) {
        note_metadata(chat, meta);
    }
    generic_message(chat, line, keep);
}

/// Parse a standalone JSON chat document (Cursor, T3 Code, or inline OpenCode export).
fn parse_json_doc(value: &Value, keep: bool) -> Chat {
    let mut chat = Chat::default();
    if let Some(arr) = value.as_array() {
        for item in arr {
            generic_jsonl_line(&mut chat, item, keep);
        }
        return chat;
    }
    note_metadata(&mut chat, value);
    let list = value
        .get("messages")
        .or_else(|| value.get("conversation"))
        .or_else(|| value.get("turns"))
        .or_else(|| value.get("items"))
        .or_else(|| value.get("entries"))
        .and_then(Value::as_array);
    if let Some(items) = list {
        for item in items {
            generic_message(&mut chat, item, keep);
        }
    }
    chat
}

/// Parse an OpenCode storage session JSON file, loading messages from
/// `<storage>/message/<session_id>/*.json` (and optional `part/<message_id>/*.json`)
/// when the session file does not embed `messages` directly.
fn parse_opencode_json(path: &Path, value: &Value, keep: bool) -> Chat {
    let mut chat = parse_json_doc(value, keep);
    if chat.count > 0 {
        return chat;
    }
    let Some(session_id) =
        chat.id.clone().or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()))
    else {
        return chat;
    };
    // Locate the `storage` ancestor directory (e.g. `.../storage/session/<project>/<id>.json`).
    let storage_dir = path.ancestors().find(|ancestor| {
        ancestor.file_name().is_some_and(|name| name == "storage") && ancestor.join("message").is_dir()
    });
    let Some(storage_dir) = storage_dir else {
        return chat;
    };
    let msg_dir = storage_dir.join("message").join(&session_id);
    if !msg_dir.is_dir() {
        return chat;
    }
    let mut msg_files: Vec<PathBuf> = entries(&msg_dir).into_iter().filter(|p| is_json(p)).collect();
    msg_files.sort();
    let part_root = storage_dir.join("part");
    let mut parsed_msgs: Vec<(Option<DateTime<Utc>>, String, Value)> = Vec::new();
    for msg_file in msg_files {
        let Ok(meta) = std::fs::metadata(&msg_file) else { continue };
        if meta.len() > READ_UP_TO {
            continue;
        }
        let Ok(bytes) = std::fs::read(&msg_file) else { continue };
        let Ok(val) = serde_json::from_slice::<Value>(&bytes) else { continue };
        let ts = first_ts(&val, &["createdAt", "created_at", "timestamp", "ts"])
            .or_else(|| val.get("time").and_then(|t| first_ts(t, &["created", "updated"])));
        let name = msg_file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        parsed_msgs.push((ts, name, val));
    }
    parsed_msgs.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    for (ts, _, msg_val) in parsed_msgs {
        if ts > chat.latest {
            chat.latest = ts;
        }
        let Some(user) = first_str(&msg_val, &["role", "sender"]).and_then(role_is_user) else {
            continue;
        };
        let mut text = msg_val
            .get("content")
            .and_then(loose_text)
            .or_else(|| msg_val.get("parts").and_then(loose_text))
            .or_else(|| first_str(&msg_val, &["text"]).map(str::to_string));
        if text.is_none() {
            if let Some(msg_id) = first_str(&msg_val, &["id"]) {
                let pdir = part_root.join(msg_id);
                if pdir.is_dir() {
                    let mut pfiles: Vec<PathBuf> =
                        entries(&pdir).into_iter().filter(|p| is_json(p)).collect();
                    pfiles.sort();
                    let mut parts_text = Vec::new();
                    for pfile in pfiles {
                        let Ok(pbytes) = std::fs::read(&pfile) else { continue };
                        let Ok(pval) = serde_json::from_slice::<Value>(&pbytes) else { continue };
                        if pval["type"].as_str().is_none_or(|t| t == "text") {
                            if let Some(t) = first_str(&pval, &["text", "content"]) {
                                parts_text.push(t.to_string());
                            }
                        }
                    }
                    if !parts_text.is_empty() {
                        text = Some(parts_text.join("\n\n"));
                    }
                }
            }
        }
        if let Some(text) = text {
            chat.note(Said { user, text, ts }, keep);
        }
    }
    chat
}

/// The text of a message: a plain string, or the pieces of kind `kinds` of
/// a list, without those that start with one of `not_typed`.
fn text_of(content: &Value, kinds: &[&str], not_typed: &[&str]) -> Option<String> {
    let typed = |text: &str| {
        let text = text.trim();
        (!text.is_empty() && !not_typed.iter().any(|start| text.starts_with(start))).then(|| text.to_string())
    };
    let parts: Vec<String> = match content {
        Value::String(text) => typed(text).into_iter().collect(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|block| block["type"].as_str().is_some_and(|kind| kinds.contains(&kind)))
            .filter_map(|block| block["text"].as_str().and_then(typed))
            .collect(),
        _ => Vec::new(),
    };
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

/// One line of a Claude Code conversation.
fn claude_line(chat: &mut Chat, line: &Value, keep: bool) {
    // A helper's side conversation, or something Claude Code noted itself.
    if line["isSidechain"].as_bool() == Some(true) || line["isMeta"].as_bool() == Some(true) {
        return;
    }
    let ts = moment(&line["timestamp"]);
    if ts > chat.latest {
        chat.latest = ts;
    }
    if chat.project_dir.is_none() {
        chat.project_dir = line["cwd"].as_str().filter(|cwd| !cwd.is_empty()).map(PathBuf::from);
    }
    if chat.id.is_none() {
        chat.id = line["sessionId"].as_str().map(str::to_string);
    }
    let content = &line["message"]["content"];
    match line["type"].as_str() {
        // A user line that carries only tool results was not typed: it has
        // no text of its own and is skipped.
        Some("user") => {
            if let Some(text) = text_of(content, &["text"], &CLAUDE_NOT_TYPED) {
                chat.note(Said { user: true, text, ts }, keep);
            }
        }
        // Thinking and tool calls are left out; the answer is the text.
        Some("assistant") => {
            if let Some(text) = text_of(content, &["text"], &[]) {
                chat.note(Said { user: false, text, ts }, keep);
            }
        }
        Some("summary") if chat.summary.is_none() => {
            chat.summary = line["summary"].as_str().map(str::to_string).filter(|s| !s.trim().is_empty());
        }
        _ => {}
    }
}

/// One line of a Codex conversation (a "rollout").
fn codex_line(chat: &mut Chat, line: &Value, keep: bool) {
    let ts = moment(&line["timestamp"]);
    if ts > chat.latest {
        chat.latest = ts;
    }
    let payload = &line["payload"];
    match line["type"].as_str() {
        Some("session_meta") => {
            if chat.id.is_none() {
                chat.id = payload["id"].as_str().map(str::to_string);
            }
            if chat.project_dir.is_none() {
                chat.project_dir = payload["cwd"].as_str().filter(|cwd| !cwd.is_empty()).map(PathBuf::from);
            }
        }
        Some("response_item") if payload["type"] == "message" => {
            let content = &payload["content"];
            match payload["role"].as_str() {
                Some("user") => {
                    if let Some(text) = text_of(content, &["input_text"], &CODEX_NOT_TYPED) {
                        chat.note(Said { user: true, text, ts }, keep);
                    }
                }
                Some("assistant") => {
                    if let Some(text) = text_of(content, &["output_text"], &[]) {
                        chat.note(Said { user: false, text, ts }, keep);
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
}

/// Read a chat, line by line. `keep` says whether the messages themselves
/// are wanted, or only what a list shows.
fn read_chat(source: &str, lines: impl BufRead, keep: bool) -> Chat {
    let mut chat = Chat::default();
    for line in lines.split(b'\n') {
        // Up to the first thing that cannot be read at all.
        let Ok(line) = line else { break };
        let Ok(line) = serde_json::from_slice::<Value>(&line) else { continue };
        match source {
            CLAUDE => claude_line(&mut chat, &line, keep),
            CODEX => codex_line(&mut chat, &line, keep),
            _ => generic_jsonl_line(&mut chat, &line, keep),
        }
    }
    chat
}

/// Read a chat from a file on disk (either `.jsonl` or `.json`), bounded by `READ_UP_TO`.
fn read_chat_file(source: &str, path: &Path, keep: bool) -> Option<Chat> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > READ_UP_TO {
        return None;
    }
    if is_json(path) && source != CLAUDE && source != CODEX {
        let bytes = std::fs::read(path).ok()?;
        let value = serde_json::from_slice::<Value>(&bytes).ok()?;
        return Some(if source == OPENCODE {
            parse_opencode_json(path, &value, keep)
        } else {
            parse_json_doc(&value, keep)
        });
    }
    let file = std::fs::File::open(path).ok()?;
    Some(read_chat(source, BufReader::new(file), keep))
}

/// A file that holds a chat.
struct Found {
    source: &'static str,
    path: PathBuf,
    modified: SystemTime,
    size: u64,
}

fn found(source: &'static str, path: PathBuf) -> Option<Found> {
    let about = std::fs::metadata(&path).ok()?;
    about.is_file().then(|| Found {
        source,
        path,
        modified: about.modified().unwrap_or(SystemTime::UNIX_EPOCH),
        size: about.len(),
    })
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir).map(|all| all.flatten().map(|entry| entry.path()).collect()).unwrap_or_default()
}

fn is_jsonl(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension == "jsonl")
}

fn is_json(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension == "json")
}

fn walk_matching(
    dir: &Path,
    deeper: u8,
    source: &'static str,
    match_file: &dyn Fn(&Path) -> bool,
    skip_dir: &dyn Fn(&Path) -> bool,
    out: &mut Vec<Found>,
) {
    for path in entries(dir) {
        if path.is_dir() {
            if deeper > 0 && !skip_dir(&path) {
                walk_matching(&path, deeper - 1, source, match_file, skip_dir, out);
            }
        } else if match_file(&path) {
            out.extend(found(source, path));
        }
    }
}

/// Cursor transcripts (`.jsonl` or `.json` under `<root>`).
fn cursor_files(root: &Path) -> Vec<Found> {
    let mut out = Vec::new();
    walk_matching(root, 4, CURSOR, &|p| is_jsonl(p) || is_json(p), &|_| false, &mut out);
    out
}

/// OpenCode sessions (`storage/session/**/*.json` or `.jsonl`/`.json` under `<root>`).
fn opencode_files(root: &Path) -> Vec<Found> {
    let mut out = Vec::new();
    let sessions_dir = root.join("storage").join("session");
    if sessions_dir.is_dir() {
        walk_matching(&sessions_dir, 4, OPENCODE, &|p| is_json(p) || is_jsonl(p), &|_| false, &mut out);
    }
    walk_matching(
        root,
        2,
        OPENCODE,
        &|p| is_jsonl(p) || is_json(p),
        &|d| d.file_name().is_some_and(|n| n == "storage" || n == "message" || n == "part"),
        &mut out,
    );
    out
}

/// Antigravity transcripts (`conversations/*.jsonl`, `brain/*/transcript*.jsonl`, or `.jsonl` under `<root>`).
fn antigravity_files(root: &Path) -> Vec<Found> {
    let mut out = Vec::new();
    let conv_dir = root.join("conversations");
    let brain_dir = root.join("brain");
    if conv_dir.is_dir() {
        walk_matching(&conv_dir, 2, ANTIGRAVITY, &is_jsonl, &|_| false, &mut out);
    }
    if brain_dir.is_dir() {
        walk_matching(
            &brain_dir,
            2,
            ANTIGRAVITY,
            &|p| {
                is_jsonl(p)
                    && p.file_name()
                        .is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().starts_with("transcript"))
            },
            &|_| false,
            &mut out,
        );
    }
    if !conv_dir.is_dir() && !brain_dir.is_dir() {
        walk_matching(root, 3, ANTIGRAVITY, &is_jsonl, &|_| false, &mut out);
    }
    out
}

/// Pi RPC/JSONL sessions (`agent/sessions/**/*.jsonl`, `sessions/**/*.jsonl`, or `.jsonl` under `<root>`).
fn pi_files(root: &Path) -> Vec<Found> {
    let mut out = Vec::new();
    let agent_sessions = root.join("agent").join("sessions");
    let direct_sessions = root.join("sessions");
    if agent_sessions.is_dir() {
        walk_matching(&agent_sessions, 4, PI, &is_jsonl, &|_| false, &mut out);
    } else if direct_sessions.is_dir() {
        walk_matching(&direct_sessions, 4, PI, &is_jsonl, &|_| false, &mut out);
    } else {
        walk_matching(root, 4, PI, &is_jsonl, &|_| false, &mut out);
    }
    out
}

/// T3 Code JSON/JSONL session transcripts under `<root>`.
fn t3code_files(root: &Path) -> Vec<Found> {
    let mut out = Vec::new();
    walk_matching(root, 4, T3CODE, &|p| is_jsonl(p) || is_json(p), &|_| false, &mut out);
    out
}

/// `<root>/projects/<folder>/<session id>.jsonl`.
fn claude_files(root: &Path) -> Vec<Found> {
    entries(&root.join("projects"))
        .iter()
        .flat_map(|project| entries(project))
        .filter(|path| is_jsonl(path))
        .filter_map(|path| found(CLAUDE, path))
        .collect()
}

/// `<root>/sessions/YYYY/MM/DD/rollout-*.jsonl`.
fn codex_files(root: &Path) -> Vec<Found> {
    fn walk(dir: &Path, deeper: u8, out: &mut Vec<Found>) {
        for path in entries(dir) {
            let rollout = path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("rollout-") && is_jsonl(&path));
            if rollout {
                out.extend(found(CODEX, path));
            } else if deeper > 0 && path.is_dir() {
                walk(&path, deeper - 1, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(&root.join("sessions"), 3, &mut out);
    out
}

/// Where the supported programs keep their chats on this computer.
#[derive(Clone, Default)]
struct Roots {
    claude: Option<PathBuf>,
    codex: Option<PathBuf>,
    cursor: Option<PathBuf>,
    opencode: Option<PathBuf>,
    antigravity: Option<PathBuf>,
    pi: Option<PathBuf>,
    t3code: Option<PathBuf>,
}

impl Roots {
    fn here() -> Self {
        let root = |variable: &str, parts: &[&str]| match std::env::var_os(variable) {
            Some(dir) if !dir.is_empty() => Some(PathBuf::from(dir)),
            _ => octet_core::paths::user_home().map(|mut home| {
                for part in parts {
                    home.push(part);
                }
                home
            }),
        };
        Self {
            claude: root(CLAUDE_DIR, &[".claude"]),
            codex: root(CODEX_DIR, &[".codex"]),
            cursor: root(CURSOR_DIR, &[".cursor"]),
            opencode: root(OPENCODE_DIR, &[".local", "share", "opencode"]),
            antigravity: root(ANTIGRAVITY_DIR, &[".gemini", "antigravity"]),
            pi: root(PI_DIR, &[".pi"]),
            t3code: root(T3CODE_DIR, &[".t3code"]),
        }
    }

    /// The chats of `source` (of both when `None`), newest first, each with
    /// the file it is in.
    fn chats(&self, source: Option<&str>) -> Vec<(ImportableChat, PathBuf)> {
        let mut files = self.files(source);
        files.sort_by_key(|file| std::cmp::Reverse(file.modified));
        files.truncate(LISTED);
        let mut chats: Vec<(ImportableChat, PathBuf)> =
            files.into_iter().filter_map(|file| listed(&file).map(|chat| (chat, file.path))).collect();
        chats.sort_by_key(|(chat, _)| std::cmp::Reverse(chat.updated_at));
        chats
    }
}

impl Roots {
    /// Every file of `source` (of all supported sources when `None`) that may hold a chat.
    fn files(&self, source: Option<&str>) -> Vec<Found> {
        let mut files = Vec::new();
        let want = |name: &str| source.is_none() || source == Some(name);
        if let Some(root) = self.claude.as_ref().filter(|_| want(CLAUDE)) {
            files.extend(claude_files(root));
        }
        if let Some(root) = self.codex.as_ref().filter(|_| want(CODEX)) {
            files.extend(codex_files(root));
        }
        if let Some(root) = self.cursor.as_ref().filter(|_| want(CURSOR)) {
            files.extend(cursor_files(root));
        }
        if let Some(root) = self.opencode.as_ref().filter(|_| want(OPENCODE)) {
            files.extend(opencode_files(root));
        }
        if let Some(root) = self.antigravity.as_ref().filter(|_| want(ANTIGRAVITY)) {
            files.extend(antigravity_files(root));
        }
        if let Some(root) = self.pi.as_ref().filter(|_| want(PI)) {
            files.extend(pi_files(root));
        }
        if let Some(root) = self.t3code.as_ref().filter(|_| want(T3CODE)) {
            files.extend(t3code_files(root));
        }
        files
    }

    /// The file of the chat `id` of `source`: the one the list shows under
    /// that id, else (the list stops at the newest ones) the one named
    /// after it. Claude Code names a chat's file after its id; Codex puts
    /// the id at the end of the file's name. No file is opened to look.
    fn file_of(&self, source: &str, id: &str) -> Option<PathBuf> {
        let listed =
            self.chats(Some(source)).into_iter().find(|(chat, _)| chat.source == source && chat.id == id);
        if let Some((_, file)) = listed {
            return Some(file);
        }
        if id.trim().is_empty() {
            return None;
        }
        let mut named = self.files(Some(source)).into_iter().filter(|file| {
            let stem =
                file.path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
            if source == CODEX {
                stem.contains(id)
            } else {
                stem == id
            }
        });
        // Two files that both fit say nothing about which one is meant.
        match (named.next(), named.next()) {
            (Some(only), None) => Some(only.path),
            _ => None,
        }
    }
}

/// What a list says about the chat in `file`. `None` for a file without a
/// single message in it.
fn listed(file: &Found) -> Option<ImportableChat> {
    let name = file.path.file_stem()?.to_string_lossy().into_owned();
    let modified = DateTime::<Utc>::from(file.modified);
    if file.size > READ_UP_TO {
        return Some(ImportableChat {
            source: file.source.to_string(),
            id: name.clone(),
            title: name,
            project_dir: None,
            updated_at: modified,
            messages: 0,
        });
    }
    let chat = read_chat_file(file.source, &file.path, false)?;
    if chat.count == 0 {
        return None;
    }
    Some(ImportableChat {
        source: file.source.to_string(),
        // Claude Code names the file after the conversation; other tools may
        // carry the conversation's id inside.
        id: match (file.source, &chat.id) {
            (CLAUDE, _) => name.clone(),
            (_, Some(id)) => id.clone(),
            _ => name.clone(),
        },
        title: chat.title().unwrap_or(name),
        project_dir: chat.project_dir,
        updated_at: chat.latest.unwrap_or(modified),
        messages: chat.count,
    })
}

/// The log a brought-in chat starts with: its messages and answers, at the
/// moments they were written where the file says, and a line saying where
/// it came from (`from`: the program's or the machine's name). `fallback`
/// is the moment for what carries none.
fn import_log(from: &str, said: Vec<Said>, fallback: DateTime<Utc>) -> Vec<Event> {
    let count = said.len();
    let mut ts = fallback;
    let mut log: Vec<Event> = said
        .into_iter()
        .map(|said| {
            ts = said.ts.unwrap_or(ts);
            let kind = match said.user {
                true => EventKind::UserMessage {
                    text: said.text,
                    steer: false,
                    attachments: Vec::new(),
                    by_octet: false,
                    from_thread: None,
                    from_title: None,
                },
                false => EventKind::AssistantMessage { text: said.text },
            };
            Event { seq: None, ts, kind }
        })
        .collect();
    let messages = if count == 1 { "1 message".to_string() } else { format!("{count} messages") };
    log.push(Event {
        seq: None,
        ts: Utc::now(),
        kind: EventKind::Info {
            text: format!("Brought in from {from} ({messages}). The next message continues it here."),
        },
    });
    for (index, event) in log.iter_mut().enumerate() {
        event.seq = Some(index as u64 + 1);
    }
    log
}

/// A chat read and written down as a thread's log, waiting for its thread.
struct Staged {
    title: String,
    project_dir: PathBuf,
    /// The folder the log was written into.
    dir: PathBuf,
}

/// Find the chat, read it, and write its log into `dir`.
fn stage(roots: &Roots, source: &str, id: &str, dir: PathBuf) -> Result<Staged> {
    let Some(file) = roots.file_of(source, id) else {
        bail!("There is no such {} chat on this computer any more.", source_name(source));
    };
    let modified = std::fs::metadata(&file).and_then(|about| about.modified()).map(DateTime::<Utc>::from);
    let Some(chat) = read_chat_file(source, &file, true) else {
        bail!("That chat is too large or could not be read.");
    };
    if chat.said.is_empty() {
        bail!("That chat has no messages to bring in.");
    }
    let Some(project_dir) = chat.project_dir.clone() else {
        bail!("That chat does not say which folder it was in, so Octet cannot tell where to continue it.");
    };
    if !project_dir.is_dir() {
        bail!(
            "The folder this chat was in ({}) no longer exists, so it cannot be brought in.",
            project_dir.display()
        );
    }
    let title = chat.title().unwrap_or_else(|| id.to_string());
    let log = import_log(source_name(source), chat.said, modified.unwrap_or_else(|_| Utc::now()));
    write_log(&dir, &log)?;
    Ok(Staged { title, project_dir, dir })
}

/// Write a thread's first log into `dir`. Nothing is left behind when it
/// cannot be written.
fn write_log(dir: &Path, log: &[Event]) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let written = (|| -> Result<()> {
        let mut out =
            std::fs::OpenOptions::new().write(true).create_new(true).open(dir.join("events.jsonl"))?;
        for event in log {
            let mut line = serde_json::to_string(event)?;
            line.push('\n');
            out.write_all(line.as_bytes())?;
        }
        out.flush()?;
        Ok(())
    })();
    if written.is_err() {
        let _ = std::fs::remove_dir_all(dir);
    }
    written
}

/// The longest name of the machine a conversation came from.
const FROM_CHARS: usize = 60;

/// Where a conversation came from, as the line in its log names it: one
/// line, of a sensible length.
fn one_line(from: &str) -> String {
    let line = from.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default();
    let plain: String = line.chars().filter(|c| !c.is_control()).take(FROM_CHARS).collect();
    match plain.trim() {
        "" => "another machine".to_string(),
        name => name.to_string(),
    }
}

/// Check a conversation that was read elsewhere and write it down as a
/// thread's log in `dir` (see `Request::ThreadAdopt`).
fn stage_adopted(
    project_dir: PathBuf,
    title: Option<String>,
    from: &str,
    messages: Vec<AdoptedMessage>,
    dir: PathBuf,
) -> Result<Staged> {
    if messages.is_empty() {
        bail!("There are no messages to continue here.");
    }
    if messages.len() > ADOPT_MESSAGES {
        bail!(
            "That conversation has {} messages, and at most {ADOPT_MESSAGES} can be continued on another \
             machine.",
            messages.len()
        );
    }
    let text: usize = messages.iter().map(|message| message.text.len()).sum();
    if text > ADOPT_TEXT {
        bail!("That conversation is longer than 8 MB of text, which is the most that can be continued on another machine.");
    }
    let mut said = Vec::with_capacity(messages.len());
    for (number, message) in messages.into_iter().enumerate() {
        let number = number + 1;
        let user = match message.role.as_str() {
            "user" => true,
            "assistant" => false,
            _ => bail!(
                "Message {number} is neither the person's (`user`) nor the AI's (`assistant`), so the \
                 conversation was not continued here."
            ),
        };
        if message.text.trim().is_empty() {
            bail!("Message {number} has no text, so the conversation was not continued here.");
        }
        said.push(Said { user, text: message.text, ts: message.ts });
    }
    if !project_dir.is_absolute() || !project_dir.is_dir() {
        bail!(
            "The folder {} is not on this computer, so the conversation cannot be continued here.",
            project_dir.display()
        );
    }
    let from = one_line(from);
    let title = title
        .as_deref()
        .and_then(title_line)
        .or_else(|| said.iter().find(|said| said.user).and_then(|said| title_line(&said.text)))
        .unwrap_or_else(|| format!("Continued from {from}"));
    let fallback = said.iter().find_map(|said| said.ts).unwrap_or_else(Utc::now);
    let log = import_log(&from, said, fallback);
    write_log(&dir, &log)?;
    Ok(Staged { title, project_dir, dir })
}

/// A new thread for a log that was staged: made on the loop, and the log
/// moved into its folder. A thread whose log could not be moved there is
/// put away (archived) rather than left without its conversation.
fn take_staged(engine: &mut Engine, conn: u64, staged: Result<Staged>) -> Result<Response> {
    let staged = staged?;
    let created = engine.request(
        conn,
        Request::ThreadCreate {
            project_dir: staged.project_dir,
            target: None,
            account: None,
            permission: None,
            title: Some(staged.title),
            profile: None,
            isolation: None,
        },
    );
    let thread = match created {
        Ok(Response::Thread(thread)) => thread.meta.id,
        Ok(_) => {
            let _ = std::fs::remove_dir_all(&staged.dir);
            bail!("Octet ran into a problem doing that.")
        }
        Err(err) => {
            let _ = std::fs::remove_dir_all(&staged.dir);
            return Err(err);
        }
    };
    // (A move within one folder: nothing the loop waits for.)
    if let Err(err) = std::fs::rename(&staged.dir, engine.paths.thread_dir(&thread)) {
        // A thread without its conversation is of no use.
        let _ = std::fs::remove_dir_all(&staged.dir);
        if let Some(snapshot) = engine.threads.get_mut(&thread) {
            snapshot.meta.archived = true;
        }
        engine.saved(&thread);
        bail!("Octet could not store the chat on this computer: {err}");
    }
    Ok(Response::Thread(engine.thread(&thread)?.clone()))
}

fn known(source: &str) -> Result<()> {
    if !ALL_SOURCES.contains(&source) {
        bail!(
            "Octet can bring in chats from Claude Code (`claude`), Codex (`codex`), Cursor (`cursor`), \
             OpenCode (`opencode`), Antigravity (`antigravity`), Pi (`pi`), and T3 Code (`t3code`), not from `{source}`."
        );
    }
    Ok(())
}

impl Engine {
    /// The chats that can be brought in, newest first.
    pub(super) fn importable(&self, reply: Reply, source: Option<String>) -> Result<Option<Response>> {
        if let Some(source) = &source {
            known(source)?;
        }
        let roots = Roots::here();
        self.later(
            reply,
            move || Ok(roots.chats(source.as_deref())),
            |_, chats| Ok(Response::Importable(chats?.into_iter().map(|(chat, _)| chat).collect())),
        );
        Ok(None)
    }

    /// Turn a chat into a new thread in the chat's project folder, on the
    /// model new threads start on.
    pub(super) fn import(&self, reply: Reply, source: String, id: String) -> Result<Option<Response>> {
        known(&source)?;
        let roots = Roots::here();
        // The log is written next to the threads' folders first, and moved
        // into place once the thread it belongs to exists.
        let staging = self.paths.threads_dir().join(format!("import-{}", octet_core::new_id()));
        self.later(
            reply,
            move || stage(&roots, &source, &id, staging),
            move |engine, staged| take_staged(engine, reply.conn, staged),
        );
        Ok(None)
    }

    /// Continue a conversation that was read elsewhere as a new thread in
    /// `project_dir`, on the model new threads start on.
    pub(super) fn adopt(
        &self,
        reply: Reply,
        project_dir: PathBuf,
        title: Option<String>,
        from: String,
        messages: Vec<AdoptedMessage>,
    ) -> Result<Option<Response>> {
        let staging = self.paths.threads_dir().join(format!("import-{}", octet_core::new_id()));
        self.later(
            reply,
            move || stage_adopted(project_dir, title, &from, messages, staging),
            move |engine, staged| take_staged(engine, reply.conn, staged),
        );
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn jsonl(lines: &[Value]) -> String {
        lines.iter().map(|line| format!("{line}\n")).collect()
    }

    fn brief(chat: &Chat) -> Vec<(bool, &str)> {
        chat.said.iter().map(|said| (said.user, said.text.as_str())).collect()
    }

    fn claude_chat() -> String {
        let user = |content: Value, ts: &str| {
            json!({ "type": "user", "cwd": "/work/app", "sessionId": "s-1", "timestamp": ts,
                    "message": { "role": "user", "content": content } })
        };
        let assistant = |content: Value, ts: &str| {
            json!({ "type": "assistant", "cwd": "/work/app", "sessionId": "s-1", "timestamp": ts,
                    "message": { "role": "assistant", "content": content } })
        };
        let mut side = user(json!("a helper's own question"), "2026-03-01T10:00:30Z");
        side["isSidechain"] = json!(true);
        let mut meta = user(json!("Caveat: noted by the program"), "2026-03-01T10:00:31Z");
        meta["isMeta"] = json!(true);
        let mut text = jsonl(&[
            json!({ "type": "summary", "summary": "Fixing the login page", "leafUuid": "x" }),
            json!({ "type": "file-history-snapshot", "snapshot": {} }),
            user(json!("<command-name>/clear</command-name>"), "2026-03-01T09:59:00Z"),
            user(json!("<local-command-stdout>done</local-command-stdout>"), "2026-03-01T09:59:01Z"),
            user(json!("Fix the login page\nplease"), "2026-03-01T10:00:00Z"),
            assistant(
                json!([{ "type": "thinking", "thinking": "hm" }, { "type": "text", "text": "Looking at it." }]),
                "2026-03-01T10:00:05Z",
            ),
            assistant(
                json!([{ "type": "tool_use", "id": "t1", "name": "Read", "input": {} }]),
                "2026-03-01T10:00:06Z",
            ),
            user(
                json!([{ "type": "tool_result", "tool_use_id": "t1", "content": "file text" }]),
                "2026-03-01T10:00:07Z",
            ),
            side,
            meta,
            assistant(json!([{ "type": "text", "text": "It is fixed." }]), "2026-03-01T10:00:20Z"),
            user(
                json!([{ "type": "text", "text": "<system-reminder>be nice</system-reminder>" },
                       { "type": "text", "text": "Thanks, and the tests?" }]),
                "2026-03-01T10:01:00Z",
            ),
        ]);
        // Lines that are not what they should be.
        text.push_str("this is not json\n{\"type\":\"user\",\"message\":\n\n[1,2,3]\n\"just text\"\n");
        text.push_str(&jsonl(&[
            json!({ "type": "user", "message": { "content": 7 } }),
            json!({ "type": "assistant", "message": {} }),
            json!({ "type": "from-the-future", "message": { "content": "?" } }),
            assistant(json!("They pass."), "not a time"),
        ]));
        text
    }

    #[test]
    fn reads_what_was_typed_and_answered_in_claude_code() {
        let chat = read_chat(CLAUDE, claude_chat().as_bytes(), true);
        assert_eq!(
            brief(&chat),
            [
                (true, "Fix the login page\nplease"),
                (false, "Looking at it."),
                (false, "It is fixed."),
                (true, "Thanks, and the tests?"),
                (false, "They pass."),
            ]
        );
        assert_eq!(chat.count, 5);
        assert_eq!(chat.id.as_deref(), Some("s-1"));
        assert_eq!(chat.project_dir.as_deref(), Some(Path::new("/work/app")));
        assert_eq!(chat.title().as_deref(), Some("Fixing the login page"));
        assert_eq!(chat.latest, Some("2026-03-01T10:01:00Z".parse().unwrap()));
        assert_eq!(chat.said[0].ts, Some("2026-03-01T10:00:00Z".parse().unwrap()));
        assert_eq!(chat.said[4].ts, None, "a time that cannot be read is no time");

        // For a list: the same facts, without keeping the messages.
        let cheap = read_chat(CLAUDE, claude_chat().as_bytes(), false);
        assert!(cheap.said.is_empty());
        assert_eq!((cheap.count, cheap.title()), (5, chat.title()));

        // Without a summary the first typed message names the chat.
        let unnamed = claude_chat().replace("\"summary\"", "\"other\"");
        assert_eq!(
            read_chat(CLAUDE, unnamed.as_bytes(), false).title().as_deref(),
            Some("Fix the login page")
        );
        let long = json!({ "type": "user", "message": { "content": "é".repeat(200) } }).to_string();
        let title = read_chat(CLAUDE, long.as_bytes(), false).title().unwrap();
        assert_eq!(title.chars().count(), TITLE_CHARS + 1);
        assert!(title.ends_with('…'));
        assert!(read_chat(CLAUDE, "".as_bytes(), true).title().is_none());
    }

    fn codex_chat() -> String {
        let message = |role: &str, kind: &str, text: &str, ts: &str| {
            json!({ "timestamp": ts, "type": "response_item",
                    "payload": { "type": "message", "role": role, "content": [{ "type": kind, "text": text }] } })
        };
        let mut text = jsonl(&[
            json!({ "timestamp": "2026-03-02T08:00:00Z", "type": "session_meta",
                    "payload": { "id": "0199-abc", "cwd": "/work/api", "originator": "codex_cli_rs" } }),
            message(
                "user",
                "input_text",
                "<environment_context>\n<cwd>/work/api</cwd>\n</environment_context>",
                "2026-03-02T08:00:01Z",
            ),
            message(
                "user",
                "input_text",
                "<user_instructions>be brief</user_instructions>",
                "2026-03-02T08:00:01Z",
            ),
            message("user", "input_text", "Add a health check", "2026-03-02T08:00:02Z"),
            json!({ "timestamp": "2026-03-02T08:00:02Z", "type": "event_msg",
                    "payload": { "type": "user_message", "message": "Add a health check" } }),
            json!({ "timestamp": "2026-03-02T08:00:03Z", "type": "response_item",
                    "payload": { "type": "reasoning", "summary": [] } }),
            json!({ "timestamp": "2026-03-02T08:00:04Z", "type": "response_item",
                    "payload": { "type": "function_call", "name": "shell", "arguments": "{}" } }),
            message("assistant", "output_text", "Added /health.", "2026-03-02T08:00:09Z"),
            message("developer", "input_text", "not for the user", "2026-03-02T08:00:10Z"),
            json!({ "timestamp": "2026-03-02T08:00:11Z", "type": "turn_context", "payload": {} }),
        ]);
        text.push_str(
            "{ broken\n\n{\"type\":\"response_item\"}\n{\"type\":\"response_item\",\"payload\":7}\n",
        );
        text
    }

    #[test]
    fn reads_what_was_typed_and_answered_in_codex() {
        let chat = read_chat(CODEX, codex_chat().as_bytes(), true);
        assert_eq!(brief(&chat), [(true, "Add a health check"), (false, "Added /health.")]);
        assert_eq!(chat.id.as_deref(), Some("0199-abc"));
        assert_eq!(chat.project_dir.as_deref(), Some(Path::new("/work/api")));
        assert_eq!(chat.title().as_deref(), Some("Add a health check"));
        assert_eq!(chat.latest, Some("2026-03-02T08:00:11Z".parse().unwrap()));
        assert_eq!(chat.said[1].ts, Some("2026-03-02T08:00:09Z".parse().unwrap()));
        // Each program's files are read as its own: the other reader finds nothing.
        assert_eq!(read_chat(CLAUDE, codex_chat().as_bytes(), true).count, 0);
        assert_eq!(read_chat(CODEX, claude_chat().as_bytes(), true).count, 0);
    }

    #[test]
    fn a_chat_becomes_a_log_in_its_own_order_and_time() {
        let at = |text: &str| text.parse::<DateTime<Utc>>().unwrap();
        let fallback = at("2026-01-01T00:00:00Z");
        let said = vec![
            Said { user: true, text: "no time on this one".into(), ts: None },
            Said { user: false, text: "first answer".into(), ts: Some(at("2026-03-01T10:00:05Z")) },
            Said { user: true, text: "nor on this".into(), ts: None },
        ];
        let log = import_log(source_name(CODEX), said, fallback);
        assert_eq!(log.iter().map(|event| event.seq.unwrap()).collect::<Vec<_>>(), [1, 2, 3, 4]);
        assert_eq!(
            log[0].kind,
            EventKind::UserMessage {
                text: "no time on this one".into(),
                steer: false,
                attachments: Vec::new(),
                by_octet: false,
                from_thread: None,
                from_title: None,
            }
        );
        assert_eq!(log[1].kind, EventKind::AssistantMessage { text: "first answer".into() });
        assert_eq!(
            [log[0].ts, log[1].ts, log[2].ts],
            [fallback, at("2026-03-01T10:00:05Z"), at("2026-03-01T10:00:05Z")],
            "a message without a time takes the one before it"
        );
        let told = "Brought in from Codex (3 messages). The next message continues it here.";
        assert_eq!(log[3].kind, EventKind::Info { text: told.into() });
        let one =
            import_log(source_name(CLAUDE), vec![Said { user: true, text: "hi".into(), ts: None }], fallback);
        let told = "Brought in from Claude Code (1 message). The next message continues it here.";
        assert_eq!(one[1].kind, EventKind::Info { text: told.into() });
    }

    #[test]
    fn a_conversation_from_elsewhere_is_checked_and_written_down() {
        let root = std::env::temp_dir().join(format!("octet-adopt-{}", octet_core::new_id()));
        std::fs::create_dir_all(&root).unwrap();
        let message =
            |role: &str, text: &str| AdoptedMessage { role: role.into(), text: text.into(), ts: None };
        let talk = || vec![message("user", "\n  Fix the login page\nplease"), message("assistant", "Fixed.")];
        let staged = |messages: Vec<AdoptedMessage>, title: Option<&str>, folder: &Path| {
            stage_adopted(
                folder.to_path_buf(),
                title.map(str::to_string),
                "PC\nsecond line",
                messages,
                root.join("s"),
            )
        };

        let made = staged(talk(), None, &root).unwrap();
        assert_eq!((made.title.as_str(), made.project_dir.as_path()), ("Fix the login page", root.as_path()));
        let log = eventlog::read(&made.dir.join("events.jsonl"), 0).unwrap();
        assert_eq!(log.len(), 3);
        let told = "Brought in from PC (2 messages). The next message continues it here.";
        assert_eq!(log[2].kind, EventKind::Info { text: told.into() });
        std::fs::remove_dir_all(&made.dir).unwrap();
        let named = staged(talk(), Some("  The login page "), &root).unwrap();
        assert_eq!(named.title, "The login page");
        std::fs::remove_dir_all(&named.dir).unwrap();

        let refused = |messages: Vec<AdoptedMessage>, folder: &Path| {
            let err = staged(messages, None, folder).err().expect("taken").to_string();
            assert!(!root.join("s").exists(), "something was left behind for: {err}");
            err
        };
        assert_eq!(refused(Vec::new(), &root), "There are no messages to continue here.");
        assert!(refused(vec![message("user", " \n")], &root).starts_with("Message 1 has no text"));
        assert!(refused(vec![message("user", "a"), message("system", "b")], &root)
            .starts_with("Message 2 is neither"));
        let many = vec![message("user", "a"); ADOPT_MESSAGES + 1];
        assert!(refused(many, &root).contains("at most 5000"));
        let long = vec![
            message("user", &"x".repeat(ADOPT_TEXT / 2)),
            message("assistant", &"y".repeat(ADOPT_TEXT / 2 + 1)),
        ];
        assert!(refused(long, &root).contains("longer than 8 MB"));
        let gone = root.join("gone");
        let err = refused(talk(), &gone);
        assert!(err.contains("is not on this computer") && err.contains("gone"), "{err}");

        assert_eq!(one_line("  Server \n PC"), "Server");
        assert_eq!(one_line("\u{7}"), "another machine");
        assert_eq!(one_line(&"é".repeat(100)).chars().count(), FROM_CHARS);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn finds_the_chats_in_both_programs_folders() {
        let root = std::env::temp_dir().join(format!("octet-import-{}", octet_core::new_id()));
        let claude = root.join("claude");
        let codex = root.join("codex");
        let project = claude.join("projects").join("-work-app");
        let day = codex.join("sessions").join("2026").join("03").join("02");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&day).unwrap();
        std::fs::write(project.join("s-1.jsonl"), claude_chat()).unwrap();
        // Neither of these is a chat anyone had.
        std::fs::write(project.join("empty.jsonl"), "{\"type\":\"summary\",\"summary\":\"Nothing\"}\n")
            .unwrap();
        std::fs::write(project.join("notes.txt"), "not a chat").unwrap();
        std::fs::write(day.join("rollout-2026-03-02T08-00-00-0199-abc.jsonl"), codex_chat()).unwrap();
        std::fs::write(day.join("other.jsonl"), codex_chat()).unwrap();

        let roots = Roots { claude: Some(claude), codex: Some(codex), ..Roots::default() };
        let all = roots.chats(None);
        let brief: Vec<(&str, &str, &str, u32)> = all
            .iter()
            .map(|(chat, _)| (chat.source.as_str(), chat.id.as_str(), chat.title.as_str(), chat.messages))
            .collect();
        assert_eq!(
            brief,
            [("codex", "0199-abc", "Add a health check", 2), ("claude", "s-1", "Fixing the login page", 5)],
            "newest first"
        );
        assert_eq!(all[0].0.project_dir.as_deref(), Some(Path::new("/work/api")));
        assert_eq!(all[0].0.updated_at, "2026-03-02T08:00:11Z".parse::<DateTime<Utc>>().unwrap());
        assert_eq!(roots.chats(Some(CLAUDE)).len(), 1);
        assert_eq!(roots.chats(Some(CODEX))[0].0.id, "0199-abc");
        // Folders that are not there hold no chats.
        let nowhere = Roots { claude: Some(root.join("gone")), ..Roots::default() };
        assert!(nowhere.chats(None).is_empty());

        // Staging: the folder a chat was in must still be there.
        let err = stage(&roots, CLAUDE, "s-1", root.join("staged")).err().unwrap().to_string();
        assert!(err.contains("no longer exists") && err.contains("app"), "{err}");
        assert!(!root.join("staged").exists());
        let err = stage(&roots, CLAUDE, "nope", root.join("staged")).err().unwrap().to_string();
        assert_eq!(err, "There is no such Claude Code chat on this computer any more.");
        assert!(known("unknown_tool").is_err() && known(CODEX).is_ok());
        for src in ALL_SOURCES {
            assert!(known(src).is_ok(), "{src} should be known");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_chat_too_old_for_the_list_is_found_by_its_id() {
        let root = std::env::temp_dir().join(format!("octet-import-{}", octet_core::new_id()));
        let claude = root.join("claude");
        let codex = root.join("codex");
        let project = claude.join("projects").join("-work-app");
        let day = codex.join("sessions").join("2025").join("01").join("01");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&day).unwrap();
        // The chats were all had in this folder, which is still there.
        let chat = |id: &str, text: &str| {
            jsonl(&[json!({ "type": "user", "cwd": root, "sessionId": id, "message": { "content": text } })])
        };
        let long_ago = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_500_000_000);
        let age = |file: &Path| {
            std::fs::File::options().write(true).open(file).unwrap().set_modified(long_ago).unwrap()
        };
        for number in 0..LISTED + 5 {
            let id = format!("chat-{number:03}");
            std::fs::write(project.join(format!("{id}.jsonl")), chat(&id, "hello")).unwrap();
        }
        let oldest = project.join("the-oldest-one.jsonl");
        std::fs::write(&oldest, chat("the-oldest-one", "From long ago")).unwrap();
        age(&oldest);
        let rollout = day.join("rollout-2025-01-01T00-00-00-0199-old.jsonl");
        let codex_lines = [
            json!({ "type": "session_meta", "payload": { "id": "0199-old", "cwd": root } }),
            json!({ "type": "response_item", "payload": { "type": "message", "role": "user",
                    "content": [{ "type": "input_text", "text": "An old Codex chat" }] } }),
        ];
        std::fs::write(&rollout, jsonl(&codex_lines)).unwrap();
        age(&rollout);

        let roots = Roots { claude: Some(claude), codex: Some(codex), ..Roots::default() };
        let listed = roots.chats(None);
        assert_eq!(listed.len(), LISTED, "the list stops at the newest ones");
        assert!(listed.iter().all(|(chat, _)| chat.id != "the-oldest-one" && chat.id != "0199-old"));

        // By its whole id it is found all the same; by a part of it, not.
        assert_eq!(roots.file_of(CLAUDE, "the-oldest-one"), Some(oldest));
        assert_eq!(roots.file_of(CLAUDE, "the-oldest"), None);
        assert_eq!(roots.file_of(CLAUDE, "chat-"), None);
        assert_eq!(roots.file_of(CLAUDE, ""), None);
        assert_eq!(roots.file_of(CODEX, "the-oldest-one"), None, "each program's chats are its own");
        assert_eq!(roots.file_of(CODEX, "0199-old"), Some(rollout));
        let staged = stage(&roots, CLAUDE, "the-oldest-one", root.join("staged")).expect("not brought in");
        assert_eq!((staged.title.as_str(), staged.project_dir.as_path()), ("From long ago", root.as_path()));
        let log = std::fs::read_to_string(staged.dir.join("events.jsonl")).unwrap();
        assert!(log.contains("From long ago") && log.contains("Claude Code (1 message)"), "{log}");
        let staged = stage(&roots, CODEX, "0199-old", root.join("staged-codex")).expect("not brought in");
        assert_eq!(staged.title, "An old Codex chat");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn imports_chats_from_cursor_opencode_antigravity_pi_and_t3code() {
        let root = std::env::temp_dir().join(format!("octet-import-all-{}", octet_core::new_id()));
        let project = root.join("my-app");
        std::fs::create_dir_all(&project).unwrap();

        // 1. Cursor JSON transcript
        let cursor_dir = root.join("cursor");
        std::fs::create_dir_all(cursor_dir.join("projects")).unwrap();
        std::fs::write(
            cursor_dir.join("projects").join("cur-1.json"),
            serde_json::to_string(&json!({
                "id": "cur-1",
                "title": "Cursor refactor",
                "workspace": project,
                "updatedAt": "2026-04-01T10:00:00Z",
                "messages": [
                    { "role": "user", "content": "Refactor the auth module", "timestamp": "2026-04-01T09:59:00Z" },
                    { "role": "assistant", "content": "Done refactoring auth.", "timestamp": "2026-04-01T10:00:00Z" }
                ]
            }))
            .unwrap(),
        )
        .unwrap();

        // 2. OpenCode storage/session + storage/message + storage/part
        let opencode_dir = root.join("opencode");
        let oc_sess = opencode_dir.join("storage").join("session").join("proj1");
        let oc_msg = opencode_dir.join("storage").join("message").join("oc-1");
        let oc_part = opencode_dir.join("storage").join("part").join("m-2");
        std::fs::create_dir_all(&oc_sess).unwrap();
        std::fs::create_dir_all(&oc_msg).unwrap();
        std::fs::create_dir_all(&oc_part).unwrap();
        std::fs::write(
            oc_sess.join("oc-1.json"),
            serde_json::to_string(&json!({
                "id": "oc-1",
                "title": "OpenCode bugfix",
                "directory": project,
                "time": { "updated": 1775037600000i64 }
            }))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(
            oc_msg.join("01-m1.json"),
            serde_json::to_string(&json!({
                "id": "m-1",
                "role": "user",
                "content": "Why does the build fail?",
                "time": { "created": 1775037500000i64 }
            }))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(
            oc_msg.join("02-m2.json"),
            serde_json::to_string(&json!({
                "id": "m-2",
                "role": "assistant",
                "time": { "created": 1775037600000i64 }
            }))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(
            oc_part.join("p1.json"),
            serde_json::to_string(&json!({ "type": "text", "text": "Missing semicolon on line 42." }))
                .unwrap(),
        )
        .unwrap();

        // 3. Antigravity conversations/*.jsonl
        let agy_dir = root.join("antigravity");
        std::fs::create_dir_all(agy_dir.join("conversations")).unwrap();
        std::fs::write(
            agy_dir.join("conversations").join("agy-1.jsonl"),
            jsonl(&[
                json!({ "sessionId": "agy-1", "cwd": project, "title": "Antigravity task", "role": "user", "text": "Add dark mode", "timestamp": "2026-04-02T12:00:00Z" }),
                json!({ "role": "model", "parts": [{ "text": "Added dark mode tokens." }], "timestamp": "2026-04-02T12:01:00Z" }),
            ]),
        )
        .unwrap();

        // 4. Pi agent/sessions/**/*.jsonl
        let pi_dir = root.join("pi");
        std::fs::create_dir_all(pi_dir.join("agent").join("sessions").join("2026")).unwrap();
        std::fs::write(
            pi_dir.join("agent").join("sessions").join("2026").join("pi-1.jsonl"),
            jsonl(&[
                json!({ "type": "session", "id": "pi-1", "cwd": project, "timestamp": "2026-04-03T08:00:00Z" }),
                json!({ "type": "message", "message": { "role": "user", "content": "Write unit tests" }, "timestamp": "2026-04-03T08:01:00Z" }),
                json!({ "type": "message", "message": { "role": "assistant", "content": [{ "type": "text", "text": "Tests added." }] }, "timestamp": "2026-04-03T08:02:00Z" }),
            ]),
        )
        .unwrap();

        // 5. T3 Code JSON session transcript
        let t3_dir = root.join("t3code");
        std::fs::create_dir_all(t3_dir.join("sessions")).unwrap();
        std::fs::write(
            t3_dir.join("sessions").join("t3-1.json"),
            serde_json::to_string(&json!({
                "id": "t3-1",
                "title": "T3 Code session",
                "projectDir": project,
                "updatedAt": "2026-04-04T15:00:00Z",
                "messages": [
                    { "role": "user", "text": "Check CI logs", "createdAt": "2026-04-04T14:58:00Z" },
                    { "role": "assistant", "text": "CI is green now.", "createdAt": "2026-04-04T15:00:00Z" }
                ]
            }))
            .unwrap(),
        )
        .unwrap();

        let roots = Roots {
            cursor: Some(cursor_dir),
            opencode: Some(opencode_dir),
            antigravity: Some(agy_dir),
            pi: Some(pi_dir),
            t3code: Some(t3_dir),
            ..Roots::default()
        };

        let all = roots.chats(None);
        assert_eq!(all.len(), 5, "all 5 new sources discovered");

        for (src, id, expected_title, expected_user, expected_assistant, expected_label) in [
            (
                CURSOR,
                "cur-1",
                "Cursor refactor",
                "Refactor the auth module",
                "Done refactoring auth.",
                "Cursor",
            ),
            (
                OPENCODE,
                "oc-1",
                "OpenCode bugfix",
                "Why does the build fail?",
                "Missing semicolon on line 42.",
                "OpenCode",
            ),
            (
                ANTIGRAVITY,
                "agy-1",
                "Antigravity task",
                "Add dark mode",
                "Added dark mode tokens.",
                "Antigravity",
            ),
            (PI, "pi-1", "Write unit tests", "Write unit tests", "Tests added.", "Pi"),
            (T3CODE, "t3-1", "T3 Code session", "Check CI logs", "CI is green now.", "T3 Code"),
        ] {
            let per_source = roots.chats(Some(src));
            assert_eq!(per_source.len(), 1, "source {src} count");
            assert_eq!(per_source[0].0.id, id);
            assert_eq!(per_source[0].0.title, expected_title);
            assert_eq!(per_source[0].0.messages, 2);

            let staged = stage(&roots, src, id, root.join(format!("staged-{src}"))).expect("stage succeeds");
            assert_eq!(staged.title, expected_title);
            assert_eq!(staged.project_dir, project);
            let log = std::fs::read_to_string(staged.dir.join("events.jsonl")).unwrap();
            assert!(log.contains(expected_user), "{src}: missing user text in {log}");
            assert!(log.contains(expected_assistant), "{src}: missing assistant text in {log}");
            assert!(log.contains(&format!("Brought in from {expected_label} (2 messages)")), "{src}: {log}");
        }

        std::fs::remove_dir_all(&root).unwrap();
    }
}
