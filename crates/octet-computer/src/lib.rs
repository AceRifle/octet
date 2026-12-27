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

/// Reason a live Computer Use step was immediately stopped by the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum KillReason {
    EscapePressed,
    UserMovedMouse { delta_px: i32 },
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
    fn list_windows(&self, include_virtual: bool) -> Result<Vec<WindowInfo>>;
    fn snapshot(&self, window_id: &str, max_nodes: usize) -> Result<WindowSnapshot>;
    fn screenshot(&self, window_id: &str, max_width: u32) -> Result<CapturedImage>;
    fn act(
        &self,
        window_id: &str,
        action: &Action,
        excluded_pids: &[u32],
        extra_excluded_apps: &[String],
    ) -> Result<ActionOutcome>;
    fn launch(&self, req: &LaunchRequest) -> Result<LaunchResult>;
    fn check_kill_switch(&self, expected_cursor: Option<(i32, i32)>) -> Option<KillReason>;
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
    let mut lines = Vec::with_capacity(nodes.len().min(32) + 2);
    lines.push(format!("{} ({}) — {} controls", window.title, window.app, nodes.len()));
    for node in nodes.iter().take(32) {
        let mut line = format!("[{}] {}", node.ref_id, node.role);
        if !node.name.is_empty() {
            line.push(' ');
            line.push('"');
            line.push_str(&node.name);
            line.push('"');
        }
        if let Some(val) = &node.value {
            if !val.is_empty() {
                line.push_str(" = ");
                line.push('"');
                line.push_str(val);
                line.push('"');
            }
        }
        if let Some(checked) = node.checked {
            line.push_str(if checked { " [checked]" } else { " [unchecked]" });
        }
        if !node.enabled {
            line.push_str(" (disabled)");
        }
        lines.push(line);
    }
    if truncated || nodes.len() > 32 {
        lines.push("… (more controls omitted)".to_string());
    }
    lines.join("\n")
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
}
