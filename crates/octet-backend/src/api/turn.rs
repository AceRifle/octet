//! One turn of the conversation: ask the model, run the tools it calls, ask
//! again, until it has nothing more to do.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use octet_core::event::{tool_summary, ApprovalDecision, ErrorKind, EventKind, StopReason, Usage};
use octet_core::model::{Attachment, AttachmentKind, PermissionMode};
use tokio::sync::oneshot;

use super::mcp::McpClient;
use super::policy::{decide, Access, Reach, Verdict};
use super::search;
use super::session::{Message, Session, ToolCall};
use super::tools::{self, Outcome};
use super::wire::{self, Ask, Failure, Piece, Reply, Stop, ToolDef};
use super::{command, compact, http, models, redact, system_prompt, told_note, told_now, Cancel, Shared};
use crate::provider::{ApiSpec, Wire};
use crate::{BackendOut, McpTransport, OutTx, SessionConfig, TOOL_SERVER};

/// What parts a tool server's name from the name of one of its tools, as
/// the model is told about them: `github__create_issue`.
const SERVER_TOOL: &str = "__";
/// How long a tool server of the user's gets to start.
const SERVER_START: Duration = Duration::from_secs(60);

/// Whether a tool can be offered to a model under this name (the services
/// take letters, digits, `_` and `-`, 64 at most).
fn offerable(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// How often a request is tried before a busy service counts as a failure.
const ATTEMPTS: u32 = 6;
/// The longest wait between two tries.
const LONGEST_WAIT: Duration = Duration::from_secs(30);

/// The first wait between tries (doubled each time). A debug build takes a
/// shorter one from `OCTET_API_RETRY_MS`, so tests need not wait half a minute.
fn retry_unit() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(ms) = std::env::var("OCTET_API_RETRY_MS").ok().and_then(|ms| ms.parse().ok()) {
        return Duration::from_millis(ms);
    }
    Duration::from_secs(1)
}

const DECLINED: &str = "The user declined this. Do not try to do it another way; say what you wanted to do \
    and ask how they would like to go on.";
const INTERRUPTED: &str = "The user stopped the work before this ran.";

/// Why a step did not produce an answer.
enum Halt {
    Interrupted,
    Failed(Failure),
}

pub struct Worker {
    config: SessionConfig,
    spec: &'static ApiSpec,
    out: OutTx,
    shared: Arc<Shared>,
    session: Session,
    /// Octet's tool server, once it has been started.
    server: Option<McpClient>,
    server_tried: bool,
    /// The user's own tool servers that started, by name.
    servers: Vec<(String, McpClient)>,
    servers_tried: bool,
    /// The files attached to messages of this conversation, as the system
    /// names them: the AI may read these without asking, wherever they are.
    attached: HashSet<PathBuf>,
    /// Kinds of action the user allowed for the rest of the session.
    allowed: HashSet<String>,
    /// The service said the conversation is too long for the model.
    too_long: bool,
}

/// What stays the same for every request of a turn.
struct Setup {
    client: reqwest::Client,
    base: String,
    key: String,
    system: String,
    tools: Vec<ToolDef>,
    /// Deferred tools withheld from `tools` for OpenAI-compatible client-side
    /// tool search (`octet_find_tools` / `octet_call_tool`). Empty otherwise.
    deferred_tools: Vec<ToolDef>,
    /// Whether native Anthropic BM25 tool search (`defer_loading`) is active.
    anthropic_tool_search: bool,
    window: Option<u64>,
}

impl Worker {
    pub fn new(
        config: SessionConfig,
        spec: &'static ApiSpec,
        out: OutTx,
        shared: Arc<Shared>,
        session: Session,
    ) -> Self {
        let mut worker = Self {
            config,
            spec,
            out,
            shared,
            session,
            server: None,
            server_tried: false,
            servers: Vec::new(),
            servers_tried: false,
            attached: HashSet::new(),
            allowed: HashSet::new(),
            too_long: false,
        };
        // What was attached before this runner started still counts.
        let earlier: Vec<Attachment> = worker
            .session
            .messages
            .iter()
            .filter_map(|message| match message {
                Message::User { attachments, .. } => Some(attachments.clone()),
                _ => None,
            })
            .flatten()
            .collect();
        worker.note_attached(&earlier);
        worker
    }

    fn note_attached(&mut self, attachments: &[Attachment]) {
        for attachment in attachments {
            if let Ok(real) = attachment.path.canonicalize() {
                self.attached.insert(real);
            }
        }
    }

    /// A message of the user's as it is kept: its text with the list of
    /// the files that go with it, and those files. A picture that cannot
    /// be read now is said so and kept as an ordinary file.
    async fn user_message(&mut self, text: String, attachments: Vec<Attachment>) -> Message {
        let text = crate::with_attached(&text, &attachments);
        let checked = tokio::task::spawn_blocking(move || {
            attachments
                .into_iter()
                .map(|attachment| (crate::picture_problem(&attachment), attachment))
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default();
        let mut kept = Vec::new();
        for (problem, mut attachment) in checked {
            if let Some(why) = problem.filter(|_| attachment.is_image()) {
                self.emit(crate::picture_left_out(&attachment, &why));
                attachment.kind = AttachmentKind::File;
            }
            kept.push(attachment);
        }
        self.note_attached(&kept);
        Message::User { text, attachments: kept }
    }

    fn emit(&self, kind: EventKind) {
        let _ = self.out.send(BackendOut::Event(kind));
    }

    fn key(&self) -> &str {
        self.config.api.as_ref().map(|api| api.key.as_str()).unwrap_or_default()
    }

    /// Tell the user why the turn stops. The key is never part of it.
    fn report(&self, failure: &Failure) {
        let (kind, lasting) = kind_of(failure);
        self.emit(EventKind::Error { message: redact(failure.message(), self.key()), kind, lasting });
    }

    pub async fn close(mut self) {
        if let Some(server) = self.server.take() {
            server.stop().await;
        }
        for (_, server) in std::mem::take(&mut self.servers) {
            server.stop().await;
        }
    }

    /// Run one turn, from the user's message to exactly one `TurnCompleted`.
    pub async fn turn(&mut self, text: String, attachments: Vec<Attachment>, cancel: Cancel) {
        // The day and what the model may do are told in the conversation,
        // once, and again only when they are no longer what it was told.
        let now = told_now(&self.config);
        if self.session.told.as_ref() != Some(&now) {
            self.session.messages.push(Message::user(told_note(&self.config, &now)));
            self.session.told = Some(now);
        }
        let message = self.user_message(text, attachments).await;
        self.session.push(message);
        let mut usage =
            Usage { context_window: models::context_window(&self.config.target.model), ..Usage::default() };
        let stop = match self.work(&cancel, &mut usage).await {
            Ok(()) => StopReason::Completed,
            Err(halt) => {
                let stop = match halt {
                    Halt::Interrupted => StopReason::Interrupted,
                    Halt::Failed(failure) => {
                        self.report(&failure);
                        StopReason::Failed
                    }
                };
                // What was typed meanwhile was not seen by the model; it is
                // part of the conversation all the same.
                let left = {
                    let mut state = self.shared.state();
                    state.running = None;
                    std::mem::take(&mut state.steers)
                };
                for (text, attachments) in left {
                    let message = self.user_message(text, attachments).await;
                    self.session.push(message);
                }
                stop
            }
        };
        self.shared.approvals().clear();
        self.emit(EventKind::TurnCompleted { stop, usage: Some(usage) });
    }

    fn setup(&self) -> Result<Setup, Halt> {
        let name = self.spec.name;
        let Some(access) = self.config.api.as_ref().filter(|api| !api.key.trim().is_empty()) else {
            return Err(Halt::Failed(Failure::Auth(format!(
                "Octet has no API key for this {name} account. Add it again in Octet's accounts (in a \
                 terminal: octet account add {}).",
                self.spec.id
            ))));
        };
        let base = models::base_url(self.spec, access)
            .map_err(|err| Halt::Failed(Failure::Other(err.to_string())))?;
        let client = http::client(&base).map_err(|err| Halt::Failed(Failure::Other(format!("{err:#}"))))?;
        let mut tools = tools::definitions(self.config.read_only, self.config.confine.is_some());
        if let Some(server) = &self.server {
            // Octet's own tools keep their names; one that clashes is left out.
            tools.extend(server.tools.iter().filter(|tool| !tools::is_builtin(&tool.name)).cloned());
        }
        // The user's own tool servers: each tool under its server's name.
        for (name, server) in &self.servers {
            for tool in &server.tools {
                let offered = format!("{name}{SERVER_TOOL}{}", tool.name);
                if offerable(&offered) && !tools.iter().any(|known| known.name == offered) {
                    tools.push(ToolDef { name: offered, ..tool.clone() });
                }
            }
        }
        let mut system = system_prompt(&self.config);
        let (tools, deferred_tools, anthropic_tool_search) = prepare_tools(
            self.spec.wire,
            &self.config.target.model,
            self.config.tool_search_api,
            tools,
            &mut system,
        );
        Ok(Setup {
            client,
            base,
            key: access.key.clone(),
            system,
            tools,
            deferred_tools,
            anthropic_tool_search,
            window: models::context_window(&self.config.target.model),
        })
    }

    /// Start Octet's tool server the first time it is needed. Without it the
    /// model simply has fewer tools.
    async fn start_server(&mut self, cancel: &Cancel) {
        if self.server_tried {
            return;
        }
        let Some(server) = self.config.tools.clone() else { return };
        self.server_tried = true;
        tokio::select! {
            started = McpClient::start(TOOL_SERVER, &server.command, &server.args) => match started {
                Ok(client) => self.server = Some(client),
                Err(err) => eprintln!("Octet's own tools are not available in this session: {err:#}"),
            },
            _ = cancel.cancelled() => self.server_tried = false,
        }
    }

    /// Whether the kept conversation holds a picture that is sent as one.
    fn has_pictures(&self) -> bool {
        self.session.messages.iter().any(|message| match message {
            Message::User { attachments, .. } => attachments.iter().any(Attachment::is_image),
            Message::ToolResult { image, .. } => image.is_some(),
            _ => false,
        })
    }

    /// Turn every picture of the kept conversation into an ordinary
    /// attached file, for a service that does not take them: the later
    /// requests then carry none. `said` is the service's own reason.
    fn drop_pictures(&mut self, said: &str) {
        for message in &mut self.session.messages {
            match message {
                Message::User { attachments, .. } => {
                    for attachment in attachments.iter_mut().filter(|attachment| attachment.is_image()) {
                        attachment.kind = AttachmentKind::File;
                    }
                }
                Message::ToolResult { image, .. } => {
                    *image = None;
                }
                _ => {}
            }
        }
        self.session.save();
        let said = redact(said.trim(), self.key());
        self.emit(EventKind::Info { text: pictures_not_taken(self.spec.name, &said) });
    }

    /// Start the user's own tool servers the first time they are needed.
    /// Octet starts them itself here (for the vendors' programs the vendor
    /// program does). One that does not start is said so in one line, and
    /// the work goes on without it.
    async fn start_user_servers(&mut self, cancel: &Cancel) {
        if self.servers_tried {
            return;
        }
        self.servers_tried = true;
        for server in self.config.mcp_servers.clone() {
            let name = server.name.clone();
            if server.kind() == "http" {
                self.emit(EventKind::Info { text: web_left_out(&name) });
                continue;
            }
            // `${VAR}` in the entry is filled in from Octet's own environment.
            let filled = match server.expanded(&crate::mcp::from_env) {
                Ok(filled) => filled,
                Err(variable) => {
                    self.emit(EventKind::Info { text: crate::mcp::missing_variable(&name, &variable) });
                    continue;
                }
            };
            let McpTransport::Stdio { command, args, env } = &filled.transport else { continue };
            let started = match (!server.eager, self.config.mcp_launcher.as_ref()) {
                (true, Some(launcher)) => {
                    let launcher_args = launcher.args(&server);
                    tokio::select! {
                        started = McpClient::start_for(&name, &launcher.command, &launcher_args, SERVER_START) => started,
                        _ = cancel.cancelled() => return,
                    }
                }
                _ => tokio::select! {
                    started = McpClient::start_user(&name, command, args, env, SERVER_START) => started,
                    _ = cancel.cancelled() => return,
                },
            };
            match started {
                Ok(client) => self.servers.push((name, client)),
                // (The reason never holds a value of the server's `env`.)
                Err(err) => self.emit(EventKind::Info {
                    text: format!("The tool server {name} could not be started: {}", err.root_cause()),
                }),
            }
        }
    }

    /// Which of the user's tool servers a tool name belongs to, and the
    /// tool's own name there.
    fn user_tool(&self, offered: &str) -> Option<(usize, String)> {
        self.servers.iter().enumerate().find_map(|(index, (name, server))| {
            let tool = offered.strip_prefix(name.as_str())?.strip_prefix(SERVER_TOOL)?;
            server.offers(tool).then(|| (index, tool.to_string()))
        })
    }

    /// Carry a verdict out: nothing to do, a refusal, or a question to the
    /// user. `Err` is what the model is told instead of the tool's result.
    async fn permit(&mut self, call: &ToolCall, verdict: Verdict, cancel: &Cancel) -> Result<(), Outcome> {
        match verdict {
            Verdict::Allow => Ok(()),
            Verdict::Refuse(why) => Err(Outcome::error(why)),
            Verdict::Ask(scope) => {
                // "Allow for the session" covers this tool in this scope.
                let kind = format!("{}:{scope}", call.name);
                if self.allowed.contains(&kind) {
                    return Ok(());
                }
                match self.ask_user(call, cancel).await {
                    Some(ApprovalDecision::Allow) => Ok(()),
                    Some(ApprovalDecision::AllowSession) => {
                        self.allowed.insert(kind);
                        Ok(())
                    }
                    Some(ApprovalDecision::Deny) => Err(Outcome::error(DECLINED)),
                    None => Err(Outcome::error(INTERRUPTED)),
                }
            }
        }
    }

    async fn work(&mut self, cancel: &Cancel, usage: &mut Usage) -> Result<(), Halt> {
        self.start_server(cancel).await;
        self.start_user_servers(cancel).await;
        let setup = self.setup()?;
        let mut noticed_busy = false;
        let mut retried_thinking = false;
        let mut shortened = false;
        let mut without_pictures = false;
        let mut without_tool_search = false;
        let mut pause_turns = 0u8;
        loop {
            if cancel.is_cancelled() {
                return Err(Halt::Interrupted);
            }
            // Messages typed while the AI was working go in here: after the
            // results of the tools that were running.
            let steers = std::mem::take(&mut self.shared.state().steers);
            for (text, attachments) in steers {
                let message = self.user_message(text, attachments).await;
                self.session.push(message);
            }
            if self.too_long || compact::is_due(self.session.prompt_tokens, setup.window) {
                let must = std::mem::take(&mut self.too_long);
                if !self.compact(&setup, cancel).await? && must {
                    return Err(Halt::Failed(Failure::TooLong(
                        "The conversation has become too long for this model, and it could not be \
                         shortened. Start a new thread, or use /compact."
                            .into(),
                    )));
                }
            }

            let reply = match self
                .ask(&setup, cancel, &mut noticed_busy, setup.anthropic_tool_search && !without_tool_search)
                .await
            {
                Ok(reply) => reply,
                // Model or proxy rejected native Anthropic `defer_loading`:
                // fall back once to sending all tools upfront.
                Err(Halt::Failed(Failure::Invalid { ref detail, .. }))
                    if setup.anthropic_tool_search
                        && !without_tool_search
                        && looks_like_tool_search_rejection(detail) =>
                {
                    without_tool_search = true;
                    self.emit(EventKind::Info {
                        text: format!(
                            "{} does not support on-demand tool search for this model; loading all tools \
                             upfront instead.",
                            self.spec.name
                        ),
                    });
                    continue;
                }
                // A request the service will not take, in a conversation
                // with pictures: a model that cannot see, a picture too
                // large for it, too many of them. They stay in the kept
                // conversation, so every later message would fail too.
                // Go on without them, once.
                Err(Halt::Failed(failure @ (Failure::Invalid { .. } | Failure::TooLong(_))))
                    if !without_pictures && self.has_pictures() =>
                {
                    without_pictures = true;
                    let said = match &failure {
                        Failure::Invalid { detail, .. } => detail.as_str(),
                        _ => "",
                    };
                    self.drop_pictures(said);
                    continue;
                }
                Err(Halt::Failed(Failure::TooLong(_))) if !shortened && self.session.messages.len() > 1 => {
                    // Shorten the conversation and try once more.
                    shortened = true;
                    self.too_long = true;
                    self.session.prompt_tokens = 0;
                    continue;
                }
                Err(Halt::Failed(Failure::StaleThinking(_))) if !retried_thinking => {
                    retried_thinking = true;
                    compact::strip_thinking(&mut self.session.messages);
                    self.session.save();
                    continue;
                }
                Err(halt) => return Err(halt),
            };
            usage.input_tokens += reply.prompt_tokens;
            usage.output_tokens += reply.output_tokens;
            if let Some(cost) = reply.cost_usd {
                usage.cost_usd = Some(usage.cost_usd.unwrap_or(0.0) + cost);
            }
            if reply.prompt_tokens > 0 {
                usage.context_used = Some(reply.prompt_tokens);
            }
            self.session.prompt_tokens = reply.prompt_tokens;

            if !reply.thinking.trim().is_empty() {
                self.emit(EventKind::Reasoning { text: reply.thinking.clone() });
            }
            if !reply.text.trim().is_empty() {
                self.emit(EventKind::AssistantMessage { text: reply.text.clone() });
            }
            let calls = reply.calls.clone();
            self.session.push(Message::Assistant { text: reply.text, calls: reply.calls, raw: reply.raw });

            if reply.stop == Stop::Refused {
                return Err(Halt::Failed(Failure::Other(format!(
                    "{} declined to answer this request.",
                    self.spec.name
                ))));
            }
            if reply.stop == Stop::PauseTurn && calls.is_empty() && pause_turns < 4 {
                pause_turns += 1;
                continue;
            }
            if calls.is_empty() {
                if reply.stop == Stop::Length {
                    self.emit(EventKind::Info {
                        text: "The answer was cut short: it reached the longest a single reply can be."
                            .into(),
                    });
                }
                // The turn ends here, unless something was typed just now.
                let mut state = self.shared.state();
                if state.steers.is_empty() {
                    state.running = None;
                    return Ok(());
                }
                continue;
            }

            // One call after another, in the order the model made them.
            for call in &calls {
                let outcome = if cancel.is_cancelled() {
                    Outcome::error(INTERRUPTED)
                } else {
                    self.emit(EventKind::ToolCall {
                        id: call.id.clone(),
                        name: call.name.clone(),
                        input: call.input.clone(),
                    });
                    let outcome = self.run_tool(call, &setup.deferred_tools, cancel).await;
                    self.emit(EventKind::ToolResult {
                        id: call.id.clone(),
                        output: outcome.output.clone(),
                        is_error: outcome.is_error,
                    });
                    outcome
                };
                // Keep at most the 2 newest tool-result images in live context
                // so multi-step Computer Use turns stay fast and token-efficient.
                if outcome.image.is_some() {
                    let mut kept = 0usize;
                    for prev in self.session.messages.iter_mut().rev() {
                        if let Message::ToolResult { image, .. } = prev {
                            if image.is_some() {
                                kept += 1;
                                if kept >= 2 {
                                    *image = None;
                                }
                            }
                        }
                    }
                }
                self.session.push(Message::ToolResult {
                    id: call.id.clone(),
                    name: call.name.clone(),
                    output: outcome.output,
                    is_error: outcome.is_error,
                    image: outcome.image,
                });
            }
        }
    }

    /// One request to the model, tried again while the service is busy.
    async fn ask(
        &mut self,
        setup: &Setup,
        cancel: &Cancel,
        noticed_busy: &mut bool,
        anthropic_tool_search: bool,
    ) -> Result<Reply, Halt> {
        let name = self.spec.name;
        for attempt in 1..=ATTEMPTS {
            let ask = Ask {
                model: &self.config.target.model,
                effort: self.config.target.effort.as_deref(),
                system: &setup.system,
                messages: &self.session.messages,
                tools: &setup.tools,
                anthropic_tool_search,
            };
            let outgoing = wire::outgoing(self.spec.wire, &setup.base, &setup.key, &ask);
            let mut said = String::new();
            let out = self.out.clone();
            let answer = tokio::select! {
                answer = http::stream(&setup.client, self.spec.wire, name, outgoing, |piece| {
                    let _ = out.send(BackendOut::Event(match piece {
                        Piece::Text(text) => {
                            said.push_str(&text);
                            EventKind::AssistantDelta { text }
                        }
                        Piece::Thinking(text) => EventKind::ReasoningDelta { text },
                    }));
                }) => Some(answer),
                _ = cancel.cancelled() => None,
            };
            let failure = match answer {
                Some(Ok(reply)) => return Ok(reply),
                None => {
                    // What was already shown of the answer is kept.
                    if !said.trim().is_empty() {
                        self.emit(EventKind::AssistantMessage { text: said.clone() });
                        self.session.push(Message::Assistant { text: said, calls: Vec::new(), raw: None });
                    }
                    return Err(Halt::Interrupted);
                }
                Some(Err(failure)) => failure,
            };
            let Failure::Busy { message, after, offline } = failure else {
                return Err(Halt::Failed(failure));
            };
            if attempt == ATTEMPTS {
                return Err(Halt::Failed(given_up(message, offline)));
            }
            if !*noticed_busy {
                // Shown while it lasts, not kept in the conversation.
                *noticed_busy = true;
                let _ = self.out.send(BackendOut::Notice(EventKind::Info {
                    text: format!("{name} is busy. Octet is trying again…"),
                }));
            }
            // 1, 2, 4, 8, 16 seconds, or what the service asked for.
            let wait = after.unwrap_or(retry_unit() * (1 << (attempt - 1))).min(LONGEST_WAIT);
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = cancel.cancelled() => return Err(Halt::Interrupted),
            }
        }
        Err(Halt::Interrupted)
    }

    /// Compact the conversation on demand (`/compact`): summarise the earlier
    /// part of the session in place and end with `TurnCompleted`.
    pub async fn compact_now(&mut self, cancel: Cancel) {
        let stop = match self.setup() {
            Ok(setup) => match self.compact_messages(&setup, &cancel, true).await {
                Ok(true) => StopReason::Completed,
                Ok(false) => {
                    self.emit(EventKind::Info {
                        text: "Could not summarise the conversation; nothing was changed.".into(),
                    });
                    StopReason::Failed
                }
                Err(Halt::Interrupted) => StopReason::Interrupted,
                Err(Halt::Failed(failure)) => {
                    self.report(&failure);
                    StopReason::Failed
                }
            },
            Err(Halt::Interrupted) => StopReason::Interrupted,
            Err(Halt::Failed(failure)) => {
                self.report(&failure);
                StopReason::Failed
            }
        };
        self.shared.state().running = None;
        self.shared.approvals().clear();
        let usage = (stop == StopReason::Completed).then(|| Usage {
            context_window: models::context_window(&self.config.target.model),
            ..Usage::default()
        });
        self.emit(EventKind::TurnCompleted { stop, usage });
    }

    /// Replace the older part of the conversation by a summary. `false`
    /// when there was nothing to summarise or the summary could not be made.
    async fn compact(&mut self, setup: &Setup, cancel: &Cancel) -> Result<bool, Halt> {
        self.compact_messages(setup, cancel, false).await
    }

    async fn compact_messages(&mut self, setup: &Setup, cancel: &Cancel, manual: bool) -> Result<bool, Halt> {
        let cut = if manual {
            compact::cut_point_manual(&self.session.messages)
        } else {
            compact::cut_point(&self.session.messages)
        };
        let Some(cut) = cut else { return Ok(false) };
        let transcript = compact::transcript(&self.session.messages[..cut]);
        if transcript.trim().is_empty() {
            return Ok(false);
        }
        let request = [Message::user(compact::request(&transcript))];
        let asked = super::ask_plainly(
            self.spec,
            &setup.client,
            &setup.base,
            &setup.key,
            &self.config.target.model,
            compact::SYSTEM,
            &request,
        );
        let answer = tokio::select! {
            answer = asked => answer,
            _ = cancel.cancelled() => return Err(Halt::Interrupted),
        };
        let summary = match answer {
            Ok(reply) if !reply.text.trim().is_empty() => reply.text,
            Ok(_) => return Ok(false),
            Err(failure @ (Failure::Auth(_) | Failure::Limit(_))) => return Err(Halt::Failed(failure)),
            Err(failure) => {
                eprintln!(
                    "the conversation could not be summarised: {}",
                    redact(failure.message(), &setup.key)
                );
                return Ok(false);
            }
        };
        let clean = summary.trim().to_string();
        self.session.messages = compact::apply(&self.session.messages, cut, &clean);
        self.session.prompt_tokens = 0;
        // What the model had been told may have gone with the older part:
        // it is told again at the next message.
        self.session.told = None;
        self.session.save();
        self.emit(EventKind::Compacted { summary: clean });
        self.emit(EventKind::Info {
            text: if manual { octet_core::event::COMPACTED_TEXT } else { compact::NOTICE }.into(),
        });
        Ok(true)
    }

    /// The walls for a command of this session, where the computer can put
    /// them up: the working folder (and where git keeps the repository) may
    /// be changed, or nothing at all while the session may only look.
    fn held(&self) -> Option<command::Held> {
        let confine = self.config.confine.as_ref()?;
        let looking = self.config.read_only || self.config.permission == PermissionMode::Plan;
        Some(confine.held(&self.config.cwd, looking))
    }

    /// Ask the user about one tool call and wait for the answer. `None`
    /// when the turn was stopped meanwhile.
    async fn ask_user(&mut self, call: &ToolCall, cancel: &Cancel) -> Option<ApprovalDecision> {
        let id = format!("approval-{}", octet_core::new_id());
        let (answer, waiting) = oneshot::channel();
        self.shared.approvals().insert(id.clone(), answer);
        let mut summary = tool_summary(&call.name, &call.input);
        // What the user says yes to: a command that is not held to the project.
        if call.name == tools::RUN_COMMAND && self.config.confine.is_some() && tools::wants_out(&call.input) {
            summary.push_str(LET_OUT_NOTE);
        }
        self.emit(EventKind::ApprovalRequest {
            id: id.clone(),
            tool: call.name.clone(),
            summary,
            detail: call.input.clone(),
        });
        let decision = tokio::select! {
            decision = waiting => decision.ok(),
            _ = cancel.cancelled() => None,
        };
        self.shared.approvals().remove(&id);
        decision
    }

    async fn run_tool(&mut self, call: &ToolCall, deferred_tools: &[ToolDef], cancel: &Cancel) -> Outcome {
        if call.name == search::FIND_TOOLS {
            let query = call.input.get("query").and_then(serde_json::Value::as_str).unwrap_or_default();
            let limit = call
                .input
                .get("limit")
                .and_then(serde_json::Value::as_u64)
                .map(|n| n as usize)
                .unwrap_or(search::DEFAULT_LIMIT);
            return Outcome::ok(search::format_search_result(deferred_tools, query, limit));
        }
        if call.name == search::CALL_TOOL {
            let (target_name, arguments) = match parse_call_tool(&call.input, deferred_tools) {
                Ok(parsed) => parsed,
                Err(problem) => return Outcome::error(problem),
            };
            let inner = ToolCall { id: call.id.clone(), name: target_name, input: arguments, extra: None };
            return self.run_inner_tool(&inner, cancel).await;
        }
        self.run_inner_tool(call, cancel).await
    }

    async fn run_inner_tool(&mut self, call: &ToolCall, cancel: &Cancel) -> Outcome {
        if !tools::is_builtin(&call.name) {
            // A tool of one of the user's own servers does whatever that
            // server does, so it is treated as a command is: asked about
            // except in full auto, and not for a session that only looks.
            if let Some((index, tool)) = self.user_tool(&call.name) {
                let verdict = decide(
                    self.config.permission,
                    self.config.read_only,
                    Access::Command { harmless: false, reach: Reach::Open },
                );
                if let Err(refused) = self.permit(call, verdict, cancel).await {
                    return refused;
                }
                return self.servers[index].1.call(&tool, &call.input, cancel).await;
            }
            // Octet's own tool server: nothing there needs a yes (loading a
            // skill only reads text; a sub-agent asks for its own permissions;
            // the browser tools ask through Octet, and may wait for the user
            // for as long as the turn lasts).
            return match self.server.as_mut().filter(|server| server.offers(&call.name)) {
                Some(server) => server.call(&call.name, &call.input, cancel).await,
                None => Outcome::error(format!("There is no tool called `{}`.", call.name)),
            };
        }
        let cwd = self.config.cwd.clone();
        let held = self.config.confine.is_some();
        let (access, place) =
            match tools::access(&cwd, &self.config.extra_dirs, &call.name, &call.input, held) {
                Ok(found) => found,
                Err(problem) => return Outcome::error(problem),
            };
        // A file the user attached may be read wherever it is, unasked.
        let access = match access {
            Access::Read { inside: false }
                if place.as_ref().is_some_and(|place| self.attached.contains(&place.path)) =>
            {
                Access::Read { inside: true }
            }
            other => other,
        };
        // The guard against catastrophic commands, before anything else
        // decides about a command (it is on unless switched off).
        if place.is_none() && matches!(access, Access::Command { .. }) {
            let command = call.input.get("command").and_then(serde_json::Value::as_str).unwrap_or_default();
            if let Some(refusal) = crate::guard_refusal(self.config.guard.as_ref(), command, Some(&cwd)) {
                return Outcome::error(refusal);
            }
        }
        let verdict = decide(self.config.permission, self.config.read_only, access);
        if let Err(refused) = self.permit(call, verdict, cancel).await {
            return refused;
        }
        match place {
            None => {
                let held = match access {
                    Access::Command { reach: Reach::Held, .. } => self.held(),
                    _ => None,
                };
                command::run(&cwd, &call.input, cancel, held.as_ref()).await
            }
            Some(place) => {
                let (name, input) = (call.name.clone(), call.input.clone());
                tokio::task::spawn_blocking(move || tools::run(&cwd, &name, &input, &place))
                    .await
                    .unwrap_or_else(|err| Outcome::error(format!("The tool stopped unexpectedly: {err}")))
            }
        }
    }
}

/// Added to what the user is asked about a command that wants out.
const LET_OUT_NOTE: &str = "  — not held to the project: it may change files anywhere";

/// The line for a tool server on the web, which Octet's own agent cannot
/// reach yet.
/// How a failure is reported, and whether it is a limit that does not pass
/// with time (no credit or quota left on a key).
fn kind_of(failure: &Failure) -> (ErrorKind, bool) {
    match failure {
        Failure::Auth(_) => (ErrorKind::Auth, false),
        Failure::Limit(_) => (ErrorKind::Limit, true),
        Failure::Overloaded(_) => (ErrorKind::Overloaded, false),
        Failure::Offline(_) => (ErrorKind::Offline, false),
        _ => (ErrorKind::Backend, false),
    }
}

/// A service still busy (or unreachable) after all of Octet's own tries.
fn given_up(message: String, offline: bool) -> Failure {
    let message = format!("{message} Octet tried {ATTEMPTS} times.");
    if offline {
        Failure::Offline(message)
    } else {
        Failure::Overloaded(message)
    }
}

fn web_left_out(server: &str) -> String {
    format!(
        "The tool server {server} is on the web. Octet's own agent cannot connect to those yet, so it carries \
         on without it."
    )
}

/// The line for a service that refused a request with pictures in it.
/// `said` is the service's own reason, when it gave one.
fn pictures_not_taken(service: &str, said: &str) -> String {
    let said = if said.is_empty() { String::new() } else { format!(" ({service} said: {said})") };
    format!(
        "{service} did not take the pictures in this conversation{said}. Octet carries on without them; the AI \
         can still open the files from the paths in the messages."
    )
}

/// Partition or mark tools according to `Settings::tool_search_api`.
/// Returns `(advertised_tools, deferred_catalog_for_openai, anthropic_tool_search)`.
fn prepare_tools(
    wire: Wire,
    model: &str,
    tool_search_api: bool,
    mut tools: Vec<ToolDef>,
    system: &mut String,
) -> (Vec<ToolDef>, Vec<ToolDef>, bool) {
    if !tool_search_api {
        return (tools, Vec::new(), false);
    }
    match wire {
        Wire::Anthropic => {
            if !models::supports_anthropic_tool_search(model) {
                return (tools, Vec::new(), false);
            }
            for tool in &mut tools {
                tool.deferred = !search::is_core_tool(&tool.name);
            }
            let active = tools.iter().any(|tool| tool.deferred);
            (tools, Vec::new(), active)
        }
        Wire::OpenAi => {
            let (mut core, deferred): (Vec<ToolDef>, Vec<ToolDef>) =
                tools.into_iter().partition(|tool| search::is_core_tool(&tool.name));
            if deferred.is_empty() {
                return (core, Vec::new(), false);
            }
            core.extend(search::meta_tool_defs(&deferred));
            if let Some(hint) = search::system_hint(&deferred) {
                if !system.is_empty() {
                    system.push_str("\n\n");
                }
                system.push_str(&hint);
            }
            (core, deferred, false)
        }
    }
}

/// Whether an HTTP 400/422 error detail looks like a rejection of Anthropic's
/// native `defer_loading` / tool-search fields.
fn looks_like_tool_search_rejection(detail: &str) -> bool {
    let lower = detail.to_ascii_lowercase();
    ["defer_loading", "tool_search", "tool_reference", "advanced-tool-use"]
        .iter()
        .any(|needle| lower.contains(needle))
}

/// Validate and unwrap an `octet_call_tool` invocation into `(target_name, arguments)`.
fn parse_call_tool(
    input: &serde_json::Value,
    deferred_tools: &[ToolDef],
) -> Result<(String, serde_json::Value), String> {
    let name = input
        .get("name")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| "Give `name`: the exact tool name from `octet_find_tools`.".to_string())?;
    let arguments = match input.get("arguments") {
        None | Some(serde_json::Value::Null) => serde_json::json!({}),
        Some(value @ serde_json::Value::Object(_)) => value.clone(),
        Some(_) => return Err("`arguments` must be a JSON object.".into()),
    };
    if search::is_meta_tool(name) || !deferred_tools.iter().any(|tool| tool.name == name) {
        return Err(format!(
            "There is no deferred tool called `{name}`. Use `{}` first to find available tools.",
            search::FIND_TOOLS
        ));
    }
    Ok((name.to_string(), arguments))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_tool(name: &str) -> ToolDef {
        ToolDef {
            name: name.into(),
            description: format!("Description for {name}"),
            schema: json!({ "type": "object", "properties": {} }),
            deferred: false,
        }
    }

    #[test]
    fn tool_search_rejection_detector_matches_expected_phrases() {
        assert!(looks_like_tool_search_rejection("tools.1.defer_loading: Extra inputs are not permitted"));
        assert!(looks_like_tool_search_rejection("Unknown tool type: tool_search_tool_bm25_20251119"));
        assert!(looks_like_tool_search_rejection("Unsupported block type tool_reference"));
        assert!(looks_like_tool_search_rejection("Beta header advanced-tool-use is required"));
        assert!(!looks_like_tool_search_rejection("this model does not support image input"));
        assert!(!looks_like_tool_search_rejection("invalid_request_error"));
    }

    #[test]
    fn prepare_tools_handles_anthropic_and_openai_modes() {
        let base_tools = vec![
            sample_tool("read_file"),
            sample_tool(crate::SKILL_TOOL),
            sample_tool(crate::ASK_TOOL),
            sample_tool(crate::NOTIFY_USER_TOOL),
            sample_tool("browser_open"),
            sample_tool("notes__echo"),
        ];

        // Off by default: untouched.
        let mut sys = "Base".to_string();
        let (tools, deferred, active) =
            prepare_tools(Wire::Anthropic, "claude-opus-5-5", false, base_tools.clone(), &mut sys);
        assert_eq!(tools.len(), 6);
        assert!(tools.iter().all(|t| !t.deferred));
        assert!(deferred.is_empty());
        assert!(!active);
        assert_eq!(sys, "Base");

        // Anthropic on supported model: keeps all tools, marks only non-core deferred.
        let mut sys = "Base".to_string();
        let (tools, deferred, active) =
            prepare_tools(Wire::Anthropic, "claude-opus-5-5", true, base_tools.clone(), &mut sys);
        assert!(active);
        assert!(deferred.is_empty());
        assert_eq!(sys, "Base");
        let deferred_names: Vec<&str> =
            tools.iter().filter(|t| t.deferred).map(|t| t.name.as_str()).collect();
        assert_eq!(deferred_names, ["browser_open", "notes__echo"]);

        // Anthropic on older model: leaves everything non-deferred.
        let mut sys = "Base".to_string();
        let (tools, deferred, active) =
            prepare_tools(Wire::Anthropic, "claude-3-7-sonnet-latest", true, base_tools.clone(), &mut sys);
        assert!(!active);
        assert!(deferred.is_empty());
        assert!(tools.iter().all(|t| !t.deferred));

        // OpenAI-compatible: keeps core + meta-tools, moves non-core to deferred_tools, appends hint.
        let mut sys = "Base".to_string();
        let (tools, deferred, active) =
            prepare_tools(Wire::OpenAi, "gpt-5", true, base_tools.clone(), &mut sys);
        assert!(!active);
        let advertised: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            advertised,
            ["read_file", "skill", "ask", "notify_user", search::FIND_TOOLS, search::CALL_TOOL]
        );
        let deferred_names: Vec<&str> = deferred.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(deferred_names, ["browser_open", "notes__echo"]);
        assert!(sys.contains("browser, notes"), "{sys}");
        assert!(sys.contains(search::FIND_TOOLS), "{sys}");
    }

    #[test]
    fn parse_call_tool_validates_name_arguments_and_membership() {
        let deferred = vec![sample_tool("notes__echo"), sample_tool("browser_open")];

        let (name, args) =
            parse_call_tool(&json!({ "name": "notes__echo", "arguments": { "text": "hi" } }), &deferred)
                .unwrap();
        assert_eq!(name, "notes__echo");
        assert_eq!(args, json!({ "text": "hi" }));

        let (name, args) = parse_call_tool(&json!({ "name": "browser_open" }), &deferred).unwrap();
        assert_eq!(name, "browser_open");
        assert_eq!(args, json!({}));

        let (_, args) =
            parse_call_tool(&json!({ "name": "browser_open", "arguments": null }), &deferred).unwrap();
        assert_eq!(args, json!({}));

        assert!(parse_call_tool(&json!({}), &deferred).unwrap_err().contains("Give `name`"));
        assert!(parse_call_tool(&json!({ "name": "   " }), &deferred).unwrap_err().contains("Give `name`"));
        assert!(parse_call_tool(&json!({ "name": "notes__echo", "arguments": "nope" }), &deferred)
            .unwrap_err()
            .contains("JSON object"));
        assert!(parse_call_tool(&json!({ "name": "read_file" }), &deferred)
            .unwrap_err()
            .contains("no deferred tool called `read_file`"));
        assert!(parse_call_tool(&json!({ "name": search::CALL_TOOL }), &deferred)
            .unwrap_err()
            .contains("no deferred tool"));
    }

    #[test]
    fn a_service_still_busy_after_the_tries_is_overloaded_or_offline() {
        let busy = given_up("Anthropic API is busy or not answering right now.".into(), false);
        assert_eq!(
            busy,
            Failure::Overloaded(
                "Anthropic API is busy or not answering right now. Octet tried 6 times.".into()
            )
        );
        assert_eq!(kind_of(&busy), (ErrorKind::Overloaded, false));
        let away =
            given_up("Octet could not reach Anthropic API: the connection could not be made.".into(), true);
        assert_eq!(kind_of(&away), (ErrorKind::Offline, false));
        // No credit left on a key is never waited for.
        assert_eq!(kind_of(&Failure::Limit("no credit".into())), (ErrorKind::Limit, true));
        assert_eq!(kind_of(&Failure::Auth("bad key".into())), (ErrorKind::Auth, false));
        assert_eq!(kind_of(&Failure::Other("odd".into())), (ErrorKind::Backend, false));
    }

    #[test]
    fn the_lines_about_what_is_left_out_read_as_sentences() {
        assert_eq!(
            web_left_out("docs"),
            "The tool server docs is on the web. Octet's own agent cannot connect to those yet, so it carries on \
             without it."
        );
        assert_eq!(
            pictures_not_taken("Moonshot", "this model does not support image input"),
            "Moonshot did not take the pictures in this conversation (Moonshot said: this model does not \
             support image input). Octet carries on without them; the AI can still open the files from the \
             paths in the messages."
        );
        assert_eq!(
            pictures_not_taken("Claude API", ""),
            "Claude API did not take the pictures in this conversation. Octet carries on without them; the AI \
             can still open the files from the paths in the messages."
        );
    }
}
