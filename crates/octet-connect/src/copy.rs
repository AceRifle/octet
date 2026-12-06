//! Reading Connect's copy of a machine as if it were that machine's engine.
//!
//! When a window opens a machine that cannot answer itself (it is off, or
//! set to *only keep a copy*) and the hub holds a copy of its
//! conversations, the hub answers the `open` itself and starts [`serve`]
//! for that channel: one task, beside the hub's loop, that reads the
//! window's frames the way a link does and answers them from the mirror's
//! files. To the window it is an engine that only reads, and says so in
//! its `Welcome` (`capabilities: ["mirror"]`).
//!
//! What is answered: `thread_list`, `thread_subscribe`,
//! `thread_unsubscribe`, `search` and `mark_read` (which does nothing: a
//! copy has no read marks). Every other request gets one sentence. And
//! what the mirror stores while the channel is open is said the way an
//! engine says it: a changed summary as `Notification::Thread`, new events
//! of a subscribed thread as `Notification::Event`, a thread the machine no
//! longer has (it was deleted there) as `Notification::ThreadDeleted`.
//!
//! Summaries and events go out as the JSON text the machine sent, so a
//! window gets from the copy what it would have got from the machine. All
//! file work is done off the runtime's threads, straight from the files
//! (`mirror::Reader`), never through the mirror's own queue: a long search
//! does not hold up the storing.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use chrono::{DateTime, Utc};
use octet_core::proto::{EngineFrame, Request, Response, SearchHit, Welcome};
use octet_core::search::{self, Shelf};
use serde::Deserialize;
use tokio::sync::{broadcast, mpsc};
use tokio::task::JoinSet;

use crate::link::{self, Asked};
use crate::mirror::{Numbered, Reader, Stored};
use crate::wire::{self, Down, Outbox};

/// What a copy says of itself where an engine says its `Welcome`:
/// `version` is the machine's own, as it last said.
pub(crate) fn welcome(version: &str) -> Welcome {
    Welcome {
        version: version.to_string(),
        protocol: octet_core::PROTOCOL,
        // (No engine: there is no process to name.)
        pid: 0,
        capabilities: vec![wire::MIRROR.to_string()],
    }
}

/// Why a channel to a copy is closed when the machine can answer itself
/// again.
pub(crate) fn on_again(name: &str) -> String {
    format!("{name} is on again.")
}

pub(crate) fn open_again(name: &str) -> String {
    format!("{name} is open to other devices again.")
}

fn only_read(name: &str, closed: bool) -> String {
    match closed {
        false => format!("{name} is off. Connect's copy of its conversations can only be read."),
        true => format!(
            "{name} is closed to other devices right now. Connect's copy of its conversations can only be read."
        ),
    }
}

fn brought_up_to_date(name: &str) -> String {
    format!("Connect's copy of {name}'s conversations is being brought up to date.")
}

/// One channel to a copy.
pub(crate) struct Copy {
    pub reader: Reader,
    /// The machine's device id, and what it is called.
    pub machine: String,
    pub name: String,
    /// What the computer the hub runs on is called.
    pub hub_name: String,
    /// The window's connection, and the channel's number on it.
    pub out: Outbox,
    pub channel: u32,
    /// The machine is connected but closed (rather than off). The hub
    /// keeps this current.
    pub closed: Arc<AtomicBool>,
}

/// A thread this channel subscribed to.
struct Followed {
    /// Events from this number on are wanted.
    from: u64,
    /// The last number that was read.
    sent: u64,
    /// Where in the copy's file the next read begins.
    at: u64,
}

/// Send one frame of the engine's protocol (JSON text) on a channel. False
/// when the window's connection is over.
fn say(out: &Outbox, channel: u32, frame: &str) -> bool {
    out.send_text(format!(r#"{{"frame":{{"channel":{channel},"frame":{frame}}}}}"#))
}

fn answer(out: &Outbox, channel: u32, id: u64, result: Result<Response, String>) -> bool {
    let (ok, err) = match result {
        Ok(response) => (Some(response), None),
        Err(why) => (None, Some(why)),
    };
    match serde_json::to_string(&EngineFrame::Response { id, ok, err }) {
        Ok(frame) => say(out, channel, &frame),
        Err(_) => true,
    }
}

/// File work, off the runtime's threads.
async fn off<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    tokio::task::spawn_blocking(work).await.ok()
}

/// What is read of a thread's summary here; the summary itself goes out
/// as the machine sent it.
#[derive(Deserialize, Default)]
struct Brief {
    #[serde(default)]
    title: String,
    #[serde(default)]
    project_dir: PathBuf,
    #[serde(default)]
    archived: bool,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    parent: Option<String>,
    #[serde(default)]
    updated_at: Option<DateTime<Utc>>,
}

impl Brief {
    fn of(summary: &str) -> Brief {
        #[derive(Deserialize)]
        struct Summary {
            meta: Brief,
        }
        serde_json::from_str::<Summary>(summary).map(|summary| summary.meta).unwrap_or_default()
    }

    fn updated(&self) -> DateTime<Utc> {
        self.updated_at.unwrap_or(DateTime::<Utc>::MIN_UTC)
    }
}

/// A machine's threads the way its engine lists them: archived ones only
/// when asked, pinned ones first, then the most recently used.
fn threads(reader: &Reader, machine: &str, include_archived: bool) -> Vec<String> {
    let mut threads: Vec<(Brief, String)> = reader
        .summaries(machine)
        .into_iter()
        .map(|(_, summary)| (Brief::of(&summary), summary))
        .filter(|(brief, _)| include_archived || !brief.archived)
        .collect();
    threads.sort_by_key(|(brief, _)| (!brief.pinned, Reverse(brief.updated())));
    threads.into_iter().map(|(_, summary)| summary).collect()
}

/// What the machine's own engine finds for these words in the same
/// histories (`octet_core::search`).
fn hits(reader: &Reader, machine: &str, query: &str, include_archived: bool) -> Vec<SearchHit> {
    let words = search::words_of(query);
    if words.is_empty() {
        return Vec::new();
    }
    let shelves = reader
        .summaries(machine)
        .into_iter()
        .filter_map(|(id, summary)| {
            let brief = Brief::of(&summary);
            if brief.parent.is_some() || (brief.archived && !include_archived) {
                return None;
            }
            let events = reader.events_file(machine, &id)?;
            let updated_at = brief.updated();
            Some(Shelf { thread: id, title: brief.title, project_dir: brief.project_dir, updated_at, events })
        })
        .collect();
    search::look(shelves, &words)
}

struct Serving {
    copy: Copy,
    following: HashMap<String, Followed>,
    /// Searches under way: each answers by itself when it is done.
    searches: JoinSet<()>,
}

/// Serve one channel until the hub ends it (the sending half of `frames`
/// is dropped, or this task is stopped) or the copy can no longer be read
/// in one piece; then the channel is closed from here with a sentence and
/// `over` is called.
pub(crate) async fn serve(
    copy: Copy,
    mut frames: mpsc::UnboundedReceiver<String>,
    mut stored: broadcast::Receiver<Stored>,
    over: impl FnOnce() + Send,
) {
    let mut serving = Serving { copy, following: HashMap::new(), searches: JoinSet::new() };
    // `Some`: the channel is closed from here, with this sentence.
    let why = loop {
        tokio::select! {
            frame = frames.recv() => match frame {
                Some(text) => {
                    if !serving.frame(&text).await {
                        return;
                    }
                }
                None => return,
            },
            said = stored.recv() => match said {
                Ok(said) => match serving.stored(said).await {
                    Ok(true) => {}
                    Ok(false) => return,
                    Err(why) => break why,
                },
                // Too much happened to tell what was missed: the window
                // opens again and reads afresh.
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    break brought_up_to_date(&serving.copy.name)
                }
                Err(broadcast::error::RecvError::Closed) => return,
            },
            Some(_) = serving.searches.join_next(), if !serving.searches.is_empty() => {}
        }
    };
    serving.copy.out.send(&Down::Closed { channel: serving.copy.channel, why: Some(why) });
    over();
}

impl Serving {
    fn answer(&self, id: u64, result: Result<Response, String>) -> bool {
        answer(&self.copy.out, self.copy.channel, id, result)
    }

    /// An answer whose inside is JSON text already.
    fn answer_as_is(&self, id: u64, ok: &str) -> bool {
        say(&self.copy.out, self.copy.channel, &format!(r#"{{"response":{{"id":{id},"ok":{ok}}}}}"#))
    }

    /// One frame from the window. False when its connection is over.
    async fn frame(&mut self, text: &str) -> bool {
        let (id, request) = match link::asked(text) {
            Asked::Nothing => return true,
            Asked::Unknown { id } => {
                // It is this Octet, on the computer Connect runs on, that
                // does not know it.
                let why = link::not_known(&self.copy.hub_name, octet_core::version());
                return self.answer(id, Err(why));
            }
            Asked::Request { id, request, .. } => (id, *request),
        };
        let (reader, machine) = (self.copy.reader.clone(), self.copy.machine.clone());
        match request {
            Request::ThreadList { include_archived } => {
                let listed =
                    off(move || threads(&reader, &machine, include_archived)).await.unwrap_or_default();
                self.answer_as_is(id, &format!(r#"{{"threads":[{}]}}"#, listed.join(",")))
            }
            Request::ThreadSubscribe { thread, from_seq } => {
                let wanted = thread.clone();
                let read = off(move || {
                    let summary = reader.summary(&machine, &wanted)?;
                    Some((summary, reader.events(&machine, &wanted, 0)))
                })
                .await
                .flatten();
                let Some((summary, (events, at))) = read else {
                    return self.answer(id, Err("There is no such thread.".to_string()));
                };
                // What is stored after this read is said as it arrives,
                // from the number after the last one read here: nothing
                // twice, nothing missing.
                let sent = events.last().map_or(0, |(number, _)| *number);
                self.following.insert(thread, Followed { from: from_seq, sent, at });
                let events: Vec<&str> = events
                    .iter()
                    .filter(|(number, _)| *number >= from_seq)
                    .map(|(_, event)| event.as_str())
                    .collect();
                self.answer_as_is(
                    id,
                    &format!(r#"{{"subscribed":{{"thread":{summary},"events":[{}]}}}}"#, events.join(",")),
                )
            }
            Request::ThreadUnsubscribe { thread } => {
                self.following.remove(&thread);
                self.answer(id, Ok(Response::Ok))
            }
            Request::Search { query, include_archived } => {
                // Beside everything else: it reads every history.
                let (out, channel) = (self.copy.out.clone(), self.copy.channel);
                self.searches.spawn(async move {
                    let found = off(move || hits(&reader, &machine, &query, include_archived))
                        .await
                        .unwrap_or_default();
                    answer(&out, channel, id, Ok(Response::SearchHits(found)));
                });
                true
            }
            // A copy has no read marks.
            Request::MarkRead { .. } => self.answer(id, Ok(Response::Ok)),
            _ => {
                let closed = self.copy.closed.load(Ordering::SeqCst);
                self.answer(id, Err(only_read(&self.copy.name, closed)))
            }
        }
    }

    /// Something was stored in the mirror. `Ok(false)`: the window's
    /// connection is over. `Err`: the channel is to be closed, with this
    /// sentence.
    async fn stored(&mut self, said: Stored) -> Result<bool, String> {
        let (out, channel) = (&self.copy.out, self.copy.channel);
        match said {
            Stored::Summary { machine, thread } if machine == self.copy.machine => {
                let reader = self.copy.reader.clone();
                let summary = off(move || reader.summary(&machine, &thread)).await.flatten();
                Ok(match summary {
                    Some(summary) => say(out, channel, &format!(r#"{{"notify":{{"thread":{summary}}}}}"#)),
                    None => true,
                })
            }
            Stored::Events { machine, thread, last } if machine == self.copy.machine => {
                let Some(followed) = self.following.get_mut(&thread) else { return Ok(true) };
                if last <= followed.sent {
                    return Ok(true);
                }
                let (reader, wanted, at) = (self.copy.reader.clone(), thread.clone(), followed.at);
                let read: Option<(Numbered, u64)> = off(move || reader.events(&machine, &wanted, at)).await;
                let Some((events, at)) = read else { return Ok(true) };
                followed.at = at;
                let name = serde_json::to_string(&thread).unwrap_or_default();
                for (number, event) in events {
                    if number <= followed.sent {
                        continue;
                    }
                    followed.sent = number;
                    if number >= followed.from
                        && !say(
                            out,
                            channel,
                            &format!(r#"{{"notify":{{"event":{{"thread":{name},"event":{event}}}}}}}"#),
                        )
                    {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            // The copy of a thread this window reads is thrown away and
            // sent again by its machine: what was read from it cannot be
            // carried on. The window opens again and asks from the last
            // number it holds.
            Stored::Reset { machine, thread }
                if machine == self.copy.machine && self.following.contains_key(&thread) =>
            {
                Err(brought_up_to_date(&self.copy.name))
            }
            // The machine no longer has the thread (it was deleted there):
            // the window is told as the machine's own engine tells it. (A
            // window that does not know the notification passes it over.)
            Stored::Dropped { machine, thread } if machine == self.copy.machine => {
                self.following.remove(&thread);
                let name = serde_json::to_string(&thread).unwrap_or_default();
                Ok(say(out, channel, &format!(r#"{{"notify":{{"thread_deleted":{{"thread":{name}}}}}}}"#)))
            }
            // (Another machine's; or this machine was removed, and then the
            // hub closes the channel itself.)
            _ => Ok(true),
        }
    }
}
