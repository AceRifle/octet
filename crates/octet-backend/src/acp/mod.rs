//! The adapter for programs that speak the Agent Client Protocol (ACP).
//!
//! ACP is one protocol several coding programs share: JSON-RPC 2.0, one
//! JSON object per line, over the program's standard input and output.
//! Octet is the client. This one adapter drives every program listed in
//! `provider::ACP_PROVIDERS`; what differs between them (the program's name,
//! how it is started, how one signs in) is in that table and nowhere else.
//!
//! Octet offers the program no file or terminal methods of its own, so the
//! program uses its own; what it wants to do comes to Octet as permission
//! requests, answered by the thread's permission mode (`permission`).
//!
//! Nobody on this project has these programs: the adapter is tested against
//! the stand-in in `tests/fake-agent` only.

mod attach;
mod elicitation;
mod permission;
mod probe;
mod settings;
mod sign_in;
pub(crate) mod temp;
mod translate;

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use async_trait::async_trait;
use octet_core::event::{tool_summary, ApprovalDecision, ErrorKind, EventKind, QuestionAnswer, StopReason};
use octet_core::model::{Attachment, PermissionMode};
use serde_json::{json, Value};
use tokio::process::Child;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::mcp::Handed;
use crate::process::{find_acp, provider_env};
use crate::provider::ProviderSpec;
use crate::rpc::{self, Incoming, Rpc};
use crate::{Backend, BackendOut, OutTx, SessionConfig, SteerOutcome, ToolServer, TOOL_SERVER};

use permission::{Pick, Verdict};
pub use probe::{default_model, has_acp, models, signed_in_identity};
pub use settings::DEFAULT_MODEL;
pub(crate) use settings::{split_level, LEVELS};
pub use sign_in::{sign_in_in_browser, BrowserEnd, BrowserPlace, Heard, Instead};
pub use temp::OwnTemp;
use translate::{is_auth, sign_in_first, tool_input, tool_name, Translator};

/// The version of the protocol this adapter speaks.
const PROTOCOL_VERSION: u64 = 1;

// ───────────────────────── starting the program ─────────────────────────

/// A started program that has answered `initialize`.
struct Connection {
    child: Child,
    job: Option<crate::process::ChildJob>,
    rpc: Rpc,
    incoming: UnboundedReceiver<Incoming>,
    /// What it said about itself.
    about: Value,
    /// Its own folder for temporary files, when it gets one. Last, so that
    /// it goes after the program.
    temp: Option<OwnTemp>,
}

impl Connection {
    fn capability(&self, path: &[&str]) -> bool {
        let found = path.iter().fold(&self.about["agentCapabilities"], |value, key| &value[*key]);
        !(found.is_null() || found == &Value::Bool(false))
    }

    /// The program takes text to add to its system prompt with a session
    /// (Antigravity: `agentCapabilities._meta.antigravity.systemPrompt.append`,
    /// as T3 Code reads it, `AntigravityAcpSupport.ts`).
    fn appends_system_prompt(&self) -> bool {
        self.about["agentCapabilities"]["_meta"]["antigravity"]["systemPrompt"]["append"] == true
    }

    /// The program reads a prompt sent while a turn runs as more for that
    /// turn: Antigravity from 1.5.0 (T3 Code `antigravitySteersWithPrompt`;
    /// 1.5.17 answered the first prompt at once with `end_turn` and carried
    /// on under the second).
    fn steers_with_prompt(&self, spec: &ProviderSpec) -> bool {
        spec.id == crate::provider::ANTIGRAVITY.id
            && version_of(&self.about["agentInfo"]["version"]).is_some_and(|version| version >= (1, 5, 0))
    }
}

/// `major.minor.patch` at the start of a version's text.
fn version_of(version: &Value) -> Option<(u64, u64, u64)> {
    let text = version.as_str()?.trim();
    let mut parts = text.splitn(3, '.');
    let number = |part: Option<&str>| -> Option<u64> {
        let digits: String = part?.chars().take_while(char::is_ascii_digit).collect();
        digits.parse().ok()
    };
    Some((number(parts.next())?, number(parts.next())?, number(parts.next())?))
}

/// The `_meta` of a session's request that hands the program Octet's
/// standing instructions as part of its system prompt.
fn system_prompt_meta(instructions: &str) -> Value {
    json!({ "antigravity": { "systemPrompt": { "append": instructions } } })
}

/// The name of the account's plan a session's answer gives (Antigravity's
/// `_meta.antigravity.tier.name`, "Google AI Pro"): only the name, never the
/// id or the address that come with it.
fn plan_of(answer: &Value) -> Option<String> {
    let name = answer["_meta"]["antigravity"]["tier"]["name"].as_str()?.trim();
    (!name.is_empty() && name.chars().count() <= 80).then(|| name.to_string())
}

impl Connection {
    /// End the session when the program has a way to, then the program.
    async fn end(mut self, session: Option<&str>) {
        let session = session.filter(|_| self.capability(&["sessionCapabilities", "close"]));
        stop(&self.rpc, &mut self.child, &mut self.job, session).await;
    }
}

/// Close the session, then the program's input; a program that has not
/// gone within its grace is ended with everything it started, and its job
/// object is dropped afterwards so any orphaned grandchild shells go too.
async fn stop(
    rpc: &Rpc,
    child: &mut Child,
    job: &mut Option<crate::process::ChildJob>,
    close_session: Option<&str>,
) {
    let pid = child.id();
    if let Some(session) = close_session {
        let close = rpc.call("session/close", json!({ "sessionId": session }));
        let _ = tokio::time::timeout(Duration::from_secs(2), close).await;
    }
    rpc.close().await;
    if tokio::time::timeout(crate::process::end_grace(), child.wait()).await.is_err() {
        crate::process::kill_tree(pid, child).await;
    }
    drop(job.take());
}

/// Start the program in ACP mode and shake hands. A program that wants a
/// folder of its own for temporary files gets one in `temp_root` (the
/// system's, when that is `None`).
async fn connect(
    spec: &ProviderSpec,
    profile_dir: Option<&Path>,
    cwd: &Path,
    temp_root: Option<&Path>,
) -> Result<Connection> {
    let flags = probe::listed_flags(spec).await;
    let (cmd, temp) = command(spec, &flags, profile_dir, cwd, temp_root)?;
    let rpc::Server { child, rpc, incoming } = rpc::start(cmd, spec.name, true)?;
    let job = crate::process::ChildJob::assign(&child);
    let about = initialize(spec, &rpc).await?;
    Ok(Connection { child, job, rpc, incoming, about, temp })
}

/// The command that starts the program in ACP mode, as every start of it
/// is made (a thread's, a look at it, a sign-in), and its own folder for
/// temporary files when it gets one (kept until it has stopped). `flags`
/// are those of its row's `acp_flags_if_listed` that its help lists
/// ([`probe::listed_flags`]).
fn command(
    spec: &ProviderSpec,
    flags: &[&str],
    profile_dir: Option<&Path>,
    cwd: &Path,
    temp_root: Option<&Path>,
) -> Result<(tokio::process::Command, Option<OwnTemp>)> {
    let mut cmd = find_acp(spec)?.command();
    #[cfg(unix)]
    cmd.process_group(0);
    cmd.args(spec.acp_args).args(flags).current_dir(cwd);
    provider_env(&mut cmd, spec);
    if let Some(profile) = profile_dir.filter(|_| spec.has_profiles()) {
        cmd.env(spec.profile_env, profile);
    }
    let temp = match temp_root.filter(|_| spec.own_temp) {
        Some(root) => {
            let temp = OwnTemp::make(root, spec.bin).with_context(|| {
                format!("a folder for {}'s temporary files cannot be made in {}", spec.name, root.display())
            })?;
            temp.hand_to(&mut cmd);
            Some(temp)
        }
        None => None,
    };
    Ok((cmd, temp))
}

/// Shake hands: what the program says about itself. It gets as long as its
/// row says (`ProviderSpec::start_limit`; Antigravity unpacks itself first).
async fn initialize(spec: &ProviderSpec, rpc: &Rpc) -> Result<Value> {
    let about = rpc
        .call_for(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                // Octet offers no file or terminal methods: the program uses
                // its own. It takes forms (the program's own questions).
                "clientCapabilities": {
                    "fs": { "readTextFile": false, "writeTextFile": false },
                    "terminal": false,
                    "elicitation": elicitation::capability()
                },
                "clientInfo": { "name": "octet", "title": "Octet", "version": octet_core::VERSION }
            }),
            spec.start_wait(),
        )
        .await
        .map_err(|err| anyhow!("{}", err.message))
        .with_context(|| format!("{} did not complete its startup handshake", spec.name))?;
    if about["protocolVersion"].as_u64().is_some_and(|version| version != PROTOCOL_VERSION) {
        bail!("This version of {} speaks a newer protocol than Octet understands; update Octet.", spec.name);
    }
    Ok(about)
}

/// Tool-call timeout (4 hours, in seconds) handed to Antigravity for
/// Octet's own tool server (matching Claude Code's `MCP_TOOL_TIMEOUT` and
/// Codex's `tool_timeout_sec`) so long sub-agent runs are not cut off at
/// Antigravity's 3-minute default.
const ANTIGRAVITY_MCP_TIMEOUT_SECS: u64 = 14_400;

/// How tool servers are handed to the program, in `mcpServers`: Octet's
/// own first, then the user's (and the project's). A program of the user's
/// is Octet's launcher, with no `env`; one on the web is handed over only
/// when the program said it can reach those (`http`), with its headers.
fn mcp_servers(spec: &ProviderSpec, tools: Option<&ToolServer>, servers: &[Handed], http: bool) -> Value {
    let mut out = Vec::new();
    if let Some(tools) = tools {
        let mut entry = json!({
            "name": TOOL_SERVER,
            "command": tools.command,
            "args": tools.args,
            "env": []
        });
        if spec.id == crate::provider::ANTIGRAVITY.id {
            entry["timeoutSeconds"] = json!(ANTIGRAVITY_MCP_TIMEOUT_SECS);
        }
        out.push(entry);
    }
    for server in servers {
        match server {
            Handed::Program { name, command, args } => {
                out.push(json!({ "name": name, "command": command, "args": args, "env": [] }))
            }
            Handed::Web { name, url, headers } if http => {
                let headers: Vec<Value> =
                    headers.iter().map(|(name, value)| json!({ "name": name, "value": value })).collect();
                out.push(json!({ "type": "http", "name": name, "url": url, "headers": headers }))
            }
            Handed::Web { .. } => {}
        }
    }
    Value::Array(out)
}

/// The line for a tool server on the web that the program cannot reach.
fn web_left_out(server: &str, program: &str) -> String {
    format!("The tool server {server} is on the web, which {program} cannot connect to; it carries on without it.")
}

/// What came of asking for a session.
enum Opened {
    Session {
        id: String,
        /// The program's answer: its settings (`configOptions`, `models`, `modes`).
        answer: Value,
    },
    /// Nobody is signed in to the program.
    SignedOut,
}

/// The way of signing in to ask the program for, from what it advertised
/// in `initialize`: the first that it can do by itself. One that needs a
/// terminal or a key in the environment is not for Octet; one that names
/// no type is the plain kind.
fn auth_method(about: &Value) -> Option<&str> {
    about["authMethods"].as_array()?.iter().find_map(|method| {
        let own = !matches!(method["type"].as_str(), Some("terminal" | "env_var"));
        method["id"].as_str().filter(|id| own && !id.is_empty())
    })
}

/// Continue the session `resume` when the program can, else start a new
/// one. A program that answers "authentication required" is asked once to
/// sign itself in with the login it keeps (`authenticate`), and the session
/// is asked for again, unless its row says that would start a sign-in of
/// the vendor's own (`ProviderSpec::authenticate`). Octet handles no login
/// of its own here: the program uses what its own sign-in command stored.
async fn open_session(
    spec: &ProviderSpec,
    connection: &mut Connection,
    cwd: &Path,
    servers: Value,
    resume: Option<&str>,
    out: Option<&OutTx>,
) -> Result<Opened> {
    open_session_with(spec, connection, cwd, servers, None, resume, out).await
}

/// [`open_session`], with a `_meta` for every request of a session.
async fn open_session_with(
    spec: &ProviderSpec,
    connection: &mut Connection,
    cwd: &Path,
    servers: Value,
    meta: Option<&Value>,
    resume: Option<&str>,
    out: Option<&OutTx>,
) -> Result<Opened> {
    let opened = request_session(spec, connection, cwd, servers.clone(), meta, resume, out).await?;
    if !matches!(opened, Opened::SignedOut) || !spec.authenticate {
        return Ok(opened);
    }
    let Some(method) = auth_method(&connection.about).map(str::to_string) else {
        return Ok(Opened::SignedOut);
    };
    // (`call` gives up after 60 seconds.)
    if connection.rpc.call("authenticate", json!({ "methodId": method })).await.is_err() {
        return Ok(Opened::SignedOut);
    }
    request_session(spec, connection, cwd, servers, meta, resume, out).await
}

/// One try at continuing or starting a session.
async fn request_session(
    spec: &ProviderSpec,
    connection: &mut Connection,
    cwd: &Path,
    servers: Value,
    meta: Option<&Value>,
    resume: Option<&str>,
    out: Option<&OutTx>,
) -> Result<Opened> {
    let mut params = json!({ "cwd": cwd, "mcpServers": servers });
    if let Some(meta) = meta {
        params["_meta"] = meta.clone();
    }
    if let Some(session) = resume {
        let method = if connection.capability(&["sessionCapabilities", "resume"]) {
            Some("session/resume")
        } else if connection.capability(&["loadSession"]) {
            Some("session/load")
        } else {
            // It cannot continue a session: a new one is briefed instead.
            None
        };
        if let Some(method) = method {
            let mut continued = params.clone();
            continued["sessionId"] = json!(session);
            // A session is part of the start: it gets the start's limit
            // (Antigravity 1.5.17 took 12 s for a new one here once).
            let outcome = connection.rpc.call_for(method, continued, spec.start_wait()).await;
            // `session/load` replays the old conversation as updates before
            // it answers. Octet has that conversation already: drop them.
            while let Ok(message) = connection.incoming.try_recv() {
                match message {
                    Incoming::Request { id, method, .. } => {
                        let _ = connection
                            .rpc
                            .respond_error(&id, &format!("Octet does not offer `{method}`"))
                            .await;
                    }
                    Incoming::Closed { stderr } => bail!(stopped(spec.name, &stderr)),
                    Incoming::Notification { .. } | Incoming::Response { .. } => {}
                }
            }
            match outcome {
                Ok(answer) => return Ok(Opened::Session { id: session.to_string(), answer }),
                Err(error) if is_auth(&error) => return Ok(Opened::SignedOut),
                Err(error) => {
                    if let Some(out) = out {
                        let _ = out.send(BackendOut::Event(EventKind::Info {
                            text: format!(
                                "Could not reopen the earlier {} session ({}); starting a new one.",
                                spec.name, error.message
                            ),
                        }));
                    }
                }
            }
        }
    }
    match connection.rpc.call_for("session/new", params, spec.start_wait()).await {
        Ok(answer) => match answer["sessionId"].as_str() {
            Some(id) => Ok(Opened::Session { id: id.to_string(), answer }),
            None => bail!("{} did not return a session id", spec.name),
        },
        Err(error) if is_auth(&error) => Ok(Opened::SignedOut),
        Err(error) => bail!("{} could not start a session: {}", spec.name, error.message),
    }
}

fn stopped(name: &str, stderr: &str) -> String {
    if stderr.is_empty() {
        format!("{name} stopped unexpectedly")
    } else {
        format!("{name} stopped: {stderr}")
    }
}

// ───────────────────────── the backend ─────────────────────────

pub struct AcpBackend {
    spec: &'static ProviderSpec,
    child: Child,
    job: Option<crate::process::ChildJob>,
    rpc: Rpc,
    /// The session; none when nobody is signed in.
    session: Option<String>,
    can_close: bool,
    /// The program takes pictures in a message.
    takes_pictures: bool,
    /// The program takes files as their text in a message (`embeddedContext`).
    takes_files: bool,
    /// Octet's standing instructions went in as part of its system prompt.
    took_instructions: bool,
    /// A message while it works goes in as another prompt (Antigravity 1.5+).
    steers: bool,
    out: OutTx,
    shared: Arc<Mutex<Shared>>,
    /// The program's own folder for temporary files. Last, so that it goes
    /// after the program.
    temp: Option<OwnTemp>,
}

#[derive(Default)]
struct Shared {
    /// The `session/prompt` whose answer ends the running turn.
    prompt: Option<u64>,
    /// The running turn was asked to stop.
    interrupted: bool,
    /// Permission requests waiting for the user: our id → what to answer.
    approvals: HashMap<String, Waiting>,
    /// The program's own questions waiting for the person: our id → the
    /// JSON-RPC id to reply to, and what was asked.
    asked: HashMap<String, (Value, Asked)>,
    translator: Translator,
    /// Why this session cannot take a message, said at every message.
    fault: Option<(ErrorKind, String)>,
}

struct Waiting {
    rpc_id: Value,
    options: Value,
}

/// Antigravity's per-request inline media budget (24 MiB base64).
#[allow(dead_code)]
const AGY_INLINE_MEDIA_LIMIT: usize = 24 * 1024 * 1024;
/// Conservative raw-byte cap (18 MiB raw ≈ 24 MiB base64) so inline images
/// and embedded text files never exceed Antigravity's 24 MiB inline budget
/// and poison the session.
const AGY_INLINE_RAW_LIMIT: usize = 18 * 1024 * 1024;

/// Enforce Antigravity's inline media budget on `blocks`, keeping the leading
/// text block (which already lists every attached file's path).
/// Returns `(kept_blocks, skipped_count)`.
fn enforce_agy_inline_budget(blocks: Vec<Value>, raw_limit: usize) -> (Vec<Value>, usize) {
    let mut kept = Vec::with_capacity(blocks.len());
    let mut used = 0usize;
    let mut skipped = 0usize;
    for block in blocks {
        let bytes = match block["type"].as_str() {
            // `image.data` is base64 (4 chars ≈ 3 raw bytes).
            Some("image") => block["data"].as_str().map(|d| (d.len() * 3) / 4).unwrap_or(0),
            Some("resource") => block["resource"]["text"].as_str().map(str::len).unwrap_or(0),
            Some("resource_link") => block["size"].as_u64().unwrap_or(0) as usize,
            _ => {
                kept.push(block);
                continue;
            }
        };
        if used.saturating_add(bytes) > raw_limit {
            skipped += 1;
        } else {
            used = used.saturating_add(bytes);
            kept.push(block);
        }
    }
    (kept, skipped)
}

impl AcpBackend {
    pub async fn spawn(spec: &'static ProviderSpec, config: SessionConfig, out: OutTx) -> Result<Self> {
        let mut connection =
            connect(spec, config.profile_dir.as_deref(), &config.cwd, config.temp_root.as_deref()).await?;
        let http = connection.capability(&["mcpCapabilities", "http"]);
        let (handed, left_out) = crate::mcp::hand_over_with_gateway(
            &config.mcp_servers,
            config.mcp_launcher.as_ref(),
            crate::uses_mcp_tool_gateway(spec.id, config.mcp_tool_gateway),
            &crate::mcp::from_env,
        );
        for text in left_out {
            let _ = out.send(BackendOut::Event(EventKind::Info { text }));
        }
        let servers = mcp_servers(spec, config.tools.as_ref(), &handed, http);
        for server in &handed {
            if let (Handed::Web { name, .. }, false) = (server, http) {
                let _ = out.send(BackendOut::Event(EventKind::Info { text: web_left_out(name, spec.name) }));
            }
        }
        let takes_pictures = connection.capability(&["promptCapabilities", "image"]);
        let takes_files = connection.capability(&["promptCapabilities", "embeddedContext"]);
        let steers = connection.steers_with_prompt(spec);
        // The standing instructions as part of its system prompt, with every
        // request of a session (new, resume, load), where it offers that.
        let instructions = config
            .instructions
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty() && connection.appends_system_prompt());
        let meta = instructions.map(system_prompt_meta);
        let opened = open_session_with(
            spec,
            &mut connection,
            &config.cwd,
            servers,
            meta.as_ref(),
            config.resume.as_deref(),
            Some(&out),
        )
        .await;
        let opened = match opened {
            Ok(opened) => opened,
            Err(err) => {
                connection.end(None).await;
                return Err(err);
            }
        };
        let can_close = connection.capability(&["sessionCapabilities", "close"]);
        let Connection { mut child, mut job, rpc, incoming, temp, .. } = connection;
        let mut shared = Shared::default();
        if spec.id == crate::provider::ANTIGRAVITY.id {
            shared.translator = Translator::reading_limits();
        }
        let session = match opened {
            Opened::Session { id, answer } => {
                let _ = out.send(BackendOut::Event(EventKind::BackendSession {
                    provider: spec.id.into(),
                    session_id: id.clone(),
                }));
                // The plan's name, for the account (not part of the thread).
                if let Some(name) = plan_of(&answer) {
                    let _ = out.send(BackendOut::Notice(EventKind::Plan { name }));
                }
                if let Err(message) = apply_settings(spec, &rpc, &id, answer, &config).await {
                    shared.fault = Some((ErrorKind::Other, message));
                }
                Some(id)
            }
            Opened::SignedOut => {
                // Nothing can be done until the user has signed in: say so
                // when a message comes, and leave.
                shared.fault = Some((ErrorKind::Auth, sign_in_first(spec.name, spec.id)));
                stop(&rpc, &mut child, &mut job, None).await;
                None
            }
        };
        // A program that was stopped again leaves no temporary files behind.
        let temp = temp.filter(|_| session.is_some());
        let shared = Arc::new(Mutex::new(shared));
        if let Some(session) = &session {
            let policy = Policy {
                spec,
                session: session.clone(),
                mode: config.permission,
                read_only: config.read_only,
                cwd: config.cwd.clone(),
                guard: config.guard.clone(),
            };
            tokio::spawn(listen(incoming, rpc.clone(), out.clone(), shared.clone(), policy));
        }
        let took_instructions = instructions.is_some() && session.is_some();
        Ok(Self {
            spec,
            child,
            job,
            rpc,
            session,
            can_close,
            takes_pictures,
            takes_files,
            took_instructions,
            steers,
            out,
            shared,
            temp,
        })
    }

    /// A message as the program is given it: the text with the list of
    /// attached files, then each picture as a picture when the program
    /// takes them, and each text file as its text (an embedded resource)
    /// and a PDF as a link to it when it takes files (`embeddedContext`).
    async fn prompt_blocks(&self, text: &str, attachments: &[Attachment]) -> Vec<Value> {
        let mut prompt = vec![json!({ "type": "text", "text": crate::with_attached(text, attachments) })];
        if self.takes_pictures {
            for picture in crate::pictures(attachments, &self.out).await {
                prompt.push(json!({ "type": "image", "data": picture.data, "mimeType": picture.media_type }));
            }
        }
        if self.takes_files {
            prompt.extend(attach::embedded(attachments).await);
        }
        if self.spec.id == crate::provider::ANTIGRAVITY.id {
            let (filtered, skipped) = enforce_agy_inline_budget(prompt, AGY_INLINE_RAW_LIMIT);
            if skipped > 0 {
                self.emit(EventKind::Info {
                    text: "Some attached files were left as file paths instead of being embedded inline \
                           to stay within Antigravity's 24 MB inline limit."
                        .into(),
                });
            }
            return filtered;
        }
        prompt
    }

    fn emit(&self, kind: EventKind) {
        let _ = self.out.send(BackendOut::Event(kind));
    }
}

/// What a thread says when the session does not offer its model.
fn no_such_model(spec: &ProviderSpec, model: &str) -> String {
    if spec.id == crate::provider::ANTIGRAVITY.id {
        // As T3 Code says it ("unavailable for this Google account"): the
        // models it offers depend on the account's plan.
        return format!(
            "Antigravity does not offer the model {model} to this account. Choose another model for this thread."
        );
    }
    format!("{} does not offer a model called `{model}`. Choose another model for this thread.", spec.name)
}

/// Set the model, effort and mode the thread asks for. `Err` is what to
/// tell the user when the session cannot run on the thread's model (each
/// message is then turned down with it); the session itself stays.
async fn apply_settings(
    spec: &ProviderSpec,
    rpc: &Rpc,
    session: &str,
    mut answer: Value,
    config: &SessionConfig,
) -> Result<(), String> {
    // Changing one setting may change what the others offer: the program
    // answers with all of them, which replaces what is known. A change it
    // answers with another value than the one asked for did not happen.
    async fn set(
        rpc: &Rpc,
        session: &str,
        answer: &mut Value,
        change: settings::Change,
    ) -> Result<(), String> {
        let (method, params) = change.request(session);
        let result = rpc.call(method, params).await.map_err(|error| error.message)?;
        if result["configOptions"].is_array() {
            answer["configOptions"] = result["configOptions"].clone();
        }
        match &change {
            settings::Change::Config { id, value } if !settings::took(&result, id, value) => {
                Err(format!("it kept another {id}"))
            }
            _ => Ok(()),
        }
    }
    let model = &config.target.model;
    let wanted = settings::model_change(&answer, model).map_err(|()| no_such_model(spec, model))?;
    if let Some(change) = wanted.change {
        set(rpc, session, &mut answer, change).await.map_err(|said| {
            format!(
                "{} could not switch to the model `{model}` ({said}). Choose another model for this thread.",
                spec.name
            )
        })?;
    }
    // Effort and mode are wishes: a program that will not take them still
    // works. The thread's own effort, else the level a kept variant names.
    // On `session/resume`, some ACP servers (e.g. Antigravity) omit
    // `configOptions`; re-apply `thought_level` directly so resumed sessions
    // keep their configured effort.
    let effort = config.target.effort.as_deref().or(wanted.level.as_deref());
    let effort_change = settings::effort_change(&answer, effort)
        .or_else(|| settings::resume_effort_fallback(&answer, effort, config.resume.is_some()));
    if let Some(change) = effort_change {
        let _ = set(rpc, session, &mut answer, change).await;
    }
    let plan = config.permission == PermissionMode::Plan;
    if let Some(change) = settings::mode_change(&answer, plan, config.read_only) {
        let _ = set(rpc, session, &mut answer, change).await;
    }
    Ok(())
}

/// What decides a permission request.
struct Policy {
    spec: &'static ProviderSpec,
    session: String,
    mode: PermissionMode,
    read_only: bool,
    /// Where the session works, for the guard.
    cwd: std::path::PathBuf,
    /// The guard against catastrophic commands (on when `None`).
    guard: Option<crate::Guard>,
}

/// Everything the program says once its session exists.
async fn listen(
    mut incoming: UnboundedReceiver<Incoming>,
    rpc: Rpc,
    out: OutTx,
    shared: Arc<Mutex<Shared>>,
    policy: Policy,
) {
    let send = |kind: EventKind| out.send(BackendOut::Event(kind)).is_ok();
    while let Some(message) = incoming.recv().await {
        match message {
            Incoming::Notification { method, params } => {
                if method != "session/update" || params["sessionId"] != policy.session.as_str() {
                    continue;
                }
                let events = shared.lock().unwrap().translator.update(&params["update"]);
                if !events.into_iter().all(send) {
                    return;
                }
            }
            Incoming::Request { id, method, params } => {
                if method == "elicitation/create" {
                    match ask_form(&id, &params, &shared) {
                        Ok(question) => {
                            if !send(question) {
                                return;
                            }
                        }
                        Err(reply) => {
                            let _ = rpc.respond(&id, reply).await;
                        }
                    }
                    continue;
                }
                if method != "session/request_permission" {
                    // `fs/*`, `terminal/*`, the other `elicitation/*` and the rest:
                    // Octet offers none of them, and says so.
                    let _ = rpc.respond_error(&id, &format!("Octet does not offer `{method}`")).await;
                    continue;
                }
                match decide(&id, &params, &shared, &policy) {
                    Decided::Answer(answer) => {
                        let _ = rpc.respond(&id, answer).await;
                    }
                    Decided::Refused { answer, said } => {
                        let _ = rpc.respond(&id, answer).await;
                        if !send(EventKind::Info { text: said }) {
                            return;
                        }
                    }
                    Decided::Ask(request) => {
                        if !send(request) {
                            return;
                        }
                    }
                }
            }
            Incoming::Response { id, outcome } => {
                let events = {
                    let mut shared = shared.lock().unwrap();
                    if shared.prompt != Some(id) {
                        continue;
                    }
                    shared.prompt = None;
                    shared.approvals.clear();
                    let interrupted = std::mem::take(&mut shared.interrupted);
                    shared.translator.finish(&outcome, interrupted, policy.spec.name, policy.spec.id)
                };
                if !events.into_iter().all(send) {
                    return;
                }
            }
            Incoming::Closed { stderr } => {
                let (turn_open, events) = {
                    let mut shared = shared.lock().unwrap();
                    let mut events = Vec::new();
                    shared.translator.flush(&mut events);
                    shared.approvals.clear();
                    shared.asked.clear();
                    (shared.prompt.take().is_some(), events)
                };
                let _ = events.into_iter().all(send);
                let error = turn_open.then(|| stopped(policy.spec.name, &stderr));
                let _ = out.send(BackendOut::Exited { error });
                return;
            }
        }
    }
}

/// What to do with one `elicitation/create`: `Ok` the question the person
/// is asked; `Err` the reply straight away. A URL, or a form not in the
/// shape Antigravity's `ask_question` sends, is declined, as T3 Code
/// declines what it cannot show; one that comes while no turn runs, or
/// while the turn is being stopped, is cancelled (nobody can answer it).
fn ask_form(id: &Value, params: &Value, shared: &Mutex<Shared>) -> Result<EventKind, Value> {
    let Some((questions, form)) = elicitation::read(params) else { return Err(elicitation::declined()) };
    let mut shared = shared.lock().unwrap();
    if shared.prompt.is_none() || shared.interrupted {
        return Err(elicitation::cancelled());
    }
    let asked = format!("acp-{id}").replace('"', "");
    shared.asked.insert(asked.clone(), (id.clone(), Asked::Form(form)));
    Ok(EventKind::QuestionRequest { id: asked, questions })
}

/// One of the program's own questions, by the request that asked it.
enum Asked {
    /// A form (`elicitation/create`).
    Form(elicitation::Form),
    /// Antigravity's own question in a `session/request_permission`: the
    /// option each choice stands for.
    Choice(permission::Choices),
}

impl Asked {
    /// The reply to the person's answer (or to the question closed).
    fn answer(&self, answers: &[QuestionAnswer], dismissed: bool) -> Value {
        match self {
            Asked::Form(form) => elicitation::answer(form, answers, dismissed),
            Asked::Choice(choices) => permission::chosen(choices, answers, dismissed),
        }
    }

    /// The reply when nobody answers: at a stop or at the turn's end.
    fn cancelled(&self) -> Value {
        match self {
            Asked::Form(_) => elicitation::cancelled(),
            Asked::Choice(_) => permission::cancelled(),
        }
    }
}

enum Decided {
    /// Answered by the permission mode, without a question.
    Answer(Value),
    /// Turned down by the guard against catastrophic commands, whatever the
    /// mode: the answer, and what the thread says about it.
    Refused { answer: Value, said: String },
    /// The user is asked.
    Ask(EventKind),
}

/// What to do with one `session/request_permission`.
fn decide(id: &Value, params: &Value, shared: &Mutex<Shared>, policy: &Policy) -> Decided {
    let call = &params["toolCall"];
    let options = &params["options"];
    let mut shared = shared.lock().unwrap();
    // Antigravity asks some of its own questions as a permission request
    // whose options are the answers. They are the person's to answer in
    // every mode, before anything else, as T3 Code asks them before any
    // permission policy (`adapter.ts` 8835-8854; only its Antigravity
    // adapter reads them, `AntigravityAdapterV2.ts` 341-347).
    if policy.spec.id == crate::provider::ANTIGRAVITY.id {
        if let Some((question, choices)) = permission::user_input_question(params) {
            // Nobody can answer it outside a turn, or while it is stopped.
            if shared.prompt.is_none() || shared.interrupted {
                return Decided::Answer(permission::cancelled());
            }
            let asked = format!("acp-{id}").replace('"', "");
            shared.asked.insert(asked.clone(), (id.clone(), Asked::Choice(choices)));
            return Decided::Ask(EventKind::QuestionRequest { id: asked, questions: vec![question] });
        }
    }
    let said = call["kind"]
        .as_str()
        .or_else(|| call["toolCallId"].as_str().and_then(|tool| shared.translator.kind_of(tool)))
        .unwrap_or("other");
    let kind = permission::kind_of_call(call, said).to_string();
    // The guard comes before anything is allowed, in every mode. A program
    // whose request carries no readable command often names it as the
    // request's title (Antigravity 1.5.17 does both: `rawInput.CommandLine`
    // and the bare command as the title).
    let command = permission::command_of(call).or_else(|| {
        call["title"]
            .as_str()
            .filter(|_| kind == "execute" && translate::mcp_tool_call(call).is_none())
            .map(str::to_string)
    });
    if let Some(command) = command {
        if let Some(reason) = crate::guard_reason(policy.guard.as_ref(), &command, Some(&policy.cwd)) {
            return Decided::Refused {
                answer: permission::answer(options, Pick::Reject),
                said: format!("Octet's guard turned down the command `{command}`: {reason}"),
            };
        }
    }
    // Octet's own tools are not asked about again (the browser's ask
    // through Octet, by what the thread allows).
    let verdict = permission::verdict_on(policy.mode, policy.read_only, call, &kind);
    match verdict {
        Verdict::Allow => Decided::Answer(permission::answer(options, Pick::Allow)),
        Verdict::Reject => Decided::Answer(permission::answer(options, Pick::Reject)),
        // Nobody can answer a question about a turn that is being stopped.
        Verdict::Ask if shared.interrupted => Decided::Answer(permission::cancelled()),
        Verdict::Ask => {
            let approval = format!("acp-{id}").replace('"', "");
            shared
                .approvals
                .insert(approval.clone(), Waiting { rpc_id: id.clone(), options: options.clone() });
            let (tool, input) = translate::mcp_tool_call(call)
                .unwrap_or_else(|| (tool_name(&kind).to_string(), tool_input(call)));
            Decided::Ask(EventKind::ApprovalRequest {
                id: approval,
                summary: tool_summary(&tool, &input),
                tool,
                detail: input,
            })
        }
    }
}

#[async_trait]
impl Backend for AcpBackend {
    async fn send(&mut self, text: &str, attachments: &[Attachment]) -> Result<()> {
        let fault = self.shared.lock().unwrap().fault.clone();
        if let Some((kind, message)) = fault {
            self.emit(EventKind::Error { message, kind, lasting: false });
            self.emit(EventKind::TurnCompleted { stop: StopReason::Failed, usage: None });
            if self.session.is_none() {
                let _ = self.out.send(BackendOut::Exited { error: None });
            }
            return Ok(());
        }
        let Some(session) = self.session.clone() else { bail!("{} has no session", self.spec.name) };
        // The answer may come before this returns: be ready for it first.
        let id = self.rpc.reserve();
        {
            let mut shared = self.shared.lock().unwrap();
            shared.prompt = Some(id);
            shared.interrupted = false;
            shared.translator.begin_turn();
        }
        let prompt = self.prompt_blocks(text, attachments).await;
        let params = json!({ "sessionId": session, "prompt": prompt });
        if let Err(err) = self.rpc.post(id, "session/prompt", params).await {
            self.shared.lock().unwrap().prompt = None;
            return Err(err);
        }
        Ok(())
    }

    /// Version 1 of the protocol cannot add to a running turn; Antigravity
    /// from 1.5.0 reads a second `session/prompt` as more for the turn it is
    /// on (T3 Code steers it so: cancel-and-restart killed its sub-agents).
    /// 1.5.17 then answered the first prompt at once with `end_turn` and no
    /// usage, and carried on, the first prompt's work too, under the second:
    /// the turn ends with the answer to the newest prompt, and the answers
    /// to the earlier ones are passed over.
    async fn steer(&mut self, text: &str, attachments: &[Attachment]) -> Result<SteerOutcome> {
        let Some(session) = self.session.clone().filter(|_| self.steers) else {
            return Ok(SteerOutcome::Unsupported);
        };
        // Read before anything is sent, so a turn that is ending is not
        // carried on by a message it never sees.
        let prompt = self.prompt_blocks(text, attachments).await;
        let id = self.rpc.reserve();
        let earlier = {
            let mut shared = self.shared.lock().unwrap();
            if shared.fault.is_some() || shared.interrupted {
                return Ok(SteerOutcome::Unsupported);
            }
            match shared.prompt {
                Some(earlier) => {
                    shared.prompt = Some(id);
                    earlier
                }
                // The turn has just ended: the message is the next turn's.
                None => return Ok(SteerOutcome::Unsupported),
            }
        };
        let params = json!({ "sessionId": session, "prompt": prompt });
        if let Err(err) = self.rpc.post(id, "session/prompt", params).await {
            // Not sent: the turn still ends with the earlier prompt's answer.
            let mut shared = self.shared.lock().unwrap();
            if shared.prompt == Some(id) {
                shared.prompt = Some(earlier);
            }
            return Err(err);
        }
        Ok(SteerOutcome::Injected)
    }

    fn takes_instructions(&self) -> bool {
        self.took_instructions
    }

    async fn interrupt(&mut self) -> Result<()> {
        let Some(session) = self.session.clone() else { return Ok(()) };
        let (waiting, asked): (Vec<Waiting>, Vec<(Value, Value)>) = {
            let mut shared = self.shared.lock().unwrap();
            if shared.prompt.is_none() {
                return Ok(());
            }
            shared.interrupted = true;
            let asked =
                shared.asked.drain().map(|(_, (rpc_id, asked))| (rpc_id, asked.cancelled())).collect();
            (shared.approvals.drain().map(|(_, waiting)| waiting).collect(), asked)
        };
        self.rpc.notify("session/cancel", json!({ "sessionId": session })).await?;
        // Every question still open is called off; the program then ends
        // the turn as cancelled.
        for request in waiting {
            let _ = self.rpc.respond(&request.rpc_id, permission::cancelled()).await;
        }
        for (rpc_id, reply) in asked {
            let _ = self.rpc.respond(&rpc_id, reply).await;
        }
        Ok(())
    }

    async fn approve(&mut self, approval_id: &str, decision: ApprovalDecision) -> Result<()> {
        let waiting = self
            .shared
            .lock()
            .unwrap()
            .approvals
            .remove(approval_id)
            .ok_or_else(|| anyhow!("that request is no longer waiting"))?;
        self.rpc.respond(&waiting.rpc_id, permission::answer(&waiting.options, decision.into())).await
    }

    async fn answer(&mut self, question_id: &str, answers: &[QuestionAnswer], dismissed: bool) -> Result<()> {
        let (rpc_id, asked) = self
            .shared
            .lock()
            .unwrap()
            .asked
            .remove(question_id)
            .ok_or_else(|| anyhow!("that question is no longer waiting"))?;
        self.rpc.respond(&rpc_id, asked.answer(answers, dismissed)).await
    }

    /// T3 Code's reply to a question still open at a stop or at the turn's
    /// end (`cancelPendingRuntimeRequests`: no answers, so `cancel` for a
    /// form and the cancelled outcome for Antigravity's own question in a
    /// permission request), sent without waiting, and only to a program
    /// still running.
    fn question_cancelled(&mut self, question_id: &str) {
        let Some((rpc_id, asked)) = self.shared.lock().unwrap().asked.remove(question_id) else { return };
        let reply = asked.cancelled();
        if !matches!(self.child.try_wait(), Ok(None)) {
            return;
        }
        let rpc = self.rpc.clone();
        tokio::spawn(async move {
            let _ = rpc.respond(&rpc_id, reply).await;
        });
    }

    async fn shutdown(&mut self) {
        let session = self.session.clone().filter(|_| self.can_close);
        stop(&self.rpc, &mut self.child, &mut self.job, session.as_deref()).await;
        // The program has stopped: its temporary files go now.
        drop(self.temp.take());
    }

    async fn force_kill(&mut self) {
        let pid = self.child.id();
        self.rpc.close().await;
        crate::process::kill_tree(pid, &mut self.child).await;
        drop(self.job.take());
        drop(self.temp.take());
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::provider::CURSOR;

    fn policy(mode: PermissionMode, read_only: bool) -> Policy {
        Policy { spec: &CURSOR, session: "s1".into(), mode, read_only, cwd: "/work".into(), guard: None }
    }

    #[test]
    fn the_guard_turns_a_disaster_down_in_every_mode_and_says_so() {
        let shared = Mutex::new(Shared::default());
        let ask = |call: Value, policy: &Policy| {
            let params = json!({ "sessionId": "s1", "toolCall": call, "options": [
                { "optionId": "yes", "name": "Allow", "kind": "allow_once" },
                { "optionId": "no", "name": "Reject", "kind": "reject_once" } ] });
            decide(&json!(3), &params, &shared, policy)
        };
        for mode in [PermissionMode::FullAuto, PermissionMode::AcceptEdits, PermissionMode::Ask] {
            for call in [
                json!({ "toolCallId": "t", "kind": "execute", "rawInput": { "command": "octet-guard-test" } }),
                json!({ "toolCallId": "t", "kind": "execute", "rawInput": { "command": ["rm", "-rf", "/"] } }),
                json!({ "toolCallId": "t", "kind": "execute", "title": "octet-guard-test" }),
                // Antigravity 1.5.17's `run_command`: the command only in
                // `CommandLine`, and a title that says something else.
                json!({ "toolCallId": "t", "kind": "execute", "title": "Clean up", "name": "run_command",
                        "rawInput": { "CommandLine": "octet-guard-test", "toolSummary": "Clean up" } }),
                // The same with no kind of its own.
                json!({ "toolCallId": "t", "title": "Clean up", "rawInput": { "CommandLine": "rm -rf /" } }),
            ] {
                match ask(call.clone(), &policy(mode, false)) {
                    Decided::Refused { answer, said } => {
                        assert_eq!(answer["outcome"]["optionId"], "no");
                        assert!(said.starts_with("Octet's guard turned down the command `"), "{said}");
                    }
                    _ => panic!("{mode:?} {call}: not turned down"),
                }
            }
            let harmless = json!({ "toolCallId": "t", "kind": "execute", "rawInput": { "command": "ls" } });
            assert!(!matches!(ask(harmless, &policy(mode, false)), Decided::Refused { .. }));
        }
        // Switched off: the mode decides, as before.
        let folder = std::env::temp_dir().join(format!("octet-acp-guard-{}", std::process::id()));
        let switch = folder.join("guard-off");
        octet_core::guard::keep_switch(&switch, false).unwrap();
        let off = Policy {
            guard: Some(crate::Guard { program: "octet".into(), switch: switch.clone() }),
            ..policy(PermissionMode::FullAuto, false)
        };
        let call =
            json!({ "toolCallId": "t", "kind": "execute", "rawInput": { "command": "octet-guard-test" } });
        assert_eq!(selected(ask(call.clone(), &off)), "yes");
        octet_core::guard::keep_switch(&switch, true).unwrap();
        assert_eq!(selected(ask(call, &off)), "refused");
        let _ = std::fs::remove_dir_all(&folder);
    }

    fn request(kind: Option<&str>) -> Value {
        let mut call =
            json!({ "toolCallId": "t1", "title": "Write notes.txt", "rawInput": { "path": "notes.txt" } });
        if let Some(kind) = kind {
            call["kind"] = json!(kind);
        }
        json!({ "sessionId": "s1", "toolCall": call, "options": [
            { "optionId": "yes", "name": "Allow", "kind": "allow_once" },
            { "optionId": "always", "name": "Always allow", "kind": "allow_always" },
            { "optionId": "no", "name": "Reject", "kind": "reject_once" } ] })
    }

    fn selected(decided: Decided) -> String {
        match decided {
            Decided::Answer(answer) => {
                answer["outcome"]["optionId"].as_str().unwrap_or("cancelled").to_string()
            }
            Decided::Ask(_) => "asked".to_string(),
            Decided::Refused { .. } => "refused".to_string(),
        }
    }

    #[test]
    fn permission_requests_are_answered_or_asked_about() {
        let shared = Mutex::new(Shared::default());
        let decide = |kind: Option<&str>, mode, read_only| {
            selected(decide(&json!(7), &request(kind), &shared, &policy(mode, read_only)))
        };
        assert_eq!(decide(Some("edit"), PermissionMode::FullAuto, false), "yes");
        assert_eq!(decide(Some("edit"), PermissionMode::AcceptEdits, false), "yes");
        assert_eq!(decide(Some("edit"), PermissionMode::Plan, false), "no");
        assert_eq!(decide(Some("edit"), PermissionMode::FullAuto, true), "no");
        assert_eq!(decide(Some("read"), PermissionMode::Ask, false), "yes");
        assert!(shared.lock().unwrap().approvals.is_empty());

        // Asked: the request waits under an id of Octet's own.
        let asked =
            super::decide(&json!(7), &request(Some("edit")), &shared, &policy(PermissionMode::Ask, false));
        match asked {
            Decided::Ask(EventKind::ApprovalRequest { id, tool, summary, detail }) => {
                assert_eq!((id.as_str(), tool.as_str(), summary.as_str()), ("acp-7", "edit", "notes.txt"));
                assert_eq!(detail["title"], "Write notes.txt");
            }
            _ => panic!("expected a question"),
        }
        let waiting = shared.lock().unwrap().approvals.remove("acp-7").expect("it waits");
        assert_eq!(waiting.rpc_id, json!(7));
        let answer = permission::answer(&waiting.options, ApprovalDecision::AllowSession.into());
        assert_eq!(answer["outcome"]["optionId"], "always");

        // A request that names no kind goes by the tool call seen earlier,
        // and is asked about when there was none.
        assert_eq!(decide(None, PermissionMode::AcceptEdits, false), "asked");
        shared.lock().unwrap().approvals.clear();
        shared.lock().unwrap().translator.update(
            &json!({ "sessionUpdate": "tool_call", "toolCallId": "t1", "title": "Write notes.txt", "kind": "edit" }),
        );
        assert_eq!(decide(None, PermissionMode::AcceptEdits, false), "yes");

        // While the turn is being stopped nothing new is asked.
        shared.lock().unwrap().interrupted = true;
        assert_eq!(decide(Some("execute"), PermissionMode::Ask, false), "cancelled");
    }

    #[test]
    fn picks_a_sign_in_the_program_can_do_by_itself() {
        let method = |methods: Value| auth_method(&json!({ "authMethods": methods })).map(str::to_string);
        assert_eq!(auth_method(&json!({})), None);
        assert_eq!(method(json!([])), None);
        assert_eq!(method(json!([{ "id": "tty", "name": "Log in", "type": "terminal" }])), None);
        assert_eq!(method(json!([{ "id": "key", "name": "API key", "type": "env_var" }])), None);
        assert_eq!(
            method(json!([
                { "id": "tty", "name": "Log in", "type": "terminal" },
                { "id": "key", "name": "API key", "type": "env_var" },
                { "id": "cached_token", "name": "Saved login", "type": "agent" },
                { "id": "other", "name": "Other" }
            ])),
            Some("cached_token".to_string())
        );
        assert_eq!(
            method(json!([{ "id": "cursor_login", "name": "Cursor" }])),
            Some("cursor_login".to_string())
        );
        assert_eq!(method(json!([{ "name": "nameless" }, { "id": "" }])), None);
    }

    #[test]
    fn octets_tool_server_is_handed_over_as_a_stdio_server() {
        let tools = ToolServer {
            command: PathBuf::from("/opt/octet/octet"),
            args: vec!["__mcp".into(), "--thread".into(), "t1".into()],
            config_file: PathBuf::from("/tmp/tools.json"),
        };
        let octet = json!({ "name": "octet", "command": "/opt/octet/octet", "args": ["__mcp", "--thread", "t1"], "env": [] });
        assert_eq!(mcp_servers(&crate::provider::CURSOR, Some(&tools), &[], false), json!([octet.clone()]));
        assert_eq!(mcp_servers(&crate::provider::CURSOR, None, &[], true), json!([]));

        // The user's own follow, started through Octet's launcher; one on
        // the web only for a program that said it can reach those.
        use crate::mcp::testing::{handed, ENV_SECRET, HEADER_SECRET_VALUE};
        let notes = json!({ "name": "notes", "command": "/opt/octet/octet", "env": [],
                            "args": ["__mcp-run", "--home", "/home/me/.octet", "--source", "user", "notes"] });
        let docs = json!({ "type": "http", "name": "docs", "url": "https://example.com/mcp",
                           "headers": [{ "name": "Authorization", "value": HEADER_SECRET_VALUE }] });
        let without = mcp_servers(&crate::provider::CURSOR, Some(&tools), &handed(), false);
        assert_eq!(without, json!([octet.clone(), notes.clone()]));
        assert_eq!(
            mcp_servers(&crate::provider::CURSOR, Some(&tools), &handed(), true),
            json!([octet, notes.clone(), docs])
        );
        // Antigravity gets the 4-hour `timeoutSeconds` on Octet's own tool
        // server only (not on user servers, and not on other ACP programs).
        let agy_octet = json!({
            "name": "octet",
            "command": "/opt/octet/octet",
            "args": ["__mcp", "--thread", "t1"],
            "env": [],
            "timeoutSeconds": 14_400
        });
        assert_eq!(
            mcp_servers(&crate::provider::ANTIGRAVITY, Some(&tools), &[], false),
            json!([agy_octet.clone()])
        );
        assert_eq!(
            mcp_servers(&crate::provider::ANTIGRAVITY, Some(&tools), &handed(), false),
            json!([agy_octet, notes])
        );
        // Nothing of a program's `env` is handed over, and no header to a
        // program that cannot use it.
        let text = without.to_string();
        assert!(
            !text.contains(ENV_SECRET) && !text.contains("TOKEN") && !text.contains("hdr-s3cret"),
            "{text}"
        );
        assert_eq!(
            web_left_out("docs", "Cursor"),
            "The tool server docs is on the web, which Cursor cannot connect to; it carries on without it."
        );
    }

    #[test]
    fn acp_gateway_mode_folds_non_eager_stdio_into_octet_mcp_and_keeps_eager_and_http_direct() {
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

        let rendered = mcp_servers(&crate::provider::CURSOR, None, &handed, true);
        assert_eq!(
            rendered,
            json!([
                {
                    "type": "http",
                    "name": "docs",
                    "url": "https://example.com/mcp",
                    "headers": [{ "name": "Authorization", "value": HEADER_SECRET_VALUE }]
                },
                {
                    "name": "live",
                    "command": "/opt/octet/octet",
                    "args": ["__mcp-run", "--home", "/home/me/.octet", "--source", "user", "live"],
                    "env": []
                },
                {
                    "name": "octet-mcp",
                    "command": "/opt/octet/octet",
                    "args": ["__mcp-gateway", "--home", "/home/me/.octet", "--server", "user:notes"],
                    "env": []
                }
            ])
        );
        let text = rendered.to_string();
        assert!(!text.contains(ENV_SECRET) && !text.contains("LIVE_KEY"), "{text}");
        assert!(!crate::is_own_tool("mcp__octet-mcp__mcp_call"));
        assert!(!crate::is_own_tool("mcp_call (octet-mcp MCP Server)"));
    }

    #[test]
    fn antigravitys_version_plan_and_system_prompt_are_read_as_it_gives_them() {
        assert_eq!(version_of(&json!("1.5.17")), Some((1, 5, 17)));
        assert_eq!(version_of(&json!(" 1.5.0-beta ")), Some((1, 5, 0)));
        assert_eq!(version_of(&json!("1.4.9")), Some((1, 4, 9)));
        assert!(version_of(&json!("1.4.9")).unwrap() < (1, 5, 0));
        for unreadable in [json!("1.5"), json!("v1.5.0"), json!(""), json!(150), Value::Null] {
            assert_eq!(version_of(&unreadable), None, "{unreadable}");
        }

        // 1.5.17's answer to `session/new`: only the plan's name is kept.
        let answer = json!({ "sessionId": "s", "_meta": { "antigravity": { "tier": {
            "name": "Google AI Pro", "id": "g1-pro-tier", "upgradeUri": "https://antigravity.google/g1-upgrade" } } } });
        assert_eq!(plan_of(&answer).as_deref(), Some("Google AI Pro"));
        assert_eq!(plan_of(&json!({ "_meta": { "antigravity": { "tier": { "name": "  " } } } })), None);
        assert_eq!(
            plan_of(&json!({ "_meta": { "antigravity": { "tier": { "name": "x".repeat(81) } } } })),
            None
        );
        assert_eq!(plan_of(&json!({ "_meta": { "antigravity": { "tier": true } } })), None);
        assert_eq!(plan_of(&json!({ "sessionId": "s" })), None);

        assert_eq!(
            system_prompt_meta("Be brief."),
            json!({ "antigravity": { "systemPrompt": { "append": "Be brief." } } })
        );
    }

    #[test]
    fn antigravitys_own_question_in_a_permission_request_is_asked_in_every_mode() {
        let shared = Mutex::new(Shared::default());
        let question = json!({ "sessionId": "s1",
            "toolCall": { "toolCallId": "interaction_9960062f", "title": "How should I mark it?", "rawInput": {} },
            "options": [ { "optionId": "1", "name": "Verified", "kind": "allow_once" },
                         { "optionId": "2", "name": "Needs review", "kind": "reject_once" } ] });
        let agy = |mode| Policy { spec: &crate::provider::ANTIGRAVITY, ..policy(mode, false) };
        // No turn: nobody can answer it.
        assert_eq!(
            selected(decide(&json!(8), &question, &shared, &agy(PermissionMode::FullAuto))),
            "cancelled"
        );
        shared.lock().unwrap().prompt = Some(1);
        for mode in [PermissionMode::FullAuto, PermissionMode::Plan, PermissionMode::Ask] {
            let Decided::Ask(EventKind::QuestionRequest { id, questions }) =
                decide(&json!(8), &question, &shared, &agy(mode))
            else {
                panic!("expected a question")
            };
            assert_eq!(id, "acp-8");
            assert_eq!((questions[0].id.as_str(), questions[0].other), ("interaction_9960062f", false));
        }
        let (rpc_id, asked) = shared.lock().unwrap().asked.remove("acp-8").expect("it waits");
        assert_eq!(rpc_id, json!(8));
        let picked = [QuestionAnswer {
            id: "interaction_9960062f".into(),
            labels: vec!["Needs review".into()],
            text: String::new(),
        }];
        assert_eq!(
            asked.answer(&picked, false),
            json!({ "outcome": { "outcome": "selected", "optionId": "2" } })
        );
        assert_eq!(asked.cancelled(), permission::cancelled());
        assert!(shared.lock().unwrap().approvals.is_empty());
        // Only Antigravity's: another program's request of the same shape is
        // a permission request as before.
        assert_eq!(
            selected(decide(&json!(9), &question, &shared, &policy(PermissionMode::FullAuto, false))),
            "1"
        );
        // While the turn is being stopped: cancelled.
        shared.lock().unwrap().interrupted = true;
        assert_eq!(selected(decide(&json!(10), &question, &shared, &agy(PermissionMode::Ask))), "cancelled");
        assert!(shared.lock().unwrap().asked.is_empty());
    }

    #[test]
    fn a_form_is_asked_only_while_a_turn_runs_and_others_are_declined() {
        let shared = Mutex::new(Shared::default());
        let form = json!({ "sessionId": "s", "mode": "form", "message": "The agent has 1 question.",
                           "requestedSchema": { "type": "object", "properties": {
                               "q1": { "type": "string", "title": "Which?",
                                       "oneOf": [{ "const": "1", "title": "This" }] },
                               "q1_other": { "type": "string", "title": "Other" } } } });
        // No turn: nobody can answer it.
        assert_eq!(ask_form(&json!(3), &form, &shared), Err(json!({ "action": "cancel" })));
        shared.lock().unwrap().prompt = Some(1);
        let Ok(EventKind::QuestionRequest { id, questions }) = ask_form(&json!(3), &form, &shared) else {
            panic!("expected a question")
        };
        assert_eq!((id.as_str(), questions.len()), ("acp-3", 1));
        assert!(shared.lock().unwrap().asked.contains_key("acp-3"));
        let foreign = json!({ "mode": "form", "message": "m", "requestedSchema": { "properties": {
            "token": { "type": "string", "title": "API token" } } } });
        assert_eq!(ask_form(&json!(4), &foreign, &shared), Err(json!({ "action": "decline" })));
        let url =
            json!({ "mode": "url", "url": "https://example.test", "elicitationId": "e", "message": "m" });
        assert_eq!(ask_form(&json!(5), &url, &shared), Err(json!({ "action": "decline" })));
        // Being stopped: cancelled.
        shared.lock().unwrap().interrupted = true;
        assert_eq!(ask_form(&json!(6), &form, &shared), Err(json!({ "action": "cancel" })));
    }

    #[test]
    fn antigravity_inline_media_budget_skips_overflowing_attachments_and_keeps_text() {
        assert_eq!(AGY_INLINE_MEDIA_LIMIT, 24 * 1024 * 1024);
        assert_eq!(AGY_INLINE_RAW_LIMIT, 18 * 1024 * 1024);

        let text = json!({ "type": "text", "text": "hello\nAttached files:\n- big.png" });
        // 100 base64 chars ≈ 75 raw bytes; 120 base64 chars ≈ 90 raw bytes.
        let img1 = json!({ "type": "image", "data": "A".repeat(100), "mimeType": "image/png" });
        let img2 = json!({ "type": "image", "data": "B".repeat(120), "mimeType": "image/png" });
        let small_txt = json!({
            "type": "resource",
            "resource": { "uri": "file:///a.txt", "mimeType": "text/plain", "text": "0123456789" }
        });

        let (kept, skipped) =
            enforce_agy_inline_budget(vec![text.clone(), img1.clone(), img2, small_txt.clone()], 100);
        assert_eq!(skipped, 1);
        assert_eq!(kept.len(), 3);
        assert_eq!(kept[0], text);
        assert_eq!(kept[1], img1);
        assert_eq!(kept[2], small_txt);
    }
}
