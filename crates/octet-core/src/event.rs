//! The canonical event model.
//!
//! Every vendor's output is translated into these events. A thread's history
//! is an append-only list of them (`events.jsonl`), owned by Octet and
//! independent of any vendor, which is what lets a chat survive a switch of
//! model, account or provider.
//!
//! Rules that keep old and new builds compatible:
//! - variants and fields are only ever added, never renamed or removed;
//! - new fields carry `#[serde(default)]`;
//! - an unknown variant deserialises to [`EventKind::Unknown`] and is skipped.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::model::{AccountId, Attachment, RateWindow, Target};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Event {
    /// Position in the thread's log. `None` for streaming fragments that are
    /// shown live but never stored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
    pub ts: DateTime<Utc>,
    pub kind: EventKind,
}

impl Event {
    pub fn ephemeral(kind: EventKind) -> Self {
        Self { seq: None, ts: Utc::now(), kind }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EventKind {
    /// Something you typed. `steer` marks a message injected mid-turn.
    UserMessage {
        text: String,
        #[serde(default)]
        steer: bool,
        /// The files that go with it.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<Attachment>,
        /// Octet sent this itself, not the user: carrying on by itself
        /// after a limit, an overload or a lost connection. Left out (as
        /// it always was) for the user's own messages.
        #[serde(default, skip_serializing_if = "is_false")]
        by_octet: bool,
        /// Thread ID that sent this message via `thread_send`, if another thread sent it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_thread: Option<String>,
        /// Title of the sending thread at the time it sent the message.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_title: Option<String>,
    },
    /// A streamed fragment of the answer (live only).
    AssistantDelta {
        text: String,
    },
    /// A streamed fragment of the model's thinking (live only).
    ReasoningDelta {
        text: String,
    },
    /// A finished block of the answer.
    AssistantMessage {
        text: String,
    },
    /// A finished block of thinking.
    Reasoning {
        text: String,
    },
    /// The AI started using a tool (run a command, edit a file, …).
    ToolCall {
        id: String,
        name: String,
        #[serde(default)]
        input: Value,
    },
    ToolResult {
        id: String,
        #[serde(default)]
        output: String,
        #[serde(default)]
        is_error: bool,
    },
    /// The AI wants to do something that needs your yes/no.
    ApprovalRequest {
        id: String,
        tool: String,
        summary: String,
        #[serde(default)]
        detail: Value,
    },
    ApprovalResolved {
        id: String,
        decision: ApprovalDecision,
    },
    TurnStarted {
        target: Target,
        #[serde(default)]
        account: Option<AccountId>,
    },
    TurnCompleted {
        stop: StopReason,
        #[serde(default)]
        usage: Option<Usage>,
    },
    Error {
        message: String,
        #[serde(default)]
        kind: ErrorKind,
        /// For a `Limit`: it does not pass by itself (credit or spending
        /// ran out, a session's budget): Octet never waits for it. Left out
        /// for every other error, and by a runner from before this.
        #[serde(default, skip_serializing_if = "is_false")]
        lasting: bool,
    },
    /// Usage windows reported by the vendor for the account in use.
    RateLimit {
        windows: Vec<RateWindow>,
        /// True when the account has actually hit its limit.
        #[serde(default)]
        limited: bool,
    },
    /// The vendor's own id for this conversation, needed to resume it.
    BackendSession {
        provider: String,
        session_id: String,
    },
    TargetChanged {
        target: Target,
    },
    AccountChanged {
        #[serde(default)]
        account: Option<AccountId>,
    },
    Info {
        text: String,
    },
    /// The files as they were just before the AI started on the user message
    /// stored at `message_seq`: a commit that records them, kept by Octet.
    Checkpoint {
        commit: String,
        message_seq: u64,
    },
    /// The thread went back to just before the event `to_seq`: every event
    /// with `to_seq <= seq < (this event's seq)` is undone. Nothing is ever
    /// removed from the log; see [`live`].
    Rewound {
        to_seq: u64,
        /// The files were put back too.
        #[serde(default)]
        files: bool,
    },
    /// The user started a new conversation here (`Request::Clear`): the AI
    /// is told nothing of what came before. Windows draw it as a divider,
    /// "New conversation from here". The runner writes an `Info` saying the
    /// same right after it, which readers from before this show instead.
    Cleared,
    /// The conversation was compacted (`Request::Compact`, or a vendor's own
    /// automatic compaction): the AI summarised what came before so it can
    /// carry on with less context. `summary` holds the summary text when
    /// Octet captured it, and is empty when a vendor program compacted its
    /// own session internally. Windows draw it as a divider (with an
    /// expandable summary when present); an `Info` with `COMPACTED_TEXT` is
    /// written right after it for readers from before this.
    Compacted {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        summary: String,
    },
    /// Where the AI program's own conversation stood around the user
    /// message stored at `message_seq` (Claude Code), so that going back to
    /// it, or a fork at it, can pick that conversation up inside the
    /// program itself. Written at the end of the turn the message began.
    /// Windows show nothing for it. See `session_cut`.
    SessionPoint {
        message_seq: u64,
        /// The provider and account (`model::session_key`).
        key: String,
        /// The program's own conversation that took the message.
        session_id: String,
        /// The program's id of its last answer before the message; `None`
        /// when there was none or it is not known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<String>,
        /// The program's id of the last answer of the turn, when known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
    },
    /// The next start of the program for `key` picks its own conversation
    /// `session_id` up: cut after its answer `at`, or the whole of it when
    /// `whole` (`at` is then its last answer, when known). Without a
    /// `session_id` it cannot, and is told what was said instead, which
    /// the thread then says once. `whole` marks a fork of everything, told
    /// or not; a cut at a point is used only while
    /// `Settings::claude_keeps_memory` is on. Written after a `Rewound`,
    /// and into a fork's log. Windows show nothing for it.
    SessionCut {
        key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        whole: bool,
    },
    /// Usage windows the program told when Octet asked it (Claude Code's
    /// `get_usage`): only shown, never a limit, never stored.
    UsageWindows {
        windows: Vec<RateWindow>,
    },
    /// The name of the account's plan, as the running program named it
    /// (Antigravity's `_meta.antigravity.tier.name`, "Google AI Pro"):
    /// kept on the account (`Account::plan`), never stored in the thread,
    /// never a limit. A reader from before this skips it (`Unknown`).
    Plan {
        name: String,
    },
    /// A standing fact about how this thread runs here (Antigravity's old
    /// way, which cannot ask for an OK through Octet): stored and kept like
    /// any event, shown aside by the app's pages and never as part of the
    /// conversation, never told to a model and never written into a saved
    /// conversation. A terminal shows it as it shows an `Info` line. A
    /// reader from before this skips it (`Unknown`).
    Note {
        text: String,
    },
    /// The AI asks the person one to four questions with choices (Octet's
    /// own tool `ask`, or the program's own question, such as Claude Code's
    /// `AskUserQuestion`). While it is open the thread's status is
    /// `WaitingApproval`, and its meta says `asks_question`. `id` is unique
    /// in the thread. A reader from before this skips it (`Unknown`).
    /// Capability `questions`.
    QuestionRequest {
        id: String,
        questions: Vec<Question>,
    },
    /// The questions of `QuestionRequest` `id` were answered (one answer per
    /// question, in the questions' order), or closed without an answer
    /// (`dismissed`, with no answers): by the person, or by Octet itself
    /// when the turn ended, was stopped, or its AI program went.
    QuestionResolved {
        id: String,
        #[serde(default)]
        answers: Vec<QuestionAnswer>,
        #[serde(default)]
        dismissed: bool,
    },
    /// A delegated sub-agent (`child`) either never started or emitted no
    /// output for the watchdog silent limit (default 10 minutes). Appended
    /// once to the parent thread's log. A reader from before this skips it
    /// (`Unknown`).
    HelperSilent {
        child: String,
        #[serde(default)]
        title: String,
        #[serde(default)]
        silent_secs: u64,
        #[serde(default)]
        started: bool,
    },
    /// A non-blocking mid-turn notice sent by the AI (`notify_user` tool;
    /// capability `notify_user`). Appended to the thread's log without pausing
    /// or ending the turn. A reader from before this skips it (`Unknown`).
    AgentNotice {
        title: String,
        text: String,
        #[serde(default, skip_serializing_if = "is_false")]
        urgent: bool,
    },
    #[serde(other)]
    Unknown,
}

/// The most questions one `QuestionRequest` of Octet's own tool holds.
pub const QUESTIONS_MAX: usize = 4;
/// The most options one question of Octet's own tool offers.
pub const OPTIONS_MAX: usize = 9;
/// What the AI is told when its question was closed without an answer.
pub const QUESTION_DISMISSED: &str = "The person gave no answer. Go on by your own judgement.";

/// One of the AI's questions with choices (`EventKind::QuestionRequest`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Question {
    /// The program's own id for it where it has one, else `q1`, `q2`, ….
    pub id: String,
    /// A short label; may be "".
    #[serde(default)]
    pub header: String,
    /// The question itself (markdown).
    pub question: String,
    /// 0 to 9; none: the answer is typed.
    #[serde(default)]
    pub options: Vec<QuestionOption>,
    /// Several options may be chosen.
    #[serde(default)]
    pub multiple: bool,
    /// A typed answer is allowed (always, when there are no options).
    #[serde(default)]
    pub other: bool,
}

/// One choice of a question.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct QuestionOption {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Markdown shown under the option.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
}

/// The answer to one question: the chosen options' labels in the options'
/// order, and what was typed ("" when nothing).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct QuestionAnswer {
    pub id: String,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub text: String,
}

/// The line that names a question for an alert, a list or a terminal: the
/// first question's header, or else its first line.
pub fn question_title(questions: &[Question]) -> String {
    let Some(first) = questions.first() else { return String::new() };
    let header = first.header.trim();
    if !header.is_empty() {
        return header.to_string();
    }
    first.question.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default().to_string()
}

/// The `Info` line written right after every `Cleared`: what a window from
/// before `Cleared` shows for it. A window that draws `Cleared` as a divider
/// leaves an `Info` with exactly this text out.
pub const CLEARED_TEXT: &str =
    "New conversation from here: the AI starts again and is not told what was said above.";

/// What windows write on the divider a `Cleared` event is drawn as.
pub const CLEARED_DIVIDER: &str = "New conversation from here";

/// The `Info` line written right after every `Compacted`: what a window from
/// before `Compacted` shows for it. A window that draws `Compacted` as a
/// divider leaves an `Info` with exactly this text out.
pub const COMPACTED_TEXT: &str =
    "The conversation was compacted: the AI carries on from a summary of what came before.";

/// What windows write on the divider a `Compacted` event is drawn as.
pub const COMPACTED_DIVIDER: &str = "Conversation compacted";

fn is_false(value: &bool) -> bool {
    !*value
}

impl EventKind {
    /// An error of this kind, as most of Octet writes one.
    pub fn error(message: impl Into<String>, kind: ErrorKind) -> Self {
        EventKind::Error { message: message.into(), kind, lasting: false }
    }

    /// A message the user typed.
    pub fn said(text: impl Into<String>, steer: bool, attachments: Vec<Attachment>) -> Self {
        EventKind::UserMessage {
            text: text.into(),
            steer,
            attachments,
            by_octet: false,
            from_thread: None,
            from_title: None,
        }
    }

    /// Streaming fragments are forwarded to open windows but never stored.
    pub fn is_ephemeral(&self) -> bool {
        matches!(self, EventKind::AssistantDelta { .. } | EventKind::ReasoningDelta { .. })
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    Allow,
    /// Allow, and stop asking about this kind of action for the session.
    AllowSession,
    Deny,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    Completed,
    Interrupted,
    Failed,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    /// The account ran out of usage. Routing reacts to this one.
    Limit,
    /// Not signed in, or the sign-in expired.
    Auth,
    /// The vendor CLI failed or could not be started.
    Backend,
    /// The service is busy or overloaded for a moment (not the account's
    /// limit): worth trying again shortly. An older reader sees `Other`.
    Overloaded,
    /// The service could not be reached: the connection is down. An older
    /// reader sees `Other`.
    Offline,
    #[default]
    #[serde(other)]
    Other,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Usage {
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    /// Tokens currently held in the model's context, when known.
    #[serde(default)]
    pub context_used: Option<u64>,
    /// Size of the model's context window, when known.
    #[serde(default)]
    pub context_window: Option<u64>,
    #[serde(default)]
    pub cost_usd: Option<f64>,
}

impl Usage {
    /// How full the model's memory is, 0–100.
    pub fn context_percent(&self) -> Option<u8> {
        let (used, window) = (self.context_used?, self.context_window?);
        if window == 0 {
            return None;
        }
        Some(((used.saturating_mul(100)) / window).min(100) as u8)
    }
}

/// The events that still count: everything a later `Rewound` did not undo.
/// `Rewound` events themselves are dropped.
///
/// Events are taken in the order they were stored. One without a number
/// (a live fragment) goes with the stored events around it: it is undone
/// when it comes after the first event a rewind undoes.
pub fn live(events: Vec<Event>) -> Vec<Event> {
    let mut kept: Vec<Event> = Vec::with_capacity(events.len());
    for event in events {
        match event.kind {
            EventKind::Rewound { to_seq, .. } => {
                let undone = kept.iter().position(|earlier| earlier.seq.is_some_and(|seq| seq >= to_seq));
                if let Some(first) = undone {
                    kept.truncate(first);
                }
            }
            _ => kept.push(event),
        }
    }
    kept
}

/// The browser tool a tool's name is, by any of the namings of the AI's
/// programs: `browser_open`, `mcp__octet__browser_open`, `octet.browser_open`,
/// `octet/browser_open`, `octet_browser_open`, `browser_open (octet MCP Server)`.
pub fn browser_tool_name(name: &str) -> Option<&'static str> {
    const NAMES: [&str; 9] = [
        "browser_open",
        "browser_snapshot",
        "browser_act",
        "browser_wait_for",
        "browser_evaluate",
        "browser_console",
        "browser_set",
        "browser_tabs",
        "browser_close",
    ];
    let name = name.trim();
    let name = name.strip_suffix("(octet MCP Server)").map(str::trim_end).unwrap_or(name);
    let bare = ["mcp__octet__", "octet__", "octet.", "octet/", "octet_"]
        .iter()
        .find_map(|prefix| name.strip_prefix(prefix))
        .unwrap_or(name);
    NAMES.into_iter().find(|known| *known == bare)
}

/// The host (and port) of an address, without anything after it: never a
/// path or a query string.
fn host_of(address: &str) -> String {
    let address = address.trim();
    if address.eq_ignore_ascii_case("about:blank") || address.is_empty() {
        return String::new();
    }
    let rest = address.split_once("://").map(|(_, rest)| rest).unwrap_or(address);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit_once('@').map(|(_, host)| host).unwrap_or(host);
    let host = host.strip_prefix("www.").unwrap_or(host);
    host.chars().filter(|c| !c.is_control() && !c.is_whitespace()).take(80).collect()
}

/// The folded line of a browser tool's call: what it did, in Octet's words.
/// Never the script, what was typed, or a query string; a thing on the page
/// only as the AI named it (`element`), cut short.
fn browser_summary(tool: &str, input: &Value) -> String {
    let text = |name: &str| input[name].as_str().map(str::trim).filter(|text| !text.is_empty());
    let element = text("element").map(|element| {
        let element: String = element.chars().filter(|c| !c.is_control()).collect();
        let mut short: String = element.split_whitespace().collect::<Vec<_>>().join(" ");
        if short.chars().count() > 60 {
            short = short.chars().take(59).collect::<String>() + "…";
        }
        format!("“{short}”")
    });
    let on = |verb: &str, thing: &str| match &element {
        Some(element) => format!("{verb} {element}"),
        None => format!("{verb} {thing}"),
    };
    match tool {
        "browser_open" => {
            let host = match (text("url"), input["port"].as_u64()) {
                (Some(url), _) => host_of(url),
                (None, Some(port)) => format!("localhost:{port}"),
                (None, None) => String::new(),
            };
            match host.is_empty() {
                true => "Opened a page".into(),
                false => format!("Opened {host}"),
            }
        }
        "browser_snapshot" if input["screenshot"] == true => "Read the page and took a picture of it".into(),
        "browser_snapshot" => "Read the page".into(),
        "browser_act" => {
            if let Some(steps) = input["steps"].as_array().filter(|steps| !steps.is_empty()) {
                if steps.len() > 1 {
                    return format!("Ran {} actions on the page", steps.len());
                }
                return browser_summary("browser_act", &steps[0]);
            }
            match text("action").map(str::to_ascii_lowercase).as_deref() {
                Some("click") => match text("button").map(str::to_ascii_lowercase).as_deref() {
                    Some("right") => on("Right-clicked", "on the page"),
                    Some("middle") => on("Middle-clicked", "on the page"),
                    _ if input["double"] == true => on("Double-clicked", "on the page"),
                    _ => on("Clicked", "on the page"),
                },
                Some("double_click") => on("Double-clicked", "on the page"),
                Some("right_click") => on("Right-clicked", "on the page"),
                Some("middle_click") => on("Middle-clicked", "on the page"),
                Some("drag") => on("Dragged", "on the page"),
                Some("type" | "fill") => on("Typed into", "the page"),
                Some("press") => match text("key") {
                    Some(key) if key.len() <= 30 && !key.contains(char::is_whitespace) => {
                        format!("Pressed {key}")
                    }
                    _ => "Pressed a key".into(),
                },
                Some("choose" | "select") => on("Chose an option in", "the page"),
                Some("check") => on("Checked", "a box"),
                Some("uncheck") => on("Unchecked", "a box"),
                Some("hover") => on("Pointed at", "the page"),
                Some("scroll") => "Scrolled the page".into(),
                Some("dialog") => "Answered the page's dialog".into(),
                _ => "Acted on the page".into(),
            }
        }
        "browser_wait_for" => "Waited for the page".into(),
        "browser_evaluate" => "Ran script in the page".into(),
        "browser_console" => "Read the page's console".into(),
        "browser_set" => {
            let mut parts = Vec::new();
            match &input["size"] {
                Value::String(size) if ["phone", "tablet", "desktop"].contains(&size.as_str()) => {
                    parts.push(format!("{size} size"))
                }
                Value::Object(size) => match (
                    size.get("width").and_then(Value::as_u64),
                    size.get("height").and_then(Value::as_u64),
                ) {
                    (Some(w), Some(h)) => parts.push(format!("{w} × {h}")),
                    _ => parts.push("another size".into()),
                },
                _ => {}
            }
            match text("scheme") {
                Some("dark") => parts.push("dark mode".into()),
                Some("light") => parts.push("light mode".into()),
                _ => {}
            }
            match parts.is_empty() {
                true => "Changed the browser's settings".into(),
                false => format!("Set the browser to {}", parts.join(", ")),
            }
        }
        "browser_tabs" => "Listed the browser's tabs".into(),
        "browser_close" if input["all"] == true => "Closed all tabs".into(),
        "browser_close" => match text("tab") {
            Some(tab) if tab.len() <= 8 && tab.chars().all(|c| c.is_ascii_alphanumeric()) => {
                format!("Closed tab {tab}")
            }
            _ => "Closed the current tab".into(),
        },
        _ => "Used the browser".into(),
    }
}

/// The Computer Use tool a tool's name is, by any of the namings of the AI's
/// programs (`computer_windows`, `mcp__octet__computer_act`, `octet.computer_wait`, …).
pub fn computer_tool_name(name: &str) -> Option<&'static str> {
    const NAMES: [&str; 7] = [
        "computer_windows",
        "computer_snapshot",
        "computer_act",
        "computer_screenshot",
        "computer_wait",
        "computer_launch",
        "computer_release",
    ];
    let name = name.trim();
    let name = name.strip_suffix("(octet MCP Server)").map(str::trim_end).unwrap_or(name);
    let name = name
        .strip_prefix("Run mcp_octet_")
        .map(|rest| rest.strip_suffix('?').unwrap_or(rest))
        .unwrap_or(name);
    let bare = ["mcp__octet__", "octet__", "octet.", "octet/", "octet_"]
        .iter()
        .find_map(|prefix| name.strip_prefix(prefix))
        .unwrap_or(name);
    NAMES.into_iter().find(|known| *known == bare)
}

fn tool_search_name(name: &str) -> Option<&'static str> {
    let trimmed = name.trim();
    if trimmed == "octet_find_tools" {
        return Some("octet_find_tools");
    }
    let trimmed = trimmed
        .strip_suffix("(octet MCP Server)")
        .or_else(|| trimmed.strip_suffix("(octet-mcp MCP Server)"))
        .map(str::trim_end)
        .unwrap_or(trimmed);
    let trimmed = trimmed
        .strip_prefix("Run mcp_octet_")
        .or_else(|| trimmed.strip_prefix("Run mcp_octet-mcp_"))
        .map(|rest| rest.strip_suffix('?').unwrap_or(rest))
        .unwrap_or(trimmed);
    let bare = [
        "mcp__octet__",
        "mcp__octet-mcp__",
        "octet-mcp__",
        "octet-mcp.",
        "octet-mcp/",
        "octet__",
        "octet.",
        "octet/",
        "octet_",
    ]
    .iter()
    .find_map(|prefix| trimmed.strip_prefix(prefix))
    .unwrap_or(trimmed);
    match bare {
        "tool_search" => Some("tool_search"),
        "mcp_search" => Some("mcp_search"),
        _ => None,
    }
}

fn format_key_combo(input: &Value) -> Option<String> {
    let key = input["key"].as_str().map(str::trim).filter(|k| !k.is_empty())?;
    if key.chars().count() > 30 || key.chars().any(char::is_whitespace) || key.chars().any(char::is_control) {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    if let Some(mods) = input["modifiers"].as_array() {
        for m in mods {
            let Some(raw) = m.as_str().map(str::trim).filter(|s| !s.is_empty()) else { continue };
            let nice = match raw.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => "Ctrl".to_string(),
                "alt" | "option" => "Alt".to_string(),
                "shift" => "Shift".to_string(),
                "cmd" | "command" | "meta" => "Cmd".to_string(),
                "win" | "super" => "Win".to_string(),
                other => {
                    let mut chars = other.chars();
                    match chars.next() {
                        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                        None => continue,
                    }
                }
            };
            parts.push(nice);
        }
    }
    let display_key = if key.chars().count() == 1 { key.to_uppercase() } else { key.to_string() };
    parts.push(display_key);
    Some(parts.join("+"))
}

fn computer_summary(tool: &str, input: &Value) -> String {
    let text = |name: &str| input[name].as_str().map(str::trim).filter(|text| !text.is_empty());
    let clip = |raw: &str, max: usize| -> String {
        let clean: String = raw
            .chars()
            .filter(|c| !c.is_control())
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if clean.chars().count() > max {
            clean.chars().take(max - 1).collect::<String>() + "…"
        } else {
            clean
        }
    };
    match tool {
        "computer_windows" => "Listed desktop windows".into(),
        "computer_snapshot" if input["screenshot"] == true => {
            "Read desktop window and took a screenshot".into()
        }
        "computer_snapshot" => "Read desktop window".into(),
        "computer_screenshot" => "Took a screenshot of desktop window".into(),
        "computer_release" => "Released desktop control".into(),
        "computer_wait" => match text("contains") {
            Some(wanted) => format!("Waited for “{}”", clip(wanted, 60)),
            None => "Waited for desktop window".into(),
        },
        "computer_launch" => match text("app") {
            Some(app) => {
                let base = app.rsplit(['/', '\\']).next().unwrap_or(app).trim();
                let shown = clip(if base.is_empty() { app } else { base }, 60);
                format!("Launched {shown}")
            }
            None => "Launched an application".into(),
        },
        "computer_act" => match text("action").map(str::to_ascii_lowercase).as_deref() {
            Some("focus") => "Focused desktop window".into(),
            Some("click" | "click_ref") => "Clicked in desktop window".into(),
            Some("double_click") => "Double-clicked in desktop window".into(),
            Some("right_click") => "Right-clicked in desktop window".into(),
            Some("type" | "set_value") => "Typed in desktop window".into(),
            Some("key") => match format_key_combo(input) {
                Some(combo) => format!("Pressed {combo}"),
                None => "Pressed a key".into(),
            },
            Some("toggle_ref") => "Toggled a control".into(),
            Some("select_ref") => "Selected an option".into(),
            Some("scroll") => "Scrolled desktop window".into(),
            Some("drag") => "Dragged in desktop window".into(),
            Some("move") => "Moved pointer in desktop window".into(),
            _ => "Acted on desktop window".into(),
        },
        _ => "Used Computer Use".into(),
    }
}

fn tool_search_summary(input: &Value) -> String {
    let query = input["query"].as_str().map(str::trim).filter(|q| !q.is_empty() && *q != "*");
    match query {
        Some(q) => {
            let clean: String = q
                .chars()
                .filter(|c| !c.is_control())
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let short = if clean.chars().count() > 60 {
                clean.chars().take(59).collect::<String>() + "…"
            } else {
                clean
            };
            format!("Searched tools for “{short}”")
        }
        None => "Listed available tools".into(),
    }
}

fn unwrap_tool_call<'a>(
    tool: &'a str,
    input: &'a Value,
) -> (std::borrow::Cow<'a, str>, std::borrow::Cow<'a, Value>) {
    let mut name = std::borrow::Cow::Borrowed(tool);
    let mut payload = std::borrow::Cow::Borrowed(input);

    // Legacy Antigravity ACP events recorded `call_mcp_tool` as `name: "shell"`
    // with `ServerName`/`ToolName`/`Arguments` (and no shell command).
    let has_cmd = ["command", "cmd", "CommandLine", "command_line", "commandLine"]
        .iter()
        .any(|k| !payload[*k].is_null());
    if matches!(name.as_ref(), "shell" | "tool") && !has_cmd {
        if let (Some(server), Some(inner)) = (
            payload["ServerName"].as_str().map(str::trim).filter(|s| !s.is_empty()),
            payload["ToolName"].as_str().map(str::trim).filter(|s| !s.is_empty()),
        ) {
            let next_input = match payload.get("Arguments") {
                Some(obj @ Value::Object(_)) => obj.clone(),
                _ => serde_json::json!({}),
            };
            name = std::borrow::Cow::Owned(format!("mcp__{server}__{inner}"));
            payload = std::borrow::Cow::Owned(next_input);
        }
    }

    // Unwrap Octet's deferred `tool_call` or OpenAI `octet_call_tool`.
    let trimmed = name.trim();
    let is_tool_call = trimmed == "tool_call"
        || trimmed == "octet_call_tool"
        || trimmed.ends_with("__tool_call")
        || trimmed.ends_with(".tool_call")
        || trimmed.ends_with("/tool_call")
        || trimmed == "tool_call (octet MCP Server)";
    if is_tool_call {
        if let Some(inner_name) = payload["name"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
            let next_input = match payload.get("arguments") {
                Some(obj @ Value::Object(_)) => obj.clone(),
                _ => serde_json::json!({}),
            };
            let next_name = if trimmed == "octet_call_tool" {
                inner_name.to_string()
            } else {
                format!("mcp__octet__{inner_name}")
            };
            name = std::borrow::Cow::Owned(next_name);
            payload = std::borrow::Cow::Owned(next_input);
        }
    }

    // Unwrap user MCP gateway `mcp_call`.
    let trimmed = name.trim();
    let is_mcp_call = trimmed == "mcp_call"
        || trimmed.ends_with("__mcp_call")
        || trimmed.ends_with(".mcp_call")
        || trimmed.ends_with("/mcp_call")
        || trimmed == "mcp_call (octet-mcp MCP Server)";
    if is_mcp_call {
        if let (Some(server), Some(inner_tool)) = (
            payload["server"].as_str().map(str::trim).filter(|s| !s.is_empty()),
            payload["tool"].as_str().map(str::trim).filter(|s| !s.is_empty()),
        ) {
            let next_input = match payload.get("arguments") {
                Some(obj @ Value::Object(_)) => obj.clone(),
                _ => serde_json::json!({}),
            };
            name = std::borrow::Cow::Owned(format!("mcp__{server}__{inner_tool}"));
            payload = std::borrow::Cow::Owned(next_input);
        }
    }

    (name, payload)
}

/// One line describing what a tool call does, for lists and approval prompts.
pub fn tool_summary(tool: &str, input: &Value) -> String {
    let (unwrapped_tool, unwrapped_input) = unwrap_tool_call(tool, input);
    let tool = unwrapped_tool.as_ref();
    let input = unwrapped_input.as_ref();
    // The browser tools by any naming (an ACP program may name it only in
    // the title it gives the call: then only for a call that is no command
    // nor anything else of a known sort, since a command's title can read
    // like anything, and the line must show the command).
    let untyped = tool == "tool" && input.get("command").is_none() && input.get("cmd").is_none();
    let titled = || input["title"].as_str().filter(|_| untyped).and_then(browser_tool_name);
    let named = browser_tool_name(tool).or_else(titled);
    if let Some(browser) = named {
        return browser_summary(browser, input);
    }
    let titled_computer = || input["title"].as_str().filter(|_| untyped).and_then(computer_tool_name);
    if let Some(computer) = computer_tool_name(tool).or_else(titled_computer) {
        return computer_summary(computer, input);
    }
    if tool_search_name(tool).is_some() {
        return tool_search_summary(input);
    }
    let field = |names: &[&str]| -> Option<String> {
        names.iter().find_map(|name| match input.get(*name) {
            Some(Value::String(text)) => Some(text.clone()),
            Some(Value::Array(parts)) => {
                Some(parts.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "))
            }
            _ => None,
        })
    };
    let summary = field(&["command", "cmd"])
        .or_else(|| field(&["file_path", "path", "notebook_path"]))
        .or_else(|| field(&["pattern", "query", "url", "description", "prompt"]))
        .unwrap_or_else(|| match input {
            Value::Null => String::new(),
            Value::Object(map) if map.is_empty() => String::new(),
            other => other.to_string(),
        });
    let mut line = summary.lines().next().unwrap_or_default().trim().to_string();
    if summary.lines().count() > 1 {
        line.push_str(" …");
    }
    if line.chars().count() > 200 {
        line = line.chars().take(199).collect::<String>() + "…";
    }
    if line.is_empty() {
        tool.to_string()
    } else {
        line
    }
}

/// Maximum characters kept in a stored `ToolResult.output`.
pub const TOOL_OUTPUT_MAX_CHARS: usize = 64_000;
/// Maximum characters kept per string leaf inside an oversized `ToolCall.input`.
pub const TOOL_INPUT_STR_MAX_CHARS: usize = 32_000;
/// Serialized byte size above which `ToolCall.input` string leaves are capped.
const TOOL_INPUT_JSON_THRESHOLD_BYTES: usize = 64 * 1024;

/// Truncate `text` to at most `max_chars` characters (plus a short omission
/// notice) by keeping half at the start and half at the end, on UTF-8 char
/// boundaries.
pub fn cap_text(text: &str, max_chars: usize) -> String {
    if text.len() <= max_chars {
        return text.to_string();
    }
    let total = text.chars().count();
    if total <= max_chars {
        return text.to_string();
    }
    let head_chars = max_chars / 2;
    let tail_chars = max_chars - head_chars;
    let omitted = total - head_chars - tail_chars;
    let head_end = text.char_indices().nth(head_chars).map(|(idx, _)| idx).unwrap_or(text.len());
    let tail_start = text.char_indices().nth(total - tail_chars).map(|(idx, _)| idx).unwrap_or(text.len());
    format!("{}\n\n… {omitted} characters omitted …\n\n{}", &text[..head_end], &text[tail_start..])
}

/// Recursively cap string leaves inside a JSON value to `max_str_chars`.
pub fn cap_json_value(value: &mut Value, max_str_chars: usize) {
    match value {
        Value::String(s) => {
            if s.len() > max_str_chars && s.chars().count() > max_str_chars {
                *s = cap_text(s, max_str_chars);
            }
        }
        Value::Array(items) => {
            for item in items {
                cap_json_value(item, max_str_chars);
            }
        }
        Value::Object(map) => {
            for v in map.values_mut() {
                cap_json_value(v, max_str_chars);
            }
        }
        _ => {}
    }
}

/// Cap oversized tool outputs and inputs before they are persisted to
/// `events.jsonl` or forwarded to clients.
pub fn cap_tool_event(kind: &mut EventKind) {
    match kind {
        EventKind::ToolResult { output, .. }
            if output.len() > TOOL_OUTPUT_MAX_CHARS && output.chars().count() > TOOL_OUTPUT_MAX_CHARS =>
        {
            *output = cap_text(output, TOOL_OUTPUT_MAX_CHARS);
        }
        EventKind::ToolCall { input, .. }
            if serde_json::to_string(input).is_ok_and(|s| s.len() > TOOL_INPUT_JSON_THRESHOLD_BYTES) =>
        {
            cap_json_value(input, TOOL_INPUT_STR_MAX_CHARS);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_event_kinds_are_tolerated() {
        let event: Event = serde_json::from_str(
            r#"{"seq":7,"ts":"2026-01-01T00:00:00Z","kind":{"type":"from_the_future","x":1}}"#,
        )
        .unwrap();
        assert_eq!(event.kind, EventKind::Unknown);
        assert_eq!(event.seq, Some(7));
    }

    #[test]
    fn a_note_is_its_own_kind_on_the_wire_and_reads_back() {
        let kind = EventKind::Note { text: "Runs the old way here.".into() };
        let json = serde_json::to_value(&kind).unwrap();
        assert_eq!(json, serde_json::json!({"type": "note", "text": "Runs the old way here."}));
        let event: Event = serde_json::from_str(
            r#"{"seq":3,"ts":"2026-01-01T00:00:00Z","kind":{"type":"note","text":"Runs the old way here."}}"#,
        )
        .unwrap();
        assert_eq!(event.kind, kind);
    }

    #[test]
    fn questions_and_their_answers_keep_the_contracts_shape() {
        use serde_json::json;
        let request = EventKind::QuestionRequest {
            id: "q-1".into(),
            questions: vec![Question {
                id: "q1".into(),
                header: "Database".into(),
                question: "Which database should the app use?".into(),
                options: vec![
                    QuestionOption {
                        label: "SQLite".into(),
                        description: Some("One file, nothing to run.".into()),
                        preview: None,
                    },
                    QuestionOption {
                        label: "Postgres".into(),
                        description: Some("A server of its own.".into()),
                        preview: Some("optional markdown".into()),
                    },
                ],
                multiple: false,
                other: true,
            }],
        };
        let written = json!({ "type": "question_request", "id": "q-1", "questions": [
            { "id": "q1", "header": "Database", "question": "Which database should the app use?",
              "options": [
                { "label": "SQLite", "description": "One file, nothing to run." },
                { "label": "Postgres", "description": "A server of its own.", "preview": "optional markdown" }
              ],
              "multiple": false, "other": true }
        ] });
        assert_eq!(serde_json::to_value(&request).unwrap(), written);
        assert_eq!(serde_json::from_value::<EventKind>(written).unwrap(), request);

        let resolved = EventKind::QuestionResolved {
            id: "q-1".into(),
            answers: vec![QuestionAnswer {
                id: "q1".into(),
                labels: vec!["SQLite".into()],
                text: String::new(),
            }],
            dismissed: false,
        };
        let written = json!({ "type": "question_resolved", "id": "q-1",
            "answers": [{ "id": "q1", "labels": ["SQLite"], "text": "" }], "dismissed": false });
        assert_eq!(serde_json::to_value(&resolved).unwrap(), written);
        assert_eq!(serde_json::from_value::<EventKind>(written).unwrap(), resolved);
        let closed = EventKind::QuestionResolved { id: "q-1".into(), answers: Vec::new(), dismissed: true };
        assert_eq!(
            serde_json::to_value(&closed).unwrap(),
            json!({ "type": "question_resolved", "id": "q-1", "answers": [], "dismissed": true })
        );

        // The line an alert gives: the header, or the question's first line.
        let EventKind::QuestionRequest { mut questions, .. } = request else { unreachable!() };
        assert_eq!(question_title(&questions), "Database");
        questions[0].header = " ".into();
        questions[0].question = "\n  Which one?\nMore.".into();
        assert_eq!(question_title(&questions), "Which one?");
        assert_eq!(question_title(&[]), "");
    }

    #[test]
    fn round_trip() {
        let event = Event {
            seq: Some(1),
            ts: Utc::now(),
            kind: EventKind::UserMessage {
                text: "hi".into(),
                steer: true,
                attachments: Vec::new(),
                by_octet: false,
                from_thread: None,
                from_title: None,
            },
        };
        let text = serde_json::to_string(&event).unwrap();
        assert!(text.contains(r#""type":"user_message""#));
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), event);
    }

    #[test]
    fn a_message_with_files_keeps_its_shape_and_old_ones_still_read() {
        let kind = EventKind::UserMessage {
            text: "look".into(),
            steer: false,
            attachments: vec![Attachment::of("/work/shot.png")],
            by_octet: false,
            from_thread: None,
            from_title: None,
        };
        assert_eq!(
            serde_json::to_value(&kind).unwrap(),
            serde_json::json!({ "type": "user_message", "text": "look", "steer": false,
                "attachments": [{ "path": "/work/shot.png", "name": "shot.png", "kind": "image" }] })
        );
        // Octet's own message says so; the user's are written as before.
        let own = EventKind::UserMessage {
            text: "Carry on".into(),
            steer: false,
            attachments: Vec::new(),
            by_octet: true,
            from_thread: None,
            from_title: None,
        };
        assert_eq!(serde_json::to_value(&own).unwrap()["by_octet"], true);
        // A message from another thread carries its attribution; user messages omit it.
        let attributed = EventKind::UserMessage {
            text: "Finished part A".into(),
            steer: false,
            attachments: Vec::new(),
            by_octet: false,
            from_thread: Some("t-worker".into()),
            from_title: Some("Worker A".into()),
        };
        assert_eq!(
            serde_json::to_value(&attributed).unwrap(),
            serde_json::json!({
                "type": "user_message",
                "text": "Finished part A",
                "steer": false,
                "from_thread": "t-worker",
                "from_title": "Worker A",
            })
        );
        assert_eq!(
            serde_json::from_value::<EventKind>(serde_json::to_value(&attributed).unwrap()).unwrap(),
            attributed
        );
        // A limit that does not pass by itself says so; other errors as before.
        let lasting = EventKind::Error { message: "no credit".into(), kind: ErrorKind::Limit, lasting: true };
        assert_eq!(serde_json::to_value(&lasting).unwrap()["lasting"], true);
        let plain = EventKind::error("x", ErrorKind::Overloaded);
        assert_eq!(
            serde_json::to_value(&plain).unwrap(),
            serde_json::json!({ "type": "error", "message": "x", "kind": "overloaded" })
        );
        let offline: EventKind =
            serde_json::from_value(serde_json::json!({ "type": "error", "message": "x", "kind": "offline" }))
                .unwrap();
        assert_eq!(offline, EventKind::error("x", ErrorKind::Offline));
        let newer: EventKind =
            serde_json::from_value(serde_json::json!({ "type": "error", "message": "x", "kind": "someday" }))
                .unwrap();
        assert_eq!(newer, EventKind::error("x", ErrorKind::Other));
        let old: EventKind = serde_json::from_str(r#"{"type":"user_message","text":"hi"}"#).unwrap();
        assert_eq!(
            old,
            EventKind::UserMessage {
                text: "hi".into(),
                steer: false,
                attachments: Vec::new(),
                by_octet: false,
                from_thread: None,
                from_title: None,
            }
        );
        // Without files it is written as it always was.
        assert_eq!(
            serde_json::to_value(&old).unwrap(),
            serde_json::json!({ "type": "user_message", "text": "hi", "steer": false })
        );
    }

    #[test]
    fn agent_notice_round_trips_and_omits_false_urgent() {
        let plain = EventKind::AgentNotice {
            title: "Build ready".into(),
            text: "Preview running on localhost:5173.".into(),
            urgent: false,
        };
        assert_eq!(
            serde_json::to_value(&plain).unwrap(),
            serde_json::json!({
                "type": "agent_notice",
                "title": "Build ready",
                "text": "Preview running on localhost:5173.",
            })
        );
        let parsed: EventKind = serde_json::from_str(
            r#"{"type":"agent_notice","title":"Build ready","text":"Preview running on localhost:5173."}"#,
        )
        .unwrap();
        assert_eq!(parsed, plain);

        let urgent = EventKind::AgentNotice {
            title: "CI failed".into(),
            text: "Needs a quick look.".into(),
            urgent: true,
        };
        assert_eq!(
            serde_json::to_value(&urgent).unwrap(),
            serde_json::json!({
                "type": "agent_notice",
                "title": "CI failed",
                "text": "Needs a quick look.",
                "urgent": true,
            })
        );
        assert_eq!(
            serde_json::from_value::<EventKind>(serde_json::to_value(&urgent).unwrap()).unwrap(),
            urgent
        );
    }

    fn stored(seq: u64, kind: EventKind) -> Event {
        Event { seq: Some(seq), ts: Utc::now(), kind }
    }

    fn said(seq: u64) -> Event {
        stored(seq, EventKind::Info { text: seq.to_string() })
    }

    fn rewound(seq: u64, to_seq: u64) -> Event {
        stored(seq, EventKind::Rewound { to_seq, files: false })
    }

    fn numbers(events: Vec<Event>) -> Vec<u64> {
        live(events).iter().filter_map(|event| event.seq).collect()
    }

    #[test]
    fn checkpoints_and_rewinds_keep_their_shape() {
        let checkpoint = EventKind::Checkpoint { commit: "0123abc".into(), message_seq: 4 };
        assert_eq!(
            serde_json::to_value(&checkpoint).unwrap(),
            serde_json::json!({ "type": "checkpoint", "commit": "0123abc", "message_seq": 4 })
        );
        let rewound = EventKind::Rewound { to_seq: 4, files: true };
        assert_eq!(
            serde_json::to_value(&rewound).unwrap(),
            serde_json::json!({ "type": "rewound", "to_seq": 4, "files": true })
        );
        let bare: EventKind = serde_json::from_str(r#"{"type":"rewound","to_seq":9}"#).unwrap();
        assert_eq!(bare, EventKind::Rewound { to_seq: 9, files: false });
    }

    #[test]
    fn a_new_conversation_is_stored_by_its_type_alone() {
        assert_eq!(
            serde_json::to_value(&EventKind::Cleared).unwrap(),
            serde_json::json!({ "type": "cleared" })
        );
        let read: EventKind = serde_json::from_str(r#"{"type":"cleared"}"#).unwrap();
        assert_eq!(read, EventKind::Cleared);
    }

    #[test]
    fn a_compacted_event_keeps_its_summary_or_omits_an_empty_one() {
        assert_eq!(
            serde_json::to_value(&EventKind::Compacted { summary: String::new() }).unwrap(),
            serde_json::json!({ "type": "compacted" })
        );
        let bare: EventKind = serde_json::from_str(r#"{"type":"compacted"}"#).unwrap();
        assert_eq!(bare, EventKind::Compacted { summary: String::new() });

        let with_summary = EventKind::Compacted { summary: "Built feature X.".into() };
        assert_eq!(
            serde_json::to_value(&with_summary).unwrap(),
            serde_json::json!({ "type": "compacted", "summary": "Built feature X." })
        );
        let read: EventKind =
            serde_json::from_str(r#"{"type":"compacted","summary":"Built feature X."}"#).unwrap();
        assert_eq!(read, with_summary);
    }

    #[test]
    fn a_log_without_rewinds_is_all_live() {
        assert_eq!(numbers(vec![said(1), said(2), said(3)]), [1, 2, 3]);
        assert!(live(Vec::new()).is_empty());
    }

    #[test]
    fn a_rewind_undoes_everything_from_its_point_on() {
        let events = vec![said(1), said(2), said(3), said(4), rewound(5, 3), said(6)];
        assert_eq!(numbers(events), [1, 2, 6], "the rewind itself is not part of the conversation");
        // Back to the very start.
        assert!(live(vec![said(1), said(2), rewound(3, 1)]).is_empty());
        // A point that is not there (yet) undoes nothing.
        assert_eq!(numbers(vec![said(1), said(2), rewound(3, 3)]), [1, 2]);
        assert_eq!(numbers(vec![said(1), said(2), rewound(3, 40)]), [1, 2]);
    }

    #[test]
    fn rewinds_can_follow_and_contain_each_other() {
        // Twice in a row, each undoing what came after the one before.
        let twice = vec![said(1), said(2), said(3), rewound(4, 3), said(5), said(6), rewound(7, 6), said(8)];
        assert_eq!(numbers(twice), [1, 2, 5, 8]);
        // A later rewind that goes further back than an earlier one.
        let further = vec![said(1), said(2), said(3), rewound(4, 3), said(5), rewound(6, 2), said(7)];
        assert_eq!(numbers(further), [1, 7]);
        // A rewind to a point that an earlier rewind already undid: what was
        // undone stays undone, and what came after that point goes too.
        let into_undone =
            vec![said(1), said(2), said(3), said(4), rewound(5, 2), said(6), said(7), rewound(8, 3), said(9)];
        assert_eq!(numbers(into_undone), [1, 9]);
        // The same rewind stored twice changes nothing.
        let repeated = vec![said(1), said(2), said(3), rewound(4, 2), rewound(5, 2), said(6)];
        assert_eq!(numbers(repeated), [1, 6]);
    }

    #[test]
    fn unknown_and_unnumbered_events_follow_their_neighbours() {
        let unknown = |seq| stored(seq, EventKind::Unknown);
        assert_eq!(numbers(vec![said(1), unknown(2), said(3), rewound(4, 3), unknown(5)]), [1, 2, 5]);
        assert_eq!(numbers(vec![said(1), unknown(2), said(3), rewound(4, 2)]), [1]);

        let fragment = |text: &str| Event::ephemeral(EventKind::AssistantDelta { text: text.into() });
        let events =
            vec![said(1), fragment("kept"), said(2), fragment("undone"), rewound(3, 2), fragment("new")];
        let texts: Vec<String> = live(events)
            .into_iter()
            .filter_map(|event| match event.kind {
                EventKind::AssistantDelta { text } => Some(text),
                _ => None,
            })
            .collect();
        assert_eq!(texts, ["kept", "new"]);
        // A rewind that was never stored (shown live only) still counts.
        let unnumbered = Event::ephemeral(EventKind::Rewound { to_seq: 2, files: false });
        assert_eq!(numbers(vec![said(1), said(2), said(3), unnumbered]), [1]);
    }

    #[test]
    fn unknown_error_kind_falls_back() {
        let kind: ErrorKind = serde_json::from_str(r#""something_new""#).unwrap();
        assert_eq!(kind, ErrorKind::Other);
    }

    #[test]
    fn a_browser_tool_gets_a_line_of_its_own_under_every_naming() {
        use serde_json::json;
        let open = json!({ "url": "http://localhost:3000/login?token=SECRET#x" });
        for name in [
            "browser_open",
            "mcp__octet__browser_open",
            "octet.browser_open",
            "octet/browser_open",
            "octet_browser_open",
            "octet__browser_open",
            "browser_open (octet MCP Server)",
        ] {
            assert_eq!(tool_summary(name, &open), "Opened localhost:3000", "{name}");
        }
        // An ACP program may name the tool only in the call's title.
        let mut acp = open.clone();
        acp["title"] = json!("browser_open (octet MCP Server)");
        assert_eq!(tool_summary("tool", &acp), "Opened localhost:3000");
        // A command titled like one shows the command, as any command does.
        let command = json!({ "command": "rm -rf .", "title": "browser_open (octet MCP Server)" });
        assert_eq!(tool_summary("shell", &command), "rm -rf .");
        assert_eq!(tool_summary("tool", &command), "rm -rf .");
        assert_eq!(tool_summary("edit", &json!({ "path": "a.txt", "title": "octet/browser_open" })), "a.txt");
        // Not Octet's: the usual line.
        assert_eq!(
            tool_summary("mcp__other__browser_open", &open),
            "http://localhost:3000/login?token=SECRET#x"
        );

        let cases = [
            ("browser_open", json!({ "port": 5173 }), "Opened localhost:5173"),
            ("browser_open", json!({ "url": "https://www.example.com/a/b?q=1" }), "Opened example.com"),
            ("browser_open", json!({ "url": "https://me:pw@example.org:8443/x" }), "Opened example.org:8443"),
            ("browser_open", json!({ "url": "about:blank" }), "Opened a page"),
            ("browser_open", json!({}), "Opened a page"),
            ("browser_snapshot", json!({}), "Read the page"),
            ("browser_snapshot", json!({ "screenshot": true }), "Read the page and took a picture of it"),
            ("browser_act", json!({ "action": "click", "ref": "e3", "element": "Save" }), "Clicked “Save”"),
            ("browser_act", json!({ "action": "click", "ref": "e3" }), "Clicked on the page"),
            (
                "browser_act",
                json!({ "action": "double_click", "ref": "e3", "element": "Item" }),
                "Double-clicked “Item”",
            ),
            (
                "browser_act",
                json!({ "action": "right_click", "ref": "e3", "element": "Row" }),
                "Right-clicked “Row”",
            ),
            (
                "browser_act",
                json!({ "action": "click", "ref": "e3", "button": "right" }),
                "Right-clicked on the page",
            ),
            (
                "browser_act",
                json!({ "action": "drag", "ref": "e1", "to_ref": "e2", "element": "Card" }),
                "Dragged “Card”",
            ),
            (
                "browser_act",
                json!({ "steps": [
                    { "action": "type", "ref": "e1", "text": "a" },
                    { "action": "click", "ref": "e2" }
                ] }),
                "Ran 2 actions on the page",
            ),
            (
                "browser_act",
                json!({ "steps": [{ "action": "click", "ref": "e3", "element": "Go" }] }),
                "Clicked “Go”",
            ),
            (
                "browser_act",
                json!({ "action": "type", "ref": "e4", "text": "hunter2", "element": "Password field" }),
                "Typed into “Password field”",
            ),
            (
                "browser_act",
                json!({ "action": "type", "ref": "e4", "text": "hunter2" }),
                "Typed into the page",
            ),
            ("browser_act", json!({ "action": "press", "key": "Enter" }), "Pressed Enter"),
            ("browser_act", json!({ "action": "press", "key": "a b c d" }), "Pressed a key"),
            (
                "browser_act",
                json!({ "action": "choose", "ref": "e5", "value": "Red" }),
                "Chose an option in the page",
            ),
            (
                "browser_act",
                json!({ "action": "check", "ref": "e6", "element": "I agree" }),
                "Checked “I agree”",
            ),
            ("browser_act", json!({ "action": "uncheck", "ref": "e6" }), "Unchecked a box"),
            ("browser_act", json!({ "action": "hover", "ref": "e7" }), "Pointed at the page"),
            ("browser_act", json!({ "action": "scroll", "to": "bottom" }), "Scrolled the page"),
            ("browser_act", json!({ "action": "dialog", "accept": true }), "Answered the page's dialog"),
            ("browser_act", json!({}), "Acted on the page"),
            ("browser_wait_for", json!({ "text": "Saved" }), "Waited for the page"),
            ("browser_evaluate", json!({ "script": "document.cookie" }), "Ran script in the page"),
            ("browser_console", json!({ "clear": true }), "Read the page's console"),
            ("browser_set", json!({ "size": "phone" }), "Set the browser to phone size"),
            (
                "browser_set",
                json!({ "size": { "width": 800, "height": 600 }, "scheme": "dark" }),
                "Set the browser to 800 × 600, dark mode",
            ),
            ("browser_set", json!({ "scheme": "light" }), "Set the browser to light mode"),
            ("browser_set", json!({}), "Changed the browser's settings"),
            ("browser_tabs", json!({}), "Listed the browser's tabs"),
            ("browser_close", json!({ "all": true }), "Closed all tabs"),
            ("browser_close", json!({ "tab": "t2" }), "Closed tab t2"),
            ("browser_close", json!({}), "Closed the current tab"),
        ];
        for (tool, input, line) in cases {
            assert_eq!(tool_summary(tool, &input), line, "{tool} {input}");
        }
        // A long name the AI gave is cut; it stays on one line.
        let long = json!({ "action": "click", "element": format!("{}\nmore", "x".repeat(100)) });
        let line = tool_summary("browser_act", &long);
        assert!(line.chars().count() < 80 && !line.contains('\n') && line.ends_with("…”"), "{line}");
    }

    #[test]
    fn computer_and_tool_search_calls_unwrap_and_summarise_cleanly() {
        use serde_json::json;
        assert_eq!(tool_summary("mcp__octet__computer_windows", &json!({})), "Listed desktop windows");
        assert_eq!(
            tool_summary("computer_act", &json!({ "action": "focus", "window": "hwnd:0x1" })),
            "Focused desktop window"
        );
        assert_eq!(
            tool_summary("computer_act", &json!({ "action": "key", "key": "n", "modifiers": ["ctrl"] })),
            "Pressed Ctrl+N"
        );
        assert_eq!(
            tool_summary("computer_act", &json!({ "action": "type", "text": "secret-password" })),
            "Typed in desktop window"
        );
        assert_eq!(
            tool_summary("computer_wait", &json!({ "contains": "Google News" })),
            "Waited for “Google News”"
        );
        assert_eq!(
            tool_summary(
                "computer_launch",
                &json!({ "app": r"C:\Program Files\Mozilla Firefox\firefox.exe" })
            ),
            "Launched firefox.exe"
        );
        assert_eq!(
            tool_summary("mcp__octet__tool_search", &json!({ "query": "computer" })),
            "Searched tools for “computer”"
        );
        assert_eq!(
            tool_summary("mcp__octet__tool_search", &json!({ "query": "*" })),
            "Listed available tools"
        );
        assert_eq!(
            tool_summary("octet_find_tools", &json!({ "query": "echo" })),
            "Searched tools for “echo”"
        );

        // Legacy Antigravity `shell` wrapper around `tool_call` -> `computer_act` unwraps cleanly.
        let legacy = json!({
            "ServerName": "octet",
            "ToolName": "tool_call",
            "Arguments": {
                "name": "computer_act",
                "arguments": { "action": "key", "key": "l", "modifiers": ["ctrl"], "window": "hwnd:0x1" }
            },
            "title": "MCP Tool tool_call",
            "description": "MCP Tool tool_call"
        });
        assert_eq!(tool_summary("shell", &legacy), "Pressed Ctrl+L");
    }

    #[test]
    fn cap_tool_event_caps_huge_output_and_multibyte_utf8() {
        // 200 KiB of multi-byte UTF-8 (each '🚀' is 4 bytes, 52_000 chars = 208_000 bytes, > 64_000 chars: use 70_000 chars)
        let big = format!("HEAD-{}-TAIL", "🚀".repeat(70_000));
        let mut kind = EventKind::ToolResult { id: "t1".into(), output: big, is_error: false };
        cap_tool_event(&mut kind);
        let EventKind::ToolResult { output, .. } = kind else { unreachable!() };
        assert!(output.starts_with("HEAD-"));
        assert!(output.ends_with("-TAIL"));
        assert!(output.contains("characters omitted"), "expected omission notice");
        assert!(output.chars().count() < TOOL_OUTPUT_MAX_CHARS + 100);
    }

    #[test]
    fn cap_tool_event_caps_huge_input_strings_preserving_valid_json() {
        use serde_json::json;
        let big_str = "你".repeat(70_000);
        let mut kind = EventKind::ToolCall {
            id: "c1".into(),
            name: "write_file".into(),
            input: json!({
                "path": "big.txt",
                "nested": { "content": big_str },
                "items": ["short", "x".repeat(40_000)],
                "count": 42
            }),
        };
        cap_tool_event(&mut kind);
        let EventKind::ToolCall { input, .. } = kind else { unreachable!() };
        // JSON structure is preserved.
        assert_eq!(input["path"], "big.txt");
        assert_eq!(input["count"], 42);
        assert_eq!(input["items"][0], "short");
        let nested = input["nested"]["content"].as_str().unwrap();
        assert!(nested.contains("characters omitted"));
        assert!(nested.chars().count() < TOOL_INPUT_STR_MAX_CHARS + 100);
        let item1 = input["items"][1].as_str().unwrap();
        assert!(item1.contains("characters omitted"));
        assert!(item1.chars().count() < TOOL_INPUT_STR_MAX_CHARS + 100);
        // Round-trips cleanly as valid JSON.
        let serialized = serde_json::to_string(&input).unwrap();
        let reparsed: Value = serde_json::from_str(&serialized).unwrap();
        assert_eq!(reparsed, input);
    }

    #[test]
    fn cap_tool_event_leaves_small_events_untouched() {
        use serde_json::json;
        let mut res =
            EventKind::ToolResult { id: "t1".into(), output: "hello world".into(), is_error: false };
        cap_tool_event(&mut res);
        assert_eq!(
            res,
            EventKind::ToolResult { id: "t1".into(), output: "hello world".into(), is_error: false }
        );

        let orig = json!({ "command": "echo hi", "content": "a".repeat(1000) });
        let mut call = EventKind::ToolCall { id: "c1".into(), name: "Bash".into(), input: orig.clone() };
        cap_tool_event(&mut call);
        assert_eq!(call, EventKind::ToolCall { id: "c1".into(), name: "Bash".into(), input: orig });
    }
}
