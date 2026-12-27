//! Messages typed while the AI was busy, kept on disk so they survive a
//! restart or a hand-over to a newer version.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use octet_core::model::{Attachment, QueuedMessage};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Default)]
struct Stored {
    #[serde(default)]
    next_id: u64,
    #[serde(default)]
    items: VecDeque<QueuedMessage>,
}

/// A message on its way to the AI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    /// What the user typed; this is what the conversation shows.
    pub text: String,
    /// What the AI is given instead, when that differs.
    pub prompt: Option<String>,
    /// The files that go with it.
    pub attachments: Vec<Attachment>,
    /// Octet's own message (carrying on by itself), not the user's.
    pub by_octet: bool,
    /// Hold in the queue until both the main thread and all active child
    /// sub-agents finish (Hard Queue).
    pub wait_for_helpers: bool,
    /// Thread ID that sent this message via `thread_send`, if another thread sent it.
    pub from_thread: Option<String>,
    /// Title of the sending thread at the time it sent the message.
    pub from_title: Option<String>,
}

impl Message {
    #[cfg(test)]
    pub fn plain(text: String) -> Self {
        Self {
            text,
            prompt: None,
            attachments: Vec::new(),
            by_octet: false,
            wait_for_helpers: false,
            from_thread: None,
            from_title: None,
        }
    }

    /// What the AI is given.
    pub fn for_ai(&self) -> &str {
        self.prompt.as_deref().unwrap_or(&self.text)
    }
}

impl From<QueuedMessage> for Message {
    fn from(queued: QueuedMessage) -> Self {
        Self {
            text: queued.text,
            prompt: queued.prompt,
            attachments: queued.attachments,
            by_octet: queued.by_octet,
            wait_for_helpers: queued.wait_for_helpers,
            from_thread: queued.from_thread,
            from_title: queued.from_title,
        }
    }
}

pub struct Queue {
    path: PathBuf,
    stored: Stored,
}

impl Queue {
    pub fn load(path: &Path) -> Self {
        let stored = std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Stored>(&bytes).ok())
            .unwrap_or_default();
        Self { path: path.to_path_buf(), stored }
    }

    pub fn is_empty(&self) -> bool {
        self.stored.items.is_empty()
    }

    /// Whether the front queued message is a Hard Queue message waiting for
    /// active child sub-agents to finish.
    pub fn front_waits_for_helpers(&self) -> bool {
        self.stored.items.front().is_some_and(|message| message.wait_for_helpers)
    }

    pub fn items(&self) -> Vec<QueuedMessage> {
        self.stored.items.iter().cloned().collect()
    }

    fn queued(&mut self, message: Message) -> QueuedMessage {
        self.stored.next_id += 1;
        QueuedMessage {
            id: self.stored.next_id,
            text: message.text,
            prompt: message.prompt,
            attachments: message.attachments,
            by_octet: message.by_octet,
            queued_at: Some(QueuedMessage::now()),
            wait_for_helpers: message.wait_for_helpers,
            from_thread: message.from_thread,
            from_title: message.from_title,
        }
    }

    pub fn push(&mut self, message: Message) {
        let queued = self.queued(message);
        self.stored.items.push_back(queued);
    }

    pub fn push_front(&mut self, message: Message) {
        let queued = self.queued(message);
        self.stored.items.push_front(queued);
    }

    pub fn pop_front(&mut self) -> Option<Message> {
        self.stored.items.pop_front().map(Message::from)
    }

    pub fn remove(&mut self, id: u64) -> Option<Message> {
        let index = self.stored.items.iter().position(|message| message.id == id)?;
        self.stored.items.remove(index).map(Message::from)
    }

    /// Change the text of the message `id` (and what the AI is given for
    /// it); it keeps its place, its id and its files. False when no such
    /// message is queued (it has been sent already).
    pub fn edit(&mut self, id: u64, text: String, prompt: Option<String>) -> bool {
        let Some(message) = self.stored.items.iter_mut().find(|message| message.id == id) else {
            return false;
        };
        message.text = text;
        message.prompt = prompt;
        true
    }

    /// Write the queue to disk (via a temporary file, so a crash mid-write
    /// cannot leave a broken queue behind).
    pub fn save(&self) {
        let Ok(bytes) = serde_json::to_vec(&self.stored) else { return };
        let temp = self.path.with_extension("json.tmp");
        if std::fs::write(&temp, bytes).is_ok() {
            let _ = std::fs::rename(&temp, &self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_order_ids_and_survives_reload() {
        let dir = std::env::temp_dir().join(format!("octet-queue-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("queue.json");

        let mut queue = Queue::load(&path);
        let plain = |text: &str| Message::plain(text.to_string());
        queue.push(plain("one"));
        queue.push(plain("two"));
        queue.push_front(plain("zero"));
        assert_eq!(queue.remove(2), Some(plain("two")));
        assert_eq!(queue.remove(2), None);
        // A `/command` keeps what it was written out as.
        let written_out = Message {
            text: "/fix it".into(),
            prompt: Some("Fix it properly.".into()),
            attachments: vec![Attachment::of("/work/shot.png")],
            by_octet: false,
            wait_for_helpers: false,
            from_thread: None,
            from_title: None,
        };
        queue.push(written_out.clone());
        assert_eq!(written_out.for_ai(), "Fix it properly.");
        assert_eq!(plain("one").for_ai(), "one");
        queue.save();

        let mut again = Queue::load(&path);
        assert_eq!(
            again.items().iter().map(|m| m.text.as_str()).collect::<Vec<_>>(),
            ["zero", "one", "/fix it"]
        );
        assert_eq!(again.items()[2].prompt.as_deref(), Some("Fix it properly."));
        // The files that go with a message wait with it.
        assert_eq!(again.items()[2].attachments, [Attachment::of("/work/shot.png")]);
        assert!(again.items()[0].attachments.is_empty());
        assert_eq!(again.remove(4), Some(written_out));
        again.push(plain("three"));
        // Ids are never reused, even after a reload.
        assert_eq!(again.items().last().unwrap().id, 5);
        assert_eq!(again.pop_front(), Some(plain("zero")));
    }

    #[test]
    fn a_queued_message_is_changed_in_its_place_and_keeps_its_files() {
        let dir = std::env::temp_dir().join(format!("octet-queue-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("queue.json");
        let mut queue = Queue::load(&path);
        queue.push(Message::plain("first".into()));
        queue.push(Message {
            text: "/fix it".into(),
            prompt: Some("Fix it properly.".into()),
            attachments: vec![Attachment::of("/work/shot.png")],
            by_octet: false,
            wait_for_helpers: false,
            from_thread: None,
            from_title: None,
        });
        assert!(queue.edit(2, "use the blue one".into(), None));
        assert!(!queue.edit(9, "nothing here".into(), None), "only a message that is queued");
        queue.save();

        let again = Queue::load(&path);
        let items = again.items();
        assert_eq!(
            items.iter().map(|m| (m.id, m.text.as_str())).collect::<Vec<_>>(),
            [(1, "first"), (2, "use the blue one")]
        );
        assert_eq!(items[1].prompt, None, "what the AI is given changes too");
        assert_eq!(items[1].attachments, [Attachment::of("/work/shot.png")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn queued_messages_stamp_queued_at_preserve_on_edit_and_load_legacy_without_it() {
        let dir = std::env::temp_dir().join(format!("octet-queue-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("queue.json");

        // Legacy queue.json without queued_at deserializes cleanly as None.
        std::fs::write(&path, r#"{"next_id":1,"items":[{"id":1,"text":"legacy"}]}"#).unwrap();
        let mut queue = Queue::load(&path);
        assert_eq!(queue.items().len(), 1);
        assert_eq!(queue.items()[0].queued_at, None);

        // New push stamps queued_at and preserves it across edit and reload.
        queue.push(Message::plain("fresh".into()));
        let stamped_at = queue.items()[1].queued_at;
        assert!(stamped_at.is_some());
        assert!(queue.edit(2, "edited".into(), None));
        assert_eq!(queue.items()[1].queued_at, stamped_at);
        queue.save();

        let reloaded = Queue::load(&path);
        assert_eq!(reloaded.items()[0].queued_at, None);
        assert_eq!(reloaded.items()[1].queued_at, stamped_at);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn queued_messages_preserve_inter_thread_attribution_across_reload() {
        let dir = std::env::temp_dir().join(format!("octet-queue-from-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("queue.json");
        let mut queue = Queue::load(&path);
        queue.push(Message {
            text: "Worker finished.".into(),
            prompt: None,
            attachments: Vec::new(),
            by_octet: false,
            wait_for_helpers: false,
            from_thread: Some("t-worker".into()),
            from_title: Some("Backend worker".into()),
        });
        queue.save();

        let mut reloaded = Queue::load(&path);
        let popped = reloaded.pop_front().unwrap();
        assert_eq!(popped.from_thread.as_deref(), Some("t-worker"));
        assert_eq!(popped.from_title.as_deref(), Some("Backend worker"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
