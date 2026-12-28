//! macOS Computer Use driver using only Apple system frameworks
//! (`CoreFoundation`, `CoreGraphics`, `ApplicationServices`) plus
//! `/usr/sbin/screencapture` and `/usr/bin/open`.

use crate::image::reencode_png_capped;
use crate::policy::{is_app_permanently_excluded, is_permanently_excluded, scale_coordinates};
use crate::sandbox::{build_docker_desktop_args, detect_docker};
use crate::{
    summarize_snapshot, Action, ActionOutcome, CapturedImage, Driver, KillReason, LaunchRequest,
    LaunchResult, MouseButton, PlatformCapabilities, Rect, SandboxBackend, SandboxLaunch, SandboxState,
    SnapshotSource, UiNode, WindowInfo, WindowSnapshot,
};
use anyhow::{bail, Context, Result};
use core_foundation::array::{CFArray, CFArrayRef};
use core_foundation::base::{CFRelease, CFRetain, CFType, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use core_graphics::event::{
    CGEvent, CGEventFlags, CGEventTapLocation, CGEventType, CGKeyCode, CGMouseButton, EventField, KeyCode,
    ScrollEventUnit,
};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use core_graphics::geometry::{CGPoint, CGRect, CGSize};
use core_graphics::window::{
    copy_window_info, kCGNullWindowID, kCGWindowBounds, kCGWindowLayer, kCGWindowListExcludeDesktopElements,
    kCGWindowListOptionOnScreenOnly, kCGWindowName, kCGWindowNumber, kCGWindowOwnerName, kCGWindowOwnerPID,
};
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

const SETTLE_MS: u64 = 150;
const KILL_DRIFT_PX: i32 = 40;
const MAX_AX_DEPTH: usize = 24;
const DEFAULT_MAX_NODES: usize = 200;
const HARD_MAX_NODES: usize = 500;
const AX_ERROR_SUCCESS: i32 = 0;
const AX_VALUE_CGPOINT: u32 = 1;
const AX_VALUE_CGSIZE: u32 = 2;
const HID_SYSTEM_STATE: i32 = 1;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

type AXUIElementRef = *const c_void;

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> bool;
    fn AXUIElementCreateApplication(pid: libc::pid_t) -> AXUIElementRef;
    fn AXUIElementCopyAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: *mut CFTypeRef,
    ) -> i32;
    fn AXUIElementSetAttributeValue(element: AXUIElementRef, attribute: CFStringRef, value: CFTypeRef)
        -> i32;
    fn AXUIElementCopyActionNames(element: AXUIElementRef, names: *mut CFArrayRef) -> i32;
    fn AXUIElementPerformAction(element: AXUIElementRef, action: CFStringRef) -> i32;
    fn AXValueGetValue(value: CFTypeRef, value_type: u32, value_ptr: *mut c_void) -> bool;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGEventSourceKeyState(state_id: i32, key: CGKeyCode) -> bool;
}

/// Owned, retained `AXUIElementRef` released automatically on drop.
struct AxElement(AXUIElementRef);

// Apple's AXUIElementRef is an opaque CFType backed by Mach IPC and safe to
// hold inside a Mutex across threads.
unsafe impl Send for AxElement {}

impl AxElement {
    fn from_retained(raw: AXUIElementRef) -> Option<Self> {
        if raw.is_null() {
            None
        } else {
            Some(Self(raw))
        }
    }

    fn retain_unowned(raw: AXUIElementRef) -> Option<Self> {
        if raw.is_null() {
            None
        } else {
            unsafe {
                CFRetain(raw);
            }
            Some(Self(raw))
        }
    }

    fn copy_attr(&self, name: &str) -> Option<CFType> {
        let key = CFString::new(name);
        let mut out: CFTypeRef = std::ptr::null();
        let err = unsafe { AXUIElementCopyAttributeValue(self.0, key.as_concrete_TypeRef(), &mut out) };
        if err == AX_ERROR_SUCCESS && !out.is_null() {
            Some(unsafe { CFType::wrap_under_create_rule(out) })
        } else {
            None
        }
    }

    fn copy_string(&self, name: &str) -> Option<String> {
        self.copy_attr(name)?.downcast::<CFString>().map(|s| s.to_string())
    }

    fn copy_bool(&self, name: &str) -> Option<bool> {
        self.copy_attr(name)?.downcast::<CFBoolean>().map(bool::from)
    }

    fn copy_bounds(&self) -> Option<Rect> {
        let pos_val = self.copy_attr("AXPosition")?;
        let size_val = self.copy_attr("AXSize")?;
        let mut pt = CGPoint::new(0.0, 0.0);
        let mut sz = CGSize::new(0.0, 0.0);
        let ok_pt = unsafe {
            AXValueGetValue(pos_val.as_CFTypeRef(), AX_VALUE_CGPOINT, &mut pt as *mut CGPoint as *mut c_void)
        };
        let ok_sz = unsafe {
            AXValueGetValue(size_val.as_CFTypeRef(), AX_VALUE_CGSIZE, &mut sz as *mut CGSize as *mut c_void)
        };
        if ok_pt && ok_sz && sz.width > 0.0 && sz.height > 0.0 {
            Some(Rect {
                x: pt.x.round() as i32,
                y: pt.y.round() as i32,
                width: sz.width.round() as u32,
                height: sz.height.round() as u32,
            })
        } else {
            None
        }
    }

    fn copy_children(&self, attr: &str) -> Vec<AxElement> {
        let key = CFString::new(attr);
        let mut out: CFTypeRef = std::ptr::null();
        let err = unsafe { AXUIElementCopyAttributeValue(self.0, key.as_concrete_TypeRef(), &mut out) };
        if err != AX_ERROR_SUCCESS || out.is_null() {
            return Vec::new();
        }
        let arr: CFArray<*const c_void> = unsafe { CFArray::wrap_under_create_rule(out as CFArrayRef) };
        let mut children = Vec::with_capacity(arr.len().max(0) as usize);
        for i in 0..arr.len() {
            if let Some(item) = arr.get(i) {
                if let Some(el) = AxElement::retain_unowned(*item) {
                    children.push(el);
                }
            }
        }
        children
    }

    fn copy_actions(&self) -> Vec<String> {
        let mut out: CFArrayRef = std::ptr::null();
        let err = unsafe { AXUIElementCopyActionNames(self.0, &mut out) };
        if err != AX_ERROR_SUCCESS || out.is_null() {
            return Vec::new();
        }
        let arr: CFArray<*const c_void> = unsafe { CFArray::wrap_under_create_rule(out) };
        let mut names = Vec::new();
        for i in 0..arr.len() {
            if let Some(item) = arr.get(i) {
                if !(*item).is_null() {
                    let cf = unsafe { CFType::wrap_under_get_rule(*item) };
                    if let Some(s) = cf.downcast::<CFString>() {
                        names.push(s.to_string());
                    }
                }
            }
        }
        names
    }

    fn perform_action(&self, action: &str) -> Result<()> {
        let cf = CFString::new(action);
        let err = unsafe { AXUIElementPerformAction(self.0, cf.as_concrete_TypeRef()) };
        if err != AX_ERROR_SUCCESS {
            bail!("AXUIElementPerformAction({action}) failed with AXError {err}");
        }
        Ok(())
    }

    fn set_string_attr(&self, attr: &str, value: &str) -> Result<()> {
        let key = CFString::new(attr);
        let val = CFString::new(value);
        let err =
            unsafe { AXUIElementSetAttributeValue(self.0, key.as_concrete_TypeRef(), val.as_CFTypeRef()) };
        if err != AX_ERROR_SUCCESS {
            bail!("AXUIElementSetAttributeValue({attr}) failed with AXError {err}");
        }
        Ok(())
    }

    fn set_bool_attr(&self, attr: &str, value: bool) -> Result<()> {
        let key = CFString::new(attr);
        let val = CFBoolean::from(value);
        let err =
            unsafe { AXUIElementSetAttributeValue(self.0, key.as_concrete_TypeRef(), val.as_CFTypeRef()) };
        if err != AX_ERROR_SUCCESS {
            bail!("AXUIElementSetAttributeValue({attr}) failed with AXError {err}");
        }
        Ok(())
    }
}

impl Clone for AxElement {
    fn clone(&self) -> Self {
        unsafe {
            CFRetain(self.0);
        }
        Self(self.0)
    }
}

impl Drop for AxElement {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CFRelease(self.0);
            }
        }
    }
}

struct MacosSandboxRuntime {
    state: SandboxState,
    docker_container: Option<String>,
}

pub struct MacosDriver {
    own_pids: Vec<u32>,
    ax_cache: Mutex<HashMap<String, HashMap<String, AxElement>>>,
    last_capture_dims: Mutex<HashMap<String, (u32, u32)>>,
    sandbox: Mutex<MacosSandboxRuntime>,
}

impl MacosDriver {
    pub fn new(own_pids: Vec<u32>) -> Self {
        Self {
            own_pids,
            ax_cache: Mutex::new(HashMap::new()),
            last_capture_dims: Mutex::new(HashMap::new()),
            sandbox: Mutex::new(MacosSandboxRuntime {
                state: SandboxState {
                    active: false,
                    backend: None,
                    display: None,
                    note: "No sandbox is running.".to_string(),
                },
                docker_container: None,
            }),
        }
    }

    fn all_excluded_pids(&self, extra: &[u32]) -> Vec<u32> {
        let mut pids = self.own_pids.clone();
        pids.extend_from_slice(extra);
        pids
    }

    fn enumerate_all_windows(&self) -> Vec<WindowInfo> {
        let opts = kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements;
        let Some(arr) = copy_window_info(opts, kCGNullWindowID) else {
            return Vec::new();
        };

        let mut windows = Vec::new();
        let mut first_normal = true;
        for i in 0..arr.len() {
            let Some(item) = arr.get(i) else { continue };
            if (*item).is_null() {
                continue;
            }
            let dict = unsafe {
                CFDictionary::<*const c_void, *const c_void>::wrap_under_get_rule(*item as CFDictionaryRef)
            };

            let layer = dict_i64(&dict, unsafe { kCGWindowLayer }).unwrap_or(0);
            if layer != 0 {
                continue;
            }
            let Some(wid) = dict_i64(&dict, unsafe { kCGWindowNumber }).and_then(|v| u32::try_from(v).ok())
            else {
                continue;
            };
            let pid = dict_i64(&dict, unsafe { kCGWindowOwnerPID })
                .and_then(|v| u32::try_from(v).ok())
                .unwrap_or(0);
            let owner = dict_string(&dict, unsafe { kCGWindowOwnerName }).unwrap_or_default();
            let title = dict_string(&dict, unsafe { kCGWindowName }).unwrap_or_default();
            let Some(bounds_rect) = dict_bounds(&dict, unsafe { kCGWindowBounds }) else {
                continue;
            };
            if bounds_rect.width == 0 || bounds_rect.height == 0 {
                continue;
            }

            let focused = first_normal;
            first_normal = false;

            windows.push(WindowInfo {
                id: format!("cg:{wid}"),
                app: owner.clone(),
                exe: owner,
                title: if title.is_empty() { format!("Window {wid}") } else { title },
                pid,
                bounds: bounds_rect,
                focused,
                minimized: false,
                virtual_desktop: false,
                scale_milli: 1000,
            });
        }
        windows
    }

    fn find_window(&self, window_id: &str) -> Result<(u32, WindowInfo)> {
        let raw = window_id
            .strip_prefix("cg:")
            .ok_or_else(|| anyhow::anyhow!("invalid macOS window id: {window_id}"))?;
        let wid: u32 = raw.parse().with_context(|| format!("invalid CGWindowID: {window_id}"))?;
        let win = self
            .enumerate_all_windows()
            .into_iter()
            .find(|w| w.id == window_id)
            .ok_or_else(|| anyhow::anyhow!("window not found or not on screen: {window_id}"))?;
        Ok((wid, win))
    }

    fn check_point_not_occluded_by_excluded(
        &self,
        target_id: &str,
        sx: i32,
        sy: i32,
        excluded_pids: &[u32],
        extra_excluded_apps: &[String],
    ) -> Result<()> {
        for win in self.enumerate_all_windows() {
            let x_range = win.bounds.x..win.bounds.x.saturating_add(win.bounds.width as i32);
            let y_range = win.bounds.y..win.bounds.y.saturating_add(win.bounds.height as i32);
            let inside = x_range.contains(&sx) && y_range.contains(&sy);
            if !inside {
                continue;
            }
            if win.id == target_id {
                return Ok(());
            }
            if let Some(reason) = is_permanently_excluded(&win, excluded_pids, extra_excluded_apps) {
                bail!("Refusing pointer action because an excluded window covers ({sx}, {sy}): {reason}");
            }
            return Ok(());
        }
        Ok(())
    }
}

impl Drop for MacosDriver {
    fn drop(&mut self) {
        let _ = self.sandbox_stop();
    }
}

fn dict_i64(dict: &CFDictionary<*const c_void, *const c_void>, key: CFStringRef) -> Option<i64> {
    let val = dict.find(key as *const c_void)?;
    if (*val).is_null() {
        return None;
    }
    let cf = unsafe { CFType::wrap_under_get_rule(*val) };
    cf.downcast::<CFNumber>()?.to_i64()
}

fn dict_string(dict: &CFDictionary<*const c_void, *const c_void>, key: CFStringRef) -> Option<String> {
    let val = dict.find(key as *const c_void)?;
    if (*val).is_null() {
        return None;
    }
    let cf = unsafe { CFType::wrap_under_get_rule(*val) };
    cf.downcast::<CFString>().map(|s| s.to_string())
}

fn dict_bounds(dict: &CFDictionary<*const c_void, *const c_void>, key: CFStringRef) -> Option<Rect> {
    let val = dict.find(key as *const c_void)?;
    if (*val).is_null() {
        return None;
    }
    let cf = unsafe { CFType::wrap_under_get_rule(*val) };
    let bounds_dict = cf.downcast::<CFDictionary>()?;
    let cg = CGRect::from_dict_representation(&bounds_dict)?;
    if cg.size.width <= 0.0 || cg.size.height <= 0.0 {
        return None;
    }
    Some(Rect {
        x: cg.origin.x.round() as i32,
        y: cg.origin.y.round() as i32,
        width: cg.size.width.round() as u32,
        height: cg.size.height.round() as u32,
    })
}

fn normalize_ax_role(role: &str) -> String {
    role.strip_prefix("AX").unwrap_or(role).to_ascii_lowercase()
}

fn map_macos_key(name: &str) -> Result<CGKeyCode> {
    let lower = name.trim().to_ascii_lowercase();
    let code = match lower.as_str() {
        "enter" | "return" => KeyCode::RETURN,
        "tab" => KeyCode::TAB,
        "space" | " " => KeyCode::SPACE,
        "backspace" | "bs" => KeyCode::DELETE,
        "delete" | "del" => KeyCode::FORWARD_DELETE,
        "escape" | "esc" => KeyCode::ESCAPE,
        "up" | "arrowup" => KeyCode::UP_ARROW,
        "down" | "arrowdown" => KeyCode::DOWN_ARROW,
        "left" | "arrowleft" => KeyCode::LEFT_ARROW,
        "right" | "arrowright" => KeyCode::RIGHT_ARROW,
        "home" => KeyCode::HOME,
        "end" => KeyCode::END,
        "pageup" | "pgup" => KeyCode::PAGE_UP,
        "pagedown" | "pgdn" => KeyCode::PAGE_DOWN,
        "f1" => KeyCode::F1,
        "f2" => KeyCode::F2,
        "f3" => KeyCode::F3,
        "f4" => KeyCode::F4,
        "f5" => KeyCode::F5,
        "f6" => KeyCode::F6,
        "f7" => KeyCode::F7,
        "f8" => KeyCode::F8,
        "f9" => KeyCode::F9,
        "f10" => KeyCode::F10,
        "f11" => KeyCode::F11,
        "f12" => KeyCode::F12,
        "a" => KeyCode::ANSI_A,
        "b" => KeyCode::ANSI_B,
        "c" => KeyCode::ANSI_C,
        "d" => KeyCode::ANSI_D,
        "e" => KeyCode::ANSI_E,
        "f" => KeyCode::ANSI_F,
        "g" => KeyCode::ANSI_G,
        "h" => KeyCode::ANSI_H,
        "i" => KeyCode::ANSI_I,
        "j" => KeyCode::ANSI_J,
        "k" => KeyCode::ANSI_K,
        "l" => KeyCode::ANSI_L,
        "m" => KeyCode::ANSI_M,
        "n" => KeyCode::ANSI_N,
        "o" => KeyCode::ANSI_O,
        "p" => KeyCode::ANSI_P,
        "q" => KeyCode::ANSI_Q,
        "r" => KeyCode::ANSI_R,
        "s" => KeyCode::ANSI_S,
        "t" => KeyCode::ANSI_T,
        "u" => KeyCode::ANSI_U,
        "v" => KeyCode::ANSI_V,
        "w" => KeyCode::ANSI_W,
        "x" => KeyCode::ANSI_X,
        "y" => KeyCode::ANSI_Y,
        "z" => KeyCode::ANSI_Z,
        "0" => KeyCode::ANSI_0,
        "1" => KeyCode::ANSI_1,
        "2" => KeyCode::ANSI_2,
        "3" => KeyCode::ANSI_3,
        "4" => KeyCode::ANSI_4,
        "5" => KeyCode::ANSI_5,
        "6" => KeyCode::ANSI_6,
        "7" => KeyCode::ANSI_7,
        "8" => KeyCode::ANSI_8,
        "9" => KeyCode::ANSI_9,
        "-" | "minus" | "subtract" => KeyCode::ANSI_MINUS,
        "=" | "equal" | "equals" | "+" | "plus" => KeyCode::ANSI_EQUAL,
        "[" | "bracketleft" => KeyCode::ANSI_LEFT_BRACKET,
        "]" | "bracketright" => KeyCode::ANSI_RIGHT_BRACKET,
        "\\" | "backslash" => KeyCode::ANSI_BACKSLASH,
        ";" | "semicolon" => KeyCode::ANSI_SEMICOLON,
        "'" | "quote" | "apostrophe" => KeyCode::ANSI_QUOTE,
        "," | "comma" => KeyCode::ANSI_COMMA,
        "." | "period" | "dot" => KeyCode::ANSI_PERIOD,
        "/" | "slash" => KeyCode::ANSI_SLASH,
        "`" | "backquote" | "grave" | "tilde" => KeyCode::ANSI_GRAVE,
        _ => bail!("unsupported key name on macOS: {name:?}"),
    };
    Ok(code)
}

fn map_macos_flags(modifiers: &[String]) -> Result<CGEventFlags> {
    let mut flags = CGEventFlags::CGEventFlagNull;
    for m in modifiers {
        match m.trim().to_ascii_lowercase().as_str() {
            "cmd" | "command" | "meta" | "super" => flags |= CGEventFlags::CGEventFlagCommand,
            "ctrl" | "control" => flags |= CGEventFlags::CGEventFlagControl,
            "alt" | "option" => flags |= CGEventFlags::CGEventFlagAlternate,
            "shift" => flags |= CGEventFlags::CGEventFlagShift,
            other => bail!("unsupported modifier on macOS: {other:?}"),
        }
    }
    Ok(flags)
}

fn find_ax_window(pid: u32, title: &str) -> Option<(AxElement, AxElement)> {
    let app = AxElement::from_retained(unsafe { AXUIElementCreateApplication(pid as libc::pid_t) })?;
    let windows = app.copy_children("AXWindows");
    if windows.is_empty() {
        return None;
    }
    let matched = windows
        .iter()
        .find(|w| w.copy_string("AXTitle").as_deref() == Some(title))
        .cloned()
        .unwrap_or_else(|| windows[0].clone());
    Some((app, matched))
}

impl Driver for MacosDriver {
    fn capabilities(&self) -> PlatformCapabilities {
        let ax_ready = unsafe { AXIsProcessTrusted() };
        let screen_ready = unsafe { CGPreflightScreenCaptureAccess() };
        let mut sandbox_backends = Vec::new();
        if detect_docker() {
            sandbox_backends.push("docker_desktop".to_string());
        }
        let mut hints = Vec::new();
        if !ax_ready {
            hints.push("Enable Octet in System Settings -> Privacy & Security -> Accessibility.");
        }
        if !screen_ready {
            hints.push("Enable Octet in System Settings -> Privacy & Security -> Screen Recording.");
        }
        PlatformCapabilities {
            os: "macos".to_string(),
            accessibility_ready: ax_ready,
            screen_capture_ready: screen_ready,
            input_ready: ax_ready,
            virtual_desktop_ready: false,
            sandbox_backends,
            missing_tools: Vec::new(),
            permissions_hint: if hints.is_empty() { None } else { Some(hints.join(" ")) },
        }
    }

    fn list_windows(&self, _include_virtual: bool) -> Result<Vec<WindowInfo>> {
        Ok(self
            .enumerate_all_windows()
            .into_iter()
            .filter(|w| is_permanently_excluded(w, &self.own_pids, &[]).is_none())
            .collect())
    }

    fn snapshot(&self, window_id: &str, max_nodes: usize) -> Result<WindowSnapshot> {
        let (_wid, win) = self.find_window(window_id)?;
        if let Some(reason) = is_permanently_excluded(&win, &self.own_pids, &[]) {
            bail!("{reason}");
        }

        if !unsafe { AXIsProcessTrusted() } {
            let text_summary = format!(
                "{} ({}): Accessibility permission is not granted; use screenshot and coordinate actions or grant Accessibility access.",
                win.title, win.app
            );
            return Ok(WindowSnapshot {
                window: win,
                nodes: Vec::new(),
                text_summary,
                truncated: false,
                source: SnapshotSource::FallbackOnly,
            });
        }

        let Some((_app_el, ax_win)) = find_ax_window(win.pid, &win.title) else {
            let text_summary = summarize_snapshot(&win, &[], SnapshotSource::FallbackOnly, false);
            return Ok(WindowSnapshot {
                window: win,
                nodes: Vec::new(),
                text_summary,
                truncated: false,
                source: SnapshotSource::FallbackOnly,
            });
        };

        let cap = if max_nodes == 0 { DEFAULT_MAX_NODES } else { max_nodes.clamp(1, HARD_MAX_NODES) };
        let mut nodes = Vec::new();
        let mut refs: HashMap<String, AxElement> = HashMap::new();
        let mut queue: VecDeque<(AxElement, usize)> = VecDeque::new();
        queue.push_back((ax_win, 0));

        let mut truncated = false;
        let mut visited = 0usize;
        let visit_limit = cap.saturating_mul(12).max(1200);

        while let Some((elem, depth)) = queue.pop_front() {
            visited += 1;
            if visited > visit_limit {
                truncated = true;
                break;
            }

            if depth > 0 {
                let role_raw = elem.copy_string("AXRole").unwrap_or_else(|| "control".to_string());
                let role = normalize_ax_role(&role_raw);
                let name = elem
                    .copy_string("AXTitle")
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| elem.copy_string("AXDescription"))
                    .unwrap_or_default();
                let value = elem.copy_string("AXValue").and_then(crate::non_empty_value);
                let enabled = elem.copy_bool("AXEnabled").unwrap_or(true);
                let focused = elem.copy_bool("AXFocused").unwrap_or(false);
                let bounds = elem.copy_bounds();
                let raw_actions = elem.copy_actions();
                let mut actions = Vec::new();
                if raw_actions.iter().any(|a| a == "AXPress") {
                    actions.push("click".to_string());
                }
                if role == "textfield" || role == "textarea" || role == "combobox" || role == "searchfield" {
                    actions.push("set_value".to_string());
                }
                let checked = if role == "checkbox" {
                    elem.copy_attr("AXValue")
                        .and_then(|v| v.downcast::<CFNumber>())
                        .and_then(|n| n.to_i64())
                        .map(|n| n != 0)
                } else {
                    None
                };

                let interesting =
                    crate::is_meaningful_ui_node(&role, &name, value.as_deref(), checked, &actions, focused);
                if interesting {
                    if nodes.len() >= cap {
                        truncated = true;
                        break;
                    }
                    let ref_id = format!("e{}", nodes.len() + 1);
                    refs.insert(ref_id.clone(), elem.clone());
                    nodes.push(UiNode {
                        ref_id,
                        role,
                        name,
                        value,
                        enabled,
                        checked,
                        focused,
                        bounds,
                        actions,
                    });
                }
            }

            if depth < MAX_AX_DEPTH {
                for child in elem.copy_children("AXChildren") {
                    queue.push_back((child, depth + 1));
                }
            }
        }

        let mut cache = self.ax_cache.lock().unwrap();
        if cache.len() >= 16 && !cache.contains_key(window_id) {
            cache.clear();
        }
        cache.insert(window_id.to_string(), refs);

        let source =
            if nodes.is_empty() { SnapshotSource::FallbackOnly } else { SnapshotSource::Accessibility };
        let text_summary = summarize_snapshot(&win, &nodes, source, truncated);
        Ok(WindowSnapshot { window: win, nodes, text_summary, truncated, source })
    }

    fn screenshot(&self, window_id: &str, max_width: u32) -> Result<CapturedImage> {
        let (wid, win) = self.find_window(window_id)?;
        if let Some(reason) = is_permanently_excluded(&win, &self.own_pids, &[]) {
            bail!("{reason}");
        }

        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = std::env::temp_dir().join(format!("octet-cap-{}-{seq}.png", std::process::id()));
        let status = Command::new("/usr/sbin/screencapture")
            .args(["-l", &wid.to_string(), "-x", "-o"])
            .arg(&tmp)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .context("run /usr/sbin/screencapture")?;

        let read_res = std::fs::read(&tmp);
        let _ = std::fs::remove_file(&tmp);

        if !status.status.success() {
            let stderr = String::from_utf8_lossy(&status.stderr);
            bail!("screencapture failed (check Screen Recording permission): {}", stderr.trim());
        }
        let raw_png = read_res.context("read temporary screencapture PNG")?;
        let img = reencode_png_capped(&raw_png, max_width)?;
        self.last_capture_dims.lock().unwrap().insert(window_id.to_string(), (img.width, img.height));
        Ok(img)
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

        let (_wid, win) = self.find_window(window_id)?;
        let all_pids = self.all_excluded_pids(excluded_pids);
        if let Some(reason) = is_permanently_excluded(&win, &all_pids, extra_excluded_apps) {
            bail!("{reason}");
        }

        match action {
            Action::Focus => {
                if let Some((app_el, ax_win)) = find_ax_window(win.pid, &win.title) {
                    let _ = app_el.set_bool_attr("AXFrontmost", true);
                    let _ = ax_win.perform_action("AXRaise");
                }
                return Ok(ActionOutcome {
                    summary: format!("Focused {}", win.title),
                    used_accessibility: true,
                    settled_ms: 0,
                });
            }
            Action::ClickRef { ref_id } | Action::ToggleRef { ref_id } | Action::SelectRef { ref_id } => {
                let elem = self
                    .ax_cache
                    .lock()
                    .unwrap()
                    .get(window_id)
                    .and_then(|m| m.get(ref_id))
                    .cloned()
                    .ok_or_else(|| {
                        anyhow::anyhow!("control ref not found: {ref_id}; call snapshot() first")
                    })?;
                elem.perform_action("AXPress")?;
                return Ok(ActionOutcome {
                    summary: format!("Activated {ref_id} via macOS Accessibility"),
                    used_accessibility: true,
                    settled_ms: 0,
                });
            }
            Action::SetValue { ref_id, text } => {
                let elem = self
                    .ax_cache
                    .lock()
                    .unwrap()
                    .get(window_id)
                    .and_then(|m| m.get(ref_id))
                    .cloned()
                    .ok_or_else(|| {
                        anyhow::anyhow!("control ref not found: {ref_id}; call snapshot() first")
                    })?;
                elem.set_string_attr("AXValue", text)?;
                return Ok(ActionOutcome {
                    summary: format!("Set value of {ref_id} via macOS Accessibility"),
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

        let src = CGEventSource::new(CGEventSourceStateID::HIDSystemState).map_err(|_| {
            anyhow::anyhow!("failed to create CGEventSource (check Accessibility permission)")
        })?;

        let mut expected_cursor = None;
        let summary = match action {
            Action::Click { x, y, button, count } => {
                if !win.focused {
                    if let Some((app_el, ax_win)) = find_ax_window(win.pid, &win.title) {
                        let _ = app_el.set_bool_attr("AXFrontmost", true);
                        let _ = ax_win.perform_action("AXRaise");
                        thread::sleep(Duration::from_millis(40));
                    }
                }
                let (sx, sy) = scale_coordinates(*x, *y, img_w, img_h, &win.bounds)?;
                self.check_point_not_occluded_by_excluded(window_id, sx, sy, &all_pids, extra_excluded_apps)?;
                let pt = CGPoint::new(sx as f64, sy as f64);
                let (down_ty, up_ty, btn) = match button {
                    MouseButton::Left => {
                        (CGEventType::LeftMouseDown, CGEventType::LeftMouseUp, CGMouseButton::Left)
                    }
                    MouseButton::Right => {
                        (CGEventType::RightMouseDown, CGEventType::RightMouseUp, CGMouseButton::Right)
                    }
                    MouseButton::Middle => {
                        (CGEventType::OtherMouseDown, CGEventType::OtherMouseUp, CGMouseButton::Center)
                    }
                };
                let clicks = (*count).clamp(1, 3);
                for n in 1..=clicks {
                    let down = CGEvent::new_mouse_event(src.clone(), down_ty, pt, btn)
                        .map_err(|_| anyhow::anyhow!("CGEvent::new_mouse_event failed"))?;
                    down.set_integer_value_field(EventField::MOUSE_EVENT_CLICK_STATE, n as i64);
                    down.post(CGEventTapLocation::HID);

                    let up = CGEvent::new_mouse_event(src.clone(), up_ty, pt, btn)
                        .map_err(|_| anyhow::anyhow!("CGEvent::new_mouse_event failed"))?;
                    up.set_integer_value_field(EventField::MOUSE_EVENT_CLICK_STATE, n as i64);
                    up.post(CGEventTapLocation::HID);
                }
                expected_cursor = Some((sx, sy));
                format!("Clicked {button:?} ({clicks}x) at screen ({sx}, {sy})")
            }
            Action::Move { x, y } => {
                let (sx, sy) = scale_coordinates(*x, *y, img_w, img_h, &win.bounds)?;
                self.check_point_not_occluded_by_excluded(window_id, sx, sy, &all_pids, extra_excluded_apps)?;
                let pt = CGPoint::new(sx as f64, sy as f64);
                let ev = CGEvent::new_mouse_event(src, CGEventType::MouseMoved, pt, CGMouseButton::Left)
                    .map_err(|_| anyhow::anyhow!("CGEvent::new_mouse_event failed"))?;
                ev.post(CGEventTapLocation::HID);
                expected_cursor = Some((sx, sy));
                format!("Moved pointer to screen ({sx}, {sy})")
            }
            Action::Drag { from_x, from_y, to_x, to_y, button } => {
                if !win.focused {
                    if let Some((app_el, ax_win)) = find_ax_window(win.pid, &win.title) {
                        let _ = app_el.set_bool_attr("AXFrontmost", true);
                        let _ = ax_win.perform_action("AXRaise");
                        thread::sleep(Duration::from_millis(40));
                    }
                }
                let (sx0, sy0) = scale_coordinates(*from_x, *from_y, img_w, img_h, &win.bounds)?;
                let (sx1, sy1) = scale_coordinates(*to_x, *to_y, img_w, img_h, &win.bounds)?;
                self.check_point_not_occluded_by_excluded(
                    window_id,
                    sx0,
                    sy0,
                    &all_pids,
                    extra_excluded_apps,
                )?;
                self.check_point_not_occluded_by_excluded(
                    window_id,
                    sx1,
                    sy1,
                    &all_pids,
                    extra_excluded_apps,
                )?;
                let (down_ty, drag_ty, up_ty, btn) = match button {
                    MouseButton::Left => (
                        CGEventType::LeftMouseDown,
                        CGEventType::LeftMouseDragged,
                        CGEventType::LeftMouseUp,
                        CGMouseButton::Left,
                    ),
                    MouseButton::Right => (
                        CGEventType::RightMouseDown,
                        CGEventType::RightMouseDragged,
                        CGEventType::RightMouseUp,
                        CGMouseButton::Right,
                    ),
                    MouseButton::Middle => (
                        CGEventType::OtherMouseDown,
                        CGEventType::OtherMouseDragged,
                        CGEventType::OtherMouseUp,
                        CGMouseButton::Center,
                    ),
                };
                let p0 = CGPoint::new(sx0 as f64, sy0 as f64);
                let p1 = CGPoint::new(sx1 as f64, sy1 as f64);
                CGEvent::new_mouse_event(src.clone(), down_ty, p0, btn)
                    .map_err(|_| anyhow::anyhow!("CGEvent mouse down failed"))?
                    .post(CGEventTapLocation::HID);
                thread::sleep(Duration::from_millis(30));
                CGEvent::new_mouse_event(src.clone(), drag_ty, p1, btn)
                    .map_err(|_| anyhow::anyhow!("CGEvent mouse drag failed"))?
                    .post(CGEventTapLocation::HID);
                CGEvent::new_mouse_event(src, up_ty, p1, btn)
                    .map_err(|_| anyhow::anyhow!("CGEvent mouse up failed"))?
                    .post(CGEventTapLocation::HID);
                expected_cursor = Some((sx1, sy1));
                format!("Dragged {button:?} from ({sx0}, {sy0}) to ({sx1}, {sy1})")
            }
            Action::Scroll { x, y, dx, dy } => {
                if !win.focused {
                    if let Some((app_el, ax_win)) = find_ax_window(win.pid, &win.title) {
                        let _ = app_el.set_bool_attr("AXFrontmost", true);
                        let _ = ax_win.perform_action("AXRaise");
                        thread::sleep(Duration::from_millis(40));
                    }
                }
                let (sx, sy) = scale_coordinates(*x, *y, img_w, img_h, &win.bounds)?;
                self.check_point_not_occluded_by_excluded(window_id, sx, sy, &all_pids, extra_excluded_apps)?;
                let pt = CGPoint::new(sx as f64, sy as f64);
                CGEvent::new_mouse_event(src.clone(), CGEventType::MouseMoved, pt, CGMouseButton::Left)
                    .map_err(|_| anyhow::anyhow!("CGEvent mouse move failed"))?
                    .post(CGEventTapLocation::HID);
                CGEvent::new_scroll_event(src, ScrollEventUnit::LINE, 2, *dy, *dx, 0)
                    .map_err(|_| anyhow::anyhow!("CGEvent scroll failed"))?
                    .post(CGEventTapLocation::HID);
                expected_cursor = Some((sx, sy));
                format!("Scrolled ({dx}, {dy}) at screen ({sx}, {sy})")
            }
            Action::Type { text } => {
                if let Some((app_el, ax_win)) = find_ax_window(win.pid, &win.title) {
                    let _ = app_el.set_bool_attr("AXFrontmost", true);
                    let _ = ax_win.perform_action("AXRaise");
                }
                for ch in text.chars() {
                    let mut buf = [0u8; 4];
                    let s = ch.encode_utf8(&mut buf);
                    let down = CGEvent::new_keyboard_event(src.clone(), 0, true)
                        .map_err(|_| anyhow::anyhow!("CGEvent key down failed"))?;
                    down.set_string(s);
                    down.post(CGEventTapLocation::HID);

                    let up = CGEvent::new_keyboard_event(src.clone(), 0, false)
                        .map_err(|_| anyhow::anyhow!("CGEvent key up failed"))?;
                    up.set_string(s);
                    up.post(CGEventTapLocation::HID);
                }
                format!("Typed {} characters into {}", text.chars().count(), win.title)
            }
            Action::Key { key, modifiers } => {
                if let Some((app_el, ax_win)) = find_ax_window(win.pid, &win.title) {
                    let _ = app_el.set_bool_attr("AXFrontmost", true);
                    let _ = ax_win.perform_action("AXRaise");
                }
                let code = map_macos_key(key)?;
                let flags = map_macos_flags(modifiers)?;
                let down = CGEvent::new_keyboard_event(src.clone(), code, true)
                    .map_err(|_| anyhow::anyhow!("CGEvent key down failed"))?;
                down.set_flags(flags);
                down.post(CGEventTapLocation::HID);
                let up = CGEvent::new_keyboard_event(src, code, false)
                    .map_err(|_| anyhow::anyhow!("CGEvent key up failed"))?;
                up.set_flags(flags);
                up.post(CGEventTapLocation::HID);
                if modifiers.is_empty() {
                    format!("Pressed key {key}")
                } else {
                    format!("Pressed {}+{key}", modifiers.join("+"))
                }
            }
            Action::Focus
            | Action::ClickRef { .. }
            | Action::SetValue { .. }
            | Action::ToggleRef { .. }
            | Action::SelectRef { .. } => unreachable!(),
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
        let before = self.list_windows(false).unwrap_or_default();
        let mut cmd = Command::new("/usr/bin/open");
        cmd.arg("-a").arg(&req.app);
        if !req.args.is_empty() {
            cmd.arg("--args").args(&req.args);
        }
        if let Some(cwd) = &req.cwd {
            cmd.current_dir(cwd);
        }
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        let out = cmd.output().with_context(|| format!("launch {}", req.app))?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            bail!("failed to open {}: {}", req.app, stderr.trim());
        }
        let mut after = Vec::new();
        let mut matched = None;
        for _ in 0..15 {
            thread::sleep(Duration::from_millis(100));
            after = self.list_windows(false).unwrap_or_default();
            if let Some(win) = crate::find_new_launched_window(&before, &after, None, &req.app, false) {
                matched = Some(win.clone());
                break;
            }
        }
        if matched.is_none() {
            matched = crate::select_launched_window(&before, &after, None, &req.app, false).cloned();
        }
        let suffix =
            if req.isolated { " (isolated virtual desktops are not available on macOS)" } else { "" };
        Ok(match matched {
            Some(win) => LaunchResult {
                pid: Some(win.pid),
                window_id: Some(win.id.clone()),
                virtual_desktop: false,
                note: format!("Launched {} ({}){suffix}.", req.app, win.id),
            },
            None => LaunchResult {
                pid: None,
                window_id: None,
                virtual_desktop: false,
                note: format!("Launched {}{suffix}.", req.app),
            },
        })
    }

    fn check_kill_switch(&self, expected_cursor: Option<(i32, i32)>) -> Option<KillReason> {
        if unsafe { CGEventSourceKeyState(HID_SYSTEM_STATE, KeyCode::ESCAPE) } {
            return Some(KillReason::EscapePressed);
        }
        if let Some((ex, ey)) = expected_cursor {
            if let Ok(src) = CGEventSource::new(CGEventSourceStateID::HIDSystemState) {
                if let Ok(ev) = CGEvent::new(src) {
                    let pt = ev.location();
                    let dx = (pt.x.round() as i32 - ex).abs();
                    let dy = (pt.y.round() as i32 - ey).abs();
                    let delta_px =
                        (((dx as i64 * dx as i64 + dy as i64 * dy as i64) as f64).sqrt().round()) as i32;
                    if delta_px > KILL_DRIFT_PX {
                        return Some(KillReason::UserMovedMouse { delta_px });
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
        let mut rt = self.sandbox.lock().unwrap();
        match req.backend {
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
                rt.docker_container = Some(name);
                rt.state = SandboxState {
                    active: true,
                    backend: Some(SandboxBackend::DockerDesktop),
                    display: Some(format!("127.0.0.1:{vnc_port}")),
                    note: format!("Docker desktop sandbox started on 127.0.0.1:{vnc_port}."),
                };
                Ok(rt.state.clone())
            }
            SandboxBackend::VirtualDesktop => {
                bail!("Isolated virtual desktops are not supported on macOS; use Docker Desktop instead.")
            }
            SandboxBackend::WindowsSandbox => bail!("Windows Sandbox is only available on Windows."),
        }
    }

    fn sandbox_stop(&self) -> Result<SandboxState> {
        let mut rt = self.sandbox.lock().unwrap();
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
