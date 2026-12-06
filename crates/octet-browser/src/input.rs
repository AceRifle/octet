//! Input from somebody watching: the mouse, keys, and a whole piece of text.
//!
//! Points are in the page's own coordinates (CSS pixels of its viewport).

use serde_json::{json, Value};

use crate::browser::Tab;
use crate::error::Result;

/// Modifier keys held down.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub alt: bool,
    pub ctrl: bool,
    pub meta: bool,
    pub shift: bool,
}

impl Modifiers {
    /// The browser's bit mask: Alt 1, Ctrl 2, Meta 4, Shift 8.
    pub fn mask(self) -> u32 {
        (self.alt as u32) | (self.ctrl as u32) << 1 | (self.meta as u32) << 2 | (self.shift as u32) << 3
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    None,
    Left,
    Middle,
    Right,
}

impl Button {
    fn name(self) -> &'static str {
        match self {
            Button::None => "none",
            Button::Left => "left",
            Button::Middle => "middle",
            Button::Right => "right",
        }
    }

    /// The `buttons` bit of a button held down.
    fn bit(self) -> u32 {
        match self {
            Button::None => 0,
            Button::Left => 1,
            Button::Right => 2,
            Button::Middle => 4,
        }
    }
}

/// What the mouse does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MouseAction {
    Move,
    Press,
    Release,
    /// A wheel turn, in pixels (positive `dy` scrolls down).
    Wheel {
        dx: f64,
        dy: f64,
    },
}

/// One mouse event.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mouse {
    pub action: MouseAction,
    pub x: f64,
    pub y: f64,
    pub button: Button,
    /// 1 for a click, 2 for the second press of a double click.
    pub clicks: u32,
    pub modifiers: Modifiers,
}

impl Mouse {
    pub fn new(action: MouseAction, x: f64, y: f64) -> Self {
        let button = match action {
            MouseAction::Press | MouseAction::Release => Button::Left,
            _ => Button::None,
        };
        let clicks = matches!(action, MouseAction::Press | MouseAction::Release) as u32;
        Mouse { action, x, y, button, clicks, modifiers: Modifiers::default() }
    }

    /// The parameters of `Input.dispatchMouseEvent`.
    pub fn params(&self) -> Value {
        let (kind, buttons) = match self.action {
            MouseAction::Move => ("mouseMoved", self.button.bit()),
            MouseAction::Press => ("mousePressed", self.button.bit()),
            MouseAction::Release => ("mouseReleased", 0),
            MouseAction::Wheel { .. } => ("mouseWheel", 0),
        };
        let mut params = json!({
            "type": kind,
            "x": self.x,
            "y": self.y,
            "button": self.button.name(),
            "buttons": buttons,
            "clickCount": self.clicks,
            "modifiers": self.modifiers.mask(),
        });
        if let MouseAction::Wheel { dx, dy } = self.action {
            params["deltaX"] = json!(dx);
            params["deltaY"] = json!(dy);
            params["button"] = json!("none");
        }
        params
    }
}

/// One key going down or up. `key` is the key's name as a web page knows it
/// (`KeyboardEvent.key`): a character (`"a"`, `"A"`, `"1"`, `" "`) or a
/// named key (`"Enter"`, `"Tab"`, `"Backspace"`, `"ArrowLeft"`, `"Escape"`, …).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    pub key: String,
    pub down: bool,
    pub modifiers: Modifiers,
}

/// Named keys: (name, `code`, Windows key code, the text it makes).
const NAMED: &[(&str, &str, u32, &str)] = &[
    ("Enter", "Enter", 13, "\r"),
    ("Tab", "Tab", 9, ""),
    ("Backspace", "Backspace", 8, ""),
    ("Escape", "Escape", 27, ""),
    ("Delete", "Delete", 46, ""),
    ("Insert", "Insert", 45, ""),
    ("Home", "Home", 36, ""),
    ("End", "End", 35, ""),
    ("PageUp", "PageUp", 33, ""),
    ("PageDown", "PageDown", 34, ""),
    ("ArrowLeft", "ArrowLeft", 37, ""),
    ("ArrowUp", "ArrowUp", 38, ""),
    ("ArrowRight", "ArrowRight", 39, ""),
    ("ArrowDown", "ArrowDown", 40, ""),
    ("Shift", "ShiftLeft", 16, ""),
    ("Control", "ControlLeft", 17, ""),
    ("Alt", "AltLeft", 18, ""),
    ("Meta", "MetaLeft", 91, ""),
    ("CapsLock", "CapsLock", 20, ""),
    ("ContextMenu", "ContextMenu", 93, ""),
    ("F1", "F1", 112, ""),
    ("F2", "F2", 113, ""),
    ("F3", "F3", 114, ""),
    ("F4", "F4", 115, ""),
    ("F5", "F5", 116, ""),
    ("F6", "F6", 117, ""),
    ("F7", "F7", 118, ""),
    ("F8", "F8", 119, ""),
    ("F9", "F9", 120, ""),
    ("F10", "F10", 121, ""),
    ("F11", "F11", 122, ""),
    ("F12", "F12", 123, ""),
];

/// `code` and Windows key code of a character key on a US layout, as far
/// as there is one.
fn character(c: char) -> (String, u32) {
    match c {
        'a'..='z' | 'A'..='Z' => (format!("Key{}", c.to_ascii_uppercase()), c.to_ascii_uppercase() as u32),
        '0'..='9' => (format!("Digit{c}"), c as u32),
        ' ' => ("Space".into(), 32),
        _ => {
            let (code, number) = match c {
                '-' | '_' => ("Minus", 189),
                '=' | '+' => ("Equal", 187),
                '[' | '{' => ("BracketLeft", 219),
                ']' | '}' => ("BracketRight", 221),
                '\\' | '|' => ("Backslash", 220),
                ';' | ':' => ("Semicolon", 186),
                '\'' | '"' => ("Quote", 222),
                ',' | '<' => ("Comma", 188),
                '.' | '>' => ("Period", 190),
                '/' | '?' => ("Slash", 191),
                '`' | '~' => ("Backquote", 192),
                _ => ("", 0),
            };
            (code.into(), number)
        }
    }
}

impl Key {
    pub fn down(key: &str) -> Self {
        Key { key: key.into(), down: true, modifiers: Modifiers::default() }
    }

    pub fn up(key: &str) -> Self {
        Key { key: key.into(), down: false, modifiers: Modifiers::default() }
    }

    /// The parameters of `Input.dispatchKeyEvent`, or `None` for a key name
    /// that is neither one character nor a key this knows.
    pub fn params(&self) -> Option<Value> {
        let mask = self.modifiers.mask();
        let (code, number, text) =
            if let Some(&(_, code, number, text)) = NAMED.iter().find(|(name, ..)| *name == self.key) {
                (code.to_string(), number, text.to_string())
            } else {
                let mut chars = self.key.chars();
                let c = chars.next()?;
                if chars.next().is_some() {
                    return None;
                }
                let (code, number) = character(c);
                (code, number, c.to_string())
            };
        // A key held with Ctrl, Alt or Meta makes no text (a shortcut).
        let text = if self.modifiers.ctrl || self.modifiers.alt || self.modifiers.meta {
            String::new()
        } else {
            text
        };
        let kind = match (self.down, text.is_empty()) {
            (false, _) => "keyUp",
            (true, false) => "keyDown",
            (true, true) => "rawKeyDown",
        };
        let mut params = json!({
            "type": kind,
            "key": self.key,
            "code": code,
            "windowsVirtualKeyCode": number,
            "nativeVirtualKeyCode": number,
            "modifiers": mask,
        });
        if self.down && !text.is_empty() {
            params["text"] = json!(text);
            params["unmodifiedText"] = json!(text);
        }
        Some(params)
    }
}

impl Mouse {
    /// The same event at a place given in the view's pixels (as the page's
    /// pictures show it), put at the page's own CSS pixels: divided by the
    /// view's zoom, a wheel turn too. Unzoomed it is unchanged.
    pub fn from_view(self, view: crate::View) -> Mouse {
        let (x, y) = view.to_page(self.x, self.y);
        let action = match self.action {
            MouseAction::Wheel { dx, dy } => {
                let (dx, dy) = view.to_page(dx, dy);
                MouseAction::Wheel { dx, dy }
            }
            other => other,
        };
        Mouse { action, x, y, ..self }
    }
}

impl Tab {
    /// A mouse event at a place on the page, in its own CSS pixels.
    pub async fn mouse(&self, event: Mouse) -> Result<()> {
        self.call("Input.dispatchMouseEvent", event.params()).await.map(|_| ())
    }

    /// A person's mouse event at a place in what is shown of the page (the
    /// view's pixels, which are the page's CSS pixels times the zoom):
    /// where the person points lands on what they see there, whatever the
    /// zoom (see [`Mouse::from_view`]).
    pub async fn pointer(&self, event: Mouse) -> Result<()> {
        self.mouse(event.from_view(self.view())).await
    }

    pub async fn key(&self, event: &Key) -> Result<()> {
        let Some(params) = event.params() else {
            return Err(crate::Error::Refused(format!("\"{}\" is not a key.", event.key)));
        };
        self.call("Input.dispatchKeyEvent", params).await.map(|_| ())
    }

    /// A whole piece of text at once, as a phone's keyboard sends it.
    pub async fn insert_text(&self, text: &str) -> Result<()> {
        self.call("Input.insertText", json!({ "text": text })).await.map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifiers_make_the_browsers_mask() {
        assert_eq!(Modifiers::default().mask(), 0);
        assert_eq!(Modifiers { alt: true, ctrl: true, meta: true, shift: true }.mask(), 15);
        assert_eq!(Modifiers { shift: true, ..Default::default() }.mask(), 8);
    }

    #[test]
    fn mouse_events_become_the_browsers_words() {
        let press = Mouse::new(MouseAction::Press, 10.0, 20.5).params();
        assert_eq!(press["type"], "mousePressed");
        assert_eq!(press["button"], "left");
        assert_eq!(press["buttons"], 1);
        assert_eq!(press["clickCount"], 1);
        assert_eq!(press["y"], 20.5);
        assert_eq!(Mouse::new(MouseAction::Release, 0.0, 0.0).params()["type"], "mouseReleased");
        let moved = Mouse::new(MouseAction::Move, 1.0, 2.0).params();
        assert_eq!((moved["type"].as_str(), moved["button"].as_str()), (Some("mouseMoved"), Some("none")));
        let wheel = Mouse::new(MouseAction::Wheel { dx: 0.0, dy: 120.0 }, 5.0, 5.0).params();
        assert_eq!(wheel["type"], "mouseWheel");
        assert_eq!(wheel["deltaY"], 120.0);
    }

    #[test]
    fn keys_carry_their_text_unless_they_are_shortcuts() {
        let a = Key::down("a").params().unwrap();
        assert_eq!(
            (a["type"].as_str(), a["text"].as_str(), a["code"].as_str()),
            (Some("keyDown"), Some("a"), Some("KeyA"))
        );
        assert_eq!(a["windowsVirtualKeyCode"], 65);
        let enter = Key::down("Enter").params().unwrap();
        assert_eq!((enter["text"].as_str(), enter["windowsVirtualKeyCode"].as_u64()), (Some("\r"), Some(13)));
        let tab = Key::down("Tab").params().unwrap();
        assert_eq!(tab["type"], "rawKeyDown");
        assert!(tab.get("text").is_none());
        let up = Key::up("ArrowLeft").params().unwrap();
        assert_eq!((up["type"].as_str(), up["windowsVirtualKeyCode"].as_u64()), (Some("keyUp"), Some(37)));
        let ctrl_a =
            Key { key: "a".into(), down: true, modifiers: Modifiers { ctrl: true, ..Default::default() } };
        let ctrl_a = ctrl_a.params().unwrap();
        assert_eq!((ctrl_a["type"].as_str(), ctrl_a["modifiers"].as_u64()), (Some("rawKeyDown"), Some(2)));
        assert!(ctrl_a.get("text").is_none());
        assert_eq!(Key::down("é").params().unwrap()["text"], "é");
        assert!(Key::down("NotAKey").params().is_none());
        assert!(Key::down("").params().is_none());
    }
}
