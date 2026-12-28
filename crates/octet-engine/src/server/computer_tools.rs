//! The AI's 7 Computer Use tools (`Request::ComputerTool`):
//! - `computer_windows`
//! - `computer_snapshot`
//! - `computer_act`
//! - `computer_screenshot`
//! - `computer_wait`
//! - `computer_launch`
//! - `computer_release`
//!
//! Every OS driver call runs off the engine loop (`Engine::off_loop`), every
//! approval card flows through `RunnerCommand::Ask` / `RunnerMessage::Answered`
//! with the [`QUESTION_PREFIX`] id prefix, every desktop text output is wrapped
//! with a unique per-call nonce via [`computer_rules::wrap`], and typed text is
//! never echoed into status lines, alerts, or logs.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use chrono::Utc;
use octet_computer::policy::{
    is_permanently_excluded, normalize_app_name, scale_coordinates, sentinel_warning,
};
use octet_computer::{Action, KillReason, LaunchRequest, MouseButton, SnapshotSource, WindowInfo};
use octet_core::event::ApprovalDecision;
use octet_core::paths::Paths;
use octet_core::proto::{ComputerHolder, ComputerMode, Response, RunnerCommand};
use serde_json::{json, Value};

use super::computer::{kill_reason_text, to_proto_window, ControlLock};
use super::computer_rules::{decide, one_line, sanitize_action_summary, wrap, Decision, Kind};
use super::{Engine, Reply};

/// Prefix for Computer Use approval question ids routed via `RunnerCommand::Ask`.
pub(super) const QUESTION_PREFIX: &str = "octet-computer-";

const NOT_WORKING: &str = "Computer Use tools work only while this thread's AI is working.";
const ARCHIVED: &str = "This thread is archived. Take it out of the archive to use Computer Use.";
const DISABLED_FOR_AI: &str =
    "Computer Use is switched off on this computer. Ask the user to turn it on in Settings → Computer Use.";
const SAID_NO: &str = "The user said no.";

/// Maximum number of ephemeral Computer Use screenshots retained per thread.
const SHOTS_KEPT: usize = 20;
/// Default and maximum node count for `computer_snapshot`.
const SNAPSHOT_NODES_DEFAULT: usize = 200;
const SNAPSHOT_NODES_MAX: usize = 500;
/// Default and bounds for `computer_screenshot` `max_width`.
const SHOT_WIDTH_DEFAULT: u32 = 1280;
const SHOT_WIDTH_MIN: u32 = 128;
const SHOT_WIDTH_MAX: u32 = 2560;
/// Default and bounds for `computer_wait` duration.
const WAIT_SECS_DEFAULT: u64 = 5;
const WAIT_SECS_MAX: u64 = 30;
const WAIT_POLL_INTERVAL: Duration = Duration::from_millis(250);

pub(super) type Then = Box<dyn FnOnce(&mut Engine, bool) + Send>;

/// One pending Computer Use approval card awaiting `RunnerMessage::Answered`.
pub(super) struct ComputerQuestion {
    pub(super) thread: String,
    pub(super) kind: Kind,
    pub(super) app: String,
    pub(super) is_sentinel: bool,
    pub(super) then: Then,
}

/// Answer produced by one Computer Use tool invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ToolSaid {
    pub text: String,
    pub error: bool,
}

impl ToolSaid {
    fn ok(text: impl Into<String>) -> Self {
        Self { text: text.into(), error: false }
    }

    fn failed(text: impl Into<String>) -> Self {
        Self { text: text.into(), error: true }
    }
}

type Done = Box<dyn FnOnce(&mut Engine, ToolSaid) + Send>;

#[derive(Debug, Clone, PartialEq)]
enum ComputerTool {
    Windows { include_virtual: bool },
    Snapshot { window: String, max_nodes: usize, screenshot: bool },
    Act { window: String, action: Action },
    Screenshot { window: String, max_width: u32 },
    Wait { window: String, contains: Option<String>, seconds: u64 },
    Launch { app: String, args: Vec<String>, cwd: Option<PathBuf>, isolated: Option<bool> },
    Release,
}

fn opt_text(input: &Value, key: &str) -> Option<String> {
    input[key].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

fn opt_flag(input: &Value, key: &str, default: bool) -> Result<bool, String> {
    match &input[key] {
        Value::Null => Ok(default),
        Value::Bool(v) => Ok(*v),
        _ => Err(format!("`{key}` must be true or false.")),
    }
}

fn req_i32(input: &Value, key: &str) -> Result<i32, String> {
    input[key]
        .as_i64()
        .and_then(|v| i32::try_from(v).ok())
        .ok_or_else(|| format!("Give an integer `{key}` coordinate."))
}

fn opt_i32(input: &Value, key: &str, default: i32) -> Result<i32, String> {
    match &input[key] {
        Value::Null => Ok(default),
        v => v
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .ok_or_else(|| format!("`{key}` must be an integer.")),
    }
}

fn parse_button(input: &Value) -> Result<MouseButton, String> {
    match opt_text(input, "button").map(|s| s.to_ascii_lowercase()).as_deref() {
        None | Some("left") => Ok(MouseButton::Left),
        Some("right") => Ok(MouseButton::Right),
        Some("middle") => Ok(MouseButton::Middle),
        Some(other) => Err(format!("Unknown mouse button \"{other}\". Use left, right, or middle.")),
    }
}

fn parse_ref_id(input: &Value) -> Result<String, String> {
    opt_text(input, "ref_id")
        .or_else(|| opt_text(input, "ref"))
        .map(|r| r.trim_start_matches('[').trim_end_matches(']').to_string())
        .filter(|r| !r.is_empty())
        .ok_or_else(|| "Give the control's `ref_id` from `computer_snapshot` (like \"e1\").".to_string())
}

fn is_modifier_token(token: &str) -> bool {
    matches!(
        token.trim().to_ascii_lowercase().as_str(),
        "ctrl"
            | "control"
            | "alt"
            | "option"
            | "shift"
            | "cmd"
            | "command"
            | "meta"
            | "win"
            | "windows"
            | "super"
    )
}

/// Split a combined shortcut string (such as `"ctrl+l"`, `"Ctrl+Shift+T"`, or
/// `"ctrl++"`) into `(key, modifiers)` when `explicit_modifiers` is empty.
/// Leaves lone `"+"` or non-modifier strings untouched.
fn split_key_chord(raw_key: String, explicit_modifiers: Vec<String>) -> (String, Vec<String>) {
    if !explicit_modifiers.is_empty() || raw_key == "+" || !raw_key.contains('+') {
        return (raw_key, explicit_modifiers);
    }
    let mut mods = Vec::new();
    let mut rest = raw_key.as_str();
    while let Some((head, tail)) = rest.split_once('+') {
        let head = head.trim();
        let tail = tail.trim();
        if tail.is_empty() || !is_modifier_token(head) {
            break;
        }
        mods.push(head.to_string());
        rest = tail;
    }
    if mods.is_empty() {
        (raw_key, explicit_modifiers)
    } else {
        (rest.to_string(), mods)
    }
}

fn parse_action(input: &Value) -> Result<Action, String> {
    let Some(kind) = opt_text(input, "action") else {
        return Err(
            "Give `action`: click_ref, set_value, toggle_ref, select_ref, focus, click, double_click, \
             right_click, move, drag, scroll, type, or key."
                .into(),
        );
    };
    Ok(match kind.to_ascii_lowercase().as_str() {
        "click_ref" => Action::ClickRef { ref_id: parse_ref_id(input)? },
        "set_value" => {
            let ref_id = parse_ref_id(input)?;
            let Some(text) = input["text"].as_str() else {
                return Err("To set a control's value, give `text`.".into());
            };
            Action::SetValue { ref_id, text: text.to_string() }
        }
        "toggle_ref" => Action::ToggleRef { ref_id: parse_ref_id(input)? },
        "select_ref" => Action::SelectRef { ref_id: parse_ref_id(input)? },
        "focus" => Action::Focus,
        "click" => {
            let x = req_i32(input, "x")?;
            let y = req_i32(input, "y")?;
            let button = parse_button(input)?;
            let count = match &input["count"] {
                Value::Null => 1,
                v => v
                    .as_u64()
                    .filter(|c| (1..=3).contains(c))
                    .map(|c| c as u8)
                    .ok_or_else(|| "`count` must be 1, 2, or 3.".to_string())?,
            };
            Action::Click { x, y, button, count }
        }
        "double_click" => {
            let x = req_i32(input, "x")?;
            let y = req_i32(input, "y")?;
            let button = parse_button(input)?;
            Action::Click { x, y, button, count: 2 }
        }
        "right_click" => {
            let x = req_i32(input, "x")?;
            let y = req_i32(input, "y")?;
            Action::Click { x, y, button: MouseButton::Right, count: 1 }
        }
        "move" => Action::Move { x: req_i32(input, "x")?, y: req_i32(input, "y")? },
        "drag" => Action::Drag {
            from_x: req_i32(input, "from_x")?,
            from_y: req_i32(input, "from_y")?,
            to_x: req_i32(input, "to_x")?,
            to_y: req_i32(input, "to_y")?,
            button: parse_button(input)?,
        },
        "scroll" => Action::Scroll {
            x: req_i32(input, "x")?,
            y: req_i32(input, "y")?,
            dx: opt_i32(input, "dx", 0)?,
            dy: opt_i32(input, "dy", 0)?,
        },
        "type" => {
            let Some(text) = input["text"].as_str() else {
                return Err("To type, give what to type as `text`.".into());
            };
            Action::Type { text: text.to_string() }
        }
        "key" => {
            let Some(key) = opt_text(input, "key") else {
                return Err("To press a key, give `key` (like \"Enter\" or \"s\").".into());
            };
            let modifiers = match &input["modifiers"] {
                Value::Null => Vec::new(),
                Value::Array(items) => {
                    let mut out = Vec::with_capacity(items.len());
                    for item in items {
                        let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                            return Err(
                                "`modifiers` must be a list of modifier names (like [\"ctrl\"]).".into()
                            );
                        };
                        out.push(s.to_string());
                    }
                    out
                }
                _ => return Err("`modifiers` must be a list of modifier names.".into()),
            };
            let (key, modifiers) = split_key_chord(key, modifiers);
            Action::Key { key, modifiers }
        }
        other => {
            return Err(format!(
                "Unknown Computer Use action \"{other}\". Valid actions: click_ref, set_value, toggle_ref, \
                 select_ref, focus, click, double_click, right_click, move, drag, scroll, type, key."
            ))
        }
    })
}

impl ComputerTool {
    fn parse(name: &str, input: &Value) -> Result<Self, String> {
        let name = name.trim_start_matches("mcp__octet__").trim_start_matches("octet.");
        let input = if input.is_object() { input } else { &Value::Null };
        match name {
            "computer_windows" => {
                Ok(Self::Windows { include_virtual: opt_flag(input, "include_virtual", false)? })
            }
            "computer_snapshot" => {
                let Some(window) = opt_text(input, "window") else {
                    return Err("Give the target desktop `window` id (from `computer_windows`).".into());
                };
                let max_nodes = match &input["max_nodes"] {
                    Value::Null => SNAPSHOT_NODES_DEFAULT,
                    v => match v.as_u64() {
                        Some(n) if n > 0 => (n as usize).clamp(1, SNAPSHOT_NODES_MAX),
                        _ => {
                            return Err(format!(
                                "`max_nodes` must be an integer between 1 and {SNAPSHOT_NODES_MAX}."
                            ))
                        }
                    },
                };
                let screenshot = opt_flag(input, "screenshot", false)?;
                Ok(Self::Snapshot { window, max_nodes, screenshot })
            }
            "computer_act" => {
                let Some(window) = opt_text(input, "window") else {
                    return Err("Give the target desktop `window` id (from `computer_windows`).".into());
                };
                let action = parse_action(input)?;
                Ok(Self::Act { window, action })
            }
            "computer_screenshot" => {
                let Some(window) = opt_text(input, "window") else {
                    return Err("Give the target desktop `window` id (from `computer_windows`).".into());
                };
                let max_width = match &input["max_width"] {
                    Value::Null => SHOT_WIDTH_DEFAULT,
                    v => match v.as_u64() {
                        Some(w) if w > 0 => (w as u32).clamp(SHOT_WIDTH_MIN, SHOT_WIDTH_MAX),
                        _ => {
                            return Err(format!(
                                "`max_width` must be a pixel width between {SHOT_WIDTH_MIN} and {SHOT_WIDTH_MAX}."
                            ))
                        }
                    },
                };
                Ok(Self::Screenshot { window, max_width })
            }
            "computer_wait" => {
                let Some(window) = opt_text(input, "window") else {
                    return Err("Give the target desktop `window` id (from `computer_windows`).".into());
                };
                let contains = opt_text(input, "contains");
                let seconds = match &input["seconds"] {
                    Value::Null => WAIT_SECS_DEFAULT,
                    v => match v.as_f64() {
                        Some(s) if s.is_finite() && s > 0.0 => (s.ceil() as u64).clamp(1, WAIT_SECS_MAX),
                        _ => {
                            return Err(format!("`seconds` must be a number between 1 and {WAIT_SECS_MAX}."))
                        }
                    },
                };
                Ok(Self::Wait { window, contains, seconds })
            }
            "computer_launch" => {
                let Some(app) = opt_text(input, "app") else {
                    return Err("Give the application name or path to launch as `app`.".into());
                };
                let args = match &input["args"] {
                    Value::Null => Vec::new(),
                    Value::Array(items) => {
                        let mut out = Vec::with_capacity(items.len());
                        for item in items {
                            let Some(s) = item.as_str() else {
                                return Err("`args` must be a list of strings.".into());
                            };
                            out.push(s.to_string());
                        }
                        out
                    }
                    _ => return Err("`args` must be a list of strings.".into()),
                };
                let cwd = opt_text(input, "cwd").map(PathBuf::from);
                let isolated = match &input["isolated"] {
                    Value::Null => None,
                    Value::Bool(b) => Some(*b),
                    _ => return Err("`isolated` must be true or false.".into()),
                };
                Ok(Self::Launch { app, args, cwd, isolated })
            }
            "computer_release" => Ok(Self::Release),
            other => Err(format!("Octet has no Computer Use tool called \"{other}\".")),
        }
    }
}

fn display_app(win: &WindowInfo) -> &str {
    let app = win.app.trim();
    if !app.is_empty() {
        app
    } else if !win.title.trim().is_empty() {
        win.title.trim()
    } else {
        "desktop app"
    }
}

/// Rescale coordinate actions when the AI worked against an earlier screenshot
/// whose dimensions differ from the driver's most recent capture (e.g. when a
/// live preview stream captured at a smaller width in the meantime).
fn rescale_action_if_needed(
    action: &Action,
    ai_dims: Option<(u32, u32)>,
    driver_dims: Option<(u32, u32)>,
) -> Result<Action, String> {
    let (Some((aw, ah)), Some((dw, dh))) = (ai_dims, driver_dims) else {
        return Ok(action.clone());
    };
    if (aw, ah) == (dw, dh) || aw == 0 || ah == 0 || dw == 0 || dh == 0 {
        return Ok(action.clone());
    }
    let map_pt = |x: i32, y: i32| -> Result<(i32, i32), String> {
        if x < 0 || y < 0 || (x as u32) >= aw || (y as u32) >= ah {
            return Err(format!("coordinates ({x}, {y}) are outside the captured window image ({aw}x{ah})"));
        }
        let nx = ((x as i64) * (dw as i64) / (aw as i64)).clamp(0, (dw as i64) - 1) as i32;
        let ny = ((y as i64) * (dh as i64) / (ah as i64)).clamp(0, (dh as i64) - 1) as i32;
        Ok((nx, ny))
    };
    Ok(match action {
        Action::Click { x, y, button, count } => {
            let (nx, ny) = map_pt(*x, *y)?;
            Action::Click { x: nx, y: ny, button: *button, count: *count }
        }
        Action::Move { x, y } => {
            let (nx, ny) = map_pt(*x, *y)?;
            Action::Move { x: nx, y: ny }
        }
        Action::Drag { from_x, from_y, to_x, to_y, button } => {
            let (nx0, ny0) = map_pt(*from_x, *from_y)?;
            let (nx1, ny1) = map_pt(*to_x, *to_y)?;
            Action::Drag { from_x: nx0, from_y: ny0, to_x: nx1, to_y: ny1, button: *button }
        }
        Action::Scroll { x, y, dx, dy } => {
            let (nx, ny) = map_pt(*x, *y)?;
            Action::Scroll { x: nx, y: ny, dx: *dx, dy: *dy }
        }
        other => other.clone(),
    })
}

/// Compute the expected screen cursor position after a coordinate action succeeds.
fn expected_cursor_after(
    action: &Action,
    win: &WindowInfo,
    driver_dims: Option<(u32, u32)>,
) -> Option<(i32, i32)> {
    let (img_w, img_h) = driver_dims.unwrap_or((win.bounds.width, win.bounds.height));
    match action {
        Action::Click { x, y, .. } | Action::Move { x, y } | Action::Scroll { x, y, .. } => {
            scale_coordinates(*x, *y, img_w, img_h, &win.bounds).ok()
        }
        Action::Drag { to_x, to_y, .. } => scale_coordinates(*to_x, *to_y, img_w, img_h, &win.bounds).ok(),
        _ => None,
    }
}

/// Write a PNG screenshot under `<home>/computer/shots/<thread>/` and prune old
/// PNGs so at most [`SHOTS_KEPT`] remain.
fn write_and_prune_shot(dir: &Path, seq: u64, png_bytes: &[u8]) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let name = format!("{}-{seq:06}.png", Utc::now().format("%Y%m%d-%H%M%S-%3f"));
    let path = dir.join(name);
    std::fs::write(&path, png_bytes)?;

    if let Ok(entries) = std::fs::read_dir(dir) {
        let mut shots: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|ext| ext == "png"))
            .collect();
        shots.sort();
        let extra = shots.len().saturating_sub(SHOTS_KEPT);
        for old in &shots[..extra] {
            let _ = std::fs::remove_file(old);
        }
    }
    Ok(path)
}

fn next_shot_setup(paths: &Paths, thread: &str, counter: &mut u64) -> (PathBuf, u64) {
    *counter += 1;
    (paths.computer_shots_dir(thread), *counter)
}

enum WaitOutcome {
    Matched(octet_computer::WindowSnapshot),
    Waited(octet_computer::WindowSnapshot),
    TimedOut(octet_computer::WindowSnapshot),
    Cancelled,
    Killed(KillReason),
}

impl Engine {
    /// Whether an answer id belongs to one of Octet's Computer Use approval cards.
    pub(super) fn is_computer_question(id: &str) -> bool {
        id.starts_with(QUESTION_PREFIX)
    }

    /// `Request::ComputerTool`: entry point for all 7 AI Computer Use tools.
    pub(super) fn computer_tool(
        &mut self,
        reply: Reply,
        thread: String,
        name: String,
        input: Value,
    ) -> Result<Option<Response>> {
        self.thread(&thread)?;
        let done: Done = Box::new(move |engine, said| {
            engine.answer(reply, Ok(Response::ComputerTool { text: said.text, error: said.error }));
        });
        self.computer_tool_then(&thread, &name, &input, done);
        Ok(None)
    }

    /// Check all pre-execution guards for an AI Computer Use tool call.
    fn computer_tool_guard(&self, thread: &str) -> Option<String> {
        let Some(snapshot) = self.threads.get(thread) else {
            return Some(NOT_WORKING.to_string());
        };
        if snapshot.meta.archived {
            return Some(ARCHIVED.to_string());
        }
        if !snapshot.meta.status.is_busy() {
            return Some(NOT_WORKING.to_string());
        }
        if !self.settings.computer_use {
            return Some(DISABLED_FOR_AI.to_string());
        }
        if let Some(lock) = &self.computer.lock {
            if lock.thread != thread {
                return Some(format!(
                    "Another thread ({}) currently holds Computer Use control. Wait until it finishes or \
                     releases control.",
                    self.computer_lock_owner_label(&lock.thread)
                ));
            }
            if lock.holder == ComputerHolder::User {
                return Some(
                    "The user took over Computer Use in this thread. Wait until they hand control back \
                     before continuing."
                        .to_string(),
                );
            }
            if lock.holder == ComputerHolder::Paused {
                let reason = lock.paused_reason.as_deref().unwrap_or("Paused by user.");
                return Some(format!(
                    "Computer Use is paused in this thread ({reason}). Wait until the user hands control back."
                ));
            }
        }
        None
    }

    pub(super) fn computer_tool_then(&mut self, thread: &str, name: &str, input: &Value, done: Done) {
        if let Some(reason) = self.computer_tool_guard(thread) {
            return done(self, ToolSaid::failed(reason));
        }
        let tool = match ComputerTool::parse(name, input) {
            Ok(tool) => tool,
            Err(sentence) => return done(self, ToolSaid::failed(sentence)),
        };

        let thread = thread.to_string();
        match tool {
            ComputerTool::Windows { include_virtual } => {
                self.tool_computer_windows(thread, include_virtual, done);
            }
            ComputerTool::Snapshot { window, max_nodes, screenshot } => {
                self.tool_computer_snapshot_start(thread, window, max_nodes, screenshot, done);
            }
            ComputerTool::Act { window, action } => {
                self.tool_computer_act_start(thread, window, action, done);
            }
            ComputerTool::Screenshot { window, max_width } => {
                self.tool_computer_screenshot_start(thread, window, max_width, done);
            }
            ComputerTool::Wait { window, contains, seconds } => {
                self.tool_computer_wait_start(thread, window, contains, seconds, done);
            }
            ComputerTool::Launch { app, args, cwd, isolated } => {
                self.tool_computer_launch(thread, app, args, cwd, isolated, done);
            }
            ComputerTool::Release => {
                self.tool_computer_release(thread, done);
            }
        }
    }

    // ───────────────────────── approval cards ─────────────────────────

    fn computer_ask(&mut self, question: ComputerQuestion, tool: &str, summary: String, detail: Value) {
        let id = format!("{QUESTION_PREFIX}{}", octet_core::new_id());
        let thread = question.thread.clone();
        self.computer.questions.insert(id.clone(), question);
        let ask = RunnerCommand::Ask { id: id.clone(), tool: tool.to_string(), summary, detail };
        if self.command_runner(&thread, ask, false).is_err() {
            self.computer_answered(&thread, &id, ApprovalDecision::Deny);
        }
    }

    /// The user answered a Computer Use approval card (`RunnerMessage::Answered`),
    /// or the engine denied it because the runner/turn ended.
    pub(super) fn computer_answered(&mut self, thread: &str, id: &str, decision: ApprovalDecision) {
        let Some(question) = self.computer.questions.remove(id) else { return };
        if question.thread != thread {
            self.computer.questions.insert(id.to_string(), question);
            return;
        }
        let forwarded = self.computer.forwarded.remove(id);
        let yes = decision != ApprovalDecision::Deny;
        if yes && !forwarded {
            let everywhere = decision == ApprovalDecision::AllowSession;
            if self.computer_allow(thread, question.kind, &question.app, everywhere, question.is_sentinel) {
                self.computer_broadcast_state(thread);
            }
        }
        (question.then)(self, yes);
        if yes {
            self.computer_release_covered_questions(thread);
        }
    }

    fn computer_release_covered_questions(&mut self, thread: &str) {
        let Some(snapshot) = self.threads.get(thread) else { return };
        let (mode, read_only) = (snapshot.meta.permission, snapshot.meta.read_only);
        let enabled = self.settings.computer_use;
        let own_pids = self.computer_own_pids();
        let extra_excluded = self.settings.computer_excluded_apps.clone();
        let allowed = self.computer_allowed(thread).clone();

        let mut covered: Vec<String> = self
            .computer
            .questions
            .iter()
            .filter(|(id, q)| {
                q.thread == thread
                    && !self.computer.forwarded.contains(*id)
                    && decide(
                        enabled,
                        mode,
                        read_only,
                        q.kind,
                        Some(&q.app),
                        None,
                        None,
                        &own_pids,
                        &extra_excluded,
                        &allowed,
                        "",
                    ) == Decision::Allow
            })
            .map(|(id, _)| id.clone())
            .collect();
        covered.sort();
        for id in covered {
            self.computer.forwarded.insert(id.clone());
            let approve = RunnerCommand::Approve { approval_id: id, decision: ApprovalDecision::Allow };
            let _ = self.command_runner(thread, approve, false);
        }
    }

    // ───────────────────────── window resolution ─────────────────────────

    fn resolve_window(
        &mut self,
        thread: String,
        window_id: String,
        then: impl FnOnce(&mut Engine, String, Result<WindowInfo, String>) + Send + 'static,
    ) {
        let driver = self.computer.driver.clone();
        let own_pids = self.computer_own_pids();
        let extra_excluded = self.settings.computer_excluded_apps.clone();
        let wanted = window_id.clone();
        self.off_loop(
            move || {
                let windows = driver.list_windows(true)?;
                Ok(windows)
            },
            move |engine, produced| match produced {
                Ok(windows) => {
                    if let Some(win) = windows.into_iter().find(|w| w.id == wanted) {
                        if let Some(reason) = is_permanently_excluded(&win, &own_pids, &extra_excluded) {
                            return then(engine, thread, Err(reason.to_string()));
                        }
                        then(engine, thread, Ok(win));
                    } else {
                        then(
                            engine,
                            thread,
                            Err(format!(
                                "Desktop window \"{wanted}\" was not found or is permanently excluded. Call \
                                 `computer_windows` to list available windows."
                            )),
                        );
                    }
                }
                Err(err) => then(engine, thread, Err(format!("Could not list desktop windows: {err:#}"))),
            },
        );
    }

    /// Evaluate `computer_rules::decide` for `thread` and either run `on_allow`
    /// immediately, refuse, or prompt the user via `RunnerCommand::Ask`.
    #[allow(clippy::too_many_arguments)]
    fn computer_decide_and_run(
        &mut self,
        thread: String,
        tool_name: &'static str,
        kind: Kind,
        app: Option<&str>,
        exe: Option<&str>,
        window: Option<&WindowInfo>,
        action_desc: &str,
        extra_detail: Option<serde_json::Map<String, Value>>,
        done_on_deny: Done,
        on_allow: impl FnOnce(&mut Engine, String, Done) + Send + 'static,
    ) {
        if let Some(reason) = self.computer_tool_guard(&thread) {
            return done_on_deny(self, ToolSaid::failed(reason));
        }
        let Some(snapshot) = self.threads.get(&thread) else {
            return done_on_deny(self, ToolSaid::failed(NOT_WORKING));
        };
        let (mode, read_only) = (snapshot.meta.permission, snapshot.meta.read_only);
        let enabled = self.settings.computer_use;
        let own_pids = self.computer_own_pids();
        let extra_excluded = self.settings.computer_excluded_apps.clone();
        let allowed = self.computer_allowed(&thread).clone();

        let decision = decide(
            enabled,
            mode,
            read_only,
            kind,
            app,
            exe,
            window,
            &own_pids,
            &extra_excluded,
            &allowed,
            action_desc,
        );
        match decision {
            Decision::Allow => on_allow(self, thread, done_on_deny),
            Decision::Refuse(reason) => done_on_deny(self, ToolSaid::failed(reason)),
            Decision::Ask { app: norm_app, sentinel, summary, mut detail } => {
                if let (Some(extra), Value::Object(map)) = (extra_detail, &mut detail) {
                    for (k, v) in extra {
                        map.insert(k, v);
                    }
                }
                let is_sentinel = sentinel.is_some();
                let of = thread.clone();
                let question = ComputerQuestion {
                    thread: of,
                    kind,
                    app: norm_app,
                    is_sentinel,
                    then: Box::new(move |engine, yes| {
                        if !yes {
                            return done_on_deny(engine, ToolSaid::failed(SAID_NO));
                        }
                        if let Some(reason) = engine.computer_tool_guard(&thread) {
                            return done_on_deny(engine, ToolSaid::failed(reason));
                        }
                        on_allow(engine, thread, done_on_deny);
                    }),
                };
                self.computer_ask(question, tool_name, summary, detail);
            }
        }
    }

    // ───────────────────────── 1. computer_windows ─────────────────────────

    fn tool_computer_windows(&mut self, thread: String, include_virtual: bool, done: Done) {
        self.computer_decide_and_run(
            thread,
            "computer_windows",
            Kind::List,
            None,
            None,
            None,
            "List desktop windows",
            None,
            done,
            move |engine, thread, done| {
                let driver = engine.computer.driver.clone();
                let own_pids = engine.computer_own_pids();
                let extra_excluded = engine.settings.computer_excluded_apps.clone();
                engine.off_loop(
                    move || {
                        let raw = driver.list_windows(include_virtual)?;
                        let filtered: Vec<WindowInfo> = raw
                            .into_iter()
                            .filter(|w| is_permanently_excluded(w, &own_pids, &extra_excluded).is_none())
                            .collect();
                        Ok(filtered)
                    },
                    move |engine, produced| match produced {
                        Ok(windows) => {
                            if windows.is_empty() {
                                return done(engine, ToolSaid::ok("No visible desktop windows found."));
                            }
                            let mode =
                                engine.threads.get(&thread).map(|t| t.meta.permission).unwrap_or_default();
                            let allowed = engine.computer_allowed(&thread).clone();
                            let mut lines = Vec::with_capacity(windows.len());
                            for w in &windows {
                                let sentinel = sentinel_warning(&w.app, &w.exe);
                                let norm = normalize_app_name(&w.app, &w.exe);
                                let approved = allowed.is_approved(&norm, sentinel.is_some(), mode);
                                lines.push(format_window_line(w, approved, sentinel.is_some()));
                            }
                            let wrapped = wrap("desktop", "Window list", &lines.join("\n"));
                            done(
                                engine,
                                ToolSaid::ok(format!(
                                    "Found {} desktop window(s):\n{wrapped}",
                                    windows.len()
                                )),
                            );
                        }
                        Err(err) => {
                            done(engine, ToolSaid::failed(format!("Could not list windows: {err:#}")))
                        }
                    },
                );
            },
        );
    }

    // ───────────────────────── 2. computer_snapshot ─────────────────────────

    fn tool_computer_snapshot_start(
        &mut self,
        thread: String,
        window_id: String,
        max_nodes: usize,
        screenshot: bool,
        done: Done,
    ) {
        self.resolve_window(thread, window_id, move |engine, thread, res| match res {
            Ok(win) => engine.tool_computer_snapshot(thread, win, max_nodes, screenshot, done),
            Err(err) => done(engine, ToolSaid::failed(err)),
        });
    }

    fn tool_computer_snapshot(
        &mut self,
        thread: String,
        win: WindowInfo,
        max_nodes: usize,
        screenshot: bool,
        done: Done,
    ) {
        let desc = format!("Read {}", display_app(&win));
        let win_clone = win.clone();
        self.computer_decide_and_run(
            thread,
            "computer_snapshot",
            Kind::Read,
            None,
            None,
            Some(&win),
            &desc,
            None,
            done,
            move |engine, thread, done| {
                let driver = engine.computer.driver.clone();
                let win_id = win_clone.id.clone();
                let shot_info =
                    screenshot.then(|| next_shot_setup(&engine.paths, &thread, &mut engine.computer.shots));
                engine.off_loop(
                    move || {
                        let snap = driver.snapshot(&win_id, max_nodes)?;
                        let shot = if let Some((dir, seq)) = shot_info {
                            let img = driver.screenshot(&win_id, SHOT_WIDTH_DEFAULT)?;
                            let path = write_and_prune_shot(&dir, seq, &img.png_bytes)?;
                            Some((path, img.width, img.height, img.orig_width, img.orig_height))
                        } else {
                            None
                        };
                        Ok((snap, shot))
                    },
                    move |engine, produced| match produced {
                        Ok((snap, shot)) => {
                            let wrapped = wrap(&snap.window.app, &snap.window.title, &snap.text_summary);
                            let mut parts = vec![wrapped];
                            if snap.source == SnapshotSource::FallbackOnly {
                                parts.push(
                                    "Note: This window exposes no accessibility controls. Take a \
                                     screenshot with `computer_screenshot` and use coordinate actions."
                                        .to_string(),
                                );
                            }
                            if let Some((path, w, h, orig_w, orig_h)) = shot {
                                engine.computer.last_capture_dims.insert(snap.window.id.clone(), (w, h));
                                engine
                                    .computer
                                    .ai_shot_dims
                                    .insert((thread.clone(), snap.window.id.clone()), (w, h));
                                parts.push(format!(
                                    "Screenshot ({w} × {h} px, window {orig_w} × {orig_h} px) saved at {}. \
                                     You can inspect this PNG with the Read tool.",
                                    path.display()
                                ));
                            }
                            done(engine, ToolSaid::ok(parts.join("\n\n")));
                        }
                        Err(err) => {
                            done(engine, ToolSaid::failed(format!("Could not read window snapshot: {err:#}")))
                        }
                    },
                );
            },
        );
    }

    // ───────────────────────── 3. computer_act ─────────────────────────

    fn tool_computer_act_start(&mut self, thread: String, window_id: String, action: Action, done: Done) {
        self.resolve_window(thread, window_id, move |engine, thread, res| match res {
            Ok(win) => engine.tool_computer_act(thread, win, action, done),
            Err(err) => done(engine, ToolSaid::failed(err)),
        });
    }

    fn tool_computer_act(&mut self, thread: String, win: WindowInfo, action: Action, done: Done) {
        let summary = sanitize_action_summary(&action, display_app(&win));
        let win_clone = win.clone();
        let summary_for_run = summary.clone();

        self.computer_decide_and_run(
            thread,
            "computer_act",
            Kind::Act,
            None,
            None,
            Some(&win),
            &summary,
            None,
            done,
            move |engine, thread, done| {
                // Re-verify guards right before locking and acting.
                if let Some(reason) = engine.computer_tool_guard(&thread) {
                    return done(engine, ToolSaid::failed(reason));
                }

                // Acquire or update the single-session lock for AI control.
                let sentinel = sentinel_warning(&win_clone.app, &win_clone.exe);
                let proto_win = to_proto_window(&win_clone, true, sentinel);
                let prev_expected_cursor = engine
                    .computer
                    .lock
                    .as_ref()
                    .filter(|l| l.thread == thread)
                    .and_then(|l| l.expected_cursor);

                engine.computer.lock = Some(ControlLock {
                    thread: thread.clone(),
                    holder: ComputerHolder::Ai,
                    window: Some(proto_win),
                    paused_reason: None,
                    last_action: Some(summary_for_run.clone()),
                    expected_cursor: prev_expected_cursor,
                });
                engine.computer_broadcast_state(&thread);
                engine.computer_broadcast_alert(
                    true,
                    Some(thread.clone()),
                    Some(win_clone.app.clone()),
                    Some(summary_for_run.clone()),
                );

                // Check kill switch BEFORE executing the action.
                if let Some(reason) = engine.computer.driver.check_kill_switch(prev_expected_cursor) {
                    let msg = kill_reason_text(reason);
                    engine.computer_pause_lock(msg.clone());
                    return done(engine, ToolSaid::failed(format!("Computer Use was paused: {msg}")));
                }

                // Rescale coordinate actions if a background preview capture changed driver dims.
                let driver_dims = engine.computer.last_capture_dims.get(&win_clone.id).copied();
                let ai_dims =
                    engine.computer.ai_shot_dims.get(&(thread.clone(), win_clone.id.clone())).copied();
                let scaled_action = match rescale_action_if_needed(&action, ai_dims, driver_dims) {
                    Ok(a) => a,
                    Err(err) => return done(engine, ToolSaid::failed(err)),
                };
                let next_cursor =
                    expected_cursor_after(&scaled_action, &win_clone, driver_dims).or(prev_expected_cursor);

                let driver = engine.computer.driver.clone();
                let own_pids = engine.computer_own_pids();
                let extra_excluded = engine.settings.computer_excluded_apps.clone();
                let win_id = win_clone.id.clone();

                engine.off_loop(
                    move || {
                        let outcome = driver.act(&win_id, &scaled_action, &own_pids, &extra_excluded)?;
                        let post_kill = driver.check_kill_switch(next_cursor);
                        Ok((outcome, post_kill, next_cursor))
                    },
                    move |engine, produced| match produced {
                        Ok((outcome, post_kill, next_cursor)) => {
                            if let Some(lock) = &mut engine.computer.lock {
                                if lock.thread == thread {
                                    lock.last_action = Some(summary_for_run.clone());
                                    lock.expected_cursor = next_cursor;
                                }
                            }
                            if let Some(reason) = post_kill {
                                let msg = kill_reason_text(reason);
                                engine.computer_pause_lock(msg.clone());
                                return done(
                                    engine,
                                    ToolSaid::failed(format!(
                                        "{summary_for_run}. Computer Use was then paused: {msg}"
                                    )),
                                );
                            }
                            engine.computer_broadcast_state(&thread);
                            let method = if outcome.used_accessibility {
                                "via accessibility"
                            } else {
                                "via window input"
                            };
                            done(engine, ToolSaid::ok(format!("{summary_for_run} ({method}).")));
                        }
                        Err(err) => {
                            let err_text = format!("{err:#}");
                            if let Some(reason) =
                                engine.computer.driver.check_kill_switch(prev_expected_cursor)
                            {
                                let msg = kill_reason_text(reason);
                                engine.computer_pause_lock(msg.clone());
                                return done(
                                    engine,
                                    ToolSaid::failed(format!("Computer Use was paused: {msg}")),
                                );
                            }
                            if err_text.contains("kill switch") {
                                engine.computer_pause_lock(err_text.clone());
                            }
                            done(engine, ToolSaid::failed(format!("Could not perform action: {err_text}")));
                        }
                    },
                );
            },
        );
    }

    // ───────────────────────── 4. computer_screenshot ─────────────────────────

    fn tool_computer_screenshot_start(
        &mut self,
        thread: String,
        window_id: String,
        max_width: u32,
        done: Done,
    ) {
        self.resolve_window(thread, window_id, move |engine, thread, res| match res {
            Ok(win) => engine.tool_computer_screenshot(thread, win, max_width, done),
            Err(err) => done(engine, ToolSaid::failed(err)),
        });
    }

    fn tool_computer_screenshot(&mut self, thread: String, win: WindowInfo, max_width: u32, done: Done) {
        let desc = format!("Take screenshot of {}", display_app(&win));
        let win_id = win.id.clone();
        self.computer_decide_and_run(
            thread,
            "computer_screenshot",
            Kind::Read,
            None,
            None,
            Some(&win),
            &desc,
            None,
            done,
            move |engine, thread, done| {
                let driver = engine.computer.driver.clone();
                let (dir, seq) = next_shot_setup(&engine.paths, &thread, &mut engine.computer.shots);
                engine.off_loop(
                    move || {
                        let img = driver.screenshot(&win_id, max_width)?;
                        let path = write_and_prune_shot(&dir, seq, &img.png_bytes)?;
                        Ok((win_id, path, img.width, img.height, img.orig_width, img.orig_height))
                    },
                    move |engine, produced| match produced {
                        Ok((win_id, path, w, h, orig_w, orig_h)) => {
                            engine.computer.last_capture_dims.insert(win_id.clone(), (w, h));
                            engine.computer.ai_shot_dims.insert((thread.clone(), win_id), (w, h));
                            done(
                                engine,
                                ToolSaid::ok(format!(
                                    "Captured screenshot ({w} × {h} px; original window {orig_w} × {orig_h} px).\n\
                                     Saved at: {}\n\
                                     Coordinates for click/move/drag/scroll are relative to {w} × {h}. \
                                     You can inspect this PNG with the Read tool.",
                                    path.display()
                                )),
                            );
                        }
                        Err(err) => done(
                            engine,
                            ToolSaid::failed(format!("Could not capture screenshot: {err:#}")),
                        ),
                    },
                );
            },
        );
    }

    // ───────────────────────── 5. computer_wait ─────────────────────────

    fn tool_computer_wait_start(
        &mut self,
        thread: String,
        window_id: String,
        contains: Option<String>,
        seconds: u64,
        done: Done,
    ) {
        self.resolve_window(thread, window_id, move |engine, thread, res| match res {
            Ok(win) => engine.tool_computer_wait(thread, win, contains, seconds, done),
            Err(err) => done(engine, ToolSaid::failed(err)),
        });
    }

    fn tool_computer_wait(
        &mut self,
        thread: String,
        win: WindowInfo,
        contains: Option<String>,
        seconds: u64,
        done: Done,
    ) {
        let desc = format!("Wait for {}", display_app(&win));
        let win_id = win.id.clone();
        self.computer_decide_and_run(
            thread,
            "computer_wait",
            Kind::Read,
            None,
            None,
            Some(&win),
            &desc,
            None,
            done,
            move |engine, thread, done| {
                let cancel = Arc::new(AtomicBool::new(false));
                engine.computer.wait_cancels.entry(thread.clone()).or_default().push(cancel.clone());
                let driver = engine.computer.driver.clone();
                let expected_cursor = engine
                    .computer
                    .lock
                    .as_ref()
                    .filter(|l| l.thread == thread)
                    .and_then(|l| l.expected_cursor);
                let needle = contains.clone();
                let deadline = Instant::now() + Duration::from_secs(seconds);

                engine.off_loop(
                    move || loop {
                        if cancel.load(Ordering::SeqCst) {
                            return Ok(WaitOutcome::Cancelled);
                        }
                        if let Some(reason) = driver.check_kill_switch(expected_cursor) {
                            return Ok(WaitOutcome::Killed(reason));
                        }
                        if let Some(ref text) = needle {
                            let snap = driver.snapshot(&win_id, SNAPSHOT_NODES_DEFAULT)?;
                            let needle_lower = text.to_lowercase();
                            let matched = snap.window.title.to_lowercase().contains(&needle_lower)
                                || snap.text_summary.to_lowercase().contains(&needle_lower)
                                || snap.nodes.iter().any(|n| {
                                    n.name.to_lowercase().contains(&needle_lower)
                                        || n.value
                                            .as_deref()
                                            .is_some_and(|v| v.to_lowercase().contains(&needle_lower))
                                });
                            if matched {
                                return Ok(WaitOutcome::Matched(snap));
                            }
                            if Instant::now() >= deadline {
                                return Ok(WaitOutcome::TimedOut(snap));
                            }
                        } else if Instant::now() >= deadline {
                            let snap = driver.snapshot(&win_id, SNAPSHOT_NODES_DEFAULT)?;
                            return Ok(WaitOutcome::Waited(snap));
                        }
                        let remaining = deadline.saturating_duration_since(Instant::now());
                        if remaining.is_zero() {
                            continue;
                        }
                        std::thread::sleep(remaining.min(WAIT_POLL_INTERVAL));
                    },
                    move |engine, produced| {
                        // Drop completed cancel flag for this thread.
                        if let Some(list) = engine.computer.wait_cancels.get_mut(&thread) {
                            list.retain(|f| Arc::strong_count(f) > 1);
                            if list.is_empty() {
                                engine.computer.wait_cancels.remove(&thread);
                            }
                        }
                        match produced {
                            Ok(WaitOutcome::Matched(snap)) => {
                                let wrapped = wrap(&snap.window.app, &snap.window.title, &snap.text_summary);
                                done(engine, ToolSaid::ok(format!("Condition matched.\n\n{wrapped}")));
                            }
                            Ok(WaitOutcome::Waited(snap)) => {
                                let wrapped = wrap(&snap.window.app, &snap.window.title, &snap.text_summary);
                                done(engine, ToolSaid::ok(format!("Waited {seconds}s.\n\n{wrapped}")));
                            }
                            Ok(WaitOutcome::TimedOut(snap)) => {
                                let wrapped = wrap(&snap.window.app, &snap.window.title, &snap.text_summary);
                                let wanted = contains.as_deref().unwrap_or("");
                                done(
                                    engine,
                                    ToolSaid::failed(format!(
                                        "Timed out after {seconds}s waiting for \"{}\".\n\n{wrapped}",
                                        one_line(wanted, 120)
                                    )),
                                );
                            }
                            Ok(WaitOutcome::Cancelled) => done(
                                engine,
                                ToolSaid::failed(
                                    "Wait stopped because Computer Use was paused, taken over, or stopped.",
                                ),
                            ),
                            Ok(WaitOutcome::Killed(reason)) => {
                                let msg = kill_reason_text(reason);
                                engine.computer_pause_lock(msg.clone());
                                done(engine, ToolSaid::failed(format!("Computer Use was paused: {msg}")));
                            }
                            Err(err) => {
                                done(engine, ToolSaid::failed(format!("Could not wait on window: {err:#}")))
                            }
                        }
                    },
                );
            },
        );
    }

    // ───────────────────────── 6. computer_launch ─────────────────────────

    fn tool_computer_launch(
        &mut self,
        thread: String,
        app: String,
        args: Vec<String>,
        cwd: Option<PathBuf>,
        isolated: Option<bool>,
        done: Done,
    ) {
        let isolated = isolated.unwrap_or(self.settings.computer_use_mode == ComputerMode::VirtualDesktop);
        let desc = if isolated {
            format!("Launch {} in an isolated desktop", one_line(&app, 80))
        } else {
            format!("Launch {}", one_line(&app, 80))
        };
        let mut extra = serde_json::Map::new();
        extra.insert("launch_app".to_string(), json!(app));
        extra.insert("args".to_string(), json!(args));
        extra.insert("isolated".to_string(), json!(isolated));
        if let Some(ref dir) = cwd {
            extra.insert("cwd".to_string(), json!(dir.display().to_string()));
        }

        let req = LaunchRequest { app: app.clone(), args, cwd, isolated };
        let app_label = one_line(&app, 80);
        self.computer_decide_and_run(
            thread,
            "computer_launch",
            Kind::Launch,
            Some(&app),
            Some(&app),
            None,
            &desc,
            Some(extra),
            done,
            move |engine, _thread, done| {
                let driver = engine.computer.driver.clone();
                engine.off_loop(
                    move || driver.launch(&req),
                    move |engine, produced| match produced {
                        Ok(res) => {
                            let mut parts = vec![format!("Launched {app_label}.")];
                            if let Some(pid) = res.pid {
                                parts.push(format!("pid: {pid}"));
                            }
                            if let Some(win_id) = res.window_id {
                                parts.push(format!("window_id: {win_id}"));
                            }
                            parts.push(format!("virtual_desktop: {}", res.virtual_desktop));
                            if !res.note.trim().is_empty() {
                                parts.push(res.note);
                            }
                            done(engine, ToolSaid::ok(parts.join("\n")));
                        }
                        Err(err) => {
                            done(engine, ToolSaid::failed(format!("Could not launch application: {err:#}")))
                        }
                    },
                );
            },
        );
    }

    // ───────────────────────── 7. computer_release ─────────────────────────

    fn tool_computer_release(&mut self, thread: String, done: Done) {
        self.computer_decide_and_run(
            thread,
            "computer_release",
            Kind::Release,
            None,
            None,
            None,
            "Release Computer Use",
            None,
            done,
            move |engine, thread, done| {
                engine.computer_cancel_waits(&thread);
                let released = engine.computer.lock.as_ref().is_some_and(|l| l.thread == thread);
                if released {
                    engine.computer.lock = None;
                    engine.computer_broadcast_state(&thread);
                    engine.computer_broadcast_alert(false, None, None, None);
                    done(engine, ToolSaid::ok("Released Computer Use control."));
                } else {
                    done(engine, ToolSaid::ok("Computer Use control is already released."));
                }
            },
        );
    }
}

/// Format one window entry for `computer_windows`, omitting bogus bounds on
/// minimized windows and guiding the AI to restore them with `focus`.
fn format_window_line(w: &WindowInfo, approved: bool, is_sentinel: bool) -> String {
    let mut flags = Vec::new();
    if w.focused {
        flags.push("focused");
    }
    if w.virtual_desktop {
        flags.push("virtual_desktop");
    }
    if approved {
        flags.push("approved");
    }
    if is_sentinel {
        flags.push("high-privilege");
    }
    let flag_str = if flags.is_empty() { String::new() } else { format!(" [{}]", flags.join(", ")) };
    let app = one_line(&w.app, 60);
    let title = one_line(&w.title, 120);
    if w.minimized {
        format!(
            "- id={} | app={app} | title=\"{title}\" | minimized (use focus action to restore){flag_str}",
            w.id
        )
    } else {
        format!(
            "- id={} | app={app} | title=\"{title}\" | {}x{} at ({}, {}){flag_str}",
            w.id, w.bounds.width, w.bounds.height, w.bounds.x, w.bounds.y
        )
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use octet_computer::fake::FakeDriver;
    use octet_computer::{Action, KillReason};
    use octet_core::model::{PermissionMode, ThreadStatus};
    use octet_core::paths::Paths;
    use octet_core::proto::{
        ComputerControlAction, ComputerHolder, ComputerInput, ComputerMode, ComputerSandboxAction, Request,
        RunnerMessage, ThreadSnapshot,
    };
    use serde_json::{json, Value};
    use tokio::sync::mpsc;

    use super::super::computer::REMOTE_OFF;
    use super::super::{Msg, Phase, Reply, Slot, Ui};
    use super::*;

    type Lines = mpsc::UnboundedReceiver<String>;

    fn make_thread(
        id: &str,
        title: &str,
        status: ThreadStatus,
        permission: PermissionMode,
    ) -> ThreadSnapshot {
        let mut snap: ThreadSnapshot = serde_json::from_value(json!({
            "meta": {
                "id": id,
                "title": title,
                "project_dir": "/projects/demo",
                "target": {"provider": "claude", "model": "m"},
                "created_at": "2026-01-01T00:00:00Z",
                "updated_at": "2026-01-01T00:00:00Z",
            }
        }))
        .unwrap();
        snap.meta.status = status;
        snap.meta.permission = permission;
        snap
    }

    struct Harness {
        dir: PathBuf,
        engine: Engine,
        inbox_rx: mpsc::UnboundedReceiver<Msg>,
        fake: Arc<FakeDriver>,
    }

    impl Harness {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("octet-computer-engine-{}", octet_core::new_id()));
            let paths = Paths::at(&dir);
            paths.ensure().unwrap();
            let (inbox_tx, inbox_rx) = mpsc::unbounded_channel();
            let mut engine = Engine::load(paths, inbox_tx).unwrap();
            let fake = Arc::new(FakeDriver::new(vec![std::process::id()]));
            engine.computer.set_driver(fake.clone());
            engine.settings.computer_use = true;
            engine.threads.insert(
                "t1".into(),
                make_thread("t1", "Alpha", ThreadStatus::Running, PermissionMode::FullAuto),
            );
            engine.threads.insert(
                "t2".into(),
                make_thread("t2", "Beta", ThreadStatus::Running, PermissionMode::FullAuto),
            );
            Self { dir, engine, inbox_rx, fake }
        }

        fn add_ui(&mut self, conn: u64, background: bool) -> Lines {
            let (tx, rx) = mpsc::unbounded_channel();
            self.engine.uis.insert(conn, Ui { tx, subscriptions: HashSet::new(), background });
            rx
        }

        fn add_runner(&mut self, thread: &str, conn: u64) -> Lines {
            let (tx, rx) = mpsc::unbounded_channel();
            self.engine.runners.insert(
                thread.to_string(),
                Slot {
                    phase: Phase::Connected { conn, tx, version: octet_core::version().to_string() },
                    pid: None,
                    pending: Vec::new(),
                    resume_queue: false,
                    handover: false,
                    instructions: None,
                    background: false,
                    work_pending: false,
                    last_work_at: None,
                },
            );
            rx
        }

        async fn pump_once(&mut self) -> bool {
            match tokio::time::timeout(Duration::from_secs(3), self.inbox_rx.recv()).await {
                Ok(Some(msg)) => {
                    self.engine.handle(msg);
                    while let Ok(more) = self.inbox_rx.try_recv() {
                        self.engine.handle(more);
                    }
                    true
                }
                _ => false,
            }
        }

        async fn run_tool(&mut self, thread: &str, name: &str, input: Value) -> ToolSaid {
            let slot: Arc<Mutex<Option<ToolSaid>>> = Arc::default();
            let slot_c = slot.clone();
            self.engine.computer_tool_then(
                thread,
                name,
                &input,
                Box::new(move |_engine, said| {
                    *slot_c.lock().unwrap() = Some(said);
                }),
            );
            for _ in 0..20 {
                if let Some(said) = slot.lock().unwrap().take() {
                    return said;
                }
                assert!(self.pump_once().await, "timed out waiting for tool {name}");
            }
            panic!("tool {name} did not complete");
        }

        async fn dispatch_req(&mut self, conn: u64, ui_rx: &mut Lines, req: Request) -> Value {
            let reply = Reply { conn, id: 1, token: 0 };
            self.engine.dispatch(reply, req);
            for _ in 0..20 {
                while let Ok(line) = ui_rx.try_recv() {
                    let val: Value = serde_json::from_str(&line).unwrap();
                    if val["response"]["id"] == json!(1) {
                        return val["response"].clone();
                    }
                }
                assert!(self.pump_once().await, "timed out waiting for request response");
            }
            panic!("request did not receive response");
        }
    }

    impl Drop for Harness {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn drain_lines(rx: &mut Lines) -> Vec<Value> {
        let mut out = Vec::new();
        while let Ok(line) = rx.try_recv() {
            out.push(serde_json::from_str(&line).unwrap());
        }
        out
    }

    #[tokio::test]
    async fn single_session_lock_contention_between_two_threads() {
        let mut h = Harness::new();
        let mut ui = h.add_ui(10, false);

        // Thread t1 acts on Calculator -> acquires lock and broadcasts active alert.
        let said1 = h
            .run_tool(
                "t1",
                "computer_act",
                json!({ "window": "win-calc", "action": "click_ref", "ref_id": "e1" }),
            )
            .await;
        assert!(!said1.error, "{said1:?}");
        assert!(said1.text.contains("Clicked e1 in calculator"), "{said1:?}");

        let notes = drain_lines(&mut ui);
        assert!(
            notes.iter().any(|n| n["notify"]["computer_alert"]["active"] == json!(true)),
            "expected active computer_alert in {notes:?}"
        );

        // Thread t2 tries to act while t1 holds lock -> refused naming t1 ("Alpha").
        let said2 = h
            .run_tool(
                "t2",
                "computer_act",
                json!({ "window": "win-calc", "action": "click_ref", "ref_id": "e2" }),
            )
            .await;
        assert!(said2.error, "t2 should be blocked by t1's lock");
        assert!(said2.text.contains("Alpha") && said2.text.contains("t1"), "{said2:?}");

        // t1 releases lock -> active alert turns off, t2 can now act.
        let rel = h.run_tool("t1", "computer_release", json!({})).await;
        assert!(!rel.error, "{rel:?}");
        let notes2 = drain_lines(&mut ui);
        assert!(
            notes2.iter().any(|n| n["notify"]["computer_alert"]["active"] == json!(false)),
            "expected inactive computer_alert in {notes2:?}"
        );

        let said3 = h
            .run_tool(
                "t2",
                "computer_act",
                json!({ "window": "win-calc", "action": "click_ref", "ref_id": "e2" }),
            )
            .await;
        assert!(!said3.error, "{said3:?}");
    }

    #[tokio::test]
    async fn take_over_pause_emergency_stop_revoke_and_input_flow() {
        let mut h = Harness::new();
        let mut ui = h.add_ui(10, false);
        let mut runner = h.add_runner("t1", 80);

        // Input before TakeOver is refused.
        let err = h
            .engine
            .computer_input(
                10,
                Reply { conn: 10, id: 1, token: 0 },
                "t1".into(),
                "win-calc".into(),
                ComputerInput::Click { x: 20, y: 20, button: "left".into(), count: 1 },
            )
            .unwrap_err();
        assert!(err.to_string().contains("Take over"), "{err}");

        // TakeOver succeeds and blocks AI tool calls.
        let resp = h.engine.computer_control(10, "t1".into(), ComputerControlAction::TakeOver).unwrap();
        let Response::ComputerState(st) = resp else { panic!("expected state") };
        assert_eq!(st.holder, ComputerHolder::User);

        let blocked =
            h.run_tool("t1", "computer_act", json!({ "window": "win-calc", "action": "focus" })).await;
        assert!(blocked.error && blocked.text.contains("took over"), "{blocked:?}");

        // Direct input succeeds while taken over.
        let input_res = h
            .dispatch_req(
                10,
                &mut ui,
                Request::ComputerInput {
                    thread: "t1".into(),
                    window: "win-calc".into(),
                    input: ComputerInput::Type { text: "secret-user-input".into() },
                },
            )
            .await;
        assert!(input_res.get("ok").is_some(), "{input_res:?}");

        // HandBack returns control to AI (since t1 is Working).
        let resp = h.engine.computer_control(10, "t1".into(), ComputerControlAction::HandBack).unwrap();
        let Response::ComputerState(st) = resp else { panic!("expected state") };
        assert_eq!(st.holder, ComputerHolder::Ai);

        // Pause blocks AI tool calls.
        let resp = h.engine.computer_control(10, "t1".into(), ComputerControlAction::Pause).unwrap();
        let Response::ComputerState(st) = resp else { panic!("expected state") };
        assert_eq!(st.holder, ComputerHolder::Paused);
        let paused_err =
            h.run_tool("t1", "computer_act", json!({ "window": "win-calc", "action": "focus" })).await;
        assert!(paused_err.error && paused_err.text.contains("paused"), "{paused_err:?}");

        // EmergencyStop clears lock, sends Interrupt to busy runner, and clears alert.
        let _ = drain_lines(&mut ui);
        let _ = drain_lines(&mut runner);
        let resp = h.engine.computer_control(10, "t1".into(), ComputerControlAction::EmergencyStop).unwrap();
        let Response::ComputerState(st) = resp else { panic!("expected state") };
        assert_eq!(st.holder, ComputerHolder::Idle);
        assert!(st.lock_owner.is_none());
        let runner_cmds = drain_lines(&mut runner);
        assert!(
            runner_cmds.iter().any(|c| c == &json!("interrupt")
                || c["type"] == "interrupt"
                || c.to_string().contains("interrupt")),
            "{runner_cmds:?}"
        );

        // Approve calculator, then RevokeApp removes it and drops AI lock on it.
        h.engine.computer_allow("t1", Kind::Act, "calculator", false, false);
        let act = h.run_tool("t1", "computer_act", json!({ "window": "win-calc", "action": "focus" })).await;
        assert!(!act.error, "{act:?}");
        assert!(h.engine.computer.lock.is_some());

        let resp = h
            .engine
            .computer_control(10, "t1".into(), ComputerControlAction::RevokeApp { app: "calculator".into() })
            .unwrap();
        let Response::ComputerState(st) = resp else { panic!("expected state") };
        assert!(st.approved_apps.is_empty());
        assert!(h.engine.computer.lock.is_none(), "revoking controlled app must drop AI lock");
    }

    #[tokio::test]
    async fn frame_follow_and_ack_backpressure() {
        let mut h = Harness::new();
        let mut ui = h.add_ui(10, false);

        // Start following win-calc -> triggers immediate off-loop capture.
        let resp = h.engine.computer_follow(10, "t1".into(), Some("win-calc".into()), 640, 480).unwrap();
        assert!(matches!(resp, Response::ComputerState(_)));
        assert!(h.pump_once().await);

        let frames1 = drain_lines(&mut ui);
        let frame1 = frames1
            .iter()
            .find(|v| v["notify"]["computer_frame"].is_object())
            .expect("expected initial ComputerFrame");
        let seq1 = frame1["notify"]["computer_frame"]["seq"].as_u64().unwrap();
        assert_eq!(frame1["notify"]["computer_frame"]["window"], json!("win-calc"));
        assert!(!frame1["notify"]["computer_frame"]["data"].as_str().unwrap().is_empty());

        // Deliver two more frames before ack(seq1): neither is sent; only the newest (seq3) is held.
        h.engine.deliver_computer_frame(
            "t1",
            "win-calc".into(),
            320,
            500,
            "image/png".into(),
            "frame2".into(),
        );
        h.engine.deliver_computer_frame(
            "t1",
            "win-calc".into(),
            320,
            500,
            "image/png".into(),
            "frame3".into(),
        );
        assert!(drain_lines(&mut ui).is_empty(), "unacked follower must not receive backlog frames");

        // Wrong ack is ignored.
        h.engine.computer_frame_ack(10, "t1", seq1 + 999).unwrap();
        assert!(drain_lines(&mut ui).is_empty());

        // Acking seq1 immediately delivers the latest held frame (frame3), skipping frame2!
        h.engine.computer_frame_ack(10, "t1", seq1).unwrap();
        let frames_after = drain_lines(&mut ui);
        assert_eq!(frames_after.len(), 1, "{frames_after:?}");
        assert_eq!(frames_after[0]["notify"]["computer_frame"]["data"], json!("frame3"));

        // Unfollow stops future frame delivery.
        h.engine.computer_unfollow(10, "t1").unwrap();
        h.engine.deliver_computer_frame(
            "t1",
            "win-calc".into(),
            320,
            500,
            "image/png".into(),
            "frame4".into(),
        );
        assert!(drain_lines(&mut ui).is_empty());
    }

    #[tokio::test]
    async fn remote_background_conn_refused_unless_enabled_while_emergency_stop_and_pause_always_work() {
        let mut h = Harness::new();
        let mut local_ui = h.add_ui(10, false);
        let mut remote_ui = h.add_ui(20, true);
        h.engine.settings.computer_use_remote = false;

        // Local interactive window is NEVER blocked by computer_use_remote == false.
        assert!(h.engine.computer_control(10, "t1".into(), ComputerControlAction::TakeOver).is_ok());
        let local_input = h
            .dispatch_req(
                10,
                &mut local_ui,
                Request::ComputerInput {
                    thread: "t1".into(),
                    window: "win-calc".into(),
                    input: ComputerInput::Move { x: 10, y: 10 },
                },
            )
            .await;
        assert!(local_input.get("ok").is_some(), "{local_input:?}");
        assert!(h.engine.computer_control(10, "t1".into(), ComputerControlAction::HandBack).is_ok());

        // Remote background connection is REFUSED for TakeOver, HandBack, RevokeApp, RevokeAll, Input, Sandbox Start/Stop.
        for ctrl in [
            ComputerControlAction::TakeOver,
            ComputerControlAction::HandBack,
            ComputerControlAction::RevokeApp { app: "calculator".into() },
            ComputerControlAction::RevokeAll,
        ] {
            let err = h.engine.computer_control(20, "t1".into(), ctrl).unwrap_err();
            assert_eq!(err.to_string(), REMOTE_OFF);
        }
        let err = h
            .engine
            .computer_input(
                20,
                Reply { conn: 20, id: 2, token: 0 },
                "t1".into(),
                "win-calc".into(),
                ComputerInput::Move { x: 1, y: 1 },
            )
            .unwrap_err();
        assert_eq!(err.to_string(), REMOTE_OFF);

        let err = h
            .engine
            .computer_sandbox(
                20,
                Reply { conn: 20, id: 3, token: 0 },
                ComputerSandboxAction::Start {
                    backend: "virtual_desktop".into(),
                    project_dir: None,
                    network: false,
                    read_only_project: true,
                },
            )
            .unwrap_err();
        assert_eq!(err.to_string(), REMOTE_OFF);

        // Remote Pause and EmergencyStop ALWAYS succeed as safety kill switches!
        let p = h.engine.computer_control(20, "t1".into(), ComputerControlAction::Pause).unwrap();
        assert!(matches!(p, Response::ComputerState(s) if s.holder == ComputerHolder::Paused));
        let e = h.engine.computer_control(20, "t1".into(), ComputerControlAction::EmergencyStop).unwrap();
        assert!(matches!(e, Response::ComputerState(s) if s.holder == ComputerHolder::Idle));

        // Remote Status (read-only) always succeeds.
        let st_res = h
            .dispatch_req(
                20,
                &mut remote_ui,
                Request::ComputerSandbox { sandbox: ComputerSandboxAction::Status },
            )
            .await;
        assert!(st_res.get("ok").is_some(), "{st_res:?}");

        // Turning computer_use_remote on allows remote TakeOver and Sandbox Start/Stop.
        h.engine.settings.computer_use_remote = true;
        assert!(h.engine.computer_control(20, "t1".into(), ComputerControlAction::TakeOver).is_ok());
        let sb_start = h
            .dispatch_req(
                20,
                &mut remote_ui,
                Request::ComputerSandbox {
                    sandbox: ComputerSandboxAction::Start {
                        backend: "virtual_desktop".into(),
                        project_dir: None,
                        network: false,
                        read_only_project: true,
                    },
                },
            )
            .await;
        assert_eq!(sb_start["ok"]["computer_status"]["sandbox_active"], json!(true));
        let sb_stop = h
            .dispatch_req(
                20,
                &mut remote_ui,
                Request::ComputerSandbox { sandbox: ComputerSandboxAction::Stop },
            )
            .await;
        assert_eq!(sb_stop["ok"]["computer_status"]["sandbox_active"], json!(false));
    }

    #[tokio::test]
    async fn kill_switch_auto_pauses_via_tick_and_during_act() {
        let mut h = Harness::new();
        let mut ui = h.add_ui(10, false);

        // AI acquires lock on win-calc.
        let ok = h
            .run_tool(
                "t1",
                "computer_act",
                json!({ "window": "win-calc", "action": "click_ref", "ref_id": "e1" }),
            )
            .await;
        assert!(!ok.error, "{ok:?}");
        let _ = drain_lines(&mut ui);

        // Simulate Escape kill switch -> tick immediately flips lock to Paused and broadcasts alert=false.
        h.fake.trigger_kill(KillReason::EscapePressed);
        h.engine.check_computer(Instant::now());

        let state = h.engine.computer_state_for("t1");
        assert_eq!(state.holder, ComputerHolder::Paused);
        assert!(state.paused_reason.as_deref().is_some_and(|r| r.contains("Escape")), "{state:?}");

        let notes = drain_lines(&mut ui);
        assert!(notes.iter().any(|n| n["notify"]["computer_state"]["state"]["holder"] == json!("paused")));
        assert!(notes.iter().any(|n| n["notify"]["computer_alert"]["active"] == json!(false)));

        // Subsequent tool call is refused while paused.
        let blocked =
            h.run_tool("t1", "computer_act", json!({ "window": "win-calc", "action": "focus" })).await;
        assert!(blocked.error && blocked.text.contains("paused"), "{blocked:?}");

        // Resume, trigger mouse-drift kill switch, and verify computer_act detects it and pauses!
        h.fake.clear_kill();
        h.engine.computer_control(10, "t1".into(), ComputerControlAction::HandBack).unwrap();
        h.fake.trigger_kill(KillReason::UserMovedMouse { delta_px: 75 });

        let killed =
            h.run_tool("t1", "computer_act", json!({ "window": "win-calc", "action": "focus" })).await;
        assert!(killed.error && killed.text.contains("75 px"), "{killed:?}");
        assert_eq!(h.engine.computer_state_for("t1").holder, ComputerHolder::Paused);
    }

    #[tokio::test]
    async fn sentinel_approval_card_and_never_leaks_typed_secret() {
        let mut h = Harness::new();
        let mut runner = h.add_runner("t1", 80);

        // Even in FullAuto, acting on Windows Terminal (Sentinel) triggers RunnerCommand::Ask!
        let result_slot: Arc<Mutex<Option<ToolSaid>>> = Arc::default();
        let result_slot_c = result_slot.clone();
        let secret = "top-secret-api-token-xyz";
        h.engine.computer_tool_then(
            "t1",
            "computer_act",
            &json!({ "window": "win-wt", "action": "type", "text": secret }),
            Box::new(move |_engine, said| {
                *result_slot_c.lock().unwrap() = Some(said);
            }),
        );
        // Resolve window off-loop -> triggers RunnerCommand::Ask.
        assert!(h.pump_once().await);

        let cmds = drain_lines(&mut runner);
        assert_eq!(cmds.len(), 1, "{cmds:?}");
        let ask = &cmds[0]["ask"];
        let ask_id = ask["id"].as_str().unwrap().to_string();
        assert!(Engine::is_computer_question(&ask_id));
        let summary = ask["summary"].as_str().unwrap();
        assert!(summary.contains("High-privilege app"), "{summary}");
        assert!(!summary.contains(secret), "typed secret must never appear in Ask summary");
        assert!(!ask["detail"].to_string().contains(secret), "typed secret must never appear in Ask detail");
        assert_eq!(ask["detail"]["high_privilege"], json!(true));

        // Answer AllowSession on Sentinel -> must NOT set act_everywhere, only allow "wt".
        h.engine.on_runner_message(
            80,
            "t1",
            RunnerMessage::Answered { id: ask_id, decision: ApprovalDecision::AllowSession },
        );
        assert!(h.pump_once().await);

        let said = result_slot.lock().unwrap().take().expect("tool should finish after approval");
        assert!(!said.error, "{said:?}");
        assert!(!said.text.contains(secret), "typed secret must never appear in tool output");
        let st = h.engine.computer_state_for("t1");
        assert!(st.last_action.as_deref().is_some_and(|s| !s.contains(secret)), "{st:?}");
        let allowed = h.engine.computer_allowed("t1");
        assert!(!allowed.act_everywhere, "AllowSession on Sentinel must never set act_everywhere");
        assert!(allowed.act.contains("wt"));
    }

    #[tokio::test]
    async fn all_tools_shot_capping_and_thread_deletion_cleanup() {
        let mut h = Harness::new();
        h.engine.settings.computer_use_mode = ComputerMode::VirtualDesktop;

        // 1. computer_windows excludes permanently excluded windows and wraps titles.
        let wins = h.run_tool("t1", "computer_windows", json!({})).await;
        assert!(!wins.error, "{wins:?}");
        assert!(wins.text.contains("win-calc"));
        assert!(wins.text.contains("--- begin computer-window-"));
        assert!(!wins.text.contains("win-1pass"));
        assert!(!wins.text.contains("win-octet"));

        // 2. computer_snapshot wraps accessibility text.
        let snap =
            h.run_tool("t1", "computer_snapshot", json!({ "window": "win-calc", "screenshot": true })).await;
        assert!(!snap.error, "{snap:?}");
        assert!(snap.text.contains("Seven") && snap.text.contains("saved at"), "{snap:?}");

        // 3. computer_screenshot + coordinate click on fallback-only win-canvas.
        let shot = h
            .run_tool("t1", "computer_screenshot", json!({ "window": "win-canvas", "max_width": 800 }))
            .await;
        assert!(!shot.error, "{shot:?}");
        assert!(shot.text.contains("800 × 480"), "{shot:?}");

        let click = h
            .run_tool(
                "t1",
                "computer_act",
                json!({ "window": "win-canvas", "action": "click", "x": 400, "y": 240 }),
            )
            .await;
        assert!(!click.error, "{click:?}");
        assert!(matches!(
            h.fake.recorded_actions().last(),
            Some((w, Action::Click { x: 400, y: 240, .. })) if w == "win-canvas"
        ));

        // 4. computer_wait matches immediately when text is already present.
        let waited = h
            .run_tool(
                "t1",
                "computer_wait",
                json!({ "window": "win-calc", "contains": "Seven", "seconds": 2 }),
            )
            .await;
        assert!(!waited.error && waited.text.contains("Condition matched"), "{waited:?}");

        // 5. computer_launch defaults `isolated` from ComputerMode::VirtualDesktop.
        let launched =
            h.run_tool("t1", "computer_launch", json!({ "app": "notepad", "args": ["--new"] })).await;
        assert!(!launched.error, "{launched:?}");
        assert!(launched.text.contains("virtual_desktop: true"), "{launched:?}");

        // 6. Screenshot capping keeps at most 20 PNG files.
        let shots_dir = h.engine.paths.computer_shots_dir("t1");
        for i in 0..25u64 {
            write_and_prune_shot(&shots_dir, 100 + i, b"\x89PNG\r\n\x1a\n").unwrap();
        }
        let png_count = std::fs::read_dir(&shots_dir)
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "png"))
            .count();
        assert_eq!(png_count, SHOTS_KEPT);

        // 7. Thread deletion removes computer_shots_dir and computer-allowed.json.
        h.engine.computer_allow("t1", Kind::Act, "calculator", false, false);
        let allowed_file = h.engine.paths.computer_allowed_file("t1");
        assert!(allowed_file.is_file());
        h.engine.computer_thread_deleted("t1");
        assert!(!shots_dir.exists());
        assert!(!allowed_file.exists());
        assert!(h.engine.computer.lock.is_none());

        // 8. Guards: disabled & idle thread refuse cleanly.
        h.engine.threads.get_mut("t2").unwrap().meta.status = ThreadStatus::Idle;
        let idle_err = h.run_tool("t2", "computer_windows", json!({})).await;
        assert!(idle_err.error && idle_err.text == NOT_WORKING, "{idle_err:?}");

        h.engine.threads.get_mut("t2").unwrap().meta.status = ThreadStatus::Running;
        h.engine.settings.computer_use = false;
        let off_err = h.run_tool("t2", "computer_windows", json!({})).await;
        assert!(off_err.error && off_err.text == DISABLED_FOR_AI, "{off_err:?}");
    }

    #[test]
    fn format_window_line_handles_normal_and_minimized_windows() {
        let normal = WindowInfo {
            id: "win-calc".into(),
            app: "calculator".into(),
            exe: "calc.exe".into(),
            title: "Calculator".into(),
            pid: 100,
            bounds: octet_computer::Rect { x: 120, y: 80, width: 400, height: 600 },
            focused: true,
            minimized: false,
            virtual_desktop: false,
            scale_milli: 1000,
        };
        assert_eq!(
            format_window_line(&normal, true, false),
            "- id=win-calc | app=calculator | title=\"Calculator\" | 400x600 at (120, 80) [focused, approved]"
        );

        let sentinel = WindowInfo { focused: false, ..normal.clone() };
        assert_eq!(
            format_window_line(&sentinel, false, true),
            "- id=win-calc | app=calculator | title=\"Calculator\" | 400x600 at (120, 80) [high-privilege]"
        );

        let min_win32 = WindowInfo {
            id: "win-min".into(),
            app: "notepad".into(),
            exe: "notepad.exe".into(),
            title: "Notes".into(),
            pid: 200,
            bounds: octet_computer::Rect { x: -32000, y: -32000, width: 160, height: 28 },
            focused: false,
            minimized: true,
            virtual_desktop: false,
            scale_milli: 1000,
        };
        let min_win32_line = format_window_line(&min_win32, true, false);
        assert_eq!(
            min_win32_line,
            "- id=win-min | app=notepad | title=\"Notes\" | minimized (use focus action to restore) [approved]"
        );
        assert!(!min_win32_line.contains("-32000"));
        assert!(!min_win32_line.contains("[minimized]"));

        let min_zero = WindowInfo {
            bounds: octet_computer::Rect { x: 0, y: 0, width: 0, height: 0 },
            virtual_desktop: true,
            ..min_win32
        };
        let min_zero_line = format_window_line(&min_zero, false, true);
        assert_eq!(
            min_zero_line,
            "- id=win-min | app=notepad | title=\"Notes\" | minimized (use focus action to restore) [virtual_desktop, high-privilege]"
        );
        assert!(!min_zero_line.contains("0x0 at (0, 0)"));
        assert!(!min_zero_line.contains("[minimized"));
    }

    #[test]
    fn split_key_chord_splits_combined_shortcuts_and_preserves_explicit_or_plain_keys() {
        assert_eq!(split_key_chord("ctrl+l".into(), vec![]), ("l".to_string(), vec!["ctrl".to_string()]));
        assert_eq!(
            split_key_chord("Ctrl+Shift+T".into(), vec![]),
            ("T".to_string(), vec!["Ctrl".to_string(), "Shift".to_string()])
        );
        assert_eq!(split_key_chord("ctrl++".into(), vec![]), ("+".to_string(), vec!["ctrl".to_string()]));
        assert_eq!(split_key_chord("+".into(), vec![]), ("+".to_string(), Vec::<String>::new()));
        assert_eq!(
            split_key_chord("ctrl+l".into(), vec!["alt".to_string()]),
            ("ctrl+l".to_string(), vec!["alt".to_string()])
        );
        assert_eq!(split_key_chord("Enter".into(), vec![]), ("Enter".to_string(), Vec::<String>::new()));

        let parsed = parse_action(&json!({ "action": "key", "key": "ctrl+shift+n" })).unwrap();
        assert_eq!(parsed, Action::Key { key: "n".into(), modifiers: vec!["ctrl".into(), "shift".into()] });
    }

    #[tokio::test]
    async fn computer_wait_matches_contains_case_insensitively() {
        let mut h = Harness::new();
        let res = h
            .run_tool(
                "t1",
                "computer_wait",
                json!({ "window": "win-calc", "contains": "CALCULATOR", "seconds": 1 }),
            )
            .await;
        assert!(!res.error, "{res:?}");
        assert!(res.text.starts_with("Condition matched."), "{res:?}");
    }
}
