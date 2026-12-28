//! `octet run`: one task, no interactive screen. For scripts and servers.
//!
//! The wait for a message's own turn and what is shown of it are shared
//! with `octet send` (see [`follow`]).

use std::io::{IsTerminal, Read, Write};
use std::path::PathBuf;

use anyhow::{anyhow, bail, Result};
use clap::Args;
use octet_core::event::{live, question_title, tool_summary, ApprovalDecision, Event, EventKind, StopReason};
use octet_core::model::{Isolation, PermissionMode, ThreadStatus, WaitReason, Waiting};
use octet_core::paths::Paths;
use octet_core::proto::Notification;
use octet_engine::{Client, NewThread, Notifications};

use crate::common::{find_account, find_thread, resolve_target, short_id};

#[derive(Args)]
pub struct RunArgs {
    /// What you want done. Read from standard input when left out.
    prompt: Vec<String>,
    /// Model to use, e.g. "sonnet high" or "codex gpt-6.1-sol".
    #[arg(short, long)]
    model: Option<String>,
    /// Service to use: any one you have connected. `octet account list` and
    /// `octet models` show their names.
    #[arg(long)]
    provider: Option<String>,
    /// Account to use (its name or id).
    #[arg(long)]
    account: Option<String>,
    /// Model Profile to follow instead of one model: the thread works down
    /// the profile's list as usage runs out.
    #[arg(long, conflicts_with_all = ["model", "provider", "account"])]
    profile: Option<String>,
    /// How much the AI may do unasked: ask, accept_edits, plan, full_auto.
    #[arg(long)]
    permission: Option<String>,
    /// Where the thread works: `folder` (the project folder itself), `copy`
    /// (its own copy of the project, on its own branch) or `auto` (a copy
    /// when another thread is working in the folder; the default).
    #[arg(long)]
    isolation: Option<String>,
    /// Continue an existing thread instead of starting a new one.
    #[arg(short, long)]
    thread: Option<String>,
    /// Project folder to work in (default: the current folder).
    #[arg(long)]
    cwd: Option<PathBuf>,
    /// Print every event as a line of JSON instead of plain text.
    #[arg(long)]
    json: bool,
    /// A file to send along with the task: a picture, a log, a document.
    /// Can be given several times.
    #[arg(long = "attach", value_name = "FILE")]
    attach: Vec<PathBuf>,
}

/// Exit code: 0 finished, 1 failed, 3 Octet is waiting to carry on by
/// itself (a limit, a busy service, a lost connection), 130 interrupted.
pub async fn run(paths: &Paths, args: RunArgs) -> Result<u8> {
    let prompt = message_text(
        &args.prompt,
        false,
        "Say what you want done, e.g.: octet run \"fix the failing test\"",
    )?;
    let mut attachments = whole_paths(&args.attach)?;
    let permission = match &args.permission {
        Some(text) => Some(PermissionMode::parse(text).ok_or_else(|| {
            anyhow!("Unknown permission `{text}`. Use ask, accept_edits, plan or full_auto.")
        })?),
        None => None,
    };
    let isolation = match &args.isolation {
        Some(text) => Some(
            Isolation::parse(text)
                .ok_or_else(|| anyhow!("Unknown isolation `{text}`. Use auto, folder or copy."))?,
        ),
        None => None,
    };

    let (client, mut notifications) = crate::reach::connect(paths).await?;
    if client.accounts().await?.is_empty() {
        bail!(
            "No account is connected yet. Add one{} with: octet account add claude   (or: octet account add codex)",
            crate::reach::there()
        );
    }
    attachments = files_there(&client, attachments).await?;
    let wants_target = args.model.is_some() || args.provider.is_some();
    let target = if wants_target {
        let catalog = client.catalog(false).await?;
        Some(resolve_target(&catalog, args.provider.as_deref(), args.model.as_deref().unwrap_or(""))?)
    } else {
        None
    };
    let account = match &args.account {
        Some(wanted) => Some(find_account(&client.accounts().await?, wanted)?.id.clone()),
        None => None,
    };

    let thread = match &args.thread {
        Some(wanted) => {
            let id = find_thread(&client.threads(true).await?, wanted)?.meta.id.clone();
            if let Some(target) = target {
                client.set_target(&id, target).await?;
            }
            if let Some(account) = account {
                client.set_account(&id, Some(account)).await?;
            }
            if let Some(mode) = permission {
                client.set_permission(&id, mode).await?;
            }
            if let Some(profile) = &args.profile {
                client.set_profile(&id, profile).await?;
            }
            if let Some(isolation) = isolation {
                client.set_isolation(&id, isolation).await?;
            }
            id
        }
        None => {
            let cwd = crate::reach::folder(args.cwd)?;
            // Nobody is there to answer questions, so edits go through by
            // default; anything riskier is refused unless full_auto is asked for.
            let mode = permission.unwrap_or(PermissionMode::AcceptEdits);
            let new = NewThread {
                project_dir: cwd,
                target,
                account,
                permission: Some(mode),
                profile: args.profile.clone(),
                isolation,
            };
            client.start_thread(new).await?.meta.id
        }
    };

    // Only what happens from here on is of interest.
    client.subscribe(&thread, u64::MAX).await?;
    client.send_with(&thread, &prompt, &attachments).await?;
    eprintln!("thread {}", short_id(&thread));

    let how = Follow { json: args.json, tag: false, questions: Questions::Refuse, skip: 0 };
    let ended = follow(&client, &mut notifications, &thread, &prompt, &how).await?;
    Ok(exit_code(&ended))
}

/// The message given on the command line, or read from standard input
/// when there is none (or, with `dash`, when it is `-`). `hint` is what to
/// say at a terminal with nothing given.
pub(crate) fn message_text(words: &[String], dash: bool, hint: &str) -> Result<String> {
    let mut text = words.join(" ");
    let from_input = text.trim().is_empty() || (dash && text.trim() == "-");
    if from_input {
        if std::io::stdin().is_terminal() {
            bail!("{hint}");
        }
        text.clear();
        std::io::stdin().read_to_string(&mut text)?;
    }
    let text = text.trim().to_string();
    if text.is_empty() {
        bail!("There is nothing to send.");
    }
    Ok(text)
}

/// Where each file to attach is, in full. The engine is told that.
pub(crate) fn whole_paths(files: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut whole_ones = Vec::new();
    for file in files {
        let whole = std::path::absolute(file)
            .map_err(|err| anyhow!("Octet cannot tell where {} is: {err}", file.display()))?;
        if !whole.is_file() {
            bail!("There is no file at {}, so it cannot be attached.", whole.display());
        }
        whole_ones.push(whole);
    }
    Ok(whole_ones)
}

/// With `--on`, a file of this computer goes to the other one first, and
/// is attached there as the file it became there.
pub(crate) async fn files_there(client: &Client, files: Vec<PathBuf>) -> Result<Vec<PathBuf>> {
    let Some(name) = crate::reach::machine() else { return Ok(files) };
    let mut there = Vec::with_capacity(files.len());
    for file in &files {
        there.push(crate::reach::send_file(client, &name, file).await?);
    }
    Ok(there)
}

/// What is done with a question the AI asks while it is being followed.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Questions {
    /// `octet run`: nobody is there to answer, so it is answered no (a
    /// sub-agent's too), and Ctrl+C stops the thread.
    Refuse,
    /// `octet send`: it is left open for a window to answer, and the wait
    /// ends there; Ctrl+C only ends the wait.
    Leave,
}

pub(crate) struct Follow {
    /// Print every event as a line of JSON.
    pub json: bool,
    /// Each JSON line carries the thread's id (`"thread"`).
    pub tag: bool,
    pub questions: Questions,
    /// Messages of the same text that were in the thread's queue ahead of
    /// this one: their turns are passed over.
    pub skip: usize,
}

/// How following a message's turn ended.
pub(crate) enum Ended {
    /// Its turn ended, and what the thread waits for before Octet carries
    /// on with it by itself, if it does.
    Turn(StopReason, Option<Waiting>),
    /// The AI (or a sub-agent of the thread) waits for an answer from you.
    Asked,
    /// Ctrl+C ended the wait; the thread carries on.
    Left,
}

/// Wait for the turn of `prompt` in `thread` (already subscribed to, from
/// before the message was sent) and show it as it goes.
pub(crate) async fn follow(
    client: &Client,
    notifications: &mut Notifications,
    thread: &str,
    prompt: &str,
    how: &Follow,
) -> Result<Ended> {
    let mut printer = Printer {
        json: how.json,
        thread: how.tag.then(|| thread.to_string()),
        questions: how.questions,
        mid_line: false,
        streamed: false,
    };
    let leave = how.questions == Questions::Leave;
    let mut skip = how.skip;
    let mut ours = false;
    // What the thread waits for before Octet carries on with it by itself,
    // as the engine said last (it says so before the turn's end arrives).
    let mut waiting = None;
    // Sub-agents the AI started for this task. Nobody is there to answer
    // their questions either.
    let mut children: Vec<String> = Vec::new();
    crate::ctrl_c::heed();
    let stop = loop {
        let notification = tokio::select! {
            notification = notifications.recv() => notification,
            _ = tokio::signal::ctrl_c() => {
                if leave {
                    printer.end_line();
                    return Ok(Ended::Left);
                }
                let _ = client.interrupt(thread).await;
                continue;
            }
        };
        let Some(notification) = notification else {
            if let Some(lost) = crate::reach::lost() {
                printer.end_line();
                bail!(lost);
            }
            bail!("Octet's engine stopped. The thread keeps working; see it with: octet threads");
        };
        let (from, event) = match notification {
            Notification::Event { thread: from, event } => (from, event),
            Notification::Thread(snapshot) if snapshot.meta.id == thread => {
                waiting = snapshot.meta.waiting;
                continue;
            }
            Notification::Thread(child)
                if child.meta.parent.as_deref() == Some(thread) && !children.contains(&child.meta.id) =>
            {
                children.push(child.meta.id.clone());
                let (_, stored) = client.subscribe(&child.meta.id, 0).await?;
                // (What a thread went back on no longer counts.)
                let open = open_requests(&live(stored));
                if leave {
                    if let Some(open) = open.first() {
                        printer.end_line();
                        printer.asked(Some(&child.meta.title), &open.summary);
                        return Ok(Ended::Asked);
                    }
                    continue;
                }
                for open in open {
                    refuse(client, &child.meta.id, &open).await?;
                }
                continue;
            }
            _ => continue,
        };
        if children.contains(&from) {
            if let Some(open) = Open::asked(&event.kind) {
                let summary = &open.summary;
                printer.end_line();
                if leave {
                    let title = client
                        .threads(true)
                        .await
                        .ok()
                        .and_then(|all| all.into_iter().find(|t| t.meta.id == from))
                        .map(|t| t.meta.title);
                    printer.asked(Some(title.as_deref().unwrap_or("a sub-agent")), summary);
                    return Ok(Ended::Asked);
                }
                eprintln!("✗ refused for a sub-agent (nobody to ask): {summary}");
                refuse(client, &from, &open).await?;
            }
            continue;
        }
        if from != thread {
            continue;
        }
        // The thread may still be busy with earlier messages; ours starts
        // when it shows up in the conversation.
        if let EventKind::UserMessage { text, .. } = &event.kind {
            if text == prompt && !ours {
                if skip > 0 {
                    skip -= 1;
                } else {
                    ours = true;
                }
            }
        }
        if !ours {
            // An earlier turn that waits for an answer holds this message up.
            if let (true, Some(open)) = (leave, Open::asked(&event.kind)) {
                printer.asked(None, &open.summary);
                return Ok(Ended::Asked);
            }
            continue;
        }
        printer.show(&event);
        match &event.kind {
            EventKind::ApprovalRequest { .. } | EventKind::QuestionRequest { .. } => {
                if leave {
                    printer.end_line();
                    return Ok(Ended::Asked);
                }
                if let Some(open) = Open::asked(&event.kind) {
                    refuse(client, thread, &open).await?;
                }
            }
            EventKind::TurnCompleted { stop, .. } => break *stop,
            _ => {}
        }
    };
    printer.end_line();
    Ok(Ended::Turn(stop, waiting))
}

/// The exit code for how following ended: 0 finished, 1 failed, 2 the AI
/// waits for an answer from you, 3 Octet is waiting to carry on by itself,
/// 130 stopped. What the thread waits for is said on standard error.
pub(crate) fn exit_code(ended: &Ended) -> u8 {
    match ended {
        Ended::Turn(StopReason::Completed, _) => 0,
        Ended::Turn(StopReason::Failed, Some(waiting)) => {
            eprintln!("{}", waiting.message);
            if waiting.reason == WaitReason::SignedOut {
                eprintln!("Octet is waiting for you to sign in again. See it with: octet threads");
            } else {
                eprintln!(
                    "Octet is waiting to carry on. See it with: octet threads   (or carry on now in the thread: \
                     /continue)"
                );
            }
            3
        }
        Ended::Turn(StopReason::Failed, None) => 1,
        Ended::Asked => 2,
        Ended::Turn(StopReason::Interrupted, _) | Ended::Left => 130,
    }
}

/// The word for an outcome in `--json` output.
pub(crate) fn outcome_word(ended: &Ended) -> &'static str {
    match ended {
        Ended::Turn(StopReason::Completed, _) => "completed",
        Ended::Turn(StopReason::Failed, Some(_)) => "waiting_to_carry_on",
        Ended::Turn(StopReason::Failed, None) => "failed",
        Ended::Asked => "waiting_for_you",
        Ended::Turn(StopReason::Interrupted, _) => "stopped",
        Ended::Left => "left",
    }
}

/// Nobody is there to answer: a permission request is declined, a
/// question with choices closed without an answer.
async fn refuse(client: &Client, thread: &str, open: &Open) -> Result<()> {
    if open.question {
        client.answer(thread, &open.id, Vec::new(), true).await
    } else {
        client.approve(thread, &open.id, ApprovalDecision::Deny).await
    }
}

/// Something the AI waits on the person for: a permission request, or a
/// question with choices.
#[derive(Debug, PartialEq)]
pub(crate) struct Open {
    pub id: String,
    /// What is asked, in one line.
    pub summary: String,
    pub question: bool,
}

impl Open {
    /// What `kind` asks the person, if it asks anything.
    fn asked(kind: &EventKind) -> Option<Open> {
        match kind {
            EventKind::ApprovalRequest { id, summary, .. } => {
                Some(Open { id: id.clone(), summary: summary.clone(), question: false })
            }
            EventKind::QuestionRequest { id, questions } => {
                Some(Open { id: id.clone(), summary: question_title(questions), question: true })
            }
            _ => None,
        }
    }
}

/// The permission requests and questions in `events` that nobody has
/// answered yet.
pub(crate) fn open_requests(events: &[Event]) -> Vec<Open> {
    let mut open: Vec<Open> = Vec::new();
    for event in events {
        match &event.kind {
            EventKind::ApprovalResolved { id, .. } | EventKind::QuestionResolved { id, .. } => {
                open.retain(|waiting| &waiting.id != id)
            }
            EventKind::TurnCompleted { .. } => open.clear(),
            kind => open.extend(Open::asked(kind)),
        }
    }
    open
}

/// Whether a thread in this state may be holding a question open.
pub(crate) fn may_be_asking(status: ThreadStatus) -> bool {
    status == ThreadStatus::WaitingApproval
}

struct Printer {
    json: bool,
    /// The thread's id, put into every JSON line (`octet send`).
    thread: Option<String>,
    questions: Questions,
    /// Streamed text has been written without a final line break.
    mid_line: bool,
    /// The answer being written has already been shown piece by piece.
    streamed: bool,
}

impl Printer {
    fn show(&mut self, event: &Event) {
        if self.json {
            if !event.kind.is_ephemeral() {
                println!("{}", json_line(event, self.thread.as_deref()));
            }
            return;
        }
        match &event.kind {
            EventKind::AssistantDelta { text } => {
                print!("{text}");
                let _ = std::io::stdout().flush();
                self.mid_line = !text.ends_with('\n');
                self.streamed = true;
            }
            EventKind::AssistantMessage { text } => {
                if self.streamed {
                    self.end_line();
                    self.streamed = false;
                } else {
                    println!("{text}");
                }
            }
            EventKind::ToolCall { name, input, .. } => {
                self.end_line();
                eprintln!("• {}", tool_summary(name, input));
            }
            EventKind::ApprovalRequest { summary, .. } => {
                self.end_line();
                match self.questions {
                    Questions::Refuse => eprintln!(
                        "✗ refused (nobody to ask): {summary}. Use --permission full_auto to allow it."
                    ),
                    Questions::Leave => self.asked(None, summary),
                }
            }
            EventKind::QuestionRequest { questions, .. } => {
                self.end_line();
                let title = question_title(questions);
                match self.questions {
                    Questions::Refuse => {
                        eprintln!("✗ closed without an answer (nobody to ask): {title}. The AI goes on by its own judgement.")
                    }
                    Questions::Leave => self.asked(None, &title),
                }
            }
            EventKind::Error { message, .. } => {
                self.end_line();
                eprintln!("error: {message}");
            }
            // For example: the account ran out and another one took over.
            // (And how the thread runs here: a terminal has no place aside for it.)
            EventKind::Info { text } | EventKind::Note { text } => {
                self.end_line();
                eprintln!("· {text}");
            }
            _ => {}
        }
    }

    /// Say on standard error what the AI asks (`who`: a sub-agent of the
    /// thread, by its title), and where it can be answered.
    fn asked(&self, who: Option<&str>, summary: &str) {
        match who {
            Some(who) => eprintln!("? {who} asks: {summary}"),
            None => eprintln!("? The AI asks: {summary}"),
        }
        eprintln!("It waits for your answer: give it in Octet's window or in the thread's screen (octet).");
    }

    fn end_line(&mut self) {
        if self.mid_line {
            println!();
            self.mid_line = false;
        }
    }
}

/// An event as a line of JSON, with the thread's id when one is given.
pub(crate) fn json_line(event: &Event, thread: Option<&str>) -> String {
    let Some(thread) = thread else { return serde_json::to_string(event).unwrap_or_default() };
    let mut value = serde_json::to_value(event).unwrap_or_default();
    if let Some(object) = value.as_object_mut() {
        object.insert("thread".into(), thread.into());
    }
    value.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_json_line_carries_the_thread_only_when_asked() {
        let event = Event::ephemeral(EventKind::Info { text: "hi".into() });
        let plain: serde_json::Value = serde_json::from_str(&json_line(&event, None)).unwrap();
        assert!(plain.get("thread").is_none(), "{plain}");
        let tagged: serde_json::Value = serde_json::from_str(&json_line(&event, Some("t-1"))).unwrap();
        assert_eq!(tagged["thread"], "t-1");
        assert_eq!(tagged["kind"], plain["kind"]);
    }

    #[test]
    fn a_question_with_choices_waits_like_a_permission_request() {
        let at = |seq, kind| Event { seq: Some(seq), ts: chrono::Utc::now(), kind };
        let question: Vec<octet_core::event::Question> = serde_json::from_value(serde_json::json!([
            { "id": "q1", "header": "Database", "question": "Which one?", "options": [], "multiple": false, "other": true }
        ]))
        .unwrap();
        let asked = |id: &str| EventKind::QuestionRequest { id: id.into(), questions: question.clone() };
        let events = [
            at(0, asked("q-1")),
            at(
                1,
                EventKind::ApprovalRequest {
                    id: "p".into(),
                    tool: "Bash".into(),
                    summary: "ls".into(),
                    detail: serde_json::Value::Null,
                },
            ),
            at(2, asked("q-2")),
            at(3, EventKind::QuestionResolved { id: "q-1".into(), answers: Vec::new(), dismissed: true }),
        ];
        assert_eq!(
            open_requests(&events),
            [
                Open { id: "p".into(), summary: "ls".into(), question: false },
                Open { id: "q-2".into(), summary: "Database".into(), question: true },
            ]
        );
        let ended = [
            at(0, asked("q-1")),
            at(1, EventKind::TurnCompleted { stop: StopReason::Interrupted, usage: None }),
        ];
        assert!(open_requests(&ended).is_empty());
    }

    #[test]
    fn each_ending_has_its_exit_code_and_word() {
        let waiting = Waiting {
            reason: octet_core::model::WaitReason::Overloaded,
            until: None,
            since: chrono::Utc::now(),
            attempt: 1,
            message: "busy".into(),
            auto_continue: true,
        };
        let cases = [
            (Ended::Turn(StopReason::Completed, None), 0, "completed"),
            (Ended::Turn(StopReason::Failed, None), 1, "failed"),
            (Ended::Asked, 2, "waiting_for_you"),
            (Ended::Turn(StopReason::Failed, Some(waiting)), 3, "waiting_to_carry_on"),
            (Ended::Turn(StopReason::Interrupted, None), 130, "stopped"),
        ];
        for (ended, code, word) in cases {
            assert_eq!(exit_code(&ended), code);
            assert_eq!(outcome_word(&ended), word);
        }
    }
}
