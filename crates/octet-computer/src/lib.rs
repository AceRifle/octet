//! Cross-platform hybrid Computer Use driver layer for Octet.
//!
//! Operates in three layers:
//! 1. Accessibility Tree inspection and semantic actions (zero cursor movement
//!    when supported by the target application).
//! 2. Window-scoped PNG screenshots (downscaled to `max_width`) with
//!    bounds-validated coordinate and keyboard input fallback.
//! 3. Isolated virtual desktops (`CreateDesktopW` on Windows, private `Xvfb` on
//!    Linux) and optional sandbox launchers (Windows Sandbox `.wsb`, hardened
//!    Docker desktop containers).

pub mod fake;
pub mod image;
pub mod policy;
pub mod safety;
pub mod sandbox;

mod platform;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;

fn default_scale_milli() -> u32 {
    1000
}

fn default_click_count() -> u8 {
    1
}

/// Screen or window-local rectangle in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Summary of an open desktop window.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub id: String,
    pub app: String,
    pub exe: String,
    pub title: String,
    pub pid: u32,
    pub bounds: Rect,
    #[serde(default)]
    pub focused: bool,
    #[serde(default)]
    pub minimized: bool,
    #[serde(default)]
    pub virtual_desktop: bool,
    #[serde(default = "default_scale_milli")]
    pub scale_milli: u32,
}

/// One node in a window's accessibility tree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiNode {
    pub ref_id: String,
    pub role: String,
    pub name: String,
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub checked: Option<bool>,
    #[serde(default)]
    pub focused: bool,
    #[serde(default)]
    pub bounds: Option<Rect>,
    #[serde(default)]
    pub actions: Vec<String>,
}

/// How a window snapshot was produced.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapshotSource {
    Accessibility,
    FallbackOnly,
}

/// Snapshot of a window's controls and readable text summary.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowSnapshot {
    pub window: WindowInfo,
    #[serde(default)]
    pub nodes: Vec<UiNode>,
    #[serde(default)]
    pub text_summary: String,
    #[serde(default)]
    pub truncated: bool,
    pub source: SnapshotSource,
}

/// Window-scoped PNG image captured and optionally downscaled.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapturedImage {
    pub width: u32,
    pub height: u32,
    pub orig_width: u32,
    pub orig_height: u32,
    pub mime: String,
    pub png_bytes: Vec<u8>,
}

/// Mouse button for coordinate fallback actions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    #[default]
    Left,
    Right,
    Middle,
}

/// Action performed against an approved desktop window.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Action {
    // Semantic accessibility actions (zero cursor movement when supported).
    ClickRef {
        ref_id: String,
    },
    SetValue {
        ref_id: String,
        text: String,
    },
    ToggleRef {
        ref_id: String,
    },
    SelectRef {
        ref_id: String,
    },
    Focus,
    // Coordinate and keyboard fallback (coordinates relative to the captured
    // image width x height, automatically scaled to the window's real pixels).
    Click {
        x: i32,
        y: i32,
        #[serde(default)]
        button: MouseButton,
        #[serde(default = "default_click_count")]
        count: u8,
    },
    Move {
        x: i32,
        y: i32,
    },
    Drag {
        from_x: i32,
        from_y: i32,
        to_x: i32,
        to_y: i32,
        #[serde(default)]
        button: MouseButton,
    },
    Scroll {
        x: i32,
        y: i32,
        dx: i32,
        dy: i32,
    },
    Type {
        text: String,
    },
    Key {
        key: String,
        #[serde(default)]
        modifiers: Vec<String>,
    },
}

/// Result of executing a single desktop action.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionOutcome {
    pub summary: String,
    #[serde(default)]
    pub used_accessibility: bool,
    #[serde(default)]
    pub settled_ms: u64,
}

/// Summary of a physical or combined virtual display/monitor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayInfo {
    pub id: String,
    pub name: String,
    pub bounds: Rect,
    #[serde(default)]
    pub primary: bool,
    #[serde(default = "default_scale_milli")]
    pub scale_milli: u32,
}

/// Whole-screen PNG capture along with display bounds and mask count.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenCapture {
    pub display: DisplayInfo,
    pub image: CapturedImage,
    #[serde(default)]
    pub masked_windows: usize,
}

/// Snapshot of what lies at a screen point (or currently holds keyboard focus),
/// used before whole-screen input to enforce exclusions and danger prompts.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PointTarget {
    #[serde(default)]
    pub window: Option<WindowInfo>,
    #[serde(default)]
    pub elevated: bool,
    #[serde(default)]
    pub secure_prompt: bool,
    #[serde(default)]
    pub control_role: Option<String>,
    #[serde(default)]
    pub control_name: Option<String>,
    #[serde(default)]
    pub is_password_field: bool,
}

/// Reason a live Computer Use step was immediately stopped by the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum KillReason {
    EscapePressed,
    UserMovedMouse { delta_px: i32 },
    UserInput,
}

/// Request to launch an application, optionally inside an isolated desktop.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchRequest {
    pub app: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub cwd: Option<PathBuf>,
    #[serde(default)]
    pub isolated: bool,
}

/// Result of launching an application.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchResult {
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(default)]
    pub window_id: Option<String>,
    #[serde(default)]
    pub virtual_desktop: bool,
    #[serde(default)]
    pub note: String,
}

/// Capabilities and readiness report for the host OS.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformCapabilities {
    pub os: String,
    #[serde(default)]
    pub accessibility_ready: bool,
    #[serde(default)]
    pub screen_capture_ready: bool,
    #[serde(default)]
    pub input_ready: bool,
    #[serde(default)]
    pub virtual_desktop_ready: bool,
    #[serde(default)]
    pub sandbox_backends: Vec<String>,
    #[serde(default)]
    pub missing_tools: Vec<String>,
    #[serde(default)]
    pub permissions_hint: Option<String>,
}

/// Isolated desktop / sandbox environment backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxBackend {
    VirtualDesktop,
    WindowsSandbox,
    DockerDesktop,
}

/// Configuration for starting an isolated sandbox environment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxLaunch {
    pub backend: SandboxBackend,
    #[serde(default)]
    pub project_dir: Option<PathBuf>,
    #[serde(default)]
    pub network: bool,
    #[serde(default)]
    pub read_only_project: bool,
}

/// Current state of the driver's active sandbox or virtual desktop.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxState {
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub backend: Option<SandboxBackend>,
    #[serde(default)]
    pub display: Option<String>,
    #[serde(default)]
    pub note: String,
}

/// Abstract platform driver for desktop inspection, screenshots, and actions.
pub trait Driver: Send + Sync {
    fn capabilities(&self) -> PlatformCapabilities;
    fn list_displays(&self) -> Result<Vec<DisplayInfo>>;
    fn list_windows(&self, include_virtual: bool) -> Result<Vec<WindowInfo>>;
    fn snapshot(&self, window_id: &str, max_nodes: usize) -> Result<WindowSnapshot>;
    fn screenshot(&self, window_id: &str, max_width: u32) -> Result<CapturedImage>;
    fn screenshot_screen(
        &self,
        display: Option<&str>,
        max_width: u32,
        excluded_pids: &[u32],
        extra_excluded_apps: &[String],
    ) -> Result<ScreenCapture>;
    fn inspect_screen_target(&self, screen_point: Option<(i32, i32)>) -> PointTarget;
    fn act(
        &self,
        window_id: &str,
        action: &Action,
        excluded_pids: &[u32],
        extra_excluded_apps: &[String],
    ) -> Result<ActionOutcome>;
    fn act_screen(
        &self,
        display: Option<&str>,
        action: &Action,
        excluded_pids: &[u32],
        extra_excluded_apps: &[String],
    ) -> Result<ActionOutcome>;
    fn launch(&self, req: &LaunchRequest) -> Result<LaunchResult>;
    fn check_kill_switch(&self, expected_cursor: Option<(i32, i32)>) -> Option<KillReason>;
    fn begin_input_monitor(&self) {}
    fn end_input_monitor(&self) {}
    fn sandbox_state(&self) -> SandboxState;
    fn sandbox_start(&self, req: &SandboxLaunch) -> Result<SandboxState>;
    fn sandbox_stop(&self) -> Result<SandboxState>;
}

/// Construct the default driver for this process.
///
/// In debug builds, `OCTET_COMPUTER_DRIVER=fake` selects the deterministic
/// in-memory `FakeDriver` so tests never touch the live desktop. Release builds
/// always use the real OS driver.
pub fn default_driver(own_pids: Vec<u32>) -> Arc<dyn Driver> {
    #[cfg(debug_assertions)]
    {
        if std::env::var("OCTET_COMPUTER_DRIVER").ok().as_deref() == Some("fake") {
            return Arc::new(fake::FakeDriver::new(own_pids));
        }
    }
    platform::real_driver(own_pids)
}

const MAX_SUMMARY_FIELD_CHARS: usize = 160;
const MAX_SUMMARY_BYTES: usize = 32 * 1024;

fn format_summary_text(raw: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(raw.len().min(max_chars.saturating_mul(4)));
    let mut count = 0usize;
    let mut prev_cr = false;
    let mut shortened = false;
    for ch in raw.chars() {
        let mapped = if ch == '\r' {
            prev_cr = true;
            ' '
        } else if ch == '\n' {
            if prev_cr {
                prev_cr = false;
                continue;
            }
            ' '
        } else {
            prev_cr = false;
            ch
        };
        if count >= max_chars {
            shortened = true;
            break;
        }
        out.push(mapped);
        count += 1;
    }
    if shortened {
        out.push('…');
    }
    out
}

/// Build a compact, human-readable summary of a window snapshot.
pub(crate) fn summarize_snapshot(
    window: &WindowInfo,
    nodes: &[UiNode],
    source: SnapshotSource,
    truncated: bool,
) -> String {
    if source == SnapshotSource::FallbackOnly || nodes.is_empty() {
        return format!(
            "{} ({}): no accessibility controls exposed; use screenshot and coordinate actions.",
            window.title, window.app
        );
    }
    let header = format!("{} ({}) — {} controls", window.title, window.app, nodes.len());
    let mut total_bytes = header.len();
    let mut lines = Vec::with_capacity(nodes.len().min(64) + 2);
    lines.push(header);
    let mut omitted = false;
    for node in nodes {
        let mut line = format!("[{}] {}", node.ref_id, node.role);
        if !node.name.is_empty() {
            let name = format_summary_text(&node.name, MAX_SUMMARY_FIELD_CHARS);
            line.push(' ');
            line.push('"');
            line.push_str(&name);
            line.push('"');
        }
        if let Some(val) = &node.value {
            if !val.is_empty() {
                let val = format_summary_text(val, MAX_SUMMARY_FIELD_CHARS);
                line.push_str(" = ");
                line.push('"');
                line.push_str(&val);
                line.push('"');
            }
        }
        if let Some(checked) = node.checked {
            line.push_str(if checked { " [checked]" } else { " [unchecked]" });
        }
        if node.focused {
            line.push_str(" [focused]");
        }
        if !node.enabled {
            line.push_str(" (disabled)");
        }
        if total_bytes + 1 + line.len() > MAX_SUMMARY_BYTES {
            omitted = true;
            break;
        }
        total_bytes += 1 + line.len();
        lines.push(line);
    }
    if truncated || omitted {
        lines.push("… (more controls omitted)".to_string());
    }
    lines.join("\n")
}

/// Return `Some(raw)` iff `raw` contains non-whitespace characters.
#[allow(dead_code)]
pub(crate) fn non_empty_value(raw: String) -> Option<String> {
    if raw.trim().is_empty() {
        None
    } else {
        Some(raw)
    }
}

/// Structural/generic container roles that carry no useful identity on their
/// own when unnamed, valueless, unchecked, and unfocused. Browsers such as
/// Firefox frequently expose InvokePattern or ValuePattern on empty layout
/// wrappers (`control`, `group`, `pane`, etc.), which would otherwise crowd
/// out real controls in snapshots.
#[allow(dead_code)]
fn is_structural_container_role(role: &str) -> bool {
    matches!(
        role,
        "control"
            | "group"
            | "pane"
            | "window"
            | "titlebar"
            | "document"
            | "toolbar"
            | "menu"
            | "menubar"
            | "statusbar"
            | "tab"
            | "list"
            | "tree"
            | "table"
            | "scrollbar"
            | "scrollarea"
            | "splitgroup"
            | "layoutarea"
            | "layoutitem"
            | "webarea"
            | "image"
            | "header"
            | "text"
            | "statictext"
    )
}

/// Determine whether an accessibility node carries meaningful information or
/// supports interaction and should be included in a snapshot.
#[allow(dead_code)]
pub(crate) fn is_meaningful_ui_node(
    role: &str,
    name: &str,
    value: Option<&str>,
    checked: Option<bool>,
    actions: &[String],
    focused: bool,
) -> bool {
    if !name.trim().is_empty() || value.is_some_and(|v| !v.trim().is_empty()) || checked.is_some() || focused
    {
        return true;
    }
    !actions.is_empty() && !is_structural_container_role(role)
}

#[allow(dead_code)]
fn pick_preferred_window<'a>(candidates: impl Iterator<Item = &'a WindowInfo>) -> Option<&'a WindowInfo> {
    let mut best: Option<&'a WindowInfo> = None;
    for w in candidates {
        let replace = match best {
            None => true,
            Some(cur) => (w.focused, !w.minimized) > (cur.focused, !cur.minimized),
        };
        if replace {
            best = Some(w);
        }
    }
    best
}

/// Find a brand-new window created by launching `expected_app` (priorities 1–3).
#[allow(dead_code)]
pub(crate) fn find_new_launched_window<'a>(
    before: &[WindowInfo],
    after: &'a [WindowInfo],
    launched_pid: Option<u32>,
    expected_app: &str,
    isolated: bool,
) -> Option<&'a WindowInfo> {
    let before_ids: std::collections::HashSet<&str> = before.iter().map(|w| w.id.as_str()).collect();
    let expected_norm = crate::policy::normalize_app_name(expected_app, expected_app);

    let new_candidates =
        || after.iter().filter(|w| w.virtual_desktop == isolated && !before_ids.contains(w.id.as_str()));

    if let Some(pid) = launched_pid {
        if let Some(win) = pick_preferred_window(new_candidates().filter(|w| w.pid == pid)) {
            return Some(win);
        }
    }

    if !expected_norm.is_empty() {
        if let Some(win) = pick_preferred_window(
            new_candidates().filter(|w| crate::policy::normalize_app_name(&w.app, &w.exe) == expected_norm),
        ) {
            return Some(win);
        }
    }

    pick_preferred_window(new_candidates())
}

/// Whether launch arguments explicitly ask a single-instance app (such as
/// Firefox, Chrome, or Edge) to open a brand-new window rather than reuse an
/// already-open window.
#[allow(dead_code)]
pub(crate) fn args_request_new_window(args: &[String]) -> bool {
    args.iter().any(|arg| {
        let lower = arg.trim().to_ascii_lowercase();
        matches!(
            lower.as_str(),
            "--new-window"
                | "-new-window"
                | "--private-window"
                | "-private-window"
                | "--incognito"
                | "--inprivate"
                | "-n"
        ) || lower.starts_with("--new-window=")
    })
}

/// Match the window resulting from launching `expected_app`, falling back to an
/// already-open window for single-instance apps (priorities 1–4).
#[allow(dead_code)]
pub(crate) fn select_launched_window<'a>(
    before: &[WindowInfo],
    after: &'a [WindowInfo],
    launched_pid: Option<u32>,
    expected_app: &str,
    isolated: bool,
) -> Option<&'a WindowInfo> {
    if let Some(win) = find_new_launched_window(before, after, launched_pid, expected_app, isolated) {
        return Some(win);
    }

    let expected_norm = crate::policy::normalize_app_name(expected_app, expected_app);
    if !expected_norm.is_empty() {
        if let Some(win) = pick_preferred_window(after.iter().filter(|w| {
            w.virtual_desktop == isolated
                && crate::policy::normalize_app_name(&w.app, &w.exe) == expected_norm
        })) {
            return Some(win);
        }
        return pick_preferred_window(after.iter().filter(|w| {
            w.virtual_desktop == isolated
                && w.app.eq_ignore_ascii_case("ApplicationFrameHost")
                && w.title.to_ascii_lowercase().contains(&expected_norm)
        }));
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_models_round_trip_through_json() {
        let actions = vec![
            Action::ClickRef { ref_id: "e1".into() },
            Action::SetValue { ref_id: "e3".into(), text: "hello".into() },
            Action::ToggleRef { ref_id: "e4".into() },
            Action::SelectRef { ref_id: "e5".into() },
            Action::Focus,
            Action::Click { x: 12, y: 34, button: MouseButton::Right, count: 2 },
            Action::Move { x: 1, y: 2 },
            Action::Drag { from_x: 1, from_y: 2, to_x: 30, to_y: 40, button: MouseButton::Left },
            Action::Scroll { x: 50, y: 60, dx: 0, dy: -3 },
            Action::Type { text: "abc".into() },
            Action::Key { key: "enter".into(), modifiers: vec!["ctrl".into()] },
        ];
        for action in actions {
            let json = serde_json::to_string(&action).unwrap();
            let decoded: Action = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded, action);
        }

        let kill = KillReason::UserMovedMouse { delta_px: 55 };
        assert_eq!(serde_json::from_str::<KillReason>(&serde_json::to_string(&kill).unwrap()).unwrap(), kill);

        let sandbox = SandboxLaunch {
            backend: SandboxBackend::WindowsSandbox,
            project_dir: Some(PathBuf::from("demo")),
            network: false,
            read_only_project: true,
        };
        assert_eq!(
            serde_json::from_str::<SandboxLaunch>(&serde_json::to_string(&sandbox).unwrap()).unwrap(),
            sandbox
        );

        // Verify #[serde(default)] compatibility when optional fields are omitted.
        let minimal_win: WindowInfo = serde_json::from_str(
            r#"{"id":"w1","app":"calc","exe":"calc.exe","title":"Calc","pid":1,"bounds":{"x":0,"y":0,"width":10,"height":10}}"#,
        )
        .unwrap();
        assert_eq!(minimal_win.scale_milli, 1000);
        assert!(!minimal_win.focused);
        assert!(!minimal_win.virtual_desktop);
    }

    fn test_window(
        id: &str,
        app: &str,
        exe: &str,
        pid: u32,
        focused: bool,
        minimized: bool,
        virtual_desktop: bool,
    ) -> WindowInfo {
        WindowInfo {
            id: id.to_string(),
            app: app.to_string(),
            exe: exe.to_string(),
            title: format!("{app} window"),
            pid,
            bounds: Rect { x: 0, y: 0, width: 800, height: 600 },
            focused,
            minimized,
            virtual_desktop,
            scale_milli: 1000,
        }
    }

    #[test]
    fn summarize_snapshot_renders_more_than_32_nodes_and_marks_focused() {
        let win = test_window("w1", "firefox", "firefox.exe", 100, true, false, false);
        let nodes: Vec<UiNode> = (1..=60)
            .map(|i| UiNode {
                ref_id: format!("e{i}"),
                role: "button".to_string(),
                name: if i == 42 {
                    format!("Search\r\nBox {}", "x".repeat(200))
                } else {
                    format!("Control {i}")
                },
                value: if i == 42 { Some("line1\nline2".to_string()) } else { None },
                enabled: i != 50,
                checked: if i == 10 { Some(true) } else { None },
                focused: i == 42,
                bounds: None,
                actions: vec!["click".to_string()],
            })
            .collect();

        let summary = summarize_snapshot(&win, &nodes, SnapshotSource::Accessibility, false);
        for i in 1..=60 {
            assert!(summary.contains(&format!("[e{i}]")), "missing [e{i}] in summary");
        }
        assert!(!summary.contains("more controls omitted"));

        let focused_line = summary.lines().find(|l| l.starts_with("[e42]")).expect("missing [e42] line");
        assert!(focused_line.contains("[focused]"));
        assert!(focused_line.contains("Search Box "));
        assert!(focused_line.contains("…\""));
        assert!(focused_line.contains("= \"line1 line2\""));
        assert!(!focused_line.contains('\r'));

        let truncated_summary = summarize_snapshot(&win, &nodes, SnapshotSource::Accessibility, true);
        assert!(truncated_summary.contains("… (more controls omitted)"));

        // Verify overall byte safety cap stops cleanly and marks omitted.
        let huge_nodes: Vec<UiNode> = (1..=500)
            .map(|i| UiNode {
                ref_id: format!("e{i}"),
                role: "edit".to_string(),
                name: "a".repeat(160),
                value: Some("b".repeat(160)),
                enabled: true,
                checked: None,
                focused: false,
                bounds: None,
                actions: vec!["set_value".to_string()],
            })
            .collect();
        let capped = summarize_snapshot(&win, &huge_nodes, SnapshotSource::Accessibility, false);
        assert!(capped.contains("… (more controls omitted)"));
        assert!(capped.len() <= MAX_SUMMARY_BYTES + 64);
    }

    #[test]
    fn is_meaningful_ui_node_prunes_empty_value_and_structural_container_placeholders() {
        assert_eq!(non_empty_value(String::new()), None);
        assert_eq!(non_empty_value("   \t\r\n  ".to_string()), None);
        assert_eq!(non_empty_value("hello".to_string()), Some("hello".to_string()));

        let empty_val = non_empty_value(String::new());
        let ws_val = non_empty_value("   ".to_string());
        assert!(!is_meaningful_ui_node("control", "", empty_val.as_deref(), None, &[], false));
        assert!(!is_meaningful_ui_node("control", "   ", ws_val.as_deref(), None, &[], false));
        assert!(!is_meaningful_ui_node("group", "", Some("   "), None, &[], false));

        // Bare structural/generic containers (e.g. Firefox empty XUL/DOM wrappers)
        // are pruned even if the app exposes InvokePattern or ValuePattern on them.
        let click = vec!["click".to_string()];
        let set_val = vec!["set_value".to_string()];
        for role in
            ["control", "group", "pane", "toolbar", "menu", "tab", "list", "image", "document", "text"]
        {
            assert!(!is_meaningful_ui_node(role, "", None, None, &click, false), "bare {role} with click");
            assert!(
                !is_meaningful_ui_node(role, "   ", Some("  "), None, &set_val, false),
                "bare {role} with set_value"
            );
        }
        assert!(args_request_new_window(&["--new-window".into(), "https://example.com".into()]));
        assert!(args_request_new_window(&["-new-window".into()]));
        assert!(!args_request_new_window(&["https://example.com".into()]));

        // Named, valued, or focused containers are still kept.
        assert!(is_meaningful_ui_node("toolbar", "Navigation", None, None, &[], false));
        assert!(is_meaningful_ui_node(
            "control",
            "",
            Some("Google News — Mozilla Firefox"),
            None,
            &[],
            false
        ));
        assert!(is_meaningful_ui_node("document", "", None, None, &[], true));

        // Interactive leaf controls without text/value are still kept when actionable.
        assert!(is_meaningful_ui_node("edit", "", None, None, &set_val, false));
        assert!(is_meaningful_ui_node("button", "", None, None, &click, false));
        assert!(is_meaningful_ui_node("combobox", "", None, None, &set_val, false));
        // Named control is kept.
        assert!(is_meaningful_ui_node("button", "Submit", None, None, &[], false));
        // Non-empty value is kept.
        assert!(is_meaningful_ui_node("edit", "", Some("42"), None, &[], false));
        // Checked/unchecked box is kept.
        assert!(is_meaningful_ui_node("checkbox", "", None, Some(false), &[], false));
        // Focused control is kept.
        assert!(is_meaningful_ui_node("edit", "", None, None, &[], true));
    }

    #[test]
    fn select_launched_window_handles_new_pid_single_instance_and_isolated() {
        let existing_ff = test_window(
            "w_ff",
            "firefox",
            r"C:\Program Files\Mozilla Firefox\firefox.exe",
            200,
            false,
            false,
            false,
        );
        let existing_note = test_window("w_note", "notepad", "notepad.exe", 300, false, false, false);
        let before = vec![existing_ff.clone(), existing_note.clone()];

        // Priority 1: new window with exact launched PID.
        let new_pid_win = test_window("w_new_pid", "other", "other.exe", 456, false, false, false);
        let new_app_win = test_window("w_new_app", "firefox", "firefox.exe", 200, true, false, false);
        let after_p1 = vec![existing_ff.clone(), new_app_win.clone(), new_pid_win.clone()];
        let picked = select_launched_window(&before, &after_p1, Some(456), "firefox.exe", false).unwrap();
        assert_eq!(picked.id, "w_new_pid");

        // Priority 2: new window matching expected_app under existing PID (single-instance app opening a new window).
        let unrelated_new = test_window("w_other", "spotify", "spotify.exe", 999, true, false, false);
        let after_p2 = vec![existing_ff.clone(), unrelated_new.clone(), new_app_win.clone()];
        let picked = select_launched_window(
            &before,
            &after_p2,
            Some(777),
            r"C:\Program Files\Mozilla Firefox\firefox.exe",
            false,
        )
        .unwrap();
        assert_eq!(picked.id, "w_new_app");

        // Priority 3: UWP launcher stub (e.g. calc.exe spawning CalculatorApp.exe with different PID & name).
        let uwp_calc = test_window("w_calc", "CalculatorApp", "CalculatorApp.exe", 888, true, false, false);
        let after_p3 = vec![existing_ff.clone(), existing_note.clone(), uwp_calc.clone()];
        let picked = select_launched_window(&before, &after_p3, Some(777), "calc.exe", false).unwrap();
        assert_eq!(picked.id, "w_calc");

        // Priority 4: already-open single-instance window reuse when no new window appeared.
        assert!(find_new_launched_window(&before, &before, Some(777), "firefox", false).is_none());
        let picked = select_launched_window(&before, &before, Some(777), "firefox", false).unwrap();
        assert_eq!(picked.id, "w_ff");

        // Isolated mode ignores non-virtual windows and only matches virtual_desktop == true.
        assert!(select_launched_window(&before, &after_p1, Some(456), "firefox", true).is_none());
        let isolated_win = test_window("w_iso", "notepad", "notepad.exe", 555, false, false, true);
        let after_iso = vec![existing_ff, existing_note, isolated_win];
        let picked = select_launched_window(&before, &after_iso, Some(555), "notepad", true).unwrap();
        assert_eq!(picked.id, "w_iso");
    }
}
