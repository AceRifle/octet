//! Pure input-tagged kill-switch and human-takeover arbiter (inspired by Freefall).
//!
//! Synthetic input injected by Octet carries [`EVENT_TAG`] in its OS extra-data
//! field (`dwExtraInfo` on Windows, `EVENT_SOURCE_USER_DATA` on macOS). Any
//! input carrying that tag is ignored; real user input interrupts or stops
//! Computer Use cleanly without false pauses from the AI's own actions or tiny
//! accidental mouse bumps.

use crate::KillReason;

/// Constant tag attached to every synthetic mouse/keyboard event Octet injects.
pub const EVENT_TAG: usize = 0x0C7E_7A10;

/// Kind of low-level OS input event observed by the input monitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputEventKind {
    KeyDown { escape: bool },
    KeyUp,
    MouseDown,
    MouseUp,
    MouseMove,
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

/// Pure arbiter that decides whether observed low-level OS input should stop
/// or pause active AI Computer Use.
#[derive(Clone, Debug, Default)]
pub struct InputArbiter {
    /// Recent deliberate user mouse-move timestamps within the burst window.
    moves: Vec<f64>,
    /// Last user Escape press timestamp (for double-Esc detection when idle).
    last_escape_s: Option<f64>,
    /// Latched kill reason until cleared or restarted.
    triggered: Option<KillReason>,
}

/// Window in which 3+ non-tagged mouse moves count as deliberate user movement
/// (ignores single 1-pixel desk bumps).
const MOVE_BURST_WINDOW_S: f64 = 0.25;
const MOVE_BURST_COUNT: usize = 3;
/// Window in which pressing Escape twice always stops even if an action isn't mid-flight.
const DOUBLE_ESC_WINDOW_S: f64 = 1.0;

impl InputArbiter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn triggered(&self) -> Option<KillReason> {
        self.triggered
    }

    pub fn reset(&mut self) {
        self.moves.clear();
        self.last_escape_s = None;
        self.triggered = None;
    }

    /// Observe one OS input event while AI holds Computer Use (`ai_active`).
    /// Returns the latched [`KillReason`] if this event stops or pauses control.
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
            InputEventKind::KeyDown { .. } | InputEventKind::MouseDown | InputEventKind::Scroll => {
                self.triggered = Some(KillReason::UserInput);
                self.triggered
            }
            InputEventKind::MouseMove => {
                self.moves.retain(|&t| event.time_s - t <= MOVE_BURST_WINDOW_S && event.time_s >= t);
                self.moves.push(event.time_s);
                if self.moves.len() >= MOVE_BURST_COUNT {
                    self.triggered = Some(KillReason::UserInput);
                    self.triggered
                } else {
                    None
                }
            }
            InputEventKind::KeyUp | InputEventKind::MouseUp => None,
        }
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
        for i in 0..5 {
            assert_eq!(
                arb.observe(ev(InputEventKind::MouseMove, EVENT_TAG, 1.2 + i as f64 * 0.01), true),
                None
            );
        }
        assert_eq!(arb.triggered(), None);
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
    fn ignores_tiny_mouse_bump_but_catches_deliberate_move_and_clicks() {
        let mut arb = InputArbiter::new();
        // Single bump or slow 2 moves outside 250ms window do not trip.
        assert_eq!(arb.observe(ev(InputEventKind::MouseMove, 0, 1.0), true), None);
        assert_eq!(arb.observe(ev(InputEventKind::MouseMove, 0, 1.5), true), None);
        // 3 deliberate moves within 250ms trip UserInput.
        assert_eq!(arb.observe(ev(InputEventKind::MouseMove, 0, 1.55), true), None);
        assert_eq!(arb.observe(ev(InputEventKind::MouseMove, 0, 1.60), true), Some(KillReason::UserInput));

        arb.reset();
        assert_eq!(arb.observe(ev(InputEventKind::MouseUp, 0, 2.0), true), None);
        assert_eq!(arb.observe(ev(InputEventKind::KeyUp, 0, 2.1), true), None);
        assert_eq!(arb.observe(ev(InputEventKind::MouseDown, 0, 2.2), true), Some(KillReason::UserInput));
    }
}
