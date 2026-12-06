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
    DELEGATE_TOOL, SECRET_TOOLS, SERVER_TOOLS, SKILL_TOOL, THREAD_TOOLS, TOOL_SERVER,
};

/// Octet's own tools, as Claude Code's `--allowedTools` names them: they
/// need no yes from Claude Code.
pub(crate) fn allowed_tools() -> String {
    [DELEGATE_TOOL, SKILL_TOOL]
        .into_iter()
        .chain(BROWSER_TOOLS)
        .chain(SERVER_TOOLS)
        .chain(SECRET_TOOLS)
        .chain([ASK_TOOL])
        .chain(THREAD_TOOLS)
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
const NOT_SERVED: &str = "ScheduleWakeup,CronCreate,CronDelete,CronList,RemoteTrigger";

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
pub(crate) fn walls(permission: PermissionMode, read_only: bool, pictures: &Path) -> Vec<OsString> {
    let refused = match read_only {
        true => format!("{NOT_SERVED},{READ_ONLY_DISALLOWED}"),
        false => NOT_SERVED.to_string(),
    };
    vec![
        "--permission-mode".into(),
        permission_flag(permission).into(),
        "--add-dir".into(),
        pictures.into(),
        "--disallowedTools".into(),
        refused.into(),
    ]
}

pub(crate) fn system_prompt_args(instructions: Option<&str>) -> Vec<&str> {
    match instructions.map(str::trim).filter(|text| !text.is_empty()) {
        Some(text) => vec!["--append-system-prompt", text],
        None => Vec::new(),
    }
}

pub struct ClaudeBackend {
    child: Child,
    /// Written to by the backend and by the reader (which asks for the
    /// limits after a turn), one whole line at a time. `None` once given up
    /// at the stop, which is what ends Claude Code's input.
    stdin: Input,
    shared: Arc<Mutex<Shared>>,
    out: OutTx,
    /// The thread's pictures folder (`pictures_dir`).
    pictures: PathBuf,
    took_instructions: bool,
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
    /// It did not take the fork up: it is stopped at once.
    refused: bool,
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
                    "timeout": 10,
                }],
            }],
        },
    })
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
        cmd.args(base_args())
            // Each message Octet writes comes back with the id Octet gave
            // it, which says where it stands among the answers.
            .args([
                "--include-partial-messages",
                "--replay-user-messages",
                "--permission-prompt-tool",
                "stdio",
            ])
            .args(walls(config.permission, config.read_only, &pictures))
            .current_dir(&config.cwd)
            // Claude Code's own updater must not change the program under
            // a running thread (documented: background updates only).
            .env("DISABLE_AUTOUPDATER", "1");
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
        if let Some(guard) = config.guard.as_ref().filter(|guard| crate::Guard::on(Some(guard))) {
            // The guard against catastrophic commands, as a hook, given only
            // while the guard is on (off, Claude Code is started as before
            // the guard, which is the way out should a version of it refuse
            // the setting). The hook looks the switch up itself, so
            // switching it off, or on again, takes effect on the next
            // command. Hooks of the user's own settings are added to it,
            // never replaced.
            let file = config.state_dir.join("guard-settings.json");
            octet_core::paths::write_private(&file, &serde_json::to_vec_pretty(&guard_settings(guard))?)
                .with_context(|| format!("cannot write {}", file.display()))?;
            cmd.arg("--settings").arg(&file);
        }

        let mut child = cmd.spawn().context("could not start Claude Code")?;
        let stdin = child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
        let stderr = collect_stderr(child.stderr.take().ok_or_else(|| anyhow!("no stderr"))?);

        let shared = Arc::new(Mutex::new(Shared {
            expect_session: fork.map(|fork| fork.session_id.clone()),
            last_answer: config.last_answer.clone(),
            // A new conversation has no answers yet; one picked up is known
            // only when Octet was told its last answer.
            last_known: config.resume.is_none() || config.last_answer.is_some(),
            ..Shared::default()
        }));
        let stdin = Arc::new(AsyncMutex::new(Some(stdin)));
        let reader = Reader { shared: shared.clone(), stdin: stdin.clone(), out: out.clone() };
        tokio::spawn(reader.run(stdout, stderr));

        Ok(Self { child, stdin, shared, out, pictures, took_instructions })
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
                self.shared.lock().unwrap().refused = true;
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
fn managed_mcp_path() -> &'static Path {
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

/// Probe-hygiene flags for a standalone `usage_now` start: no session files,
/// no hooks, no MCP servers (and `--strict-mcp-config` when no enterprise
/// managed MCP file is present).
fn usage_probe_args(has_managed_mcp: bool) -> Vec<&'static str> {
    let mut args = vec![
        "--no-session-persistence",
        "--settings",
        r#"{"disableAllHooks":true}"#,
        "--mcp-config",
        r#"{"mcpServers":{}}"#,
    ];
    if !has_managed_mcp {
        args.push("--strict-mcp-config");
    }
    args
}

/// Interpret an answer to a standalone `get_usage` probe as a usage check
/// reading: the rate-limit windows when available, [`Reading::SignedOut`] when
/// Claude Code explicitly reports no subscription and no rate limits
/// (`rate_limits_available: false` with `subscription_type: null`), or `None`
/// when nothing usable was returned.
fn usage_reading(answer: &Value) -> Option<crate::usage_check::Reading> {
    if let Some(windows) = usage_windows(answer).filter(|windows| !windows.is_empty()) {
        return Some(crate::usage_check::Reading::UsageWindows { windows });
    }
    if answer["rate_limits_available"] == false && answer.get("subscription_type") == Some(&Value::Null) {
        return Some(crate::usage_check::Reading::SignedOut);
    }
    None
}

/// Build a standalone probe command for Claude Code (model discovery or
/// usage checks): no session files, no hooks, no MCP servers, no auto-update
/// or IDE auto-connect, scoped to `profile_dir` when given.
pub(crate) fn probe_command(profile_dir: Option<&Path>) -> Result<tokio::process::Command> {
    let mut cmd = program()?.command();
    cmd.args(base_args())
        .args(usage_probe_args(managed_mcp_path().exists()))
        .env("DISABLE_AUTOUPDATER", "1")
        .env("ENABLE_CLAUDEAI_MCP_SERVERS", "false")
        .env("CLAUDE_CODE_AUTO_CONNECT_IDE", "0")
        .env("CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL", "1");
    if let Some(profile) = profile_dir {
        cmd.env(CLAUDE.profile_env, profile);
    }
    #[cfg(unix)]
    cmd.process_group(0);
    Ok(cmd)
}

/// What is left of the limits of the account in `profile_dir`, from a
/// Claude Code started for nothing else, as the model list's start is
/// (`catalog`): `initialize`, then `get_usage`, read as after a turn
/// ([`usage_reading`]). No message is sent, so no turn is run. `None`
/// when it could not be started, did not answer within its own short
/// time, refused, or had nothing to show. The program and what it started
/// are ended before this returns, and when the caller gives up waiting.
pub(crate) async fn usage_now(profile_dir: Option<&Path>) -> Option<crate::usage_check::Reading> {
    let mut cmd = probe_command(profile_dir).ok()?;
    let mut child = cmd.spawn().ok()?;
    let pid = child.id();
    let ender = crate::process::EndsTree::new(pid);
    let windows = async {
        let mut stdin = child.stdin.take()?;
        let stdout = child.stdout.take()?;
        // Read and dropped, so that it never stops for want of a reader.
        let _stderr = collect_stderr(child.stderr.take()?);
        let mut lines = BufReader::new(stdout).lines();
        // The answer to one control request: what it carries when it went
        // well (as `answered` reads it), `None` when refused or closed.
        async fn answer(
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
        let init = json!({
            "type": "control_request",
            "request_id": "octet-init",
            "request": { "subtype": "initialize" },
        });
        stdin.write_all(format!("{init}\n").as_bytes()).await.ok()?;
        stdin.flush().await.ok()?;
        answer(&mut lines, "octet-init").await?;
        let ask = usage_control_request("octet-usage");
        stdin.write_all(format!("{ask}\n").as_bytes()).await.ok()?;
        stdin.flush().await.ok()?;
        let usage =
            tokio::time::timeout(USAGE_CHECK_ANSWER, answer(&mut lines, "octet-usage")).await.ok()??;
        usage_reading(&usage)
    }
    .await;
    crate::process::kill_tree(pid, &mut child).await;
    ender.ended();
    windows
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
        if self.shared.lock().unwrap().refused {
            // It did not take the conversation up: nothing of its work is
            // wanted, and it is not given time to go on with it.
            let _ = self.child.kill().await;
            return;
        }
        // Its input ends when the handle is given up (`shutdown` of it only
        // flushes on Windows, and the program would wait until killed).
        drop(self.stdin.lock().await.take());
        let exited = tokio::time::timeout(Duration::from_secs(3), self.child.wait()).await;
        if exited.is_err() {
            let _ = self.child.kill().await;
        }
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
            // A message steered in mid-turn can be run as a follow-on turn;
            // the work is only over when nothing is queued behind this result.
            if message["queued_turn_count"].as_u64().unwrap_or(0) > 0 {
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
            let usage = &message["usage"];
            events.push(EventKind::TurnCompleted {
                stop,
                usage: Some(Usage {
                    input_tokens: usage["input_tokens"].as_u64().unwrap_or(0)
                        + usage["cache_read_input_tokens"].as_u64().unwrap_or(0)
                        + usage["cache_creation_input_tokens"].as_u64().unwrap_or(0),
                    output_tokens: usage["output_tokens"].as_u64().unwrap_or(0),
                    context_used: shared.context_used,
                    context_window: shared.context_window,
                    cost_usd: message["total_cost_usd"].as_f64(),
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
    let utilization = info["utilization"].as_f64().map(|u| if u <= 1.0 { u * 100.0 } else { u });
    let resets_at = info["resetsAt"].as_i64().and_then(|secs| DateTime::<Utc>::from_timestamp(secs, 0));
    // A rejected window the account pays extra usage for is not a limit.
    let paying = matches!(info["overageStatus"].as_str(), Some("allowed" | "allowed_warning"));
    let limited = info["status"] == "rejected" && !paying;
    let name = match info["rateLimitType"].as_str().unwrap_or("usage") {
        "seven_day_overage_included" => scoped_model.map(|model| format!("weekly ({model})")),
        kind => Some(window_name(kind)),
    };
    let windows: Vec<RateWindow> =
        name.map(|name| RateWindow { name, used_percent: utilization, resets_at }).into_iter().collect();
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
                    "timeout": 10,
                }],
            }] } })
        );
        // Nothing that would switch the user's own hooks off.
        assert!(!guard_settings(&guard).to_string().contains("disableAllHooks"));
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
             mcp__octet__secret_list,mcp__octet__secret_run,mcp__octet__ask,\
             mcp__octet__thread_list,mcp__octet__thread_read,mcp__octet__thread_diff,\
             mcp__octet__thread_create,mcp__octet__thread_send,mcp__octet__thread_stop"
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
                    false => "ScheduleWakeup,CronCreate,CronDelete,CronList,RemoteTrigger".into(),
                    true => "ScheduleWakeup,CronCreate,CronDelete,CronList,RemoteTrigger,\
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
        assert_eq!(
            usage_probe_args(false),
            vec![
                "--no-session-persistence",
                "--settings",
                r#"{"disableAllHooks":true}"#,
                "--mcp-config",
                r#"{"mcpServers":{}}"#,
                "--strict-mcp-config",
            ]
        );
        assert_eq!(
            usage_probe_args(true),
            vec![
                "--no-session-persistence",
                "--settings",
                r#"{"disableAllHooks":true}"#,
                "--mcp-config",
                r#"{"mcpServers":{}}"#,
            ]
        );
        assert_eq!(usage_request(), json!({ "subtype": "get_usage", "skip_behaviors": true }));
        assert_eq!(
            usage_control_request("octet-usage"),
            json!({
                "type": "control_request",
                "request_id": "octet-usage",
                "request": { "subtype": "get_usage", "skip_behaviors": true },
            })
        );
        // Signed-out Claude Code answers rate_limits_available: false and subscription_type: null.
        assert_eq!(
            usage_reading(&json!({
                "rate_limits_available": false,
                "subscription_type": null,
                "rate_limits": null,
            })),
            Some(crate::usage_check::Reading::SignedOut)
        );
        // Without an explicit null subscription_type, unavailable limits stay inconclusive.
        assert_eq!(usage_reading(&json!({ "rate_limits_available": false })), None);
        assert_eq!(
            usage_reading(&json!({ "rate_limits_available": false, "subscription_type": "max" })),
            None
        );
    }

    #[test]
    fn system_prompt_args_passes_trimmed_instructions() {
        assert_eq!(system_prompt_args(Some("  Be brief. ")), vec!["--append-system-prompt", "Be brief."]);
        assert!(system_prompt_args(None).is_empty());
        assert!(system_prompt_args(Some("   ")).is_empty());
    }
}
