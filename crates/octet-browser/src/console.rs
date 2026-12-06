//! What a tab's pages say: their console, their uncaught errors, what the
//! browser says about them, requests that failed, and what Octet stopped.
//!
//! Collected on the connection's reading thread as the events arrive
//! (nothing waits for a reader), into a ring per tab: the last
//! [`CONSOLE_KEPT`] entries, each cut at [`CONSOLE_ENTRY_CHARS`]
//! characters. Every entry has a number that only grows; the same line
//! many times in a row is one entry with a count (it takes the newest
//! number each time it comes again, so that reading "since" a number sees
//! it again). A line marks each new page in the tab.
//!
//! A page that writes more than [`CONSOLE_FLOOD`] lines in a second is no
//! longer listened to until its tab has a new page (an entry says so): the
//! browser sends every line over the one pipe all tabs share, and one page
//! that logs without end would slow every tab.

use std::collections::VecDeque;
use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

/// How many entries a tab keeps.
pub const CONSOLE_KEPT: usize = 500;
/// How many characters of one entry are kept.
pub const CONSOLE_ENTRY_CHARS: usize = 2000;
/// More console lines (and uncaught errors, and the browser's own lines)
/// than this in one second is a flood: Octet stops listening to that page's
/// console. A page's own logging, even a chatty one, is tens of lines a
/// second; a thousand is a loop that logs. (Seen: a loop that logs sends
/// about 50,000 lines a second, and reading them took longer than saying
/// them, for every tab.)
pub const CONSOLE_FLOOD: u32 = 1_000;

/// How many console lines were said in the current second (see
/// [`CONSOLE_FLOOD`]). The time is given, so it is tested without a clock.
///
/// The time is when the page said the line (its own time stamp, see
/// [`said_at`]), not when Octet read it: on a busy computer the lines of a
/// flood reach Octet far more slowly than the page says them (on two
/// processor cores, fewer than a thousand a second), and counted as they
/// were read, a flood went on being read in full for seconds.
#[derive(Debug, Clone, Default)]
pub(crate) struct Rate {
    /// Since 1970.
    began: Option<Duration>,
    count: u32,
}

impl Rate {
    /// One more line, said at `at` (since 1970): whether that makes more
    /// than [`CONSOLE_FLOOD`] in the second that began with the first of
    /// them. (A line stamped before that first one counts in its second.)
    pub(crate) fn one_more(&mut self, at: Duration) -> bool {
        match self.began {
            Some(began) if at.saturating_sub(began) < Duration::from_secs(1) => self.count += 1,
            _ => {
                self.began = Some(at);
                self.count = 1;
            }
        }
        self.count > CONSOLE_FLOOD
    }
}

/// The entry that says a page's console is no longer listened to.
pub(crate) fn flood_sentence() -> String {
    format!(
        "This page wrote more than {CONSOLE_FLOOD} lines to its console in a second; Octet stopped listening to its console until the next page loads."
    )
}

/// What kind of line an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConsoleKind {
    /// `console.log` (and `dir`, `table`, `trace`, `count`, … ).
    Log,
    Info,
    Warning,
    /// `console.error` and a failed `console.assert`.
    Error,
    Debug,
    /// An uncaught exception or a rejected promise nobody handled.
    Exception,
    /// What the browser itself says about the page (blocked content, …).
    Browser,
    /// A request that could not be made, or was answered with 400 or above.
    Request,
    /// A new page began in the tab.
    Page,
    /// What Octet stopped, and why.
    Octet,
}

impl ConsoleKind {
    /// The kind's name in one word, as it is written in [`ConsoleEntry`]'s line.
    pub fn name(self) -> &'static str {
        match self {
            ConsoleKind::Log => "log",
            ConsoleKind::Info => "info",
            ConsoleKind::Warning => "warning",
            ConsoleKind::Error => "error",
            ConsoleKind::Debug => "debug",
            ConsoleKind::Exception => "exception",
            ConsoleKind::Browser => "browser",
            ConsoleKind::Request => "request",
            ConsoleKind::Page => "page",
            ConsoleKind::Octet => "octet",
        }
    }

    /// The kind of that name ([`ConsoleKind::name`]), if there is one.
    pub fn from_name(name: &str) -> Option<ConsoleKind> {
        ConsoleKind::ALL.into_iter().find(|kind| kind.name().eq_ignore_ascii_case(name.trim()))
    }

    pub const ALL: [ConsoleKind; 10] = [
        ConsoleKind::Log,
        ConsoleKind::Info,
        ConsoleKind::Warning,
        ConsoleKind::Error,
        ConsoleKind::Debug,
        ConsoleKind::Exception,
        ConsoleKind::Browser,
        ConsoleKind::Request,
        ConsoleKind::Page,
        ConsoleKind::Octet,
    ];
}

/// One entry of a tab's console.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsoleEntry {
    /// Only ever grows within a tab.
    pub number: u64,
    /// When it was said (the last time, for a repeated line).
    pub at: SystemTime,
    pub kind: ConsoleKind,
    pub text: String,
    /// Where it came from: `address:line:column`, an address, or empty.
    pub source: String,
    /// How many times in a row it was said.
    pub count: u32,
}

impl fmt::Display for ConsoleEntry {
    /// One line (the text may hold more, like a stack):
    /// `#12 error (3 times) at http://127.0.0.1:3000/app.js:10:5: Oh no`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{} {}", self.number, self.kind.name())?;
        if self.count > 1 {
            write!(f, " ({} times)", self.count)?;
        }
        if !self.source.is_empty() {
            write!(f, " at {}", self.source)?;
        }
        write!(f, ": {}", self.text)
    }
}

/// The ring of one tab.
#[derive(Debug, Default)]
pub(crate) struct Console {
    entries: VecDeque<ConsoleEntry>,
    last_number: u64,
}

impl Console {
    pub(crate) fn push(&mut self, kind: ConsoleKind, text: &str, source: &str, at: SystemTime) {
        let text = cut(text.trim_end(), CONSOLE_ENTRY_CHARS);
        let source = cut(source, 300);
        self.last_number += 1;
        if let Some(last) = self.entries.back_mut() {
            if kind != ConsoleKind::Page && last.kind == kind && last.text == text && last.source == source {
                last.count = last.count.saturating_add(1);
                last.number = self.last_number;
                last.at = at;
                return;
            }
        }
        if self.entries.len() >= CONSOLE_KEPT {
            self.entries.pop_front();
        }
        self.entries.push_back(ConsoleEntry { number: self.last_number, at, kind, text, source, count: 1 });
    }

    /// The entries with a number above `since` (all with `None`) of the
    /// kinds named (all kinds when `kinds` is empty), oldest first.
    pub(crate) fn read(&self, since: Option<u64>, kinds: &[ConsoleKind]) -> Vec<ConsoleEntry> {
        self.entries
            .iter()
            .filter(|entry| since.is_none_or(|since| entry.number > since))
            .filter(|entry| kinds.is_empty() || kinds.contains(&entry.kind))
            .cloned()
            .collect()
    }

    /// Forget every entry; numbers go on from where they were.
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

/// At most `most` characters of `text`, with `…` when it was longer.
pub(crate) fn cut(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_string(),
    }
}

/// A browser time stamp (milliseconds since 1970) as a time; now without one.
pub(crate) fn time_of(stamp: &Value) -> SystemTime {
    stamp
        .as_f64()
        .filter(|ms| ms.is_finite() && *ms > 0.0)
        .map(|ms| UNIX_EPOCH + Duration::from_micros((ms * 1000.0) as u64))
        .unwrap_or_else(SystemTime::now)
}

/// When a console line was said, as a time since 1970: its browser time
/// stamp ([`time_of`]), now without one.
pub(crate) fn said_at(stamp: &Value) -> Duration {
    time_of(stamp).duration_since(UNIX_EPOCH).unwrap_or_default()
}

/// `address:line:column` (1-based) of the top of a stack, or of an
/// exception's own place.
fn place(url: &Value, line: &Value, column: &Value) -> String {
    let url = url.as_str().unwrap_or_default();
    if url.is_empty() {
        return String::new();
    }
    match (line.as_i64(), column.as_i64()) {
        (Some(line), Some(column)) => format!("{url}:{}:{}", line + 1, column + 1),
        (Some(line), None) => format!("{url}:{}", line + 1),
        _ => url.to_string(),
    }
}

fn top_of(stack: &Value) -> String {
    let frame = &stack["callFrames"][0];
    place(&frame["url"], &frame["lineNumber"], &frame["columnNumber"])
}

/// `Runtime.consoleAPICalled`: kind, text, where.
pub(crate) fn console_call(params: &Value) -> Option<(ConsoleKind, String, String)> {
    let kind = match params["type"].as_str().unwrap_or("log") {
        // Groups' ends, profiles and clearing say nothing to read.
        "endGroup" | "clear" | "profile" | "profileEnd" => return None,
        "info" => ConsoleKind::Info,
        "warning" => ConsoleKind::Warning,
        "error" | "assert" => ConsoleKind::Error,
        "debug" => ConsoleKind::Debug,
        _ => ConsoleKind::Log,
    };
    let args = params["args"].as_array().cloned().unwrap_or_default();
    let mut text = formatted(&args);
    if params["type"] == "assert" {
        text = if text.is_empty() { "Assertion failed".into() } else { format!("Assertion failed: {text}") };
    }
    Some((kind, text, top_of(&params["stackTrace"])))
}

/// The arguments of a console call as one text, the way a browser's
/// console writes them: a first text with `%s`, `%d`, `%i`, `%f`, `%o`,
/// `%O`, `%c` takes the next arguments into it; the rest follow, one blank
/// apart.
fn formatted(args: &[Value]) -> String {
    let mut rest = args.iter();
    let mut parts = Vec::new();
    if let Some(first) = args.first().filter(|first| first["type"] == "string") {
        rest.next();
        let format = first["value"].as_str().unwrap_or_default();
        let mut out = String::new();
        let mut chars = format.chars().peekable();
        while let Some(c) = chars.next() {
            if c != '%' {
                out.push(c);
                continue;
            }
            match chars.peek().copied() {
                Some('%') => {
                    chars.next();
                    out.push('%');
                }
                Some(spec @ ('s' | 'd' | 'i' | 'f' | 'o' | 'O' | 'c')) => {
                    chars.next();
                    match (spec, rest.next()) {
                        ('c', Some(_)) => {}
                        ('d' | 'i', Some(arg)) => out.push_str(
                            &arg["value"]
                                .as_f64()
                                .map(|n| (n.trunc() as i64).to_string())
                                .unwrap_or_else(|| "NaN".into()),
                        ),
                        (_, Some(arg)) => out.push_str(&remote(arg)),
                        (_, None) => {
                            out.push('%');
                            out.push(spec);
                        }
                    }
                }
                _ => out.push('%'),
            }
        }
        parts.push(out);
    }
    parts.extend(rest.map(remote));
    parts.join(" ")
}

/// A value of the page (`Runtime.RemoteObject`) as text.
pub(crate) fn remote(value: &Value) -> String {
    if let Some(special) = value["unserializableValue"].as_str() {
        return special.to_string();
    }
    match value["type"].as_str().unwrap_or_default() {
        "string" => value["value"].as_str().unwrap_or_default().to_string(),
        "number" | "boolean" => value["value"].to_string(),
        "undefined" => "undefined".into(),
        "object" if value["subtype"] == "null" => "null".into(),
        "object" if value["subtype"] == "error" => {
            value["description"].as_str().unwrap_or("Error").to_string()
        }
        "object" if value.get("preview").is_some() => preview(&value["preview"]),
        _ => value["description"].as_str().unwrap_or_default().to_string(),
    }
}

/// The browser's short look into an object: `{a: 1, b: "x"}`, `[1, 2]`.
fn preview(preview: &Value) -> String {
    let array = preview["subtype"] == "array";
    let properties = preview["properties"].as_array().cloned().unwrap_or_default();
    let mut items: Vec<String> = properties
        .iter()
        .map(|property| {
            let value = property["value"].as_str().unwrap_or_default();
            let value = if property["type"] == "string" { format!("\"{value}\"") } else { value.to_string() };
            if array {
                value
            } else {
                format!("{}: {value}", property["name"].as_str().unwrap_or_default())
            }
        })
        .collect();
    if preview["overflow"].as_bool().unwrap_or(false) {
        items.push("…".into());
    }
    let inner = items.join(", ");
    if array {
        format!("[{inner}]")
    } else {
        let name = preview["description"].as_str().unwrap_or("Object");
        if name == "Object" {
            format!("{{{inner}}}")
        } else {
            format!("{name} {{{inner}}}")
        }
    }
}

/// `Runtime.exceptionThrown`: the message with the top of its stack, and
/// where it was thrown.
pub(crate) fn exception(params: &Value) -> (String, String) {
    let details = &params["exceptionDetails"];
    let said = details["text"].as_str().unwrap_or("Uncaught");
    let thrown = &details["exception"];
    let message = if thrown.is_null() {
        said.to_string()
    } else {
        let value = remote(thrown);
        // An error's description is its message and its stack; keep the
        // first few places of the stack.
        let mut lines = value.lines();
        let first = lines.next().unwrap_or_default();
        let stack: Vec<&str> = lines.filter(|line| line.trim_start().starts_with("at ")).take(5).collect();
        let mut text = format!("{said} {first}");
        for line in stack {
            text.push('\n');
            text.push_str("    ");
            text.push_str(line.trim());
        }
        text
    };
    let mut source = place(&details["url"], &details["lineNumber"], &details["columnNumber"]);
    if source.is_empty() {
        source = top_of(&details["stackTrace"]);
    }
    (message, source)
}

/// `Log.entryAdded`: what the browser says about the page. `None` for the
/// browser's "Failed to load resource" lines: the failed request itself is
/// an entry of its own (kind `Request`), with its method and its reason.
pub(crate) fn browser_said(params: &Value) -> Option<(String, String)> {
    let entry = &params["entry"];
    let text = entry["text"].as_str().unwrap_or_default();
    if entry["source"] == "network" && text.starts_with("Failed to load resource") {
        return None;
    }
    let source = place(&entry["url"], &entry["lineNumber"], &Value::Null);
    let level = entry["level"].as_str().unwrap_or("info");
    let text =
        if matches!(level, "warning" | "error") { format!("({level}) {text}") } else { text.to_string() };
    Some((text, source))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_flood_is_more_than_the_limit_within_one_second() {
        let start = Duration::from_secs(1_700_000_000);
        let mut rate = Rate::default();
        // The limit itself within a second is no flood.
        for n in 0..CONSOLE_FLOOD {
            let at = start + Duration::from_micros(u64::from(n) * 900);
            assert!(!rate.one_more(at), "line {n}");
        }
        // One more within that second is.
        assert!(rate.one_more(start + Duration::from_millis(950)));
        // A second later the count starts over.
        let mut rate = Rate::default();
        for n in 0..CONSOLE_FLOOD {
            assert!(!rate.one_more(start + Duration::from_micros(u64::from(n))));
        }
        assert!(!rate.one_more(start + Duration::from_millis(1000)));
        // Steady chatter, a hundred lines a second for a minute, is never one.
        let mut rate = Rate::default();
        for n in 0..6_000u64 {
            assert!(!rate.one_more(start + Duration::from_millis(n * 10)));
        }
        // A line stamped a little before the first of its second (the
        // browser's stamps of lines from several places) counts in it.
        let mut rate = Rate::default();
        assert!(!rate.one_more(start + Duration::from_millis(5)));
        for _ in 1..CONSOLE_FLOOD {
            assert!(!rate.one_more(start));
        }
        assert!(rate.one_more(start));
        assert!(flood_sentence().starts_with("This page wrote more than 1000 lines"));
    }

    #[test]
    fn a_line_is_timed_by_its_stamp_and_by_now_without_one() {
        assert_eq!(said_at(&json!(1_700_000_000_250.0)), Duration::from_millis(1_700_000_000_250));
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        for missing in [json!(null), json!(0), json!("x")] {
            let at = said_at(&missing);
            assert!(at >= now && at < now + Duration::from_secs(60), "{missing}: {at:?}");
        }
    }

    fn now() -> SystemTime {
        SystemTime::now()
    }

    #[test]
    fn the_ring_keeps_the_last_entries_with_numbers_that_only_grow() {
        let mut console = Console::default();
        for n in 0..(CONSOLE_KEPT + 250) {
            console.push(ConsoleKind::Log, &format!("line {n}"), "", now());
        }
        assert_eq!(console.len(), CONSOLE_KEPT);
        let all = console.read(None, &[]);
        assert_eq!(all.first().unwrap().text, "line 250");
        assert_eq!(all.last().unwrap().number, (CONSOLE_KEPT + 250) as u64);
        assert!(all.windows(2).all(|pair| pair[0].number < pair[1].number));
        // Reading since a number gives what came after it.
        let since = all[all.len() - 3].number;
        assert_eq!(console.read(Some(since), &[]).len(), 2);
        // Cleared: empty, and numbers go on.
        console.clear();
        assert!(console.read(None, &[]).is_empty());
        console.push(ConsoleKind::Log, "after", "", now());
        assert_eq!(console.read(None, &[])[0].number, (CONSOLE_KEPT + 251) as u64);
    }

    #[test]
    fn a_line_said_again_and_again_is_one_entry_with_a_count() {
        let mut console = Console::default();
        console.push(ConsoleKind::Log, "same", "a.js:1:1", now());
        console.push(ConsoleKind::Log, "same", "a.js:1:1", now());
        console.push(ConsoleKind::Log, "same", "a.js:1:1", now());
        console.push(ConsoleKind::Error, "same", "a.js:1:1", now());
        console.push(ConsoleKind::Log, "same", "a.js:1:1", now());
        let entries = console.read(None, &[]);
        assert_eq!(entries.iter().map(|entry| entry.count).collect::<Vec<_>>(), [3, 1, 1]);
        // The repeated one took the newest number when it came again.
        assert_eq!(entries[0].number, 3);
        assert_eq!(console.read(Some(2), &[]).len(), 3);
        assert_eq!(entries[0].to_string(), "#3 log (3 times) at a.js:1:1: same");
        // Two new pages in a row are two lines.
        console.push(ConsoleKind::Page, "A new page: x", "", now());
        console.push(ConsoleKind::Page, "A new page: x", "", now());
        assert_eq!(console.read(None, &[ConsoleKind::Page]).len(), 2);
        assert_eq!(console.read(None, &[ConsoleKind::Error]).len(), 1);
    }

    #[test]
    fn an_entry_is_cut_at_its_limit() {
        let mut console = Console::default();
        console.push(ConsoleKind::Log, &"é".repeat(CONSOLE_ENTRY_CHARS + 10), "", now());
        let text = &console.read(None, &[])[0].text;
        assert_eq!(text.chars().count(), CONSOLE_ENTRY_CHARS + 1);
        assert!(text.ends_with('…'));
        assert_eq!(cut("short", 10), "short");
    }

    #[test]
    fn console_calls_are_written_as_a_console_writes_them() {
        let call = json!({
            "type": "log",
            "args": [
                { "type": "string", "value": "a" },
                { "type": "number", "value": 1, "description": "1" },
                { "type": "object", "className": "Object", "description": "Object",
                  "preview": { "type": "object", "description": "Object", "overflow": false,
                               "properties": [{ "name": "x", "type": "number", "value": "2" },
                                              { "name": "s", "type": "string", "value": "t" }] } },
                { "type": "object", "subtype": "array", "description": "Array(2)",
                  "preview": { "type": "object", "subtype": "array", "description": "Array(2)", "overflow": true,
                               "properties": [{ "name": "0", "type": "number", "value": "1" }] } },
                { "type": "object", "subtype": "null", "value": null },
                { "type": "undefined" },
                { "type": "number", "unserializableValue": "NaN", "description": "NaN" }
            ],
            "stackTrace": { "callFrames": [{ "url": "http://127.0.0.1:1/app.js", "lineNumber": 9, "columnNumber": 4 }] }
        });
        let (kind, text, source) = console_call(&call).unwrap();
        assert_eq!(kind, ConsoleKind::Log);
        assert_eq!(text, "a 1 {x: 2, s: \"t\"} [1, …] null undefined NaN");
        assert_eq!(source, "http://127.0.0.1:1/app.js:10:5");
        let formatted = console_call(&json!({
            "type": "warning",
            "args": [{ "type": "string", "value": "%s has %d items%c, 100%% sure %s" },
                     { "type": "string", "value": "cart" }, { "type": "number", "value": 3.7 },
                     { "type": "string", "value": "color: red" }]
        }))
        .unwrap();
        assert_eq!(formatted.0, ConsoleKind::Warning);
        assert_eq!(formatted.1, "cart has 3 items, 100% sure %s");
        assert_eq!(console_call(&json!({ "type": "assert", "args": [] })).unwrap().1, "Assertion failed");
        assert!(console_call(&json!({ "type": "endGroup", "args": [] })).is_none());
        assert_eq!(console_call(&json!({ "type": "debug", "args": [] })).unwrap().0, ConsoleKind::Debug);
    }

    #[test]
    fn an_exception_has_its_message_place_and_the_top_of_its_stack() {
        let thrown = json!({
            "exceptionDetails": {
                "text": "Uncaught", "url": "http://127.0.0.1:1/app.js", "lineNumber": 0, "columnNumber": 160,
                "exception": { "type": "object", "subtype": "error", "className": "Error",
                               "description": "Error: boom\n    at f (http://127.0.0.1:1/app.js:1:161)\n    at g (http://127.0.0.1:1/app.js:2:1)" }
            }
        });
        let (text, source) = exception(&thrown);
        assert_eq!(text, "Uncaught Error: boom\n    at f (http://127.0.0.1:1/app.js:1:161)\n    at g (http://127.0.0.1:1/app.js:2:1)");
        assert_eq!(source, "http://127.0.0.1:1/app.js:1:161");
        let rejected = json!({
            "exceptionDetails": { "text": "Uncaught (in promise)", "lineNumber": 3, "columnNumber": 0,
                                  "exception": { "type": "string", "value": "nope" },
                                  "stackTrace": { "callFrames": [{ "url": "http://x/y.js", "lineNumber": 3, "columnNumber": 0 }] } }
        });
        assert_eq!(
            exception(&rejected),
            ("Uncaught (in promise) nope".to_string(), "http://x/y.js:4:1".to_string())
        );
    }

    #[test]
    fn the_browsers_own_lines_leave_out_failed_loads() {
        assert!(browser_said(&json!({ "entry": { "source": "network", "level": "error",
            "text": "Failed to load resource: net::ERR_CONNECTION_REFUSED" } }))
        .is_none());
        let (text, source) = browser_said(&json!({ "entry": { "source": "security", "level": "error",
            "text": "Mixed content was blocked", "url": "http://x/", "lineNumber": 2 } }))
        .unwrap();
        assert_eq!((text.as_str(), source.as_str()), ("(error) Mixed content was blocked", "http://x/:3"));
        assert_eq!(ConsoleKind::from_name("Exception"), Some(ConsoleKind::Exception));
        assert_eq!(ConsoleKind::from_name("nothing"), None);
    }
}
