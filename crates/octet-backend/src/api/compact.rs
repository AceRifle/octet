//! Making room: when a conversation nears what the model can hold, its
//! older part is replaced by a summary the model writes for itself.

use serde_json::Value;

use super::session::Message;

/// The line stored in the thread when this has happened.
pub const NOTICE: &str = "Older parts of the conversation were summarised to make room.";

/// How much of the model's context a request may fill before the older
/// part is summarised: three quarters.
pub fn is_due(prompt_tokens: u64, window: Option<u64>) -> bool {
    window.is_some_and(|window| window > 0 && prompt_tokens.saturating_mul(4) > window.saturating_mul(3))
}

/// How many of the newest messages are kept as they are during automatic
/// compaction, when there are that many.
const KEEP_RECENT: usize = 6;
/// How many of the newest messages are kept during an explicit `/compact`,
/// so even a short thread gets a meaningful summary.
const KEEP_RECENT_MANUAL: usize = 2;
/// How much of one tool result goes into the text that is summarised.
const RESULT_CHARS: usize = 2_000;

pub const SYSTEM: &str = "You are summarising a conversation between a user and an AI coding agent, so that \
    the agent can carry on with only your summary in place of the conversation. Answer with the summary and nothing else.";

/// What the model is asked, with the older part of the conversation.
pub fn request(transcript: &str) -> String {
    format!(
        "Here is the conversation so far.\n\n<conversation>\n{transcript}\n</conversation>\n\n\
         Summarise the conversation so far for yourself: the user's goals, the decisions made, the files \
         touched and what was done to them, anything learned that will be needed again, and what is left \
         to do. Be specific (names, paths, commands); leave out pleasantries."
    )
}

/// A summary as the model later reads it, in place of what it summarises.
pub fn as_context(summary: &str) -> String {
    format!(
        "[Octet] The earlier part of this conversation was summarised to make room. The summary:\n\n\
         {}\n\n[Octet] End of the summary. The conversation carries on from here.",
        summary.trim()
    )
}

/// Where to cut for automatic compaction: everything before the returned
/// position is summarised. A cut is only ever made in front of a user or an
/// assistant message, so a tool call is never parted from its result.
/// `None`: nothing to summarise.
pub fn cut_point(messages: &[Message]) -> Option<usize> {
    cut_point_keeping(messages, KEEP_RECENT)
}

/// Where to cut for an explicit `/compact`: keeps fewer recent messages, and
/// summarises the whole conversation when there is no earlier cut point.
pub fn cut_point_manual(messages: &[Message]) -> Option<usize> {
    if messages.is_empty() {
        return None;
    }
    cut_point_keeping(messages, KEEP_RECENT_MANUAL).or(Some(messages.len()))
}

fn cut_point_keeping(messages: &[Message], keep: usize) -> Option<usize> {
    let cuts: Vec<usize> = (1..messages.len())
        .filter(|at| matches!(messages[*at], Message::User { .. } | Message::Assistant { .. }))
        .collect();
    let wanted = messages.len().saturating_sub(keep);
    cuts.iter().rev().find(|at| **at <= wanted).or(cuts.last()).copied()
}

fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let head: String = text.chars().take(max).collect();
    format!("{head}… (cut short)")
}

/// The older part of the conversation as plain text for the summary.
pub fn transcript(messages: &[Message]) -> String {
    let mut out = String::new();
    for message in messages {
        match message {
            Message::User { text, .. } => out.push_str(&format!("User:\n{text}\n\n")),
            Message::Summary { text } => out.push_str(&format!("Summary of what came before:\n{text}\n\n")),
            Message::Assistant { text, calls, .. } => {
                if !text.trim().is_empty() {
                    out.push_str(&format!("Assistant:\n{text}\n\n"));
                }
                for call in calls {
                    out.push_str(&format!(
                        "Assistant used {}: {}\n\n",
                        call.name,
                        clip(&call.input.to_string(), 600)
                    ));
                }
            }
            Message::ToolResult { name, output, is_error, .. } => {
                let failed = if *is_error { " (failed)" } else { "" };
                out.push_str(&format!("Result of {name}{failed}:\n{}\n\n", clip(output, RESULT_CHARS)));
            }
            Message::Unknown => {}
        }
    }
    out.trim_end().to_string()
}

/// Take the model's own thinking out of what is sent back to it. Anthropic
/// ties thinking to the exact conversation it came from, so it cannot stay
/// once the conversation before it has been rewritten; removing all of it
/// is allowed.
pub fn strip_thinking(messages: &mut [Message]) {
    for message in messages {
        let Message::Assistant { raw: Some(Value::Array(blocks)), .. } = message else { continue };
        blocks
            .retain(|block| !matches!(block["type"].as_str(), Some("thinking") | Some("redacted_thinking")));
    }
}

/// The conversation with its part before `cut` replaced by `summary`.
pub fn apply(messages: &[Message], cut: usize, summary: &str) -> Vec<Message> {
    let mut out = vec![Message::Summary { text: summary.trim().to_string() }];
    out.extend_from_slice(&messages[cut..]);
    strip_thinking(&mut out);
    out
}

/// Make a loaded conversation whole again: a runner that was stopped in the
/// middle of a step may have left a tool call without its result, which no
/// service accepts.
pub fn repair(messages: &mut Vec<Message>) {
    let mut at = 0;
    while at < messages.len() {
        let Message::Assistant { calls, .. } = &messages[at] else {
            at += 1;
            continue;
        };
        let calls = calls.clone();
        let mut next = at + 1;
        let mut answered = Vec::new();
        while let Some(Message::ToolResult { id, .. }) = messages.get(next) {
            answered.push(id.clone());
            next += 1;
        }
        for call in calls.iter().filter(|call| !answered.contains(&call.id)) {
            messages.insert(
                next,
                Message::ToolResult {
                    id: call.id.clone(),
                    name: call.name.clone(),
                    output: "This was interrupted before it finished.".into(),
                    is_error: true,
                    image: None,
                },
            );
            next += 1;
        }
        at = next;
    }
}

#[cfg(test)]
mod tests {
    use super::super::session::ToolCall;
    use super::*;
    use serde_json::json;

    fn user(text: &str) -> Message {
        Message::user(text)
    }
    fn says(text: &str) -> Message {
        Message::Assistant { text: text.into(), calls: Vec::new(), raw: None }
    }
    fn calls(id: &str) -> Message {
        Message::Assistant {
            text: String::new(),
            calls: vec![ToolCall {
                id: id.into(),
                name: "read_file".into(),
                input: json!({"path": id}),
                extra: None,
            }],
            raw: Some(json!([
                { "type": "thinking", "thinking": "hm", "signature": "s" },
                { "type": "tool_use", "id": id, "name": "read_file", "input": {"path": id} },
            ])),
        }
    }
    fn result(id: &str) -> Message {
        Message::ToolResult {
            id: id.into(),
            name: "read_file".into(),
            output: "text".into(),
            is_error: false,
            image: None,
        }
    }

    #[test]
    fn it_is_due_at_three_quarters() {
        assert!(!is_due(150_000, Some(200_000)));
        assert!(is_due(150_001, Some(200_000)));
        assert!(!is_due(9_999_999, None), "an unknown size is never guessed at");
    }

    #[test]
    fn the_cut_never_parts_a_call_from_its_result() {
        // A long run of tool use: the cut lands in front of an assistant message.
        let mut long = vec![user("go")];
        for n in 0..8 {
            long.push(calls(&format!("c{n}")));
            long.push(result(&format!("c{n}")));
        }
        let cut = cut_point(&long).unwrap();
        assert_eq!(cut, 11);
        assert!(matches!(long[cut], Message::Assistant { .. }));
        assert!(matches!(long[cut - 1], Message::ToolResult { .. }));

        // A short conversation: everything before the newest message.
        assert_eq!(cut_point(&[user("a"), says("b"), user("c")]), Some(2));
        assert_eq!(cut_point(&[user("a")]), None);
        assert_eq!(cut_point(&[]), None);
        // Nothing but results after the first message: no place to cut.
        assert_eq!(cut_point(&[calls("x"), result("x")]), None);
    }

    #[test]
    fn the_summary_takes_the_place_of_the_older_part() {
        let messages =
            vec![user("first"), calls("a"), result("a"), says("done"), user("next"), calls("b"), result("b")];
        let after = apply(&messages, 4, "  did things  ");
        assert_eq!(after.len(), 4);
        assert_eq!(after[0], Message::Summary { text: "did things".into() });
        assert_eq!(after[1], user("next"));
        // The kept answers no longer carry thinking; the call itself stays.
        let Message::Assistant { raw: Some(raw), .. } = &after[2] else { panic!("an assistant message") };
        assert_eq!(
            raw,
            &json!([{ "type": "tool_use", "id": "b", "name": "read_file", "input": {"path": "b"} }])
        );

        let text = transcript(&messages[..4]);
        assert!(
            text.starts_with(
                "User:\nfirst\n\nAssistant used read_file: {\"path\":\"a\"}\n\nResult of read_file:\ntext"
            ),
            "{text}"
        );
        assert!(request(&text).contains("Summarise the conversation so far for yourself"));
        assert!(as_context("did things").contains("did things"));
    }

    #[test]
    fn a_call_left_without_a_result_is_given_one() {
        let two = Message::Assistant {
            text: String::new(),
            calls: vec![
                ToolCall { id: "a".into(), name: "read_file".into(), input: json!({}), extra: None },
                ToolCall { id: "b".into(), name: "run_command".into(), input: json!({}), extra: None },
            ],
            raw: None,
        };
        let mut messages = vec![user("go"), two, result("a"), user("still there?"), calls("c")];
        repair(&mut messages);
        assert_eq!(messages.len(), 7);
        assert!(matches!(&messages[3], Message::ToolResult { id, is_error: true, .. } if id == "b"));
        assert_eq!(messages[4], user("still there?"));
        assert!(matches!(&messages[6], Message::ToolResult { id, is_error: true, .. } if id == "c"));
        // A whole conversation is left alone.
        let mut whole = vec![user("go"), calls("a"), result("a"), says("done")];
        repair(&mut whole);
        assert_eq!(whole.len(), 4);
    }
}
