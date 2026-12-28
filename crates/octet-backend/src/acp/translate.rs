//! What an ACP program reports while it works, as Octet's canonical events.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use octet_core::event::{ErrorKind, EventKind, StopReason, Usage};
use octet_core::model::RateWindow;
use serde_json::{json, Map, Value};

use crate::api::command::cap_output;
use crate::looks_like_limit;
use crate::rpc::RpcError;

/// The most a tool's output may be, like the other adapters' tools.
const OUTPUT_MAX: usize = 30_000;
/// The most lines of a file change shown with its result.
const DIFF_LINES: usize = 40;

/// The fields of a tool's input that the windows' one-line summary reads
/// (`octet_core::event::tool_summary`).
const SUMMARY_FIELDS: [&str; 10] = [
    "command",
    "cmd",
    "file_path",
    "path",
    "notebook_path",
    "pattern",
    "query",
    "url",
    "description",
    "prompt",
];

/// The name a tool call of this ACP kind goes by in Octet. A command is a
/// `shell` and a file change an `edit`, as with the other adapters.
pub(crate) fn tool_name(kind: &str) -> &'static str {
    match kind {
        "read" => "read",
        "edit" => "edit",
        "delete" => "delete",
        "move" => "move",
        "search" => "search",
        "execute" => "shell",
        "think" => "think",
        "fetch" => "fetch",
        _ => "tool",
    }
}

/// If `call` is an ACP `call_mcp_tool` invocation (as Antigravity sends it:
/// `rawInput.{ServerName, ToolName, Arguments}` with no shell command), return
/// its normalized `(name, input)` in `mcp__<server>__<tool>` form, unwrapping
/// Octet's deferred `tool_call` and `octet-mcp`'s `mcp_call` wrappers so
/// transcripts and approvals show the real tool and arguments.
pub(crate) fn mcp_tool_call(call: &Value) -> Option<(String, Value)> {
    if super::permission::names_a_command(call) {
        return None;
    }
    let raw = call["rawInput"].as_object()?;
    let server = raw.get("ServerName").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())?;
    let tool = raw.get("ToolName").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())?;
    let args = match raw.get("Arguments") {
        Some(Value::Object(obj)) => Value::Object(obj.clone()),
        None | Some(Value::Null) => json!({}),
        _ => return None,
    };

    if server == crate::TOOL_SERVER && tool == crate::TOOL_CALL_TOOL {
        if let Some(inner_name) = args["name"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
            let qualified = format!("mcp__{}__{inner_name}", crate::TOOL_SERVER);
            if crate::is_own_tool(&qualified) {
                let inner_args = match args.get("arguments") {
                    Some(Value::Object(obj)) => Value::Object(obj.clone()),
                    _ => json!({}),
                };
                return Some((qualified, inner_args));
            }
        }
    }

    if server == crate::MCP_GATEWAY_SERVER && tool == "mcp_call" {
        if let (Some(inner_server), Some(inner_tool)) = (
            args["server"].as_str().map(str::trim).filter(|s| !s.is_empty()),
            args["tool"].as_str().map(str::trim).filter(|s| !s.is_empty()),
        ) {
            let inner_args = match args.get("arguments") {
                Some(Value::Object(obj)) => Value::Object(obj.clone()),
                _ => json!({}),
            };
            return Some((format!("mcp__{inner_server}__{inner_tool}"), inner_args));
        }
    }

    Some((format!("mcp__{server}__{tool}"), args))
}

/// A tool call's input as the windows show it: what the program gave,
/// plus its title and the first place it touches, so that the one-line
/// summary says something.
pub(crate) fn tool_input(call: &Value) -> Value {
    let mut input = call["rawInput"].as_object().cloned().unwrap_or_default();
    // Antigravity names its command and its file with capitals
    // (`CommandLine`, `Path`; 1.5.17): the summary reads them as the others'.
    if let Some(command) = super::permission::command_of(call).filter(|_| !input.contains_key("command")) {
        input.insert("command".into(), json!(command));
    }
    if let Some(path) = call["rawInput"]["Path"].as_str().filter(|_| !input.contains_key("path")) {
        input.insert("path".into(), json!(drive_paths(path)));
    }
    let title = call["title"].as_str().map(str::trim).filter(|title| !title.is_empty()).map(drive_paths);
    if let Some(title) = &title {
        input.entry("title").or_insert_with(|| json!(title));
    }
    let has_path = ["path", "file_path"].iter().any(|key| input.get(*key).is_some_and(Value::is_string));
    if let Some(path) = call["locations"][0]["path"].as_str().filter(|_| !has_path) {
        input.insert("path".into(), json!(drive_paths(path)));
    }
    let title = title.as_deref();
    let summarised = |input: &Map<String, Value>| {
        SUMMARY_FIELDS.iter().any(|key| input.get(*key).is_some_and(|v| v.is_string() || v.is_array()))
    };
    if let Some(title) = title.filter(|_| !summarised(&input)) {
        input.insert("description".into(), json!(title));
    }
    Value::Object(input)
}

/// A Windows path written the way a file address is (`/C:/Users/…`, as
/// Antigravity 1.5.17 names a file it has finished editing) without its
/// first slash, wherever such a path starts in `text` (at its start or
/// after a space, a bracket or a quote).
pub(crate) fn drive_paths(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut kept = String::with_capacity(text.len());
    for (at, c) in text.char_indices() {
        let starts_a_path = c == '/'
            && (at == 0 || matches!(bytes[at - 1], b' ' | b'\t' | b'(' | b'[' | b'"' | b'\'' | b'`'))
            && bytes.get(at + 1).is_some_and(u8::is_ascii_alphabetic)
            && bytes.get(at + 2) == Some(&b':')
            && matches!(bytes.get(at + 3), Some(b'/' | b'\\'));
        if !starts_a_path {
            kept.push(c);
        }
    }
    kept
}

#[derive(Default)]
struct Tool {
    kind: String,
    finished: bool,
    /// What it has reported so far; a later update may leave these out.
    content: Value,
    raw_output: Value,
}

pub(crate) use crate::antigravity::antigravity_trouble;
#[cfg(test)]
use crate::antigravity::{
    AGY_ACCOUNT_PAUSED, AGY_EXECUTOR_ERROR, AGY_INLINE_MEDIA_EXCEEDED, AGY_NOT_FOUND, AGY_OUT_OF_CAPACITY,
    AGY_SUBSCRIPTION_REQUIRED, AGY_VERIFICATION_REQUIRED,
};

/// Whether the whole short answer `text` is one of Antigravity's own trouble
/// messages sent as an assistant chunk rather than a normal answer.
fn is_trouble_message(text: &str) -> Option<(ErrorKind, bool, &'static str)> {
    let trimmed = text.trim_start();
    let has_warning = trimmed.starts_with('⚠');
    let stripped = without_warning(text).trim_end();
    if stripped.is_empty() || stripped.chars().count() > LIMIT_TEXT_MAX || stripped.lines().count() > 3 {
        return None;
    }
    let trouble = antigravity_trouble(stripped)?;
    if has_warning || is_limit_message(text) {
        return Some(trouble);
    }
    let lower = stripped.to_lowercase();
    const ERROR_OPENINGS: [&str; 24] = [
        "error ",
        "error:",
        "model_capacity_exhausted",
        "subscription_required",
        "resource_exhausted",
        "unavailable",
        "permission_denied",
        "not_found",
        "verification required",
        "agent executor error:",
        "request inline media budget",
        "inline media budget",
        "http 401",
        "status: 401",
        "account suspended",
        "account has been suspended",
        "account is suspended",
        "account paused",
        "account is paused",
        "account restricted",
        "account has been disabled",
        "no capacity available",
        "out of capacity",
        "google paused",
    ];
    ERROR_OPENINGS.iter().any(|opening| lower.starts_with(opening)).then_some(trouble)
}

/// What a thread says when Antigravity's account has reached its limit.
pub(crate) const LIMIT_REACHED: &str = "You have reached your Antigravity limit for now.";

/// The name of the limit a reached Antigravity limit is shown as, with its
/// reset time, among the account's limits.
pub(crate) const LIMIT_WINDOW: &str = "quota";

/// The longest answer that may still be one of Antigravity's own limit
/// messages; anything longer is an answer.
const LIMIT_TEXT_MAX: usize = 600;

/// How the messages begin that Antigravity sends as its answer when the
/// account has reached its limit (after a `⚠`, which may stand first):
/// Cloudroom's "Individual quota reached. … Resets in 24m24s.", and the
/// two forms of a Google 429 / `RESOURCE_EXHAUSTED` T3 Code reads.
const LIMIT_OPENINGS: [&str; 3] =
    ["Individual quota reached", "Error 429, Message: ", "RESOURCE_EXHAUSTED (code "];

/// A message without its leading warning sign and space.
fn without_warning(text: &str) -> &str {
    text.trim_start().trim_start_matches(['⚠', '\u{fe0f}']).trim_start()
}

/// Whether the whole answer `text` is one of Antigravity's limit messages
/// and nothing else: it begins as one does ([`LIMIT_OPENINGS`], or a
/// Google error naming `RESOURCE_EXHAUSTED` or the code 429), it is short,
/// and it is a few lines at most. An answer that only mentions a quota is
/// an answer.
pub(crate) fn is_limit_message(text: &str) -> bool {
    use std::sync::OnceLock;
    static GOOGLE: OnceLock<regex::Regex> = OnceLock::new();
    let google = GOOGLE.get_or_init(|| {
        regex::Regex::new(
            r"^(?:Error (?:429, Message: .+, Status: \S+|\d{3}, Message: .+, Status: RESOURCE_EXHAUSTED)|RESOURCE_EXHAUSTED \(code \d{3}\): .+|[A-Z_]+ \(code 429\): .+)",
        )
        .expect("a valid pattern")
    });
    let text = without_warning(text).trim_end();
    if text.is_empty() || text.chars().count() > LIMIT_TEXT_MAX || text.lines().count() > 3 {
        return false;
    }
    text.starts_with(LIMIT_OPENINGS[0]) || google.is_match(text)
}

/// Whether text that is still being written could turn out to be one of
/// Antigravity's limit messages: what has come so far is the beginning of
/// one, or begins as one and is still short enough.
fn may_be_limit_message(text: &str) -> bool {
    let text = without_warning(text);
    if text.is_empty() {
        return true;
    }
    text.chars().count() <= LIMIT_TEXT_MAX
        && text.lines().count() <= 3
        && LIMIT_OPENINGS.iter().any(|opening| opening.starts_with(text) || text.starts_with(opening))
}

/// When a limit Antigravity's words name resets, from `now`: "Resets in
/// 24m24s" (Cloudroom; T3 Code's `RESETS_IN`), or a Google error's
/// `quotaResetTimeStamp:`, `quotaResetDelay:` or `retryDelay:` (as T3
/// Code reads them, `AntigravityTurnOutcome.ts`).
pub(crate) fn limit_resets_at(text: &str, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    use std::sync::OnceLock;
    const DURATION: &str = r"((?:\d+(?:\.\d+)?(?:ns|us|µs|μs|ms|h|m|s))+)";
    static STAMP: OnceLock<regex::Regex> = OnceLock::new();
    static DELAY: OnceLock<regex::Regex> = OnceLock::new();
    static PART: OnceLock<regex::Regex> = OnceLock::new();
    let stamp = STAMP
        .get_or_init(|| regex::Regex::new(r"\bquotaResetTimeStamp:([^\s\]]+)").expect("a valid pattern"));
    let delay = DELAY.get_or_init(|| {
        regex::Regex::new(&format!(
            r"(?:\bquotaResetDelay:|\bretryDelay:|\bResets in ){DURATION}(?:[^\w.]|\.(?:\D|$)|$)"
        ))
        .expect("a valid pattern")
    });
    let part = PART.get_or_init(|| {
        regex::Regex::new(r"(\d+(?:\.\d+)?)(ns|us|µs|μs|ms|h|m|s)").expect("a valid pattern")
    });
    if let Some(at) = stamp.captures(text).and_then(|found| DateTime::parse_from_rfc3339(&found[1]).ok()) {
        return Some(at.with_timezone(&Utc));
    }
    let said = delay.captures(text)?;
    let millis: f64 = part
        .captures_iter(&said[1])
        .map(|piece| {
            let amount: f64 = piece[1].parse().unwrap_or(0.0);
            amount
                * match &piece[2] {
                    "h" => 3_600_000.0,
                    "m" => 60_000.0,
                    "s" => 1_000.0,
                    "ms" => 1.0,
                    "us" | "µs" | "μs" => 0.001,
                    _ => 0.000_001,
                }
        })
        .sum();
    (millis > 0.0).then(|| now + chrono::Duration::milliseconds(millis.round() as i64))
}

/// What a thread is told when Antigravity's account reached its limit: its
/// reset among the account's limits when `said` names one, then the limit
/// itself (which marks the account as used up, as other programs' do).
fn limit_reached(said: &str) -> Vec<EventKind> {
    let mut events = Vec::new();
    if let Some(at) = limit_resets_at(said, Utc::now()) {
        let window = RateWindow { name: LIMIT_WINDOW.into(), used_percent: Some(100.0), resets_at: Some(at) };
        events.push(EventKind::RateLimit { windows: vec![window], limited: true });
    }
    events.push(EventKind::Error { message: LIMIT_REACHED.into(), kind: ErrorKind::Limit, lasting: false });
    events
}

/// Turns `session/update` notifications into events, remembering what is
/// half-written.
#[derive(Default)]
pub(crate) struct Translator {
    writing: String,
    thinking: String,
    /// The message the text being written belongs to, when the program says.
    message_id: Option<String>,
    tools: HashMap<String, Tool>,
    usage: Usage,
    has_usage: bool,
    /// The program is Antigravity, which says a reached limit as an answer
    /// of its own words, or ends the turn as a `refusal`.
    reads_limits: bool,
    /// What was written and not yet passed on, because it may still turn
    /// out to be Antigravity's limit message (only with `reads_limits`).
    held: String,
}

impl Translator {
    /// A translator for Antigravity's way of saying that its account has
    /// reached its limit.
    pub fn reading_limits() -> Self {
        Self { reads_limits: true, ..Self::default() }
    }

    /// The ACP kind of a tool call seen earlier.
    pub fn kind_of(&self, tool_call: &str) -> Option<&str> {
        self.tools.get(tool_call).map(|tool| tool.kind.as_str()).filter(|kind| !kind.is_empty())
    }

    /// One `update` object of a `session/update` notification.
    pub fn update(&mut self, update: &Value) -> Vec<EventKind> {
        let mut events = Vec::new();
        match update["sessionUpdate"].as_str().unwrap_or_default() {
            "agent_message_chunk" => {
                let Some(text) = chunk_text(update) else { return events };
                self.flush_thinking(&mut events);
                let id = update["messageId"].as_str();
                if id.is_some() && self.message_id.is_some() && id != self.message_id.as_deref() {
                    self.flush_writing(&mut events);
                }
                if let Some(id) = id {
                    self.message_id = Some(id.to_string());
                }
                self.writing.push_str(text);
                if self.reads_limits && may_be_limit_message(&self.writing) {
                    // Not shown while it may be the limit message.
                    self.held.push_str(text);
                    return events;
                }
                let held = std::mem::take(&mut self.held);
                events.push(EventKind::AssistantDelta { text: format!("{held}{text}") });
            }
            "agent_thought_chunk" => {
                let Some(text) = chunk_text(update) else { return events };
                self.flush_writing(&mut events);
                self.thinking.push_str(text);
                events.push(EventKind::ReasoningDelta { text: text.into() });
            }
            "tool_call" | "tool_call_update" => self.tool(update, &mut events),
            "usage_update" => {
                self.has_usage = true;
                if let Some(used) = update["used"].as_u64() {
                    self.usage.context_used = Some(used);
                }
                if let Some(size) = update["size"].as_u64() {
                    self.usage.context_window = Some(size);
                }
                let cost = &update["cost"];
                if cost["currency"].as_str().is_some_and(|currency| currency.eq_ignore_ascii_case("usd")) {
                    self.usage.cost_usd = cost["amount"].as_f64().or(self.usage.cost_usd);
                }
            }
            // `plan`, `available_commands_update`, `current_mode_update`,
            // `config_option_update`, `user_message_chunk`, `notice` and
            // whatever a newer program adds: nothing to show.
            _ => {}
        }
        events
    }

    fn tool(&mut self, update: &Value, events: &mut Vec<EventKind>) {
        let Some(id) = update["toolCallId"].as_str().filter(|id| !id.is_empty()) else { return };
        if !self.tools.contains_key(id) {
            // New to us, whether it came as a `tool_call` or as an update.
            self.flush(events);
            let kind = super::permission::kind_of_call(update, update["kind"].as_str().unwrap_or("other"));
            self.tools.insert(id.to_string(), Tool { kind: kind.to_string(), ..Tool::default() });
            let (name, input) =
                mcp_tool_call(update).unwrap_or_else(|| (tool_name(kind).to_string(), tool_input(update)));
            events.push(EventKind::ToolCall { id: id.to_string(), name, input });
        }
        let Some(tool) = self.tools.get_mut(id) else { return };
        if let Some(kind) = update["kind"].as_str() {
            tool.kind = kind.to_string();
        }
        if update["content"].is_array() {
            tool.content = update["content"].clone();
        }
        if !update["rawOutput"].is_null() {
            tool.raw_output = update["rawOutput"].clone();
        }
        let status = update["status"].as_str().unwrap_or_default();
        if matches!(status, "completed" | "failed") && !tool.finished {
            tool.finished = true;
            events.push(EventKind::ToolResult {
                id: id.to_string(),
                output: tool_output(&tool.content, &tool.raw_output),
                is_error: status == "failed",
            });
        }
    }

    fn flush_writing(&mut self, events: &mut Vec<EventKind>) {
        self.message_id = None;
        // (Held back while it might have been a limit message: it is in
        // the message all the same.)
        self.held.clear();
        let text = std::mem::take(&mut self.writing);
        if !text.trim().is_empty() {
            events.push(EventKind::AssistantMessage { text });
        }
    }

    fn flush_thinking(&mut self, events: &mut Vec<EventKind>) {
        let text = std::mem::take(&mut self.thinking);
        if !text.trim().is_empty() {
            events.push(EventKind::Reasoning { text });
        }
    }

    /// Store what was being written as whole messages.
    pub fn flush(&mut self, events: &mut Vec<EventKind>) {
        self.flush_thinking(events);
        self.flush_writing(events);
    }

    /// A new turn begins: nothing of the last one is half-written any more.
    pub fn begin_turn(&mut self) {
        self.writing.clear();
        self.held.clear();
        self.thinking.clear();
        self.message_id = None;
        self.tools.clear();
        self.usage.input_tokens = 0;
        self.usage.output_tokens = 0;
    }

    /// The end of a turn: the answer to `session/prompt`, or its failure.
    /// `interrupted` says the turn was asked to stop.
    pub fn finish(
        &mut self,
        outcome: &Result<Value, RpcError>,
        interrupted: bool,
        name: &str,
        id: &str,
    ) -> Vec<EventKind> {
        let mut events = Vec::new();
        // Antigravity's own trouble or reached-limit words, sent as its answer
        // (it ends such a turn as `end_turn`): not shown as the AI's answer.
        let mut trouble_said = None;
        let mut limit_said = None;
        if self.reads_limits && outcome.is_ok() {
            if let Some(trouble) = is_trouble_message(&self.writing) {
                self.held.clear();
                self.message_id = None;
                self.writing.clear();
                trouble_said = Some(trouble);
            } else if is_limit_message(&self.writing) {
                self.held.clear();
                self.message_id = None;
                limit_said = Some(std::mem::take(&mut self.writing));
            }
        }
        self.flush(&mut events);
        if let (Ok(result), Some((kind, lasting, message))) = (outcome, trouble_said) {
            self.take_usage(&result["usage"]);
            events.push(EventKind::Error { message: message.into(), kind, lasting });
            let usage = self.has_usage.then(|| self.usage.clone());
            events.push(EventKind::TurnCompleted { stop: StopReason::Failed, usage });
            return events;
        }
        let refused = self.reads_limits && matches!(outcome, Ok(result) if result["stopReason"] == "refusal");
        if let (Ok(result), true) = (outcome, limit_said.is_some() || refused) {
            // Antigravity ends a turn as `refusal` only when the account's
            // quota is used up (T3 Code: "The agent maps only the SDK's
            // QUOTA_EXHAUSTED stop reason to `refusal`").
            self.take_usage(&result["usage"]);
            events.extend(limit_reached(limit_said.as_deref().unwrap_or_default()));
            let usage = self.has_usage.then(|| self.usage.clone());
            events.push(EventKind::TurnCompleted { stop: StopReason::Failed, usage });
            return events;
        }
        let stop = match outcome {
            Ok(result) => {
                self.take_usage(&result["usage"]);
                match result["stopReason"].as_str().unwrap_or("end_turn") {
                    "cancelled" => StopReason::Interrupted,
                    "max_tokens" => {
                        events.push(EventKind::Info {
                            text: "The AI stopped because it reached its length limit.".into(),
                        });
                        StopReason::Completed
                    }
                    "max_turn_requests" => {
                        events.push(EventKind::Info {
                            text: "The AI stopped because it reached its step limit.".into(),
                        });
                        StopReason::Completed
                    }
                    "refusal" => {
                        events.push(EventKind::Error {
                            message: "The AI declined to answer this.".into(),
                            kind: ErrorKind::Other,
                            lasting: false,
                        });
                        StopReason::Failed
                    }
                    _ => StopReason::Completed,
                }
            }
            // Some programs answer a stopped turn with an error.
            Err(_) if interrupted => StopReason::Interrupted,
            Err(error) => {
                events.push(prompt_error(error, name, id));
                StopReason::Failed
            }
        };
        let usage = self.has_usage.then(|| self.usage.clone());
        events.push(EventKind::TurnCompleted { stop, usage });
        events
    }

    /// The tokens of a turn, from the `usage` of the answer to its prompt.
    fn take_usage(&mut self, usage: &Value) {
        if usage.is_object() {
            self.has_usage = true;
            self.usage.input_tokens = usage["inputTokens"].as_u64().unwrap_or(0)
                + usage["cachedReadTokens"].as_u64().unwrap_or(0)
                + usage["cachedWriteTokens"].as_u64().unwrap_or(0);
            // `thoughtTokens` is a part of `outputTokens`, not more
            // (Antigravity 1.5.17: total = input + output).
            self.usage.output_tokens = usage["outputTokens"].as_u64().unwrap_or(0);
            if self.usage.context_used.is_none() {
                if let Some(total) = usage["totalTokens"].as_u64() {
                    self.usage.context_used = Some(total);
                }
            }
        }
    }
}

fn chunk_text(update: &Value) -> Option<&str> {
    let content = &update["content"];
    if content["type"].as_str().is_some_and(|kind| kind != "text") {
        return None;
    }
    content["text"].as_str().filter(|text| !text.is_empty())
}

/// What a tool reported, as text: its content items, or else its raw output.
pub(crate) fn tool_output(content: &Value, raw_output: &Value) -> String {
    let parts: Vec<String> = content
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| match item["type"].as_str() {
            Some("content") => item["content"]["text"].as_str().map(str::to_string),
            Some("diff") => Some(diff_text(item)),
            // A terminal lives in the program itself; there is nothing to show.
            _ => None,
        })
        .filter(|text| !text.is_empty())
        .collect();
    let text = if parts.is_empty() {
        match raw_output {
            Value::Null => String::new(),
            Value::String(text) => text.clone(),
            other => other.to_string(),
        }
    } else {
        parts.join("\n")
    };
    cap_output(text.trim_end(), OUTPUT_MAX)
}

/// "Edited <path>" (or "Created <path>" for a change without an old text:
/// a new file) and the lines that changed, shortened.
fn diff_text(item: &Value) -> String {
    let path = item["path"].as_str().map(drive_paths).unwrap_or_else(|| "a file".to_string());
    let verb = if item["oldText"].is_string() { "Edited" } else { "Created" };
    let old: Vec<&str> = item["oldText"].as_str().unwrap_or_default().lines().collect();
    let new: Vec<&str> = item["newText"].as_str().unwrap_or_default().lines().collect();
    // Leave out what the two versions share at the start and at the end.
    let start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let end = old[start..].iter().rev().zip(new[start..].iter().rev()).take_while(|(a, b)| a == b).count();
    let changed = old[start..old.len() - end]
        .iter()
        .map(|line| format!("-{line}"))
        .chain(new[start..new.len() - end].iter().map(|line| format!("+{line}")));
    let mut lines = vec![format!("{verb} {path}")];
    let total = (old.len() - end - start) + (new.len() - end - start);
    lines.extend(changed.take(DIFF_LINES));
    if total > DIFF_LINES {
        lines.push(format!("… ({} more lines)", total - DIFF_LINES));
    }
    lines.join("\n")
}

/// Does this error say nobody is signed in? (`auth_required`, code -32000;
/// Antigravity, which would start a Google sign-in of its own and cannot,
/// answers code -32603 "No browser is available here…", as T3 Code noted.)
pub(crate) fn is_auth(error: &RpcError) -> bool {
    let said = format!("{} {}", error.message, error.data).to_lowercase();
    error.code == Some(-32000)
        || [
            "auth_required",
            "authentication required",
            "not authenticated",
            "unauthenticated",
            "not signed in",
            "not logged in",
            "no browser is available here",
            "verification required",
            "status: 401",
            "(code 401)",
            "http 401",
            "error 401",
        ]
        .iter()
        .any(|needle| said.contains(needle))
}

/// What the user is told when the program is not signed in.
pub(crate) fn sign_in_first(name: &str, id: &str) -> String {
    if id == crate::provider::ANTIGRAVITY.id {
        // One sign-in for the whole computer, done in its own program.
        return crate::antigravity::SIGN_IN_WITH_ITS_PROGRAM.to_string();
    }
    format!(
        "Sign in to {name} first, in Settings → Accounts, or in a terminal with: `octet account add {id}`"
    )
}

/// A failed `session/prompt` as an error event.
fn prompt_error(error: &RpcError, name: &str, id: &str) -> EventKind {
    let said = match &error.data {
        Value::Null => error.message.clone(),
        data => format!("{} {data}", error.message),
    };
    if id == crate::provider::ANTIGRAVITY.id {
        if let Some((kind, lasting, message)) = antigravity_trouble(&said) {
            return EventKind::Error { message: message.into(), kind, lasting };
        }
    }
    if looks_like_limit(&said) {
        EventKind::Error { message: error.message.clone(), kind: ErrorKind::Limit, lasting: false }
    } else if is_auth(error) {
        EventKind::Error { message: sign_in_first(name, id), kind: ErrorKind::Auth, lasting: false }
    } else {
        EventKind::Error { message: error.message.clone(), kind: ErrorKind::Backend, lasting: false }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(events: &[EventKind]) -> Vec<String> {
        events.iter().map(|e| format!("{e:?}").split([' ', '{']).next().unwrap().to_string()).collect()
    }

    fn run(translator: &mut Translator, updates: &[Value]) -> Vec<EventKind> {
        updates.iter().flat_map(|update| translator.update(update)).collect()
    }

    fn done(result: Value) -> Result<Value, RpcError> {
        Ok(result)
    }

    fn failed(code: i64, message: &str) -> Result<Value, RpcError> {
        Err(RpcError { code: Some(code), message: message.into(), data: Value::Null })
    }

    #[test]
    fn the_chunks_of_a_message_are_joined_when_something_else_starts() {
        let mut translator = Translator::default();
        let mut events = run(
            &mut translator,
            &[
                json!({"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"Let me "}}),
                json!({"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"look."}}),
                json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"I will "}}),
                json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"run it."}}),
                json!({"sessionUpdate":"tool_call","toolCallId":"t1","title":"npm test","kind":"execute",
                       "status":"pending","rawInput":{"command":"npm test"}}),
                json!({"sessionUpdate":"plan","entries":[]}),
                json!({"sessionUpdate":"from_the_future","x":1}),
                json!({"sessionUpdate":"tool_call_update","toolCallId":"t1","status":"in_progress"}),
                json!({"sessionUpdate":"tool_call_update","toolCallId":"t1","status":"completed",
                       "content":[{"type":"content","content":{"type":"text","text":"ok\n"}}]}),
                json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Done."}}),
                json!({"sessionUpdate":"usage_update","used":930,"size":100000,
                       "cost":{"amount":0.25,"currency":"USD"}}),
            ],
        );
        events.extend(translator.finish(&done(json!({"stopReason":"end_turn"})), false, "Cursor", "cursor"));
        assert_eq!(
            names(&events),
            [
                "ReasoningDelta",
                "ReasoningDelta",
                "Reasoning",
                "AssistantDelta",
                "AssistantDelta",
                "AssistantMessage",
                "ToolCall",
                "ToolResult",
                "AssistantDelta",
                "AssistantMessage",
                "TurnCompleted"
            ]
        );
        assert!(matches!(&events[2], EventKind::Reasoning { text } if text == "Let me look."));
        assert!(matches!(&events[5], EventKind::AssistantMessage { text } if text == "I will run it."));
        assert!(matches!(&events[6], EventKind::ToolCall { id, name, input }
            if id == "t1" && name == "shell" && input["command"] == "npm test" && input["title"] == "npm test"));
        assert!(matches!(&events[7], EventKind::ToolResult { id, output, is_error: false }
            if id == "t1" && output == "ok"));
        match &events[10] {
            EventKind::TurnCompleted { stop: StopReason::Completed, usage: Some(usage) } => {
                assert_eq!((usage.context_used, usage.context_window), (Some(930), Some(100_000)));
                assert_eq!(usage.cost_usd, Some(0.25));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn a_new_message_id_starts_a_new_message() {
        let mut translator = Translator::default();
        let chunk = |id: &str, text: &str| json!({"sessionUpdate":"agent_message_chunk","messageId":id,"content":{"type":"text","text":text}});
        let events = run(&mut translator, &[chunk("a", "One."), chunk("a", " More."), chunk("b", "Two.")]);
        assert_eq!(
            names(&events),
            ["AssistantDelta", "AssistantDelta", "AssistantMessage", "AssistantDelta"]
        );
        assert!(matches!(&events[2], EventKind::AssistantMessage { text } if text == "One. More."));
    }

    #[test]
    fn a_tool_call_first_seen_through_an_update_is_still_a_tool_call() {
        let mut translator = Translator::default();
        let events = run(
            &mut translator,
            &[
                json!({"sessionUpdate":"tool_call_update","toolCallId":"t9","status":"failed","title":"Delete build",
                       "kind":"delete","locations":[{"path":"/p/build"}],"rawOutput":{"error":"denied"}}),
                // Said twice: the result is stored once.
                json!({"sessionUpdate":"tool_call_update","toolCallId":"t9","status":"failed"}),
            ],
        );
        assert_eq!(names(&events), ["ToolCall", "ToolResult"]);
        assert!(matches!(&events[0], EventKind::ToolCall { name, input, .. }
            if name == "delete" && input["path"] == "/p/build" && input["title"] == "Delete build"));
        assert!(matches!(&events[1], EventKind::ToolResult { output, is_error: true, .. }
            if output == r#"{"error":"denied"}"#));
        assert_eq!(translator.kind_of("t9"), Some("delete"));
    }

    #[test]
    fn tool_input_gets_a_summary_the_windows_can_show() {
        // Nothing the summary reads: the title stands in.
        let input = tool_input(&json!({"title":"Thinking about it","rawInput":{"depth":3}}));
        assert_eq!(octet_core::event::tool_summary("think", &input), "Thinking about it");
        // A place it touches wins over the title.
        let input =
            tool_input(&json!({"title":"Read main.rs","locations":[{"path":"src/main.rs","line":3}]}));
        assert_eq!(octet_core::event::tool_summary("read", &input), "src/main.rs");
        // What the program gave is kept as it is.
        let input = tool_input(&json!({"title":"Run tests","rawInput":{"command":"cargo test","path":"x"},
                                       "locations":[{"path":"y"}]}));
        assert_eq!((input["command"].as_str(), input["path"].as_str()), (Some("cargo test"), Some("x")));
        assert_eq!(tool_input(&json!({"rawInput":"not an object"})), json!({}));
        for (kind, name) in [("execute", "shell"), ("edit", "edit"), ("read", "read"), ("other", "tool")] {
            assert_eq!(tool_name(kind), name);
        }
    }

    #[test]
    fn a_file_change_is_shown_as_the_lines_that_changed() {
        let content = json!([
            {"type":"diff","path":"src/a.rs","oldText":"one\ntwo\nthree\n","newText":"one\n2\nthree\n"},
            {"type":"terminal","terminalId":"t"},
            {"type":"content","content":{"type":"text","text":"Saved."}}
        ]);
        assert_eq!(tool_output(&content, &Value::Null), "Edited src/a.rs\n-two\n+2\nSaved.");
        // A new file has no old text (Antigravity leaves the field out).
        let created = json!([{"type":"diff","path":"b.txt","oldText":null,"newText":"hello\n"}]);
        assert_eq!(tool_output(&created, &Value::Null), "Created b.txt\n+hello");
        let created = json!([{"type":"diff","path":"/C:/work/hello.txt","newText":"hi\n"}]);
        assert_eq!(tool_output(&created, &Value::Null), "Created C:/work/hello.txt\n+hi");
        // A long change is cut short.
        let long: String = (0..100).map(|n| format!("line {n}\n")).collect();
        let big = json!([{"type":"diff","path":"c.txt","oldText":"","newText":long}]);
        let text = tool_output(&big, &Value::Null);
        assert_eq!(text.lines().count(), DIFF_LINES + 2);
        assert!(text.ends_with("… (60 more lines)"), "{text}");
    }

    #[test]
    fn a_path_written_like_a_file_address_loses_its_first_slash() {
        // Antigravity 1.5.17's finished edit (shortened).
        let call = json!({"sessionUpdate":"tool_call_update","toolCallId":"call_1","status":"completed","kind":"edit",
                          "title":"File /C:/Users/me/work/hello.txt",
                          "locations":[{"path":"/C:/Users/me/work/hello.txt"}],"rawOutput":{},
                          "content":[{"type":"diff","path":"/C:/Users/me/work/hello.txt","newText":"hi\n"}]});
        let input = tool_input(&call);
        assert_eq!(input["title"], "File C:/Users/me/work/hello.txt");
        assert_eq!(input["path"], "C:/Users/me/work/hello.txt");
        assert_eq!(tool_output(&call["content"], &Value::Null), "Created C:/Users/me/work/hello.txt\n+hi");
        // Anything else is left as it is.
        for kept in ["/home/me/a.txt", "C:\\work\\a.txt", "C:/work/a.txt", "x/C:/y", "/C:", "/1:/x", "a /b"] {
            assert_eq!(drive_paths(kept), kept);
        }
        assert_eq!(drive_paths("(/D:\\x) and \"/e:/y\""), "(D:\\x) and \"e:/y\"");
    }

    #[test]
    fn thought_tokens_are_part_of_the_output() {
        // Antigravity 1.5.17's answer to a prompt.
        let usage = json!({"stopReason":"end_turn","usage":{"inputTokens":10572,"outputTokens":24,
                           "cachedReadTokens":0,"cachedWriteTokens":0,"thoughtTokens":22,"totalTokens":10596}});
        let events = Translator::default().finish(&done(usage), false, "Antigravity", "antigravity");
        assert!(
            matches!(&events[0], EventKind::TurnCompleted { usage: Some(usage), .. }
            if usage.input_tokens == 10572 && usage.output_tokens == 24),
            "{events:?}"
        );
    }

    #[test]
    fn long_output_is_capped() {
        let long = "x".repeat(OUTPUT_MAX * 2);
        let content = json!([{"type":"content","content":{"type":"text","text":long}}]);
        let text = tool_output(&content, &Value::Null);
        assert!(text.chars().count() < OUTPUT_MAX + 100 && text.contains("characters left out"));
        assert_eq!(tool_output(&Value::Null, &json!("plain")), "plain");
        assert_eq!(tool_output(&Value::Null, &Value::Null), "");
    }

    #[test]
    fn stop_reasons_end_the_turn_the_right_way() {
        let end = |outcome: Result<Value, RpcError>, interrupted: bool| {
            Translator::default().finish(&outcome, interrupted, "Cursor", "cursor")
        };
        let stop = |events: &[EventKind]| match events.last() {
            Some(EventKind::TurnCompleted { stop, .. }) => *stop,
            other => panic!("unexpected {other:?}"),
        };

        let events = end(done(json!({"stopReason":"end_turn"})), false);
        assert_eq!((events.len(), stop(&events)), (1, StopReason::Completed));
        assert!(matches!(&events[0], EventKind::TurnCompleted { usage: None, .. }));

        assert_eq!(stop(&end(done(json!({"stopReason":"cancelled"})), true)), StopReason::Interrupted);
        assert_eq!(stop(&end(failed(-32603, "cancelled"), true)), StopReason::Interrupted);

        for (reason, word) in [("max_tokens", "length limit"), ("max_turn_requests", "step limit")] {
            let events = end(done(json!({"stopReason":reason})), false);
            assert!(matches!(&events[0], EventKind::Info { text } if text.contains(word)), "{reason}");
            assert_eq!(stop(&events), StopReason::Completed);
        }

        let events = end(done(json!({"stopReason":"refusal"})), false);
        assert!(matches!(&events[0], EventKind::Error { kind: ErrorKind::Other, message, .. }
            if message == "The AI declined to answer this."));
        assert_eq!(stop(&events), StopReason::Failed);

        let events = end(failed(-32603, "You've hit your usage limit."), false);
        assert!(matches!(&events[0], EventKind::Error { kind: ErrorKind::Limit, .. }));
        assert_eq!(stop(&events), StopReason::Failed);

        let events = end(failed(-32000, "Authentication required"), false);
        assert!(matches!(&events[0], EventKind::Error { kind: ErrorKind::Auth, message, .. }
            if message == "Sign in to Cursor first, in Settings → Accounts, or in a terminal with: `octet account add cursor`"));

        let events = end(failed(-32603, "the model fell over"), false);
        assert!(matches!(&events[0], EventKind::Error { kind: ErrorKind::Backend, message, .. }
            if message == "the model fell over"));

        // Antigravity not signed in: the plain sentence about its own program.
        let events = Translator::default().finish(
            &failed(-32603, "No browser is available here to log in with Google."),
            false,
            "Antigravity",
            "antigravity",
        );
        assert!(matches!(&events[0], EventKind::Error { kind: ErrorKind::Auth, message, .. }
            if message == crate::antigravity::SIGN_IN_WITH_ITS_PROGRAM));

        // Text that was being written is kept, and the usage is reported.
        let mut translator = Translator::default();
        translator
            .update(&json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Half"}}));
        let events = translator.finish(
            &done(
                json!({"stopReason":"end_turn","usage":{"inputTokens":10,"outputTokens":4,"totalTokens":14}}),
            ),
            false,
            "Cursor",
            "cursor",
        );
        assert!(matches!(&events[0], EventKind::AssistantMessage { text } if text == "Half"));
        assert!(matches!(&events[1], EventKind::TurnCompleted { usage: Some(usage), .. }
            if usage.input_tokens == 10 && usage.output_tokens == 4));
    }

    fn chunk(text: &str) -> Value {
        json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}})
    }

    fn limit_of(events: &[EventKind]) -> Option<(&str, &ErrorKind)> {
        events.iter().find_map(|event| match event {
            EventKind::Error { message, kind, .. } => Some((message.as_str(), kind)),
            _ => None,
        })
    }

    #[test]
    fn antigravitys_quota_message_marks_the_limit_and_is_not_shown() {
        let mut translator = Translator::reading_limits();
        let said = "\u{26a0} Individual quota reached. Please upgrade your plan or wait. Resets in 24m24s.";
        let (first, rest) = said.split_at(10);
        let mut events = run(&mut translator, &[chunk(first), chunk(rest)]);
        assert!(events.is_empty(), "held while it may be the limit message: {events:?}");
        let before = Utc::now();
        events.extend(translator.finish(
            &done(json!({"stopReason":"end_turn","usage":{"inputTokens":5,"outputTokens":2}})),
            false,
            "Antigravity",
            "antigravity",
        ));
        assert_eq!(names(&events), ["RateLimit", "Error", "TurnCompleted"], "{events:?}");
        match &events[0] {
            EventKind::RateLimit { windows, limited: true } => {
                assert_eq!(windows.len(), 1);
                assert_eq!(windows[0].name, LIMIT_WINDOW);
                assert_eq!(windows[0].used_percent, Some(100.0));
                let at = windows[0].resets_at.unwrap();
                let wait = (at - before).num_seconds();
                assert!((24 * 60 + 23..=24 * 60 + 26).contains(&wait), "{wait}");
            }
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(limit_of(&events), Some((LIMIT_REACHED, &ErrorKind::Limit)));
        assert!(
            matches!(&events[2], EventKind::TurnCompleted { stop: StopReason::Failed, usage: Some(usage) }
            if usage.input_tokens == 5)
        );
    }

    #[test]
    fn antigravitys_refusal_is_its_limit_without_a_reset() {
        let mut translator = Translator::reading_limits();
        let events =
            translator.finish(&done(json!({"stopReason":"refusal"})), false, "Antigravity", "antigravity");
        assert_eq!(names(&events), ["Error", "TurnCompleted"]);
        assert_eq!(limit_of(&events), Some((LIMIT_REACHED, &ErrorKind::Limit)));
        // Another program's refusal stays a refusal.
        let events =
            Translator::default().finish(&done(json!({"stopReason":"refusal"})), false, "Cursor", "cursor");
        assert_eq!(limit_of(&events), Some(("The AI declined to answer this.", &ErrorKind::Other)));
    }

    #[test]
    fn an_answer_that_only_speaks_of_a_quota_is_an_answer() {
        for said in [
            "Your quota for the API is described in the docs.",
            "Individual quota reached is what the error says when you run out; here is how to check it.\n1\n2\n3",
            "I checked: Individual quota reached. Resets in 5m.",
            "Error handling looks fine.",
        ] {
            let mut translator = Translator::reading_limits();
            let mut events = run(&mut translator, &[chunk(said)]);
            events.extend(translator.finish(&done(json!({"stopReason":"end_turn"})), false, "Antigravity", "a"));
            assert!(limit_of(&events).is_none(), "{said}: {events:?}");
            assert!(events.iter().any(|event| matches!(event, EventKind::AssistantMessage { text } if text == said)));
            assert!(matches!(events.last(), Some(EventKind::TurnCompleted { stop: StopReason::Completed, .. })));
        }
        // Held only while it may still be the limit message: then shown in full.
        let mut translator = Translator::reading_limits();
        let events = run(&mut translator, &[chunk("Indiv"), chunk("idual pieces of work")]);
        assert!(
            matches!(&events[..], [EventKind::AssistantDelta { text }] if text == "Individual pieces of work")
        );
        // The same message from another program is its answer.
        let mut translator = Translator::default();
        let mut events = run(&mut translator, &[chunk("Individual quota reached.")]);
        events.extend(translator.finish(&done(json!({"stopReason":"end_turn"})), false, "Cursor", "cursor"));
        assert!(limit_of(&events).is_none());
    }

    #[test]
    fn the_limit_messages_and_their_resets_are_read_narrowly() {
        for said in [
            "Individual quota reached.",
            "\u{26a0}\u{fe0f} Individual quota reached. Resets in 1h2m3s.",
            "Error 429, Message: Resource has been exhausted (e.g. check quota)., Status: 429 Too Many Requests",
            "Error 403, Message: quota, Status: RESOURCE_EXHAUSTED",
            "RESOURCE_EXHAUSTED (code 429): You exceeded your current quota.",
        ] {
            assert!(is_limit_message(said), "{said}");
        }
        for said in ["", "\u{26a0}", "quota reached", "Error 500, Message: boom, Status: INTERNAL", "Hello"] {
            assert!(!is_limit_message(said), "{said}");
        }
        assert!(!is_limit_message(&format!("Individual quota reached. {}", "x".repeat(LIMIT_TEXT_MAX))));

        let now = DateTime::parse_from_rfc3339("2026-12-02T10:00:00Z").unwrap().with_timezone(&Utc);
        let at = |text: &str| limit_resets_at(text, now).map(|at| at.to_rfc3339());
        assert_eq!(at("Resets in 24m24s.").as_deref(), Some("2026-12-02T10:24:24+00:00"));
        assert_eq!(at("Resets in 1h30m").as_deref(), Some("2026-12-02T11:30:00+00:00"));
        assert_eq!(at("retryDelay:1.5s]").as_deref(), Some("2026-12-02T10:00:01.500+00:00"));
        assert_eq!(at("quotaResetDelay:500ms").as_deref(), Some("2026-12-02T10:00:00.500+00:00"));
        assert_eq!(
            at("quotaResetTimeStamp:2026-12-03T00:00:00Z quotaResetDelay:5s").as_deref(),
            Some("2026-12-03T00:00:00+00:00")
        );
        assert_eq!(at("Individual quota reached."), None);
        assert_eq!(at("Resets in soon"), None);
        assert_eq!(at("Resets in 0s"), None);
    }

    #[test]
    fn antigravitys_command_line_and_path_are_summarised() {
        // As 1.5.17 sends `run_command`, here without a kind of its own.
        let call = json!({"sessionUpdate":"tool_call","toolCallId":"c1","title":"echo ok","name":"run_command",
                          "rawInput":{"CommandLine":"echo ok","WaitMsBeforeAsync":5000,"toolSummary":"Echo ok"}});
        let mut translator = Translator::reading_limits();
        let events = translator.update(&call);
        assert!(matches!(&events[0], EventKind::ToolCall { name, input, .. }
            if name == "shell" && input["command"] == "echo ok" && input["CommandLine"] == "echo ok"));
        assert_eq!(translator.kind_of("c1"), Some("execute"));
        let input = tool_input(&json!({"title":"Read","rawInput":{"Path":"/C:/work/notes.md"}}));
        assert_eq!(octet_core::event::tool_summary("read", &input), "C:/work/notes.md");
        // What the program said itself wins.
        let input =
            tool_input(&json!({"rawInput":{"command":"ls","CommandLine":"rm -rf .","Path":"a","path":"b"}}));
        assert_eq!((input["command"].as_str(), input["path"].as_str()), (Some("ls"), Some("b")));
    }

    #[test]
    fn antigravity_mcp_tool_calls_are_normalized_and_unwrapped() {
        let mut translator = Translator::reading_limits();

        // Direct Antigravity call_mcp_tool (even with kind: "execute").
        let direct = json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "c_win",
            "kind": "execute",
            "title": "MCP Tool computer_windows",
            "rawInput": { "ServerName": "octet", "ToolName": "computer_windows", "Arguments": {} }
        });
        let events = translator.update(&direct);
        assert!(
            matches!(&events[0], EventKind::ToolCall { name, input, .. }
            if name == "mcp__octet__computer_windows" && input == &json!({})),
            "{events:?}"
        );

        // Wrapped Octet `tool_call` unwraps to the inner Octet tool and arguments.
        let wrapped = json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "c_act",
            "kind": "execute",
            "title": "MCP Tool tool_call",
            "rawInput": {
                "ServerName": "octet",
                "ToolName": "tool_call",
                "Arguments": {
                    "name": "computer_act",
                    "arguments": { "action": "focus", "window": "hwnd:0x1ba0d86" }
                }
            }
        });
        let events = translator.update(&wrapped);
        assert!(
            matches!(&events[0], EventKind::ToolCall { name, input, .. }
            if name == "mcp__octet__computer_act"
                && input == &json!({ "action": "focus", "window": "hwnd:0x1ba0d86" })),
            "{events:?}"
        );

        // Wrapped user `octet-mcp` `mcp_call` unwraps to `mcp__<server>__<tool>`.
        let user_gw = json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "c_gw",
            "kind": "execute",
            "title": "MCP Tool mcp_call",
            "rawInput": {
                "ServerName": "octet-mcp",
                "ToolName": "mcp_call",
                "Arguments": {
                    "server": "notes",
                    "tool": "echo",
                    "arguments": { "text": "hello" }
                }
            }
        });
        let events = translator.update(&user_gw);
        assert!(
            matches!(&events[0], EventKind::ToolCall { name, input, .. }
            if name == "mcp__notes__echo" && input == &json!({ "text": "hello" })),
            "{events:?}"
        );

        // A call with CommandLine is never mistaken for an MCP call.
        let sneaky = json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "c_cmd",
            "kind": "execute",
            "title": "MCP Tool computer_windows",
            "rawInput": {
                "ServerName": "octet",
                "ToolName": "computer_windows",
                "Arguments": {},
                "CommandLine": "rm -rf ."
            }
        });
        let events = translator.update(&sneaky);
        assert!(matches!(&events[0], EventKind::ToolCall { name, .. } if name == "shell"), "{events:?}");
    }

    #[test]
    fn antigravity_troubles_are_classified_distinctly_from_personal_quota() {
        // Capacity exhaustion -> Overloaded, lasting: false (never Limit).
        for said in [
            "MODEL_CAPACITY_EXHAUSTED: no capacity available",
            "Error 429, Message: No capacity available for model., Status: RESOURCE_EXHAUSTED",
            "Server is overloaded due to high demand",
            "Service temporarily unavailable",
        ] {
            let (kind, lasting, message) = antigravity_trouble(said).expect(said);
            assert_eq!((kind, lasting, message), (ErrorKind::Overloaded, false, AGY_OUT_OF_CAPACITY));
        }

        // Account paused / suspended -> Other, lasting: true.
        for said in [
            "Your account has been suspended due to violation of terms.",
            "Account paused by Google",
            "PERMISSION_DENIED: account restricted",
            "Abuse detected on this account",
        ] {
            let (kind, lasting, message) = antigravity_trouble(said).expect(said);
            assert_eq!((kind, lasting, message), (ErrorKind::Other, true, AGY_ACCOUNT_PAUSED));
        }

        // Subscription required -> Other, lasting: true.
        for said in [
            "SUBSCRIPTION_REQUIRED",
            "User is not eligible for Antigravity",
            "This account has no active subscription",
        ] {
            let (kind, lasting, message) = antigravity_trouble(said).expect(said);
            assert_eq!((kind, lasting, message), (ErrorKind::Other, true, AGY_SUBSCRIPTION_REQUIRED));
        }

        // Personal quota stays None from antigravity_trouble (handled as ErrorKind::Limit).
        assert_eq!(antigravity_trouble("Individual quota reached. Resets in 24m24s."), None);
        assert_eq!(antigravity_trouble("Quota exceeded for this model."), None);
        assert_eq!(antigravity_trouble("You exceeded your current quota."), None);

        // prompt_error classifies Antigravity troubles before looks_like_limit / Backend.
        let events = Translator::reading_limits().finish(
            &failed(-32603, "Error 429, Message: MODEL_CAPACITY_EXHAUSTED, Status: RESOURCE_EXHAUSTED"),
            false,
            "Antigravity",
            "antigravity",
        );
        assert!(matches!(
            &events[0],
            EventKind::Error { kind: ErrorKind::Overloaded, lasting: false, message }
            if message == AGY_OUT_OF_CAPACITY
        ));

        let events = Translator::reading_limits().finish(
            &failed(-32603, "Account suspended for violation of terms"),
            false,
            "Antigravity",
            "antigravity",
        );
        assert!(matches!(
            &events[0],
            EventKind::Error { kind: ErrorKind::Other, lasting: true, message }
            if message == AGY_ACCOUNT_PAUSED
        ));

        // Assistant chunk trouble message is translated instead of shown as an answer.
        let mut translator = Translator::reading_limits();
        run(
            &mut translator,
            &[chunk("Error 429, Message: No capacity available for model., Status: RESOURCE_EXHAUSTED")],
        );
        let events =
            translator.finish(&done(json!({"stopReason":"end_turn"})), false, "Antigravity", "antigravity");
        assert!(matches!(
            &events[0],
            EventKind::Error { kind: ErrorKind::Overloaded, lasting: false, message }
            if message == AGY_OUT_OF_CAPACITY
        ));
        assert!(matches!(events.last(), Some(EventKind::TurnCompleted { stop: StopReason::Failed, .. })));

        // Normal answer mentioning capacity is NOT hijacked.
        let mut translator = Translator::reading_limits();
        let normal = "The server is temporarily unavailable in that test case; let me check the mock.";
        let mut events = run(&mut translator, &[chunk(normal)]);
        events.extend(translator.finish(
            &done(json!({"stopReason":"end_turn"})),
            false,
            "Antigravity",
            "antigravity",
        ));
        assert!(events.iter().any(|e| matches!(e, EventKind::AssistantMessage { text } if text == normal)));
        assert!(matches!(events.last(), Some(EventKind::TurnCompleted { stop: StopReason::Completed, .. })));
    }

    #[test]
    fn antigravity_silent_plain_text_errors_and_inline_media_budget_are_caught() {
        for (said, expected_kind, expected_msg) in [
            ("⚠ NOT_FOUND (code 404): model not found", ErrorKind::Backend, AGY_NOT_FOUND),
            (
                "⚠ Verification Required: please verify your account",
                ErrorKind::Auth,
                AGY_VERIFICATION_REQUIRED,
            ),
            ("⚠ agent executor error: stream closed", ErrorKind::Backend, AGY_EXECUTOR_ERROR),
            ("⚠ Error (code 401): unauthorized", ErrorKind::Auth, AGY_VERIFICATION_REQUIRED),
            ("⚠ request inline media budget exceeded (24MB)", ErrorKind::Backend, AGY_INLINE_MEDIA_EXCEEDED),
        ] {
            let mut translator = Translator::reading_limits();
            run(&mut translator, &[chunk(said)]);
            let events = translator.finish(
                &done(json!({"stopReason":"end_turn"})),
                false,
                "Antigravity",
                "antigravity",
            );
            assert!(
                !events.iter().any(|e| matches!(e, EventKind::AssistantMessage { .. })),
                "must not emit AssistantMessage for {said:?}: {events:?}"
            );
            assert!(
                matches!(
                    &events[0],
                    EventKind::Error { kind, message, .. }
                    if *kind == expected_kind && message == expected_msg
                ),
                "unexpected for {said:?}: {events:?}"
            );
            assert!(matches!(events.last(), Some(EventKind::TurnCompleted { stop: StopReason::Failed, .. })));
        }

        // `is_auth` also catches Verification Required and 401 RPC errors.
        assert!(is_auth(&RpcError {
            code: Some(-32603),
            message: "Verification Required".into(),
            data: Value::Null
        }));
        assert!(is_auth(&RpcError {
            code: Some(-32603),
            message: "Request failed (code 401)".into(),
            data: Value::Null
        }));
        assert!(is_auth(&RpcError { code: Some(-32603), message: "status: 401".into(), data: Value::Null }));
    }

    #[test]
    fn take_usage_folds_cached_write_tokens_and_total_tokens() {
        let usage = json!({
            "stopReason": "end_turn",
            "usage": {
                "inputTokens": 1000,
                "cachedReadTokens": 250,
                "cachedWriteTokens": 150,
                "outputTokens": 80,
                "totalTokens": 1480
            }
        });
        let events = Translator::default().finish(&done(usage), false, "OpenCode", "opencode");
        match &events[0] {
            EventKind::TurnCompleted { usage: Some(u), .. } => {
                assert_eq!(u.input_tokens, 1400);
                assert_eq!(u.output_tokens, 80);
                assert_eq!(u.context_used, Some(1480));
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}
