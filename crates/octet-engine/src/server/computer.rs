//! Engine-side desktop Computer Use subsystem: single-session control lock,
//! live window frame streaming with per-follower backpressure acks,
//! Take Over / Hand Back / Pause / Emergency Stop controls, user input
//! forwarding, kill-switch monitoring, and sandbox lifecycle management.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use base64::Engine as _;
use chrono::Utc;
use octet_computer::policy::{is_permanently_excluded, normalize_app_name, sentinel_warning};
use octet_computer::{
    Action, Driver, KillReason, MouseButton, PlatformCapabilities, SandboxBackend, SandboxLaunch,
    SandboxState, WindowInfo,
};
use octet_core::event::ApprovalDecision;
use octet_core::proto::{
    ComputerControlAction, ComputerHolder, ComputerInput, ComputerRect, ComputerSandboxAction, ComputerState,
    ComputerStatus, ComputerWindow, EngineFrame, Notification, Response, RunnerCommand,
};

use super::computer_rules::{AllowedApps, Kind, DISABLED};
use super::computer_tools::ComputerQuestion;
use super::{push, Engine, Msg, Phase, Reply};

/// Minimum interval between live preview frame captures for one thread.
const FRAME_INTERVAL: Duration = Duration::from_millis(400);
/// Clamped live preview frame dimensions.
const FRAME_MIN_PX: u32 = 128;
const FRAME_MAX_PX: u32 = 2560;

pub(super) const REMOTE_OFF: &str =
    "Remote Computer Use control is switched off on this computer. Turn it on in Settings → Computer Use.";
const TAKE_OVER_FIRST: &str = "Take over Computer Use first.";

/// Single-session control lock shared across all threads on this computer.
#[derive(Clone, Debug)]
pub(super) struct ControlLock {
    pub(super) thread: String,
    pub(super) holder: ComputerHolder,
    pub(super) window: Option<ComputerWindow>,
    pub(super) paused_reason: Option<String>,
    pub(super) last_action: Option<String>,
    pub(super) expected_cursor: Option<(i32, i32)>,
}

/// Active live preview followers for one thread.
#[derive(Default)]
struct ComputerFollow {
    /// Explicit window id to capture, or `None` to follow the thread's active window.
    window: Option<String>,
    followers: HashMap<u64, ComputerFollower>,
    /// Whether an off-loop screenshot capture is currently in flight.
    capturing: bool,
    /// When the last capture started.
    last_capture: Option<Instant>,
    /// Newest serialized frame notification `(seq, json_line)`.
    last: Option<(u64, String)>,
}

struct ComputerFollower {
    width: u32,
    height: u32,
    /// Sequence number of the in-flight frame awaiting `ComputerFrameAck`.
    sent: Option<u64>,
    /// At most one newer frame held while `sent` is awaiting acknowledgement.
    held: Option<(u64, String)>,
}

/// Engine state for the Computer Use subsystem.
pub(super) struct Computer {
    pub(super) driver: Arc<dyn Driver>,
    pub(super) own_pids: Vec<u32>,
    pub(super) lock: Option<ControlLock>,
    pub(super) sandbox_active: bool,
    followers: HashMap<String, ComputerFollow>,
    pub(super) questions: HashMap<String, ComputerQuestion>,
    pub(super) forwarded: HashSet<String>,
    pub(super) allowed: HashMap<String, AllowedApps>,
    pub(super) shots: u64,
    next_frame_seq: u64,
    /// Most recent image dimensions produced by `driver.screenshot` per window id.
    pub(super) last_capture_dims: HashMap<String, (u32, u32)>,
    /// Most recent whole-screen capture `(img_w, img_h, display_bounds)` per display id (and `"_latest"`).
    pub(super) last_screen_bounds: HashMap<String, (u32, u32, octet_computer::Rect)>,
    /// Most recent image dimensions handed to the AI per `(thread, window_id)`.
    pub(super) ai_shot_dims: HashMap<(String, String), (u32, u32)>,
    /// Cancellation flags for off-loop `computer_wait` polls per thread.
    pub(super) wait_cancels: HashMap<String, Vec<Arc<AtomicBool>>>,
}

impl Computer {
    pub(super) fn new() -> Self {
        let own_pids = vec![std::process::id()];
        let driver = octet_computer::default_driver(own_pids.clone());
        Self {
            driver,
            own_pids,
            lock: None,
            sandbox_active: false,
            followers: HashMap::new(),
            questions: HashMap::new(),
            forwarded: HashSet::new(),
            allowed: HashMap::new(),
            shots: 0,
            next_frame_seq: 0,
            last_capture_dims: HashMap::new(),
            last_screen_bounds: HashMap::new(),
            ai_shot_dims: HashMap::new(),
            wait_cancels: HashMap::new(),
        }
    }

    #[cfg(test)]
    pub(super) fn set_driver(&mut self, driver: Arc<dyn Driver>) {
        self.driver = driver;
    }

    pub(super) fn is_active(&self) -> bool {
        self.lock.as_ref().is_some_and(|l| matches!(l.holder, ComputerHolder::Ai | ComputerHolder::User))
            || self.sandbox_active
    }
}

pub(super) fn to_proto_window(
    w: &WindowInfo,
    approved: bool,
    sentinel: Option<&'static str>,
) -> ComputerWindow {
    ComputerWindow {
        id: w.id.clone(),
        app: w.app.clone(),
        exe: w.exe.clone(),
        title: w.title.clone(),
        pid: w.pid,
        bounds: ComputerRect { x: w.bounds.x, y: w.bounds.y, width: w.bounds.width, height: w.bounds.height },
        focused: w.focused,
        minimized: w.minimized,
        virtual_desktop: w.virtual_desktop,
        approved,
        sentinel: sentinel.map(str::to_string),
    }
}

pub(super) fn sandbox_backend_name(backend: SandboxBackend) -> &'static str {
    match backend {
        SandboxBackend::VirtualDesktop => "virtual_desktop",
        SandboxBackend::WindowsSandbox => "windows_sandbox",
        SandboxBackend::DockerDesktop => "docker_desktop",
    }
}

fn parse_sandbox_backend(raw: &str) -> Result<SandboxBackend> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "virtual_desktop" | "virtual-desktop" | "virtual" => Ok(SandboxBackend::VirtualDesktop),
        "windows_sandbox" | "windows-sandbox" | "wsb" => Ok(SandboxBackend::WindowsSandbox),
        "docker_desktop" | "docker-desktop" | "docker" => Ok(SandboxBackend::DockerDesktop),
        other => bail!(
            "Unknown sandbox backend \"{other}\". Choose virtual_desktop, windows_sandbox, or docker_desktop."
        ),
    }
}

pub(super) fn kill_reason_text(reason: KillReason) -> String {
    match reason {
        KillReason::EscapePressed => "Paused because Escape was pressed.".to_string(),
        KillReason::UserMovedMouse { delta_px } => {
            format!("Paused because the mouse moved ({delta_px} px).")
        }
        KillReason::UserInput => "Paused because you used the mouse or keyboard.".to_string(),
    }
}

fn map_computer_input(input: ComputerInput) -> Action {
    match input {
        ComputerInput::Click { x, y, button, count } => {
            let button = match button.trim().to_ascii_lowercase().as_str() {
                "right" => MouseButton::Right,
                "middle" => MouseButton::Middle,
                _ => MouseButton::Left,
            };
            let count = if count == 0 { 1 } else { count.clamp(1, 3) };
            Action::Click { x, y, button, count }
        }
        ComputerInput::Move { x, y } => Action::Move { x, y },
        ComputerInput::Scroll { x, y, dx, dy } => Action::Scroll { x, y, dx, dy },
        ComputerInput::Type { text } => Action::Type { text },
        ComputerInput::Key { key, modifiers } => Action::Key { key, modifiers },
    }
}

impl Engine {
    /// All process IDs belonging to Octet that must always be excluded from Computer Use.
    pub(super) fn computer_own_pids(&self) -> Vec<u32> {
        let mut pids = self.computer.own_pids.clone();
        for slot in self.runners.values() {
            if let Some(pid) = slot.pid {
                if !pids.contains(&pid) {
                    pids.push(pid);
                }
            }
        }
        pids
    }

    fn is_remote_computer_conn(&self, conn: u64) -> bool {
        self.uis.get(&conn).is_some_and(|u| u.background)
    }

    fn check_remote_computer_allowed(&self, conn: u64) -> Result<()> {
        if self.is_remote_computer_conn(conn) && !self.settings.computer_use_remote {
            bail!("{REMOTE_OFF}");
        }
        Ok(())
    }

    /// Per-thread approved apps, loaded lazily from `threads/<id>/computer-allowed.json`.
    pub(super) fn computer_allowed(&mut self, thread: &str) -> &AllowedApps {
        let file = self.paths.computer_allowed_file(thread);
        self.computer.allowed.entry(thread.to_string()).or_insert_with(|| AllowedApps::load(&file))
    }

    /// Record a per-thread app approval and persist it locally.
    pub(super) fn computer_allow(
        &mut self,
        thread: &str,
        kind: Kind,
        app: &str,
        everywhere: bool,
        is_sentinel: bool,
    ) -> bool {
        let file = self.paths.computer_allowed_file(thread);
        self.computer_allowed(thread);
        let Some(allowed) = self.computer.allowed.get_mut(thread) else { return false };
        if !allowed.allow(kind, app, everywhere, is_sentinel) {
            return false;
        }
        if let Err(err) = allowed.save(&file) {
            eprintln!("[{}] could not keep Computer Use approvals for thread {thread}: {err}", Utc::now());
        }
        true
    }

    /// Cancel any active off-loop `computer_wait` polls for `thread`.
    pub(super) fn computer_cancel_waits(&mut self, thread: &str) {
        if let Some(flags) = self.computer.wait_cancels.remove(thread) {
            for flag in flags {
                flag.store(true, Ordering::SeqCst);
            }
        }
    }

    fn computer_cancel_all_waits(&mut self) {
        for (_, flags) in self.computer.wait_cancels.drain() {
            for flag in flags {
                flag.store(true, Ordering::SeqCst);
            }
        }
    }

    /// Human-readable label for a thread currently holding the single-session lock.
    pub(super) fn computer_lock_owner_label(&self, owner: &str) -> String {
        match self.threads.get(owner) {
            Some(snapshot) if !snapshot.meta.title.trim().is_empty() => {
                format!("\"{}\" ({owner})", snapshot.meta.title.trim())
            }
            _ => owner.to_string(),
        }
    }

    fn build_computer_status(&self, caps: PlatformCapabilities, sandbox: SandboxState) -> ComputerStatus {
        ComputerStatus {
            enabled: self.settings.computer_use,
            remote_allowed: self.settings.computer_use_remote,
            mode: self.settings.computer_use_mode,
            os: caps.os,
            accessibility_ready: caps.accessibility_ready,
            screen_capture_ready: caps.screen_capture_ready,
            input_ready: caps.input_ready,
            virtual_desktop_ready: caps.virtual_desktop_ready,
            sandbox_backends: caps.sandbox_backends,
            missing_tools: caps.missing_tools,
            permissions_hint: caps.permissions_hint,
            active_thread: self.computer.lock.as_ref().map(|l| l.thread.clone()),
            active_app: self.computer.lock.as_ref().and_then(|l| l.window.as_ref().map(|w| w.app.clone())),
            sandbox_active: sandbox.active,
            sandbox_backend: sandbox.backend.map(|b| sandbox_backend_name(b).to_string()),
            sandbox_display: sandbox.display,
            sandbox_note: sandbox.note,
        }
    }

    /// Build the live `ComputerState` snapshot for `thread`.
    pub(super) fn computer_state_for(&mut self, thread: &str) -> ComputerState {
        let approved_apps = self.computer_allowed(thread).approved_list();
        let sandbox = self.computer.driver.sandbox_state();
        let lock = self.computer.lock.clone();
        let (lock_owner, lock_owner_title, holder, active_window, last_action, paused_reason) = match lock {
            Some(lock) => {
                let title = self.threads.get(&lock.thread).map(|t| t.meta.title.clone());
                if lock.thread == thread {
                    (Some(lock.thread), title, lock.holder, lock.window, lock.last_action, lock.paused_reason)
                } else {
                    (Some(lock.thread), title, ComputerHolder::Idle, None, None, None)
                }
            }
            None => (None, None, ComputerHolder::Idle, None, None, None),
        };
        let note = if sandbox.note.is_empty() { None } else { Some(sandbox.note) };
        ComputerState {
            enabled: self.settings.computer_use,
            mode: self.settings.computer_use_mode,
            holder,
            active_window,
            approved_apps,
            lock_owner,
            lock_owner_title,
            last_action,
            paused_reason,
            sandbox_active: sandbox.active,
            sandbox_backend: sandbox.backend.map(|b| sandbox_backend_name(b).to_string()),
            sandbox_display: sandbox.display,
            note,
        }
    }

    pub(super) fn computer_broadcast_state(&mut self, thread: &str) {
        let state = self.computer_state_for(thread);
        self.broadcast(&Notification::ComputerState { thread: thread.to_string(), state });
    }

    pub(super) fn computer_broadcast_alert(
        &self,
        active: bool,
        thread: Option<String>,
        app: Option<String>,
        message: Option<String>,
    ) {
        self.broadcast(&Notification::ComputerAlert { active, thread, app, message });
    }

    /// Start or stop the OS tagged input monitor so hooks only run while AI
    /// actively holds Computer Use control.
    pub(super) fn computer_sync_input_monitor(&self) {
        let ai_active = self.computer.lock.as_ref().is_some_and(|l| l.holder == ComputerHolder::Ai);
        if ai_active {
            self.computer.driver.begin_input_monitor();
        } else {
            self.computer.driver.end_input_monitor();
        }
    }

    /// Immediately pause an active AI lock due to a kill-switch trigger.
    pub(super) fn computer_pause_lock(&mut self, reason: String) {
        let Some(lock) = &mut self.computer.lock else { return };
        if lock.holder != ComputerHolder::Ai {
            return;
        }
        let thread = lock.thread.clone();
        let app = lock.window.as_ref().map(|w| w.app.clone());
        lock.holder = ComputerHolder::Paused;
        lock.paused_reason = Some(reason.clone());
        lock.expected_cursor = None;
        self.computer_sync_input_monitor();
        self.computer_cancel_waits(&thread);
        self.computer_broadcast_state(&thread);
        self.computer_broadcast_alert(false, Some(thread), app, Some(reason));
    }

    // ───────────────────────── tick & streaming ─────────────────────────

    /// Called on every `Engine::tick()`: checks the Escape kill switch while AI
    /// holds control, and captures throttled live preview frames off the loop.
    pub(super) fn check_computer(&mut self, now: Instant) {
        // 1. Escape kill switch check whenever AI holds the control lock.
        //    Plain mouse movement or typing yields only its own modality inside
        //    active actions instead of pausing Computer Use globally.
        let ai_active = self.computer.lock.as_ref().is_some_and(|lock| lock.holder == ComputerHolder::Ai);
        if ai_active {
            if let Some(reason) = self.computer.driver.check_kill_switch(None) {
                self.computer_pause_lock(kill_reason_text(reason));
            }
        }

        // 2. Capture live preview frames for threads with active followers.
        let threads: Vec<String> = self.computer.followers.keys().cloned().collect();
        for thread in threads {
            self.maybe_capture_frame(&thread, now, false);
        }
    }

    fn maybe_capture_frame(&mut self, thread: &str, now: Instant, force: bool) {
        if !self.settings.computer_use {
            return;
        }
        let target_window = {
            let Some(follow) = self.computer.followers.get(thread) else { return };
            if follow.followers.is_empty() || follow.capturing {
                return;
            }
            if !force
                && follow.last_capture.is_some_and(|at| now.saturating_duration_since(at) < FRAME_INTERVAL)
            {
                return;
            }
            follow.window.clone().or_else(|| {
                self.computer
                    .lock
                    .as_ref()
                    .filter(|l| l.thread == thread)
                    .and_then(|l| l.window.as_ref())
                    .map(|w| w.id.clone())
            })
        };

        let max_width = self
            .computer
            .followers
            .get(thread)
            .map(|f| f.followers.values().map(|u| u.width).max().unwrap_or(1280))
            .unwrap_or(1280)
            .clamp(FRAME_MIN_PX, FRAME_MAX_PX);

        if let Some(follow) = self.computer.followers.get_mut(thread) {
            follow.capturing = true;
            follow.last_capture = Some(now);
        }

        let driver = self.computer.driver.clone();
        let own_pids = self.computer_own_pids();
        let extra_excluded = self.settings.computer_excluded_apps.clone();
        let thread_owned = thread.to_string();

        self.off_loop(
            move || match target_window {
                Some(win_id_for_work) if win_id_for_work != "screen" => {
                    if let Ok(wins) = driver.list_windows(true) {
                        if let Some(w) = wins.iter().find(|w| w.id == win_id_for_work) {
                            if let Some(reason) = is_permanently_excluded(w, &own_pids, &extra_excluded) {
                                bail!("{reason}");
                            }
                        }
                    }
                    let img = driver.screenshot(&win_id_for_work, max_width)?;
                    let data = base64::engine::general_purpose::STANDARD.encode(&img.png_bytes);
                    Ok((win_id_for_work, img.width, img.height, img.mime, data))
                }
                _ => {
                    let cap = driver.screenshot_screen(None, max_width, &own_pids, &extra_excluded)?;
                    let data = base64::engine::general_purpose::STANDARD.encode(&cap.image.png_bytes);
                    Ok(("screen".to_string(), cap.image.width, cap.image.height, cap.image.mime, data))
                }
            },
            move |engine, produced| {
                if let Some(follow) = engine.computer.followers.get_mut(&thread_owned) {
                    follow.capturing = false;
                }
                if let Ok((win_id, width, height, mime, data)) = produced {
                    engine.computer.last_capture_dims.insert(win_id.clone(), (width, height));
                    engine.deliver_computer_frame(&thread_owned, win_id, width, height, mime, data);
                }
            },
        );
    }

    pub(super) fn deliver_computer_frame(
        &mut self,
        thread: &str,
        window: String,
        width: u32,
        height: u32,
        mime: String,
        data: String,
    ) {
        if !self.computer.followers.contains_key(thread) {
            return;
        }
        self.computer.next_frame_seq += 1;
        let seq = self.computer.next_frame_seq;
        let notification = Notification::ComputerFrame {
            thread: thread.to_string(),
            seq,
            width,
            height,
            window,
            mime,
            data,
        };
        let Ok(line) = serde_json::to_string(&EngineFrame::Notify(notification)) else { return };
        let Some(follow) = self.computer.followers.get_mut(thread) else { return };
        follow.last = Some((seq, line.clone()));
        for (conn, follower) in follow.followers.iter_mut() {
            if follower.sent.is_none() {
                if let Some(ui) = self.uis.get(conn) {
                    let _ = ui.tx.send(line.clone());
                    follower.sent = Some(seq);
                }
            } else {
                // Backpressure: keep only the newest frame until the previous is acknowledged.
                follower.held = Some((seq, line.clone()));
            }
        }
    }

    // ───────────────────────── request handlers ─────────────────────────

    pub(super) fn computer_status(&mut self, reply: Reply) -> Result<Option<Response>> {
        let driver = self.computer.driver.clone();
        self.later(
            reply,
            move || {
                let caps = driver.capabilities();
                let sandbox = driver.sandbox_state();
                Ok((caps, sandbox))
            },
            |engine, produced| {
                let (caps, sandbox) = produced?;
                engine.computer.sandbox_active = sandbox.active;
                Ok(Response::ComputerStatus(engine.build_computer_status(caps, sandbox)))
            },
        );
        Ok(None)
    }

    pub(super) fn computer_windows(
        &mut self,
        reply: Reply,
        thread: Option<String>,
        include_virtual: bool,
    ) -> Result<Option<Response>> {
        if let Some(ref tid) = thread {
            self.thread(tid)?;
        }
        let driver = self.computer.driver.clone();
        let own_pids = self.computer_own_pids();
        let extra_excluded = self.settings.computer_excluded_apps.clone();
        self.later(
            reply,
            move || {
                let raw = driver.list_windows(include_virtual)?;
                let filtered: Vec<WindowInfo> = raw
                    .into_iter()
                    .filter(|w| is_permanently_excluded(w, &own_pids, &extra_excluded).is_none())
                    .collect();
                Ok(filtered)
            },
            move |engine, produced| {
                let raw = produced?;
                let mode = thread
                    .as_deref()
                    .and_then(|tid| engine.threads.get(tid))
                    .map(|t| t.meta.permission)
                    .unwrap_or_default();
                let allowed = thread.as_deref().map(|tid| engine.computer_allowed(tid).clone());
                let windows = raw
                    .iter()
                    .map(|w| {
                        let sentinel = sentinel_warning(&w.app, &w.exe);
                        let approved = allowed.as_ref().is_some_and(|a| {
                            let norm = normalize_app_name(&w.app, &w.exe);
                            a.is_approved(&norm, sentinel.is_some(), mode)
                        });
                        to_proto_window(w, approved, sentinel)
                    })
                    .collect();
                Ok(Response::ComputerWindows { windows })
            },
        );
        Ok(None)
    }

    pub(super) fn computer_state(&mut self, thread: &str) -> Result<Response> {
        self.thread(thread)?;
        Ok(Response::ComputerState(self.computer_state_for(thread)))
    }

    pub(super) fn computer_follow(
        &mut self,
        conn: u64,
        thread: String,
        window: Option<String>,
        width: u32,
        height: u32,
    ) -> Result<Response> {
        self.thread(&thread)?;
        let width = width.clamp(FRAME_MIN_PX, FRAME_MAX_PX);
        let height = height.clamp(FRAME_MIN_PX, FRAME_MAX_PX);
        let window = window.map(|w| w.trim().to_string()).filter(|w| !w.is_empty());

        let first = {
            let follow = self.computer.followers.entry(thread.clone()).or_default();
            if window.is_some() {
                follow.window = window;
            }
            let follower = follow.followers.entry(conn).or_insert(ComputerFollower {
                width,
                height,
                sent: None,
                held: None,
            });
            follower.width = width;
            follower.height = height;
            match (&follower.sent, &follow.last) {
                (None, Some((seq, line))) => {
                    follower.sent = Some(*seq);
                    Some(line.clone())
                }
                _ => None,
            }
        };

        if let Some(line) = first {
            let _ = self.inbox.send(Msg::Then(Box::new(move |engine: &mut Engine| {
                if let Some(ui) = engine.uis.get(&conn) {
                    let _ = ui.tx.send(line);
                }
            })));
        }

        self.maybe_capture_frame(&thread, Instant::now(), true);
        Ok(Response::ComputerState(self.computer_state_for(&thread)))
    }

    pub(super) fn computer_unfollow(&mut self, conn: u64, thread: &str) -> Result<Response> {
        if let Some(follow) = self.computer.followers.get_mut(thread) {
            follow.followers.remove(&conn);
            if follow.followers.is_empty() {
                self.computer.followers.remove(thread);
            }
        }
        Ok(Response::Ok)
    }

    pub(super) fn computer_frame_ack(&mut self, conn: u64, thread: &str, seq: u64) -> Result<Response> {
        let Some(follow) = self.computer.followers.get_mut(thread) else {
            return Ok(Response::Ok);
        };
        let Some(follower) = follow.followers.get_mut(&conn) else {
            return Ok(Response::Ok);
        };
        if follower.sent != Some(seq) {
            return Ok(Response::Ok);
        }
        follower.sent = None;
        if let Some((held_seq, line)) = follower.held.take() {
            if let Some(ui) = self.uis.get(&conn) {
                let _ = ui.tx.send(line);
                follower.sent = Some(held_seq);
            }
        }
        Ok(Response::Ok)
    }

    pub(super) fn computer_control(
        &mut self,
        conn: u64,
        thread: String,
        control: ComputerControlAction,
    ) -> Result<Response> {
        self.thread(&thread)?;
        match &control {
            // Pause and EmergencyStop are safety kill switches: always permitted,
            // even from a remote connection when `computer_use_remote` is false.
            ComputerControlAction::Pause | ComputerControlAction::EmergencyStop => {}
            _ => self.check_remote_computer_allowed(conn)?,
        }

        match control {
            ComputerControlAction::TakeOver => {
                if !self.settings.computer_use {
                    bail!("{DISABLED}");
                }
                if let Some(lock) = &self.computer.lock {
                    if lock.thread != thread {
                        bail!(
                            "Another thread ({}) currently holds Computer Use control.",
                            self.computer_lock_owner_label(&lock.thread)
                        );
                    }
                }
                self.computer_cancel_waits(&thread);
                match &mut self.computer.lock {
                    Some(lock) => {
                        lock.holder = ComputerHolder::User;
                        lock.paused_reason = None;
                        lock.expected_cursor = None;
                    }
                    None => {
                        self.computer.lock = Some(ControlLock {
                            thread: thread.clone(),
                            holder: ComputerHolder::User,
                            window: None,
                            paused_reason: None,
                            last_action: None,
                            expected_cursor: None,
                        });
                    }
                }
                self.computer_sync_input_monitor();
                self.computer_broadcast_state(&thread);
                self.computer_broadcast_alert(false, None, None, None);
            }
            ComputerControlAction::HandBack => {
                if let Some(lock) = &self.computer.lock {
                    if lock.thread != thread {
                        bail!(
                            "Another thread ({}) currently holds Computer Use control.",
                            self.computer_lock_owner_label(&lock.thread)
                        );
                    }
                }
                let busy = self.threads.get(&thread).is_some_and(|t| t.meta.status.is_busy());
                let mut alert: Option<Notification> = None;
                if let Some(lock) = &mut self.computer.lock {
                    if busy {
                        lock.holder = ComputerHolder::Ai;
                        lock.paused_reason = None;
                        lock.expected_cursor = None;
                        let app_name = lock.window.as_ref().map(|w| w.app.clone());
                        alert = Some(Notification::ComputerAlert {
                            active: true,
                            thread: Some(thread.clone()),
                            app: app_name.clone(),
                            message: lock.last_action.clone().or_else(|| {
                                Some(match app_name {
                                    Some(a) => format!("AI is controlling {a}"),
                                    None => "AI is using your screen".to_string(),
                                })
                            }),
                        });
                    } else {
                        self.computer.lock = None;
                        alert = Some(Notification::ComputerAlert {
                            active: false,
                            thread: None,
                            app: None,
                            message: None,
                        });
                    }
                }
                self.computer_sync_input_monitor();
                self.computer_broadcast_state(&thread);
                if let Some(note) = alert {
                    self.broadcast(&note);
                }
            }
            ComputerControlAction::Pause => {
                if let Some(lock) = &self.computer.lock {
                    if lock.thread != thread {
                        bail!(
                            "Another thread ({}) currently holds Computer Use control.",
                            self.computer_lock_owner_label(&lock.thread)
                        );
                    }
                }
                self.computer_cancel_waits(&thread);
                let reason = "Paused by user.".to_string();
                let app = match &mut self.computer.lock {
                    Some(lock) => {
                        lock.holder = ComputerHolder::Paused;
                        lock.paused_reason = Some(reason.clone());
                        lock.expected_cursor = None;
                        lock.window.as_ref().map(|w| w.app.clone())
                    }
                    None => {
                        self.computer.lock = Some(ControlLock {
                            thread: thread.clone(),
                            holder: ComputerHolder::Paused,
                            window: None,
                            paused_reason: Some(reason.clone()),
                            last_action: None,
                            expected_cursor: None,
                        });
                        None
                    }
                };
                self.computer_sync_input_monitor();
                self.computer_broadcast_state(&thread);
                self.computer_broadcast_alert(false, Some(thread.clone()), app, Some(reason));
            }
            ComputerControlAction::EmergencyStop => {
                let prev_owner = self.computer.lock.take().map(|l| l.thread);
                self.computer_sync_input_monitor();
                self.computer_cancel_waits(&thread);
                self.computer_deny_thread_questions(&thread);
                if let Some(ref owner) = prev_owner {
                    if owner != &thread {
                        self.computer_cancel_waits(owner);
                        self.computer_deny_thread_questions(owner);
                    }
                    // Interrupt an actively running turn if it held the lock.
                    if self.threads.get(owner).is_some_and(|t| t.meta.status.is_busy()) {
                        if let Some(slot) = self.runners.get(owner) {
                            if let Phase::Connected { tx, .. } = &slot.phase {
                                push(tx, &RunnerCommand::Interrupt);
                            }
                        }
                    }
                    if owner != &thread {
                        self.computer_broadcast_state(owner);
                    }
                }
                self.computer_broadcast_state(&thread);
                self.computer_broadcast_alert(false, None, None, None);
            }
            ComputerControlAction::RevokeApp { app } => {
                let file = self.paths.computer_allowed_file(&thread);
                self.computer_allowed(&thread);
                if let Some(allowed) = self.computer.allowed.get_mut(&thread) {
                    if allowed.revoke_app(&app) {
                        if let Err(err) = allowed.save(&file) {
                            eprintln!(
                                "[{}] could not update Computer Use approvals for thread {thread}: {err}",
                                Utc::now()
                            );
                        }
                    }
                }
                let norm = normalize_app_name(&app, "");
                let drop_lock = self.computer.lock.as_ref().is_some_and(|lock| {
                    lock.thread == thread
                        && lock.holder == ComputerHolder::Ai
                        && lock.window.as_ref().is_some_and(|w| normalize_app_name(&w.app, &w.exe) == norm)
                });
                if drop_lock {
                    self.computer.lock = None;
                    self.computer_cancel_waits(&thread);
                    self.computer_broadcast_alert(false, None, None, None);
                }
                self.computer_broadcast_state(&thread);
            }
            ComputerControlAction::RevokeAll => {
                let file = self.paths.computer_allowed_file(&thread);
                self.computer_allowed(&thread);
                if let Some(allowed) = self.computer.allowed.get_mut(&thread) {
                    if allowed.revoke_all() {
                        if let Err(err) = allowed.save(&file) {
                            eprintln!(
                                "[{}] could not clear Computer Use approvals for thread {thread}: {err}",
                                Utc::now()
                            );
                        }
                    }
                }
                let drop_lock = self
                    .computer
                    .lock
                    .as_ref()
                    .is_some_and(|lock| lock.thread == thread && lock.holder == ComputerHolder::Ai);
                if drop_lock {
                    self.computer.lock = None;
                    self.computer_cancel_waits(&thread);
                    self.computer_broadcast_alert(false, None, None, None);
                }
                self.computer_broadcast_state(&thread);
            }
        }

        Ok(Response::ComputerState(self.computer_state_for(&thread)))
    }

    pub(super) fn computer_input(
        &mut self,
        conn: u64,
        reply: Reply,
        thread: String,
        window: String,
        input: ComputerInput,
    ) -> Result<Option<Response>> {
        self.thread(&thread)?;
        if !self.settings.computer_use {
            bail!("{DISABLED}");
        }
        self.check_remote_computer_allowed(conn)?;
        let user_owns = self
            .computer
            .lock
            .as_ref()
            .is_some_and(|lock| lock.thread == thread && lock.holder == ComputerHolder::User);
        if !user_owns {
            bail!("{TAKE_OVER_FIRST}");
        }
        let window = window.trim().to_string();
        if window.is_empty() {
            bail!("Give a desktop window id for input.");
        }
        let action = map_computer_input(input);
        let driver = self.computer.driver.clone();
        let own_pids = self.computer_own_pids();
        let extra_excluded = self.settings.computer_excluded_apps.clone();
        self.later(
            reply,
            move || {
                // Never log raw typed text.
                if window == "screen" {
                    let _outcome = driver.act_screen(None, &action, &own_pids, &extra_excluded)?;
                } else {
                    let _outcome = driver.act(&window, &action, &own_pids, &extra_excluded)?;
                }
                Ok(())
            },
            |_engine, res| {
                res?;
                Ok(Response::Ok)
            },
        );
        Ok(None)
    }

    pub(super) fn computer_sandbox(
        &mut self,
        conn: u64,
        reply: Reply,
        sandbox: ComputerSandboxAction,
    ) -> Result<Option<Response>> {
        match sandbox {
            ComputerSandboxAction::Status => self.computer_status(reply),
            ComputerSandboxAction::Start { backend, project_dir, network, read_only_project } => {
                if !self.settings.computer_use {
                    bail!("{DISABLED}");
                }
                self.check_remote_computer_allowed(conn)?;
                let backend = parse_sandbox_backend(&backend)?;
                let req = SandboxLaunch { backend, project_dir, network, read_only_project };
                let driver = self.computer.driver.clone();
                self.later(
                    reply,
                    move || {
                        let state = driver.sandbox_start(&req)?;
                        let caps = driver.capabilities();
                        Ok((caps, state))
                    },
                    |engine, produced| {
                        let (caps, state) = produced?;
                        engine.computer.sandbox_active = state.active;
                        engine.broadcast_computer_states_for_active_threads();
                        Ok(Response::ComputerStatus(engine.build_computer_status(caps, state)))
                    },
                );
                Ok(None)
            }
            ComputerSandboxAction::Stop => {
                if !self.settings.computer_use {
                    bail!("{DISABLED}");
                }
                self.check_remote_computer_allowed(conn)?;
                let driver = self.computer.driver.clone();
                self.later(
                    reply,
                    move || {
                        let state = driver.sandbox_stop()?;
                        let caps = driver.capabilities();
                        Ok((caps, state))
                    },
                    |engine, produced| {
                        let (caps, state) = produced?;
                        engine.computer.sandbox_active = state.active;
                        engine.broadcast_computer_states_for_active_threads();
                        Ok(Response::ComputerStatus(engine.build_computer_status(caps, state)))
                    },
                );
                Ok(None)
            }
        }
    }

    fn broadcast_computer_states_for_active_threads(&mut self) {
        let mut threads: HashSet<String> = self.computer.followers.keys().cloned().collect();
        if let Some(lock) = &self.computer.lock {
            threads.insert(lock.thread.clone());
        }
        let mut sorted: Vec<String> = threads.into_iter().collect();
        sorted.sort();
        for tid in sorted {
            if self.threads.contains_key(&tid) {
                self.computer_broadcast_state(&tid);
            }
        }
    }

    // ───────────────────────── lifecycle cleanup ─────────────────────────

    /// A window disconnected: remove it from any Computer Use live frame streams.
    pub(super) fn computer_window_gone(&mut self, conn: u64) {
        self.computer.followers.retain(|_, follow| {
            follow.followers.remove(&conn);
            !follow.followers.is_empty()
        });
    }

    /// A thread's runner went away (normal exit, crash, or force-stop).
    pub(super) fn computer_runner_gone(&mut self, thread: &str) {
        self.computer_cancel_waits(thread);
        self.computer_deny_thread_questions(thread);
        let release = self
            .computer
            .lock
            .as_ref()
            .is_some_and(|lock| lock.thread == thread && lock.holder != ComputerHolder::User);
        if release {
            self.computer.lock = None;
            self.computer_sync_input_monitor();
            if self.threads.contains_key(thread) {
                self.computer_broadcast_state(thread);
            }
            self.computer_broadcast_alert(false, None, None, None);
        }
    }

    /// A thread's turn completed: release any active or paused AI lock and clear
    /// the live alert (keeping explicit user `TakeOver` locks intact).
    pub(super) fn computer_turn_ended(&mut self, thread: &str) {
        self.computer_cancel_waits(thread);
        self.computer_deny_thread_questions(thread);
        let release = self.computer.lock.as_ref().is_some_and(|lock| {
            lock.thread == thread && matches!(lock.holder, ComputerHolder::Ai | ComputerHolder::Paused)
        });
        if release {
            self.computer.lock = None;
            self.computer_sync_input_monitor();
            if self.threads.contains_key(thread) {
                self.computer_broadcast_state(thread);
            }
            self.computer_broadcast_alert(false, None, None, None);
        }
    }

    /// A thread was archived: stop live followers and release any lock it held.
    pub(super) fn computer_thread_archived(&mut self, thread: &str) {
        self.computer.followers.remove(thread);
        self.computer_cancel_waits(thread);
        self.computer_deny_thread_questions(thread);
        if self.computer.lock.as_ref().is_some_and(|lock| lock.thread == thread) {
            self.computer.lock = None;
            self.computer_sync_input_monitor();
            self.computer_broadcast_state(thread);
            self.computer_broadcast_alert(false, None, None, None);
        }
    }

    /// A thread was deleted for good: clear in-memory state and remove screenshots
    /// and `computer-allowed.json`.
    pub(super) fn computer_thread_deleted(&mut self, thread: &str) {
        self.computer.followers.remove(thread);
        self.computer.allowed.remove(thread);
        self.computer.ai_shot_dims.retain(|(tid, _), _| tid != thread);
        self.computer_cancel_waits(thread);
        self.computer_deny_thread_questions(thread);
        if self.computer.lock.as_ref().is_some_and(|lock| lock.thread == thread) {
            self.computer.lock = None;
            self.computer_sync_input_monitor();
            self.computer_broadcast_alert(false, None, None, None);
        }
        let _ = std::fs::remove_file(self.paths.computer_allowed_file(thread));
        let _ = std::fs::remove_dir_all(self.paths.computer_shots_dir(thread));
    }

    /// Engine shutdown: deny pending questions, release lock, stop active sandbox/virtual desktop.
    pub(super) fn computer_quit(&mut self) {
        self.computer_cancel_all_waits();
        let mut open: Vec<(String, String)> =
            self.computer.questions.iter().map(|(id, q)| (q.thread.clone(), id.clone())).collect();
        open.sort();
        for (thread, id) in open {
            self.computer_answered(&thread, &id, ApprovalDecision::Deny);
        }
        self.computer.followers.clear();
        if self.computer.lock.take().is_some() {
            self.computer_broadcast_alert(false, None, None, None);
        }
        self.computer_sync_input_monitor();
        if self.computer.driver.sandbox_state().active {
            let _ = self.computer.driver.sandbox_stop();
        }
        self.computer.sandbox_active = false;
    }

    fn computer_deny_thread_questions(&mut self, thread: &str) {
        let mut open: Vec<String> = self
            .computer
            .questions
            .iter()
            .filter(|(_, q)| q.thread == thread)
            .map(|(id, _)| id.clone())
            .collect();
        open.sort();
        for id in open {
            self.computer_answered(thread, &id, ApprovalDecision::Deny);
        }
    }
}
