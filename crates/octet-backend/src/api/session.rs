//! The conversation of one API session, kept by Octet itself.
//!
//! It is held in a form that belongs to neither wire format, so a thread can
//! change model (within a provider and account) and carry on, and it is
//! saved after every message so a runner that is restarted picks it up.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use octet_core::model::Attachment;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum Message {
    User {
        text: String,
        /// The files that came with it (their paths are listed in `text`
        /// already). Pictures among them are read from disk again for
        /// every request, so a runner that is restarted sends the same.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<Attachment>,
    },
    Assistant {
        #[serde(default)]
        text: String,
        #[serde(default)]
        calls: Vec<ToolCall>,
        /// The answer exactly as an Anthropic-style service gave it (its
        /// content blocks, thinking included), which that service wants
        /// back unchanged. Other services are given `text` and `calls`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        raw: Option<Value>,
    },
    /// What a tool call came to. One for every call, right after the
    /// assistant message that made it.
    ToolResult {
        id: String,
        #[serde(default)]
        name: String,
        #[serde(default)]
        output: String,
        #[serde(default)]
        is_error: bool,
        /// Ephemeral inline image (e.g. screenshot) held in memory for the live
        /// turn and omitted from disk so saved session files stay compact.
        #[serde(skip)]
        image: Option<octet_core::proto::ToolImage>,
    },
    /// Stands in for the older part of the conversation after it was
    /// summarised to make room.
    Summary { text: String },
    #[serde(other)]
    Unknown,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub input: Value,
    /// Anything else the service attached to the call and wants back with
    /// it (Gemini's thought signatures, for one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra: Option<Value>,
}

/// What the model was last told, in the conversation, about the things
/// that can change while a session lives. When it no longer holds, the
/// model is told again; its instructions stay word for word the same.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Told {
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub date: String,
}

#[derive(Deserialize, Default)]
struct Stored {
    #[serde(default)]
    messages: Vec<Message>,
    #[serde(default)]
    told: Option<Told>,
    /// How large the last request was, in tokens, as the service counted it.
    #[serde(default)]
    prompt_tokens: u64,
}

pub struct Session {
    pub id: String,
    file: PathBuf,
    pub messages: Vec<Message>,
    pub prompt_tokens: u64,
    /// `None` until the model has been told anything.
    pub told: Option<Told>,
}

fn session_file(state_dir: &Path, id: &str) -> PathBuf {
    state_dir.join("api").join(format!("{id}.json"))
}

impl Message {
    /// Something the user (or Octet) said, with no files.
    pub fn user(text: impl Into<String>) -> Self {
        Message::User { text: text.into(), attachments: Vec::new() }
    }
}

impl Session {
    pub fn fresh(state_dir: &Path) -> Self {
        let id = octet_core::new_id();
        Self { file: session_file(state_dir, &id), id, messages: Vec::new(), prompt_tokens: 0, told: None }
    }

    /// Pick a saved session up again. `None` when it is gone or unreadable.
    pub fn load(state_dir: &Path, id: &str) -> Option<Self> {
        // The id becomes a file name: nothing that could point elsewhere.
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return None;
        }
        let file = session_file(state_dir, id);
        let stored: Stored = serde_json::from_slice(&std::fs::read(&file).ok()?).ok()?;
        Some(Self {
            id: id.to_string(),
            file,
            messages: stored.messages,
            prompt_tokens: stored.prompt_tokens,
            told: stored.told,
        })
    }

    pub fn push(&mut self, message: Message) {
        self.messages.push(message);
        self.save();
    }

    /// Write the conversation down. A failure is reported but does not stop
    /// the turn: the conversation is still whole in memory.
    pub fn save(&self) {
        if let Err(err) = self.write() {
            eprintln!("could not save the conversation: {err:#}");
        }
    }

    fn write(&self) -> Result<()> {
        let dir = self.file.parent().context("the session file has no folder")?;
        std::fs::create_dir_all(dir)?;
        let stored = serde_json::json!({
            "messages": self.messages,
            "prompt_tokens": self.prompt_tokens,
            "told": self.told,
        });
        // Whole or not at all: written beside the file, then moved over it.
        let temp = self.file.with_extension("json.tmp");
        std::fs::write(&temp, serde_json::to_vec(&stored)?)?;
        std::fs::rename(&temp, &self.file).with_context(|| format!("cannot write {}", self.file.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("octet-api-session-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_saved_session_comes_back_as_it_was() {
        let dir = scratch("roundtrip");
        let mut session = Session::fresh(&dir);
        session.push(Message::user("hi"));
        session.push(Message::Assistant {
            text: "looking".into(),
            calls: vec![ToolCall {
                id: "c1".into(),
                name: "read_file".into(),
                input: json!({"path":"a"}),
                extra: None,
            }],
            raw: None,
        });
        session.push(Message::ToolResult {
            id: "c1".into(),
            name: "read_file".into(),
            output: "x".into(),
            is_error: false,
            image: None,
        });
        session.prompt_tokens = 42;
        session.told = Some(Told { mode: "plan".into(), read_only: false, date: "2026-11-16".into() });
        session.save();

        let again = Session::load(&dir, &session.id).expect("the session was saved");
        assert_eq!(again.messages, session.messages);
        assert_eq!(again.prompt_tokens, 42);
        assert_eq!(again.told, session.told);
        assert!(!dir.join("api").join(format!("{}.json.tmp", session.id)).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_or_broken_session_is_simply_not_there() {
        let dir = scratch("missing");
        assert!(Session::load(&dir, "nothing").is_none());
        assert!(Session::load(&dir, "../outside").is_none());
        std::fs::create_dir_all(dir.join("api")).unwrap();
        std::fs::write(dir.join("api").join("broken.json"), "{ not json").unwrap();
        assert!(Session::load(&dir, "broken").is_none());
        // A message kind from a newer build is kept as "unknown", not an error.
        std::fs::write(dir.join("api").join("newer.json"), r#"{"messages":[{"role":"hologram"}]}"#).unwrap();
        let newer = Session::load(&dir, "newer").unwrap();
        assert_eq!(newer.messages, vec![Message::Unknown]);
        // A message saved before files could be attached has none, and one
        // without files is written as it always was.
        std::fs::write(dir.join("api").join("older.json"), r#"{"messages":[{"role":"user","text":"hi"}]}"#)
            .unwrap();
        assert_eq!(Session::load(&dir, "older").unwrap().messages, vec![Message::user("hi")]);
        assert_eq!(
            serde_json::to_value(Message::user("hi")).unwrap(),
            json!({ "role": "user", "text": "hi" })
        );
        let with_file = Message::User { text: "look".into(), attachments: vec![Attachment::of("/w/a.png")] };
        assert_eq!(
            serde_json::to_value(&with_file).unwrap(),
            json!({ "role": "user", "text": "look",
                    "attachments": [{ "path": "/w/a.png", "name": "a.png", "kind": "image" }] })
        );
        // A session saved before the model was told things in the
        // conversation: it is told at its next message.
        assert_eq!(newer.told, None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
