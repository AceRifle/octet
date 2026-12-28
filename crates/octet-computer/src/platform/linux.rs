//! Linux Computer Use driver with ZERO extra shared-library links.
//!
//! Links only standard glibc/libgcc_s libraries allowed by
//! `.github/check-libraries.sh`. Uses pure runtime probing and process
//! execution of standard desktop utilities (`Xvfb`, `wmctrl`, `xdotool`,
//! `import` / `scrot` / `grim`, `python3` AT-SPI2, and `docker`).

use crate::image::{reencode_png_capped, reencode_png_with_masks};
use crate::policy::{
    is_app_permanently_excluded, is_os_security_prompt, is_permanently_excluded, scale_coordinates,
    should_mask_in_screenshot,
};
use crate::sandbox::{build_docker_desktop_args, detect_docker};
use crate::{
    summarize_snapshot, Action, ActionOutcome, CapturedImage, DisplayInfo, Driver, KillReason, LaunchRequest,
    LaunchResult, MouseButton, PlatformCapabilities, PointTarget, Rect, SandboxBackend, SandboxLaunch,
    SandboxState, ScreenCapture, SnapshotSource, UiNode, WindowInfo, WindowSnapshot,
};
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

const SETTLE_MS: u64 = 150;
const KILL_DRIFT_PX: i32 = 40;
const DEFAULT_MAX_NODES: usize = 200;
const HARD_MAX_NODES: usize = 500;
const ATSPI_TIMEOUT_MS: u64 = 2000;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

const ATSPI_SNAPSHOT_SCRIPT: &str = r#"
import json, sys
pid = int(sys.argv[1])
max_nodes = int(sys.argv[2])
try:
    import pyatspi
except Exception:
    print(json.dumps({"ok": False, "nodes": [], "truncated": False}))
    sys.exit(0)

desktop = pyatspi.Registry.getDesktop(0)
root = None
for app in desktop:
    try:
        if app.get_process_id() == pid:
            root = app
            break
    except Exception:
        continue

if root is None:
    print(json.dumps({"ok": False, "nodes": [], "truncated": False}))
    sys.exit(0)

nodes = []
truncated = False
queue = [(root, [], 0)]
visited = 0
STRUCTURAL = {
    "control", "group", "grouping", "panel", "filler", "frame", "window",
    "pane", "scroll_pane", "viewport", "document", "document_web", "section",
    "paragraph", "tool_bar", "toolbar", "menu_bar", "menubar", "status_bar",
    "statusbar", "page_tab_list", "tab", "list", "tree", "table",
    "scroll_bar", "scrollbar", "image", "header", "text", "label", "separator",
}
while queue:
    elem, path, depth = queue.pop(0)
    visited += 1
    if visited > max_nodes * 12:
        truncated = True
        break
    if depth > 0:
        try:
            role = (elem.getRoleName() or "control").lower().replace(" ", "_")
            name = elem.name or ""
            st = elem.getState()
            enabled = st.contains(pyatspi.STATE_ENABLED)
            focused = st.contains(pyatspi.STATE_FOCUSED)
            checked = None
            if st.contains(pyatspi.STATE_CHECKABLE):
                checked = st.contains(pyatspi.STATE_CHECKED)
            value = None
            actions = []
            try:
                text_if = elem.queryText()
                t = text_if.getText(0, min(text_if.characterCount, 256))
                if t and t.strip():
                    value = t
            except Exception:
                pass
            try:
                act_if = elem.queryAction()
                if act_if.nActions > 0:
                    actions.append("click")
            except Exception:
                pass
            try:
                elem.queryEditableText()
                actions.append("set_value")
            except Exception:
                pass
            bounds = None
            try:
                comp = elem.queryComponent()
                ext = comp.getExtents(pyatspi.DESKTOP_COORDS)
                if ext.width > 0 and ext.height > 0:
                    bounds = {"x": ext.x, "y": ext.y, "width": ext.width, "height": ext.height}
            except Exception:
                pass
            has_identity = bool(name.strip() or value or checked is not None or focused)
            if has_identity or (actions and role not in STRUCTURAL):
                if len(nodes) >= max_nodes:
                    truncated = True
                    break
                nodes.append({
                    "ref_id": f"e{len(nodes) + 1}",
                    "path": path,
                    "role": role,
                    "name": name,
                    "value": value,
                    "enabled": enabled,
                    "checked": checked,
                    "focused": focused,
                    "bounds": bounds,
                    "actions": actions,
                })
        except Exception:
            pass
    if depth < 20:
        try:
            for idx in range(elem.childCount):
                child = elem.getChildAtIndex(idx)
                if child is not None:
                    queue.append((child, path + [idx], depth + 1))
        except Exception:
            pass

print(json.dumps({"ok": True, "nodes": nodes, "truncated": truncated}))
"#;

const ATSPI_ACT_SCRIPT: &str = r#"
import json, sys
pid = int(sys.argv[1])
path = json.loads(sys.argv[2])
verb = sys.argv[3]
text = sys.argv[4] if len(sys.argv) > 4 else ""
import pyatspi
desktop = pyatspi.Registry.getDesktop(0)
cur = None
for app in desktop:
    try:
        if app.get_process_id() == pid:
            cur = app
            break
    except Exception:
        continue
if cur is None:
    sys.exit(2)
for idx in path:
    cur = cur.getChildAtIndex(idx)
    if cur is None:
        sys.exit(3)
if verb == "set_value":
    et = cur.queryEditableText()
    try:
        t = cur.queryText()
        et.deleteText(0, t.characterCount)
    except Exception:
        pass
    et.insertText(0, text, len(text))
else:
    act = cur.queryAction()
    act.doAction(0)
"#;

#[derive(Deserialize)]
struct AtspiSnapshotResponse {
    ok: bool,
    nodes: Vec<AtspiNodeItem>,
    truncated: bool,
}

#[derive(Deserialize)]
struct AtspiNodeItem {
    ref_id: String,
    path: Vec<usize>,
    role: String,
    name: String,
    value: Option<String>,
    enabled: bool,
    checked: Option<bool>,
    focused: bool,
    bounds: Option<Rect>,
    actions: Vec<String>,
}

struct XvfbInstance {
    display: String,
    child: Child,
}

impl Drop for XvfbInstance {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct LinuxSandboxRuntime {
    state: SandboxState,
    xvfb: Option<XvfbInstance>,
    docker_container: Option<String>,
}

pub struct LinuxDriver {
    own_pids: Vec<u32>,
    atspi_paths: Mutex<HashMap<String, HashMap<String, Vec<usize>>>>,
    last_capture_dims: Mutex<HashMap<String, (u32, u32)>>,
    last_screen_capture: Mutex<HashMap<String, (u32, u32, Rect)>>,
    sandbox: Mutex<LinuxSandboxRuntime>,
}

impl LinuxDriver {
    pub fn new(own_pids: Vec<u32>) -> Self {
        Self {
            own_pids,
            atspi_paths: Mutex::new(HashMap::new()),
            last_capture_dims: Mutex::new(HashMap::new()),
            last_screen_capture: Mutex::new(HashMap::new()),
            sandbox: Mutex::new(LinuxSandboxRuntime {
                state: SandboxState {
                    active: false,
                    backend: None,
                    display: None,
                    note: "No sandbox is running.".to_string(),
                },
                xvfb: None,
                docker_container: None,
            }),
        }
    }

    fn all_excluded_pids(&self, extra: &[u32]) -> Vec<u32> {
        let mut pids = self.own_pids.clone();
        pids.extend_from_slice(extra);
        pids
    }

    fn ensure_xvfb(&self) -> Result<String> {
        let mut rt = self.sandbox.lock().unwrap();
        if let Some(xvfb) = rt.xvfb.as_ref() {
            return Ok(xvfb.display.clone());
        }
        if !has_tool("Xvfb") {
            bail!("Xvfb is not installed (install xvfb to use isolated virtual desktops on Linux).");
        }
        let display_num = find_free_display().ok_or_else(|| anyhow::anyhow!("no free X display found"))?;
        let display = format!(":{display_num}");
        let child = Command::new("Xvfb")
            .args([&display, "-screen", "0", "1280x800x24", "-nolisten", "tcp"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("start Xvfb on {display}"))?;

        let sock = format!("/tmp/.X11-unix/X{display_num}");
        let deadline = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < deadline && !Path::new(&sock).exists() {
            thread::sleep(Duration::from_millis(25));
        }

        rt.xvfb = Some(XvfbInstance { display: display.clone(), child });
        Ok(display)
    }

    fn primary_display_bounds(&self) -> Rect {
        if has_tool("xdotool") && std::env::var_os("DISPLAY").is_some() {
            if let Ok(out) = Command::new("xdotool")
                .arg("getdisplaygeometry")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .output()
            {
                if out.status.success() {
                    let s = String::from_utf8_lossy(&out.stdout);
                    let mut parts = s.split_whitespace();
                    if let (Some(w), Some(h)) = (
                        parts.next().and_then(|v| v.parse::<u32>().ok()),
                        parts.next().and_then(|v| v.parse::<u32>().ok()),
                    ) {
                        if w > 0 && h > 0 {
                            return Rect { x: 0, y: 0, width: w, height: h };
                        }
                    }
                }
            }
        }
        Rect { x: 0, y: 0, width: 1920, height: 1080 }
    }

    fn collect_masked_rects(&self, extra_excluded: &[String]) -> Vec<Rect> {
        let mut cmd = Command::new("wmctrl");
        cmd.args(["-l", "-p", "-G", "-x"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        let Ok(out) = cmd.output() else { return Vec::new() };
        if !out.status.success() {
            return Vec::new();
        }
        let active_wid = active_x11_window(None);
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|line| parse_wmctrl_line(line, None, false, active_wid))
            .filter(|w| should_mask_in_screenshot(w, extra_excluded))
            .map(|w| w.bounds)
            .collect()
    }

    fn list_windows_on_display(&self, display: Option<&str>, virtual_desktop: bool) -> Vec<WindowInfo> {
        let mut cmd = Command::new("wmctrl");
        cmd.args(["-l", "-p", "-G", "-x"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        if let Some(disp) = display {
            cmd.env("DISPLAY", disp);
        }
        let Ok(out) = cmd.output() else {
            return Vec::new();
        };
        if !out.status.success() {
            return Vec::new();
        }

        let active_wid = active_x11_window(display);
        let stdout = String::from_utf8_lossy(&out.stdout);
        let mut windows = Vec::new();
        for line in stdout.lines() {
            if let Some(win) = parse_wmctrl_line(line, display, virtual_desktop, active_wid) {
                if is_permanently_excluded(&win, &self.own_pids, &[]).is_none() {
                    windows.push(win);
                }
            }
        }
        windows
    }

    fn resolve_window(&self, window_id: &str) -> Result<(Option<String>, String, WindowInfo)> {
        let (display, wid) = parse_x11_window_id(window_id)?;
        let windows = self.list_windows_on_display(display.as_deref(), display.is_some());
        let win = windows
            .into_iter()
            .find(|w| w.id == window_id)
            .ok_or_else(|| anyhow::anyhow!("window not found: {window_id}"))?;
        Ok((display, wid, win))
    }
}

impl Drop for LinuxDriver {
    fn drop(&mut self) {
        let _ = self.sandbox_stop();
    }
}

fn has_tool(name: &str) -> bool {
    let Some(paths) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&paths).any(|dir| dir.join(name).is_file())
}

fn find_free_display() -> Option<u32> {
    for n in 99..=199 {
        let sock = format!("/tmp/.X11-unix/X{n}");
        let lock = format!("/tmp/.X{n}-lock");
        if !Path::new(&sock).exists() && !Path::new(&lock).exists() {
            return Some(n);
        }
    }
    None
}

fn active_x11_window(display: Option<&str>) -> Option<u64> {
    let mut cmd = Command::new("xdotool");
    cmd.arg("getactivewindow").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    if let Some(disp) = display {
        cmd.env("DISPLAY", disp);
    }
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout).trim().parse::<u64>().ok()
}

fn parse_x11_window_id(window_id: &str) -> Result<(Option<String>, String)> {
    if let Some(rest) = window_id.strip_prefix("x11@") {
        let (disp, wid) = rest
            .split_once(':')
            .ok_or_else(|| anyhow::anyhow!("invalid virtual X11 window id: {window_id}"))?;
        let display = if disp.starts_with(':') { disp.to_string() } else { format!(":{disp}") };
        return Ok((Some(display), wid.to_string()));
    }
    if let Some(wid) = window_id.strip_prefix("x11:") {
        return Ok((None, wid.to_string()));
    }
    bail!("invalid Linux window id: {window_id}")
}

fn parse_wmctrl_line(
    line: &str,
    display: Option<&str>,
    virtual_desktop: bool,
    active_wid: Option<u64>,
) -> Option<WindowInfo> {
    let mut parts = line.split_whitespace();
    let wid_str = parts.next()?;
    let _desktop = parts.next()?;
    let pid: u32 = parts.next()?.parse().ok()?;
    let x: i32 = parts.next()?.parse().ok()?;
    let y: i32 = parts.next()?.parse().ok()?;
    let width: u32 = parts.next()?.parse().ok()?;
    let height: u32 = parts.next()?.parse().ok()?;
    let wm_class = parts.next()?;
    let _host = parts.next()?;
    let title = parts.collect::<Vec<_>>().join(" ");

    if width == 0 || height == 0 {
        return None;
    }

    let wid_num = u64::from_str_radix(wid_str.trim_start_matches("0x"), 16).ok();
    let exe = std::fs::read_link(format!("/proc/{pid}/exe"))
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let app = wm_class
        .split('.')
        .next_back()
        .filter(|s| !s.is_empty())
        .map(String::from)
        .or_else(|| Path::new(&exe).file_name().map(|s| s.to_string_lossy().to_string()))
        .unwrap_or_else(|| "unknown".to_string());

    let id = match display {
        Some(disp) => format!("x11@{}:{wid_str}", disp.trim_start_matches(':')),
        None => format!("x11:{wid_str}"),
    };

    Some(WindowInfo {
        id,
        app,
        exe,
        title: if title.is_empty() { wid_str.to_string() } else { title },
        pid,
        bounds: Rect { x, y, width, height },
        focused: active_wid.is_some() && active_wid == wid_num,
        minimized: false,
        virtual_desktop,
        scale_milli: 1000,
    })
}

fn run_with_timeout(mut cmd: Command, timeout: Duration) -> Result<Output> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let deadline = Instant::now() + timeout;
    loop {
        if child.try_wait()?.is_some() {
            return Ok(child.wait_with_output()?);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("helper process timed out after {} ms", timeout.as_millis());
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn map_x11_key(name: &str) -> String {
    match name.trim().to_ascii_lowercase().as_str() {
        "enter" | "return" => "Return".to_string(),
        "tab" => "Tab".to_string(),
        "escape" | "esc" => "Escape".to_string(),
        "backspace" | "bs" => "BackSpace".to_string(),
        "delete" | "del" => "Delete".to_string(),
        "space" | " " => "space".to_string(),
        "up" | "arrowup" => "Up".to_string(),
        "down" | "arrowdown" => "Down".to_string(),
        "left" | "arrowleft" => "Left".to_string(),
        "right" | "arrowright" => "Right".to_string(),
        "home" => "Home".to_string(),
        "end" => "End".to_string(),
        "pageup" | "pgup" => "Page_Up".to_string(),
        "pagedown" | "pgdn" => "Page_Down".to_string(),
        "ctrl" | "control" => "ctrl".to_string(),
        "alt" | "option" => "alt".to_string(),
        "shift" => "shift".to_string(),
        "super" | "meta" | "win" | "cmd" => "super".to_string(),
        other if other.starts_with('f') && other[1..].parse::<u8>().is_ok() => other.to_ascii_uppercase(),
        other => other.to_string(),
    }
}

fn run_xdotool(display: Option<&str>, args: &[String]) -> Result<()> {
    let mut cmd = Command::new("xdotool");
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    if let Some(disp) = display {
        cmd.env("DISPLAY", disp);
    }
    let out = cmd.output().context("run xdotool")?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        bail!("xdotool failed: {}", stderr.trim());
    }
    Ok(())
}

impl Driver for LinuxDriver {
    fn capabilities(&self) -> PlatformCapabilities {
        let has_wmctrl = has_tool("wmctrl");
        let has_xdotool = has_tool("xdotool");
        let has_capture = has_tool("import") || has_tool("scrot") || has_tool("grim");
        let has_xvfb = has_tool("Xvfb");
        let has_python3 = has_tool("python3");
        let has_display =
            std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some();

        let mut missing_tools = Vec::new();
        if !has_wmctrl {
            missing_tools.push("wmctrl".to_string());
        }
        if !has_xdotool {
            missing_tools.push("xdotool".to_string());
        }
        if !has_capture {
            missing_tools.push("import (ImageMagick) or scrot".to_string());
        }
        if !has_xvfb {
            missing_tools.push("Xvfb".to_string());
        }

        let mut sandbox_backends = Vec::new();
        if has_xvfb {
            sandbox_backends.push("virtual_desktop".to_string());
        }
        if detect_docker() {
            sandbox_backends.push("docker_desktop".to_string());
        }

        let permissions_hint = if !has_display && !has_xvfb {
            Some(
                "No X11/Wayland display detected. Install Xvfb to run an isolated virtual desktop."
                    .to_string(),
            )
        } else if !missing_tools.is_empty() {
            Some(format!(
                "Install missing Linux tools for full Computer Use support: {}",
                missing_tools.join(", ")
            ))
        } else {
            None
        };

        PlatformCapabilities {
            os: "linux".to_string(),
            accessibility_ready: has_python3 && has_display,
            screen_capture_ready: has_capture && (has_display || has_xvfb),
            input_ready: has_xdotool && (has_display || has_xvfb),
            virtual_desktop_ready: has_xvfb,
            sandbox_backends,
            missing_tools,
            permissions_hint,
        }
    }

    fn list_displays(&self) -> Result<Vec<DisplayInfo>> {
        let bounds = self.primary_display_bounds();
        Ok(vec![DisplayInfo {
            id: "display:0".to_string(),
            name: "Primary display".to_string(),
            bounds,
            primary: true,
            scale_milli: 1000,
        }])
    }

    fn list_windows(&self, include_virtual: bool) -> Result<Vec<WindowInfo>> {
        let mut out = if std::env::var_os("DISPLAY").is_some() {
            self.list_windows_on_display(None, false)
        } else {
            Vec::new()
        };

        if include_virtual {
            let vdisp = self.sandbox.lock().unwrap().xvfb.as_ref().map(|x| x.display.clone());
            if let Some(disp) = vdisp {
                out.extend(self.list_windows_on_display(Some(&disp), true));
            }
        }
        Ok(out)
    }

    fn snapshot(&self, window_id: &str, max_nodes: usize) -> Result<WindowSnapshot> {
        let (display, _wid, win) = self.resolve_window(window_id)?;
        if let Some(reason) = is_permanently_excluded(&win, &self.own_pids, &[]) {
            bail!("{reason}");
        }

        let cap = if max_nodes == 0 { DEFAULT_MAX_NODES } else { max_nodes.clamp(1, HARD_MAX_NODES) };
        if has_tool("python3") && win.pid > 0 {
            let mut cmd = Command::new("python3");
            cmd.args(["-c", ATSPI_SNAPSHOT_SCRIPT, &win.pid.to_string(), &cap.to_string()]);
            if let Some(disp) = display.as_deref() {
                cmd.env("DISPLAY", disp);
            }
            if let Ok(output) = run_with_timeout(cmd, Duration::from_millis(ATSPI_TIMEOUT_MS)) {
                if output.status.success() {
                    if let Ok(parsed) = serde_json::from_slice::<AtspiSnapshotResponse>(&output.stdout) {
                        if parsed.ok && !parsed.nodes.is_empty() {
                            let mut paths = HashMap::new();
                            let mut nodes = Vec::with_capacity(parsed.nodes.len());
                            for item in parsed.nodes {
                                paths.insert(item.ref_id.clone(), item.path);
                                nodes.push(UiNode {
                                    ref_id: item.ref_id,
                                    role: item.role,
                                    name: item.name,
                                    value: item.value,
                                    enabled: item.enabled,
                                    checked: item.checked,
                                    focused: item.focused,
                                    bounds: item.bounds,
                                    actions: item.actions,
                                });
                            }
                            let mut cache = self.atspi_paths.lock().unwrap();
                            if cache.len() >= 16 && !cache.contains_key(window_id) {
                                cache.clear();
                            }
                            cache.insert(window_id.to_string(), paths);
                            let text_summary = summarize_snapshot(
                                &win,
                                &nodes,
                                SnapshotSource::Accessibility,
                                parsed.truncated,
                            );
                            return Ok(WindowSnapshot {
                                window: win,
                                nodes,
                                text_summary,
                                truncated: parsed.truncated,
                                source: SnapshotSource::Accessibility,
                            });
                        }
                    }
                }
            }
        }

        let text_summary = summarize_snapshot(&win, &[], SnapshotSource::FallbackOnly, false);
        Ok(WindowSnapshot {
            window: win,
            nodes: Vec::new(),
            text_summary,
            truncated: false,
            source: SnapshotSource::FallbackOnly,
        })
    }

    fn screenshot(&self, window_id: &str, max_width: u32) -> Result<CapturedImage> {
        let (display, wid, win) = self.resolve_window(window_id)?;
        if let Some(reason) = is_permanently_excluded(&win, &self.own_pids, &[]) {
            bail!("{reason}");
        }

        let raw_png = if has_tool("import") {
            let mut cmd = Command::new("import");
            cmd.args(["-window", &wid, "png:-"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            if let Some(disp) = display.as_deref() {
                cmd.env("DISPLAY", disp);
            }
            let out = cmd.output().context("run ImageMagick import")?;
            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr);
                bail!("import screenshot failed: {}", stderr.trim());
            }
            out.stdout
        } else if has_tool("scrot") {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let tmp = std::env::temp_dir().join(format!("octet-cap-{}-{seq}.png", std::process::id()));
            let area =
                format!("{},{},{},{}", win.bounds.x, win.bounds.y, win.bounds.width, win.bounds.height);
            let mut cmd = Command::new("scrot");
            cmd.args(["-a", &area])
                .arg(&tmp)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            if let Some(disp) = display.as_deref() {
                cmd.env("DISPLAY", disp);
            }
            let out = cmd.output().context("run scrot")?;
            let read_res = std::fs::read(&tmp);
            let _ = std::fs::remove_file(&tmp);
            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr);
                bail!("scrot screenshot failed: {}", stderr.trim());
            }
            read_res.context("read temporary scrot PNG")?
        } else if has_tool("grim") {
            let geom =
                format!("{},{} {}x{}", win.bounds.x, win.bounds.y, win.bounds.width, win.bounds.height);
            let out = Command::new("grim")
                .args(["-g", &geom, "-"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output()
                .context("run grim")?;
            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr);
                bail!("grim screenshot failed: {}", stderr.trim());
            }
            out.stdout
        } else {
            bail!("No Linux screenshot tool found (install ImageMagick `import`, `scrot`, or `grim`).");
        };

        let img = reencode_png_capped(&raw_png, max_width)?;
        self.last_capture_dims.lock().unwrap().insert(window_id.to_string(), (img.width, img.height));
        Ok(img)
    }

    fn screenshot_screen(
        &self,
        _display: Option<&str>,
        max_width: u32,
        _excluded_pids: &[u32],
        extra_excluded_apps: &[String],
    ) -> Result<ScreenCapture> {
        let bounds = self.primary_display_bounds();
        let disp = DisplayInfo {
            id: "display:0".to_string(),
            name: "Primary display".to_string(),
            bounds,
            primary: true,
            scale_milli: 1000,
        };
        let mut mask_rects = self.collect_masked_rects(extra_excluded_apps);

        let raw_png = if has_tool("import") {
            let out = Command::new("import")
                .args(["-window", "root", "png:-"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output()
                .context("run ImageMagick import")?;
            if !out.status.success() {
                bail!("import screenshot failed: {}", String::from_utf8_lossy(&out.stderr).trim());
            }
            out.stdout
        } else if has_tool("scrot") {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let tmp = std::env::temp_dir().join(format!("octet-screen-{}-{seq}.png", std::process::id()));
            let out = Command::new("scrot")
                .arg("-p")
                .arg(&tmp)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .output()
                .context("run scrot")?;
            let read_res = std::fs::read(&tmp);
            let _ = std::fs::remove_file(&tmp);
            if !out.status.success() {
                bail!("scrot screenshot failed: {}", String::from_utf8_lossy(&out.stderr).trim());
            }
            read_res.context("read temporary scrot PNG")?
        } else if has_tool("grim") {
            let out = Command::new("grim")
                .args(["-c", "-"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output()
                .context("run grim")?;
            if !out.status.success() {
                bail!("grim screenshot failed: {}", String::from_utf8_lossy(&out.stderr).trim());
            }
            out.stdout
        } else {
            bail!("No Linux screenshot tool found (install ImageMagick `import`, `scrot`, or `grim`).");
        };

        mask_rects.extend(self.collect_masked_rects(extra_excluded_apps));
        let (img, masked_windows) = reencode_png_with_masks(&raw_png, max_width, &disp.bounds, &mask_rects)?;
        let actual_bounds =
            Rect { x: disp.bounds.x, y: disp.bounds.y, width: img.orig_width, height: img.orig_height };
        let disp = DisplayInfo { bounds: actual_bounds, ..disp };
        {
            let mut cache = self.last_screen_capture.lock().unwrap();
            cache.insert(disp.id.clone(), (img.width, img.height, actual_bounds));
            cache.insert("_latest".to_string(), (img.width, img.height, actual_bounds));
        }
        Ok(ScreenCapture { display: disp, image: img, masked_windows })
    }

    fn inspect_screen_target(&self, screen_point: Option<(i32, i32)>) -> PointTarget {
        let wins = self.list_windows_on_display(None, false);
        let window = match screen_point {
            Some((sx, sy)) => wins.into_iter().find(|w| {
                let xr = w.bounds.x..w.bounds.x.saturating_add(w.bounds.width as i32);
                let yr = w.bounds.y..w.bounds.y.saturating_add(w.bounds.height as i32);
                xr.contains(&sx) && yr.contains(&sy)
            }),
            None => wins.into_iter().find(|w| w.focused),
        };
        let secure_prompt = window.as_ref().is_some_and(|w| is_os_security_prompt(&w.app, &w.exe, &w.title));
        PointTarget { window, elevated: false, secure_prompt, ..Default::default() }
    }

    fn act(
        &self,
        window_id: &str,
        action: &Action,
        excluded_pids: &[u32],
        extra_excluded_apps: &[String],
    ) -> Result<ActionOutcome> {
        if let Some(reason) = self.check_kill_switch(None) {
            bail!("Stopped by user kill switch ({reason:?}).");
        }

        let (display, wid, win) = self.resolve_window(window_id)?;
        let all_pids = self.all_excluded_pids(excluded_pids);
        if let Some(reason) = is_permanently_excluded(&win, &all_pids, extra_excluded_apps) {
            bail!("{reason}");
        }

        match action {
            Action::Focus => {
                run_xdotool(display.as_deref(), &["windowactivate".into(), "--sync".into(), wid])?;
                return Ok(ActionOutcome {
                    summary: format!("Focused {}", win.title),
                    used_accessibility: true,
                    settled_ms: 0,
                });
            }
            Action::ClickRef { ref_id }
            | Action::SetValue { ref_id, .. }
            | Action::ToggleRef { ref_id }
            | Action::SelectRef { ref_id } => {
                let path = self
                    .atspi_paths
                    .lock()
                    .unwrap()
                    .get(window_id)
                    .and_then(|m| m.get(ref_id))
                    .cloned()
                    .ok_or_else(|| {
                        anyhow::anyhow!("control ref not found: {ref_id}; call snapshot() first")
                    })?;
                let path_json = serde_json::to_string(&path)?;
                let (verb, text) = match action {
                    Action::SetValue { text, .. } => ("set_value", text.as_str()),
                    _ => ("click", ""),
                };
                let mut cmd = Command::new("python3");
                cmd.args(["-c", ATSPI_ACT_SCRIPT, &win.pid.to_string(), &path_json, verb, text]);
                if let Some(disp) = display.as_deref() {
                    cmd.env("DISPLAY", disp);
                }
                let out = run_with_timeout(cmd, Duration::from_millis(ATSPI_TIMEOUT_MS))?;
                if !out.status.success() {
                    bail!("AT-SPI2 semantic action failed for {ref_id}");
                }
                return Ok(ActionOutcome {
                    summary: format!("Performed {verb} on {ref_id} via AT-SPI2"),
                    used_accessibility: true,
                    settled_ms: 0,
                });
            }
            _ => {}
        }

        let (img_w, img_h) = self
            .last_capture_dims
            .lock()
            .unwrap()
            .get(window_id)
            .copied()
            .unwrap_or((win.bounds.width, win.bounds.height));

        let mut expected_cursor = None;
        let summary = match action {
            Action::Click { x, y, button, count } => {
                let (sx, sy) = scale_coordinates(*x, *y, img_w, img_h, &win.bounds)?;
                let btn = match button {
                    MouseButton::Left => "1",
                    MouseButton::Middle => "2",
                    MouseButton::Right => "3",
                };
                let clicks = (*count).clamp(1, 3);
                run_xdotool(
                    display.as_deref(),
                    &[
                        "mousemove".into(),
                        "--sync".into(),
                        sx.to_string(),
                        sy.to_string(),
                        "click".into(),
                        "--repeat".into(),
                        clicks.to_string(),
                        btn.into(),
                    ],
                )?;
                expected_cursor = Some((sx, sy));
                format!("Clicked {button:?} ({clicks}x) at screen ({sx}, {sy})")
            }
            Action::Move { x, y } => {
                let (sx, sy) = scale_coordinates(*x, *y, img_w, img_h, &win.bounds)?;
                run_xdotool(
                    display.as_deref(),
                    &["mousemove".into(), "--sync".into(), sx.to_string(), sy.to_string()],
                )?;
                expected_cursor = Some((sx, sy));
                format!("Moved pointer to screen ({sx}, {sy})")
            }
            Action::Drag { from_x, from_y, to_x, to_y, button } => {
                let (sx0, sy0) = scale_coordinates(*from_x, *from_y, img_w, img_h, &win.bounds)?;
                let (sx1, sy1) = scale_coordinates(*to_x, *to_y, img_w, img_h, &win.bounds)?;
                let btn = match button {
                    MouseButton::Left => "1",
                    MouseButton::Middle => "2",
                    MouseButton::Right => "3",
                };
                run_xdotool(
                    display.as_deref(),
                    &[
                        "mousemove".into(),
                        "--sync".into(),
                        sx0.to_string(),
                        sy0.to_string(),
                        "mousedown".into(),
                        btn.into(),
                        "mousemove".into(),
                        "--sync".into(),
                        sx1.to_string(),
                        sy1.to_string(),
                        "mouseup".into(),
                        btn.into(),
                    ],
                )?;
                expected_cursor = Some((sx1, sy1));
                format!("Dragged {button:?} from ({sx0}, {sy0}) to ({sx1}, {sy1})")
            }
            Action::Scroll { x, y, dx, dy } => {
                let (sx, sy) = scale_coordinates(*x, *y, img_w, img_h, &win.bounds)?;
                let mut args = vec!["mousemove".into(), "--sync".into(), sx.to_string(), sy.to_string()];
                if *dy != 0 {
                    let btn = if *dy > 0 { "4" } else { "5" };
                    args.extend([
                        "click".into(),
                        "--repeat".into(),
                        dy.unsigned_abs().max(1).to_string(),
                        btn.into(),
                    ]);
                }
                if *dx != 0 {
                    let btn = if *dx > 0 { "7" } else { "6" };
                    args.extend([
                        "click".into(),
                        "--repeat".into(),
                        dx.unsigned_abs().max(1).to_string(),
                        btn.into(),
                    ]);
                }
                run_xdotool(display.as_deref(), &args)?;
                expected_cursor = Some((sx, sy));
                format!("Scrolled ({dx}, {dy}) at screen ({sx}, {sy})")
            }
            Action::Type { text } => {
                run_xdotool(
                    display.as_deref(),
                    &[
                        "windowactivate".into(),
                        "--sync".into(),
                        wid.clone(),
                        "type".into(),
                        "--delay".into(),
                        "12".into(),
                        "--clearmodifiers".into(),
                        "--".into(),
                        text.clone(),
                    ],
                )?;
                format!("Typed {} characters into {}", text.chars().count(), win.title)
            }
            Action::Key { key, modifiers } => {
                let mut combo: Vec<String> = modifiers.iter().map(|m| map_x11_key(m)).collect();
                combo.push(map_x11_key(key));
                let chord = combo.join("+");
                run_xdotool(
                    display.as_deref(),
                    &[
                        "windowactivate".into(),
                        "--sync".into(),
                        wid.clone(),
                        "key".into(),
                        "--clearmodifiers".into(),
                        "--".into(),
                        chord.clone(),
                    ],
                )?;
                format!("Pressed {chord}")
            }
            Action::Focus
            | Action::ClickRef { .. }
            | Action::SetValue { .. }
            | Action::ToggleRef { .. }
            | Action::SelectRef { .. } => unreachable!(),
        };

        thread::sleep(Duration::from_millis(SETTLE_MS));
        if display.is_none() {
            if let Some(reason) = self.check_kill_switch(expected_cursor) {
                bail!("Stopped by user kill switch ({reason:?}).");
            }
        }
        Ok(ActionOutcome { summary, used_accessibility: false, settled_ms: SETTLE_MS })
    }

    fn act_screen(
        &self,
        display: Option<&str>,
        action: &Action,
        _excluded_pids: &[u32],
        _extra_excluded_apps: &[String],
    ) -> Result<ActionOutcome> {
        if let Some(reason) = self.check_kill_switch(None) {
            bail!("Stopped by user kill switch ({reason:?}).");
        }
        let (img_w, img_h, bounds) = {
            let cache = self.last_screen_capture.lock().unwrap();
            let key = display.map(str::trim).filter(|s| !s.is_empty()).map(str::to_ascii_lowercase);
            if let Some(ref k) = key {
                cache.get(k).copied().unwrap_or_else(|| {
                    let b = self.primary_display_bounds();
                    (b.width, b.height, b)
                })
            } else if let Some(&entry) = cache.get("_latest") {
                entry
            } else {
                let b = self.primary_display_bounds();
                (b.width, b.height, b)
            }
        };

        let mut expected_cursor = None;
        let summary = match action {
            Action::Click { x, y, button, count } => {
                let (sx, sy) = scale_coordinates(*x, *y, img_w, img_h, &bounds)?;
                let btn = match button {
                    MouseButton::Left => "1",
                    MouseButton::Middle => "2",
                    MouseButton::Right => "3",
                };
                let clicks = (*count).clamp(1, 3);
                run_xdotool(
                    None,
                    &[
                        "mousemove".into(),
                        "--sync".into(),
                        sx.to_string(),
                        sy.to_string(),
                        "click".into(),
                        "--repeat".into(),
                        clicks.to_string(),
                        btn.into(),
                    ],
                )?;
                expected_cursor = Some((sx, sy));
                format!("Clicked {button:?} ({clicks}x) at screen ({sx}, {sy})")
            }
            Action::Move { x, y } => {
                let (sx, sy) = scale_coordinates(*x, *y, img_w, img_h, &bounds)?;
                run_xdotool(None, &["mousemove".into(), "--sync".into(), sx.to_string(), sy.to_string()])?;
                expected_cursor = Some((sx, sy));
                format!("Moved pointer to screen ({sx}, {sy})")
            }
            Action::Drag { from_x, from_y, to_x, to_y, button } => {
                let (sx0, sy0) = scale_coordinates(*from_x, *from_y, img_w, img_h, &bounds)?;
                let (sx1, sy1) = scale_coordinates(*to_x, *to_y, img_w, img_h, &bounds)?;
                let btn = match button {
                    MouseButton::Left => "1",
                    MouseButton::Middle => "2",
                    MouseButton::Right => "3",
                };
                run_xdotool(
                    None,
                    &[
                        "mousemove".into(),
                        "--sync".into(),
                        sx0.to_string(),
                        sy0.to_string(),
                        "mousedown".into(),
                        btn.into(),
                        "mousemove".into(),
                        "--sync".into(),
                        sx1.to_string(),
                        sy1.to_string(),
                        "mouseup".into(),
                        btn.into(),
                    ],
                )?;
                expected_cursor = Some((sx1, sy1));
                format!("Dragged {button:?} from ({sx0}, {sy0}) to ({sx1}, {sy1})")
            }
            Action::Scroll { x, y, dx, dy } => {
                let (sx, sy) = scale_coordinates(*x, *y, img_w, img_h, &bounds)?;
                let mut args = vec!["mousemove".into(), "--sync".into(), sx.to_string(), sy.to_string()];
                if *dy != 0 {
                    let btn = if *dy > 0 { "4" } else { "5" };
                    args.extend([
                        "click".into(),
                        "--repeat".into(),
                        dy.unsigned_abs().max(1).to_string(),
                        btn.into(),
                    ]);
                }
                if *dx != 0 {
                    let btn = if *dx > 0 { "7" } else { "6" };
                    args.extend([
                        "click".into(),
                        "--repeat".into(),
                        dx.unsigned_abs().max(1).to_string(),
                        btn.into(),
                    ]);
                }
                run_xdotool(None, &args)?;
                expected_cursor = Some((sx, sy));
                format!("Scrolled ({dx}, {dy}) at screen ({sx}, {sy})")
            }
            Action::Type { text } => {
                run_xdotool(
                    None,
                    &[
                        "type".into(),
                        "--delay".into(),
                        "12".into(),
                        "--clearmodifiers".into(),
                        "--".into(),
                        text.clone(),
                    ],
                )?;
                format!("Typed {} characters", text.chars().count())
            }
            Action::Key { key, modifiers } => {
                let mut combo: Vec<String> = modifiers.iter().map(|m| map_x11_key(m)).collect();
                combo.push(map_x11_key(key));
                let chord = combo.join("+");
                run_xdotool(None, &["key".into(), "--clearmodifiers".into(), "--".into(), chord.clone()])?;
                format!("Pressed {chord}")
            }
            Action::Focus
            | Action::ClickRef { .. }
            | Action::SetValue { .. }
            | Action::ToggleRef { .. }
            | Action::SelectRef { .. } => {
                bail!("Accessibility ref and focus actions require a `window` id.");
            }
        };

        thread::sleep(Duration::from_millis(SETTLE_MS));
        if let Some(reason) = self.check_kill_switch(expected_cursor) {
            bail!("Stopped by user kill switch ({reason:?}).");
        }
        Ok(ActionOutcome { summary, used_accessibility: false, settled_ms: SETTLE_MS })
    }

    fn launch(&self, req: &LaunchRequest) -> Result<LaunchResult> {
        if let Some(reason) = is_app_permanently_excluded(&req.app, &req.app, &[]) {
            bail!("{reason}");
        }
        if req.app.trim().is_empty() {
            bail!("application name must not be empty");
        }

        let mut cmd = Command::new(&req.app);
        cmd.args(&req.args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        if let Some(cwd) = &req.cwd {
            cmd.current_dir(cwd);
        }

        let virtual_desktop = if req.isolated {
            let disp = self.ensure_xvfb()?;
            cmd.env("DISPLAY", &disp);
            true
        } else {
            false
        };

        let child = cmd.spawn().with_context(|| format!("launch {}", req.app))?;
        Ok(LaunchResult {
            pid: Some(child.id()),
            window_id: None,
            virtual_desktop,
            note: if virtual_desktop {
                format!("Launched {} inside private Xvfb display.", req.app)
            } else {
                format!("Launched {} on the active X11 display.", req.app)
            },
        })
    }

    fn check_kill_switch(&self, expected_cursor: Option<(i32, i32)>) -> Option<KillReason> {
        if let Some((ex, ey)) = expected_cursor {
            if has_tool("xdotool") && std::env::var_os("DISPLAY").is_some() {
                let out = Command::new("xdotool")
                    .args(["getmouselocation", "--shell"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .output()
                    .ok()?;
                if out.status.success() {
                    let text = String::from_utf8_lossy(&out.stdout);
                    let mut mx = None;
                    let mut my = None;
                    for line in text.lines() {
                        if let Some(v) = line.strip_prefix("X=") {
                            mx = v.trim().parse::<i32>().ok();
                        } else if let Some(v) = line.strip_prefix("Y=") {
                            my = v.trim().parse::<i32>().ok();
                        }
                    }
                    if let (Some(cx), Some(cy)) = (mx, my) {
                        let dx = (cx - ex).abs();
                        let dy = (cy - ey).abs();
                        let delta_px =
                            (((dx as i64 * dx as i64 + dy as i64 * dy as i64) as f64).sqrt().round()) as i32;
                        if delta_px > KILL_DRIFT_PX {
                            return Some(KillReason::UserMovedMouse { delta_px });
                        }
                    }
                }
            }
        }
        None
    }

    fn sandbox_state(&self) -> SandboxState {
        self.sandbox.lock().unwrap().state.clone()
    }

    fn sandbox_start(&self, req: &SandboxLaunch) -> Result<SandboxState> {
        let _ = self.sandbox_stop();
        match req.backend {
            SandboxBackend::VirtualDesktop => {
                let disp = self.ensure_xvfb()?;
                let mut rt = self.sandbox.lock().unwrap();
                rt.state = SandboxState {
                    active: true,
                    backend: Some(SandboxBackend::VirtualDesktop),
                    display: Some(disp.clone()),
                    note: format!("Private Xvfb virtual desktop running on {disp}."),
                };
                Ok(rt.state.clone())
            }
            SandboxBackend::DockerDesktop => {
                if !detect_docker() {
                    bail!("Docker CLI was not found on PATH.");
                }
                let name = format!("octet-computer-{}", std::process::id());
                let vnc_port = 15900u16;
                let image = std::env::var("OCTET_COMPUTER_DOCKER_IMAGE")
                    .unwrap_or_else(|_| "ghcr.io/octet/computer-desktop:latest".to_string());
                let args = build_docker_desktop_args(
                    &name,
                    &image,
                    vnc_port,
                    req.project_dir.as_deref(),
                    req.network,
                    req.read_only_project,
                )?;
                let out = Command::new("docker")
                    .args(&args)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped())
                    .output()
                    .context("run docker desktop sandbox")?;
                if !out.status.success() {
                    let stderr = String::from_utf8_lossy(&out.stderr);
                    bail!("docker run failed: {}", stderr.trim());
                }
                let mut rt = self.sandbox.lock().unwrap();
                rt.docker_container = Some(name);
                rt.state = SandboxState {
                    active: true,
                    backend: Some(SandboxBackend::DockerDesktop),
                    display: Some(format!("127.0.0.1:{vnc_port}")),
                    note: format!("Docker desktop sandbox started on 127.0.0.1:{vnc_port}."),
                };
                Ok(rt.state.clone())
            }
            SandboxBackend::WindowsSandbox => bail!("Windows Sandbox is only available on Windows."),
        }
    }

    fn sandbox_stop(&self) -> Result<SandboxState> {
        let mut rt = self.sandbox.lock().unwrap();
        rt.xvfb.take();
        if let Some(container) = rt.docker_container.take() {
            let _ = Command::new("docker")
                .args(["rm", "-f", &container])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        rt.state = SandboxState {
            active: false,
            backend: None,
            display: None,
            note: "Sandbox stopped.".to_string(),
        };
        Ok(rt.state.clone())
    }
}
