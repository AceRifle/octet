//! Keeping the computer from going to sleep while threads are working.
//!
//! The screen may still switch off; only sleep is held back, and only for as
//! long as it is asked for. When the engine exits, the hold ends by itself.

#[derive(Default)]
pub struct KeepAwake {
    on: bool,
    hold: Option<platform::Hold>,
}

impl KeepAwake {
    /// Ask for the computer to stay awake, or stop asking.
    pub fn set(&mut self, on: bool) {
        if on == self.on {
            return;
        }
        self.on = on;
        if on {
            self.hold = platform::Hold::start();
        } else {
            self.hold = None;
        }
    }
}

/// Whether this computer is currently plugged into AC power (or has no battery,
/// such as a desktop or VM).
pub fn on_ac_power() -> bool {
    platform::on_ac_power()
}

#[cfg(windows)]
mod platform {
    use std::sync::mpsc::{channel, Sender};

    #[repr(C)]
    struct SystemPowerStatus {
        ac_line_status: u8,
        battery_flag: u8,
        battery_life_percent: u8,
        system_status_flag: u8,
        battery_life_time: u32,
        battery_full_life_time: u32,
    }

    extern "system" {
        fn SetThreadExecutionState(flags: u32) -> u32;
        fn GetSystemPowerStatus(lp_system_power_status: *mut SystemPowerStatus) -> i32;
    }
    const ES_CONTINUOUS: u32 = 0x8000_0000;
    const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;

    pub fn on_ac_power() -> bool {
        let mut status = SystemPowerStatus {
            ac_line_status: 255,
            battery_flag: 0,
            battery_life_percent: 0,
            system_status_flag: 0,
            battery_life_time: 0,
            battery_full_life_time: 0,
        };
        // SAFETY: `status` is a valid, properly aligned SYSTEM_POWER_STATUS buffer.
        let ok = unsafe { GetSystemPowerStatus(&mut status) };
        if ok == 0 {
            return true;
        }
        // 0 = offline (battery), 1 = online (AC), 255 = unknown (desktop / no battery).
        status.ac_line_status != 0
    }

    /// Windows ties the request to the thread that made it, so one thread
    /// makes it and then waits until the hold is dropped.
    pub struct Hold {
        _release: Sender<()>,
    }

    impl Hold {
        pub fn start() -> Option<Self> {
            let (release, released) = channel::<()>();
            std::thread::Builder::new()
                .name("keep-awake".into())
                .spawn(move || {
                    // SAFETY: a plain Win32 call that takes flags and affects
                    // only this thread's own power request.
                    unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
                    // Returns when the sender is dropped.
                    let _ = released.recv();
                    unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
                })
                .ok()?;
            Some(Self { _release: release })
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::process::{Child, Command, Stdio};

    pub fn on_ac_power() -> bool {
        let Ok(output) = Command::new("/usr/bin/pmset").args(["-g", "batt"]).stdin(Stdio::null()).output()
        else {
            return true;
        };
        if !output.status.success() {
            return true;
        }
        String::from_utf8_lossy(&output.stdout).contains("AC Power")
    }

    /// On macOS, `caffeinate -i` prevents idle sleep while letting the display
    /// switch off, ending automatically when this process exits.
    pub struct Hold {
        helper: Child,
    }

    impl Hold {
        pub fn start() -> Option<Self> {
            Command::new("/usr/bin/caffeinate")
                .args(["-i", "-w", &std::process::id().to_string()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .ok()
                .map(|helper| Self { helper })
        }
    }

    impl Drop for Hold {
        fn drop(&mut self) {
            let _ = self.helper.kill();
            let _ = self.helper.wait();
        }
    }
}

#[cfg(all(not(windows), not(target_os = "macos")))]
mod platform {
    use std::process::{Child, Command, Stdio};

    pub fn on_ac_power() -> bool {
        let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") else {
            return true;
        };
        let mut saw_supply = false;
        let mut any_mains_online = false;
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = std::fs::read_to_string(path.join("type")) else {
                continue;
            };
            let kind = kind.trim();
            if kind.eq_ignore_ascii_case("Mains") {
                saw_supply = true;
                if let Ok(online) = std::fs::read_to_string(path.join("online")) {
                    if online.trim() == "1" {
                        any_mains_online = true;
                    }
                }
            } else if kind.eq_ignore_ascii_case("Battery") {
                saw_supply = true;
            }
        }
        if !saw_supply {
            return true;
        }
        any_mains_online
    }

    /// On Linux with systemd, a small helper process holds the request for
    /// as long as it lives. Where that is not available nothing is done.
    pub struct Hold {
        helper: Child,
    }

    impl Hold {
        pub fn start() -> Option<Self> {
            Command::new("systemd-inhibit")
                .args([
                    "--what=sleep:idle",
                    "--who=Octet",
                    "--why=AI threads are working",
                    "--mode=block",
                    "sleep",
                    "infinity",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .ok()
                .map(|helper| Self { helper })
        }
    }

    impl Drop for Hold {
        fn drop(&mut self) {
            let _ = self.helper.kill();
            let _ = self.helper.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn can_be_switched_on_and_off_repeatedly() {
        let mut awake = KeepAwake::default();
        awake.set(false);
        awake.set(true);
        awake.set(true);
        awake.set(false);
        awake.set(true);
    }
}
