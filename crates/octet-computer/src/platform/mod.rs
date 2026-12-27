//! Platform-specific `Driver` implementations.

use crate::Driver;
use std::sync::Arc;

#[cfg(windows)]
mod windows;

#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "linux")]
mod linux;

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
mod unsupported;

pub fn real_driver(own_pids: Vec<u32>) -> Arc<dyn Driver> {
    #[cfg(windows)]
    {
        Arc::new(windows::WindowsDriver::new(own_pids))
    }
    #[cfg(target_os = "macos")]
    {
        Arc::new(macos::MacosDriver::new(own_pids))
    }
    #[cfg(target_os = "linux")]
    {
        Arc::new(linux::LinuxDriver::new(own_pids))
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        Arc::new(unsupported::UnsupportedDriver::new(own_pids))
    }
}
