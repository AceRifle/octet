//! A stand-in for the services Octet reaches with an API key.
//!
//! `octet-fake-agent api-server --port-file <file> --record <file>` listens
//! on `127.0.0.1` on a free port (tests only) and answers both wire formats
//! with streaming: Anthropic Messages (`POST /v1/messages`) and OpenAI Chat
//! Completions (`POST /v1/chat/completions`), plus a model list
//! (`GET /v1/models`). Every request is written to the record file (one JSON
//! object per line: `path`, `key`, `body`), so a test can see what was sent.
//!
//! What it answers is chosen by markers in the newest user message:
//!
//! | Marker      | Behaviour                                                |
//! |-------------|----------------------------------------------------------|
//! | *(none)*    | answers `You said: <message>`                            |
//! | `[write:<file>=<text>]` | calls `write_file` (once per marker), then says |
//! |             | what came of it                                          |
//! | `[tool]`    | calls `run_command` with `echo fake-tool-ran`            |
//! | `[read:<file>]` | calls `read_file` on that file                        |
//! | `[mcp:<tool>:<text>]` | calls the tool `<tool>` (one of a tool server of |
//! |             | the user's, as `<server>__<tool>`) with `{ "text": … }`  |
//! | `[run:<command>]` | calls `run_command` with that command; with        |
//! |             | `[seconds:<n>]` as its time limit, and with `[outside]`  |
//! |             | asking for it to be let out of the project               |
//! | `[delegate:<agent>:<model>] <task>` | calls Octet's `delegate` tool    |
//! | `[limit]`   | fails as out of credit, unless the key ends in `-funded` |
//! | `[auth]`    | fails as a key that is not accepted                      |
//! | `[busy]`    | fails as an overloaded service (529), every time         |
//! | `[slow]`    | streams for a few seconds                                |
//! | `[big]`     | reports a very large request (above any context window)  |
//! | `[model]`   | reports the model and effort of the request              |
//! | `[blind]`   | anywhere in the conversation: a request that carries a   |
//! |             | picture is refused (a model that cannot see)             |
//! | `[tools]`   | lists the tools the request offered                      |
//! | `[browser:<tool> <json>]` | calls Octet's browser tool `browser_<tool>`  |
//! |             | (several cues: several calls, in order); the results are |
//! |             | answered `Browser said: …`                               |
//! | `[ask <json>]` | calls Octet's own tool `ask` with that input (as the  |
//! |             | cue above); its result is answered `Tool said: …`        |
//! | `[tool-search-reject]` | (Anthropic) fails with 400 when `tools` uses  |
//! |             | `tool_search_tool_bm25_20251119` or `defer_loading`      |
//! | `[tool-search-anthropic:<tool>:<text>]` | (Anthropic) streams a        |
//! |             | `server_tool_use` + `tool_search_tool_result` +          |
//! |             | `tool_use` for `<tool>` with `{ "text": "<text>" }`      |
//! | `[find-tools:<query>]` | calls `octet_find_tools` with `query`         |
//! | `[call-deferred:<tool>:<text>]` | calls `octet_call_tool` for `<tool>` |
//! |             | with `arguments: { "text": "<text>" }`                   |
//!
//! A request that carries tool results is answered with `<Tool> said: …`
//! (or `… failed: …`); one without any tools is a request for a summary and
//! is answered `Summary: …`, unless it carries Octet's system prompt for
//! short texts: then it is a one-off question (a thread's name, a commit
//! message), answered as `one_shot::answer` says, written to the record
//! with `one_shot: true`, failing with `[one-shot-fail]` and taking a
//! minute with `[one-shot-slow]` in the question.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use crate::{arg_value, delegate_request, newest_message, standing};

static CALLS: AtomicU64 = AtomicU64::new(0);

pub fn serve(args: &[String]) -> i32 {
    let (Some(port_file), Some(record)) = (arg_value(args, "--port-file"), arg_value(args, "--record"))
    else {
        eprintln!("usage: octet-fake-agent api-server --port-file <file> --record <file>");
        return 2;
    };
    let listener = match TcpListener::bind(("127.0.0.1", 0)) {
        Ok(listener) => listener,
        Err(err) => {
            eprintln!("could not listen: {err}");
            return 1;
        }
    };
    let port = listener.local_addr().map(|addr| addr.port()).unwrap_or(0);
    // Written beside the file and moved over it: a reader never sees half.
    let temp = format!("{port_file}.tmp");
    if std::fs::write(&temp, port.to_string()).and_then(|()| std::fs::rename(&temp, &port_file)).is_err() {
        eprintln!("could not write {port_file}");
        return 1;
    }
    let record = Arc::new(Mutex::new(record));
    for stream in listener.incoming().flatten() {
        let record = record.clone();
        std::thread::spawn(move || {
            let _ = handle(stream, &record);
        });
    }
    0
}

struct Request {
    method: String,
    path: String,
    /// The key, from whichever header carried it.
    key: Option<String>,
    body: Value,
}

fn read_request(stream: &TcpStream) -> Option<Request> {
    let mut reader = BufReader::new(stream);
    let mut first = String::new();
    reader.read_line(&mut first).ok()?;
    let mut words = first.split_whitespace();
    let (method, path) = (words.next()?.to_string(), words.next()?.to_string());
    let (mut length, mut key) = (0usize, None);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 || line.trim().is_empty() {
            break;
        }
        let Some((name, value)) = line.split_once(':') else { continue };
        let value = value.trim();
        match name.trim().to_ascii_lowercase().as_str() {
            "content-length" => length = value.parse().unwrap_or(0),
            "x-api-key" => key = Some(value.to_string()),
            "authorization" => key = Some(value.strip_prefix("Bearer ").unwrap_or(value).to_string()),
            _ => {}
        }
    }
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).ok()?;
    Some(Request { method, path, key, body: serde_json::from_slice(&body).unwrap_or(Value::Null) })
}

fn respond_json(mut stream: &TcpStream, status: u16, body: &Value) -> std::io::Result<()> {
    let text = body.to_string();
    let reason = if status == 200 { "OK" } else { "Error" };
    write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
        text.len()
    )?;
    stream.flush()
}

/// Which of the two formats a request is in.
#[derive(Clone, Copy, PartialEq)]
enum Wire {
    Anthropic,
    OpenAi,
}

fn handle(stream: TcpStream, record: &Mutex<String>) -> std::io::Result<()> {
    let Some(request) = read_request(&stream) else { return Ok(()) };
    {
        let file = record.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut line = json!({ "method": request.method, "path": request.path, "key": request.key, "body": request.body });
        if one_shot(&request.body) {
            line["one_shot"] = json!(true);
        }
        if let Ok(mut out) = std::fs::OpenOptions::new().create(true).append(true).open(&*file) {
            let _ = out.write_all(format!("{line}\n").as_bytes());
        }
    }
    let path = request.path.split('?').next().unwrap_or_default();
    if request.key.as_deref().unwrap_or_default().is_empty() {
        return respond_json(&stream, 401, &json!({ "error": { "message": "No API key was sent." } }));
    }
    match (request.method.as_str(), path) {
        ("GET", "/v1/models") => {
            // The two services list their models at the same address here;
            // only Octet's request to Anthropic asks for a page size.
            let models = if request.path.contains("limit=") {
                json!({ "data": [
                    { "type": "model", "id": "claude-opus-5-5", "display_name": "Claude Opus 5.5" },
                    { "type": "model", "id": "claude-haiku-4-5", "display_name": "Claude Haiku 4.5" },
                ], "has_more": false })
            } else {
                json!({ "object": "list", "data": [
                    { "id": "gpt-4o", "object": "model" },
                    { "id": "gpt-5", "object": "model" },
                    { "id": "fake-unknown-size", "object": "model" },
                    { "id": "text-embedding-3-small", "object": "model" },
                ] })
            };
            respond_json(&stream, 200, &models)
        }
        ("GET", "/v1/key") => {
            let body = if request.key.as_deref().is_some_and(|k| k.contains("unlimited")) {
                json!({ "data": { "usage": 4.25, "limit": null, "limit_remaining": null } })
            } else {
                json!({ "data": {
                    "usage": 100.0,
                    "usage_monthly": 12.5,
                    "limit": 50.0,
                    "limit_remaining": 37.5,
                    "limit_reset": "monthly",
                } })
            };
            respond_json(&stream, 200, &body)
        }
        ("GET", "/v1/users/me/balance") => respond_json(
            &stream,
            200,
            &json!({ "code": 0, "status": true, "data": {
                "available_balance": 42.5,
                "cash_balance": 42.5,
                "voucher_balance": 0.0,
            } }),
        ),
        ("POST", "/v1/messages") => chat(&stream, Wire::Anthropic, &request),
        ("POST", "/v1/chat/completions") => chat(&stream, Wire::OpenAi, &request),
        _ => respond_json(&stream, 404, &json!({ "error": { "message": "The fake has nothing there." } })),
    }
}

/// What the conversation in a request ends with.
struct Ending {
    /// The newest thing the user said.
    user_text: String,
    /// The results of the tools that ran last, when the request ends in them,
    /// each with whether it failed.
    results: Vec<(String, bool)>,
    /// The tool the model called last.
    last_tool: String,
}

fn ending(wire: Wire, body: &Value) -> Ending {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let mut end = Ending { user_text: String::new(), results: Vec::new(), last_tool: String::new() };
    let text_of = |content: &Value| -> String {
        match content {
            Value::String(text) => text.clone(),
            Value::Array(blocks) => blocks
                .iter()
                .filter(|block| block["type"] == "text")
                .filter_map(|block| block["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            _ => String::new(),
        }
    };
    for message in &messages {
        match (wire, message["role"].as_str().unwrap_or_default()) {
            (_, "assistant") => {
                end.results.clear();
                let named = match wire {
                    Wire::Anthropic => message["content"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|block| block["type"] == "tool_use")
                        .filter_map(|block| block["name"].as_str())
                        .next_back(),
                    Wire::OpenAi => message["tool_calls"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|call| call["function"]["name"].as_str())
                        .next_back(),
                };
                if let Some(name) = named {
                    end.last_tool = name.to_string();
                }
            }
            (Wire::OpenAi, "tool") => {
                end.results.push((text_of(&message["content"]), false));
            }
            (_, "user") => {
                let results: Vec<(String, bool)> = message["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|block| block["type"] == "tool_result")
                    .map(|block| (text_of(&block["content"]), block["is_error"] == true))
                    .collect();
                // Several things said in a row arrive as several pieces of
                // one message; the newest is the last of them.
                let text = match &message["content"] {
                    Value::Array(blocks) => blocks
                        .iter()
                        .filter(|block| block["type"] == "text")
                        .filter_map(|block| block["text"].as_str())
                        .next_back()
                        .unwrap_or_default()
                        .to_string(),
                    other => text_of(other),
                };
                if !results.is_empty() {
                    end.results = results;
                }
                if !text.is_empty() {
                    // Something the user said after the tools ran comes first.
                    end.results.clear();
                    end.user_text = text;
                }
            }
            _ => {}
        }
    }
    end
}

/// Whether a request is one of Octet's one-off questions to a small model
/// (a thread's name, a commit message): no tools, and Octet's own system
/// prompt for these texts.
fn one_shot(body: &Value) -> bool {
    body["tools"].as_array().is_none_or(Vec::is_empty)
        && body.to_string().contains("You write short texts for Octet")
}

/// What the fake "model" does with a request.
enum Plan {
    Say { text: String, slow: bool, prompt_tokens: u64 },
    Call(Vec<(String, Value)>),
    ToolSearchAnthropic { tool: String, text: String },
    Fail(u16, Value),
}

fn plan(wire: Wire, body: &Value, key: &str) -> Plan {
    let whole = body["messages"].to_string();
    if whole.contains("[blind]")
        && (whole.contains(r#""type":"image""#) || whole.contains(r#""type":"image_url""#))
    {
        return Plan::Fail(
            400,
            json!({ "type": "error", "error": { "type": "invalid_request_error",
                    "message": "This model does not support image input." } }),
        );
    }
    let end = ending(wire, body);
    let prompt_tokens = (body.to_string().len() / 4) as u64;
    let say = |text: String| Plan::Say { text, slow: false, prompt_tokens };
    let offered: Vec<String> = body["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tool| tool["name"].as_str().or_else(|| tool["function"]["name"].as_str()))
        .map(str::to_string)
        .collect();
    if offered.is_empty() && one_shot(body) {
        let question = &end.user_text;
        if question.contains("[one-shot-fail]") {
            return Plan::Fail(
                500,
                json!({ "type": "error", "error": { "type": "api_error", "message": "The stand-in was told to fail." } }),
            );
        }
        if question.contains("[one-shot-slow]") {
            std::thread::sleep(Duration::from_secs(60));
        }
        return match crate::one_shot::answer(question) {
            Ok(text) => say(text),
            Err(why) => Plan::Fail(
                400,
                json!({ "type": "error", "error": { "type": "invalid_request_error", "message": why } }),
            ),
        };
    }
    if offered.is_empty() {
        return say(format!("Summary: the earlier conversation, in {} characters.", end.user_text.len()));
    }
    if !end.results.is_empty() {
        let tool = match end.last_tool.as_str() {
            "delegate" => "Delegate",
            "write_file" => "Write",
            "run_command" => "Command",
            browser if browser.starts_with("browser_") => "Browser",
            _ => "Tool",
        };
        let told: Vec<String> = end
            .results
            .iter()
            .map(|(text, failed)| format!("{tool} {}: {text}", if *failed { "failed" } else { "said" }))
            .collect();
        return say(told.join("\n"));
    }

    let (_, message) = standing(&end.user_text);
    let message = newest_message(message).trim();
    if wire == Wire::Anthropic
        && message.contains("[tool-search-reject]")
        && body["tools"].as_array().is_some_and(|tools| {
            tools
                .iter()
                .any(|tool| tool["type"] == "tool_search_tool_bm25_20251119" || tool["defer_loading"] == true)
        })
    {
        return Plan::Fail(
            400,
            json!({ "type": "error", "error": { "type": "invalid_request_error",
                "message": "defer_loading is not supported for this model" } }),
        );
    }
    if let Some((agent, model, task)) = delegate_request(message) {
        let mut arguments = json!({ "prompt": task });
        if !agent.is_empty() {
            arguments["agent"] = json!(agent);
        }
        if !model.is_empty() {
            arguments["model"] = json!(model);
        }
        return Plan::Call(vec![("delegate".into(), arguments)]);
    }
    if message.contains("[auth]") {
        return Plan::Fail(
            401,
            json!({ "type": "error", "error": { "type": "authentication_error", "message": "invalid x-api-key" } }),
        );
    }
    if message.contains("[busy]") {
        return Plan::Fail(
            529,
            json!({ "type": "error", "error": { "type": "overloaded_error", "message": "Overloaded" } }),
        );
    }
    if message.contains("[limit]") && !key.ends_with("-funded") {
        return match wire {
            Wire::Anthropic => Plan::Fail(
                400,
                json!({ "type": "error", "error": { "type": "invalid_request_error",
                    "message": "Your credit balance is too low to access the Anthropic API. Please go to Plans & Billing to upgrade or purchase credits." } }),
            ),
            Wire::OpenAi => Plan::Fail(
                429,
                json!({ "error": { "message": "You exceeded your current quota, please check your plan and billing details.",
                    "type": "insufficient_quota", "param": null, "code": "insufficient_quota" } }),
            ),
        };
    }
    let marked = |marker: &str| -> Vec<&str> {
        let mut found = Vec::new();
        let mut rest = message;
        while let Some(start) = rest.find(marker) {
            rest = &rest[start + marker.len()..];
            let Some(end) = rest.find(']') else { break };
            found.push(&rest[..end]);
            rest = &rest[end + 1..];
        }
        found
    };
    if wire == Wire::Anthropic {
        if let Some((tool, text)) =
            marked("[tool-search-anthropic:").first().and_then(|call| call.split_once(':'))
        {
            return Plan::ToolSearchAnthropic { tool: tool.trim().to_string(), text: text.to_string() };
        }
    }
    if let Some(query) = marked("[find-tools:").first() {
        return Plan::Call(vec![("octet_find_tools".into(), json!({ "query": query.trim() }))]);
    }
    if let Some((tool, text)) = marked("[call-deferred:").first().and_then(|call| call.split_once(':')) {
        return Plan::Call(vec![(
            "octet_call_tool".into(),
            json!({ "name": tool.trim(), "arguments": { "text": text } }),
        )]);
    }
    let writes = marked("[write:");
    if !writes.is_empty() {
        return Plan::Call(
            writes
                .into_iter()
                .map(|write| {
                    let (file, text) = write.split_once('=').unwrap_or((write, ""));
                    ("write_file".to_string(), json!({ "path": file.trim(), "content": text }))
                })
                .collect(),
        );
    }
    if let Some(command) = marked("[run:").first() {
        let mut input = json!({ "command": command });
        if let Some(seconds) = marked("[seconds:").first().and_then(|n| n.trim().parse::<u64>().ok()) {
            input["timeout_seconds"] = json!(seconds);
        }
        if message.contains("[outside]") {
            input["allow_outside_writes"] = json!(true);
        }
        return Plan::Call(vec![("run_command".into(), input)]);
    }
    if let Some(file) = marked("[read:").first() {
        return Plan::Call(vec![("read_file".into(), json!({ "path": file }))]);
    }
    // Octet's browser tools, all in one go (in order).
    let browsing = crate::browser_cues(message);
    if !browsing.is_empty() {
        return Plan::Call(browsing);
    }
    if let Some((tool, text)) = marked("[mcp:").first().and_then(|call| call.split_once(':')) {
        return Plan::Call(vec![(tool.trim().to_string(), json!({ "text": text }))]);
    }
    if message.contains("[tool]") {
        return Plan::Call(vec![("run_command".into(), json!({ "command": "echo fake-tool-ran" }))]);
    }
    if message.contains("[tools]") {
        return say(format!("Tools: {}", offered.join(", ")));
    }
    if message.contains("[model]") {
        let effort = body["output_config"]["effort"].as_str().or_else(|| body["reasoning_effort"].as_str());
        return say(format!(
            "Model: {} effort: {}",
            body["model"].as_str().unwrap_or("?"),
            effort.unwrap_or("none")
        ));
    }
    let text = format!("You said: {message}");
    if message.contains("[slow]") {
        return Plan::Say { text, slow: true, prompt_tokens };
    }
    if message.contains("[big]") {
        return Plan::Say { text, slow: false, prompt_tokens: 5_000_000 };
    }
    say(text)
}

/// A text cut in two near its middle, never inside a character.
fn halves(text: &str) -> (&str, &str) {
    let middle = text.char_indices().nth(text.chars().count() / 2).map(|(at, _)| at).unwrap_or(0);
    text.split_at(middle)
}

fn chat(mut stream: &TcpStream, wire: Wire, request: &Request) -> std::io::Result<()> {
    let body = &request.body;
    let plan = match plan(wire, body, request.key.as_deref().unwrap_or_default()) {
        Plan::Fail(status, error) => return respond_json(stream, status, &error),
        plan => plan,
    };
    write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n")?;
    let mut send = |event: &str, data: Value| -> std::io::Result<()> {
        match wire {
            Wire::Anthropic => write!(stream, "event: {event}\ndata: {data}\n\n")?,
            Wire::OpenAi => write!(stream, "data: {data}\n\n")?,
        }
        stream.flush()
    };
    let (prompt_tokens, slow) = match &plan {
        Plan::Say { prompt_tokens, slow, .. } => (*prompt_tokens, *slow),
        _ => ((body.to_string().len() / 4) as u64, false),
    };
    // The answer in pieces, the way a model streams it.
    let pieces: Vec<String> = match &plan {
        Plan::Say { text, slow: true, .. } => {
            let mut pieces = vec![format!("{text} ")];
            pieces.extend((1..=20).map(|step| format!("tick {step} ")));
            pieces
        }
        Plan::Say { text, .. } => {
            let (first, second) = halves(text);
            vec![first.to_string(), second.to_string()]
        }
        _ => Vec::new(),
    };
    let tool_search_anthropic = match &plan {
        Plan::ToolSearchAnthropic { tool, text } => Some((tool.clone(), text.clone())),
        _ => None,
    };
    let calls: Vec<(String, String, Value)> = match plan {
        Plan::Call(calls) => calls
            .into_iter()
            .map(|(name, input)| (format!("fakecall_{}", CALLS.fetch_add(1, Ordering::Relaxed)), name, input))
            .collect(),
        _ => Vec::new(),
    };
    let pause = || {
        if slow {
            std::thread::sleep(Duration::from_millis(200));
        }
    };

    match wire {
        Wire::Anthropic => {
            send(
                "message_start",
                json!({ "type": "message_start", "message": { "id": "msg_fake", "type": "message", "role": "assistant",
                    "content": [], "model": body["model"], "stop_reason": null,
                    "usage": { "input_tokens": prompt_tokens, "output_tokens": 1 } } }),
            )?;
            if let Some((tool, text)) = tool_search_anthropic {
                let search_id = "srvtoolu_fake_1";
                send(
                    "content_block_start",
                    json!({ "type": "content_block_start", "index": 0,
                        "content_block": { "type": "server_tool_use", "id": search_id,
                            "name": "tool_search_tool_bm25", "input": {} } }),
                )?;
                let query_json = json!({ "query": tool, "limit": 5 }).to_string();
                let (first, second) = halves(&query_json);
                for half in [first, second] {
                    send(
                        "content_block_delta",
                        json!({ "type": "content_block_delta", "index": 0,
                            "delta": { "type": "input_json_delta", "partial_json": half } }),
                    )?;
                }
                send("content_block_stop", json!({ "type": "content_block_stop", "index": 0 }))?;
                send(
                    "content_block_start",
                    json!({ "type": "content_block_start", "index": 1,
                        "content_block": { "type": "tool_search_tool_result", "tool_use_id": search_id,
                            "content": { "type": "tool_search_tool_search_result",
                                "tool_references": [{ "type": "tool_reference", "tool_name": tool }] } } }),
                )?;
                send("content_block_stop", json!({ "type": "content_block_stop", "index": 1 }))?;
                let call_id = format!("fakecall_{}", CALLS.fetch_add(1, Ordering::Relaxed));
                send(
                    "content_block_start",
                    json!({ "type": "content_block_start", "index": 2,
                        "content_block": { "type": "tool_use", "id": call_id, "name": tool, "input": {} } }),
                )?;
                let input_json = json!({ "text": text }).to_string();
                let (first, second) = halves(&input_json);
                for half in [first, second] {
                    send(
                        "content_block_delta",
                        json!({ "type": "content_block_delta", "index": 2,
                            "delta": { "type": "input_json_delta", "partial_json": half } }),
                    )?;
                }
                send("content_block_stop", json!({ "type": "content_block_stop", "index": 2 }))?;
                send(
                    "message_delta",
                    json!({ "type": "message_delta", "delta": { "stop_reason": "tool_use", "stop_sequence": null },
                        "usage": { "output_tokens": 7 } }),
                )?;
                return send("message_stop", json!({ "type": "message_stop" }));
            }
            let mut index = 0;
            if !pieces.is_empty() {
                send(
                    "content_block_start",
                    json!({ "type": "content_block_start", "index": index, "content_block": { "type": "text", "text": "" } }),
                )?;
                for piece in &pieces {
                    send(
                        "content_block_delta",
                        json!({ "type": "content_block_delta", "index": index, "delta": { "type": "text_delta", "text": piece } }),
                    )?;
                    pause();
                }
                send("content_block_stop", json!({ "type": "content_block_stop", "index": index }))?;
                index += 1;
            }
            for (id, name, input) in &calls {
                send(
                    "content_block_start",
                    json!({ "type": "content_block_start", "index": index,
                        "content_block": { "type": "tool_use", "id": id, "name": name, "input": {} } }),
                )?;
                // The input arrives as text, in two halves.
                let text = input.to_string();
                let (first, second) = halves(&text);
                for half in [first, second] {
                    send(
                        "content_block_delta",
                        json!({ "type": "content_block_delta", "index": index,
                            "delta": { "type": "input_json_delta", "partial_json": half } }),
                    )?;
                }
                send("content_block_stop", json!({ "type": "content_block_stop", "index": index }))?;
                index += 1;
            }
            let stop = if calls.is_empty() { "end_turn" } else { "tool_use" };
            send(
                "message_delta",
                json!({ "type": "message_delta", "delta": { "stop_reason": stop, "stop_sequence": null },
                    "usage": { "output_tokens": 7 } }),
            )?;
            send("message_stop", json!({ "type": "message_stop" }))
        }
        Wire::OpenAi => {
            let chunk = |delta: Value, finish: Value| {
                json!({ "id": "chatcmpl-fake", "object": "chat.completion.chunk", "model": body["model"],
                    "choices": [{ "index": 0, "delta": delta, "finish_reason": finish }] })
            };
            send("", chunk(json!({ "role": "assistant", "content": "" }), Value::Null))?;
            for piece in &pieces {
                send("", chunk(json!({ "content": piece }), Value::Null))?;
                pause();
            }
            for (position, (id, name, input)) in calls.iter().enumerate() {
                let text = input.to_string();
                let (first, second) = halves(&text);
                send(
                    "",
                    chunk(
                        json!({ "tool_calls": [{ "index": position, "id": id, "type": "function",
                            "function": { "name": name, "arguments": first } }] }),
                        Value::Null,
                    ),
                )?;
                send(
                    "",
                    chunk(
                        json!({ "tool_calls": [{ "index": position, "function": { "arguments": second } }] }),
                        Value::Null,
                    ),
                )?;
            }
            let finish = if calls.is_empty() { "stop" } else { "tool_calls" };
            send("", chunk(json!({}), json!(finish)))?;
            send(
                "",
                json!({ "id": "chatcmpl-fake", "object": "chat.completion.chunk", "choices": [],
                    "usage": { "prompt_tokens": prompt_tokens, "completion_tokens": 7, "total_tokens": prompt_tokens + 7 } }),
            )?;
            write!(stream, "data: [DONE]\n\n")?;
            stream.flush()
        }
    }
}
