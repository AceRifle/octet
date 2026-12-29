//! Windows Computer Use driver using Win32, DWM, GDI, and COM UI Automation.
//!
//! Links only standard Windows system DLLs (`user32.dll`, `gdi32.dll`,
//! `dwmapi.dll`, `ole32.dll`, `oleaut32.dll`, `kernel32.dll`) allowed by
//! `.github/check-libraries.sh`.

use crate::image::{
    bgra_to_rgba, composite_color_cursor_rgba, composite_monochrome_cursor_rgba, encode_rgba_png,
    is_mostly_black_rgba, mask_rgba_rects,
};
use crate::policy::{
    is_app_permanently_excluded, is_os_security_prompt, is_permanently_excluded, scale_coordinates,
    should_mask_in_screenshot,
};
use crate::safety::{InputArbiter, InputEvent, InputEventKind, EVENT_TAG, USER_CONTROL_YIELD_S};
use crate::sandbox::{
    build_docker_desktop_args, build_windows_sandbox_wsb, detect_docker, detect_windows_sandbox,
};
use crate::{
    summarize_snapshot, Action, ActionOutcome, CapturedImage, DisplayInfo, Driver, KillReason, LaunchRequest,
    LaunchResult, MouseButton, PlatformCapabilities, PointTarget, Rect, SandboxBackend, SandboxLaunch,
    SandboxState, ScreenCapture, SnapshotSource, UiNode, WindowInfo, WindowSnapshot,
};
use anyhow::{bail, Context, Result};
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows::core::{Interface, BOOL, BSTR, GUID, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, HANDLE, HWND, LPARAM, LRESULT, POINT, PROPERTYKEY, RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, EnumDisplayMonitors, GetDC,
    GetDIBits, GetMonitorInfoW, GetObjectW, GetWindowDC, ReleaseDC, SelectObject, BITMAP, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, HMONITOR, MONITORINFO,
    SRCCOPY,
};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
    CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Registry::{
    RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, CreateDesktopW, EnumDesktopWindows, OpenInputDesktop, DESKTOP_ACCESS_FLAGS,
    DESKTOP_CONTROL_FLAGS, HDESK,
};
use windows::Win32::System::Threading::{
    AttachThreadInput, CreateProcessW, GetCurrentThreadId, OpenProcess, OpenProcessToken,
    QueryFullProcessImageNameW, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, STARTUPINFOW,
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
    GetAsyncKeyState, MapVirtualKeyW, SendInput, VkKeyScanW, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE,
    KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEINPUT, VIRTUAL_KEY, VK_BACK,
    VK_CAPITAL, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_F10, VK_F11, VK_F12, VK_F13,
    VK_F14, VK_F15, VK_F16, VK_F17, VK_F18, VK_F19, VK_F2, VK_F20, VK_F21, VK_F22, VK_F23, VK_F24, VK_F3,
    VK_F4, VK_F5, VK_F6, VK_F7, VK_F8, VK_F9, VK_HOME, VK_INSERT, VK_LEFT, VK_LWIN, VK_MENU, VK_NEXT,
    VK_NUMLOCK, VK_OEM_1, VK_OEM_2, VK_OEM_3, VK_OEM_4, VK_OEM_5, VK_OEM_6, VK_OEM_7, VK_OEM_COMMA,
    VK_OEM_MINUS, VK_OEM_PERIOD, VK_OEM_PLUS, VK_PAUSE, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SNAPSHOT,
    VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::Shell::{
    ApplicationActivationManager, BHID_EnumItems, IApplicationActivationManager, IEnumShellItems, IShellItem,
    IShellItem2, SHCreateItemFromParsingName, AO_NONE, SIGDN_NORMALDISPLAY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, BringWindowToTop, CallNextHookEx, DispatchMessageW, EnumWindows, GetAncestor,
    GetCursorInfo, GetCursorPos, GetForegroundWindow, GetIconInfo, GetMessageW, GetSystemMetrics,
    GetWindowLongW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
    IsWindow, IsWindowVisible, PostThreadMessageW, SetForegroundWindow, SetWindowsHookExW, ShowWindow,
    TranslateMessage, UnhookWindowsHookEx, WindowFromPoint, ASFW_ANY, CURSORINFO, CURSOR_SHOWING, GA_ROOT,
    GWL_EXSTYLE, ICONINFO, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT, SM_CXSCREEN, SM_CXVIRTUALSCREEN,
    SM_CYSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_RESTORE, SW_SHOW,
    WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
    WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_QUIT, WM_RBUTTONDOWN, WM_RBUTTONUP,
    WM_SYSKEYDOWN, WM_SYSKEYUP, WM_XBUTTONDOWN, WM_XBUTTONUP, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const PW_RENDERFULLCONTENT: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(0x0000_0002);
const DESKTOP_ACCESS_ALL: u32 = 0x000F_01FF;
const DESKTOP_READOBJECTS: u32 = 0x0001;
const MONITORINFOF_PRIMARY_FLAG: u32 = 0x0000_0001;
const SETTLE_MS: u64 = 120;
const TYPE_CHAR_DELAY_MS: u64 = 8;
const DRAG_STEP_DELAY_MS: u64 = 16;
const DRAG_PRE_DOWN_MS: u64 = 20;
const DRAG_POST_DOWN_MS: u64 = 35;
const DRAG_PRE_UP_MS: u64 = 60;
const CHORD_MOD_DELAY_MS: u64 = 10;
const KILL_DRIFT_PX: i32 = 40;
const MAX_UIA_DEPTH: usize = 24;
const DEFAULT_MAX_NODES: usize = 200;
const HARD_MAX_NODES: usize = 500;
const WHEEL_DELTA: i32 = 120;

/// `PKEY_AppUserModel_ID` (System.AppUserModel.ID) for `shell:AppsFolder` UWP resolution.
const PKEY_APP_USER_MODEL_ID: PROPERTYKEY =
    PROPERTYKEY { fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3), pid: 5 };

struct ScreenDcGuard(HDC);
impl Drop for ScreenDcGuard {
    fn drop(&mut self) {
        if !self.0 .0.is_null() {
            unsafe {
                let _ = ReleaseDC(None, self.0);
            }
        }
    }
}

struct InputHookState {
    active: bool,
    start: Instant,
    arbiter: InputArbiter,
}

fn input_hook_state() -> &'static Mutex<InputHookState> {
    static STATE: OnceLock<Mutex<InputHookState>> = OnceLock::new();
    STATE.get_or_init(|| {
        Mutex::new(InputHookState { active: false, start: Instant::now(), arbiter: InputArbiter::new() })
    })
}

unsafe extern "system" fn ll_keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let info = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        let msg = wparam.0 as u32;
        let kind = match msg {
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                Some(InputEventKind::KeyDown { escape: info.vkCode == VK_ESCAPE.0 as u32 })
            }
            WM_KEYUP | WM_SYSKEYUP => Some(InputEventKind::KeyUp),
            _ => None,
        };
        if let Some(kind) = kind {
            if let Ok(mut st) = input_hook_state().try_lock() {
                let active = st.active;
                let t = st.start.elapsed().as_secs_f64();
                let _ = st.arbiter.observe(InputEvent { kind, tag: info.dwExtraInfo, time_s: t }, active);
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

unsafe extern "system" fn ll_mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
        let msg = wparam.0 as u32;
        let kind = match msg {
            WM_MOUSEMOVE => Some(InputEventKind::MouseMove { x: info.pt.x, y: info.pt.y }),
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN => {
                Some(InputEventKind::MouseDown)
            }
            WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP | WM_XBUTTONUP => Some(InputEventKind::MouseUp),
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => Some(InputEventKind::Scroll),
            _ => None,
        };
        if let Some(kind) = kind {
            if let Ok(mut st) = input_hook_state().try_lock() {
                let active = st.active;
                let t = st.start.elapsed().as_secs_f64();
                let _ = st.arbiter.observe(InputEvent { kind, tag: info.dwExtraInfo, time_s: t }, active);
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

fn monitor_now_s() -> f64 {
    input_hook_state().lock().map(|st| st.start.elapsed().as_secs_f64()).unwrap_or(0.0)
}

fn check_user_mouse_yield(hook_running: bool, since_s: Option<f64>) -> Result<()> {
    if !hook_running {
        return Ok(());
    }
    let Ok(st) = input_hook_state().lock() else { return Ok(()) };
    if let Some(reason) = st.arbiter.triggered() {
        bail!("Stopped by user kill switch ({reason:?}).");
    }
    let now_s = st.start.elapsed().as_secs_f64();
    let yielded = match since_s {
        Some(since) => st.arbiter.user_mouse_since(since),
        None => st.arbiter.user_mouse_active(now_s, USER_CONTROL_YIELD_S),
    };
    if yielded {
        bail!(
            "Stopped mouse control because you are using the mouse (Computer Use is still active — retry \
             once the mouse is free, or use keyboard/accessibility actions)."
        );
    }
    Ok(())
}

fn check_user_keyboard_yield(hook_running: bool, since_s: Option<f64>) -> Result<()> {
    if !hook_running {
        return Ok(());
    }
    let Ok(st) = input_hook_state().lock() else { return Ok(()) };
    if let Some(reason) = st.arbiter.triggered() {
        bail!("Stopped by user kill switch ({reason:?}).");
    }
    let now_s = st.start.elapsed().as_secs_f64();
    let yielded = match since_s {
        Some(since) => st.arbiter.user_keyboard_since(since),
        None => st.arbiter.user_keyboard_active(now_s, USER_CONTROL_YIELD_S),
    };
    if yielded {
        bail!(
            "Stopped keyboard control because you are using the keyboard (Computer Use is still active — \
             retry once the keyboard is free)."
        );
    }
    Ok(())
}

fn check_cursor_drift_fallback(expected_cursor: (i32, i32)) -> Result<()> {
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_ok() {
        let dx = (pt.x - expected_cursor.0).abs();
        let dy = (pt.y - expected_cursor.1).abs();
        let delta_px = (((dx as i64 * dx as i64 + dy as i64 * dy as i64) as f64).sqrt().round()) as i32;
        if delta_px > KILL_DRIFT_PX {
            bail!(
                "Stopped mouse control because you moved the mouse ({delta_px} px) (Computer Use is still \
                 active)."
            );
        }
    }
    Ok(())
}

struct WindowsInputMonitor {
    thread_id: std::sync::Arc<AtomicU32>,
    running: std::sync::Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl WindowsInputMonitor {
    fn start() -> Option<Self> {
        {
            let mut st = input_hook_state().lock().unwrap();
            st.arbiter.reset();
            st.active = true;
        }
        let thread_id = std::sync::Arc::new(AtomicU32::new(0));
        let running = std::sync::Arc::new(AtomicBool::new(false));
        let tid_clone = thread_id.clone();
        let run_clone = running.clone();
        let (ready_tx, ready_rx) = mpsc::channel::<bool>();

        let join = thread::Builder::new()
            .name("octet-computer-input-monitor".to_string())
            .spawn(move || {
                let tid = unsafe { GetCurrentThreadId() };
                tid_clone.store(tid, Ordering::SeqCst);
                let kb = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard_proc), None, 0) };
                let ms = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(ll_mouse_proc), None, 0) };
                let (kb_hook, ms_hook) = match (kb, ms) {
                    (Ok(k), Ok(m)) => (k, m),
                    (k, m) => {
                        if let Ok(h) = k {
                            let _ = unsafe { UnhookWindowsHookEx(h) };
                        }
                        if let Ok(h) = m {
                            let _ = unsafe { UnhookWindowsHookEx(h) };
                        }
                        let _ = ready_tx.send(false);
                        return;
                    }
                };
                run_clone.store(true, Ordering::SeqCst);
                let _ = ready_tx.send(true);

                let mut msg = MSG::default();
                loop {
                    let res = unsafe { GetMessageW(&mut msg, None, 0, 0) }.0;
                    if res <= 0 {
                        break;
                    }
                    unsafe {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                let _ = unsafe { UnhookWindowsHookEx(kb_hook) };
                let _ = unsafe { UnhookWindowsHookEx(ms_hook) };
                run_clone.store(false, Ordering::SeqCst);
            })
            .ok()?;

        let installed = ready_rx.recv_timeout(Duration::from_millis(500)).unwrap_or(false);
        if !installed {
            let mut st = input_hook_state().lock().unwrap();
            st.active = false;
            let _ = join.join();
            return None;
        }
        Some(Self { thread_id, running, join: Some(join) })
    }

    fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    fn stop(&mut self) {
        {
            let mut st = input_hook_state().lock().unwrap();
            st.active = false;
            st.arbiter.reset();
        }
        let tid = self.thread_id.load(Ordering::SeqCst);
        if tid != 0 {
            let _ = unsafe { PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0)) };
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for WindowsInputMonitor {
    fn drop(&mut self) {
        self.stop();
    }
}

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
    InspectTarget {
        point: Option<(i32, i32)>,
        reply: mpsc::Sender<(Option<String>, Option<String>, bool)>,
    },
    FocusedPasswordRect {
        reply: mpsc::Sender<Option<Rect>>,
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

    fn inspect_target(&self, point: Option<(i32, i32)>) -> (Option<String>, Option<String>, bool) {
        let (reply_tx, reply_rx) = mpsc::channel();
        let Some(tx) = self.tx.as_ref() else {
            return (None, None, false);
        };
        if tx.send(UiaRequest::InspectTarget { point, reply: reply_tx }).is_err() {
            return (None, None, false);
        }
        reply_rx.recv_timeout(Duration::from_millis(250)).unwrap_or((None, None, false))
    }

    fn focused_password_rect(&self) -> Option<Rect> {
        let (reply_tx, reply_rx) = mpsc::channel();
        let tx = self.tx.as_ref()?;
        tx.send(UiaRequest::FocusedPasswordRect { reply: reply_tx }).ok()?;
        reply_rx.recv_timeout(Duration::from_millis(150)).ok().flatten()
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
            UiaRequest::InspectTarget { point, reply } => {
                let elem = match point {
                    Some((x, y)) => unsafe { uia.ElementFromPoint(POINT { x, y }) }.ok(),
                    None => unsafe { uia.GetFocusedElement() }.ok(),
                };
                let info = elem
                    .map(|el| {
                        let role = unsafe { el.CurrentControlType() }
                            .ok()
                            .map(|ct| control_type_name(ct).to_string());
                        let name = unsafe { el.CurrentName() }
                            .ok()
                            .map(|b| b.to_string())
                            .filter(|s| !s.trim().is_empty());
                        let is_pw = unsafe { el.CurrentIsPassword() }.map(|b| b.as_bool()).unwrap_or(false);
                        (role, name, is_pw)
                    })
                    .unwrap_or((None, None, false));
                let _ = reply.send(info);
            }
            UiaRequest::FocusedPasswordRect { reply } => {
                let rect = unsafe { uia.GetFocusedElement() }.ok().and_then(|el| {
                    if !unsafe { el.CurrentIsPassword() }.map(|b| b.as_bool()).unwrap_or(false) {
                        return None;
                    }
                    let r = unsafe { el.CurrentBoundingRectangle() }.ok()?;
                    let w = r.right.saturating_sub(r.left);
                    let h = r.bottom.saturating_sub(r.top);
                    (w > 0 && h > 0).then_some(Rect {
                        x: r.left,
                        y: r.top,
                        width: w as u32,
                        height: h as u32,
                    })
                });
                let _ = reply.send(rect);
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
        let offscreen = unsafe { elem.CurrentIsOffscreen() }.map(|b| b.as_bool()).unwrap_or(false);
        let bounds = unsafe { elem.CurrentBoundingRectangle() }.ok().and_then(|r| {
            let w = r.right.saturating_sub(r.left);
            let h = r.bottom.saturating_sub(r.top);
            if w > 0 && h > 0 {
                Some(Rect { x: r.left, y: r.top, width: w as u32, height: h as u32 })
            } else {
                None
            }
        });

        // Skip completely hidden/collapsed offscreen subtrees (such as Firefox's
        // 25+ hidden `<menupopup>` elements and inactive background tabs) so
        // real visible controls fit inside the node budget.
        if depth > 0 && offscreen && !focused && (bounds.is_none() || matches!(role, "menu" | "document")) {
            continue;
        }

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
    last_screen_capture: Mutex<HashMap<String, (u32, u32, Rect)>>,
    input_monitor: Mutex<Option<WindowsInputMonitor>>,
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
            last_screen_capture: Mutex::new(HashMap::new()),
            input_monitor: Mutex::new(None),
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

    fn is_input_monitor_running(&self) -> bool {
        self.input_monitor.lock().ok().and_then(|g| g.as_ref().map(|m| m.is_running())).unwrap_or(false)
    }

    fn focus_launched_window(&self, win: &WindowInfo) {
        if let Ok(hwnd) = parse_hwnd(&win.id) {
            let _ = activate_window(hwnd, win, &self.own_pids, &[], false);
        }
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
        if let Ok(mut mon) = self.input_monitor.lock() {
            if let Some(mut m) = mon.take() {
                m.stop();
            }
        }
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
            mi: MOUSEINPUT { dx, dy, mouseData: mouse_data, dwFlags: flags, time: 0, dwExtraInfo: EVENT_TAG },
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
            "Windows blocked input ({sent} of {} events delivered). An administrator window or UAC prompt \
             may have focus — ask the user to handle it on screen.",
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

fn is_extended_vk(vk: VIRTUAL_KEY) -> bool {
    matches!(
        vk,
        VK_LWIN
            | VK_LEFT
            | VK_RIGHT
            | VK_UP
            | VK_DOWN
            | VK_HOME
            | VK_END
            | VK_PRIOR
            | VK_NEXT
            | VK_INSERT
            | VK_DELETE
            | VK_SNAPSHOT
            | VK_PAUSE
    )
}

fn vk_input(vk: VIRTUAL_KEY, key_up: bool) -> INPUT {
    let mut flags = Default::default();
    if is_extended_vk(vk) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if key_up {
        flags |= KEYEVENTF_KEYUP;
    }
    let scan = unsafe { MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC) } as u16;
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: EVENT_TAG },
        },
    }
}

fn vk_press_release(vk: VIRTUAL_KEY) -> [INPUT; 2] {
    [vk_input(vk, false), vk_input(vk, true)]
}

/// Split text into per-character Win32 `SendInput` chunks, translating `\r\n`,
/// `\n`, and `\r` to real `VK_RETURN` presses and `\t` to `VK_TAB`.
///
/// Sending one character chunk at a time with a brief pacing delay prevents
/// Windows 11 WinUI 3 / Text Services Framework (`VK_PACKET`) queues from
/// dropping or repeating characters on long or Unicode strings.
fn encode_type_chunks(text: &str) -> Vec<Vec<INPUT>> {
    let mut chunks = Vec::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    let _ = chars.next();
                }
                chunks.push(vk_press_release(VK_RETURN).to_vec());
            }
            '\n' => {
                chunks.push(vk_press_release(VK_RETURN).to_vec());
            }
            '\t' => {
                chunks.push(vk_press_release(VK_TAB).to_vec());
            }
            other => {
                let mut utf16 = [0u16; 2];
                let units = other.encode_utf16(&mut utf16);
                let mut events = Vec::with_capacity(units.len() * 2);
                for &unit in units.iter() {
                    events.push(INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: VIRTUAL_KEY(0),
                                wScan: unit,
                                dwFlags: KEYEVENTF_UNICODE,
                                time: 0,
                                dwExtraInfo: EVENT_TAG,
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
                                dwExtraInfo: EVENT_TAG,
                            },
                        },
                    });
                }
                chunks.push(events);
            }
        }
    }
    chunks
}

#[cfg(test)]
fn encode_type_inputs(text: &str) -> Vec<INPUT> {
    encode_type_chunks(text).into_iter().flatten().collect()
}

fn send_type_paced(
    text: &str,
    driver: &WindowsDriver,
    hook_running: bool,
    action_start_s: f64,
) -> Result<()> {
    let chunks = encode_type_chunks(text);
    let last_idx = chunks.len().saturating_sub(1);
    for (idx, chunk) in chunks.into_iter().enumerate() {
        if let Some(reason) = driver.check_kill_switch(None) {
            bail!("Stopped by user kill switch ({reason:?}).");
        }
        check_user_keyboard_yield(hook_running, Some(action_start_s))?;
        send_inputs(&chunk)?;
        if idx < last_idx {
            thread::sleep(Duration::from_millis(TYPE_CHAR_DELAY_MS));
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn send_drag_smooth(
    sx0: i32,
    sy0: i32,
    sx1: i32,
    sy1: i32,
    button: MouseButton,
    driver: &WindowsDriver,
    hook_running: bool,
    action_start_s: f64,
) -> Result<()> {
    let (nx0, ny0) = screen_to_abs(sx0, sy0);
    let (down, up) = match button {
        MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
    };
    // Hover on the drag source briefly before pressing down so browsers and
    // native OLE drag-and-drop targets register pointer entry cleanly.
    send_inputs(&[mouse_input(
        nx0,
        ny0,
        0,
        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
    )])?;
    thread::sleep(Duration::from_millis(DRAG_PRE_DOWN_MS));
    send_inputs(&[mouse_input(nx0, ny0, 0, down | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK)])?;
    thread::sleep(Duration::from_millis(DRAG_POST_DOWN_MS));

    let dx_total = (sx1 - sx0) as f64;
    let dy_total = (sy1 - sy0) as f64;
    let dist = dx_total.hypot(dy_total);
    let steps = ((dist.round() as u32) / 35).clamp(4, 18);
    let mut cur_nx = nx0;
    let mut cur_ny = ny0;
    let mut abort_err: Option<anyhow::Error> = None;

    // Kick past Windows' SM_CXDRAG / SM_CYDRAG threshold (4px) first so OLE
    // DoDragDrop / HTML5 dragstart engages before sweeping to the target.
    if dist >= 12.0 {
        let nudge_x = sx0 + (dx_total / dist * 8.0).round() as i32;
        let nudge_y = sy0 + (dy_total / dist * 8.0).round() as i32;
        let (nnx, nny) = screen_to_abs(nudge_x, nudge_y);
        cur_nx = nnx;
        cur_ny = nny;
        if let Err(err) = send_inputs(&[mouse_input(
            nnx,
            nny,
            0,
            MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
        )]) {
            abort_err = Some(err);
        } else {
            thread::sleep(Duration::from_millis(25));
        }
    }

    if abort_err.is_none() {
        for step in 1..=steps {
            thread::sleep(Duration::from_millis(DRAG_STEP_DELAY_MS));
            if let Some(reason) = driver.check_kill_switch(None) {
                abort_err = Some(anyhow::anyhow!("Stopped by user kill switch ({reason:?})."));
                break;
            }
            if let Err(err) = check_user_mouse_yield(hook_running, Some(action_start_s)) {
                abort_err = Some(err);
                break;
            }
            let sx = sx0 + (((sx1 - sx0) as i64 * (step as i64)) / (steps as i64)) as i32;
            let sy = sy0 + (((sy1 - sy0) as i64 * (step as i64)) / (steps as i64)) as i32;
            let (nx, ny) = screen_to_abs(sx, sy);
            cur_nx = nx;
            cur_ny = ny;
            if let Err(err) = send_inputs(&[mouse_input(
                nx,
                ny,
                0,
                MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
            )]) {
                abort_err = Some(err);
                break;
            }
        }
    }

    // Dwell briefly over the drop target before releasing so browser/OLE
    // DragEnter and DragOver handlers process before Drop fires.
    if abort_err.is_none() {
        thread::sleep(Duration::from_millis(DRAG_PRE_UP_MS));
    }

    // Always release the held mouse button even when aborted.
    let up_res =
        send_inputs(&[mouse_input(cur_nx, cur_ny, 0, up | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK)]);
    if let Some(err) = abort_err {
        return Err(err);
    }
    up_res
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

unsafe extern "system" fn enum_monitors_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let out = &mut *(lparam.0 as *mut Vec<(Rect, bool)>);
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if GetMonitorInfoW(hmonitor, &mut mi).as_bool() {
        let r = mi.rcMonitor;
        let w = r.right.saturating_sub(r.left).max(0) as u32;
        let h = r.bottom.saturating_sub(r.top).max(0) as u32;
        if w > 0 && h > 0 {
            let primary = (mi.dwFlags & MONITORINFOF_PRIMARY_FLAG) != 0;
            out.push((Rect { x: r.left, y: r.top, width: w, height: h }, primary));
        }
    }
    BOOL(1)
}

fn enumerate_windows_displays() -> Vec<DisplayInfo> {
    let mut raw: Vec<(Rect, bool)> = Vec::new();
    unsafe {
        let _ =
            EnumDisplayMonitors(None, None, Some(enum_monitors_proc), LPARAM(&mut raw as *mut _ as isize));
    }
    // Primary display first, then left-to-right, top-to-bottom.
    raw.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.x.cmp(&b.0.x)).then_with(|| a.0.y.cmp(&b.0.y)));
    if raw.is_empty() {
        let w = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(1) as u32;
        let h = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(1) as u32;
        return vec![DisplayInfo {
            id: "display:0".to_string(),
            name: "Primary display".to_string(),
            bounds: Rect { x: 0, y: 0, width: w, height: h },
            primary: true,
            scale_milli: 1000,
        }];
    }
    raw.into_iter()
        .enumerate()
        .map(|(idx, (bounds, primary))| DisplayInfo {
            id: format!("display:{idx}"),
            name: if primary { "Primary display".to_string() } else { format!("Display {}", idx + 1) },
            bounds,
            primary,
            scale_milli: 1000,
        })
        .collect()
}

fn virtual_screen_display() -> DisplayInfo {
    let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1) as u32;
    let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1) as u32;
    DisplayInfo {
        id: "all".to_string(),
        name: "All displays".to_string(),
        bounds: Rect { x: vx, y: vy, width: vw, height: vh },
        primary: false,
        scale_milli: 1000,
    }
}

fn resolve_windows_display(display: Option<&str>) -> Result<DisplayInfo> {
    let displays = enumerate_windows_displays();
    let Some(raw) = display.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(displays.into_iter().next().unwrap_or_else(virtual_screen_display));
    };
    let lower = raw.to_ascii_lowercase();
    if lower == "all" || lower == "virtual" {
        return Ok(virtual_screen_display());
    }
    if lower == "primary" || lower == "main" {
        return Ok(displays
            .iter()
            .find(|d| d.primary)
            .cloned()
            .unwrap_or_else(|| displays.into_iter().next().unwrap_or_else(virtual_screen_display)));
    }
    if let Some(found) = displays.iter().find(|d| d.id.eq_ignore_ascii_case(&lower)) {
        return Ok(found.clone());
    }
    if let Ok(idx) = lower.parse::<usize>() {
        if let Some(found) = displays.get(idx) {
            return Ok(found.clone());
        }
    }
    bail!(
        "Unknown display \"{raw}\". Available displays: {}",
        displays.iter().map(|d| d.id.as_str()).collect::<Vec<_>>().join(", ")
    );
}

struct MaskEnumCtx<'a> {
    extra_excluded: &'a [String],
    rects: Vec<Rect>,
}

unsafe extern "system" fn enum_masked_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut MaskEnumCtx<'_>);
    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return BOOL(1);
    }
    let mut cloaked: u32 = 0;
    if DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        &mut cloaked as *mut u32 as *mut c_void,
        std::mem::size_of::<u32>() as u32,
    )
    .is_ok()
        && cloaked != 0
    {
        return BOOL(1);
    }
    let fg = GetForegroundWindow();
    if let Some(info) = inspect_hwnd(hwnd, fg, false, true) {
        if info.bounds.width > 0
            && info.bounds.height > 0
            && should_mask_in_screenshot(&info, ctx.extra_excluded)
        {
            ctx.rects.push(info.bounds);
        }
    }
    BOOL(1)
}

fn collect_masked_window_rects(extra_excluded: &[String]) -> Vec<Rect> {
    let mut ctx = MaskEnumCtx { extra_excluded, rects: Vec::new() };
    unsafe {
        let _ = EnumWindows(Some(enum_masked_windows_proc), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.rects
}

fn capture_desktop_rect_rgba(bounds: &Rect, draw_cursor: bool) -> Result<Vec<u8>> {
    if bounds.width == 0 || bounds.height == 0 {
        bail!("capture region has empty dimensions ({}x{})", bounds.width, bounds.height);
    }
    let screen_dc = unsafe { GetDC(None) };
    if screen_dc.0.is_null() {
        bail!("GetDC(NULL) failed");
    }
    let _screen_guard = ScreenDcGuard(screen_dc);

    let mem_dc = unsafe { CreateCompatibleDC(Some(screen_dc)) };
    if mem_dc.0.is_null() {
        bail!("CreateCompatibleDC failed");
    }
    let _mem_guard = MemDcGuard(mem_dc);

    let bmp = unsafe { CreateCompatibleBitmap(screen_dc, bounds.width as i32, bounds.height as i32) };
    if bmp.0.is_null() {
        bail!("CreateCompatibleBitmap failed");
    }
    let _bmp_guard = BitmapGuard(bmp);

    let prev_obj = unsafe { SelectObject(mem_dc, HGDIOBJ(bmp.0)) };
    unsafe {
        BitBlt(
            mem_dc,
            0,
            0,
            bounds.width as i32,
            bounds.height as i32,
            Some(screen_dc),
            bounds.x,
            bounds.y,
            SRCCOPY | CAPTUREBLT,
        )
        .context("BitBlt desktop capture failed")?;
    }

    let mut bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: bounds.width as i32,
            biHeight: -(bounds.height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bgra = vec![0u8; (bounds.width as usize) * (bounds.height as usize) * 4];
    let lines = unsafe {
        GetDIBits(
            mem_dc,
            bmp,
            0,
            bounds.height,
            Some(bgra.as_mut_ptr() as *mut c_void),
            &mut bmi,
            DIB_RGB_COLORS,
        )
    };
    unsafe {
        let _ = SelectObject(mem_dc, prev_obj);
    }
    if lines == 0 {
        bail!("GetDIBits failed for screen capture");
    }
    let mut rgba = bgra_to_rgba(&bgra);
    // Desktop captures are always opaque; normalize GDI alpha bytes unconditionally.
    for px in rgba.as_chunks_mut::<4>().0 {
        px[3] = 255;
    }

    if draw_cursor {
        composite_live_cursor_onto_rgba(
            screen_dc,
            &mut rgba,
            bounds.width,
            bounds.height,
            bounds.x,
            bounds.y,
        );
    }

    Ok(rgba)
}

fn read_hbitmap_bgra(hdc: HDC, hbmp: HBITMAP) -> Option<(u32, u32, Vec<u8>)> {
    if hbmp.0.is_null() {
        return None;
    }
    let mut bm = BITMAP::default();
    let got = unsafe {
        GetObjectW(
            HGDIOBJ(hbmp.0),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut BITMAP as *mut c_void),
        )
    };
    if got == 0 || bm.bmWidth <= 0 || bm.bmHeight == 0 {
        return None;
    }
    let w = bm.bmWidth as u32;
    let h = bm.bmHeight.unsigned_abs();
    let mut bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            biHeight: -(h as i32), // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bgra = vec![0u8; (w as usize).checked_mul(h as usize)?.checked_mul(4)?];
    let lines = unsafe {
        GetDIBits(hdc, hbmp, 0, h, Some(bgra.as_mut_ptr() as *mut c_void), &mut bmi, DIB_RGB_COLORS)
    };
    if lines == 0 {
        return None;
    }
    Some((w, h, bgra))
}

/// Composite the live system cursor directly onto the captured RGBA buffer in
/// pure Rust so monochrome XOR cursors (like the Windows I-beam over dark text
/// editors) render cleanly instead of painting a solid white square.
fn composite_live_cursor_onto_rgba(
    screen_dc: HDC,
    rgba: &mut [u8],
    dst_w: u32,
    dst_h: u32,
    origin_x: i32,
    origin_y: i32,
) {
    let mut ci = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() };
    if unsafe { GetCursorInfo(&mut ci) }.is_err()
        || (ci.flags.0 & CURSOR_SHOWING.0) == 0
        || ci.hCursor.0.is_null()
    {
        return;
    }
    let mut icon_info = ICONINFO::default();
    if unsafe { GetIconInfo(ci.hCursor.into(), &mut icon_info) }.is_err() {
        return;
    }
    let _mask_guard = BitmapGuard(icon_info.hbmMask);
    let _color_guard = BitmapGuard(icon_info.hbmColor);

    let draw_x = ci.ptScreenPos.x - origin_x - (icon_info.xHotspot as i32);
    let draw_y = ci.ptScreenPos.y - origin_y - (icon_info.yHotspot as i32);

    if !icon_info.hbmColor.0.is_null() {
        if let Some((cw, ch, color_bgra)) = read_hbitmap_bgra(screen_dc, icon_info.hbmColor) {
            let mask_bgra = read_hbitmap_bgra(screen_dc, icon_info.hbmMask)
                .filter(|(mw, mh, _)| *mw == cw && *mh >= ch)
                .map(|(_, _, buf)| buf);
            composite_color_cursor_rgba(
                rgba,
                dst_w,
                dst_h,
                draw_x,
                draw_y,
                cw,
                ch,
                &color_bgra,
                mask_bgra.as_deref(),
            );
        }
    } else if let Some((mw, mh, mask_bgra)) = read_hbitmap_bgra(screen_dc, icon_info.hbmMask) {
        if mh >= 2 {
            let cur_h = mh / 2;
            let half_bytes = (mw as usize) * (cur_h as usize) * 4;
            if mask_bgra.len() >= half_bytes * 2 {
                composite_monochrome_cursor_rgba(
                    rgba,
                    dst_w,
                    dst_h,
                    draw_x,
                    draw_y,
                    mw,
                    cur_h,
                    &mask_bgra[..half_bytes],
                    &mask_bgra[half_bytes..half_bytes * 2],
                );
            }
        }
    }
}

fn is_secure_desktop_active() -> bool {
    let res = unsafe {
        OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_ACCESS_FLAGS(DESKTOP_READOBJECTS))
    };
    match res {
        Ok(hdesk) => {
            unsafe {
                let _ = CloseDesktop(hdesk);
            }
            false
        }
        Err(_) => true,
    }
}

fn is_process_elevated(pid: u32) -> bool {
    if pid <= 4 {
        return false;
    }
    let Ok(proc_handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        // Access denied on a real PID is a strong signal that the process runs
        // at a higher integrity / privilege level than Octet.
        return true;
    };
    let _proc_guard = OwnedHandle(proc_handle);
    let mut token = HANDLE::default();
    if unsafe { OpenProcessToken(proc_handle, TOKEN_QUERY, &mut token) }.is_err() {
        return false;
    }
    let _tok_guard = OwnedHandle(token);
    let mut elev = TOKEN_ELEVATION::default();
    let mut ret_len = 0u32;
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elev as *mut TOKEN_ELEVATION as *mut c_void),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
    };
    ok.is_ok() && elev.TokenIsElevated != 0
}

fn pwstr_to_string_and_free(ptr: PWSTR) -> Option<String> {
    if ptr.0.is_null() {
        return None;
    }
    let s = unsafe { ptr.to_string().ok() };
    unsafe {
        CoTaskMemFree(Some(ptr.0 as *const c_void));
    }
    s
}

/// Resolve and launch a Start Menu / Microsoft Store / Win11 packaged app via
/// `shell:AppsFolder` + `IApplicationActivationManager::ActivateApplication`
/// (inspired by Cua `launch_uwp.rs`), returning the real launched process PID.
fn launch_via_apps_folder(query: &str, args: &[String]) -> Result<Option<u32>> {
    let needle = query.trim().to_ascii_lowercase();
    let needle_stem = needle.strip_suffix(".exe").unwrap_or(&needle);
    if needle_stem.is_empty() {
        return Ok(None);
    }

    let co_init = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let need_uninit = co_init.is_ok();
    struct CoGuard(bool);
    impl Drop for CoGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }
    let _co = CoGuard(need_uninit);

    let folder: IShellItem = unsafe { SHCreateItemFromParsingName(&HSTRING::from("shell:AppsFolder"), None) }
        .context("open shell:AppsFolder")?;
    let enumerator: IEnumShellItems =
        unsafe { folder.BindToHandler(None, &BHID_EnumItems) }.context("enumerate shell:AppsFolder")?;

    let mut exact_aumid: Option<String> = None;
    let mut prefix_aumid: Option<String> = None;
    loop {
        let mut items: [Option<IShellItem>; 1] = [None];
        let mut fetched = 0u32;
        let hr = unsafe { enumerator.Next(&mut items, Some(&mut fetched)) };
        if hr.is_err() || fetched == 0 {
            break;
        }
        let Some(item) = items[0].take() else { break };
        let display = unsafe { item.GetDisplayName(SIGDN_NORMALDISPLAY) }
            .ok()
            .and_then(pwstr_to_string_and_free)
            .unwrap_or_default();
        let display_lower = display.trim().to_ascii_lowercase();
        if display_lower.is_empty() {
            continue;
        }
        let Ok(item2) = item.cast::<IShellItem2>() else { continue };
        let aumid =
            unsafe { item2.GetString(&PKEY_APP_USER_MODEL_ID) }.ok().and_then(pwstr_to_string_and_free);
        let Some(aumid) = aumid.filter(|s| !s.trim().is_empty()) else { continue };
        if display_lower == needle || display_lower == needle_stem {
            exact_aumid = Some(aumid);
            break;
        }
        if prefix_aumid.is_none()
            && (display_lower.starts_with(needle_stem) || aumid.to_ascii_lowercase().contains(needle_stem))
        {
            prefix_aumid = Some(aumid);
        }
    }

    let Some(aumid) = exact_aumid.or(prefix_aumid) else {
        return Ok(None);
    };
    let activator: IApplicationActivationManager =
        unsafe { CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER) }
            .context("create IApplicationActivationManager")?;
    let arg_str = args.iter().map(|a| quote_win_arg(a)).collect::<Vec<_>>().join(" ");
    let aumid_w = to_wide_null(&aumid);
    let args_w = to_wide_null(&arg_str);
    let pid = unsafe {
        activator.ActivateApplication(
            PCWSTR(aumid_w.as_ptr()),
            if arg_str.is_empty() { PCWSTR::null() } else { PCWSTR(args_w.as_ptr()) },
            AO_NONE,
        )
    }
    .with_context(|| format!("ActivateApplication({aumid})"))?;
    Ok(Some(pid))
}

fn send_key_chord(key: &str, modifiers: &[String]) -> Result<String> {
    let mut mod_vks = Vec::with_capacity(modifiers.len());
    for m in modifiers {
        mod_vks.push(parse_virtual_key(m)?);
    }
    let main_vk = parse_virtual_key(key)?;
    if mod_vks.is_empty() {
        send_inputs(&vk_press_release(main_vk))?;
        return Ok(format!("Pressed key {key}"));
    }

    let mod_downs: Vec<INPUT> = mod_vks.iter().map(|&vk| vk_input(vk, false)).collect();
    send_inputs(&mod_downs)?;
    thread::sleep(Duration::from_millis(CHORD_MOD_DELAY_MS));
    let main_res = send_inputs(&vk_press_release(main_vk));
    thread::sleep(Duration::from_millis(CHORD_MOD_DELAY_MS));
    let mod_ups: Vec<INPUT> = mod_vks.iter().rev().map(|&vk| vk_input(vk, true)).collect();
    let up_res = send_inputs(&mod_ups);
    main_res?;
    up_res?;
    Ok(format!("Pressed {}+{key}", modifiers.join("+")))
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

    fn list_displays(&self) -> Result<Vec<DisplayInfo>> {
        Ok(enumerate_windows_displays())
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
        let (mut final_rgba, final_w, final_h) = if dwm_ok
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

        // UWP / DirectComposition / GPU-accelerated windows often return an
        // all-black surface from `PrintWindow` (Cua `capture.rs`). Fall back
        // to screen-region `BitBlt` over the visible window bounds.
        if is_mostly_black_rgba(&final_rgba) && info.bounds.width == final_w && info.bounds.height == final_h
        {
            if let Ok(fallback) = capture_desktop_rect_rgba(&info.bounds, false) {
                if !is_mostly_black_rgba(&fallback) {
                    final_rgba = fallback;
                }
            }
        }

        let img = encode_rgba_png(&final_rgba, final_w, final_h, max_width)?;
        self.last_capture_dims.lock().unwrap().insert(window_id.to_string(), (img.width, img.height));
        Ok(img)
    }

    fn screenshot_screen(
        &self,
        display: Option<&str>,
        max_width: u32,
        _excluded_pids: &[u32],
        extra_excluded_apps: &[String],
    ) -> Result<ScreenCapture> {
        let disp = resolve_windows_display(display)?;
        // Freefall before-and-after blackout: collect excluded windows before
        // grabbing pixels AND right after so a password vault opening mid-grab
        // is still blacked out before encoding.
        let mut mask_rects = collect_masked_window_rects(extra_excluded_apps);
        if let Ok(Some(pw_rect)) = self.with_uia(|uia| Ok(uia.focused_password_rect())) {
            mask_rects.push(pw_rect);
        }

        let mut rgba = capture_desktop_rect_rgba(&disp.bounds, true)?;

        mask_rects.extend(collect_masked_window_rects(extra_excluded_apps));
        if let Ok(Some(pw_rect)) = self.with_uia(|uia| Ok(uia.focused_password_rect())) {
            mask_rects.push(pw_rect);
        }
        let masked_windows = mask_rgba_rects(
            &mut rgba,
            disp.bounds.width,
            disp.bounds.height,
            (disp.bounds.x, disp.bounds.y),
            &mask_rects,
        );

        let img = encode_rgba_png(&rgba, disp.bounds.width, disp.bounds.height, max_width)?;
        {
            let mut cache = self.last_screen_capture.lock().unwrap();
            cache.insert(disp.id.clone(), (img.width, img.height, disp.bounds));
            cache.insert("_latest".to_string(), (img.width, img.height, disp.bounds));
        }
        Ok(ScreenCapture { display: disp, image: img, masked_windows })
    }

    fn inspect_screen_target(&self, screen_point: Option<(i32, i32)>) -> PointTarget {
        if is_secure_desktop_active() {
            return PointTarget { secure_prompt: true, ..Default::default() };
        }
        let fg = unsafe { GetForegroundWindow() };
        let target_hwnd = match screen_point {
            Some((sx, sy)) => {
                let hit = unsafe { WindowFromPoint(POINT { x: sx, y: sy }) };
                if hit.0.is_null() {
                    fg
                } else {
                    let root = unsafe { GetAncestor(hit, GA_ROOT) };
                    if root.0.is_null() {
                        hit
                    } else {
                        root
                    }
                }
            }
            None => fg,
        };

        let window = if !target_hwnd.0.is_null() { inspect_hwnd(target_hwnd, fg, false, true) } else { None };
        let secure_prompt = window.as_ref().is_some_and(|w| is_os_security_prompt(&w.app, &w.exe, &w.title));
        let elevated = window.as_ref().is_some_and(|w| is_process_elevated(w.pid));
        let (control_role, control_name, is_password_field) =
            self.with_uia(|uia| Ok(uia.inspect_target(screen_point))).unwrap_or((None, None, false));

        PointTarget { window, elevated, secure_prompt, control_role, control_name, is_password_field }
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
                let mut summary = format!("Focused {}", info.title);
                if info.bounds.width > 0 && info.bounds.height > 0 {
                    let cx = info.bounds.x + (info.bounds.width as i32 / 2);
                    let cy = info.bounds.y + (info.bounds.height as i32 / 2);
                    let hit = unsafe { WindowFromPoint(POINT { x: cx, y: cy }) };
                    let top = if hit.0.is_null() {
                        hit
                    } else {
                        let root = unsafe { GetAncestor(hit, GA_ROOT) };
                        if root.0.is_null() {
                            hit
                        } else {
                            root
                        }
                    };
                    if !top.0.is_null() && top != hwnd {
                        if let Some(cov) = inspect_hwnd(top, fg, false, true) {
                            let cov_label = if !cov.title.trim().is_empty() { cov.title } else { cov.app };
                            if !cov_label.trim().is_empty() {
                                summary.push_str(&format!(
                                    " (note: center of this window is still covered on screen by \
                                     \"{cov_label}\"; move it to another display with Win+Shift+Left/Right \
                                     or use window-scoped actions)"
                                ));
                            }
                        }
                    }
                }
                return Ok(ActionOutcome { summary, used_accessibility: true, settled_ms: 0 });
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

        let hook_running = self.is_input_monitor_running();
        let is_mouse_action = matches!(
            action,
            Action::Click { .. } | Action::Move { .. } | Action::Drag { .. } | Action::Scroll { .. }
        );
        let is_keyboard_action = matches!(action, Action::Type { .. } | Action::Key { .. });
        if is_mouse_action {
            check_user_mouse_yield(hook_running, None)?;
        }
        if is_keyboard_action {
            check_user_keyboard_yield(hook_running, None)?;
        }
        let action_start_s = monitor_now_s();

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
                send_drag_smooth(sx0, sy0, sx1, sy1, *button, self, hook_running, action_start_s)?;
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
                send_type_paced(text, self, hook_running, action_start_s)?;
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
                send_key_chord(key, modifiers)?
            }
            Action::Focus
            | Action::ClickRef { .. }
            | Action::SetValue { .. }
            | Action::ToggleRef { .. }
            | Action::SelectRef { .. } => unreachable!(),
        };

        thread::sleep(Duration::from_millis(SETTLE_MS));
        if let Some(reason) = self.check_kill_switch(None) {
            bail!("Stopped by user kill switch ({reason:?}).");
        }
        if is_mouse_action {
            if hook_running {
                check_user_mouse_yield(true, Some(action_start_s))?;
            } else if let Some(exp) = expected_cursor {
                check_cursor_drift_fallback(exp)?;
            }
        }
        if is_keyboard_action {
            check_user_keyboard_yield(hook_running, Some(action_start_s))?;
        }

        Ok(ActionOutcome { summary, used_accessibility: false, settled_ms: SETTLE_MS })
    }

    fn act_screen(
        &self,
        display: Option<&str>,
        action: &Action,
        excluded_pids: &[u32],
        extra_excluded_apps: &[String],
    ) -> Result<ActionOutcome> {
        if let Some(reason) = self.check_kill_switch(None) {
            bail!("Stopped by user kill switch ({reason:?}).");
        }
        if is_secure_desktop_active() {
            bail!(
                "A Windows security or UAC prompt is active on the Secure Desktop. Ask the user to approve \
                 or dismiss it on screen, then continue."
            );
        }

        let hook_running = self.is_input_monitor_running();
        let is_mouse_action = matches!(
            action,
            Action::Click { .. } | Action::Move { .. } | Action::Drag { .. } | Action::Scroll { .. }
        );
        let is_keyboard_action = matches!(action, Action::Type { .. } | Action::Key { .. });
        if is_mouse_action {
            check_user_mouse_yield(hook_running, None)?;
        }
        if is_keyboard_action {
            check_user_keyboard_yield(hook_running, None)?;
        }
        let action_start_s = monitor_now_s();

        let all_pids = self.all_excluded_pids(excluded_pids);
        let (img_w, img_h, bounds) = {
            let cache = self.last_screen_capture.lock().unwrap();
            let key = display.map(str::trim).filter(|s| !s.is_empty()).map(str::to_ascii_lowercase);
            if let Some(ref k) = key {
                if let Some(&entry) = cache.get(k) {
                    entry
                } else {
                    let disp = resolve_windows_display(display)?;
                    (disp.bounds.width, disp.bounds.height, disp.bounds)
                }
            } else if let Some(&entry) = cache.get("_latest") {
                entry
            } else {
                let disp = resolve_windows_display(None)?;
                (disp.bounds.width, disp.bounds.height, disp.bounds)
            }
        };

        let mut expected_cursor = None;
        let summary = match action {
            Action::Click { x, y, button, count } => {
                let (sx, sy) = scale_coordinates(*x, *y, img_w, img_h, &bounds)?;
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
                let (sx, sy) = scale_coordinates(*x, *y, img_w, img_h, &bounds)?;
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
                let (sx0, sy0) = scale_coordinates(*from_x, *from_y, img_w, img_h, &bounds)?;
                let (sx1, sy1) = scale_coordinates(*to_x, *to_y, img_w, img_h, &bounds)?;
                check_point_not_occluded_by_excluded(sx0, sy0, &all_pids, extra_excluded_apps)?;
                check_point_not_occluded_by_excluded(sx1, sy1, &all_pids, extra_excluded_apps)?;
                send_drag_smooth(sx0, sy0, sx1, sy1, *button, self, hook_running, action_start_s)?;
                expected_cursor = Some((sx1, sy1));
                format!("Dragged {button:?} from ({sx0}, {sy0}) to ({sx1}, {sy1})")
            }
            Action::Scroll { x, y, dx, dy } => {
                let (sx, sy) = scale_coordinates(*x, *y, img_w, img_h, &bounds)?;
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
                let active_fg = unsafe { GetForegroundWindow() };
                if let Some(fg_info) = inspect_hwnd(active_fg, active_fg, false, true) {
                    if let Some(reason) = is_permanently_excluded(&fg_info, &all_pids, extra_excluded_apps) {
                        bail!("Refusing keyboard input because an excluded window has focus: {reason}");
                    }
                }
                send_type_paced(text, self, hook_running, action_start_s)?;
                format!("Typed {} characters", text.chars().count())
            }
            Action::Key { key, modifiers } => {
                let active_fg = unsafe { GetForegroundWindow() };
                if let Some(fg_info) = inspect_hwnd(active_fg, active_fg, false, true) {
                    if let Some(reason) = is_permanently_excluded(&fg_info, &all_pids, extra_excluded_apps) {
                        // Allow Alt+Tab / Win switching out of Octet, while still
                        // blocking ordinary typing or shortcuts inside Octet.
                        let is_window_switch = key.eq_ignore_ascii_case("tab")
                            && modifiers.iter().any(|m| m.eq_ignore_ascii_case("alt"))
                            || key.eq_ignore_ascii_case("win")
                            || key.eq_ignore_ascii_case("meta")
                            || key.eq_ignore_ascii_case("super")
                            || modifiers.iter().any(|m| {
                                matches!(
                                    m.trim().to_ascii_lowercase().as_str(),
                                    "win" | "windows" | "super" | "meta"
                                )
                            });
                        if !is_window_switch {
                            bail!("Refusing keyboard input because an excluded window has focus: {reason}");
                        }
                    }
                }
                send_key_chord(key, modifiers)?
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
        if let Some(reason) = self.check_kill_switch(None) {
            bail!("Stopped by user kill switch ({reason:?}).");
        }
        if is_mouse_action {
            if hook_running {
                check_user_mouse_yield(true, Some(action_start_s))?;
            } else if let Some(exp) = expected_cursor {
                check_cursor_drift_fallback(exp)?;
            }
        }
        if is_keyboard_action {
            check_user_keyboard_yield(hook_running, Some(action_start_s))?;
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
        let spawned = cmd.spawn();
        let (launched_pid, mut child_opt) = match spawned {
            Ok(child) => (child.id(), Some(child)),
            Err(spawn_err) => {
                // Fall back to Windows 11 Start Menu / Store packaged apps via
                // `shell:AppsFolder` + `IApplicationActivationManager` (Cua technique).
                match launch_via_apps_folder(&req.app, &req.args) {
                    Ok(Some(pid)) => (pid, None),
                    Ok(None) => return Err(spawn_err).with_context(|| format!("launch {}", req.app)),
                    Err(uwp_err) => {
                        return Err(spawn_err).with_context(|| {
                            format!("launch {} (AppsFolder fallback: {uwp_err:#})", req.app)
                        });
                    }
                }
            }
        };

        let wants_new_window = crate::args_request_new_window(&req.args);
        let mut after = Vec::new();
        let mut exited_ticks = 0u32;
        for _ in 0..30 {
            thread::sleep(Duration::from_millis(100));
            after = self.list_windows(false).unwrap_or_default();
            if let Some(win) =
                crate::find_new_launched_window(&before, &after, Some(launched_pid), expected_app, false)
            {
                self.focus_launched_window(win);
                return Ok(LaunchResult {
                    pid: Some(win.pid),
                    window_id: Some(win.id.clone()),
                    virtual_desktop: false,
                    note: format!("Launched {} on the active desktop ({}).", req.app, win.id),
                });
            }
            // App Execution Alias stubs (notepad.exe / wt.exe) and single-instance
            // browser delegators (firefox.exe --new-window) exit immediately after
            // handing off to the real process; keep polling long enough for the new
            // window to appear.
            if child_opt.as_mut().is_some_and(|c| c.try_wait().ok().flatten().is_some()) {
                exited_ticks += 1;
                if exited_ticks >= 25 {
                    break;
                }
            }
        }
        if !wants_new_window {
            if let Some(win) =
                crate::select_launched_window(&before, &after, Some(launched_pid), expected_app, false)
            {
                self.focus_launched_window(win);
                return Ok(LaunchResult {
                    pid: Some(win.pid),
                    window_id: Some(win.id.clone()),
                    virtual_desktop: false,
                    note: format!("Matched existing {} window ({}).", req.app, win.id),
                });
            }
        }
        Ok(LaunchResult {
            pid: Some(launched_pid),
            window_id: None,
            virtual_desktop: false,
            note: format!("Launched {} on the active desktop.", req.app),
        })
    }

    fn begin_input_monitor(&self) {
        let mut guard = self.input_monitor.lock().unwrap();
        if guard.as_ref().is_some_and(|m| m.is_running()) {
            let mut st = input_hook_state().lock().unwrap();
            st.arbiter.reset();
            st.active = true;
            return;
        }
        *guard = WindowsInputMonitor::start();
    }

    fn end_input_monitor(&self) {
        let mut guard = self.input_monitor.lock().unwrap();
        if let Some(mut mon) = guard.take() {
            mon.stop();
        }
    }

    fn check_kill_switch(&self, _expected_cursor: Option<(i32, i32)>) -> Option<KillReason> {
        if self.is_input_monitor_running() {
            // Rely strictly on the tagged LL hook so synthetic Escape keys sent
            // by the AI itself (e.g. closing Start Menu or a context menu) never
            // trip the global Escape kill switch, and ordinary mouse movement or
            // typing yields only its own modality without pausing Computer Use.
            return input_hook_state().lock().ok().and_then(|st| st.arbiter.triggered());
        }

        let esc_state = unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) } as u16;
        if (esc_state & 0x8000) != 0 {
            return Some(KillReason::EscapePressed);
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

    #[test]
    #[ignore = "live Windows desktop smoke test (run manually with --ignored)"]
    fn live_windows_whole_screen_capture_and_input_monitor_smoke() {
        let driver = WindowsDriver::new(vec![std::process::id()]);
        let displays = driver.list_displays().expect("list real displays");
        assert!(!displays.is_empty(), "expected at least one display");
        assert!(displays[0].bounds.width > 0 && displays[0].bounds.height > 0);

        let cap = driver.screenshot_screen(None, 1280, &[], &[]).expect("capture whole screen");
        assert!(cap.image.png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(cap.image.width <= 1280 && cap.image.height > 0);

        let _target = driver.inspect_screen_target(None);

        driver.begin_input_monitor();
        std::thread::sleep(Duration::from_millis(50));
        let _ = driver.check_kill_switch(None);
        driver.end_input_monitor();
    }

    #[test]
    #[ignore = "live Windows 11 Notepad typing, focus, and cursor verification"]
    fn live_windows_notepad_typing_and_cursor_verification() {
        let driver = WindowsDriver::new(vec![std::process::id()]);
        let launched = driver
            .launch(&LaunchRequest {
                app: "Notepad".to_string(),
                args: Vec::new(),
                cwd: None,
                isolated: false,
            })
            .expect("launch Notepad");
        let win_id = launched.window_id.expect("Notepad launch must return window_id");
        println!("Launched Notepad: pid={:?} window_id={win_id} note={}", launched.pid, launched.note);

        // Open a clean tab so any restored Notepad session doesn't interfere.
        driver.begin_input_monitor();
        let _ = driver.act(&win_id, &Action::Focus, &[], &[]);
        std::thread::sleep(Duration::from_millis(200));
        // Dismiss any restored-file modal if present with Escape/Enter then Ctrl+N.
        let _ = driver.act(&win_id, &Action::Key { key: "Escape".into(), modifiers: vec![] }, &[], &[]);
        std::thread::sleep(Duration::from_millis(150));
        driver
            .act(&win_id, &Action::Key { key: "n".into(), modifiers: vec!["ctrl".into()] }, &[], &[])
            .expect("Ctrl+N in Notepad");
        std::thread::sleep(Duration::from_millis(250));

        // Type the exact 3-line Unicode/punctuation test string that previously corrupted Win11 Notepad.
        let expected_l1 = "Hello from Octet Computer Use!";
        let expected_l2 = "Line 2: café — 100% @ #$%&*()";
        let expected_l3 = "Line 3: 42 + 58 = 100";
        let payload = format!("{expected_l1}\n{expected_l2}\n{expected_l3}");
        driver.act(&win_id, &Action::Type { text: payload }, &[], &[]).expect("paced typing in Notepad");
        std::thread::sleep(Duration::from_millis(250));

        // Move pointer into the middle of Notepad's dark text area so the I-beam cursor activates,
        // then capture a whole-screen screenshot for visual inspection.
        let wins = driver.list_windows(false).expect("list windows");
        let note_win = wins.iter().find(|w| w.id == win_id).expect("find Notepad window");
        let cap0 = driver.screenshot_screen(None, 1280, &[], &[]).expect("initial screen shot");
        let cx = ((note_win.bounds.x + note_win.bounds.width as i32 / 2) as f64 * cap0.image.width as f64
            / cap0.display.bounds.width as f64)
            .round() as i32;
        let cy = ((note_win.bounds.y + note_win.bounds.height as i32 / 2) as f64 * cap0.image.height as f64
            / cap0.display.bounds.height as f64)
            .round() as i32;
        let _ = driver.act_screen(None, &Action::Move { x: cx, y: cy }, &[], &[]);
        std::thread::sleep(Duration::from_millis(150));
        let cap_ibeam = driver.screenshot_screen(None, 1280, &[], &[]).expect("capture with I-beam");
        if let Ok(out_path) = std::env::var("OCTET_LIVE_IBEAM_OUT") {
            std::fs::write(&out_path, &cap_ibeam.image.png_bytes).expect("write ibeam verification png");
        }

        // Verify the typed text via UI Automation snapshot!
        let snap = driver.snapshot(&win_id, 200).expect("snapshot Notepad");
        println!("Notepad snapshot summary:\n{}", snap.text_summary);
        let doc_text = snap
            .nodes
            .iter()
            .find(|n| n.role == "document" || n.role == "edit")
            .and_then(|n| n.value.as_deref())
            .unwrap_or(&snap.text_summary);
        println!("Observed document text: {doc_text:?}");

        // Clean up: Select all + Backspace so closing tab doesn't even leave unsaved content, then Alt+F4.
        let _ =
            driver.act(&win_id, &Action::Key { key: "a".into(), modifiers: vec!["ctrl".into()] }, &[], &[]);
        let _ = driver.act(&win_id, &Action::Key { key: "Backspace".into(), modifiers: vec![] }, &[], &[]);
        std::thread::sleep(Duration::from_millis(120));
        let _ =
            driver.act(&win_id, &Action::Key { key: "w".into(), modifiers: vec!["ctrl".into()] }, &[], &[]);
        std::thread::sleep(Duration::from_millis(150));
        let _ =
            driver.act(&win_id, &Action::Key { key: "F4".into(), modifiers: vec!["alt".into()] }, &[], &[]);
        driver.end_input_monitor();

        assert!(doc_text.contains(expected_l1), "Line 1 mismatch in: {doc_text:?}");
        assert!(doc_text.contains(expected_l2), "Line 2 mismatch in: {doc_text:?}");
        assert!(doc_text.contains(expected_l3), "Line 3 mismatch in: {doc_text:?}");
    }

    #[test]
    #[ignore = "live Windows Firefox --new-window, UIA snapshot, and HTML5 drag-and-drop verification"]
    fn live_windows_firefox_html5_drag_and_launch_verification() {
        let html_url = std::env::var("OCTET_LIVE_FIREFOX_URL")
            .expect("set OCTET_LIVE_FIREFOX_URL to file:///.../cu_browser_test.html");
        let driver = WindowsDriver::new(vec![std::process::id()]);
        let before = driver.list_windows(false).expect("list before");
        let before_ids: std::collections::HashSet<String> = before.iter().map(|w| w.id.clone()).collect();

        let launched = driver
            .launch(&LaunchRequest {
                app: "firefox".to_string(),
                args: vec!["--new-window".to_string(), html_url],
                cwd: None,
                isolated: false,
            })
            .expect("launch firefox --new-window");
        let win_id = launched.window_id.expect("firefox --new-window must return a new window_id");
        println!("Launched Firefox: win_id={win_id} note={}", launched.note);
        assert!(
            !before_ids.contains(&win_id),
            "firefox --new-window returned pre-existing window {win_id} instead of a brand-new window!"
        );

        driver.begin_input_monitor();
        // Wait briefly for the local HTML page to render, and move to primary display if on display:1.
        std::thread::sleep(Duration::from_millis(800));
        let cur = driver.list_windows(false).expect("list windows");
        let ff_win = cur.iter().find(|w| w.id == win_id).expect("find new firefox window").clone();
        if ff_win.bounds.x < 0 {
            let _ = driver.act(&win_id, &Action::Focus, &[], &[]);
            std::thread::sleep(Duration::from_millis(150));
            let _ = driver.act(
                &win_id,
                &Action::Key { key: "Right".into(), modifiers: vec!["win".into(), "shift".into()] },
                &[],
                &[],
            );
            std::thread::sleep(Duration::from_millis(500));
        }
        let _ = driver.act(&win_id, &Action::Focus, &[], &[]);
        std::thread::sleep(Duration::from_millis(300));

        // 1. Check Firefox UIA snapshot has NO bare unnamed `menu` spam!
        let snap0 = driver.snapshot(&win_id, 200).expect("snapshot firefox");
        let empty_menus = snap0.nodes.iter().filter(|n| n.role == "menu" && n.name.trim().is_empty()).count();
        println!("Firefox snapshot nodes={}, empty unnamed menus={empty_menus}", snap0.nodes.len());

        // 2. Find DRAG ME and Drop target bounding rects directly from UIA (or fallback screen shot).
        let cap = driver.screenshot_screen(Some("display:0"), 1280, &[], &[]).expect("screen shot");
        let drag_node = snap0.nodes.iter().find(|n| n.name.contains("DRAG ME")).and_then(|n| n.bounds);
        let drop_node = snap0.nodes.iter().find(|n| n.name.contains("Drop target")).and_then(|n| n.bounds);
        println!("UIA drag_node={drag_node:?} drop_node={drop_node:?}");
        let (fx, fy, tx, ty) = match (drag_node, drop_node) {
            (Some(d), Some(t)) => {
                let to_img = |sx: i32, sy: i32| -> (i32, i32) {
                    let ix = ((sx - cap.display.bounds.x) as f64 * cap.image.width as f64
                        / cap.display.bounds.width as f64)
                        .round() as i32;
                    let iy = ((sy - cap.display.bounds.y) as f64 * cap.image.height as f64
                        / cap.display.bounds.height as f64)
                        .round() as i32;
                    (ix, iy)
                };
                let (x0, y0) = to_img(d.x + d.width as i32 / 2, d.y + d.height as i32 / 2);
                let (x1, y1) = to_img(t.x + t.width as i32 / 2, t.y + t.height as i32 / 2);
                (x0, y0, x1, y1)
            }
            _ => (479, 245, 658, 245),
        };
        println!("Dragging in Firefox from ({fx}, {fy}) to ({tx}, {ty})");
        driver
            .act_screen(
                Some("display:0"),
                &Action::Drag { from_x: fx, from_y: fy, to_x: tx, to_y: ty, button: MouseButton::Left },
                &[],
                &[],
            )
            .expect("drag in Firefox");
        std::thread::sleep(Duration::from_millis(300));

        if let Ok(out_path) = std::env::var("OCTET_LIVE_DND_OUT") {
            let cap_after =
                driver.screenshot_screen(Some("display:0"), 1280, &[], &[]).expect("post-drag shot");
            std::fs::write(&out_path, &cap_after.image.png_bytes).expect("write dnd shot");
        }
        let snap1 = driver.snapshot(&win_id, 200).expect("post-drag snapshot");
        let dropped_ok = snap1.text_summary.contains("DROPPED OK!")
            || snap1.text_summary.contains("\"dropped\":true")
            || snap1.nodes.iter().any(|n| n.name.contains("DROPPED OK!"));

        // Close only our test tab (so any restored session tabs stay intact).
        let _ =
            driver.act(&win_id, &Action::Key { key: "w".into(), modifiers: vec!["ctrl".into()] }, &[], &[]);
        driver.end_input_monitor();

        assert_eq!(empty_menus, 0, "Firefox snapshot must not contain bare unnamed menu containers");
        assert!(dropped_ok, "HTML5 drag-and-drop did not succeed!\n{}", snap1.text_summary);
    }
}
