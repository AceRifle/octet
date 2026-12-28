//! The thread model: what a chat is, what it runs on, and what state it is in.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::event::StopReason;

pub type ThreadId = String;
pub type AccountId = String;
/// Short provider key such as `claude`, `codex`, `fake`.
pub type ProviderId = String;

/// What a thread runs on: provider → model → effort → provider options.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct Target {
    pub provider: ProviderId,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// Provider-specific switches, e.g. `{"fast": true}`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub options: BTreeMap<String, serde_json::Value>,
}

impl Target {
    pub fn new(provider: impl Into<String>, model: impl Into<String>) -> Self {
        Self { provider: provider.into(), model: model.into(), effort: None, options: BTreeMap::new() }
    }

    pub fn option_bool(&self, key: &str) -> bool {
        self.options.get(key).and_then(|v| v.as_bool()).unwrap_or(false)
    }

    /// Short human label, e.g. `claude · opus · high · fast`.
    pub fn label(&self) -> String {
        let mut out = format!("{} · {}", self.provider, self.model);
        if let Some(effort) = &self.effort {
            out.push_str(" · ");
            out.push_str(effort);
        }
        for (key, value) in &self.options {
            if value.as_bool() == Some(true) {
                out.push_str(" · ");
                out.push_str(key);
            }
        }
        out
    }
}

/// How much the AI may do without asking.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum PermissionMode {
    /// Ask before anything that changes files or runs commands.
    #[default]
    Ask,
    /// File edits go through; commands still ask.
    AcceptEdits,
    /// Read-only until the plan is approved.
    Plan,
    /// No questions asked.
    FullAuto,
}

impl PermissionMode {
    pub const ALL: [PermissionMode; 4] =
        [PermissionMode::Ask, PermissionMode::AcceptEdits, PermissionMode::Plan, PermissionMode::FullAuto];

    pub fn as_str(self) -> &'static str {
        match self {
            PermissionMode::Ask => "ask",
            PermissionMode::AcceptEdits => "accept_edits",
            PermissionMode::Plan => "plan",
            PermissionMode::FullAuto => "full_auto",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PermissionMode::Ask => "Ask every time",
            PermissionMode::AcceptEdits => "Auto-accept edits",
            PermissionMode::Plan => "Plan first",
            PermissionMode::FullAuto => "Full auto",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.as_str() == s.replace('-', "_"))
    }
}

/// Where a thread works: in the project folder itself, or in a copy of its own.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Isolation {
    /// Decided when the thread gets its first message: a copy when another
    /// thread is working in the same project folder at that moment, else the
    /// folder. The outcome is then written back as `Folder` or `Copy`.
    #[default]
    Auto,
    /// The project folder itself.
    Folder,
    /// The thread's own copy of the project, on a branch of its own.
    Copy,
}

impl Isolation {
    pub const ALL: [Isolation; 3] = [Isolation::Auto, Isolation::Folder, Isolation::Copy];

    pub fn as_str(self) -> &'static str {
        match self {
            Isolation::Auto => "auto",
            Isolation::Folder => "folder",
            Isolation::Copy => "copy",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Isolation::Auto => "Decided when it starts",
            Isolation::Folder => "The project folder",
            Isolation::Copy => "Its own copy",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|isolation| isolation.as_str() == s.trim().to_ascii_lowercase())
    }
}

/// A thread's own copy of its project: a git worktree on a branch of its own.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Workspace {
    /// The folder the thread works in. This is [`Self::root`], or, when the
    /// project folder is a sub-folder of its repository, the same sub-folder
    /// inside the copy.
    pub path: PathBuf,
    /// The top folder of the copy (the worktree itself): what is removed
    /// when the copy is put away and made again when it is next needed.
    pub root: PathBuf,
    /// The copy's branch, e.g. `octet/fix-login-1a2b3c4d`.
    pub branch: String,
    /// The commit the copy started from; a review shows what changed since.
    pub base: String,
    /// The top folder of the repository the copy was made from.
    pub repo: PathBuf,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThreadStatus {
    /// Nothing running; ready for a message.
    #[default]
    Idle,
    /// The AI is working.
    Running,
    /// The AI is blocked on a yes/no from you.
    WaitingApproval,
    /// The last turn ended in an error.
    Error,
}

impl ThreadStatus {
    pub fn is_busy(self) -> bool {
        matches!(self, ThreadStatus::Running | ThreadStatus::WaitingApproval)
    }
}

/// A sub-agent delegated onto another computer in Octet Connect, tracked on
/// its local parent thread so windows can roll up its live status and show it
/// in the Helpers overview.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct RemoteHelper {
    pub machine_id: String,
    pub machine_name: String,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default)]
    pub title: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ThreadMeta {
    pub id: ThreadId,
    pub title: String,
    pub project_dir: PathBuf,
    pub target: Target,
    #[serde(default)]
    pub account: Option<AccountId>,
    #[serde(default)]
    pub permission: PermissionMode,
    #[serde(default)]
    pub status: ThreadStatus,
    /// Vendor session ids for resuming, keyed by `provider` or `provider:account`.
    #[serde(default)]
    pub backend_sessions: BTreeMap<String, String>,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub parent: Option<ThreadId>,
    /// The Model Profile this thread follows, by alias. `target` and
    /// `account` then say which of its rows and accounts is in use right now.
    #[serde(default)]
    pub profile: Option<String>,
    /// Set on a sub-agent's thread: the agent it runs as.
    #[serde(default)]
    pub agent: Option<String>,
    /// The AI may look but not change files (used by reviewing sub-agents).
    #[serde(default)]
    pub read_only: bool,
    /// Where the thread works. `Auto` until its first message decides it.
    #[serde(default)]
    pub isolation: Isolation,
    /// The thread's own copy of the project, once it has one. (A sub-agent
    /// has none: it works where the thread that started it works.)
    #[serde(default)]
    pub workspace: Option<Workspace>,
    /// Kept at the top of the thread list.
    #[serde(default)]
    pub pinned: bool,
    /// Set on a thread an automation started: that automation's id.
    #[serde(default)]
    pub automation: Option<String>,
    /// Something happened here that the user has not looked at yet: the
    /// thread's turn ended while no window had it open.
    #[serde(default)]
    pub unread: bool,
    /// Octet is waiting to carry on by itself (after a limit, an overload
    /// or a lost connection). Beside the status, never a status of its
    /// own: the status stays what the failed turn made it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<Waiting>,
    /// How many times Octet carried on by itself since the user's own last
    /// message to this thread (at most four).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub carried_on: u8,
    /// The title is Octet's, not the person's: made from the first line of
    /// the first message, and then perhaps written by a small model after
    /// the first answer (`Settings::written_names`). A rename by the person
    /// clears it for good. Left out (false) for every thread from before.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub title_auto: bool,
    /// The thread was started without a project folder: `project_dir` is
    /// an empty folder of its own, `<octet home>/chats/<thread id>`
    /// (`Paths::chat_dir`), and it always works there itself. Windows name
    /// no project for it. Left out (false) for every thread with a project.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_project: bool,
    /// The AI's question with choices waits for an answer (an open
    /// `EventKind::QuestionRequest`): the status is then `WaitingApproval`
    /// as for an OK, and this tells the two apart in the thread list without
    /// the thread's history. Kept by the engine from what the thread's
    /// runner says. Left out (false) otherwise, and by an engine from
    /// before. Capability `questions`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asks_question: bool,
    /// How the most recent completed turn ended (`completed`, `interrupted`, `failed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_stop: Option<StopReason>,
    /// Extra folders linked to this thread as read context.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_dirs: Vec<PathBuf>,
    /// If this thread is a read-only side question opened beside another thread,
    /// the parent thread's ID. Hidden from the main thread list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side_of: Option<ThreadId>,
    /// Last copied event sequence number from the parent thread's history, so UIs
    /// can separate inherited background context from new side-question messages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side_history_seq: Option<u64>,
    /// Alerts for this thread are muted (capability `alert_controls`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub muted: bool,
    /// When a Model Profile thread failed over away from row 0 due to rate
    /// limits, the primary row's target it failed over from (used by opt-in
    /// `Settings::failover_return_to_primary` to return once limits reset).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_over_from: Option<Target>,
    /// When the most recent completed turn (`StopReason::Completed`) finished.
    /// Cleared on `Compacted` and `Cleared`. Used for prompt-cache expiry hints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_turn_completed_at: Option<DateTime<Utc>>,
    /// Set while the thread is compacting its conversation (manual `/compact`
    /// or automatic compaction), recording when compaction began. Paired with
    /// `status == ThreadStatus::Running` so windows show a live compacting
    /// status with an elapsed timer instead of marking the previous turn live.
    /// Left out otherwise, and by older engines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compacting_since: Option<DateTime<Utc>>,
    /// Sub-agent threads delegated onto other computers in Octet Connect
    /// (capability `remote_delegate`). Left out when empty, and by older engines.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remote_helpers: Vec<RemoteHelper>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// An unsent message draft for a thread, synced across devices over Connect.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadDraft {
    pub text: String,
    pub updated_at: DateTime<Utc>,
}

fn is_zero(value: &u8) -> bool {
    *value == 0
}

/// Octet waits to carry on with a thread by itself.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Waiting {
    pub reason: WaitReason,
    /// When it carries on. Absent while it waits for the connection to
    /// come back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<DateTime<Utc>>,
    /// When the wait started.
    pub since: DateTime<Utc>,
    /// Which continuation this is since the user's own last message (1 to 4).
    pub attempt: u8,
    /// The line the thread showed when the wait started.
    #[serde(default)]
    pub message: String,
    /// Whether Octet carries on automatically when the wait ends.
    /// Defaults to `true` (also for waits saved by older builds).
    #[serde(default = "yes")]
    pub auto_continue: bool,
}

/// Why Octet waits to carry on.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WaitReason {
    /// The account's limit, until the time the service said it resets.
    Limit,
    /// The service was busy for a moment.
    Overloaded,
    /// The service could not be reached.
    Offline,
    /// The thread's subscription account is signed out.
    SignedOut,
}

#[cfg(test)]
mod waiting_tests {
    use super::*;

    #[test]
    fn a_wait_is_written_beside_the_status_and_left_out_without_one() {
        let now = Utc::now();
        let waiting = Waiting {
            reason: WaitReason::Offline,
            until: None,
            since: now,
            attempt: 2,
            message: "m".into(),
            auto_continue: true,
        };
        let text = serde_json::to_value(&waiting).unwrap();
        assert_eq!(text["reason"], "offline");
        assert!(text.get("until").is_none(), "no time while waiting for the connection");
        assert_eq!(text["attempt"], 2);
        assert_eq!(text["auto_continue"], true);
        let back: Waiting = serde_json::from_value(text).unwrap();
        assert_eq!(back, waiting);
        // Older stored waits without `auto_continue` default to `true`.
        let legacy: Waiting = serde_json::from_value(serde_json::json!({
            "reason": "limit",
            "since": now,
            "attempt": 1,
            "message": "m"
        }))
        .unwrap();
        assert!(legacy.auto_continue);
        // Explicit `auto_continue: false` round-trips cleanly.
        let manual = Waiting { auto_continue: false, ..waiting.clone() };
        let manual_json = serde_json::to_value(&manual).unwrap();
        assert_eq!(manual_json["auto_continue"], false);
        assert_eq!(serde_json::from_value::<Waiting>(manual_json).unwrap(), manual);
        for (reason, word) in [
            (WaitReason::Limit, "limit"),
            (WaitReason::Overloaded, "overloaded"),
            (WaitReason::Offline, "offline"),
            (WaitReason::SignedOut, "signed_out"),
        ] {
            assert_eq!(serde_json::to_value(reason).unwrap(), word);
        }
        // An account's reset as the service said it: absent from before.
        let account: Account = serde_json::from_value(serde_json::json!({
            "id": "a", "provider": "claude", "kind": "subscription", "label": "l", "created_at": now
        }))
        .unwrap();
        assert_eq!(account.limit_resets_at, None);
        assert!(serde_json::to_value(&account).unwrap().get("limit_resets_at").is_none());
        // A queued message of Octet's own says so; the user's are as before.
        let queued: QueuedMessage =
            serde_json::from_value(serde_json::json!({ "id": 1, "text": "hi" })).unwrap();
        assert!(!queued.by_octet);
        assert_eq!(queued.queued_at, None);
        assert!(serde_json::to_value(&queued).unwrap().get("by_octet").is_none());
        assert!(serde_json::to_value(&queued).unwrap().get("queued_at").is_none());
        let stamped: QueuedMessage = serde_json::from_value(serde_json::json!({
            "id": 2, "text": "later", "queued_at": now
        }))
        .unwrap();
        assert_eq!(stamped.queued_at, Some(now));
        assert!(serde_json::to_value(&stamped).unwrap().get("queued_at").is_some());
    }
}

impl ThreadMeta {
    /// The folder the thread works in: its own copy when it has one, else
    /// the project folder.
    pub fn work_dir(&self) -> &Path {
        match &self.workspace {
            Some(workspace) => &workspace.path,
            None => &self.project_dir,
        }
    }

    /// Key under which the vendor session id for the current target/account is kept.
    pub fn session_key(&self) -> String {
        session_key(&self.target.provider, self.account.as_deref())
    }

    pub fn backend_session(&self) -> Option<&str> {
        self.backend_sessions.get(&self.session_key()).map(String::as_str)
    }
}

pub fn session_key(provider: &str, account: Option<&str>) -> String {
    match account {
        Some(account) => format!("{provider}:{account}"),
        None => provider.to_string(),
    }
}

/// A message typed while the AI was busy, waiting its turn.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct QueuedMessage {
    pub id: u64,
    /// What the user typed.
    pub text: String,
    /// What the AI is given instead, when that differs: a `/command` or
    /// `/skill` written out in full.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// The files that go with it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
    /// Octet's own message (carrying on by itself), not the user's.
    #[serde(default, skip_serializing_if = "is_false")]
    pub by_octet: bool,
    /// When the message was put in the queue. Missing from older queues.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queued_at: Option<DateTime<Utc>>,
    /// Hold this queued message until both the thread and all active child
    /// sub-agents have finished (Hard Queue, capability `hard_queue`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub wait_for_helpers: bool,
    /// Thread ID that sent this message via `thread_send`, if another thread sent it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_thread: Option<String>,
    /// Title of the sending thread at the time it sent the message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_title: Option<String>,
}

impl QueuedMessage {
    /// Current UTC timestamp for stamping `queued_at`.
    pub fn now() -> DateTime<Utc> {
        Utc::now()
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// A file that goes with a message. It stays where it is on disk; the
/// message only says where.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Attachment {
    pub path: PathBuf,
    /// The file's name, for showing.
    pub name: String,
    pub kind: AttachmentKind,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentKind {
    /// A picture: also shown to the AI as a picture where that is possible.
    Image,
    File,
}

/// The file endings that make an attachment a picture.
pub const IMAGE_EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];
/// The most files one message can have attached.
pub const MAX_ATTACHMENTS: usize = 20;
/// The largest a picture can be (10 MiB), attached or saved.
pub const MAX_IMAGE_BYTES: u64 = 10 * 1024 * 1024;
/// The largest picture that is given to a model *as a picture*. (A service
/// counts a picture the way it travels, which is a third larger than the
/// file; the common limit of 10 MB then leaves room for about 7.) A larger
/// one is still attached: the AI can open the file from its path.
pub const MAX_SHOWN_PICTURE_BYTES: u64 = 7 * 1024 * 1024;

/// The ending of a file's name in lower case; nothing for a name that has
/// none or only starts with a dot (`.env`).
pub fn extension_of(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy();
    let (stem, ending) = name.rsplit_once('.')?;
    (!stem.is_empty() && !ending.is_empty()).then(|| ending.to_lowercase())
}

impl AttachmentKind {
    /// Decided from the file's ending alone.
    pub fn of(path: &Path) -> Self {
        match extension_of(path) {
            Some(ending) if IMAGE_EXTENSIONS.contains(&ending.as_str()) => AttachmentKind::Image,
            _ => AttachmentKind::File,
        }
    }
}

impl Attachment {
    pub fn of(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let name = match path.file_name() {
            Some(name) => name.to_string_lossy().into_owned(),
            None => path.to_string_lossy().into_owned(),
        };
        Self { kind: AttachmentKind::of(&path), name, path }
    }

    pub fn is_image(&self) -> bool {
        self.kind == AttachmentKind::Image
    }

    /// The type a picture is sent as (`image/png`); `None` for other files.
    pub fn media_type(&self) -> Option<&'static str> {
        if !self.is_image() {
            return None;
        }
        Some(match extension_of(&self.path).as_deref() {
            Some("jpg" | "jpeg") => "image/jpeg",
            Some("gif") => "image/gif",
            Some("webp") => "image/webp",
            _ => "image/png",
        })
    }
}

/// The lines that follow a message's text and say which files go with it,
/// so that an AI can open them with its own tools. Empty without files.
pub fn attached_block(attachments: &[Attachment]) -> String {
    if attachments.is_empty() {
        return String::new();
    }
    let mut out = String::from("\n\nAttached files:");
    for attachment in attachments {
        out.push_str("\n- ");
        out.push_str(&attachment.path.to_string_lossy());
        if attachment.is_image() {
            out.push_str(" (picture)");
        }
    }
    out
}

/// A tool server (in the Model Context Protocol) as a window lists it. The
/// values of its environment and headers are secrets and never part of it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct McpServerInfo {
    pub name: String,
    /// `user` (the user's own list) or `project` (the project's `.mcp.json`).
    #[serde(default)]
    pub source: String,
    /// `stdio` (a program on this computer) or `http` (a web address).
    #[serde(default)]
    pub kind: String,
    /// The command line, or the address.
    #[serde(default)]
    pub summary: String,
    /// The names of the environment values (or headers) it is given.
    #[serde(default)]
    pub env_keys: Vec<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// A project's server that is not started until the user has allowed
    /// that project's file.
    #[serde(default)]
    pub needs_trust: bool,
    /// Start this stdio server immediately instead of waiting for the first
    /// tool call. Omitted when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub eager: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AccountKind {
    Subscription,
    ApiKey,
}

/// One signed-in account or API key for a provider.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub id: AccountId,
    pub provider: ProviderId,
    pub kind: AccountKind,
    pub label: String,
    /// Private folder holding this account's vendor login. `None` means the
    /// vendor CLI's own default folder (a login that existed before Octet).
    #[serde(default)]
    pub profile_dir: Option<PathBuf>,
    /// Who the vendor says is signed in (email or plan), when known.
    #[serde(default)]
    pub identity: Option<String>,
    /// Latest known usage windows.
    #[serde(default)]
    pub usage: Vec<RateWindow>,
    /// Set when the account hit its limit; routing skips it until then.
    #[serde(default)]
    pub exhausted_until: Option<DateTime<Utc>>,
    /// When the limit the account is in resets, as the service itself said
    /// (never Octet's guess). Only this is ever waited for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_resets_at: Option<DateTime<Utc>>,
    /// Set aside by the user: treated as having no usage left until resumed.
    #[serde(default)]
    pub paused: bool,
    /// For an API-key account: the address of the service, when it is not
    /// the provider's usual one (always set for `compatible`).
    #[serde(default)]
    pub base_url: Option<String>,
    pub created_at: DateTime<Utc>,
    /// A Codex account's conversations: whether they are in the store the
    /// Codex accounts on this computer share. Filled in by the engine on
    /// the lists it shows, for this computer; never stored or passed to
    /// another computer. Only while there are two or more Codex accounts:
    /// a computer with one says nothing of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharing: Option<CodexSharing>,
    /// When the account's limits (`usage`) were last read from its program,
    /// by a thread or by a check (`Request::UsageCheck`). Left out while
    /// they never were.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_checked_at: Option<DateTime<Utc>>,
    /// Its limits can be checked without a thread (`Request::UsageCheck`):
    /// a Claude Code or Codex subscription. Filled in by the engine on the
    /// lists it shows; never stored. Left out when not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub usage_check: bool,
    /// The name of the account's plan, as its program last named it while a
    /// thread ran (Antigravity: "Google AI Pro"). Only the name: never an
    /// id or an address that came with it. Left out while not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    /// Spending or credit balance for an API-key account, when the provider
    /// reports it or from provider-reported turn costs. Left out while nothing
    /// is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spend: Option<AccountSpend>,
    /// The last usage check found nobody signed in to this account's program
    /// (the login expired or was signed out). Filled in by the engine on the
    /// lists it shows; never stored. Left out when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub signed_out: bool,
    /// The last usage check a window asked for got no reading from this
    /// account's program. Filled in by the engine on the lists it shows;
    /// never stored. Left out when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub usage_check_failed: bool,
}

/// Spending or credit balance reported for an API-key account.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct AccountSpend {
    /// Amount spent in [`currency`](Self::currency), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used: Option<f64>,
    /// Maximum spending cap in [`currency`](Self::currency), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
    /// Remaining credit / balance in [`currency`](Self::currency), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remaining: Option<f64>,
    /// ISO currency code (e.g. `"USD"`, `"CNY"`). Empty or omitted means `"USD"`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub currency: String,
    /// Optional reset cadence for the spending cap (e.g. `"daily"`, `"weekly"`, `"monthly"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period: Option<String>,
}

impl Eq for AccountSpend {}

/// Whether a Codex account shares its conversations with the other Codex
/// accounts on this computer (`Account::sharing`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case", tag = "state")]
pub enum CodexSharing {
    /// Its conversations are in the shared store: a thread carries on in
    /// the same conversation when it moves to another such account.
    Shared,
    /// It keeps its conversations apart, for the reason given.
    Apart { why: String },
}

impl CodexSharing {
    /// What the account lists say.
    pub fn describe(&self) -> String {
        match self {
            Self::Shared => "shares conversations with your other Codex accounts".into(),
            Self::Apart { why } => format!("keeps its conversations apart: {why}"),
        }
    }
}

impl Account {
    /// Whether work can be given to this account right now.
    pub fn is_available(&self, now: DateTime<Utc>) -> bool {
        !self.paused && self.exhausted_until.is_none_or(|until| until <= now)
    }
}

/// A Model Profile: a named priority list of models. A thread on a profile
/// works on the first row that has an allowed account with usage left, and
/// moves down the list as accounts run out.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct Profile {
    pub alias: String,
    pub rows: Vec<Target>,
    /// The accounts this profile may use. `None` means all of them.
    #[serde(default)]
    pub accounts: Option<Vec<AccountId>>,
}

impl Profile {
    pub fn allows(&self, account: &str) -> bool {
        self.accounts.as_ref().is_none_or(|allowed| allowed.iter().any(|id| id == account))
    }
}

/// An agent a thread can hand a job to (see `octet agents`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct AgentInfo {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// The model the agent file asks for, as written there.
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub read_only: bool,
    /// Where it comes from: `built-in`, `project` or `user`.
    #[serde(default)]
    pub source: String,
    /// Optional file-match glob patterns restricting when this specialist
    /// agent applies (e.g. `["apps/desktop/**", "*.tsx"]`). Empty: applies
    /// to any files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    /// The model chosen for it in settings, which wins over the file.
    #[serde(default)]
    pub model_setting: Option<String>,
    /// Octet comes with one of this name.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub builtin: bool,
    /// The person's own file replaces the one Octet comes with.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub changed: bool,
}

/// A skill: instructions for one kind of work, which the AI loads when it
/// does that kind of work (see `octet skills`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct SkillInfo {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Where it comes from: `built-in`, `project` or `user`.
    #[serde(default)]
    pub source: String,
    /// Switched on (the default) or off in settings.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// One of the person's own skills that is not shared with their other
    /// machines because its folder is over the limits of a shared skill.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub too_big_to_share: bool,
    /// Octet comes with one of this name.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub builtin: bool,
    /// The person's own file replaces the one Octet comes with.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub changed: bool,
}

/// Something the user can type as `/name` in front of a message, which
/// Octet then writes out in full for the AI.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct CommandInfo {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// `skill` or `command`.
    #[serde(default)]
    pub kind: String,
    /// Where it comes from: `built-in`, `project` or `user`.
    #[serde(default)]
    pub source: String,
    /// Octet comes with one of this name.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub builtin: bool,
    /// The person's own file replaces the one Octet comes with.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub changed: bool,
}

/// Which list an agent, skill or command belongs to (`Request::LibraryRead`
/// and the other library requests).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum LibraryKind {
    Agent,
    Skill,
    Command,
}

impl LibraryKind {
    /// The word for one of them, as the person reads it.
    pub fn word(self) -> &'static str {
        match self {
            LibraryKind::Agent => "agent",
            LibraryKind::Skill => "skill",
            LibraryKind::Command => "command",
        }
    }
}

/// What an agent runs on and may do (`LibraryItem::agent`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct LibraryAgent {
    /// The model its file asks for; `None`: the thread's own.
    #[serde(default)]
    pub model: Option<String>,
    /// The reasoning effort its file asks for; `None`: the thread's own.
    #[serde(default)]
    pub effort: Option<String>,
    /// It may only read, never change files.
    #[serde(default)]
    pub read_only: bool,
}

/// One agent, skill or command as it can be changed
/// (`Response::LibraryItem`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LibraryItem {
    pub kind: LibraryKind,
    pub name: String,
    /// As the lists show it.
    #[serde(default)]
    pub description: String,
    /// The instructions, without the lines that describe them (the front
    /// matter).
    #[serde(default)]
    pub body: String,
    /// `built-in`, `user` or `project`.
    #[serde(default)]
    pub source: String,
    /// Octet comes with one of this name.
    #[serde(default)]
    pub builtin: bool,
    /// The person's own file replaces the one Octet comes with.
    #[serde(default)]
    pub changed: bool,
    /// Only for an agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<LibraryAgent>,
}

/// Octet's own agents, skills and commands the person removed, by name
/// (`Settings::removed_builtins`). Only the library requests change it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct RemovedBuiltins {
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub agents: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub skills: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub commands: BTreeSet<String>,
}

impl RemovedBuiltins {
    pub fn is_empty(&self) -> bool {
        self.agents.is_empty() && self.skills.is_empty() && self.commands.is_empty()
    }

    /// The names of one kind.
    pub fn of(&self, kind: LibraryKind) -> &BTreeSet<String> {
        match kind {
            LibraryKind::Agent => &self.agents,
            LibraryKind::Skill => &self.skills,
            LibraryKind::Command => &self.commands,
        }
    }

    pub fn of_mut(&mut self, kind: LibraryKind) -> &mut BTreeSet<String> {
        match kind {
            LibraryKind::Agent => &mut self.agents,
            LibraryKind::Skill => &mut self.skills,
            LibraryKind::Command => &mut self.commands,
        }
    }
}

fn yes() -> bool {
    true
}

/// One usage window reported by a vendor, e.g. "5 hour" at 42%.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RateWindow {
    pub name: String,
    /// 0–100, when the vendor reports it.
    #[serde(default)]
    pub used_percent: Option<f64>,
    #[serde(default)]
    pub resets_at: Option<DateTime<Utc>>,
}

impl Eq for RateWindow {}

/// A model a provider offers, as shown in the model switcher.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct ModelInfo {
    /// The value passed to the vendor (e.g. `opus`, `gpt-6.1-sol`).
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub efforts: Vec<String>,
    #[serde(default)]
    pub default_effort: Option<String>,
    /// Provider-specific on/off options this model supports, e.g. `fast`.
    #[serde(default)]
    pub options: Vec<ModelOption>,
    #[serde(default)]
    pub is_default: bool,
}

impl ModelInfo {
    /// The effort chosen by default for this model: `"medium"` whenever the model
    /// offers it, else its vendor-declared `default_effort` if offered, else the
    /// middle offered level. `None` only when the model takes no effort levels.
    pub fn resolved_default_effort(&self) -> Option<String> {
        if self.efforts.is_empty() {
            return None;
        }
        if self.efforts.iter().any(|level| level == "medium") {
            return Some("medium".to_string());
        }
        if let Some(effort) = self.default_effort.as_deref() {
            if self.efforts.iter().any(|level| level == effort) {
                return Some(effort.to_string());
            }
        }
        Some(self.efforts[self.efforts.len() / 2].clone())
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct ModelOption {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
}

/// Everything the model switcher needs for one provider.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct ProviderCatalog {
    pub provider: ProviderId,
    pub name: String,
    pub models: Vec<ModelInfo>,
}

impl ProviderCatalog {
    pub fn default_model(&self) -> Option<&ModelInfo> {
        self.models.iter().find(|m| m.is_default).or_else(|| self.models.first())
    }

    pub fn default_target(&self) -> Option<Target> {
        let model = self.default_model()?;
        Some(Target {
            provider: self.provider.clone(),
            model: model.id.clone(),
            effort: model.resolved_default_effort(),
            options: BTreeMap::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_ending_decides_what_an_attachment_is() {
        for picture in ["a.png", "B.JPG", "c.jpeg", "d.Gif", "/x/y/e.webp", "shots/f.PNG"] {
            assert_eq!(AttachmentKind::of(Path::new(picture)), AttachmentKind::Image, "{picture}");
        }
        for file in ["notes.txt", "png", ".png", "archive.png.zip", "Makefile", "a.svg", "b.bmp", "c."] {
            assert_eq!(AttachmentKind::of(Path::new(file)), AttachmentKind::File, "{file}");
        }
        let shot = Attachment::of("/work/shots/Login Page.JPG");
        assert_eq!((shot.name.as_str(), shot.kind), ("Login Page.JPG", AttachmentKind::Image));
        assert_eq!(shot.media_type(), Some("image/jpeg"));
        assert_eq!(Attachment::of("/work/a.webp").media_type(), Some("image/webp"));
        assert_eq!(Attachment::of("/work/notes.md").media_type(), None);
    }

    #[test]
    fn attachments_keep_their_shape() {
        let shot = Attachment::of("/work/shot.png");
        assert_eq!(
            serde_json::to_value(&shot).unwrap(),
            serde_json::json!({ "path": "/work/shot.png", "name": "shot.png", "kind": "image" })
        );
        let notes = Attachment::of("/work/notes.txt");
        assert_eq!(serde_json::to_value(&notes).unwrap()["kind"], "file");
    }

    #[test]
    fn the_attached_files_follow_the_text() {
        assert_eq!(attached_block(&[]), "");
        let block = attached_block(&[Attachment::of("/work/notes.txt"), Attachment::of("/work/shot.png")]);
        assert_eq!(block, "\n\nAttached files:\n- /work/notes.txt\n- /work/shot.png (picture)");
    }

    #[test]
    fn account_spend_is_append_only_and_backward_compatible() {
        let legacy = serde_json::json!({
            "id": "a1",
            "provider": "openrouter",
            "kind": "api_key",
            "label": "OpenRouter",
            "created_at": "2026-12-01T00:00:00Z",
        });
        let account: Account = serde_json::from_value(legacy).unwrap();
        assert_eq!(account.spend, None);
        let serialized = serde_json::to_value(&account).unwrap();
        assert!(serialized.get("spend").is_none());

        let full = AccountSpend {
            used: Some(25.5),
            limit: Some(50.0),
            remaining: Some(24.5),
            currency: "USD".into(),
            period: Some("monthly".into()),
        };
        let mut with_spend = account.clone();
        with_spend.spend = Some(full.clone());
        let roundtrip: Account = serde_json::from_value(serde_json::to_value(&with_spend).unwrap()).unwrap();
        assert_eq!(roundtrip.spend, Some(full));

        let empty_spend: AccountSpend = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(
            empty_spend,
            AccountSpend { used: None, limit: None, remaining: None, currency: String::new(), period: None }
        );
        assert_eq!(serde_json::to_value(&empty_spend).unwrap(), serde_json::json!({}));
    }

    #[test]
    fn resolved_default_effort_prefers_medium_then_vendor_then_middle() {
        let with_medium_and_vendor_low = ModelInfo {
            id: "m1".into(),
            name: "M1".into(),
            efforts: vec!["low".into(), "medium".into(), "high".into()],
            default_effort: Some("low".into()),
            ..ModelInfo::default()
        };
        assert_eq!(with_medium_and_vendor_low.resolved_default_effort().as_deref(), Some("medium"));

        let with_medium_no_vendor = ModelInfo {
            id: "m2".into(),
            name: "M2".into(),
            efforts: vec!["low".into(), "medium".into(), "high".into(), "max".into()],
            default_effort: None,
            ..ModelInfo::default()
        };
        assert_eq!(with_medium_no_vendor.resolved_default_effort().as_deref(), Some("medium"));

        let no_medium_valid_vendor = ModelInfo {
            id: "m3".into(),
            name: "M3".into(),
            efforts: vec!["low".into(), "high".into()],
            default_effort: Some("low".into()),
            ..ModelInfo::default()
        };
        assert_eq!(no_medium_valid_vendor.resolved_default_effort().as_deref(), Some("low"));

        let no_medium_no_vendor = ModelInfo {
            id: "m4".into(),
            name: "M4".into(),
            efforts: vec!["low".into(), "high".into(), "xhigh".into()],
            default_effort: None,
            ..ModelInfo::default()
        };
        assert_eq!(no_medium_no_vendor.resolved_default_effort().as_deref(), Some("high"));

        let no_medium_invalid_vendor = ModelInfo {
            id: "m5".into(),
            name: "M5".into(),
            efforts: vec!["low".into(), "high".into()],
            default_effort: Some("nonexistent".into()),
            ..ModelInfo::default()
        };
        assert_eq!(no_medium_invalid_vendor.resolved_default_effort().as_deref(), Some("high"));

        let no_efforts = ModelInfo {
            id: "m6".into(),
            name: "M6".into(),
            efforts: vec![],
            default_effort: Some("high".into()),
            ..ModelInfo::default()
        };
        assert_eq!(no_efforts.resolved_default_effort(), None);

        let catalog = ProviderCatalog {
            provider: "claude".into(),
            name: "Claude".into(),
            models: vec![ModelInfo {
                id: "claude-opus-5-5".into(),
                name: "Opus 5.5".into(),
                efforts: vec!["low".into(), "medium".into(), "high".into()],
                default_effort: None,
                is_default: true,
                ..ModelInfo::default()
            }],
        };
        let target = catalog.default_target().unwrap();
        assert_eq!(target.model, "claude-opus-5-5");
        assert_eq!(target.effort.as_deref(), Some("medium"));
    }

    #[test]
    fn thread_meta_last_turn_completed_at_is_backward_compatible() {
        let json = r#"{
            "id": "t-legacy",
            "title": "Legacy thread",
            "project_dir": ".",
            "target": { "provider": "claude", "model": "claude-sonnet-4" },
            "created_at": "2026-12-01T10:00:00Z",
            "updated_at": "2026-12-01T10:05:00Z"
        }"#;
        let meta: ThreadMeta = serde_json::from_str(json).unwrap();
        assert_eq!(meta.last_turn_completed_at, None);

        // When None, field is skipped during serialization.
        let serialized = serde_json::to_string(&meta).unwrap();
        assert!(!serialized.contains("last_turn_completed_at"));

        // When Some, round-trips cleanly.
        let mut with_ts = meta;
        let ts = "2026-12-01T10:15:00Z".parse::<DateTime<Utc>>().unwrap();
        with_ts.last_turn_completed_at = Some(ts);
        let round_trip: ThreadMeta = serde_json::from_str(&serde_json::to_string(&with_ts).unwrap()).unwrap();
        assert_eq!(round_trip.last_turn_completed_at, Some(ts));
    }

    #[test]
    fn thread_meta_remote_helpers_is_append_only_and_backward_compatible() {
        let legacy = r#"{
            "id": "t-legacy",
            "title": "Legacy thread",
            "project_dir": ".",
            "target": { "provider": "claude", "model": "claude-sonnet-4" },
            "created_at": "2026-12-01T10:00:00Z",
            "updated_at": "2026-12-01T10:05:00Z"
        }"#;
        let meta: ThreadMeta = serde_json::from_str(legacy).unwrap();
        assert!(meta.remote_helpers.is_empty());
        let serialized = serde_json::to_string(&meta).unwrap();
        assert!(!serialized.contains("remote_helpers"));

        let mut with_helpers = meta;
        with_helpers.remote_helpers.push(RemoteHelper {
            machine_id: "mac-1".into(),
            machine_name: "Mac Studio".into(),
            thread_id: "th-remote-1".into(),
            agent: Some("test-writer".into()),
            title: "test-writer: Run iOS tests".into(),
        });
        with_helpers.remote_helpers.push(RemoteHelper {
            machine_id: "linux-1".into(),
            machine_name: "Build Box".into(),
            thread_id: "th-remote-2".into(),
            agent: None,
            title: "sub-agent: Check release build".into(),
        });
        let encoded = serde_json::to_string(&with_helpers).unwrap();
        assert!(encoded.contains("remote_helpers"));
        let decoded: ThreadMeta = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.remote_helpers, with_helpers.remote_helpers);
        let raw: serde_json::Value = serde_json::from_str(&encoded).unwrap();
        assert!(raw["remote_helpers"][1].get("agent").is_none());
    }

    #[test]
    fn agent_info_paths_is_append_only_and_backward_compatible() {
        let legacy = serde_json::json!({
            "name": "code-reviewer",
            "description": "Reviews changes",
            "read_only": true,
            "source": "built-in"
        });
        let info: AgentInfo = serde_json::from_value(legacy).unwrap();
        assert!(info.paths.is_empty());
        let encoded = serde_json::to_value(&info).unwrap();
        assert!(encoded.get("paths").is_none());

        let mut scoped = info;
        scoped.paths = vec!["apps/desktop/src/**".into(), "*.tsx".into()];
        let encoded_scoped = serde_json::to_value(&scoped).unwrap();
        assert_eq!(encoded_scoped["paths"], serde_json::json!(["apps/desktop/src/**", "*.tsx"]));
        let roundtrip: AgentInfo = serde_json::from_value(encoded_scoped).unwrap();
        assert_eq!(roundtrip.paths, vec!["apps/desktop/src/**", "*.tsx"]);
    }
}
