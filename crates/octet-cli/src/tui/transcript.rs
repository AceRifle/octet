//! A thread's conversation, turned from events into lines for the screen.

use octet_core::event::{
    question_title, tool_summary, ApprovalDecision, ErrorKind, Event, EventKind, Question, QuestionAnswer,
    StopReason, CLEARED_DIVIDER, CLEARED_TEXT, COMPACTED_DIVIDER, COMPACTED_TEXT,
};
use octet_core::model::Target;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use super::text::{clean, fit, wrap};

/// Octet's own tool `ask`, as each AI program names it (Claude Code
/// `mcp__octet__ask`, Codex `octet.ask`, ACP `ask (octet MCP Server)` or
/// Antigravity's `Run mcp_octet_ask`).
fn is_octets_ask(name: &str) -> bool {
    use octet_backend::{ASK_TOOL, TOOL_SERVER};
    let name = name.trim();
    [
        format!("mcp__{TOOL_SERVER}__{ASK_TOOL}"),
        format!("{TOOL_SERVER}.{ASK_TOOL}"),
        format!("{ASK_TOOL} ({TOOL_SERVER} MCP Server)"),
        format!("Run mcp_{TOOL_SERVER}_{ASK_TOOL}"),
        format!("Run mcp_{TOOL_SERVER}_{ASK_TOOL}?"),
    ]
    .iter()
    .any(|known| known == name)
}

enum Item {
    User {
        text: String,
        steer: bool,
    },
    Assistant {
        text: String,
    },
    Thinking {
        text: String,
    },
    Tool {
        id: String,
        name: String,
        summary: String,
        result: Option<(bool, String)>,
    },
    Approval {
        id: String,
        summary: String,
        decision: Option<ApprovalDecision>,
    },
    /// The AI's questions with choices, and what became of them (`None`:
    /// still open; `Some` with no answers: closed without one).
    Question {
        id: String,
        questions: Vec<Question>,
        outcome: Option<Vec<QuestionAnswer>>,
    },
    Error {
        message: String,
        kind: ErrorKind,
    },
    Info {
        text: String,
    },
    /// The thread moved to another model or account.
    Switch {
        target: Target,
        account: Option<String>,
    },
    Stopped,
    /// The thread went back to before this message; what came after it is
    /// no longer shown.
    Rewound {
        message: String,
    },
    /// A new conversation starts here (`/clear`).
    Cleared,
    /// The conversation was compacted into a summary (`/compact`).
    Compacted,
    /// Non-blocking mid-turn notice from the AI (`notify_user`).
    Notice {
        title: String,
        text: String,
        urgent: bool,
    },
}

impl Item {
    /// Items of the same group are shown without a blank line between them.
    fn group(&self) -> u8 {
        match self {
            Item::User { .. } => 0,
            Item::Assistant { .. } => 1,
            Item::Thinking { .. } => 2,
            Item::Tool { .. } | Item::Approval { .. } | Item::Question { .. } => 3,
            Item::Error { .. } => 4,
            Item::Info { .. }
            | Item::Notice { .. }
            | Item::Switch { .. }
            | Item::Stopped
            | Item::Rewound { .. } => 5,
            Item::Cleared | Item::Compacted => 6,
        }
    }
}

struct Entry {
    item: Item,
    /// The stored event that put it here (`None`: one that was shown live only).
    seq: Option<u64>,
    gap: bool,
    /// Lines for one width; thrown away when the item or the width changes.
    cache: Option<(usize, Vec<Line<'static>>)>,
}

/// A question the AI is waiting on.
pub struct Pending {
    pub id: String,
    pub summary: String,
}

/// Questions with choices the AI is waiting on, and the answers typed so
/// far (one question after the other; sent once the last is answered).
pub struct Asking {
    pub id: String,
    pub questions: Vec<Question>,
    pub answers: Vec<QuestionAnswer>,
}

impl Asking {
    /// The question the next typed answer is for.
    pub fn current(&self) -> Option<&Question> {
        self.questions.get(self.answers.len())
    }
}

/// What the person typed for `question`, as its answer: the numbers of its
/// choices (commas or spaces between them when it takes several), or else
/// an answer of their own. `Err` is a sentence saying what does not fit.
pub fn read_answer(question: &Question, typed: &str) -> Result<QuestionAnswer, String> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Err("Type the number of a choice, or your own answer.".into());
    }
    let numbers: Option<Vec<usize>> = typed
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|part| !part.is_empty())
        .map(|part| part.parse::<usize>().ok())
        .collect();
    let count = question.options.len();
    if let Some(numbers) = numbers.filter(|_| count > 0) {
        if let Some(wrong) = numbers.iter().find(|number| !(1..=count).contains(*number)) {
            return Err(format!("There is no choice {wrong}: the choices go from 1 to {count}."));
        }
        if numbers.len() > 1 && !question.multiple {
            return Err("This question takes only one choice.".into());
        }
        let labels = question
            .options
            .iter()
            .enumerate()
            .filter(|(index, _)| numbers.contains(&(index + 1)))
            .map(|(_, option)| option.label.clone())
            .collect();
        return Ok(QuestionAnswer { id: question.id.clone(), labels, text: String::new() });
    }
    if !question.other && count > 0 {
        return Err(format!("Type the number of a choice, from 1 to {count}."));
    }
    Ok(QuestionAnswer { id: question.id.clone(), labels: Vec::new(), text: typed.to_string() })
}

#[derive(Default)]
pub struct Transcript {
    entries: Vec<Entry>,
    /// The answer being written right now.
    streaming: String,
    thinking: String,
    last_seq: Option<u64>,
    /// The event being taken in (see `Entry::seq`).
    applying: Option<u64>,
    last_turn: Option<(Target, Option<String>)>,
    /// Every model and account the thread was on, with the event that put
    /// it there, so that going back also goes back to who was working then.
    workers: Vec<(u64, (Target, Option<String>))>,
    pub pending: Vec<Pending>,
    /// Questions with choices waiting for the person, oldest first.
    pub asking: Vec<Asking>,
}

/// The part of a transcript that fits the screen.
pub struct Window {
    pub lines: Vec<Line<'static>>,
    /// Lines hidden below the window (0 when following the newest text).
    pub below: usize,
    /// The scroll position actually used, after clamping.
    pub scroll: usize,
}

const DIM: Style = Style::new().fg(Color::DarkGray);

impl Transcript {
    pub fn from_events(events: &[Event]) -> Self {
        let mut transcript = Self::default();
        for event in events {
            transcript.apply(event);
        }
        transcript
    }

    /// The position after the newest stored event seen, for catching up.
    pub fn next_seq(&self) -> u64 {
        self.last_seq.map(|seq| seq + 1).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.streaming.is_empty()
    }

    pub fn apply(&mut self, event: &Event) {
        if let Some(seq) = event.seq {
            if self.last_seq.is_some_and(|last| seq <= last) {
                return;
            }
            self.last_seq = Some(seq);
        }
        self.applying = event.seq;
        match &event.kind {
            EventKind::UserMessage { text, by_octet: true, .. } => {
                // Octet carrying on by itself: its own line, not the user's.
                self.push(Item::Info { text: format!("Octet sent: {}", clean(text)) });
            }
            EventKind::UserMessage { text, steer, attachments, from_thread, from_title, .. } => {
                // The files that went with it, each on a line of its own.
                let mut text = clean(text);
                if let Some(sender) =
                    from_title.as_deref().map(str::trim).filter(|s| !s.is_empty()).or(from_thread.as_deref())
                {
                    text = format!("[from {}] {text}", clean(sender));
                }
                for attachment in attachments {
                    text.push_str(&format!("\n📎 {}", clean(&attachment.name)));
                }
                self.push(Item::User { text, steer: *steer });
            }
            EventKind::AssistantDelta { text } => self.streaming.push_str(text),
            EventKind::AssistantMessage { text } => {
                self.streaming.clear();
                self.push(Item::Assistant { text: clean(text) });
            }
            EventKind::ReasoningDelta { text } => self.thinking.push_str(text),
            EventKind::Reasoning { text } => {
                self.thinking.clear();
                if !text.trim().is_empty() {
                    self.push(Item::Thinking { text: clean(text) });
                }
            }
            // Octet's own question: shown as the question, not as a tool too.
            EventKind::ToolCall { name, .. } if is_octets_ask(name) => self.flush_streaming(),
            EventKind::ToolCall { id, name, input } => {
                self.flush_streaming();
                let summary = clean(&tool_summary(name, input));
                self.push(Item::Tool { id: id.clone(), name: name.clone(), summary, result: None });
            }
            EventKind::ToolResult { id, output, is_error } => {
                let found = self.entries.iter_mut().rev().find(
                    |entry| matches!(&entry.item, Item::Tool { id: tool, result: None, .. } if tool == id),
                );
                if let Some(entry) = found {
                    if let Item::Tool { result, .. } = &mut entry.item {
                        *result = Some((*is_error, clean(output)));
                    }
                    entry.cache = None;
                }
            }
            EventKind::ApprovalRequest { id, summary, .. } => {
                self.flush_streaming();
                let summary = clean(summary);
                self.pending.push(Pending { id: id.clone(), summary: summary.clone() });
                self.push(Item::Approval { id: id.clone(), summary, decision: None });
            }
            EventKind::ApprovalResolved { id, decision } => {
                self.pending.retain(|pending| &pending.id != id);
                let found = self
                    .entries
                    .iter_mut()
                    .rev()
                    .find(|entry| matches!(&entry.item, Item::Approval { id: asked, .. } if asked == id));
                if let Some(entry) = found {
                    if let Item::Approval { decision: made, .. } = &mut entry.item {
                        *made = Some(*decision);
                    }
                    entry.cache = None;
                }
            }
            EventKind::QuestionRequest { id, questions } => {
                self.flush_streaming();
                self.asking.push(Asking {
                    id: id.clone(),
                    questions: questions.clone(),
                    answers: Vec::new(),
                });
                self.push(Item::Question { id: id.clone(), questions: questions.clone(), outcome: None });
            }
            EventKind::QuestionResolved { id, answers, dismissed } => {
                self.asking.retain(|asking| &asking.id != id);
                let found = self
                    .entries
                    .iter_mut()
                    .rev()
                    .find(|entry| matches!(&entry.item, Item::Question { id: asked, .. } if asked == id));
                if let Some(entry) = found {
                    if let Item::Question { outcome, .. } = &mut entry.item {
                        *outcome = Some(if *dismissed { Vec::new() } else { answers.clone() });
                    }
                    entry.cache = None;
                }
            }
            EventKind::TurnStarted { target, account } => {
                self.streaming.clear();
                self.thinking.clear();
                let now = (target.clone(), account.clone());
                if self.last_turn.as_ref().is_some_and(|before| before != &now) {
                    self.push(Item::Switch { target: target.clone(), account: account.clone() });
                }
                self.last_turn = Some(now);
                self.note_worker();
            }
            EventKind::TurnCompleted { stop, .. } => {
                // Text that was streamed but never arrived as a finished
                // block (the AI was cut off) stays on screen.
                self.flush_streaming();
                self.thinking.clear();
                self.pending.clear();
                self.asking.clear();
                if *stop == StopReason::Interrupted {
                    self.push(Item::Stopped);
                }
            }
            EventKind::Error { message, kind, .. } => {
                self.flush_streaming();
                self.push(Item::Error { message: clean(message), kind: *kind });
            }
            // The lines written for windows that do not draw dividers.
            EventKind::Info { text }
                if text == CLEARED_TEXT
                    || text == COMPACTED_TEXT
                    || text == "Claude Code summarised the earlier conversation to make room."
                    || text == "The conversation was compacted to free up memory." => {}
            // How the thread runs here: a terminal has no place aside, so it is a line like the others.
            EventKind::Info { text } | EventKind::Note { text } => {
                self.push(Item::Info { text: clean(text) })
            }
            EventKind::Cleared => {
                self.flush_streaming();
                self.push(Item::Cleared);
            }
            EventKind::Compacted { .. } => {
                self.flush_streaming();
                self.push(Item::Compacted);
            }
            // Another model or account took over in the middle of the work
            // (the line saying so comes as its own event). Questions the
            // earlier one asked went away with it.
            EventKind::TargetChanged { target } => {
                self.pending.clear();
                self.asking.clear();
                if let Some(turn) = &mut self.last_turn {
                    turn.0 = target.clone();
                }
                self.note_worker();
            }
            EventKind::AccountChanged { account } => {
                self.pending.clear();
                self.asking.clear();
                if let Some(turn) = &mut self.last_turn {
                    turn.1 = account.clone();
                }
                self.note_worker();
            }
            EventKind::HelperSilent { title, silent_secs, started, .. } => {
                self.flush_streaming();
                let name = if title.trim().is_empty() { "sub-agent" } else { title.trim() };
                let text = if !*started {
                    format!("Helper \"{name}\" never started.")
                } else {
                    let mins = (*silent_secs + 30) / 60;
                    if mins >= 2 {
                        format!("Helper \"{name}\" hasn't answered for {mins} minutes.")
                    } else if mins == 1 {
                        format!("Helper \"{name}\" hasn't answered for 1 minute.")
                    } else {
                        format!("Helper \"{name}\" hasn't answered for {silent_secs} seconds.")
                    }
                };
                self.push(Item::Info { text });
            }
            EventKind::AgentNotice { title, text, urgent } => {
                self.flush_streaming();
                self.push(Item::Notice { title: clean(title), text: clean(text), urgent: *urgent });
            }
            EventKind::Rewound { to_seq, .. } => self.rewind(*to_seq),
            EventKind::RateLimit { .. }
            | EventKind::UsageWindows { .. }
            | EventKind::Plan { .. }
            | EventKind::BackendSession { .. }
            | EventKind::Checkpoint { .. }
            | EventKind::SessionPoint { .. }
            | EventKind::SessionCut { .. }
            | EventKind::Unknown => {}
        }
    }

    fn note_worker(&mut self) {
        if let (Some(seq), Some(turn)) = (self.applying, &self.last_turn) {
            self.workers.push((seq, turn.clone()));
        }
    }

    /// The thread went back to before the event `to_seq`: drop what that
    /// undid and leave one quiet line in its place.
    fn rewind(&mut self, to_seq: u64) {
        self.streaming.clear();
        self.thinking.clear();
        self.pending.clear();
        self.asking.clear();
        self.workers.retain(|(seq, _)| *seq < to_seq);
        self.last_turn = self.workers.last().map(|(_, turn)| turn.clone());
        let undone = self.entries.iter().position(|entry| entry.seq.is_some_and(|seq| seq >= to_seq));
        let mut message = String::new();
        if let Some(first) = undone {
            let said = self.entries[first..].iter().find_map(|entry| match &entry.item {
                Item::User { text, .. } => Some(text.as_str()),
                _ => None,
            });
            message =
                said.and_then(|text| text.lines().find(|line| !line.trim().is_empty())).unwrap_or("").into();
            self.entries.truncate(first);
        }
        self.push(Item::Rewound { message: message.trim().to_string() });
    }

    fn flush_streaming(&mut self) {
        if !self.streaming.trim().is_empty() {
            let text = clean(&std::mem::take(&mut self.streaming));
            self.push(Item::Assistant { text });
        }
        self.streaming.clear();
    }

    fn push(&mut self, item: Item) {
        let gap = match self.entries.last() {
            Some(previous) => previous.item.group() != item.group() || item.group() <= 1,
            None => false,
        };
        self.entries.push(Entry { item, seq: self.applying, gap, cache: None });
    }

    /// The lines that fit a `width` × `height` area, `scroll` lines up from
    /// the newest text. `tail` is shown after everything else (the "working"
    /// line). `account_name` turns an account id into its name.
    pub fn window(
        &mut self,
        width: usize,
        height: usize,
        scroll: usize,
        tail: Vec<Line<'static>>,
        account_name: &dyn Fn(&str) -> String,
    ) -> Window {
        let width = width.max(8);
        for entry in &mut self.entries {
            let fresh = matches!(&entry.cache, Some((cached, _)) if *cached == width)
                && !matches!(entry.item, Item::Switch { .. });
            if !fresh {
                entry.cache = Some((width, render(&entry.item, entry.gap, width, account_name)));
            }
        }
        let mut live = Vec::new();
        if !self.thinking.trim().is_empty() && self.streaming.is_empty() {
            live.push(Line::default());
            live.extend(thinking_lines(&clean(&self.thinking), width));
        }
        if !self.streaming.is_empty() {
            if !self.entries.is_empty() {
                live.push(Line::default());
            }
            live.extend(assistant_lines(&clean(&self.streaming), width));
        }
        live.extend(tail);

        let stored: usize =
            self.entries.iter().map(|entry| entry.cache.as_ref().map_or(0, |c| c.1.len())).sum();
        let total = stored + live.len();
        let scroll = scroll.min(total.saturating_sub(height));
        let end = total - scroll;
        let start = end.saturating_sub(height);

        let mut lines = Vec::with_capacity(end - start);
        let mut offset = 0;
        for entry in &self.entries {
            let Some((_, cached)) = &entry.cache else { continue };
            let next = offset + cached.len();
            if next > start && offset < end {
                let from = start.saturating_sub(offset);
                let to = (end - offset).min(cached.len());
                lines.extend(cached[from..to].iter().cloned());
            }
            offset = next;
            if offset >= end {
                break;
            }
        }
        if end > stored {
            let from = start.saturating_sub(stored);
            lines.extend(live.into_iter().take(end - stored).skip(from));
        }
        Window { lines, below: scroll, scroll }
    }
}

fn render(item: &Item, gap: bool, width: usize, account_name: &dyn Fn(&str) -> String) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    if gap {
        lines.push(Line::default());
    }
    let body = width.saturating_sub(2).max(4);
    match item {
        Item::User { text, steer } => {
            let accent = Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD);
            let bold = Style::new().add_modifier(Modifier::BOLD);
            for (index, line) in wrap(text, body).into_iter().enumerate() {
                let marker = match (index, steer) {
                    (0, false) => "› ",
                    (0, true) => "↪ ",
                    _ => "  ",
                };
                lines.push(Line::from(vec![Span::styled(marker, accent), Span::styled(line, bold)]));
            }
        }
        Item::Assistant { text } => lines.extend(assistant_lines(text, width)),
        Item::Thinking { text } => lines.extend(thinking_lines(text, width)),
        Item::Tool { name, summary, result, .. } => {
            let mut spans = vec![
                Span::styled("  ▸ ", Style::new().fg(Color::Magenta)),
                Span::styled(name.clone(), DIM.add_modifier(Modifier::BOLD)),
            ];
            if summary != name {
                let room = body.saturating_sub(name.chars().count() + 3);
                spans.push(Span::styled(format!("  {}", fit(summary, room)), DIM));
            }
            lines.push(Line::from(spans));
            if let Some((failed, output)) = result {
                let mut shown = output.lines().filter(|line| !line.trim().is_empty());
                if let Some(first) = shown.next() {
                    let more = shown.count();
                    let extra = if more > 0 { format!("  (+{more} more lines)") } else { String::new() };
                    let room = body.saturating_sub(4 + extra.chars().count());
                    let style = if *failed { Style::new().fg(Color::Red) } else { DIM };
                    let mark = if *failed { "✗ " } else { "" };
                    lines.push(Line::from(Span::styled(
                        format!("    {mark}{}{extra}", fit(first.trim(), room)),
                        style,
                    )));
                } else if *failed {
                    lines.push(Line::from(Span::styled("    ✗ failed", Style::new().fg(Color::Red))));
                }
            }
        }
        Item::Approval { summary, decision, .. } => {
            let asked = Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD);
            for (index, line) in
                wrap(&format!("Needs your OK: {summary}"), body.saturating_sub(2)).into_iter().enumerate()
            {
                let marker = if index == 0 { "  ? " } else { "    " };
                lines.push(Line::from(Span::styled(format!("{marker}{line}"), asked)));
            }
            let (text, style) = match decision {
                None => ("    waiting for your answer", DIM),
                Some(ApprovalDecision::Allow) => ("    ✓ allowed", Style::new().fg(Color::Green)),
                Some(ApprovalDecision::AllowSession) => {
                    ("    ✓ allowed for the rest of this session", Style::new().fg(Color::Green))
                }
                Some(ApprovalDecision::Deny) => ("    ✗ declined", Style::new().fg(Color::Red)),
            };
            lines.push(Line::from(Span::styled(text, style)));
        }
        Item::Question { questions, outcome, .. } => {
            let asked = Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD);
            let title = clean(&format!("Needs your answer: {}", question_title(questions)));
            for (index, line) in wrap(&title, body.saturating_sub(2)).into_iter().enumerate() {
                let marker = if index == 0 { "  ? " } else { "    " };
                lines.push(Line::from(Span::styled(format!("{marker}{line}"), asked)));
            }
            for (number, question) in questions.iter().enumerate() {
                let mut text = question.question.clone();
                if questions.len() > 1 {
                    text = format!("{}. {text}", number + 1);
                }
                if question.multiple {
                    text.push_str(" (one or more)");
                }
                for line in wrap(&clean(&text), body.saturating_sub(2)) {
                    lines.push(Line::from(Span::styled(
                        format!("    {line}"),
                        Style::new().add_modifier(Modifier::BOLD),
                    )));
                }
                for (index, option) in question.options.iter().enumerate() {
                    let mut text = format!("{}) {}", index + 1, option.label);
                    if let Some(description) = &option.description {
                        text.push_str(&format!(" — {description}"));
                    }
                    for (row, line) in wrap(&clean(&text), body.saturating_sub(4)).into_iter().enumerate() {
                        let indent = if row == 0 { "      " } else { "         " };
                        lines.push(Line::from(Span::styled(format!("{indent}{line}"), Style::new())));
                    }
                }
            }
            match outcome {
                None => lines.push(Line::from(Span::styled("    waiting for your answer", DIM))),
                Some(answers) if answers.is_empty() => lines.push(Line::from(Span::styled(
                    "    ✗ closed without an answer",
                    Style::new().fg(Color::Red),
                ))),
                Some(answers) => {
                    for answer in answers {
                        let mut said = answer.labels.clone();
                        if !answer.text.is_empty() {
                            said.push(format!("“{}”", answer.text));
                        }
                        let text = format!("✓ {}", said.join(", "));
                        for line in wrap(&clean(&text), body.saturating_sub(2)) {
                            lines.push(Line::from(Span::styled(
                                format!("    {line}"),
                                Style::new().fg(Color::Green),
                            )));
                        }
                    }
                }
            }
        }
        Item::Error { message, kind } => {
            let red = Style::new().fg(Color::Red);
            for (index, line) in wrap(message, body.saturating_sub(2)).into_iter().enumerate() {
                let marker = if index == 0 { "  ! " } else { "    " };
                lines.push(Line::from(Span::styled(format!("{marker}{line}"), red)));
            }
            let hint = match kind {
                ErrorKind::Limit => {
                    Some("This account has no usage left for now. Switch account with F3, or model with F2.")
                }
                ErrorKind::Auth => Some("This account needs to sign in again: /account add <provider>"),
                ErrorKind::Overloaded | ErrorKind::Offline | ErrorKind::Backend | ErrorKind::Other => None,
            };
            if let Some(hint) = hint {
                for line in wrap(hint, body.saturating_sub(2)) {
                    lines.push(Line::from(Span::styled(format!("    {line}"), DIM)));
                }
            }
        }
        Item::Info { text } => {
            for line in wrap(text, body) {
                lines.push(Line::from(Span::styled(format!("  {line}"), DIM)));
            }
        }
        Item::Notice { title, text, urgent } => {
            let style = if *urgent {
                Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD)
            } else {
                Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD)
            };
            let head = if title.is_empty() {
                if *urgent {
                    "Urgent notice".to_string()
                } else {
                    "Notice".to_string()
                }
            } else if *urgent {
                format!("Urgent · {title}")
            } else {
                title.clone()
            };
            for (index, line) in wrap(&head, body.saturating_sub(2)).into_iter().enumerate() {
                let marker = if index == 0 { "  • " } else { "    " };
                lines.push(Line::from(Span::styled(format!("{marker}{line}"), style)));
            }
            for line in wrap(text, body.saturating_sub(2)) {
                lines.push(Line::from(Span::styled(format!("    {line}"), Style::new())));
            }
        }
        Item::Switch { target, account } => {
            let mut text = format!("now on {}", target.label());
            if let Some(account) = account {
                text.push_str(&format!("  ·  account {}", account_name(account)));
            }
            lines.push(Line::from(Span::styled(
                format!("  ── {} ──", fit(&text, body.saturating_sub(8))),
                DIM,
            )));
        }
        Item::Stopped => lines.push(Line::from(Span::styled("  ■ stopped", DIM))),
        Item::Cleared => {
            let label = format!("── {CLEARED_DIVIDER} ");
            let rule = "─".repeat(body.saturating_sub(label.chars().count()).min(40));
            lines.push(Line::from(Span::styled(format!("  {label}{rule}"), Style::new().fg(Color::Cyan))));
        }
        Item::Compacted => {
            let label = format!("── {COMPACTED_DIVIDER} ");
            let rule = "─".repeat(body.saturating_sub(label.chars().count()).min(40));
            lines.push(Line::from(Span::styled(format!("  {label}{rule}"), Style::new().fg(Color::Cyan))));
        }
        Item::Rewound { message } => {
            let text = if message.is_empty() {
                "Went back to an earlier message.".to_string()
            } else {
                format!("Went back to before: “{}”", fit(message, body.saturating_sub(26).max(8)))
            };
            lines.push(Line::from(Span::styled(format!("  ↶ {text}"), DIM)));
        }
    }
    lines
}

/// The AI's answer, with just enough formatting to keep code and headings
/// recognisable.
fn assistant_lines(text: &str, width: usize) -> Vec<Line<'static>> {
    let body = width.saturating_sub(2).max(4);
    let code = Style::new().fg(Color::Cyan);
    let heading = Style::new().add_modifier(Modifier::BOLD);
    let mut lines = Vec::new();
    let mut in_code = false;
    for source in text.trim_end().split('\n') {
        let fence = source.trim_start().starts_with("```");
        if fence {
            in_code = !in_code;
            lines.push(Line::from(Span::styled(format!("  {}", fit(source, body)), DIM)));
            continue;
        }
        let style = if in_code {
            code
        } else if source.starts_with('#') {
            heading
        } else {
            Style::new()
        };
        for line in wrap(source, body) {
            lines.push(Line::from(Span::styled(format!("  {line}"), style)));
        }
    }
    lines
}

/// The model's thinking: a few dim lines, not the whole monologue.
fn thinking_lines(text: &str, width: usize) -> Vec<Line<'static>> {
    const SHOWN: usize = 4;
    let style = DIM.add_modifier(Modifier::ITALIC);
    let wrapped: Vec<String> = wrap(text.trim(), width.saturating_sub(4).max(4))
        .into_iter()
        .filter(|line| !line.trim().is_empty())
        .collect();
    let hidden = wrapped.len().saturating_sub(SHOWN);
    let mut lines: Vec<Line<'static>> = wrapped
        .into_iter()
        .skip(hidden)
        .map(|line| Line::from(Span::styled(format!("  ┊ {line}"), style)))
        .collect();
    if hidden > 0 {
        lines.insert(0, Line::from(Span::styled("  ┊ …", style)));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use serde_json::json;

    fn stored(seq: u64, kind: EventKind) -> Event {
        Event { seq: Some(seq), ts: Utc::now(), kind }
    }

    fn plain(window: &Window) -> Vec<String> {
        window
            .lines
            .iter()
            .map(|line| line.spans.iter().map(|span| span.content.as_ref()).collect::<String>())
            .collect()
    }

    fn show(transcript: &mut Transcript, height: usize, scroll: usize) -> Vec<String> {
        plain(&transcript.window(60, height, scroll, Vec::new(), &|id| id.to_string()))
    }

    #[test]
    fn a_new_conversation_is_a_divider_and_what_came_before_stays() {
        let said = |seq, text: &str| {
            stored(
                seq,
                EventKind::UserMessage {
                    text: text.into(),
                    steer: false,
                    attachments: Vec::new(),
                    by_octet: false,
                    from_thread: None,
                    from_title: None,
                },
            )
        };
        let mut transcript = Transcript::from_events(&[
            said(0, "before"),
            stored(1, EventKind::AssistantMessage { text: "An answer.".into() }),
            stored(2, EventKind::Cleared),
            stored(3, EventKind::Info { text: CLEARED_TEXT.into() }),
            said(4, "after"),
        ]);
        let lines = show(&mut transcript, 50, 0);
        assert_eq!(lines[0], "› before");
        assert!(lines.iter().any(|line| line.contains("An answer.")));
        let divider = lines.iter().position(|line| line.contains("── New conversation from here ")).unwrap();
        assert!(divider > 0 && lines.last().unwrap() == "› after", "{lines:#?}");
        // The line for older windows is not shown as well.
        assert!(!lines.iter().any(|line| line.contains("is not told what was said")), "{lines:#?}");
    }

    #[test]
    fn a_note_about_how_the_thread_runs_is_shown_as_a_line() {
        let mut transcript = Transcript::from_events(&[
            stored(0, EventKind::Note { text: "Antigravity runs the old way here: because.".into() }),
            stored(1, EventKind::AssistantMessage { text: "An answer.".into() }),
        ]);
        let lines = show(&mut transcript, 80, 0);
        assert!(lines.iter().any(|line| line.contains("Antigravity runs the old way here")), "{lines:#?}");
    }

    #[test]
    fn shows_a_conversation_with_tools_and_approvals() {
        let target = Target::new("claude", "sonnet");
        let mut transcript = Transcript::from_events(&[
            stored(
                0,
                EventKind::UserMessage {
                    text: "run it".into(),
                    steer: false,
                    attachments: Vec::new(),
                    by_octet: false,
                    from_thread: None,
                    from_title: None,
                },
            ),
            stored(1, EventKind::TurnStarted { target: target.clone(), account: Some("a".into()) }),
            stored(
                2,
                EventKind::ToolCall {
                    id: "t".into(),
                    name: "Bash".into(),
                    input: json!({"command": "echo hi"}),
                },
            ),
            stored(
                3,
                EventKind::ApprovalRequest {
                    id: "p".into(),
                    tool: "Bash".into(),
                    summary: "echo hi".into(),
                    detail: json!(null),
                },
            ),
        ]);
        assert_eq!(transcript.pending.len(), 1);
        transcript.apply(&stored(
            4,
            EventKind::ApprovalResolved { id: "p".into(), decision: ApprovalDecision::Allow },
        ));
        transcript.apply(&stored(
            5,
            EventKind::ToolResult { id: "t".into(), output: "hi\nthere\n".into(), is_error: false },
        ));
        transcript.apply(&Event::ephemeral(EventKind::AssistantDelta { text: "Do".into() }));
        assert!(show(&mut transcript, 50, 0).last().unwrap().contains("Do"));
        transcript.apply(&stored(6, EventKind::AssistantMessage { text: "Done.".into() }));
        transcript.apply(&stored(7, EventKind::TurnCompleted { stop: StopReason::Completed, usage: None }));
        assert!(transcript.pending.is_empty());

        let lines = show(&mut transcript, 50, 0);
        assert_eq!(
            lines,
            [
                "› run it",
                "",
                "  ▸ Bash  echo hi",
                "    hi  (+1 more lines)",
                "  ? Needs your OK: echo hi",
                "    ✓ allowed",
                "",
                "  Done.",
            ]
        );
        assert_eq!(transcript.next_seq(), 8);
    }

    fn asked() -> Vec<Question> {
        serde_json::from_value(json!([
            { "id": "q1", "header": "Database", "question": "Which database?",
              "options": [{ "label": "SQLite", "description": "One file." }, { "label": "Postgres" }],
              "multiple": false, "other": true },
            { "id": "q2", "header": "", "question": "Which checks?",
              "options": [{ "label": "Lint" }, { "label": "Tests" }, { "label": "Types" }],
              "multiple": true, "other": true },
            { "id": "q3", "header": "", "question": "Anything else?", "options": [], "multiple": false, "other": true }
        ]))
        .unwrap()
    }

    #[test]
    fn octets_own_ask_is_shown_as_its_question_only() {
        for name in [
            "mcp__octet__ask",
            "octet.ask",
            "ask (octet MCP Server)",
            "Run mcp_octet_ask",
            "Run mcp_octet_ask?",
        ] {
            assert!(is_octets_ask(name), "{name}");
        }
        for name in ["ask", "mcp__other__ask", "mcp__octet__asks", "octet.secret_run", "AskUserQuestion"] {
            assert!(!is_octets_ask(name), "{name}");
        }
        let mut transcript = Transcript::from_events(&[
            stored(
                0,
                EventKind::ToolCall { id: "t1".into(), name: "mcp__octet__ask".into(), input: json!({}) },
            ),
            stored(1, EventKind::QuestionRequest { id: "q-1".into(), questions: asked() }),
            stored(
                2,
                EventKind::ToolCall { id: "t2".into(), name: "mcp__other__ask".into(), input: json!({}) },
            ),
        ]);
        let shown = show(&mut transcript, 50, 0).join(
            "
",
        );
        assert!(shown.contains("? Needs your answer: Database"), "{shown}");
        assert!(!shown.contains("mcp__octet__ask"), "{shown}");
        assert!(shown.contains("mcp__other__ask"), "{shown}");
    }

    #[test]
    fn a_question_with_choices_is_shown_numbered_and_what_became_of_it() {
        let mut transcript = Transcript::from_events(&[stored(
            0,
            EventKind::QuestionRequest { id: "q-1".into(), questions: asked() },
        )]);
        assert_eq!(transcript.asking.len(), 1);
        assert_eq!(transcript.asking[0].current().unwrap().id, "q1");
        assert_eq!(
            show(&mut transcript, 50, 0),
            [
                "  ? Needs your answer: Database",
                "    1. Which database?",
                "      1) SQLite — One file.",
                "      2) Postgres",
                "    2. Which checks? (one or more)",
                "      1) Lint",
                "      2) Tests",
                "      3) Types",
                "    3. Anything else?",
                "    waiting for your answer",
            ]
        );
        let answers = vec![
            QuestionAnswer { id: "q1".into(), labels: vec!["SQLite".into()], text: String::new() },
            QuestionAnswer {
                id: "q2".into(),
                labels: vec!["Lint".into(), "Types".into()],
                text: String::new(),
            },
            QuestionAnswer { id: "q3".into(), labels: Vec::new(), text: "No.".into() },
        ];
        transcript
            .apply(&stored(1, EventKind::QuestionResolved { id: "q-1".into(), answers, dismissed: false }));
        assert!(transcript.asking.is_empty());
        let lines = show(&mut transcript, 50, 0);
        assert_eq!(lines[lines.len() - 3..], ["    ✓ SQLite", "    ✓ Lint, Types", "    ✓ “No.”"]);

        let mut closed = Transcript::from_events(&[
            stored(0, EventKind::QuestionRequest { id: "q-2".into(), questions: asked()[2..].to_vec() }),
            stored(1, EventKind::QuestionResolved { id: "q-2".into(), answers: Vec::new(), dismissed: true }),
        ]);
        assert_eq!(
            show(&mut closed, 10, 0),
            ["  ? Needs your answer: Anything else?", "    Anything else?", "    ✗ closed without an answer"]
        );
        // The end of the turn takes an open question away too.
        let mut ended = Transcript::from_events(&[
            stored(0, EventKind::QuestionRequest { id: "q-3".into(), questions: asked() }),
            stored(1, EventKind::TurnCompleted { stop: StopReason::Interrupted, usage: None }),
        ]);
        assert!(ended.asking.is_empty());
        assert!(show(&mut ended, 50, 0).contains(&"  ■ stopped".to_string()));
    }

    #[test]
    fn a_typed_answer_is_read_as_numbers_or_words() {
        let questions = asked();
        let read = |index: usize, typed: &str| read_answer(&questions[index], typed);
        let chosen = |labels: &[&str]| labels.iter().map(|label| label.to_string()).collect::<Vec<_>>();
        assert_eq!(read(0, " 2 ").unwrap().labels, chosen(&["Postgres"]));
        assert_eq!(read(1, "3, 1").unwrap().labels, chosen(&["Lint", "Types"]));
        assert_eq!(read(1, "1 2").unwrap().labels, chosen(&["Lint", "Tests"]));
        let own = read(0, "MySQL, please").unwrap();
        assert_eq!((own.labels.len(), own.text.as_str()), (0, "MySQL, please"));
        assert_eq!(read(2, "42").unwrap().text, "42", "no choices: the number is the answer");
        assert_eq!(read(0, "1, 2").unwrap_err(), "This question takes only one choice.");
        assert_eq!(read(0, "3").unwrap_err(), "There is no choice 3: the choices go from 1 to 2.");
        assert_eq!(read(0, "  ").unwrap_err(), "Type the number of a choice, or your own answer.");
        let mut only = questions[0].clone();
        only.other = false;
        assert_eq!(read_answer(&only, "maybe").unwrap_err(), "Type the number of a choice, from 1 to 2.");
    }

    #[test]
    fn repeated_events_are_shown_once() {
        let mut transcript = Transcript::default();
        let message = stored(3, EventKind::AssistantMessage { text: "once".into() });
        transcript.apply(&message);
        transcript.apply(&message);
        assert_eq!(show(&mut transcript, 10, 0), ["  once"]);
    }

    #[test]
    fn marks_a_change_of_model_or_account() {
        let mut transcript = Transcript::default();
        let first = Target::new("claude", "sonnet");
        let second = Target::new("codex", "gpt");
        transcript.apply(&stored(0, EventKind::TurnStarted { target: first.clone(), account: None }));
        transcript.apply(&stored(1, EventKind::TurnStarted { target: first, account: None }));
        assert!(show(&mut transcript, 10, 0).is_empty());
        transcript.apply(&stored(2, EventKind::TurnStarted { target: second, account: Some("work".into()) }));
        let lines = show(&mut transcript, 10, 0);
        assert!(lines[0].contains("now on codex · gpt") && lines[0].contains("account work"), "{lines:?}");
    }

    #[test]
    fn scrolls_through_long_conversations() {
        let mut transcript = Transcript::default();
        for index in 0..30 {
            transcript.apply(&stored(index, EventKind::Info { text: format!("line {index}") }));
        }
        assert_eq!(show(&mut transcript, 3, 0), ["  line 27", "  line 28", "  line 29"]);
        assert_eq!(show(&mut transcript, 3, 5), ["  line 22", "  line 23", "  line 24"]);
        // Scrolling past the top stops at the first line.
        let window = transcript.window(40, 3, 1000, Vec::new(), &|id| id.to_string());
        assert_eq!(plain(&window), ["  line 0", "  line 1", "  line 2"]);
        assert_eq!(window.scroll, 27);
    }

    #[test]
    fn going_back_drops_what_was_undone_and_says_so() {
        let claude = Target::new("claude", "sonnet");
        let codex = Target::new("codex", "gpt");
        let user = |seq, text: &str| {
            stored(
                seq,
                EventKind::UserMessage {
                    text: text.into(),
                    steer: false,
                    attachments: Vec::new(),
                    by_octet: false,
                    from_thread: None,
                    from_title: None,
                },
            )
        };
        let said = |seq, text: &str| stored(seq, EventKind::AssistantMessage { text: text.into() });
        let started = |seq, target: &Target| {
            stored(seq, EventKind::TurnStarted { target: target.clone(), account: None })
        };
        let done = |seq| stored(seq, EventKind::TurnCompleted { stop: StopReason::Completed, usage: None });
        let mut transcript = Transcript::from_events(&[
            user(1, "first"),
            started(2, &claude),
            stored(3, EventKind::Checkpoint { commit: "c".into(), message_seq: 1 }),
            said(4, "one"),
            done(5),
            user(6, "second thing\nwith more words"),
            started(7, &codex),
            said(8, "two"),
            done(9),
            user(10, "third"),
            started(11, &codex),
        ]);
        transcript.apply(&Event::ephemeral(EventKind::AssistantDelta { text: "half".into() }));
        transcript.apply(&stored(12, EventKind::Rewound { to_seq: 6, files: true }));
        assert_eq!(
            show(&mut transcript, 20, 0),
            ["› first", "", "  one", "", "  ↶ Went back to before: “second thing”"]
        );
        // The next turn is on the model from before the undone part, so no
        // "now on" line appears; a different one does get its line.
        transcript.apply(&user(13, "again"));
        transcript.apply(&started(14, &claude));
        transcript.apply(&said(15, "three"));
        transcript.apply(&done(16));
        let lines = show(&mut transcript, 20, 0);
        assert_eq!(lines[5..], ["", "› again", "", "  three"], "{lines:?}");

        // Going back past an earlier going-back takes its line along.
        transcript.apply(&stored(17, EventKind::Rewound { to_seq: 1, files: false }));
        assert_eq!(show(&mut transcript, 20, 0), ["  ↶ Went back to before: “first”"]);
        assert_eq!(transcript.next_seq(), 18);
    }

    #[test]
    fn an_interrupted_answer_keeps_what_was_written() {
        let mut transcript = Transcript::default();
        transcript.apply(&Event::ephemeral(EventKind::AssistantDelta { text: "half an ans".into() }));
        transcript.apply(&stored(0, EventKind::TurnCompleted { stop: StopReason::Interrupted, usage: None }));
        assert_eq!(show(&mut transcript, 10, 0), ["  half an ans", "", "  ■ stopped"]);
    }

    #[test]
    fn renders_agent_notice_and_inter_thread_user_attribution() {
        let mut transcript = Transcript::from_events(&[
            stored(
                0,
                EventKind::UserMessage {
                    text: "Backend ready".into(),
                    steer: false,
                    attachments: Vec::new(),
                    by_octet: false,
                    from_thread: Some("t-worker".into()),
                    from_title: Some("Worker A".into()),
                },
            ),
            stored(
                1,
                EventKind::AgentNotice {
                    title: "Preview live".into(),
                    text: "Listening on localhost:5173".into(),
                    urgent: true,
                },
            ),
        ]);
        let lines = show(&mut transcript, 80, 0);
        assert!(lines.iter().any(|l| l.contains("[from Worker A] Backend ready")), "{lines:#?}");
        assert!(lines.iter().any(|l| l.contains("Urgent · Preview live")), "{lines:#?}");
        assert!(lines.iter().any(|l| l.contains("Listening on localhost:5173")), "{lines:#?}");
    }
}
