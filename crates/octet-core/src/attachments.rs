//! Files that go with messages, as far as more than one program needs to
//! know about them: where Octet keeps a file that has no place of its own,
//! and which files a thread's history names (the rule for handing one out).

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

use crate::event::EventKind;
use crate::paths::Paths;

/// Where a file of Octet's own called `name` goes so that it can be
/// attached: `<octet home>/attachments/<YYYY-MM>/<8 random characters>-<name>`.
/// `name` must be a plain file name already (see `paths::safe_file_name`).
/// Nothing is created.
pub fn new_place(paths: &Paths, name: &str) -> PathBuf {
    let month = chrono::Local::now().format("%Y-%m").to_string();
    let id = crate::new_id();
    let random: String =
        id.chars().rev().filter(char::is_ascii_alphanumeric).take(8).collect::<String>().to_lowercase();
    paths.attachments_dir().join(month).join(format!("{random}-{name}"))
}

/// Whether `id` is a plain name: 1 to 64 letters, digits, `-` and `_`.
/// Such a name can become part of a path without pointing anywhere else.
pub fn is_plain(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The files named as attachments in the stored messages of a thread (all
/// of them, also those of messages gone back past). Nothing for a thread id
/// that is not plain.
pub fn named_in(paths: &Paths, thread: &str) -> HashSet<PathBuf> {
    if !is_plain(thread) {
        return HashSet::new();
    }
    let events = crate::eventlog::read(&paths.events_file(thread), 0).unwrap_or_default();
    events
        .into_iter()
        .filter_map(|event| match event.kind {
            EventKind::UserMessage { attachments, .. } => Some(attachments),
            _ => None,
        })
        .flatten()
        .map(|attachment| attachment.path)
        .collect()
}

/// Whether `path` may be handed out as a file of a thread whose history
/// names `named`: it is named there exactly as asked, and it is a whole
/// path with no `..` in it, whatever the history says.
pub fn may_hand_out(named: &HashSet<PathBuf>, path: &Path) -> bool {
    path.is_absolute()
        && !path.components().any(|part| matches!(part, Component::ParentDir | Component::CurDir))
        && named.contains(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Event;
    use crate::model::Attachment;

    #[test]
    fn a_new_place_is_in_the_months_folder_under_a_name_of_its_own() {
        let paths = Paths::at(std::env::temp_dir().join("octet-attachments-place"));
        let (first, second) = (new_place(&paths, "shot.png"), new_place(&paths, "shot.png"));
        assert_ne!(first, second);
        let month = chrono::Local::now().format("%Y-%m").to_string();
        assert_eq!(first.parent().unwrap(), paths.attachments_dir().join(month));
        let name = first.file_name().unwrap().to_string_lossy().into_owned();
        let (random, rest) = name.split_once('-').unwrap();
        assert_eq!((random.len(), rest), (8, "shot.png"));
        assert!(random.chars().all(|c| c.is_ascii_alphanumeric()));
    }

    #[test]
    fn plain_names_are_plain() {
        assert!(is_plain("up-1_A") && is_plain(&"x".repeat(64)));
        for not in ["", "a/b", "..", "a.b", "a b", "ä", &"x".repeat(65)] {
            assert!(!is_plain(not), "{not}");
        }
    }

    #[test]
    fn only_what_a_thread_names_is_handed_out() {
        let root = std::env::temp_dir().join(format!("octet-attachments-named-{}", crate::new_id()));
        let paths = Paths::at(&root);
        let sent = root.join("elsewhere").join("sent.txt");
        let events_file = paths.events_file("t1");
        std::fs::create_dir_all(events_file.parent().unwrap()).unwrap();
        let event = Event {
            seq: Some(1),
            ts: chrono::Utc::now(),
            kind: EventKind::UserMessage {
                text: "look".into(),
                steer: false,
                attachments: vec![Attachment::of(&sent)],
                by_octet: false,
                from_thread: None,
                from_title: None,
            },
        };
        std::fs::write(&events_file, format!("{}\n", serde_json::to_string(&event).unwrap())).unwrap();

        let named = named_in(&paths, "t1");
        assert!(may_hand_out(&named, &sent));
        assert!(!may_hand_out(&named_in(&paths, "t2"), &sent), "another thread's file");
        assert!(named_in(&paths, "../threads/t1").is_empty());
        let roundabout = root.join("elsewhere").join("..").join("elsewhere").join("sent.txt");
        assert!(!may_hand_out(&named, &roundabout));
        assert!(!may_hand_out(&named, &paths.db()));
        assert!(!may_hand_out(&named, Path::new("sent.txt")));
        let _ = std::fs::remove_dir_all(&root);
    }
}
