//! Requests that can be repeated safely.
//!
//! A window whose connection may drop gives each request that changes
//! something a name of its own (`UiFrame::request_id`). When it is not sure
//! the request arrived, it sends it again under the same name: the engine
//! then does nothing a second time and gives the first answer. The same
//! name on a different request is refused.
//!
//! The last few hundred names are kept per thread (and for everything that
//! belongs to no thread), in the engine's database, so that this also holds
//! after the engine has been restarted. Only the name, a fingerprint of the
//! request and the answer are kept, never the request itself. Requests
//! that carry what is nobody else's business (`Repeat::Unwritten`) are
//! remembered while the engine runs and never written down.

use std::collections::{HashMap, VecDeque};

use anyhow::{anyhow, Result};
use chrono::Utc;
use octet_core::proto::{Repeat, Request, Response, REQUEST_ID_MAX};
use serde::{Deserialize, Serialize};

use super::{Engine, Reply};

/// How many named requests are remembered per thread, and for the engine.
const KEPT: usize = 300;
/// The scope of what is remembered but never written down.
const UNWRITTEN: &str = "\u{0}unwritten";

const USED_FOR_SOMETHING_ELSE: &str =
    "That request was sent before with different content, so it was not done again.";
const INTERRUPTED: &str = "Octet was restarted while it was doing this, so it cannot say whether it was \
                           done. Have a look before you try again.";

#[derive(Default)]
pub(super) struct Journal {
    /// What is remembered, by scope: a thread's id, nothing for the engine
    /// as a whole, or [`UNWRITTEN`]. Oldest first.
    scopes: HashMap<String, VecDeque<Entry>>,
    /// Requests being done right now, by the number their answer carries.
    working: HashMap<u64, (String, String)>,
    last_token: u64,
}

struct Entry {
    request_id: String,
    fingerprint: String,
    outcome: Outcome,
}

enum Outcome {
    /// Being done. Those who sent it again meanwhile wait for the answer too.
    Working {
        waiting: Vec<Reply>,
    },
    Done(Stored),
    /// It was being done when an earlier engine stopped.
    Interrupted,
}

/// An answer as it is kept.
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "snake_case")]
enum Stored {
    Ok(Box<Response>),
    Err(String),
}

impl Stored {
    fn of(result: &Result<Response>) -> Self {
        match result {
            Ok(response) => Stored::Ok(Box::new(response.clone())),
            Err(err) => Stored::Err(format!("{err:#}")),
        }
    }

    fn result(&self) -> Result<Response> {
        match self {
            Stored::Ok(response) => Ok((**response).clone()),
            Stored::Err(message) => Err(anyhow!("{message}")),
        }
    }
}

/// A name is 1 to 64 characters of text.
pub(super) fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.chars().count() <= REQUEST_ID_MAX
}

/// What a request is, in a few characters: two requests with the same
/// fingerprint are the same request. (This is for telling a repeat from a
/// mix-up, not a seal against somebody who wants two to look alike.)
fn fingerprint(request: &Request) -> String {
    let text = serde_json::to_string(request).unwrap_or_default();
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}-{}", text.len())
}

impl Engine {
    /// A request that came with a name. `Some`: it is to be done now, and
    /// its answer goes to the reply given back (which makes sure the answer
    /// is remembered). `None`: it was seen before and has been dealt with
    /// here.
    pub(super) fn named(&mut self, reply: Reply, name: &str, request: &Request) -> Option<Reply> {
        let (scope, written) = match request.repeat() {
            Repeat::Again => return Some(reply),
            Repeat::Thread(thread) if self.threads.contains_key(thread) => (thread.to_string(), true),
            // A thread that does not exist has nothing to remember it with.
            Repeat::Thread(_) | Repeat::Engine => (String::new(), true),
            Repeat::Unwritten => (UNWRITTEN.to_string(), false),
        };
        let fingerprint = fingerprint(request);
        if written && !self.journal.scopes.contains_key(&scope) {
            let remembered = self.remembered(&scope);
            self.journal.scopes.insert(scope.clone(), remembered);
        }
        let entries = self.journal.scopes.entry(scope.clone()).or_default();

        // Seen before? `Some(None)`: it is being done, and this one waits.
        let seen = entries.iter_mut().find(|entry| entry.request_id == name).map(|entry| {
            if entry.fingerprint != fingerprint {
                return Some(Err(anyhow!(USED_FOR_SOMETHING_ELSE)));
            }
            match &mut entry.outcome {
                Outcome::Working { waiting } => {
                    waiting.push(reply);
                    None
                }
                Outcome::Done(stored) => Some(stored.result()),
                Outcome::Interrupted => Some(Err(anyhow!(INTERRUPTED))),
            }
        });
        match seen {
            Some(Some(answer)) => {
                self.answer(reply, answer);
                return None;
            }
            Some(None) => return None,
            None => {}
        }

        // New: remember it, and make room.
        let entries = self.journal.scopes.entry(scope.clone()).or_default();
        entries.push_back(Entry {
            request_id: name.to_string(),
            fingerprint: fingerprint.clone(),
            outcome: Outcome::Working { waiting: Vec::new() },
        });
        let mut forgotten = Vec::new();
        while entries.len() > KEPT {
            // One that is still being done is not forgotten.
            let Some(at) = entries.iter().position(|entry| !matches!(entry.outcome, Outcome::Working { .. }))
            else {
                break;
            };
            forgotten.extend(entries.remove(at).map(|entry| entry.request_id));
        }
        if written {
            let stored = self
                .store
                .begin_request(&scope, name, &fingerprint)
                .and_then(|()| forgotten.iter().try_for_each(|name| self.store.forget_request(&scope, name)));
            if let Err(err) = stored {
                eprintln!("[{}] could not write a request down: {err:#}", Utc::now());
            }
        }
        self.journal.last_token += 1;
        let token = self.journal.last_token;
        self.journal.working.insert(token, (scope, name.to_string()));
        Some(Reply { token, ..reply })
    }

    /// The thread was deleted: what was remembered with it is forgotten
    /// here (the database forgets it with the thread's row).
    pub(super) fn journal_forget(&mut self, thread: &str) {
        // (One still being done keeps the scope in memory until its answer
        // has reached those who sent it again meanwhile; nothing of it is
        // written down any more.)
        let working = self.journal.scopes.get(thread).is_some_and(|entries| {
            entries.iter().any(|entry| matches!(entry.outcome, Outcome::Working { .. }))
        });
        if !working {
            self.journal.scopes.remove(thread);
        }
    }

    /// The named requests written down for a scope by this engine or an
    /// earlier one.
    fn remembered(&self, scope: &str) -> VecDeque<Entry> {
        let rows = self.store.requests(scope).unwrap_or_else(|err| {
            eprintln!("[{}] could not read the remembered requests: {err:#}", Utc::now());
            Vec::new()
        });
        rows.into_iter()
            .map(|(request_id, fingerprint, answer)| Entry {
                request_id,
                fingerprint,
                outcome: match answer.as_deref().map(serde_json::from_str::<Stored>) {
                    Some(Ok(stored)) => Outcome::Done(stored),
                    // An answer this version cannot read: it was done, though.
                    Some(Err(_)) => Outcome::Done(Stored::Ok(Box::new(Response::Ok))),
                    None => Outcome::Interrupted,
                },
            })
            .collect()
    }

    /// A named request has its answer: remember it, and give it to those
    /// who sent the request again meanwhile. (Called for every answer;
    /// those of requests without a name carry no number.)
    pub(super) fn settled(&mut self, token: u64, result: &Result<Response>) {
        let Some((scope, name)) = self.journal.working.remove(&token) else { return };
        let stored = Stored::of(result);
        let Some(entry) = self
            .journal
            .scopes
            .get_mut(&scope)
            .and_then(|entries| entries.iter_mut().find(|entry| entry.request_id == name))
        else {
            return;
        };
        let waiting = match std::mem::replace(&mut entry.outcome, Outcome::Done(stored.clone())) {
            Outcome::Working { waiting } => waiting,
            _ => Vec::new(),
        };
        if scope != UNWRITTEN {
            let written = serde_json::to_string(&stored)
                .map_err(anyhow::Error::from)
                .and_then(|text| self.store.finish_request(&scope, &name, &text));
            if let Err(err) = written {
                eprintln!("[{}] could not write an answer down: {err:#}", Utc::now());
            }
        }
        for reply in waiting {
            self.answer(reply, stored.result());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fingerprint_tells_requests_apart() {
        let send = |text: &str| Request::Send {
            thread: "t1".into(),
            text: text.into(),
            attachments: Vec::new(),
            wait_for_helpers: false,
            from_thread: None,
            from_title: None,
        };
        assert_eq!(fingerprint(&send("hello")), fingerprint(&send("hello")));
        assert_ne!(fingerprint(&send("hello")), fingerprint(&send("hello!")));
        assert_ne!(fingerprint(&send("hello")), fingerprint(&Request::Interrupt { thread: "t1".into() }));
    }

    #[test]
    fn names_are_short_and_not_empty() {
        assert!(valid_name("r-1") && valid_name(&"x".repeat(64)) && valid_name("åäö"));
        assert!(!valid_name("") && !valid_name(&"x".repeat(65)));
    }

    #[test]
    fn answers_are_kept_as_they_were_given() {
        let kept =
            serde_json::to_string(&Stored::of(&Ok(Response::Done { text: "Committed.".into() }))).unwrap();
        assert_eq!(kept, r#"{"ok":{"done":{"text":"Committed."}}}"#);
        let back: Stored = serde_json::from_str(&kept).unwrap();
        assert!(matches!(back.result(), Ok(Response::Done { text }) if text == "Committed."));
        let failed = serde_json::to_string(&Stored::of(&Err(anyhow!("There is nothing to send.")))).unwrap();
        assert_eq!(failed, r#"{"err":"There is nothing to send."}"#);
        let back: Stored = serde_json::from_str(&failed).unwrap();
        assert_eq!(back.result().unwrap_err().to_string(), "There is nothing to send.");
    }
}
