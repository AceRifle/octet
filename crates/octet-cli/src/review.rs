//! Looking at what a thread changed and saving it with git:
//! `octet diff`, `octet commit`, `octet push`, `octet pr`, `octet merge`.

use anyhow::{bail, Result};
use clap::Subcommand;
use octet_core::paths::Paths;
use octet_core::proto::{DiffStep, DiffView};

use crate::common::find_thread;

#[derive(Subcommand)]
pub enum ReviewCommand {
    /// Show what a thread changed.
    Diff {
        /// The thread: its id (as `octet threads` shows it) or its title.
        thread: String,
        /// Only list the changed files.
        #[arg(long)]
        stat: bool,
        /// Only what changed in one step: the work on one of your messages,
        /// counting from 1 (as `--steps` lists them), or `last`.
        #[arg(long, value_name = "N", conflicts_with = "steps")]
        step: Option<String>,
        /// List the thread's steps and whether each changed anything.
        #[arg(long)]
        steps: bool,
    },
    /// Commit everything a thread changed.
    Commit {
        /// The thread: its id or its title.
        thread: String,
        /// What the commit is about.
        #[arg(short, long)]
        message: String,
    },
    /// Send a thread's branch to GitHub (or wherever the project lives).
    Push {
        /// The thread: its id or its title.
        thread: String,
    },
    /// Open a pull request for a thread's branch (needs the GitHub CLI).
    Pr {
        /// The thread: its id or its title.
        thread: String,
        /// The pull request's title (default: the thread's title).
        #[arg(long)]
        title: Option<String>,
    },
    /// Bring the work of a thread's own copy into the project folder.
    Merge {
        /// The thread: its id or its title.
        thread: String,
    },
}

pub async fn run(paths: &Paths, command: ReviewCommand) -> Result<()> {
    let (client, _) = crate::reach::connect(paths).await?;
    let threads = client.threads(true).await?;
    let id = |wanted: &str| find_thread(&threads, wanted).map(|thread| thread.meta.id.clone());
    let told = match command {
        ReviewCommand::Diff { thread, stat, step, steps } => {
            let thread = id(&thread)?;
            let mut diff = client.diff(&thread).await?;
            if steps {
                print!("{}", steps_text(&diff));
                return Ok(());
            }
            if let Some(wanted) = step {
                let step = chosen_step(&diff, &wanted)?;
                let number = step.number;
                println!("Step {number}: “{}”", step.text);
                diff = client.diff_steps(&thread, Some(step.seq), Some(step.seq)).await?;
                if diff.files.is_empty() {
                    println!("Nothing changed in step {number}.");
                    return Ok(());
                }
            }
            print!("{}", files_text(&diff));
            if !stat && !diff.patch.is_empty() {
                println!("\n{}", diff.patch);
                if diff.truncated {
                    eprintln!("(The changes are too large to show in full; this is the first part.)");
                }
            }
            return Ok(());
        }
        ReviewCommand::Commit { thread, message } => client.commit(&id(&thread)?, &message).await?,
        ReviewCommand::Push { thread } => client.push(&id(&thread)?).await?,
        ReviewCommand::Pr { thread, title } => {
            client.pull_request(&id(&thread)?, title.as_deref().unwrap_or_default()).await?
        }
        ReviewCommand::Merge { thread } => client.merge(&id(&thread)?).await?,
    };
    println!("{told}");
    Ok(())
}

/// The step `wanted` names: a number counting the user's messages from 1,
/// or `last`.
fn chosen_step(diff: &DiffView, wanted: &str) -> Result<DiffStep> {
    if diff.steps.is_empty() {
        bail!("{}", diff.no_steps.as_deref().unwrap_or("This thread has no steps to show one by one."));
    }
    let found = if wanted.trim().eq_ignore_ascii_case("last") {
        diff.steps.last()
    } else {
        let Ok(number) = wanted.trim().parse::<u32>() else {
            bail!("A step is a number counting your messages from 1, or `last`; `{wanted}` is neither.");
        };
        diff.steps.iter().find(|step| step.number == number)
    };
    match found {
        Some(step) => Ok(step.clone()),
        None => bail!(
            "This thread has no step {wanted} whose files were recorded. `octet diff <thread> --steps` lists its steps."
        ),
    }
}

/// The thread's steps, one per line: its number, when, whether anything
/// changed, and the first line of the message.
pub fn steps_text(diff: &DiffView) -> String {
    if diff.steps.is_empty() {
        return format!("{}\n", diff.no_steps.as_deref().unwrap_or("This thread has no steps yet."));
    }
    let mut out = String::new();
    for step in &diff.steps {
        let when = step.ts.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M");
        let changed = if step.changed { "changed  " } else { "no change" };
        out.push_str(&format!("  {:>3}  {when}  {changed}  {}\n", step.number, step.text));
    }
    out
}

/// The changed files, one per line, under a line saying where they are.
pub fn files_text(diff: &DiffView) -> String {
    let mut out = match &diff.branch {
        Some(branch) => format!("On the branch {branch}, in {}\n", diff.work_dir.display()),
        None => format!("In {}\n", diff.work_dir.display()),
    };
    if diff.files.is_empty() {
        out.push_str("No file has changed.\n");
    }
    for file in &diff.files {
        out.push_str(&format!("  {:<9} {}\n", file.status, file.path));
    }
    out
}
