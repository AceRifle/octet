//! API-key providers: Octet's own agent loop.
//!
//! For a subscription Octet drives the vendor's program. For an API key
//! there is no such program, so Octet does the work itself: it talks to the
//! model (in the Anthropic Messages or the OpenAI Chat Completions format),
//! gives it tools to read, change and run things in the project, asks the
//! user before risky actions, and keeps the conversation. From the outside
//! it is a backend like the others: same events, same permission modes.

mod anthropic;
pub mod command;
mod compact;
mod http;
pub(crate) mod mcp;
pub mod models;
mod openai;
pub(crate) mod policy;
mod search;
mod session;
pub(crate) mod spend;
mod sse;
mod tools;
mod turn;
mod wire;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use octet_core::event::{ApprovalDecision, EventKind};
use octet_core::model::{Attachment, PermissionMode};
use tokio::sync::{mpsc, oneshot, Notify};

use crate::provider::api_provider;
use crate::{Backend, BackendOut, CompactOutcome, OutTx, SessionConfig, SteerOutcome};
use session::{Session, Told};

/// A stop signal for the turn that is running: set once, seen by everything
/// that is waiting (a request, a command, a question to the user).
#[derive(Clone, Default)]
pub struct Cancel {
    inner: Arc<CancelInner>,
}

#[derive(Default)]
struct CancelInner {
    set: AtomicBool,
    notify: Notify,
}

impl Cancel {
    pub fn cancel(&self) {
        self.inner.set.store(true, Ordering::SeqCst);
        self.inner.notify.notify_waiters();
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.set.load(Ordering::SeqCst)
    }

    /// Returns once the signal is set (at once when it already is).
    pub async fn cancelled(&self) {
        loop {
            let notified = self.inner.notify.notified();
            tokio::pin!(notified);
            // Registered before the check, so a signal in between is not missed.
            notified.as_mut().enable();
            if self.is_cancelled() {
                return;
            }
            notified.await;
        }
    }
}

/// One request to the model with no tools, its answer collected whole (no
/// piece is shown anywhere). Shared by shortening a conversation
/// (`turn::compact`) and by [`one_request`].
async fn ask_plainly(
    spec: &'static crate::provider::ApiSpec,
    client: &reqwest::Client,
    base: &str,
    key: &str,
    model: &str,
    system: &str,
    messages: &[session::Message],
) -> Result<wire::Reply, wire::Failure> {
    let ask = wire::Ask { model, effort: None, system, messages, tools: &[], anthropic_tool_search: false };
    let outgoing = wire::outgoing(spec.wire, base, key, &ask);
    http::stream(client, spec.wire, spec.name, outgoing, |_| {}).await
}

/// One question to the model of an API-key account, with no tools and
/// nothing kept: the answer's text, or `None` when it could not be had (no
/// key, the service refused, nothing came back). Neither the question, the
/// answer nor the key is written anywhere.
pub(crate) async fn one_request(
    provider: &str,
    access: &crate::ApiAccess,
    model: &str,
    system: &str,
    question: &str,
) -> Option<String> {
    let spec = api_provider(provider)?;
    if access.key.trim().is_empty() {
        return None;
    }
    let base = models::base_url(spec, access).ok()?;
    let client = http::client(&base).ok()?;
    let messages = [session::Message::user(question)];
    match ask_plainly(spec, &client, &base, &access.key, model, system, &messages).await {
        Ok(reply) if !reply.text.trim().is_empty() => Some(reply.text),
        _ => None,
    }
}

/// A text with the key taken out, should a service ever quote it back.
pub(crate) fn redact(text: &str, key: &str) -> String {
    if key.len() < 6 {
        return text.to_string();
    }
    text.replace(key, "[key]")
}

/// What the backend's handle and its worker both see.
#[derive(Default)]
struct Shared {
    state: Mutex<TurnState>,
    /// Questions waiting for the user's yes or no, by request id.
    approvals: Mutex<HashMap<String, oneshot::Sender<ApprovalDecision>>>,
}

#[derive(Default)]
struct TurnState {
    /// The stop signal of the turn that is running. `None` between turns.
    running: Option<Cancel>,
    /// Messages typed while the AI was working, for its next step, each
    /// with the files that go with it.
    steers: Vec<(String, Vec<Attachment>)>,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, TurnState> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn approvals(&self) -> MutexGuard<'_, HashMap<String, oneshot::Sender<ApprovalDecision>>> {
        self.approvals.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

enum Command {
    Send { text: String, attachments: Vec<Attachment>, cancel: Cancel },
    Compact { cancel: Cancel },
    Stop,
}

pub struct ApiBackend {
    commands: mpsc::UnboundedSender<Command>,
    shared: Arc<Shared>,
    worker: Option<tokio::task::JoinHandle<()>>,
    took_instructions: bool,
}

impl ApiBackend {
    pub async fn spawn(config: SessionConfig, out: OutTx) -> Result<Self> {
        let spec = api_provider(&config.target.provider)
            .ok_or_else(|| anyhow!("Octet has no backend for provider `{}` yet", config.target.provider))?;
        // Carry the earlier conversation on when there is one. When its
        // file has gone, a new session starts under a new name: the runner
        // sees the name change and tells the model what it has missed.
        let mut session = config
            .resume
            .as_deref()
            .and_then(|id| Session::load(&config.state_dir, id))
            .unwrap_or_else(|| Session::fresh(&config.state_dir));
        compact::repair(&mut session.messages);
        let _ = out.send(BackendOut::Event(EventKind::BackendSession {
            provider: spec.id.to_string(),
            session_id: session.id.clone(),
        }));

        let shared = Arc::new(Shared::default());
        let (commands, mut inbox) = mpsc::unbounded_channel();
        let took_instructions = config.instructions.as_deref().is_some_and(|t| !t.trim().is_empty());
        let mut worker = turn::Worker::new(config, spec, out, shared.clone(), session);
        let worker = tokio::spawn(async move {
            while let Some(command) = inbox.recv().await {
                match command {
                    Command::Send { text, attachments, cancel } => {
                        worker.turn(text, attachments, cancel).await
                    }
                    Command::Compact { cancel } => worker.compact_now(cancel).await,
                    Command::Stop => break,
                }
            }
            worker.close().await;
        });
        Ok(Self { commands, shared, worker: Some(worker), took_instructions })
    }
}

#[async_trait]
impl Backend for ApiBackend {
    fn takes_instructions(&self) -> bool {
        self.took_instructions
    }

    async fn send(&mut self, text: &str, attachments: &[Attachment]) -> Result<()> {
        // The stop signal exists from this moment, so a stop that comes
        // before the worker has picked the message up still counts.
        let cancel = Cancel::default();
        self.shared.state().running = Some(cancel.clone());
        self.commands
            .send(Command::Send { text: text.to_string(), attachments: attachments.to_vec(), cancel })
            .map_err(|_| anyhow!("the session has ended"))
    }

    async fn steer(&mut self, text: &str, attachments: &[Attachment]) -> Result<SteerOutcome> {
        let mut state = self.shared.state();
        if state.running.is_none() {
            // The turn has just ended: the caller sends it as the next one.
            return Ok(SteerOutcome::Unsupported);
        }
        state.steers.push((text.to_string(), attachments.to_vec()));
        Ok(SteerOutcome::Injected)
    }

    async fn compact(&mut self) -> Result<CompactOutcome> {
        let cancel = Cancel::default();
        self.shared.state().running = Some(cancel.clone());
        self.commands.send(Command::Compact { cancel }).map_err(|_| anyhow!("the session has ended"))?;
        Ok(CompactOutcome::Started)
    }

    async fn interrupt(&mut self) -> Result<()> {
        if let Some(cancel) = &self.shared.state().running {
            cancel.cancel();
        }
        Ok(())
    }

    async fn approve(&mut self, approval_id: &str, decision: ApprovalDecision) -> Result<()> {
        let waiting = self
            .shared
            .approvals()
            .remove(approval_id)
            .ok_or_else(|| anyhow!("that request is no longer waiting"))?;
        let _ = waiting.send(decision);
        Ok(())
    }

    async fn shutdown(&mut self) {
        if let Some(cancel) = &self.shared.state().running {
            cancel.cancel();
        }
        let _ = self.commands.send(Command::Stop);
        if let Some(mut worker) = self.worker.take() {
            // It stops what it is doing (a running command included) and
            // leaves; one that does not is cut off.
            if tokio::time::timeout(Duration::from_secs(15), &mut worker).await.is_err() {
                worker.abort();
            }
        }
    }

    async fn force_kill(&mut self) {
        if let Some(cancel) = &self.shared.state().running {
            cancel.cancel();
        }
        let _ = self.commands.send(Command::Stop);
        if let Some(worker) = self.worker.take() {
            worker.abort();
        }
    }
}

impl Drop for ApiBackend {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            worker.abort();
        }
    }
}

/// What the permission mode means for the model, in a sentence or two.
/// `held`: the system holds the commands it runs to the project.
fn mode_sentence(mode: PermissionMode, read_only: bool, held: bool) -> String {
    let rule = mode_rule(mode, read_only);
    if !held {
        return rule.to_string();
    }
    let walls = if read_only || mode == PermissionMode::Plan {
        "The commands you run can read anything, but the system does not let them change any file."
    } else if mode == PermissionMode::FullAuto {
        "The system holds the commands you run to the project folder: they can read anything, but change \
         files only inside it."
    } else {
        "The system holds the commands you run to the project folder: they can read anything, but change \
         files only inside it. A command that has to change something elsewhere needs allow_outside_writes, \
         which the user is asked about."
    };
    format!("{rule} {walls}")
}

fn mode_rule(mode: PermissionMode, read_only: bool) -> &'static str {
    if read_only {
        return "This session is read-only: you can look at anything in the project and run commands that \
                only look, but you cannot change files.";
    }
    match mode {
        PermissionMode::Ask => {
            "The user is asked before you change a file or run a command, so make each request easy to judge."
        }
        PermissionMode::AcceptEdits => {
            "You may change files inside the project without asking; the user is asked before a command runs."
        }
        PermissionMode::Plan => {
            "You are in plan mode: look, then present a plan; you cannot change anything yet."
        }
        PermissionMode::FullAuto => {
            "You may change files inside the project and run commands without asking. Nothing outside the \
             project folder can be changed."
        }
    }
}

/// The things that can change while a session lives, as they are now.
pub(crate) fn told_now(config: &SessionConfig) -> Told {
    let mode = serde_json::to_value(config.permission).ok();
    Told {
        mode: mode.as_ref().and_then(|mode| mode.as_str()).unwrap_or_default().to_string(),
        read_only: config.read_only,
        date: chrono::Local::now().format("%Y-%m-%d").to_string(),
    }
}

/// How the model is told them: in the conversation, in front of the user's
/// message, whenever they are not what it was last told.
pub(crate) fn told_note(config: &SessionConfig, told: &Told) -> String {
    let rule = mode_sentence(config.permission, config.read_only, config.confine.is_some());
    format!("[Octet] Today is {}. {rule}", told.date)
}

/// Octet's own instructions for a model it talks to directly. Short and the
/// same for every vendor. (House rules, project notes and skills arrive in
/// front of the first user message, from the runner; they are not repeated.)
///
/// The same text for as long as a session lives, whatever the mode or the
/// day: a service bills what repeats from request to request at a much
/// lower rate, and one changed word here would make it all new. What can
/// change is told in the conversation instead (`told_note`).
pub(crate) fn system_prompt(config: &SessionConfig) -> String {
    let os = match std::env::consts::OS {
        "windows" => "Windows",
        "macos" => "macOS",
        "linux" => "Linux",
        other => other,
    };
    let mut prompt = format!(
        "You are Octet, a coding agent. You work in the user's project through the tools you are given: \
         you read, search and change files and run commands there, and you report back in plain language.\n\n\
         Working folder: {cwd}\n\
         Operating system: {os}\n\
         Shell used by run_command: {shell}\n\n\
         How to work:\n\
         - Look before you change: read the files involved, and prefer edit_file over rewriting a whole file.\n\
         - Paths are relative to the working folder unless they are absolute.\n\
         - After a change, check it when there is a quick way to (build, tests, a second look).\n\
         - When a tool call is declined or refused, do not try to reach the same end another way; say what \
         you wanted to do and why.\n\
         - Do only what was asked. Be concise: say what you did and what the user needs to know, without \
         preamble.\n\
         - A message that begins with [Octet] comes from Octet, not from the user: it tells you the date \
         and what you may do without asking, and the latest one counts.",
        cwd = config.cwd.display(),
        shell = command::shell_name(),
    );
    if let Some(text) = config.instructions.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        prompt.push_str("\n\n");
        prompt.push_str(text);
    }
    prompt
}

#[cfg(test)]
mod tests {
    use super::*;
    use octet_core::model::Target;

    fn config(permission: PermissionMode, read_only: bool) -> SessionConfig {
        SessionConfig {
            cwd: "/work/project".into(),
            target: Target::new("openai-api", "gpt-5"),
            permission,
            resume: None,
            profile_dir: None,
            read_only,
            tools: None,
            api: None,
            state_dir: "/state".into(),
            temp_root: None,
            mcp_servers: Vec::new(),
            mcp_launcher: None,
            confine: None,
            guard: None,
            fork: None,
            last_answer: None,
            instructions: None,
            extra_dirs: Vec::new(),
            omit_entrypoint: false,
            auto_compact_percent: None,
            fast_steer: false,
            tool_search_api: false,
            claude_tool_search: false,
            mcp_tool_gateway: false,
        }
    }

    const MODES: [PermissionMode; 4] =
        [PermissionMode::Ask, PermissionMode::AcceptEdits, PermissionMode::Plan, PermissionMode::FullAuto];

    #[test]
    fn the_system_prompt_is_short_and_says_where_and_how() {
        let prompt = system_prompt(&config(PermissionMode::Plan, false));
        assert!(prompt.starts_with("You are Octet, a coding agent."));
        assert!(prompt.contains("Working folder: /work/project"));
        assert!(prompt.contains("Shell used by run_command"));
        assert!(prompt.split_whitespace().count() < 250, "{} words", prompt.split_whitespace().count());
    }

    #[test]
    fn the_system_prompt_is_the_same_whatever_the_mode() {
        let first = system_prompt(&config(PermissionMode::Ask, false));
        for mode in MODES {
            for read_only in [false, true] {
                assert_eq!(system_prompt(&config(mode, read_only)), first, "{mode:?}, read-only {read_only}");
            }
        }
        // Nothing of the day or of a mode is in it.
        let today = chrono::Local::now().format("%Y").to_string();
        assert!(!first.contains(&today) && !first.contains("plan mode") && !first.contains("read-only"));
    }

    #[test]
    fn what_changes_is_told_in_the_conversation() {
        let plan = config(PermissionMode::Plan, false);
        let told = told_now(&plan);
        assert_eq!((told.mode.as_str(), told.read_only), ("plan", false));
        assert_eq!(
            told_note(&plan, &Told { date: "2026-11-16".into(), ..told.clone() }),
            "[Octet] Today is 2026-11-16. You are in plan mode: look, then present a plan; you cannot change \
             anything yet."
        );
        // Every mode, and read-only, is a different thing to have been told.
        let mut seen = vec![told];
        for (mode, read_only) in [
            (PermissionMode::Ask, false),
            (PermissionMode::AcceptEdits, false),
            (PermissionMode::FullAuto, false),
            (PermissionMode::Plan, true),
        ] {
            let told = told_now(&config(mode, read_only));
            assert!(!seen.contains(&told), "{mode:?}");
            seen.push(told);
        }
    }

    #[test]
    fn a_key_never_survives_in_a_message() {
        assert_eq!(redact("bad key sk-secret-123 given", "sk-secret-123"), "bad key [key] given");
        assert_eq!(redact("nothing here", "sk-secret-123"), "nothing here");
    }

    #[tokio::test]
    async fn a_stop_signal_reaches_those_already_waiting_and_those_who_come_later() {
        let cancel = Cancel::default();
        let waiting = tokio::spawn({
            let cancel = cancel.clone();
            async move { cancel.cancelled().await }
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!cancel.is_cancelled());
        cancel.cancel();
        tokio::time::timeout(Duration::from_secs(5), waiting).await.unwrap().unwrap();
        tokio::time::timeout(Duration::from_secs(5), cancel.cancelled()).await.unwrap();
    }

    #[test]
    fn system_prompt_appends_trimmed_instructions_when_present() {
        let mut cfg = config(PermissionMode::Ask, false);
        let base = system_prompt(&cfg);

        cfg.instructions = Some("   ".into());
        assert_eq!(system_prompt(&cfg), base);

        cfg.instructions = Some("  Be brief. ".into());
        assert_eq!(system_prompt(&cfg), format!("{base}\n\nBe brief."));
    }
}
