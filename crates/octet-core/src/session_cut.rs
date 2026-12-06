//! Going back, or forking, inside the AI program's own conversation.
//!
//! Claude Code can carry a conversation on from one of its own answers
//! (`--resume … --fork-session --session-id … --resume-session-at …`), so
//! that it keeps its real memory up to the point instead of being told a
//! summary. The thread's log says where each message stood in the
//! program's conversation (`EventKind::SessionPoint`); going back, or a
//! fork, writes down how the next start picks it up (`EventKind::SessionCut`).
//! Whenever that is not known for sure, the cut says so (no session), and
//! the program starts a new conversation that is told what was said, as
//! before this existed.
//!
//! A cut at a point (going back, a fork at a message) rests on
//! `--resume-session-at`, which Claude Code does not document, so it is made
//! only with `Settings::claude_keeps_memory` on; the callers decide that. A
//! cut of the whole (`whole`) uses documented options only and is always made.

use crate::event::{Event, EventKind};
use crate::model::session_key;

/// The one program that keeps its own conversation by message.
pub const PROVIDER: &str = "claude";

/// What the thread says, once, when the program could not carry on inside
/// its own conversation and is told what was said instead.
pub const FALLBACK: &str =
    "Claude Code could not carry on inside its own conversation from this point, so it starts a new one and \
     is told what was said.";

/// Whether a session key (`provider` or `provider:account`) is the program's.
pub fn is_native(key: &str) -> bool {
    key == PROVIDER || key.strip_prefix(PROVIDER).is_some_and(|rest| rest.starts_with(':'))
}

fn started_key(kind: &EventKind) -> Option<String> {
    match kind {
        EventKind::TurnStarted { target, account } => Some(session_key(&target.provider, account.as_deref())),
        _ => None,
    }
}

/// How the program picks its conversation up when the thread goes back to
/// just before the user message stored at `point` (or a fork is made at
/// it). `events` are the ones that count before going back. `None`: the
/// program has nothing to do with it, or there is nothing before the
/// message to remember (a new conversation is simply that).
pub fn at_message(events: &[Event], point: u64) -> Option<EventKind> {
    let found = events.iter().rev().find_map(|event| match &event.kind {
        EventKind::SessionPoint { message_seq, key, session_id, before, .. } if *message_seq == point => {
            Some((key.clone(), session_id.clone(), before.clone()))
        }
        _ => None,
    });
    if let Some((key, session_id, Some(before))) = &found {
        return Some(EventKind::SessionCut {
            key: key.clone(),
            session_id: Some(session_id.clone()),
            at: Some(before.clone()),
            whole: false,
        });
    }
    let position = events.iter().position(|event| event.seq == Some(point))?;
    // Which program took the message: the point says, or (a thread from
    // before points were kept) the turn it began.
    let key = match found {
        Some((key, ..)) => key,
        None => events[position..].iter().find_map(|event| started_key(&event.kind))?,
    };
    if !is_native(&key) {
        return None;
    }
    // Something was said before it (since the conversation last started
    // anew) that the program now has to be told.
    let earlier = &events[..position];
    let since = earlier.iter().rposition(|event| event.kind == EventKind::Cleared).map_or(0, |at| at + 1);
    let told = earlier[since..].iter().any(|event| matches!(event.kind, EventKind::UserMessage { .. }));
    told.then_some(EventKind::SessionCut { key, session_id: None, at: None, whole: false })
}

/// How the program for `key` picks its conversation up in a fork of the
/// whole thread, whose program's conversation is `current` now. Only the
/// conversation of the latest point counts, and only when every turn of
/// `key` since has its own point (none died half-way) and it is still the
/// thread's.
pub fn whole(events: &[Event], key: &str, current: Option<&str>) -> Option<EventKind> {
    if !is_native(key) {
        return None;
    }
    let since = events.iter().rposition(|event| event.kind == EventKind::Cleared).map_or(0, |at| at + 1);
    let events = &events[since..];
    let latest = events.iter().enumerate().rev().find_map(|(at, event)| match &event.kind {
        EventKind::SessionPoint { key: of, session_id, after, .. } if of == key => {
            Some((at, session_id.clone(), after.clone()))
        }
        _ => None,
    });
    if let Some((at, session_id, after)) = latest {
        let later_turn =
            events[at + 1..].iter().any(|event| started_key(&event.kind).as_deref() == Some(key));
        if !later_turn && current == Some(session_id.as_str()) {
            return Some(EventKind::SessionCut {
                key: key.to_string(),
                session_id: Some(session_id),
                at: after,
                whole: true,
            });
        }
    }
    // (Told, and still a cut of the whole: this needs no switch.)
    let worked = events.iter().any(|event| started_key(&event.kind).as_deref() == Some(key));
    worked.then(|| EventKind::SessionCut { key: key.to_string(), session_id: None, at: None, whole: true })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::StopReason;
    use crate::model::Target;
    use chrono::Utc;

    fn stored(seq: u64, kind: EventKind) -> Event {
        Event { seq: Some(seq), ts: Utc::now(), kind }
    }

    fn user(seq: u64) -> Event {
        stored(seq, EventKind::said(format!("message {seq}"), false, Vec::new()))
    }

    fn started(seq: u64, provider: &str) -> Event {
        stored(seq, EventKind::TurnStarted { target: Target::new(provider, "m"), account: Some("a".into()) })
    }

    fn done(seq: u64) -> Event {
        stored(seq, EventKind::TurnCompleted { stop: StopReason::Completed, usage: None })
    }

    fn point(seq: u64, message: u64, session: &str, before: Option<&str>, after: Option<&str>) -> Event {
        stored(
            seq,
            EventKind::SessionPoint {
                message_seq: message,
                key: "claude:a".into(),
                session_id: session.into(),
                before: before.map(str::to_string),
                after: after.map(str::to_string),
            },
        )
    }

    fn cut(session: Option<&str>, at: Option<&str>, whole: bool) -> EventKind {
        EventKind::SessionCut {
            key: "claude:a".into(),
            session_id: session.map(str::to_string),
            at: at.map(str::to_string),
            whole,
        }
    }

    /// Two Claude turns in one conversation, then a Codex one.
    fn conversation() -> Vec<Event> {
        vec![
            user(1),
            started(2, "claude"),
            point(3, 1, "s1", None, Some("a1")),
            done(4),
            user(5),
            started(6, "claude"),
            point(7, 5, "s1", Some("a1"), Some("a2")),
            done(8),
            user(9),
            started(10, "codex"),
            done(11),
        ]
    }

    #[test]
    fn going_back_cuts_after_the_last_answer_before_the_message() {
        assert_eq!(at_message(&conversation(), 5), Some(cut(Some("s1"), Some("a1"), false)));
        // To the very first message: a new conversation is simply that.
        assert_eq!(at_message(&conversation(), 1), None);
        // A message another program took has nothing to do with it.
        assert_eq!(at_message(&conversation(), 9), None);
        // Not a message at all.
        assert_eq!(at_message(&conversation(), 99), None);
    }

    #[test]
    fn a_point_that_is_not_known_means_being_told() {
        // A thread from before points were kept: told, and said so.
        let old: Vec<Event> = conversation()
            .into_iter()
            .filter(|event| !matches!(event.kind, EventKind::SessionPoint { .. }))
            .collect();
        assert_eq!(at_message(&old, 5), Some(cut(None, None, false)));
        assert_eq!(at_message(&old, 1), None);
        // A point whose answer before it is not known.
        let mut unknown = conversation();
        unknown[6] = point(7, 5, "s1", None, Some("a2"));
        assert_eq!(at_message(&unknown, 5), Some(cut(None, None, false)));
        // After a new conversation began, nothing is left to tell.
        let mut cleared = old.clone();
        // (just before the message at 5)
        cleared.insert(3, stored(40, EventKind::Cleared));
        assert_eq!(at_message(&cleared, 5), None);
    }

    #[test]
    fn a_fork_of_everything_continues_the_whole_conversation_while_it_is_the_threads() {
        let events = conversation();
        assert_eq!(whole(&events, "claude:a", Some("s1")), Some(cut(Some("s1"), Some("a2"), true)));
        // Another conversation is the thread's now: told (a fork of the whole still).
        assert_eq!(whole(&events, "claude:a", Some("s2")), Some(cut(None, None, true)));
        assert_eq!(whole(&events, "claude:a", None), Some(cut(None, None, true)));
        // A later turn of Claude's that has no point (it died half-way).
        let mut died = events.clone();
        died.extend([user(12), started(13, "claude"), done(14)]);
        assert_eq!(whole(&died, "claude:a", Some("s1")), Some(cut(None, None, true)));
        // Another program's key, or a thread Claude never worked in.
        assert_eq!(whole(&events, "codex:a", Some("s1")), None);
        assert_eq!(whole(&events, "claude:b", Some("s1")), None);
        // After a new conversation, what came before does not count.
        let mut cleared = events.clone();
        cleared.push(stored(12, EventKind::Cleared));
        assert_eq!(whole(&cleared, "claude:a", Some("s1")), None);
    }

    #[test]
    fn only_claude_codes_keys_are_its_own() {
        assert!(is_native("claude") && is_native("claude:work"));
        assert!(!is_native("claudex") && !is_native("codex:claude") && !is_native(""));
    }
}
