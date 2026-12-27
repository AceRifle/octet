//! Claude Code adapter.
//!
//! Drives the official `claude` CLI in its streaming JSON mode, the same
//! interface Anthropic's own SDK uses. See `docs/protocols.md`.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use octet_core::event::{
    ApprovalDecision, ErrorKind, EventKind, Question, QuestionAnswer, QuestionOption, StopReason, Usage,
    QUESTION_DISMISSED,
};
use octet_core::model::{Attachment, PermissionMode, RateWindow};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin};
use tokio::sync::{oneshot, Mutex as AsyncMutex};

use crate::mcp::Handed;
use crate::process::{find_program, Program};
use crate::provider::CLAUDE;
use crate::{
    collect_stderr, looks_busy, looks_like_limit, looks_like_spending, looks_offline, stderr_text, Backend,
    BackendOut, CompactOutcome, OutTx, SessionConfig, SteerOutcome, ToolServer, ASK_TOOL, BROWSER_TOOLS,
    COMPUTER_TOOLS, DELEGATE_TOOL, NOTIFY_USER_TOOL, SECRET_TOOLS, SERVER_TOOLS, SKILL_TOOL, THREAD_TOOLS,
    TOOL_SERVER,
};

/// Octet's own tools, as Claude Code's `--allowedTools` names them: they
/// need no yes from Claude Code.
pub(crate) fn allowed_tools() -> String {
    [DELEGATE_TOOL, SKILL_TOOL]
        .into_iter()
        .chain(BROWSER_TOOLS)
        .chain(SERVER_TOOLS)
        .chain(SECRET_TOOLS)
        .chain([ASK_TOOL, NOTIFY_USER_TOOL])
        .chain(THREAD_TOOLS)
        .chain(COMPUTER_TOOLS)
        .map(|tool| format!("mcp__{TOOL_SERVER}__{tool}"))
        .collect::<Vec<_>>()
        .join(",")
}

/// What a thread that may only look cannot use. Read stays: an attached
/// picture is opened with it (see `user_message`).
const READ_ONLY_DISALLOWED: &str = "Edit,Write,MultiEdit,NotebookEdit";

/// Claude Code's own tools that Octet cannot serve, taken away from every
/// thread: its timers (a thread's program is stopped when quiet, so a
/// wake-up would never come). Its question with choices is served: see
/// [`ASK_USER_QUESTION`].
const NOT_SERVED: &str = "ScheduleWakeup,CronCreate,CronDelete,CronList,RemoteTrigger,Monitor";

/// Claude Code's own question with choices. It asks it through its
/// permission request (`can_use_tool`), in every permission mode; Octet
/// puts the question to the person (`EventKind::QuestionRequest`) and
/// answers the request with the person's answers ([`asked_answer`]). Its
/// own tool call and result are not shown beside the question: the
/// question stands for them (T3 Code hangs the request on the tool call's
/// own item, so the two are one there too).
const ASK_USER_QUESTION: &str = "AskUserQuestion";

/// How long Claude Code gets to take a new effort before it is started
/// again with it instead.
const EFFORT_ANSWER: Duration = Duration::from_secs(5);
/// How long Claude Code gets to say what is left of its limits.
const USAGE_ANSWER: Duration = Duration::from_secs(3);
/// How long Claude Code gets to say what was still queued when it stopped.
const INTERRUPT_ANSWER: Duration = Duration::from_secs(10);

/// The folder of the thread's own that Claude Code is given to read the
/// attached pictures from: `<thread's folder>/pictures`. Never the thread's
/// folder itself, whose tool-server file may hold secrets, and never a
/// folder that other threads' files are in.
pub(crate) fn pictures_dir(state_dir: &Path) -> PathBuf {
    state_dir.join("pictures")
}

/// Where Claude Code may go and what it may do there: the permission mode,
/// the thread's pictures folder as one more folder it can access
/// (`--add-dir`, so a picture is read without a yes), the tools Octet
/// cannot serve, and for a thread that may only look the tools that change
/// files, which stay refused in that folder too. `--add-dir` takes several
/// folders, so an option always follows it.
#[cfg(test)]
pub(crate) fn walls(permission: PermissionMode, read_only: bool, pictures: &Path) -> Vec<OsString> {
    walls_with_extras(permission, read_only, pictures, Path::new(""), &[])
}

fn dir_key(path: &Path) -> String {
    let text = path.to_string_lossy();
    let trimmed = text.trim_end_matches(['/', '\\']);
    let kept = if trimmed.is_empty() { text.as_ref() } else { trimmed };
    #[cfg(windows)]
    {
        kept.replace('/', "\\").to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        kept.to_string()
    }
}

pub(crate) fn walls_with_extras(
    permission: PermissionMode,
    read_only: bool,
    pictures: &Path,
    cwd: &Path,
    extra_dirs: &[PathBuf],
) -> Vec<OsString> {
    let refused = match read_only {
        true => format!("{NOT_SERVED},{READ_ONLY_DISALLOWED}"),
        false => NOT_SERVED.to_string(),
    };
    let mut args: Vec<OsString> = vec![
        "--permission-mode".into(),
        permission_flag(permission).into(),
        "--add-dir".into(),
        pictures.into(),
    ];
    let mut seen = std::collections::BTreeSet::new();
    seen.insert(dir_key(pictures));
    if !cwd.as_os_str().is_empty() {
        seen.insert(dir_key(cwd));
    }
    for dir in extra_dirs {
        if dir.as_os_str().is_empty() {
            continue;
        }
        if seen.insert(dir_key(dir)) {
            args.push("--add-dir".into());
            args.push(dir.into());
        }
    }
    args.push("--disallowedTools".into());
    args.push(refused.into());
    args
}

pub(crate) fn system_prompt_args(instructions: Option<&str>) -> Vec<&str> {
    match instructions.map(str::trim).filter(|text| !text.is_empty()) {
        Some(text) => vec!["--append-system-prompt", text],
        None => Vec::new(),
    }
}

pub struct ClaudeBackend {
    child: Child,
    job: Option<crate::process::ChildJob>,
    /// Written to by the backend and by the reader (which asks for the
    /// limits after a turn), one whole line at a time. `None` once given up
    /// at the stop, which is what ends Claude Code's input.
    stdin: Input,
    shared: Arc<Mutex<Shared>>,
    out: OutTx,
    /// The thread's pictures folder (`pictures_dir`).
    pictures: PathBuf,
    took_instructions: bool,
    /// When true, mid-turn steers return `SteerOutcome::Unsupported` so the
    /// runner interrupts active tools immediately and sends the steer next.
    fast_steer: bool,
}

/// The file Claude Code is given with `--mcp-config`: Octet's own tool
/// server and the user's (and the project's) own, in the format of its
/// `.mcp.json`. A program of the user's is Octet's launcher, without any
/// `env`; one on the web comes with its headers.
pub(crate) fn mcp_config(tools: Option<&ToolServer>, servers: &[Handed]) -> Value {
    let mut entries = serde_json::Map::new();
    for server in servers {
        match server {
            Handed::Program { name, command, args } => {
                entries.insert(name.clone(), json!({ "command": command, "args": args }));
            }
            Handed::Web { name, url, headers } => {
                entries.insert(name.clone(), json!({ "type": "http", "url": url, "headers": headers }));
            }
        }
    }
    // Octet's own comes last, so nothing can take its name.
    if let Some(tools) = tools {
        entries.insert(TOOL_SERVER.into(), json!({ "command": tools.command, "args": tools.args }));
    }
    json!({ "mcpServers": entries })
}

#[derive(Default)]
struct Shared {
    /// Permission prompts waiting for an answer, by request id.
    approvals: HashMap<String, PendingApproval>,
    interrupted: bool,
    error_reported: bool,
    session_id: Option<String>,
    context_used: Option<u64>,
    context_window: Option<u64>,
    /// Effective auto-compact fullness threshold (`50..=95`) for this thread.
    auto_compact_percent: Option<u8>,
    /// Last `CLAUDE_CODE_AUTO_COMPACT_WINDOW` value passed to Claude Code via
    /// `--settings` or `apply_flag_settings`.
    sent_auto_compact_window: Option<u64>,
    /// Cumulative `total_cost_usd` already reported by earlier turns in this Claude process.
    last_total_cost_usd: f64,
    /// Tokens from intermediate steered `result` frames (`queued_turn_count > 0`) folded into the final result.
    pending_input_tokens: u64,
    pending_output_tokens: u64,
    /// Control requests Octet sent that wait for their answer, by id.
    replies: HashMap<String, oneshot::Sender<Result<Value, String>>>,
    next_request: u64,
    /// What `init` says this Claude Code can do (`capabilities`).
    capabilities: Vec<String>,
    /// `get_usage` is not asked again: it was refused, went unanswered or
    /// had nothing to show.
    usage_off: bool,
    usage_asking: bool,
    /// The model of the account's model-scoped weekly allowance, as the
    /// last answer to `get_usage` named it ([`read_usage`]): what a
    /// `seven_day_overage_included` limit event is shown as. Until then
    /// such an event gives no window.
    scoped_model: Option<String>,
    /// A fork (`SessionConfig::fork`): the conversation `init` must name
    /// before anything Claude Code says is passed on.
    expect_session: Option<String>,
    /// The id of Claude Code's last answer in its conversation, and whether
    /// that is known for sure (not for a conversation picked up from
    /// before, whose last answer Octet was not told).
    last_answer: Option<String>,
    last_known: bool,
    /// The id Octet gave the message that began the turn, and where it
    /// stood once Claude Code took it: the last answer before it, when
    /// known (`None` until then).
    turn_message: Option<String>,
    turn_before: Option<Option<String>>,
    /// Its own questions with choices waiting for the person, by request id.
    questions: HashMap<String, PendingQuestion>,
    /// The ids of its own question's tool calls (`AskUserQuestion`), whose
    /// call and result the question stands for.
    asking: HashSet<String>,
}

struct PendingApproval {
    input: Value,
    suggestions: Option<Value>,
}

/// One of Claude Code's own questions with choices, waiting for the person.
struct PendingQuestion {
    /// The tool's input as Claude Code gave it: its `questions` go back
    /// with the answers.
    input: Value,
    /// Octet's id of each question shown, and the question's text, which
    /// Claude Code's answer is keyed by.
    keys: Vec<(String, String)>,
    /// The tool call it asks for, when Claude Code named it.
    tool_use_id: Option<String>,
}

/// Claude Code's `AskUserQuestion` input as Octet's questions, with the text
/// each is answered by. As T3 Code reads it (`claudeUserInputQuestions`,
/// `ClaudeAdapterV2.ts`): `{ questions: [{ question, header, options:
/// [{ label, description, preview? }], multiSelect }] }`, an input wrapped as
/// `{ type: "record", value }` too; a question without text and an option
/// without a label are left out; texts are trimmed. Unlike T3 Code an empty
/// header stays empty and an empty description is left out (the contract
/// allows both). Ids are `q1`, `q2`, … (Claude Code gives none); a typed
/// answer is always allowed.
fn asked_questions(input: &Value) -> Vec<(String, Question)> {
    let value = if input["type"] == "record" { &input["value"] } else { input };
    let Some(questions) = value["questions"].as_array() else { return Vec::new() };
    let text = |value: &Value| value.as_str().map(str::trim).unwrap_or_default().to_string();
    let mut found = Vec::new();
    for asked in questions.iter().filter(|asked| asked.is_object()) {
        let question = text(&asked["question"]);
        if question.is_empty() {
            continue;
        }
        let options = asked["options"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|option| option.is_object())
            .filter_map(|option| {
                let label = text(&option["label"]);
                let description = text(&option["description"]);
                (!label.is_empty()).then(|| QuestionOption {
                    label,
                    description: (!description.is_empty()).then_some(description),
                    preview: option["preview"].as_str().map(str::to_string),
                })
            })
            .collect();
        let id = format!("q{}", found.len() + 1);
        found.push((
            question.clone(),
            Question {
                id,
                header: text(&asked["header"]),
                question,
                options,
                multiple: asked["multiSelect"] == true,
                other: true,
            },
        ));
    }
    found
}

/// What Claude Code is answered for its own question still open when its
/// turn is stopped or ends: T3 Code's deny for a cancelled one
/// (`ClaudeAdapterV2.ts` 13771-13775, when the request's signal is aborted).
fn cancelled_answer() -> Value {
    json!({ "behavior": "deny", "message": "User cancelled tool execution." })
}

/// What Claude Code is answered for its own question: an allow with the
/// answers in the updated input, exactly as T3 Code sends it
/// (`ClaudeAdapterV2.ts`: `{ behavior: "allow", updatedInput: { questions:
/// toolInput.questions, answers: claudeSdkUserInputAnswers(…) },
/// toolUseID }`), where each answer is keyed by the question's text and
/// several values are joined with ", " (the chosen labels, then what was
/// typed); closed without an answer, a deny that says so.
fn asked_answer(pending: &PendingQuestion, answers: &[QuestionAnswer], dismissed: bool) -> Value {
    if dismissed {
        // As T3 Code's deny: no tool use id with it.
        return json!({ "behavior": "deny", "message": QUESTION_DISMISSED });
    }
    let mut response = {
        let mut keyed = serde_json::Map::new();
        for (id, text) in &pending.keys {
            let Some(answer) = answers.iter().find(|answer| &answer.id == id) else { continue };
            let mut values = answer.labels.clone();
            if !answer.text.trim().is_empty() {
                values.push(answer.text.clone());
            }
            keyed.insert(text.clone(), Value::String(values.join(", ")));
        }
        let value = if pending.input["type"] == "record" { &pending.input["value"] } else { &pending.input };
        json!({ "behavior": "allow",
                "updatedInput": { "questions": value["questions"].clone(), "answers": keyed } })
    };
    if let Some(id) = &pending.tool_use_id {
        response["toolUseID"] = json!(id);
    }
    response
}

pub fn permission_flag(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::Ask => "manual",
        PermissionMode::AcceptEdits => "acceptEdits",
        PermissionMode::Plan => "plan",
        PermissionMode::FullAuto => "bypassPermissions",
    }
}

/// How Octet names itself to Claude Code (`CLAUDE_CODE_ENTRYPOINT`).
pub const CLAUDE_ENTRYPOINT: &str = "octet";

/// Value to set for `CLAUDE_CODE_ENTRYPOINT`, or `None` to omit it.
/// Defaults to `Some("octet")` unless `OCTET_CLAUDE_ENTRYPOINT` overrides
/// or disables it (`""`, `"off"`, `"none"`, `"0"`, `"false"`).
pub fn claude_entrypoint() -> Option<String> {
    claude_entrypoint_from(std::env::var("OCTET_CLAUDE_ENTRYPOINT").ok().as_deref())
}

fn claude_entrypoint_from(raw: Option<&str>) -> Option<String> {
    let Some(value) = raw else {
        return Some(CLAUDE_ENTRYPOINT.to_string());
    };
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("off")
        || trimmed.eq_ignore_ascii_case("none")
        || trimmed == "0"
        || trimmed.eq_ignore_ascii_case("false")
    {
        return None;
    }
    Some(trimmed.to_string())
}

/// Seconds Claude Code gives the guard's hook.
const GUARD_TIMEOUT: u64 = if cfg!(windows) { 30 } else { 10 };

/// How long Claude Code keeps conversations before its startup clean-up
/// sweep removes them (10 years), passed via `--settings` without touching
/// `CLAUDE_CONFIG_DIR`.
pub const CLEANUP_PERIOD_DAYS: u32 = 3650;

/// Default context window assumed before Claude Code reports `modelUsage`.
const DEFAULT_CLAUDE_CONTEXT_WINDOW: u64 = 1_000_000;

/// Compute the `CLAUDE_CODE_AUTO_COMPACT_WINDOW` value to pass to Claude Code
/// so its internal 400k cap does not fire prematurely on 1M-context models and
/// Octet's own auto-compact threshold gets clean headroom.
pub(crate) fn claude_auto_compact_window(model_window: u64, auto_compact_percent: Option<u8>) -> u64 {
    match auto_compact_percent {
        Some(pct) => {
            let limit = model_window.saturating_mul(u64::from(pct)) / 100;
            model_window.min(limit.saturating_add(33_000).max(100_000))
        }
        None => model_window,
    }
}

/// The streaming arguments shared by a real session and model discovery.
/// The settings Octet hands Claude Code (`--settings`): one `PreToolUse`
/// hook for the commands, which runs `octet __guard claude <switch>`
/// directly (the exec form: no shell in between). It refuses with exit
/// code 2 and the reason on its standard error.
pub(crate) fn guard_settings(guard: &crate::Guard) -> Value {
    json!({
        "hooks": {
            "PreToolUse": [{
                "matcher": "Bash|PowerShell",
                "hooks": [{
                    "type": "command",
                    "command": guard.program.to_string_lossy(),
                    "args": ["__guard", "claude", guard.switch.to_string_lossy()],
                    "timeout": GUARD_TIMEOUT,
                }],
            }],
        },
    })
}

/// The settings file Octet hands Claude Code on every thread start
/// (`--settings`): keeps conversations for 10 years, syncs
/// `CLAUDE_CODE_AUTO_COMPACT_WINDOW`, enables `ultracode` and
/// `ENABLE_TOOL_SEARCH` when requested, and includes the command guard hook
/// when the guard is on.
pub(crate) fn thread_settings(
    guard: Option<&crate::Guard>,
    auto_compact_window: u64,
    ultracode: bool,
    tool_search: bool,
) -> Value {
    let mut settings = json!({
        "cleanupPeriodDays": CLEANUP_PERIOD_DAYS,
        "env": {
            "CLAUDE_CODE_AUTO_COMPACT_WINDOW": auto_compact_window.to_string(),
        },
    });
    if tool_search {
        settings["env"]["ENABLE_TOOL_SEARCH"] = json!("true");
    }
    if ultracode {
        settings["ultracode"] = json!(true);
    }
    if let Some(guard) = guard {
        if let Some(hooks) = guard_settings(guard).get("hooks").cloned() {
            settings["hooks"] = hooks;
        }
    }
    settings
}

/// Return the next `CLAUDE_CODE_AUTO_COMPACT_WINDOW` value to send via
/// `apply_flag_settings` when it differs from what was last sent, recording it
/// as sent.
fn take_auto_compact_window_update(shared: &Mutex<Shared>) -> Option<u64> {
    let mut shared = shared.lock().unwrap();
    let model_window = shared.context_window.unwrap_or(DEFAULT_CLAUDE_CONTEXT_WINDOW);
    let desired = claude_auto_compact_window(model_window, shared.auto_compact_percent);
    if shared.sent_auto_compact_window == Some(desired) {
        return None;
    }
    shared.sent_auto_compact_window = Some(desired);
    Some(desired)
}

pub(crate) fn base_args() -> Vec<&'static str> {
    vec!["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"]
}

pub(crate) fn program() -> Result<Program> {
    find_program(&CLAUDE)
}

impl ClaudeBackend {
    pub async fn spawn(config: SessionConfig, out: OutTx) -> Result<Self> {
        // There from the start, so the folder Claude Code is given exists
        // before the first picture.
        let pictures = pictures_dir(&config.state_dir);
        std::fs::create_dir_all(&pictures).with_context(|| format!("cannot make {}", pictures.display()))?;
        let mut cmd = program()?.command();
        #[cfg(unix)]
        cmd.process_group(0);
        cmd.args(base_args())
            // Each message Octet writes comes back with the id Octet gave
            // it, which says where it stands among the answers.
            .args([
                "--include-partial-messages",
                "--replay-user-messages",
                "--permission-prompt-tool",
                "stdio",
            ])
            .args(walls_with_extras(
                config.permission,
                config.read_only,
                &pictures,
                &config.cwd,
                &config.extra_dirs,
            ))
            .current_dir(&config.cwd)
            // Claude Code's own updater must not change the program under
            // a running thread (documented: background updates only).
            .env("DISABLE_AUTOUPDATER", "1");
        if !config.omit_entrypoint {
            if let Some(entrypoint) = claude_entrypoint() {
                cmd.env("CLAUDE_CODE_ENTRYPOINT", entrypoint);
            }
        }
        // "default" is the CLI's own recommended model: let it choose.
        if config.target.model != "default" {
            cmd.args(["--model", &config.target.model]);
        }
        if let Some(effort) = &config.target.effort {
            cmd.args(["--effort", effort]);
        }
        let sys_args = system_prompt_args(config.instructions.as_deref());
        let took_instructions = !sys_args.is_empty();
        if took_instructions {
            cmd.args(&sys_args);
        }
        if let Some(session) = &config.resume {
            cmd.args(["--resume", session]);
        }
        // Its own conversation picked up as a new one (going back, a fork):
        // with the id Octet chose, which `init` must then name.
        let fork = config.fork.as_ref().filter(|_| config.resume.is_some());
        if let Some(fork) = fork {
            cmd.args(["--fork-session", "--session-id", &fork.session_id]);
            if let Some(at) = &fork.at {
                // Not in `--help`: the Agent SDK's `resumeSessionAt`.
                cmd.args(["--resume-session-at", at]);
            }
        }
        if let Some(profile) = &config.profile_dir {
            cmd.env(CLAUDE.profile_env, profile);
        }
        let (handed, left_out) =
            crate::mcp::hand_over(&config.mcp_servers, config.mcp_launcher.as_ref(), &crate::mcp::from_env);
        for text in left_out {
            let _ = out.send(BackendOut::Event(EventKind::Info { text }));
        }
        if config.tools.is_some() || !handed.is_empty() {
            let file = match &config.tools {
                Some(tools) => tools.config_file.clone(),
                None => config.state_dir.join("tools.json"),
            };
            let servers = mcp_config(config.tools.as_ref(), &handed);
            // A tool server on the web may come with secrets (a key in
            // `headers`), so this file is for its owner's eyes only. It
            // lives in the thread's private folder under Octet's home, and
            // Claude Code is the one program handed it. (A program's `env`
            // is not in it: Octet's launcher reads that from the user's file.)
            octet_core::paths::write_private(&file, &serde_json::to_vec_pretty(&servers)?)
                .with_context(|| format!("cannot write {}", file.display()))?;
            cmd.arg("--mcp-config").arg(&file);
        }
        if config.tools.is_some() {
            // Octet's own tools need no extra yes: loading a skill only reads
            // text, a sub-agent asks for its own permissions like any thread,
            // and the browser tools ask through Octet.
            cmd.args(["--allowedTools", &allowed_tools()]);
            // A sub-agent may work for a long time (milliseconds).
            cmd.env("MCP_TOOL_TIMEOUT", "14400000");
        }
        // Always pass `--settings` so Claude Code keeps conversations for 10
        // years without Octet ever writing into `CLAUDE_CONFIG_DIR`. When the
        // command guard is on, its `PreToolUse` hook is included in the same
        // file (hooks of the user's own settings are added to it, never
        // replaced).
        let guard = config.guard.as_ref().filter(|guard| crate::Guard::on(Some(guard)));
        let initial_window =
            claude_auto_compact_window(DEFAULT_CLAUDE_CONTEXT_WINDOW, config.auto_compact_percent);
        let ultracode = config.target.option_bool("ultracode");
        let file = config.state_dir.join("claude-settings.json");
        octet_core::paths::write_private(
            &file,
            &serde_json::to_vec_pretty(&thread_settings(
                guard,
                initial_window,
                ultracode,
                config.claude_tool_search,
            ))?,
        )
        .with_context(|| format!("cannot write {}", file.display()))?;
        cmd.arg("--settings").arg(&file);

        let mut child = cmd.spawn().context("could not start Claude Code")?;
        let job = crate::process::ChildJob::assign(&child);
        let stdin = child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
        let stderr = collect_stderr(child.stderr.take().ok_or_else(|| anyhow!("no stderr"))?);

        let shared = Arc::new(Mutex::new(Shared {
            expect_session: fork.map(|fork| fork.session_id.clone()),
            last_answer: config.last_answer.clone(),
            // A new conversation has no answers yet; one picked up is known
            // only when Octet was told its last answer.
            last_known: config.resume.is_none() || config.last_answer.is_some(),
            auto_compact_percent: config.auto_compact_percent,
            sent_auto_compact_window: Some(initial_window),
            ..Shared::default()
        }));
        let stdin = Arc::new(AsyncMutex::new(Some(stdin)));
        let reader = Reader { shared: shared.clone(), stdin: stdin.clone(), out: out.clone() };
        tokio::spawn(reader.run(stdout, stderr));

        Ok(Self {
            child,
            job,
            stdin,
            shared,
            out,
            pictures,
            took_instructions,
            fast_steer: config.fast_steer,
        })
    }

    /// The user's message: its text with the list of attached files, and a
    /// line for each picture saying where its copy in the thread's pictures
    /// folder is, for Claude Code to open with its Read tool. Pictures are
    /// never sent as image blocks. It goes with an id of Octet's, which
    /// Claude Code says back (`--replay-user-messages`) when it takes it:
    /// for a message that begins a turn, that is where it stands among the
    /// answers.
    async fn user_message(
        &mut self,
        text: &str,
        attachments: &[Attachment],
        begins_turn: bool,
    ) -> Result<()> {
        let content = crate::with_picture_paths(text, attachments, &self.pictures, &self.out).await;
        let uuid = octet_core::new_uuid();
        if begins_turn {
            let mut shared = self.shared.lock().unwrap();
            shared.turn_message = Some(uuid.clone());
            shared.turn_before = None;
        }
        let message = json!({
            "type": "user",
            "uuid": uuid,
            "parent_tool_use_id": null,
            "message": { "role": "user", "content": content },
        });
        write_line(&self.stdin, &message).await
    }
}

/// Claude Code's input, shared by the backend and its reader; `None` once
/// given up.
type Input = Arc<AsyncMutex<Option<ChildStdin>>>;

/// Write one line to Claude Code.
async fn write_line(stdin: &AsyncMutex<Option<ChildStdin>>, value: &Value) -> Result<()> {
    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    let mut stdin = stdin.lock().await;
    let stdin = stdin.as_mut().ok_or_else(|| anyhow!("Claude Code is no longer running"))?;
    stdin.write_all(&line).await.context("Claude Code is no longer running")?;
    stdin.flush().await?;
    Ok(())
}

/// Send a control request. Its answer arrives on the reader, which hands
/// it to the receiver given back: `Ok` the answer's `response`, `Err` an
/// error answer's words.
async fn control(
    stdin: &AsyncMutex<Option<ChildStdin>>,
    shared: &Mutex<Shared>,
    request: Value,
) -> Result<oneshot::Receiver<Result<Value, String>>> {
    let (tx, rx) = oneshot::channel();
    let id = {
        let mut shared = shared.lock().unwrap();
        shared.next_request += 1;
        let id = format!("octet-{}", shared.next_request);
        shared.replies.insert(id.clone(), tx);
        id
    };
    let sent =
        write_line(stdin, &json!({ "type": "control_request", "request_id": id, "request": request })).await;
    if sent.is_err() {
        shared.lock().unwrap().replies.remove(&id);
    }
    sent.map(|()| rx)
}

/// A control request and its answer within `wait`. `None`: it could not
/// be sent, or no answer came in time.
async fn ask(
    stdin: &AsyncMutex<Option<ChildStdin>>,
    shared: &Mutex<Shared>,
    request: Value,
    wait: Duration,
) -> Option<Result<Value, String>> {
    let answer = control(stdin, shared, request).await.ok()?;
    tokio::time::timeout(wait, answer).await.ok()?.ok()
}

/// What reads Claude Code's output.
struct Reader {
    shared: Arc<Mutex<Shared>>,
    stdin: Input,
    out: OutTx,
}

impl Reader {
    async fn run(
        self,
        stdout: tokio::process::ChildStdout,
        stderr: Arc<Mutex<std::collections::VecDeque<String>>>,
    ) {
        let mut lines = BufReader::new(stdout).lines();
        let mut turn_open = false;
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
            if !fork_taken(&message, &self.shared) {
                // Not the conversation asked for: nothing of it is passed
                // on, and the runner starts a new one that is told.
                let _ = self.out.send(BackendOut::ForkRefused);
                return;
            }
            if message["type"] == "control_response" {
                answered(&message, &self.shared);
                continue;
            }
            if let Some(running) = background_running(&message) {
                if self.out.send(BackendOut::Background { running }).is_err() {
                    return;
                }
                continue;
            }
            if let Some(point) = turn_point(&message, &self.shared) {
                if self.out.send(point).is_err() {
                    return;
                }
            }
            let mut ended = false;
            for kind in translate(&message, &self.shared) {
                match &kind {
                    EventKind::TurnCompleted { stop, .. } => {
                        turn_open = false;
                        ended = *stop == StopReason::Completed;
                    }
                    EventKind::AssistantDelta { .. } | EventKind::ToolCall { .. } => turn_open = true,
                    _ => {}
                }
                if self.out.send(BackendOut::Event(kind)).is_err() {
                    return;
                }
            }
            if ended {
                self.sync_auto_compact_window();
                self.ask_usage();
            }
        }
        if self.shared.lock().unwrap().expect_session.is_some() {
            // It stopped before it named its conversation (an option it
            // does not know, a conversation it cannot find).
            let _ = self.out.send(BackendOut::ForkRefused);
            return;
        }
        // Give stderr a moment to arrive before describing the exit.
        tokio::time::sleep(Duration::from_millis(100)).await;
        let detail = stderr_text(&stderr);
        let error = (turn_open || !detail.is_empty()).then(|| {
            if detail.is_empty() {
                "Claude Code stopped unexpectedly".to_string()
            } else {
                format!("Claude Code stopped: {detail}")
            }
        });
        let _ = self.out.send(BackendOut::Exited { error });
    }

    /// Push an updated `CLAUDE_CODE_AUTO_COMPACT_WINDOW` via
    /// `apply_flag_settings` when `result.modelUsage` revealed a different
    /// context window than what was sent at spawn.
    fn sync_auto_compact_window(&self) {
        let Some(window) = take_auto_compact_window_update(&self.shared) else { return };
        let (stdin, shared) = (self.stdin.clone(), self.shared.clone());
        tokio::spawn(async move {
            let request = json!({
                "subtype": "apply_flag_settings",
                "settings": { "env": { "CLAUDE_CODE_AUTO_COMPACT_WINDOW": window.to_string() } }
            });
            let _ = ask(&stdin, &shared, request, EFFORT_ANSWER).await;
        });
    }

    /// After a turn that went well, ask the running Claude Code what is
    /// left of the account's limits (`get_usage`, known only from another
    /// app's code). Shown only, never a limit. Any error answer, an answer
    /// with nothing to show, or none within three seconds, and this
    /// Claude Code is not asked again; nothing is said of it.
    fn ask_usage(&self) {
        {
            let mut shared = self.shared.lock().unwrap();
            if shared.usage_off || shared.usage_asking {
                return;
            }
            shared.usage_asking = true;
        }
        let (stdin, shared, out) = (self.stdin.clone(), self.shared.clone(), self.out.clone());
        tokio::spawn(async move {
            let answer = ask(&stdin, &shared, usage_request(), USAGE_ANSWER).await;
            let reading = match answer {
                Some(Ok(answer)) => Some(read_usage(&answer).unwrap_or_default()),
                _ => None,
            };
            let windows =
                reading.as_ref().map(|(windows, _)| windows.clone()).filter(|windows| !windows.is_empty());
            {
                let mut shared = shared.lock().unwrap();
                shared.usage_asking = false;
                shared.usage_off |= windows.is_none();
                if let Some((_, scoped_model)) = reading {
                    shared.scoped_model = scoped_model;
                }
            }
            if let Some(windows) = windows {
                let _ = out.send(BackendOut::Notice(EventKind::UsageWindows { windows }));
            }
        });
    }
}

/// For a fork: whether the line may be passed on. Until `init` names the
/// conversation Octet asked for, only lines that say nothing of the
/// conversation are (the message said back, other `system` lines, limits,
/// answers to control requests); `init` with another conversation, and
/// anything else first, means the fork was not taken.
fn fork_taken(message: &Value, shared: &Mutex<Shared>) -> bool {
    let mut shared = shared.lock().unwrap();
    let Some(expected) = shared.expect_session.clone() else { return true };
    match message["type"].as_str().unwrap_or_default() {
        "system" if message["subtype"] == "init" => {
            if message["session_id"].as_str() == Some(expected.as_str()) {
                shared.expect_session = None;
                true
            } else {
                false
            }
        }
        "system" | "user" | "rate_limit_event" | "control_response" => true,
        _ => false,
    }
}

/// Hand an answer to a control request to whoever waits for it.
fn answered(message: &Value, shared: &Mutex<Shared>) {
    let response = &message["response"];
    let Some(id) = response["request_id"].as_str() else { return };
    let Some(waiting) = shared.lock().unwrap().replies.remove(id) else { return };
    let answer = match response["subtype"].as_str() {
        Some("success") => Ok(response["response"].clone()),
        _ => Err(response["error"].as_str().unwrap_or("Claude Code refused the request").to_string()),
    };
    let _ = waiting.send(answer);
}

/// At the `result` that ends a turn: where the turn's message stood in
/// Claude Code's conversation (`BackendOut::Point`), told before the turn's
/// end so that the runner keeps it with the message.
fn turn_point(message: &Value, shared: &Mutex<Shared>) -> Option<BackendOut> {
    if message["type"] != "result" || message["queued_turn_count"].as_u64().unwrap_or(0) > 0 {
        return None;
    }
    let mut shared = shared.lock().unwrap();
    shared.turn_message = None;
    let before = shared.turn_before.take().flatten();
    let session_id = shared.session_id.clone()?;
    let after = shared.last_known.then(|| shared.last_answer.clone()).flatten();
    Some(BackendOut::Point { session_id, before, after })
}

/// The usage windows in an answer to `get_usage`: `None` when it has none
/// to give. Its shape is known only from another app's reading of it, so
/// what does not fit is left out.
fn usage_windows(answer: &Value) -> Option<Vec<RateWindow>> {
    read_usage(answer).map(|(windows, _)| windows)
}

/// [`usage_windows`], and the model the account's model-scoped weekly
/// allowance belongs to: the first `model_scoped` entry that gave a
/// window (T3 Code's reading: the rate-limit events of a turn name that
/// allowance `seven_day_overage_included`, without the model).
///
/// `rate_limits.model_scoped` is an array of `{display_name, utilization,
/// resets_at}`, one per model with its own weekly allowance (Fable's);
/// each becomes `weekly (<display_name>)`, the name a `seven_day_*` object
/// with a `display_name` gets, and when both give the same name it is
/// one row.
fn read_usage(answer: &Value) -> Option<(Vec<RateWindow>, Option<String>)> {
    if answer["rate_limits_available"] != true {
        return None;
    }
    let limits = answer["rate_limits"].as_object()?;
    let mut windows = Vec::new();
    for (kind, entry) in limits {
        if kind != "five_hour" && kind != "seven_day" && !kind.starts_with("seven_day_") {
            continue;
        }
        let Some(entry) = entry.as_object() else { continue };
        let name = match display_name(entry) {
            Some(model) if kind.starts_with("seven_day_") => format!("weekly ({model})"),
            _ => window_name(kind),
        };
        windows.extend(usage_window(name, entry));
    }
    let mut scoped = None;
    let entries = limits.get("model_scoped").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    for entry in entries.iter().filter_map(Value::as_object) {
        let Some(model) = display_name(entry) else { continue };
        let name = format!("weekly ({model})");
        if windows.iter().any(|window| window.name == name) {
            scoped.get_or_insert_with(|| model.to_string());
            continue;
        }
        if let Some(window) = usage_window(name, entry) {
            windows.push(window);
            scoped.get_or_insert_with(|| model.to_string());
        }
    }
    Some((windows, scoped))
}

/// One entry of `get_usage`'s `rate_limits` as a window named `name`:
/// `None` when it has neither a usable share used nor a reset time.
fn usage_window(name: String, entry: &serde_json::Map<String, Value>) -> Option<RateWindow> {
    let used_percent = entry
        .get("utilization")
        .and_then(Value::as_f64)
        .filter(|used| used.is_finite() && (0.0..=100.0).contains(used));
    let resets_at = entry
        .get("resets_at")
        .and_then(Value::as_str)
        .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
        .map(|at| at.with_timezone(&Utc));
    (used_percent.is_some() || resets_at.is_some()).then_some(RateWindow { name, used_percent, resets_at })
}

fn display_name(entry: &serde_json::Map<String, Value>) -> Option<&str> {
    entry.get("display_name").and_then(Value::as_str).map(str::trim).filter(|model| !model.is_empty())
}

/// How long a Claude Code started only for its limits gets to answer
/// `get_usage` once it has answered `initialize`.
const USAGE_CHECK_ANSWER: Duration = Duration::from_secs(8);

/// How long the second Claude Code of a check ([`usage_now`], after an
/// inconclusive answer) gets to answer `initialize`.
const SECOND_LOOK_ANSWER: Duration = Duration::from_secs(8);

/// Payload for Claude Code's `get_usage` control request. `skip_behaviors`
/// skips scanning local transcripts on disk, keeping the probe fast.
fn usage_request() -> Value {
    json!({ "subtype": "get_usage", "skip_behaviors": true })
}

/// Full control-request envelope for a standalone `get_usage` probe.
fn usage_control_request(id: &str) -> Value {
    json!({ "type": "control_request", "request_id": id, "request": usage_request() })
}

/// Where Claude Code's enterprise-managed MCP config lives on this OS.
pub(crate) fn managed_mcp_path() -> &'static Path {
    #[cfg(windows)]
    {
        Path::new(r"C:\Program Files\ClaudeCode\managed-mcp.json")
    }
    #[cfg(target_os = "macos")]
    {
        Path::new("/Library/Application Support/ClaudeCode/managed-mcp.json")
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        Path::new("/etc/claude-code/managed-mcp.json")
    }
}

/// Scratch directory for a standalone Claude Code probe (`catalog`,
/// `usage_now`, `signed_out_now`). Holds `settings.json` and `mcp.json` so no
/// inline JSON is passed on the command line (which `cmd.exe` mangles for
/// `.cmd`/`.bat` wrappers on Windows), and gives the probe an empty `cwd` so
/// it cannot pick up a project's `.claude/` or hold a directory handle.
/// Cleaned up on drop (held by `ShortRun::holding` until the process exits).
pub(crate) struct ProbeDir {
    dir: PathBuf,
}

impl ProbeDir {
    pub(crate) fn new() -> Result<Self> {
        let dir = std::env::temp_dir().join(format!("octet-probe-{}", octet_core::new_uuid()));
        std::fs::create_dir_all(&dir).with_context(|| format!("could not create {}", dir.display()))?;
        let probe = Self { dir };
        let settings = json!({ "disableAllHooks": true, "cleanupPeriodDays": CLEANUP_PERIOD_DAYS });
        octet_core::paths::write_private(&probe.settings_path(), &serde_json::to_vec(&settings)?)?;
        octet_core::paths::write_private(&probe.mcp_path(), br#"{"mcpServers":{}}"#)?;
        Ok(probe)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.dir
    }

    pub(crate) fn settings_path(&self) -> PathBuf {
        self.dir.join("settings.json")
    }

    pub(crate) fn mcp_path(&self) -> PathBuf {
        self.dir.join("mcp.json")
    }
}

impl Drop for ProbeDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Probe-hygiene flags for a standalone Claude Code start: no session files,
/// no user/project setting sources, no slash commands, no hooks, no MCP
/// servers (and `--strict-mcp-config` when no enterprise managed MCP file is
/// present).
fn usage_probe_args(settings: &Path, mcp: &Path, has_managed_mcp: bool) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> = vec![
        "--no-session-persistence".into(),
        "--setting-sources".into(),
        "".into(),
        "--disable-slash-commands".into(),
        "--settings".into(),
        settings.as_os_str().to_owned(),
        "--mcp-config".into(),
        mcp.as_os_str().to_owned(),
    ];
    if !has_managed_mcp {
        args.push("--strict-mcp-config".into());
    }
    args
}

/// Whether Claude Code's `initialize` answer says nobody is signed in
/// (`account.tokenSource == "none"`).
fn signed_out_at_start(init: &Value) -> bool {
    init.get("account")
        .and_then(Value::as_object)
        .and_then(|account| account.get("tokenSource"))
        .and_then(Value::as_str)
        == Some("none")
}

/// Interpret an answer to a standalone `get_usage` probe together with the
/// `initialize` answer from the same start: the rate-limit windows when
/// available; [`Reading::SignedOut`] when `initialize`'s `account` names a
/// non-empty `subscriptionType` and `get_usage` reports a present, null
/// `subscription_type` (a refused renewal that just erased the sign-in), or
/// as a fallback for an older program whose `initialize` answer has no
/// `account.tokenSource` key when `get_usage` reports
/// `rate_limits_available: false` and a present, null `subscription_type`;
/// or `None` when nothing usable was returned (such as a plan named without
/// limits, which cannot be told from being offline).
fn usage_reading(init: &Value, usage: &Value) -> Option<crate::usage_check::Reading> {
    if let Some(windows) = usage_windows(usage).filter(|windows| !windows.is_empty()) {
        return Some(crate::usage_check::Reading::UsageWindows { windows });
    }
    let account = init.get("account").and_then(Value::as_object);
    let named_plan = account
        .and_then(|account| account.get("subscriptionType"))
        .and_then(Value::as_str)
        .is_some_and(|plan| !plan.trim().is_empty());
    let null_subscription = usage.get("subscription_type") == Some(&Value::Null);
    if named_plan && null_subscription {
        return Some(crate::usage_check::Reading::SignedOut);
    }
    let has_token_source = account.is_some_and(|account| account.contains_key("tokenSource"));
    if !has_token_source && usage["rate_limits_available"] == false && null_subscription {
        return Some(crate::usage_check::Reading::SignedOut);
    }
    None
}

/// Whether an inconclusive `get_usage` answer from a program that looked
/// signed in is worth a second start: `initialize`'s `account` names a
/// non-empty `subscriptionType`, and [`usage_reading`] still has nothing to
/// say (no usable windows, `subscription_type` not null). Claude Code that
/// was just refused a renewal erases its sign-in right after such an answer,
/// so a second start's `initialize` can tell whether it is signed out.
fn worth_second_look(init: &Value, usage: &Value) -> bool {
    let named_plan = init
        .get("account")
        .and_then(Value::as_object)
        .and_then(|account| account.get("subscriptionType"))
        .and_then(Value::as_str)
        .is_some_and(|plan| !plan.trim().is_empty());
    named_plan && usage_reading(init, usage).is_none()
}

/// Build a standalone probe command for Claude Code (model discovery or
/// usage checks): no session files, no hooks, no MCP servers, no auto-update
/// or IDE auto-connect, empty scratch `cwd`, scoped to `profile_dir` when given.
pub(crate) fn probe_command(profile_dir: Option<&Path>) -> Result<(tokio::process::Command, ProbeDir)> {
    let probe_dir = ProbeDir::new()?;
    let mut cmd = program()?.command();
    cmd.current_dir(probe_dir.path())
        .args(base_args())
        .args(usage_probe_args(
            &probe_dir.settings_path(),
            &probe_dir.mcp_path(),
            managed_mcp_path().exists(),
        ))
        .env("DISABLE_AUTOUPDATER", "1")
        .env("ENABLE_CLAUDEAI_MCP_SERVERS", "false")
        .env("CLAUDE_CODE_AUTO_CONNECT_IDE", "0")
        .env("CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL", "1");
    if let Some(entrypoint) = claude_entrypoint() {
        cmd.env("CLAUDE_CODE_ENTRYPOINT", entrypoint);
    }
    if let Some(profile) = profile_dir {
        cmd.env(CLAUDE.profile_env, profile);
    }
    #[cfg(unix)]
    cmd.process_group(0);
    Ok((cmd, probe_dir))
}

/// What is left of the limits of the account in `profile_dir`, from a
/// Claude Code started for nothing else, as the model list's start is
/// (`catalog`): `initialize` (which already says `account.tokenSource: "none"`
/// when nobody is signed in, returning [`Reading::SignedOut`] without asking
/// `get_usage`), then `get_usage`, read as after a turn ([`usage_reading`]).
/// No message is sent, so no turn is run. When that answer is inconclusive
/// although the program looked signed in ([`worth_second_look`]), Claude Code
/// is started once more, after the first has ended, and asked `initialize`
/// only: a refused renewal erases the sign-in right after such an answer, so
/// [`Reading::SignedOut`] when it now says so ([`signed_out_now`]).
/// `None` when it could not be started,
/// did not answer within its own short time, refused, or had nothing to show.
/// Its input is closed and the program is ended gently on every path; if the
/// wait for `get_usage` or the caller's wait runs out, a background task gives
/// it [`crate::process::given_up_grace`] before ending its tree.
pub(crate) async fn usage_now(profile_dir: Option<&Path>) -> Option<crate::usage_check::Reading> {
    let (mut cmd, probe_dir) = probe_command(profile_dir).ok()?;
    let mut run = crate::process::ShortRun::new(cmd.spawn().ok()?).holding(probe_dir);
    // `Some((reading, second_look))` when the program answered, refused or
    // closed; `None` when the wait for `get_usage` ran out (then `run` is
    // dropped so a background task gives it `given_up_grace` without
    // delaying the caller).
    let outcome: Option<(Option<crate::usage_check::Reading>, bool)> = async {
        let Some(mut stdin) = run.child().stdin.take() else { return Some((None, false)) };
        let Some(stdout) = run.child().stdout.take() else { return Some((None, false)) };
        // Read and dropped, so that it never stops for want of a reader.
        let Some(stderr) = run.child().stderr.take() else { return Some((None, false)) };
        let _stderr = collect_stderr(stderr);
        let mut lines = BufReader::new(stdout).lines();
        let Some(init_answer) = probe_initialize(&mut stdin, &mut lines).await else {
            return Some((None, false));
        };
        if signed_out_at_start(&init_answer) {
            return Some((Some(crate::usage_check::Reading::SignedOut), false));
        }
        let ask = usage_control_request("octet-usage");
        if stdin.write_all(format!("{ask}\n").as_bytes()).await.is_err() || stdin.flush().await.is_err() {
            return Some((None, false));
        }
        match tokio::time::timeout(USAGE_CHECK_ANSWER, probe_answer(&mut lines, "octet-usage")).await {
            Ok(Some(usage)) => {
                Some((usage_reading(&init_answer, &usage), worth_second_look(&init_answer, &usage)))
            }
            Ok(None) => Some((None, false)),
            Err(_) => None,
        }
    }
    .await;
    let (reading, second_look) = outcome?;
    run.end().await;
    if second_look && signed_out_now(profile_dir).await {
        return Some(crate::usage_check::Reading::SignedOut);
    }
    reading
}

/// The answer to one control request of a probe start: what it carries when
/// it went well (as `answered` reads it), `None` when refused or closed.
async fn probe_answer(
    lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    id: &str,
) -> Option<Value> {
    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
        let response = &message["response"];
        if message["type"] == "control_response" && response["request_id"] == id {
            return (response["subtype"] == "success").then(|| response["response"].clone());
        }
    }
    None
}

/// Ask a probe start `initialize` and wait for its answer (`None` when it
/// could not be asked, refused or closed).
async fn probe_initialize(
    stdin: &mut tokio::process::ChildStdin,
    lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
) -> Option<Value> {
    let init = json!({
        "type": "control_request",
        "request_id": "octet-init",
        "request": { "subtype": "initialize" },
    });
    if stdin.write_all(format!("{init}\n").as_bytes()).await.is_err() || stdin.flush().await.is_err() {
        return None;
    }
    probe_answer(lines, "octet-init").await
}

/// The second start of a [`usage_now`] check: Claude Code started the same
/// way and asked `initialize` only. `true` when it says nobody is signed in
/// ([`signed_out_at_start`]); `false` when it could not be started, still
/// says signed in, refused, closed, or did not answer within
/// [`SECOND_LOOK_ANSWER`] (then it is dropped, and a background task gives it
/// [`crate::process::given_up_grace`]). Ended gently otherwise.
async fn signed_out_now(profile_dir: Option<&Path>) -> bool {
    let Ok((mut cmd, probe_dir)) = probe_command(profile_dir) else { return false };
    let Ok(child) = cmd.spawn() else { return false };
    let mut run = crate::process::ShortRun::new(child).holding(probe_dir);
    // `Some(signed_out)` when it answered, refused or closed; `None` when
    // the wait ran out.
    let outcome: Option<bool> = async {
        let Some(mut stdin) = run.child().stdin.take() else { return Some(false) };
        let Some(stdout) = run.child().stdout.take() else { return Some(false) };
        let Some(stderr) = run.child().stderr.take() else { return Some(false) };
        let _stderr = collect_stderr(stderr);
        let mut lines = BufReader::new(stdout).lines();
        match tokio::time::timeout(SECOND_LOOK_ANSWER, probe_initialize(&mut stdin, &mut lines)).await {
            Ok(Some(init_answer)) => Some(signed_out_at_start(&init_answer)),
            Ok(None) => Some(false),
            Err(_) => None,
        }
    }
    .await;
    let Some(signed_out) = outcome else { return false };
    run.end().await;
    signed_out
}

#[async_trait]
impl Backend for ClaudeBackend {
    fn takes_instructions(&self) -> bool {
        self.took_instructions
    }

    async fn send(&mut self, text: &str, attachments: &[Attachment]) -> Result<()> {
        {
            let mut shared = self.shared.lock().unwrap();
            shared.interrupted = false;
            shared.error_reported = false;
        }
        self.user_message(text, attachments, true).await
    }

    async fn steer(&mut self, text: &str, attachments: &[Attachment]) -> Result<SteerOutcome> {
        if self.fast_steer {
            return Ok(SteerOutcome::Unsupported);
        }
        // A user message written while a turn is running is picked up by the
        // CLI at its next step.
        self.user_message(text, attachments, false).await?;
        Ok(SteerOutcome::Injected)
    }

    async fn compact(&mut self) -> Result<CompactOutcome> {
        {
            let mut shared = self.shared.lock().unwrap();
            shared.interrupted = false;
            shared.error_reported = false;
        }
        // Claude Code runs its own in-place compaction when handed `/compact`
        // on the live stream-json session, emitting `compact_boundary` and
        // updating `post_tokens`.
        self.user_message("/compact", &[], true).await?;
        Ok(CompactOutcome::Started)
    }

    async fn interrupt(&mut self) -> Result<()> {
        let cancel_queued = {
            let mut shared = self.shared.lock().unwrap();
            shared.interrupted = true;
            shared.capabilities.iter().any(|capability| capability == "interrupt_cancel_queued_v1")
        };
        if !cancel_queued {
            control(&self.stdin, &self.shared, json!({ "subtype": "interrupt" })).await?;
            return Ok(());
        }
        // Stop also empties Claude Code's own queue (the messages steered
        // in that it has not taken yet). What it could not cancel is said.
        let answer =
            control(&self.stdin, &self.shared, json!({ "subtype": "interrupt", "cancel_queued": true }))
                .await?;
        let out = self.out.clone();
        tokio::spawn(async move {
            let Ok(Ok(Ok(receipt))) = tokio::time::timeout(INTERRUPT_ANSWER, answer).await else { return };
            if let Some(text) = still_queued(&receipt) {
                let _ = out.send(BackendOut::Event(EventKind::Info { text }));
            }
        });
        Ok(())
    }

    async fn set_effort(&mut self, effort: Option<&str>) -> bool {
        // Documented (`applyFlagSettings`): taken from the next turn on.
        let request = json!({ "subtype": "apply_flag_settings", "settings": { "effortLevel": effort } });
        matches!(ask(&self.stdin, &self.shared, request, EFFORT_ANSWER).await, Some(Ok(_)))
    }

    async fn set_auto_compact_percent(&mut self, percent: Option<u8>) {
        self.shared.lock().unwrap().auto_compact_percent = percent;
        let Some(window) = take_auto_compact_window_update(&self.shared) else { return };
        let request = json!({
            "subtype": "apply_flag_settings",
            "settings": { "env": { "CLAUDE_CODE_AUTO_COMPACT_WINDOW": window.to_string() } }
        });
        let _ = ask(&self.stdin, &self.shared, request, EFFORT_ANSWER).await;
    }

    fn set_fast_steer(&mut self, fast_steer: bool) {
        self.fast_steer = fast_steer;
    }

    async fn approve(&mut self, approval_id: &str, decision: ApprovalDecision) -> Result<()> {
        let pending = self
            .shared
            .lock()
            .unwrap()
            .approvals
            .remove(approval_id)
            .ok_or_else(|| anyhow!("that request is no longer waiting"))?;
        let response = match decision {
            ApprovalDecision::Allow => json!({ "behavior": "allow", "updatedInput": pending.input }),
            ApprovalDecision::AllowSession => {
                let mut response = json!({ "behavior": "allow", "updatedInput": pending.input });
                if let Some(suggestions) = pending.suggestions {
                    response["updatedPermissions"] = suggestions;
                }
                response
            }
            ApprovalDecision::Deny => {
                json!({ "behavior": "deny", "message": "The user declined this action." })
            }
        };
        let line = json!({
            "type": "control_response",
            "response": { "subtype": "success", "request_id": approval_id, "response": response }
        });
        write_line(&self.stdin, &line).await
    }

    async fn answer(&mut self, question_id: &str, answers: &[QuestionAnswer], dismissed: bool) -> Result<()> {
        let pending = self
            .shared
            .lock()
            .unwrap()
            .questions
            .remove(question_id)
            .ok_or_else(|| anyhow!("that question is no longer waiting"))?;
        let line = json!({
            "type": "control_response",
            "response": { "subtype": "success", "request_id": question_id,
                          "response": asked_answer(&pending, answers, dismissed) }
        });
        write_line(&self.stdin, &line).await
    }

    fn question_cancelled(&mut self, question_id: &str) {
        if self.shared.lock().unwrap().questions.remove(question_id).is_none() {
            return;
        }
        // Not to a Claude Code that has already gone.
        if !matches!(self.child.try_wait(), Ok(None)) {
            return;
        }
        let line = json!({
            "type": "control_response",
            "response": { "subtype": "success", "request_id": question_id, "response": cancelled_answer() }
        });
        let stdin = self.stdin.clone();
        tokio::spawn(async move {
            let _ = write_line(&stdin, &line).await;
        });
    }

    async fn shutdown(&mut self) {
        let pid = self.child.id();
        // Its input ends when the handle is given up (`shutdown` of it only
        // flushes on Windows, and the program would wait until killed).
        drop(self.stdin.lock().await.take());
        let exited = tokio::time::timeout(crate::process::end_grace(), self.child.wait()).await;
        if exited.is_err() {
            crate::process::kill_tree(pid, &mut self.child).await;
        }
        drop(self.job.take());
    }

    async fn force_kill(&mut self) {
        let pid = self.child.id();
        drop(self.stdin.lock().await.take());
        crate::process::kill_tree(pid, &mut self.child).await;
        drop(self.job.take());
    }
}

/// What the thread says when Claude Code could not cancel messages waiting
/// in its own queue at a stop (`interrupt` with `cancel_queued`): its
/// receipt still lists them. `None` when it lists none.
fn still_queued(receipt: &Value) -> Option<String> {
    let waiting = receipt["still_queued"].as_array().map_or(0, Vec::len);
    match waiting {
        0 => None,
        1 => Some("Claude Code still has a message of yours waiting, which it may answer next.".into()),
        n => Some(format!("Claude Code still has {n} messages of yours waiting, which it may answer next.")),
    }
}

/// Claude Code says what it runs in the background (a command left
/// running) in a `system` line with the subtype `background_tasks_changed`
/// and a `tasks` list. Its fields are known only from another program's
/// reading of it (R1 §B3), so it is read with care: a list with an entry
/// that does not say it has ended means work is going on; an empty list,
/// one whose entries all say they ended, and a shape that is not known
/// mean none is. `None` for every other line.
fn background_running(message: &Value) -> Option<bool> {
    if message["type"] != "system" || message["subtype"] != "background_tasks_changed" {
        return None;
    }
    let Some(tasks) = message["tasks"].as_array() else { return Some(false) };
    Some(tasks.iter().any(|task| !task_ended(task)))
}

/// Whether one entry of `background_tasks_changed` says it is over: by a
/// status word, an exit code, or a flag.
fn task_ended(task: &Value) -> bool {
    const OVER: [&str; 13] = [
        "completed",
        "complete",
        "done",
        "finished",
        "ended",
        "exited",
        "failed",
        "error",
        "killed",
        "stopped",
        "cancelled",
        "canceled",
        "terminated",
    ];
    let status = ["status", "state"].iter().find_map(|field| task[field].as_str()).unwrap_or_default();
    OVER.contains(&status.to_ascii_lowercase().as_str())
        || ["exit_code", "exitCode"].iter().any(|field| task.get(field).is_some_and(|code| !code.is_null()))
        || ["ended", "done", "finished"].iter().any(|field| task[field] == true)
}

/// Whether a Claude Code stream-json frame is a replayed history line on `--resume`.
fn is_replay(message: &Value) -> bool {
    message["isReplay"].as_bool() == Some(true) || message["message"]["isReplay"].as_bool() == Some(true)
}

/// Translate one line of Claude Code output into canonical events.
fn translate(message: &Value, shared: &Mutex<Shared>) -> Vec<EventKind> {
    let mut events = Vec::new();
    // Output of Claude Code's own sub-agents is not part of the main transcript.
    let from_subagent = message.get("parent_tool_use_id").map(|v| !v.is_null()).unwrap_or(false);

    match message["type"].as_str().unwrap_or_default() {
        "system" if message["subtype"] == "init" => {
            if let Some(capabilities) = message["capabilities"].as_array() {
                shared.lock().unwrap().capabilities =
                    capabilities.iter().filter_map(|c| c.as_str().map(str::to_string)).collect();
            }
            if let Some(id) = message["session_id"].as_str() {
                let mut shared = shared.lock().unwrap();
                if shared.session_id.as_deref() != Some(id) {
                    shared.session_id = Some(id.to_string());
                    events
                        .push(EventKind::BackendSession { provider: "claude".into(), session_id: id.into() });
                }
            }
        }
        // Claude Code summarised the conversation to make room: the memory
        // meter now holds what is left (when it says).
        "system" if message["subtype"] == "compact_boundary" => {
            if is_replay(message) {
                return events;
            }
            if let Some(left) = message["compact_metadata"]["post_tokens"].as_u64() {
                shared.lock().unwrap().context_used = Some(left);
            }
            events.push(EventKind::Compacted { summary: String::new() });
            events.push(EventKind::Info {
                text: "Claude Code summarised the earlier conversation to make room.".into(),
            });
        }
        // The model declined, and the reply was written by another one.
        "system" if message["subtype"] == "model_refusal_fallback" => {
            let model = |field: &str| {
                message[field].as_str().map(str::trim).filter(|name| !name.is_empty()).map(str::to_string)
            };
            let original = model("original_model").unwrap_or_else(|| "The model".into());
            let fallback = model("fallback_model").unwrap_or_else(|| "another model".into());
            events.push(EventKind::Info {
                text: format!("{original} declined to answer; this reply came from {fallback}."),
            });
        }
        "stream_event" if !from_subagent => {
            let event = &message["event"];
            if event["type"] == "content_block_delta" {
                let delta = &event["delta"];
                match delta["type"].as_str() {
                    Some("text_delta") => {
                        if let Some(text) = delta["text"].as_str().filter(|t| !t.is_empty()) {
                            events.push(EventKind::AssistantDelta { text: text.into() });
                        }
                    }
                    Some("thinking_delta") => {
                        if let Some(text) = delta["thinking"].as_str().filter(|t| !t.is_empty()) {
                            events.push(EventKind::ReasoningDelta { text: text.into() });
                        }
                    }
                    _ => {}
                }
            }
        }
        "assistant" if !from_subagent => {
            if is_replay(message) {
                return events;
            }
            if let Some(uuid) = message["uuid"].as_str().filter(|uuid| !uuid.is_empty()) {
                let mut shared = shared.lock().unwrap();
                shared.last_answer = Some(uuid.to_string());
                shared.last_known = true;
            }
            let body = &message["message"];
            let text_of = |blocks: &Value| -> String {
                blocks
                    .as_array()
                    .map(|blocks| {
                        blocks.iter().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n")
                    })
                    .unwrap_or_default()
            };
            if let Some(error) = message["error"].as_str() {
                let text = text_of(&body["content"]);
                let scoped_model = shared.lock().unwrap().scoped_model.clone();
                if let Some(limit) = usage_limit_reached(message, scoped_model.as_deref()) {
                    events.push(limit);
                }
                let (kind, lasting) = classify(Some(error), status_of(message), message, &text);
                let message = match kind {
                    ErrorKind::Auth => format!(
                        "This Claude account is not signed in ({}). Sign in again in Settings → Accounts, or in a \
                         terminal with `octet account add claude`.",
                        text.trim()
                    ),
                    _ if text.trim().is_empty() => format!("Claude Code reported an error: {error}"),
                    _ => text.trim().to_string(),
                };
                shared.lock().unwrap().error_reported = true;
                events.push(EventKind::Error { message, kind, lasting });
                return events;
            }
            let usage = &body["usage"];
            if usage.is_object() {
                let sum = [
                    "input_tokens",
                    "cache_read_input_tokens",
                    "cache_creation_input_tokens",
                    "output_tokens",
                ]
                .iter()
                .filter_map(|key| usage[*key].as_u64())
                .sum::<u64>();
                if sum > 0 {
                    shared.lock().unwrap().context_used = Some(sum);
                }
            }
            for block in body["content"].as_array().into_iter().flatten() {
                match block["type"].as_str() {
                    Some("text") => {
                        if let Some(text) = block["text"].as_str().filter(|t| !t.trim().is_empty()) {
                            events.push(EventKind::AssistantMessage { text: text.into() });
                        }
                    }
                    Some("thinking") => {
                        if let Some(text) = block["thinking"].as_str().filter(|t| !t.trim().is_empty()) {
                            events.push(EventKind::Reasoning { text: text.into() });
                        }
                    }
                    // Its own question: the question stands for the call.
                    Some("tool_use") if block["name"] == ASK_USER_QUESTION => {
                        if let Some(id) = block["id"].as_str() {
                            shared.lock().unwrap().asking.insert(id.to_string());
                        }
                    }
                    Some("tool_use") => events.push(EventKind::ToolCall {
                        id: block["id"].as_str().unwrap_or_default().into(),
                        name: block["name"].as_str().unwrap_or("tool").into(),
                        input: block["input"].clone(),
                    }),
                    _ => {}
                }
            }
        }
        "user" if !from_subagent => {
            // A message of Octet's said back (`--replay-user-messages`): it
            // is in the conversation already. For the one that began the
            // turn, that is when the answer before it is known.
            let ours = {
                let mut shared = shared.lock().unwrap();
                let ours = shared.turn_message.is_some()
                    && message["uuid"].as_str() == shared.turn_message.as_deref();
                if ours && shared.turn_before.is_none() {
                    let before = shared.last_known.then(|| shared.last_answer.clone()).flatten();
                    shared.turn_before = Some(before);
                }
                ours
            };
            if ours || message["isReplay"] == true {
                return events;
            }
            for block in message["message"]["content"].as_array().into_iter().flatten() {
                let asked =
                    block["tool_use_id"].as_str().is_some_and(|id| shared.lock().unwrap().asking.remove(id));
                if block["type"] == "tool_result" && !asked {
                    events.push(EventKind::ToolResult {
                        id: block["tool_use_id"].as_str().unwrap_or_default().into(),
                        output: content_text(&block["content"]),
                        is_error: block["is_error"].as_bool().unwrap_or(false),
                    });
                }
            }
        }
        "result" => {
            if is_replay(message) {
                return events;
            }
            let usage = &message["usage"];
            let turn_in = usage["input_tokens"].as_u64().unwrap_or(0)
                + usage["cache_read_input_tokens"].as_u64().unwrap_or(0)
                + usage["cache_creation_input_tokens"].as_u64().unwrap_or(0);
            let turn_out = usage["output_tokens"].as_u64().unwrap_or(0);
            // A message steered in mid-turn can be run as a follow-on turn;
            // the work is only over when nothing is queued behind this result.
            if message["queued_turn_count"].as_u64().unwrap_or(0) > 0 {
                let mut shared = shared.lock().unwrap();
                shared.pending_input_tokens = shared.pending_input_tokens.saturating_add(turn_in);
                shared.pending_output_tokens = shared.pending_output_tokens.saturating_add(turn_out);
                return events;
            }
            let mut shared = shared.lock().unwrap();
            if let Some(window) = message["modelUsage"]
                .as_object()
                .and_then(|models| models.values().filter_map(|m| m["contextWindow"].as_u64()).max())
            {
                shared.context_window = Some(window);
            }
            let is_error = message["is_error"].as_bool().unwrap_or(false);
            let stop = if shared.interrupted {
                StopReason::Interrupted
            } else if is_error {
                StopReason::Failed
            } else {
                StopReason::Completed
            };
            if stop == StopReason::Failed && !shared.error_reported {
                let text = message["result"]
                    .as_str()
                    .map(str::to_string)
                    .filter(|t| !t.trim().is_empty())
                    .or_else(|| message["errors"].as_array().map(|e| content_text(&Value::Array(e.clone()))))
                    .unwrap_or_else(|| format!("Claude Code ended the turn with `{}`", message["subtype"]));
                if let Some(limit) = usage_limit_reached(message, shared.scoped_model.as_deref()) {
                    events.push(limit);
                }
                let (kind, lasting) = classify(None, status_of(message), message, &text);
                events.push(EventKind::Error { message: text, kind, lasting });
            }
            let input_tokens = shared.pending_input_tokens.saturating_add(turn_in);
            let output_tokens = shared.pending_output_tokens.saturating_add(turn_out);
            shared.pending_input_tokens = 0;
            shared.pending_output_tokens = 0;
            let cost_usd = message["total_cost_usd"].as_f64().map(|total| {
                let delta = if total >= shared.last_total_cost_usd {
                    total - shared.last_total_cost_usd
                } else {
                    total
                };
                shared.last_total_cost_usd = total;
                delta
            });
            events.push(EventKind::TurnCompleted {
                stop,
                usage: Some(Usage {
                    input_tokens,
                    output_tokens,
                    context_used: shared.context_used,
                    context_window: shared.context_window,
                    cost_usd,
                }),
            });
            shared.interrupted = false;
            shared.error_reported = false;
            shared.approvals.clear();
            shared.questions.clear();
            shared.asking.clear();
        }
        "rate_limit_event" => {
            let scoped_model = shared.lock().unwrap().scoped_model.clone();
            events.extend(rate_limit(&message["rate_limit_info"], scoped_model.as_deref()));
        }
        "control_request" => {
            let request = &message["request"];
            let Some(id) = message["request_id"].as_str() else { return events };
            if request["subtype"] == "can_use_tool" && request["tool_name"] == ASK_USER_QUESTION {
                let input = request["input"].clone();
                let found = asked_questions(&input);
                if !found.is_empty() {
                    let tool_use_id = request["tool_use_id"].as_str().map(str::to_string);
                    let keys =
                        found.iter().map(|(text, question)| (question.id.clone(), text.clone())).collect();
                    shared
                        .lock()
                        .unwrap()
                        .questions
                        .insert(id.to_string(), PendingQuestion { input, keys, tool_use_id });
                    let questions = found.into_iter().map(|(_, question)| question).collect();
                    events.push(EventKind::QuestionRequest { id: id.into(), questions });
                    return events;
                }
                // Nothing in it could be shown as a question: asked as any
                // tool is, below.
            }
            if request["subtype"] == "can_use_tool" {
                let tool = request["tool_name"].as_str().unwrap_or("tool").to_string();
                let input = request["input"].clone();
                shared.lock().unwrap().approvals.insert(
                    id.to_string(),
                    PendingApproval {
                        input: input.clone(),
                        suggestions: request.get("permission_suggestions").filter(|v| !v.is_null()).cloned(),
                    },
                );
                events.push(EventKind::ApprovalRequest {
                    id: id.into(),
                    summary: octet_core::event::tool_summary(&tool, &input),
                    tool,
                    detail: input,
                });
            }
        }
        _ => {}
    }
    events
}

/// The usage windows in a `rate_limit_info` object (a `rate_limit_event`,
/// or the `api_error_params` of a frame that ended on a limit).
///
/// `seven_day_overage_included` is the model-scoped weekly allowance
/// (Fable's), which these events do not name: it is shown as the window
/// `get_usage` gave it, `weekly (<scoped_model>)`, and gives no window
/// while `get_usage` has named none (a limit it reached is still said).
fn rate_limit(info: &Value, scoped_model: Option<&str>) -> Option<EventKind> {
    if !info.is_object() {
        return None;
    }
    let parse_window = |entry: &Value, default_kind: Option<&str>| -> Option<RateWindow> {
        let obj = entry.as_object()?;
        let kind = obj
            .get("rateLimitType")
            .and_then(Value::as_str)
            .or_else(|| obj.get("name").and_then(Value::as_str))
            .or(default_kind)?;
        let name = match kind {
            "seven_day_overage_included" => scoped_model.map(|model| format!("weekly ({model})"))?,
            other => window_name(other),
        };
        let used_percent = obj
            .get("utilization")
            .and_then(Value::as_f64)
            .filter(|u| u.is_finite())
            .map(|u| if u <= 1.0 { u * 100.0 } else { u });
        let resets_at = obj
            .get("resetsAt")
            .and_then(Value::as_i64)
            .and_then(|secs| DateTime::<Utc>::from_timestamp(secs, 0))
            .or_else(|| {
                obj.get("resetsAt")
                    .or_else(|| obj.get("resets_at"))
                    .and_then(Value::as_str)
                    .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
                    .map(|at| at.with_timezone(&Utc))
            });
        Some(RateWindow { name, used_percent, resets_at })
    };

    // A rejected window the account pays extra usage for is not a limit.
    let paying = matches!(info["overageStatus"].as_str(), Some("allowed" | "allowed_warning"))
        || info["isUsingOverage"].as_bool() == Some(true);
    let limited = info["status"] == "rejected" && !paying;
    let mut windows: Vec<RateWindow> = Vec::new();
    let has_unified = info["unifiedWindows"].as_array().is_some_and(|arr| !arr.is_empty());
    let has_top_level = info.get("rateLimitType").is_some()
        || info.get("utilization").is_some()
        || info.get("resetsAt").is_some()
        || !has_unified;
    if has_top_level {
        if let Some(window) = parse_window(info, Some("usage")) {
            windows.push(window);
        }
    }
    if let Some(unified) = info["unifiedWindows"].as_array() {
        for entry in unified {
            if let Some(window) = parse_window(entry, None) {
                if !windows.iter().any(|existing| existing.name == window.name) {
                    windows.push(window);
                }
            }
        }
    }
    if windows.is_empty() && !limited {
        return None;
    }
    Some(EventKind::RateLimit { windows, limited })
}

/// A back-to-back limited turn carries its limit only here, not in a new
/// `rate_limit_event`: Claude Code sends that one only when the state changes.
fn usage_limit_reached(frame: &Value, scoped_model: Option<&str>) -> Option<EventKind> {
    if frame["api_error"] != "usage_limit_reached" {
        return None;
    }
    rate_limit(&frame["api_error_params"]["rate_limit_info"], scoped_model)
}

/// The HTTP status of the error that ended the turn, when Claude Code says.
fn status_of(frame: &Value) -> Option<u64> {
    frame["api_error_status"].as_u64().or_else(|| frame["message"]["api_error_status"].as_u64())
}

/// What a Claude Code failure really was, and whether it is a limit that
/// does not pass by itself. `code` is the assistant frame's `error`.
fn classify(code: Option<&str>, status: Option<u64>, frame: &Value, text: &str) -> (ErrorKind, bool) {
    if matches!(code, Some("authentication_failed" | "oauth_org_not_allowed")) {
        return (ErrorKind::Auth, false);
    }
    if code == Some("billing_error") || status == Some(402) || looks_like_spending(text) {
        return (ErrorKind::Limit, true);
    }
    // The plan's own limit: Claude Code says so, with its reset time.
    let plan_limit = frame["api_error"] == "usage_limit_reached";
    if plan_limit {
        return (ErrorKind::Limit, false);
    }
    if code == Some("overloaded") || status == Some(529) {
        return (ErrorKind::Overloaded, false);
    }
    // A 529 that ended the turn: Claude Code calls it a `server_error` on
    // the assistant frame (the status comes on the result only).
    if matches!(code, Some("server_error") | None)
        && (text.contains("529") || text.contains("overloaded_error"))
    {
        return (ErrorKind::Overloaded, false);
    }
    // A bare 429 "this may be a temporary capacity issue" shares the code of
    // a real limit but says nothing of a reset: a blip, not the account.
    let lower = text.to_lowercase();
    let throttled = code == Some("rate_limit") || status == Some(429);
    if throttled && looks_busy(text) && (!lower.contains("reset") || lower.contains("not your usage limit")) {
        return (ErrorKind::Overloaded, false);
    }
    if throttled || looks_like_limit(text) {
        return (ErrorKind::Limit, false);
    }
    // A dead network is a `server_error` with no HTTP status.
    if status.is_none() && looks_offline(text) {
        return (ErrorKind::Offline, false);
    }
    (ErrorKind::Backend, false)
}

fn window_name(kind: &str) -> String {
    match kind {
        "five_hour" => "5 hour".into(),
        "seven_day" => "weekly".into(),
        "seven_day_opus" => "weekly (Opus)".into(),
        "seven_day_sonnet" => "weekly (Sonnet)".into(),
        other => other.replace('_', " "),
    }
}

/// Tool output arrives as a string or as a list of content blocks.
fn content_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .map(|block| match block {
                Value::String(text) => text.clone(),
                other => other["text"].as_str().map(str::to_string).unwrap_or_else(|| {
                    if other["type"] == "image" {
                        "[image]".to_string()
                    } else {
                        other.to_string()
                    }
                }),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guard_is_one_hook_for_commands_run_without_a_shell() {
        let guard =
            crate::Guard { program: "/opt/octet/octet".into(), switch: "/home/leo/.octet/guard-off".into() };
        assert_eq!(
            guard_settings(&guard),
            json!({ "hooks": { "PreToolUse": [{
                "matcher": "Bash|PowerShell",
                "hooks": [{
                    "type": "command",
                    "command": "/opt/octet/octet",
                    "args": ["__guard", "claude", "/home/leo/.octet/guard-off"],
                    "timeout": GUARD_TIMEOUT,
                }],
            }] } })
        );
        // Nothing that would switch the user's own hooks off.
        assert!(!guard_settings(&guard).to_string().contains("disableAllHooks"));
    }

    #[test]
    fn thread_and_probe_settings_keep_conversations_ten_years() {
        assert_eq!(CLAUDE_ENTRYPOINT, "octet");
        assert_eq!(CLEANUP_PERIOD_DAYS, 3650);

        let plain = thread_settings(None, 1_000_000, false, false);
        assert_eq!(
            plain,
            json!({
                "cleanupPeriodDays": 3650,
                "env": { "CLAUDE_CODE_AUTO_COMPACT_WINDOW": "1000000" }
            })
        );

        let ultra = thread_settings(None, 833_000, true, false);
        assert_eq!(
            ultra,
            json!({
                "cleanupPeriodDays": 3650,
                "env": { "CLAUDE_CODE_AUTO_COMPACT_WINDOW": "833000" },
                "ultracode": true
            })
        );

        let guard =
            crate::Guard { program: "/opt/octet/octet".into(), switch: "/home/leo/.octet/guard-off".into() };
        let guarded = thread_settings(Some(&guard), 1_000_000, false, false);
        assert_eq!(guarded["cleanupPeriodDays"], json!(3650));
        assert_eq!(guarded["env"]["CLAUDE_CODE_AUTO_COMPACT_WINDOW"], json!("1000000"));
        assert_eq!(guarded["hooks"], guard_settings(&guard)["hooks"]);

        let probe = ProbeDir::new().unwrap();
        let probe_settings: Value =
            serde_json::from_str(&std::fs::read_to_string(probe.settings_path()).unwrap()).unwrap();
        assert_eq!(probe_settings, json!({ "disableAllHooks": true, "cleanupPeriodDays": 3650 }));
    }

    #[test]
    fn claude_auto_compact_window_calculates_headroom_and_syncs_updates() {
        // Auto-compact off: full model window (prevents Claude's 400k internal cap).
        assert_eq!(claude_auto_compact_window(1_000_000, None), 1_000_000);
        assert_eq!(claude_auto_compact_window(200_000, None), 200_000);

        // Auto-compact on: model_window * pct / 100 + 33_000, clamped to [100_000, model_window].
        assert_eq!(claude_auto_compact_window(1_000_000, Some(80)), 833_000);
        assert_eq!(claude_auto_compact_window(1_000_000, Some(98)), 1_000_000);
        assert_eq!(claude_auto_compact_window(200_000, Some(80)), 193_000);
        assert_eq!(claude_auto_compact_window(200_000, Some(20)), 100_000);

        // Update helper emits only when the effective window changes.
        let shared = Mutex::new(Shared {
            auto_compact_percent: Some(80),
            sent_auto_compact_window: Some(833_000),
            ..Shared::default()
        });
        assert_eq!(take_auto_compact_window_update(&shared), None);
        shared.lock().unwrap().context_window = Some(200_000);
        assert_eq!(take_auto_compact_window_update(&shared), Some(193_000));
        assert_eq!(take_auto_compact_window_update(&shared), None);
        shared.lock().unwrap().auto_compact_percent = None;
        assert_eq!(take_auto_compact_window_update(&shared), Some(200_000));
    }

    #[test]
    fn claude_entrypoint_defaults_to_octet_and_honors_disable_and_override() {
        assert_eq!(claude_entrypoint_from(None), Some("octet".to_string()));
        assert_eq!(claude_entrypoint_from(Some("custom-app")), Some("custom-app".to_string()));
        assert_eq!(claude_entrypoint_from(Some("  custom-app  ")), Some("custom-app".to_string()));
        for disabled in ["", "   ", "off", "OFF", "none", "None", "0", "false", "FALSE"] {
            assert_eq!(claude_entrypoint_from(Some(disabled)), None, "disabled={disabled:?}");
        }
    }

    #[test]
    fn octets_own_tools_browser_ones_too_are_allowed_without_asking_claude_code() {
        // The browser, server and secret tools are asked about by Octet
        // itself, so Claude Code must not ask a second time.
        assert_eq!(
            allowed_tools(),
            "mcp__octet__delegate,mcp__octet__skill,mcp__octet__browser_open,mcp__octet__browser_snapshot,\
             mcp__octet__browser_act,mcp__octet__browser_wait_for,mcp__octet__browser_evaluate,\
             mcp__octet__browser_console,mcp__octet__browser_set,mcp__octet__browser_tabs,mcp__octet__browser_close,\
             mcp__octet__server_list,mcp__octet__server_run,mcp__octet__server_upload,mcp__octet__server_download,\
             mcp__octet__server_sync,\
             mcp__octet__secret_list,mcp__octet__secret_run,mcp__octet__ask,mcp__octet__notify_user,\
             mcp__octet__thread_list,mcp__octet__thread_read,mcp__octet__thread_diff,\
             mcp__octet__thread_create,mcp__octet__thread_send,mcp__octet__thread_stop,\
             mcp__octet__computer_windows,mcp__octet__computer_snapshot,mcp__octet__computer_act,\
             mcp__octet__computer_screenshot,mcp__octet__computer_wait,mcp__octet__computer_launch,\
             mcp__octet__computer_release"
        );
    }

    #[test]
    fn a_thread_that_may_only_look_can_still_open_an_attached_picture() {
        let refused: Vec<&str> = READ_ONLY_DISALLOWED.split(',').collect();
        assert_eq!(refused, ["Edit", "Write", "MultiEdit", "NotebookEdit"]);
        assert!(!refused.contains(&"Read"));
    }

    #[test]
    fn claude_code_may_read_the_threads_pictures_folder_and_nothing_wider() {
        let state = Path::new("/home/me/.octet/threads/t1");
        let pictures = pictures_dir(state);
        assert_eq!(pictures, state.join("pictures"));
        let strings = |args: Vec<OsString>| {
            args.into_iter().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>()
        };
        let picture_folder = pictures.to_string_lossy().into_owned();
        for mode in
            [PermissionMode::Ask, PermissionMode::AcceptEdits, PermissionMode::Plan, PermissionMode::FullAuto]
        {
            for read_only in [false, true] {
                let args = strings(walls(mode, read_only, &pictures));
                let mut expected = vec![
                    "--permission-mode".to_string(),
                    permission_flag(mode).to_string(),
                    "--add-dir".to_string(),
                    picture_folder.clone(),
                    "--disallowedTools".to_string(),
                ];
                // The tools Octet cannot serve are always taken away; the
                // tools that change files stay refused when the thread may
                // only look, in the pictures folder as anywhere.
                // (Its own question with choices is served, in every mode.)
                expected.push(match read_only {
                    false => "ScheduleWakeup,CronCreate,CronDelete,CronList,RemoteTrigger,Monitor".into(),
                    true => "ScheduleWakeup,CronCreate,CronDelete,CronList,RemoteTrigger,Monitor,\
                             Edit,Write,MultiEdit,NotebookEdit"
                        .into(),
                });
                assert!(!args.iter().any(|a| a.contains(ASK_USER_QUESTION)));
                assert_eq!(args, expected, "{mode:?}, read only: {read_only}");
                // Claude's own sub-agents are left alone.
                assert!(!args.iter().any(|a| a.split(',').any(|tool| tool == "Agent" || tool == "Task")));
                // One folder, given once; whatever follows it is an option.
                assert_eq!(args.iter().filter(|a| *a == "--add-dir").count(), 1);
            }
        }
    }

    #[test]
    fn claude_walls_passes_extra_dirs_without_duplicates_or_cwd() {
        let cwd = Path::new("/work/project");
        let pictures = pictures_dir(Path::new("/home/me/.octet/threads/t1"));
        let extra_a = PathBuf::from("/shared/docs");
        let extra_b = PathBuf::from("/shared/specs");
        let extras =
            vec![extra_a.clone(), pictures.clone(), cwd.to_path_buf(), extra_a.clone(), extra_b.clone()];
        let args: Vec<String> = walls_with_extras(PermissionMode::Ask, false, &pictures, cwd, &extras)
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let add_dirs: Vec<&str> =
            args.windows(2).filter(|pair| pair[0] == "--add-dir").map(|pair| pair[1].as_str()).collect();
        assert_eq!(
            add_dirs,
            vec![
                pictures.to_string_lossy().as_ref(),
                extra_a.to_string_lossy().as_ref(),
                extra_b.to_string_lossy().as_ref(),
            ]
        );
    }

    #[test]
    fn the_tool_server_file_lists_octets_own_and_the_users() {
        use crate::mcp::testing::{handed, ENV_SECRET, HEADER_SECRET_VALUE};
        let tools = ToolServer {
            command: "/opt/octet/octet".into(),
            args: vec!["__mcp".into()],
            config_file: "/tmp/tools.json".into(),
        };
        let file = mcp_config(Some(&tools), &handed());
        assert_eq!(
            file,
            json!({ "mcpServers": {
                "notes": { "command": "/opt/octet/octet",
                           "args": ["__mcp-run", "--home", "/home/me/.octet", "--source", "user", "notes"] },
                "docs": { "type": "http", "url": "https://example.com/mcp",
                          "headers": { "Authorization": HEADER_SECRET_VALUE } },
                "octet": { "command": "/opt/octet/octet", "args": ["__mcp"] },
            } })
        );
        // Nothing of a program's `env` is in the file: not a value, not a name.
        let text = file.to_string();
        assert!(!text.contains(ENV_SECRET) && !text.contains("TOKEN") && !text.contains("\"env\""), "{text}");
        assert_eq!(
            mcp_config(Some(&tools), &[]),
            json!({ "mcpServers": { "octet": { "command": "/opt/octet/octet", "args": ["__mcp"] } } })
        );
    }

    fn run(lines: &[Value]) -> Vec<EventKind> {
        let shared = Mutex::new(Shared::default());
        lines.iter().flat_map(|line| translate(line, &shared)).collect()
    }

    /// Claude Code's own question, as T3 Code's Claude adapter reads it.
    fn asked_input() -> Value {
        json!({ "questions": [
            { "question": " Which database should the app use? ", "header": "Database", "multiSelect": false,
              "options": [
                { "label": "SQLite", "description": "One file, nothing to run." },
                { "label": "Postgres", "description": " ", "preview": "```sql\nselect 1;\n```" },
                { "label": "  ", "description": "no label: left out" }
              ] },
            { "question": "", "header": "Empty", "options": [] },
            { "question": "Which checks?", "header": "", "multiSelect": true,
              "options": [{ "label": "Lint" }, { "label": "Tests" }, { "label": "Types" }] },
            { "question": "Anything else?", "options": [] }
        ] })
    }

    #[test]
    fn claude_codes_own_question_becomes_octets_and_its_call_is_not_shown_beside_it() {
        let shared = Mutex::new(Shared::default());
        let translated = |line: Value| translate(&line, &shared);
        // The call comes first; the question stands for it.
        let call =
            translated(json!({ "type": "assistant", "parent_tool_use_id": null, "message": { "content": [
            { "type": "text", "text": "Let me ask." },
            { "type": "tool_use", "id": "toolu_1", "name": "AskUserQuestion", "input": asked_input() }] } }));
        assert_eq!(call, [EventKind::AssistantMessage { text: "Let me ask.".into() }]);
        let asked = translated(json!({ "type": "control_request", "request_id": "req-7",
            "request": { "subtype": "can_use_tool", "tool_name": "AskUserQuestion", "input": asked_input(),
                         "tool_use_id": "toolu_1" } }));
        let [EventKind::QuestionRequest { id, questions }] = asked.as_slice() else { panic!("{asked:?}") };
        assert_eq!(id, "req-7");
        assert_eq!(
            serde_json::to_value(questions).unwrap(),
            json!([
                { "id": "q1", "header": "Database", "question": "Which database should the app use?",
                  "options": [
                    { "label": "SQLite", "description": "One file, nothing to run." },
                    { "label": "Postgres", "preview": "```sql\nselect 1;\n```" }
                  ],
                  "multiple": false, "other": true },
                { "id": "q2", "header": "", "question": "Which checks?",
                  "options": [{ "label": "Lint" }, { "label": "Tests" }, { "label": "Types" }],
                  "multiple": true, "other": true },
                { "id": "q3", "header": "", "question": "Anything else?", "options": [],
                  "multiple": false, "other": true }
            ])
        );
        assert!(shared.lock().unwrap().approvals.is_empty(), "not a yes or no");
        // Its result is not shown either; another tool's is.
        let result = translated(
            json!({ "type": "user", "parent_tool_use_id": null, "message": { "content": [
            { "type": "tool_result", "tool_use_id": "toolu_1", "content": "User has answered your questions" },
            { "type": "tool_result", "tool_use_id": "toolu_2", "content": "other" }] } }),
        );
        assert_eq!(
            result,
            [EventKind::ToolResult { id: "toolu_2".into(), output: "other".into(), is_error: false }]
        );

        // An input with nothing to show is asked as any tool is.
        let odd = run(&[json!({ "type": "control_request", "request_id": "req-8",
            "request": { "subtype": "can_use_tool", "tool_name": "AskUserQuestion", "input": { "questions": [] } } })]);
        assert!(
            matches!(&odd[..], [EventKind::ApprovalRequest { id, tool, .. }] if id == "req-8" && tool == "AskUserQuestion")
        );
        // Wrapped as a record, as T3 Code also reads it.
        let wrapped = asked_questions(&json!({ "type": "record", "value": asked_input() }));
        assert_eq!(wrapped.len(), 3);
        assert_eq!(wrapped[0].0, "Which database should the app use?");
    }

    #[test]
    fn claude_code_is_answered_exactly_as_t3_code_answers_it() {
        let pending = |tool_use_id: Option<&str>| {
            let keys = asked_questions(&asked_input())
                .into_iter()
                .map(|(text, question)| (question.id, text))
                .collect();
            PendingQuestion { input: asked_input(), keys, tool_use_id: tool_use_id.map(str::to_string) }
        };
        let answer = |id: &str, labels: &[&str], text: &str| QuestionAnswer {
            id: id.into(),
            labels: labels.iter().map(|label| label.to_string()).collect(),
            text: text.into(),
        };
        // One choice; several (in the options' order) with typed text after
        // them; typed text alone.
        let answers = [
            answer("q1", &["SQLite"], ""),
            answer("q2", &["Lint", "Types"], "and a smoke run"),
            answer("q3", &[], "No."),
        ];
        assert_eq!(
            asked_answer(&pending(Some("toolu_1")), &answers, false),
            json!({ "behavior": "allow",
                    "updatedInput": { "questions": asked_input()["questions"].clone(),
                                      "answers": { "Which database should the app use?": "SQLite",
                                                   "Which checks?": "Lint, Types, and a smoke run",
                                                   "Anything else?": "No." } },
                    "toolUseID": "toolu_1" })
        );
        // A typed answer in place of a choice.
        let typed = asked_answer(&pending(None), &[answer("q1", &[], "MySQL")], false);
        assert_eq!(
            typed["updatedInput"]["answers"],
            json!({ "Which database should the app use?": "MySQL" })
        );
        assert!(typed.get("toolUseID").is_none());
        // Closed without an answer: a deny that says so (as T3 Code's deny,
        // without the tool use id).
        assert_eq!(
            asked_answer(&pending(Some("toolu_1")), &[], true),
            json!({ "behavior": "deny", "message": QUESTION_DISMISSED })
        );
        assert_eq!(QUESTION_DISMISSED, "The person gave no answer. Go on by your own judgement.");
        // Still open when the turn is stopped or ends: T3 Code's deny for a
        // cancelled question.
        assert_eq!(
            cancelled_answer(),
            json!({ "behavior": "deny", "message": "User cancelled tool execution." })
        );
    }

    #[test]
    fn limits_given_on_demand_become_windows_and_odd_entries_are_left_out() {
        let answer = json!({ "rate_limits_available": true, "rate_limits": {
            "five_hour": { "utilization": 42.0, "resets_at": "2030-01-01T05:00:00Z" },
            "seven_day": { "utilization": 7.5 },
            "seven_day_opus": { "utilization": 90, "resets_at": "2030-01-07T00:00:00Z", "display_name": "Opus" },
            "seven_day_sonnet": null,
            "seven_day_oauth_apps": { "utilization": 150.0 },
            "extra_usage": { "utilization": 3.0 },
            "five_hour_odd": { "utilization": "lots" },
        } });
        let windows = usage_windows(&answer).unwrap();
        let named: Vec<(&str, Option<f64>)> =
            windows.iter().map(|window| (window.name.as_str(), window.used_percent)).collect();
        assert_eq!(named, [("5 hour", Some(42.0)), ("weekly", Some(7.5)), ("weekly (Opus)", Some(90.0))]);
        assert!(windows[0].resets_at.is_some() && windows[1].resets_at.is_none());
        // Nothing to give: not asked again.
        assert!(usage_windows(&json!({ "rate_limits_available": false })).is_none());
        assert!(usage_windows(&json!({ "rate_limits": {} })).is_none());
        assert_eq!(usage_windows(&json!({ "rate_limits_available": true, "rate_limits": {} })), Some(vec![]));
        // No `model_scoped`: no allowance of one model to name.
        assert_eq!(read_usage(&answer).unwrap().1, None);
    }

    #[test]
    fn a_model_scoped_weekly_allowance_is_a_window_of_its_own() {
        let answer = json!({ "rate_limits_available": true, "rate_limits": {
            "five_hour": { "utilization": 42.0, "resets_at": "2030-01-01T05:00:00Z" },
            "seven_day": { "utilization": 7.5, "resets_at": "2030-01-07T00:00:00Z" },
            "model_scoped": [
                { "display_name": "Fable", "utilization": null, "resets_at": "2030-01-08T00:00:00Z" },
                { "display_name": "Quill", "utilization": null, "resets_at": null },
            ],
        } });
        let (windows, scoped) = read_usage(&answer).unwrap();
        let named: Vec<(&str, Option<f64>, Option<String>)> = windows
            .iter()
            .map(|window| {
                (window.name.as_str(), window.used_percent, window.resets_at.map(|at| at.to_rfc3339()))
            })
            .collect();
        assert_eq!(
            named,
            [
                ("5 hour", Some(42.0), Some("2030-01-01T05:00:00+00:00".into())),
                ("weekly", Some(7.5), Some("2030-01-07T00:00:00+00:00".into())),
                ("weekly (Fable)", None, Some("2030-01-08T00:00:00+00:00".into())),
            ]
        );
        assert_eq!(scoped.as_deref(), Some("Fable"));
        assert_eq!(usage_windows(&answer).unwrap(), windows);

        // The same allowance also given as a `seven_day_*` object: one row.
        let answer = json!({ "rate_limits_available": true, "rate_limits": {
            "seven_day_fable": { "utilization": 30.0, "display_name": "Fable" },
            "model_scoped": [{ "display_name": "Fable", "utilization": 31.0, "resets_at": null }],
        } });
        let windows = usage_windows(&answer).unwrap();
        assert_eq!(windows.len(), 1);
        assert_eq!((windows[0].name.as_str(), windows[0].used_percent), ("weekly (Fable)", Some(30.0)));

        // `model_scoped` that is not an array, or entries without a name,
        // are left out.
        for odd in [json!({ "display_name": "Fable", "utilization": 5.0 }), json!("Fable"), json!(null)] {
            let answer = json!({ "rate_limits_available": true, "rate_limits": {
                "five_hour": { "utilization": 1.0 }, "model_scoped": odd,
            } });
            let (windows, scoped) = read_usage(&answer).unwrap();
            assert_eq!(windows.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), ["5 hour"], "{odd}");
            assert_eq!(scoped, None);
        }
        let answer = json!({ "rate_limits_available": true, "rate_limits": {
            "model_scoped": [{ "utilization": 5.0 }, { "display_name": " ", "utilization": 5.0 }, 7],
        } });
        assert_eq!(read_usage(&answer).unwrap(), (vec![], None));
    }

    #[test]
    fn a_turns_overage_included_limit_is_named_after_the_model_get_usage_named() {
        let event = json!({"type":"rate_limit_event","rate_limit_info":{
            "status":"allowed_warning","utilization":0.8,"resetsAt":1900000000,
            "rateLimitType":"seven_day_overage_included"}});
        // Before `get_usage` named a model: no row of its own.
        let shared = Mutex::new(Shared::default());
        assert!(translate(&event, &shared).is_empty());
        // Afterwards it is that model's weekly row, not a second one.
        shared.lock().unwrap().scoped_model = Some("Fable".into());
        match &translate(&event, &shared)[..] {
            [EventKind::RateLimit { windows, limited: false }] => {
                assert_eq!(windows.len(), 1);
                assert_eq!(windows[0].name, "weekly (Fable)");
                assert_eq!(windows[0].used_percent, Some(80.0));
            }
            other => panic!("unexpected {other:?}"),
        }
        // A limit it reached before any name is still said, without a row.
        let rejected = json!({"type":"rate_limit_event","rate_limit_info":{
            "status":"rejected","resetsAt":1900000000,"rateLimitType":"seven_day_overage_included"}});
        let events = translate(&rejected, &Mutex::new(Shared::default()));
        assert!(
            matches!(&events[..], [EventKind::RateLimit { windows, limited: true }] if windows.is_empty())
        );
        // The other kinds are named as before.
        let weekly = json!({"type":"rate_limit_event","rate_limit_info":{
            "status":"allowed","utilization":0.1,"rateLimitType":"seven_day"}});
        assert!(matches!(&translate(&weekly, &shared)[..],
            [EventKind::RateLimit { windows, .. }] if windows[0].name == "weekly"));
    }

    #[test]
    fn a_fork_is_taken_only_when_init_names_the_conversation_asked_for() {
        let waiting = || Mutex::new(Shared { expect_session: Some("new".into()), ..Shared::default() });
        // What says nothing of the conversation passes before init.
        let shared = waiting();
        for line in [
            json!({ "type": "user", "isReplay": true }),
            json!({ "type": "system", "subtype": "hook_started" }),
            json!({ "type": "rate_limit_event" }),
            json!({ "type": "control_response" }),
        ] {
            assert!(fork_taken(&line, &shared), "{line}");
        }
        assert!(fork_taken(&json!({ "type": "system", "subtype": "init", "session_id": "new" }), &shared));
        // From then on, anything.
        assert!(fork_taken(&json!({ "type": "assistant" }), &shared));
        // Another conversation, or an answer before init: not taken.
        assert!(!fork_taken(
            &json!({ "type": "system", "subtype": "init", "session_id": "old" }),
            &waiting()
        ));
        assert!(!fork_taken(&json!({ "type": "assistant" }), &waiting()));
        assert!(!fork_taken(&json!({ "type": "result" }), &waiting()));
        // Not a fork at all: everything passes.
        assert!(fork_taken(&json!({ "type": "assistant" }), &Mutex::new(Shared::default())));
    }

    #[test]
    fn a_turn_ends_with_where_its_message_stood_in_the_conversation() {
        let shared = Mutex::new(Shared { last_known: true, ..Shared::default() });
        let point = |line: Value| {
            translate(&line, &shared);
            turn_point(&line, &shared)
        };
        point(json!({ "type": "system", "subtype": "init", "session_id": "s1" }));
        shared.lock().unwrap().turn_message = Some("m1".into());
        // The message said back is noted, and not shown again.
        let said = json!({ "type": "user", "isReplay": true, "uuid": "m1",
                           "message": { "role": "user", "content": "hi" } });
        assert!(translate(&said, &shared).is_empty());
        point(
            json!({ "type": "assistant", "uuid": "a1", "message": { "content": [{ "type": "text", "text": "Hi" }] } }),
        );
        // A sub-agent's answer is not the conversation's.
        point(json!({ "type": "assistant", "uuid": "sub", "parent_tool_use_id": "t1",
                      "message": { "content": [{ "type": "text", "text": "x" }] } }));
        // A result with more turns queued is not the end of this one.
        assert!(point(json!({ "type": "result", "subtype": "success", "queued_turn_count": 1 })).is_none());
        match point(json!({ "type": "result", "subtype": "success", "is_error": false })) {
            Some(BackendOut::Point { session_id, before, after }) => {
                assert_eq!(session_id, "s1");
                assert_eq!(before, None, "nothing was answered before the first message");
                assert_eq!(after.as_deref(), Some("a1"));
            }
            other => panic!("{other:?}"),
        }
        // The next message stands after that answer.
        shared.lock().unwrap().turn_message = Some("m2".into());
        let said = json!({ "type": "user", "isReplay": true, "uuid": "m2", "message": { "role": "user", "content": "x" } });
        translate(&said, &shared);
        point(
            json!({ "type": "assistant", "uuid": "a2", "message": { "content": [{ "type": "text", "text": "Y" }] } }),
        );
        match point(json!({ "type": "result", "subtype": "success", "is_error": false })) {
            Some(BackendOut::Point { before, after, .. }) => {
                assert_eq!(before.as_deref(), Some("a1"));
                assert_eq!(after.as_deref(), Some("a2"));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn answers_without_ids_leave_no_point_to_cut_at() {
        // A resumed conversation whose last answer is not known.
        let shared = Mutex::new(Shared { session_id: Some("s1".into()), ..Shared::default() });
        translate(
            &json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "Hi" }] } }),
            &shared,
        );
        match turn_point(&json!({ "type": "result", "subtype": "success" }), &shared) {
            Some(BackendOut::Point { before: None, after: None, .. }) => {}
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn summarising_and_another_model_answering_are_said() {
        let shared = Mutex::new(Shared::default());
        let said = translate(
            &json!({ "type": "system", "subtype": "compact_boundary",
                     "compact_metadata": { "trigger": "auto", "pre_tokens": 150000, "post_tokens": 12000 } }),
            &shared,
        );
        assert!(
            matches!(&said[..], [EventKind::Compacted { summary }, EventKind::Info { text }]
                if summary.is_empty() && text == "Claude Code summarised the earlier conversation to make room."),
            "{said:?}"
        );
        assert_eq!(shared.lock().unwrap().context_used, Some(12000));
        // Without the size after it, the meter is left as it is.
        let shared = Mutex::new(Shared::default());
        translate(
            &json!({ "type": "system", "subtype": "compact_boundary", "compact_metadata": {} }),
            &shared,
        );
        assert_eq!(shared.lock().unwrap().context_used, None);

        // Replayed compact_boundary frames on --resume are ignored.
        let shared = Mutex::new(Shared::default());
        let replayed = translate(
            &json!({ "type": "system", "subtype": "compact_boundary", "isReplay": true,
                     "compact_metadata": { "post_tokens": 9999 } }),
            &shared,
        );
        assert!(replayed.is_empty(), "{replayed:?}");
        assert_eq!(shared.lock().unwrap().context_used, None);

        let said = run(&[json!({ "type": "system", "subtype": "model_refusal_fallback",
                                 "original_model": "claude-opus-9", "fallback_model": "claude-sonnet-9" })]);
        assert!(
            matches!(&said[..], [EventKind::Info { text }]
                if text == "claude-opus-9 declined to answer; this reply came from claude-sonnet-9."),
            "{said:?}"
        );
        let said = run(&[json!({ "type": "system", "subtype": "model_refusal_fallback" })]);
        assert!(
            matches!(&said[..], [EventKind::Info { text }]
                if text == "The model declined to answer; this reply came from another model."),
            "{said:?}"
        );
    }

    #[test]
    fn a_stop_says_how_many_messages_claude_code_still_has_waiting() {
        assert_eq!(still_queued(&json!({ "still_queued": [], "cancelled": ["a"] })), None);
        assert_eq!(still_queued(&json!({})), None);
        assert_eq!(
            still_queued(&json!({ "still_queued": ["a"] })).as_deref(),
            Some("Claude Code still has a message of yours waiting, which it may answer next.")
        );
        assert_eq!(
            still_queued(&json!({ "still_queued": ["a", "b"] })).as_deref(),
            Some("Claude Code still has 2 messages of yours waiting, which it may answer next.")
        );
    }

    #[test]
    fn the_capabilities_init_lists_are_kept() {
        let shared = Mutex::new(Shared::default());
        translate(
            &json!({ "type": "system", "subtype": "init", "session_id": "s1",
                     "capabilities": ["interrupt_receipt_v1", "interrupt_cancel_queued_v1"] }),
            &shared,
        );
        assert_eq!(
            shared.lock().unwrap().capabilities,
            ["interrupt_receipt_v1", "interrupt_cancel_queued_v1"]
        );
    }

    #[test]
    fn translates_a_simple_turn() {
        let events = run(&[
            json!({"type":"system","subtype":"init","session_id":"s1"}),
            json!({"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hel"}}}),
            json!({"type":"assistant","message":{"content":[{"type":"text","text":"Hello"}],"usage":{"input_tokens":10,"output_tokens":2}}}),
            json!({"type":"result","subtype":"success","is_error":false,"usage":{"input_tokens":10,"output_tokens":2},
                   "modelUsage":{"m":{"contextWindow":200000}},"total_cost_usd":0.01}),
        ]);
        assert!(matches!(&events[0], EventKind::BackendSession { session_id, .. } if session_id == "s1"));
        assert!(matches!(&events[1], EventKind::AssistantDelta { text } if text == "Hel"));
        assert!(matches!(&events[2], EventKind::AssistantMessage { text } if text == "Hello"));
        match &events[3] {
            EventKind::TurnCompleted { stop: StopReason::Completed, usage: Some(usage) } => {
                assert_eq!(usage.context_used, Some(12));
                assert_eq!(usage.context_window, Some(200000));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn background_work_is_read_with_care() {
        let changed =
            |tasks: Value| json!({"type":"system","subtype":"background_tasks_changed","tasks":tasks});
        // Cloudroom's reading: a command left running.
        let running = changed(json!([{"task_id":"b1","task_type":"local_bash","status":"running"}]));
        assert_eq!(background_running(&running), Some(true));
        // Fields nobody knows yet still count as work going on.
        assert_eq!(background_running(&changed(json!([{"id":"x"}]))), Some(true));
        assert_eq!(background_running(&changed(json!(["b1"]))), Some(true));
        // One still going among ended ones.
        let mixed = changed(json!([{"status":"completed"},{"status":"running"}]));
        assert_eq!(background_running(&mixed), Some(true));
        // Over: an empty list, and entries that all say they ended.
        assert_eq!(background_running(&changed(json!([]))), Some(false));
        let ended = changed(json!([{"status":"Completed"},{"state":"killed"},{"exit_code":0},{"done":true}]));
        assert_eq!(background_running(&ended), Some(false));
        // A shape that is not known counts as nothing going on.
        assert_eq!(background_running(&changed(json!({"b1":"running"}))), Some(false));
        assert_eq!(
            background_running(&json!({"type":"system","subtype":"background_tasks_changed"})),
            Some(false)
        );
        // Other lines say nothing about it.
        assert_eq!(background_running(&json!({"type":"system","subtype":"init","session_id":"s"})), None);
        assert_eq!(background_running(&json!({"type":"assistant","tasks":[{"id":1}]})), None);
    }

    #[test]
    fn sign_in_problems_are_reported_as_auth() {
        let events = run(&[
            json!({"type":"assistant","error":"authentication_failed","message":{"content":[{"type":"text","text":"Not logged in"}]}}),
            json!({"type":"result","subtype":"success","is_error":true,"result":"Not logged in"}),
        ]);
        assert!(matches!(&events[0], EventKind::Error { kind: ErrorKind::Auth, .. }));
        assert!(matches!(&events[1], EventKind::TurnCompleted { stop: StopReason::Failed, .. }));
        assert_eq!(events.len(), 2);
    }

    #[test]
    fn limits_are_recognised() {
        let events = run(&[
            json!({"type":"result","is_error":true,"result":"Claude usage limit reached. Resets at 5pm."}),
        ]);
        assert!(matches!(&events[0], EventKind::Error { kind: ErrorKind::Limit, .. }));
    }

    fn failure(code: &str, text: &str) -> Value {
        json!({"type":"assistant","error":code,"message":{"content":[{"type":"text","text":text}]}})
    }

    fn error_of(events: &[EventKind]) -> (ErrorKind, bool) {
        events
            .iter()
            .find_map(|event| match event {
                EventKind::Error { kind, lasting, .. } => Some((*kind, *lasting)),
                _ => None,
            })
            .expect("an error")
    }

    #[test]
    fn a_bare_429_about_capacity_is_a_blip_not_the_accounts_limit() {
        // Claude Code's own words for a short-term throttle: no reset, no
        // `api_error`. Filed as a limit, it would move the thread to another
        // account (failover) for a moment's busyness.
        let text = "API Error: Request rejected (429) · this may be a temporary capacity issue";
        let events = run(&[failure("rate_limit", text)]);
        assert_eq!(error_of(&events), (ErrorKind::Overloaded, false));
        let events = run(&[failure(
            "rate_limit",
            "Anthropic is temporarily limiting requests (not your usage limit)",
        )]);
        assert_eq!(error_of(&events), (ErrorKind::Overloaded, false));
        let events = run(&[
            json!({"type":"result","is_error":true,"api_error_status":429,"result":"Servers are at capacity"}),
        ]);
        assert_eq!(error_of(&events), (ErrorKind::Overloaded, false));
        // A rate limit that names its reset stays the account's limit.
        let events = run(&[failure("rate_limit", "You've hit your limit · resets 5pm")]);
        assert_eq!(error_of(&events), (ErrorKind::Limit, false));
    }

    #[test]
    fn an_overload_is_its_own_kind() {
        let events = run(&[failure("overloaded", "Overloaded")]);
        assert_eq!(error_of(&events), (ErrorKind::Overloaded, false));
        let events = run(&[failure("server_error", "API Error: Repeated 529 Overloaded errors")]);
        assert_eq!(error_of(&events), (ErrorKind::Overloaded, false));
        // A 529 that ends the turn arrives as a `server_error` with the status
        // on the result.
        let events =
            run(&[json!({"type":"result","subtype":"success","is_error":true,"api_error_status":529,
            "result":"API Error: 529 {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\"}}"})]);
        assert_eq!(error_of(&events), (ErrorKind::Overloaded, false));
    }

    #[test]
    fn a_dead_network_is_offline() {
        for text in [
            "API Error: Can't reach the API server. Check your connection.",
            "No internet route to api.anthropic.com",
            "API Error: Unable to connect to API (ECONNREFUSED)",
            "API Error: Connection dropped",
            "request failed (ENOTFOUND)",
            "socket hang up (ECONNRESET)",
        ] {
            let events = run(&[failure("server_error", text)]);
            assert_eq!(error_of(&events), (ErrorKind::Offline, false), "{text}");
        }
        // With an HTTP status it was the service, not the network.
        let events = run(&[json!({"type":"result","is_error":true,"api_error_status":500,
            "result":"Connection refused by upstream"})]);
        assert_eq!(error_of(&events), (ErrorKind::Backend, false));
        // A server error in other words stays a backend error.
        let events = run(&[failure("server_error", "API Error: 500 Internal server error")]);
        assert_eq!(error_of(&events), (ErrorKind::Backend, false));
    }

    #[test]
    fn spending_and_billing_are_limits_that_do_not_pass_by_themselves() {
        let events = run(&[failure("billing_error", "Your credit balance is too low")]);
        assert_eq!(error_of(&events), (ErrorKind::Limit, true));
        let events =
            run(&[json!({"type":"result","is_error":true,"result":"You have reached your spending limit."})]);
        assert_eq!(error_of(&events), (ErrorKind::Limit, true));
        let events =
            run(&[json!({"type":"result","is_error":true,"result":"This model requires usage credits."})]);
        assert_eq!(error_of(&events), (ErrorKind::Limit, true));
    }

    #[test]
    fn a_limit_without_a_new_event_still_carries_its_reset_time() {
        // A back-to-back limited turn: no `rate_limit_event`, only the frame.
        let events = run(&[
            json!({"type":"assistant","error":"rate_limit","api_error":"usage_limit_reached",
            "api_error_params":{"rate_limit_info":{"status":"rejected","resetsAt":1900000000,"rateLimitType":"five_hour"}},
            "message":{"content":[{"type":"text","text":"You've hit your limit"}]}}),
        ]);
        match &events[0] {
            EventKind::RateLimit { windows, limited: true } => {
                assert_eq!(windows[0].name, "5 hour");
                assert_eq!(windows[0].resets_at.map(|at| at.timestamp()), Some(1900000000));
            }
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(error_of(&events), (ErrorKind::Limit, false));
        // Even worded like capacity, the plan's own limit is a limit.
        let events = run(&[json!({"type":"result","is_error":true,"api_error":"usage_limit_reached",
            "result":"temporary capacity issue"})]);
        assert_eq!(error_of(&events), (ErrorKind::Limit, false));
    }

    #[test]
    fn a_rejected_window_paid_for_with_extra_usage_is_not_a_limit() {
        for (overage, limited) in [("allowed", false), ("allowed_warning", false), ("rejected", true)] {
            let events = run(&[json!({"type":"rate_limit_event","rate_limit_info":{
                "status":"rejected","resetsAt":1900000000,"rateLimitType":"five_hour","overageStatus":overage}})]);
            assert!(
                matches!(&events[0], EventKind::RateLimit { limited: l, .. } if *l == limited),
                "{overage}"
            );
        }
        // Active overage (`isUsingOverage: true`) is also not a limit.
        let overage_active = run(&[json!({"type":"rate_limit_event","rate_limit_info":{
            "status":"rejected","resetsAt":1900000000,"rateLimitType":"five_hour","isUsingOverage":true}})]);
        assert!(matches!(&overage_active[0], EventKind::RateLimit { limited: false, .. }));

        // `unifiedWindows` entries are parsed alongside the top-level window and deduplicated by name.
        let unified = run(&[json!({"type":"rate_limit_event","rate_limit_info":{
        "status":"allowed","rateLimitType":"five_hour","utilization":0.35,"resetsAt":1900000000,
        "unifiedWindows":[
            {"rateLimitType":"five_hour","utilization":0.35,"resetsAt":1900000000},
            {"rateLimitType":"seven_day","utilization":0.6,"resetsAt":1900500000},
            {"name":"seven_day_sonnet","utilization":22.5,"resetsAt":1900600000}
        ]}})]);
        match &unified[0] {
            EventKind::RateLimit { windows, limited: false } => {
                let named: Vec<(&str, Option<f64>)> =
                    windows.iter().map(|w| (w.name.as_str(), w.used_percent)).collect();
                assert_eq!(
                    named,
                    [("5 hour", Some(35.0)), ("weekly", Some(60.0)), ("weekly (Sonnet)", Some(22.5))]
                );
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[tokio::test]
    async fn fast_steer_returns_unsupported_while_default_injects() {
        let mut cmd = if cfg!(windows) {
            let mut c = tokio::process::Command::new("cmd");
            c.args(["/c", "more"]);
            c
        } else {
            tokio::process::Command::new("cat")
        };
        cmd.stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        let mut child = cmd.spawn().expect("spawn dummy stdin sink");
        let stdin = child.stdin.take().expect("stdin");
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let mut backend = ClaudeBackend {
            child,
            job: None,
            stdin: Arc::new(AsyncMutex::new(Some(stdin))),
            shared: Arc::new(Mutex::new(Shared::default())),
            out: tx,
            pictures: std::env::temp_dir(),
            took_instructions: false,
            fast_steer: false,
        };
        // Default soft-steer injects into the live turn.
        assert_eq!(backend.steer("keep going", &[]).await.unwrap(), SteerOutcome::Injected);
        // Fast steer returns Unsupported so Runner interrupts active tools immediately.
        backend.set_fast_steer(true);
        assert_eq!(backend.steer("stop and switch", &[]).await.unwrap(), SteerOutcome::Unsupported);
        backend.force_kill().await;
    }

    #[test]
    fn permission_prompts_become_approval_requests() {
        let shared = Mutex::new(Shared::default());
        let events = translate(
            &json!({"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}),
            &shared,
        );
        assert!(matches!(&events[0], EventKind::ApprovalRequest { id, tool, summary, .. }
            if id == "r1" && tool == "Bash" && summary == "ls"));
        assert!(shared.lock().unwrap().approvals.contains_key("r1"));
    }

    #[test]
    fn a_result_with_queued_turns_does_not_end_the_turn() {
        let events = run(&[json!({"type":"result","is_error":false,"queued_turn_count":1})]);
        assert!(events.is_empty());
    }

    #[test]
    fn usage_probe_args_and_request_shape() {
        let probe_dir = ProbeDir::new().unwrap();
        let dir_path = probe_dir.path().to_path_buf();
        assert_eq!(
            serde_json::from_str::<Value>(&std::fs::read_to_string(probe_dir.settings_path()).unwrap())
                .unwrap(),
            json!({"disableAllHooks": true, "cleanupPeriodDays": 3650})
        );
        assert_eq!(std::fs::read_to_string(probe_dir.mcp_path()).unwrap(), r#"{"mcpServers":{}}"#);
        let settings = probe_dir.settings_path();
        let mcp = probe_dir.mcp_path();
        let to_strings = |args: Vec<std::ffi::OsString>| -> Vec<String> {
            args.into_iter().map(|a| a.to_string_lossy().into_owned()).collect()
        };
        assert_eq!(
            to_strings(usage_probe_args(&settings, &mcp, false)),
            vec![
                "--no-session-persistence",
                "--setting-sources",
                "",
                "--disable-slash-commands",
                "--settings",
                &settings.to_string_lossy(),
                "--mcp-config",
                &mcp.to_string_lossy(),
                "--strict-mcp-config",
            ]
        );
        assert_eq!(
            to_strings(usage_probe_args(&settings, &mcp, true)),
            vec![
                "--no-session-persistence",
                "--setting-sources",
                "",
                "--disable-slash-commands",
                "--settings",
                &settings.to_string_lossy(),
                "--mcp-config",
                &mcp.to_string_lossy(),
            ]
        );
        drop(probe_dir);
        assert!(!dir_path.exists(), "ProbeDir must clean up on drop");
        assert_eq!(usage_request(), json!({ "subtype": "get_usage", "skip_behaviors": true }));
        assert_eq!(
            usage_control_request("octet-usage"),
            json!({
                "type": "control_request",
                "request_id": "octet-usage",
                "request": { "subtype": "get_usage", "skip_behaviors": true },
            })
        );
        // Signed-out Claude Code (older program without `account` in `initialize`)
        // answers rate_limits_available: false and subscription_type: null.
        assert_eq!(
            usage_reading(
                &json!({}),
                &json!({
                    "rate_limits_available": false,
                    "subscription_type": null,
                    "rate_limits": null,
                }),
            ),
            Some(crate::usage_check::Reading::SignedOut)
        );
        // Without an explicit null subscription_type, unavailable limits stay inconclusive.
        assert_eq!(usage_reading(&json!({}), &json!({ "rate_limits_available": false })), None);
        assert_eq!(
            usage_reading(&json!({}), &json!({ "rate_limits_available": false, "subscription_type": "max" })),
            None
        );
    }

    #[test]
    fn usage_reading_matches_claude_code_2_1_339_states() {
        // Never signed in: initialize reports tokenSource "none".
        let never_signed_in = json!({
            "account": { "tokenSource": "none", "apiProvider": "firstParty" },
        });
        assert!(signed_out_at_start(&never_signed_in));

        // Login ran out (expired and renewal refused): initialize also reports tokenSource "none".
        let expired = json!({
            "account": { "tokenSource": "none", "apiProvider": "firstParty" },
        });
        assert!(signed_out_at_start(&expired));

        // Refused renewal on the same start: initialize still names the plan,
        // get_usage reports subscription_type: null (the program just erased
        // the sign-in) -> SignedOut at once.
        let plan_init = json!({
            "account": { "subscriptionType": "Claude Max", "apiProvider": "firstParty" },
        });
        assert!(!signed_out_at_start(&plan_init));
        assert_eq!(
            usage_reading(
                &plan_init,
                &json!({
                    "subscription_type": null,
                    "rate_limits_available": true,
                    "rate_limits": null,
                }),
            ),
            Some(crate::usage_check::Reading::SignedOut)
        );

        // No network (renewal could not be tried) or refused by the service
        // before running out locally: plan still named, no limits -> None.
        assert_eq!(
            usage_reading(
                &plan_init,
                &json!({
                    "subscription_type": "max",
                    "rate_limits_available": true,
                    "rate_limits": null,
                }),
            ),
            None
        );

        // Healthy: windows for 5 hour and weekly.
        let healthy_init = json!({
            "account": {
                "email": "user@example.com",
                "organization": "Org",
                "subscriptionType": "Claude Max",
                "apiProvider": "firstParty",
            },
        });
        assert!(!signed_out_at_start(&healthy_init));
        match usage_reading(
            &healthy_init,
            &json!({
                "subscription_type": "max",
                "rate_limits_available": true,
                "rate_limits": {
                    "five_hour": { "utilization": 18.0, "resets_at": "2030-01-01T05:00:00Z" },
                    "seven_day": { "utilization": 42.0, "resets_at": "2030-01-07T00:00:00Z" },
                },
            }),
        ) {
            Some(crate::usage_check::Reading::UsageWindows { windows }) => {
                let names: Vec<(&str, Option<f64>)> =
                    windows.iter().map(|w| (w.name.as_str(), w.used_percent)).collect();
                assert!(names.contains(&("5 hour", Some(18.0))), "{names:?}");
                assert!(names.contains(&("weekly", Some(42.0))), "{names:?}");
            }
            other => panic!("expected UsageWindows, got {other:?}"),
        }

        // Old program (no `account` in initialize) falls back to get_usage fields.
        assert!(!signed_out_at_start(&json!({})));
        assert_eq!(
            usage_reading(
                &json!({}),
                &json!({
                    "subscription_type": null,
                    "rate_limits_available": false,
                    "rate_limits": null,
                }),
            ),
            Some(crate::usage_check::Reading::SignedOut)
        );
        // When account.tokenSource is present and not "none", the fallback does not apply.
        let oauth_init = json!({
            "account": { "tokenSource": "oauth", "apiProvider": "firstParty" },
        });
        assert!(!signed_out_at_start(&oauth_init));
        assert_eq!(
            usage_reading(
                &oauth_init,
                &json!({
                    "subscription_type": null,
                    "rate_limits_available": false,
                    "rate_limits": null,
                }),
            ),
            None
        );
    }

    #[test]
    fn a_second_look_only_after_an_inconclusive_answer_of_a_signed_in_program() {
        let plan_init = json!({
            "account": { "subscriptionType": "Claude Max", "apiProvider": "firstParty" },
        });
        // Refused by the service before running out here: plan named, no
        // limits, subscription_type still named -> worth a second look.
        let inconclusive =
            json!({ "subscription_type": "max", "rate_limits_available": true, "rate_limits": null });
        assert!(worth_second_look(&plan_init, &inconclusive));
        // Without subscription_type at all it is just as inconclusive.
        assert!(worth_second_look(&plan_init, &json!({ "rate_limits_available": true })));
        // Already signed out (subscription_type: null) -> no.
        assert!(!worth_second_look(
            &plan_init,
            &json!({ "subscription_type": null, "rate_limits_available": true, "rate_limits": null }),
        ));
        // Windows were read -> no.
        let windows = json!({
            "subscription_type": "max",
            "rate_limits_available": true,
            "rate_limits": { "five_hour": { "utilization": 18.0, "resets_at": "2030-01-01T05:00:00Z" } },
        });
        assert!(!worth_second_look(&plan_init, &windows));
        let healthy_init = json!({
            "account": { "email": "user@example.com", "subscriptionType": "Claude Max", "apiProvider": "firstParty" },
        });
        assert!(!worth_second_look(&healthy_init, &windows));
        // Signed out at start (never signed in, or ran out): no plan named -> no.
        let none = json!({ "account": { "tokenSource": "none", "apiProvider": "firstParty" } });
        assert!(!worth_second_look(&none, &inconclusive));
        // Old program without `account`, and an `oauth` one without a plan -> no.
        assert!(!worth_second_look(&json!({}), &inconclusive));
        assert!(!worth_second_look(
            &json!({}),
            &json!({ "subscription_type": null, "rate_limits_available": false, "rate_limits": null }),
        ));
        let oauth_init = json!({ "account": { "tokenSource": "oauth", "apiProvider": "firstParty" } });
        assert!(!worth_second_look(
            &oauth_init,
            &json!({ "subscription_type": null, "rate_limits_available": false, "rate_limits": null }),
        ));
        assert!(!worth_second_look(&oauth_init, &inconclusive));
        // A blank plan name counts as none.
        let blank = json!({ "account": { "subscriptionType": "  " } });
        assert!(!worth_second_look(&blank, &inconclusive));
    }

    #[test]
    fn system_prompt_args_passes_trimmed_instructions() {
        assert_eq!(system_prompt_args(Some("  Be brief. ")), vec!["--append-system-prompt", "Be brief."]);
        assert!(system_prompt_args(None).is_empty());
        assert!(system_prompt_args(Some("   ")).is_empty());
    }

    #[test]
    fn claude_emits_incremental_cost_skips_replays_and_folds_steered_results() {
        let shared = Mutex::new(Shared::default());

        // (a) Replayed assistant and result frames on --resume are ignored.
        let replay_assistant = json!({
            "type": "assistant",
            "isReplay": true,
            "uuid": "old-u1",
            "message": {
                "content": [{ "type": "text", "text": "old reply" }],
                "usage": { "input_tokens": 9999, "output_tokens": 999 }
            }
        });
        assert!(translate(&replay_assistant, &shared).is_empty());
        assert_eq!(shared.lock().unwrap().context_used, None);

        let replay_result = json!({
            "type": "result",
            "isReplay": true,
            "is_error": false,
            "total_cost_usd": 0.50,
            "usage": { "input_tokens": 9999, "output_tokens": 999 }
        });
        assert!(translate(&replay_result, &shared).is_empty());

        // (b) Multi-turn cumulative total_cost_usd emits incremental cost deltas.
        let turn1 = translate(
            &json!({
                "type": "result",
                "is_error": false,
                "total_cost_usd": 0.12,
                "usage": { "input_tokens": 100, "output_tokens": 20 }
            }),
            &shared,
        );
        let Some(EventKind::TurnCompleted { usage: Some(u1), .. }) = turn1.into_iter().next() else {
            panic!("expected TurnCompleted for turn 1");
        };
        assert!((u1.cost_usd.unwrap() - 0.12).abs() < 1e-9, "turn 1 cost: {:?}", u1.cost_usd);

        let turn2 = translate(
            &json!({
                "type": "result",
                "is_error": false,
                "total_cost_usd": 0.30,
                "usage": { "input_tokens": 200, "output_tokens": 30 }
            }),
            &shared,
        );
        let Some(EventKind::TurnCompleted { usage: Some(u2), .. }) = turn2.into_iter().next() else {
            panic!("expected TurnCompleted for turn 2");
        };
        assert!((u2.cost_usd.unwrap() - 0.18).abs() < 1e-9, "turn 2 cost delta: {:?}", u2.cost_usd);

        // (c) Steered intermediate result (queued_turn_count > 0) folds tokens into final result.
        let steered_mid = translate(
            &json!({
                "type": "result",
                "queued_turn_count": 1,
                "is_error": false,
                "total_cost_usd": 0.35,
                "usage": { "input_tokens": 100, "cache_read_input_tokens": 50, "output_tokens": 25 }
            }),
            &shared,
        );
        assert!(steered_mid.is_empty());

        let steered_final = translate(
            &json!({
                "type": "result",
                "queued_turn_count": 0,
                "is_error": false,
                "total_cost_usd": 0.42,
                "usage": { "input_tokens": 200, "output_tokens": 40 }
            }),
            &shared,
        );
        let Some(EventKind::TurnCompleted { usage: Some(u3), .. }) = steered_final.into_iter().next() else {
            panic!("expected TurnCompleted for steered final");
        };
        assert_eq!(u3.input_tokens, 350);
        assert_eq!(u3.output_tokens, 65);
        assert!((u3.cost_usd.unwrap() - 0.12).abs() < 1e-9, "steered cost delta: {:?}", u3.cost_usd);
    }

    #[test]
    fn thread_settings_enables_tool_search_only_when_requested_and_translate_ignores_server_tool_blocks() {
        let off = thread_settings(None, 1_000_000, false, false);
        assert!(off["env"].get("ENABLE_TOOL_SEARCH").is_none());

        let on = thread_settings(None, 1_000_000, false, true);
        assert_eq!(on["env"]["ENABLE_TOOL_SEARCH"], json!("true"));
        assert_eq!(on["env"]["CLAUDE_CODE_AUTO_COMPACT_WINDOW"], json!("1000000"));

        let shared = Mutex::new(Shared::default());
        let frame = json!({
            "type": "assistant",
            "uuid": "u-ts-1",
            "message": {
                "content": [
                    {
                        "type": "server_tool_use",
                        "id": "srvtoolu_1",
                        "name": "tool_search_tool_bm25",
                        "input": { "query": "browser" }
                    },
                    {
                        "type": "tool_search_tool_result",
                        "tool_use_id": "srvtoolu_1",
                        "content": {
                            "type": "tool_search_tool_search_result",
                            "tool_references": [
                                { "type": "tool_reference", "tool_name": "mcp__octet__browser_open" }
                            ]
                        }
                    },
                    {
                        "type": "text",
                        "text": "Found the browser tool."
                    }
                ]
            }
        });
        let events = translate(&frame, &shared);
        assert_eq!(events.len(), 1);
        match &events[0] {
            EventKind::AssistantMessage { text } => assert_eq!(text, "Found the browser tool."),
            other => panic!("expected AssistantMessage, got {other:?}"),
        }
    }
}
