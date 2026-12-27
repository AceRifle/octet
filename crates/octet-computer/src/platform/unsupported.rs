//! Fallback stub for platforms without desktop Computer Use support.

use crate::{
    Action, ActionOutcome, CapturedImage, Driver, KillReason, LaunchRequest, LaunchResult,
    PlatformCapabilities, SandboxLaunch, SandboxState, WindowInfo, WindowSnapshot,
};
use anyhow::{bail, Result};

pub struct UnsupportedDriver {
    _own_pids: Vec<u32>,
}

impl UnsupportedDriver {
    pub fn new(own_pids: Vec<u32>) -> Self {
        Self { _own_pids: own_pids }
    }
}

impl Driver for UnsupportedDriver {
    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities {
            os: std::env::consts::OS.to_string(),
            accessibility_ready: false,
            screen_capture_ready: false,
            input_ready: false,
            virtual_desktop_ready: false,
            sandbox_backends: Vec::new(),
            missing_tools: Vec::new(),
            permissions_hint: Some(
                "Computer Use is only available on Windows, macOS, and Linux.".to_string(),
            ),
        }
    }

    fn list_windows(&self, _include_virtual: bool) -> Result<Vec<WindowInfo>> {
        bail!("Computer Use is not supported on this platform.")
    }

    fn snapshot(&self, _window_id: &str, _max_nodes: usize) -> Result<WindowSnapshot> {
        bail!("Computer Use is not supported on this platform.")
    }

    fn screenshot(&self, _window_id: &str, _max_width: u32) -> Result<CapturedImage> {
        bail!("Computer Use is not supported on this platform.")
    }

    fn act(
        &self,
        _window_id: &str,
        _action: &Action,
        _excluded_pids: &[u32],
        _extra_excluded_apps: &[String],
    ) -> Result<ActionOutcome> {
        bail!("Computer Use is not supported on this platform.")
    }

    fn launch(&self, _req: &LaunchRequest) -> Result<LaunchResult> {
        bail!("Computer Use is not supported on this platform.")
    }

    fn check_kill_switch(&self, _expected_cursor: Option<(i32, i32)>) -> Option<KillReason> {
        None
    }

    fn sandbox_state(&self) -> SandboxState {
        SandboxState {
            active: false,
            backend: None,
            display: None,
            note: "Sandbox backends are not supported on this platform.".to_string(),
        }
    }

    fn sandbox_start(&self, _req: &SandboxLaunch) -> Result<SandboxState> {
        bail!("Sandbox backends are not supported on this platform.")
    }

    fn sandbox_stop(&self) -> Result<SandboxState> {
        Ok(self.sandbox_state())
    }
}
