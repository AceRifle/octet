//! Ctrl+C at a terminal, whatever Octet was started from.
//!
//! On Windows a process inherits "ignore Ctrl+C" from the one that started
//! it: from a parent made in a new process group, or one that called
//! `SetConsoleCtrlHandler(NULL, TRUE)` (programs started from Git Bash have
//! it, for one). Octet would then say "Ctrl+C stops" and nothing would stop:
//! neither its own handler nor the system's default sees the key. [`heed`]
//! undoes that, before a wait at a terminal that Ctrl+C ends.
//!
//! Only at a terminal: a process in the background keeps what it was given,
//! so that a Ctrl+C typed in a console it shares does not reach it. On other
//! systems nothing changes.
//!
//! [`Presses`] is Ctrl+C as a wait that Ctrl+C ends sees it, for a wait in
//! which a program Octet started could end because of the same key: at a
//! terminal, Ctrl+C goes to every program in the foreground, so that
//! program may end, and be seen to have failed, before Octet sees its own
//! Ctrl+C. With [`Presses::within`] the wait asks, before it says that
//! something failed, whether Ctrl+C was pressed after all.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Notify;

/// Before waiting at a terminal for something Ctrl+C stops (or leaves):
/// Ctrl+C reaches this process again, also when its parent had it ignored.
pub fn heed() {
    #[cfg(windows)]
    {
        use std::io::IsTerminal;
        if std::io::stdin().is_terminal() {
            // SAFETY: no handler is passed; with NULL and FALSE the call
            // only clears this process's inherited "ignore Ctrl+C" state.
            // Handlers registered already (tokio's) stay as they are.
            unsafe {
                windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 0);
            }
        }
    }
}

/// Whether Ctrl+C was pressed since [`Presses::listen`]: noted as soon as
/// this process's own signal arrives, whatever the wait is busy with.
#[derive(Clone, Debug, Default)]
pub struct Presses {
    heard: Arc<Heard>,
}

#[derive(Debug, Default)]
struct Heard {
    pressed: AtomicBool,
    told: Notify,
}

impl Presses {
    /// From now on Ctrl+C is this process's to handle (it no longer ends
    /// the process by itself) and is noted. Inside a tokio runtime.
    pub fn listen() -> Presses {
        let presses = Presses::default();
        // (Registered here, not when a task first runs: a Ctrl+C from now
        // on is noted.)
        #[cfg(unix)]
        let signal = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt());
        #[cfg(windows)]
        let signal = tokio::signal::windows::ctrl_c();
        match signal {
            Ok(mut signal) => {
                let heard = presses.clone();
                tokio::spawn(async move {
                    while signal.recv().await.is_some() {
                        heard.note();
                    }
                });
            }
            // (Then Ctrl+C ends the process as the system has it do.)
            Err(err) => eprintln!("octet: Ctrl+C cannot be followed here ({err})."),
        }
        presses
    }

    /// Ctrl+C was pressed.
    pub fn note(&self) {
        self.heard.pressed.store(true, Ordering::SeqCst);
        self.heard.told.notify_waiters();
    }

    pub fn pressed(&self) -> bool {
        self.heard.pressed.load(Ordering::SeqCst)
    }

    /// Until Ctrl+C is pressed (at once when it was).
    pub async fn press(&self) {
        loop {
            // (Made before the look, so that a press in between wakes it.)
            let told = self.heard.told.notified();
            if self.pressed() {
                return;
            }
            told.await;
        }
    }

    /// Whether Ctrl+C was pressed, or is within `moment`: for a wait that
    /// saw a program it started end unsuccessfully, which the same Ctrl+C
    /// may have ended before Octet's own arrived.
    pub async fn within(&self, moment: Duration) -> bool {
        self.pressed() || tokio::time::timeout(moment, self.press()).await.is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_press_counts_before_and_within_the_moment_not_after() {
        // Pressed before the wait asks: at once.
        let before = Presses::default();
        before.note();
        let asked = std::time::Instant::now();
        assert!(before.within(Duration::from_secs(30)).await);
        assert!(asked.elapsed() < Duration::from_secs(5));

        // Pressed a little after the wait asks (the program ended first).
        let after = Presses::default();
        let late = after.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            late.note();
        });
        assert!(after.within(Duration::from_secs(30)).await);
        assert!(after.pressed());

        // Not pressed: no.
        let never = Presses::default();
        assert!(!never.within(Duration::from_millis(100)).await);
        assert!(!never.pressed());
    }
}
