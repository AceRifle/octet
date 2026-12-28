//! The OpenAI Chat Completions wire format (`POST /chat/completions`,
//! streaming), which Gemini, xAI, Moonshot, OpenRouter and many other
//! services speak as well.

use serde_json::{json, Value};

use super::models;
use super::session::{Message, ToolCall};
use super::sse::SseEvent;
use super::wire::{failure, parse_input, Ask, Failure, Piece, Reply, Stop};

pub fn body(ask: &Ask) -> Value {
    let mut messages = Vec::new();
    if !ask.system.is_empty() {
        messages.push(json!({ "role": "system", "content": ask.system }));
    }
    let mut pending_tool_images: Vec<(String, String)> = Vec::new();
    let flush_tool_images = |messages: &mut Vec<Value>, pending: &mut Vec<(String, String)>| {
        if pending.is_empty() {
            return;
        }
        let mut parts = vec![json!({ "type": "text", "text": "Screenshot returned by tool:" })];
        for (mime, data) in pending.drain(..) {
            parts.push(json!({
                "type": "image_url",
                "image_url": { "url": format!("data:{mime};base64,{data}") },
            }));
        }
        messages.push(json!({ "role": "user", "content": parts }));
    };
    for message in ask.messages {
        if !matches!(message, Message::ToolResult { .. }) {
            flush_tool_images(&mut messages, &mut pending_tool_images);
        }
        match message {
            Message::User { text, attachments } => {
                let images: Vec<_> = attachments.iter().filter(|attachment| attachment.is_image()).collect();
                if images.is_empty() {
                    messages.push(json!({ "role": "user", "content": text }));
                    continue;
                }
                // With pictures the message is a list of parts.
                let mut parts = vec![json!({ "type": "text", "text": text })];
                for attachment in images {
                    parts.push(match crate::read_picture(attachment) {
                        Ok(picture) => {
                            json!({ "type": "image_url", "image_url": { "url": picture.data_url() } })
                        }
                        Err(why) => {
                            json!({ "type": "text", "text": super::wire::picture_gone(attachment, &why) })
                        }
                    });
                }
                messages.push(json!({ "role": "user", "content": parts }));
            }
            Message::Summary { text } => {
                messages.push(json!({ "role": "user", "content": super::compact::as_context(text) }))
            }
            Message::Assistant { text, calls, .. } => {
                let mut out = json!({ "role": "assistant", "content": text });
                if !calls.is_empty() {
                    out["tool_calls"] = calls.iter().map(call_out).collect();
                    if text.is_empty() {
                        out["content"] = Value::Null;
                    }
                }
                messages.push(out);
            }
            Message::ToolResult { id, output, image, .. } => {
                messages.push(json!({ "role": "tool", "tool_call_id": id, "content": output }));
                if let Some(img) = image {
                    pending_tool_images.push((img.mime.clone(), img.data.clone()));
                }
            }
            Message::Unknown => {}
        }
    }
    flush_tool_images(&mut messages, &mut pending_tool_images);
    let mut body = json!({
        "model": ask.model,
        "messages": messages,
        "stream": true,
        // Without this the stream never says how many tokens were used.
        "stream_options": { "include_usage": true },
    });
    if !ask.tools.is_empty() {
        body["tools"] = ask
            .tools
            .iter()
            .map(|tool| {
                json!({
                    "type": "function",
                    "function": { "name": tool.name, "description": tool.description, "parameters": tool.schema },
                })
            })
            .collect();
    }
    if let Some(effort) =
        ask.effort.filter(|_| models::takes_effort(crate::provider::Wire::OpenAi, ask.model))
    {
        body["reasoning_effort"] = json!(effort);
    }
    body
}

fn call_out(call: &ToolCall) -> Value {
    let mut out = json!({
        "id": call.id,
        "type": "function",
        "function": { "name": call.name, "arguments": call.input.to_string() },
    });
    // Whatever else the service attached to the call goes back with it.
    if let (Some(Value::Object(extra)), Some(out)) = (&call.extra, out.as_object_mut()) {
        for (key, value) in extra {
            out.entry(key.clone()).or_insert_with(|| value.clone());
        }
    }
    out
}

#[derive(Default)]
struct PartialCall {
    id: String,
    name: String,
    arguments: String,
    extra: serde_json::Map<String, Value>,
}

#[derive(Default)]
pub struct Decoder {
    text: String,
    thinking: String,
    /// Tool calls by the position the service gives them.
    calls: Vec<(u64, PartialCall)>,
    prompt_tokens: u64,
    output_tokens: u64,
    cost_usd: Option<f64>,
    stop: Stop,
    finished: bool,
}

impl Decoder {
    /// Whether the service said the answer is complete: by its closing
    /// line, or (some services leave that out) by saying why it stopped.
    pub fn finished(&self) -> bool {
        self.finished
    }

    pub fn event(&mut self, event: &SseEvent, service: &str) -> Result<Vec<Piece>, Failure> {
        if event.data.trim() == "[DONE]" {
            self.finished = true;
            return Ok(Vec::new());
        }
        let Ok(data) = serde_json::from_str::<Value>(&event.data) else { return Ok(Vec::new()) };
        if !data["error"].is_null() {
            let error = &data["error"];
            let kind = [&error["type"], &error["code"]]
                .iter()
                .filter_map(|value| value.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            let detail = error["message"].as_str().or_else(|| error.as_str()).unwrap_or_default();
            let status = error["code"].as_u64().unwrap_or(0) as u16;
            return Err(failure(status, None, &kind.to_lowercase(), detail, service));
        }
        if let Some(usage) = data["usage"].as_object() {
            let count = |name: &str| usage.get(name).and_then(Value::as_u64);
            self.prompt_tokens = count("prompt_tokens").unwrap_or(self.prompt_tokens);
            self.output_tokens = count("completion_tokens").unwrap_or(self.output_tokens);
            if let Some(cost) =
                usage.get("cost").and_then(Value::as_f64).filter(|c| c.is_finite() && *c >= 0.0)
            {
                self.cost_usd = Some(cost);
            }
        }
        let mut pieces = Vec::new();
        let choice = &data["choices"][0];
        let delta = &choice["delta"];
        // Services name the model's thinking differently.
        for name in ["reasoning_content", "reasoning"] {
            if let Some(thinking) = delta[name].as_str().filter(|text| !text.is_empty()) {
                self.thinking.push_str(thinking);
                pieces.push(Piece::Thinking(thinking.to_string()));
                break;
            }
        }
        if let Some(text) = delta["content"].as_str().filter(|text| !text.is_empty()) {
            self.text.push_str(text);
            pieces.push(Piece::Text(text.to_string()));
        }
        for (position, call) in delta["tool_calls"].as_array().into_iter().flatten().enumerate() {
            let index = call["index"].as_u64().unwrap_or(position as u64);
            let id = call["id"].as_str().unwrap_or_default();
            // A service that numbers nothing starts each call with its id.
            let known = self.calls.iter().position(|(at, existing)| {
                *at == index && (call["index"].is_u64() || id.is_empty() || existing.id == id)
            });
            let at = known.unwrap_or_else(|| {
                self.calls.push((index, PartialCall::default()));
                self.calls.len() - 1
            });
            let partial = &mut self.calls[at].1;
            if !id.is_empty() {
                partial.id = id.to_string();
            }
            if let Some(name) = call["function"]["name"].as_str().filter(|name| !name.is_empty()) {
                partial.name = name.to_string();
            }
            partial.arguments.push_str(call["function"]["arguments"].as_str().unwrap_or_default());
            for (key, value) in call.as_object().into_iter().flatten() {
                if !["index", "id", "type", "function"].contains(&key.as_str()) && !value.is_null() {
                    partial.extra.insert(key.clone(), value.clone());
                }
            }
        }
        self.finished |= choice["finish_reason"].is_string();
        self.stop = match choice["finish_reason"].as_str() {
            Some("tool_calls") | Some("function_call") => Stop::Tools,
            Some("length") => Stop::Length,
            Some("content_filter") => Stop::Refused,
            _ => self.stop,
        };
        Ok(pieces)
    }

    pub fn finish(self) -> Reply {
        let calls: Vec<ToolCall> = self
            .calls
            .into_iter()
            .filter(|(_, call)| !call.name.is_empty())
            .enumerate()
            .map(|(number, (_, call))| ToolCall {
                // Some services leave the id out; the conversation needs one.
                id: if call.id.is_empty() {
                    format!("call_{}_{number}", octet_core::new_id())
                } else {
                    call.id
                },
                name: call.name,
                input: parse_input(&call.arguments),
                extra: (!call.extra.is_empty()).then_some(Value::Object(call.extra)),
            })
            .collect();
        let stop = if !calls.is_empty() && self.stop != Stop::Length { Stop::Tools } else { self.stop };
        Reply {
            text: self.text,
            thinking: self.thinking,
            calls,
            raw: None,
            prompt_tokens: self.prompt_tokens,
            output_tokens: self.output_tokens,
            cost_usd: self.cost_usd,
            stop,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::sse::SseParser;
    use super::super::wire::ToolDef;
    use super::*;

    /// A stream as the service sends it: a sentence, two tool calls whose
    /// arguments arrive in pieces, then the usage on a chunk of its own.
    const RECORDED: &str = concat!(
        r#"data: {"id":"c1","object":"chat.completion.chunk","choices":[{"index":0,"delta":{"role":"assistant","content":""},"finish_reason":null}],"usage":null}"#,
        "\n\n",
        r#"data: {"id":"c1","choices":[{"index":0,"delta":{"reasoning_content":"Two files."},"finish_reason":null}]}"#,
        "\n\n",
        r#"data: {"id":"c1","choices":[{"index":0,"delta":{"content":"Reading "},"finish_reason":null}]}"#,
        "\n\n",
        r#"data: {"id":"c1","choices":[{"index":0,"delta":{"content":"both."},"finish_reason":null}]}"#,
        "\n\n",
        r#"data: {"id":"c1","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_a","type":"function","function":{"name":"read_file","arguments":""}}]},"finish_reason":null}]}"#,
        "\n\n",
        r#"data: {"id":"c1","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"{\"path\":"}}]},"finish_reason":null}]}"#,
        "\n\n",
        r#"data: {"id":"c1","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"a.txt\"}"}},{"index":1,"id":"call_b","type":"function","function":{"name":"read_file","arguments":"{\"path\":\"b.txt\"}"},"extra_content":{"google":{"thought_signature":"sig"}}}]},"finish_reason":null}]}"#,
        "\n\n",
        r#"data: {"id":"c1","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#,
        "\n\n",
        r#"data: {"id":"c1","choices":[],"usage":{"prompt_tokens":812,"completion_tokens":33,"total_tokens":845}}"#,
        "\n\ndata: [DONE]\n\n",
    );

    fn decode(stream: &str) -> (Vec<Piece>, Result<Reply, Failure>) {
        let mut decoder = Decoder::default();
        let mut pieces = Vec::new();
        for event in SseParser::default().push(stream.as_bytes()) {
            match decoder.event(&event, "OpenAI API") {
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
                Piece::Thinking("Two files.".into()),
                Piece::Text("Reading ".into()),
                Piece::Text("both.".into()),
            ]
        );
        let reply = reply.unwrap();
        assert_eq!((reply.text.as_str(), reply.thinking.as_str()), ("Reading both.", "Two files."));
        assert_eq!(reply.stop, Stop::Tools);
        assert_eq!((reply.prompt_tokens, reply.output_tokens), (812, 33));
        assert_eq!(
            reply.calls,
            vec![
                ToolCall {
                    id: "call_a".into(),
                    name: "read_file".into(),
                    input: json!({"path":"a.txt"}),
                    extra: None
                },
                ToolCall {
                    id: "call_b".into(),
                    name: "read_file".into(),
                    input: json!({"path":"b.txt"}),
                    extra: Some(json!({ "extra_content": { "google": { "thought_signature": "sig" } } })),
                },
            ]
        );
    }

    #[test]
    fn a_stream_cut_short_is_not_finished() {
        let finished = |stream: &str| {
            let mut decoder = Decoder::default();
            for event in SseParser::default().push(stream.as_bytes()) {
                decoder.event(&event, "OpenAI API").unwrap();
            }
            decoder.finished()
        };
        assert!(finished(RECORDED));
        // The reason it stopped is enough, without the closing line.
        let closing = RECORDED.find("data: [DONE]").unwrap();
        assert!(finished(&RECORDED[..closing]));
        let reason = RECORDED
            .find(r#"data: {"id":"c1","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#)
            .unwrap();
        assert!(!finished(&RECORDED[..reason]));
        // The closing line is enough, without a reason.
        assert!(finished(&format!("{}data: [DONE]\n\n", &RECORDED[..reason])));
        assert!(!finished(""));
    }

    #[test]
    fn calls_without_ids_get_one_and_stream_errors_fail() {
        let stream = concat!(
            r#"data: {"choices":[{"delta":{"tool_calls":[{"function":{"name":"list_files","arguments":"{}"}}]},"finish_reason":"stop"}]}"#,
            "\n\n",
        );
        let reply = decode(stream).1.unwrap();
        assert_eq!(reply.stop, Stop::Tools, "a call was made, whatever the service called the stop");
        assert!(reply.calls[0].id.starts_with("call_"));

        let error = "data: {\"error\":{\"message\":\"You exceeded your current quota\",\"code\":\"insufficient_quota\"}}\n\n";
        assert!(matches!(decode(error).1, Err(Failure::Limit(_))));
    }

    #[test]
    fn the_conversation_is_laid_out_as_chat_messages() {
        let history = vec![
            Message::user("fix it"),
            Message::Assistant {
                text: String::new(),
                calls: vec![ToolCall {
                    id: "call_b".into(),
                    name: "read_file".into(),
                    input: json!({"path":"b.txt"}),
                    extra: Some(json!({ "extra_content": { "google": { "thought_signature": "sig" } } })),
                }],
                raw: Some(json!([{ "type": "thinking", "thinking": "x", "signature": "y" }])),
            },
            Message::ToolResult {
                id: "call_b".into(),
                name: "read_file".into(),
                output: "1\tb".into(),
                is_error: false,
                image: None,
            },
            Message::user("and the tests"),
        ];
        let tools = [ToolDef {
            name: "read_file".into(),
            description: "Read".into(),
            schema: json!({"type":"object"}),
            deferred: false,
        }];
        let ask = Ask {
            model: "gpt-5",
            effort: Some("high"),
            system: "You are Octet.",
            messages: &history,
            tools: &tools,
            anthropic_tool_search: false,
        };
        let body = body(&ask);
        assert_eq!(body["stream_options"]["include_usage"], true);
        assert_eq!(body["reasoning_effort"], "high");
        assert_eq!(body["tools"][0]["function"]["parameters"]["type"], "object");
        assert_eq!(
            body["messages"],
            json!([
                { "role": "system", "content": "You are Octet." },
                { "role": "user", "content": "fix it" },
                { "role": "assistant", "content": null, "tool_calls": [{
                    "id": "call_b", "type": "function",
                    "function": { "name": "read_file", "arguments": "{\"path\":\"b.txt\"}" },
                    "extra_content": { "google": { "thought_signature": "sig" } },
                }] },
                { "role": "tool", "tool_call_id": "call_b", "content": "1\tb" },
                { "role": "user", "content": "and the tests" },
            ])
        );
        // A model that does not reason is not sent an effort.
        let plain = super::body(&Ask {
            model: "gpt-4o",
            effort: Some("high"),
            system: "",
            messages: &history,
            tools: &[],
            anthropic_tool_search: false,
        });
        assert!(plain.get("reasoning_effort").is_none());
    }

    #[test]
    fn usage_cost_is_captured_when_non_negative_and_ignored_otherwise() {
        let with_cost = concat!(
            r#"data: {"id":"c1","choices":[{"index":0,"delta":{"content":"Hi"},"finish_reason":"stop"}]}"#,
            "\n\n",
            r#"data: {"id":"c1","choices":[],"usage":{"prompt_tokens":10,"completion_tokens":5,"cost":0.0042}}"#,
            "\n\ndata: [DONE]\n\n",
        );
        let reply = decode(with_cost).1.unwrap();
        assert_eq!((reply.prompt_tokens, reply.output_tokens), (10, 5));
        assert_eq!(reply.cost_usd, Some(0.0042));

        let negative = concat!(
            r#"data: {"id":"c1","choices":[{"index":0,"delta":{"content":"Hi"},"finish_reason":"stop"}]}"#,
            "\n\n",
            r#"data: {"id":"c1","choices":[],"usage":{"prompt_tokens":10,"completion_tokens":5,"cost":-0.5}}"#,
            "\n\ndata: [DONE]\n\n",
        );
        assert_eq!(decode(negative).1.unwrap().cost_usd, None);

        let missing = concat!(
            r#"data: {"id":"c1","choices":[{"index":0,"delta":{"content":"Hi"},"finish_reason":"stop"}]}"#,
            "\n\n",
            r#"data: {"id":"c1","choices":[],"usage":{"prompt_tokens":10,"completion_tokens":5}}"#,
            "\n\ndata: [DONE]\n\n",
        );
        assert_eq!(decode(missing).1.unwrap().cost_usd, None);
    }

    #[test]
    fn tool_result_with_inline_image_emits_followup_user_image_url_part() {
        let history = vec![
            Message::user("look at my screen"),
            Message::Assistant {
                text: String::new(),
                calls: vec![ToolCall {
                    id: "call_shot".into(),
                    name: "computer_screenshot".into(),
                    input: json!({}),
                    extra: None,
                }],
                raw: None,
            },
            Message::ToolResult {
                id: "call_shot".into(),
                name: "computer_screenshot".into(),
                output: "Captured whole screen.".into(),
                is_error: false,
                image: Some(octet_core::proto::ToolImage {
                    mime: "image/png".into(),
                    data: "iVBORw0=".into(),
                }),
            },
        ];
        let body = super::body(&Ask {
            model: "gpt-4o",
            effort: None,
            system: "",
            messages: &history,
            tools: &[],
            anthropic_tool_search: false,
        });
        assert_eq!(
            body["messages"][2],
            json!({ "role": "tool", "tool_call_id": "call_shot", "content": "Captured whole screen." })
        );
        assert_eq!(
            body["messages"][3],
            json!({
                "role": "user",
                "content": [
                    { "type": "text", "text": "Screenshot returned by tool:" },
                    { "type": "image_url", "image_url": { "url": "data:image/png;base64,iVBORw0=" } },
                ],
            })
        );
    }
}
