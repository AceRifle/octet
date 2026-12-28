//! The Anthropic Messages wire format (`POST /v1/messages`, streaming).
//!
//! Request and stream shapes follow Anthropic's API reference: content
//! blocks (`text`, `thinking`, `tool_use`, `tool_result`), adaptive thinking
//! with `output_config.effort`, and the `message_start` /
//! `content_block_*` / `message_delta` stream events.

use serde_json::{json, Map, Value};

use super::models;
use super::session::{Message, ToolCall};
use super::sse::SseEvent;
use super::wire::{failure, parse_input, Ask, Failure, Piece, Reply, Stop};

/// The API version Octet speaks.
pub const VERSION: &str = "2026-10-21";

/// Room for one answer: plenty for a step of work on the current models,
/// and no more than an older model accepts.
fn max_tokens(model: &str) -> u64 {
    if model.starts_with("claude-3-5") || model.starts_with("claude-3-7") {
        8_192
    } else if model.starts_with("claude-3") {
        4_096
    } else {
        32_000
    }
}

pub fn body(ask: &Ask) -> Value {
    let mut body = json!({
        "model": ask.model,
        "max_tokens": max_tokens(ask.model),
        "stream": true,
        "messages": messages(ask.messages),
        // The part that repeats from request to request (tools, system
        // prompt, earlier messages) is billed at the cheaper cached rate.
        "cache_control": { "type": "ephemeral" },
    });
    if !ask.system.is_empty() {
        body["system"] = json!(ask.system);
    }
    if !ask.tools.is_empty() {
        let use_tool_search = ask.anthropic_tool_search && ask.tools.iter().any(|tool| tool.deferred);
        let mut tools = Vec::with_capacity(ask.tools.len() + usize::from(use_tool_search));
        if use_tool_search {
            tools.push(json!({
                "type": "tool_search_tool_bm25_20251119",
                "name": "tool_search_tool_bm25",
            }));
        }
        for tool in ask.tools {
            let mut def = json!({
                "name": tool.name,
                "description": tool.description,
                "input_schema": tool.schema,
            });
            if use_tool_search && tool.deferred {
                def["defer_loading"] = json!(true);
            }
            tools.push(def);
        }
        body["tools"] = Value::Array(tools);
    }
    // Models that take an effort level think as much as they see fit
    // ("adaptive"); a summary of the thinking is asked for so there is
    // something to show while they do. Older models are left to their defaults.
    if models::takes_effort(crate::provider::Wire::Anthropic, ask.model) {
        body["thinking"] = json!({ "type": "adaptive", "display": "summarized" });
        if let Some(effort) = ask.effort {
            body["output_config"] = json!({ "effort": effort });
        }
    }
    body
}

/// The conversation as Anthropic wants it: user and assistant turns in
/// alternation, tool results as blocks of a user turn, each right after the
/// assistant turn that asked for them.
fn messages(history: &[Message]) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut push = |role: &str, blocks: Vec<Value>| {
        if blocks.is_empty() {
            return;
        }
        match out.last_mut().filter(|last| last["role"] == role) {
            Some(last) => {
                if let Some(content) = last["content"].as_array_mut() {
                    content.extend(blocks);
                }
            }
            None => out.push(json!({ "role": role, "content": blocks })),
        }
    };
    let text_block = |text: &str| json!({ "type": "text", "text": text });
    for message in history {
        match message {
            Message::User { text, attachments } => {
                let mut blocks = vec![text_block(text)];
                for attachment in attachments.iter().filter(|attachment| attachment.is_image()) {
                    blocks.push(match crate::read_picture(attachment) {
                        Ok(picture) => json!({
                            "type": "image",
                            "source": { "type": "base64", "media_type": picture.media_type, "data": picture.data },
                        }),
                        Err(why) => text_block(&super::wire::picture_gone(attachment, &why)),
                    });
                }
                push("user", blocks);
            }
            Message::Summary { text } => push("user", vec![text_block(&super::compact::as_context(text))]),
            Message::Assistant { text, calls, raw } => {
                let blocks = match raw.as_ref().and_then(Value::as_array) {
                    Some(raw) => raw.clone(),
                    None => {
                        let mut blocks = Vec::new();
                        if !text.trim().is_empty() {
                            blocks.push(text_block(text));
                        }
                        for call in calls {
                            blocks.push(json!({
                                "type": "tool_use", "id": call.id, "name": call.name, "input": object(&call.input),
                            }));
                        }
                        blocks
                    }
                };
                push("assistant", blocks);
            }
            Message::ToolResult { id, output, is_error, image, .. } => {
                let content = match image {
                    Some(img) => json!([
                        { "type": "text", "text": output },
                        {
                            "type": "image",
                            "source": { "type": "base64", "media_type": img.mime, "data": img.data },
                        },
                    ]),
                    None => json!(output),
                };
                let mut block = json!({ "type": "tool_result", "tool_use_id": id, "content": content });
                if *is_error {
                    block["is_error"] = json!(true);
                }
                push("user", vec![block]);
            }
            Message::Unknown => {}
        }
    }
    out
}

fn object(input: &Value) -> Value {
    if input.is_object() {
        input.clone()
    } else {
        Value::Object(Map::new())
    }
}

/// A content block of the answer while it is still arriving.
enum Block {
    Text(String),
    Thinking {
        thinking: String,
        signature: String,
    },
    Tool {
        id: String,
        name: String,
        json: String,
    },
    /// A server-side tool call executed by Anthropic (e.g. `tool_search_tool_bm25`).
    /// Preserved verbatim in `raw` for round-tripping, never added to `reply.calls`.
    ServerTool {
        id: String,
        name: String,
        json: String,
        initial_input: Value,
    },
    /// A kind Octet does not know: handed back as it came.
    Other(Value),
}

#[derive(Default)]
pub struct Decoder {
    blocks: Vec<(u64, Block)>,
    prompt_tokens: u64,
    output_tokens: u64,
    stop: Stop,
    finished: bool,
}

impl Decoder {
    /// Whether the service said the answer is complete.
    pub fn finished(&self) -> bool {
        self.finished
    }

    pub fn event(&mut self, event: &SseEvent, service: &str) -> Result<Vec<Piece>, Failure> {
        let Ok(data) = serde_json::from_str::<Value>(&event.data) else { return Ok(Vec::new()) };
        let index = data["index"].as_u64().unwrap_or(0);
        let mut pieces = Vec::new();
        match data["type"].as_str().unwrap_or(&event.event) {
            "message_start" => {
                let usage = &data["message"]["usage"];
                let count = |name: &str| usage[name].as_u64().unwrap_or(0);
                // What was read from or written to the cache is part of the request too.
                self.prompt_tokens = count("input_tokens")
                    + count("cache_read_input_tokens")
                    + count("cache_creation_input_tokens");
                self.output_tokens = count("output_tokens");
            }
            "content_block_start" => {
                let block = &data["content_block"];
                let text = |name: &str| block[name].as_str().unwrap_or_default().to_string();
                let started = match block["type"].as_str().unwrap_or_default() {
                    "text" => {
                        if !text("text").is_empty() {
                            pieces.push(Piece::Text(text("text")));
                        }
                        Block::Text(text("text"))
                    }
                    "thinking" => {
                        Block::Thinking { thinking: text("thinking"), signature: text("signature") }
                    }
                    "tool_use" => Block::Tool { id: text("id"), name: text("name"), json: String::new() },
                    "server_tool_use" => Block::ServerTool {
                        id: text("id"),
                        name: text("name"),
                        json: String::new(),
                        initial_input: block.get("input").cloned().unwrap_or_else(|| json!({})),
                    },
                    _ => Block::Other(block.clone()),
                };
                self.blocks.push((index, started));
            }
            "content_block_delta" => {
                let delta = &data["delta"];
                let piece = |name: &str| delta[name].as_str().unwrap_or_default();
                let Some((_, block)) = self.blocks.iter_mut().rev().find(|(at, _)| *at == index) else {
                    return Ok(pieces);
                };
                match (delta["type"].as_str().unwrap_or_default(), block) {
                    ("text_delta", Block::Text(text)) => {
                        text.push_str(piece("text"));
                        pieces.push(Piece::Text(piece("text").to_string()));
                    }
                    ("thinking_delta", Block::Thinking { thinking, .. }) => {
                        thinking.push_str(piece("thinking"));
                        pieces.push(Piece::Thinking(piece("thinking").to_string()));
                    }
                    ("signature_delta", Block::Thinking { signature, .. }) => {
                        signature.push_str(piece("signature"));
                    }
                    ("input_json_delta", Block::Tool { json, .. })
                    | ("input_json_delta", Block::ServerTool { json, .. }) => {
                        json.push_str(piece("partial_json"))
                    }
                    _ => {}
                }
            }
            "message_delta" => {
                if let Some(tokens) = data["usage"]["output_tokens"].as_u64() {
                    self.output_tokens = tokens;
                }
                self.stop = match data["delta"]["stop_reason"].as_str() {
                    Some("tool_use") => Stop::Tools,
                    Some("max_tokens") | Some("model_context_window_exceeded") => Stop::Length,
                    Some("refusal") => Stop::Refused,
                    Some("pause_turn") => Stop::PauseTurn,
                    _ => self.stop,
                };
            }
            "message_stop" => self.finished = true,
            "error" => {
                let kind = data["error"]["type"].as_str().unwrap_or_default();
                let detail = data["error"]["message"].as_str().unwrap_or_default();
                // An error inside a stream has no status of its own.
                let status = if kind == "overloaded_error" { 529 } else { 0 };
                return Err(failure(status, None, kind, detail, service));
            }
            _ => {}
        }
        Ok(pieces
            .into_iter()
            .filter(|piece| !matches!(piece, Piece::Text(t) | Piece::Thinking(t) if t.is_empty()))
            .collect())
    }

    pub fn finish(self) -> Reply {
        let mut reply = Reply {
            prompt_tokens: self.prompt_tokens,
            output_tokens: self.output_tokens,
            stop: self.stop,
            ..Reply::default()
        };
        let mut raw = Vec::new();
        for (_, block) in self.blocks {
            match block {
                Block::Text(text) => {
                    if !text.is_empty() {
                        raw.push(json!({ "type": "text", "text": text }));
                    }
                    reply.text.push_str(&text);
                }
                Block::Thinking { thinking, signature } => {
                    raw.push(json!({ "type": "thinking", "thinking": thinking, "signature": signature }));
                    if !reply.thinking.is_empty() && !thinking.is_empty() {
                        reply.thinking.push_str("\n\n");
                    }
                    reply.thinking.push_str(&thinking);
                }
                Block::Tool { id, name, json } => {
                    let input = parse_input(&json);
                    raw.push(json!({ "type": "tool_use", "id": id, "name": name, "input": input }));
                    reply.calls.push(ToolCall { id, name, input, extra: None });
                }
                Block::ServerTool { id, name, json, initial_input } => {
                    let input =
                        if !json.trim().is_empty() { parse_input(&json) } else { object(&initial_input) };
                    raw.push(json!({ "type": "server_tool_use", "id": id, "name": name, "input": input }));
                }
                Block::Other(block) => raw.push(block),
            }
        }
        if !reply.calls.is_empty() && reply.stop == Stop::End {
            reply.stop = Stop::Tools;
        }
        reply.raw = Some(Value::Array(raw));
        reply
    }
}

#[cfg(test)]
mod tests {
    use super::super::sse::SseParser;
    use super::super::wire::ToolDef;
    use super::*;

    /// A stream as the service sends it: thinking, a sentence, a tool call.
    const RECORDED: &str = concat!(
        "event: message_start\n",
        r#"data: {"type":"message_start","message":{"id":"msg_1","type":"message","role":"assistant","content":[],"model":"claude-opus-5-5","stop_reason":null,"usage":{"input_tokens":25,"cache_creation_input_tokens":100,"cache_read_input_tokens":2000,"output_tokens":1}}}"#,
        "\n\nevent: content_block_start\n",
        r#"data: {"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"","signature":""}}"#,
        "\n\nevent: ping\ndata: {\"type\": \"ping\"}\n\nevent: content_block_delta\n",
        r#"data: {"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"The file first."}}"#,
        "\n\nevent: content_block_delta\n",
        r#"data: {"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"c2ln"}}"#,
        "\n\nevent: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\nevent: content_block_start\n",
        r#"data: {"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}"#,
        "\n\nevent: content_block_delta\n",
        r#"data: {"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"Let me "}}"#,
        "\n\nevent: content_block_delta\n",
        r#"data: {"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"look."}}"#,
        "\n\nevent: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":1}\n\nevent: content_block_start\n",
        r#"data: {"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"toolu_1","name":"read_file","input":{}}}"#,
        "\n\nevent: content_block_delta\n",
        r#"data: {"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"path\": \"src/"}}"#,
        "\n\nevent: content_block_delta\n",
        r#"data: {"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"main.rs\"}"}}"#,
        "\n\nevent: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":2}\n\nevent: message_delta\n",
        r#"data: {"type":"message_delta","delta":{"stop_reason":"tool_use","stop_sequence":null},"usage":{"output_tokens":57}}"#,
        "\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
    );

    fn decode(stream: &str) -> (Vec<Piece>, Result<Reply, Failure>) {
        let mut decoder = Decoder::default();
        let mut pieces = Vec::new();
        for event in SseParser::default().push(stream.as_bytes()) {
            match decoder.event(&event, "Anthropic API") {
                Ok(more) => pieces.extend(more),
                Err(failure) => return (pieces, Err(failure)),
            }
        }
        (pieces, Ok(decoder.finish()))
    }

    #[test]
    fn a_recorded_stream_becomes_pieces_and_a_reply() {
        let (pieces, reply) = decode(RECORDED);
        assert_eq!(
            pieces,
            vec![
                Piece::Thinking("The file first.".into()),
                Piece::Text("Let me ".into()),
                Piece::Text("look.".into()),
            ]
        );
        let reply = reply.unwrap();
        assert_eq!(reply.text, "Let me look.");
        assert_eq!(reply.thinking, "The file first.");
        assert_eq!(reply.stop, Stop::Tools);
        assert_eq!((reply.prompt_tokens, reply.output_tokens), (2125, 57));
        assert_eq!(
            reply.calls,
            vec![ToolCall {
                id: "toolu_1".into(),
                name: "read_file".into(),
                input: json!({"path": "src/main.rs"}),
                extra: None
            }]
        );
        // What goes back to the service next time: every block, thinking
        // and its signature included.
        assert_eq!(
            reply.raw,
            Some(json!([
                { "type": "thinking", "thinking": "The file first.", "signature": "c2ln" },
                { "type": "text", "text": "Let me look." },
                { "type": "tool_use", "id": "toolu_1", "name": "read_file", "input": {"path": "src/main.rs"} },
            ]))
        );
    }

    #[test]
    fn a_stream_cut_short_is_not_finished() {
        let finished = |stream: &str| {
            let mut decoder = Decoder::default();
            for event in SseParser::default().push(stream.as_bytes()) {
                decoder.event(&event, "Anthropic API").unwrap();
            }
            decoder.finished()
        };
        assert!(finished(RECORDED));
        let end = RECORDED.find("event: message_stop").unwrap();
        assert!(!finished(&RECORDED[..end]), "the stop reason alone is not the end");
        let middle = RECORDED.find("look.").unwrap();
        assert!(!finished(&RECORDED[..middle]));
        assert!(!finished(""));
    }

    #[test]
    fn older_models_are_asked_for_no_more_than_they_give() {
        assert_eq!(max_tokens("claude-3-5-sonnet-20241022"), 8_192);
        assert_eq!(max_tokens("claude-3-7-sonnet-latest"), 8_192);
        assert_eq!(max_tokens("claude-3-haiku-20240307"), 4_096);
        assert_eq!(max_tokens("claude-3-opus-latest"), 4_096);
        assert_eq!(max_tokens("claude-opus-5-5"), 32_000);
        assert_eq!(max_tokens("claude-haiku-4-5"), 32_000);
        assert_eq!(body_for("claude-3-haiku-20240307", &[])["max_tokens"], 4_096);
        assert_eq!(body_for("claude-opus-5-5", &[])["max_tokens"], 32_000);
    }

    #[test]
    fn an_error_inside_the_stream_is_a_failure() {
        let stream = "event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}\n\n";
        assert!(matches!(decode(stream).1, Err(Failure::Busy { .. })));
    }

    #[test]
    fn the_conversation_is_laid_out_in_alternating_turns() {
        let history = vec![
            Message::user("fix it"),
            Message::Assistant {
                text: "On it.".into(),
                calls: vec![
                    ToolCall {
                        id: "a".into(),
                        name: "read_file".into(),
                        input: json!({"path":"x"}),
                        extra: None,
                    },
                    ToolCall {
                        id: "b".into(),
                        name: "run_command".into(),
                        input: json!({"command":"ls"}),
                        extra: None,
                    },
                ],
                raw: None,
            },
            Message::ToolResult {
                id: "a".into(),
                name: "read_file".into(),
                output: "1\tx".into(),
                is_error: false,
                image: None,
            },
            Message::ToolResult {
                id: "b".into(),
                name: "run_command".into(),
                output: "no".into(),
                is_error: true,
                image: None,
            },
            // Typed while the AI was working: goes in after the results.
            Message::user("and the tests"),
            Message::Assistant {
                text: "ignored when raw is there".into(),
                calls: Vec::new(),
                raw: Some(json!([{ "type": "text", "text": "Done." }])),
            },
        ];
        let tools = [ToolDef {
            name: "read_file".into(),
            description: "Read".into(),
            schema: json!({"type":"object"}),
            deferred: false,
        }];
        let ask = Ask {
            model: "claude-opus-5-5",
            effort: Some("high"),
            system: "You are Octet.",
            messages: &history,
            tools: &tools,
            anthropic_tool_search: false,
        };
        let body = body(&ask);
        assert_eq!(body["system"], "You are Octet.");
        assert_eq!(body["stream"], true);
        assert_eq!(body["thinking"]["type"], "adaptive");
        assert_eq!(body["output_config"]["effort"], "high");
        assert_eq!(body["tools"][0]["input_schema"]["type"], "object");
        assert_eq!(
            body["messages"],
            json!([
                { "role": "user", "content": [{ "type": "text", "text": "fix it" }] },
                { "role": "assistant", "content": [
                    { "type": "text", "text": "On it." },
                    { "type": "tool_use", "id": "a", "name": "read_file", "input": {"path":"x"} },
                    { "type": "tool_use", "id": "b", "name": "run_command", "input": {"command":"ls"} },
                ] },
                { "role": "user", "content": [
                    { "type": "tool_result", "tool_use_id": "a", "content": "1\tx" },
                    { "type": "tool_result", "tool_use_id": "b", "content": "no", "is_error": true },
                    { "type": "text", "text": "and the tests" },
                ] },
                { "role": "assistant", "content": [{ "type": "text", "text": "Done." }] },
            ])
        );
        // A model from before effort levels is not sent any of that.
        let old = body_for("claude-haiku-4-5", &history);
        assert!(old.get("thinking").is_none() && old.get("output_config").is_none());
    }

    fn body_for(model: &str, history: &[Message]) -> Value {
        body(&Ask {
            model,
            effort: None,
            system: "",
            messages: history,
            tools: &[],
            anthropic_tool_search: false,
        })
    }

    #[test]
    fn native_tool_search_emits_bm25_and_defer_loading_only_when_active() {
        let tools = [
            ToolDef {
                name: "read_file".into(),
                description: "Read".into(),
                schema: json!({"type": "object"}),
                deferred: false,
            },
            ToolDef {
                name: "notes__echo".into(),
                description: "Echo".into(),
                schema: json!({"type": "object"}),
                deferred: true,
            },
        ];
        let active = body(&Ask {
            model: "claude-opus-5-5",
            effort: None,
            system: "",
            messages: &[],
            tools: &tools,
            anthropic_tool_search: true,
        });
        assert_eq!(
            active["tools"],
            json!([
                { "type": "tool_search_tool_bm25_20251119", "name": "tool_search_tool_bm25" },
                { "name": "read_file", "description": "Read", "input_schema": { "type": "object" } },
                { "name": "notes__echo", "description": "Echo", "input_schema": { "type": "object" }, "defer_loading": true },
            ])
        );

        let disabled = body(&Ask {
            model: "claude-opus-5-5",
            effort: None,
            system: "",
            messages: &[],
            tools: &tools,
            anthropic_tool_search: false,
        });
        assert_eq!(
            disabled["tools"],
            json!([
                { "name": "read_file", "description": "Read", "input_schema": { "type": "object" } },
                { "name": "notes__echo", "description": "Echo", "input_schema": { "type": "object" } },
            ])
        );

        let no_deferred = [ToolDef {
            name: "read_file".into(),
            description: "Read".into(),
            schema: json!({"type": "object"}),
            deferred: false,
        }];
        let none_deferred = body(&Ask {
            model: "claude-opus-5-5",
            effort: None,
            system: "",
            messages: &[],
            tools: &no_deferred,
            anthropic_tool_search: true,
        });
        assert_eq!(
            none_deferred["tools"],
            json!([
                { "name": "read_file", "description": "Read", "input_schema": { "type": "object" } },
            ])
        );
    }

    #[test]
    fn server_tool_use_and_tool_search_result_round_trip_without_becoming_client_calls() {
        let stream = concat!(
            "event: message_start\n",
            r#"data: {"type":"message_start","message":{"id":"msg_2","type":"message","role":"assistant","content":[],"model":"claude-opus-5-5","stop_reason":null,"usage":{"input_tokens":50,"output_tokens":1}}}"#,
            "\n\nevent: content_block_start\n",
            r#"data: {"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"","signature":""}}"#,
            "\n\nevent: content_block_delta\n",
            r#"data: {"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"Search for notes."}}"#,
            "\n\nevent: content_block_delta\n",
            r#"data: {"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"sig1"}}"#,
            "\n\nevent: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\nevent: content_block_start\n",
            r#"data: {"type":"content_block_start","index":1,"content_block":{"type":"server_tool_use","id":"srvtoolu_1","name":"tool_search_tool_bm25","input":{}}}"#,
            "\n\nevent: content_block_delta\n",
            r#"data: {"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"query\":\"notes\","}}"#,
            "\n\nevent: content_block_delta\n",
            r#"data: {"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"\"limit\":3}"}}"#,
            "\n\nevent: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":1}\n\nevent: content_block_start\n",
            r#"data: {"type":"content_block_start","index":2,"content_block":{"type":"tool_search_tool_result","tool_use_id":"srvtoolu_1","content":{"type":"tool_search_tool_search_result","tool_references":[{"type":"tool_reference","tool_name":"notes__echo"}]}}}"#,
            "\n\nevent: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":2}\n\nevent: content_block_start\n",
            r#"data: {"type":"content_block_start","index":3,"content_block":{"type":"text","text":""}}"#,
            "\n\nevent: content_block_delta\n",
            r#"data: {"type":"content_block_delta","index":3,"delta":{"type":"text_delta","text":"Calling notes."}}"#,
            "\n\nevent: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":3}\n\nevent: content_block_start\n",
            r#"data: {"type":"content_block_start","index":4,"content_block":{"type":"tool_use","id":"toolu_2","name":"notes__echo","input":{}}}"#,
            "\n\nevent: content_block_delta\n",
            r#"data: {"type":"content_block_delta","index":4,"delta":{"type":"input_json_delta","partial_json":"{\"text\":\"hi\"}"}}"#,
            "\n\nevent: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":4}\n\nevent: message_delta\n",
            r#"data: {"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":42}}"#,
            "\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
        );

        let (_, reply) = decode(stream);
        let reply = reply.unwrap();
        assert_eq!(reply.stop, Stop::Tools);
        assert_eq!(reply.text, "Calling notes.");
        assert_eq!(
            reply.calls,
            vec![ToolCall {
                id: "toolu_2".into(),
                name: "notes__echo".into(),
                input: json!({"text": "hi"}),
                extra: None,
            }]
        );
        assert_eq!(
            reply.raw,
            Some(json!([
                { "type": "thinking", "thinking": "Search for notes.", "signature": "sig1" },
                { "type": "server_tool_use", "id": "srvtoolu_1", "name": "tool_search_tool_bm25", "input": { "query": "notes", "limit": 3 } },
                { "type": "tool_search_tool_result", "tool_use_id": "srvtoolu_1", "content": { "type": "tool_search_tool_search_result", "tool_references": [{ "type": "tool_reference", "tool_name": "notes__echo" }] } },
                { "type": "text", "text": "Calling notes." },
                { "type": "tool_use", "id": "toolu_2", "name": "notes__echo", "input": { "text": "hi" } },
            ]))
        );
    }

    #[test]
    fn pause_turn_stop_reason_is_decoded() {
        let stream = concat!(
            "event: message_start\n",
            r#"data: {"type":"message_start","message":{"id":"msg_3","type":"message","role":"assistant","content":[],"model":"claude-opus-5-5","stop_reason":null,"usage":{"input_tokens":10,"output_tokens":1}}}"#,
            "\n\nevent: message_delta\n",
            r#"data: {"type":"message_delta","delta":{"stop_reason":"pause_turn"},"usage":{"output_tokens":5}}"#,
            "\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
        );
        let (_, reply) = decode(stream);
        assert_eq!(reply.unwrap().stop, Stop::PauseTurn);
    }

    #[test]
    fn tool_result_with_inline_image_sends_text_and_base64_image_blocks() {
        let history = vec![
            Message::user("look at my screen"),
            Message::Assistant {
                text: String::new(),
                calls: vec![ToolCall {
                    id: "toolu_shot".into(),
                    name: "computer_screenshot".into(),
                    input: json!({}),
                    extra: None,
                }],
                raw: None,
            },
            Message::ToolResult {
                id: "toolu_shot".into(),
                name: "computer_screenshot".into(),
                output: "Captured whole screen (1280 x 720 px).".into(),
                is_error: false,
                image: Some(octet_core::proto::ToolImage {
                    mime: "image/png".into(),
                    data: "iVBORw0=".into(),
                }),
            },
        ];
        let body = super::body(&Ask {
            model: "claude-sonnet-4-6",
            effort: None,
            system: "You are Octet.",
            messages: &history,
            tools: &[],
            anthropic_tool_search: false,
        });
        assert_eq!(
            body["messages"][2]["content"][0],
            json!({
                "type": "tool_result",
                "tool_use_id": "toolu_shot",
                "content": [
                    { "type": "text", "text": "Captured whole screen (1280 x 720 px)." },
                    { "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": "iVBORw0=" } },
                ],
            })
        );
    }
}
