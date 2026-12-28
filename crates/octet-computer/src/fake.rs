//! Deterministic in-memory desktop simulation (`FakeDriver`) for unit and
//! integration tests.

use crate::image::{encode_rgba_png, mask_rgba_rects};
use crate::policy::{
    is_app_permanently_excluded, is_os_security_prompt, is_permanently_excluded, normalize_app_name,
    scale_coordinates, should_mask_in_screenshot,
};
use crate::sandbox::{build_docker_desktop_args, build_windows_sandbox_wsb};
use crate::{
    summarize_snapshot, Action, ActionOutcome, CapturedImage, DisplayInfo, Driver, KillReason, LaunchRequest,
    LaunchResult, PlatformCapabilities, PointTarget, Rect, SandboxBackend, SandboxLaunch, SandboxState,
    ScreenCapture, SnapshotSource, UiNode, WindowInfo, WindowSnapshot,
};
use anyhow::{bail, Result};
use std::collections::HashMap;
use std::sync::Mutex;

const KILL_DRIFT_PX: i32 = 40;

#[derive(Clone, Debug)]
struct FakeWindow {
    info: WindowInfo,
    source: SnapshotSource,
    nodes: Vec<UiNode>,
}

struct FakeState {
    displays: Vec<DisplayInfo>,
    windows: Vec<FakeWindow>,
    last_capture_dims: HashMap<String, (u32, u32)>,
    last_screen_capture: HashMap<String, (u32, u32, Rect)>,
    cursor: (i32, i32),
    pending_kill: Option<KillReason>,
    simulated_target: Option<PointTarget>,
    sandbox: SandboxState,
    next_pid: u32,
    next_launch_id: u32,
    action_log: Vec<(String, Action)>,
}

/// Thread-safe simulated desktop driver used in debug builds when
/// `OCTET_COMPUTER_DRIVER=fake`.
pub struct FakeDriver {
    own_pids: Vec<u32>,
    state: Mutex<FakeState>,
}

impl FakeDriver {
    /// Create a fresh simulated desktop populated with ordinary, fallback-only,
    /// Sentinel, and permanently excluded windows.
    pub fn new(own_pids: Vec<u32>) -> Self {
        let windows = vec![
            FakeWindow {
                info: WindowInfo {
                    id: "win-calc".to_string(),
                    app: "calculator".to_string(),
                    exe: r"C:\Windows\System32\calc.exe".to_string(),
                    title: "Calculator".to_string(),
                    pid: 1001,
                    bounds: Rect { x: 100, y: 100, width: 320, height: 500 },
                    focused: true,
                    minimized: false,
                    virtual_desktop: false,
                    scale_milli: 1000,
                },
                source: SnapshotSource::Accessibility,
                nodes: vec![
                    UiNode {
                        ref_id: "e1".to_string(),
                        role: "button".to_string(),
                        name: "Seven".to_string(),
                        value: None,
                        enabled: true,
                        checked: None,
                        focused: false,
                        bounds: Some(Rect { x: 120, y: 260, width: 64, height: 48 }),
                        actions: vec!["click".to_string()],
                    },
                    UiNode {
                        ref_id: "e2".to_string(),
                        role: "button".to_string(),
                        name: "Plus".to_string(),
                        value: None,
                        enabled: true,
                        checked: None,
                        focused: false,
                        bounds: Some(Rect { x: 260, y: 320, width: 64, height: 48 }),
                        actions: vec!["click".to_string()],
                    },
                    UiNode {
                        ref_id: "e3".to_string(),
                        role: "text".to_string(),
                        name: "Display".to_string(),
                        value: Some("0".to_string()),
                        enabled: true,
                        checked: None,
                        focused: false,
                        bounds: Some(Rect { x: 116, y: 148, width: 288, height: 64 }),
                        actions: vec!["set_value".to_string()],
                    },
                    UiNode {
                        ref_id: "e4".to_string(),
                        role: "checkbox".to_string(),
                        name: "Scientific Mode".to_string(),
                        value: None,
                        enabled: true,
                        checked: Some(false),
                        focused: false,
                        bounds: Some(Rect { x: 120, y: 220, width: 140, height: 24 }),
                        actions: vec!["toggle".to_string()],
                    },
                    UiNode {
                        ref_id: "e5".to_string(),
                        role: "listitem".to_string(),
                        name: "Standard".to_string(),
                        value: None,
                        enabled: true,
                        checked: None,
                        focused: false,
                        bounds: Some(Rect { x: 120, y: 400, width: 120, height: 28 }),
                        actions: vec!["select".to_string()],
                    },
                ],
            },
            FakeWindow {
                info: WindowInfo {
                    id: "win-canvas".to_string(),
                    app: "canvas-studio".to_string(),
                    exe: "canvas-studio.exe".to_string(),
                    title: "Canvas Studio — untitled.fig".to_string(),
                    pid: 1002,
                    bounds: Rect { x: 460, y: 80, width: 1600, height: 960 },
                    focused: false,
                    minimized: false,
                    virtual_desktop: false,
                    scale_milli: 1000,
                },
                source: SnapshotSource::FallbackOnly,
                nodes: Vec::new(),
            },
            FakeWindow {
                info: WindowInfo {
                    id: "win-wt".to_string(),
                    app: "wt".to_string(),
                    exe: r"C:\Program Files\WindowsApps\WindowsTerminal\wt.exe".to_string(),
                    title: "Windows Terminal".to_string(),
                    pid: 1003,
                    bounds: Rect { x: 200, y: 150, width: 900, height: 600 },
                    focused: false,
                    minimized: false,
                    virtual_desktop: false,
                    scale_milli: 1000,
                },
                source: SnapshotSource::Accessibility,
                nodes: vec![UiNode {
                    ref_id: "e1".to_string(),
                    role: "document".to_string(),
                    name: "Terminal Output".to_string(),
                    value: Some("PS C:\\> ".to_string()),
                    enabled: true,
                    checked: None,
                    focused: true,
                    bounds: Some(Rect { x: 208, y: 190, width: 884, height: 552 }),
                    actions: vec!["set_value".to_string()],
                }],
            },
            FakeWindow {
                info: WindowInfo {
                    id: "win-regedit".to_string(),
                    app: "regedit".to_string(),
                    exe: r"C:\Windows\regedit.exe".to_string(),
                    title: "Registry Editor".to_string(),
                    pid: 1004,
                    bounds: Rect { x: 300, y: 200, width: 900, height: 600 },
                    focused: false,
                    minimized: false,
                    virtual_desktop: false,
                    scale_milli: 1000,
                },
                source: SnapshotSource::Accessibility,
                nodes: vec![UiNode {
                    ref_id: "e1".to_string(),
                    role: "treeitem".to_string(),
                    name: "HKEY_LOCAL_MACHINE".to_string(),
                    value: None,
                    enabled: true,
                    checked: None,
                    focused: true,
                    bounds: Some(Rect { x: 320, y: 260, width: 220, height: 24 }),
                    actions: vec!["select".to_string()],
                }],
            },
            // Permanently excluded windows kept in state to prove they are always
            // filtered from enumeration and refused on snapshot, screenshot, and act.
            FakeWindow {
                info: WindowInfo {
                    id: "win-octet".to_string(),
                    app: "octet-desktop".to_string(),
                    exe: "octet-desktop.exe".to_string(),
                    title: "Octet".to_string(),
                    pid: 2001,
                    bounds: Rect { x: 50, y: 50, width: 1100, height: 760 },
                    focused: false,
                    minimized: false,
                    virtual_desktop: false,
                    scale_milli: 1000,
                },
                source: SnapshotSource::Accessibility,
                nodes: vec![UiNode {
                    ref_id: "e1".to_string(),
                    role: "button".to_string(),
                    name: "Approve".to_string(),
                    value: None,
                    enabled: true,
                    checked: None,
                    focused: false,
                    bounds: None,
                    actions: vec!["click".to_string()],
                }],
            },
            FakeWindow {
                info: WindowInfo {
                    id: "win-1pass".to_string(),
                    app: "1Password".to_string(),
                    exe: r"C:\Program Files\1Password\1Password.exe".to_string(),
                    title: "1Password".to_string(),
                    pid: 2002,
                    bounds: Rect { x: 120, y: 120, width: 800, height: 600 },
                    focused: false,
                    minimized: false,
                    virtual_desktop: false,
                    scale_milli: 1000,
                },
                source: SnapshotSource::Accessibility,
                nodes: Vec::new(),
            },
            FakeWindow {
                info: WindowInfo {
                    id: "win-winsec".to_string(),
                    app: "Windows Security".to_string(),
                    exe: r"C:\Windows\System32\CredentialUIBroker.exe".to_string(),
                    title: "Windows Security".to_string(),
                    pid: 2003,
                    bounds: Rect { x: 400, y: 300, width: 460, height: 340 },
                    focused: false,
                    minimized: false,
                    virtual_desktop: false,
                    scale_milli: 1000,
                },
                source: SnapshotSource::Accessibility,
                nodes: Vec::new(),
            },
        ];

        Self {
            own_pids,
            state: Mutex::new(FakeState {
                displays: vec![DisplayInfo {
                    id: "display:0".to_string(),
                    name: "Primary display".to_string(),
                    bounds: Rect { x: 0, y: 0, width: 1920, height: 1080 },
                    primary: true,
                    scale_milli: 1000,
                }],
                windows,
                last_capture_dims: HashMap::new(),
                last_screen_capture: HashMap::new(),
                cursor: (10, 10),
                pending_kill: None,
                simulated_target: None,
                sandbox: SandboxState {
                    active: false,
                    backend: None,
                    display: None,
                    note: "No sandbox is running.".to_string(),
                },
                next_pid: 3000,
                next_launch_id: 1,
                action_log: Vec::new(),
            }),
        }
    }

    /// Simulate a user kill-switch event (e.g. pressing Escape or moving the mouse).
    pub fn trigger_kill(&self, reason: KillReason) {
        self.state.lock().unwrap().pending_kill = Some(reason);
    }

    /// Clear any pending simulated kill-switch event.
    pub fn clear_kill(&self) {
        self.state.lock().unwrap().pending_kill = None;
    }

    /// Move the simulated physical cursor (useful for testing drift detection).
    pub fn set_cursor(&self, x: i32, y: i32) {
        self.state.lock().unwrap().cursor = (x, y);
    }

    /// Inspect the current simulated cursor position.
    pub fn cursor(&self) -> (i32, i32) {
        self.state.lock().unwrap().cursor
    }

    /// Override what `inspect_screen_target` reports (for testing UAC,
    /// elevated windows, password fields, or risky UI buttons).
    pub fn set_simulated_target(&self, target: Option<PointTarget>) {
        self.state.lock().unwrap().simulated_target = target;
    }

    /// Return all actions accepted by this fake driver in order.
    pub fn recorded_actions(&self) -> Vec<(String, Action)> {
        self.state.lock().unwrap().action_log.clone()
    }

    fn all_excluded_pids(&self, extra: &[u32]) -> Vec<u32> {
        let mut pids = self.own_pids.clone();
        pids.extend_from_slice(extra);
        pids
    }
}

impl Driver for FakeDriver {
    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities {
            os: "fake".to_string(),
            accessibility_ready: true,
            screen_capture_ready: true,
            input_ready: true,
            virtual_desktop_ready: true,
            sandbox_backends: vec![
                "virtual_desktop".to_string(),
                "windows_sandbox".to_string(),
                "docker_desktop".to_string(),
            ],
            missing_tools: Vec::new(),
            permissions_hint: None,
        }
    }

    fn list_displays(&self) -> Result<Vec<DisplayInfo>> {
        Ok(self.state.lock().unwrap().displays.clone())
    }

    fn list_windows(&self, include_virtual: bool) -> Result<Vec<WindowInfo>> {
        let st = self.state.lock().unwrap();
        Ok(st
            .windows
            .iter()
            .filter(|w| include_virtual || !w.info.virtual_desktop)
            .filter(|w| is_permanently_excluded(&w.info, &self.own_pids, &[]).is_none())
            .map(|w| w.info.clone())
            .collect())
    }

    fn snapshot(&self, window_id: &str, max_nodes: usize) -> Result<WindowSnapshot> {
        let st = self.state.lock().unwrap();
        let win = st
            .windows
            .iter()
            .find(|w| w.info.id == window_id)
            .ok_or_else(|| anyhow::anyhow!("window not found: {window_id}"))?;
        if let Some(reason) = is_permanently_excluded(&win.info, &self.own_pids, &[]) {
            bail!("{reason}");
        }

        let limit = if max_nodes == 0 { 200 } else { max_nodes };
        let truncated = win.nodes.len() > limit;
        let nodes: Vec<UiNode> = win.nodes.iter().take(limit).cloned().collect();
        let text_summary = summarize_snapshot(&win.info, &nodes, win.source, truncated);
        Ok(WindowSnapshot { window: win.info.clone(), nodes, text_summary, truncated, source: win.source })
    }

    fn screenshot(&self, window_id: &str, max_width: u32) -> Result<CapturedImage> {
        let mut st = self.state.lock().unwrap();
        let info = {
            let win = st
                .windows
                .iter()
                .find(|w| w.info.id == window_id)
                .ok_or_else(|| anyhow::anyhow!("window not found: {window_id}"))?;
            if let Some(reason) = is_permanently_excluded(&win.info, &self.own_pids, &[]) {
                bail!("{reason}");
            }
            if win.info.minimized {
                bail!("Restore the window before taking a screenshot.");
            }
            win.info.clone()
        };

        let w = info.bounds.width.clamp(1, 2560);
        let h = info.bounds.height.clamp(1, 2560);
        let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
        let seed = info.pid as u8;
        for y in 0..h {
            let is_header = y < 32;
            for x in 0..w {
                let idx = ((y as usize) * (w as usize) + (x as usize)) * 4;
                if is_header {
                    rgba[idx] = 36;
                    rgba[idx + 1] = 44;
                    rgba[idx + 2] = 60;
                    rgba[idx + 3] = 255;
                } else {
                    rgba[idx] = ((x as u8).wrapping_add(seed)) / 4 + 28;
                    rgba[idx + 1] = ((y as u8).wrapping_add(seed)) / 4 + 32;
                    rgba[idx + 2] = 48;
                    rgba[idx + 3] = 255;
                }
            }
        }

        let img = encode_rgba_png(&rgba, w, h, max_width)?;
        st.last_capture_dims.insert(window_id.to_string(), (img.width, img.height));
        Ok(img)
    }

    fn screenshot_screen(
        &self,
        display: Option<&str>,
        max_width: u32,
        _excluded_pids: &[u32],
        extra_excluded_apps: &[String],
    ) -> Result<ScreenCapture> {
        let mut st = self.state.lock().unwrap();
        let disp = match display.map(str::trim).filter(|s| !s.is_empty()) {
            None | Some("primary") | Some("0") | Some("display:0") => st.displays[0].clone(),
            Some(other) => st
                .displays
                .iter()
                .find(|d| d.id.eq_ignore_ascii_case(other))
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("Unknown display \"{other}\"."))?,
        };
        let w = disp.bounds.width.clamp(1, 2560);
        let h = disp.bounds.height.clamp(1, 2560);
        let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
        for y in 0..h {
            for x in 0..w {
                let idx = ((y as usize) * (w as usize) + (x as usize)) * 4;
                rgba[idx] = 30;
                rgba[idx + 1] = 40;
                rgba[idx + 2] = 56;
                rgba[idx + 3] = 255;
            }
        }
        let mask_rects: Vec<Rect> = st
            .windows
            .iter()
            .filter(|win| !win.info.minimized && !win.info.virtual_desktop)
            .filter(|win| should_mask_in_screenshot(&win.info, extra_excluded_apps))
            .map(|win| win.info.bounds)
            .collect();
        let masked_windows = mask_rgba_rects(&mut rgba, w, h, (disp.bounds.x, disp.bounds.y), &mask_rects);
        let img = encode_rgba_png(&rgba, w, h, max_width)?;
        st.last_screen_capture.insert(disp.id.clone(), (img.width, img.height, disp.bounds));
        st.last_screen_capture.insert("_latest".to_string(), (img.width, img.height, disp.bounds));
        Ok(ScreenCapture { display: disp, image: img, masked_windows })
    }

    fn inspect_screen_target(&self, screen_point: Option<(i32, i32)>) -> PointTarget {
        let st = self.state.lock().unwrap();
        if let Some(ref custom) = st.simulated_target {
            return custom.clone();
        }
        let hit_win = match screen_point {
            Some((sx, sy)) => st.windows.iter().rev().find(|w| {
                !w.info.minimized
                    && !w.info.virtual_desktop
                    && (w.info.bounds.x..w.info.bounds.x.saturating_add(w.info.bounds.width as i32))
                        .contains(&sx)
                    && (w.info.bounds.y..w.info.bounds.y.saturating_add(w.info.bounds.height as i32))
                        .contains(&sy)
            }),
            None => st.windows.iter().find(|w| w.info.focused),
        };
        let Some(win) = hit_win else {
            return PointTarget::default();
        };
        let hit_node = match screen_point {
            Some((sx, sy)) => win.nodes.iter().find(|n| {
                n.bounds.is_some_and(|b| {
                    (b.x..b.x.saturating_add(b.width as i32)).contains(&sx)
                        && (b.y..b.y.saturating_add(b.height as i32)).contains(&sy)
                })
            }),
            None => win.nodes.iter().find(|n| n.focused),
        };
        PointTarget {
            window: Some(win.info.clone()),
            elevated: false,
            secure_prompt: is_os_security_prompt(&win.info.app, &win.info.exe, &win.info.title),
            control_role: hit_node.map(|n| n.role.clone()),
            control_name: hit_node.map(|n| n.name.clone()),
            is_password_field: false,
        }
    }

    fn act(
        &self,
        window_id: &str,
        action: &Action,
        excluded_pids: &[u32],
        extra_excluded_apps: &[String],
    ) -> Result<ActionOutcome> {
        let all_pids = self.all_excluded_pids(excluded_pids);
        let mut st = self.state.lock().unwrap();

        if let Some(reason) = st.pending_kill {
            bail!("Stopped by user kill switch ({reason:?}).");
        }

        let idx = st
            .windows
            .iter()
            .position(|w| w.info.id == window_id)
            .ok_or_else(|| anyhow::anyhow!("window not found: {window_id}"))?;

        if let Some(reason) = is_permanently_excluded(&st.windows[idx].info, &all_pids, extra_excluded_apps) {
            bail!("{reason}");
        }

        let bounds = st.windows[idx].info.bounds;
        let (img_w, img_h) =
            st.last_capture_dims.get(window_id).copied().unwrap_or((bounds.width, bounds.height));

        let outcome = match action {
            Action::Focus => {
                for (i, w) in st.windows.iter_mut().enumerate() {
                    w.info.focused = i == idx;
                    if i == idx {
                        w.info.minimized = false;
                    }
                }
                ActionOutcome {
                    summary: format!("Focused {}", st.windows[idx].info.title),
                    used_accessibility: true,
                    settled_ms: 0,
                }
            }
            Action::ClickRef { ref_id } => {
                let win = &mut st.windows[idx];
                let node_pos = win
                    .nodes
                    .iter()
                    .position(|n| n.ref_id == *ref_id)
                    .ok_or_else(|| anyhow::anyhow!("control ref not found: {ref_id}"))?;
                let node_name = win.nodes[node_pos].name.clone();
                if !win.nodes[node_pos].enabled {
                    bail!("control {ref_id} ({node_name}) is disabled");
                }
                // Simulate calculator display update for realistic E2E tests.
                if win.info.id == "win-calc" {
                    let digit = match node_name.as_str() {
                        "Seven" => Some("7"),
                        "Plus" => Some("+"),
                        _ => None,
                    };
                    if let Some(ch) = digit {
                        if let Some(display) = win.nodes.iter_mut().find(|n| n.ref_id == "e3") {
                            let next = match display.value.as_deref() {
                                None | Some("0") if ch != "+" => ch.to_string(),
                                Some(prev) => format!("{prev}{ch}"),
                                None => ch.to_string(),
                            };
                            display.value = Some(next);
                        }
                    }
                }
                ActionOutcome {
                    summary: format!("Clicked control {ref_id} ({node_name}) via accessibility"),
                    used_accessibility: true,
                    settled_ms: 0,
                }
            }
            Action::SetValue { ref_id, text } => {
                let win = &mut st.windows[idx];
                let node = win
                    .nodes
                    .iter_mut()
                    .find(|n| n.ref_id == *ref_id)
                    .ok_or_else(|| anyhow::anyhow!("control ref not found: {ref_id}"))?;
                if !node.enabled {
                    bail!("control {ref_id} ({}) is disabled", node.name);
                }
                node.value = Some(text.clone());
                ActionOutcome {
                    summary: format!("Set value of {ref_id} ({}) via accessibility", node.name),
                    used_accessibility: true,
                    settled_ms: 0,
                }
            }
            Action::ToggleRef { ref_id } => {
                let win = &mut st.windows[idx];
                let node = win
                    .nodes
                    .iter_mut()
                    .find(|n| n.ref_id == *ref_id)
                    .ok_or_else(|| anyhow::anyhow!("control ref not found: {ref_id}"))?;
                if !node.enabled {
                    bail!("control {ref_id} ({}) is disabled", node.name);
                }
                let next = !node.checked.unwrap_or(false);
                node.checked = Some(next);
                ActionOutcome {
                    summary: format!(
                        "Toggled {ref_id} ({}) to {}",
                        node.name,
                        if next { "checked" } else { "unchecked" }
                    ),
                    used_accessibility: true,
                    settled_ms: 0,
                }
            }
            Action::SelectRef { ref_id } => {
                let win = &mut st.windows[idx];
                let found = win.nodes.iter().any(|n| n.ref_id == *ref_id);
                if !found {
                    bail!("control ref not found: {ref_id}");
                }
                let mut selected_name = String::new();
                for node in &mut win.nodes {
                    if node.ref_id == *ref_id {
                        if !node.enabled {
                            bail!("control {ref_id} ({}) is disabled", node.name);
                        }
                        node.focused = true;
                        selected_name = node.name.clone();
                    } else {
                        node.focused = false;
                    }
                }
                ActionOutcome {
                    summary: format!("Selected {ref_id} ({selected_name}) via accessibility"),
                    used_accessibility: true,
                    settled_ms: 0,
                }
            }
            Action::Click { x, y, button, count } => {
                let (sx, sy) = scale_coordinates(*x, *y, img_w, img_h, &bounds)?;
                st.cursor = (sx, sy);
                let clicks = (*count).clamp(1, 3);
                ActionOutcome {
                    summary: format!("Clicked {button:?} ({clicks}x) at screen ({sx}, {sy})"),
                    used_accessibility: false,
                    settled_ms: 10,
                }
            }
            Action::Move { x, y } => {
                let (sx, sy) = scale_coordinates(*x, *y, img_w, img_h, &bounds)?;
                st.cursor = (sx, sy);
                ActionOutcome {
                    summary: format!("Moved pointer to screen ({sx}, {sy})"),
                    used_accessibility: false,
                    settled_ms: 5,
                }
            }
            Action::Drag { from_x, from_y, to_x, to_y, button } => {
                let (sx0, sy0) = scale_coordinates(*from_x, *from_y, img_w, img_h, &bounds)?;
                let (sx1, sy1) = scale_coordinates(*to_x, *to_y, img_w, img_h, &bounds)?;
                st.cursor = (sx1, sy1);
                ActionOutcome {
                    summary: format!("Dragged {button:?} from ({sx0}, {sy0}) to ({sx1}, {sy1})"),
                    used_accessibility: false,
                    settled_ms: 15,
                }
            }
            Action::Scroll { x, y, dx, dy } => {
                let (sx, sy) = scale_coordinates(*x, *y, img_w, img_h, &bounds)?;
                st.cursor = (sx, sy);
                ActionOutcome {
                    summary: format!("Scrolled ({dx}, {dy}) at screen ({sx}, {sy})"),
                    used_accessibility: false,
                    settled_ms: 10,
                }
            }
            Action::Type { text } => {
                if let Some(focused) = st.windows[idx].nodes.iter_mut().find(|n| n.focused) {
                    let next = format!("{}{}", focused.value.as_deref().unwrap_or(""), text);
                    focused.value = Some(next);
                }
                ActionOutcome {
                    summary: format!(
                        "Typed {} characters into {}",
                        text.chars().count(),
                        st.windows[idx].info.title
                    ),
                    used_accessibility: false,
                    settled_ms: 10,
                }
            }
            Action::Key { key, modifiers } => ActionOutcome {
                summary: if modifiers.is_empty() {
                    format!("Pressed key {key}")
                } else {
                    format!("Pressed {}+{key}", modifiers.join("+"))
                },
                used_accessibility: false,
                settled_ms: 10,
            },
        };

        st.action_log.push((window_id.to_string(), action.clone()));
        Ok(outcome)
    }

    fn act_screen(
        &self,
        display: Option<&str>,
        action: &Action,
        excluded_pids: &[u32],
        extra_excluded_apps: &[String],
    ) -> Result<ActionOutcome> {
        let all_pids = self.all_excluded_pids(excluded_pids);
        let mut st = self.state.lock().unwrap();
        if let Some(reason) = st.pending_kill {
            bail!("Stopped by user kill switch ({reason:?}).");
        }
        let key = display.map(str::trim).filter(|s| !s.is_empty()).map(str::to_ascii_lowercase);
        let (img_w, img_h, bounds) = if let Some(ref k) = key {
            st.last_screen_capture.get(k).copied().unwrap_or_else(|| {
                let d = &st.displays[0];
                (d.bounds.width, d.bounds.height, d.bounds)
            })
        } else if let Some(&entry) = st.last_screen_capture.get("_latest") {
            entry
        } else {
            let d = &st.displays[0];
            (d.bounds.width, d.bounds.height, d.bounds)
        };

        let check_pt = |windows: &[FakeWindow], sx: i32, sy: i32| -> Result<()> {
            if let Some(win) = windows.iter().rev().find(|w| {
                !w.info.minimized
                    && !w.info.virtual_desktop
                    && (w.info.bounds.x..w.info.bounds.x.saturating_add(w.info.bounds.width as i32))
                        .contains(&sx)
                    && (w.info.bounds.y..w.info.bounds.y.saturating_add(w.info.bounds.height as i32))
                        .contains(&sy)
            }) {
                if let Some(reason) = is_permanently_excluded(&win.info, &all_pids, extra_excluded_apps) {
                    bail!("Refusing pointer action because an excluded window covers ({sx}, {sy}): {reason}");
                }
            }
            Ok(())
        };

        let outcome = match action {
            Action::Click { x, y, button, count } => {
                let (sx, sy) = scale_coordinates(*x, *y, img_w, img_h, &bounds)?;
                check_pt(&st.windows, sx, sy)?;
                st.cursor = (sx, sy);
                let clicks = (*count).clamp(1, 3);
                ActionOutcome {
                    summary: format!("Clicked {button:?} ({clicks}x) at screen ({sx}, {sy})"),
                    used_accessibility: false,
                    settled_ms: 10,
                }
            }
            Action::Move { x, y } => {
                let (sx, sy) = scale_coordinates(*x, *y, img_w, img_h, &bounds)?;
                check_pt(&st.windows, sx, sy)?;
                st.cursor = (sx, sy);
                ActionOutcome {
                    summary: format!("Moved pointer to screen ({sx}, {sy})"),
                    used_accessibility: false,
                    settled_ms: 5,
                }
            }
            Action::Drag { from_x, from_y, to_x, to_y, button } => {
                let (sx0, sy0) = scale_coordinates(*from_x, *from_y, img_w, img_h, &bounds)?;
                let (sx1, sy1) = scale_coordinates(*to_x, *to_y, img_w, img_h, &bounds)?;
                check_pt(&st.windows, sx0, sy0)?;
                check_pt(&st.windows, sx1, sy1)?;
                st.cursor = (sx1, sy1);
                ActionOutcome {
                    summary: format!("Dragged {button:?} from ({sx0}, {sy0}) to ({sx1}, {sy1})"),
                    used_accessibility: false,
                    settled_ms: 15,
                }
            }
            Action::Scroll { x, y, dx, dy } => {
                let (sx, sy) = scale_coordinates(*x, *y, img_w, img_h, &bounds)?;
                check_pt(&st.windows, sx, sy)?;
                st.cursor = (sx, sy);
                ActionOutcome {
                    summary: format!("Scrolled ({dx}, {dy}) at screen ({sx}, {sy})"),
                    used_accessibility: false,
                    settled_ms: 10,
                }
            }
            Action::Type { text } => {
                if let Some(front) = st.windows.iter().find(|w| w.info.focused) {
                    if let Some(reason) = is_permanently_excluded(&front.info, &all_pids, extra_excluded_apps)
                    {
                        bail!("Refusing keyboard input because an excluded window has focus: {reason}");
                    }
                }
                ActionOutcome {
                    summary: format!("Typed {} characters", text.chars().count()),
                    used_accessibility: false,
                    settled_ms: 10,
                }
            }
            Action::Key { key, modifiers } => ActionOutcome {
                summary: if modifiers.is_empty() {
                    format!("Pressed key {key}")
                } else {
                    format!("Pressed {}+{key}", modifiers.join("+"))
                },
                used_accessibility: false,
                settled_ms: 10,
            },
            Action::Focus
            | Action::ClickRef { .. }
            | Action::SetValue { .. }
            | Action::ToggleRef { .. }
            | Action::SelectRef { .. } => {
                bail!("Accessibility ref and focus actions require a `window` id.");
            }
        };

        st.action_log.push(("screen".to_string(), action.clone()));
        Ok(outcome)
    }

    fn launch(&self, req: &LaunchRequest) -> Result<LaunchResult> {
        if let Some(reason) = is_app_permanently_excluded(&req.app, &req.app, &[]) {
            bail!("{reason}");
        }
        if req.app.trim().is_empty() {
            bail!("application name must not be empty");
        }

        let mut st = self.state.lock().unwrap();
        let pid = st.next_pid;
        st.next_pid += 1;
        let lid = st.next_launch_id;
        st.next_launch_id += 1;

        let win_id = format!("win-launch-{lid}");
        let app_norm = normalize_app_name(&req.app, &req.app);
        let title = format!("{} (launched)", req.app.trim());

        st.windows.push(FakeWindow {
            info: WindowInfo {
                id: win_id.clone(),
                app: app_norm,
                exe: req.app.clone(),
                title,
                pid,
                bounds: Rect { x: 80, y: 80, width: 1024, height: 720 },
                focused: !req.isolated,
                minimized: false,
                virtual_desktop: req.isolated,
                scale_milli: 1000,
            },
            source: SnapshotSource::Accessibility,
            nodes: vec![UiNode {
                ref_id: "e1".to_string(),
                role: "window".to_string(),
                name: req.app.clone(),
                value: None,
                enabled: true,
                checked: None,
                focused: true,
                bounds: Some(Rect { x: 80, y: 80, width: 1024, height: 720 }),
                actions: Vec::new(),
            }],
        });

        Ok(LaunchResult {
            pid: Some(pid),
            window_id: Some(win_id),
            virtual_desktop: req.isolated,
            note: if req.isolated {
                "Launched inside fake isolated virtual desktop.".to_string()
            } else {
                "Launched on fake desktop.".to_string()
            },
        })
    }

    fn check_kill_switch(&self, expected_cursor: Option<(i32, i32)>) -> Option<KillReason> {
        let st = self.state.lock().unwrap();
        if let Some(reason) = st.pending_kill {
            return Some(reason);
        }
        if let Some((ex, ey)) = expected_cursor {
            let dx = (st.cursor.0 - ex).abs();
            let dy = (st.cursor.1 - ey).abs();
            let delta_px = (((dx as i64 * dx as i64 + dy as i64 * dy as i64) as f64).sqrt().round()) as i32;
            if delta_px > KILL_DRIFT_PX {
                return Some(KillReason::UserMovedMouse { delta_px });
            }
        }
        None
    }

    fn sandbox_state(&self) -> SandboxState {
        self.state.lock().unwrap().sandbox.clone()
    }

    fn sandbox_start(&self, req: &SandboxLaunch) -> Result<SandboxState> {
        let mut st = self.state.lock().unwrap();
        let (display, note) = match req.backend {
            SandboxBackend::VirtualDesktop => {
                (Some("FakeDesktop-1".to_string()), "Fake isolated virtual desktop started.".to_string())
            }
            SandboxBackend::WindowsSandbox => {
                let _xml = build_windows_sandbox_wsb(
                    req.project_dir.as_deref(),
                    req.network,
                    req.read_only_project,
                )?;
                (None, "Fake Windows Sandbox started with hardened .wsb configuration.".to_string())
            }
            SandboxBackend::DockerDesktop => {
                let _args = build_docker_desktop_args(
                    "octet-fake-desktop",
                    "octet/desktop:local",
                    15900,
                    req.project_dir.as_deref(),
                    req.network,
                    req.read_only_project,
                )?;
                (
                    Some("127.0.0.1:15900".to_string()),
                    "Fake Docker desktop sandbox started on loopback VNC.".to_string(),
                )
            }
        };

        st.sandbox = SandboxState { active: true, backend: Some(req.backend), display, note };
        Ok(st.sandbox.clone())
    }

    fn sandbox_stop(&self) -> Result<SandboxState> {
        let mut st = self.state.lock().unwrap();
        st.windows.retain(|w| !w.info.virtual_desktop);
        st.sandbox = SandboxState {
            active: false,
            backend: None,
            display: None,
            note: "Sandbox stopped.".to_string(),
        };
        Ok(st.sandbox.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MouseButton;

    #[test]
    fn list_windows_filters_octet_and_password_managers() {
        let driver = FakeDriver::new(vec![1003]);
        let wins = driver.list_windows(false).unwrap();
        let ids: Vec<&str> = wins.iter().map(|w| w.id.as_str()).collect();
        assert!(ids.contains(&"win-calc"));
        assert!(ids.contains(&"win-canvas"));
        // Excluded by own_pids
        assert!(!ids.contains(&"win-wt"));
        // Permanently excluded apps
        assert!(!ids.contains(&"win-octet"));
        assert!(!ids.contains(&"win-1pass"));
        assert!(!ids.contains(&"win-winsec"));

        // Direct access to excluded windows must always fail.
        assert!(driver.snapshot("win-octet", 50).is_err());
        assert!(driver.screenshot("win-1pass", 1280).is_err());
        assert!(driver.act("win-winsec", &Action::Focus, &[], &[]).is_err());
        assert!(driver.act("win-octet", &Action::ClickRef { ref_id: "e1".into() }, &[], &[]).is_err());
    }

    #[test]
    fn accessibility_ref_actions_update_state_without_moving_cursor() {
        let driver = FakeDriver::new(vec![]);
        let before_cursor = driver.cursor();

        let snap0 = driver.snapshot("win-calc", 50).unwrap();
        assert_eq!(snap0.source, SnapshotSource::Accessibility);
        assert!(!snap0.truncated);
        assert_eq!(snap0.nodes.iter().find(|n| n.ref_id == "e3").unwrap().value.as_deref(), Some("0"));

        let out_click = driver.act("win-calc", &Action::ClickRef { ref_id: "e1".into() }, &[], &[]).unwrap();
        assert!(out_click.used_accessibility);
        assert_eq!(driver.cursor(), before_cursor);

        let snap1 = driver.snapshot("win-calc", 50).unwrap();
        assert_eq!(snap1.nodes.iter().find(|n| n.ref_id == "e3").unwrap().value.as_deref(), Some("7"));

        let out_set = driver
            .act("win-calc", &Action::SetValue { ref_id: "e3".into(), text: "42".into() }, &[], &[])
            .unwrap();
        assert!(out_set.used_accessibility);
        assert_eq!(driver.cursor(), before_cursor);

        let out_toggle =
            driver.act("win-calc", &Action::ToggleRef { ref_id: "e4".into() }, &[], &[]).unwrap();
        assert!(out_toggle.used_accessibility);
        let out_select =
            driver.act("win-calc", &Action::SelectRef { ref_id: "e5".into() }, &[], &[]).unwrap();
        assert!(out_select.used_accessibility);

        let snap2 = driver.snapshot("win-calc", 50).unwrap();
        assert_eq!(snap2.nodes.iter().find(|n| n.ref_id == "e3").unwrap().value.as_deref(), Some("42"));
        assert_eq!(snap2.nodes.iter().find(|n| n.ref_id == "e4").unwrap().checked, Some(true));
        assert!(snap2.nodes.iter().find(|n| n.ref_id == "e5").unwrap().focused);
        assert_eq!(driver.cursor(), before_cursor);
    }

    #[test]
    fn fallback_canvas_screenshot_and_scaled_click_flow() {
        let driver = FakeDriver::new(vec![]);
        let snap = driver.snapshot("win-canvas", 50).unwrap();
        assert_eq!(snap.source, SnapshotSource::FallbackOnly);
        assert!(snap.nodes.is_empty());

        // 1600x960 downscaled to max_width=800 -> 800x480
        let img = driver.screenshot("win-canvas", 800).unwrap();
        assert_eq!(img.orig_width, 1600);
        assert_eq!(img.orig_height, 960);
        assert_eq!(img.width, 800);
        assert_eq!(img.height, 480);
        assert!(img.png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));

        // Click at center of captured image (400, 240) -> screen (460 + 800, 80 + 480) = (1260, 560).
        let out = driver
            .act(
                "win-canvas",
                &Action::Click { x: 400, y: 240, button: MouseButton::Left, count: 1 },
                &[],
                &[],
            )
            .unwrap();
        assert!(!out.used_accessibility);
        assert_eq!(driver.cursor(), (1260, 560));

        // Out-of-bounds click relative to captured 800x480 image must be rejected.
        assert!(driver
            .act(
                "win-canvas",
                &Action::Click { x: 800, y: 240, button: MouseButton::Left, count: 1 },
                &[],
                &[],
            )
            .is_err());

        // Extra runtime app exclusion must also be enforced on act().
        assert!(driver.act("win-canvas", &Action::Focus, &[], &["canvas-studio".to_string()],).is_err());

        // Drag, Scroll, Type, Key, and snapshot max_nodes truncation.
        let drag_out = driver
            .act(
                "win-canvas",
                &Action::Drag { from_x: 100, from_y: 100, to_x: 300, to_y: 200, button: MouseButton::Left },
                &[],
                &[],
            )
            .unwrap();
        assert!(!drag_out.used_accessibility);

        let scroll_out =
            driver.act("win-canvas", &Action::Scroll { x: 200, y: 200, dx: 0, dy: -3 }, &[], &[]).unwrap();
        assert!(!scroll_out.used_accessibility);

        let type_out = driver.act("win-canvas", &Action::Type { text: "hello".into() }, &[], &[]).unwrap();
        assert!(!type_out.used_accessibility);

        let key_out = driver
            .act("win-canvas", &Action::Key { key: "s".into(), modifiers: vec!["ctrl".into()] }, &[], &[])
            .unwrap();
        assert!(!key_out.used_accessibility);

        let trunc = driver.snapshot("win-calc", 2).unwrap();
        assert_eq!(trunc.nodes.len(), 2);
        assert!(trunc.truncated);
    }

    #[test]
    fn virtual_desktop_launch_sandbox_and_kill_switch() {
        let driver = FakeDriver::new(vec![]);

        // Launching excluded app must fail.
        assert!(driver
            .launch(&LaunchRequest { app: "1Password.exe".into(), args: vec![], cwd: None, isolated: true })
            .is_err());

        // Launch isolated virtual desktop app.
        let launched = driver
            .launch(&LaunchRequest { app: "notepad.exe".into(), args: vec![], cwd: None, isolated: true })
            .unwrap();
        assert!(launched.virtual_desktop);
        let wid = launched.window_id.unwrap();

        assert!(!driver.list_windows(false).unwrap().iter().any(|w| w.id == wid));
        assert!(driver.list_windows(true).unwrap().iter().any(|w| w.id == wid));

        // Sandbox lifecycle.
        assert!(!driver.sandbox_state().active);
        let started = driver
            .sandbox_start(&SandboxLaunch {
                backend: SandboxBackend::WindowsSandbox,
                project_dir: Some(std::path::PathBuf::from(r"C:\Projects\Demo")),
                network: false,
                read_only_project: true,
            })
            .unwrap();
        assert!(started.active);
        assert_eq!(started.backend, Some(SandboxBackend::WindowsSandbox));

        let stopped = driver.sandbox_stop().unwrap();
        assert!(!stopped.active);
        assert!(!driver.list_windows(true).unwrap().iter().any(|w| w.id == wid));

        // Kill switch: Escape and physical mouse drift.
        driver.set_cursor(100, 100);
        assert_eq!(driver.check_kill_switch(Some((110, 110))), None);
        driver.set_cursor(200, 100);
        assert!(matches!(
            driver.check_kill_switch(Some((100, 100))),
            Some(KillReason::UserMovedMouse { delta_px }) if delta_px > 40
        ));

        driver.trigger_kill(KillReason::EscapePressed);
        assert_eq!(driver.check_kill_switch(None), Some(KillReason::EscapePressed));
        assert!(driver.act("win-calc", &Action::Focus, &[], &[]).is_err());
        driver.clear_kill();
        assert!(driver.act("win-calc", &Action::Focus, &[], &[]).is_ok());
    }

    #[test]
    fn default_driver_uses_fake_under_test_fence() {
        // `.cargo/config.toml` sets OCTET_COMPUTER_DRIVER = "fake".
        let driver = crate::default_driver(vec![]);
        assert_eq!(driver.capabilities().os, "fake");
    }

    #[test]
    fn whole_screen_capture_masks_excluded_and_scales_actions() {
        let driver = FakeDriver::new(vec![]);
        let displays = driver.list_displays().unwrap();
        assert_eq!(displays.len(), 1);
        assert_eq!(displays[0].id, "display:0");

        // 1920x1080 downscaled to 960x540; win-1pass + win-winsec are masked out!
        let cap = driver.screenshot_screen(None, 960, &[], &[]).unwrap();
        assert_eq!(cap.image.width, 960);
        assert_eq!(cap.image.height, 540);
        assert!(cap.masked_windows >= 2, "expected password manager and security prompt masked");
        assert!(cap.image.png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));

        // Click at (750, 450) in 960x540 -> (1500, 900) on 1920x1080 (outside excluded windows).
        let out = driver
            .act_screen(
                None,
                &Action::Click { x: 750, y: 450, button: MouseButton::Left, count: 1 },
                &[],
                &[],
            )
            .unwrap();
        assert!(!out.used_accessibility);
        assert_eq!(driver.cursor(), (1500, 900));

        // Clicking inside Octet's own window (50..1150, 50..810) -> (480, 270) must be refused.
        assert!(driver
            .act_screen(
                None,
                &Action::Click { x: 480, y: 270, button: MouseButton::Left, count: 1 },
                &[],
                &[],
            )
            .is_err());

        // Clicking inside Windows Security bounds (400..860, 300..640) -> (250, 200) must also fail.
        assert!(driver
            .act_screen(
                None,
                &Action::Click { x: 250, y: 200, button: MouseButton::Left, count: 1 },
                &[],
                &[],
            )
            .is_err());

        // Global shortcut without a window works smoothly.
        let key_out = driver
            .act_screen(None, &Action::Key { key: "r".into(), modifiers: vec!["win".into()] }, &[], &[])
            .unwrap();
        assert!(key_out.summary.contains("win+r"));
    }
}
