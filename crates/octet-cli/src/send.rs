//! `octet send`: talk to a thread you already have, from a script or a hook.
//!
//! The message never interrupts: a busy thread gets it as its next turn.
//! Without `--wait` the command ends once Octet has the message; with it,
//! it waits for that message's own turn and prints the answer (the waiting
//! is `octet run`'s, see [`crate::run::follow`]), but leaves any question
//! the AI asks open for a window to answer.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use clap::Args;
use octet_core::event::{live, EventKind};
use octet_core::model::QueuedMessage;
use octet_core::paths::Paths;
use octet_core::proto::{Notification, ThreadSnapshot};
use octet_engine::{Client, Notifications};
use serde_json::json;

use crate::common::{find_thread, short_id};
use crate::run::{self, Ended, Follow, Questions};

/// How long `send` without `--wait` waits to see where the message went
/// (into the conversation, or into the queue): normally a moment, longer
/// only while the thread's worker is being started.
const SEEN_WITHIN: Duration = Duration::from_secs(30);

#[derive(Args)]
pub struct SendArgs {
    /// The thread: its id, the last (or first) characters of it, at least
    /// four, or its exact title. `octet threads` lists them.
    thread: String,
    /// The message. Read from standard input when left out, or when it is `-`.
    text: Vec<String>,
    /// Wait for the answer to this message and print it. Ends with 0 when
    /// the AI finished, 1 when it failed, 2 when it waits for an answer
    /// from you, 3 when Octet waits to carry on by itself, 130 when the
    /// turn was stopped.
    #[arg(long)]
    wait: bool,
    /// Print JSON lines instead of plain text; every line carries the
    /// thread's full id.
    #[arg(long)]
    json: bool,
    /// A file to send along with the message. Can be given several times.
    #[arg(long = "attach", value_name = "FILE")]
    attach: Vec<PathBuf>,
}

pub async fn run(paths: &Paths, args: SendArgs) -> Result<u8> {
    let text = run::message_text(
        &args.text,
        true,
        "Say what to send, e.g.: octet send <thread> \"and the tests too\"",
    )?;
    let attachments = run::whole_paths(&args.attach)?;
    let (client, mut notifications) = crate::reach::connect(paths).await?;
    let found = find_thread(&client.threads(true).await?, &args.thread)?.clone();
    let thread = found.meta.id.clone();
    let attachments = run::files_there(&client, attachments).await?;

    // Only what happens from here on is of interest; the thread as it is
    // now says what the message will wait behind.
    let (now, _) = client.subscribe(&thread, u64::MAX).await?;
    let before: Vec<u64> = now.queue.iter().map(|queued| queued.id).collect();
    let skip = now.queue.iter().filter(|queued| queued.text == text).count();
    client.send_with(&thread, &text, &attachments).await?;

    if !args.wait {
        let landed = landed(&mut notifications, &thread, &text, &before, skip, &now).await;
        say_landed(&found, &landed, args.json);
        return Ok(0);
    }

    if !args.json {
        eprintln!("thread {}", short_id(&thread));
    }
    // An earlier turn that waits for an answer holds this message up.
    let ended = match asking_already(&client, &now).await? {
        Some(summary) => {
            eprintln!("? The AI asks: {summary}");
            eprintln!(
                "It waits for your answer: give it in Octet's window or in the thread's screen (octet)."
            );
            Ended::Asked
        }
        None => {
            let how = Follow { json: args.json, tag: true, questions: Questions::Leave, skip };
            run::follow(&client, &mut notifications, &thread, &text, &how).await?
        }
    };
    let code = run::exit_code(&ended);
    if args.json {
        println!("{}", json!({ "thread": thread, "outcome": run::outcome_word(&ended), "exit": code }));
    }
    Ok(code)
}

/// Where a message went once the thread's worker had it.
enum Landed {
    /// Its turn began: the number of its `user_message` in the thread.
    Started { seq: Option<u64> },
    /// It waits in the queue, behind `ahead` other messages (a turn under
    /// way counts as one): its id there.
    Queued { id: u64, ahead: usize },
    /// Not seen within [`SEEN_WITHIN`]: Octet has it, but where it went is
    /// not known yet.
    Unseen { ahead: usize },
}

/// Wait (a moment) to see where the message went.
async fn landed(
    notifications: &mut Notifications,
    thread: &str,
    text: &str,
    before: &[u64],
    mut skip: usize,
    now: &ThreadSnapshot,
) -> Landed {
    let busy = |snapshot: &ThreadSnapshot| usize::from(snapshot.meta.status.is_busy());
    let guess = now.queue.len() + busy(now);
    let deadline = tokio::time::Instant::now() + SEEN_WITHIN;
    loop {
        let Ok(Some(notification)) = tokio::time::timeout_at(deadline, notifications.recv()).await else {
            return Landed::Unseen { ahead: guess };
        };
        match notification {
            Notification::Event { thread: from, event } if from == thread => {
                if let EventKind::UserMessage { text: said, .. } = &event.kind {
                    if said == text {
                        if skip == 0 {
                            return Landed::Started { seq: event.seq };
                        }
                        skip -= 1;
                    }
                }
            }
            Notification::Thread(snapshot) if snapshot.meta.id == thread => {
                if let Some((at, queued)) = newest_of(&snapshot.queue, text, before) {
                    return Landed::Queued { id: queued.id, ahead: at + busy(&snapshot) };
                }
            }
            _ => {}
        }
    }
}

/// The message of this text that was not in the queue before: its place
/// and itself.
fn newest_of<'a>(
    queue: &'a [QueuedMessage],
    text: &str,
    before: &[u64],
) -> Option<(usize, &'a QueuedMessage)> {
    queue.iter().enumerate().rev().find(|(_, queued)| queued.text == text && !before.contains(&queued.id))
}

fn say_landed(thread: &ThreadSnapshot, landed: &Landed, json: bool) {
    let id = &thread.meta.id;
    if json {
        let line = match landed {
            Landed::Started { seq } => json!({ "thread": id, "queued": 0, "message": seq }),
            Landed::Queued { id: queue_id, ahead } => {
                json!({ "thread": id, "queued": ahead, "message": null, "queue_id": queue_id })
            }
            Landed::Unseen { ahead } => json!({ "thread": id, "queued": ahead, "message": null }),
        };
        println!("{line}");
        return;
    }
    let name = format!("{} ({})", thread.meta.title, short_id(id));
    match landed {
        Landed::Queued { ahead, .. } | Landed::Unseen { ahead } if *ahead > 0 => {
            let other = if *ahead == 1 { "message" } else { "messages" };
            println!("Queued behind {ahead} other {other} in {name}.");
        }
        _ => println!("Sent to {name}."),
    }
}

/// When the thread already waits for an answer from you, what it asks.
async fn asking_already(client: &Client, now: &ThreadSnapshot) -> Result<Option<String>> {
    if !run::may_be_asking(now.meta.status) {
        return Ok(None);
    }
    let (_, stored) = client.subscribe(&now.meta.id, 0).await?;
    Ok(run::open_requests(&live(stored)).into_iter().next().map(|open| open.summary))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queued(id: u64, text: &str) -> QueuedMessage {
        QueuedMessage {
            id,
            text: text.into(),
            prompt: None,
            attachments: Vec::new(),
            by_octet: false,
            queued_at: None,
            wait_for_helpers: false,
            from_thread: None,
            from_title: None,
        }
    }

    #[test]
    fn the_message_in_the_queue_is_the_new_one_of_its_text() {
        let queue = [queued(1, "same"), queued(2, "other"), queued(3, "same")];
        let (at, found) = newest_of(&queue, "same", &[1, 2]).unwrap();
        assert_eq!((at, found.id), (2, 3));
        assert!(newest_of(&queue, "same", &[1, 2, 3]).is_none());
        assert!(newest_of(&queue, "missing", &[]).is_none());
    }
}
