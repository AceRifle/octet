//! What is known about the page in a tab, kept up to date on the
//! connection's reading thread from the tab's own events: its references
//! (for the snapshot), whether a dialog is open, whether it is loading, the
//! requests under way, its console, and when a picture was last taken of it.
//!
//! Nothing here waits and nothing grows without bound: every table has a
//! cap, and the page's tables start over with each new document.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant, SystemTime};

use serde_json::Value;

use crate::console::{self, Console, ConsoleKind};

/// A dialog a page opened (`alert`, `confirm`, `prompt`). The page waits,
/// and answers nothing, until it is answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dialog {
    pub kind: DialogKind,
    pub message: String,
    /// The text a prompt suggests (empty for the others).
    pub default_text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogKind {
    Alert,
    Confirm,
    Prompt,
}

impl DialogKind {
    pub fn name(self) -> &'static str {
        match self {
            DialogKind::Alert => "alert",
            DialogKind::Confirm => "confirm",
            DialogKind::Prompt => "prompt",
        }
    }
}

impl Dialog {
    /// What the dialog is, in a sentence: `The page shows a confirm dialog:
    /// "Delete it?".`
    pub fn sentence(&self) -> String {
        let mut text =
            format!("The page shows {} dialog: \"{}\".", article(self.kind), one_line(&self.message, 300));
        if self.kind == DialogKind::Prompt && !self.default_text.is_empty() {
            text.push_str(&format!(" It suggests the answer \"{}\".", one_line(&self.default_text, 200)));
        }
        text
    }

    /// Why nothing else can be done on the page now, and how to go on.
    pub fn blocks(&self) -> String {
        let how = match self.kind {
            DialogKind::Alert => "answer it with the dialog action (accept)",
            DialogKind::Confirm => "answer it with the dialog action (accept for OK, or dismiss for Cancel)",
            DialogKind::Prompt => {
                "answer it with the dialog action (accept with the text to give, or dismiss for Cancel)"
            }
        };
        format!(
            "{} The page waits until it is answered, and nothing else can be done on it first: {how}.",
            self.sentence()
        )
    }
}

fn article(kind: DialogKind) -> String {
    match kind {
        DialogKind::Alert => "an alert".into(),
        other => format!("a {}", other.name()),
    }
}

/// A text on one line, cut at `most` characters.
pub(crate) fn one_line(text: &str, most: usize) -> String {
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    console::cut(&joined, most)
}

/// One reference of a snapshot: the browser's node it stands for.
#[derive(Debug, Clone)]
pub(crate) struct Reference {
    pub backend: i64,
    /// The frame whose document holds the node.
    pub frame: String,
    /// What it is, as the snapshot said (`button "Send"`), for sentences.
    pub label: String,
}

/// A request under way.
#[derive(Debug, Clone)]
struct Request {
    method: String,
    url: String,
    started: Instant,
    /// Requests that stay open by design (event streams) do not keep a page
    /// from settling.
    lasting: bool,
}

/// At most this many references are kept per document; the oldest number
/// goes first beyond it (a page that changes all the time).
const REFERENCES_KEPT: usize = 20_000;
/// At most this many requests are followed at once per tab.
const REQUESTS_KEPT: usize = 2_000;

/// Everything known about the page of one tab.
#[derive(Debug)]
pub(crate) struct PageState {
    target: String,
    /// Node → reference number, and back.
    pub by_node: HashMap<i64, u64>,
    pub by_number: HashMap<u64, Reference>,
    /// Nodes that were a password field at any time in this document.
    pub passwords: HashSet<i64>,
    pub dialog: Option<Dialog>,
    pub loading: bool,
    pub console: Console,
    requests: HashMap<String, Request>,
    /// When a request last began or ended.
    pub network_changed: Instant,
    /// Network ids the gate stopped (their failure is said once, by the gate).
    stopped: HashSet<String>,
    /// Pictures being taken now, and when the last one ended.
    capturing: u32,
    captured: Option<Instant>,
    /// The first screencast frame after a picture ended may still be that
    /// picture's compositor echo even past [`crate::stream::ECHO`] on a busy
    /// CPU (up to [`crate::stream::PICTURE_ECHO_MOST`]); cleared once seen.
    capture_echo_pending: Option<Instant>,
    /// When a whole-page picture last gave the page its own size back (see
    /// [`crate::stream::PICTURE_ECHO_MOST`]).
    relaid: Option<Instant>,
    /// Screencast frames as they arrived: their number, when, and whether a
    /// picture was being taken then or had ended less than
    /// [`crate::stream::ECHO`] before. A stream may read a frame much later
    /// than it came (its watcher was busy), so it is judged by this.
    frames: VecDeque<Arrival>,
    /// Console lines this second (see [`console::CONSOLE_FLOOD`]).
    console_rate: console::Rate,
    /// The page flooded its console: no longer listened to until the next
    /// document.
    console_deaf: bool,
    /// Listening to the page's console is to be stopped (`false`) or
    /// begun again (`true`): for the reading thread to tell the browser.
    console_switch: Option<bool>,
    /// The main frame's document now (its loader), and the address the
    /// main frame last began to go to.
    document: Option<String>,
    going_to: String,
}

/// When a screencast frame arrived (see `PageState::frames`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Arrival {
    pub number: i64,
    pub at: Instant,
    pub pictured: bool,
}

/// At most this many frames' arrivals are kept (a stream reads them soon,
/// and the browser sends no more until one is acknowledged; but nobody may
/// be reading).
const FRAMES_KEPT: usize = 64;

/// What the page's events made known, for the tab's listeners.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Told {
    DialogOpened(Dialog),
    DialogClosed,
}

impl PageState {
    pub(crate) fn new(target: &str) -> Self {
        PageState {
            target: target.to_string(),
            by_node: HashMap::new(),
            by_number: HashMap::new(),
            passwords: HashSet::new(),
            dialog: None,
            loading: false,
            console: Console::default(),
            requests: HashMap::new(),
            network_changed: Instant::now(),
            stopped: HashSet::new(),
            capturing: 0,
            captured: None,
            capture_echo_pending: None,
            relaid: None,
            frames: VecDeque::new(),
            console_rate: console::Rate::default(),
            console_deaf: false,
            console_switch: None,
            document: None,
            going_to: String::new(),
        }
    }

    /// The reference number of a node, a new one (from `next`) when it has none.
    pub(crate) fn reference(&mut self, backend: i64, frame: &str, label: &str, next: &mut u64) -> u64 {
        if let Some(number) = self.by_node.get(&backend) {
            if let Some(reference) = self.by_number.get_mut(number) {
                reference.label = label.to_string();
            }
            return *number;
        }
        if self.by_number.len() >= REFERENCES_KEPT {
            if let Some(oldest) = self.by_number.keys().min().copied() {
                if let Some(gone) = self.by_number.remove(&oldest) {
                    self.by_node.remove(&gone.backend);
                }
            }
        }
        *next += 1;
        let number = *next;
        self.by_node.insert(backend, number);
        self.by_number
            .insert(number, Reference { backend, frame: frame.to_string(), label: label.to_string() });
        number
    }

    /// A new document in the tab: its references, passwords and dialog are
    /// the old document's and go.
    fn new_document(&mut self, url: &str) {
        self.by_node.clear();
        self.by_number.clear();
        self.passwords.clear();
        self.dialog = None;
        self.requests.clear();
        self.stopped.clear();
        self.network_changed = Instant::now();
        if self.console_deaf {
            self.console_deaf = false;
            self.console_rate = console::Rate::default();
            self.console_switch = Some(true);
        }
        self.console.push(
            ConsoleKind::Page,
            &format!("A new page: {}", one_line(url, 500)),
            "",
            SystemTime::now(),
        );
    }

    /// Requests under way that keep the page from settling.
    pub(crate) fn requests_under_way(&self) -> usize {
        self.requests.values().filter(|request| !request.lasting).count()
    }

    /// Requests under way that began at `at` or later (and keep the page
    /// from settling).
    pub(crate) fn requests_since(&self, at: Instant) -> usize {
        self.requests.values().filter(|request| !request.lasting && request.started >= at).count()
    }

    /// Whether no request has begun or ended for `quiet`, and none is under way.
    pub(crate) fn network_quiet(&self, quiet: Duration) -> bool {
        self.requests_under_way() == 0 && self.network_changed.elapsed() >= quiet
    }

    pub(crate) fn capture_began(&mut self) {
        self.capturing += 1;
    }

    /// Begin a picture unless one is being taken (also one given up whose
    /// answer has not come): whether it began.
    pub(crate) fn capture_alone(&mut self) -> bool {
        if self.capturing > 0 {
            return false;
        }
        self.capture_began();
        true
    }

    pub(crate) fn capture_ended(&mut self) {
        let now = Instant::now();
        self.capturing = self.capturing.saturating_sub(1);
        self.captured = Some(now);
        self.capture_echo_pending = Some(now);
    }

    /// Whether this is the first screencast frame after a picture ended,
    /// arriving within [`crate::stream::PICTURE_ECHO_MOST`]. On a busy CPU,
    /// even a viewport screenshot's compositor echo can arrive past
    /// [`crate::stream::ECHO`]; consuming it on the first post-capture frame
    /// lets normal streaming resume immediately afterwards.
    fn consume_capture_echo(&mut self) -> bool {
        let Some(ended) = self.capture_echo_pending.take() else { return false };
        ended.elapsed() < crate::stream::PICTURE_ECHO_MOST
    }

    /// A whole-page picture gave the page its own size back: for
    /// [`crate::stream::PICTURE_ECHO_MOST`] from now, what the browser draws
    /// may be the picture's echo (see there).
    pub(crate) fn own_size_back(&mut self) {
        self.relaid = Some(Instant::now());
    }

    /// Whether a screencast frame comes within
    /// [`crate::stream::PICTURE_ECHO_MOST`] of a whole-page picture giving
    /// the page its own size back. Not ended by the first frame drawn at
    /// that size: the browser may draw the page again after it (seen on
    /// GitHub's Linux computer: at its own size 1.41 s and again 1.78 s
    /// after the picture, the second taken for a change).
    fn relaid_echo(&mut self) -> bool {
        let Some(given_back) = self.relaid else { return false };
        let echo = given_back.elapsed() < crate::stream::PICTURE_ECHO_MOST;
        if !echo {
            self.relaid = None;
        }
        echo
    }

    /// Whether a picture is being taken, or one ended less than `within` ago.
    pub(crate) fn captured_within(&self, within: Duration) -> bool {
        self.capturing > 0 || self.captured.is_some_and(|at| at.elapsed() < within)
    }

    /// When the screencast frame `number` arrived (forgotten once asked
    /// about).
    pub(crate) fn arrival(&mut self, number: i64) -> Option<Arrival> {
        let place = self.frames.iter().position(|arrival| arrival.number == number)?;
        self.frames.remove(place)
    }

    /// The main frame has the document of `loader` (when known) at `url`: a
    /// new one unless it is the one already there.
    fn document_began(&mut self, loader: Option<&str>, url: &str) -> Option<Told> {
        if loader.is_some() && loader == self.document.as_deref() {
            return None;
        }
        self.document = loader.map(str::to_string);
        let had_dialog = self.dialog.is_some();
        self.new_document(url);
        had_dialog.then_some(Told::DialogClosed)
    }

    /// Whether the browser is to stop (`Some(false)`) or begin again
    /// (`Some(true)`) sending the page's console (asked once).
    pub(crate) fn console_switch(&mut self) -> Option<bool> {
        self.console_switch.take()
    }

    /// One console line comes, said at `at` (since 1970, by the page's own
    /// stamp): whether it is to be kept. The one that makes a flood stops
    /// the listening (and an entry says so); lines that come after it,
    /// already on their way, are not kept.
    fn console_line(&mut self, at: Duration) -> bool {
        if self.console_deaf {
            return false;
        }
        if self.console_rate.one_more(at) {
            self.console_deaf = true;
            self.console_switch = Some(false);
            self.console.push(ConsoleKind::Octet, &console::flood_sentence(), "", SystemTime::now());
            return false;
        }
        true
    }

    /// The gate stopped a top-level request of the tab.
    pub(crate) fn gate_stopped(&mut self, network_id: Option<&str>, why: &str) {
        if let Some(id) = network_id {
            if self.stopped.len() >= REQUESTS_KEPT {
                self.stopped.clear();
            }
            self.stopped.insert(id.to_string());
        }
        self.console.push(ConsoleKind::Octet, why, "", SystemTime::now());
    }

    fn is_main(&self, frame: &Value) -> bool {
        frame.as_str() == Some(self.target.as_str())
    }

    /// One event of the tab's session. Never waits.
    pub(crate) fn take(&mut self, method: &str, params: &Value) -> Option<Told> {
        match method {
            "Page.screencastFrame" => {
                if self.frames.len() >= FRAMES_KEPT {
                    self.frames.pop_front();
                }
                let late_echo = self.relaid_echo();
                let late_capture_echo = self.consume_capture_echo();
                self.frames.push_back(Arrival {
                    number: params["sessionId"].as_i64().unwrap_or_default(),
                    at: Instant::now(),
                    pictured: self.captured_within(crate::stream::ECHO) || late_echo || late_capture_echo,
                });
            }
            "Runtime.consoleAPICalled" | "Runtime.exceptionThrown" | "Log.entryAdded"
                if !self.console_line(console::said_at(if method == "Log.entryAdded" {
                    &params["entry"]["timestamp"]
                } else {
                    &params["timestamp"]
                })) => {}
            "Runtime.consoleAPICalled" => {
                if let Some((kind, text, source)) = console::console_call(params) {
                    self.console.push(kind, &text, &source, console::time_of(&params["timestamp"]));
                }
            }
            "Runtime.exceptionThrown" => {
                let (text, source) = console::exception(params);
                self.console.push(
                    ConsoleKind::Exception,
                    &text,
                    &source,
                    console::time_of(&params["timestamp"]),
                );
            }
            "Log.entryAdded" => {
                if let Some((text, source)) = console::browser_said(params) {
                    self.console.push(
                        ConsoleKind::Browser,
                        &text,
                        &source,
                        console::time_of(&params["entry"]["timestamp"]),
                    );
                }
            }
            "Network.requestWillBeSent" => {
                let id = params["requestId"].as_str().unwrap_or_default().to_string();
                let request = &params["request"];
                let kind = params["type"].as_str().unwrap_or_default();
                if self.requests.len() >= REQUESTS_KEPT && !self.requests.contains_key(&id) {
                    // A page that starts requests without end: forget the
                    // oldest rather than grow.
                    if let Some(oldest) = self
                        .requests
                        .iter()
                        .min_by_key(|(_, request)| request.started)
                        .map(|(id, _)| id.clone())
                    {
                        self.requests.remove(&oldest);
                    }
                }
                self.requests.insert(
                    id,
                    Request {
                        method: request["method"].as_str().unwrap_or("GET").to_string(),
                        url: request["url"].as_str().unwrap_or_default().to_string(),
                        started: Instant::now(),
                        lasting: matches!(kind, "EventSource" | "WebSocket"),
                    },
                );
                self.network_changed = Instant::now();
            }
            "Network.responseReceived" => {
                let response = &params["response"];
                let status = response["status"].as_u64().unwrap_or(0);
                if status >= 400 {
                    let id = params["requestId"].as_str().unwrap_or_default();
                    let url = response["url"].as_str().unwrap_or_default();
                    let method =
                        self.requests.get(id).map(|request| request.method.as_str()).unwrap_or("GET");
                    let reason = reason(status, response["statusText"].as_str().unwrap_or_default());
                    let text = format!("{method} {} was answered {status}{reason}.", one_line(url, 600));
                    self.console.push(ConsoleKind::Request, &text, url, SystemTime::now());
                }
            }
            "Network.loadingFinished" => {
                self.requests.remove(params["requestId"].as_str().unwrap_or_default());
                self.network_changed = Instant::now();
            }
            "Network.loadingFailed" => {
                let id = params["requestId"].as_str().unwrap_or_default();
                let request = self.requests.remove(id);
                self.network_changed = Instant::now();
                let error = params["errorText"].as_str().unwrap_or_default();
                let canceled = params["canceled"].as_bool().unwrap_or(false) || error == "net::ERR_ABORTED";
                if self.stopped.remove(id) || canceled {
                    // Said by the gate already, or given up by the page
                    // itself (it went elsewhere).
                    return None;
                }
                let (method, url) = request.map(|request| (request.method, request.url)).unwrap_or_default();
                let mut text = format!(
                    "{} {} failed: {error}",
                    if method.is_empty() { "GET" } else { &method },
                    one_line(&url, 600)
                );
                if let Some(blocked) = params["blockedReason"].as_str() {
                    text.push_str(&format!(" (blocked: {blocked})"));
                }
                if let Some(cors) = params["corsErrorStatus"]["corsError"].as_str() {
                    text.push_str(&format!(" (CORS: {cors})"));
                }
                text.push('.');
                self.console.push(ConsoleKind::Request, &text, &url, SystemTime::now());
            }
            "Page.javascriptDialogOpening" => {
                let kind = match params["type"].as_str() {
                    Some("alert") => DialogKind::Alert,
                    Some("confirm") => DialogKind::Confirm,
                    Some("prompt") => DialogKind::Prompt,
                    // "Leave this page?" is answered yes by the browser's
                    // hook at once; it is never shown as open.
                    _ => return None,
                };
                let dialog = Dialog {
                    kind,
                    message: params["message"].as_str().unwrap_or_default().to_string(),
                    default_text: params["defaultPrompt"].as_str().unwrap_or_default().to_string(),
                };
                self.dialog = Some(dialog.clone());
                return Some(Told::DialogOpened(dialog));
            }
            "Page.javascriptDialogClosed" => {
                if self.dialog.take().is_some() {
                    return Some(Told::DialogClosed);
                }
            }
            "Page.frameStartedLoading" if self.is_main(&params["frameId"]) => self.loading = true,
            "Page.frameStoppedLoading" if self.is_main(&params["frameId"]) => self.loading = false,
            // A new document of the main frame. Usually said by
            // `frameNavigated`; but seen: the first page of a tab in a newly
            // started browser came with no `frameNavigated` at all, only its
            // `commit` (its address from where it began to go). Whichever
            // comes first counts, once for the document's loader.
            "Page.frameStartedNavigating" if self.is_main(&params["frameId"]) => {
                self.going_to = params["url"].as_str().unwrap_or_default().to_string();
            }
            "Page.lifecycleEvent" if params["name"] == "commit" && self.is_main(&params["frameId"]) => {
                let url = std::mem::take(&mut self.going_to);
                return self.document_began(params["loaderId"].as_str(), &url);
            }
            "Page.frameNavigated" => {
                let frame = &params["frame"];
                if frame.get("parentId").is_none() && self.is_main(&frame["id"]) {
                    self.going_to.clear();
                    return self.document_began(
                        frame["loaderId"].as_str(),
                        frame["url"].as_str().unwrap_or_default(),
                    );
                }
            }
            _ => {}
        }
        None
    }
}

/// ` (Not Found)`: the status's standard reason, or the server's own text
/// for a status without one (servers often send a wrong one, or none).
fn reason(status: u64, given: &str) -> String {
    let standard = match status {
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        422 => "Unprocessable Content",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "",
    };
    let text = if standard.is_empty() { given.trim() } else { standard };
    if text.is_empty() {
        String::new()
    } else {
        format!(" ({text})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_dialog_is_said_with_how_to_answer_it() {
        let dialog =
            Dialog { kind: DialogKind::Prompt, message: "Your\nname?".into(), default_text: "bob".into() };
        assert_eq!(
            dialog.sentence(),
            "The page shows a prompt dialog: \"Your name?\". It suggests the answer \"bob\"."
        );
        assert!(dialog.blocks().contains("accept with the text to give"));
        let alert = Dialog { kind: DialogKind::Alert, message: "hi".into(), default_text: String::new() };
        assert!(alert.sentence().starts_with("The page shows an alert dialog"));
    }

    #[test]
    fn references_stay_with_their_node_and_a_new_document_starts_over() {
        let mut page = PageState::new("T");
        let mut next = 0;
        let a = page.reference(10, "T", "button \"A\"", &mut next);
        let b = page.reference(11, "T", "link \"B\"", &mut next);
        assert_eq!(page.reference(10, "T", "button \"A2\"", &mut next), a);
        assert_ne!(a, b);
        assert_eq!(page.by_number[&a].label, "button \"A2\"");
        page.passwords.insert(12);
        page.take("Page.frameNavigated", &json!({ "frame": { "id": "T", "url": "http://x/" } }));
        assert!(page.by_number.is_empty() && page.passwords.is_empty());
        // Numbers are never given twice.
        assert!(page.reference(10, "T", "x", &mut next) > b);
        // A frame inside the page is not a new document.
        let kept = page.by_number.len();
        page.take(
            "Page.frameNavigated",
            &json!({ "frame": { "id": "F", "parentId": "T", "url": "http://x/f" } }),
        );
        assert_eq!(page.by_number.len(), kept);
    }

    #[test]
    fn requests_under_way_and_failures_are_followed() {
        let mut page = PageState::new("T");
        page.take("Network.requestWillBeSent", &json!({ "requestId": "1", "type": "Fetch", "request": { "method": "POST", "url": "http://x/a" } }));
        page.take("Network.requestWillBeSent", &json!({ "requestId": "2", "type": "EventSource", "request": { "method": "GET", "url": "http://x/s" } }));
        page.take("Network.requestWillBeSent", &json!({ "requestId": "3", "type": "Image", "request": { "method": "GET", "url": "http://x/i" } }));
        assert_eq!(page.requests_under_way(), 2);
        page.take("Network.responseReceived", &json!({ "requestId": "3", "response": { "status": 404, "statusText": "", "url": "http://x/i" } }));
        page.take("Network.loadingFinished", &json!({ "requestId": "3" }));
        page.take(
            "Network.loadingFailed",
            &json!({ "requestId": "1", "errorText": "net::ERR_CONNECTION_REFUSED" }),
        );
        assert_eq!(page.requests_under_way(), 0);
        let said: Vec<String> =
            page.console.read(None, &[ConsoleKind::Request]).into_iter().map(|entry| entry.text).collect();
        assert_eq!(
            said,
            [
                "GET http://x/i was answered 404 (Not Found).",
                "POST http://x/a failed: net::ERR_CONNECTION_REFUSED."
            ]
        );
        // One the gate stopped is said by the gate only; one the page gave up is not said.
        page.take(
            "Network.requestWillBeSent",
            &json!({ "requestId": "4", "type": "Document", "request": { "url": "http://far/" } }),
        );
        page.gate_stopped(Some("4"), "Octet stopped the tab going to far.");
        page.take("Network.loadingFailed", &json!({ "requestId": "4", "errorText": "net::ERR_ABORTED" }));
        page.take(
            "Network.loadingFailed",
            &json!({ "requestId": "5", "errorText": "net::ERR_ABORTED", "canceled": true }),
        );
        assert_eq!(page.console.read(None, &[]).len(), 3);
    }

    #[test]
    fn dialogs_open_and_close_but_leave_this_page_is_never_open() {
        let mut page = PageState::new("T");
        assert_eq!(
            page.take("Page.javascriptDialogOpening", &json!({ "type": "beforeunload", "message": "" })),
            None
        );
        assert!(page.dialog.is_none());
        let told =
            page.take("Page.javascriptDialogOpening", &json!({ "type": "confirm", "message": "sure?" }));
        assert!(matches!(told, Some(Told::DialogOpened(Dialog { kind: DialogKind::Confirm, .. }))));
        assert_eq!(
            page.take("Page.javascriptDialogClosed", &json!({ "result": true })),
            Some(Told::DialogClosed)
        );
        assert!(page.dialog.is_none());
        page.take("Page.javascriptDialogOpening", &json!({ "type": "alert", "message": "x" }));
        assert_eq!(
            page.take("Page.frameNavigated", &json!({ "frame": { "id": "T", "url": "http://y/" } })),
            Some(Told::DialogClosed)
        );
    }

    #[test]
    fn a_picture_being_taken_counts_until_a_moment_after() {
        let mut page = PageState::new("T");
        assert!(!page.captured_within(Duration::from_millis(250)));
        page.capture_began();
        assert!(page.captured_within(Duration::ZERO));
        page.capture_ended();
        assert!(page.captured_within(Duration::from_secs(5)));
        assert!(!page.captured_within(Duration::ZERO));
    }

    #[test]
    fn a_new_document_counts_once_whichever_event_says_it() {
        let mut page = PageState::new("T");
        let pages = |page: &PageState| page.console.read(None, &[ConsoleKind::Page]);
        let mut next = 0;
        page.reference(5, "T", "button", &mut next);
        // Only its commit (seen: no `frameNavigated` at all).
        page.take(
            "Page.frameStartedNavigating",
            &json!({ "frameId": "T", "url": "http://x/a", "loaderId": "L1" }),
        );
        page.take("Page.lifecycleEvent", &json!({ "frameId": "T", "loaderId": "L1", "name": "commit" }));
        assert_eq!(pages(&page).len(), 1);
        assert_eq!(pages(&page)[0].text, "A new page: http://x/a");
        assert!(page.by_node.is_empty(), "the old document's references stay");
        // `frameNavigated` for the same document after it: nothing more.
        page.take(
            "Page.frameNavigated",
            &json!({ "frame": { "id": "T", "loaderId": "L1", "url": "http://x/a" } }),
        );
        page.take("Page.lifecycleEvent", &json!({ "frameId": "T", "loaderId": "L1", "name": "load" }));
        assert_eq!(pages(&page).len(), 1);
        // The next document, `frameNavigated` first, then its commit.
        page.take(
            "Page.frameNavigated",
            &json!({ "frame": { "id": "T", "loaderId": "L2", "url": "http://x/b" } }),
        );
        page.take("Page.lifecycleEvent", &json!({ "frameId": "T", "loaderId": "L2", "name": "commit" }));
        assert_eq!(pages(&page).len(), 2);
        assert_eq!(pages(&page)[1].text, "A new page: http://x/b");
        // A frame's commit is not the tab's.
        page.take("Page.lifecycleEvent", &json!({ "frameId": "F", "loaderId": "L3", "name": "commit" }));
        assert_eq!(pages(&page).len(), 2);
    }

    #[test]
    fn a_flooded_console_is_not_listened_to_until_the_next_page() {
        let mut page = PageState::new("T");
        let line = |n: u32| json!({ "type": "log", "args": [{ "type": "string", "value": format!("line {n}") }], "timestamp": 0 });
        for n in 0..crate::CONSOLE_FLOOD + 50 {
            page.take("Runtime.consoleAPICalled", &line(n));
        }
        assert_eq!(page.console_switch(), Some(false));
        assert_eq!(page.console_switch(), None);
        let all = page.console.read(None, &[]);
        let said: Vec<_> = all.iter().filter(|entry| entry.kind == ConsoleKind::Octet).collect();
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(said[0].text, console::flood_sentence());
        // Nothing after it was kept: what was on its way is read, not kept.
        assert_eq!(all.last().unwrap().kind, ConsoleKind::Octet);
        page.take("Runtime.exceptionThrown", &json!({ "exceptionDetails": { "text": "Uncaught x" } }));
        assert_eq!(page.console.read(None, &[]).last().unwrap().kind, ConsoleKind::Octet);
        // A new page in a frame is not the tab's next page.
        page.take(
            "Page.frameNavigated",
            &json!({ "frame": { "id": "F", "parentId": "T", "url": "http://x/f" } }),
        );
        assert_eq!(page.console_switch(), None);
        // The tab's next page is listened to again.
        page.take("Page.frameNavigated", &json!({ "frame": { "id": "T", "url": "http://x/" } }));
        assert_eq!(page.console_switch(), Some(true));
        page.take("Runtime.consoleAPICalled", &line(7));
        assert_eq!(page.console.read(None, &[]).last().unwrap().text, "line 7");
        // A new page of a tab that was never deaf asks nothing of the browser.
        page.take("Page.frameNavigated", &json!({ "frame": { "id": "T", "url": "http://y/" } }));
        assert_eq!(page.console_switch(), None);
    }

    #[test]
    fn a_flood_is_counted_by_when_the_page_said_the_lines() {
        // Said 2 ms apart (500 a second), read here all at once, as a busy
        // computer reads what waited in the pipe: no flood.
        let mut page = PageState::new("T");
        let line = |n: u32, at: f64| json!({ "type": "log", "args": [{ "type": "string", "value": format!("line {n}") }], "timestamp": at });
        let start = 1_700_000_000_000.0;
        for n in 0..3 * crate::CONSOLE_FLOOD {
            page.take("Runtime.consoleAPICalled", &line(n, start + 2.0 * f64::from(n)));
        }
        assert_eq!(page.console_switch(), None);
        // Said within a millisecond each, but read slowly (stamped as said):
        // a flood, at the line that makes one more than the limit, however
        // long reading them took. Errors and the browser's lines count too.
        let mut page = PageState::new("T");
        for n in 0..crate::CONSOLE_FLOOD - 1 {
            page.take("Runtime.consoleAPICalled", &line(n, start + 0.5 * f64::from(n)));
        }
        page.take(
            "Runtime.exceptionThrown",
            &json!({ "timestamp": start + 600.0, "exceptionDetails": { "text": "Uncaught x" } }),
        );
        assert_eq!(page.console_switch(), None);
        page.take("Log.entryAdded", &json!({ "entry": { "source": "other", "level": "info", "text": "said", "timestamp": start + 700.0 } }));
        assert_eq!(page.console_switch(), Some(false));
        let numbers = page.console.read(None, &[]);
        assert_eq!(
            numbers.last().unwrap().number,
            u64::from(crate::CONSOLE_FLOOD) + 1,
            "{:?}",
            numbers.last()
        );
    }

    #[test]
    fn a_whole_page_pictures_late_echo_lasts_its_time_however_the_page_is_drawn() {
        let mut page = PageState::new("T");
        let frame = |number: i64, height: u32| json!({ "sessionId": number, "data": "", "metadata": { "deviceWidth": 1280, "deviceHeight": height } });
        page.take("Page.screencastFrame", &frame(1, 800));
        assert!(!page.arrival(1).unwrap().pictured);
        // Given its own size back (800 high): long after `ECHO`, a frame
        // still drawn at the picture's height, the drawing at its own, and
        // another drawing at its own well after that, all came in the
        // picture's time (the stream judges them by what they show).
        page.own_size_back();
        std::thread::sleep(crate::stream::ECHO + Duration::from_millis(50));
        page.take("Page.screencastFrame", &frame(2, 3000));
        page.take("Page.screencastFrame", &frame(3, 800));
        std::thread::sleep(crate::stream::ECHO + Duration::from_millis(150));
        page.take("Page.screencastFrame", &frame(4, 800));
        for number in 2..=4 {
            assert!(page.arrival(number).unwrap().pictured, "{number}");
        }
        // After `PICTURE_ECHO_MOST`, a frame is the page's own again.
        page.relaid = page.relaid.map(|at| at - crate::stream::PICTURE_ECHO_MOST);
        page.take("Page.screencastFrame", &frame(5, 800));
        assert!(!page.arrival(5).unwrap().pictured);
        assert_eq!(page.relaid, None);
    }

    #[test]
    fn a_frame_that_came_during_a_picture_stays_its_echo() {
        let mut page = PageState::new("T");
        let frame = |number: i64| json!({ "sessionId": number, "data": "" });
        page.take("Page.screencastFrame", &frame(1));
        page.capture_began();
        page.take("Page.screencastFrame", &frame(2));
        page.capture_ended();
        page.take("Page.screencastFrame", &frame(3));
        // However late they are asked about.
        std::thread::sleep(Duration::from_millis(300));
        let first = page.arrival(1).unwrap();
        assert!(!first.pictured);
        assert!(first.at.elapsed() >= Duration::from_millis(300));
        assert!(page.arrival(2).unwrap().pictured);
        assert!(page.arrival(3).unwrap().pictured);
        // Once.
        assert_eq!(page.arrival(2), None);
        // Only the newest are kept.
        for number in 10..10 + FRAMES_KEPT as i64 + 5 {
            page.take("Page.screencastFrame", &frame(number));
        }
        assert_eq!(page.arrival(10), None);
        assert!(page.arrival(10 + FRAMES_KEPT as i64 + 4).is_some());
    }

    #[test]
    fn a_viewport_pictures_late_first_echo_counts_even_past_echo_then_clears() {
        let mut page = PageState::new("T");
        let frame = |number: i64| json!({ "sessionId": number, "data": "" });
        page.capture_began();
        page.capture_ended();
        // Past `ECHO` (250 ms), within `PICTURE_ECHO_MOST` (5 s): the first
        // post-capture frame still counts as the viewport picture's echo.
        std::thread::sleep(crate::stream::ECHO + Duration::from_millis(50));
        page.take("Page.screencastFrame", &frame(1));
        page.take("Page.screencastFrame", &frame(2));
        assert!(page.arrival(1).unwrap().pictured);
        assert!(!page.arrival(2).unwrap().pictured);

        // Past `PICTURE_ECHO_MOST`, even the first frame is no longer an echo.
        page.capture_began();
        page.capture_ended();
        page.captured = page.captured.map(|at| at - crate::stream::PICTURE_ECHO_MOST);
        page.capture_echo_pending = page.capture_echo_pending.map(|at| at - crate::stream::PICTURE_ECHO_MOST);
        page.take("Page.screencastFrame", &frame(3));
        assert!(!page.arrival(3).unwrap().pictured);
    }
}
