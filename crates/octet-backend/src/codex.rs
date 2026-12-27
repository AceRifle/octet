//! Codex adapter.
//!
//! Drives the official `codex app-server`, the JSON-RPC interface OpenAI
//! provides for custom clients. See `docs/protocols.md`.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use octet_core::event::{
    ApprovalDecision, ErrorKind, EventKind, Question, QuestionAnswer, QuestionOption, StopReason, Usage,
};
use octet_core::model::{Attachment, PermissionMode, RateWindow};
use serde_json::{json, Value};
use tokio::process::Child;

use crate::mcp::Handed;
use crate::process::find_program;
use crate::provider::CODEX;
use crate::rpc::{self, Incoming, Rpc, Server};
use crate::{
    Backend, BackendOut, CompactOutcome, OutTx, SessionConfig, SteerOutcome, ToolServer, TOOL_SERVER,
};

/// Settings that tell Codex about Octet's tool server, as `-c key=value`
/// overrides (the values are TOML; a JSON string is a valid TOML string).
pub(crate) fn tool_overrides(tools: &ToolServer) -> Vec<String> {
    let quoted = |text: &str| serde_json::to_string(text).unwrap_or_default();
    let args: Vec<String> = tools.args.iter().map(|arg| quoted(arg)).collect();
    let key = format!("mcp_servers.{TOOL_SERVER}");
    vec![
        "-c".into(),
        format!("{key}.command={}", quoted(&tools.command.to_string_lossy())),
        "-c".into(),
        format!("{key}.args=[{}]", args.join(",")),
        // A sub-agent may work for a long time.
        "-c".into(),
        format!("{key}.tool_timeout_sec=14400"),
    ]
}

/// Settings that tell Codex about the user's (and the project's) own tool
/// servers, as more `-c` overrides, and the environment values that go
/// with them. A program is Octet's launcher (`command`, `args`), which
/// carries no secret. A web address is `url` and `env_http_headers`: the
/// headers' values are secrets, so the override only names an environment
/// value (`OCTET_MCP_SECRET_TOKEN_<n>`) that Codex alone is started with.
pub(crate) fn server_overrides(servers: &[Handed]) -> (Vec<String>, Vec<(String, String)>) {
    let quoted = |text: &str| serde_json::to_string(text).unwrap_or_default();
    let (mut out, mut secrets) = (Vec::new(), Vec::new());
    let mut set = |setting: String| {
        out.push("-c".to_string());
        out.push(setting);
    };
    for server in servers {
        match server {
            Handed::Program { name, command, args } => {
                let key = format!("mcp_servers.{name}");
                let args: Vec<String> = args.iter().map(|arg| quoted(arg)).collect();
                set(format!("{key}.command={}", quoted(&command.to_string_lossy())));
                set(format!("{key}.args=[{}]", args.join(",")));
            }
            Handed::Web { name, url, headers } => {
                let key = format!("mcp_servers.{name}");
                set(format!("{key}.url={}", quoted(url)));
                let mut named = Vec::new();
                for (header, value) in headers {
                    let variable = format!("{}{}", crate::mcp::HEADER_SECRET, secrets.len());
                    named.push(format!("{} = {}", quoted(header), quoted(&variable)));
                    secrets.push((variable, value.clone()));
                }
                if !named.is_empty() {
                    set(format!("{key}.env_http_headers={{ {} }}", named.join(", ")));
                }
            }
        }
    }
    (out, secrets)
}

// ───────────────────────── the guard ─────────────────────────

/// The command line Codex runs for the guard's hook. Codex hands it to a
/// shell (`cmd.exe /C "…"` on Windows, `$SHELL -lc …` elsewhere), so the
/// two paths are quoted for that shell. It must stay byte for byte what its
/// trust entry was worked out from.
pub(crate) fn guard_command(guard: &crate::Guard) -> String {
    let program = guard.program.to_string_lossy();
    let switch = guard.switch.to_string_lossy();
    if cfg!(windows) {
        // cmd takes off the outer pair of quotes Codex puts around it all.
        format!("\"{program}\" __guard codex \"{switch}\"")
    } else {
        let quoted = |text: &str| format!("'{}'", text.replace('\'', r"'\''"));
        format!("{} __guard codex {}", quoted(&program), quoted(&switch))
    }
}

/// How Codex names the hooks that come from `-c` on its command line, as
/// the start of their key in `hooks.state` (`hooks/src/engine/discovery.rs`,
/// `synthetic_layer_path("<session-flags>/config.toml")`, Codex 0.169.0).
fn session_flags_source() -> &'static str {
    if cfg!(windows) {
        r"C:\<session-flags>\config.toml"
    } else {
        "/<session-flags>/config.toml"
    }
}

/// The hash Codex trusts a hook by (`hook_hash` and `version_for_toml`):
/// SHA-256 of the hook's normalised identity as JSON with its keys sorted.
fn hook_trust_hash(command: &str) -> String {
    use sha2::{Digest, Sha256};
    // Keys in sorted order, written out so no feature of serde_json can
    // change it.
    let identity = format!(
        "{{\"event_name\":\"pre_tool_use\",\"hooks\":[{{\"async\":false,\"command\":{},\"timeout\":{GUARD_TIMEOUT},\
         \"type\":\"command\"}}],\"matcher\":\"Bash\"}}",
        serde_json::to_string(command).unwrap_or_default()
    );
    let hash = Sha256::digest(identity.as_bytes());
    format!("sha256:{}", hash.iter().map(|byte| format!("{byte:02x}")).collect::<String>())
}

/// Seconds Codex gives the guard's hook.
const GUARD_TIMEOUT: u64 = if cfg!(windows) { 30 } else { 10 };

/// Whether a path can go into the hook's command line as it is. Codex
/// hands that line to `cmd /C` on Windows, where `%`, `"`, `^` and `!`
/// can change what it means; a line break ends it on any computer.
fn fits_the_hook_line(path: &str, windows: bool) -> bool {
    let breaks = path.contains(['\n', '\r']);
    !breaks && !(windows && path.contains(['%', '"', '^', '!']))
}

/// The guard against catastrophic commands as a `PreToolUse` hook for
/// Codex: one `-c hooks=…` before `app-server`, with the entry that says
/// it is trusted (worked out as Codex works it out). Never Codex's switch
/// that trusts every hook. When the entry does not match, Codex skips the
/// hook and the command runs as it does today. `None` when Octet's program
/// or the switch is in a folder whose name the hook's command line cannot
/// carry safely.
pub(crate) fn guard_override(guard: &crate::Guard) -> Option<Vec<String>> {
    let fits = |path: &Path| fits_the_hook_line(&path.to_string_lossy(), cfg!(windows));
    if !fits(&guard.program) || !fits(&guard.switch) {
        return None;
    }
    let command = guard_command(guard);
    let quoted = |text: &str| serde_json::to_string(text).unwrap_or_default();
    let key = format!("{}:pre_tool_use:0:0", session_flags_source());
    Some(vec![
        "-c".into(),
        format!(
            "hooks={{PreToolUse=[{{matcher=\"Bash\",hooks=[{{type=\"command\",command={},timeout={GUARD_TIMEOUT}}}]}}],\
             state={{{}={{enabled=true,trusted_hash={}}}}}}}",
            quoted(&command),
            quoted(&key),
            quoted(&hook_trust_hash(&command)),
        ),
    ])
}

/// Said in the thread when Codex is started without the guard's hook.
pub(crate) const GUARD_NOT_GIVEN: &str =
    "Octet's guard could not be given to this Codex; commands run as Codex itself allows.";

/// Minimum Codex CLI version required to use `model` safely.
/// Sending `gpt-6.3-*` to Codex `< 0.177.3` causes a runaway compaction loop.
pub(crate) fn codex_model_min_version(model: &str) -> Option<(u64, u64, u64)> {
    model.trim().to_ascii_lowercase().starts_with("gpt-6.3-").then_some((0, 177, 3))
}

/// Extract the first `major.minor.patch` semver triple from `s` (for example
/// `"0.177.3"`, `"codex-cli/0.177.3"`, or `"v0.177.3-beta.1"`).
pub(crate) fn parse_semver(s: &str) -> Option<(u64, u64, u64)> {
    let bytes = s.as_bytes();
    for i in 0..bytes.len() {
        if !bytes[i].is_ascii_digit() || (i > 0 && bytes[i - 1].is_ascii_digit()) {
            continue;
        }
        let mut parts = s[i..].splitn(3, '.');
        let major_s = parts.next()?;
        let minor_s = parts.next()?;
        let patch_rest = parts.next()?;
        if major_s.is_empty()
            || !major_s.bytes().all(|b| b.is_ascii_digit())
            || minor_s.is_empty()
            || !minor_s.bytes().all(|b| b.is_ascii_digit())
        {
            continue;
        }
        let patch_s: String = patch_rest.chars().take_while(char::is_ascii_digit).collect();
        if patch_s.is_empty() {
            continue;
        }
        if let (Ok(maj), Ok(min), Ok(pat)) = (major_s.parse(), minor_s.parse(), patch_s.parse()) {
            return Some((maj, min, pat));
        }
    }
    None
}

/// Extract the Codex CLI version reported in its `initialize` response.
fn codex_init_version(init: &Value) -> Option<(u64, u64, u64)> {
    init["serverInfo"]["version"]
        .as_str()
        .and_then(parse_semver)
        .or_else(|| init["userAgent"].as_str().and_then(parse_semver))
}

/// Refuse to start a turn with a model whose minimum Codex CLI version is
/// newer than the running CLI's reported version.
fn check_codex_model_version(model: &str, init: &Value) -> Result<()> {
    let Some(min) = codex_model_min_version(model) else {
        return Ok(());
    };
    let Some(found) = codex_init_version(init) else {
        return Ok(());
    };
    if found < min {
        bail!(
            "Update Codex to {}.{}.{} or newer in Settings → Accounts before using {model}.",
            min.0,
            min.1,
            min.2
        );
    }
    Ok(())
}

/// Start `codex app-server` and complete the handshake. `before`: settings
/// for Codex as a whole, given before `app-server`.
pub(crate) async fn start_server(
    profile_dir: Option<&Path>,
    cwd: Option<&Path>,
    before: &[String],
    overrides: &[String],
    secrets: &[(String, String)],
) -> Result<(Server, Value)> {
    let cmd = server_command(profile_dir, cwd, before, overrides, secrets)?;
    let rpc::Server { child, rpc, incoming } = rpc::start(cmd, "Codex", false)?;
    let run = crate::process::ShortRun::new(child);
    let init = match handshake(&rpc).await {
        Ok(init) => init,
        Err(err) => {
            rpc.close().await;
            run.end().await;
            return Err(err);
        }
    };
    Ok((Server { child: run.into_child(), rpc, incoming }, init))
}

/// Start `codex app-server` for a short question (model list, limits,
/// identity): in its own process group on unix, owned by [`ShortRun`] so
/// every exit and give-up path ends it gently. The account is held in use
/// (`codex_store::in_use`, waiting first while it is being joined) before
/// the program starts, and the run holds it until the program has ended.
pub(crate) async fn start_short_server(
    profile_dir: Option<&Path>,
) -> Result<(crate::process::ShortRun, Rpc)> {
    let in_use = crate::codex_store::in_use(profile_dir).await;
    let temp = std::env::temp_dir();
    #[allow(unused_mut)]
    let mut cmd = server_command(profile_dir, Some(temp.as_path()), &[], &[], &[])?;
    #[cfg(unix)]
    cmd.process_group(0);
    let rpc::Server { child, rpc, incoming: _ } = rpc::start(cmd, "Codex", false)?;
    let run = crate::process::ShortRun::new(child).holding(in_use);
    if let Err(err) = handshake(&rpc).await {
        rpc.close().await;
        run.end().await;
        return Err(err);
    }
    Ok((run, rpc))
}

/// The command [`start_server`] starts.
fn server_command(
    profile_dir: Option<&Path>,
    cwd: Option<&Path>,
    before: &[String],
    overrides: &[String],
    secrets: &[(String, String)],
) -> Result<tokio::process::Command> {
    let mut cmd = find_program(&CODEX)?.command();
    #[cfg(unix)]
    cmd.process_group(0);
    // An account that shares its conversations keeps Codex's databases in
    // the shared store too (`codex_store`).
    let shared = crate::codex_store::sqlite_args(profile_dir);
    cmd.args(before).arg("app-server").args(&shared).args(overrides);
    // (After the scrub of the environment, which `command` did.)
    cmd.envs(secrets.iter().map(|(name, value)| (name, value)));
    if let Some(profile) = profile_dir {
        cmd.env(CODEX.profile_env, profile);
    }
    if let Some(cwd) = cwd {
        cmd.current_dir(cwd);
    }
    Ok(cmd)
}

/// The app-server's startup handshake.
async fn handshake(rpc: &Rpc) -> Result<Value> {
    let init = rpc
        .request(
            "initialize",
            json!({
                "clientInfo": { "name": "octet", "title": "Octet", "version": octet_core::VERSION },
                "capabilities": { "experimentalApi": true }
            }),
        )
        .await
        .context("Codex did not complete its startup handshake")?;
    rpc.notify("initialized", Value::Null).await?;
    Ok(init)
}

// ───────────────────────── conversations shared by accounts ─────────────────────────

/// What a kept conversation id starts with when it was made by an account
/// that shares its conversations (`codex_store`): only such an account can
/// see it. An id without it (every id kept before) belongs to the account
/// that made it alone.
pub const SHARED_PREFIX: &str = "shared:";

/// The key the runner keeps the thread's Codex conversation under for
/// every account that shares its conversations (instead of one key per
/// account, `octet_core::model::session_key`). Account ids are letters,
/// digits, `-` and `_`, so it cannot be one of theirs.
pub const SHARED_KEY: &str = "codex:@shared";

/// Where the runner keeps the conversation of a start with this provider,
/// account and account folder: [`SHARED_KEY`] for a Codex account that
/// shares its conversations, else the account's own key.
pub fn session_key(provider: &str, account: Option<&str>, profile_dir: Option<&Path>) -> String {
    if provider == CODEX.id && account.is_some() && crate::codex_store::is_joined(profile_dir) {
        return SHARED_KEY.to_string();
    }
    octet_core::model::session_key(provider, account)
}

/// A conversation kept for a thread, by who can reopen it.
#[derive(Debug, PartialEq, Eq)]
enum Kept {
    /// Made by an account that shares its conversations.
    Shared(String),
    /// Made by the account it is kept for, in its own folder.
    Own(String),
}

impl Kept {
    fn of(kept: &str) -> Self {
        match kept.strip_prefix(SHARED_PREFIX) {
            Some(thread) => Self::Shared(thread.to_string()),
            None => Self::Own(kept.to_string()),
        }
    }
}

/// Said when a conversation of the shared store is not handed to an
/// account that cannot see it.
const NOT_SEEN: &str =
    "it is kept with the conversations your Codex accounts share, which this account does not see";

/// A Codex started with a conversation open in it.
struct Opened {
    server: Server,
    thread_id: String,
    resumed: bool,
    /// What to say in the thread once this start is the one kept.
    notes: Vec<String>,
}

pub(crate) fn thread_settings(config: &SessionConfig) -> Value {
    let (approval, sandbox) = permission_settings(config.permission);
    let sandbox = if config.read_only { "read-only" } else { sandbox };
    let mut settings = json!({
        "cwd": config.cwd,
        "model": config.target.model,
        "approvalPolicy": approval,
        "sandbox": sandbox,
    });
    if let Some(text) = config.instructions.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        settings["developerInstructions"] = json!(text);
    }
    if config.target.option_bool("extended_context") {
        settings["config"] = json!({ "model_context_window": 828_000 });
    }
    settings
}

/// Start Codex for a thread and open its conversation: the earlier session
/// when there is one, else a new one.
async fn open(
    config: &SessionConfig,
    before: &[String],
    overrides: &[String],
    secrets: &[(String, String)],
) -> Result<Opened> {
    let (server, init) =
        start_server(config.profile_dir.as_deref(), Some(&config.cwd), before, overrides, secrets).await?;
    if let Err(err) = check_codex_model_version(&config.target.model, &init) {
        let run = crate::process::ShortRun::new(server.child);
        server.rpc.close().await;
        run.end().await;
        return Err(err);
    }
    let settings = thread_settings(config);
    let mut notes = Vec::new();
    let mut resumed = None;
    if let Some(session) = &config.resume {
        let mut params = settings.clone();
        params["threadId"] = json!(session);
        params["excludeTurns"] = json!(true);
        match server.rpc.request("thread/resume", params).await {
            Ok(result) => resumed = Some(result),
            Err(err) => {
                notes.push(format!("Could not reopen the earlier Codex session ({err}); starting a new one."))
            }
        }
    }
    let did_resume = resumed.is_some();
    let started = match resumed {
        Some(result) => result,
        None => {
            server.rpc.request("thread/start", settings).await.context("Codex could not start a session")?
        }
    };
    let Some(thread_id) = started["thread"]["id"].as_str().map(str::to_string) else {
        bail!("Codex did not return a session id");
    };
    Ok(Opened { server, thread_id, resumed: did_resume, notes })
}

// ───────────────────────── the backend ─────────────────────────

pub struct CodexBackend {
    child: Child,
    job: Option<crate::process::ChildJob>,
    rpc: Rpc,
    thread_id: String,
    config: SessionConfig,
    shared: Arc<Mutex<Shared>>,
    out: OutTx,
    took_instructions: bool,
}

#[derive(Default)]
struct Shared {
    turn_id: Option<String>,
    /// Approval prompts waiting for an answer: our id → the JSON-RPC id to reply to.
    approvals: HashMap<String, Value>,
    /// Those of them that are questions about a tool of one of the user's
    /// own tool servers, which are answered in another form.
    tool_questions: std::collections::HashSet<String>,
    error_reported: bool,
    usage: Usage,
    /// Whether this Codex process resumed an existing session via `thread/resume`.
    resumed: bool,
    /// Whether `prev_total_*` has been initialized from the first token update.
    baseline_set: bool,
    /// Cumulative totals already accounted for in earlier turns (or before resume).
    prev_total_input: u64,
    prev_total_output: u64,
    /// Latest thread-cumulative totals reported by `thread/tokenUsage/updated`.
    total_input: u64,
    total_output: u64,
    /// What each pending file change touches, to describe its approval prompt.
    file_changes: HashMap<String, String>,
    /// Codex's own questions with choices (`item/tool/requestUserInput`)
    /// waiting for the person: our id → how to answer them.
    questions: HashMap<String, Asked>,
}

/// One `item/tool/requestUserInput` waiting for the person.
struct Asked {
    /// The JSON-RPC id to reply to.
    rpc_id: Value,
    /// Each question's id as shown, and Codex's own id for it (which the
    /// answer is keyed by).
    native: Vec<(String, String)>,
}

/// What the thread says when Codex asks for a secret through a question.
const SECRET_NOT_ASKED: &str = "Codex asked for a secret in a question. Octet does not show such questions, \
                                because the answer would be kept in the thread, so Codex was told you gave no answer.";

/// Codex's own questions (`item/tool/requestUserInput`, `params.questions`)
/// as the contract's, mapped as T3 Code maps them
/// (`CodexAdapterV2.ts` `buildUserInputRequestArtifacts`, 5390-5407): the
/// question's own id (`question-N` when it has none), its header, its text
/// ("Choose an answer." when it has none), and each option's label
/// (`Option N` when it has none) and description. Codex never offers
/// several choices; typing is allowed when it says `isOther`, and always
/// when there are no options. Also: each question's id as shown with
/// Codex's own id for it.
fn user_input_questions(asked: &[Value]) -> (Vec<Question>, Vec<(String, String)>) {
    let text =
        |value: &Value| value.as_str().map(str::trim).filter(|text| !text.is_empty()).map(str::to_string);
    let mut questions = Vec::new();
    let mut native = Vec::new();
    for (index, question) in asked.iter().enumerate() {
        let own = question["id"].as_str().unwrap_or_default().to_string();
        let id = text(&question["id"]).unwrap_or_else(|| format!("question-{}", index + 1));
        let options: Vec<QuestionOption> = question["options"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .enumerate()
            .map(|(at, option)| QuestionOption {
                label: text(&option["label"]).unwrap_or_else(|| format!("Option {}", at + 1)),
                description: text(&option["description"]),
                preview: None,
            })
            .collect();
        questions.push(Question {
            id: id.clone(),
            header: text(&question["header"]).unwrap_or_default(),
            question: text(&question["question"]).unwrap_or_else(|| "Choose an answer.".into()),
            other: question["isOther"] == true || options.is_empty(),
            options,
            multiple: false,
        });
        native.push((id, own));
    }
    (questions, native)
}

/// The reply to `item/tool/requestUserInput`, as T3 Code makes it
/// (`toCodexUserInputAnswers` and `answerValueToStrings`,
/// `CodexAdapterV2.ts` 793-821): `{ answers: { <Codex's id>: { answers:
/// [...] } } }`, where a question's answer is what was typed when
/// something was (T3 Code's typed answer takes the place of a choice),
/// else the chosen label. Closed without an answer: no answers at all (T3
/// Code never closes a live Codex question; this is its reply with none).
fn user_input_answer(native: &[(String, String)], answers: &[QuestionAnswer], dismissed: bool) -> Value {
    let mut keyed = serde_json::Map::new();
    if !dismissed {
        for (id, own) in native {
            let Some(answer) = answers.iter().find(|answer| &answer.id == id) else { continue };
            let text = answer.text.trim();
            let values: Vec<String> =
                if text.is_empty() { answer.labels.clone() } else { vec![text.to_string()] };
            keyed.insert(own.clone(), json!({ "answers": values }));
        }
    }
    json!({ "answers": keyed })
}

pub fn permission_settings(mode: PermissionMode) -> (&'static str, &'static str) {
    match mode {
        PermissionMode::Ask => ("untrusted", "workspace-write"),
        PermissionMode::AcceptEdits => ("on-request", "workspace-write"),
        PermissionMode::Plan => ("on-request", "read-only"),
        PermissionMode::FullAuto => ("never", "workspace-write"),
    }
}

impl CodexBackend {
    pub async fn spawn(mut config: SessionConfig, out: OutTx) -> Result<Self> {
        // Not while the account's conversations are being moved into the
        // shared store (that takes a moment).
        crate::codex_store::wait_while_joining(config.profile_dir.as_deref(), Duration::from_secs(30)).await;
        let joined = crate::codex_store::is_joined(config.profile_dir.as_deref());
        // An id is only handed to an account that can see its conversation.
        config.resume = match config.resume.take().map(|id| Kept::of(&id)) {
            Some(Kept::Shared(_)) if !joined => {
                let _ = out.send(BackendOut::NewConversation);
                let text =
                    format!("Could not reopen the earlier Codex session ({NOT_SEEN}); starting a new one.");
                let _ = out.send(BackendOut::Event(EventKind::Info { text }));
                None
            }
            Some(Kept::Shared(thread) | Kept::Own(thread)) => Some(thread),
            None => None,
        };
        let (handed, left_out) = crate::mcp::hand_over_with_gateway(
            &config.mcp_servers,
            config.mcp_launcher.as_ref(),
            config.mcp_tool_gateway,
            &crate::mcp::from_env,
        );
        for text in left_out {
            let _ = out.send(BackendOut::Event(EventKind::Info { text }));
        }
        let (mut overrides, secrets) = server_overrides(&handed);
        if config.target.option_bool("extended_context") {
            overrides.push("-c".into());
            overrides.push("model_context_window=828000".into());
        }
        // Octet's own come last, so nothing can change them.
        overrides.extend(config.tools.as_ref().map(tool_overrides).unwrap_or_default());
        // Only while the guard is on, as for Claude Code; the hook looks
        // the switch up itself on every command.
        let before = match config.guard.as_ref().filter(|guard| crate::Guard::on(Some(guard))) {
            Some(guard) => guard_override(guard).unwrap_or_else(|| {
                let _ = out.send(BackendOut::Event(EventKind::Info { text: GUARD_NOT_GIVEN.into() }));
                Vec::new()
            }),
            None => Vec::new(),
        };
        // A Codex that does not take the guard's setting (another form of
        // `hooks`, a config error, an early exit) is started once more
        // without it: the guard must never keep Codex from working. Not
        // when the program itself is missing or too old for the chosen model.
        let opened = match open(&config, &before, &overrides, &secrets).await {
            Err(err)
                if !before.is_empty()
                    && !err.to_string().starts_with("Update Codex to ")
                    && find_program(&CODEX).is_ok() =>
            {
                let opened = open(&config, &[], &overrides, &secrets).await?;
                let _ = out.send(BackendOut::Event(EventKind::Info { text: GUARD_NOT_GIVEN.into() }));
                opened
            }
            opened => opened?,
        };
        let Opened { server: Server { child, rpc, mut incoming }, thread_id, resumed, notes } = opened;
        let job = crate::process::ChildJob::assign(&child);
        for text in notes {
            let _ = out.send(BackendOut::Event(EventKind::Info { text }));
        }
        // Kept marked as one of the shared store when it is there.
        let kept = if joined { format!("{SHARED_PREFIX}{thread_id}") } else { thread_id.clone() };
        let _ = out.send(BackendOut::Event(EventKind::BackendSession {
            provider: "codex".into(),
            session_id: kept,
        }));

        let shared = Arc::new(Mutex::new(Shared { resumed, ..Default::default() }));
        let (task_shared, task_rpc, task_out) = (shared.clone(), rpc.clone(), out.clone());
        tokio::spawn(async move {
            while let Some(message) = incoming.recv().await {
                match message {
                    Incoming::Notification { method, params } => {
                        for kind in translate_notification(&method, &params, &task_shared) {
                            if task_out.send(BackendOut::Event(kind)).is_err() {
                                return;
                            }
                        }
                    }
                    Incoming::Request { id, method, params } => {
                        match translate_request(&id, &method, &params, &task_shared) {
                            ServerRequest::Ask(kind) => {
                                let _ = task_out.send(BackendOut::Event(kind));
                            }
                            ServerRequest::Reply(result) => {
                                let _ = task_rpc.respond(&id, result).await;
                            }
                            ServerRequest::Told { reply, said } => {
                                let _ = task_rpc.respond(&id, reply).await;
                                let _ = task_out.send(BackendOut::Event(said));
                            }
                            ServerRequest::Unsupported => {
                                let _ = task_rpc.respond_error(&id, "not supported by Octet").await;
                            }
                        }
                    }
                    // Every Codex request is waited for where it is made.
                    Incoming::Response { .. } => {}
                    Incoming::Closed { stderr } => {
                        let turn_open = task_shared.lock().unwrap().turn_id.is_some();
                        let error = turn_open.then(|| {
                            if stderr.is_empty() {
                                "Codex stopped unexpectedly".to_string()
                            } else {
                                format!("Codex stopped: {stderr}")
                            }
                        });
                        let _ = task_out.send(BackendOut::Exited { error });
                        return;
                    }
                }
            }
        });

        // Show the account's usage straight away, without waiting for a turn.
        let (limits_rpc, limits_out) = (rpc.clone(), out.clone());
        tokio::spawn(async move {
            if let Ok(result) = limits_rpc.request("account/rateLimits/read", Value::Null).await {
                if let Some(kind) = rate_limit_event(&result["rateLimits"]) {
                    let _ = limits_out.send(BackendOut::Event(kind));
                }
            }
        });

        let took_instructions = config.instructions.as_deref().is_some_and(|t| !t.trim().is_empty());
        Ok(Self { child, job, rpc, thread_id, config, shared, out, took_instructions })
    }

    /// What a turn is given: the text (with the list of attached files),
    /// then each attached picture as a `localImage`, which Codex reads from
    /// disk itself. A picture that cannot be read is said so and left out.
    fn input(&self, text: &str, attachments: &[Attachment]) -> Value {
        let mut items = vec![
            json!({ "type": "text", "text": crate::with_attached(text, attachments), "text_elements": [] }),
        ];
        for attachment in attachments.iter().filter(|attachment| attachment.is_image()) {
            match crate::picture_problem_on_disk(attachment) {
                None => items.push(json!({ "type": "localImage", "path": attachment.path })),
                Some(why) => {
                    let _ = self.out.send(BackendOut::Event(crate::picture_left_out(attachment, &why)));
                }
            }
        }
        Value::Array(items)
    }
}

/// Service tier to send on `turn/start`: `ultrafast` takes precedence over `fast` (`priority`).
fn service_tier(target: &octet_core::model::Target) -> Option<&'static str> {
    if target.option_bool("ultrafast") {
        Some("ultrafast")
    } else if target.option_bool("fast") {
        Some("priority")
    } else {
        None
    }
}

#[async_trait]
impl Backend for CodexBackend {
    fn takes_instructions(&self) -> bool {
        self.took_instructions
    }

    async fn send(&mut self, text: &str, attachments: &[Attachment]) -> Result<()> {
        self.shared.lock().unwrap().error_reported = false;
        let mut params = json!({
            "threadId": self.thread_id,
            "input": self.input(text, attachments),
            "model": self.config.target.model,
        });
        if let Some(effort) = &self.config.target.effort {
            params["effort"] = json!(effort);
        }
        if let Some(tier) = service_tier(&self.config.target) {
            params["serviceTier"] = json!(tier);
        }
        let result = self.rpc.request("turn/start", params).await?;
        if let Some(turn) = result["turn"]["id"].as_str() {
            let mut shared = self.shared.lock().unwrap();
            // The turn may already have finished by the time the answer arrives.
            if result["turn"]["status"] == "inProgress" || shared.turn_id.is_none() {
                shared.turn_id = Some(turn.to_string());
            }
        }
        Ok(())
    }

    async fn steer(&mut self, text: &str, attachments: &[Attachment]) -> Result<SteerOutcome> {
        let Some(turn) = self.shared.lock().unwrap().turn_id.clone() else {
            return Ok(SteerOutcome::Unsupported);
        };
        let params = json!({
            "threadId": self.thread_id,
            "expectedTurnId": turn,
            "input": self.input(text, attachments),
        });
        match self.rpc.request("turn/steer", params).await {
            Ok(_) => Ok(SteerOutcome::Injected),
            Err(_) => Ok(SteerOutcome::Unsupported),
        }
    }

    async fn compact(&mut self) -> Result<CompactOutcome> {
        self.shared.lock().unwrap().error_reported = false;
        match self.rpc.request("thread/compact/start", json!({ "threadId": self.thread_id })).await {
            Ok(_) => Ok(CompactOutcome::Started),
            Err(err) => {
                // An older Codex or a stand-in that does not know
                // `thread/compact/start` falls back to Octet's own summary.
                let lower = err.to_string().to_ascii_lowercase();
                if lower.contains("method not found")
                    || lower.contains("unknown method")
                    || lower.contains("unsupported")
                    || lower.contains("not implemented")
                {
                    Ok(CompactOutcome::Unsupported)
                } else {
                    Err(err)
                }
            }
        }
    }

    async fn interrupt(&mut self) -> Result<()> {
        let Some(turn) = self.shared.lock().unwrap().turn_id.clone() else { return Ok(()) };
        self.rpc.request("turn/interrupt", json!({ "threadId": self.thread_id, "turnId": turn })).await?;
        Ok(())
    }

    async fn approve(&mut self, approval_id: &str, decision: ApprovalDecision) -> Result<()> {
        let (rpc_id, tool_question) = {
            let mut shared = self.shared.lock().unwrap();
            let rpc_id = shared
                .approvals
                .remove(approval_id)
                .ok_or_else(|| anyhow!("that request is no longer waiting"))?;
            (rpc_id, shared.tool_questions.remove(approval_id))
        };
        if tool_question {
            // A question about a tool of the user's own tool server is
            // answered the way such a server's questions are.
            let action = if decision == ApprovalDecision::Deny { "decline" } else { "accept" };
            return self.rpc.respond(&rpc_id, json!({ "action": action, "content": {} })).await;
        }
        let decision = match decision {
            ApprovalDecision::Allow => "accept",
            ApprovalDecision::AllowSession => "acceptForSession",
            ApprovalDecision::Deny => "decline",
        };
        self.rpc.respond(&rpc_id, json!({ "decision": decision })).await
    }

    async fn answer(&mut self, question_id: &str, answers: &[QuestionAnswer], dismissed: bool) -> Result<()> {
        let asked = self
            .shared
            .lock()
            .unwrap()
            .questions
            .remove(question_id)
            .ok_or_else(|| anyhow!("that question is no longer waiting"))?;
        self.rpc.respond(&asked.rpc_id, user_input_answer(&asked.native, answers, dismissed)).await
    }

    /// T3 Code sends Codex nothing for a question open at a stop (its
    /// waiting reply is never given; the turn is interrupted with
    /// `turn/interrupt`). The same here: only forgotten.
    fn question_cancelled(&mut self, question_id: &str) {
        self.shared.lock().unwrap().questions.remove(question_id);
    }

    async fn shutdown(&mut self) {
        let pid = self.child.id();
        self.rpc.close().await;
        if tokio::time::timeout(crate::process::end_grace(), self.child.wait()).await.is_err() {
            crate::process::kill_tree(pid, &mut self.child).await;
        }
        drop(self.job.take());
    }

    async fn force_kill(&mut self) {
        let pid = self.child.id();
        self.rpc.close().await;
        crate::process::kill_tree(pid, &mut self.child).await;
        drop(self.job.take());
    }
}

enum ServerRequest {
    /// The person is asked (an approval, or a question with choices).
    Ask(EventKind),
    /// Answered at once, without asking.
    Reply(Value),
    /// Answered at once, and the thread says why.
    Told {
        reply: Value,
        said: EventKind,
    },
    Unsupported,
}

fn translate_request(id: &Value, method: &str, params: &Value, shared: &Mutex<Shared>) -> ServerRequest {
    let approval_id = format!("codex-{id}").replace('"', "");
    match method {
        "item/commandExecution/requestApproval" => {
            shared.lock().unwrap().approvals.insert(approval_id.clone(), id.clone());
            let command = params["command"].as_str().unwrap_or("a command").to_string();
            ServerRequest::Ask(EventKind::ApprovalRequest {
                id: approval_id,
                tool: "shell".into(),
                summary: command,
                detail: json!({ "command": params["command"], "cwd": params["cwd"], "reason": params["reason"] }),
            })
        }
        "item/fileChange/requestApproval" => {
            let mut shared = shared.lock().unwrap();
            shared.approvals.insert(approval_id.clone(), id.clone());
            let files = params["itemId"].as_str().and_then(|item| shared.file_changes.get(item).cloned());
            let summary = files
                .or_else(|| params["reason"].as_str().map(str::to_string))
                .unwrap_or_else(|| "change files".to_string());
            ServerRequest::Ask(EventKind::ApprovalRequest {
                id: approval_id,
                tool: "edit".into(),
                summary,
                detail: json!({ "reason": params["reason"] }),
            })
        }
        // Extra permissions beyond the sandbox are not granted from here yet.
        "item/permissions/requestApproval" => {
            ServerRequest::Reply(json!({ "permissions": {}, "scope": "turn" }))
        }
        // Codex asks before using a tool of Octet's own server. Those need
        // no extra yes: loading a skill only reads text, a sub-agent asks
        // for its own permissions, and the browser tools ask through Octet
        // (by what the thread allows). This goes by the server, so it holds
        // for every tool of Octet's.
        "mcpServer/elicitation/request" if params["serverName"] == TOOL_SERVER => {
            ServerRequest::Reply(json!({ "action": "accept", "content": {} }))
        }
        // The same question about a tool of one of the user's own tool
        // servers is the user's to answer.
        "mcpServer/elicitation/request" => {
            let server = params["serverName"].as_str().unwrap_or("a tool server").to_string();
            let mut shared = shared.lock().unwrap();
            shared.approvals.insert(approval_id.clone(), id.clone());
            shared.tool_questions.insert(approval_id.clone());
            let summary = params["message"]
                .as_str()
                .filter(|message| !message.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("Use a tool of the tool server {server}"));
            ServerRequest::Ask(EventKind::ApprovalRequest {
                id: approval_id,
                tool: server,
                summary,
                detail: json!({ "message": params["message"] }),
            })
        }
        // Codex's own questions with choices (in T3 Code's evidence asked
        // in its plan mode only). One that asks for a secret is not shown:
        // its answer would be kept in the thread.
        "item/tool/requestUserInput" => {
            let asked = params["questions"].as_array().map(Vec::as_slice).unwrap_or_default();
            if asked.iter().any(|question| question["isSecret"] == true) {
                return ServerRequest::Told {
                    reply: user_input_answer(&[], &[], true),
                    said: EventKind::Info { text: SECRET_NOT_ASKED.into() },
                };
            }
            if asked.is_empty() {
                return ServerRequest::Reply(user_input_answer(&[], &[], true));
            }
            let (questions, native) = user_input_questions(asked);
            shared
                .lock()
                .unwrap()
                .questions
                .insert(approval_id.clone(), Asked { rpc_id: id.clone(), native });
            ServerRequest::Ask(EventKind::QuestionRequest { id: approval_id, questions })
        }
        _ => ServerRequest::Unsupported,
    }
}

fn translate_notification(method: &str, params: &Value, shared: &Mutex<Shared>) -> Vec<EventKind> {
    let mut events = Vec::new();
    match method {
        "turn/started" => {
            if let Some(turn) = params["turn"]["id"].as_str() {
                shared.lock().unwrap().turn_id = Some(turn.to_string());
            }
        }
        "item/agentMessage/delta" => {
            if let Some(text) = params["delta"].as_str().filter(|t| !t.is_empty()) {
                events.push(EventKind::AssistantDelta { text: text.into() });
            }
        }
        "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
            if let Some(text) = params["delta"].as_str().filter(|t| !t.is_empty()) {
                events.push(EventKind::ReasoningDelta { text: text.into() });
            }
        }
        "item/started" => {
            let item = &params["item"];
            let id = item["id"].as_str().unwrap_or_default().to_string();
            match item["type"].as_str() {
                Some("commandExecution") => events.push(EventKind::ToolCall {
                    id,
                    name: "shell".into(),
                    input: json!({ "command": item["command"], "cwd": item["cwd"] }),
                }),
                Some("fileChange") => {
                    let paths = item["changes"]
                        .as_array()
                        .map(|changes| {
                            changes.iter().filter_map(|c| c["path"].as_str()).collect::<Vec<_>>().join(", ")
                        })
                        .unwrap_or_default();
                    shared.lock().unwrap().file_changes.insert(id.clone(), paths.clone());
                    events.push(EventKind::ToolCall {
                        id,
                        name: "edit".into(),
                        input: json!({ "path": paths, "changes": item["changes"] }),
                    });
                }
                Some("mcpToolCall") => events.push(EventKind::ToolCall {
                    id,
                    name: format!(
                        "{}.{}",
                        item["server"].as_str().unwrap_or("mcp"),
                        item["tool"].as_str().unwrap_or("tool")
                    ),
                    input: item["arguments"].clone(),
                }),
                Some("webSearch") => events.push(EventKind::ToolCall {
                    id,
                    name: "web_search".into(),
                    input: json!({ "query": item["query"] }),
                }),
                _ => {}
            }
        }
        "item/completed" => {
            let item = &params["item"];
            let id = item["id"].as_str().unwrap_or_default().to_string();
            match item["type"].as_str() {
                Some("agentMessage") => {
                    if let Some(text) = item["text"].as_str().filter(|t| !t.trim().is_empty()) {
                        events.push(EventKind::AssistantMessage { text: text.into() });
                    }
                }
                Some("reasoning") => {
                    let text = item["summary"]
                        .as_array()
                        .map(|parts| parts.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"))
                        .unwrap_or_default();
                    if !text.trim().is_empty() {
                        events.push(EventKind::Reasoning { text });
                    }
                }
                Some("commandExecution") => {
                    let status = item["status"].as_str().unwrap_or_default();
                    let failed = status == "failed"
                        || status == "declined"
                        || item["exitCode"].as_i64().map(|code| code != 0).unwrap_or(false);
                    let mut output = item["aggregatedOutput"].as_str().unwrap_or_default().to_string();
                    if status == "declined" && output.is_empty() {
                        output = "declined".into();
                    }
                    events.push(EventKind::ToolResult { id, output, is_error: failed });
                }
                Some("fileChange") => {
                    shared.lock().unwrap().file_changes.remove(&id);
                    let status = item["status"].as_str().unwrap_or("completed");
                    events.push(EventKind::ToolResult {
                        id,
                        output: status.to_string(),
                        is_error: status != "completed",
                    });
                }
                Some("mcpToolCall") => {
                    let failed = item["status"] == "failed";
                    let body = if failed { &item["error"] } else { &item["result"] };
                    let output = match body {
                        Value::Null => String::new(),
                        Value::String(text) => text.clone(),
                        other => other.to_string(),
                    };
                    events.push(EventKind::ToolResult { id, output, is_error: failed });
                }
                Some("webSearch") => {
                    events.push(EventKind::ToolResult { id, output: String::new(), is_error: false })
                }
                Some("contextCompaction") => {
                    events.push(EventKind::Compacted { summary: String::new() });
                    events.push(EventKind::Info {
                        text: "The conversation was compacted to free up memory.".into(),
                    });
                }
                _ => {}
            }
        }
        "thread/tokenUsage/updated" => {
            let usage = &params["tokenUsage"];
            let total_in = usage["total"]["inputTokens"].as_u64().unwrap_or(0);
            let total_out = usage["total"]["outputTokens"].as_u64().unwrap_or(0);
            let last_in = usage["last"]["inputTokens"].as_u64().unwrap_or(0);
            let last_out = usage["last"]["outputTokens"].as_u64().unwrap_or(0);
            let mut shared = shared.lock().unwrap();
            if !shared.baseline_set {
                if shared.resumed && shared.turn_id.is_none() {
                    shared.prev_total_input = total_in;
                    shared.prev_total_output = total_out;
                } else if shared.resumed && shared.turn_id.is_some() {
                    shared.prev_total_input = total_in.saturating_sub(last_in);
                    shared.prev_total_output = total_out.saturating_sub(last_out);
                } else {
                    shared.prev_total_input = 0;
                    shared.prev_total_output = 0;
                }
                shared.baseline_set = true;
            }
            shared.total_input = total_in;
            shared.total_output = total_out;
            shared.usage.context_used = usage["last"]["totalTokens"].as_u64();
            shared.usage.context_window =
                usage["modelContextWindow"].as_u64().or_else(|| usage["model_context_window"].as_u64());
        }
        // Codex 0.177+ informational notifications: nothing to show.
        "item/reasoning/summaryPartAdded" | "thread/readState/changed" => {}
        "account/rateLimits/updated" => events.extend(rate_limit_event(&params["rateLimits"])),
        "error" => {
            if !params["willRetry"].as_bool().unwrap_or(false) {
                let mut shared = shared.lock().unwrap();
                if !shared.error_reported {
                    shared.error_reported = true;
                    events.push(error_event(&params["error"]));
                }
            }
        }
        "turn/completed" => {
            let turn = &params["turn"];
            let mut shared = shared.lock().unwrap();
            shared.turn_id = None;
            shared.approvals.clear();
            let stop = match turn["status"].as_str() {
                Some("interrupted") => StopReason::Interrupted,
                Some("failed") => StopReason::Failed,
                _ => StopReason::Completed,
            };
            if stop == StopReason::Failed && !shared.error_reported {
                events.push(error_event(&turn["error"]));
            }
            shared.error_reported = false;
            let mut turn_usage = shared.usage.clone();
            turn_usage.input_tokens = shared.total_input.saturating_sub(shared.prev_total_input);
            turn_usage.output_tokens = shared.total_output.saturating_sub(shared.prev_total_output);
            shared.prev_total_input = shared.total_input;
            shared.prev_total_output = shared.total_output;
            shared.usage.input_tokens = turn_usage.input_tokens;
            shared.usage.output_tokens = turn_usage.output_tokens;
            events.push(EventKind::TurnCompleted { stop, usage: Some(turn_usage) });
        }
        _ => {}
    }
    events
}

fn error_event(error: &Value) -> EventKind {
    let info = &error["codexErrorInfo"];
    let code = info
        .as_str()
        .map(str::to_string)
        .or_else(|| info.as_object().and_then(|map| map.keys().next().cloned()));
    let text = error["message"].as_str().unwrap_or("Codex reported an error").to_string();
    let (kind, lasting) = match code.as_deref() {
        Some("usageLimitExceeded") => (ErrorKind::Limit, false),
        // A session's budget does not pass with time.
        Some("sessionBudgetExceeded") => (ErrorKind::Limit, true),
        Some("unauthorized") => (ErrorKind::Auth, false),
        // A short-term throttle and a busy service: not the account's limit.
        Some("serverOverloaded" | "rateLimitExceeded") => (ErrorKind::Overloaded, false),
        Some(
            "httpConnectionFailed"
            | "responseStreamConnectionFailed"
            | "responseStreamDisconnected"
            | "responseTooManyFailedAttempts",
        ) => (ErrorKind::Offline, false),
        _ => {
            let lower = text.to_ascii_lowercase();
            let http_429 = info
                .as_object()
                .and_then(|map| map.values().next())
                .and_then(|v| v["httpStatusCode"].as_u64())
                == Some(429);
            if http_429
                || lower.contains("429")
                || lower.contains("too many requests")
                || lower.contains("rate limit")
            {
                (ErrorKind::Overloaded, false)
            } else {
                (ErrorKind::Backend, false)
            }
        }
    };
    let message = match kind {
        ErrorKind::Auth => {
            format!(
                "This Codex account is not signed in ({text}). Sign in again in Settings → Accounts, or in a \
                 terminal with `octet account add codex`."
            )
        }
        _ => text,
    };
    EventKind::Error { message, kind, lasting }
}

fn rate_limit_event(limits: &Value) -> Option<EventKind> {
    let window = |value: &Value| -> Option<RateWindow> {
        if !value.is_object() {
            return None;
        }
        let name = match value["windowDurationMins"].as_i64() {
            Some(300) => "5 hour".to_string(),
            Some(10080) => "weekly".to_string(),
            Some(mins) if mins % 1440 == 0 => format!("{} day", mins / 1440),
            Some(mins) if mins % 60 == 0 => format!("{} hour", mins / 60),
            Some(mins) => format!("{mins} min"),
            None => "usage".to_string(),
        };
        Some(RateWindow {
            name,
            used_percent: value["usedPercent"].as_f64(),
            resets_at: value["resetsAt"].as_i64().and_then(|secs| DateTime::<Utc>::from_timestamp(secs, 0)),
        })
    };
    let windows: Vec<RateWindow> =
        [&limits["primary"], &limits["secondary"]].into_iter().filter_map(window).collect();
    if windows.is_empty() {
        return None;
    }
    let limited = !limits["rateLimitReachedType"].is_null()
        || windows.iter().any(|w| w.used_percent.map(|p| p >= 100.0).unwrap_or(false));
    Some(EventKind::RateLimit { windows, limited })
}

fn looks_signed_out_error(err: &anyhow::Error) -> bool {
    let lower = format!("{err:#}").to_ascii_lowercase();
    [
        "unauthorized",
        "unauthenticated",
        "not authenticated",
        "authentication required",
        "not signed in",
        "not logged in",
        "login required",
        "sign in",
        "401",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// The limits of the account in `profile_dir`, from a Codex started for
/// nothing else, as the identity's and the model list's starts are (same
/// program, arguments and environment, the account's own folder; the
/// account held in use first): `account/rateLimits/read`, read as during a
/// thread ([`rate_limit_event`]). No conversation is opened. `None` when it
/// could not be started, refused or had nothing to show; `SignedOut` when
/// Codex reports the account is not authenticated. Its input is closed and
/// the program is ended gently on every path, and when the caller gives up
/// waiting.
pub(crate) async fn limits_now(profile_dir: Option<&Path>) -> Option<crate::usage_check::Reading> {
    let (run, rpc) = start_short_server(profile_dir).await.ok()?;
    let limits = match rpc.request("account/rateLimits/read", Value::Null).await {
        Ok(result) => rate_limit_event(&result["rateLimits"]).and_then(|event| match event {
            EventKind::RateLimit { windows, limited } => {
                Some(crate::usage_check::Reading::RateLimit { windows, limited })
            }
            _ => None,
        }),
        Err(err) if looks_signed_out_error(&err) => Some(crate::usage_check::Reading::SignedOut),
        Err(_) => None,
    };
    rpc.close().await;
    run.end().await;
    limits
}

/// Who is signed in to this profile, if anyone (e.g. `name@example.com (plus)`).
pub async fn signed_in_identity(profile_dir: Option<&Path>) -> Result<Option<String>> {
    let (run, rpc) = start_short_server(profile_dir).await?;
    let result = rpc.request("account/read", json!({})).await;
    rpc.close().await;
    run.end().await;
    let account = &result?["account"];
    Ok(match account["type"].as_str() {
        Some("chatgpt") => {
            let email = account["email"].as_str().unwrap_or("ChatGPT account");
            Some(match account["planType"].as_str() {
                Some(plan) => format!("{email} ({plan})"),
                None => email.to_string(),
            })
        }
        Some("apiKey") => Some("API key".to_string()),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guards_hook_is_trusted_by_the_hash_codex_works_out() {
        // Worked out apart from this code (Python: json.dumps with sorted
        // keys, no spaces, sha256) for the identity Codex 0.169.0 hashes.
        #[cfg(not(windows))]
        {
            assert_eq!(
                hook_trust_hash("'/opt/octet/octet' __guard codex '/home/leo/.octet/guard-off'"),
                "sha256:f95d23fe41539a102f7029f93f4c1b78a7439de6e7ff554ba4ab6d7f8296fe8d"
            );
            assert_eq!(
                hook_trust_hash(
                    r#""C:\Program Files\Octet\octet.exe" __guard codex "C:\Users\Léo\.octet\guard-off""#
                ),
                "sha256:0350bc70f5c158f8db47d5d00bd027d6564069d37450b7679ecf204a89d44e59"
            );
        }
        // And the same through serde_json's own sorting, as Codex does it.
        let command = "/a b/octet __guard codex /c";
        let mut identity = json!({
            "matcher": "Bash", "event_name": "pre_tool_use",
            "hooks": [{ "type": "command", "timeout": GUARD_TIMEOUT, "command": command, "async": false }],
        });
        identity.sort_all_objects();
        use sha2::Digest;
        let hash = sha2::Sha256::digest(serde_json::to_vec(&identity).unwrap());
        let hex: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(hook_trust_hash(command), format!("sha256:{hex}"));
    }

    #[test]
    fn the_guard_is_one_setting_before_app_server_with_its_trust_entry() {
        let guard =
            crate::Guard { program: "/opt/octet/octet".into(), switch: "/home/leo/.octet/guard-off".into() };
        let setting = guard_override(&guard).expect("these paths fit the hook's command line");
        assert_eq!(setting.len(), 2);
        assert_eq!(setting[0], "-c");
        let command = guard_command(&guard);
        assert!(command.contains("__guard codex"), "{command}");
        let expected = format!(
            "hooks={{PreToolUse=[{{matcher=\"Bash\",hooks=[{{type=\"command\",command={},timeout={GUARD_TIMEOUT}}}]}}],\
             state={{{}={{enabled=true,trusted_hash={}}}}}}}",
            serde_json::to_string(&command).unwrap(),
            serde_json::to_string(&format!("{}:pre_tool_use:0:0", session_flags_source())).unwrap(),
            serde_json::to_string(&hook_trust_hash(&command)).unwrap(),
        );
        assert_eq!(setting[1], expected);
        assert!(!setting[1].contains("bypass"));
        if cfg!(windows) {
            assert_eq!(command, r#""/opt/octet/octet" __guard codex "/home/leo/.octet/guard-off""#);
        } else {
            assert_eq!(command, "'/opt/octet/octet' __guard codex '/home/leo/.octet/guard-off'");
            let odd = crate::Guard { program: "/it's/octet".into(), switch: "/s".into() };
            assert_eq!(guard_command(&odd), r"'/it'\''s/octet' __guard codex '/s'");
        }
    }

    #[test]
    fn a_path_the_hooks_command_line_cannot_carry_gets_no_hook() {
        // On Windows cmd reads the line: these could make it mean something else.
        for path in [r"C:\100%\octet.exe", r#"C:\a"b\octet.exe"#, r"C:\a^b\octet.exe", r"C:\Hi!\octet.exe"] {
            assert!(!fits_the_hook_line(path, true), "{path}");
            assert!(fits_the_hook_line(path, false), "{path} on unix");
        }
        // A line break ends the line on any computer.
        for path in ["/opt/a\nb/octet", "/opt/a\rb/octet"] {
            assert!(!fits_the_hook_line(path, true) && !fits_the_hook_line(path, false), "{path:?}");
        }
        for path in
            [r"C:\Program Files\Octet\octet.exe", r"C:\Users\Léo (work)\.octet\guard-off", "/it's/octet"]
        {
            assert!(fits_the_hook_line(path, true) && fits_the_hook_line(path, false), "{path}");
        }
        let odd = if cfg!(windows) { r"C:\100%\octet.exe" } else { "/opt/a\nb/octet" };
        let fine = if cfg!(windows) { r"C:\Octet\octet.exe" } else { "/opt/octet/octet" };
        let switch =
            if cfg!(windows) { r"C:\Users\leo\.octet\guard-off" } else { "/home/leo/.octet/guard-off" };
        assert_eq!(guard_override(&crate::Guard { program: odd.into(), switch: switch.into() }), None);
        assert_eq!(guard_override(&crate::Guard { program: fine.into(), switch: odd.into() }), None);
        assert!(guard_override(&crate::Guard { program: fine.into(), switch: switch.into() }).is_some());
    }

    #[test]
    fn the_users_tool_servers_become_overrides_without_a_secret() {
        use crate::mcp::testing::{handed, ENV_SECRET, HEADER_SECRET_VALUE};
        let (overrides, secrets) = server_overrides(&handed());
        assert_eq!(
            overrides,
            [
                "-c",
                r#"mcp_servers.notes.command="/opt/octet/octet""#,
                "-c",
                r#"mcp_servers.notes.args=["__mcp-run","--home","/home/me/.octet","--source","user","notes"]"#,
                "-c",
                r#"mcp_servers.docs.url="https://example.com/mcp""#,
                "-c",
                r#"mcp_servers.docs.env_http_headers={ "Authorization" = "OCTET_MCP_SECRET_TOKEN_0" }"#,
            ]
        );
        // The header's value travels in Codex's environment only; the
        // program's `env` is not handed to Codex at all.
        assert_eq!(secrets, [("OCTET_MCP_SECRET_TOKEN_0".to_string(), HEADER_SECRET_VALUE.to_string())]);
        let line = overrides.join(" ");
        assert!(
            !line.contains(ENV_SECRET) && !line.contains("hdr-s3cret") && !line.contains("TOKEN\""),
            "{line}"
        );
        assert!(!format!("{secrets:?}").contains(ENV_SECRET));
        assert_eq!(server_overrides(&[]), (Vec::new(), Vec::new()));
        // Nothing is said about headers a server does not have, and each
        // header of each server gets a name of its own.
        let web = |name: &str, headers: &[(&str, &str)]| Handed::Web {
            name: name.into(),
            url: "https://example.com".into(),
            headers: headers.iter().map(|(key, value)| (key.to_string(), value.to_string())).collect(),
        };
        let (overrides, secrets) = server_overrides(&[
            web("bare", &[]),
            web("a", &[("K", "one"), ("L", "two")]),
            web("b", &[("K", "three")]),
        ]);
        assert_eq!(
            overrides,
            [
                "-c",
                r#"mcp_servers.bare.url="https://example.com""#,
                "-c",
                r#"mcp_servers.a.url="https://example.com""#,
                "-c",
                r#"mcp_servers.a.env_http_headers={ "K" = "OCTET_MCP_SECRET_TOKEN_0", "L" = "OCTET_MCP_SECRET_TOKEN_1" }"#,
                "-c",
                r#"mcp_servers.b.url="https://example.com""#,
                "-c",
                r#"mcp_servers.b.env_http_headers={ "K" = "OCTET_MCP_SECRET_TOKEN_2" }"#,
            ]
        );
        let values: Vec<&str> = secrets.iter().map(|(_, value)| value.as_str()).collect();
        assert_eq!(values, ["one", "two", "three"]);
    }

    #[test]
    fn gateway_mode_folds_non_eager_stdio_into_octet_mcp_and_keeps_eager_and_http_direct() {
        use crate::mcp::testing::{servers, ENV_SECRET, HEADER_SECRET_VALUE};
        use crate::{McpLauncher, McpServer, McpSource, McpTransport};

        let launcher = McpLauncher {
            command: "/opt/octet/octet".into(),
            home: "/home/me/.octet".into(),
            project_dir: "/work/app".into(),
        };
        let mut list = servers();
        list.push(McpServer {
            name: "live".into(),
            source: McpSource::User,
            transport: McpTransport::Stdio {
                command: "npx".into(),
                args: vec!["-y".into(), "live-server".into()],
                env: [("LIVE_KEY".to_string(), ENV_SECRET.to_string())].into(),
            },
            eager: true,
        });
        let (handed, left_out) = crate::mcp::hand_over_with_gateway(&list, Some(&launcher), true, &|_| None);
        assert!(left_out.is_empty(), "{left_out:?}");

        let (overrides, secrets) = server_overrides(&handed);
        assert_eq!(
            overrides,
            [
                "-c",
                r#"mcp_servers.docs.url="https://example.com/mcp""#,
                "-c",
                r#"mcp_servers.docs.env_http_headers={ "Authorization" = "OCTET_MCP_SECRET_TOKEN_0" }"#,
                "-c",
                r#"mcp_servers.live.command="/opt/octet/octet""#,
                "-c",
                r#"mcp_servers.live.args=["__mcp-run","--home","/home/me/.octet","--source","user","live"]"#,
                "-c",
                r#"mcp_servers.octet-mcp.command="/opt/octet/octet""#,
                "-c",
                r#"mcp_servers.octet-mcp.args=["__mcp-gateway","--home","/home/me/.octet","--server","user:notes"]"#,
            ]
        );
        assert_eq!(secrets, [("OCTET_MCP_SECRET_TOKEN_0".to_string(), HEADER_SECRET_VALUE.to_string())]);
        let joined = overrides.join(" ");
        assert!(!joined.contains(ENV_SECRET) && !joined.contains("LIVE_KEY"), "{joined}");
    }

    #[test]
    fn a_question_about_a_users_tool_is_the_users_to_answer() {
        let shared = Mutex::new(Shared::default());
        let ask = |server: &str| {
            translate_request(
                &json!(5),
                "mcpServer/elicitation/request",
                &json!({ "serverName": server, "message": "Allow notes to run add?" }),
                &shared,
            )
        };
        assert!(matches!(ask("octet"), ServerRequest::Reply(_)), "Octet's own tools need no yes");
        // The browser tools are Octet's own too: they ask through Octet.
        let browser = translate_request(
            &json!(6),
            "mcpServer/elicitation/request",
            &json!({ "serverName": "octet", "message": "Allow octet to run browser_act?" }),
            &shared,
        );
        assert!(matches!(browser, ServerRequest::Reply(reply) if reply["action"] == "accept"));
        match ask("notes") {
            ServerRequest::Ask(EventKind::ApprovalRequest { id, tool, summary, .. }) => {
                assert_eq!((id.as_str(), tool.as_str()), ("codex-5", "notes"));
                assert_eq!(summary, "Allow notes to run add?");
            }
            _ => panic!("expected a question for the user"),
        }
        let shared = shared.lock().unwrap();
        assert!(shared.approvals.contains_key("codex-5") && shared.tool_questions.contains("codex-5"));
    }

    #[test]
    fn translates_a_turn_with_a_command() {
        let shared = Mutex::new(Shared::default());
        let mut events = Vec::new();
        for (method, params) in [
            ("turn/started", json!({"turn":{"id":"t1"}})),
            ("item/agentMessage/delta", json!({"delta":"Hi"})),
            ("item/started", json!({"item":{"type":"commandExecution","id":"c1","command":"ls","cwd":"/x"}})),
            (
                "item/completed",
                json!({"item":{"type":"commandExecution","id":"c1","aggregatedOutput":"a\n","exitCode":0,"status":"completed"}}),
            ),
            ("item/completed", json!({"item":{"type":"agentMessage","id":"m1","text":"Hi there"}})),
            (
                "thread/tokenUsage/updated",
                json!({"tokenUsage":{"total":{"inputTokens":5,"outputTokens":3},"last":{"totalTokens":8},"modelContextWindow":100}}),
            ),
            ("turn/completed", json!({"turn":{"id":"t1","status":"completed"}})),
        ] {
            events.extend(translate_notification(method, &params, &shared));
        }
        assert!(matches!(&events[0], EventKind::AssistantDelta { text } if text == "Hi"));
        assert!(matches!(&events[1], EventKind::ToolCall { name, .. } if name == "shell"));
        assert!(matches!(&events[2], EventKind::ToolResult { is_error: false, .. }));
        assert!(matches!(&events[3], EventKind::AssistantMessage { text } if text == "Hi there"));
        match &events[4] {
            EventKind::TurnCompleted { stop: StopReason::Completed, usage: Some(usage) } => {
                assert_eq!(usage.context_percent(), Some(8));
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(shared.lock().unwrap().turn_id.is_none());
    }

    #[test]
    fn usage_limit_is_a_limit_error() {
        let shared = Mutex::new(Shared::default());
        let events = translate_notification(
            "turn/completed",
            &json!({"turn":{"id":"t","status":"failed","error":{"message":"You've hit your usage limit","codexErrorInfo":"usageLimitExceeded"}}}),
            &shared,
        );
        assert!(matches!(&events[0], EventKind::Error { kind: ErrorKind::Limit, .. }));
        assert!(matches!(&events[1], EventKind::TurnCompleted { stop: StopReason::Failed, .. }));
    }

    #[test]
    fn codex_says_what_really_happened() {
        let kind_of = |info: Value| match error_event(&json!({"message":"it failed","codexErrorInfo":info})) {
            EventKind::Error { kind, lasting, .. } => (kind, lasting),
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(kind_of(json!("usageLimitExceeded")), (ErrorKind::Limit, false));
        assert_eq!(kind_of(json!("sessionBudgetExceeded")), (ErrorKind::Limit, true));
        assert_eq!(kind_of(json!("serverOverloaded")), (ErrorKind::Overloaded, false));
        assert_eq!(kind_of(json!("rateLimitExceeded")), (ErrorKind::Overloaded, false));
        assert_eq!(
            kind_of(json!({"httpConnectionFailed":{"httpStatusCode":null}})),
            (ErrorKind::Offline, false)
        );
        assert_eq!(
            kind_of(json!({"responseStreamConnectionFailed":{"httpStatusCode":null}})),
            (ErrorKind::Offline, false)
        );
        assert_eq!(
            kind_of(json!({"responseStreamDisconnected":{"httpStatusCode":null}})),
            (ErrorKind::Offline, false)
        );
        assert_eq!(
            kind_of(json!({"responseTooManyFailedAttempts":{"httpStatusCode":502}})),
            (ErrorKind::Offline, false)
        );
        assert_eq!(kind_of(json!("unauthorized")), (ErrorKind::Auth, false));
        assert_eq!(kind_of(json!("internalServerError")), (ErrorKind::Backend, false));
    }

    #[test]
    fn approvals_round_trip_ids() {
        let shared = Mutex::new(Shared::default());
        let request = translate_request(
            &json!(7),
            "item/commandExecution/requestApproval",
            &json!({"command":"rm -rf build","cwd":"/x"}),
            &shared,
        );
        match request {
            ServerRequest::Ask(EventKind::ApprovalRequest { id, summary, .. }) => {
                assert_eq!(id, "codex-7");
                assert_eq!(summary, "rm -rf build");
            }
            _ => panic!("expected an approval"),
        }
        assert_eq!(shared.lock().unwrap().approvals.get("codex-7"), Some(&json!(7)));
    }

    #[test]
    fn rate_limits_name_their_windows() {
        let event = rate_limit_event(&json!({
            "primary": {"usedPercent": 42.0, "windowDurationMins": 300, "resetsAt": 1800000000},
            "secondary": {"usedPercent": 100.0, "windowDurationMins": 10080}
        }))
        .unwrap();
        match event {
            EventKind::RateLimit { windows, limited } => {
                assert_eq!(windows[0].name, "5 hour");
                assert_eq!(windows[1].name, "weekly");
                assert!(limited);
            }
            _ => unreachable!(),
        }
    }

    /// Codex's `item/tool/requestUserInput`, as T3 Code's recorded plan-mode
    /// turn has it (`testkit/fixtures/plan_questions/codex_transcript.ndjson`),
    /// with a second question that has no options and a third without its
    /// own id, header or text.
    fn user_input(id: i64) -> (Value, Value) {
        let params = json!({ "threadId": "t", "turnId": "turn-1", "itemId": "call_1", "isBlocking": true,
            "autoResolutionMs": null,
            "questions": [
                { "id": "schema_preference", "header": "Fixture", "question": "Which schema?",
                  "isOther": true, "isSecret": false,
                  "options": [{ "label": "Strict schemas (Recommended)", "description": "Fewer surprises." },
                              { "label": "UI flexibility", "description": "" }] },
                { "id": "name", "header": "Name", "question": "What should it be called?", "options": null },
                { "id": "", "header": " ", "question": "", "isOther": false,
                  "options": [{ "label": "" }, { "label": "Later" }] }
            ] });
        (json!(id), params)
    }

    #[test]
    fn codexs_own_questions_are_mapped_as_t3_code_maps_them() {
        let shared = Mutex::new(Shared::default());
        let (id, params) = user_input(0);
        let ServerRequest::Ask(EventKind::QuestionRequest { id: asked, questions }) =
            translate_request(&id, "item/tool/requestUserInput", &params, &shared)
        else {
            panic!("expected a question for the person")
        };
        assert_eq!(asked, "codex-0");
        assert_eq!(
            serde_json::to_value(&questions).unwrap(),
            json!([
                { "id": "schema_preference", "header": "Fixture", "question": "Which schema?",
                  "options": [{ "label": "Strict schemas (Recommended)", "description": "Fewer surprises." },
                              { "label": "UI flexibility" }],
                  "multiple": false, "other": true },
                { "id": "name", "header": "Name", "question": "What should it be called?", "options": [],
                  "multiple": false, "other": true },
                { "id": "question-3", "header": "", "question": "Choose an answer.",
                  "options": [{ "label": "Option 1" }, { "label": "Later" }],
                  "multiple": false, "other": false }
            ])
        );
        let shared = shared.lock().unwrap();
        let waiting = &shared.questions["codex-0"];
        assert_eq!(waiting.rpc_id, json!(0));
        assert_eq!(waiting.native[2], ("question-3".to_string(), String::new()));
    }

    #[test]
    fn codexs_own_questions_are_answered_as_t3_code_answers_them() {
        let native = vec![
            ("schema_preference".to_string(), "schema_preference".to_string()),
            ("name".to_string(), "name".to_string()),
            ("question-3".to_string(), String::new()),
        ];
        let answer = |id: &str, labels: &[&str], text: &str| QuestionAnswer {
            id: id.into(),
            labels: labels.iter().map(|label| label.to_string()).collect(),
            text: text.into(),
        };
        // A choice is its label; typed text takes a choice's place; keyed by
        // Codex's own id, even an empty one.
        let answers = [
            answer("schema_preference", &["Strict schemas (Recommended)"], ""),
            answer("name", &[], " octet-notes "),
            answer("question-3", &["Later"], ""),
        ];
        assert_eq!(
            user_input_answer(&native, &answers, false),
            json!({ "answers": { "schema_preference": { "answers": ["Strict schemas (Recommended)"] },
                                 "name": { "answers": ["octet-notes"] },
                                 "": { "answers": ["Later"] } } })
        );
        let typed = [answer("schema_preference", &[], "Neither"), answer("name", &[], "x")];
        assert_eq!(
            user_input_answer(&native[..2], &typed, false),
            json!({ "answers": { "schema_preference": { "answers": ["Neither"] }, "name": { "answers": ["x"] } } })
        );
        // Closed: no answers.
        assert_eq!(user_input_answer(&native, &answers, true), json!({ "answers": {} }));
    }

    #[test]
    fn a_codex_question_for_a_secret_is_answered_with_none_and_the_person_told() {
        let shared = Mutex::new(Shared::default());
        let (id, mut params) = user_input(4);
        params["questions"][1]["isSecret"] = json!(true);
        match translate_request(&id, "item/tool/requestUserInput", &params, &shared) {
            ServerRequest::Told { reply, said: EventKind::Info { text } } => {
                assert_eq!(reply, json!({ "answers": {} }));
                assert_eq!(text, SECRET_NOT_ASKED);
            }
            _ => panic!("expected an answer with none and a sentence"),
        }
        assert!(shared.lock().unwrap().questions.is_empty());
        // No questions at all: answered with none straight away.
        let none = translate_request(&id, "item/tool/requestUserInput", &json!({ "questions": [] }), &shared);
        assert!(matches!(none, ServerRequest::Reply(reply) if reply == json!({ "answers": {} })));
    }

    #[test]
    fn thread_settings_sets_developer_instructions_when_present() {
        let mut config = SessionConfig {
            cwd: "/work/project".into(),
            target: octet_core::model::Target::new("codex", "gpt-5"),
            permission: PermissionMode::Ask,
            resume: None,
            profile_dir: None,
            read_only: false,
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
        };
        assert!(thread_settings(&config).get("developerInstructions").is_none());

        config.instructions = Some("   ".into());
        assert!(thread_settings(&config).get("developerInstructions").is_none());

        config.instructions = Some("  Be brief. ".into());
        assert_eq!(thread_settings(&config)["developerInstructions"], json!("Be brief."));
    }

    #[test]
    fn codex_turn_completed_emits_per_turn_token_deltas_across_turns_and_resume() {
        let token_update = |total_in: u64, total_out: u64, last_in: u64, last_out: u64, last_total: u64| {
            json!({
                "tokenUsage": {
                    "total": { "inputTokens": total_in, "outputTokens": total_out },
                    "last": { "inputTokens": last_in, "outputTokens": last_out, "totalTokens": last_total },
                    "modelContextWindow": 200_000
                }
            })
        };
        let finish = |shared: &Mutex<Shared>| -> Usage {
            let events = translate_notification(
                "turn/completed",
                &json!({ "turn": { "status": "completed" } }),
                shared,
            );
            match events.into_iter().next() {
                Some(EventKind::TurnCompleted { usage: Some(u), .. }) => u,
                other => panic!("expected TurnCompleted with usage, got {other:?}"),
            }
        };

        // 1. Fresh session across 3 turns: each TurnCompleted must emit only that turn's delta.
        let shared = Mutex::new(Shared::default());
        translate_notification("turn/started", &json!({ "turn": { "id": "t1" } }), &shared);
        translate_notification(
            "thread/tokenUsage/updated",
            &token_update(1000, 200, 1000, 200, 1200),
            &shared,
        );
        let u1 = finish(&shared);
        assert_eq!((u1.input_tokens, u1.output_tokens, u1.context_used), (1000, 200, Some(1200)));

        translate_notification("turn/started", &json!({ "turn": { "id": "t2" } }), &shared);
        translate_notification(
            "thread/tokenUsage/updated",
            &token_update(1600, 350, 600, 150, 1950),
            &shared,
        );
        let u2 = finish(&shared);
        assert_eq!((u2.input_tokens, u2.output_tokens, u2.context_used), (600, 150, Some(1950)));

        translate_notification("turn/started", &json!({ "turn": { "id": "t3" } }), &shared);
        translate_notification(
            "thread/tokenUsage/updated",
            &token_update(2100, 500, 500, 150, 2600),
            &shared,
        );
        let u3 = finish(&shared);
        assert_eq!((u3.input_tokens, u3.output_tokens, u3.context_used), (500, 150, Some(2600)));

        // 2. Resumed session where pre-turn tokenUsage arrives before turn/started.
        let resumed_pre = Mutex::new(Shared { resumed: true, ..Default::default() });
        translate_notification(
            "thread/tokenUsage/updated",
            &token_update(2100, 500, 500, 150, 2600),
            &resumed_pre,
        );
        translate_notification("turn/started", &json!({ "turn": { "id": "t4" } }), &resumed_pre);
        translate_notification(
            "thread/tokenUsage/updated",
            &token_update(2400, 620, 300, 120, 3020),
            &resumed_pre,
        );
        let u4 = finish(&resumed_pre);
        assert_eq!((u4.input_tokens, u4.output_tokens), (300, 120));

        // 3. Resumed session where first tokenUsage arrives DURING the first resumed turn.
        let resumed_mid = Mutex::new(Shared { resumed: true, ..Default::default() });
        translate_notification("turn/started", &json!({ "turn": { "id": "t4" } }), &resumed_mid);
        translate_notification(
            "thread/tokenUsage/updated",
            &token_update(2400, 620, 300, 120, 3020),
            &resumed_mid,
        );
        let u4b = finish(&resumed_mid);
        assert_eq!((u4b.input_tokens, u4b.output_tokens), (300, 120));

        translate_notification("turn/started", &json!({ "turn": { "id": "t5" } }), &resumed_mid);
        translate_notification(
            "thread/tokenUsage/updated",
            &token_update(2900, 700, 500, 80, 3600),
            &resumed_mid,
        );
        let u5 = finish(&resumed_mid);
        assert_eq!((u5.input_tokens, u5.output_tokens), (500, 80));
    }

    #[test]
    fn codex_model_min_version_and_semver_guard() {
        assert_eq!(codex_model_min_version("gpt-6.3-astra"), Some((0, 177, 3)));
        assert_eq!(codex_model_min_version("GPT-6.3-Mini"), Some((0, 177, 3)));
        assert_eq!(codex_model_min_version("gpt-6.1-sol"), None);

        assert_eq!(parse_semver("0.177.3"), Some((0, 177, 3)));
        assert_eq!(parse_semver("codex-cli/0.177.2 (Windows)"), Some((0, 177, 2)));
        assert_eq!(parse_semver("v1.2.3-rc.1"), Some((1, 2, 3)));
        assert_eq!(parse_semver("no version here"), None);

        // Too old via serverInfo.version or userAgent -> refused with plain-language message.
        let old_info = json!({ "serverInfo": { "version": "0.177.2" } });
        let err = check_codex_model_version("gpt-6.3-astra", &old_info).unwrap_err();
        assert_eq!(
            err.to_string(),
            "Update Codex to 0.177.3 or newer in Settings → Accounts before using gpt-6.3-astra."
        );
        let old_ua = json!({ "userAgent": "codex-cli/0.176.9" });
        assert!(check_codex_model_version("gpt-6.3-astra", &old_ua).is_err());

        // New enough, or no version reported, or non-6.3 model -> allowed.
        assert!(check_codex_model_version(
            "gpt-6.3-astra",
            &json!({ "serverInfo": { "version": "0.177.3" } })
        )
        .is_ok());
        assert!(check_codex_model_version("gpt-6.3-astra", &json!({ "userAgent": "codex/0.178.0" })).is_ok());
        assert!(check_codex_model_version("gpt-6.3-astra", &json!({})).is_ok());
        assert!(check_codex_model_version("gpt-6.1-sol", &old_info).is_ok());
    }

    #[test]
    fn codex_service_tier_extended_context_snake_case_window_and_raw_429() {
        let mut target = octet_core::model::Target::new("codex", "gpt-6.3-astra");
        assert_eq!(service_tier(&target), None);
        target.options.insert("fast".into(), json!(true));
        assert_eq!(service_tier(&target), Some("priority"));
        target.options.insert("ultrafast".into(), json!(true));
        assert_eq!(service_tier(&target), Some("ultrafast"));

        let mut config = SessionConfig {
            cwd: "/work/project".into(),
            target: target.clone(),
            permission: PermissionMode::Ask,
            resume: None,
            profile_dir: None,
            read_only: false,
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
        };
        assert!(thread_settings(&config).get("config").is_none());
        config.target.options.insert("extended_context".into(), json!(true));
        assert_eq!(thread_settings(&config)["config"]["model_context_window"], json!(828_000));

        // Both camelCase and snake_case model_context_window are read.
        let shared = Mutex::new(Shared::default());
        translate_notification(
            "thread/tokenUsage/updated",
            &json!({ "tokenUsage": { "total": { "inputTokens": 10, "outputTokens": 5 }, "last": { "totalTokens": 15 }, "model_context_window": 828_000 } }),
            &shared,
        );
        assert_eq!(shared.lock().unwrap().usage.context_window, Some(828_000));
        translate_notification(
            "thread/tokenUsage/updated",
            &json!({ "tokenUsage": { "total": { "inputTokens": 10, "outputTokens": 5 }, "last": { "totalTokens": 15 }, "modelContextWindow": 200_000 } }),
            &shared,
        );
        assert_eq!(shared.lock().unwrap().usage.context_window, Some(200_000));

        // Informational 0.177+ notifications are silently ignored.
        assert!(translate_notification("item/reasoning/summaryPartAdded", &json!({}), &shared).is_empty());
        assert!(translate_notification("thread/readState/changed", &json!({}), &shared).is_empty());

        // Raw 429 / too many requests / rate limit without usageLimitExceeded stays transient Overloaded.
        for payload in [
            json!({ "message": "HTTP 429 Too Many Requests", "codexErrorInfo": null }),
            json!({ "message": "rate limit hit, retry shortly", "codexErrorInfo": "other" }),
            json!({ "message": "upstream throttle", "codexErrorInfo": { "httpError": { "httpStatusCode": 429 } } }),
        ] {
            match error_event(&payload) {
                EventKind::Error { kind, lasting, .. } => {
                    assert_eq!((kind, lasting), (ErrorKind::Overloaded, false), "{payload}");
                }
                other => panic!("unexpected {other:?}"),
            }
        }
    }
}
