//! Pi (`pi --mode rpc`) JSONL backend adapter.
//!
//! Drives Pi via its documented newline-delimited JSON RPC protocol over
//! standard input and output:
//! - Commands sent on stdin: `prompt` (with optional `"streamingBehavior": "steer"`
//!   when steering mid-turn) and `abort`.
//! - Events received on stdout: `response`, `agent_start`, `turn_start`,
//!   `message_update`, `message_end`, `tool_execution_start`,
//!   `tool_execution_end`, and `agent_end`.
//!
//! Stdin stays open for the entire live session; shutdown closes stdin and
//! waits up to `END_GRACE` before terminating the process tree.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use async_trait::async_trait;
use octet_core::event::{ApprovalDecision, ErrorKind, EventKind, StopReason, Usage};
use octet_core::model::{Attachment, ModelInfo};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin};

use crate::process::{find_program, provider_env, ChildJob};
use crate::provider::PI;
use crate::{
    collect_stderr, looks_busy, looks_like_limit, looks_like_spending, looks_offline, stderr_text, Backend,
    BackendOut, CompactOutcome, OutTx, SessionConfig, SteerOutcome,
};

/// The model entry that leaves the choice to Pi itself.
pub const DEFAULT_MODEL: &str = "default";

const SIGN_IN_AGAIN: &str = "Pi is not signed in on this computer. Sign in by running `pi` and `/login`, \
     or in Settings → Accounts.";

/// Default model entry offered for Pi.
pub fn default_model() -> ModelInfo {
    ModelInfo {
        id: DEFAULT_MODEL.into(),
        name: "Default".into(),
        description: "the model Pi itself is set to".into(),
        is_default: true,
        ..ModelInfo::default()
    }
}

/// Confirm `pi` is installed and return the static default model entry.
pub async fn models() -> Result<Vec<ModelInfo>> {
    find_program(&PI)?;
    Ok(vec![default_model()])
}

/// Serialize a `prompt` command for Pi's `--mode rpc` stdin.
pub fn prompt_command(id: u64, message: &str, steer: bool) -> Value {
    if steer {
        json!({
            "id": id.to_string(),
            "type": "prompt",
            "message": message,
            "streamingBehavior": "steer",
        })
    } else {
        json!({
            "id": id.to_string(),
            "type": "prompt",
            "message": message,
        })
    }
}

/// Serialize an `abort` command for Pi's `--mode rpc` stdin.
pub fn abort_command(id: u64) -> Value {
    json!({
        "id": id.to_string(),
        "type": "abort",
    })
}

/// Serialize a `compact` command for Pi's `--mode rpc` stdin.
pub fn compact_command(id: u64) -> Value {
    json!({
        "id": id.to_string(),
        "type": "compact",
    })
}

#[derive(Default)]
struct Shared {
    turn_open: bool,
    interrupted: bool,
}

pub struct PiBackend {
    child: Child,
    job: Option<ChildJob>,
    stdin: Option<ChildStdin>,
    shared: Arc<Mutex<Shared>>,
    stderr: Arc<Mutex<VecDeque<String>>>,
    next_id: u64,
}

impl PiBackend {
    pub async fn spawn(config: SessionConfig, out: OutTx) -> Result<Self> {
        let program = find_program(&PI)?;
        let mut cmd = program.command();
        provider_env(&mut cmd, &PI);
        #[cfg(unix)]
        cmd.process_group(0);

        cmd.args(["--mode", "rpc"]);
        if !config.target.model.is_empty() && config.target.model != DEFAULT_MODEL {
            cmd.args(["--model", &config.target.model]);
        }
        if let Some(session) = config.resume.as_deref().filter(|s| !s.is_empty()) {
            cmd.args(["--session", session]);
        } else {
            cmd.arg("--no-session");
        }
        cmd.current_dir(&config.cwd);

        let mut child = cmd.spawn().context("could not start Pi")?;
        let job = ChildJob::assign(&child);
        let stdin = child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
        let stderr = collect_stderr(child.stderr.take().ok_or_else(|| anyhow!("no stderr"))?);

        let shared = Arc::new(Mutex::new(Shared::default()));
        let (shared_reader, stderr_reader) = (shared.clone(), stderr.clone());
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            let mut parser = Parser::default();
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(value) = serde_json::from_str::<Value>(&line) else { continue };
                let interrupted = shared_reader.lock().unwrap().interrupted;
                let events = parser.parse(&value, interrupted);
                for event in events {
                    if matches!(event, EventKind::TurnCompleted { .. }) {
                        let mut state = shared_reader.lock().unwrap();
                        state.turn_open = false;
                        state.interrupted = false;
                    }
                    if out.send(BackendOut::Event(event)).is_err() {
                        return;
                    }
                }
            }

            // Give stderr a moment to flush before describing the exit.
            tokio::time::sleep(Duration::from_millis(100)).await;
            let (turn_open, interrupted) = {
                let mut state = shared_reader.lock().unwrap();
                (std::mem::take(&mut state.turn_open), std::mem::take(&mut state.interrupted))
            };
            if turn_open && interrupted {
                let _ = out.send(BackendOut::Event(EventKind::TurnCompleted {
                    stop: StopReason::Interrupted,
                    usage: None,
                }));
                let _ = out.send(BackendOut::Exited { error: None });
                return;
            }
            let detail = stderr_text(&stderr_reader);
            let error = if !turn_open {
                None
            } else {
                let (kind, lasting, message) = classify_error(&detail);
                if matches!(
                    kind,
                    ErrorKind::Auth | ErrorKind::Limit | ErrorKind::Overloaded | ErrorKind::Offline
                ) {
                    let _ = out.send(BackendOut::Event(EventKind::Error { message, kind, lasting }));
                    let _ = out.send(BackendOut::Event(EventKind::TurnCompleted {
                        stop: StopReason::Failed,
                        usage: None,
                    }));
                    None
                } else if !detail.is_empty() {
                    Some(format!("Pi stopped: {detail}"))
                } else {
                    Some("Pi stopped unexpectedly".to_string())
                }
            };
            let _ = out.send(BackendOut::Exited { error });
        });

        Ok(Self { child, job, stdin: Some(stdin), shared, stderr, next_id: 1 })
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    async fn write_command(&mut self, command: &Value) -> Result<()> {
        let mut line = serde_json::to_vec(command)?;
        line.push(b'\n');
        let stdin = self.stdin.as_mut().ok_or_else(|| anyhow!("Pi stdin is closed"))?;
        stdin.write_all(&line).await?;
        stdin.flush().await?;
        Ok(())
    }
}

#[async_trait]
impl Backend for PiBackend {
    async fn send(&mut self, text: &str, attachments: &[Attachment]) -> Result<()> {
        let message = crate::with_attached(text, attachments);
        {
            let mut state = self.shared.lock().unwrap();
            state.turn_open = true;
            state.interrupted = false;
        }
        let id = self.alloc_id();
        let cmd = prompt_command(id, &message, false);
        if self.write_command(&cmd).await.is_err() {
            self.shared.lock().unwrap().turn_open = false;
            tokio::time::sleep(Duration::from_millis(150)).await;
            let detail = stderr_text(&self.stderr);
            let (kind, _, msg) = classify_error(&detail);
            if kind == ErrorKind::Auth {
                bail!("{msg}");
            }
            if detail.is_empty() {
                bail!("Pi is no longer running");
            }
            bail!("Pi stopped: {detail}");
        }
        Ok(())
    }

    async fn steer(&mut self, text: &str, attachments: &[Attachment]) -> Result<SteerOutcome> {
        let message = crate::with_attached(text, attachments);
        let id = self.alloc_id();
        let cmd = prompt_command(id, &message, true);
        self.write_command(&cmd).await.context("could not steer Pi")?;
        Ok(SteerOutcome::Injected)
    }

    async fn compact(&mut self) -> Result<CompactOutcome> {
        if self.stdin.is_none() {
            return Ok(CompactOutcome::Unsupported);
        }
        let id = self.alloc_id();
        let cmd = compact_command(id);
        match self.write_command(&cmd).await {
            Ok(()) => Ok(CompactOutcome::Started),
            Err(_) => Ok(CompactOutcome::Unsupported),
        }
    }

    async fn interrupt(&mut self) -> Result<()> {
        self.shared.lock().unwrap().interrupted = true;
        let id = self.alloc_id();
        let cmd = abort_command(id);
        // Do NOT close stdin: the session remains live after an abort.
        let _ = self.write_command(&cmd).await;
        Ok(())
    }

    async fn approve(&mut self, _approval_id: &str, _decision: ApprovalDecision) -> Result<()> {
        bail!("Pi does not ask for permission through Octet")
    }

    async fn shutdown(&mut self) {
        let pid = self.child.id();
        // Close stdin first and allow END_GRACE before terminating the tree.
        drop(self.stdin.take());
        let exited = tokio::time::timeout(crate::process::end_grace(), self.child.wait()).await;
        if exited.is_err() {
            crate::process::kill_tree(pid, &mut self.child).await;
        }
        drop(self.job.take());
    }

    async fn force_kill(&mut self) {
        let pid = self.child.id();
        drop(self.stdin.take());
        crate::process::kill_tree(pid, &mut self.child).await;
        drop(self.job.take());
    }
}

/// Pure, stateful JSONL event parser for Pi's `--mode rpc` stdout stream.
#[derive(Default)]
pub struct Parser {
    pub turn_active: bool,
    accumulated_text: String,
    message_emitted: bool,
    had_error: bool,
    aborted: bool,
    session_id: Option<String>,
}

impl Parser {
    /// Translate one JSONL message from Pi into zero or more canonical events.
    pub fn parse(&mut self, msg: &Value, interrupted: bool) -> Vec<EventKind> {
        let mut events = Vec::new();

        if let Some(session_id) = msg["sessionId"]
            .as_str()
            .or_else(|| msg["session_id"].as_str())
            .filter(|id| !id.is_empty() && self.session_id.as_deref() != Some(*id))
        {
            self.session_id = Some(session_id.to_string());
            events.push(EventKind::BackendSession {
                provider: PI.id.to_string(),
                session_id: session_id.to_string(),
            });
        }

        let kind = msg["type"].as_str().unwrap_or_default();
        match kind {
            "response" => self.handle_response(msg, interrupted, &mut events),
            "agent_start" => {
                self.turn_active = true;
                self.accumulated_text.clear();
                self.message_emitted = false;
                self.had_error = false;
                self.aborted = false;
            }
            "turn_start" => {
                self.turn_active = true;
            }
            "message_update" => self.handle_message_update(msg, &mut events),
            "message_end" => self.handle_message_end(msg, &mut events),
            "tool_execution_start" => self.handle_tool_start(msg, &mut events),
            "tool_execution_end" => self.handle_tool_end(msg, &mut events),
            "agent_end" => self.handle_agent_end(msg, interrupted, &mut events),
            // Append-only protocol: ignore unknown event types gracefully.
            _ => {}
        }

        events
    }

    fn handle_response(&mut self, msg: &Value, interrupted: bool, events: &mut Vec<EventKind>) {
        let is_turn_cmd = matches!(msg["command"].as_str(), Some("prompt" | "compact"));
        if msg["success"].as_bool() == Some(false) {
            if interrupted && is_turn_cmd && !self.turn_active {
                events.push(EventKind::TurnCompleted { stop: StopReason::Interrupted, usage: None });
                return;
            }
            let raw =
                msg["error"].as_str().or_else(|| msg["message"].as_str()).unwrap_or("Pi request failed");
            let (kind, lasting, message) = classify_error(raw);
            events.push(EventKind::Error { message, kind, lasting });
            self.had_error = true;
            if is_turn_cmd && !self.turn_active {
                events.push(EventKind::TurnCompleted { stop: StopReason::Failed, usage: None });
            }
            return;
        }
        match msg["command"].as_str() {
            Some("abort") => self.aborted = true,
            Some("compact") => {
                let summary = msg["data"]["summary"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_default()
                    .to_string();
                events.push(EventKind::Compacted { summary });
                events.push(EventKind::Info {
                    text: "The conversation was compacted to free up memory.".into(),
                });
                if !self.turn_active {
                    events.push(EventKind::TurnCompleted { stop: StopReason::Completed, usage: None });
                }
            }
            _ => {}
        }
    }

    fn handle_message_update(&mut self, msg: &Value, events: &mut Vec<EventKind>) {
        let ame = &msg["assistantMessageEvent"];
        if ame.is_object() {
            let sub = ame["type"].as_str().unwrap_or_default();
            let delta = ame["delta"].as_str().unwrap_or_default();
            if delta.is_empty() {
                return;
            }
            match sub {
                "thinking_delta" | "reasoning_delta" => {
                    events.push(EventKind::ReasoningDelta { text: delta.to_string() });
                }
                "text_delta" | "" => {
                    self.accumulated_text.push_str(delta);
                    self.message_emitted = false;
                    events.push(EventKind::AssistantDelta { text: delta.to_string() });
                }
                _ => {}
            }
            return;
        }

        if let Some(delta) = msg["delta"].as_str().filter(|d| !d.is_empty()) {
            let is_thinking =
                msg["thinking"].as_bool() == Some(true) || msg["kind"].as_str() == Some("thinking");
            if is_thinking {
                events.push(EventKind::ReasoningDelta { text: delta.to_string() });
            } else {
                self.accumulated_text.push_str(delta);
                self.message_emitted = false;
                events.push(EventKind::AssistantDelta { text: delta.to_string() });
            }
        }
    }

    fn handle_message_end(&mut self, msg: &Value, events: &mut Vec<EventKind>) {
        let message = &msg["message"];
        if let Some(role) = message["role"].as_str() {
            if role != "assistant" {
                return;
            }
        }
        let extracted = extract_message_text(message)
            .or_else(|| msg["text"].as_str().map(str::to_string))
            .filter(|t| !t.is_empty());
        let final_text = extracted.unwrap_or_else(|| std::mem::take(&mut self.accumulated_text));
        self.accumulated_text.clear();
        if !final_text.is_empty() {
            self.message_emitted = true;
            events.push(EventKind::AssistantMessage { text: final_text });
        }
    }

    fn handle_tool_start(&self, msg: &Value, events: &mut Vec<EventKind>) {
        let id = msg["toolCallId"].as_str().or_else(|| msg["id"].as_str()).unwrap_or_default().to_string();
        let name = msg["toolName"].as_str().or_else(|| msg["name"].as_str()).unwrap_or("tool").to_string();
        let input = msg.get("args").or_else(|| msg.get("input")).cloned().unwrap_or(Value::Null);
        events.push(EventKind::ToolCall { id, name, input });
    }

    fn handle_tool_end(&self, msg: &Value, events: &mut Vec<EventKind>) {
        let id = msg["toolCallId"].as_str().or_else(|| msg["id"].as_str()).unwrap_or_default().to_string();
        let is_error = msg["isError"].as_bool().or_else(|| msg["is_error"].as_bool()).unwrap_or(false);
        let output = extract_tool_output(msg);
        events.push(EventKind::ToolResult { id, output, is_error });
    }

    fn handle_agent_end(&mut self, msg: &Value, interrupted: bool, events: &mut Vec<EventKind>) {
        if !self.message_emitted {
            let fallback = if !self.accumulated_text.is_empty() {
                Some(std::mem::take(&mut self.accumulated_text))
            } else {
                last_assistant_message_text(&msg["messages"])
            };
            if let Some(text) = fallback.filter(|t| !t.is_empty()) {
                events.push(EventKind::AssistantMessage { text });
            }
        }

        let stop = match msg["stopReason"].as_str().or_else(|| msg["reason"].as_str()) {
            Some("aborted" | "interrupted" | "cancelled") => StopReason::Interrupted,
            Some("error" | "failed") => StopReason::Failed,
            _ if self.aborted || interrupted => StopReason::Interrupted,
            _ if self.had_error => StopReason::Failed,
            _ => StopReason::Completed,
        };

        let usage = parse_usage(&msg["usage"]).or_else(|| {
            msg["messages"]
                .as_array()
                .and_then(|arr| arr.iter().rev().find(|m| m["role"] == "assistant"))
                .and_then(|m| parse_usage(&m["usage"]))
        });

        self.turn_active = false;
        self.accumulated_text.clear();
        self.message_emitted = false;
        self.had_error = false;
        self.aborted = false;

        events.push(EventKind::TurnCompleted { stop, usage });
    }
}

fn extract_message_text(message: &Value) -> Option<String> {
    let content = message.get("content")?;
    if let Some(text) = content.as_str() {
        return Some(text.to_string());
    }
    let blocks = content.as_array()?;
    let mut out = String::new();
    for block in blocks {
        if block["type"].as_str() == Some("text") {
            if let Some(text) = block["text"].as_str() {
                out.push_str(text);
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

fn last_assistant_message_text(messages: &Value) -> Option<String> {
    let arr = messages.as_array()?;
    arr.iter().rev().find(|m| m["role"] == "assistant").and_then(extract_message_text)
}

fn extract_tool_output(msg: &Value) -> String {
    if let Some(result) = msg.get("result") {
        if let Some(text) = result.as_str() {
            return text.to_string();
        }
        if let Some(text) = extract_message_text(result) {
            return text;
        }
        if !result.is_null() {
            return result.to_string();
        }
    }
    msg["output"].as_str().unwrap_or_default().to_string()
}

fn parse_usage(value: &Value) -> Option<Usage> {
    if !value.is_object() {
        return None;
    }
    let input_tokens = value["input"]
        .as_u64()
        .or_else(|| value["input_tokens"].as_u64())
        .or_else(|| value["inputTokens"].as_u64())
        .unwrap_or(0);
    let output_tokens = value["output"]
        .as_u64()
        .or_else(|| value["output_tokens"].as_u64())
        .or_else(|| value["outputTokens"].as_u64())
        .unwrap_or(0);
    let context_used = value["totalTokens"].as_u64().or_else(|| value["context_used"].as_u64());
    let context_window = value["contextWindow"].as_u64().or_else(|| value["context_window"].as_u64());
    let cost_usd = value["cost"]["total"].as_f64().or_else(|| value["cost_usd"].as_f64());
    if input_tokens == 0
        && output_tokens == 0
        && context_used.is_none()
        && context_window.is_none()
        && cost_usd.is_none()
    {
        return None;
    }
    Some(Usage { input_tokens, output_tokens, context_used, context_window, cost_usd })
}

fn says_auth_error(text: &str) -> bool {
    let lower = text.to_lowercase();
    [
        "not signed in",
        "not logged in",
        "not authenticated",
        "unauthenticated",
        "authentication required",
        "authentication failed",
        "unauthorized",
        "invalid api key",
        "missing api key",
        "login required",
        "run /login",
        "token expired",
        "401",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn says_rate_limit(text: &str) -> bool {
    let lower = text.to_lowercase();
    looks_like_limit(text)
        || ["rate limit", "rate_limit", "too many requests", "429"]
            .iter()
            .any(|needle| lower.contains(needle))
}

/// Classify a Pi error string into `(kind, lasting, display_message)`.
pub fn classify_error(text: &str) -> (ErrorKind, bool, String) {
    if says_auth_error(text) {
        (ErrorKind::Auth, false, SIGN_IN_AGAIN.to_string())
    } else if looks_like_spending(text) {
        (ErrorKind::Limit, true, text.to_string())
    } else if says_rate_limit(text) {
        (ErrorKind::Limit, false, text.to_string())
    } else if looks_busy(text) {
        (ErrorKind::Overloaded, false, text.to_string())
    } else if looks_offline(text) {
        (ErrorKind::Offline, false, text.to_string())
    } else {
        (ErrorKind::Backend, false, text.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_prompt_steer_and_abort_commands() {
        let prompt = prompt_command(1, "hello pi", false);
        assert_eq!(prompt, json!({ "id": "1", "type": "prompt", "message": "hello pi" }));
        assert!(prompt.get("streamingBehavior").is_none());

        let steer = prompt_command(2, "pivot", true);
        assert_eq!(
            steer,
            json!({
                "id": "2",
                "type": "prompt",
                "message": "pivot",
                "streamingBehavior": "steer"
            })
        );

        let abort = abort_command(3);
        assert_eq!(abort, json!({ "id": "3", "type": "abort" }));
    }

    #[test]
    fn parses_streaming_deltas_thinking_message_end_and_agent_end() {
        let mut parser = Parser::default();

        let start = parser.parse(&json!({ "type": "agent_start", "sessionId": "pi-sess-1" }), false);
        assert_eq!(
            start,
            vec![EventKind::BackendSession { provider: "pi".into(), session_id: "pi-sess-1".into() }]
        );
        assert!(parser.turn_active);

        let think = parser.parse(
            &json!({
                "type": "message_update",
                "assistantMessageEvent": { "type": "thinking_delta", "delta": "hmm..." }
            }),
            false,
        );
        assert_eq!(think, vec![EventKind::ReasoningDelta { text: "hmm...".into() }]);

        let d1 = parser.parse(
            &json!({
                "type": "message_update",
                "assistantMessageEvent": { "type": "text_delta", "delta": "Hello, " }
            }),
            false,
        );
        let d2 = parser.parse(&json!({ "type": "message_update", "delta": "world!" }), false);
        assert_eq!(d1, vec![EventKind::AssistantDelta { text: "Hello, ".into() }]);
        assert_eq!(d2, vec![EventKind::AssistantDelta { text: "world!".into() }]);

        let ended_msg = parser.parse(
            &json!({
                "type": "message_end",
                "message": {
                    "role": "assistant",
                    "content": [{ "type": "text", "text": "Hello, world!" }]
                }
            }),
            false,
        );
        assert_eq!(ended_msg, vec![EventKind::AssistantMessage { text: "Hello, world!".into() }]);

        let done = parser.parse(
            &json!({
                "type": "agent_end",
                "stopReason": "stop",
                "usage": {
                    "input": 100,
                    "output": 25,
                    "totalTokens": 125,
                    "contextWindow": 200000,
                    "cost": { "total": 0.004 }
                }
            }),
            false,
        );
        assert_eq!(
            done,
            vec![EventKind::TurnCompleted {
                stop: StopReason::Completed,
                usage: Some(Usage {
                    input_tokens: 100,
                    output_tokens: 25,
                    context_used: Some(125),
                    context_window: Some(200_000),
                    cost_usd: Some(0.004),
                }),
            }]
        );
        assert!(!parser.turn_active);
    }

    #[test]
    fn emits_accumulated_assistant_message_on_agent_end_when_no_message_end() {
        let mut parser = Parser::default();
        parser.parse(&json!({ "type": "agent_start" }), false);
        parser.parse(&json!({ "type": "message_update", "delta": "Part 1 " }), false);
        parser.parse(&json!({ "type": "message_update", "delta": "Part 2" }), false);

        let done = parser.parse(&json!({ "type": "agent_end" }), false);
        assert_eq!(
            done,
            vec![
                EventKind::AssistantMessage { text: "Part 1 Part 2".into() },
                EventKind::TurnCompleted { stop: StopReason::Completed, usage: None },
            ]
        );
    }

    #[test]
    fn parses_tool_execution_start_and_end() {
        let mut parser = Parser::default();
        let start = parser.parse(
            &json!({
                "type": "tool_execution_start",
                "toolCallId": "call-42",
                "toolName": "bash",
                "args": { "command": "ls" }
            }),
            false,
        );
        assert_eq!(
            start,
            vec![EventKind::ToolCall {
                id: "call-42".into(),
                name: "bash".into(),
                input: json!({ "command": "ls" }),
            }]
        );

        let end = parser.parse(
            &json!({
                "type": "tool_execution_end",
                "toolCallId": "call-42",
                "toolName": "bash",
                "result": { "content": [{ "type": "text", "text": "Cargo.toml\n" }] },
                "isError": false
            }),
            false,
        );
        assert_eq!(
            end,
            vec![EventKind::ToolResult {
                id: "call-42".into(),
                output: "Cargo.toml\n".into(),
                is_error: false,
            }]
        );
    }

    #[test]
    fn classifies_response_auth_rate_limit_and_backend_errors() {
        let mut parser = Parser::default();

        let auth = parser.parse(
            &json!({
                "type": "response",
                "command": "prompt",
                "success": false,
                "error": "Not logged in. Run /login first."
            }),
            false,
        );
        assert_eq!(auth.len(), 2);
        assert!(matches!(auth[0], EventKind::Error { kind: ErrorKind::Auth, lasting: false, .. }));
        assert_eq!(auth[1], EventKind::TurnCompleted { stop: StopReason::Failed, usage: None });

        let limit = parser.parse(
            &json!({
                "type": "response",
                "command": "prompt",
                "success": false,
                "error": "HTTP 429 rate limit exceeded"
            }),
            false,
        );
        assert_eq!(limit.len(), 2);
        assert!(matches!(limit[0], EventKind::Error { kind: ErrorKind::Limit, lasting: false, .. }));

        let other = parser.parse(
            &json!({
                "type": "response",
                "command": "prompt",
                "success": false,
                "error": "unexpected internal failure"
            }),
            false,
        );
        assert!(matches!(other[0], EventKind::Error { kind: ErrorKind::Backend, .. }));
    }

    #[test]
    fn ignores_unknown_events_gracefully() {
        let mut parser = Parser::default();
        let evs = parser.parse(&json!({ "type": "future_pi_event_v9", "payload": 123 }), false);
        assert!(evs.is_empty());
    }

    #[test]
    fn compact_command_and_response_and_startup_interrupt() {
        assert_eq!(compact_command(7), json!({ "id": "7", "type": "compact" }));

        let mut parser = Parser::default();
        let compacted = parser.parse(
            &json!({
                "type": "response",
                "command": "compact",
                "success": true,
                "data": { "summary": "Earlier turns summarized." }
            }),
            false,
        );
        assert_eq!(compacted.len(), 3);
        assert_eq!(compacted[0], EventKind::Compacted { summary: "Earlier turns summarized.".into() });
        assert!(matches!(compacted[1], EventKind::Info { .. }));
        assert_eq!(compacted[2], EventKind::TurnCompleted { stop: StopReason::Completed, usage: None });

        let mut parser = Parser::default();
        let compact_failed = parser.parse(
            &json!({
                "type": "response",
                "command": "compact",
                "success": false,
                "error": "nothing to compact"
            }),
            false,
        );
        assert_eq!(compact_failed.len(), 2);
        assert!(matches!(compact_failed[0], EventKind::Error { kind: ErrorKind::Backend, .. }));
        assert_eq!(compact_failed[1], EventKind::TurnCompleted { stop: StopReason::Failed, usage: None });

        let mut parser = Parser::default();
        let compact_interrupted = parser.parse(
            &json!({
                "type": "response",
                "command": "compact",
                "success": false,
                "error": "aborted"
            }),
            true,
        );
        assert_eq!(
            compact_interrupted,
            vec![EventKind::TurnCompleted { stop: StopReason::Interrupted, usage: None }]
        );

        // Startup interrupt: if interrupted before agent_start arrives and prompt
        // response fails, end cleanly with StopReason::Interrupted (not Failed).
        let mut parser = Parser::default();
        let interrupted = parser.parse(
            &json!({ "type": "response", "command": "prompt", "success": false, "error": "aborted" }),
            true,
        );
        assert_eq!(
            interrupted,
            vec![EventKind::TurnCompleted { stop: StopReason::Interrupted, usage: None }]
        );

        // If agent_start and agent_end arrive while interrupted is set, StopReason::Interrupted.
        let mut parser = Parser::default();
        parser.parse(&json!({ "type": "agent_start" }), true);
        let ended = parser.parse(&json!({ "type": "agent_end" }), true);
        assert_eq!(ended, vec![EventKind::TurnCompleted { stop: StopReason::Interrupted, usage: None }]);
    }
}
