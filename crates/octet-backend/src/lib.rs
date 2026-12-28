//! Backends: the things that actually run a model.
//!
//! Each vendor CLI is wrapped in an adapter that translates its own protocol
//! into Octet's canonical events (`octet_core::event`). For API keys there
//! is no vendor program: `api` is Octet's own agent loop behind the same
//! interface. Everything above this crate is vendor-neutral.

pub mod acp;
pub mod agy_status;
pub mod antigravity;
pub mod api;
pub mod catalog;
pub mod claude;
pub mod codex;
pub mod codex_store;
pub mod mcp;
pub mod one_answer;
pub mod pi;
pub mod process;
pub mod provider;
mod rpc;
pub mod upkeep;
pub mod usage_check;

use std::path::{Path, PathBuf};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use octet_core::event::{ApprovalDecision, EventKind, QuestionAnswer};
use octet_core::model::{
    attached_block, Attachment, PermissionMode, Target, MAX_IMAGE_BYTES, MAX_SHOWN_PICTURE_BYTES,
};
use tokio::sync::mpsc;

pub use mcp::{McpLauncher, McpServer, McpSource, McpTransport};

/// Whether this computer can hold the commands of Octet's own agent to the
/// project. `Err` is a sentence for the user saying why not.
pub fn can_confine() -> Result<(), String> {
    octet_sandbox::available()
}

/// How the commands of Octet's own agent are held to the project: started
/// through Octet itself (`octet __confined …`), which puts the walls up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Confine {
    /// The `octet` program.
    pub launcher: PathBuf,
    /// Folders besides the working folder that a command may change: where
    /// git keeps the repository, when that is not inside the working folder.
    pub also_writable: Vec<PathBuf>,
    /// A folder for the temporary files of the thread's commands.
    pub scratch: PathBuf,
}

impl Confine {
    /// The walls for the commands of a thread that works in `cwd`, built
    /// the one way both their users build them: the runner for the commands
    /// of Octet's own agent, and the engine for a command with secrets.
    /// `launcher` is Octet's own program, `scratch` the thread's folder for
    /// temporary files (`<home>/sandbox/<thread>`), and `git_dir` finds
    /// where git keeps the repository (`octet_workspace::git_dir`), which a
    /// command may change too when it is outside `cwd`. Made ready; `Err`
    /// is why this computer cannot hold them, as part of a sentence.
    /// Blocking (it can take a moment the first time).
    pub fn build(
        launcher: PathBuf,
        scratch: PathBuf,
        cwd: &Path,
        git_dir: impl FnOnce(&Path) -> Option<PathBuf>,
    ) -> Result<Confine, String> {
        can_confine()?;
        // A command also has to reach where git keeps the repository, to
        // commit: for a thread's own copy that is in the project it was
        // copied from, and for a folder inside a repository it is above it.
        let real = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
        let git_dir = git_dir(cwd).filter(|dir| !dir.starts_with(&real));
        let confine = Confine { launcher, also_writable: git_dir.into_iter().collect(), scratch };
        confine.prepare(cwd).map(|()| confine)
    }

    /// How a command that runs in `cwd` is held: it may change `cwd` (and
    /// where git keeps the repository), or nothing at all while the thread
    /// may only look (`looking`).
    pub fn held(&self, cwd: &Path, looking: bool) -> api::command::Held {
        let mut writable = Vec::new();
        if !looking {
            writable.push(cwd.to_path_buf());
            writable.extend(self.also_writable.iter().filter(|folder| folder.is_dir()).cloned());
        }
        api::command::Held {
            launcher: self.launcher.clone(),
            walls: octet_sandbox::Walls { writable, scratch: self.scratch.clone() },
        }
    }

    /// Make ready for the commands of a session that works in `cwd`, and
    /// find out whether they can be held there at all. `Err` is why not, as
    /// part of a sentence. Blocking (it can take a moment the first time).
    pub fn prepare(&self, cwd: &std::path::Path) -> Result<(), String> {
        let mut writable = vec![cwd.to_path_buf()];
        writable.extend(self.also_writable.iter().filter(|folder| folder.is_dir()).cloned());
        octet_sandbox::prepare(&octet_sandbox::Walls { writable, scratch: self.scratch.clone() })
    }
}

/// Everything needed to start (or resume) a vendor session.
#[derive(Clone, Debug)]
pub struct SessionConfig {
    pub cwd: PathBuf,
    pub target: Target,
    pub permission: PermissionMode,
    /// Vendor session id to continue, if this conversation already has one
    /// with this provider and account.
    pub resume: Option<String>,
    /// The account's private profile folder. `None` uses the CLI's own default.
    pub profile_dir: Option<PathBuf>,
    /// The AI may look but not change files.
    pub read_only: bool,
    /// Octet's own tools, offered to the AI when set.
    pub tools: Option<ToolServer>,
    /// For an API-key account: the key and where to send requests.
    pub api: Option<ApiAccess>,
    /// The thread's own folder under Octet's home, for what a backend has
    /// to keep between runs (the API backend keeps its conversations there).
    pub state_dir: PathBuf,
    /// Where a program that needs a folder of its own for temporary files
    /// (`ProviderSpec::own_temp`) gets one for each start, under Octet's
    /// home (`Paths::program_temp_dir`). `None`: the system's own.
    pub temp_root: Option<PathBuf>,
    /// The user's and the project's own tool servers that are switched on
    /// (and, for a project's, allowed). They may hold secrets.
    pub mcp_servers: Vec<McpServer>,
    /// How a vendor's program starts those of them that are programs.
    pub mcp_launcher: Option<McpLauncher>,
    /// For Octet's own agent: how its commands are held to the project.
    /// `None` where the computer cannot do that; the commands then run with
    /// the user's own rights, and the AI is not told otherwise.
    pub confine: Option<Confine>,
    /// The guard against catastrophic commands (`octet_core::guard`): how a
    /// vendor's program asks it (the hook) and where its switch is. `None`:
    /// no hook can be installed (Octet's own loop and the ACP programs then
    /// check with the guard on).
    pub guard: Option<Guard>,
    /// Continue `resume` as a conversation of its own (Claude Code's
    /// `--fork-session`), cut after one of its answers when `at` is set:
    /// going back, or a fork, inside the program's own conversation. Other
    /// programs leave it alone (the runner gives it only to Claude Code).
    pub fork: Option<SessionFork>,
    /// The program's id of the last answer in `resume` (or, with `fork`,
    /// the answer it is cut after), when Octet knows it: where the first
    /// message of this start stands in that conversation.
    pub last_answer: Option<String>,
    /// Octet's standing instructions for the thread (working rules, project
    /// notes, skills), as they are when the program starts. A program that
    /// takes them as part of its system prompt gets them so
    /// ([`Backend::takes_instructions`]); for every other one the runner
    /// puts them in front of the first message.
    pub instructions: Option<String>,
    /// Extra folders linked to the thread or its project as read context.
    pub extra_dirs: Vec<PathBuf>,
    /// Omit `CLAUDE_CODE_ENTRYPOINT` when starting Claude Code.
    pub omit_entrypoint: bool,
    /// Effective auto-compact fullness percentage (`50..=95`) for this
    /// provider, used by Claude Code to sync `CLAUDE_CODE_AUTO_COMPACT_WINDOW`.
    pub auto_compact_percent: Option<u8>,
    /// Interrupt running tools immediately when steering a Claude Code turn.
    pub fast_steer: bool,
    /// On-demand tool loading for API-key accounts (`Settings::tool_search_api`).
    pub tool_search_api: bool,
    /// Immediate MCP tool search in Claude Code (`Settings::claude_tool_search`).
    pub claude_tool_search: bool,
    /// On-demand tool gateway for Codex and ACP CLIs (`Settings::mcp_tool_gateway`).
    pub mcp_tool_gateway: bool,
}

/// A conversation of the program's own, picked up as a new one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionFork {
    /// The id the new conversation is to have (a UUID Octet chose); the
    /// program has taken the fork only when it names this one.
    pub session_id: String,
    /// The answer to cut after (`--resume-session-at`); `None`: all of it.
    pub at: Option<String>,
}

/// How the guard against catastrophic commands is reached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Guard {
    /// Octet's own program, which a vendor's hook runs as `octet __guard`.
    pub program: PathBuf,
    /// The file that is there while the guard is off
    /// (`Paths::guard_off_file`).
    pub switch: PathBuf,
}

impl Guard {
    /// Whether the guard is on right now (looked up each time: the switch
    /// takes effect on the next command).
    pub fn on(guard: Option<&Guard>) -> bool {
        guard.is_none_or(|guard| octet_core::guard::is_on(&guard.switch))
    }
}

/// Check a command with the guard, when it is on: `Some(reason)` when it
/// is one of the list's.
pub fn guard_reason(guard: Option<&Guard>, command: &str, cwd: Option<&Path>) -> Option<String> {
    if !Guard::on(guard) {
        return None;
    }
    let home = octet_core::paths::user_home();
    // Octet's own keys folder: beside the switch, in Octet's home.
    let keys = guard.and_then(|guard| guard.switch.parent()).map(|octet| octet.join("keys"));
    let context = octet_core::guard::Context { cwd, home: home.as_deref(), octet_keys: keys.as_deref() };
    octet_core::guard::check(command, &context)
}

/// [`guard_reason`] as the whole text that goes back to the AI.
pub fn guard_refusal(guard: Option<&Guard>, command: &str, cwd: Option<&Path>) -> Option<String> {
    guard_reason(guard, command, cwd).map(|reason| octet_core::guard::refusal(&reason))
}

/// What it takes to reach a service with an API key. The key is a secret:
/// it is never logged, never put in an event and never in an error text.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiAccess {
    pub key: String,
    /// The service's address, when it is not the provider's usual one.
    pub base_url: Option<String>,
}

impl std::fmt::Debug for ApiAccess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApiAccess").field("key", &"[hidden]").field("base_url", &self.base_url).finish()
    }
}

/// The name Octet's tool server goes by in every vendor CLI.
pub const TOOL_SERVER: &str = "octet";
/// The tool that searches Octet's own deferred tools (`octet __mcp --deferred`).
pub const TOOL_SEARCH_TOOL: &str = "tool_search";
/// The tool that invokes one of Octet's own deferred tools (`octet __mcp --deferred`).
pub const TOOL_CALL_TOOL: &str = "tool_call";
/// The separate MCP server name used for the on-demand user MCP stdio gateway
/// (`octet __mcp-gateway`). Never recognized by [`is_own_tool`], so vendor CLIs
/// enforce their normal user-MCP permission prompts.
pub const MCP_GATEWAY_SERVER: &str = "octet-mcp";
/// The tool that starts a sub-agent.
pub const DELEGATE_TOOL: &str = "delegate";
/// The tool that hands the AI a skill's instructions.
pub const SKILL_TOOL: &str = "skill";
/// The AI's browser tools. Octet asks the user itself before one of them
/// does what the thread's mode says needs a yes, so the AI's program is not
/// to ask again.
pub const BROWSER_TOOLS: [&str; 9] = [
    "browser_open",
    "browser_snapshot",
    "browser_act",
    "browser_wait_for",
    "browser_evaluate",
    "browser_console",
    "browser_set",
    "browser_tabs",
    "browser_close",
];
/// The AI's tools for a project's servers: handed only to a thread whose
/// project has a server. Octet asks the person itself before each use (as
/// the server's rule says), so the AI's program is not to ask again.
pub const SERVER_TOOLS: [&str; 5] =
    ["server_list", "server_run", "server_upload", "server_download", "server_sync"];
/// The AI's tools for the person's named secrets: handed to every thread
/// (a secret added while the AI's program runs must be usable, and its
/// list of tools is fixed when it starts). Octet asks the person itself
/// before each use (as each secret's rule says), so the AI's program is not
/// to ask again.
pub const SECRET_TOOLS: [&str; 2] = ["secret_list", "secret_run"];
/// The AI's question with choices for the person: handed to every thread
/// (a thread that may only look too). Octet puts the question to the person
/// itself and waits for the answer, so the AI's program is not to ask first.
pub const ASK_TOOL: &str = "ask";
/// Non-blocking mid-turn progress note / alert for the user: handed to every
/// thread (including read-only threads). Octet logs the notice and dispatches
/// a desktop/phone alert without pausing or ending the turn, so the AI's
/// program is not to ask first.
pub const NOTIFY_USER_TOOL: &str = "notify_user";
/// Cross-thread inspection and coordination tools (`thread_list`,
/// `thread_read`, `thread_diff`, `thread_create`, `thread_send`,
/// `thread_stop`): read-only tools are offered to every thread, action tools
/// to threads that may act (inheriting the caller's permission mode).
pub const THREAD_TOOLS: [&str; 6] =
    ["thread_list", "thread_read", "thread_diff", "thread_create", "thread_send", "thread_stop"];
/// The read-only subset of [`THREAD_TOOLS`], offered even to read-only threads.
pub const THREAD_READ_TOOLS: [&str; 3] = ["thread_list", "thread_read", "thread_diff"];
/// The AI's Computer Use tools for whole-screen and desktop-window control on
/// this computer. Octet enforces opt-in, exclusions, danger/admin prompts, and
/// takeover/pause rules itself, so the AI's program is not to ask again.
pub const COMPUTER_TOOLS: [&str; 7] = [
    "computer_screenshot",
    "computer_act",
    "computer_wait",
    "computer_launch",
    "computer_windows",
    "computer_snapshot",
    "computer_release",
];

/// Whether a tool, as the AI's program names it, is one of Octet's own (of
/// its tool server, `octet`), in one of the forms a tool server's tool is
/// known to be named: `mcp__octet__skill`, `skill (octet MCP Server)`, or
/// the title Antigravity gives a call of it, `Run mcp_octet_skill` (as
/// 1.5.17 wrote it; T3 Code reads a `?` after it too).
/// Octet's own tools need no yes from the AI's program: loading a skill only
/// reads text, a sub-agent asks for its own permissions, the browser,
/// server and secret tools ask through Octet, and `ask` is itself a
/// question to the person. (A name alone proves nothing where a command or
/// a file can be named anything: see `acp::permission::is_octets_own`.)
pub fn is_own_tool(name: &str) -> bool {
    let name = name.trim();
    let bare = if let Some(rest) = name.strip_suffix(" (octet MCP Server)") {
        rest
    } else if let Some(rest) = name.strip_prefix(&format!("mcp__{TOOL_SERVER}__")) {
        rest
    } else if let Some(rest) = name.strip_prefix(&format!("Run mcp_{TOOL_SERVER}_")) {
        rest.strip_suffix('?').unwrap_or(rest)
    } else {
        return false;
    };
    bare == DELEGATE_TOOL
        || bare == SKILL_TOOL
        || bare == TOOL_SEARCH_TOOL
        || bare == TOOL_CALL_TOOL
        || BROWSER_TOOLS.contains(&bare)
        || SERVER_TOOLS.contains(&bare)
        || SECRET_TOOLS.contains(&bare)
        || bare == ASK_TOOL
        || bare == NOTIFY_USER_TOOL
        || THREAD_TOOLS.contains(&bare)
        || COMPUTER_TOOLS.contains(&bare)
}

/// Whether this provider's program can be offered Octet's tool server.
/// Every one can now: Antigravity over ACP. (Run the old way, an older
/// Antigravity cannot be told about one; the thread says so when it runs
/// that way, and the AI then finds no such tools.)
pub fn offers_tools(provider: &str) -> bool {
    !provider.is_empty()
}

/// Whether `Settings::mcp_tool_gateway` applies to `provider`.
///
/// Claude Code (`ENABLE_TOOL_SEARCH`), Antigravity (which natively lazy-loads
/// MCP tool schemas from disk), and API-key accounts (`tool_search_api`)
/// already handle on-demand tool loading without a CLI gateway; wrapping them
/// behind `tool_search`/`tool_call` only adds double indirection and extra
/// context tokens.
pub fn uses_mcp_tool_gateway(provider: &str, enabled: bool) -> bool {
    enabled
        && provider != provider::CLAUDE.id
        && provider != provider::ANTIGRAVITY.id
        && !provider::is_api(provider)
}

/// How a vendor CLI starts Octet's tool server (an MCP server speaking over
/// its standard input and output).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolServer {
    pub command: PathBuf,
    pub args: Vec<String>,
    /// A file the adapter may write to describe the server to its CLI.
    pub config_file: PathBuf,
}

/// What a backend reports while it works.
#[derive(Debug)]
pub enum BackendOut {
    Event(EventKind),
    /// Something to show while it lasts, which is not part of the
    /// conversation and is not stored ("the service is busy, trying again").
    Notice(EventKind),
    /// Whether the vendor program runs something in the background now
    /// (a command it left running), as it says so; told when that changes.
    /// While it does, the runner does not leave for being quiet.
    Background {
        running: bool,
    },
    /// The conversation kept for this thread was not handed to the program
    /// (another way of running it made it, which this way cannot reopen):
    /// this start begins a new one. Told at once, before anything else, so
    /// that the runner forgets the kept one and briefs the new one, as for
    /// any conversation that cannot be reopened.
    NewConversation,
    /// Where the turn's message stood in the program's own conversation,
    /// told just before the turn ends (Claude Code): the program's id of
    /// its last answer before the message and of the turn's last answer,
    /// each when known.
    Point {
        session_id: String,
        before: Option<String>,
        after: Option<String>,
    },
    /// The program did not take up its conversation as `SessionConfig::fork`
    /// asked (it refused, stopped, or named another conversation). Nothing
    /// it said was passed on, and it is stopped: the runner starts a new
    /// conversation that is told what was said. Nothing else follows it.
    ForkRefused,
    /// The vendor process has gone. `error` is set when that was not expected.
    Exited {
        error: Option<String>,
    },
}

pub type OutTx = mpsc::UnboundedSender<BackendOut>;

#[derive(Debug, PartialEq, Eq)]
pub enum SteerOutcome {
    /// The message went into the running turn.
    Injected,
    /// This backend cannot take input mid-turn; the caller interrupts and
    /// sends the message as the next turn instead.
    Unsupported,
}

#[derive(Debug, PartialEq, Eq)]
pub enum CompactOutcome {
    /// Native compaction started on the live session; it ends with
    /// `EventKind::TurnCompleted` and keeps the session alive.
    Started,
    /// This backend has no native compaction; the caller asks the AI for a
    /// summary and starts a fresh session from it.
    Unsupported,
}

/// One live vendor session. A turn begins with [`Backend::send`] and ends
/// when the backend emits `EventKind::TurnCompleted`.
#[async_trait]
pub trait Backend: Send {
    /// `attachments` are the files that go with the message: every backend
    /// lists them under the text, and pictures are also given as pictures
    /// where the backend can take them.
    async fn send(&mut self, text: &str, attachments: &[Attachment]) -> Result<()>;
    async fn steer(&mut self, text: &str, attachments: &[Attachment]) -> Result<SteerOutcome>;
    /// Trigger native in-place compaction on this live session when supported.
    async fn compact(&mut self) -> Result<CompactOutcome> {
        Ok(CompactOutcome::Unsupported)
    }
    async fn interrupt(&mut self) -> Result<()>;
    async fn approve(&mut self, approval_id: &str, decision: ApprovalDecision) -> Result<()>;
    /// Hand the person's answer to a question with choices the program
    /// asked itself (an `EventKind::QuestionRequest` it raised) back to it:
    /// one answer per question, in the questions' order, or `dismissed`
    /// (closed without an answer). A program that asks none never gets one.
    async fn answer(
        &mut self,
        _question_id: &str,
        _answers: &[QuestionAnswer],
        _dismissed: bool,
    ) -> Result<()> {
        Err(anyhow!("this AI program asked no question that Octet can answer"))
    }
    /// A question with choices the program asked itself was still open
    /// when its turn was stopped or ended: give it the reply T3 Code gives
    /// for a cancelled question. Never waited for (the stop goes on at
    /// once), and nothing is written to a program that has already gone.
    fn question_cancelled(&mut self, _question_id: &str) {}
    async fn shutdown(&mut self);
    /// Immediately terminate the live backend process tree without waiting for
    /// `END_GRACE` or `INTERRUPT_GRACE`. Only for explicit user-initiated
    /// force-stops of a hung or silent turn (`RunnerCommand::ForceStop`).
    async fn force_kill(&mut self) {
        self.shutdown().await;
    }
    /// Change the effort for the next turn without starting the program
    /// again (`None`: the model's own). `false`: it cannot, and the caller
    /// starts it again with the new effort, as for any other change.
    async fn set_effort(&mut self, _effort: Option<&str>) -> bool {
        false
    }
    /// Update the effective auto-compact percentage on a live backend without
    /// restarting it (Claude Code updates `CLAUDE_CODE_AUTO_COMPACT_WINDOW`
    /// via `apply_flag_settings`).
    async fn set_auto_compact_percent(&mut self, _percent: Option<u8>) {}
    /// Update whether mid-turn steers interrupt running tools immediately.
    fn set_fast_steer(&mut self, _fast_steer: bool) {}
    /// The program was given `SessionConfig::instructions` as part of its
    /// system prompt when its session was opened (Antigravity over ACP,
    /// `_meta.antigravity.systemPrompt.append`): they are not to be put in
    /// front of a message as well.
    fn takes_instructions(&self) -> bool {
        false
    }
}

/// Start the backend for `config.target.provider`.
pub async fn spawn(config: SessionConfig, out: OutTx) -> Result<Box<dyn Backend>> {
    match config.target.provider.as_str() {
        "claude" => Ok(Box::new(claude::ClaudeBackend::spawn(config, out).await?)),
        "codex" => Ok(Box::new(codex::CodexBackend::spawn(config, out).await?)),
        // Over ACP where its program can, else the old way.
        "antigravity" => antigravity::spawn(config, out).await,
        "pi" => Ok(Box::new(pi::PiBackend::spawn(config, out).await?)),
        api if provider::is_api(api) => Ok(Box::new(api::ApiBackend::spawn(config, out).await?)),
        other => match provider::provider(other).filter(|spec| spec.is_acp()) {
            Some(spec) => Ok(Box::new(acp::AcpBackend::spawn(spec, config, out).await?)),
            None => Err(anyhow!("Octet has no backend for provider `{other}` yet")),
        },
    }
}

/// The message as every backend gives it to the AI: the text, then the
/// list of the files that go with it.
pub fn with_attached(text: &str, attachments: &[Attachment]) -> String {
    format!("{text}{}", attached_block(attachments))
}

/// A picture read from disk, ready to be handed to a model.
pub(crate) struct Picture {
    /// `image/png` and the like.
    pub media_type: &'static str,
    /// The file's bytes in base64.
    pub data: String,
}

impl Picture {
    pub fn data_url(&self) -> String {
        format!("data:{};base64,{}", self.media_type, self.data)
    }
}

/// Read one attached picture. `Err` says in a few words why it cannot be
/// given as a picture.
pub(crate) fn read_picture(attachment: &Attachment) -> Result<Picture, String> {
    use base64::Engine;
    let media_type = attachment.media_type().ok_or("it is not a picture")?;
    if let Some(problem) = picture_problem(attachment) {
        return Err(problem);
    }
    let bytes = std::fs::read(&attachment.path).map_err(|_| "it cannot be read")?;
    Ok(Picture { media_type, data: base64::engine::general_purpose::STANDARD.encode(bytes) })
}

/// Why an attached file cannot be given as a picture right now, in a few
/// words; `None` when it can (or is not a picture at all). Cheap: the file
/// is opened, not read.
pub(crate) fn picture_problem(attachment: &Attachment) -> Option<String> {
    picture_problem_up_to(attachment, MAX_SHOWN_PICTURE_BYTES)
}

/// The same for a program that reads the picture from disk itself (Codex),
/// which takes whatever may be attached.
pub(crate) fn picture_problem_on_disk(attachment: &Attachment) -> Option<String> {
    picture_problem_up_to(attachment, MAX_IMAGE_BYTES)
}

/// What is said of a picture that is too large to be given as one.
pub(crate) const TOO_LARGE_TO_SHOW: &str =
    "it is larger than 7 MB. The AI can still open the file from the path in the message";

fn picture_problem_up_to(attachment: &Attachment, limit: u64) -> Option<String> {
    if !attachment.is_image() {
        return None;
    }
    let Ok(meta) = std::fs::metadata(&attachment.path) else {
        return Some("it is no longer there".into());
    };
    if !meta.is_file() {
        return Some("it is not a file".into());
    }
    if meta.len() > limit {
        return Some(if limit < MAX_IMAGE_BYTES {
            TOO_LARGE_TO_SHOW.into()
        } else {
            "it is larger than 10 MB".into()
        });
    }
    std::fs::File::open(&attachment.path).is_err().then(|| "it cannot be read".into())
}

/// The line that says a picture was left out of a message.
pub(crate) fn picture_left_out(attachment: &Attachment, why: &str) -> EventKind {
    EventKind::Info { text: format!("The picture {} was left out of the message: {why}.", attachment.name) }
}

/// The attached pictures, read from disk. One that cannot be read is
/// reported as a line of the conversation and left out; the message goes
/// all the same.
pub(crate) async fn pictures(attachments: &[Attachment], out: &OutTx) -> Vec<Picture> {
    let images: Vec<Attachment> = attachments.iter().filter(|a| a.is_image()).cloned().collect();
    if images.is_empty() {
        return Vec::new();
    }
    let read = tokio::task::spawn_blocking(move || {
        images.into_iter().map(|image| (read_picture(&image), image)).collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();
    let mut found = Vec::new();
    for (picture, attachment) in read {
        match picture {
            Ok(picture) => found.push(picture),
            Err(why) => {
                let _ = out.send(BackendOut::Event(picture_left_out(&attachment, &why)));
            }
        }
    }
    found
}

/// The message for a program that opens pictures itself from their path
/// (Claude Code, with its Read tool): the text, the files that are not
/// pictures (and the pictures that cannot be given, as for `pictures`: a
/// line of the conversation says why) in the list of attached files, and a
/// line for each picture that says where it is.
///
/// Each picture is first copied into `folder`, the thread's own folder that
/// Claude Code was given to read from (`--add-dir`), so opening it needs no
/// yes in any permission mode; the line names the copy. A picture that
/// cannot be copied there is named where it is.
pub(crate) async fn with_picture_paths(
    text: &str,
    attachments: &[Attachment],
    folder: &Path,
    out: &OutTx,
) -> String {
    let all = attachments.to_vec();
    let folder = folder.to_path_buf();
    let checked = tokio::task::spawn_blocking(move || {
        all.into_iter()
            .map(|attachment| {
                let problem = picture_problem(&attachment);
                let copy = (attachment.is_image() && problem.is_none())
                    .then(|| copy_into(&attachment.path, &folder))
                    .flatten();
                (problem, copy, attachment)
            })
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();
    let mut listed = Vec::new();
    let mut shown = Vec::new();
    for (problem, copy, attachment) in checked {
        match problem {
            _ if !attachment.is_image() => listed.push(attachment),
            None => shown.push(copy.unwrap_or(attachment.path)),
            Some(why) => {
                let _ = out.send(BackendOut::Event(picture_left_out(&attachment, &why)));
                listed.push(attachment);
            }
        }
    }
    let mut message = with_attached(text, &listed);
    for (index, path) in shown.iter().enumerate() {
        message.push_str(if index == 0 { "\n\n" } else { "\n" });
        message.push_str(&picture_line(path));
    }
    message
}

/// A copy of `file` in `folder`, under a name of its own (a few random
/// characters, then the file's name). None when it cannot be made.
fn copy_into(file: &Path, folder: &Path) -> Option<PathBuf> {
    let name = file.file_name()?.to_string_lossy();
    // The end of the id is its random part (the start is the time).
    let random: String =
        octet_core::new_id().chars().rev().filter(char::is_ascii_alphanumeric).take(8).collect();
    let copy = folder.join(format!("{random}-{name}"));
    std::fs::create_dir_all(folder).ok()?;
    std::fs::copy(file, &copy).ok()?;
    Some(copy)
}

/// The line that tells Claude Code where a picture is.
pub fn picture_line(path: &std::path::Path) -> String {
    format!("[Attached image: {}] Use the Read tool to view it.", path.to_string_lossy())
}

/// Keeps the last few lines a vendor process wrote to stderr, so a crash can
/// be reported with its own words.
pub(crate) fn collect_stderr(
    stderr: tokio::process::ChildStderr,
) -> std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<String>>> {
    collect_stderr_tapped(stderr, None)
}

/// [`collect_stderr`], with every line also handed to `tap` (in memory only).
pub(crate) fn collect_stderr_tapped(
    stderr: tokio::process::ChildStderr,
    tap: Option<tokio::sync::mpsc::UnboundedSender<String>>,
) -> std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<String>>> {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let tail = std::sync::Arc::new(std::sync::Mutex::new(std::collections::VecDeque::new()));
    let sink = tail.clone();
    tokio::spawn(async move {
        let mut lines = BufReader::new(stderr).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(tap) = &tap {
                let _ = tap.send(line.clone());
            }
            let mut tail = sink.lock().unwrap();
            if tail.len() >= 20 {
                tail.pop_front();
            }
            tail.push_back(line);
        }
    });
    tail
}

pub(crate) fn stderr_text(tail: &std::sync::Mutex<std::collections::VecDeque<String>>) -> String {
    tail.lock().unwrap().iter().cloned().collect::<Vec<_>>().join("\n")
}

/// Does this text say the account has run out of usage?
pub(crate) fn looks_like_limit(text: &str) -> bool {
    let lower = text.to_lowercase();
    [
        "usage limit",
        "limit reached",
        "hit your limit",
        "out of extra usage",
        "quota exceeded",
        "rate limit reached",
        "resource_exhausted",
        "resource has been exhausted",
        "exceeded your current quota",
        "quota exhausted",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// A service that is busy for a moment, as Claude Code and others word it
/// (not the account's own limit).
pub(crate) fn looks_busy(text: &str) -> bool {
    let lower = text.to_lowercase();
    ["capacity", "overloaded", "saturated", "temporarily limiting", "high load", "not your usage limit"]
        .iter()
        .any(|needle| lower.contains(needle))
}

/// A connection that could not be made, as Claude Code words it when it
/// gives no HTTP status: the network is down, not the service.
pub(crate) fn looks_offline(text: &str) -> bool {
    const WORDS: [&str; 5] = [
        "Can't reach the API server",
        "No internet route",
        "Unable to connect to API",
        "Connection dropped",
        "Connection refused",
    ];
    const CODES: [&str; 8] = [
        "ENOTFOUND",
        "EAI_AGAIN",
        "ECONNRESET",
        "ECONNREFUSED",
        "ETIMEDOUT",
        "ENETUNREACH",
        "EHOSTUNREACH",
        "ENETDOWN",
    ];
    WORDS.iter().any(|word| text.contains(word))
        || CODES.iter().any(|code| text.contains(&format!("({code})")))
}

/// Credit or spending that ran out: a limit that does not pass by itself.
pub(crate) fn looks_like_spending(text: &str) -> bool {
    let lower = text.to_lowercase();
    [
        "credit balance",
        "insufficient credit",
        "out of credits",
        "requires usage credits",
        "spending limit",
        "spend limit",
        "spending cap",
        "billing",
        "payment required",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// Anthropic Console API-credit rejection that can be triggered by a custom
/// `CLAUDE_CODE_ENTRYPOINT`.
pub fn looks_like_console_credit_rejection(text: &str) -> bool {
    let lower = text.to_lowercase();
    ["credit balance is too low", "credit balance", "requires usage credits"]
        .iter()
        .any(|needle| lower.contains(needle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ask_tool_is_octets_own_by_every_naming() {
        for name in ["mcp__octet__ask", "ask (octet MCP Server)", "Run mcp_octet_ask", "Run mcp_octet_ask?"] {
            assert!(is_own_tool(name), "{name}");
        }
        for name in ["ask", "mcp__other__ask", "mcp__octet__asks", "AskUserQuestion"] {
            assert!(!is_own_tool(name), "{name}");
        }
    }

    #[test]
    fn the_notify_user_tool_is_octets_own_by_every_naming() {
        for name in [
            "mcp__octet__notify_user",
            "notify_user (octet MCP Server)",
            "Run mcp_octet_notify_user",
            "Run mcp_octet_notify_user?",
        ] {
            assert!(is_own_tool(name), "{name}");
        }
        for name in ["notify_user", "mcp__other__notify_user", "mcp__octet__notify_users"] {
            assert!(!is_own_tool(name), "{name}");
        }
    }

    #[test]
    fn the_server_sync_tool_is_octets_own_by_every_naming() {
        for name in [
            "mcp__octet__server_sync",
            "server_sync (octet MCP Server)",
            "Run mcp_octet_server_sync",
            "Run mcp_octet_server_sync?",
        ] {
            assert!(is_own_tool(name), "{name}");
        }
        for name in ["server_sync", "mcp__other__server_sync", "mcp__octet__server_syncs"] {
            assert!(!is_own_tool(name), "{name}");
        }
    }

    #[test]
    fn the_computer_tools_are_octets_own_by_every_naming() {
        for tool in COMPUTER_TOOLS {
            for name in [
                format!("mcp__octet__{tool}"),
                format!("{tool} (octet MCP Server)"),
                format!("Run mcp_octet_{tool}"),
                format!("Run mcp_octet_{tool}?"),
            ] {
                assert!(is_own_tool(&name), "{name}");
            }
            for name in [tool.to_string(), format!("mcp__other__{tool}"), format!("mcp__octet__{tool}s")] {
                assert!(!is_own_tool(&name), "{name}");
            }
        }
        assert!(!is_own_tool("mcp__octet__computer_unknown"));
    }

    #[test]
    fn tool_search_and_call_are_octets_own_only_under_octet_never_gateway() {
        for tool in [TOOL_SEARCH_TOOL, TOOL_CALL_TOOL] {
            for name in [
                format!("mcp__octet__{tool}"),
                format!("{tool} (octet MCP Server)"),
                format!("Run mcp_octet_{tool}"),
                format!("Run mcp_octet_{tool}?"),
            ] {
                assert!(is_own_tool(&name), "{name}");
            }
        }
        for name in [
            "mcp__octet-mcp__mcp_search",
            "mcp__octet-mcp__mcp_call",
            "mcp_search (octet-mcp MCP Server)",
            "mcp_call (octet-mcp MCP Server)",
            "Run mcp_octet-mcp_mcp_search",
            "Run mcp_octet-mcp_mcp_call?",
            "mcp__octet-mcp__tool_search",
            "mcp__octet-mcp__tool_call",
            "tool_search",
            "tool_call",
        ] {
            assert!(!is_own_tool(name), "{name}");
        }
    }

    #[test]
    fn console_credit_rejections_are_detected_case_insensitively() {
        assert!(looks_like_console_credit_rejection(
            "Your credit balance is too low to access the Anthropic API."
        ));
        assert!(looks_like_console_credit_rejection("CREDIT BALANCE exhausted"));
        assert!(looks_like_console_credit_rejection("This action Requires Usage Credits"));
        assert!(!looks_like_console_credit_rejection("rate limit exceeded, try again in 5 minutes"));
    }

    #[test]
    fn looks_like_spending_detects_usage_credits_required() {
        assert!(looks_like_spending("This model requires usage credits."));
        assert!(looks_like_spending("Requires Usage Credits to continue"));
        assert!(!looks_like_spending("rate limit exceeded, resets at 5pm"));
    }

    #[test]
    fn the_attached_files_are_listed_under_the_text() {
        assert_eq!(with_attached("hello", &[]), "hello");
        let files = [Attachment::of("/work/notes.txt"), Attachment::of("/work/shot.png")];
        assert_eq!(
            with_attached("look at these", &files),
            "look at these\n\nAttached files:\n- /work/notes.txt\n- /work/shot.png (picture)"
        );
    }

    #[tokio::test]
    async fn a_picture_is_read_and_one_that_is_gone_is_said_so() {
        let dir = std::env::temp_dir().join(format!("octet-pictures-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let shot = dir.join("shot.png");
        std::fs::write(&shot, [0x89, b'P', b'N', b'G']).unwrap();
        let attachments = [
            Attachment::of(&shot),
            Attachment::of(dir.join("gone.jpg")),
            Attachment::of(dir.join("notes.txt")),
        ];
        let (tx, mut rx) = mpsc::unbounded_channel();
        let found = pictures(&attachments, &tx).await;
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].media_type, found[0].data.as_str()), ("image/png", "iVBORw=="));
        assert_eq!(found[0].data_url(), "data:image/png;base64,iVBORw==");
        match rx.try_recv() {
            Ok(BackendOut::Event(EventKind::Info { text })) => {
                assert_eq!(text, "The picture gone.jpg was left out of the message: it is no longer there.")
            }
            other => panic!("expected one line about the missing picture, got {other:?}"),
        }
        assert!(rx.try_recv().is_err(), "a file that is not a picture is not a problem");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn pictures_go_to_claude_code_as_their_paths() {
        let dir = std::env::temp_dir().join(format!("octet-picture-paths-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (one, two) = (dir.join("one.png"), dir.join("two.jpg"));
        std::fs::write(&one, [0x89, b'P', b'N', b'G']).unwrap();
        std::fs::write(&two, [0xff, 0xd8]).unwrap();
        let notes = dir.join("notes.txt");
        let gone = dir.join("gone.png");
        let attachments =
            [Attachment::of(&one), Attachment::of(&notes), Attachment::of(&two), Attachment::of(&gone)];
        // The thread's own folder, made by the first copy.
        let folder = dir.join("thread").join("pictures");
        let (tx, mut rx) = mpsc::unbounded_channel();
        let message = with_picture_paths("look", &attachments, &folder, &tx).await;
        let path = |file: &std::path::Path| file.to_string_lossy().to_string();
        let (listed, lines) = message.split_once("\n\n[Attached image: ").expect("a line for the pictures");
        assert_eq!(
            listed,
            format!("look\n\nAttached files:\n- {}\n- {} (picture)", path(&notes), path(&gone))
        );
        // Each line names a copy in the thread's folder, with the picture's
        // own name at its end and the same bytes.
        let copies: Vec<PathBuf> = format!("[Attached image: {lines}")
            .lines()
            .map(|line| {
                let inner = line.strip_prefix("[Attached image: ").unwrap();
                PathBuf::from(inner.strip_suffix("] Use the Read tool to view it.").unwrap())
            })
            .collect();
        assert_eq!(copies.len(), 2);
        for (copy, original) in copies.iter().zip([&one, &two]) {
            assert_eq!(copy.parent(), Some(folder.as_path()));
            let name = original.file_name().unwrap().to_string_lossy();
            assert!(copy.file_name().unwrap().to_string_lossy().ends_with(&format!("-{name}")), "{copy:?}");
            assert_eq!(std::fs::read(copy).unwrap(), std::fs::read(original).unwrap());
        }
        // One that cannot be given is said so, as before.
        match rx.try_recv() {
            Ok(BackendOut::Event(EventKind::Info { text })) => assert!(text.contains("gone.png"), "{text}"),
            other => panic!("expected one line about the missing picture, got {other:?}"),
        }
        assert!(rx.try_recv().is_err());
        // Without files, the text alone; with only pictures, no list; the
        // same picture sent again is a copy of its own.
        assert_eq!(with_picture_paths("hi", &[], &folder, &tx).await, "hi");
        let again = with_picture_paths("hi", &[Attachment::of(&one)], &folder, &tx).await;
        assert!(again.starts_with("hi\n\n[Attached image: "), "{again}");
        assert!(!copies.iter().any(|copy| again.contains(&path(copy))), "{again}");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 3);
        // A folder that cannot be made: the picture is named where it is.
        let blocked = dir.join("notes-file");
        std::fs::write(&blocked, "a file, not a folder").unwrap();
        assert_eq!(
            with_picture_paths("hi", &[Attachment::of(&one)], &blocked.join("pictures"), &tx).await,
            format!("hi\n\n{}", picture_line(&one))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
