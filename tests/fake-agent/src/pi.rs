//! Stand-in for Pi's documented `--mode rpc` JSONL protocol.

use std::io::Write;
use std::path::Path;
use std::sync::mpsc::TryRecvError;
use std::time::Duration;

use serde_json::{json, Value};

use crate::{arg_value, newest_message, record, standing, stdin_lines, HOLD_FILE};

fn emit(value: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{value}");
    let _ = out.flush();
}

pub fn serve(args: &[String]) -> i32 {
    record(json!({ "who": "pi", "args": args }));
    let session_id = arg_value(args, "--session").unwrap_or_else(|| "pi-fake-session".to_string());
    let input = stdin_lines();

    while let Ok(cmd) = input.recv() {
        let cmd_type = cmd["type"].as_str().unwrap_or_default();
        let id = cmd["id"].as_str().unwrap_or_default().to_string();
        match cmd_type {
            "prompt" => {
                let raw_msg = cmd["message"].as_str().unwrap_or_default();
                record(json!({
                    "who": "pi",
                    "type": "prompt",
                    "id": id,
                    "message": raw_msg,
                    "streamingBehavior": cmd["streamingBehavior"],
                }));
                let (_, rest) = standing(raw_msg);
                let msg = newest_message(rest);

                if msg.contains("[auth]") {
                    emit(&json!({
                        "id": id,
                        "type": "response",
                        "command": "prompt",
                        "success": false,
                        "error": "Not logged in. Run /login in pi.",
                    }));
                    continue;
                }
                if msg.contains("[limit]") {
                    emit(&json!({
                        "id": id,
                        "type": "response",
                        "command": "prompt",
                        "success": false,
                        "error": "Rate limit reached: usage limit exceeded.",
                    }));
                    continue;
                }

                emit(&json!({
                    "id": id,
                    "type": "response",
                    "command": "prompt",
                    "success": true,
                }));
                emit(&json!({ "type": "agent_start", "sessionId": session_id }));
                emit(&json!({ "type": "turn_start" }));

                if msg.contains("[slow]") {
                    let mut full = String::from("Working on ");
                    emit(&json!({
                        "type": "message_update",
                        "assistantMessageEvent": { "type": "text_delta", "delta": "Working on " },
                    }));
                    let mut steered: Option<String> = None;
                    let mut aborted = false;
                    for _ in 0..400 {
                        match input.try_recv() {
                            Ok(mid) => {
                                let mid_type = mid["type"].as_str().unwrap_or_default();
                                let mid_id = mid["id"].as_str().unwrap_or_default().to_string();
                                if mid_type == "abort" {
                                    record(json!({ "who": "pi", "type": "abort", "id": mid_id }));
                                    emit(&json!({
                                        "id": mid_id,
                                        "type": "response",
                                        "command": "abort",
                                        "success": true,
                                    }));
                                    aborted = true;
                                    break;
                                } else if mid_type == "prompt" {
                                    let steer_raw = mid["message"].as_str().unwrap_or_default();
                                    record(json!({
                                        "who": "pi",
                                        "type": "prompt",
                                        "id": mid_id,
                                        "message": steer_raw,
                                        "streamingBehavior": mid["streamingBehavior"],
                                    }));
                                    emit(&json!({
                                        "id": mid_id,
                                        "type": "response",
                                        "command": "prompt",
                                        "success": true,
                                    }));
                                    let (_, steer_rest) = standing(steer_raw);
                                    steered = Some(newest_message(steer_rest).to_string());
                                }
                            }
                            Err(TryRecvError::Disconnected) => return 0,
                            Err(TryRecvError::Empty) => {}
                        }
                        if !Path::new(HOLD_FILE).exists() {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    if aborted {
                        emit(&json!({ "type": "agent_end", "stopReason": "aborted" }));
                        continue;
                    }
                    let tail = match steered {
                        Some(s) => format!("{msg} (steered: {s})"),
                        None => msg.to_string(),
                    };
                    full.push_str(&tail);
                    emit(&json!({
                        "type": "message_update",
                        "assistantMessageEvent": { "type": "text_delta", "delta": tail },
                    }));
                    emit(&json!({
                        "type": "message_end",
                        "message": {
                            "role": "assistant",
                            "content": [{ "type": "text", "text": full }],
                        },
                    }));
                    emit(&json!({
                        "type": "agent_end",
                        "stopReason": "stop",
                        "usage": {
                            "input": 42,
                            "output": 18,
                            "totalTokens": 60,
                            "contextWindow": 128_000,
                            "cost": { "total": 0.001 },
                        },
                    }));
                    continue;
                }

                if msg.contains("[tool]") {
                    emit(&json!({
                        "type": "tool_execution_start",
                        "toolCallId": "tc-1",
                        "toolName": "read",
                        "args": { "path": "README.md" },
                    }));
                    emit(&json!({
                        "type": "tool_execution_end",
                        "toolCallId": "tc-1",
                        "toolName": "read",
                        "result": "ok",
                        "isError": false,
                    }));
                }

                let reply = format!("You said: {msg}");
                let mid = reply.len() / 2;
                let split = if reply.is_char_boundary(mid) { mid } else { reply.len() };
                let (first, second) = reply.split_at(split);
                if !first.is_empty() {
                    emit(&json!({
                        "type": "message_update",
                        "assistantMessageEvent": { "type": "text_delta", "delta": first },
                    }));
                }
                if !second.is_empty() {
                    emit(&json!({
                        "type": "message_update",
                        "assistantMessageEvent": { "type": "text_delta", "delta": second },
                    }));
                }
                emit(&json!({
                    "type": "message_end",
                    "message": {
                        "role": "assistant",
                        "content": [{ "type": "text", "text": reply }],
                    },
                }));
                emit(&json!({
                    "type": "agent_end",
                    "stopReason": "stop",
                    "usage": {
                        "input": 42,
                        "output": 18,
                        "totalTokens": 60,
                        "contextWindow": 128_000,
                        "cost": { "total": 0.001 },
                    },
                }));
            }
            "abort" => {
                record(json!({ "who": "pi", "type": "abort", "id": id }));
                emit(&json!({
                    "id": id,
                    "type": "response",
                    "command": "abort",
                    "success": true,
                }));
            }
            _ => {}
        }
    }

    0
}
