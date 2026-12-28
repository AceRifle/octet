//! Windows Computer Use driver using Win32, DWM, GDI, and COM UI Automation.
//!
//! Links only standard Windows system DLLs (`user32.dll`, `gdi32.dll`,
//! `dwmapi.dll`, `ole32.dll`, `oleaut32.dll`, `kernel32.dll`) allowed by
//! `.github/check-libraries.sh`.

use crate::image::{bgra_to_rgba, encode_rgba_png};
use crate::policy::{is_app_permanently_excluded, is_permanently_excluded, scale_coordinates};
use crate::sandbox::{
    build_docker_desktop_args, build_windows_sandbox_wsb, detect_docker, detect_windows_sandbox,
};
use crate::{
    summarize_snapshot, Action, ActionOutcome, CapturedImage, Driver, KillReason, LaunchRequest,
    LaunchResult, MouseButton, PlatformCapabilities, Rect, SandboxBackend, SandboxLaunch, SandboxState,
    SnapshotSource, UiNode, WindowInfo, WindowSnapshot,
};
use anyhow::{bail, Context, Result};
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::sync::Mutex;
use std::thread::{self, JoinHandle};
use std::time::Duration;
use windows::core::{BOOL, BSTR, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetWindowDC,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
    SRCCOPY,
};
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Registry::{
    RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, CreateDesktopW, EnumDesktopWindows, DESKTOP_CONTROL_FLAGS, HDESK,
};
use windows::Win32::System::Threading::{
    AttachThreadInput, CreateProcessW, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
    PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    STARTUPINFOW,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, ExpandCollapseState_Expanded, IUIAutomation, IUIAutomationElement,
    IUIAutomationExpandCollapsePattern, IUIAutomationInvokePattern, IUIAutomationScrollItemPattern,
    IUIAutomationSelectionItemPattern, IUIAutomationTogglePattern, IUIAutomationTreeWalker,
    IUIAutomationValuePattern, ToggleState_Off, ToggleState_On, UIA_ButtonControlTypeId,
    UIA_CheckBoxControlTypeId, UIA_ComboBoxControlTypeId, UIA_DataGridControlTypeId,
    UIA_DataItemControlTypeId, UIA_DocumentControlTypeId, UIA_EditControlTypeId, UIA_ExpandCollapsePatternId,
    UIA_GroupControlTypeId, UIA_HeaderControlTypeId, UIA_HeaderItemControlTypeId, UIA_HyperlinkControlTypeId,
    UIA_ImageControlTypeId, UIA_InvokePatternId, UIA_ListControlTypeId, UIA_ListItemControlTypeId,
    UIA_MenuBarControlTypeId, UIA_MenuControlTypeId, UIA_MenuItemControlTypeId, UIA_PaneControlTypeId,
    UIA_RadioButtonControlTypeId, UIA_ScrollBarControlTypeId, UIA_ScrollItemPatternId,
    UIA_SelectionItemPatternId, UIA_SliderControlTypeId, UIA_SplitButtonControlTypeId,
    UIA_StatusBarControlTypeId, UIA_TabControlTypeId, UIA_TabItemControlTypeId, UIA_TableControlTypeId,
    UIA_TextControlTypeId, UIA_TitleBarControlTypeId, UIA_TogglePatternId, UIA_ToolBarControlTypeId,
    UIA_TreeControlTypeId, UIA_TreeItemControlTypeId, UIA_ValuePatternId, UIA_WindowControlTypeId,
    UIA_CONTROLTYPE_ID,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, VkKeyScanW, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEINPUT,
    VIRTUAL_KEY, VK_BACK, VK_CAPITAL, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_F10,
    VK_F11, VK_F12, VK_F13, VK_F14, VK_F15, VK_F16, VK_F17, VK_F18, VK_F19, VK_F2, VK_F20, VK_F21, VK_F22,
    VK_F23, VK_F24, VK_F3, VK_F4, VK_F5, VK_F6, VK_F7, VK_F8, VK_F9, VK_HOME, VK_INSERT, VK_LEFT, VK_LWIN,
    VK_MENU, VK_NEXT, VK_NUMLOCK, VK_OEM_1, VK_OEM_2, VK_OEM_3, VK_OEM_4, VK_OEM_5, VK_OEM_6, VK_OEM_7,
    VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PERIOD, VK_OEM_PLUS, VK_PAUSE, VK_PRIOR, VK_RETURN, VK_RIGHT,
    VK_SHIFT, VK_SNAPSHOT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, BringWindowToTop, EnumWindows, GetAncestor, GetCursorPos, GetForegroundWindow,
    GetSystemMetrics, GetWindowLongW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, SetForegroundWindow, ShowWindow,
    WindowFromPoint, ASFW_ANY, GA_ROOT, GWL_EXSTYLE, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_RESTORE, SW_SHOW, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const PW_RENDERFULLCONTENT: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(0x0000_0002);
const DESKTOP_ACCESS_ALL: u32 = 0x000F_01FF;
const SETTLE_MS: u64 = 150;
const KILL_DRIFT_PX: i32 = 40;
const MAX_UIA_DEPTH: usize = 24;
const DEFAULT_MAX_NODES: usize = 200;
const HARD_MAX_NODES: usize = 500;
const WHEEL_DELTA: i32 = 120;

struct OwnedHandle(HANDLE);
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

struct WindowDcGuard {
    hwnd: HWND,
    hdc: HDC,
}
impl Drop for WindowDcGuard {
    fn drop(&mut self) {
        if !self.hdc.0.is_null() {
            unsafe {
                let _ = ReleaseDC(Some(self.hwnd), self.hdc);
            }
        }
    }
}

struct MemDcGuard(HDC);
impl Drop for MemDcGuard {
    fn drop(&mut self) {
        if !self.0 .0.is_null() {
            unsafe {
                let _ = DeleteDC(self.0);
            }
        }
    }
}

struct BitmapGuard(HBITMAP);
impl Drop for BitmapGuard {
    fn drop(&mut self) {
        if !self.0 .0.is_null() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.0 .0));
            }
        }
    }
}

struct VirtualDesktopHandle {
    raw: isize,
    name: String,
}

impl VirtualDesktopHandle {
    fn hdesk(&self) -> HDESK {
        HDESK(self.raw as *mut c_void)
    }
}

impl Drop for VirtualDesktopHandle {
    fn drop(&mut self) {
        if self.raw != 0 {
            unsafe {
                let _ = CloseDesktop(self.hdesk());
            }
            self.raw = 0;
        }
    }
}

enum UiaRequest {
    Snapshot {
        window_id: String,
        hwnd_raw: usize,
        max_nodes: usize,
        reply: mpsc::Sender<Result<(Vec<UiNode>, bool)>>,
    },
    Act {
        window_id: String,
        action: Action,
        reply: mpsc::Sender<Result<ActionOutcome>>,
    },
}

struct UiaWorker {
    tx: Option<mpsc::Sender<UiaRequest>>,
    join: Option<JoinHandle<()>>,
}

impl UiaWorker {
    fn spawn() -> Result<Self> {
        let (tx, rx) = mpsc::channel::<UiaRequest>();
        let (init_tx, init_rx) = mpsc::channel::<Result<()>>();
        let join = thread::Builder::new()
            .name("octet-computer-uia".to_string())
            .spawn(move || uia_sta_loop(rx, init_tx))
            .context("spawn UI Automation STA thread")?;

        init_rx.recv().context("wait for UI Automation STA initialization")??;
        Ok(Self { tx: Some(tx), join: Some(join) })
    }

    fn snapshot(&self, window_id: String, hwnd: HWND, max_nodes: usize) -> Result<(Vec<UiNode>, bool)> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("UI Automation worker is shut down"))?
            .send(UiaRequest::Snapshot { window_id, hwnd_raw: hwnd.0 as usize, max_nodes, reply: reply_tx })
            .map_err(|_| anyhow::anyhow!("UI Automation worker channel closed"))?;
        reply_rx.recv().context("receive UI Automation snapshot")?
    }

    fn act(&self, window_id: String, action: Action) -> Result<ActionOutcome> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("UI Automation worker is shut down"))?
            .send(UiaRequest::Act { window_id, action, reply: reply_tx })
            .map_err(|_| anyhow::anyhow!("UI Automation worker channel closed"))?;
        reply_rx.recv().context("receive UI Automation action result")?
    }
}

impl Drop for UiaWorker {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}

fn uia_sta_loop(rx: mpsc::Receiver<UiaRequest>, init_tx: mpsc::Sender<Result<()>>) {
    let co_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    if co_hr.is_err() {
        let _ = init_tx.send(Err(anyhow::anyhow!("CoInitializeEx failed: {co_hr:?}")));
        return;
    }

    let uia_res: Result<(IUIAutomation, IUIAutomationTreeWalker)> = unsafe {
        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
            .context("CoCreateInstance(CUIAutomation)")
            .and_then(|uia: IUIAutomation| {
                let walker = uia.ControlViewWalker().context("IUIAutomation::ControlViewWalker")?;
                Ok((uia, walker))
            })
    };

    let (uia, walker) = match uia_res {
        Ok(pair) => {
            let _ = init_tx.send(Ok(()));
            pair
        }
        Err(err) => {
            let _ = init_tx.send(Err(err));
            unsafe { CoUninitialize() };
            return;
        }
    };

    let mut cache: HashMap<String, HashMap<String, IUIAutomationElement>> = HashMap::new();

    while let Ok(req) = rx.recv() {
        match req {
            UiaRequest::Snapshot { window_id, hwnd_raw, max_nodes, reply } => {
                let res = uia_snapshot_hwnd(
                    &uia,
                    &walker,
                    HWND(hwnd_raw as *mut c_void),
                    max_nodes,
                    &window_id,
                    &mut cache,
                );
                let _ = reply.send(res);
            }
            UiaRequest::Act { window_id, action, reply } => {
                let res = uia_perform_action(&window_id, &action, &cache);
                let _ = reply.send(res);
            }
        }
    }

    cache.clear();
    drop(walker);
    drop(uia);
    unsafe { CoUninitialize() };
}

#[allow(non_upper_case_globals)]
fn control_type_name(ct: UIA_CONTROLTYPE_ID) -> &'static str {
    match ct {
        UIA_ButtonControlTypeId => "button",
        UIA_SplitButtonControlTypeId => "button",
        UIA_EditControlTypeId => "edit",
        UIA_TextControlTypeId => "text",
        UIA_CheckBoxControlTypeId => "checkbox",
        UIA_RadioButtonControlTypeId => "radiobutton",
        UIA_ComboBoxControlTypeId => "combobox",
        UIA_ListControlTypeId => "list",
        UIA_ListItemControlTypeId => "listitem",
        UIA_DataItemControlTypeId => "listitem",
        UIA_MenuBarControlTypeId => "menubar",
        UIA_MenuControlTypeId => "menu",
        UIA_MenuItemControlTypeId => "menuitem",
        UIA_TabControlTypeId => "tab",
        UIA_TabItemControlTypeId => "tabitem",
        UIA_HyperlinkControlTypeId => "hyperlink",
        UIA_TreeControlTypeId => "tree",
        UIA_TreeItemControlTypeId => "treeitem",
        UIA_DocumentControlTypeId => "document",
        UIA_WindowControlTypeId => "window",
        UIA_TitleBarControlTypeId => "titlebar",
        UIA_PaneControlTypeId => "pane",
        UIA_GroupControlTypeId => "group",
        UIA_SliderControlTypeId => "slider",
        UIA_ScrollBarControlTypeId => "scrollbar",
        UIA_ToolBarControlTypeId => "toolbar",
        UIA_TableControlTypeId | UIA_DataGridControlTypeId => "table",
        UIA_ImageControlTypeId => "image",
        UIA_StatusBarControlTypeId => "statusbar",
        UIA_HeaderControlTypeId | UIA_HeaderItemControlTypeId => "header",
        _ => "control",
    }
}

fn uia_snapshot_hwnd(
    uia: &IUIAutomation,
    walker: &IUIAutomationTreeWalker,
    hwnd: HWND,
    max_nodes: usize,
    window_id: &str,
    cache: &mut HashMap<String, HashMap<String, IUIAutomationElement>>,
) -> Result<(Vec<UiNode>, bool)> {
    let cap = if max_nodes == 0 { DEFAULT_MAX_NODES } else { max_nodes.clamp(1, HARD_MAX_NODES) };
    let root = unsafe { uia.ElementFromHandle(hwnd) }.context("IUIAutomation::ElementFromHandle")?;

    let mut nodes = Vec::new();
    let mut refs: HashMap<String, IUIAutomationElement> = HashMap::new();
    let mut queue: VecDeque<(IUIAutomationElement, usize)> = VecDeque::new();
    queue.push_back((root, 0));

    let mut truncated = false;
    let mut visited = 0usize;
    let visit_limit = cap.saturating_mul(12).max(1200);

    while let Some((elem, depth)) = queue.pop_front() {
        visited += 1;
        if visited > visit_limit {
            truncated = true;
            break;
        }

        let role = unsafe { elem.CurrentControlType() }.map(control_type_name).unwrap_or("control");
        let name = unsafe { elem.CurrentName() }.map(|b| b.to_string()).unwrap_or_default();
        let enabled = unsafe { elem.CurrentIsEnabled() }.map(|b| b.as_bool()).unwrap_or(true);
        let focused = unsafe { elem.CurrentHasKeyboardFocus() }.map(|b| b.as_bool()).unwrap_or(false);
        let bounds = unsafe { elem.CurrentBoundingRectangle() }.ok().and_then(|r| {
            let w = r.right.saturating_sub(r.left);
            let h = r.bottom.saturating_sub(r.top);
            if w > 0 && h > 0 {
                Some(Rect { x: r.left, y: r.top, width: w as u32, height: h as u32 })
            } else {
                None
            }
        });

        let mut actions = Vec::new();
        let mut value = None;
        let mut checked = None;

        if unsafe { elem.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) }.is_ok() {
            actions.push("click".to_string());
        }
        if let Ok(val_pat) =
            unsafe { elem.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) }
        {
            if let Ok(v) = unsafe { val_pat.CurrentValue() } {
                value = crate::non_empty_value(v.to_string());
            }
            if !unsafe { val_pat.CurrentIsReadOnly() }.map(|b| b.as_bool()).unwrap_or(true) {
                actions.push("set_value".to_string());
            }
        }
        if let Ok(tog_pat) =
            unsafe { elem.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) }
        {
            if let Ok(state) = unsafe { tog_pat.CurrentToggleState() } {
                checked = if state == ToggleState_On {
                    Some(true)
                } else if state == ToggleState_Off {
                    Some(false)
                } else {
                    None
                };
            }
            actions.push("toggle".to_string());
        }
        if unsafe {
            elem.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
        }
        .is_ok()
        {
            actions.push("select".to_string());
        }
        if unsafe {
            elem.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)
        }
        .is_ok()
            && !actions.iter().any(|a| a == "click")
        {
            actions.push("click".to_string());
        }

        let interesting =
            crate::is_meaningful_ui_node(role, &name, value.as_deref(), checked, &actions, focused);
        if interesting && depth > 0 {
            if nodes.len() >= cap {
                truncated = true;
                break;
            }
            let ref_id = format!("e{}", nodes.len() + 1);
            refs.insert(ref_id.clone(), elem.clone());
            nodes.push(UiNode {
                ref_id,
                role: role.to_string(),
                name,
                value,
                enabled,
                checked,
                focused,
                bounds,
                actions,
            });
        }

        if depth < MAX_UIA_DEPTH {
            if let Ok(mut child) = unsafe { walker.GetFirstChildElement(&elem) } {
                loop {
                    queue.push_back((child.clone(), depth + 1));
                    match unsafe { walker.GetNextSiblingElement(&child) } {
                        Ok(next) => child = next,
                        Err(_) => break,
                    }
                }
            }
        }
    }

    // Keep cache bounded across window switches.
    if cache.len() >= 16 && !cache.contains_key(window_id) {
        cache.clear();
    }
    cache.insert(window_id.to_string(), refs);
    Ok((nodes, truncated))
}

fn scroll_into_view(elem: &IUIAutomationElement) {
    if let Ok(scroll) =
        unsafe { elem.GetCurrentPatternAs::<IUIAutomationScrollItemPattern>(UIA_ScrollItemPatternId) }
    {
        let _ = unsafe { scroll.ScrollIntoView() };
    }
}

fn uia_perform_action(
    window_id: &str,
    action: &Action,
    cache: &HashMap<String, HashMap<String, IUIAutomationElement>>,
) -> Result<ActionOutcome> {
    let win_refs = cache.get(window_id).ok_or_else(|| {
        anyhow::anyhow!("no accessibility snapshot cached for {window_id}; call snapshot() first")
    })?;

    match action {
        Action::ClickRef { ref_id } => {
            let elem =
                win_refs.get(ref_id).ok_or_else(|| anyhow::anyhow!("control ref not found: {ref_id}"))?;
            scroll_into_view(elem);
            if let Ok(inv) =
                unsafe { elem.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) }
            {
                unsafe { inv.Invoke() }.context("InvokePattern::Invoke")?;
                return Ok(ActionOutcome {
                    summary: format!("Invoked {ref_id} via Windows UI Automation"),
                    used_accessibility: true,
                    settled_ms: 0,
                });
            }
            if let Ok(sel) = unsafe {
                elem.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
            } {
                unsafe { sel.Select() }.context("SelectionItemPattern::Select")?;
                return Ok(ActionOutcome {
                    summary: format!("Selected {ref_id} via Windows UI Automation"),
                    used_accessibility: true,
                    settled_ms: 0,
                });
            }
            if let Ok(tog) =
                unsafe { elem.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) }
            {
                unsafe { tog.Toggle() }.context("TogglePattern::Toggle")?;
                return Ok(ActionOutcome {
                    summary: format!("Toggled {ref_id} via Windows UI Automation"),
                    used_accessibility: true,
                    settled_ms: 0,
                });
            }
            if let Ok(exp) = unsafe {
                elem.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)
            } {
                let state = unsafe { exp.CurrentExpandCollapseState() };
                if state.ok() == Some(ExpandCollapseState_Expanded) {
                    unsafe { exp.Collapse() }.context("ExpandCollapsePattern::Collapse")?;
                } else {
                    unsafe { exp.Expand() }.context("ExpandCollapsePattern::Expand")?;
                }
                return Ok(ActionOutcome {
                    summary: format!("Expanded/collapsed {ref_id} via Windows UI Automation"),
                    used_accessibility: true,
                    settled_ms: 0,
                });
            }
            bail!(
                "control {ref_id} does not support Invoke, Select, Toggle, or ExpandCollapse; take a \
                 screenshot and click by coordinates instead"
            );
        }
        Action::SetValue { ref_id, text } => {
            let elem =
                win_refs.get(ref_id).ok_or_else(|| anyhow::anyhow!("control ref not found: {ref_id}"))?;
            scroll_into_view(elem);
            let val = unsafe { elem.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) }
                .context(
                    "control does not support ValuePattern; click the control or focus the window and use \
                     action=\"type\" instead",
                )?;
            let _ = unsafe { elem.SetFocus() };
            let bstr = BSTR::from(text.as_str());
            unsafe { val.SetValue(&bstr) }.context(
                "ValuePattern::SetValue failed (control may be read-only); try focusing the control and \
                 using action=\"type\"",
            )?;
            Ok(ActionOutcome {
                summary: format!("Set value of {ref_id} via Windows UI Automation"),
                used_accessibility: true,
                settled_ms: 0,
            })
        }
        Action::ToggleRef { ref_id } => {
            let elem =
                win_refs.get(ref_id).ok_or_else(|| anyhow::anyhow!("control ref not found: {ref_id}"))?;
            scroll_into_view(elem);
            let tog = unsafe { elem.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) }
                .context("control does not support TogglePattern")?;
            unsafe { tog.Toggle() }.context("TogglePattern::Toggle")?;
            Ok(ActionOutcome {
                summary: format!("Toggled {ref_id} via Windows UI Automation"),
                used_accessibility: true,
                settled_ms: 0,
            })
        }
        Action::SelectRef { ref_id } => {
            let elem =
                win_refs.get(ref_id).ok_or_else(|| anyhow::anyhow!("control ref not found: {ref_id}"))?;
            scroll_into_view(elem);
            let sel = unsafe {
                elem.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
            }
            .context("control does not support SelectionItemPattern")?;
            unsafe { sel.Select() }.context("SelectionItemPattern::Select")?;
            Ok(ActionOutcome {
                summary: format!("Selected {ref_id} via Windows UI Automation"),
                used_accessibility: true,
                settled_ms: 0,
            })
        }
        _ => bail!("non-accessibility action routed to UIA worker"),
    }
}

struct WindowsSandboxRuntime {
    state: SandboxState,
    wsb_child: Option<Child>,
    wsb_file: Option<PathBuf>,
    docker_container: Option<String>,
}

pub struct WindowsDriver {
    own_pids: Vec<u32>,
    uia: Mutex<Option<UiaWorker>>,
    last_capture_dims: Mutex<HashMap<String, (u32, u32)>>,
    virtual_desktop: Mutex<Option<VirtualDesktopHandle>>,
    sandbox: Mutex<WindowsSandboxRuntime>,
}

/// Opt this process into Per-Monitor-V2 DPI awareness once so DWM bounds,
/// `GetWindowRect`, `GetSystemMetrics`, `WindowFromPoint`, `GetCursorPos`,
/// `SendInput`, and `PrintWindow` all share the exact same physical pixel
/// coordinate space across scaled and multi-monitor displays.
fn ensure_dpi_aware() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    });
}

impl WindowsDriver {
    pub fn new(own_pids: Vec<u32>) -> Self {
        ensure_dpi_aware();
        Self {
            own_pids,
            uia: Mutex::new(None),
            last_capture_dims: Mutex::new(HashMap::new()),
            virtual_desktop: Mutex::new(None),
            sandbox: Mutex::new(WindowsSandboxRuntime {
                state: SandboxState {
                    active: false,
                    backend: None,
                    display: None,
                    note: "No sandbox is running.".to_string(),
                },
                wsb_child: None,
                wsb_file: None,
                docker_container: None,
            }),
        }
    }

    fn all_excluded_pids(&self, extra: &[u32]) -> Vec<u32> {
        let mut pids = self.own_pids.clone();
        pids.extend_from_slice(extra);
        pids
    }

    fn with_uia<T>(&self, f: impl FnOnce(&UiaWorker) -> Result<T>) -> Result<T> {
        let mut guard = self.uia.lock().unwrap();
        if guard.is_none() {
            *guard = Some(UiaWorker::spawn()?);
        }
        f(guard.as_ref().unwrap())
    }

    fn ensure_virtual_desktop(&self) -> Result<String> {
        let mut guard = self.virtual_desktop.lock().unwrap();
        if let Some(existing) = guard.as_ref() {
            return Ok(existing.name.clone());
        }
        let name = format!("OctetComputer-{}", std::process::id());
        let wide = to_wide_null(&name);
        let hdesk = unsafe {
            CreateDesktopW(
                PCWSTR(wide.as_ptr()),
                PCWSTR::null(),
                None,
                DESKTOP_CONTROL_FLAGS(0),
                DESKTOP_ACCESS_ALL,
                None,
            )
        }
        .context("CreateDesktopW failed")?;
        *guard = Some(VirtualDesktopHandle { raw: hdesk.0 as isize, name: name.clone() });
        Ok(name)
    }
}

impl Drop for WindowsDriver {
    fn drop(&mut self) {
        let _ = self.sandbox_stop();
        if let Ok(mut vd) = self.virtual_desktop.lock() {
            vd.take();
        }
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn format_hwnd(hwnd: HWND) -> String {
    format!("hwnd:0x{:x}", hwnd.0 as usize)
}

fn parse_hwnd(window_id: &str) -> Result<HWND> {
    let hex = window_id
        .strip_prefix("hwnd:0x")
        .ok_or_else(|| anyhow::anyhow!("invalid Windows window id: {window_id}"))?;
    let raw = usize::from_str_radix(hex, 16)
        .with_context(|| format!("invalid hex HWND in window id: {window_id}"))?;
    let hwnd = HWND(raw as *mut c_void);
    if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        bail!("window no longer exists: {window_id}");
    }
    Ok(hwnd)
}

fn resolve_process_exe(pid: u32) -> (String, String) {
    if pid == 0 {
        return (String::new(), String::new());
    }
    let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return (String::new(), String::new());
    };
    let _guard = OwnedHandle(handle);
    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    let ok =
        unsafe { QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) };
    if ok.is_err() || len == 0 {
        return (String::new(), String::new());
    }
    let exe = String::from_utf16_lossy(&buf[..len as usize]);
    let app = PathBuf::from(&exe).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    (app, exe)
}

fn is_overlay_ex_style(ex_style: u32) -> bool {
    if (ex_style & WS_EX_TRANSPARENT.0) != 0 {
        return true;
    }
    if (ex_style & WS_EX_TOOLWINDOW.0) != 0 && (ex_style & WS_EX_APPWINDOW.0) == 0 {
        return true;
    }
    if (ex_style & WS_EX_NOACTIVATE.0) != 0 && (ex_style & WS_EX_APPWINDOW.0) == 0 {
        return true;
    }
    false
}

fn sanitize_minimized_bounds(minimized: bool, rect: Rect) -> Rect {
    if minimized && rect.x <= -30000 && rect.y <= -30000 {
        Rect::default()
    } else {
        rect
    }
}

fn inspect_hwnd(
    hwnd: HWND,
    foreground: HWND,
    virtual_desktop: bool,
    allow_hidden: bool,
) -> Option<WindowInfo> {
    if !allow_hidden && !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return None;
    }

    if !allow_hidden {
        let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
        if is_overlay_ex_style(ex_style) {
            return None;
        }
        let mut cloaked: u32 = 0;
        let hr = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                &mut cloaked as *mut u32 as *mut c_void,
                std::mem::size_of::<u32>() as u32,
            )
        };
        if hr.is_ok() && cloaked != 0 {
            return None;
        }
    }

    let title_len = unsafe { GetWindowTextLengthW(hwnd) };
    let title = if title_len > 0 {
        let mut buf = vec![0u16; (title_len as usize) + 1];
        let written = unsafe { GetWindowTextW(hwnd, &mut buf) };
        String::from_utf16_lossy(&buf[..written as usize])
    } else {
        String::new()
    };

    if !allow_hidden && title.trim().is_empty() {
        return None;
    }

    let mut pid: u32 = 0;
    unsafe {
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    let (app, exe) = resolve_process_exe(pid);

    let minimized = unsafe { IsIconic(hwnd) }.as_bool();
    let mut rect = RECT::default();
    let dwm_ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rect as *mut RECT as *mut c_void,
            std::mem::size_of::<RECT>() as u32,
        )
    }
    .is_ok();
    if !dwm_ok && unsafe { GetWindowRect(hwnd, &mut rect) }.is_err() {
        return None;
    }

    let width = rect.right.saturating_sub(rect.left).max(0) as u32;
    let height = rect.bottom.saturating_sub(rect.top).max(0) as u32;
    if !allow_hidden && !minimized && (width == 0 || height == 0) {
        return None;
    }

    let dpi = unsafe { GetDpiForWindow(hwnd) };
    let scale_milli = if dpi > 0 { (dpi * 1000) / 96 } else { 1000 };
    let bounds = sanitize_minimized_bounds(minimized, Rect { x: rect.left, y: rect.top, width, height });

    Some(WindowInfo {
        id: format_hwnd(hwnd),
        app,
        exe,
        title,
        pid,
        bounds,
        focused: hwnd == foreground,
        minimized,
        virtual_desktop,
        scale_milli,
    })
}

struct ThreadInputGuard {
    attach: u32,
    attach_to: u32,
    attached: bool,
}

impl ThreadInputGuard {
    fn attach(attach: u32, attach_to: u32) -> Self {
        let attached = if attach != 0 && attach_to != 0 && attach != attach_to {
            unsafe { AttachThreadInput(attach, attach_to, true) }.as_bool()
        } else {
            false
        };
        Self { attach, attach_to, attached }
    }
}

impl Drop for ThreadInputGuard {
    fn drop(&mut self) {
        if self.attached {
            unsafe {
                let _ = AttachThreadInput(self.attach, self.attach_to, false);
            }
            self.attached = false;
        }
    }
}

fn is_foreground_target(hwnd: HWND) -> bool {
    let fg = unsafe { GetForegroundWindow() };
    !fg.0.is_null() && (fg == hwnd || unsafe { GetAncestor(fg, GA_ROOT) } == hwnd)
}

fn activate_window(
    hwnd: HWND,
    info: &WindowInfo,
    excluded_pids: &[u32],
    extra_excluded_apps: &[String],
    for_keyboard: bool,
) -> Result<()> {
    if unsafe { IsIconic(hwnd) }.as_bool() {
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        thread::sleep(Duration::from_millis(40));
    }

    if is_foreground_target(hwnd) {
        return Ok(());
    }

    unsafe {
        let _ = SetForegroundWindow(hwnd);
    }
    if is_foreground_target(hwnd) {
        return Ok(());
    }

    {
        let fg = unsafe { GetForegroundWindow() };
        let fg_tid = if !fg.0.is_null() { unsafe { GetWindowThreadProcessId(fg, None) } } else { 0 };
        let target_tid = unsafe { GetWindowThreadProcessId(hwnd, None) };
        let our_tid = unsafe { GetCurrentThreadId() };

        let _fg_guard = ThreadInputGuard::attach(our_tid, fg_tid);
        let _target_guard =
            if target_tid != fg_tid { Some(ThreadInputGuard::attach(our_tid, target_tid)) } else { None };

        unsafe {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            let _ = BringWindowToTop(hwnd);
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            } else {
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }

    for _ in 0..10 {
        if is_foreground_target(hwnd) {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(25));
    }

    let active_fg = unsafe { GetForegroundWindow() };
    let fg_info = if !active_fg.0.is_null() { inspect_hwnd(active_fg, active_fg, false, true) } else { None };

    if let Some(ref fg) = fg_info {
        if let Some(reason) = is_permanently_excluded(fg, excluded_pids, extra_excluded_apps) {
            if for_keyboard {
                bail!("Refusing keyboard input because an excluded window has focus: {reason}");
            }
            bail!("Could not focus {} because an excluded window kept focus: {reason}", info.title);
        }
    }

    let fg_desc = match fg_info {
        Some(fg) if !fg.title.trim().is_empty() => {
            if fg.app.is_empty() {
                fg.title
            } else {
                format!("{} ({})", fg.title, fg.app)
            }
        }
        Some(fg) if !fg.app.is_empty() => fg.app,
        _ => "unknown".to_string(),
    };
    bail!(
        "Windows did not move focus to {} (current foreground: {fg_desc}). Click the target window and retry.",
        info.title
    );
}

struct EnumContext<'a> {
    foreground: HWND,
    virtual_desktop: bool,
    own_pids: &'a [u32],
    out: Vec<WindowInfo>,
}

unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut EnumContext<'_>);
    if let Some(info) = inspect_hwnd(hwnd, ctx.foreground, ctx.virtual_desktop, false) {
        if is_permanently_excluded(&info, ctx.own_pids, &[]).is_none() {
            ctx.out.push(info);
        }
    }
    BOOL(1)
}

fn check_point_not_occluded_by_excluded(
    sx: i32,
    sy: i32,
    excluded_pids: &[u32],
    extra_excluded_apps: &[String],
) -> Result<()> {
    let hit = unsafe { WindowFromPoint(POINT { x: sx, y: sy }) };
    if hit.0.is_null() {
        return Ok(());
    }
    let root = unsafe { GetAncestor(hit, GA_ROOT) };
    let target = if root.0.is_null() { hit } else { root };
    let fg = unsafe { GetForegroundWindow() };
    if let Some(covering) = inspect_hwnd(target, fg, false, true) {
        if let Some(reason) = is_permanently_excluded(&covering, excluded_pids, extra_excluded_apps) {
            bail!("Refusing pointer action because an excluded window covers ({sx}, {sy}): {reason}");
        }
    }
    Ok(())
}

fn screen_to_abs(sx: i32, sy: i32) -> (i32, i32) {
    let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1);
    let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1);
    let nx = (((sx - vx) as i64 * 65535 + (vw as i64 / 2)) / (vw as i64 - 1).max(1)).clamp(0, 65535) as i32;
    let ny = (((sy - vy) as i64 * 65535 + (vh as i64 / 2)) / (vh as i64 - 1).max(1)).clamp(0, 65535) as i32;
    (nx, ny)
}

fn mouse_input(
    dx: i32,
    dy: i32,
    mouse_data: u32,
    flags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS,
) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT { dx, dy, mouseData: mouse_data, dwFlags: flags, time: 0, dwExtraInfo: 0 },
        },
    }
}

fn send_inputs(inputs: &[INPUT]) -> Result<()> {
    if inputs.is_empty() {
        return Ok(());
    }
    let sent = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        bail!(
            "SendInput delivered {sent} of {} events (target window may run at higher privilege)",
            inputs.len()
        );
    }
    Ok(())
}

fn parse_virtual_key(name: &str) -> Result<VIRTUAL_KEY> {
    let trimmed = name.trim();
    let lower = trimmed.to_ascii_lowercase();
    let vk = match lower.as_str() {
        "enter" | "return" => VK_RETURN,
        "tab" => VK_TAB,
        "escape" | "esc" => VK_ESCAPE,
        "backspace" | "bs" => VK_BACK,
        "delete" | "del" => VK_DELETE,
        "insert" | "ins" => VK_INSERT,
        "space" | "spacebar" | " " => VK_SPACE,
        "up" | "arrowup" => VK_UP,
        "down" | "arrowdown" => VK_DOWN,
        "left" | "arrowleft" => VK_LEFT,
        "right" | "arrowright" => VK_RIGHT,
        "home" => VK_HOME,
        "end" => VK_END,
        "pageup" | "page_up" | "pgup" => VK_PRIOR,
        "pagedown" | "page_down" | "pgdn" => VK_NEXT,
        "printscreen" | "prtsc" | "snapshot" => VK_SNAPSHOT,
        "capslock" | "caps" => VK_CAPITAL,
        "numlock" => VK_NUMLOCK,
        "pause" => VK_PAUSE,
        "ctrl" | "control" => VK_CONTROL,
        "alt" | "option" => VK_MENU,
        "shift" => VK_SHIFT,
        "win" | "meta" | "super" | "cmd" | "command" => VK_LWIN,
        "-" | "minus" | "subtract" => VK_OEM_MINUS,
        "=" | "equal" | "equals" | "+" | "plus" => VK_OEM_PLUS,
        "[" | "bracketleft" => VK_OEM_4,
        "]" | "bracketright" => VK_OEM_6,
        "\\" | "backslash" => VK_OEM_5,
        ";" | "semicolon" => VK_OEM_1,
        "'" | "quote" | "apostrophe" => VK_OEM_7,
        "," | "comma" => VK_OEM_COMMA,
        "." | "period" | "dot" => VK_OEM_PERIOD,
        "/" | "slash" => VK_OEM_2,
        "`" | "backquote" | "grave" | "tilde" => VK_OEM_3,
        "f1" => VK_F1,
        "f2" => VK_F2,
        "f3" => VK_F3,
        "f4" => VK_F4,
        "f5" => VK_F5,
        "f6" => VK_F6,
        "f7" => VK_F7,
        "f8" => VK_F8,
        "f9" => VK_F9,
        "f10" => VK_F10,
        "f11" => VK_F11,
        "f12" => VK_F12,
        "f13" => VK_F13,
        "f14" => VK_F14,
        "f15" => VK_F15,
        "f16" => VK_F16,
        "f17" => VK_F17,
        "f18" => VK_F18,
        "f19" => VK_F19,
        "f20" => VK_F20,
        "f21" => VK_F21,
        "f22" => VK_F22,
        "f23" => VK_F23,
        "f24" => VK_F24,
        s if s.len() == 1 => {
            let b = s.as_bytes()[0];
            if b.is_ascii_lowercase() {
                VIRTUAL_KEY((b - b'a' + b'A') as u16)
            } else if b.is_ascii_digit() {
                VIRTUAL_KEY(b as u16)
            } else {
                let scanned = unsafe { VkKeyScanW(b as u16) };
                if scanned != -1 && (scanned & 0xFF) != 0 {
                    VIRTUAL_KEY((scanned & 0xFF) as u16)
                } else {
                    bail!("unsupported key name: {name:?}");
                }
            }
        }
        _ => {
            let mut chars = trimmed.chars();
            if let (Some(ch), None) = (chars.next(), chars.next()) {
                if let Ok(code) = u16::try_from(ch as u32) {
                    let scanned = unsafe { VkKeyScanW(code) };
                    if scanned != -1 && (scanned & 0xFF) != 0 {
                        return Ok(VIRTUAL_KEY((scanned & 0xFF) as u16));
                    }
                }
            }
            bail!("unsupported key name: {name:?}");
        }
    };
    Ok(vk)
}

fn vk_press_release(vk: VIRTUAL_KEY) -> [INPUT; 2] {
    [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: Default::default(), time: 0, dwExtraInfo: 0 },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: KEYEVENTF_KEYUP, time: 0, dwExtraInfo: 0 },
            },
        },
    ]
}

/// Encode text into Win32 `SendInput` keyboard events, translating `\r\n`,
/// `\n`, and `\r` to real `VK_RETURN` presses and `\t` to `VK_TAB` so editors,
/// browsers, and chat apps handle multiline and tabbed text reliably.
fn encode_type_inputs(text: &str) -> Vec<INPUT> {
    let mut events = Vec::with_capacity(text.len().saturating_mul(2));
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    let _ = chars.next();
                }
                events.extend(vk_press_release(VK_RETURN));
            }
            '\n' => {
                events.extend(vk_press_release(VK_RETURN));
            }
            '\t' => {
                events.extend(vk_press_release(VK_TAB));
            }
            other => {
                let mut utf16 = [0u16; 2];
                for unit in other.encode_utf16(&mut utf16).iter().copied() {
                    events.push(INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: VIRTUAL_KEY(0),
                                wScan: unit,
                                dwFlags: KEYEVENTF_UNICODE,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    });
                    events.push(INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: VIRTUAL_KEY(0),
                                wScan: unit,
                                dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    });
                }
            }
        }
    }
    events
}

/// Crop an RGBA8888 image buffer to `(crop_x, crop_y, crop_w, crop_h)`.
fn crop_rgba_rect(
    rgba: &[u8],
    src_w: u32,
    src_h: u32,
    crop_x: u32,
    crop_y: u32,
    crop_w: u32,
    crop_h: u32,
) -> Option<Vec<u8>> {
    if crop_w == 0
        || crop_h == 0
        || crop_x.checked_add(crop_w)? > src_w
        || crop_y.checked_add(crop_h)? > src_h
        || rgba.len() < (src_w as usize).checked_mul(src_h as usize)?.checked_mul(4)?
    {
        return None;
    }
    let mut out = Vec::with_capacity((crop_w as usize) * (crop_h as usize) * 4);
    for row in crop_y..(crop_y + crop_h) {
        let start = ((row as usize) * (src_w as usize) + (crop_x as usize)) * 4;
        let end = start + (crop_w as usize) * 4;
        out.extend_from_slice(&rgba[start..end]);
    }
    Some(out)
}

fn read_reg_app_path(root: HKEY, exe_name: &str) -> Option<PathBuf> {
    let subkey = to_wide_null(&format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{exe_name}"));
    let mut bytes: u32 = 0;
    let status = unsafe {
        RegGetValueW(
            root,
            PCWSTR(subkey.as_ptr()),
            PCWSTR::null(),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
            None,
            None,
            Some(&mut bytes),
        )
    };
    if status.is_err() || !(2..=65536).contains(&bytes) {
        return None;
    }
    let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
    let mut read_bytes = (buf.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            root,
            PCWSTR(subkey.as_ptr()),
            PCWSTR::null(),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut c_void),
            Some(&mut read_bytes),
        )
    };
    if status.is_err() {
        return None;
    }
    let nul = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let raw = String::from_utf16_lossy(&buf[..nul]).trim().trim_matches('"').to_string();
    if raw.is_empty() {
        return None;
    }
    let path = PathBuf::from(raw);
    path.is_file().then_some(path)
}

fn find_on_path(app: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    let has_ext = app.to_ascii_lowercase().ends_with(".exe");
    for dir in std::env::split_paths(&path_var) {
        let direct = dir.join(app);
        if direct.is_file() {
            return Some(direct);
        }
        if !has_ext {
            let with_exe = dir.join(format!("{app}.exe"));
            if with_exe.is_file() {
                return Some(with_exe);
            }
        }
    }
    None
}

/// Resolve a short Windows app name (such as `"firefox"`, `"chrome"`,
/// `"msedge"`, or `"winword"`) using `PATH` and the official Windows
/// `App Paths` registry index (`HKCU` then `HKLM`), never invoking a shell.
fn resolve_windows_app_path(app: &str) -> Option<PathBuf> {
    let trimmed = app.trim().trim_matches('"');
    if trimmed.is_empty() || trimmed.contains(['\\', '/', ':']) {
        return None;
    }
    if let Some(found) = find_on_path(trimmed) {
        return Some(found);
    }
    let exe_name = if trimmed.to_ascii_lowercase().ends_with(".exe") {
        trimmed.to_string()
    } else {
        format!("{trimmed}.exe")
    };
    read_reg_app_path(HKEY_CURRENT_USER, &exe_name)
        .or_else(|| read_reg_app_path(HKEY_LOCAL_MACHINE, &exe_name))
}

fn quote_win_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.chars().any(|c| c == ' ' || c == '\t' || c == '"') {
        return arg.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                backslashes = 0;
                out.push(ch);
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

impl Driver for WindowsDriver {
    fn capabilities(&self) -> PlatformCapabilities {
        let mut sandbox_backends = vec!["virtual_desktop".to_string()];
        if detect_windows_sandbox() {
            sandbox_backends.push("windows_sandbox".to_string());
        }
        if detect_docker() {
            sandbox_backends.push("docker_desktop".to_string());
        }
        PlatformCapabilities {
            os: "windows".to_string(),
            accessibility_ready: true,
            screen_capture_ready: true,
            input_ready: true,
            virtual_desktop_ready: true,
            sandbox_backends,
            missing_tools: Vec::new(),
            permissions_hint: None,
        }
    }

    fn list_windows(&self, include_virtual: bool) -> Result<Vec<WindowInfo>> {
        let fg = unsafe { GetForegroundWindow() };
        let mut ctx =
            EnumContext { foreground: fg, virtual_desktop: false, own_pids: &self.own_pids, out: Vec::new() };
        unsafe {
            let _ = EnumWindows(Some(enum_windows_proc), LPARAM(&mut ctx as *mut EnumContext<'_> as isize));
        }

        if include_virtual {
            let vd_guard = self.virtual_desktop.lock().unwrap();
            if let Some(vd) = vd_guard.as_ref() {
                let mut vctx = EnumContext {
                    foreground: HWND(std::ptr::null_mut()),
                    virtual_desktop: true,
                    own_pids: &self.own_pids,
                    out: Vec::new(),
                };
                unsafe {
                    let _ = EnumDesktopWindows(
                        Some(vd.hdesk()),
                        Some(enum_windows_proc),
                        LPARAM(&mut vctx as *mut EnumContext<'_> as isize),
                    );
                }
                ctx.out.extend(vctx.out);
            }
        }

        Ok(ctx.out)
    }

    fn snapshot(&self, window_id: &str, max_nodes: usize) -> Result<WindowSnapshot> {
        let hwnd = parse_hwnd(window_id)?;
        let fg = unsafe { GetForegroundWindow() };
        let info = inspect_hwnd(hwnd, fg, false, true)
            .ok_or_else(|| anyhow::anyhow!("unable to inspect window {window_id}"))?;
        if let Some(reason) = is_permanently_excluded(&info, &self.own_pids, &[]) {
            bail!("{reason}");
        }

        match self.with_uia(|uia| uia.snapshot(window_id.to_string(), hwnd, max_nodes)) {
            Ok((nodes, truncated)) if !nodes.is_empty() => {
                let text_summary =
                    summarize_snapshot(&info, &nodes, SnapshotSource::Accessibility, truncated);
                Ok(WindowSnapshot {
                    window: info,
                    nodes,
                    text_summary,
                    truncated,
                    source: SnapshotSource::Accessibility,
                })
            }
            _ => {
                let text_summary = summarize_snapshot(&info, &[], SnapshotSource::FallbackOnly, false);
                Ok(WindowSnapshot {
                    window: info,
                    nodes: Vec::new(),
                    text_summary,
                    truncated: false,
                    source: SnapshotSource::FallbackOnly,
                })
            }
        }
    }

    fn screenshot(&self, window_id: &str, max_width: u32) -> Result<CapturedImage> {
        let hwnd = parse_hwnd(window_id)?;
        let fg = unsafe { GetForegroundWindow() };
        let info = inspect_hwnd(hwnd, fg, false, true)
            .ok_or_else(|| anyhow::anyhow!("unable to inspect window {window_id}"))?;
        if let Some(reason) = is_permanently_excluded(&info, &self.own_pids, &[]) {
            bail!("{reason}");
        }
        if info.minimized {
            bail!("Restore the window before taking a screenshot.");
        }

        let mut rect = RECT::default();
        unsafe { GetWindowRect(hwnd, &mut rect) }.context("GetWindowRect failed")?;
        let width = rect.right.saturating_sub(rect.left).max(0) as u32;
        let height = rect.bottom.saturating_sub(rect.top).max(0) as u32;
        if width == 0 || height == 0 {
            bail!("window has empty dimensions ({width}x{height})");
        }

        let wnd_dc = unsafe { GetWindowDC(Some(hwnd)) };
        if wnd_dc.0.is_null() {
            bail!("GetWindowDC failed for {window_id}");
        }
        let _wnd_dc_guard = WindowDcGuard { hwnd, hdc: wnd_dc };

        let mem_dc = unsafe { CreateCompatibleDC(Some(wnd_dc)) };
        if mem_dc.0.is_null() {
            bail!("CreateCompatibleDC failed");
        }
        let _mem_dc_guard = MemDcGuard(mem_dc);

        let bmp = unsafe { CreateCompatibleBitmap(wnd_dc, width as i32, height as i32) };
        if bmp.0.is_null() {
            bail!("CreateCompatibleBitmap failed");
        }
        let _bmp_guard = BitmapGuard(bmp);

        let prev_obj = unsafe { SelectObject(mem_dc, HGDIOBJ(bmp.0)) };

        let mut captured = unsafe { PrintWindow(hwnd, mem_dc, PW_RENDERFULLCONTENT) }.as_bool();
        if !captured {
            captured = unsafe { PrintWindow(hwnd, mem_dc, PRINT_WINDOW_FLAGS(0)) }.as_bool();
        }
        if !captured {
            unsafe {
                BitBlt(mem_dc, 0, 0, width as i32, height as i32, Some(wnd_dc), 0, 0, SRCCOPY)
                    .context("BitBlt fallback failed")?;
            }
        }

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32), // top-down scanlines
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bgra = vec![0u8; (width as usize) * (height as usize) * 4];
        let lines = unsafe {
            GetDIBits(
                mem_dc,
                bmp,
                0,
                height,
                Some(bgra.as_mut_ptr() as *mut c_void),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        };
        unsafe {
            let _ = SelectObject(mem_dc, prev_obj);
        }
        if lines == 0 {
            bail!("GetDIBits failed for {window_id}");
        }

        let mut rgba = bgra_to_rgba(&bgra);
        // Opaque GDI surfaces often leave every alpha byte as 0; normalize to 255.
        if rgba.as_chunks::<4>().0.iter().all(|px| px[3] == 0) {
            for px in rgba.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
        }

        // Crop away invisible DWM shadow borders (`GetWindowRect` vs
        // `DWMWA_EXTENDED_FRAME_BOUNDS`) so screenshot pixels align 1:1 with
        // `info.bounds` used by `scale_coordinates`.
        let mut ext = RECT::default();
        let dwm_ok = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                &mut ext as *mut RECT as *mut c_void,
                std::mem::size_of::<RECT>() as u32,
            )
        }
        .is_ok();
        let (final_rgba, final_w, final_h) = if dwm_ok
            && ext.left >= rect.left
            && ext.top >= rect.top
            && ext.right <= rect.right
            && ext.bottom <= rect.bottom
        {
            let cx = (ext.left - rect.left) as u32;
            let cy = (ext.top - rect.top) as u32;
            let cw = (ext.right - ext.left) as u32;
            let ch = (ext.bottom - ext.top) as u32;
            if (cx, cy, cw, ch) != (0, 0, width, height) {
                match crop_rgba_rect(&rgba, width, height, cx, cy, cw, ch) {
                    Some(cropped) => (cropped, cw, ch),
                    None => (rgba, width, height),
                }
            } else {
                (rgba, width, height)
            }
        } else {
            (rgba, width, height)
        };

        let img = encode_rgba_png(&final_rgba, final_w, final_h, max_width)?;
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

        let hwnd = parse_hwnd(window_id)?;
        let fg = unsafe { GetForegroundWindow() };
        let info = inspect_hwnd(hwnd, fg, false, true)
            .ok_or_else(|| anyhow::anyhow!("unable to inspect window {window_id}"))?;
        let all_pids = self.all_excluded_pids(excluded_pids);
        if let Some(reason) = is_permanently_excluded(&info, &all_pids, extra_excluded_apps) {
            bail!("{reason}");
        }

        match action {
            Action::Focus => {
                activate_window(hwnd, &info, &all_pids, extra_excluded_apps, false)?;
                return Ok(ActionOutcome {
                    summary: format!("Focused {}", info.title),
                    used_accessibility: true,
                    settled_ms: 0,
                });
            }
            Action::ClickRef { .. }
            | Action::SetValue { .. }
            | Action::ToggleRef { .. }
            | Action::SelectRef { .. } => {
                return self.with_uia(|uia| uia.act(window_id.to_string(), action.clone()));
            }
            Action::Click { .. } | Action::Move { .. } | Action::Drag { .. } | Action::Scroll { .. }
                if info.minimized =>
            {
                bail!("Window is minimized; call computer_act with action=\"focus\" before pointer input.");
            }
            _ => {}
        }

        let (img_w, img_h) = self
            .last_capture_dims
            .lock()
            .unwrap()
            .get(window_id)
            .copied()
            .unwrap_or((info.bounds.width, info.bounds.height));

        let mut expected_cursor = None;
        let summary = match action {
            Action::Click { x, y, button, count } => {
                activate_window(hwnd, &info, &all_pids, extra_excluded_apps, false)?;
                let (sx, sy) = scale_coordinates(*x, *y, img_w, img_h, &info.bounds)?;
                check_point_not_occluded_by_excluded(sx, sy, &all_pids, extra_excluded_apps)?;
                let (nx, ny) = screen_to_abs(sx, sy);
                let (down, up) = match button {
                    MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
                    MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
                    MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
                };
                let clicks = (*count).clamp(1, 3);
                let mut events = vec![mouse_input(
                    nx,
                    ny,
                    0,
                    MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                )];
                for _ in 0..clicks {
                    events.push(mouse_input(
                        nx,
                        ny,
                        0,
                        down | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                    ));
                    events.push(mouse_input(nx, ny, 0, up | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK));
                }
                send_inputs(&events)?;
                expected_cursor = Some((sx, sy));
                format!("Clicked {button:?} ({clicks}x) at screen ({sx}, {sy})")
            }
            Action::Move { x, y } => {
                let (sx, sy) = scale_coordinates(*x, *y, img_w, img_h, &info.bounds)?;
                check_point_not_occluded_by_excluded(sx, sy, &all_pids, extra_excluded_apps)?;
                let (nx, ny) = screen_to_abs(sx, sy);
                send_inputs(&[mouse_input(
                    nx,
                    ny,
                    0,
                    MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                )])?;
                expected_cursor = Some((sx, sy));
                format!("Moved pointer to screen ({sx}, {sy})")
            }
            Action::Drag { from_x, from_y, to_x, to_y, button } => {
                activate_window(hwnd, &info, &all_pids, extra_excluded_apps, false)?;
                let (sx0, sy0) = scale_coordinates(*from_x, *from_y, img_w, img_h, &info.bounds)?;
                let (sx1, sy1) = scale_coordinates(*to_x, *to_y, img_w, img_h, &info.bounds)?;
                check_point_not_occluded_by_excluded(sx0, sy0, &all_pids, extra_excluded_apps)?;
                check_point_not_occluded_by_excluded(sx1, sy1, &all_pids, extra_excluded_apps)?;
                let (nx0, ny0) = screen_to_abs(sx0, sy0);
                let (nx1, ny1) = screen_to_abs(sx1, sy1);
                let (down, up) = match button {
                    MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
                    MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
                    MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
                };
                send_inputs(&[
                    mouse_input(
                        nx0,
                        ny0,
                        0,
                        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                    ),
                    mouse_input(nx0, ny0, 0, down | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK),
                ])?;
                thread::sleep(Duration::from_millis(30));
                send_inputs(&[
                    mouse_input(
                        nx1,
                        ny1,
                        0,
                        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                    ),
                    mouse_input(nx1, ny1, 0, up | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK),
                ])?;
                expected_cursor = Some((sx1, sy1));
                format!("Dragged {button:?} from ({sx0}, {sy0}) to ({sx1}, {sy1})")
            }
            Action::Scroll { x, y, dx, dy } => {
                activate_window(hwnd, &info, &all_pids, extra_excluded_apps, false)?;
                let (sx, sy) = scale_coordinates(*x, *y, img_w, img_h, &info.bounds)?;
                check_point_not_occluded_by_excluded(sx, sy, &all_pids, extra_excluded_apps)?;
                let (nx, ny) = screen_to_abs(sx, sy);
                let mut events = vec![mouse_input(
                    nx,
                    ny,
                    0,
                    MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                )];
                if *dy != 0 {
                    let delta = (*dy).saturating_mul(WHEEL_DELTA) as u32;
                    events.push(mouse_input(0, 0, delta, MOUSEEVENTF_WHEEL));
                }
                if *dx != 0 {
                    let delta = (*dx).saturating_mul(WHEEL_DELTA) as u32;
                    events.push(mouse_input(0, 0, delta, MOUSEEVENTF_HWHEEL));
                }
                send_inputs(&events)?;
                expected_cursor = Some((sx, sy));
                format!("Scrolled ({dx}, {dy}) at screen ({sx}, {sy})")
            }
            Action::Type { text } => {
                activate_window(hwnd, &info, &all_pids, extra_excluded_apps, true)?;
                let active_fg = unsafe { GetForegroundWindow() };
                if let Some(fg_info) = inspect_hwnd(active_fg, active_fg, false, true) {
                    if let Some(reason) = is_permanently_excluded(&fg_info, &all_pids, extra_excluded_apps) {
                        bail!("Refusing keyboard input because an excluded window has focus: {reason}");
                    }
                }
                let events = encode_type_inputs(text);
                send_inputs(&events)?;
                format!("Typed {} characters into {}", text.chars().count(), info.title)
            }
            Action::Key { key, modifiers } => {
                activate_window(hwnd, &info, &all_pids, extra_excluded_apps, true)?;
                let active_fg = unsafe { GetForegroundWindow() };
                if let Some(fg_info) = inspect_hwnd(active_fg, active_fg, false, true) {
                    if let Some(reason) = is_permanently_excluded(&fg_info, &all_pids, extra_excluded_apps) {
                        bail!("Refusing keyboard input because an excluded window has focus: {reason}");
                    }
                }
                let mut mod_vks = Vec::with_capacity(modifiers.len());
                for m in modifiers {
                    mod_vks.push(parse_virtual_key(m)?);
                }
                let main_vk = parse_virtual_key(key)?;
                let mut events = Vec::new();
                for &vk in &mod_vks {
                    events.push(INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: vk,
                                wScan: 0,
                                dwFlags: Default::default(),
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    });
                }
                events.push(INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: main_vk,
                            wScan: 0,
                            dwFlags: Default::default(),
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                });
                events.push(INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: main_vk,
                            wScan: 0,
                            dwFlags: KEYEVENTF_KEYUP,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                });
                for &vk in mod_vks.iter().rev() {
                    events.push(INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: vk,
                                wScan: 0,
                                dwFlags: KEYEVENTF_KEYUP,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    });
                }
                send_inputs(&events)?;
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
        if req.app.trim().is_empty() {
            bail!("application name must not be empty");
        }
        let resolved = resolve_windows_app_path(&req.app);
        let launch_exe =
            resolved.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| req.app.clone());
        if let Some(reason) = is_app_permanently_excluded(&req.app, &launch_exe, &[]) {
            bail!("{reason}");
        }
        let expected_app = if resolved.is_some() { launch_exe.as_str() } else { req.app.as_str() };

        let before = self.list_windows(req.isolated).unwrap_or_default();

        if req.isolated {
            let desktop_name = self.ensure_virtual_desktop()?;
            let mut cmdline = quote_win_arg(&launch_exe);
            for arg in &req.args {
                cmdline.push(' ');
                cmdline.push_str(&quote_win_arg(arg));
            }
            let mut cmd_wide = to_wide_null(&cmdline);
            let mut desktop_wide = to_wide_null(&desktop_name);
            let cwd_wide = req.cwd.as_ref().map(|p| to_wide_null(&p.to_string_lossy()));

            let si = STARTUPINFOW {
                cb: std::mem::size_of::<STARTUPINFOW>() as u32,
                lpDesktop: PWSTR(desktop_wide.as_mut_ptr()),
                ..Default::default()
            };
            let mut pi = PROCESS_INFORMATION::default();
            unsafe {
                CreateProcessW(
                    PCWSTR::null(),
                    Some(PWSTR(cmd_wide.as_mut_ptr())),
                    None,
                    None,
                    false,
                    PROCESS_CREATION_FLAGS(CREATE_NO_WINDOW),
                    None,
                    cwd_wide.as_ref().map_or(PCWSTR::null(), |w| PCWSTR(w.as_ptr())),
                    &si,
                    &mut pi,
                )
            }
            .with_context(|| format!("CreateProcessW failed on desktop {desktop_name}"))?;
            let _hproc = OwnedHandle(pi.hProcess);
            let _hthread = OwnedHandle(pi.hThread);
            let launched_pid = pi.dwProcessId;

            let mut after = Vec::new();
            for _ in 0..15 {
                thread::sleep(Duration::from_millis(100));
                after = self.list_windows(true).unwrap_or_default();
                if let Some(win) =
                    crate::find_new_launched_window(&before, &after, Some(launched_pid), expected_app, true)
                {
                    return Ok(LaunchResult {
                        pid: Some(win.pid),
                        window_id: Some(win.id.clone()),
                        virtual_desktop: true,
                        note: format!(
                            "Launched {} on isolated Windows desktop {desktop_name} ({}).",
                            req.app, win.id
                        ),
                    });
                }
            }
            if let Some(win) =
                crate::select_launched_window(&before, &after, Some(launched_pid), expected_app, true)
            {
                return Ok(LaunchResult {
                    pid: Some(win.pid),
                    window_id: Some(win.id.clone()),
                    virtual_desktop: true,
                    note: format!("Matched existing {} window ({}).", req.app, win.id),
                });
            }
            return Ok(LaunchResult {
                pid: Some(launched_pid),
                window_id: None,
                virtual_desktop: true,
                note: format!("Launched on isolated Windows desktop {desktop_name}."),
            });
        }

        let mut cmd = Command::new(&launch_exe);
        cmd.args(&req.args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        cmd.creation_flags(CREATE_NO_WINDOW);
        if let Some(cwd) = &req.cwd {
            cmd.current_dir(cwd);
        }
        let mut child = cmd.spawn().with_context(|| format!("launch {}", req.app))?;
        let launched_pid = child.id();

        let mut after = Vec::new();
        for _ in 0..15 {
            thread::sleep(Duration::from_millis(100));
            after = self.list_windows(false).unwrap_or_default();
            if let Some(win) =
                crate::find_new_launched_window(&before, &after, Some(launched_pid), expected_app, false)
            {
                return Ok(LaunchResult {
                    pid: Some(win.pid),
                    window_id: Some(win.id.clone()),
                    virtual_desktop: false,
                    note: format!("Launched {} on the active desktop ({}).", req.app, win.id),
                });
            }
            if child.try_wait().ok().flatten().is_some() {
                thread::sleep(Duration::from_millis(150));
                after = self.list_windows(false).unwrap_or_default();
                if let Some(win) =
                    crate::find_new_launched_window(&before, &after, Some(launched_pid), expected_app, false)
                {
                    return Ok(LaunchResult {
                        pid: Some(win.pid),
                        window_id: Some(win.id.clone()),
                        virtual_desktop: false,
                        note: format!("Launched {} on the active desktop ({}).", req.app, win.id),
                    });
                }
                break;
            }
        }
        if let Some(win) =
            crate::select_launched_window(&before, &after, Some(launched_pid), expected_app, false)
        {
            return Ok(LaunchResult {
                pid: Some(win.pid),
                window_id: Some(win.id.clone()),
                virtual_desktop: false,
                note: format!("Matched existing {} window ({}).", req.app, win.id),
            });
        }
        Ok(LaunchResult {
            pid: Some(launched_pid),
            window_id: None,
            virtual_desktop: false,
            note: format!("Launched {} on the active desktop.", req.app),
        })
    }

    fn check_kill_switch(&self, expected_cursor: Option<(i32, i32)>) -> Option<KillReason> {
        let esc_state = unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) } as u16;
        if (esc_state & 0x8000) != 0 {
            return Some(KillReason::EscapePressed);
        }
        if let Some((ex, ey)) = expected_cursor {
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                let dx = (pt.x - ex).abs();
                let dy = (pt.y - ey).abs();
                let delta_px =
                    (((dx as i64 * dx as i64 + dy as i64 * dy as i64) as f64).sqrt().round()) as i32;
                if delta_px > KILL_DRIFT_PX {
                    return Some(KillReason::UserMovedMouse { delta_px });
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
            SandboxBackend::VirtualDesktop => {
                let name = self.ensure_virtual_desktop()?;
                rt.state = SandboxState {
                    active: true,
                    backend: Some(SandboxBackend::VirtualDesktop),
                    display: Some(name.clone()),
                    note: format!("Isolated Windows desktop {name} is active."),
                };
                Ok(rt.state.clone())
            }
            SandboxBackend::WindowsSandbox => {
                if !detect_windows_sandbox() {
                    bail!("Windows Sandbox is not enabled on this computer.");
                }
                let xml = build_windows_sandbox_wsb(
                    req.project_dir.as_deref(),
                    req.network,
                    req.read_only_project,
                )?;
                let wsb_path = std::env::temp_dir().join(format!("octet-sandbox-{}.wsb", std::process::id()));
                std::fs::write(&wsb_path, xml).context("write temporary .wsb configuration")?;
                let mut cmd = Command::new("WindowsSandbox.exe");
                cmd.arg(&wsb_path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
                cmd.creation_flags(CREATE_NO_WINDOW);
                let child = match cmd.spawn() {
                    Ok(c) => c,
                    Err(err) => {
                        let _ = std::fs::remove_file(&wsb_path);
                        return Err(err).context("start WindowsSandbox.exe");
                    }
                };
                rt.wsb_child = Some(child);
                rt.wsb_file = Some(wsb_path);
                rt.state = SandboxState {
                    active: true,
                    backend: Some(SandboxBackend::WindowsSandbox),
                    display: None,
                    note: "Windows Sandbox started with hardened .wsb policy.".to_string(),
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
                let mut cmd = Command::new("docker");
                cmd.args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
                cmd.creation_flags(CREATE_NO_WINDOW);
                let out = cmd.output().context("run docker desktop sandbox")?;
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
        }
    }

    fn sandbox_stop(&self) -> Result<SandboxState> {
        let mut rt = self.sandbox.lock().unwrap();
        if let Some(mut child) = rt.wsb_child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(path) = rt.wsb_file.take() {
            let _ = std::fs::remove_file(path);
        }
        if let Some(container) = rt.docker_container.take() {
            let mut cmd = Command::new("docker");
            cmd.args(["rm", "-f", &container])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            cmd.creation_flags(CREATE_NO_WINDOW);
            let _ = cmd.status();
        }
        if let Ok(mut vd) = self.virtual_desktop.lock() {
            vd.take();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_windows_command_line_arguments() {
        assert_eq!(quote_win_arg("notepad.exe"), "notepad.exe");
        assert_eq!(quote_win_arg(r"C:\Program Files\App\app.exe"), r#""C:\Program Files\App\app.exe""#);
        assert_eq!(quote_win_arg(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(quote_win_arg(r"C:\dir with space\"), r#""C:\dir with space\\""#);
    }

    #[test]
    fn parses_common_virtual_keys() {
        assert_eq!(parse_virtual_key("Enter").unwrap(), VK_RETURN);
        assert_eq!(parse_virtual_key("ctrl").unwrap(), VK_CONTROL);
        assert_eq!(parse_virtual_key("a").unwrap(), VIRTUAL_KEY(b'A' as u16));
        assert_eq!(parse_virtual_key("7").unwrap(), VIRTUAL_KEY(b'7' as u16));
        assert_eq!(parse_virtual_key("-").unwrap(), VK_OEM_MINUS);
        assert_eq!(parse_virtual_key("=").unwrap(), VK_OEM_PLUS);
        assert_eq!(parse_virtual_key("+").unwrap(), VK_OEM_PLUS);
        assert_eq!(parse_virtual_key("/").unwrap(), VK_OEM_2);
        assert_eq!(parse_virtual_key("`").unwrap(), VK_OEM_3);
        assert_eq!(parse_virtual_key("insert").unwrap(), VK_INSERT);
        assert_eq!(parse_virtual_key("printscreen").unwrap(), VK_SNAPSHOT);
        assert_eq!(parse_virtual_key("f16").unwrap(), VK_F16);
        assert!(parse_virtual_key("unknown_key_xyz").is_err());
    }

    #[test]
    fn encodes_newlines_and_tabs_as_real_virtual_keys_in_type_inputs() {
        let inputs = encode_type_inputs("a\r\nb\nc\td");
        // a (2) + Enter (2) + b (2) + Enter (2) + c (2) + Tab (2) + d (2) = 14 events.
        assert_eq!(inputs.len(), 14);
        unsafe {
            assert_eq!(inputs[2].Anonymous.ki.wVk, VK_RETURN);
            assert_eq!(inputs[3].Anonymous.ki.wVk, VK_RETURN);
            assert_eq!(inputs[6].Anonymous.ki.wVk, VK_RETURN);
            assert_eq!(inputs[10].Anonymous.ki.wVk, VK_TAB);
            assert_eq!(inputs[0].Anonymous.ki.wScan, 'a' as u16);
            assert_eq!(inputs[12].Anonymous.ki.wScan, 'd' as u16);
        }
    }

    #[test]
    fn crops_rgba_border_cleanly() {
        // 4x4 image where each pixel holds (x, y, 0, 255).
        let mut src = Vec::new();
        for y in 0u8..4 {
            for x in 0u8..4 {
                src.extend_from_slice(&[x, y, 0, 255]);
            }
        }
        let cropped = crop_rgba_rect(&src, 4, 4, 1, 1, 2, 2).unwrap();
        assert_eq!(cropped, vec![1, 1, 0, 255, 2, 1, 0, 255, 1, 2, 0, 255, 2, 2, 0, 255]);
        assert!(crop_rgba_rect(&src, 4, 4, 3, 0, 2, 2).is_none());
        assert!(crop_rgba_rect(&src, 4, 4, 0, 0, 0, 2).is_none());
    }

    #[test]
    fn filters_click_through_and_non_activatable_overlay_styles() {
        assert!(!is_overlay_ex_style(0));
        assert!(!is_overlay_ex_style(WS_EX_APPWINDOW.0));

        assert!(is_overlay_ex_style(WS_EX_TRANSPARENT.0));
        assert!(is_overlay_ex_style(WS_EX_TRANSPARENT.0 | WS_EX_APPWINDOW.0));

        assert!(is_overlay_ex_style(WS_EX_TOOLWINDOW.0));
        assert!(!is_overlay_ex_style(WS_EX_TOOLWINDOW.0 | WS_EX_APPWINDOW.0));

        assert!(is_overlay_ex_style(WS_EX_NOACTIVATE.0));
        assert!(!is_overlay_ex_style(WS_EX_NOACTIVATE.0 | WS_EX_APPWINDOW.0));
    }

    #[test]
    fn sanitizes_minimized_sentinel_bounds_only_when_minimized() {
        let sentinel = Rect { x: -32000, y: -32000, width: 160, height: 28 };
        assert_eq!(sanitize_minimized_bounds(true, sentinel), Rect::default());
        assert_eq!(sanitize_minimized_bounds(false, sentinel), sentinel);

        let left_monitor = Rect { x: -1920, y: 0, width: 1280, height: 720 };
        assert_eq!(sanitize_minimized_bounds(true, left_monitor), left_monitor);
    }
}
