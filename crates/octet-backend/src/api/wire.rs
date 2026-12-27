//! What the two wire formats have in common: a request to the model, the
//! answer collected from its stream, and how a refusal by the service reads.

use std::time::Duration;

use serde_json::Value;

use super::session::{Message, ToolCall};
use super::sse::SseEvent;
use super::{anthropic, openai};
use crate::provider::Wire;

/// A tool as the model is told about it.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolDef {
    pub name: String,
    pub description: String,
    /// JSON schema of the tool's input.
    pub schema: Value,
    /// When `true` and native Anthropic tool search is active, the tool is
    /// advertised with `"defer_loading": true`.
    pub deferred: bool,
}

/// One request to the model.
pub struct Ask<'a> {
    pub model: &'a str,
    pub effort: Option<&'a str>,
    pub system: &'a str,
    pub messages: &'a [Message],
    pub tools: &'a [ToolDef],
    /// Whether to enable Anthropic's native BM25 tool search for deferred tools.
    pub anthropic_tool_search: bool,
}

/// A piece of the answer, as it streams in.
#[derive(Debug, PartialEq, Eq)]
pub enum Piece {
    Text(String),
    Thinking(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Stop {
    /// The model has said what it had to say.
    #[default]
    End,
    /// It wants its tool calls run.
    Tools,
    /// It ran into the length limit of one answer.
    Length,
    /// The service declined to answer.
    Refused,
    /// Anthropic paused the turn while server-side tools finish.
    PauseTurn,
}

/// A whole answer, once its stream has ended.
#[derive(Debug, Default, PartialEq)]
pub struct Reply {
    pub text: String,
    pub thinking: String,
    pub calls: Vec<ToolCall>,
    /// See `Message::Assistant::raw`.
    pub raw: Option<Value>,
    /// How large the request was, in tokens, as the service counted it.
    pub prompt_tokens: u64,
    pub output_tokens: u64,
    /// Cost of this request in USD, when the service reported it.
    pub cost_usd: Option<f64>,
    pub stop: Stop,
}

/// Why a request did not go through.
#[derive(Debug, PartialEq)]
pub enum Failure {
    /// The key was not accepted.
    Auth(String),
    /// The account has no credit or quota left. Routing reacts to this one.
    Limit(String),
    /// The conversation no longer fits the model.
    TooLong(String),
    /// Worth trying again shortly: busy, rate-limited or unreachable.
    /// `offline` when no answer came at all (the network, not the service).
    Busy {
        message: String,
        after: Option<Duration>,
        offline: bool,
    },
    /// Still busy after Octet's own tries: Octet may carry on by itself later.
    Overloaded(String),
    /// Still unreachable after Octet's own tries.
    Offline(String),
    /// The service no longer accepts the thinking it sent with earlier
    /// answers (Anthropic ties it to the exact conversation it came from).
    /// Sending the conversation again without it works.
    StaleThinking(String),
    /// The service refused the request itself as one it cannot take (not
    /// the key, not a limit, not being busy). `detail` is what it said.
    Invalid {
        message: String,
        detail: String,
    },
    Other(String),
}

impl Failure {
    pub fn message(&self) -> &str {
        match self {
            Failure::Auth(message)
            | Failure::Limit(message)
            | Failure::TooLong(message)
            | Failure::StaleThinking(message)
            | Failure::Other(message)
            | Failure::Overloaded(message)
            | Failure::Offline(message)
            | Failure::Invalid { message, .. }
            | Failure::Busy { message, .. } => message,
        }
    }
}

/// What stands in a request for a picture that was attached earlier and
/// can no longer be read. (Never an error: the conversation goes on.)
pub fn picture_gone(attachment: &octet_core::model::Attachment, why: &str) -> String {
    format!("[Octet] The picture {} cannot be shown any more: {why}.", attachment.path.display())
}

/// Where a request goes and what it carries.
pub struct Outgoing {
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: Value,
}

/// `base` + `path`, whatever slashes either came with.
pub fn join(base: &str, path: &str) -> String {
    format!("{}/{}", base.trim_end_matches('/'), path.trim_start_matches('/'))
}

/// The headers that carry the key, per wire format.
pub fn auth_headers(wire: Wire, key: &str) -> Vec<(&'static str, String)> {
    match wire {
        Wire::Anthropic => {
            vec![("x-api-key", key.to_string()), ("anthropic-version", anthropic::VERSION.to_string())]
        }
        Wire::OpenAi => vec![("authorization", format!("Bearer {key}"))],
    }
}

pub fn outgoing(wire: Wire, base: &str, key: &str, ask: &Ask) -> Outgoing {
    let (path, body) = match wire {
        Wire::Anthropic => ("v1/messages", anthropic::body(ask)),
        Wire::OpenAi => ("chat/completions", openai::body(ask)),
    };
    let mut headers = auth_headers(wire, key);
    headers.push(("content-type", "application/json".to_string()));
    Outgoing { url: join(base, path), headers, body }
}

/// Collects one streamed answer.
pub enum Decoder {
    Anthropic(anthropic::Decoder),
    OpenAi(openai::Decoder),
}

impl Decoder {
    pub fn new(wire: Wire) -> Self {
        match wire {
            Wire::Anthropic => Decoder::Anthropic(anthropic::Decoder::default()),
            Wire::OpenAi => Decoder::OpenAi(openai::Decoder::default()),
        }
    }

    /// Take one event in; give back what there is to show of it.
    pub fn event(&mut self, event: &SseEvent, service: &str) -> Result<Vec<Piece>, Failure> {
        match self {
            Decoder::Anthropic(decoder) => decoder.event(event, service),
            Decoder::OpenAi(decoder) => decoder.event(event, service),
        }
    }

    /// Whether the service said the answer is complete.
    pub fn finished(&self) -> bool {
        match self {
            Decoder::Anthropic(decoder) => decoder.finished(),
            Decoder::OpenAi(decoder) => decoder.finished(),
        }
    }

    pub fn finish(self) -> Reply {
        match self {
            Decoder::Anthropic(decoder) => decoder.finish(),
            Decoder::OpenAi(decoder) => decoder.finish(),
        }
    }
}

/// A tool's input as the model wrote it. A model that wrote something that
/// is not an object is given an empty one; the tool then says what it misses.
pub fn parse_input(text: &str) -> Value {
    match serde_json::from_str::<Value>(text) {
        Ok(value) if value.is_object() => value,
        _ => Value::Object(Default::default()),
    }
}

fn clip(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max {
        text.to_string()
    } else {
        text.chars().take(max).collect::<String>() + "…"
    }
}

/// Read a refusal: the HTTP status, the `retry-after` header when there
/// was one, and the body. Both wire formats answer with
/// `{"error": {"message", "type", "code"}}` (some services wrap it in a
/// list); anything else is quoted in part. `service` is the provider's name.
pub fn classify(status: u16, retry_after: Option<&str>, body: &str, service: &str) -> Failure {
    let parsed = serde_json::from_str::<Value>(body).unwrap_or(Value::Null);
    let error = match &parsed {
        Value::Array(items) => items.first().map(|item| &item["error"]).unwrap_or(&Value::Null),
        other => &other["error"],
    };
    let detail = error["message"]
        .as_str()
        .or_else(|| error.as_str())
        .or_else(|| parsed["message"].as_str())
        .map(|text| clip(text, 300))
        .unwrap_or_else(|| clip(body, 200));
    let kind = [&error["type"], &error["code"], &error["status"]]
        .iter()
        .filter_map(|value| value.as_str())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    failure(status, retry_after, &kind, &detail, service)
}

/// The same decision for an error that arrived inside a stream.
pub fn failure(status: u16, retry_after: Option<&str>, kind: &str, detail: &str, service: &str) -> Failure {
    let lower = format!("{kind} {}", detail.to_lowercase());
    let has = |needles: &[&str]| needles.iter().any(|needle| lower.contains(needle));
    let said = if detail.is_empty() { String::new() } else { format!(" ({service} said: {detail})") };

    // Out of credit or quota: the one failure routing reacts to. Checked
    // before the status, because services report it as 400, 402, 403 or 429.
    if status == 402
        || has(&[
            "insufficient_quota",
            "billing",
            "credit balance",
            "exceeded your current quota",
            "insufficient credits",
            "insufficient balance",
            "quota exceeded",
            "out of credits",
        ])
    {
        return Failure::Limit(format!("This {service} account has no credit or quota left.{said}"));
    }
    if status == 401 || status == 403 || has(&["authentication_error", "invalid_api_key", "permission_error"])
    {
        // What the service said is left out here: some of them quote part
        // of the key back.
        return Failure::Auth(format!(
            "{service} did not accept the API key. Check the key, or add it again in Octet's accounts."
        ));
    }
    if has(&["bound to a different conversation", "`signature` in `thinking`"]) {
        return Failure::StaleThinking(format!("{service} could not continue the conversation.{said}"));
    }
    if has(&[
        "prompt is too long",
        "context_length_exceeded",
        "maximum context length",
        "context window",
        "too many tokens",
        "request_too_large",
        "input is too long",
    ]) || status == 413
    {
        return Failure::TooLong(format!("The conversation has become too long for this model.{said}"));
    }
    let busy = matches!(status, 408 | 409 | 425 | 429 | 500..=599)
        || has(&["overloaded_error", "rate_limit_error", "api_error"]);
    if busy {
        let after = retry_after
            .and_then(|text| text.trim().parse::<f64>().ok())
            .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
            .map(Duration::from_secs_f64);
        let what = if status == 429 || has(&["rate_limit"]) {
            format!("{service} is limiting how fast requests may be sent.")
        } else {
            format!("{service} is busy or not answering right now.")
        };
        return Failure::Busy { message: format!("{what}{said}"), after, offline: false };
    }
    let message = format!("{service} could not handle the request.{said}");
    if matches!(status, 400 | 413 | 422) {
        return Failure::Invalid { message, detail: detail.to_string() };
    }
    Failure::Other(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals_are_told_apart() {
        let limit = classify(
            429,
            None,
            r#"{"error":{"message":"You exceeded your current quota","type":"insufficient_quota","code":"insufficient_quota"}}"#,
            "OpenAI API",
        );
        assert!(matches!(limit, Failure::Limit(_)), "{limit:?}");
        let credit = classify(
            400,
            None,
            r#"{"type":"error","error":{"type":"invalid_request_error","message":"Your credit balance is too low to access the Anthropic API."}}"#,
            "Anthropic API",
        );
        assert!(matches!(credit, Failure::Limit(_)), "{credit:?}");
        assert!(matches!(classify(402, None, "", "OpenRouter"), Failure::Limit(_)));

        let auth =
            classify(401, None, r#"{"error":{"message":"Incorrect API key provided: sk-…"}}"#, "OpenAI API");
        assert!(
            matches!(&auth, Failure::Auth(text) if text.contains("did not accept the API key")),
            "{auth:?}"
        );
        assert!(matches!(classify(403, None, "{}", "xAI API"), Failure::Auth(_)));

        let rate = classify(
            429,
            Some("7"),
            r#"{"type":"error","error":{"type":"rate_limit_error","message":"slow down"}}"#,
            "Anthropic API",
        );
        assert_eq!(
            rate,
            Failure::Busy {
                message:
                    "Anthropic API is limiting how fast requests may be sent. (Anthropic API said: slow down)"
                        .into(),
                after: Some(Duration::from_secs(7)),
                offline: false,
            }
        );
        assert!(matches!(classify(529, None, "", "Anthropic API"), Failure::Busy { after: None, .. }));
        assert!(matches!(
            classify(503, Some("soon"), "<html>", "Gemini API"),
            Failure::Busy { after: None, .. }
        ));

        let long = classify(
            400,
            None,
            r#"{"error":{"message":"This model's maximum context length is 128000 tokens","code":"context_length_exceeded"}}"#,
            "OpenAI API",
        );
        assert!(matches!(long, Failure::TooLong(_)), "{long:?}");
        let stale = classify(
            400,
            None,
            r#"{"type":"error","error":{"type":"invalid_request_error","message":"messages.5.content.0: Invalid `signature` in `thinking` block. The block is bound to a different conversation."}}"#,
            "Anthropic API",
        );
        assert!(matches!(stale, Failure::StaleThinking(_)), "{stale:?}");
        // Gemini wraps its errors in a list.
        let wrapped = classify(
            400,
            None,
            r#"[{"error":{"message":"bad tool","status":"INVALID_ARGUMENT"}}]"#,
            "Gemini API",
        );
        assert!(
            matches!(&wrapped, Failure::Invalid { message, detail }
                if message.contains("bad tool") && detail == "bad tool"),
            "{wrapped:?}"
        );
        // A request the service will not take is told apart from anything
        // else that went wrong: it is the one a picture may be behind.
        let refused = |status: u16| classify(status, None, r#"{"error":{"message":"no images"}}"#, "X");
        for status in [400, 422] {
            assert!(matches!(refused(status), Failure::Invalid { .. }), "{status}");
        }
        assert!(matches!(refused(413), Failure::TooLong(_)));
        assert!(matches!(refused(404), Failure::Other(_)));
        assert!(matches!(refused(401), Failure::Auth(_)));
        assert!(matches!(refused(503), Failure::Busy { .. }));
    }

    #[test]
    fn tool_input_is_always_an_object() {
        assert_eq!(parse_input(r#"{"path":"a"}"#), serde_json::json!({"path":"a"}));
        assert_eq!(parse_input(""), serde_json::json!({}));
        assert_eq!(parse_input("[1]"), serde_json::json!({}));
        assert_eq!(parse_input(r#"{"path":"#), serde_json::json!({}));
    }

    #[test]
    fn addresses_are_joined_with_one_slash() {
        assert_eq!(join("http://x/v1/", "/models"), "http://x/v1/models");
        assert_eq!(join("http://x", "v1/messages"), "http://x/v1/messages");
    }
}
