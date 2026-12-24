//! Antigravity adapter: the old way of running it.
//!
//! Antigravity is driven through the shared ACP adapter (`agy acp`) where
//! its program has that mode ([`spawn`]). This adapter is what is left for
//! an `agy` without it, or when its ACP start fails: Google's official
//! `agy` CLI in its headless mode, prompts going in as JSON lines on its
//! standard input and its work coming back as JSON lines (`init`,
//! `step_update`, `result`). See `docs/protocols.md`.
//!
//! Run this way three things work differently from the other providers,
//! because the CLI offers no way to do them from outside:
//!
//! - It cannot ask for permission through Octet. Whatever would need a yes is
//!   skipped by the CLI itself, so the permission mode decides up front how
//!   much it may do.
//! - It cannot take a message in the middle of a turn. A steered message
//!   stops the turn and is sent as the next one.
//! - Stopping a turn means stopping the program; the conversation is picked
//!   up again by its id at the next message.
//!
//! Nor can it be given tool servers (so no skills, sub-agents or browser),
//! and Octet's guard does not reach it.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use async_trait::async_trait;
use octet_core::event::{ApprovalDecision, ErrorKind, EventKind, StopReason, Usage};
use octet_core::model::{Attachment, ModelInfo, PermissionMode};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin};

use crate::acp::{split_level, LEVELS};
use crate::process::{find_program, provider_env, Program};
use crate::provider::ANTIGRAVITY;
use crate::{
    collect_stderr, looks_like_limit, stderr_text, Backend, BackendOut, OutTx, SessionConfig, SteerOutcome,
};

/// The model entry that leaves the choice to Antigravity itself.
pub const DEFAULT_MODEL: &str = "default";
const SIGN_IN_AGAIN: &str = "Antigravity is not signed in on this computer. Sign in again in Settings → \
     Accounts, or in a terminal with: octet account add antigravity";
/// What a thread over ACP says when Antigravity is not signed in. Octet
/// starts no sign-in of its own there: the app's sign-in (Settings →
/// Accounts) runs Antigravity's own, as when the account was added.
pub const SIGN_IN_WITH_ITS_PROGRAM: &str = "Antigravity is not signed in on this computer. Sign in again \
     in Settings → Accounts, or in a terminal with: octet account add antigravity. Then send your message \
     again.";
/// Shown at the start of a thread whose permission mode lets Antigravity
/// change nothing that needs an OK. (The screens know the older texts of
/// this note by its first sentence.)
const NO_QUESTIONS: &str = "Antigravity cannot ask for your OK through Octet. In this permission mode it \
     skips anything that would need one. Choose the permission mode accept-edits or full-auto to let it \
     change files.";

pub struct AntigravityBackend {
    config: SessionConfig,
    out: OutTx,
    /// The conversation, once the CLI has named it.
    conversation: Arc<Mutex<Option<String>>>,
    /// What every start of the CLI is given for the thread's model.
    model: ModelArgs,
    process: Process,
}

/// `--model` and `--effort` for the thread's model, worked out once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ModelArgs {
    model: Option<String>,
    effort: Option<String>,
}

impl ModelArgs {
    /// The CLI takes one of the variants `agy models` lists
    /// (`gemini-4-neon-high`): the thread's family with its effort, else
    /// the family's highest level ([`old_way_model`]). Without a model of
    /// its own the thread gives its effort alone.
    async fn of(config: &SessionConfig) -> Self {
        let effort = config.target.effort.as_deref();
        if config.target.model == DEFAULT_MODEL {
            return Self { model: None, effort: effort.map(str::to_string) };
        }
        let variants = match tokio::time::timeout(Duration::from_secs(45), ask_models()).await {
            Ok(Ok(ModelsSaid::Listed(text))) => listed(&text).into_iter().map(|entry| entry.id).collect(),
            _ => Vec::new(),
        };
        let (model, keeps_effort) = old_way_model(&config.target.model, effort, &variants);
        Self { model: Some(model), effort: effort.filter(|_| keeps_effort).map(str::to_string) }
    }
}

/// One run of the CLI. A stopped turn ends it; the next message starts a new
/// one that continues the same conversation.
struct Process {
    child: Child,
    job: Option<crate::process::ChildJob>,
    /// `None` once given up at the stop, which is what ends its input.
    stdin: Option<ChildStdin>,
    shared: Arc<Mutex<Shared>>,
    stderr: Arc<Mutex<VecDeque<String>>>,
}

#[derive(Default)]
struct Shared {
    /// A message was sent and its `result` has not arrived yet.
    turn_open: bool,
    interrupted: bool,
    /// Stopped on purpose: the next message starts the CLI again.
    stopped: bool,
    /// The program was stopped and did not go away in time: it has been
    /// reported as stopped, and anything it still prints is ignored.
    abandoned: bool,
}

/// How long a stopped program gets to go away before it is given up on.
const STOP_GRACE: Duration = Duration::from_secs(3);

pub(crate) fn program() -> Result<Program> {
    find_program(&ANTIGRAVITY)
}

/// A command for the program, with what its row says about its environment.
fn command() -> Result<tokio::process::Command> {
    let mut cmd = program()?.command();
    provider_env(&mut cmd, &ANTIGRAVITY);
    Ok(cmd)
}

/// Start a thread's Antigravity: over ACP when its program has that mode,
/// the old way (this adapter) when it has not or when the ACP start fails;
/// never because of a model's name (a model the session does not offer
/// fails the turn with one sentence, over ACP). The first time a thread
/// runs the old way it is told so in one note, and why.
pub async fn spawn(mut config: SessionConfig, out: OutTx) -> Result<Box<dyn Backend>> {
    let spec = &ANTIGRAVITY;
    // The conversation kept for the thread, and which way made it.
    let kept = config.resume.take().map(|id| Kept::of(&id));
    let why = match crate::acp::has_acp(spec).await {
        Ok(true) => {
            // What the ACP start says goes to the thread only once it is
            // certain the thread runs that way.
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let mut acp = config.clone();
            acp.resume = kept.as_ref().and_then(Kept::over_acp).map(str::to_string);
            match crate::acp::AcpBackend::spawn(spec, acp, tx).await {
                Ok(backend) => {
                    if let Some(Kept::OldWay(_)) = &kept {
                        not_reopened(&out, "it was made the old way, and Antigravity runs over ACP now");
                    }
                    // Said already (the session's id among it): handed on
                    // now, the rest as it comes, each session's id marked as
                    // one made over ACP.
                    while let Ok(said) = rx.try_recv() {
                        let _ = out.send(Kept::mark(said));
                    }
                    let out = out.clone();
                    tokio::spawn(async move {
                        while let Some(said) = rx.recv().await {
                            if out.send(Kept::mark(said)).is_err() {
                                return;
                            }
                        }
                    });
                    return Ok(Box::new(backend));
                }
                Err(err) => {
                    // The program's own words go to the log; the thread
                    // gets a plain sentence.
                    eprintln!("[{}] Antigravity's ACP start failed: {err:#}", chrono::Utc::now());
                    OldWay::NotStarted(not_started(&err))
                }
            }
        }
        Ok(false) => OldWay::TooOld,
        // Not installed (or not where its variable says).
        Err(err) => return Err(err),
    };
    // A conversation made over ACP is not handed to the old way.
    config.resume = match kept {
        Some(Kept::OldWay(id)) => Some(id),
        Some(Kept::OverAcp(_)) => {
            not_reopened(&out, "it was made over ACP, and Antigravity runs the old way now");
            None
        }
        None => None,
    };
    // Said once for the thread, the first time it runs this way.
    if first_time_the_old_way(&config.state_dir) {
        let _ = out.send(BackendOut::Event(EventKind::Note { text: old_way(&why) }));
    }
    Ok(Box::new(AntigravityBackend::spawn(config, out).await?))
}

/// Why a thread runs Antigravity the old way.
#[derive(Debug, PartialEq, Eq)]
enum OldWay {
    /// Its program has no ACP mode.
    TooOld,
    /// The ACP start failed: why, in a few plain words.
    NotStarted(&'static str),
}

/// A failed ACP start in a few plain words, by what the error says.
fn not_started(err: &anyhow::Error) -> &'static str {
    let said = format!("{err:#}").to_lowercase();
    if said.contains("in time") {
        "it took too long to start"
    } else if ["closed before answering", "no longer running", "stopped"]
        .iter()
        .any(|word| said.contains(word))
    {
        "it stopped while starting"
    } else {
        "it could not be started"
    }
}

/// Whether the thread whose folder is `state_dir` has not been told yet
/// that it runs the old way; it counts as told from now on.
fn first_time_the_old_way(state_dir: &std::path::Path) -> bool {
    let told = state_dir.join("antigravity-old-way");
    if told.exists() {
        return false;
    }
    let _ = std::fs::create_dir_all(state_dir);
    let _ = std::fs::write(&told, "");
    true
}

/// A conversation kept for a thread on Antigravity, by the way of running
/// it that made it. The kept id says so itself: one made over ACP is kept
/// as [`Kept::ACP`] and its session id; any other (and every id kept before
/// there was an ACP way) is the old way's `--conversation`. Neither way can
/// reopen the other's.
#[derive(Debug, PartialEq, Eq)]
enum Kept {
    OldWay(String),
    OverAcp(String),
}

impl Kept {
    /// What a kept id made over ACP starts with.
    const ACP: &'static str = "acp:";

    fn of(kept: &str) -> Self {
        match kept.strip_prefix(Self::ACP) {
            Some(session) => Self::OverAcp(session.to_string()),
            None => Self::OldWay(kept.to_string()),
        }
    }

    /// The ACP session id, when it was made over ACP.
    fn over_acp(&self) -> Option<&str> {
        match self {
            Self::OverAcp(session) => Some(session),
            Self::OldWay(_) => None,
        }
    }

    /// What the ACP way says, with its session's id marked as made over ACP.
    fn mark(out: BackendOut) -> BackendOut {
        match out {
            BackendOut::Event(EventKind::BackendSession { provider, session_id }) => {
                BackendOut::Event(EventKind::BackendSession {
                    provider,
                    session_id: format!("{}{session_id}", Self::ACP),
                })
            }
            other => other,
        }
    }
}

/// The kept conversation is not handed over: the thread is told so in the
/// words Octet uses for any conversation that cannot be reopened, and the
/// runner starts a new one and tells it what was said.
fn not_reopened(out: &OutTx, why: &str) {
    let _ = out.send(BackendOut::NewConversation);
    let text = format!("Could not reopen the earlier Antigravity session ({why}); starting a new one.");
    let _ = out.send(BackendOut::Event(EventKind::Info { text }));
}

/// The note that says a thread runs Antigravity the old way, and why.
fn old_way(why: &OldWay) -> String {
    let why = match why {
        OldWay::TooOld => {
            " This version of Antigravity is too old for the newer way; updating Antigravity fixes it."
                .to_string()
        }
        OldWay::NotStarted(reason) => format!(" Its newer way did not start: {reason}."),
    };
    format!(
        "Antigravity is running in its older, simpler way here, so it cannot ask for your OK or take a \
         message while it works.{why}"
    )
}

/// How much the CLI may do without a yes it has no way to ask for.
fn mode_args(permission: PermissionMode, read_only: bool) -> &'static [&'static str] {
    if read_only {
        // The CLI's standard mode: it reads freely and skips what needs a yes.
        return &[];
    }
    match permission {
        PermissionMode::Ask => &[],
        PermissionMode::AcceptEdits => &["--mode", "accept-edits"],
        PermissionMode::Plan => &["--mode", "plan"],
        PermissionMode::FullAuto => &["--dangerously-skip-permissions"],
    }
}

impl AntigravityBackend {
    pub async fn spawn(config: SessionConfig, out: OutTx) -> Result<Self> {
        let conversation = Arc::new(Mutex::new(config.resume.clone()));
        let model = ModelArgs::of(&config).await;
        let process = start(&config, &model, config.resume.as_deref(), &conversation, &out)?;
        if config.permission == PermissionMode::Ask && !config.read_only && config.resume.is_none() {
            let _ = out.send(BackendOut::Event(EventKind::Note { text: NO_QUESTIONS.into() }));
        }
        Ok(Self { config, out, conversation, model, process })
    }

    /// Start the CLI again after a stop, in the same conversation.
    fn restart(&mut self) -> Result<()> {
        let resume = self.conversation.lock().unwrap().clone();
        self.process = start(&self.config, &self.model, resume.as_deref(), &self.conversation, &self.out)?;
        Ok(())
    }
}

fn start(
    config: &SessionConfig,
    model: &ModelArgs,
    resume: Option<&str>,
    conversation: &Arc<Mutex<Option<String>>>,
    out: &OutTx,
) -> Result<Process> {
    let mut cmd = command()?;
    #[cfg(unix)]
    cmd.process_group(0);
    cmd.args(["--output-format", "stream-json", "--input-format", "stream-json"])
        .args(mode_args(config.permission, config.read_only))
        .current_dir(&config.cwd);
    if let Some(model) = &model.model {
        cmd.args(["--model", model]);
    }
    if let Some(effort) = &model.effort {
        cmd.args(["--effort", effort]);
    }
    if let Some(conversation) = resume {
        cmd.args(["--conversation", conversation]);
    }

    let mut child = cmd.spawn().context("could not start Antigravity")?;
    let job = crate::process::ChildJob::assign(&child);
    let stdin = child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
    let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
    let stderr = collect_stderr(child.stderr.take().ok_or_else(|| anyhow!("no stderr"))?);

    let shared = Arc::new(Mutex::new(Shared::default()));
    let (shared_here, stderr_here, out, conversation) =
        (shared.clone(), stderr.clone(), out.clone(), conversation.clone());
    tokio::spawn(async move {
        let mut lines = BufReader::new(stdout).lines();
        let mut translator = Translator::default();
        let mut heard = false;
        while let Ok(Some(line)) = lines.next_line().await {
            if shared_here.lock().unwrap().abandoned {
                return;
            }
            let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
            heard = true;
            for kind in translator.translate(&message, &shared_here) {
                if let EventKind::BackendSession { session_id, .. } = &kind {
                    *conversation.lock().unwrap() = Some(session_id.clone());
                }
                if out.send(BackendOut::Event(kind)).is_err() {
                    return;
                }
            }
        }
        // Give stderr a moment to arrive before describing the exit.
        tokio::time::sleep(Duration::from_millis(100)).await;
        let (turn_open, interrupted) = {
            let mut shared = shared_here.lock().unwrap();
            if shared.abandoned {
                return;
            }
            let interrupted = std::mem::take(&mut shared.interrupted);
            // Stopped on purpose: the next message starts it again, so this
            // is not the end of the backend.
            shared.stopped = interrupted;
            (std::mem::take(&mut shared.turn_open), interrupted)
        };
        if interrupted {
            if turn_open {
                let _ = out.send(BackendOut::Event(EventKind::TurnCompleted {
                    stop: StopReason::Interrupted,
                    usage: None,
                }));
            }
            return;
        }
        let detail = stderr_text(&stderr_here);
        let error = if !turn_open {
            None
        } else {
            let (kind, lasting, message) = classify_error(&detail);
            if matches!(kind, ErrorKind::Auth | ErrorKind::Limit | ErrorKind::Overloaded)
                || antigravity_trouble(&detail).is_some()
            {
                // The account or service cannot do this now: say so in its own terms
                // rather than as a crash.
                let _ = out.send(BackendOut::Event(EventKind::Error { message, kind, lasting }));
                let _ = out.send(BackendOut::Event(EventKind::TurnCompleted {
                    stop: StopReason::Failed,
                    usage: None,
                }));
                None
            } else if !detail.is_empty() {
                Some(format!("Antigravity stopped: {detail}"))
            } else if !heard {
                Some(
                    "Antigravity printed nothing at all. Older versions lose their output when another \
                     program runs them: update the Antigravity CLI and try again."
                        .to_string(),
                )
            } else {
                Some("Antigravity stopped unexpectedly".to_string())
            }
        };
        let _ = out.send(BackendOut::Exited { error });
    });

    Ok(Process { child, job, stdin: Some(stdin), shared, stderr })
}

#[async_trait]
impl Backend for AntigravityBackend {
    async fn send(&mut self, text: &str, attachments: &[Attachment]) -> Result<()> {
        // Pictures cannot be handed to this program: the files are listed
        // under the text, and it opens them with its own tools.
        let text = crate::with_attached(text, attachments);
        if self.process.shared.lock().unwrap().stopped {
            self.restart()?;
        }
        {
            let mut shared = self.process.shared.lock().unwrap();
            shared.turn_open = true;
            shared.interrupted = false;
        }
        let mut line = serde_json::to_vec(&json!({ "event": "user", "message": { "content": text } }))?;
        line.push(b'\n');
        let stdin = &mut self.process.stdin;
        let written = async {
            let stdin = stdin.as_mut().ok_or(std::io::ErrorKind::BrokenPipe)?;
            stdin.write_all(&line).await?;
            stdin.flush().await
        }
        .await;
        if written.is_err() {
            // It went away before it could be spoken to: its last words say why.
            self.process.shared.lock().unwrap().turn_open = false;
            tokio::time::sleep(Duration::from_millis(150)).await;
            let detail = stderr_text(&self.process.stderr);
            if let Some((_, _, message)) = antigravity_trouble(&detail) {
                bail!("{message}");
            }
            match classify(&detail) {
                ErrorKind::Auth => bail!(SIGN_IN_AGAIN),
                _ if detail.is_empty() => bail!("Antigravity is no longer running"),
                _ => bail!("Antigravity stopped: {detail}"),
            }
        }
        Ok(())
    }

    async fn steer(&mut self, _text: &str, _attachments: &[Attachment]) -> Result<SteerOutcome> {
        Ok(SteerOutcome::Unsupported)
    }

    async fn interrupt(&mut self) -> Result<()> {
        let process = &mut self.process;
        process.shared.lock().unwrap().interrupted = true;
        // The CLI has no "stop this turn" message. Its conversation is kept
        // on its side and continued by id.
        #[cfg(windows)]
        if let Some(pid) = process.child.id() {
            use std::os::windows::process::CommandExt;
            // Programs it started itself go too, or they would keep its
            // output open. (No console window: its output goes nowhere.)
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let _ = std::process::Command::new("taskkill")
                .creation_flags(CREATE_NO_WINDOW)
                .args(["/PID", &pid.to_string(), "/T", "/F"])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
        let _ = process.child.start_kill();
        // If something it left behind still holds its output open, the turn
        // is reported stopped anyway.
        let (shared, out) = (process.shared.clone(), self.out.clone());
        tokio::spawn(async move {
            tokio::time::sleep(STOP_GRACE).await;
            let turn_open = {
                let mut shared = shared.lock().unwrap();
                if !shared.interrupted {
                    return;
                }
                shared.abandoned = true;
                shared.stopped = true;
                shared.interrupted = false;
                std::mem::take(&mut shared.turn_open)
            };
            if turn_open {
                let _ = out.send(BackendOut::Event(EventKind::TurnCompleted {
                    stop: StopReason::Interrupted,
                    usage: None,
                }));
            }
        });
        Ok(())
    }

    async fn approve(&mut self, _approval_id: &str, _decision: ApprovalDecision) -> Result<()> {
        bail!("Antigravity does not ask for permission through Octet")
    }

    async fn shutdown(&mut self) {
        let process = &mut self.process;
        let pid = process.child.id();
        // Its input ends when the handle is given up (`shutdown` of it only
        // flushes on Windows, and the program would wait until killed).
        drop(process.stdin.take());
        let exited = tokio::time::timeout(crate::process::end_grace(), process.child.wait()).await;
        if exited.is_err() {
            crate::process::kill_tree(pid, &mut process.child).await;
        }
        drop(process.job.take());
    }

    async fn force_kill(&mut self) {
        let process = &mut self.process;
        let pid = process.child.id();
        drop(process.stdin.take());
        crate::process::kill_tree(pid, &mut process.child).await;
        drop(process.job.take());
    }
}

/// Whether the CLI says nobody is signed in: its own words, and those
/// Cloudroom reads in `agy models` (`core/src/runtime/antigravity.rs`).
fn says_signed_out(text: &str) -> bool {
    let lower = text.to_lowercase();
    [
        "authentication required",
        "not authenticated",
        "unauthenticated",
        "not signed in",
        "sign in again",
        "please sign in",
        "not logged in",
        "invalid_grant",
        "token has been expired or revoked",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// Clean message when Google has no server capacity for an Antigravity model.
pub(crate) const AGY_OUT_OF_CAPACITY: &str =
    "Google is out of capacity for this model right now. Try again shortly or pick another model.";
/// Clean message when Google paused, suspended, or restricted an Antigravity account.
pub(crate) const AGY_ACCOUNT_PAUSED: &str =
    "Google paused this Antigravity account. Check your Google account status before trying again.";
/// Clean message when the Google account lacks an active Antigravity subscription.
pub(crate) const AGY_SUBSCRIPTION_REQUIRED: &str =
    "This Google account does not have an active Antigravity subscription.";
/// Clean message when inline attachments exceeded Antigravity's 24 MB inline limit.
pub(crate) const AGY_INLINE_MEDIA_EXCEEDED: &str =
    "The attached files exceeded Antigravity's 24 MB inline limit. Start a new thread or rewind before the large attachment.";
/// Clean message when Antigravity requires Google account verification or a fresh sign-in.
pub(crate) const AGY_VERIFICATION_REQUIRED: &str =
    "Antigravity requires Google account verification or a fresh sign-in. Sign in again in Settings → Accounts, or open Antigravity directly to verify your account.";
/// Clean message when Antigravity returns NOT_FOUND (code 404).
pub(crate) const AGY_NOT_FOUND: &str =
    "Antigravity could not find the requested model or session (NOT_FOUND 404). Try another model or start a new thread.";
/// Clean message when Antigravity reports an agent executor error.
pub(crate) const AGY_EXECUTOR_ERROR: &str =
    "Antigravity's agent executor reported an error. Try sending your message again.";

/// Recognise Antigravity's own service and account troubles (server capacity
/// exhaustion, paused/suspended account, missing subscription, inline media
/// budget exhaustion, verification/401, NOT_FOUND 404, or agent executor error).
/// Returns `(kind, lasting, message)`.
///
/// Server capacity (`MODEL_CAPACITY_EXHAUSTED`, `no capacity available`, …) is
/// `ErrorKind::Overloaded` with `lasting: false` — never personal quota!
/// Account paused/suspended and subscription required are `ErrorKind::Other`
/// with `lasting: true` so Octet never auto-retries or silently loops on them.
pub(crate) fn antigravity_trouble(said: &str) -> Option<(ErrorKind, bool, &'static str)> {
    let lower = said.to_lowercase();
    if lower.contains("request inline media budget exceeded") || lower.contains("inline media budget") {
        return Some((ErrorKind::Backend, false, AGY_INLINE_MEDIA_EXCEEDED));
    }
    const PAUSED: [&str; 11] = [
        "account has been suspended",
        "account suspended",
        "account is suspended",
        "account paused",
        "account is paused",
        "account restricted",
        "account has been disabled",
        "violation of terms",
        "terms of service",
        "abuse detected",
        "permanently disabled",
    ];
    if PAUSED.iter().any(|needle| lower.contains(needle)) {
        return Some((ErrorKind::Other, true, AGY_ACCOUNT_PAUSED));
    }
    const SUBSCRIPTION: [&str; 4] = [
        "subscription_required",
        "not eligible for antigravity",
        "no active subscription",
        "requires an active subscription",
    ];
    if SUBSCRIPTION.iter().any(|needle| lower.contains(needle)) {
        return Some((ErrorKind::Other, true, AGY_SUBSCRIPTION_REQUIRED));
    }
    const AUTH_OR_VERIFY: [&str; 5] =
        ["verification required", "status: 401", "(code 401)", "http 401", "error 401"];
    if AUTH_OR_VERIFY.iter().any(|needle| lower.contains(needle)) {
        return Some((ErrorKind::Auth, false, AGY_VERIFICATION_REQUIRED));
    }
    if lower.contains("not_found (code 404)")
        || lower.contains("status: not_found")
        || lower.trim_start().starts_with("not_found")
    {
        return Some((ErrorKind::Backend, false, AGY_NOT_FOUND));
    }
    if lower.contains("agent executor error:") {
        return Some((ErrorKind::Backend, false, AGY_EXECUTOR_ERROR));
    }
    const PERSONAL_QUOTA: [&str; 6] = [
        "individual quota reached",
        "exceeded your current quota",
        "quota exceeded",
        "usage limit",
        "limit reached",
        "hit your limit",
    ];
    const CAPACITY: [&str; 8] = [
        "model_capacity_exhausted",
        "no capacity available",
        "out of capacity",
        "at capacity",
        "insufficient capacity",
        "server is overloaded",
        "high demand",
        "temporarily unavailable",
    ];
    if !PERSONAL_QUOTA.iter().any(|needle| lower.contains(needle))
        && CAPACITY.iter().any(|needle| lower.contains(needle))
    {
        return Some((ErrorKind::Overloaded, false, AGY_OUT_OF_CAPACITY));
    }
    None
}

/// Classify a message from the legacy Antigravity CLI into
/// `(kind, lasting, display_message)`.
fn classify_error(text: &str) -> (ErrorKind, bool, String) {
    if let Some((kind, lasting, message)) = antigravity_trouble(text) {
        (kind, lasting, message.to_string())
    } else if says_signed_out(text) {
        (ErrorKind::Auth, false, SIGN_IN_AGAIN.to_string())
    } else if looks_like_limit(text) || text.to_lowercase().contains("individual quota reached") {
        (ErrorKind::Limit, false, text.to_string())
    } else {
        (ErrorKind::Backend, false, text.to_string())
    }
}

/// What kind of trouble a message from the CLI describes.
fn classify(text: &str) -> ErrorKind {
    classify_error(text).0
}

/// Turns the CLI's output lines into canonical events, remembering what is
/// half-written.
#[derive(Default)]
struct Translator {
    conversation: Option<String>,
    /// Answer text still being written, by step.
    writing: HashMap<u64, String>,
    thinking: HashMap<u64, String>,
    /// Tool steps already shown, and those already finished.
    tools_started: HashSet<u64>,
    tools_done: HashSet<u64>,
    /// Whether this turn showed any answer text.
    answered: bool,
}

impl Translator {
    fn translate(&mut self, message: &Value, shared: &Mutex<Shared>) -> Vec<EventKind> {
        let mut events = Vec::new();
        let event = message["event"].as_str().unwrap_or_default();
        // The payload sits under a key named like the event.
        let body = &message[event];
        let conversation = message["conversation_id"].as_str().or_else(|| body["conversation_id"].as_str());
        if let Some(id) =
            conversation.filter(|id| !id.is_empty() && self.conversation.as_deref() != Some(*id))
        {
            self.conversation = Some(id.to_string());
            events.push(EventKind::BackendSession { provider: ANTIGRAVITY.id.into(), session_id: id.into() });
        }
        match event {
            "step_update" => self.step(body, &mut events),
            "result" => self.result(body, shared, &mut events),
            _ => {}
        }
        events
    }

    fn step(&mut self, body: &Value, events: &mut Vec<EventKind>) {
        let index = body["step_index"].as_u64().unwrap_or(0);
        let done = body["state"] == "DONE";
        let delta = body["text_delta"].as_str().filter(|text| !text.is_empty());
        let step_type = body["step_type"].as_str().unwrap_or_default();
        match step_type {
            "agent_response" => {
                if let Some(text) = delta {
                    events.push(EventKind::AssistantDelta { text: text.into() });
                    self.writing.entry(index).or_default().push_str(text);
                }
                if done {
                    if let Some(text) = self.writing.remove(&index).filter(|text| !text.trim().is_empty()) {
                        self.answered = true;
                        events.push(EventKind::AssistantMessage { text });
                    }
                }
            }
            "tool" => {
                let info = &body["tool_info"];
                let id = format!("step-{index}");
                if self.tools_started.insert(index) {
                    let name = body["tool_name"].as_str().or_else(|| info["name"].as_str()).unwrap_or("tool");
                    events.push(EventKind::ToolCall {
                        id: id.clone(),
                        name: name.into(),
                        input: info["parameters"].clone(),
                    });
                }
                if done && self.tools_done.insert(index) {
                    let error = &info["error"];
                    let failed = !error.is_null();
                    let output = if failed {
                        plain(&error["message"])
                            .or_else(|| plain(&error["type"]))
                            .unwrap_or_else(|| "failed".into())
                    } else {
                        plain(&info["output"]).unwrap_or_default()
                    };
                    events.push(EventKind::ToolResult { id, output, is_error: failed });
                }
            }
            other if ["think", "reason", "thought"].iter().any(|word| other.contains(word)) => {
                if let Some(text) = delta {
                    events.push(EventKind::ReasoningDelta { text: text.into() });
                    self.thinking.entry(index).or_default().push_str(text);
                }
                if done {
                    if let Some(text) = self.thinking.remove(&index).filter(|text| !text.trim().is_empty()) {
                        events.push(EventKind::Reasoning { text });
                    }
                }
            }
            // `user_input`, `checkpoint` and kinds this version does not know.
            _ => {}
        }
    }

    fn result(&mut self, body: &Value, shared: &Mutex<Shared>, events: &mut Vec<EventKind>) {
        let mut shared = shared.lock().unwrap();
        let error = body["error"].as_str().map(str::trim).filter(|text| !text.is_empty());
        let status = body["status"].as_str().unwrap_or(if error.is_some() { "ERROR" } else { "SUCCESS" });
        let stop = match status {
            _ if shared.interrupted => StopReason::Interrupted,
            "SUCCESS" => StopReason::Completed,
            "CANCELED" | "INTERRUPTED" => StopReason::Interrupted,
            _ => StopReason::Failed,
        };
        // Answer text that was streamed but never closed stays on screen.
        let mut unfinished: Vec<(u64, String)> = self.writing.drain().collect();
        unfinished.sort();
        for (_, text) in unfinished {
            if !text.trim().is_empty() {
                self.answered = true;
                events.push(EventKind::AssistantMessage { text });
            }
        }
        if stop == StopReason::Completed && !self.answered {
            // A version that does not stream its answer in pieces.
            if let Some(text) = body["response"].as_str().filter(|text| !text.trim().is_empty()) {
                events.push(EventKind::AssistantMessage { text: text.into() });
            }
        }
        if stop == StopReason::Failed {
            let text = error
                .map(str::to_string)
                .unwrap_or_else(|| format!("Antigravity ended the turn with the status {status}"));
            let (kind, lasting, message) = classify_error(&text);
            events.push(EventKind::Error { message, kind, lasting });
        }
        let usage = &body["usage"];
        events.push(EventKind::TurnCompleted {
            stop,
            usage: usage.is_object().then(|| Usage {
                input_tokens: usage["input_tokens"].as_u64().unwrap_or(0)
                    + usage["cache_read_tokens"].as_u64().unwrap_or(0),
                output_tokens: usage["output_tokens"].as_u64().unwrap_or(0)
                    + usage["thinking_tokens"].as_u64().unwrap_or(0),
                context_used: None,
                context_window: None,
                cost_usd: None,
            }),
        });
        self.answered = false;
        self.thinking.clear();
        shared.turn_open = false;
        shared.interrupted = false;
    }
}

/// A JSON value as text a person can read. `None` when there is nothing.
fn plain(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    }
}

// ───────────────────────── models and sign-in ─────────────────────────

/// What `agy models` answered.
#[derive(Debug, PartialEq, Eq)]
enum ModelsSaid {
    /// Its list (standard output).
    Listed(String),
    /// It says nobody is signed in.
    SignedOut,
    /// It failed otherwise: what it said.
    Failed(String),
}

/// Ask `agy models`, which lists the models without running a turn
/// (1.5.17 prints one variant per line, `<id>\t<name>`, and "Fetching
/// available models..." on its error output). `Err` when it cannot be
/// started.
async fn ask_models() -> Result<ModelsSaid> {
    let mut cmd = command()?;
    cmd.current_dir(std::env::temp_dir()).arg("models").stdin(std::process::Stdio::null());
    let output = cmd.output().await.context("could not start Antigravity")?;
    let (out, err) = (String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    // A list is a list, whatever else it printed (a word about a sign-in
    // it renewed on the way, say): only a program that lists nothing can
    // be saying it is signed out.
    Ok(if output.status.success() && !listed(&out).is_empty() {
        ModelsSaid::Listed(out.into_owned())
    } else if says_signed_out(&format!("{out}\n{err}")) {
        ModelsSaid::SignedOut
    } else if output.status.success() {
        ModelsSaid::Listed(out.into_owned())
    } else {
        ModelsSaid::Failed(format!("{}\n{}", err.trim(), out.trim()).trim().to_string())
    })
}

/// The models `agy models` lists, grouped into families with their
/// thinking levels ([`parse_models`]), after the entry that lets
/// Antigravity pick.
pub async fn models() -> Result<Vec<ModelInfo>> {
    let text = match ask_models().await? {
        ModelsSaid::Listed(text) => text,
        ModelsSaid::SignedOut => bail!("Antigravity could not list its models: it is not signed in"),
        ModelsSaid::Failed(said) => bail!("Antigravity could not list its models: {said}"),
    };
    let mut models = vec![default_model()];
    models.extend(parse_models(&text));
    Ok(models)
}

pub fn default_model() -> ModelInfo {
    ModelInfo {
        id: DEFAULT_MODEL.into(),
        name: "Default".into(),
        description: "the model Antigravity itself is set to".into(),
        is_default: true,
        ..ModelInfo::default()
    }
}

/// One model as `agy models` lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Listed {
    id: String,
    name: Option<String>,
    description: String,
}

/// Read the output of `agy models`: JSON when it is JSON, otherwise one
/// model per line with its id first (and, as 1.5.17 prints it, its name
/// after a tab).
fn listed(text: &str) -> Vec<Listed> {
    let mut found: Vec<Listed> = Vec::new();
    if let Ok(json) = serde_json::from_str::<Value>(text.trim()) {
        let list = json.as_array().or_else(|| json["models"].as_array()).cloned().unwrap_or_default();
        for entry in &list {
            let slug = entry
                .as_str()
                .or_else(|| ["slug", "id", "model", "name"].iter().find_map(|key| entry[*key].as_str()));
            let Some(slug) = slug.filter(|slug| is_slug(slug)) else { continue };
            let name = ["displayName", "display_name", "label"].iter().find_map(|key| entry[*key].as_str());
            found.push(Listed {
                id: slug.to_string(),
                name: name.map(str::to_string),
                description: entry["description"].as_str().unwrap_or_default().to_string(),
            });
        }
    } else {
        for line in text.lines() {
            if let Some((id, name)) = line.split_once('\t') {
                let (id, name) = (id.trim(), name.trim());
                if is_slug(id) {
                    let name = (!name.is_empty()).then(|| name.to_string());
                    found.push(Listed { id: id.to_string(), name, description: String::new() });
                }
                continue;
            }
            let line = line.trim().trim_start_matches(['-', '*', '•', '>', '|']).trim();
            let (first, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            let slug = first.trim_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-'));
            if is_slug(slug) {
                let about =
                    rest.trim().trim_start_matches(['-', '—', ':', '|', '(']).trim_end_matches(')').trim();
                found.push(Listed { id: slug.to_string(), name: None, description: about.to_string() });
            }
        }
    }
    let mut seen = HashSet::new();
    found.retain(|model| model.id != DEFAULT_MODEL && seen.insert(model.id.clone()));
    found
}

/// The models `agy models` lists, as Octet offers them: one per family
/// (Cloudroom's grouping). A variant id ending on a thinking level
/// (`gemini-4-neon-high`) is its family's (`gemini-4-neon`, named as the
/// variant without its "(High)"), whose efforts are the levels its
/// variants have, from low to xhigh. An id without such an ending
/// (`gemini-pro-orchestrator`), and a variant that is the only one of its
/// family (ACP keeps its whole id, Cloudroom says), is a model of its own
/// without efforts.
pub(crate) fn parse_models(text: &str) -> Vec<ModelInfo> {
    let found = listed(text);
    let family_of = |id: &str| -> Option<(String, String)> {
        let (family, level) = split_level(id)?;
        let siblings = found.iter().any(|other| {
            other.id != id && split_level(&other.id).is_some_and(|(theirs, _)| theirs == family)
        });
        siblings.then(|| (family.to_string(), level.to_string()))
    };
    let mut models: Vec<ModelInfo> = Vec::new();
    for entry in &found {
        let (id, level) = match family_of(&entry.id) {
            Some((family, level)) => (family, Some(level)),
            None => (entry.id.clone(), None),
        };
        let at = match models.iter().position(|model| model.id == id) {
            Some(at) => at,
            None => {
                let name = entry.name.as_deref().unwrap_or(&id);
                let name = level.as_deref().map_or(name, |level| without_level(name, level)).to_string();
                models.push(ModelInfo {
                    name,
                    id,
                    description: entry.description.clone(),
                    ..ModelInfo::default()
                });
                models.len() - 1
            }
        };
        if let Some(level) = level {
            if !models[at].efforts.contains(&level) {
                models[at].efforts.push(level);
            }
        }
    }
    for model in &mut models {
        model.efforts.sort_by_key(|level| LEVELS.iter().position(|known| known == level));
        model.default_effort = model.resolved_default_effort();
    }
    models
}

/// A variant's name without the level it ends on: "Gemini 4 Neon (XHigh)"
/// → "Gemini 4 Neon". A name that does not end so is kept.
fn without_level<'a>(name: &'a str, level: &str) -> &'a str {
    name.trim_end()
        .strip_suffix(')')
        .and_then(|rest| rest.rsplit_once('('))
        .filter(|(_, said)| said.trim().eq_ignore_ascii_case(level))
        .map(|(family, _)| family.trim_end())
        .filter(|family| !family.is_empty())
        .unwrap_or(name)
}

/// What the old way gives the CLI for a model: the variant it takes
/// (`<family>-<level>`), and whether the thread's effort goes with it as
/// `--effort` too (not when the variant names it). `variants` are the ids
/// `agy models` lists (empty when it could not be asked). A family gets the
/// thread's effort when it has that level, else its highest; a variant kept
/// from before is its family with the thread's effort, else its own level.
/// A model without levels is given as it is.
pub(crate) fn old_way_model(model: &str, effort: Option<&str>, variants: &[String]) -> (String, bool) {
    let known = |id: &str| variants.iter().any(|variant| variant == id);
    let (family, level) = match split_level(model) {
        Some((family, level)) if !known(family) => (family, effort.or(Some(level))),
        _ => (model, effort),
    };
    let levels: Vec<&str> =
        LEVELS.iter().copied().filter(|level| known(&format!("{family}-{level}"))).collect();
    if let Some(highest) = levels.last() {
        let level = level.filter(|level| levels.contains(level)).unwrap_or(highest);
        return (format!("{family}-{level}"), false);
    }
    match level {
        // Nothing listed to go by: a family and a level make a variant.
        Some(level) if variants.is_empty() => (format!("{family}-{level}"), false),
        _ => (model.to_string(), true),
    }
}

/// Model slugs look like `gemini-3.8-flash`: lower-case, no spaces, and not
/// just a word (which would be a heading).
fn is_slug(text: &str) -> bool {
    text.len() >= 3
        && text.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-' | '_'))
        && text.chars().any(|c| c.is_ascii_lowercase())
        && text.chars().any(|c| c.is_ascii_digit() || c == '-')
}

/// Whether this computer is signed in to Antigravity, asked in ways that
/// run no turn and use up nothing: `agy models` (a list: signed in; its
/// "please sign in"-kind words: not), and, where that does not tell and
/// the program has its ACP mode, whether `session/new` opens a session
/// (`acp::signed_in_identity`). (Before stage 12 this was `agy -p /usage`,
/// which turned out to send a real turn to a model.)
///
/// `Ok(false)` only when the program itself says nobody is signed in: its
/// words from `agy models`, or a session refused as needing a sign-in
/// (`acp::is_auth`). Anything else that does not tell (an empty or failed
/// list on a cold start, a session that is slow or fails for another
/// reason, a time limit) is an error, [`CouldNotTell`]; `Err` of another
/// kind when the program cannot be found or started.
pub async fn signed_in() -> Result<bool> {
    let said = match tokio::time::timeout(sign_in_wait(), ask_models()).await {
        Ok(said) => said?,
        Err(_) => return Err(CouldNotTell::new("it took too long to list its models").into()),
    };
    let unclear = match said {
        ModelsSaid::Listed(text) if !listed(&text).is_empty() => return Ok(true),
        ModelsSaid::SignedOut => return Ok(false),
        ModelsSaid::Listed(_) => "it listed no models".to_string(),
        ModelsSaid::Failed(said) => match said.lines().map(str::trim).rfind(|line| !line.is_empty()) {
            Some(line) => format!("it did not list its models ({line})"),
            None => "it did not list its models".to_string(),
        },
    };
    if !crate::acp::has_acp(&ANTIGRAVITY).await? {
        return Err(CouldNotTell::new(&unclear).into());
    }
    match tokio::time::timeout(sign_in_wait(), crate::acp::signed_in_identity(&ANTIGRAVITY, None)).await {
        Ok(Ok(session)) => Ok(session.is_some()),
        Ok(Err(err)) => Err(CouldNotTell::new(&session_trouble(&format!("{err:#}"))).into()),
        Err(_) => Err(CouldNotTell::new("it took too long to open a session").into()),
    }
}

/// How long each half of [`signed_in`] waits (45 s); a debug build reads
/// `OCTET_AGY_SIGN_IN_WAIT_MS` (the tests make it short).
fn sign_in_wait() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(ms) = std::env::var("OCTET_AGY_SIGN_IN_WAIT_MS").ok().and_then(|ms| ms.parse().ok()) {
        return Duration::from_millis(ms);
    }
    Duration::from_secs(45)
}

/// Why a session asked for only to see whether someone is signed in did
/// not open, in a few plain words (not a sign-in refusal: that is no
/// error).
fn session_trouble(error: &str) -> String {
    let lower = error.to_lowercase();
    if lower.contains("in time") || lower.contains("too long") {
        "it took too long to open a session".to_string()
    } else if lower.contains("stopped") || lower.contains("closed") || lower.contains("no longer running") {
        "it stopped before it opened a session".to_string()
    } else {
        let said = error.rsplit(": ").next().unwrap_or(error).trim().trim_end_matches('.');
        format!("it could not open a session ({said})")
    }
}

/// Antigravity was asked whether it is signed in, and its answer did not
/// tell: neither a list of models nor words that nobody is signed in.
#[derive(Debug)]
pub struct CouldNotTell(String);

impl CouldNotTell {
    /// `why`: one plain clause, as "it took too long to list its models".
    fn new(why: &str) -> Self {
        Self(format!(
            "Octet could not tell whether Antigravity is signed in on this computer: {why}. Try again."
        ))
    }
}

impl std::fmt::Display for CouldNotTell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CouldNotTell {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_that_did_not_open_is_said_in_plain_words() {
        // The adapter's own errors, as `signed_in_identity` gives them.
        assert_eq!(
            session_trouble(
                "Antigravity could not start a session: Antigravity did not answer `session/new` in time"
            ),
            "it took too long to open a session"
        );
        assert_eq!(
            session_trouble("Antigravity took too long to answer"),
            "it took too long to open a session"
        );
        assert_eq!(
            session_trouble("Antigravity stopped: Error: the ACP server could not start (fake)"),
            "it stopped before it opened a session"
        );
        assert_eq!(
            session_trouble(
                "Antigravity could not start a session: Antigravity closed before answering `session/new`"
            ),
            "it stopped before it opened a session"
        );
        assert_eq!(
            session_trouble(
                "Antigravity could not start a session: Internal error: the model service is busy."
            ),
            "it could not open a session (the model service is busy)"
        );
        assert_eq!(
            CouldNotTell::new("it listed no models").to_string(),
            "Octet could not tell whether Antigravity is signed in on this computer: it listed no models. Try again."
        );
    }

    #[test]
    fn a_kept_conversation_says_which_way_made_it() {
        // Kept before there was an ACP way, or by the old way: the old way's.
        assert_eq!(Kept::of("c0ffee-1"), Kept::OldWay("c0ffee-1".into()));
        assert_eq!(Kept::of("acp:sess-9"), Kept::OverAcp("sess-9".into()));
        assert_eq!(Kept::of("acp:sess-9").over_acp(), Some("sess-9"));
        assert_eq!(Kept::of("c0ffee-1").over_acp(), None);
        // What the ACP way names is kept marked, and comes back the same.
        let marked = Kept::mark(BackendOut::Event(EventKind::BackendSession {
            provider: "antigravity".into(),
            session_id: "sess-9".into(),
        }));
        let BackendOut::Event(EventKind::BackendSession { session_id, .. }) = marked else { panic!() };
        assert_eq!(session_id, "acp:sess-9");
        assert_eq!(Kept::of(&session_id), Kept::OverAcp("sess-9".into()));
        assert!(matches!(Kept::mark(BackendOut::NewConversation), BackendOut::NewConversation));
    }

    fn run(translator: &mut Translator, shared: &Mutex<Shared>, lines: &[Value]) -> Vec<EventKind> {
        lines.iter().flat_map(|line| translator.translate(line, shared)).collect()
    }

    #[test]
    fn a_turn_becomes_octets_events() {
        let shared = Mutex::new(Shared { turn_open: true, ..Shared::default() });
        let mut translator = Translator::default();
        let events = run(
            &mut translator,
            &shared,
            &[
                json!({"event":"init","conversation_id":"c1","init":{"cwd":"/p","tools":[],"permission_mode":"request-review"}}),
                json!({"event":"step_update","step_update":{"conversation_id":"c1","step_index":0,"state":"DONE","step_type":"user_input"}}),
                json!({"event":"step_update","step_update":{"step_index":1,"state":"ACTIVE","step_type":"tool","tool_name":"run_command",
                       "tool_info":{"name":"run_command","parameters":{"CommandLine":"echo hi"}}}}),
                json!({"event":"step_update","step_update":{"step_index":1,"state":"DONE","step_type":"tool","tool_name":"run_command",
                       "tool_info":{"name":"run_command","parameters":{"CommandLine":"echo hi"},"output":"hi\r\n"}}}),
                json!({"event":"step_update","step_update":{"step_index":2,"state":"ACTIVE","step_type":"agent_response","text_delta":"It printed "}}),
                json!({"event":"step_update","step_update":{"step_index":2,"state":"DONE","step_type":"agent_response","text_delta":"hi."}}),
                json!({"event":"result","result":{"conversation_id":"c1","status":"SUCCESS","response":"It printed hi.",
                       "usage":{"input_tokens":100,"output_tokens":7,"thinking_tokens":3,"cache_read_tokens":20,"total_tokens":130}}}),
            ],
        );
        let names: Vec<String> =
            events.iter().map(|e| format!("{e:?}").split([' ', '{']).next().unwrap().to_string()).collect();
        assert_eq!(
            names,
            [
                "BackendSession",
                "ToolCall",
                "ToolResult",
                "AssistantDelta",
                "AssistantDelta",
                "AssistantMessage",
                "TurnCompleted"
            ]
        );
        assert!(
            matches!(&events[2], EventKind::ToolResult { id, output, is_error: false } if id == "step-1" && output.starts_with("hi"))
        );
        assert!(matches!(&events[5], EventKind::AssistantMessage { text } if text == "It printed hi."));
        assert!(matches!(
            &events[6],
            EventKind::TurnCompleted {
                stop: StopReason::Completed,
                usage: Some(Usage { input_tokens: 120, output_tokens: 10, .. })
            }
        ));
        assert!(!shared.lock().unwrap().turn_open);
    }

    #[test]
    fn failures_say_what_kind_they_are() {
        let shared = Mutex::new(Shared::default());
        let mut translator = Translator::default();
        let failed =
            |error: &str| json!({"event":"result","result":{"status":"ERROR","response":"","error":error}});
        let events = run(&mut translator, &shared, &[failed("Quota exceeded for this model. Resets in 3h.")]);
        assert!(matches!(&events[0], EventKind::Error { kind: ErrorKind::Limit, .. }));
        assert!(matches!(&events[1], EventKind::TurnCompleted { stop: StopReason::Failed, .. }));
        let events = run(&mut translator, &shared, &[failed("authentication required")]);
        assert!(
            matches!(&events[0], EventKind::Error { kind: ErrorKind::Auth, message, .. } if message.contains("octet account add"))
        );
        let events = run(&mut translator, &shared, &[failed("unknown model")]);
        assert!(matches!(&events[0], EventKind::Error { kind: ErrorKind::Backend, .. }));
        // An answer that only arrives whole at the end is still shown.
        let events = run(
            &mut translator,
            &shared,
            &[json!({"event":"result","result":{"status":"SUCCESS","response":"All done."}})],
        );
        assert!(matches!(&events[0], EventKind::AssistantMessage { text } if text == "All done."));
    }

    #[test]
    fn reads_the_model_list_in_either_shape() {
        let listed = parse_models(
            "Available models:\n  gemini-4-carbon   Most capable\n* gemini-3.8-flash (fast)\n  default\n\nUse --model <slug>\n",
        );
        let ids: Vec<&str> = listed.iter().map(|model| model.id.as_str()).collect();
        assert_eq!(ids, ["gemini-4-carbon", "gemini-3.8-flash"]);
        assert_eq!(listed[0].description, "Most capable");
        assert_eq!(listed[1].description, "fast");
        assert!(listed.iter().all(|model| model.efforts.is_empty()), "no levels listed: none offered");

        let listed = parse_models(
            r#"[{"slug":"gemini-4-carbon","displayName":"Gemini 4 Carbon"},"gemini-3.8-flash"]"#,
        );
        assert_eq!(listed[0].name, "Gemini 4 Carbon");
        assert_eq!(listed[1].id, "gemini-3.8-flash");
        assert!(parse_models("no models here").is_empty());
    }

    /// `agy models` of 1.5.17 on this project's computer, signed in, on
    /// 2026-12-02 (standard output; "Fetching available models..." went to
    /// its error output).
    const AGY_MODELS_1_5_17: &str = "gemini-4-neon-high\tGemini 4 Neon (High)\n\
        gemini-4-neon-xhigh\tGemini 4 Neon (XHigh)\n\
        gemini-4-neon-medium\tGemini 4 Neon (Medium)\n\
        gemini-4-neon-low\tGemini 4 Neon (Low)\n\
        gemini-4-carbon-medium\tGemini 4 Carbon (Medium)\n\
        gemini-4-carbon-high\tGemini 4 Carbon (High)\n\
        gemini-4-carbon-low\tGemini 4 Carbon (Low)\n\
        gemini-4-hydrogen-high\tGemini 4 Hydrogen (High)\n\
        gemini-4-hydrogen-xhigh\tGemini 4 Hydrogen (XHigh)\n\
        gemini-4-hydrogen-medium\tGemini 4 Hydrogen (Medium)\n\
        gemini-4-hydrogen-low\tGemini 4 Hydrogen (Low)\n\
        gemini-pro-orchestrator-neon\tOrchestrator (Neon)\n\
        gemini-pro-orchestrator\tOrchestrator (Carbon)\n\
        gemini-pro-orchestrator-argon\tOrchestrator (Argon)\n\
        claude-opus-5-5-low\tClaude Opus 5.5 (Low)\n\
        claude-opus-5-5-medium\tClaude Opus 5.5 (Medium)\n\
        claude-opus-5-5-high\tClaude Opus 5.5 (High)\n\
        claude-sonnet-5-5-low\tClaude Sonnet 5.5 (Low)\n\
        claude-sonnet-5-5-medium\tClaude Sonnet 5.5 (Medium)\n\
        claude-sonnet-5-5-high\tClaude Sonnet 5.5 (High)\n";

    #[test]
    fn the_real_list_becomes_families_with_their_levels() {
        let models = parse_models(AGY_MODELS_1_5_17);
        let got: Vec<(&str, &str, Vec<&str>)> = models
            .iter()
            .map(|model| {
                (model.id.as_str(), model.name.as_str(), model.efforts.iter().map(String::as_str).collect())
            })
            .collect();
        let all = vec!["low", "medium", "high", "xhigh"];
        let three = vec!["low", "medium", "high"];
        assert_eq!(
            got,
            [
                ("gemini-4-neon", "Gemini 4 Neon", all.clone()),
                ("gemini-4-carbon", "Gemini 4 Carbon", three.clone()),
                ("gemini-4-hydrogen", "Gemini 4 Hydrogen", all),
                ("gemini-pro-orchestrator-neon", "Orchestrator (Neon)", vec![]),
                ("gemini-pro-orchestrator", "Orchestrator (Carbon)", vec![]),
                ("gemini-pro-orchestrator-argon", "Orchestrator (Argon)", vec![]),
                ("claude-opus-5-5", "Claude Opus 5.5", three.clone()),
                ("claude-sonnet-5-5", "Claude Sonnet 5.5", three),
            ]
        );
        assert!(models
            .iter()
            .all(|model| !model.is_default && model.default_effort == model.resolved_default_effort()));
        assert_eq!(models[0].default_effort.as_deref(), Some("medium"));
        assert_eq!(models[3].default_effort, None);
        // A family without "medium" still resolves to a concrete default effort.
        let high_only = parse_models(
            "gemini-4-neon-high\tGemini 4 Neon (High)\ngemini-4-neon-xhigh\tGemini 4 Neon (XHigh)\n",
        );
        assert_eq!(high_only[0].default_effort.as_deref(), Some("xhigh"));
        // A variant alone in its family keeps its whole id and name.
        let lone = parse_models(
            "gpt-oss-120b-medium\tGPT OSS 120B (Medium)\ngemini-4-neon-high\tGemini 4 Neon (High)\n",
        );
        let lone: Vec<(&str, &str)> =
            lone.iter().map(|model| (model.id.as_str(), model.name.as_str())).collect();
        assert_eq!(
            lone,
            [
                ("gpt-oss-120b-medium", "GPT OSS 120B (Medium)"),
                ("gemini-4-neon-high", "Gemini 4 Neon (High)")
            ]
        );
        assert_eq!(without_level("Gemini 4 Neon (XHigh)", "xhigh"), "Gemini 4 Neon");
        assert_eq!(without_level("Orchestrator (Carbon)", "high"), "Orchestrator (Carbon)");
        assert_eq!(without_level("(High)", "high"), "(High)");
    }

    #[test]
    fn the_old_way_is_given_a_variant() {
        let variants: Vec<String> = listed(AGY_MODELS_1_5_17).into_iter().map(|entry| entry.id).collect();
        let arg = |model: &str, effort: Option<&str>| old_way_model(model, effort, &variants);
        let variant = |id: &str| (id.to_string(), false);
        // A family with the thread's effort; without one, its highest level.
        assert_eq!(arg("gemini-4-neon", Some("low")), variant("gemini-4-neon-low"));
        assert_eq!(arg("gemini-4-neon", None), variant("gemini-4-neon-xhigh"));
        assert_eq!(arg("gemini-4-carbon", None), variant("gemini-4-carbon-high"));
        // A level it does not have: its highest.
        assert_eq!(arg("gemini-4-carbon", Some("xhigh")), variant("gemini-4-carbon-high"));
        // A variant kept from before: its own level, or the thread's effort.
        assert_eq!(arg("gemini-4-neon-medium", None), variant("gemini-4-neon-medium"));
        assert_eq!(arg("gemini-4-neon-medium", Some("xhigh")), variant("gemini-4-neon-xhigh"));
        // No levels: as it is, with the thread's effort as `--effort`.
        assert_eq!(arg("gemini-pro-orchestrator", Some("high")), ("gemini-pro-orchestrator".into(), true));
        assert_eq!(
            arg("gemini-pro-orchestrator-argon", None),
            ("gemini-pro-orchestrator-argon".into(), true)
        );
        assert_eq!(arg("gemini-old-only", Some("high")), ("gemini-old-only".into(), true));
        // `agy models` could not be asked: a family and a level still make a variant.
        assert_eq!(old_way_model("gemini-4-neon", Some("low"), &[]), variant("gemini-4-neon-low"));
        assert_eq!(old_way_model("gemini-4-neon-high", None, &[]), variant("gemini-4-neon-high"));
        assert_eq!(old_way_model("gemini-4-neon", None, &[]), ("gemini-4-neon".into(), true));
    }

    #[test]
    fn signing_out_is_read_in_its_words() {
        for said in [
            "Error: please sign in to continue",
            "You are not logged in.",
            "oauth2: \"invalid_grant\" \"Token has been expired or revoked.\"",
            "authentication required",
        ] {
            assert!(says_signed_out(said), "{said}");
            assert_eq!(classify(said), ErrorKind::Auth, "{said}");
        }
        assert!(!says_signed_out(AGY_MODELS_1_5_17));
        assert!(!says_signed_out("Fetching available models..."));
    }

    #[test]
    fn the_old_way_note_says_why_in_plain_words() {
        assert_eq!(
            old_way(&OldWay::TooOld),
            "Antigravity is running in its older, simpler way here, so it cannot ask for your OK or take a message \
             while it works. This version of Antigravity is too old for the newer way; updating Antigravity fixes it."
        );
        assert_eq!(
            old_way(&OldWay::NotStarted("it took too long to start")),
            "Antigravity is running in its older, simpler way here, so it cannot ask for your OK or take a message \
             while it works. Its newer way did not start: it took too long to start."
        );
        // The program's words never get into it.
        let why = |said: &str| not_started(&anyhow!("{said}"));
        assert_eq!(why("Antigravity did not complete its startup handshake: Antigravity did not answer `initialize` in time"), "it took too long to start");
        assert_eq!(
            why("Antigravity could not start a session: Antigravity did not answer `session/new` in time"),
            "it took too long to start"
        );
        assert_eq!(why("Antigravity did not complete its startup handshake: Antigravity closed before answering `initialize`"), "it stopped while starting");
        assert_eq!(why("Antigravity is no longer running"), "it stopped while starting");
        assert_eq!(
            why("could not start Antigravity: access is denied (os error 5)"),
            "it could not be started"
        );
    }

    #[test]
    fn the_old_way_is_told_once_per_thread() {
        let folder = std::env::temp_dir().join(format!("octet-agy-told-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        assert!(first_time_the_old_way(&folder));
        assert!(!first_time_the_old_way(&folder));
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn permission_modes_map_to_what_the_cli_offers() {
        assert!(mode_args(PermissionMode::Ask, false).is_empty());
        assert_eq!(mode_args(PermissionMode::AcceptEdits, false), ["--mode", "accept-edits"]);
        assert_eq!(mode_args(PermissionMode::FullAuto, false), ["--dangerously-skip-permissions"]);
        assert!(mode_args(PermissionMode::FullAuto, true).is_empty());
    }

    #[test]
    fn legacy_translator_classifies_antigravity_troubles() {
        let shared = Mutex::new(Shared::default());
        let mut translator = Translator::default();

        let events = translator.translate(
            &json!({ "event": "result", "result": { "status": "ERROR", "error": "MODEL_CAPACITY_EXHAUSTED: no capacity available" } }),
            &shared,
        );
        assert!(matches!(
            &events[0],
            EventKind::Error { kind: ErrorKind::Overloaded, lasting: false, message }
            if message == AGY_OUT_OF_CAPACITY
        ));

        let events = translator.translate(
            &json!({ "event": "result", "result": { "status": "ERROR", "error": "Account suspended due to violation of terms" } }),
            &shared,
        );
        assert!(matches!(
            &events[0],
            EventKind::Error { kind: ErrorKind::Other, lasting: true, message }
            if message == AGY_ACCOUNT_PAUSED
        ));

        let events = translator.translate(
            &json!({ "event": "result", "result": { "status": "ERROR", "error": "SUBSCRIPTION_REQUIRED" } }),
            &shared,
        );
        assert!(matches!(
            &events[0],
            EventKind::Error { kind: ErrorKind::Other, lasting: true, message }
            if message == AGY_SUBSCRIPTION_REQUIRED
        ));

        // Personal quota still stays Limit.
        let events = translator.translate(
            &json!({ "event": "result", "result": { "status": "ERROR", "error": "Individual quota reached. Resets in 10m." } }),
            &shared,
        );
        assert!(matches!(&events[0], EventKind::Error { kind: ErrorKind::Limit, lasting: false, .. }));
    }
}
