//! Going back in a thread, and starting a new one from an earlier point:
//! `octet rewind`, `octet fork`.

use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use clap::Subcommand;
use octet_core::event::EventKind;
use octet_core::paths::Paths;
use octet_core::proto::{Notification, RewindPoint};

use crate::common::find_thread;

/// How long going back may take (the files are put back with git).
const PATIENCE: Duration = Duration::from_secs(120);

#[derive(Subcommand)]
pub enum RewindCommand {
    /// Go back in a thread: undo its last message, the answer and the changes to files.
    Rewind {
        /// The thread: its id (as `octet threads` shows it) or its title.
        thread: String,
        /// Which message to go back to, counted from the newest: 1 undoes
        /// the last message, 2 the last two, and so on.
        #[arg(long, default_value_t = 1)]
        to: usize,
        /// Undo the conversation only and leave the files as they are.
        #[arg(long)]
        keep_files: bool,
    },
    /// Start a new thread from an existing one, with its conversation and files.
    Fork {
        /// The thread: its id or its title.
        thread: String,
        /// Fork from before this message, counted from the newest (1 is the
        /// last message). Left out: from where the thread stands now.
        #[arg(long)]
        at: Option<usize>,
    },
}

/// The `number`-th newest of the messages a thread can go back to.
fn pick(points: &[RewindPoint], number: usize) -> Result<&RewindPoint> {
    if points.is_empty() {
        bail!("This thread has no message to go back to yet.");
    }
    number.checked_sub(1).and_then(|index| points.get(index)).ok_or_else(|| {
        anyhow!("This thread has {} messages to go back to; choose a number from 1 to that.", points.len())
    })
}

fn first_line(text: &str) -> &str {
    text.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default()
}

pub async fn run(paths: &Paths, command: RewindCommand) -> Result<()> {
    let (client, mut notifications) = crate::reach::connect(paths).await?;
    let threads = client.threads(true).await?;
    let id = |wanted: &str| find_thread(&threads, wanted).map(|thread| thread.meta.id.clone());
    match command {
        RewindCommand::Rewind { thread, to, keep_files } => {
            let id = id(&thread)?;
            let points = client.rewind_points(&id).await?;
            let point = pick(&points, to)?;
            // Only what happens from here on is of interest.
            client.subscribe(&id, u64::MAX).await?;
            client.rewind(&id, point.seq, !keep_files).await?;
            let outcome = async {
                loop {
                    match notifications.recv().await {
                        Some(Notification::Event { thread, event }) if thread == id => match event.kind {
                            EventKind::Rewound { to_seq, files } if to_seq == point.seq => return Ok(files),
                            EventKind::Error { message, .. } => bail!(message),
                            _ => {}
                        },
                        Some(_) => {}
                        None => match crate::reach::lost() {
                            Some(lost) => bail!(lost),
                            None => bail!("Octet's engine stopped before the thread had gone back."),
                        },
                    }
                }
            };
            let files = tokio::time::timeout(PATIENCE, outcome)
                .await
                .map_err(|_| anyhow!("The thread did not go back in time. See it with: octet threads"))??;
            println!("Went back to before: “{}”", first_line(&point.text));
            println!(
                "{}",
                match (files, keep_files) {
                    (true, _) => "The files are as they were before that message.",
                    (false, true) => "The files were left as they are.",
                    (false, false) =>
                        "The files were left as they are: they were not recorded before that message.",
                }
            );
        }
        RewindCommand::Fork { thread, at } => {
            let id = id(&thread)?;
            let seq = match at {
                Some(number) => Some(pick(&client.rewind_points(&id).await?, number)?.seq),
                None => None,
            };
            let fork = client.fork(&id, seq).await?;
            println!("{}  {}", fork.meta.id, fork.meta.title);
            if let Some(copy) = &fork.meta.workspace {
                println!("It works in its own copy of the project, on the branch {}.", copy.branch);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_counted_from_the_newest() {
        let point =
            |seq, text: &str| RewindPoint { seq, text: text.into(), ts: chrono::Utc::now(), files: true };
        let points = [point(9, "\n  newest \nmore"), point(5, "older")];
        assert_eq!(pick(&points, 1).unwrap().seq, 9);
        assert_eq!(pick(&points, 2).unwrap().seq, 5);
        assert!(pick(&points, 0).unwrap_err().to_string().contains("from 1"));
        assert!(pick(&points, 3).unwrap_err().to_string().contains("has 2 messages"));
        assert!(pick(&[], 1).unwrap_err().to_string().contains("no message"));
        assert_eq!(first_line(&points[0].text), "newest");
    }
}
