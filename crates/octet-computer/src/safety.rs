//! Pure input-tagged kill-switch and human-yield arbiter.
//!
//! Synthetic input injected by Octet carries [`EVENT_TAG`] in its OS extra-data
//! field (`dwExtraInfo` on Windows, `EVENT_SOURCE_USER_DATA` on macOS). Any
//! input carrying that tag is ignored.
//!
//! - Real **Escape** pauses/stops Computer Use immediately (and double-Escape
//!   stops even when idle).
//! - Real **mouse** activity (deliberate movement, clicks, scroll) does NOT
//!   pause Computer Use globally — it yields/stops active mouse control so the
//!   AI never fights the user's pointer.
//! - Real **keyboard** activity (non-Escape key presses) does NOT pause
//!   Computer Use globally — it yields/stops active keyboard control so the AI
//!   never types over the user.

use crate::KillReason;

/// Constant tag attached to every synthetic mouse/keyboard event Octet injects.
pub const EVENT_TAG: usize = 0x0C7E_7A10;

/// How long after real user mouse/keyboard input Octet yields that same input
/// modality before resuming control.
pub const USER_CONTROL_YIELD_S: f64 = 0.8;

/// Kind of low-level OS input event observed by the input monitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputEventKind {
    KeyDown { escape: bool },
    KeyUp,
    MouseDown,
    MouseUp,
    MouseMove { x: i32, y: i32 },
    Scroll,
}

/// One low-level input event observed by the monitor thread.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputEvent {
    pub kind: InputEventKind,
    /// OS extra-info / user-data tag (`EVENT_TAG` for Octet's own input).
    pub tag: usize,
    /// Monotonic timestamp in seconds.
    pub time_s: f64,
}

/// Pure arbiter that separates global Escape kill-switch triggers from
/// per-modality (mouse vs. keyboard) user activity yielding.
#[derive(Clone, Debug, Default)]
pub struct InputArbiter {
    /// Anchor `(x, y, time_s)` for filtering 1–4px optical sensor jitter.
    move_anchor: Option<(i32, i32, f64)>,
    /// Most recent monotonic timestamp of deliberate real user mouse activity.
    last_user_mouse_s: Option<f64>,
    /// Most recent monotonic timestamp of real user non-Escape keyboard input.
    last_user_keyboard_s: Option<f64>,
    /// Last user Escape press timestamp (for double-Esc detection when idle).
    last_escape_s: Option<f64>,
    /// Latched global kill reason (Escape only) until cleared or restarted.
    triggered: Option<KillReason>,
}

/// Minimum pointer displacement (in pixels within `MOVE_ANCHOR_WINDOW_S`) that
/// counts as intentional user mouse movement rather than desk/sensor jitter.
const MOUSE_MOVE_THRESHOLD_PX: i64 = 6;
const MOVE_ANCHOR_WINDOW_S: f64 = 0.35;
/// Window in which pressing Escape twice stops even when idle.
const DOUBLE_ESC_WINDOW_S: f64 = 1.0;

impl InputArbiter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn triggered(&self) -> Option<KillReason> {
        self.triggered
    }

    /// Whether the user has actively used the mouse within `window_s` of `now_s`.
    pub fn user_mouse_active(&self, now_s: f64, window_s: f64) -> bool {
        self.last_user_mouse_s.is_some_and(|t| now_s >= t && (now_s - t) <= window_s)
    }

    /// Whether real user mouse activity occurred at or after `since_s`.
    pub fn user_mouse_since(&self, since_s: f64) -> bool {
        self.last_user_mouse_s.is_some_and(|t| t >= since_s)
    }

    /// Whether the user has actively pressed non-Escape keys within `window_s` of `now_s`.
    pub fn user_keyboard_active(&self, now_s: f64, window_s: f64) -> bool {
        self.last_user_keyboard_s.is_some_and(|t| now_s >= t && (now_s - t) <= window_s)
    }

    /// Whether real user keyboard activity occurred at or after `since_s`.
    pub fn user_keyboard_since(&self, since_s: f64) -> bool {
        self.last_user_keyboard_s.is_some_and(|t| t >= since_s)
    }

    pub fn reset(&mut self) {
        self.move_anchor = None;
        self.last_user_mouse_s = None;
        self.last_user_keyboard_s = None;
        self.last_escape_s = None;
        self.triggered = None;
    }

    /// Observe one OS input event while AI holds Computer Use (`ai_active`).
    /// Returns the latched global [`KillReason`] (Escape only). Real mouse and
    /// keyboard activity are tracked separately so they yield only mouse or
    /// keyboard control without pausing Computer Use globally.
    pub fn observe(&mut self, event: InputEvent, ai_active: bool) -> Option<KillReason> {
        if let Some(reason) = self.triggered {
            return Some(reason);
        }
        // Ignore Octet's own tagged synthetic events.
        if event.tag == EVENT_TAG {
            return None;
        }

        if let InputEventKind::KeyDown { escape: true } = event.kind {
            if ai_active {
                self.triggered = Some(KillReason::EscapePressed);
                return self.triggered;
            }
            if let Some(last) = self.last_escape_s {
                let dt = event.time_s - last;
                if (0.0..=DOUBLE_ESC_WINDOW_S).contains(&dt) {
                    self.last_escape_s = None;
                    self.triggered = Some(KillReason::EscapePressed);
                    return self.triggered;
                }
            }
            self.last_escape_s = Some(event.time_s);
            return None;
        }

        if !ai_active {
            return None;
        }

        match event.kind {
            InputEventKind::KeyDown { escape: false } => {
                self.last_user_keyboard_s = Some(event.time_s);
            }
            InputEventKind::MouseDown | InputEventKind::Scroll => {
                self.last_user_mouse_s = Some(event.time_s);
            }
            InputEventKind::MouseMove { x, y } => match self.move_anchor {
                Some((ax, ay, at)) if event.time_s >= at && (event.time_s - at) <= MOVE_ANCHOR_WINDOW_S => {
                    let dx = (x as i64) - (ax as i64);
                    let dy = (y as i64) - (ay as i64);
                    if dx * dx + dy * dy >= MOUSE_MOVE_THRESHOLD_PX * MOUSE_MOVE_THRESHOLD_PX {
                        self.last_user_mouse_s = Some(event.time_s);
                        self.move_anchor = Some((x, y, event.time_s));
                    }
                }
                _ => {
                    self.move_anchor = Some((x, y, event.time_s));
                }
            },
            InputEventKind::KeyDown { escape: true } | InputEventKind::KeyUp | InputEventKind::MouseUp => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(kind: InputEventKind, tag: usize, time_s: f64) -> InputEvent {
        InputEvent { kind, tag, time_s }
    }

    #[test]
    fn ignores_octets_own_tagged_events() {
        let mut arb = InputArbiter::new();
        assert_eq!(arb.observe(ev(InputEventKind::MouseDown, EVENT_TAG, 1.0), true), None);
        assert_eq!(arb.observe(ev(InputEventKind::KeyDown { escape: true }, EVENT_TAG, 1.1), true), None);
        assert_eq!(arb.observe(ev(InputEventKind::KeyDown { escape: false }, EVENT_TAG, 1.15), true), None);
        for i in 0..5 {
            assert_eq!(
                arb.observe(
                    ev(InputEventKind::MouseMove { x: i * 50, y: i * 50 }, EVENT_TAG, 1.2 + i as f64 * 0.01),
                    true
                ),
                None
            );
        }
        assert_eq!(arb.triggered(), None);
        assert!(!arb.user_mouse_active(1.3, USER_CONTROL_YIELD_S));
        assert!(!arb.user_keyboard_active(1.3, USER_CONTROL_YIELD_S));
    }

    #[test]
    fn escape_stops_immediately_when_active_and_double_escape_stops_when_idle() {
        let mut arb = InputArbiter::new();
        assert_eq!(
            arb.observe(ev(InputEventKind::KeyDown { escape: true }, 0, 1.0), true),
            Some(KillReason::EscapePressed)
        );
        arb.reset();

        assert_eq!(arb.observe(ev(InputEventKind::KeyDown { escape: true }, 0, 2.0), false), None);
        assert_eq!(
            arb.observe(ev(InputEventKind::KeyDown { escape: true }, 0, 2.4), false),
            Some(KillReason::EscapePressed)
        );
    }

    #[test]
    fn mouse_and_keyboard_yield_independently_without_pausing_computer_use() {
        let mut arb = InputArbiter::new();
        // Tiny 2px desk jitter does not even trigger mouse yield.
        assert_eq!(arb.observe(ev(InputEventKind::MouseMove { x: 100, y: 100 }, 0, 1.0), true), None);
        assert_eq!(arb.observe(ev(InputEventKind::MouseMove { x: 102, y: 101 }, 0, 1.05), true), None);
        assert!(!arb.user_mouse_active(1.06, USER_CONTROL_YIELD_S));
        assert_eq!(arb.triggered(), None);

        // Deliberate mouse move (>= 6px) yields mouse control ONLY — does NOT pause Computer Use or block keyboard.
        assert_eq!(arb.observe(ev(InputEventKind::MouseMove { x: 120, y: 100 }, 0, 1.10), true), None);
        assert_eq!(arb.triggered(), None);
        assert!(arb.user_mouse_active(1.20, USER_CONTROL_YIELD_S));
        assert!(arb.user_mouse_since(1.05));
        assert!(!arb.user_keyboard_active(1.20, USER_CONTROL_YIELD_S));
        // After the yield window elapses, mouse control is available again.
        assert!(!arb.user_mouse_active(2.0, USER_CONTROL_YIELD_S));

        // Real non-Escape typing yields keyboard control ONLY — does NOT pause Computer Use or block mouse.
        assert_eq!(arb.observe(ev(InputEventKind::KeyDown { escape: false }, 0, 3.0), true), None);
        assert_eq!(arb.triggered(), None);
        assert!(arb.user_keyboard_active(3.2, USER_CONTROL_YIELD_S));
        assert!(arb.user_keyboard_since(2.9));
        assert!(!arb.user_mouse_active(3.2, USER_CONTROL_YIELD_S));
        assert!(!arb.user_keyboard_active(4.0, USER_CONTROL_YIELD_S));

        // MouseDown / Scroll yield mouse control without pausing Computer Use.
        assert_eq!(arb.observe(ev(InputEventKind::MouseDown, 0, 5.0), true), None);
        assert_eq!(arb.triggered(), None);
        assert!(arb.user_mouse_active(5.1, USER_CONTROL_YIELD_S));
    }
}
