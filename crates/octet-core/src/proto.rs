//! Messages exchanged over the local connection.
//!
//! Three conversations share the engine's socket, told apart by the first
//! message ([`Hello`]):
//! - a window (TUI, desktop app, `octet run`) sends [`UiFrame`]s and receives
//!   [`EngineFrame`]s;
//! - a thread's runner receives [`RunnerCommand`]s and sends [`RunnerMessage`]s;
//! - a terminal's host receives [`TerminalCommand`]s and sends
//!   [`TerminalMessage`]s;
//! - the browser's helper (one per Octet home) receives [`BrowserCommand`]s
//!   and sends [`BrowserMessage`]s.
//!
//! The protocol is only ever extended. A receiver that meets a message it does
//! not know logs it and carries on.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::event::{ApprovalDecision, Event, EventKind, Question, QuestionAnswer, Usage};
pub use crate::model::ThreadDraft;
use crate::model::{
    Account, AccountId, AccountKind, AgentInfo, Attachment, CommandInfo, Isolation, LibraryAgent,
    LibraryItem, LibraryKind, McpServerInfo, PermissionMode, Profile, ProviderCatalog, ProviderId,
    QueuedMessage, RemoteHelper, RemovedBuiltins, SkillInfo, Target, ThreadId, ThreadMeta, ThreadStatus,
};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Hello {
    pub role: Role,
    /// Version of the build that is connecting.
    pub version: String,
    pub protocol: u32,
    /// Set by runners: the thread they own.
    #[serde(default)]
    pub thread: Option<ThreadId>,
    /// Set by a terminal's host: the terminal it holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<TerminalInfo>,
    /// True for a background helper (such as Connect's link) rather than a
    /// person's interactive window: an automatic self-update does not wait for
    /// it to disconnect before handing over.
    #[serde(default, skip_serializing_if = "is_false")]
    pub background: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Ui,
    Runner,
    /// The small program that holds one terminal open (see [`TerminalInfo`]).
    Terminal,
    /// The small program that owns this Octet home's browser (one per home;
    /// see [`BrowserCommand`]). Its `Hello` carries nothing else. The engine
    /// takes it only on its own local socket: through Octet Connect the link
    /// says the greeting itself, as a window's.
    Browser,
}

/// The engine's answer to a [`Hello`].
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Welcome {
    pub version: String,
    pub protocol: u32,
    pub pid: u32,
    /// What this engine can do, by name (see [`CAPABILITIES`]). A window
    /// goes by this list, not by its own version: it hides what the engine
    /// it reached does not list. An engine from before the list says
    /// nothing.
    #[serde(default)]
    pub capabilities: Vec<String>,
}

/// What an engine of this build can do, by the names a window asks for
/// (`Welcome::capabilities`). Names are only ever added.
///
/// - `terminals`: terminals for threads (`Request::TerminalOpen` and the rest)
/// - `request_ids`: a request can be repeated safely (`UiFrame::request_id`)
/// - `sign_in`: signing in without a terminal (`Request::SignInStart`)
/// - `stay_on`: the switch that keeps the engine up (`Settings::stay_on`)
/// - `voice`: how dictation is set up is kept (`Settings::voice`)
/// - `folders`: the folders of this computer can be listed (`Request::Folders`)
/// - `connect`: what other devices may do here is a setting (`Settings::connect`)
/// - `shared`: what the person's machines have in common can be listed, handed
///   out and taken in (`Request::SharedList`, `SharedGet`, `SharedApply`)
/// - `shared_secrets`: API-key accounts and the person's own tool servers are
///   part of that, sealed (`account`, `tool_server`); a tool server can be
///   kept on this computer only (`Settings::local_mcp_servers`); and an item
///   is taken in only if what it replaces is still here (`SharedItem::was`)
/// - `accounts_elsewhere`: each machine tells the others which subscriptions it
///   is signed in to (the kind `signed_in`); the ones this machine lacks are
///   listed (`Request::AccountsElsewhere`, `Notification::AccountsElsewhere`)
///   and can be signed in here under the same id (`SignInStart::account`)
/// - `projects`: projects can be cloned onto this computer (`Request::ProjectClone`,
///   `ProjectCloneCancel`) into a folder of its own (`Settings::projects_dir`),
///   and where a project came from can be asked (`Request::ProjectOrigin`)
/// - `attachments`: a window elsewhere can put a file on this computer to attach
///   it (`Request::AttachmentPut`) and fetch a file a thread's history names
///   (`Request::AttachmentGet`)
/// - `adopt`: a conversation read elsewhere can be continued here as a new
///   thread (`Request::ThreadAdopt`)
/// - `services`: the programs and services accounts can be added for here can
///   be asked (`Request::Services`), for a window with no Octet of its own
/// - `dictation`: a window that cannot turn speech into text itself (the
///   phone app) can hand this computer a recording in pieces and have it
///   written down here (`Request::DictationPut`, `DictationWrite`,
///   `DictationStop`), and ask for the speech models here
///   (`Request::SpeechModels`) and the services' (`Request::CloudSpeechModels`)
/// - `browser`: each thread has a browser of its own on this computer; a
///   window can open a page in it, list its tabs, follow one as pictures,
///   take over and use it, and hand it back (`Request::BrowserOpen` and the
///   rest, `Notification::BrowserFrame`, `BrowserTabs`, `BrowserState`)
/// - `browser_servers`: the servers a thread's own programs are running on
///   this computer can be listed (`Request::BrowserServers`)
/// - `browser_kept`: a thread's browser can keep the sign-ins of its project
///   on this computer (`Request::BrowserKeep`, `BrowserForget`;
///   `BrowserState::kept`, `kept_any`)
/// - `browser_download`: which browser this computer's threads use can be
///   asked, and when it has none, Google's browser for testing can be
///   downloaded into Octet's own folder here and removed again
///   (`Request::BrowserStatus`, `BrowserInstall`, `BrowserInstallCancel`,
///   `BrowserRemove`, `Notification::BrowserInstall`)
/// - `guard`: the guard against catastrophic commands and its switch
///   (`Settings::guard`)
/// - `carry_on`: a thread can wait to carry on by itself after a limit, an
///   overload or a lost connection (`ThreadMeta::waiting`), and the wait
///   can be cut short or called off (`Request::ContinueNow`, `CancelWait`;
///   `Settings::wait_for_reset`, `longest_wait`)
/// - `written_texts`: a small model of the thread's own account can suggest
///   a commit message or a pull request's title and text (`Request::Propose`),
///   and writes a new thread's name after its first answer
///   (`ThreadMeta::title_auto`); both behind `Settings::written_names`
/// - `step_changes`: what changed in each step of a thread can be asked
///   (`Request::Diff`'s `from` and `to`), and every answer lists the steps
///   (`DiffView::steps`, `no_steps`)
/// - `queue_held`: a thread's queue that waits for the user after a stop or a
///   failure says so (`ThreadSnapshot::queue_held`), and can be let go on
///   (`Request::ResumeQueue`)
/// - `queue_edit`: a message that is still queued can be changed
///   (`Request::EditQueued`)
/// - `clear`: a thread can start a new conversation from here, its AI
///   remembering nothing of what was said before (`Request::Clear`,
///   `EventKind::Cleared`)
/// - `claude_keeps_memory`: the switch for going back or forking at a point
///   inside Claude Code's own conversation (`Settings::claude_keeps_memory`)
/// - `codex_shared`: the Codex accounts on this computer share one store of
///   conversations (`Settings::codex_shared`, `Account::sharing`)
/// - `no_project`: a thread can be started without a project folder
///   (`Request::ThreadCreate` with an empty `project_dir`;
///   `ThreadMeta::no_project`), and `EventKind::Note` may stand in a log
/// - `sign_in_terminal`: a program's own sign-in can run in a terminal of the
///   engine's that belongs to no thread, shown only in the window that asked
///   (`Request::SignInTerminal`, `Notification::TerminalEnded`); Antigravity's
///   sign-in is followed without one (`SignInStep::ends_with_code`)
/// - `pull_requests`: the branch each thread's folder is on and the pull
///   request of that branch on GitHub can be asked (`Request::PullRequests`),
///   and windows are told when what the engine knows of it changes
///   (`Notification::ThreadGit`)
/// - `provider_updates`: the version of each subscription's program on this
///   computer and the newest its maker has out can be asked
///   (`Request::ProviderVersions`, `Notification::ProviderVersion`), and a
///   program can be updated (`Request::ProviderUpdate`,
///   `Notification::ProviderUpdate`), switched by `Settings::provider_updates`
/// - `thread_delete`: a thread can be deleted for good, with its sub-agent
///   threads, the own folder of a thread without a project and, when asked,
///   its own copy of the project (`Request::ThreadDelete`,
///   `Notification::ThreadDeleted`); what that would take with it can be
///   asked first (`Request::ThreadDeleteLook`)
/// - `browser_more`: a thread's browser also loads a page ignoring its cache
///   and stops loading (`BrowserGo::HardReload`, `BrowserGo::Stop`,
///   `BrowserTab::loading`, `BrowserLoad::Stopped`), zooms its pages
///   (`Request::BrowserSet`'s `zoom`, `BrowserState::zoom`), finds text on a
///   page (`Request::BrowserFind`, `Request::BrowserFindStop`) and gives a
///   picture of a page to the person (`Request::BrowserShot`)
/// - `library_edit`: agents, skills and commands can be read, changed,
///   added, removed and brought back (`Request::LibraryRead`, `LibrarySave`,
///   `LibraryDelete`, `LibraryRestore`, `Response::LibraryItem`); the
///   lists say which are Octet's own and which of those are changed
///   (`AgentInfo`, `SkillInfo`, `CommandInfo`: `builtin`, `changed`), and
///   the settings which of Octet's own were removed
///   (`Settings::removed_builtins`)
/// - `usage_check`: an account's limits can be read from its program
///   without a thread (`Request::UsageCheck`); an account says when its
///   limits were last read (`Account::usage_checked_at`) and whether they
///   can be checked so (`Account::usage_check`)
/// - `provider_install`: the list of programs also names those that are not
///   installed, with their maker's installer or page (`ProviderVersion::install`,
///   `ProviderVersion::page`); Claude Code and Codex can be installed
///   (`Request::ProviderInstall`, told as an update is; Antigravity too
///   since 1.6.0, by an engine that lists its installer), and an install or an
///   update under way can be stopped (`Request::ProviderInstallCancel`);
///   updating is no longer for the computer itself only
/// - `project_pages`: the engine keeps the projects of this computer, each
///   with a name and a pin, and lists them saying whether each folder is
///   still there (`Request::ProjectList`, `ProjectSet`, `Notification::Projects`);
///   a project can be removed with all its threads, its files staying
///   (`Request::ProjectRemove`)
/// - `project_merge`: a project's threads can be seen together, each with
///   what it has to merge and whether that would clash (`Request::ProjectWork`,
///   `Notification::ProjectWork`); the project's work can be brought into a
///   thread's copy and a combining left open there undone
///   (`Request::ThreadUpdate`, `ThreadUpdateUndo`, `Response::Clash`); every
///   thread can be merged in one go (`Request::ProjectMergeAll`), with a
///   command of the project's run after it (`ProjectSet::check`,
///   `ProjectInfo::check`); the project's branch can be pushed
///   (`Request::ProjectPush`); and a merge that would clash is refused
///   before anything is touched (`Request::Merge`)
/// - `github_accounts`: the engine keeps GitHub accounts, a login of the
///   person's own `gh` or a pasted token in the key store (`Request::GithubAccounts`,
///   `GithubLogins`, `GithubAccountAdd`, `GithubAccountRemove`,
///   `Notification::GithubAccounts`); a project knows its repository and the
///   account it runs as (`ProjectInfo::repository`, `remote`, `over_ssh`,
///   `github_account`; `Request::ProjectRepositorySet`, `ProjectRepositoryCreate`),
///   and git and `gh` act on it as that account; an account's repositories
///   can be listed (`Request::GithubRepositories`) and fetched as it
///   (`ProjectClone::account`); what the project's branch has not brought
///   in yet is counted (`ProjectWork::to_pull`) and brought in (`Request::ProjectPull`)
/// - `project_servers`: a project's servers, each with an SSH key kept in
///   the key store and used only inside the engine (`Request::Servers`,
///   `ServerAdd`, `ServerSet`, `ServerRemove`, `ServerLock`, `ServerUnlock`,
///   `ServerForgetHost`, `Notification::Servers`); the AI of the project's
///   threads runs commands and sends files there through Octet's own tools
///   (`Request::ServerTool`), each use asked of the person
/// - `secrets`: the person's named secrets on this computer, their values
///   kept in the key store and sealed with one lock where it is needed
///   (`Request::Secrets`, `SecretAdd`, `SecretSet`, `SecretChange`,
///   `SecretRemove`, `SecretUnlock`, `SecretLock`, `SecretPassphrase`,
///   `SecretAskOnce`, `Notification::Secrets`); no answer or notice ever holds a value
/// - `questions`: the AI's questions with choices (`EventKind::QuestionRequest`,
///   `QuestionResolved`, `ThreadMeta::asks_question`), answered or closed
///   by a window (`Request::Answer`); Octet's own tool `ask` reaches the
///   engine as `Request::AskTool`
/// - `project_send`: a project folder can be copied here from another computer
///   of the person's, in pieces (`Request::ProjectTake`), and unpacked like a
///   clone
/// - `self_update`: Octet on this computer can check for signed releases of
///   itself (`Request::OctetUpdateCheck`), install and hand over to a newer
///   version (`Request::OctetUpdate`, `Notification::OctetUpdate`), and keep
///   itself up to date automatically (`Settings::auto_update`)
/// - `sign_in_again`: an account of this computer whose sign-in ran out can
///   be signed in again in its own folder without adding a new account
///   (`SignInStart::again`)
/// - `project_files`: a project in this computer's projects folder can be
///   removed with its folder and files, deleted for good after its threads
///   (`Request::ProjectRemove::files`, `ProjectInfo::files_removable`); a
///   folder that could not be deleted whole is said
///   (`Notification::ProjectFilesKept`)
/// - `thread_sign_in`: a thread whose subscription account is signed out waits
///   with `WaitReason::SignedOut`, holds messages sent meanwhile in its queue,
///   and automatically carries on once the account signs in again
/// - `extra_dirs`: extra folders can be linked to a project or thread as read
///   context (`ThreadMeta::extra_dirs`, `Settings::project_extra_dirs`,
///   `Request::ThreadExtraDirsSet`, `Request::ProjectExtraDirsSet`)
/// - `auto_compact`: threads can compact automatically once their context
///   reaches a chosen fullness (`Settings::auto_compact_percent`,
///   `Settings::auto_compact_by_provider`)
/// - `side_question`: a read-only side question thread can be opened beside an
///   existing thread with its own model and a snapshot of the thread's history
///   (`Request::ThreadSideCreate`, `ThreadMeta::side_of`, `ThreadMeta::side_history_seq`)
/// - `project_relocate`: a thread without a git worktree copy can be moved to
///   another project folder (`Request::ThreadMoveProject`), and a project whose
///   folder moved on disk can be re-pointed to the new folder
///   (`Request::ProjectRelocate`, `Response::ProjectRelocated`)
/// - `draft_sync`: unsent composer drafts sync across devices via the thread's
///   engine (`ThreadSnapshot::draft`, `Request::ThreadDraftSet`,
///   `Response::ThreadDraft`, `Notification::ThreadDraft`)
/// - `force_stop`: a hung or silent turn can be force-stopped immediately
///   without waiting for graceful shutdown (`Request::ThreadForceStop`,
///   `Notification::HelperSilent`, `EventKind::HelperSilent`)
/// - `pr_extras`: checks and review comments of a thread's pull request can
///   be inspected (`Request::PullRequestDetails`), and failed GitHub Actions
///   workflow runs can be re-run (`Request::PullRequestRerunFailed`)
/// - `port_forward`: a window on another computer can open a loopback-only
///   TCP tunnel to a local dev server port on this computer
///   (`Request::PortOpen`, `PortWrite`, `PortClose`; `Response::PortOpened`;
///   `Notification::PortData`, `PortClosed`)
/// - `alert_controls`: phone alerts can be paused while active at this
///   computer (`Request::DesktopActive`, `Settings::alert_prefs`), filtered by
///   kind (`AlertKind`), and muted per thread (`ThreadMeta::muted`,
///   `Request::ThreadMute`)
/// - `automation_extras`: automations can run once at a chosen date and time
/// - `automation_extras`: automations can run once at a specific date/time
///   (`Schedule::Once`), reuse the same thread with a fresh conversation
///   (`Automation::reuse_thread`, `Automation::thread_id`), override
///   reasoning effort (`Automation::effort`), gate scheduled runs with a shell
///   command (`Automation::gate_command`, `Automation::last_gate_skipped_at`),
///   stay quiet on unchanged runs (`Automation::quiet_if_unchanged`), keep only
///   the latest run pinned (`Automation::single_pin`), and follow the newest
///   model version in a family (`Automation::follow_model`)
/// - `synced_app_settings`: app preferences (`finish_sound`, `enter_steers`,
///   `shortcuts`, `diff_layout`, `list_arrange`, `show_archived`,
///   `search_archived`, `voice_languages`) are kept in `Settings` and synced
///   across Octet Connect devices along with the other shared switches
/// - `hard_queue`: a queued message can wait until both the main thread and
///   all active child sub-agents finish (`QueuedMessage::wait_for_helpers`,
///   `Request::Send::wait_for_helpers`, `RunnerCommand::HelpersBusy`)
/// - `promote_worktree`: an idle thread working in the project folder can be
///   moved into its own git worktree copy even after history exists
///   (`Request::ThreadPromoteWorktree`)
/// - `pr_check_logs`: failing GitHub Actions check logs can be fetched bounded
///   on demand (`Request::PrCheckLog`, `Response::PrCheckLog`)
/// - `notify_user`: a running thread's AI can send a non-blocking mid-turn
///   progress note/alert (`Request::NotifyUser`, `RunnerCommand::AgentNotice`,
///   `EventKind::AgentNotice`, `AlertKind::Notice`)
/// - `remote_delegate`: a thread can delegate a sub-agent onto another computer
///   in Octet Connect with first-time per-`(thread, machine)` approval and
///   linked tracking on the parent thread (`ThreadMeta::remote_helpers`,
///   `Request::DelegateRemoteApprove`, `Request::RegisterRemoteHelper`)
/// - `voice_cleanup`: dictated text can optionally be cleaned up for grammar,
///   punctuation and technical terms using a small model
///   (`Settings::voice_cleanup`, `Request::DictationCleanup`)
/// - `computer_use`: opt-in per-machine desktop control for threads, with live
///   window/display watching, user takeover/pause/emergency stop, and optional
///   sandboxed desktop backends (`Settings::computer_use`,
///   `Request::ComputerStatus` and the rest, `Notification::ComputerState`,
///   `ComputerFrame`, `ComputerAlert`)
/// - `tool_search`: opt-in experimental on-demand tool loading settings, synced
///   across Connect with per-machine override support (`Settings::tool_search_api`,
///   `Settings::claude_tool_search`, `Settings::mcp_tool_gateway`)
/// - `wait_auto_continue`: a waiting thread can toggle whether Octet carries on
///   automatically when its wait ends (`Waiting::auto_continue`,
///   `Request::SetWaitAutoContinue`)
pub const CAPABILITIES: [&str; 68] = [
    "terminals",
    "request_ids",
    "sign_in",
    "stay_on",
    "voice",
    "folders",
    "connect",
    "shared",
    "shared_secrets",
    "accounts_elsewhere",
    "projects",
    "attachments",
    "adopt",
    "services",
    "dictation",
    "browser",
    "browser_servers",
    "browser_kept",
    "browser_download",
    "guard",
    "carry_on",
    "written_texts",
    "step_changes",
    "queue_held",
    "queue_edit",
    "clear",
    "claude_keeps_memory",
    "codex_shared",
    "no_project",
    "sign_in_terminal",
    "pull_requests",
    "provider_updates",
    "thread_delete",
    "browser_more",
    "library_edit",
    "usage_check",
    "provider_install",
    "project_pages",
    "project_merge",
    "github_accounts",
    "project_servers",
    "secrets",
    "questions",
    "project_send",
    "self_update",
    "sign_in_again",
    "project_files",
    "thread_sign_in",
    "extra_dirs",
    "auto_compact",
    "side_question",
    "project_relocate",
    "draft_sync",
    "force_stop",
    "pr_extras",
    "port_forward",
    "alert_controls",
    "automation_extras",
    "synced_app_settings",
    "hard_queue",
    "promote_worktree",
    "pr_check_logs",
    "notify_user",
    "remote_delegate",
    "voice_cleanup",
    "computer_use",
    "tool_search",
    "wait_auto_continue",
];

/// Maximum decoded byte length of a single `Request::PortWrite` chunk (64 KiB).
pub const PORT_WRITE_MAX_BYTES: usize = 64 * 1024;

/// The largest unsent thread draft accepted by `Request::ThreadDraftSet` (256 KiB).
pub const DRAFT_MAX_BYTES: usize = 256 * 1024;

/// The longest a project's name may be, in characters (`Request::ProjectSet`).
pub const PROJECT_NAME_MAX: usize = 80;
/// The longest a project's check command may be, in characters
/// (`Request::ProjectSet`'s `check`).
pub const PROJECT_CHECK_MAX: usize = 500;
/// The most of what a project's check command printed that is kept, in
/// characters: the end of it (`MergeCheck::said`).
pub const PROJECT_CHECK_SAID: usize = 4000;

/// The most text one piece of `Request::AttachmentPut` may carry (base64).
pub const ATTACHMENT_PUT_PIECE: usize = 256 * 1024;
/// The most bytes of a file one `Response::AttachmentPiece` carries.
pub const ATTACHMENT_GET_PIECE: usize = 192 * 1024;
/// The largest file that can be put on, or fetched from, a computer this
/// way (25 MiB).
pub const ATTACHMENT_MOST: u64 = 25 * 1024 * 1024;
/// The most messages `Request::ThreadAdopt` brings in.
pub const ADOPT_MESSAGES: usize = 5_000;
/// The most text those messages may be together (8 MiB of UTF-8).
pub const ADOPT_TEXT: usize = 8 * 1024 * 1024;

// ───────────────────────── window ↔ engine ─────────────────────────

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct UiFrame {
    pub id: u64,
    pub req: Request,
    /// A name the window made up for this request (1 to 64 characters),
    /// for windows whose connection may drop: sending the same request
    /// again under the same name does nothing a second time and is given
    /// the first answer. The same name on a different request is refused.
    /// Left out, a request is simply done, as it always was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}

/// The longest a [`UiFrame::request_id`] may be, in characters.
pub const REQUEST_ID_MAX: usize = 64;

/// What sending a request a second time means (see [`UiFrame::request_id`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Repeat<'a> {
    /// It only reads, belongs to the connection it came over, or does the
    /// same thing however often it is done: it is simply done again.
    Again,
    /// It changes a thread: remembered with that thread.
    Thread(&'a str),
    /// It changes something else: remembered for the whole engine.
    Engine,
    /// As `Engine`, but remembered only while the engine runs and never
    /// written down: what it carries is nobody else's business (what is
    /// typed into a terminal, a sign-in's address and code).
    Unwritten,
}

impl Request {
    /// Which side of [`Repeat`] this request is on. Every request is named
    /// here, with no "everything else": one that is added later does not
    /// build until somebody has decided.
    pub fn repeat(&self) -> Repeat<'_> {
        match self {
            Request::ThreadList { .. }
            | Request::PrCheckLog { .. }
            | Request::ThreadSubscribe { .. }
            | Request::ThreadUnsubscribe { .. }
            | Request::AccountList
            | Request::Catalog { .. }
            | Request::Status
            | Request::Defaults
            | Request::Shutdown { .. }
            | Request::ProfileList
            | Request::Settings
            | Request::Agents { .. }
            | Request::Diff { .. }
            | Request::RewindPoints { .. }
            | Request::Skills { .. }
            | Request::Commands { .. }
            | Request::HouseRules
            | Request::Memory { .. }
            | Request::Search { .. }
            | Request::Export { .. }
            | Request::UsageHistory { .. }
            | Request::Importable { .. }
            | Request::Automations
            | Request::McpServers { .. }
            | Request::McpTest { .. }
            | Request::Quit {}
            | Request::Terminals { .. }
            | Request::TerminalAttach { .. }
            | Request::TerminalDetach { .. }
            | Request::TerminalResize { .. }
            | Request::TerminalClose { .. }
            | Request::SignInCancel { .. }
            | Request::Folders { .. }
            | Request::AccountsElsewhere {}
            | Request::Services {}
            | Request::SharedList {}
            | Request::SharedGet { .. }
            // Taking in what is there already changes nothing.
            | Request::SharedApply { .. }
            | Request::ProjectOrigin { .. }
            // A clone that is no longer under way is not stopped again.
            | Request::ProjectCloneCancel { .. }
            // Dropping a pack twice changes nothing.
            | Request::ProjectPackDrop { .. }
            // A piece that was taken already is taken again as nothing: the
            // copy knows by its own id and the piece's number.
            | Request::ProjectTake { .. }
            // Setting the full list of extra context folders is idempotent.
            | Request::ThreadExtraDirsSet { .. }
            | Request::ProjectExtraDirsSet { .. }
            // Moving a thread to a project folder is idempotent.
            | Request::ThreadMoveProject { .. }
            // Setting a thread's draft with a timestamp is idempotent (newest wins).
            | Request::ThreadDraftSet { .. }
            // Force-stopping an already stopped thread is idempotent.
            | Request::ThreadForceStop { .. }
            // Closing a forwarded tunnel is idempotent.
            | Request::PortClose { .. }
            // Muting/unmuting a thread and desktop-active heartbeats are idempotent.
            | Request::ThreadMute { .. }
            | Request::DesktopActive {}
            // A piece that was taken already is taken again as nothing: the
            // upload knows by its own id and the piece's number.
            | Request::AttachmentPut { .. }
            | Request::AttachmentGet { .. }
            // Nothing of a dictation is remembered, not even its answer
            // (that is the text): a piece taken already is taken again as
            // nothing (the recording knows by its own id and the piece's
            // number); writing down a recording that is being written down
            // waits for the same answer, and one that has been answered is
            // no longer here, which is said; giving up twice is giving up
            // once; the two lists only read.
            | Request::DictationPut { .. }
            | Request::DictationWrite { .. }
            | Request::DictationStop { .. }
            | Request::SpeechModels {}
            | Request::CloudSpeechModels {}
            // A thread's browser: listing and following are looking (or the
            // connection's own bookkeeping); taking over twice is taking
            // over once, and so is handing back; a size set twice is that
            // size; a tab closed already is said to be closed.
            | Request::BrowserTabs { .. }
            | Request::BrowserAttach { .. }
            | Request::BrowserDetach { .. }
            | Request::BrowserAck { .. }
            | Request::BrowserControl { .. }
            | Request::BrowserSet { .. }
            | Request::BrowserClose { .. }
            // Clearing the mark twice clears it once; a picture only looks.
            | Request::BrowserFindStop { .. }
            | Request::BrowserShot { .. }
            // The servers a thread's programs run are read from the system
            // at that moment; a switch set twice is set; forgetting twice
            // is forgetting once.
            | Request::BrowserServers { .. }
            | Request::BrowserKeep { .. }
            | Request::BrowserForget { .. }
            // Which browser is used is read at that moment; a download that
            // is no longer under way is not stopped again; removing what is
            // not there any more is said to be done.
            | Request::BrowserStatus {}
            | Request::BrowserInstallCancel {}
            | Request::BrowserRemove {}
            // A suggestion changes nothing: asked again, it is written again.
            | Request::Propose { .. }
            // What is known of the threads' branches and pull requests is
            // only read (a look it may start changes nothing either).
            | Request::PullRequests { .. }
            | Request::PullRequestDetails { .. }
            // The versions of the programs are only read (a look it may
            // start changes nothing either).
            | Request::ProviderVersions { .. }
            // Checking for a newer Octet only reads and caches the answer.
            | Request::OctetUpdateCheck { .. }
            // What deleting a thread would take with it is only read.
            | Request::ThreadDeleteLook { .. }
            // An agent, skill or command is only read; bringing one of
            // Octet's own back twice brings it back once.
            | Request::LibraryRead { .. }
            | Request::LibraryRestore { .. }
            // Asking an account's program for its limits twice reads them
            // twice; nothing else changes (and two at once are one ask).
            | Request::UsageCheck { .. }
            // Stopping an install twice stops it once.
            | Request::ProviderInstallCancel { .. }
            // The projects are only read (whether each folder is there is
            // looked at afresh).
            | Request::ProjectList {}
            // A project's threads and branches are only read (the fetch it
            // may start changes no branch of the person's).
            | Request::ProjectWork { .. }
            // The GitHub accounts, `gh`'s logins and an account's
            // repositories are only read (the repositories are never kept).
            | Request::GithubAccounts {}
            | Request::GithubLogins {}
            | Request::GithubRepositories { .. }
            // A project's servers are only read (no key, only its public half).
            | Request::Servers { .. }
            // The secrets are only read (names, notes, rules, never a value).
            | Request::Secrets {}
            // Computer Use: status, window list, thread state, watching live
            // frames, acknowledging frames, and idempotent takeover/pause/revoke
            // controls.
            | Request::ComputerStatus {}
            | Request::ComputerWindows { .. }
            | Request::ComputerState { .. }
            | Request::ComputerFollow { .. }
            | Request::ComputerUnfollow { .. }
            | Request::ComputerFrameAck { .. }
            | Request::ComputerControl { .. } => Repeat::Again,

            Request::Send { thread, .. }
            | Request::Steer { thread, .. }
            | Request::Dequeue { thread, .. }
            // Letting a held queue go on twice lets it go on once (the second
            // finds nothing held); a message changed twice to the same text
            // is that text; a new conversation asked twice is one.
            | Request::ResumeQueue { thread }
            | Request::EditQueued { thread, .. }
            | Request::Clear { thread }
            | Request::Interrupt { thread }
            // Carrying on twice is carrying on once: the wait is gone after
            // the first; calling it off twice is calling it off once.
            | Request::ContinueNow { thread }
            | Request::CancelWait { thread }
            | Request::SetWaitAutoContinue { thread, .. }
            | Request::Approve { thread, .. }
            // An answer given twice: the second finds the question resolved.
            | Request::Answer { thread, .. }
            | Request::SetTarget { thread, .. }
            | Request::SetAccount { thread, .. }
            | Request::SetPermission { thread, .. }
            | Request::Rename { thread, .. }
            | Request::Archive { thread, .. }
            | Request::SetProfile { thread, .. }
            | Request::Delegate { parent: thread, .. }
            | Request::SetIsolation { thread, .. }
            | Request::Commit { thread, .. }
            | Request::Push { thread }
            | Request::PullRequest { thread, .. }
            | Request::PullRequestRerunFailed { thread, .. }
            | Request::Merge { thread }
            // Bringing the project's work in twice brings it in once (the
            // second finds it there); undoing twice undoes once.
            | Request::ThreadUpdate { thread, .. }
            | Request::ThreadUpdateUndo { thread }
            | Request::Rewind { thread, .. }
            | Request::Fork { thread, .. }
            | Request::ThreadSideCreate { thread, .. }
            | Request::Compact { thread }
            | Request::Pin { thread, .. }
            | Request::MarkRead { thread, .. }
            | Request::TerminalOpen { thread, .. } => Repeat::Thread(thread),

            Request::ThreadCreate { .. }
            | Request::AccountAdd { .. }
            | Request::AccountRemove { .. }
            | Request::AccountRename { .. }
            | Request::AccountPause { .. }
            | Request::ProfilePut { .. }
            | Request::ProfileRemove { .. }
            | Request::SetSettings { .. }
            | Request::SetHouseRules { .. }
            | Request::SetMemory { .. }
            | Request::Remember { .. }
            | Request::Import { .. }
            | Request::AutomationPut { .. }
            | Request::AutomationRemove { .. }
            | Request::AutomationRun { .. }
            // Sent again, it is answered with the first clone's id: one clone.
            | Request::ProjectClone { .. }
            // Sent again, it is answered with the first pack's id: one pack.
            | Request::ProjectPack { .. }
            // Sent again, it is answered with the first thread: one thread.
            | Request::ThreadAdopt { .. }
            // Sent again, it is answered as the first: one download (a
            // second one, asked anew, would fetch the whole browser again).
            | Request::BrowserInstall {}
            // Sent again, it is answered as the first: one update, one install.
            | Request::ProviderUpdate { .. }
            | Request::ProviderInstall { .. }
            // Sent again, it is answered as the first: one Octet self-update.
            | Request::OctetUpdate {}
            // Unlike `Archive`, not remembered with the thread: what is
            // remembered with a thread goes with it, and its deletion's
            // answer must outlive it (sent again, it is answered as the
            // first, not with "There is no such thread.").
            | Request::ThreadDelete { .. }
            // Sent again, it is answered as the first: a rename done once
            // (the second would find the old name gone), and a deletion done
            // once (a second would take what the first brought to light: one
            // of Octet's own that the person's file had replaced).
            | Request::LibrarySave { .. }
            | Request::LibraryDelete { .. }
            // Sent again, it is answered as the first: a later change of the
            // same project by another window is not undone by it.
            | Request::ProjectSet { .. }
            // As `ThreadDelete`: answered as the first, its threads gone.
            | Request::ProjectRemove { .. }
            // Sent again, it is answered as the first: one relocation.
            | Request::ProjectRelocate { .. }
            // Sent again, it is answered as the first: one merge of the
            // threads, one check run, one push.
            | Request::ProjectMergeAll { .. }
            | Request::ProjectPush { .. }
            // Sent again, it is answered as the first: one bringing in.
            | Request::ProjectPull { .. }
            // Sent again, it is answered as the first: one account kept,
            // one removed (its key with it), one repository named, one
            // repository made on GitHub. (No answer holds a token.)
            | Request::GithubAccountAdd { .. }
            | Request::GithubAccountRemove { .. }
            | Request::ProjectRepositorySet { .. }
            | Request::ProjectRepositoryCreate { .. }
            // Sent again, it is answered as the first: one server kept (one
            // key made), one changed, one removed (its key with it), one
            // locked, one identity forgotten. No answer holds a private key.
            | Request::ServerAdd { .. }
            | Request::ServerSet { .. }
            | Request::ServerRemove { .. }
            | Request::ServerLock { .. }
            | Request::ServerForgetHost { .. }
            // As a server's: one secret changed, one removed (its value
            // with it), the secrets locked. No answer holds a value.
            | Request::SecretChange { .. }
            | Request::SecretRemove { .. }
            | Request::SecretLock {}
            // Opening a loopback port forward tunnel creates one tunnel.
            | Request::PortOpen { .. }
            // Promoting a folder-mode thread into its own worktree copy creates one copy.
            | Request::ThreadPromoteWorktree { .. } => Repeat::Engine,

            Request::TerminalInput { .. } | Request::SignInStart { .. } | Request::SignInCode { .. } => {
                Repeat::Unwritten
            }
            // Sent again, it is answered as the first: one sign-in program.
            // Nothing of it is written down.
            Request::SignInTerminal { .. } => Repeat::Unwritten,
            // Opening a page twice opens two tabs, and going back twice goes
            // back two pages: each is done once. What they carry (an
            // address, typed text, a dialog's answer) and what they answer
            // (the page's address) are nobody else's business: never
            // written down.
            Request::BrowserOpen { .. }
            | Request::BrowserInput { .. }
            | Request::BrowserGo { .. }
            | Request::BrowserDialog { .. } => Repeat::Unwritten,
            // Finding the next match twice goes two matches on; the text
            // looked for (the page's words) is never written down.
            Request::BrowserFind { .. } => Repeat::Unwritten,
            // One of the AI's browser tools: each call is done once (a click
            // clicked twice is two clicks), and what it carries and answers
            // (addresses, typed text, scripts, the page's words) is never
            // written down.
            Request::BrowserTool { .. } => Repeat::Unwritten,
            // A passphrase, as a sign-in's code: never kept, never written
            // down, never logged.
            Request::ServerUnlock { .. } => Repeat::Unwritten,
            // One of the AI's server tools: each call is done once (a command
            // run twice is run twice), and what it carries and answers (the
            // command, the server's output) is never written down.
            Request::ServerTool { .. } => Repeat::Unwritten,
            // A secret's value and the secrets' passphrase, as a server's
            // passphrase: never kept, never written down, never logged.
            // (Sent again, each is done again: the same value kept twice is
            // that value; opening what is open, or setting a passphrase that
            // is set, is said to be done or refused.)
            Request::SecretAdd { .. }
            | Request::SecretSet { .. }
            | Request::SecretUnlock { .. }
            | Request::SecretAskOnce { .. }
            | Request::SecretPassphrase { .. } => Repeat::Unwritten,
            // One of the AI's secret tools, as a server tool: each call is
            // done once, and what it carries and answers (the command, what
            // it printed) is never written down.
            Request::SecretTool { .. } => Repeat::Unwritten,
            // Octet's own tool `ask`, as a server tool: each call is one
            // question, and what it carries and answers is the AI's and the
            // person's business only: never written down.
            Request::AskTool { .. } => Repeat::Unwritten,
            // Octet's own tool `notify_user`: called by the thread's own MCP
            // tool server on this computer; never written down in the journal.
            Request::NotifyUser { .. } => Repeat::Unwritten,
            // Cross-machine delegation approval and linked helper registration:
            // called only by the thread's own MCP tool server on this computer;
            // never written down in the journal.
            Request::DelegateRemoteApprove { .. } | Request::RegisterRemoteHelper { .. } => {
                Repeat::Unwritten
            }
            // Raw TCP bytes written to a forwarded loopback dev server:
            // never logged or written down.
            Request::PortWrite { .. } => Repeat::Unwritten,
            // Dictated text sent for optional grammar and spelling cleanup:
            // never logged or written down to the database.
            Request::DictationCleanup { .. } => Repeat::Unwritten,
            // Computer Use live input, sandbox lifecycle actions, and AI tools:
            // each call is done once, and typed text or tool payloads are never
            // written down in the journal.
            Request::ComputerInput { .. }
            | Request::ComputerSandbox { .. }
            | Request::ComputerTool { .. } => Repeat::Unwritten,
        }
    }
}

/// What a request does, seen from another device that reaches this
/// computer through Octet Connect (see [`Request::access`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// It only reads, or is the bookkeeping of looking.
    Look,
    /// It changes something, starts something or types somewhere: only for
    /// a device that may do everything.
    Act,
    /// Only at the computer itself, never from another device.
    Here,
}

impl Request {
    /// Which side of [`Access`] this request is on. Every request is named
    /// here, with no "everything else": one that is added later does not
    /// build until somebody has decided what another device may do with it.
    pub fn access(&self) -> Access {
        match self {
            // Stopping Octet, and registering an account whose key or login
            // folder the window made on its own disk.
            Request::Quit {} | Request::Shutdown { .. } | Request::AccountAdd { .. } => Access::Here,
            // The shared set is carried by this computer's own link and by
            // nothing else: no device lists, reads or writes it from outside.
            Request::SharedList {} | Request::SharedGet { .. } | Request::SharedApply { .. } => Access::Here,
            // The AI's browser tools are asked by the thread's own tool
            // server on this computer, never by another device.
            Request::BrowserTool { .. } => Access::Here,
            // A program's own sign-in in a terminal: it starts a program and
            // takes typing, as a terminal and a sign-in do, and what it
            // shows and takes may be a login. Only at the computer itself.
            Request::SignInTerminal { .. } => Access::Here,
            // A pasted GitHub token: its key-store entry was written by the
            // window on this computer's own disk, as an API key's is.
            Request::GithubAccountAdd { kind: GithubAccountKind::Token, .. } => Access::Here,
            // A server whose key the window or the terminal command wrote
            // into the key store on this computer's own disk; the passphrase
            // that opens a key; the AI's server tools, asked by the thread's
            // own tool server on this computer.
            Request::ServerAdd { make: false, .. } | Request::ServerUnlock { .. } | Request::ServerTool { .. } => {
                Access::Here
            }
            // A secret's value and the secrets' passphrase are typed at this
            // computer and go only to its own engine, as a server's
            // passphrase does.
            Request::SecretAdd { .. }
            | Request::SecretSet { .. }
            | Request::SecretUnlock { .. }
            | Request::SecretAskOnce { .. }
            | Request::SecretPassphrase { .. } => Access::Here,
            // The AI's secret tools, as its server tools: asked by the
            // thread's own tool server on this computer.
            Request::SecretTool { .. } => Access::Here,
            // Octet's own tool `ask`, as its server tools: asked by the
            // thread's own tool server on this computer.
            Request::AskTool { .. } => Access::Here,
            // Octet's own tool `notify_user`: asked only by the thread's own
            // tool server on this computer.
            Request::NotifyUser { .. } => Access::Here,
            // Cross-machine delegation approval and linked helper registration:
            // asked only by the thread's own tool server on this computer.
            Request::DelegateRemoteApprove { .. } | Request::RegisterRemoteHelper { .. } => Access::Here,
            // Packing reads a folder of this computer into a file here that
            // only a window at this computer reads, and dropping it cleans
            // that file up.
            Request::ProjectPack { .. } | Request::ProjectPackDrop { .. } => Access::Here,
            // Desktop presence is reported only by windows sitting at this
            // computer; another device through Connect must never mark this
            // computer as active.
            Request::DesktopActive {} => Access::Here,
            // The AI's Computer Use tools: asked only by the thread's own tool
            // server on this computer, never by another device.
            Request::ComputerTool { .. } => Access::Here,

            Request::ThreadList { .. }
            | Request::PrCheckLog { .. }
            | Request::ThreadSubscribe { .. }
            | Request::ThreadUnsubscribe { .. }
            | Request::AccountList
            | Request::Catalog { .. }
            | Request::Status
            | Request::Defaults
            | Request::ProfileList
            | Request::Settings
            | Request::Agents { .. }
            | Request::Diff { .. }
            | Request::RewindPoints { .. }
            | Request::Skills { .. }
            | Request::Commands { .. }
            | Request::HouseRules
            | Request::Memory { .. }
            | Request::Search { .. }
            | Request::Export { .. }
            | Request::UsageHistory { .. }
            | Request::Importable { .. }
            | Request::Automations
            | Request::McpServers { .. }
            | Request::Terminals { .. }
            | Request::TerminalAttach { .. }
            | Request::TerminalDetach { .. }
            | Request::AccountsElsewhere {}
            | Request::Services {}
            | Request::ProjectOrigin { .. }
            | Request::MarkRead { .. }
            // Only a file the thread's history names, as the thread shows it.
            | Request::AttachmentGet { .. }
            // What speech models are here, and OpenRouter's public list.
            | Request::SpeechModels {}
            | Request::CloudSpeechModels {}
            // Watching a thread's browser: its tabs, and pictures of one.
            | Request::BrowserTabs { .. }
            | Request::BrowserAttach { .. }
            | Request::BrowserDetach { .. }
            | Request::BrowserAck { .. }
            // Which servers a thread's own programs run (their ports and
            // program names).
            | Request::BrowserServers { .. }
            // Which browser this computer uses, where it is, its version.
            | Request::BrowserStatus {}
            // A picture of a tab, as following it shows it.
            | Request::BrowserShot { .. }
            // The branch of each thread and its pull request, as a thread's
            // own page shows them.
            | Request::PullRequests { .. }
            | Request::PullRequestDetails { .. }
            // Which version of each program is here, and the newest one.
            | Request::ProviderVersions { .. }
            // Which version of Octet runs here, and whether a newer signed release is out.
            | Request::OctetUpdateCheck { .. }
            // How many files a thread's own folder holds, and whether its
            // copy of the project is its alone (no names, no contents).
            | Request::ThreadDeleteLook { .. }
            // One agent, skill or command, as the lists show them.
            | Request::LibraryRead { .. }
            // The projects, as the threads' list shows their folders, and
            // whether each folder is still there.
            | Request::ProjectList {}
            // A project's branch and what each of its threads has to merge,
            // as each thread's own page shows its branch.
            | Request::ProjectWork { .. }
            // The GitHub accounts (never a token), the logins `gh` has, and
            // the repositories an account can reach.
            | Request::GithubAccounts {}
            | Request::GithubLogins {}
            | Request::GithubRepositories { .. }
            // A project's servers: names, addresses, notes, the public half
            // of each key and fingerprints, never a private key.
            | Request::Servers { .. }
            // The secrets: names, notes, rules, when each changed, the
            // lock's state; never a value.
            | Request::Secrets {}
            // Computer Use status, window list, thread state, and watching live
            // frames of a session.
            | Request::ComputerStatus {}
            | Request::ComputerWindows { .. }
            | Request::ComputerState { .. }
            | Request::ComputerFollow { .. }
            | Request::ComputerUnfollow { .. }
            | Request::ComputerFrameAck { .. } => Access::Look,

            Request::ThreadCreate { .. }
            | Request::Send { .. }
            | Request::Steer { .. }
            | Request::Dequeue { .. }
            // Sending what is held in the queue, changing a queued message,
            // starting a new conversation.
            | Request::ResumeQueue { .. }
            | Request::EditQueued { .. }
            | Request::Clear { .. }
            | Request::Interrupt { .. }
            | Request::ThreadForceStop { .. }
            // Sending Octet's own message now, and calling the wait off.
            | Request::ContinueNow { .. }
            | Request::CancelWait { .. }
            | Request::SetWaitAutoContinue { .. }
            | Request::Approve { .. }
            // Answering the AI's question with choices, as an approval.
            | Request::Answer { .. }
            | Request::SetTarget { .. }
            | Request::SetAccount { .. }
            | Request::SetPermission { .. }
            | Request::Rename { .. }
            | Request::Archive { .. }
            // As archiving: a device that may do everything may delete.
            | Request::ThreadDelete { .. }
            // Naming and pinning a project, and removing one with its
            // threads (as `ThreadDelete`).
            | Request::ProjectSet { .. }
            | Request::ProjectRemove { .. }
            // Bringing the project's work into a thread's copy and undoing
            // that, merging every thread (and running the project's check
            // command), pushing the project: as `Merge` and `Push`.
            | Request::ThreadUpdate { .. }
            | Request::ThreadUpdateUndo { .. }
            | Request::ProjectMergeAll { .. }
            | Request::ProjectPush { .. }
            // Bringing GitHub's new work into the project's branch.
            | Request::ProjectPull { .. }
            // A `gh` login named as an account (no secret), an account
            // removed, a project's repository named or made on GitHub.
            | Request::GithubAccountAdd { .. }
            | Request::GithubAccountRemove { .. }
            | Request::ProjectRepositorySet { .. }
            | Request::ProjectRepositoryCreate { .. }
            // A server with a key the engine makes (only an unlocked one, in a
            // system store), changed, removed, locked, its identity forgotten.
            | Request::ServerAdd { .. }
            | Request::ServerSet { .. }
            | Request::ServerRemove { .. }
            | Request::ServerLock { .. }
            | Request::ServerForgetHost { .. }
            // A secret's note and rule changed, a secret removed, the
            // secrets locked: as a server's.
            | Request::SecretChange { .. }
            | Request::SecretRemove { .. }
            | Request::SecretLock {}
            | Request::AccountRemove { .. }
            | Request::AccountRename { .. }
            | Request::SetProfile { .. }
            | Request::ProfilePut { .. }
            | Request::ProfileRemove { .. }
            | Request::SetSettings { .. }
            | Request::AccountPause { .. }
            | Request::Delegate { .. }
            | Request::SetIsolation { .. }
            | Request::Commit { .. }
            | Request::Push { .. }
            | Request::PullRequest { .. }
            | Request::PullRequestRerunFailed { .. }
            | Request::Merge { .. }
            | Request::Rewind { .. }
            | Request::Fork { .. }
            | Request::ThreadSideCreate { .. }
            | Request::SetHouseRules { .. }
            // As the working rules: what every thread's AI is offered.
            | Request::LibrarySave { .. }
            | Request::LibraryDelete { .. }
            | Request::LibraryRestore { .. }
            // It starts the accounts' programs on this computer, as a
            // thread does.
            | Request::UsageCheck { .. }
            | Request::SetMemory { .. }
            | Request::Remember { .. }
            | Request::Compact { .. }
            | Request::Pin { .. }
            | Request::ThreadMute { .. }
            | Request::Import { .. }
            | Request::AutomationPut { .. }
            | Request::AutomationRemove { .. }
            | Request::AutomationRun { .. }
            // It starts a program.
            | Request::McpTest { .. }
            | Request::TerminalOpen { .. }
            | Request::TerminalInput { .. }
            | Request::TerminalResize { .. }
            | Request::TerminalClose { .. }
            | Request::SignInStart { .. }
            | Request::SignInCode { .. }
            | Request::SignInCancel { .. }
            // It shows what is on this computer's disk beyond the projects.
            | Request::Folders { .. }
            // It starts git and writes a folder.
            | Request::ProjectClone { .. }
            | Request::ProjectCloneCancel { .. }
            // It writes a folder onto this computer.
            | Request::ProjectTake { .. }
            // It writes a file onto this computer.
            | Request::AttachmentPut { .. }
            // It makes a thread.
            | Request::ThreadAdopt { .. }
            // It makes the text of a message (and may spend an API key's credit).
            | Request::DictationPut { .. }
            | Request::DictationWrite { .. }
            | Request::DictationStop { .. }
            | Request::DictationCleanup { .. }
            // Using a thread's browser: opening a page, typing and clicking
            // in it, taking over and handing back, going somewhere, closing
            // a tab, its size, answering its dialogs.
            | Request::BrowserOpen { .. }
            | Request::BrowserInput { .. }
            | Request::BrowserControl { .. }
            | Request::BrowserGo { .. }
            | Request::BrowserClose { .. }
            | Request::BrowserSet { .. }
            | Request::BrowserDialog { .. }
            // Finding on a page selects and scrolls it.
            | Request::BrowserFind { .. }
            | Request::BrowserFindStop { .. }
            // Keeping a project's sign-ins in its browser, and forgetting them.
            | Request::BrowserKeep { .. }
            | Request::BrowserForget { .. }
            // Downloading a browser onto this computer (from Google; its
            // size is said first), stopping that, and deleting it.
            | Request::BrowserInstall {}
            | Request::BrowserInstallCancel {}
            | Request::BrowserRemove {}
            // Installing or updating an AI program on this computer with the
            // command its maker documents, which the engine holds (the window
            // sends only the program's name), and stopping that.
            | Request::ProviderUpdate { .. }
            | Request::ProviderInstall { .. }
            | Request::ProviderInstallCancel { .. }
            // Downloading, verifying and installing a signed Octet release on
            // this computer, then handing over to the new version.
            | Request::OctetUpdate {}
            // Linking extra read-context folders changes a thread or project setting.
            | Request::ThreadExtraDirsSet { .. }
            | Request::ProjectExtraDirsSet { .. }
            // Moving a thread to another project or re-pointing a moved project folder.
            | Request::ThreadMoveProject { .. }
            | Request::ThreadPromoteWorktree { .. }
            | Request::ProjectRelocate { .. }
            // Updating a thread's unsent draft.
            | Request::ThreadDraftSet { .. }
            // Forwarding a local loopback dev server port over Connect.
            | Request::PortOpen { .. }
            | Request::PortWrite { .. }
            | Request::PortClose { .. }
            // Controlling a thread's Computer Use session, sending direct input
            // to a window, and managing sandboxed desktop backends.
            | Request::ComputerControl { .. }
            | Request::ComputerInput { .. }
            | Request::ComputerSandbox { .. }
            // It starts a program of the account's (and uses a little of its
            // allowance).
            | Request::Propose { .. } => Access::Act,
        }
    }
}

#[allow(clippy::large_enum_variant)]
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Request {
    ThreadCreate {
        /// The folder the thread works in. Empty: a thread without a project
        /// (capability `no_project`), which gets an empty folder of its own,
        /// `<octet home>/chats/<thread id>`, and always works there itself
        /// (`ThreadMeta::no_project`). An engine without the capability
        /// answers that the folder does not exist; a window never sends it one.
        project_dir: PathBuf,
        #[serde(default)]
        target: Option<Target>,
        #[serde(default)]
        account: Option<AccountId>,
        #[serde(default)]
        permission: Option<PermissionMode>,
        #[serde(default)]
        title: Option<String>,
        /// Follow this Model Profile instead of one fixed model.
        #[serde(default)]
        profile: Option<String>,
        /// Where the thread works. Left out means `auto`.
        #[serde(default)]
        isolation: Option<Isolation>,
    },
    ThreadList {
        #[serde(default)]
        include_archived: bool,
    },
    /// Start receiving a thread's events. Stored events from `from_seq` on are
    /// returned in the response; later ones arrive as notifications. A window
    /// may see an event twice around the boundary and drops repeats by `seq`.
    ThreadSubscribe {
        thread: ThreadId,
        #[serde(default)]
        from_seq: u64,
    },
    ThreadUnsubscribe {
        thread: ThreadId,
    },
    /// Send a message. Queued automatically when the AI is busy.
    Send {
        thread: ThreadId,
        text: String,
        /// Files that go with the message: absolute paths of files that
        /// exist. They stay where they are.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<PathBuf>,
        /// Hold this message in the queue until both the main thread and all
        /// active child sub-agents have finished (capability `hard_queue`).
        #[serde(default, skip_serializing_if = "is_false")]
        wait_for_helpers: bool,
        /// Thread ID that sent this message via `thread_send`, if another thread sent it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_thread: Option<String>,
        /// Title of the sending thread at the time it sent the message.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_title: Option<String>,
    },
    /// Push a message into the running work right now: either one that is
    /// already queued (`queue_id`) or a new one (`text`).
    Steer {
        thread: ThreadId,
        #[serde(default)]
        queue_id: Option<u64>,
        #[serde(default)]
        text: Option<String>,
        /// Files that go with a new message (`text`).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<PathBuf>,
        /// Thread ID that sent this message via `thread_send`, if another thread sent it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_thread: Option<String>,
        /// Title of the sending thread at the time it sent the message.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_title: Option<String>,
    },
    /// Remove a queued message.
    Dequeue {
        thread: ThreadId,
        queue_id: u64,
    },
    /// The queue is held (`ThreadSnapshot::queue_held`: after a stop or a
    /// failure): let it go on, the first queued message first.
    ResumeQueue {
        thread: ThreadId,
    },
    /// Change the text of a message that is still queued; the files that
    /// go with it stay. One that has been sent already is not changed, and
    /// the answer says so.
    EditQueued {
        thread: ThreadId,
        queue_id: u64,
        text: String,
    },
    /// A new conversation in the same thread: the AI starts again and is not
    /// told what was said before (unlike `Compact`). The earlier messages,
    /// the changes, the queue and the usage stay. Only while the thread is
    /// not working.
    Clear {
        thread: ThreadId,
    },
    Interrupt {
        thread: ThreadId,
    },
    /// Immediately kill a hung or silent turn without waiting for graceful
    /// shutdown (`END_GRACE` / `INTERRUPT_GRACE`), falling back to killing the
    /// runner process tree if it does not report `Idle` promptly.
    /// Capability `force_stop`.
    ThreadForceStop {
        thread: ThreadId,
    },
    /// The thread waits to carry on by itself (`ThreadMeta::waiting`):
    /// carry on now. For a limit, routing may refuse because nothing has
    /// usage yet; the wait then stays.
    ContinueNow {
        thread: ThreadId,
    },
    /// Call the wait off: the thread stays as its failed turn left it.
    CancelWait {
        thread: ThreadId,
    },
    /// Toggle whether a waiting thread carries on automatically when its wait
    /// ends (capability `wait_auto_continue`).
    SetWaitAutoContinue {
        thread: ThreadId,
        auto_continue: bool,
    },
    Approve {
        thread: ThreadId,
        approval_id: String,
        decision: ApprovalDecision,
    },
    SetTarget {
        thread: ThreadId,
        target: Target,
    },
    SetAccount {
        thread: ThreadId,
        #[serde(default)]
        account: Option<AccountId>,
    },
    SetPermission {
        thread: ThreadId,
        mode: PermissionMode,
    },
    Rename {
        thread: ThreadId,
        title: String,
    },
    Archive {
        thread: ThreadId,
        archived: bool,
    },
    AccountList,
    /// Register an account whose sign-in has already been completed.
    AccountAdd {
        provider: ProviderId,
        kind: AccountKind,
        label: String,
        #[serde(default)]
        id: Option<AccountId>,
        #[serde(default)]
        profile_dir: Option<PathBuf>,
        #[serde(default)]
        identity: Option<String>,
        /// For an API-key account: the address of the service, when it is
        /// not the provider's usual one. (The key itself never travels
        /// here: the window stores it, by account id, before asking.)
        #[serde(default)]
        base_url: Option<String>,
    },
    AccountRemove {
        account: AccountId,
    },
    AccountRename {
        account: AccountId,
        label: String,
    },
    /// Models for every connected provider.
    Catalog {
        #[serde(default)]
        refresh: bool,
    },
    Status,
    /// What a new thread would start with if nothing is chosen.
    Defaults,
    /// Stop the engine. Runners keep working and reconnect to the next engine.
    Shutdown {
        #[serde(default)]
        for_update: bool,
    },
    /// Put a thread on a Model Profile. (`SetTarget` takes it off again.)
    SetProfile {
        thread: ThreadId,
        profile: String,
    },
    ProfileList,
    /// Create a profile, or replace the one with the same alias.
    ProfilePut {
        profile: Profile,
    },
    ProfileRemove {
        alias: String,
    },
    Settings,
    SetSettings {
        settings: Settings,
    },
    /// Set an account aside (treated as out of usage) or take it back.
    AccountPause {
        account: AccountId,
        paused: bool,
    },
    /// The agents available to threads in a project folder.
    Agents {
        #[serde(default)]
        project_dir: Option<PathBuf>,
    },
    /// Start a sub-agent: a child thread of `parent` that works on `prompt`.
    /// Answers with the child thread once its message has been sent.
    Delegate {
        parent: ThreadId,
        #[serde(default)]
        agent: Option<String>,
        /// A model in loose text (`gemini flash high`) or `profile/<alias>`.
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        effort: Option<String>,
        prompt: String,
    },
    /// Choose where a thread works. Only while it has not started work.
    SetIsolation {
        thread: ThreadId,
        isolation: Isolation,
    },
    /// What the thread changed: the files and the changes themselves. With
    /// `from` and `to` (steps, named by the `seq` of the user's message
    /// that began each, as in `DiffView::steps`): only what changed from
    /// the start of step `from` to the end of step `to`. `from` alone runs
    /// to now; `to` alone starts at the first step; both left out is the
    /// whole thread, as always.
    Diff {
        thread: ThreadId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<u64>,
    },
    /// Commit everything the thread changed, on the branch it works on.
    Commit {
        thread: ThreadId,
        message: String,
    },
    /// Send the thread's branch to the project's server (`origin`).
    Push {
        thread: ThreadId,
    },
    /// Open a pull request for the thread's branch (pushes it first).
    PullRequest {
        thread: ThreadId,
        /// Left empty, the thread's title is used.
        #[serde(default)]
        title: String,
    },
    /// Bring the branch of the thread's own copy into the branch the project
    /// folder is on.
    Merge {
        thread: ThreadId,
    },
    /// The messages a thread can go back to, newest first.
    RewindPoints {
        thread: ThreadId,
    },
    /// Go back to just before the message stored at `seq` (one of the
    /// thread's rewind points): the conversation, and the files too unless
    /// `files` is false. Only while the thread is not working.
    Rewind {
        thread: ThreadId,
        seq: u64,
        #[serde(default = "yes")]
        files: bool,
    },
    /// Start a new thread from this one: with everything before the message
    /// stored at `seq` (a rewind point), or everything so far.
    Fork {
        thread: ThreadId,
        #[serde(default)]
        seq: Option<u64>,
    },
    /// Open a read-only side question thread beside `thread`, starting with a
    /// snapshot of `thread`'s conversation history and its own optional model/account/profile.
    ThreadSideCreate {
        thread: ThreadId,
        #[serde(default)]
        target: Option<Target>,
        #[serde(default)]
        account: Option<AccountId>,
        #[serde(default)]
        profile: Option<String>,
    },
    /// The skills a thread working in a project folder can use.
    Skills {
        #[serde(default)]
        project_dir: Option<PathBuf>,
    },
    /// Everything that can be typed as `/name` in front of a message and is
    /// written out by Octet: the skills that are switched on and the user's
    /// own commands.
    Commands {
        #[serde(default)]
        project_dir: Option<PathBuf>,
    },
    /// The working rules every AI is given (answers with `text`).
    HouseRules,
    /// Replace the working rules with the user's own text. Left out or
    /// empty: back to the built-in ones.
    SetHouseRules {
        #[serde(default)]
        text: Option<String>,
    },
    /// One agent, skill or command as it can be changed
    /// (`Response::LibraryItem`): the one a thread in `project` would use
    /// (none: outside any project). Capability `library_edit`.
    LibraryRead {
        kind: LibraryKind,
        name: String,
        #[serde(default)]
        project: Option<PathBuf>,
    },
    /// Write the person's own agent, skill or command in the Octet home
    /// (`Response::LibraryItem`, as saved). `was`: the name before, when it
    /// is renamed. `new`: it is being made new, and a name the kind already
    /// has is refused. `agent`: only for an agent. Capability `library_edit`.
    LibrarySave {
        kind: LibraryKind,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        new: bool,
        #[serde(default)]
        description: String,
        #[serde(default)]
        body: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<LibraryAgent>,
    },
    /// Remove an agent, skill or command: the person's own file goes, and
    /// one Octet comes with is recorded as removed
    /// (`Settings::removed_builtins`). `project`: the folder the person is
    /// looking from, so that a project's own is refused with a sentence
    /// instead of taking the one under it. Capability `library_edit`.
    LibraryDelete {
        kind: LibraryKind,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<PathBuf>,
    },
    /// Bring back Octet's own: with a name, that one as Octet comes with it
    /// (the person's file of that name goes); without, every removed one of
    /// the kind (changed ones stay changed). Capability `library_edit`.
    LibraryRestore {
        kind: LibraryKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// Read the limits of an account (`account`), or of every account whose
    /// limits can be read without a thread (none named), from its program
    /// now; answers the account list (`Response::Accounts`) once that is
    /// done. An account that could not be asked, or did not answer in time,
    /// is as it was. Capability `usage_check`.
    UsageCheck {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        account: Option<AccountId>,
    },
    /// What Octet remembers for a project (answers with `text`).
    Memory {
        project_dir: PathBuf,
    },
    SetMemory {
        project_dir: PathBuf,
        text: String,
    },
    /// Add one line to what Octet remembers for a project.
    Remember {
        project_dir: PathBuf,
        text: String,
    },
    /// Carry on with the recent part of the conversation only: the AI
    /// starts afresh and is told what was said lately. Only while the thread
    /// is not working.
    Compact {
        thread: ThreadId,
    },
    /// Look for words in the titles and messages of every thread. Every
    /// word must occur in the same message (or in the title).
    Search {
        query: String,
        #[serde(default)]
        include_archived: bool,
    },
    /// Keep a thread at the top of the thread list, or let it go again.
    Pin {
        thread: ThreadId,
        pinned: bool,
    },
    /// Mute or unmute alerts for a single thread (capability `alert_controls`).
    ThreadMute {
        thread: ThreadId,
        muted: bool,
    },
    /// Report that the person is actively using Octet at this computer,
    /// pausing phone alerts for a short quiet window (`Access::Here`,
    /// capability `alert_controls`).
    DesktopActive {},
    /// The conversation of a thread as a Markdown document (answers with
    /// `text`).
    Export {
        thread: ThreadId,
    },
    /// What was used in the last `days` days, per day and in all.
    UsageHistory {
        #[serde(default = "thirty")]
        days: u32,
    },
    /// The chats of the vendors' own programs that can be brought in:
    /// those of `claude` (Claude Code), of `codex`, or of both when left out.
    Importable {
        #[serde(default)]
        source: Option<String>,
    },
    /// Turn one of those chats into a thread of its own.
    Import {
        source: String,
        id: String,
    },
    /// The automations: messages Octet sends by itself on a schedule.
    Automations,
    /// Create an automation (an empty `id`), or replace the one with the
    /// same id. Answers with all of them.
    AutomationPut {
        automation: Automation,
    },
    /// Answers with the automations that are left.
    AutomationRemove {
        id: String,
    },
    /// Run an automation now, whether it is switched on or not, without
    /// changing when it runs next. Answers with the thread it started.
    AutomationRun {
        id: String,
    },
    /// Say that a thread has been looked at; or, with `unread`, that it has
    /// not been looked at after all.
    MarkRead {
        thread: ThreadId,
        #[serde(default)]
        unread: bool,
    },
    /// The user's own tool servers and, with a project folder, that
    /// project's. No secret is part of the answer.
    McpServers {
        #[serde(default)]
        project_dir: Option<PathBuf>,
    },
    /// Start one of those tool servers, ask which tools it has, and stop it
    /// again. Answers with one sentence (`done`).
    McpTest {
        name: String,
        #[serde(default)]
        project_dir: Option<PathBuf>,
    },
    /// Stop everything: every thread's worker and every terminal, then the
    /// engine itself. Windows are told to close (`Notification::Quitting`).
    /// Used when Octet is removed from the computer.
    Quit {},
    /// Open a terminal for a thread: a shell of the user's own in the
    /// folder the thread works in. Answers with the terminal once its shell
    /// has started.
    TerminalOpen {
        thread: ThreadId,
        #[serde(default = "eighty")]
        cols: u16,
        #[serde(default = "twenty_four")]
        rows: u16,
    },
    /// The terminals that are open: a thread's, or all of them.
    Terminals {
        #[serde(default)]
        thread: Option<ThreadId>,
    },
    /// Start receiving what a terminal prints. What it printed lately comes
    /// back in the answer; the rest arrives as notifications.
    TerminalAttach {
        id: String,
    },
    TerminalDetach {
        id: String,
    },
    /// What was typed (or pasted) into a terminal.
    TerminalInput {
        id: String,
        text: String,
    },
    /// The terminal's window changed size.
    TerminalResize {
        id: String,
        cols: u16,
        rows: u16,
    },
    /// Close a terminal: its shell, and what runs in it, is stopped.
    TerminalClose {
        id: String,
    },
    /// Start signing in to a subscription with the vendor's own program,
    /// without a terminal: a short conversation instead. Answers
    /// (`Response::SignIn`) once that program has said where to go;
    /// `Notification::SignInDone` follows when it has finished. The
    /// vendor's program does the whole sign-in and keeps the login; Octet
    /// passes on an address and, where one is wanted, a one-time code.
    SignInStart {
        provider: ProviderId,
        /// A name for the account. Left out: who signed in.
        #[serde(default)]
        label: Option<String>,
        /// The person is not sitting at this machine. Nothing is opened on
        /// it, and the vendor's own way of signing in from another device
        /// is used where it has one.
        #[serde(default)]
        device: bool,
        /// The id the account gets here when the sign-in succeeds: the id
        /// of the same subscription on another of the person's machines
        /// (`AccountElsewhere::account`), so that Model Profiles that name
        /// it simply work here too. Refused when that id is an account
        /// here already. Signed in as somebody else than the account on the
        /// other machine, it is added under a fresh id instead, and
        /// `Notification::SignInDone` says so (`note`). Left out: a fresh id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        account: Option<AccountId>,
        /// The window can follow a sign-in that needs no code and may turn
        /// into one that does (`Notification::SignInChanged`, sent to this
        /// window alone; `SignInStep::why_code`). At the computer
        /// (`device` false) a program that can sign in without a code then
        /// does (Antigravity: its own browser sign-in over ACP). Left out
        /// (an older window): the code way, as before.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        code_free: bool,
        /// Sign this account of this computer in again, in the login folder it
        /// has: the vendor's own sign-in runs there, the account keeps its id,
        /// its name and its threads, and nothing is added. For an account whose
        /// sign-in ran out. `label` is not used then, and `account` must be left
        /// out. Left out: a new account, as before. (Capability `sign_in_again`;
        /// an engine without it does not know the field and would add an account.)
        #[serde(default, skip_serializing_if = "Option::is_none")]
        again: Option<AccountId>,
    },
    /// The one-time code the vendor's page showed, for a sign-in that
    /// wants one (`SignInStep::wants_code`).
    SignInCode {
        id: String,
        code: String,
    },
    /// Give a sign-in up.
    SignInCancel {
        id: String,
    },
    /// The folders inside a folder of this computer, for choosing where a
    /// thread works from a window that is somewhere else. `path` left out:
    /// `~/projects` when there is one, the home folder otherwise.
    Folders {
        #[serde(default)]
        path: Option<PathBuf>,
    },
    /// The subscription accounts the person has on their other machines and
    /// not on this one (as those machines told Connect: `signed_in`), one
    /// entry per account. Nothing when this computer is not part of a
    /// Connect. `Notification::AccountsElsewhere` says when it changes.
    AccountsElsewhere {},
    /// The programs whose subscriptions can be signed in to here, and the
    /// services an account can be added for with an API key: what a window
    /// with an Octet of its own takes from its program (`app_info`), for a
    /// window that has none (the phone app).
    Services {},
    /// What this machine has of the shared set right now: each item's kind,
    /// name and the hash of its content (`octet_core::shared::hash`).
    /// For this computer's own link to Octet Connect only.
    SharedList {},
    /// The content of items of the shared set. An item that is not here
    /// comes back without content.
    SharedGet {
        #[serde(default)]
        keys: Vec<SharedKey>,
    },
    /// Take items of the shared set in: write the ones with content,
    /// remove the ones without. One that cannot be taken is named in the
    /// answer and the others are still applied. Refused as a whole unless
    /// `Settings::connect` is `everything`.
    SharedApply {
        #[serde(default)]
        items: Vec<SharedItem>,
    },
    /// Fetch a project onto this computer with `git clone`. Answered at
    /// once with where it goes (`Response::ProjectClone`); git's progress
    /// follows as `Notification::ProjectCloneSaid` and the end as
    /// `Notification::ProjectCloneDone`. A folder that is already a clone of
    /// the same address is not cloned again.
    ProjectClone {
        /// `https://…`, `ssh://…`, `git@host:path` or `file://…`.
        address: String,
        /// The branch to check out. Left out: the one the project starts on.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        branch: Option<String>,
        /// The whole path of a folder of this computer that is not there yet
        /// or is empty. Left out: `<projects folder>/<name>`, the name taken
        /// from the address (`Settings::projects_dir`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        into: Option<PathBuf>,
        /// A GitHub account's id: the clone runs as it, `address` may be
        /// `owner/name` on its host, and the new project is recorded with
        /// its repository and this account. Capability `github_accounts`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        account: Option<String>,
    },
    /// Stop a clone that is under way: git is stopped and the half-made
    /// folder removed. `Notification::ProjectCloneDone` says when.
    ProjectCloneCancel {
        id: String,
    },
    /// Where the project in a folder of this computer came from, for
    /// putting it on another machine (`Response::ProjectOrigin`).
    ProjectOrigin {
        cwd: PathBuf,
    },
    /// One piece of a project that a window elsewhere copies onto this
    /// computer (capability `project_send`). Pieces come in order from 0,
    /// each sent once the one before was answered; a piece taken already is
    /// answered again and changes nothing, so a piece can always be sent
    /// again, also over another connection. The first piece says what the
    /// project is (`about`) and where it goes (`into`); with the last one it
    /// is unpacked, shown and stopped as a clone is:
    /// `Notification::ProjectCloneSaid` and `ProjectCloneDone` with this
    /// `id`, and `Request::ProjectCloneCancel`.
    ProjectTake {
        /// The copy's own name, made up by the window: 1 to 64 letters,
        /// digits, `-` and `_`.
        id: String,
        #[serde(default)]
        index: u32,
        /// This is the last piece.
        #[serde(default)]
        last: bool,
        /// The piece, in base64: at most [`ATTACHMENT_PUT_PIECE`] characters.
        #[serde(default)]
        data: String,
        /// What the project is. Needed with piece 0, ignored with the others.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        about: Option<ProjectSent>,
        /// The whole path of a folder of this computer that is not there yet
        /// or is empty. Left out: `<projects folder>/<the project's name>`.
        /// Read with piece 0 only.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        into: Option<PathBuf>,
    },
    /// Pack the project in a folder of this computer into one file, to copy it
    /// to another computer (capability `project_send`). Answered at once with
    /// the pack's id (`Response::ProjectPack`); what is said while it is packed
    /// follows as `Notification::ProjectPackSaid` and the end as
    /// `Notification::ProjectPackDone`. The file is kept under Octet's home
    /// until it is dropped (`Request::ProjectPackDrop`), for an hour at most. A
    /// folder that is being packed already is not packed twice. Only asked at
    /// the computer itself.
    ProjectPack {
        cwd: PathBuf,
    },
    /// Give a pack up or away: packing stops if it is under way, and the file
    /// is deleted.
    ProjectPackDrop {
        id: String,
    },
    /// One piece of a file a window elsewhere puts on this computer, to
    /// attach it to a message here. Pieces come in order from 0, each sent
    /// once the one before was answered; a piece that was taken already is
    /// answered `ok` again and changes nothing, so a piece can always be
    /// sent again, also over another connection. With the last piece the
    /// file moves to Octet's own folder of attachments, and the answer
    /// (`Response::AttachmentPut`) says where: that path goes into `send`.
    /// An upload nothing was heard of for ten minutes is deleted.
    AttachmentPut {
        /// The upload's own name, made up by the window: 1 to 64 letters,
        /// digits, `-` and `_`.
        id: String,
        /// The file's name. Made safe; it cannot choose a folder.
        #[serde(default)]
        name: String,
        #[serde(default)]
        index: u32,
        /// This is the last piece.
        #[serde(default)]
        last: bool,
        /// The piece, in base64: at most [`ATTACHMENT_PUT_PIECE`] characters.
        #[serde(default)]
        data: String,
    },
    /// A piece of a file that the stored history of `thread` names as an
    /// attachment, from `offset` (in bytes) on (`Response::AttachmentPiece`).
    /// No other file can be read this way.
    AttachmentGet {
        thread: ThreadId,
        path: PathBuf,
        #[serde(default)]
        offset: u64,
    },
    /// Make a new thread here from a conversation that was read elsewhere
    /// (a thread of a machine that is off), the way `Import` makes one from
    /// another program's chat: the messages become its history, and the
    /// next message sent to it is given to the AI with what was said
    /// before. Answers with the thread.
    ThreadAdopt {
        /// A folder of this computer.
        project_dir: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// Where the conversation comes from: the other machine's name.
        #[serde(default)]
        from: String,
        #[serde(default)]
        messages: Vec<AdoptedMessage>,
    },
    /// One piece of a recording that a window which cannot turn speech into
    /// text itself (the phone app) hands to this computer, to have it
    /// written down here (`DictationWrite`). Pieces come in order from 0,
    /// each sent once the one before was answered; a piece that was taken
    /// already is taken again as nothing. The recording is held in memory
    /// only, beside the engine's loop — never on the disk, in a log, the
    /// event log or the mirror — and dropped when it was written down
    /// (whatever the answer), when it was given up, or after two minutes in
    /// which nothing was heard of it. Answers `ok`.
    DictationPut {
        /// The recording's own name, made up by the window: 1 to 64
        /// letters, digits, `-` and `_`.
        id: String,
        #[serde(default)]
        index: u32,
        /// The piece: base64 of signed 16-bit samples, low byte first,
        /// 16 kHz, one channel; at most [`ATTACHMENT_PUT_PIECE`]
        /// characters. Ten minutes of sound in all at most.
        #[serde(default)]
        data: String,
    },
    /// Turn the recording put here (`DictationPut`) into text, with this
    /// computer's speech helper or a service on the internet, and answer
    /// the text (`Response::Text`). The recording is dropped with the
    /// answer, whatever it is, and the text is kept nowhere.
    DictationWrite {
        id: String,
        place: DictationPlace,
        /// A short language code; `None`: worked out from the sound.
        #[serde(default)]
        language: Option<String>,
        /// The person's own names and terms.
        #[serde(default)]
        words: Vec<String>,
    },
    /// Give a recording up: what was put of it is dropped; while it is
    /// being written down the speech helper is stopped (a service's answer
    /// is dropped), and `DictationWrite` answers `Stopped.`.
    DictationStop {
        id: String,
    },
    /// Clean up grammar, punctuation, capitalization and technical terms in
    /// dictated text using a small model (`Response::Text`). Dictated text is
    /// never written to logs or the database (`Repeat::Unwritten`). Capability
    /// `voice_cleanup`.
    DictationCleanup {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread: Option<ThreadId>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        words: Vec<String>,
    },
    /// The speech models Octet knows, and which of them are on this
    /// computer (`Response::SpeechModels`): what the desktop app's
    /// `voice_models` gives its own page, for a window elsewhere.
    SpeechModels {},
    /// The speech models OpenRouter offers (its public list; no key is
    /// sent), asked by this computer (`Response::CloudSpeechModels`).
    CloudSpeechModels {},
    /// Open a page in a new tab of the thread's browser: an `address`
    /// (`http:`, `https:` or `about:blank`), or a `port` of this computer
    /// (`http://localhost:<port>/`). Answers with the tab and how its page
    /// loaded (`Response::BrowserTab`). Refused with "Take over first." while
    /// the AI has the browser, except for the thread's first tab: opening
    /// that one gives the browser to the person (`BrowserState::said` says so).
    BrowserOpen {
        thread: ThreadId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        address: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        port: Option<u16>,
    },
    /// The thread's tabs, which one the AI works in, and the state of its
    /// browser (`Response::BrowserTabs`), as the engine last heard them.
    BrowserTabs {
        thread: ThreadId,
    },
    /// Follow a tab as pictures, at most `width` × `height` pixels (the
    /// window's pane; never larger than the page, whose size this does not
    /// change). Answers with the tab (`Response::BrowserTab`); the pictures
    /// come as `Notification::BrowserFrame`, each after the window has
    /// acknowledged the one before (`BrowserAck`). Following again with
    /// another size changes the size.
    BrowserAttach {
        thread: ThreadId,
        tab: String,
        width: u32,
        height: u32,
    },
    /// Stop following a tab.
    BrowserDetach {
        thread: ThreadId,
        tab: String,
    },
    /// The window has shown the picture `seq` of a tab: the next may come.
    BrowserAck {
        thread: ThreadId,
        tab: String,
        seq: u64,
    },
    /// Mouse, wheel, keys or text for a tab, from the person who has the
    /// browser. Positions are in the page's own pixels.
    BrowserInput {
        thread: ThreadId,
        tab: String,
        input: BrowserInput,
    },
    /// Take the thread's browser over (`take`), or hand it back to the AI.
    BrowserControl {
        thread: ThreadId,
        take: bool,
    },
    /// Go to an address, back, forward, or load the page again.
    BrowserGo {
        thread: ThreadId,
        tab: String,
        go: BrowserGo,
    },
    /// Close a tab.
    BrowserClose {
        thread: ThreadId,
        tab: String,
    },
    /// The size of the thread's pages and light or dark (what is left out
    /// stays as it is).
    BrowserSet {
        thread: ThreadId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dark: Option<bool>,
        /// Laid out as on a phone.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mobile: Option<bool>,
        /// The pages' zoom in percent: the nearest of [`BROWSER_ZOOMS`] is
        /// taken. Zoomed, a page is laid out in `width / zoom` × `height /
        /// zoom` of its own pixels and drawn `zoom` times as large, so its
        /// pictures stay `width` × `height` (a browser's zoom). Capability
        /// `browser_more`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        zoom: Option<u32>,
    },
    /// Find text on a tab's page (`Response::BrowserFound`), as a browser's
    /// find bar does: upper and lower case alike; the match is selected and
    /// scrolled into view (the pictures show it marked). `fresh`: a new
    /// search from the top of the page; else the next (`forward`) or the
    /// previous match after the one marked now, going round at the end.
    /// An empty `text` finds nothing and clears the mark. Follows
    /// `BrowserGo`'s rule ("Take over first."). Capability `browser_more`.
    BrowserFind {
        thread: ThreadId,
        tab: String,
        text: String,
        #[serde(default = "yes")]
        forward: bool,
        #[serde(default)]
        fresh: bool,
    },
    /// End finding on a tab's page: the mark goes (nothing is selected).
    /// Capability `browser_more`.
    BrowserFindStop {
        thread: ThreadId,
        tab: String,
    },
    /// A picture of a tab's page as it is shown, for the person
    /// (`Response::BrowserShot`): the visible part, `width` × `height` of
    /// the browser's state (zoom included). Allowed whoever has the browser:
    /// it changes nothing. Capability `browser_more`.
    BrowserShot {
        thread: ThreadId,
        tab: String,
    },
    /// Answer the dialog a tab's page shows: OK (`accept`) or Cancel, with
    /// the text to give a prompt.
    BrowserDialog {
        thread: ThreadId,
        tab: String,
        accept: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// One of the AI's browser tools (`browser_open`, `browser_act`, … as
    /// Octet's tool server names them), asked by that tool server for the
    /// thread's AI while its turn runs, with the tool's `input` as the AI
    /// gave it. The engine decides whether it may run (the thread's mode
    /// and what the user allowed in this thread), asks the user through the
    /// thread's conversation when it must, and calls the browser. Answers
    /// with what the tool says (`Response::BrowserTool`); a tool that could
    /// not be done is an answer too (`error`), never a refusal of the
    /// request. Refused when the thread's AI is not working.
    BrowserTool {
        thread: ThreadId,
        tool: String,
        #[serde(default)]
        input: serde_json::Value,
    },
    /// The servers the thread's own programs are running on this computer
    /// (the AI's program and what it started, the thread's terminals and
    /// what runs in them): the ports they listen on that this computer's
    /// own pages reach (`Response::BrowserServers`). Read from the system
    /// at that moment; nothing is watched while nobody asks.
    BrowserServers {
        thread: ThreadId,
    },
    /// *Keep me signed in here*: the thread's pages open in a browser of
    /// its project's own on this computer, whose sign-ins last (shared by
    /// the threads of the project that have this on), or (`keep: false`) in
    /// the thread's own compartment that starts clean, as at first. Open
    /// tabs are closed and opened again at their addresses in the other
    /// place. Kept with the thread.
    BrowserKeep {
        thread: ThreadId,
        keep: bool,
    },
    /// Forget the sign-ins kept for the thread's project on this computer:
    /// that browser closes (its tabs in every thread) and what it kept is
    /// deleted.
    BrowserForget {
        thread: ThreadId,
    },
    /// Which browser this computer's threads use and why, Octet's own
    /// downloaded one and whether a newer one is offered, and on Linux what
    /// the computer lacks for it (`Response::BrowserStatus`).
    BrowserStatus {},
    /// Download Google's browser for testing ("Chrome for Testing", the
    /// version this Octet pins, checked by its size and SHA-256) into
    /// Octet's own folder on this computer, for when it has no browser of
    /// its own. Answered at once with the status (`installing` set); how it
    /// goes is said to every window (`Notification::BrowserInstall`) until
    /// it is done, failed or stopped. Only ever sent because a person asked
    /// (a button, `octet browser install`), never for the AI. Refused when
    /// Octet runs as root or has nothing to download for this computer.
    BrowserInstall {},
    /// Stop the download under way: nothing of it is left, and the browser
    /// that was there before (if any) stays.
    BrowserInstallCancel {},
    /// Delete Octet's own downloaded browser (never a browser installed on
    /// the computer, never what a browser kept). Its tabs close first.
    /// Answered with the status after.
    BrowserRemove {},
    /// A suggestion for a commit message or a pull request's title and text,
    /// written by the smallest model of the thread's own account from what
    /// the thread changed (`Response::Proposed`). Nothing is committed or
    /// sent: it is only ever shown for the person to edit. Answered with an
    /// empty title when there is no suggestion (the switch
    /// `Settings::written_names` is off, the account cannot be asked, or it
    /// failed or took too long).
    Propose {
        thread: ThreadId,
        what: Proposal,
    },
    /// Run a subscription program's own sign-in (`octet account add
    /// <provider> --terminal`, the command line is the engine's own) in a
    /// terminal of the engine's that belongs to no thread: it is never
    /// listed (`Terminals`), never kept for later, and only the window that
    /// asked may follow it, type in it, size it and close it (with the
    /// usual terminal requests). Answers as `TerminalOpen` does; when the
    /// program ends, that window is told with its exit code
    /// (`Notification::TerminalEnded`), and the terminal is gone. One per
    /// window: a second one replaces the first. Closed, with everything the
    /// program started, when the window goes or the engine stops. Nothing
    /// typed into it or printed by it is written down anywhere. Capability
    /// `sign_in_terminal`.
    SignInTerminal {
        provider: ProviderId,
        #[serde(default = "eighty")]
        cols: u16,
        #[serde(default = "twenty_four")]
        rows: u16,
    },
    /// The branch each of `threads` works on and the pull request of that
    /// branch, as far as the engine knows them now (`Response::PullRequests`,
    /// one entry per thread asked about that exists). Answered at once,
    /// never after a look: what is found later is told to every window
    /// (`Notification::ThreadGit`). `fresh`: look again for an answer older
    /// than half a minute (for the thread a person opens). Capability
    /// `pull_requests`.
    PullRequests {
        threads: Vec<ThreadId>,
        #[serde(default)]
        fresh: bool,
    },
    /// Inspect checks and review comments for a thread's pull request
    /// (`Response::PullRequestDetails`). Capability `pr_extras`.
    PullRequestDetails {
        thread: ThreadId,
    },
    /// Re-run failed GitHub Actions workflow runs for a thread's pull request
    /// (`Response::PullRequestRerun`). Capability `pr_extras`.
    PullRequestRerunFailed {
        thread: ThreadId,
        #[serde(default)]
        run_ids: Vec<String>,
    },
    /// Fetch bounded failing CI check log output for a GitHub Actions workflow
    /// run (`Response::PrCheckLog`). Capability `pr_check_logs`.
    PrCheckLog {
        thread: ThreadId,
        run_id: u64,
    },
    /// The version of each subscription's program installed here, the
    /// newest its maker has out and how it is updated, as far as the engine
    /// knows them now (`Response::ProviderVersions`). Answered at once,
    /// never after a look: what is found later is told to every window
    /// (`Notification::ProviderVersion`). `fresh`: look again for a newest
    /// version found more than five minutes ago (for the page a person
    /// opens). Capability `provider_updates`.
    ProviderVersions {
        #[serde(default)]
        fresh: bool,
    },
    /// Update `provider`'s program with the command its entry of
    /// `ProviderVersions` shows (`ProviderVersion::update`). Answered `Ok`
    /// once it is under way: its idle threads are put to rest first (their
    /// program ends, they wake on the next message) and a look at its
    /// models or a one-off run of it is waited for, a short while at most;
    /// what it prints, and how it ended with the version read again (or
    /// why it did not run), are told to the window that asked
    /// (`Notification::ProviderUpdate`). Refused, with one sentence, when
    /// Octet knows no way to update it, while one of its threads works,
    /// while it is being signed in to, and while it is being updated
    /// already. From another device only for one that may do everything
    /// (before `provider_install`: at the computer only). Capability
    /// `provider_updates`.
    ProviderUpdate {
        provider: ProviderId,
    },
    /// Install `provider`'s program, which is not installed, with its
    /// maker's own installer (`ProviderVersion::install`): the script is
    /// fetched from the maker's address into a file and run with the
    /// system's shell for it, without administrator rights, and the file is
    /// removed afterwards. Answered `Ok` once the script is fetched and
    /// started; what it prints and how it ended, with the version read, are
    /// told to the window that asked as an update's are
    /// (`Notification::ProviderUpdate`). Refused, with one sentence, for a
    /// program Octet does not install, one that is installed already, while
    /// it is being installed or updated, and when the script could not be
    /// fetched (why). Capability `provider_install`.
    ProviderInstall {
        provider: ProviderId,
    },
    /// Stop the install or the update of `provider`'s program under way,
    /// with everything it started; its window is told the end as usual.
    /// `Ok` also when none is under way. Capability `provider_install`.
    ProviderInstallCancel {
        provider: ProviderId,
    },
    /// Where Octet's own self-update stands on this computer
    /// (`Response::OctetUpdate`). With `now: false`, answers at once with what
    /// is known (and starts a quiet background check if due); with `now: true`,
    /// asks GitHub right away and answers with the fresh status. Capability
    /// `self_update`.
    OctetUpdateCheck {
        #[serde(default)]
        now: bool,
    },
    /// Download, verify and install the newest signed Octet release on this
    /// computer (or hand over immediately when it is already installed on
    /// disk), without interrupting running threads (`Response::OctetUpdate`).
    /// Progress and errors are also broadcast as `Notification::OctetUpdate`.
    /// Capability `self_update`.
    OctetUpdate {},
    /// Delete a thread for good, with its sub-agent threads: its whole
    /// record in Octet (history, queue, waits, terminals, browser tabs,
    /// kept worker), its copies on the person's other devices, and the own
    /// folder of a thread without a project. A working thread is stopped
    /// first; answered `Ok` once it is gone (`Notification::ThreadDeleted`
    /// for it and for each sub-agent thread). `worktree`: also remove the
    /// thread's own copy of the project when no other thread uses it (its
    /// branch always stays). Never touched: the project's files, branches,
    /// pull requests, the vendor programs' own session files. Capability
    /// `thread_delete`.
    ThreadDelete {
        thread: ThreadId,
        #[serde(default)]
        worktree: bool,
    },
    /// What deleting a thread would take with it besides its record, for
    /// the questions a window asks first (`Response::ThreadDeleteLook`).
    /// Capability `thread_delete`.
    ThreadDeleteLook {
        thread: ThreadId,
    },
    /// Set the extra context folders linked to a thread (`Response::Thread`).
    /// Capability `extra_dirs`.
    ThreadExtraDirsSet {
        thread: ThreadId,
        dirs: Vec<PathBuf>,
    },
    /// Set the extra context folders linked to a project (`Response::Settings`).
    /// Capability `extra_dirs`.
    ProjectExtraDirsSet {
        project_dir: PathBuf,
        dirs: Vec<PathBuf>,
    },
    /// Move an idle thread (without its own git worktree copy) to another
    /// existing project folder (`Response::Thread`). Capability `project_relocate`.
    ThreadMoveProject {
        thread: ThreadId,
        project_dir: PathBuf,
    },
    /// Move an idle folder-mode thread into its own git worktree copy, even
    /// after messages have been exchanged (`Response::Thread`). Capability
    /// `promote_worktree`.
    ThreadPromoteWorktree {
        thread: ThreadId,
    },
    /// Re-point a project whose folder moved on disk from `from` to `to`,
    /// migrating its threads, project settings, servers and automations and
    /// repairing git worktrees (`Response::ProjectRelocated`). Capability
    /// `project_relocate`.
    ProjectRelocate {
        from: PathBuf,
        to: PathBuf,
    },
    /// Save or clear a thread's unsent draft (`Response::ThreadDraft`).
    /// Newest `updated_at` wins; an empty `text` clears the draft while
    /// recording a tombstone timestamp. Capability `draft_sync`.
    ThreadDraftSet {
        thread: ThreadId,
        text: String,
        updated_at: DateTime<Utc>,
    },
    /// Open a loopback-only TCP tunnel to `127.0.0.1:<port>` (or `[::1]:<port>`
    /// fallback on IPv4 refusal) on this computer (`Response::PortOpened`).
    /// Capability `port_forward`.
    PortOpen {
        port: u16,
    },
    /// Write base64-encoded bytes (max [`PORT_WRITE_MAX_BYTES`] decoded) to an
    /// open loopback tunnel owned by this connection. Never logged.
    /// Capability `port_forward`.
    PortWrite {
        tunnel: String,
        data: String,
    },
    /// Close an open loopback tunnel owned by this connection.
    /// Capability `port_forward`.
    PortClose {
        tunnel: String,
    },
    /// The projects of this computer (`Response::Projects`): every folder a
    /// thread works for (not a sub-agent's, not a thread without a
    /// project's own folder, never one of Octet's copies), and every folder
    /// recorded by `ProjectSet`, once each; pinned ones first, then by the
    /// name shown. Whether each folder is there is looked at when asked.
    /// Capability `project_pages`.
    ProjectList {},
    /// Name or pin a project, recording its folder if it was not (the
    /// folder need not exist). `dir`: the folder's full path. `name`: the
    /// person's name for it, trimmed, at most [`PROJECT_NAME_MAX`]
    /// characters; empty (or only spaces) takes it away; left out, it stays
    /// as it is. `pinned`: left out, it stays as it is. Answered with the
    /// new list (`Response::Projects`); when it changed something every
    /// window that asked for the projects is told (`Notification::Projects`).
    /// Capability `project_pages`.
    ProjectSet {
        dir: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pinned: Option<bool>,
        /// The command run in the project folder after a Merge all that
        /// merged at least one thread and did not stop
        /// (`Request::ProjectMergeAll`), trimmed, at most
        /// [`PROJECT_CHECK_MAX`] characters; empty takes it away; left out,
        /// it stays as it is. Capability `project_merge`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        check: Option<String>,
    },
    /// Remove a project: every thread working for its folder is deleted
    /// exactly as `ThreadDelete` with `worktree` deletes it (archived ones
    /// and sub-agents too, each thread's own copy when it is its alone),
    /// and its record is forgotten. Without `files` the project's folder
    /// and its files are never touched, whether the folder is there or not.
    /// Answered with the new list (`Response::Projects`) once the threads
    /// are gone; every window that asked for the projects is told
    /// (`Notification::Projects`), and of each thread
    /// (`Notification::ThreadDeleted`). Capability `project_pages`.
    ProjectRemove {
        dir: PathBuf,
        /// Also delete the project's folder and its files for good, after
        /// its threads are gone, only when the folder may be deleted
        /// (`ProjectInfo::files_removable`); otherwise refused before
        /// anything is touched. A folder already gone counts as deleted. One
        /// that could not be deleted whole leaves the project listed
        /// (`Notification::ProjectFilesKept`), and the answer is still the
        /// new list. Capability `project_files`.
        #[serde(default, skip_serializing_if = "is_false")]
        files: bool,
    },
    /// A project's branch and its threads together (`Response::ProjectWork`):
    /// what each thread that has a copy of its own has to merge and whether
    /// merging it now would clash. From then on this connection is told
    /// whenever that changes through the engine (`Notification::ProjectWork`).
    /// Capability `project_merge`.
    ProjectWork {
        dir: PathBuf,
    },
    /// Bring the project's work (the branch the project folder is on) into
    /// the thread's own copy: `git merge --no-edit <branch>` there. Answered
    /// `Done`; when files clash, the combining is undone and refused, unless
    /// `leave_open`: then it is left open in the copy and answered
    /// `Response::Clash`. Capability `project_merge`.
    ThreadUpdate {
        thread: ThreadId,
        #[serde(default)]
        leave_open: bool,
    },
    /// Undo the combining left open in the thread's copy (`git merge
    /// --abort`): the copy is as it was before. Capability `project_merge`.
    ThreadUpdateUndo {
        thread: ThreadId,
    },
    /// Merge the project's threads into the project's branch, one after the
    /// other (`Response::MergedAll`): `threads` in that order, or, left out,
    /// every thread of the project that has something to merge, the one
    /// last active longest ago first. Stops at the first that clashes or
    /// fails. Capability `project_merge`.
    ProjectMergeAll {
        dir: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        threads: Option<Vec<ThreadId>>,
    },
    /// Push the project's branch to `origin` (`git push --set-upstream
    /// origin <branch>`), answered `Done`. Capability `project_merge`.
    ProjectPush {
        dir: PathBuf,
    },
    /// Bring in what GitHub has on the branch the project folder's branch
    /// follows: `git merge --ff-only` of it, after a fetch as the project's
    /// account. Answered `Done` ("Brought in 3 commits from GitHub.").
    /// Refused when the folder has changes not committed, and when both
    /// sides have work the other has not. Capability `github_accounts`.
    ProjectPull {
        dir: PathBuf,
    },
    /// The GitHub accounts (`Response::GithubAccounts`), each saying whether
    /// it can be used now. From then on this connection is told whenever
    /// they change (`Notification::GithubAccounts`). Capability
    /// `github_accounts`.
    GithubAccounts {},
    /// The logins the person's own `gh` program has now
    /// (`Response::GithubLogins`): never a token; empty when there is no
    /// `gh`. Capability `github_accounts`.
    GithubLogins {},
    /// Keep a GitHub account (`Response::GithubAccount`). Kind `token`: the
    /// window or the terminal command has already written the token into
    /// this computer's key store under `id`; the engine tries it once with
    /// GitHub (`GET <api>/user`), which gives the login, and keeps nothing
    /// when GitHub refuses it (the key store's entry is cleared). Kind `gh`:
    /// `login` is one of `gh`'s logins for `host`. No secret is ever in
    /// this request. Capability `github_accounts`.
    GithubAccountAdd {
        id: String,
        label: String,
        /// `github.com` unless said.
        #[serde(default = "github_com")]
        host: String,
        /// For kind `gh`, the login; for kind `token`, left out (GitHub says it).
        #[serde(default)]
        login: String,
        kind: GithubAccountKind,
    },
    /// Forget a GitHub account: its token, if Octet keeps one, is cleared
    /// from the key store, and the projects that named it name none.
    /// Answered `Ok`. Capability `github_accounts`.
    GithubAccountRemove {
        id: String,
    },
    /// The repositories an account can reach on GitHub, the one pushed to
    /// most recently first (`Response::GithubRepositories`); with `search`,
    /// those whose name contains it. Never kept. Capability `github_accounts`.
    GithubRepositories {
        account: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        search: Option<String>,
    },
    /// Name a project's repository on GitHub and the account it runs as.
    /// `repository`: `owner/name`; left out, the one the folder's remotes
    /// name is used. A folder with no remote at all gets `origin`
    /// (`https://<host>/<owner>/<name>.git`); one with remotes keeps them,
    /// and the repository must be one of them. `account`: a GitHub
    /// account's id; left out, the project runs as the person's own setup.
    /// Answered with the new list (`Response::Projects`). Capability
    /// `github_accounts`.
    ProjectRepositorySet {
        dir: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repository: Option<String>,
        /// `github.com` when left out.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        host: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        account: Option<String>,
    },
    /// Make a new repository `<login>/<name>` on GitHub as `account`, add
    /// it to the project folder as `origin`, and record it with the account
    /// (nothing is pushed). The folder must be a git repository with no
    /// remote. Answered with the new list (`Response::Projects`).
    /// Capability `github_accounts`.
    ProjectRepositoryCreate {
        dir: PathBuf,
        name: String,
        /// True unless said.
        #[serde(default = "yes")]
        private: bool,
        account: String,
    },
    /// A project's servers (`Response::Servers`): never a private key. From
    /// then on this connection is told whenever a project's servers change
    /// (`Notification::Servers`). Capability `project_servers`.
    Servers {
        /// The project's folder.
        project: PathBuf,
    },
    /// Keep a server for a project (`Response::Server`). `make: true`: the
    /// engine makes an Ed25519 key itself, which is only allowed unlocked
    /// and only where the key store is the system's own (Windows); `locked`
    /// must then be false. `make: false`: the window's own program or the
    /// terminal command has already made or read the key, locked it with
    /// the passphrase typed there when asked, and written it into this
    /// computer's key store under `id`; `key` is its public half, which the
    /// engine checks against what is kept. Where the key store is plain
    /// files a key that is not locked is refused (and cleared from the
    /// store). No private key and no passphrase is ever in this request.
    /// Capability `project_servers`.
    ServerAdd {
        project: PathBuf,
        /// Letters, digits, `-` and `_`, at most 40; one per project.
        name: String,
        host: String,
        /// 22 unless said.
        #[serde(default = "ssh_port")]
        port: u16,
        user: String,
        /// One line for the AI ("the staging box; deploys live in /srv/app").
        #[serde(default)]
        note: String,
        #[serde(default)]
        rule: ServerRule,
        #[serde(default)]
        make: bool,
        #[serde(default)]
        locked: bool,
        /// For `make: false`: where the key store holds the key.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// For `make: false`: the key's public half.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<ServerKeyInfo>,
    },
    /// Change a server (`Response::Server`). Changing its host, port or user
    /// forgets the identity it was pinned to. Capability `project_servers`.
    ServerSet {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        host: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        port: Option<u16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        user: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rule: Option<ServerRule>,
    },
    /// Forget a server; its key is cleared from the key store. Answered `Ok`.
    /// Capability `project_servers`.
    ServerRemove {
        id: String,
    },
    /// Close a locked key the engine holds open: it must be unlocked again
    /// before its next use (`Response::Server`). Capability `project_servers`.
    ServerLock {
        id: String,
    },
    /// Open a locked key with its passphrase, at this computer only. The
    /// engine holds the opened key in memory until it stops, `ServerLock`,
    /// or 12 hours without a use (`Response::Server`). Never kept, never
    /// written down, never logged. A wrong one: "That passphrase does not
    /// open this key."; five wrong ones in a row stop asking for a minute.
    /// Capability `project_servers`.
    ServerUnlock {
        id: String,
        passphrase: Passphrase,
    },
    /// Forget the identity a server was pinned to (and a different one it
    /// answered with): the next use shows its fingerprint and asks again
    /// (`Response::Server`). Capability `project_servers`.
    ServerForgetHost {
        id: String,
    },
    /// One of the AI's server tools (`server_list`, `server_run`,
    /// `server_upload`, `server_download`), asked by Octet's tool server for
    /// the thread's AI while its turn runs, with the tool's `input` as the AI
    /// gave it. The engine asks the person as the server's rule says and
    /// uses the key itself (`Response::ServerTool`); a tool that could not
    /// be done is an answer too (`error`). Refused when the thread's AI is
    /// not working. Capability `project_servers`.
    ServerTool {
        thread: ThreadId,
        tool: String,
        #[serde(default)]
        input: serde_json::Value,
    },
    /// This computer's named secrets (`Response::Secrets`): names, notes,
    /// rules, when each changed and the lock's state, never a value. From
    /// then on this connection is told whenever they or the lock change
    /// (`Notification::Secrets`). Capability `secrets`.
    Secrets {},
    /// Keep a new secret, at this computer only (`Response::Secrets`).
    /// Refused while the lock is closed, and where a lock is needed (the key
    /// store is files) while there is none: `SecretPassphrase` first.
    /// Never kept, never written down, never logged. Capability `secrets`.
    SecretAdd {
        /// 1 to 63 lower-case letters, digits and `-`, starting with a
        /// letter or digit; one per computer.
        name: String,
        /// One line for the AI: what it is for (it never sees the value).
        #[serde(default)]
        note: String,
        /// When the person is asked before the AI uses it.
        #[serde(default)]
        rule: ServerRule,
        /// At least 8 characters, at most 14 KiB; kept byte for byte.
        value: SecretValue,
    },
    /// Replace a secret's value, at this computer only (`Response::Secrets`).
    /// As `SecretAdd`. Capability `secrets`.
    SecretSet {
        name: String,
        value: SecretValue,
    },
    /// Change a secret's note or rule (`Response::Secrets`). Capability
    /// `secrets`.
    SecretChange {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rule: Option<ServerRule>,
    },
    /// Forget a secret; its value is cleared from the key store
    /// (`Response::Secrets`). Capability `secrets`.
    SecretRemove {
        name: String,
    },
    /// Open the secrets' lock with its passphrase, at this computer only.
    /// The engine holds the opened lock in memory until it stops,
    /// `SecretLock`, or 12 hours without a use (`Response::Secrets`). Never
    /// kept, never written down, never logged. A wrong one: "That
    /// passphrase does not open the secrets."; five wrong ones in a row
    /// stop asking for a minute. Capability `secrets`.
    SecretUnlock {
        passphrase: Passphrase,
    },
    /// Close the secrets' lock (`Response::Secrets`). Capability `secrets`.
    SecretLock {},
    /// The secrets' passphrase, at this computer only (`Response::Secrets`):
    /// `new` alone sets one where there is none (every kept value is sealed
    /// with it, and the lock is open after); `old` and `new` change it (the
    /// values stay as they are); `old` alone removes it (every value is kept
    /// without a lock), which is refused where the key store is files.
    /// Each completes, or leaves everything as it was. Never kept, never
    /// written down, never logged. Capability `secrets`.
    SecretPassphrase {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        old: Option<Passphrase>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        new: Option<Passphrase>,
    },
    /// One of the AI's secret tools (`secret_list`, `secret_run`), asked by
    /// Octet's tool server for the thread's AI while its turn runs, with the
    /// tool's `input` as the AI gave it (a command holds `$secret(name)`,
    /// never a value). The engine asks the person as each secret's rule
    /// says, runs the command itself with the values in its environment
    /// only, and cleans what it printed (`Response::ServerTool`, the same
    /// answer a server tool has); a tool that could not be done is an answer
    /// too (`error`). Refused when the thread's AI is not working.
    /// Capability `secrets`.
    SecretTool {
        thread: ThreadId,
        tool: String,
        #[serde(default)]
        input: serde_json::Value,
    },
    /// Ask about a secret only once per thread, at this computer only, with
    /// the secrets' passphrase (`Response::Secrets`): where the secrets
    /// have one, `SecretChange` does not loosen a rule, so that a program
    /// of the person's (the AI's own shell among them) cannot do it unseen.
    /// The passphrase is checked against the lock (a wrong one: "That
    /// passphrase does not open the secrets.", counted as `SecretUnlock`
    /// counts it); the lock stays open or closed as it was. Where the
    /// secrets have no passphrase, or the secret is asked about once per
    /// thread already, it is done without one. Never kept, never written
    /// down, never logged. Capability `secrets`.
    SecretAskOnce {
        name: String,
        passphrase: Passphrase,
    },
    /// The person's answer to the AI's open question with choices
    /// `question_id` (an `EventKind::QuestionRequest` of the thread): one
    /// answer per question, or `dismissed` (closed without an answer;
    /// `answers` is then left empty). Refused, with one plain sentence,
    /// when it names no open question of the thread, a question already
    /// resolved, a question that was not asked, a label the question does
    /// not have, several labels for a single choice, typed text where the
    /// question takes none, or no answer to a question. Capability
    /// `questions`.
    Answer {
        thread: ThreadId,
        question_id: String,
        #[serde(default)]
        answers: Vec<QuestionAnswer>,
        #[serde(default)]
        dismissed: bool,
    },
    /// Octet's own tool `ask`, asked by Octet's tool server for the
    /// thread's AI while its turn runs, with the tool's `input` as the AI
    /// gave it. The engine checks it, puts the question to the person, and
    /// answers once the person has (`Response::ServerTool`, the answer a
    /// server tool has: the answers as JSON text, or the sentence that no
    /// answer was given); input that does not fit is an answer too
    /// (`error`). Refused when the thread's AI is not working. Capability
    /// `questions`.
    AskTool {
        thread: ThreadId,
        #[serde(default)]
        input: serde_json::Value,
    },
    /// Octet's own tool `notify_user`, asked by Octet's tool server for a
    /// thread while its turn runs: appends `EventKind::AgentNotice` via the
    /// runner and delivers a desktop/phone alert without pausing or ending the
    /// turn. Capability `notify_user`.
    NotifyUser {
        thread: ThreadId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        text: String,
        #[serde(default, skip_serializing_if = "is_false")]
        urgent: bool,
    },
    /// Ask the local engine for first-time per-`(thread, machine_id)` approval
    /// before delegating a sub-agent onto another computer in Octet Connect.
    /// Auto-allowed in `FullAuto` or once approved in this thread; refused for
    /// read-only threads, sub-agents, or when sub-agents are switched off.
    /// Capability `remote_delegate`.
    DelegateRemoteApprove {
        thread: ThreadId,
        machine_id: String,
        machine_name: String,
        summary: String,
        detail: String,
    },
    /// Record a delegated remote sub-agent on its local parent thread
    /// (`ThreadMeta::remote_helpers`), deduplicating by `(machine_id, thread_id)`.
    /// Answers with the updated parent `Response::Thread`.
    /// Capability `remote_delegate`.
    RegisterRemoteHelper {
        thread: ThreadId,
        helper: RemoteHelper,
    },
    /// Whether Computer Use is enabled and ready on this computer
    /// (`Response::ComputerStatus`). Capability `computer_use`.
    ComputerStatus {},
    /// Desktop windows visible on this computer (`Response::ComputerWindows`).
    /// Capability `computer_use`.
    ComputerWindows {
        #[serde(default)]
        thread: Option<ThreadId>,
        #[serde(default)]
        include_virtual: bool,
    },
    /// Current Computer Use state for `thread` (`Response::ComputerState`).
    /// Capability `computer_use`.
    ComputerState {
        thread: ThreadId,
    },
    /// Start receiving live preview frames for `thread`'s Computer Use session
    /// (`Notification::ComputerFrame`). Capability `computer_use`.
    ComputerFollow {
        thread: ThreadId,
        #[serde(default)]
        window: Option<String>,
        width: u32,
        height: u32,
    },
    /// Stop receiving live preview frames for `thread`'s Computer Use session.
    /// Capability `computer_use`.
    ComputerUnfollow {
        thread: ThreadId,
    },
    /// Acknowledge receipt of a Computer Use preview frame (`seq`) so the next
    /// frame may be sent. Capability `computer_use`.
    ComputerFrameAck {
        thread: ThreadId,
        seq: u64,
    },
    /// Control a thread's Computer Use session (take over, hand back, pause,
    /// emergency stop, or revoke approved apps). Capability `computer_use`.
    ComputerControl {
        thread: ThreadId,
        control: ComputerControlAction,
    },
    /// Send direct pointer or keyboard input to a window while taking over a
    /// Computer Use session. Never written to the journal. Capability
    /// `computer_use`.
    ComputerInput {
        thread: ThreadId,
        window: String,
        input: ComputerInput,
    },
    /// Start, stop, or inspect a sandboxed desktop backend on this computer.
    /// Capability `computer_use`.
    ComputerSandbox {
        sandbox: ComputerSandboxAction,
    },
    /// One of the AI's Computer Use tools (`computer_windows`,
    /// `computer_snapshot`, `computer_act`, `computer_screenshot`,
    /// `computer_wait`, `computer_launch`, `computer_release`), asked by
    /// Octet's local tool server while the thread's turn runs
    /// (`Response::ComputerTool`). Capability `computer_use`.
    ComputerTool {
        thread: ThreadId,
        name: String,
        #[serde(default)]
        input: serde_json::Value,
    },
}

/// The longest a secret's note may be, in characters.
pub const SECRET_NOTE_MAX: usize = 300;

/// A secret's value in a request (`Request::SecretAdd`, `SecretSet`):
/// written as the text it is, but never shown when a request is printed.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Default)]
#[serde(transparent)]
pub struct SecretValue(pub String);

impl std::fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[hidden]")
    }
}

/// The state of a computer's secrets' lock.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SecretLockState {
    /// There is no passphrase: the values are kept as they are (only where
    /// the key store is the system's own).
    #[default]
    None,
    /// There is a passphrase and the lock is closed: no value can be used.
    Locked,
    /// The engine holds the lock open.
    Open,
}

/// A named secret, as a device is told it. Never a value, nor its length.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SecretInfo {
    pub name: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub rule: ServerRule,
    /// When it was added, or its value replaced (a note or rule changed is
    /// not a change of the secret).
    pub changed: DateTime<Utc>,
}

/// This computer's secrets and their lock (`Request::Secrets`,
/// `Notification::Secrets`).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct SecretList {
    #[serde(default)]
    pub secrets: Vec<SecretInfo>,
    #[serde(default)]
    pub lock: SecretLockState,
    /// This computer requires a passphrase (its key store is files): a
    /// secret cannot be added before one is set, nor the passphrase removed.
    #[serde(default)]
    pub lock_required: bool,
}

fn ssh_port() -> u16 {
    22
}

/// The longest a server's name may be, in characters.
pub const SERVER_NAME_MAX: usize = 40;
/// The longest a server's note may be, in characters.
pub const SERVER_NOTE_MAX: usize = 300;

/// A passphrase in a request (`Request::ServerUnlock`): written as the text
/// it is, but never shown when a request is printed.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Default)]
#[serde(transparent)]
pub struct Passphrase(pub String);

impl std::fmt::Debug for Passphrase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[hidden]")
    }
}

/// When the person is asked before the AI uses a server.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ServerRule {
    /// Every use is asked.
    #[default]
    Ask,
    /// The first use in each thread is asked; then it is allowed in that
    /// thread until the thread is archived or the engine restarts.
    Thread,
}

/// The public half of a server's key: what goes into the server's
/// `~/.ssh/authorized_keys`.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerKeyInfo {
    /// `ssh-ed25519`, `ecdsa-sha2-nistp256`, … (never RSA).
    pub algorithm: String,
    /// The public line (`ssh-ed25519 AAAA… octet-staging`).
    pub public: String,
    /// `SHA256:…`.
    pub fingerprint: String,
}

/// The identity a server showed (its host key), as pinned.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerHostKey {
    pub algorithm: String,
    /// `SHA256:…`.
    pub fingerprint: String,
    /// The public host key, as `known_hosts` writes it (`ssh-ed25519 AAAA…`).
    pub key: String,
}

/// A project's server (`Request::Servers`). Never a private key.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerInfo {
    pub id: String,
    /// The project's folder.
    pub project: PathBuf,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    #[serde(default)]
    pub note: String,
    pub key: ServerKeyInfo,
    /// The key is kept locked with a passphrase.
    #[serde(default)]
    pub locked: bool,
    /// The identity it is pinned to; none before the first use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_key: Option<ServerHostKey>,
    /// A different identity it answered with since: every use is refused
    /// until `Request::ServerForgetHost`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_key_changed: Option<ServerHostKey>,
    #[serde(default)]
    pub rule: ServerRule,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used: Option<DateTime<Utc>>,
    /// It can be used now: its key is not locked, or the engine holds it open.
    #[serde(default)]
    pub unlocked: bool,
}

fn github_com() -> String {
    GITHUB_COM.to_string()
}

/// GitHub's own host, the one an account is on unless said.
pub const GITHUB_COM: &str = "github.com";

/// How Octet gets a GitHub account's token (`GithubAccount::kind`).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GithubAccountKind {
    /// A login the person's own `gh` program has: its token is asked from
    /// `gh` each time it is used.
    #[default]
    Gh,
    /// A token the person pasted, kept in this computer's key store.
    Token,
}

/// A GitHub account (`Request::GithubAccounts`). Never a token.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct GithubAccount {
    pub id: String,
    pub label: String,
    #[serde(default = "github_com")]
    pub host: String,
    #[serde(default)]
    pub login: String,
    #[serde(default)]
    pub kind: GithubAccountKind,
    /// It can be used now: `gh` still has the login, or the key store still
    /// has the token.
    #[serde(default)]
    pub usable: bool,
}

/// A login the person's own `gh` program has (`Request::GithubLogins`).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct GithubLogin {
    pub host: String,
    pub login: String,
    /// The one `gh` uses for that host when nobody says which.
    #[serde(default)]
    pub active: bool,
}

/// A repository on GitHub (`ProjectInfo::repository`).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct GithubRepository {
    #[serde(default = "github_com")]
    pub host: String,
    pub owner: String,
    pub name: String,
}

/// A repository an account can reach (`Request::GithubRepositories`).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct GithubRepo {
    pub owner: String,
    pub name: String,
    #[serde(default)]
    pub private: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// When it was last pushed to (RFC 3339, as GitHub says it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pushed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_branch: Option<String>,
}

/// A project's branch and its threads together (`Request::ProjectWork`,
/// `Notification::ProjectWork`). A project whose folder is not in git, or
/// is gone, has no `branch` and no `threads`.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectWork {
    /// The branch the project folder is on; `None` on no branch (detached),
    /// outside git, or gone.
    #[serde(default)]
    pub branch: Option<String>,
    /// How many tracked files in it have changes not committed.
    #[serde(default)]
    pub uncommitted: u32,
    /// How many commits its branch has that the branch it follows on the
    /// remote has not; `None`: it follows none.
    #[serde(default)]
    pub to_push: Option<u32>,
    /// The remote's name (the one its branch follows, else `origin`, else
    /// the first); `None`: it has none.
    #[serde(default)]
    pub remote: Option<String>,
    /// How many commits the branch it follows on the remote has that its
    /// branch has not, from a fetch made at most every five minutes as the
    /// project's account; `None`: it follows none, or the fetch failed.
    /// Capability `github_accounts`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_pull: Option<u32>,
    /// One per thread of the project that has a copy of its own (archived
    /// ones too, never a sub-agent), in the order of the threads' list.
    #[serde(default)]
    pub threads: Vec<ThreadWork>,
}

/// One thread of a project, as merging it goes (`ProjectWork::threads`).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ThreadWork {
    pub thread: ThreadId,
    /// The branch of its copy.
    pub branch: String,
    /// Commits its branch has that the project's branch has not.
    #[serde(default)]
    pub ahead: u32,
    /// Commits the project's branch has that its branch has not.
    #[serde(default)]
    pub behind: u32,
    /// Its copy has changes not committed.
    #[serde(default)]
    pub uncommitted: bool,
    /// The files that would clash if it were merged now, as committed:
    /// empty when none would; `None` when this computer's git cannot say
    /// (older than 2.38).
    #[serde(default)]
    pub clashes: Option<Vec<String>>,
    /// A combining is left open in its copy: the files that still have
    /// both versions in them (empty once all are finished; the next commit
    /// concludes it). `None`: none is open.
    #[serde(default)]
    pub combining: Option<Vec<String>>,
    /// Its AI (or one of its sub-agents) is working.
    #[serde(default)]
    pub working: bool,
    /// Its copy's folder was put away (the thread is archived).
    #[serde(default)]
    pub put_away: bool,
    /// Its branch has commits since its copy was made and the project's
    /// branch has all of them: its work is merged, however far the
    /// project's branch has gone on since (a merge commit is one more).
    #[serde(default)]
    pub merged: bool,
}

/// What a Merge all came to (`Request::ProjectMergeAll`).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct MergedAll {
    /// The threads merged, in order.
    #[serde(default)]
    pub merged: Vec<ThreadId>,
    /// The threads passed over, each with why.
    #[serde(default)]
    pub skipped: Vec<MergeSkipped>,
    /// The thread it stopped at, when it did.
    #[serde(default)]
    pub stopped: Option<MergeStopped>,
    /// The threads not got to after the stop, in order.
    #[serde(default)]
    pub left: Vec<ThreadId>,
    /// The project's check command, when it ran (after at least one thread
    /// was merged and nothing stopped).
    #[serde(default)]
    pub check: Option<MergeCheck>,
}

/// A thread a Merge all passed over: `why` follows the thread's name
/// ("is still working", "is in the middle of combining", "has nothing to
/// merge", "is not a thread of this project with a copy of its own").
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct MergeSkipped {
    pub thread: ThreadId,
    pub why: String,
}

/// The thread a Merge all stopped at: the files that clash (empty when it
/// failed for another reason) and why, in one sentence.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct MergeStopped {
    pub thread: ThreadId,
    #[serde(default)]
    pub files: Vec<String>,
    pub why: String,
}

/// How the project's check command ended after a Merge all: `ok`, it
/// succeeded; `said`, the end of what it printed (at most
/// [`PROJECT_CHECK_SAID`] characters).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct MergeCheck {
    pub ok: bool,
    #[serde(default)]
    pub said: String,
}

/// A project of this computer (`Request::ProjectList`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ProjectInfo {
    /// The folder, its full path, as the threads that work for it name it.
    pub dir: PathBuf,
    /// The person's name for it; left out, the folder's own name is shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    /// The folder is there and is a folder. A folder whose look did not
    /// answer in two seconds (a network drive) is taken to be there.
    #[serde(default = "yes")]
    pub exists: bool,
    /// The command run after a Merge all (`ProjectSet::check`); left out:
    /// none. Capability `project_merge`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<String>,
    /// Its repository on GitHub: the one recorded for it
    /// (`Request::ProjectRepositorySet`), else the one its remotes name
    /// (`upstream`, `github`, `origin`, then any other). Capability
    /// `github_accounts`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<GithubRepository>,
    /// The name of the remote that points at it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    /// That remote is reached over SSH: the person's own SSH is used for it,
    /// never the account's token.
    #[serde(default, skip_serializing_if = "is_false")]
    pub over_ssh: bool,
    /// The GitHub account (its id) git and `gh` act on it as; left out: the
    /// person's own setup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_account: Option<String>,
    /// This engine would delete the folder with the project
    /// (`Request::ProjectRemove::files`): it is there, a real folder (not a
    /// link) directly inside this computer's projects folder. Capability
    /// `project_files`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub files_removable: bool,
}

impl Default for ProjectInfo {
    fn default() -> Self {
        ProjectInfo {
            dir: PathBuf::new(),
            name: None,
            pinned: false,
            exists: true,
            check: None,
            repository: None,
            remote: None,
            over_ssh: false,
            github_account: None,
            files_removable: false,
        }
    }
}

/// What [`Request::Propose`] suggests.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Proposal {
    /// A commit message: `title` its first line (at most 72 characters),
    /// `body` up to five short lines (may be empty).
    Commit,
    /// A pull request: `title` (at most 72 characters) and `body` (a few
    /// sentences).
    PullRequest,
}

/// Something a person does in a tab of a thread's browser
/// (`Request::BrowserInput`). Positions are in the page's own pixels.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum BrowserInput {
    Mouse {
        action: BrowserMouse,
        x: f64,
        y: f64,
        #[serde(default)]
        button: BrowserButton,
        /// How many clicks this press or release is part of (2 for the
        /// second of a double click).
        #[serde(default)]
        clicks: u32,
        #[serde(default)]
        modifiers: BrowserModifiers,
    },
    /// The wheel turned at a place: by `dx`, `dy` pixels (positive `dy` is down).
    Wheel {
        x: f64,
        y: f64,
        dx: f64,
        dy: f64,
        #[serde(default)]
        modifiers: BrowserModifiers,
    },
    /// A key went down or up: its name as a browser gives it (`a`,
    /// `Enter`, `ArrowLeft`, `Backspace`).
    Key {
        key: String,
        down: bool,
        #[serde(default)]
        modifiers: BrowserModifiers,
    },
    /// Whole text, put in where the focus is (a phone's keyboard, a paste).
    Text { text: String },
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BrowserMouse {
    Move,
    Press,
    Release,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum BrowserButton {
    #[default]
    None,
    Left,
    Middle,
    Right,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct BrowserModifiers {
    #[serde(default)]
    pub alt: bool,
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default)]
    pub meta: bool,
    #[serde(default)]
    pub shift: bool,
}

/// Where a tab goes (`Request::BrowserGo`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BrowserGo {
    Address {
        address: String,
    },
    Back {},
    Forward {},
    Reload {},
    /// The page again, ignoring what the browser kept of it (its cache).
    /// Waits for the page as `Reload` does. Capability `browser_more`.
    HardReload {},
    /// Stop loading: the page keeps what has come. Answered with the tab as
    /// it then is (`Response::BrowserTab`, not loading). A `Go` or an open
    /// that was waiting for the page ends as stopped (`BrowserLoad::Stopped`),
    /// not as a failure. Capability `browser_more`.
    Stop {},
}

/// The zoom levels of a thread's pages, in percent (as a browser's own:
/// `BrowserSet::zoom` takes the nearest).
pub const BROWSER_ZOOMS: [u32; 17] =
    [25, 33, 50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300, 400, 500];

/// The zoom level nearest to `percent` (the lower of two as near).
pub fn browser_zoom(percent: u32) -> u32 {
    let mut nearest = BROWSER_ZOOMS[0];
    for level in BROWSER_ZOOMS {
        if level.abs_diff(percent) < nearest.abs_diff(percent) {
            nearest = level;
        }
    }
    nearest
}

/// Where a recording is turned into text (`Request::DictationWrite`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DictationPlace {
    /// This computer's own speech helper, with a speech model on this
    /// computer. `None`: the first one on Octet's list that is here.
    Computer {
        #[serde(default)]
        model: Option<String>,
    },
    /// A service on the internet (`openai`, `xai` or `openrouter`), with
    /// the key of one of this computer's API-key accounts of that
    /// service's own provider (`account`, its id; never a subscription,
    /// never one with an address of its own). `model`: OpenRouter's model.
    Service {
        provider: String,
        account: String,
        #[serde(default)]
        model: Option<String>,
    },
}

/// A speech model on Octet's list, and whether it is on this computer
/// (`Response::SpeechModels`; the desktop app's `voice_models`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SpeechModelInfo {
    pub id: String,
    pub name: String,
    pub about: String,
    pub bytes: u64,
    /// The one language it writes, when it writes one only; `None`: several.
    #[serde(default)]
    pub only: Option<String>,
    pub licence: String,
    /// The languages it writes, as short codes.
    #[serde(default)]
    pub languages: Vec<String>,
    /// Whether it can work out the language from the sound.
    #[serde(default)]
    pub detects: bool,
    /// How many words in a hundred it gets wrong, per language.
    #[serde(default)]
    pub wrong: BTreeMap<String, f64>,
    /// How many seconds 30 seconds of speech take on a reference processor.
    #[serde(default)]
    pub seconds: f64,
    #[serde(default)]
    pub downloaded: bool,
    /// How much of it an unfinished download has fetched, in bytes.
    #[serde(default)]
    pub partly: u64,
}

/// A speech model a service on the internet offers
/// (`Response::CloudSpeechModels`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct CloudSpeechModel {
    pub id: String,
    pub name: String,
}

/// One message of a conversation that is continued here
/// (`Request::ThreadAdopt`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct AdoptedMessage {
    /// `user` or `assistant`.
    pub role: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ts: Option<DateTime<Utc>>,
}

/// Where a project came from (the answer to `Request::ProjectOrigin`).
/// Everything is empty for a folder that is not a git project.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct Origin {
    /// The address of its remote `origin`; `None` when it has none.
    #[serde(default)]
    pub address: Option<String>,
    /// The branch that is checked out; `None` when none is.
    #[serde(default)]
    pub branch: Option<String>,
    /// There are commits that were never pushed. (A branch with no upstream
    /// counts every commit that is on no remote branch.)
    #[serde(default)]
    pub unpushed: bool,
    /// There are changes that are not committed.
    #[serde(default)]
    pub changes: bool,
    /// The top folder of the project's repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<PathBuf>,
    /// The set-up command of `.octet/copy.json` in its last commit, which a
    /// thread's own copy of it runs once allowed (`Settings::trusted_setup`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<String>,
}

/// The most a project sent from another computer may be, as it travels (2 GiB).
pub const PROJECT_SEND_MOST: u64 = 2 * 1024 * 1024 * 1024;

/// What a project that travels from one computer to another is, besides its
/// files (made by `octet_workspace::send::pack`, read by `unpack`).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectSent {
    /// The folder's own name.
    #[serde(default)]
    pub name: String,
    /// It is a git project (its top folder). `false`: plain files; no
    /// repository is made there.
    #[serde(default)]
    pub git: bool,
    /// The branch that is checked out; `None` when none is (or it is not a git
    /// project).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The commit it is on, 40 or 64 hex digits; `None` without commits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// The address of its remote `origin`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    /// The branch of `origin` its branch follows (`main`, not `origin/main`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    /// The text of its `.git/info/exclude` (files kept out of git on that
    /// computer only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclude: Option<String>,
    /// How many bytes the file that carries it has.
    #[serde(default)]
    pub size: u64,
}

/// Which item of the shared set: its kind (`profile`, `setting`, `rules`,
/// `skill`, `agent`, `command`, … — text, so that a machine can meet a
/// kind it does not know) and its name within that kind.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SharedKey {
    pub kind: String,
    pub name: String,
}

/// An item of the shared set as a machine lists it.
///
/// An entry with `unfit` is on that machine but cannot be shared from it
/// (a skill over the limits, a file that is not text or could not be read
/// just then). It is to be left alone: it is neither sent anywhere, nor
/// taken for removed and removed elsewhere, nor overwritten or removed on
/// that machine (`Request::SharedApply` refuses both for it). Only an item
/// that is not listed at all is not there.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct SharedEntry {
    pub kind: String,
    pub name: String,
    /// Equal on every machine exactly when the content is equal. Empty for
    /// an entry with `unfit`.
    pub hash: String,
    /// One plain sentence saying why this item, which is here, cannot be
    /// shared. `Request::SharedGet` gives no content for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unfit: Option<String>,
    /// For the kinds that are files: the newest time of change among the
    /// item's files, as the file system says it. None for the kinds that
    /// live in the engine's state (and from a build before this field).
    /// Octet Connect's link uses it to date a change it notices only
    /// later, when the file was changed while it was not running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<DateTime<Utc>>,
}

/// An item of the shared set with its content, whose form depends on the
/// kind. Without content: the item is not there (`Response::Shared`), or
/// is to be removed (`Request::SharedApply`).
///
/// The content of a secret kind (`account`, `tool_server`) is never
/// readable here: it is `{"key": "<key id>", "sealed": "<base64>"}`,
/// sealed and opened by the engine with the machines' network key.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct SharedItem {
    pub kind: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<serde_json::Value>,
    /// In `Response::Shared`, for a content that cannot be hashed by
    /// whoever carries it (a sealed one): the hash `SharedList` gives for
    /// exactly this content. Left out, the hash is
    /// `octet_core::shared::hash` of the content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
    /// In `Request::SharedApply`: what this item is expected to replace,
    /// as the hash this machine listed for it (empty: it is not here).
    /// The item is taken only if that is still so at the moment it is
    /// written; otherwise it fails with `SharedFailure::changed_here`.
    /// Left out: no condition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was: Option<String>,
}

/// An item `Request::SharedApply` could not take, and one plain sentence
/// saying why.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct SharedFailure {
    pub kind: String,
    pub name: String,
    pub why: String,
    /// Not a failure of the item itself: it was not taken because what is
    /// here is no longer what the item said it replaces (`SharedItem::was`).
    /// Whoever carries it looks again; nothing was changed.
    #[serde(default, skip_serializing_if = "is_false")]
    pub changed_here: bool,
}

/// A subscription account the person has on another of their machines and
/// not on this one (`Request::AccountsElsewhere`). Only these four things
/// travel between machines about a subscription: never its login.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct AccountElsewhere {
    pub provider: ProviderId,
    /// The name the person gave it there.
    pub label: String,
    /// Who it is signed in as there (`Account::identity`); empty when that
    /// machine does not know.
    #[serde(default)]
    pub identity: String,
    /// Its id there: `SignInStart::account` signs it in here under this id.
    pub account: AccountId,
    /// The machines it is signed in on (device ids), at least one. The
    /// same account on two machines is one entry.
    #[serde(default)]
    pub devices: Vec<String>,
}

/// A program whose subscription can be signed in to on this machine
/// (`Response::Services`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ServiceProgram {
    pub id: String,
    pub name: String,
    /// More than one account of it can be connected.
    pub several_accounts: bool,
    /// Octet has not been tried with the real program yet.
    pub untried: bool,
    /// Its sign-in can be followed inside a window (`Request::SignInStart`).
    pub guided_sign_in: bool,
}

/// A service an account can be added for with an API key (`Response::Services`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ApiService {
    /// Also the `provider` of its accounts and of its catalog entry.
    pub id: String,
    pub name: String,
    /// An account of it needs the address of the service.
    pub needs_base_url: bool,
}

/// The most folders a [`FolderList`] names.
pub const FOLDERS_MAX: usize = 2000;

/// The folders inside one folder (the answer to `Request::Folders`): no
/// files, nothing whose name starts with a dot, sorted without regard to
/// upper and lower case, [`FOLDERS_MAX`] at most.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct FolderList {
    /// The folder that was listed.
    pub path: PathBuf,
    /// The folder it is in; `None` at the top.
    #[serde(default)]
    pub parent: Option<PathBuf>,
    /// Where to start from: the drives on Windows, `/` elsewhere.
    #[serde(default)]
    pub roots: Vec<PathBuf>,
    #[serde(default)]
    pub folders: Vec<FolderEntry>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct FolderEntry {
    pub name: String,
    /// It has a `.git` inside: a project kept with git.
    #[serde(default)]
    pub git: bool,
}

fn eighty() -> u16 {
    80
}

fn twenty_four() -> u16 {
    24
}

/// A terminal: a shell of the user's own, open in the folder a thread works
/// in. It is held by a small program of its own, so it stays open when the
/// window closes and when Octet is updated.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct TerminalInfo {
    pub id: String,
    pub thread: ThreadId,
    /// The folder it was opened in.
    pub cwd: PathBuf,
    /// The shell's name, for showing: `PowerShell`, `bash`.
    pub shell: String,
    pub cols: u16,
    pub rows: u16,
    pub started_at: DateTime<Utc>,
}

/// What the engine tells a terminal's host.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "snake_case")]
pub enum TerminalCommand {
    Input {
        text: String,
    },
    Resize {
        cols: u16,
        rows: u16,
    },
    /// Stop the shell and leave.
    Close {},
}

/// What a terminal's host tells the engine. What the shell prints is bytes
/// (not always whole characters), so it travels as base64.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "snake_case")]
pub enum TerminalMessage {
    Output {
        data: String,
    },
    /// Sent first after connecting: what the terminal printed lately, for
    /// an engine that was not there to see it.
    Replay {
        data: String,
    },
    /// The shell has ended; the host leaves next.
    Exited {
        #[serde(default)]
        code: Option<i32>,
    },
}

/// What to show the person who is signing in (the answer to
/// `Request::SignInStart`). Neither the addresses nor a code are ever
/// written to a log or kept.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct SignInStep {
    /// Names this sign-in in `SignInCode`, `SignInCancel` and `SignInDone`.
    pub id: String,
    pub provider: ProviderId,
    /// The vendor's page, to open on any device.
    #[serde(default)]
    pub address: Option<String>,
    /// The vendor's page in the form that only works in a browser on the
    /// machine itself, because it reports back to the program there. It
    /// needs no code.
    #[serde(default)]
    pub local_address: Option<String>,
    /// The vendor's program opens the machine's own browser by itself: a
    /// window on that machine has nothing to open.
    #[serde(default)]
    pub opened: bool,
    /// After the sign-in is approved at `address`, the page shows a code
    /// that is sent on with `SignInCode`.
    #[serde(default)]
    pub wants_code: bool,
    /// A code to type in on the page at `address`.
    #[serde(default)]
    pub show_code: Option<String>,
    /// With `wants_code`: the sign-in is finished only by the code the
    /// page shows at its end, even in a browser on this machine (nothing
    /// here listens for the answer). Antigravity.
    #[serde(default)]
    pub ends_with_code: bool,
    /// The sign-in was to go without a code (`SignInStart::code_free`) and
    /// gives one after all: one sentence saying why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why_code: Option<String>,
}

/// A message Octet sends by itself on a schedule, in a new thread each time.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Automation {
    /// Made by the engine when empty.
    #[serde(default)]
    pub id: String,
    pub name: String,
    /// The message. May start with `/name` (a skill or a custom command).
    pub prompt: String,
    pub project_dir: PathBuf,
    /// The model to use. Left out: the one new threads start on.
    #[serde(default)]
    pub target: Option<Target>,
    /// Follow this Model Profile instead of one model.
    #[serde(default)]
    pub profile: Option<String>,
    /// Left out: ask before anything that changes files or runs commands.
    #[serde(default)]
    pub permission: Option<PermissionMode>,
    /// Where each run works. `auto`: in its own copy when the project is a
    /// git repository, else in the project folder.
    #[serde(default)]
    pub isolation: Isolation,
    pub schedule: Schedule,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub last_run: Option<DateTime<Utc>>,
    /// The thread of the latest run.
    #[serde(default)]
    pub last_thread: Option<ThreadId>,
    /// When it runs next. Filled in by the engine; nothing while switched off.
    #[serde(default)]
    pub next_run: Option<DateTime<Utc>>,
    /// Reuse the same thread on each run, clearing the conversation first.
    #[serde(default, skip_serializing_if = "is_false")]
    pub reuse_thread: bool,
    /// Reused thread's ID once created (when `reuse_thread` is true).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    /// Optional reasoning effort override for this automation (e.g. "low", "medium", "high").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// Why the latest run was skipped or failed, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    /// Optional shell command run before launching a scheduled run; non-zero
    /// exit skips the run at 0 tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_command: Option<String>,
    /// When true, a completed reply containing a line `OCTET_QUIET` keeps the
    /// run quiet (unread = false, archived unless reused, no Finished alert).
    #[serde(default, skip_serializing_if = "is_false")]
    pub quiet_if_unchanged: bool,
    /// When true, pin the latest run's thread and unpin prior threads of this
    /// automation.
    #[serde(default, skip_serializing_if = "is_false")]
    pub single_pin: bool,
    /// When true (for a specific model target), resolve the target upward to
    /// the newest version in the same model family before launching.
    #[serde(default, skip_serializing_if = "is_false")]
    pub follow_model: bool,
    /// When a scheduled run was last skipped at 0 tokens by `gate_command`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_gate_skipped_at: Option<DateTime<Utc>>,
}

/// When an automation runs.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Schedule {
    /// Every `minutes` minutes (at least 5).
    Every { minutes: u32 },
    /// At a time of day in the computer's local time, on the given weekdays
    /// (1 = Monday … 7 = Sunday; empty = every day).
    Daily {
        hour: u8,
        minute: u8,
        #[serde(default)]
        days: Vec<u8>,
    },
    /// Run once at a specific UTC instant (chosen in local date & time).
    Once { at: DateTime<Utc> },
}

fn thirty() -> u32 {
    30
}

/// Switches that apply to every thread.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// When an account runs out, carry on with the next account of the same
    /// provider. Off unless the user turns it on.
    #[serde(default)]
    pub failover: bool,
    #[serde(default = "yes")]
    pub notifications: bool,
    /// Which alert kinds to send, and whether to pause phone alerts while
    /// active at this computer (capability `alert_controls`). Shared.
    #[serde(default)]
    pub alert_prefs: AlertPrefs,
    /// Keep the computer from sleeping while threads are working. Shared.
    #[serde(default = "yes")]
    pub keep_awake: bool,
    /// Only keep the computer from sleeping while plugged into AC power. Shared.
    #[serde(default, skip_serializing_if = "is_false")]
    pub keep_awake_on_ac_only: bool,
    /// Offer threads the tool for handing a job to a sub-agent.
    #[serde(default = "yes")]
    pub sub_agents: bool,
    /// The model each agent runs on, by agent name: loose model text or
    /// `profile/<alias>`. Agents without an entry follow their own file,
    /// and failing that the thread that started them.
    #[serde(default)]
    pub agent_models: BTreeMap<String, String>,
    /// Skills that are switched off, by name. The AI is not told about them
    /// and `/name` does not use them.
    #[serde(default)]
    pub disabled_skills: BTreeSet<String>,
    /// Give every AI Octet's working rules (the house rules).
    #[serde(default = "yes")]
    pub house_rules: bool,
    /// Start Octet's engine when the user signs in to the computer, so that
    /// automations run without a window being opened first.
    #[serde(default)]
    pub start_with_computer: bool,
    /// Tool servers that are switched off, by name: no AI is offered them.
    #[serde(default)]
    pub disabled_mcp_servers: BTreeSet<String>,
    /// Project folders whose `.mcp.json` the user has allowed. A project's
    /// tool servers are programs the project chose, so they are started
    /// only after this.
    #[serde(default)]
    pub trusted_mcp_projects: BTreeSet<PathBuf>,
    /// Tool servers of the user's own list that stay on this computer, by
    /// name: they are not shared with the user's other machines, and one
    /// of the same name is not taken from them. Per machine, never shared.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub local_mcp_servers: BTreeSet<String>,
    /// Keep the engine running when nothing is going on, instead of
    /// letting it leave after half an hour: for a computer that should
    /// take work at any time. On Linux the engine is then also started by
    /// the system when the computer starts.
    #[serde(default)]
    pub stay_on: bool,
    /// How dictation is set up (the app only; the terminal has none).
    #[serde(default)]
    pub voice: Voice,
    /// What Connect may do here: what the user's other devices may do on
    /// this computer when it is joined to an Octet Connect.
    #[serde(default)]
    pub connect: ConnectAccess,
    /// Where projects are cloned to when no folder is named
    /// (`Request::ProjectClone`), and where choosing a folder starts. Not
    /// set: `projects` in the person's home folder. Per machine, never shared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projects_dir: Option<PathBuf>,
    /// The set-up commands the person allowed, by the top folder of the
    /// project, each with the command's text as it was allowed: a thread's
    /// own copy of that project runs it (from `.octet/copy.json` in the
    /// commit the copy starts from) only while it is exactly this text. Per
    /// machine, never shared.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub trusted_setup: BTreeMap<PathBuf, String>,
    /// Refuse a short list of commands that are never meant (deleting the
    /// home folder or a disk, formatting a disk, deleting a repository on
    /// GitHub): `octet_core::guard`. Not a sandbox. Off takes effect on the
    /// next command; on does too, except for a Claude Code or Codex started
    /// while it was off (they get the hook at their next start). Shared.
    #[serde(default = "yes")]
    pub guard: bool,
    /// Carry on by itself when a turn stopped because a limit was reached
    /// (once the service's own reset time has come), the service was busy,
    /// or the connection was lost. Shared.
    #[serde(default = "yes")]
    pub wait_for_reset: bool,
    /// The longest Octet waits for a limit to reset: further away, it does
    /// not wait at all. Shared.
    #[serde(default)]
    pub longest_wait: LongestWait,
    /// Let a small model of the same account write a new thread's name after
    /// its first answer, and suggest commit messages and pull-request texts
    /// (`Request::Propose`). Shared.
    #[serde(default = "yes")]
    pub written_names: bool,
    /// Going back, or forking, at a point on Claude Code carries on inside
    /// Claude Code's own conversation cut there (`--resume-session-at`, an
    /// option Claude Code does not document), so it keeps its own memory up
    /// to that point. Off unless switched on: it is there to be tried. A
    /// fork of everything does so either way. Shared.
    #[serde(default)]
    pub claude_keeps_memory: bool,
    /// The Codex accounts Octet signed in on this computer share one store
    /// of conversations (`<octet home>/codex-shared`), so that a thread that
    /// moves to another of them carries on in the same Codex conversation.
    /// On unless switched off. Off: no account joins the store any more,
    /// and a thread that moves is told what was said, as before; accounts
    /// that joined already stay joined. Shared.
    #[serde(default = "yes")]
    pub codex_shared: bool,
    /// Octet looks for new versions of the AI programs you use (on the
    /// makers' own pages, at most every six hours) and says when one is
    /// out. Off: it does not look and says nothing; the version installed
    /// is still shown. On unless switched off. Shared.
    #[serde(default = "yes")]
    pub provider_updates: bool,
    /// Automatically update idle AI programs (Claude Code, Codex) once a new
    /// release has been out for 24 hours and no threads are using it. Opt-in
    /// (`false` by default). Shared.
    #[serde(default, skip_serializing_if = "is_false")]
    pub auto_update_providers: bool,
    /// Octet checks for signed updates to itself in the background and
    /// installs them without interrupting running threads. On unless switched
    /// off. Shared. Capability `self_update`.
    #[serde(default = "yes")]
    pub auto_update: bool,
    /// Octet's own agents, skills and commands the person removed: gone
    /// from every list, thread and `/name`. Only the library requests (and
    /// Connect's shared set) change it (`Request::SetSettings` keeps it as it
    /// is). Shared.
    #[serde(default, skip_serializing_if = "RemovedBuiltins::is_empty")]
    pub removed_builtins: RemovedBuiltins,
    /// Extra folders linked to a project as read context, keyed by the
    /// project's folder path. Per machine, never shared across Connect.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub project_extra_dirs: BTreeMap<PathBuf, Vec<PathBuf>>,
    /// Automatically compact a thread after a completed turn once its context
    /// reaches this fullness percentage (`50..=95`). `None` = off by default.
    /// Shared across Connect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_compact_percent: Option<u8>,
    /// Per-provider override for [`Self::auto_compact_percent`].
    /// `Some(None)` disables auto-compact for that provider even when the
    /// global threshold is set; `Some(Some(p))` uses `p` (`50..=95`). Shared.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub auto_compact_by_provider: BTreeMap<String, Option<u8>>,
    /// Play a short chime when a thread finishes an answer (capability
    /// `synced_app_settings`). Shared.
    #[serde(default = "yes")]
    pub finish_sound: bool,
    /// While the AI is working, Enter steers and Ctrl+Enter queues (capability
    /// `synced_app_settings`). Shared.
    #[serde(default)]
    pub enter_steers: bool,
    /// Custom keyboard shortcut overrides (`id -> Some(combo)` or `None` for
    /// unassigned; omitted keys use their built-in defaults; capability
    /// `synced_app_settings`). Shared.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub shortcuts: BTreeMap<String, Option<String>>,
    /// How diffs are displayed (`inline` or `split`; capability
    /// `synced_app_settings`). Shared.
    #[serde(default)]
    pub diff_layout: DiffLayout,
    /// How the sidebar thread list is arranged (`latest` or `project`;
    /// capability `synced_app_settings`). Shared.
    #[serde(default)]
    pub list_arrange: ListArrange,
    /// Whether archived threads are shown in the sidebar (capability
    /// `synced_app_settings`). Shared.
    #[serde(default)]
    pub show_archived: bool,
    /// Whether thread search includes archived threads (capability
    /// `synced_app_settings`). Shared.
    #[serde(default)]
    pub search_archived: bool,
    /// Languages spoken for dictation (short codes like `en`, `sv`; empty
    /// means fall back to the device's system language; capability
    /// `synced_app_settings`). Shared.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub voice_languages: Vec<String>,
    /// Interrupt running tools immediately when steering a Claude Code turn
    /// instead of queuing the steer until the current step finishes. Shared.
    #[serde(default)]
    pub fast_steer: bool,
    /// Named model tiers for sub-agent delegation (e.g. `fast -> claude/haiku`,
    /// `reasoning -> profile/deep`), usable via `delegate(model: "tier/fast")`.
    /// Shared across Connect.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub router_tiers: BTreeMap<String, String>,
    /// When a Model Profile thread failed over to a lower row due to rate
    /// limits, automatically return to row 0 once the primary account's reset
    /// time has passed (+60s grace). Opt-in (`false` by default). Shared.
    #[serde(default, skip_serializing_if = "is_false")]
    pub failover_return_to_primary: bool,
    /// Shared setting names that this computer keeps locally instead of
    /// syncing through Octet Connect. Strictly per-machine, never shared.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub local_setting_overrides: BTreeSet<String>,
    /// Automatic GitHub account selection by lowercased GitHub owner/org name
    /// (`owner -> github_account_id`), used when a project has no explicit
    /// per-project GitHub account set. Shared across Connect.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub github_owner_rules: BTreeMap<String, String>,
    /// Default model/effort target used when opening a new side question.
    /// `None` falls back to the parent thread's target. Shared across Connect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side_question_target: Option<Target>,
    /// Starred/favorite model keys (`"provider/model"`, max 32) floated to the
    /// top of the model picker. Shared across Connect.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub favorite_models: Vec<String>,
    /// Resize pasted/dropped images larger than 2048px on the longest edge
    /// before sending. Opt-in (`false` by default). Shared across Connect.
    #[serde(default, skip_serializing_if = "is_false")]
    pub resize_images: bool,
    /// Clean up dictated punctuation, capitalization and technical terms with a
    /// small model after transcription finishes (capability `voice_cleanup`).
    /// Opt-in (`false` by default). Shared across Connect.
    #[serde(default, skip_serializing_if = "is_false")]
    pub voice_cleanup: bool,
    /// Allow threads on this computer to inspect and control approved desktop
    /// windows (capability `computer_use`). Opt-in (`false` by default).
    /// Strictly per-machine, never shared across Connect.
    #[serde(default, skip_serializing_if = "is_false")]
    pub computer_use: bool,
    /// Allow Computer Use actions to be triggered or steered remotely over
    /// Octet Connect on this computer (capability `computer_use`). Opt-in
    /// (`false` by default). Strictly per-machine, never shared across Connect.
    #[serde(default, skip_serializing_if = "is_false")]
    pub computer_use_remote: bool,
    /// Desktop confinement mode used for Computer Use on this computer
    /// (capability `computer_use`). Strictly per-machine, never shared across Connect.
    #[serde(default, skip_serializing_if = "ComputerMode::is_default")]
    pub computer_use_mode: ComputerMode,
    /// App names or executables excluded from Computer Use on this computer
    /// (capability `computer_use`). Strictly per-machine, never shared across Connect.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub computer_excluded_apps: Vec<String>,
    /// Load non-core Octet tools and user MCP tools on demand for API-key
    /// accounts (native Anthropic `defer_loading` on Anthropic API; built-in
    /// `octet_find_tools` / `octet_call_tool` on OpenAI-compatible APIs).
    /// Experimental, off by default, shared across Connect (capability `tool_search`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub tool_search_api: bool,
    /// Set `ENABLE_TOOL_SEARCH=true` for Claude Code sessions so MCP tools
    /// defer immediately rather than waiting for the 10% context threshold.
    /// Experimental, off by default, shared across Connect (capability `tool_search`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub claude_tool_search: bool,
    /// Defer non-core Octet tools (`octet __mcp --deferred`) and non-eager
    /// stdio user MCP servers (`octet __mcp-gateway` under server name
    /// `octet-mcp`) for non-Claude, non-API CLIs (Codex and ACP CLIs).
    /// Experimental, off by default, shared across Connect (capability `tool_search`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub mcp_tool_gateway: bool,
}

/// How file diffs are laid out in the app (`Settings::diff_layout`).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DiffLayout {
    #[default]
    Inline,
    Split,
}

/// How the sidebar thread list is ordered (`Settings::list_arrange`).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ListArrange {
    #[default]
    Latest,
    Project,
}

/// What kind of event caused an alert (`Notification::Alert::kind`).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AlertKind {
    Finished,
    Approval,
    Failed,
    OutOfUsage,
    Notice,
}

/// Which alerts to send and whether to pause phone alerts while active at
/// this computer (`Settings::alert_prefs`, capability `alert_controls`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct AlertPrefs {
    #[serde(default = "yes")]
    pub finished: bool,
    #[serde(default = "yes")]
    pub approval: bool,
    #[serde(default = "yes")]
    pub failed: bool,
    #[serde(default = "yes")]
    pub out_of_usage: bool,
    #[serde(default = "yes")]
    pub quiet_at_desktop: bool,
}

impl Default for AlertPrefs {
    fn default() -> Self {
        Self { finished: true, approval: true, failed: true, out_of_usage: true, quiet_at_desktop: true }
    }
}

impl AlertPrefs {
    /// Whether alerts of `kind` are enabled.
    pub fn allows(&self, kind: AlertKind) -> bool {
        match kind {
            AlertKind::Finished => self.finished,
            AlertKind::Approval => self.approval,
            AlertKind::Failed => self.failed,
            AlertKind::OutOfUsage => self.out_of_usage,
            AlertKind::Notice => self.finished,
        }
    }
}

/// Lowest allowed percentage for [`Settings::auto_compact_percent`].
pub const AUTO_COMPACT_MIN: u8 = 50;
/// Highest allowed percentage for [`Settings::auto_compact_percent`].
pub const AUTO_COMPACT_MAX: u8 = 95;
/// Plain-language error when an auto-compact fullness percentage is out of range.
pub const AUTO_COMPACT_RANGE_ERR: &str = "Auto-compact fullness must be between 50% and 95%.";

impl Settings {
    /// Effective auto-compact threshold for `provider`, taking any per-provider
    /// override (`Some(None)` = off, `Some(Some(p))` = `p%`) before the global
    /// default [`Self::auto_compact_percent`].
    pub fn auto_compact_for(&self, provider: &str) -> Option<u8> {
        match self.auto_compact_by_provider.get(provider) {
            Some(override_val) => *override_val,
            None => self.auto_compact_percent,
        }
    }

    /// Check that `auto_compact_percent` and every `Some(p)` in
    /// `auto_compact_by_provider` lie within `AUTO_COMPACT_MIN..=AUTO_COMPACT_MAX`.
    pub fn validate_auto_compact(&self) -> Result<(), &'static str> {
        let valid = |p: u8| (AUTO_COMPACT_MIN..=AUTO_COMPACT_MAX).contains(&p);
        if let Some(p) = self.auto_compact_percent {
            if !valid(p) {
                return Err(AUTO_COMPACT_RANGE_ERR);
            }
        }
        for value in self.auto_compact_by_provider.values() {
            if let Some(p) = *value {
                if !valid(p) {
                    return Err(AUTO_COMPACT_RANGE_ERR);
                }
            }
        }
        Ok(())
    }
}

/// How long Octet waits for a limit to reset at the most
/// (`Settings::longest_wait`).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LongestWait {
    SixHours,
    #[default]
    OneDay,
    NoLimit,
}

impl LongestWait {
    /// The time it stands for; `None` for no limit.
    pub fn duration(self) -> Option<chrono::Duration> {
        match self {
            LongestWait::SixHours => Some(chrono::Duration::hours(6)),
            LongestWait::OneDay => Some(chrono::Duration::hours(24)),
            LongestWait::NoLimit => None,
        }
    }
}

/// What other devices may do on this computer through Octet Connect
/// (`Settings::connect`). The link holds every request to the lower of
/// this and what the device itself may do.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConnectAccess {
    /// The same as sitting at this computer.
    #[default]
    Everything,
    /// Reading only.
    Look,
    /// Only a copy of the conversations is kept; nothing can be opened
    /// from another device.
    Copy,
}

/// How dictation is set up. The sound itself never comes near the engine.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Voice {
    /// The speech model to use (an id from Octet's list); `None`: none chosen yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The language spoken, as a short code (`en`, `sv`); `None`: work it out from the sound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Names and terms the writer should know.
    #[serde(default)]
    pub words: Vec<String>,
}

fn yes() -> bool {
    true
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            failover: false,
            notifications: true,
            alert_prefs: AlertPrefs::default(),
            keep_awake: true,
            keep_awake_on_ac_only: false,
            sub_agents: true,
            agent_models: BTreeMap::new(),
            disabled_skills: BTreeSet::new(),
            house_rules: true,
            start_with_computer: false,
            disabled_mcp_servers: BTreeSet::new(),
            trusted_mcp_projects: BTreeSet::new(),
            local_mcp_servers: BTreeSet::new(),
            stay_on: false,
            voice: Voice::default(),
            connect: ConnectAccess::default(),
            projects_dir: None,
            trusted_setup: BTreeMap::new(),
            guard: true,
            wait_for_reset: true,
            longest_wait: LongestWait::default(),
            written_names: true,
            claude_keeps_memory: false,
            codex_shared: true,
            provider_updates: true,
            auto_update_providers: false,
            auto_update: true,
            removed_builtins: RemovedBuiltins::default(),
            project_extra_dirs: BTreeMap::new(),
            auto_compact_percent: None,
            auto_compact_by_provider: BTreeMap::new(),
            finish_sound: true,
            enter_steers: false,
            shortcuts: BTreeMap::new(),
            diff_layout: DiffLayout::Inline,
            list_arrange: ListArrange::Latest,
            show_archived: false,
            search_archived: false,
            voice_languages: Vec::new(),
            fast_steer: false,
            router_tiers: BTreeMap::new(),
            failover_return_to_primary: false,
            local_setting_overrides: BTreeSet::new(),
            github_owner_rules: BTreeMap::new(),
            side_question_target: None,
            favorite_models: Vec::new(),
            resize_images: false,
            voice_cleanup: false,
            computer_use: false,
            computer_use_remote: false,
            computer_use_mode: ComputerMode::Scoped,
            computer_excluded_apps: Vec::new(),
            tool_search_api: false,
            claude_tool_search: false,
            mcp_tool_gateway: false,
        }
    }
}

#[allow(clippy::large_enum_variant)]
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Response {
    Ok,
    Thread(ThreadSnapshot),
    Threads(Vec<ThreadSnapshot>),
    Subscribed {
        thread: ThreadSnapshot,
        events: Vec<Event>,
    },
    Account(Account),
    Accounts(Vec<Account>),
    Catalog(Vec<ProviderCatalog>),
    Status(EngineStatus),
    Defaults(Defaults),
    Profiles(Vec<Profile>),
    Settings(Settings),
    Agents(Vec<AgentInfo>),
    Diff(DiffView),
    /// Something was done; `text` is one sentence saying what.
    Done {
        text: String,
    },
    RewindPoints(Vec<RewindPoint>),
    Skills(Vec<SkillInfo>),
    Commands(Vec<CommandInfo>),
    /// A piece of text that was asked for (the house rules, a memory).
    Text {
        text: String,
    },
    SearchHits(Vec<SearchHit>),
    UsageHistory(UsageHistory),
    Importable(Vec<ImportableChat>),
    Automations(Vec<Automation>),
    McpServers(Vec<McpServerInfo>),
    Terminal(TerminalInfo),
    Terminals(Vec<TerminalInfo>),
    /// A terminal that is now being followed, with what it printed lately:
    /// pieces of base64, to be written to the screen one after the other.
    TerminalAttached {
        terminal: TerminalInfo,
        #[serde(default)]
        output: Vec<String>,
        /// The number of the last piece in `output`. What the terminal
        /// prints from here on arrives with higher numbers; a window that
        /// was following already ignores the ones it has here.
        #[serde(default)]
        seq: u64,
    },
    /// A sign-in has begun: what to show the person who is signing in.
    SignIn(SignInStep),
    /// The folders inside a folder of this computer.
    Folders(FolderList),
    /// What this machine has of the shared set (`Request::SharedList`).
    SharedList {
        #[serde(default)]
        items: Vec<SharedEntry>,
    },
    /// Items of the shared set with their content (`Request::SharedGet`).
    Shared {
        #[serde(default)]
        items: Vec<SharedItem>,
    },
    /// The shared items were taken in, but for these
    /// (`Request::SharedApply`).
    SharedApplied {
        #[serde(default)]
        failed: Vec<SharedFailure>,
    },
    /// The subscriptions the person has elsewhere and not here
    /// (`Request::AccountsElsewhere`).
    AccountsElsewhere(Vec<AccountElsewhere>),
    /// What accounts can be added for here (`Request::Services`), in the
    /// shape the desktop app's `app_info` gives them.
    Services {
        providers: Vec<ServiceProgram>,
        api_providers: Vec<ApiService>,
    },
    /// A clone has begun (`Request::ProjectClone`): the id its notices
    /// carry, and the folder the project goes into.
    ProjectClone {
        id: String,
        path: PathBuf,
    },
    /// Where a project came from (`Request::ProjectOrigin`).
    ProjectOrigin(Origin),
    /// A piece of a project was taken (`Request::ProjectTake`): where the
    /// project goes.
    ProjectTake {
        path: PathBuf,
    },
    /// Packing has begun (`Request::ProjectPack`): the id its notices carry.
    ProjectPack {
        id: String,
    },
    /// A piece of a file was taken (`Request::AttachmentPut`); with the
    /// last one, where the whole file now is on this computer.
    AttachmentPut {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<PathBuf>,
    },
    /// A piece of a file (`Request::AttachmentGet`): `data` in base64,
    /// `size` the whole file's size in bytes, `last` when it reaches the end.
    AttachmentPiece {
        data: String,
        size: u64,
        #[serde(default)]
        last: bool,
    },
    /// The speech models, and which are on this computer (`Request::SpeechModels`).
    SpeechModels(Vec<SpeechModelInfo>),
    /// The speech models OpenRouter offers (`Request::CloudSpeechModels`).
    CloudSpeechModels(Vec<CloudSpeechModel>),
    /// A tab of a thread's browser: the one opened (`Request::BrowserOpen`,
    /// with how its page loaded) or followed (`Request::BrowserAttach`).
    BrowserTab {
        tab: BrowserTab,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        load: Option<BrowserLoad>,
    },
    /// A thread's tabs, oldest first, the one the AI works in, and the
    /// state of its browser (`Request::BrowserTabs`).
    BrowserTabs {
        thread: ThreadId,
        #[serde(default)]
        tabs: Vec<BrowserTab>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        current: Option<String>,
        state: BrowserState,
    },
    /// What one of the AI's browser tools says (`Request::BrowserTool`):
    /// the text for the AI, whether the tool could not be done, and an
    /// optional inline screenshot image.
    BrowserTool {
        text: String,
        #[serde(default)]
        error: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        image: Option<ToolImage>,
    },
    /// The servers a thread's own programs are running here, by port
    /// (`Request::BrowserServers`).
    BrowserServers {
        thread: ThreadId,
        #[serde(default)]
        servers: Vec<LocalServer>,
    },
    /// Which browser this computer uses (`Request::BrowserStatus`,
    /// `BrowserInstall`, `BrowserRemove`).
    BrowserStatus(BrowserStatus),
    /// What finding on a page found (`Request::BrowserFind`): how many
    /// matches, and which one is marked now (from 1; 0: none).
    BrowserFound {
        matches: u32,
        current: u32,
    },
    /// A picture of a tab's page (`Request::BrowserShot`): a PNG, in base64.
    BrowserShot {
        png: String,
    },
    /// One agent, skill or command (`Request::LibraryRead`,
    /// `Request::LibrarySave`).
    LibraryItem(LibraryItem),
    /// A suggestion (`Request::Propose`). `title` empty: there is none this
    /// time.
    Proposed {
        title: String,
        #[serde(default)]
        body: String,
    },
    /// What is known of the threads' branches and pull requests
    /// (`Request::PullRequests`).
    PullRequests {
        #[serde(default)]
        found: Vec<ThreadGit>,
    },
    /// Checks and review comments of a thread's pull request
    /// (`Request::PullRequestDetails`).
    PullRequestDetails(PullRequestDetails),
    /// How many failed workflow runs were asked to re-run
    /// (`Request::PullRequestRerunFailed`).
    PullRequestRerun {
        #[serde(default)]
        count: usize,
    },
    /// Bounded failing CI check log output (`Request::PrCheckLog`).
    PrCheckLog {
        #[serde(default)]
        log: String,
        #[serde(default)]
        truncated: bool,
    },
    /// The subscriptions' programs installed here, with their versions
    /// (`Request::ProviderVersions`).
    ProviderVersions {
        #[serde(default)]
        found: Vec<ProviderVersion>,
    },
    /// What deleting a thread would take with it (`Request::ThreadDeleteLook`):
    /// `files`, how many files the own folder of a thread without a project
    /// holds (0 for any other thread); `worktree_alone`, it has its own copy
    /// of the project and no other thread (archived ones included) uses it.
    ThreadDeleteLook {
        #[serde(default)]
        files: u64,
        #[serde(default)]
        worktree_alone: bool,
    },
    /// The projects (`Request::ProjectList`, `ProjectSet`, `ProjectRemove`).
    Projects(Vec<ProjectInfo>),
    /// A project's branch and its threads together (`Request::ProjectWork`).
    ProjectWork(ProjectWork),
    /// The project's work could not be brought into a thread's copy
    /// without clashes, and the combining was left open there as asked
    /// (`Request::ThreadUpdate` with `leave_open`): the files that clash.
    /// Not an error: the copy waits to be finished or undone.
    Clash {
        #[serde(default)]
        files: Vec<String>,
    },
    /// What a Merge all came to (`Request::ProjectMergeAll`).
    MergedAll(MergedAll),
    /// The GitHub accounts (`Request::GithubAccounts`).
    GithubAccounts(Vec<GithubAccount>),
    /// The account kept (`Request::GithubAccountAdd`).
    GithubAccount(GithubAccount),
    /// The logins the person's `gh` has (`Request::GithubLogins`).
    GithubLogins(Vec<GithubLogin>),
    /// The repositories an account can reach (`Request::GithubRepositories`).
    GithubRepositories(Vec<GithubRepo>),
    /// A project's servers (`Request::Servers`).
    Servers(Vec<ServerInfo>),
    /// The server kept or changed (`Request::ServerAdd`, `ServerSet`,
    /// `ServerLock`, `ServerUnlock`, `ServerForgetHost`).
    Server(ServerInfo),
    /// What one of the AI's server tools says (`Request::ServerTool`): the
    /// text for the AI, and whether the tool could not be done.
    ServerTool {
        text: String,
        #[serde(default)]
        error: bool,
    },
    /// This computer's secrets and their lock (`Request::Secrets` and every
    /// change of them). Never a value.
    Secrets(SecretList),
    /// Where Octet's own self-update stands on this computer
    /// (`Request::OctetUpdateCheck`, `Request::OctetUpdate`). Capability
    /// `self_update`.
    OctetUpdate(OctetUpdateStatus),
    /// How many threads moved when re-pointing a project folder
    /// (`Request::ProjectRelocate`). Capability `project_relocate`.
    ProjectRelocated {
        #[serde(default)]
        moved: usize,
    },
    /// Current synced unsent draft for a thread (`Request::ThreadDraftSet`).
    /// Capability `draft_sync`.
    ThreadDraft {
        thread: ThreadId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        draft: Option<ThreadDraft>,
    },
    /// A loopback port-forward tunnel opened (`Request::PortOpen`).
    /// Capability `port_forward`.
    PortOpened {
        tunnel: String,
    },
    /// Whether Computer Use is enabled and ready on this computer
    /// (`Request::ComputerStatus`, `Request::ComputerSandbox`). Capability
    /// `computer_use`.
    ComputerStatus(ComputerStatus),
    /// Desktop windows visible on this computer (`Request::ComputerWindows`).
    /// Capability `computer_use`.
    ComputerWindows {
        #[serde(default)]
        windows: Vec<ComputerWindow>,
    },
    /// Current Computer Use state for a thread (`Request::ComputerState`,
    /// `Request::ComputerControl`). Capability `computer_use`.
    ComputerState(ComputerState),
    /// Answer from one of the AI's Computer Use tools (`Request::ComputerTool`).
    /// Capability `computer_use`.
    ComputerTool {
        text: String,
        #[serde(default)]
        error: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        image: Option<ToolImage>,
    },
}

/// Optional inline image returned by an AI tool (such as a Computer Use
/// screenshot), forwarded as an MCP `image` content block so models can see the
/// screen immediately without a second file-read tool call.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ToolImage {
    pub mime: String,
    pub data: String,
}

/// What Octet's own self-updater is doing right now (`OctetUpdateStatus::phase`).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OctetUpdatePhase {
    #[default]
    Idle,
    Checking,
    Updating,
    Restarting,
}

/// Where Octet's own self-update stands on this computer (capability
/// `self_update`).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct OctetUpdateStatus {
    /// The version this engine is running right now.
    #[serde(default)]
    pub current: String,
    /// A newer signed release available on GitHub, if one is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available: Option<String>,
    /// A newer version already downloaded, verified and installed on disk,
    /// waiting for this engine to hand over to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed: Option<String>,
    /// What is happening right now (`idle`, `checking`, `updating`, `restarting`).
    #[serde(default)]
    pub phase: OctetUpdatePhase,
    /// Why the last check or install failed, in one plain sentence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// When GitHub was last checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<DateTime<Utc>>,
}

/// A subscription's program installed on this computer: its version, the
/// newest one, and how it is updated (`Request::ProviderVersions`,
/// `Notification::ProviderVersion`).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ProviderVersion {
    pub provider: ProviderId,
    /// What the program's own `--version` says (`2.1.332`). None when it
    /// could not be read, and for a program Octet does not ask.
    #[serde(default)]
    pub installed: Option<String>,
    /// The newest version its maker has out for this kind of install, when
    /// one was found (never while `Settings::provider_updates` is off).
    #[serde(default)]
    pub newest: Option<String>,
    /// How this install is updated; None when Octet knows no way its maker
    /// documents (then it offers none).
    #[serde(default)]
    pub update: Option<UpdateWay>,
    /// It is being updated now (`Request::ProviderUpdate`).
    #[serde(default)]
    pub busy: bool,
    /// When `newest` was last looked for and found.
    #[serde(default)]
    pub checked_at: Option<DateTime<Utc>>,
    /// Why it cannot be updated now, in one sentence: one of its threads
    /// works (runs a turn, waits for an OK, or carries on by itself). None:
    /// it can.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_use: Option<String>,
    /// Threads of it that are idle with its program still open (a runner
    /// keeps it between turns): an update puts them to rest first, and
    /// they wake on the next message.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub idle_threads: u32,
    /// The program is not installed, and Octet can install it with its
    /// maker's own installer (`Request::ProviderInstall`). Capability
    /// `provider_install`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install: Option<InstallWay>,
    /// The program is not installed, and Octet does not install it: its
    /// maker's page that says how. Capability `provider_install`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
}

/// How a program that is not installed is installed
/// (`ProviderVersion::install`), as the person is shown it before saying yes.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct InstallWay {
    /// The maker's own command, word for word as they print it
    /// (`curl -fsSL https://claude.ai/install.sh | bash`). Octet does the
    /// same in two steps: it fetches the script itself, then runs it.
    pub command: String,
    /// The address the script is fetched from.
    pub from: String,
    /// Where the program lands, as a person reads it (`~/.local/bin`,
    /// `%LOCALAPPDATA%\Programs\OpenAI\Codex\bin`).
    pub lands: String,
    /// What else the installer changes, in one sentence; None for nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<String>,
}

fn is_zero(count: &u32) -> bool {
    *count == 0
}

impl ProviderVersion {
    /// The program was looked for and is not installed (capability
    /// `provider_install`).
    pub fn missing(&self) -> bool {
        self.install.is_some() || self.page.is_some()
    }

    /// A newer version than the installed one is known.
    pub fn behind(&self) -> bool {
        match (&self.installed, &self.newest) {
            (Some(installed), Some(newest)) => newer_version(newest, installed),
            _ => false,
        }
    }
}

/// Whether version `a` is newer than `b`, compared number by number
/// (`2.1.400` > `2.1.99`); text after the numbers (`-beta`) counts as older
/// than none. Versions that hold no number are never newer.
pub fn newer_version(a: &str, b: &str) -> bool {
    fn parts(version: &str) -> Option<(Vec<u64>, bool)> {
        let version = version.trim().trim_start_matches(['v', 'V']);
        let (numbers, rest) = match version.find(|c: char| !(c.is_ascii_digit() || c == '.')) {
            Some(at) => (&version[..at], &version[at..]),
            None => (version, ""),
        };
        let numbers: Vec<u64> = numbers
            .split('.')
            .filter(|part| !part.is_empty())
            .map(|part| part.parse().ok())
            .collect::<Option<_>>()?;
        (!numbers.is_empty()).then_some((numbers, !rest.is_empty()))
    }
    let (Some((a, a_tail)), Some((b, b_tail))) = (parts(a), parts(b)) else {
        return false;
    };
    let length = a.len().max(b.len());
    for at in 0..length {
        let (x, y) = (a.get(at).copied().unwrap_or(0), b.get(at).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    !a_tail && b_tail
}

/// How one install of a program is updated (`ProviderVersion::update`).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateWay {
    /// What runs, word for word as it is shown to the person
    /// (`claude update`, `npm install -g @openai/codex@latest`).
    pub command: String,
    /// The kind of install: `native` (the maker's own installer), `npm`,
    /// `winget` or `homebrew`.
    pub kind: String,
}

/// How an update (`Request::ProviderUpdate`) goes: lines it printed, and
/// once at its end how it ended.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ProviderUpdateProgress {
    pub provider: ProviderId,
    /// Lines of what it printed since the last notice, in order.
    #[serde(default)]
    pub lines: Vec<String>,
    /// Present once, with the last notice: how it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<ProviderUpdateEnd>,
}

/// How an update ended (`ProviderUpdateProgress::end`).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ProviderUpdateEnd {
    /// It went through: the program ran to its end without an error.
    #[serde(default)]
    pub ok: bool,
    /// The version read again afterwards.
    #[serde(default)]
    pub version: Option<String>,
    /// One sentence: "Updated to 2.1.400." or why it did not work.
    #[serde(default)]
    pub text: String,
}

/// The branch a thread works on and the pull request of that branch
/// (`Request::PullRequests`, `Notification::ThreadGit`).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ThreadGit {
    pub thread: ThreadId,
    /// The branch of the thread's folder (its copy, or the project folder).
    /// None outside git, on a detached head and for a thread without a
    /// project folder, and while the engine has not looked yet.
    #[serde(default)]
    pub branch: Option<String>,
    /// That branch's pull request on GitHub, when one was found.
    #[serde(default)]
    pub pull_request: Option<PullRequestInfo>,
}

/// A pull request as GitHub's own program (`gh`) tells it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PullRequestInfo {
    pub number: u64,
    /// Its page on GitHub.
    pub url: String,
    pub title: String,
    pub state: PullRequestState,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PullRequestState {
    Open,
    /// Open, and marked as a draft.
    Draft,
    Merged,
    Closed,
    /// A state this build does not know.
    #[serde(other)]
    Other,
}

/// One status check on a pull request (`Request::PullRequestDetails`).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct PrCheck {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub bucket: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
}

/// One review or general comment on a pull request (`Request::PullRequestDetails`).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct PrComment {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// Checks and review comments of a pull request (`Request::PullRequestDetails`).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct PullRequestDetails {
    #[serde(default)]
    pub number: u64,
    #[serde(default)]
    pub checks: Vec<PrCheck>,
    #[serde(default)]
    pub comments: Vec<PrComment>,
}

/// A server one of a thread's own programs is running on this computer.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LocalServer {
    /// The port it listens on (`http://localhost:<port>/`).
    pub port: u16,
    /// The program's name only (`node`), never its command line.
    #[serde(default)]
    pub program: String,
    /// When the program started, where the system says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<DateTime<Utc>>,
}

/// One place where the words searched for were found.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SearchHit {
    pub thread: ThreadId,
    pub title: String,
    pub project_dir: PathBuf,
    /// Where the message is stored in the thread's log; `None` when the
    /// words are in the thread's title.
    #[serde(default)]
    pub seq: Option<u64>,
    /// The text around the first word found, on one line.
    pub snippet: String,
    pub ts: DateTime<Utc>,
}

/// What was used over a number of days.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct UsageHistory {
    /// Each day that has any usage, oldest first.
    #[serde(default)]
    pub days: Vec<UsageDay>,
    /// The whole period, largest first.
    #[serde(default)]
    pub totals: Vec<UsageTotal>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct UsageDay {
    /// `YYYY-MM-DD`, in this computer's time.
    pub date: String,
    #[serde(default)]
    pub rows: Vec<UsageTotal>,
}

/// The turns done on one model with one account.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct UsageTotal {
    pub provider: ProviderId,
    pub model: String,
    #[serde(default)]
    pub account: Option<AccountId>,
    #[serde(default)]
    pub turns: u64,
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    /// The sum of the costs the vendors reported; `None` when no turn in
    /// the group reported one. Octet does not guess prices.
    #[serde(default)]
    pub cost_usd: Option<f64>,
}

/// A chat of a vendor's own program that can be brought into Octet.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ImportableChat {
    /// `claude` (Claude Code) or `codex`.
    pub source: String,
    pub id: String,
    pub title: String,
    /// The folder the chat was in, when the chat says.
    #[serde(default)]
    pub project_dir: Option<PathBuf>,
    pub updated_at: DateTime<Utc>,
    /// How many messages and answers it has.
    #[serde(default)]
    pub messages: u32,
}

/// A message a thread can go back to.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct RewindPoint {
    /// Where the message is stored in the thread's log.
    pub seq: u64,
    pub text: String,
    pub ts: DateTime<Utc>,
    /// The files were recorded before this message, so they can be put back.
    #[serde(default)]
    pub files: bool,
}

/// What a thread changed, for review.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct DiffView {
    pub files: Vec<FileChange>,
    /// The changes in the usual diff format. Cut short when very large.
    pub patch: String,
    /// `patch` was cut short.
    #[serde(default)]
    pub truncated: bool,
    /// The folder the thread works in.
    pub work_dir: PathBuf,
    /// The thread's branch, when it has its own copy.
    #[serde(default)]
    pub branch: Option<String>,
    /// The commit the changes are compared with.
    #[serde(default)]
    pub base: Option<String>,
    /// Some of what is in the folder is not committed yet.
    #[serde(default)]
    pub uncommitted: bool,
    /// The thread's steps, oldest first: one for each of the user's
    /// messages before which the files were recorded. Empty when none were
    /// (then `no_steps` says why).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<DiffStep>,
    /// The first step shown (its `seq`), when only some steps are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<u64>,
    /// The last step shown (its `seq`), when only some steps are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<u64>,
    /// Why the thread has no steps to show one by one, in a sentence for
    /// the user; only when `steps` is empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_steps: Option<String>,
}

/// One step of a thread: one of the user's messages and what the AI did
/// with it, up to the next one.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct DiffStep {
    /// The `seq` of the user's message that began it: the number
    /// `Request::Diff`'s `from` and `to` (and `Rewind`) take.
    pub seq: u64,
    /// Which of the user's messages it was, counting from 1.
    pub number: u32,
    /// The message's first line.
    pub text: String,
    pub ts: DateTime<Utc>,
    /// Some file changed in it.
    pub changed: bool,
}

/// One changed file.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct FileChange {
    /// Relative to the top of the repository.
    pub path: String,
    /// `added`, `modified`, `deleted` or `renamed`.
    pub status: String,
}

/// The settings a new thread starts with unless told otherwise.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Defaults {
    pub target: Target,
    #[serde(default)]
    pub account: Option<AccountId>,
    #[serde(default)]
    pub permission: PermissionMode,
    /// Set when new threads start on a Model Profile.
    #[serde(default)]
    pub profile: Option<String>,
    /// Where new threads with a project folder work unless told otherwise.
    #[serde(default)]
    pub isolation: Isolation,
}

/// A thread as a window needs it: its settings plus live state.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ThreadSnapshot {
    pub meta: ThreadMeta,
    #[serde(default)]
    pub queue: Vec<QueuedMessage>,
    /// Usage after the latest finished turn (drives the context meter).
    #[serde(default)]
    pub usage: Option<Usage>,
    /// The queue waits for the user (after a stop, a failure or a restart)
    /// instead of being sent by itself: `Request::ResumeQueue`, or a new
    /// message, lets it go on. Always written (`octet threads --json`
    /// carries it); missing from an engine from before this.
    #[serde(default)]
    pub queue_held: bool,
    /// Unsent composer draft synced across devices (capability `draft_sync`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<ThreadDraft>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct EngineStatus {
    pub version: String,
    pub protocol: u32,
    pub pid: u32,
    pub threads: usize,
    pub running: usize,
    pub runners: Vec<RunnerInfo>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct RunnerInfo {
    pub thread: ThreadId,
    pub version: String,
    pub status: ThreadStatus,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "snake_case")]
pub enum EngineFrame {
    Response {
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ok: Option<Response>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        err: Option<String>,
    },
    Notify(Notification),
}

// Notifications are made, sent and dropped one at a time; boxing the large
// one would only add an allocation.
#[allow(clippy::large_enum_variant)]
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Notification {
    /// Something happened in a thread this window subscribed to.
    Event {
        thread: ThreadId,
        event: Event,
    },
    /// A thread was created or its state changed (sent to every window).
    Thread(ThreadSnapshot),
    Accounts(Vec<Account>),
    Catalog(Vec<ProviderCatalog>),
    /// The engine is about to exit; reconnect shortly.
    Stopping {
        #[serde(default)]
        for_update: bool,
    },
    Profiles(Vec<Profile>),
    Settings(Settings),
    /// Something the user may want to know about while looking elsewhere:
    /// a thread finished, needs an answer, or ran out of usage.
    Alert {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default)]
        thread: Option<ThreadId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<AlertKind>,
        #[serde(default, skip_serializing_if = "is_false")]
        quiet_phone: bool,
        title: String,
        text: String,
    },
    /// The automations, whenever one is added, changed, removed or run.
    Automations(Vec<Automation>),
    /// Octet is being stopped altogether (it is being removed from the
    /// computer): a window closes and does not start the engine again.
    Quitting {},
    /// Something a terminal this window follows has printed (base64).
    TerminalOutput {
        id: String,
        data: String,
        /// Which piece this is, counted from when the engine first saw the
        /// terminal (see `Response::TerminalAttached`).
        #[serde(default)]
        seq: u64,
    },
    /// The terminals of a thread, whenever one is opened or has ended.
    Terminals {
        thread: ThreadId,
        terminals: Vec<TerminalInfo>,
    },
    /// The vendor's program said something to the person signing in while
    /// the sign-in goes on: that a pasted code was not a whole one, say,
    /// and that it waits for another.
    SignInSaid {
        id: String,
        provider: ProviderId,
        text: String,
    },
    /// A sign-in (`Request::SignInStart`) has ended: with the account it
    /// added, or with one sentence saying why it did not work.
    SignInDone {
        id: String,
        provider: ProviderId,
        #[serde(default)]
        account: Option<Account>,
        #[serde(default)]
        error: Option<String>,
        /// One plain sentence about how it was added, when that is not as
        /// asked: signed in as somebody else than the account of the id it
        /// was to get (`SignInStart::account`), it was added as its own.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
    /// The subscriptions the person has elsewhere and not here, whenever
    /// that changes (the answer to `Request::AccountsElsewhere`).
    AccountsElsewhere(Vec<AccountElsewhere>),
    /// Something of the shared set was changed on this machine through the
    /// engine (a profile, a shared switch, the working rules), and not by
    /// `Request::SharedApply`: the link has something to carry.
    SharedChanged {},
    /// What git says while a clone (`Request::ProjectClone`) goes on: a
    /// line of its progress, a few a second at most.
    ProjectCloneSaid {
        id: String,
        text: String,
    },
    /// A clone has ended: with the folder the project is in now (also when
    /// it was there already), or with one sentence saying why it is not.
    ProjectCloneDone {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<PathBuf>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// What is said while a project is packed (`Request::ProjectPack`):
    /// Octet's own lines, and what was left out.
    ProjectPackSaid {
        id: String,
        text: String,
    },
    /// Packing has ended: with what the project is (the file is
    /// `<home>/project-send/out/<id>`), or with one sentence saying why it was
    /// not packed.
    ProjectPackDone {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        about: Option<ProjectSent>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// A picture of a tab this window follows (`Request::BrowserAttach`),
    /// sent to the windows that follow it and to nobody else. The next one
    /// comes after this one was acknowledged (`Request::BrowserAck` with
    /// this `seq`); a window that is behind gets the newest, never a backlog.
    BrowserFrame {
        thread: ThreadId,
        tab: String,
        /// Grows within a tab.
        seq: u64,
        width: u32,
        height: u32,
        /// The sharp still after the page settled (`false`: a smaller,
        /// rougher picture while it changes).
        #[serde(default)]
        sharp: bool,
        /// The picture: a JPEG, in base64.
        jpeg: String,
    },
    /// A thread's tabs, whenever they change (sent to every window).
    BrowserTabs {
        thread: ThreadId,
        #[serde(default)]
        tabs: Vec<BrowserTab>,
        /// The tab the AI works in.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        current: Option<String>,
    },
    /// The state of a thread's browser, whenever it changes (sent to every window).
    BrowserState(BrowserState),
    /// How the download of a browser goes (`Request::BrowserInstall`), a
    /// few times a second while it runs and once at its end (sent to every
    /// window).
    BrowserInstall(BrowserInstall),
    /// A sign-in terminal (`Request::SignInTerminal`) has ended, sent to the
    /// window it belongs to: the program's exit code when there is one
    /// (`0`: it went through). The terminal is gone after this.
    TerminalEnded {
        id: String,
        #[serde(default)]
        code: Option<i32>,
    },
    /// What the engine knows of a thread's branch and pull request has
    /// changed (sent to every window, as `Thread` is). Capability
    /// `pull_requests`.
    ThreadGit(ThreadGit),
    /// What to show for a sign-in under way has changed since the answer
    /// to `Request::SignInStart` (the same `id`): a sign-in without a code
    /// that turned into the code way (`why_code`), or the page its program
    /// opened. Sent only to the window that asked, and only when it asked
    /// with `code_free`.
    SignInChanged(SignInStep),
    /// What the engine knows of a subscription's program has changed: its
    /// version, the newest one, whether it is being updated or can be now
    /// (sent to every window). Capability `provider_updates`.
    ProviderVersion(ProviderVersion),
    /// How an update goes (`Request::ProviderUpdate`), sent to the window
    /// that asked. Capability `provider_updates`.
    ProviderUpdate(ProviderUpdateProgress),
    /// A thread is gone for good (`Request::ThreadDelete`; sent to every
    /// window, once for each thread that went, its sub-agent threads too).
    /// Nothing more is said of it afterwards, and a request naming it is
    /// answered as for any thread that is not there. Capability
    /// `thread_delete`.
    ThreadDeleted {
        thread: ThreadId,
    },
    /// The projects, after `Request::ProjectSet` or `ProjectRemove` changed
    /// them. Sent only to the windows that have asked for the projects
    /// (any of the three requests) on this connection, so that a window
    /// from before never gets it. Capability `project_pages`.
    Projects(Vec<ProjectInfo>),
    /// A project's threads went, but its folder could not be deleted whole
    /// (`Request::ProjectRemove::files`): the project is still listed.
    /// `error` says why, in a plain sentence. Sent before the new list
    /// (`Notification::Projects`), to the same windows. Capability
    /// `project_files`.
    ProjectFilesKept {
        dir: PathBuf,
        error: String,
    },
    /// A project's work changed through the engine (a commit, an update, a
    /// merge, a Merge all, a push, a turn of one of its threads ending).
    /// Sent only to the windows that asked for that project's work
    /// (`Request::ProjectWork`) on this connection, with `dir` as they
    /// wrote it. Capability `project_merge`.
    ProjectWork {
        dir: PathBuf,
        work: ProjectWork,
    },
    /// The GitHub accounts changed, to the connections that asked for them
    /// (`Request::GithubAccounts`). Capability `github_accounts`.
    GithubAccounts(Vec<GithubAccount>),
    /// A project's servers changed (one added, changed, removed, used,
    /// locked or unlocked), to the connections that asked for servers
    /// (`Request::Servers`): the project's whole list. Capability
    /// `project_servers`.
    Servers {
        project: PathBuf,
        servers: Vec<ServerInfo>,
    },
    /// The secrets changed (one added, replaced, changed or removed) or their
    /// lock did (a passphrase set, changed or removed; opened, closed),
    /// to the connections that asked for secrets (`Request::Secrets`): the
    /// whole list. Never a value. Capability `secrets`.
    Secrets(SecretList),
    /// Octet's own self-update status changed on this computer (sent to every
    /// window). Capability `self_update`.
    OctetUpdate(OctetUpdateStatus),
    /// A thread's unsent draft changed or was cleared (sent to every window).
    /// Capability `draft_sync`.
    ThreadDraft {
        thread: ThreadId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        draft: Option<ThreadDraft>,
    },
    /// A delegated sub-agent (`child`) never started or stayed silent for the
    /// watchdog limit (default 10 minutes). Sent once per silent helper.
    HelperSilent {
        parent: ThreadId,
        child: ThreadId,
        #[serde(default)]
        title: String,
        #[serde(default)]
        silent_secs: u64,
        #[serde(default)]
        started: bool,
    },
    /// Bytes read from a loopback port-forward tunnel (base64-encoded).
    /// Delivered ONLY to the connection that opened `tunnel`.
    /// Capability `port_forward`.
    PortData {
        tunnel: String,
        data: String,
    },
    /// A loopback port-forward tunnel closed on the remote side.
    /// Delivered ONLY to the connection that opened `tunnel`.
    /// Capability `port_forward`.
    PortClosed {
        tunnel: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// A thread's Computer Use state changed. Capability `computer_use`.
    ComputerState {
        thread: ThreadId,
        state: ComputerState,
    },
    /// A live preview frame for a thread's Computer Use session
    /// (`Request::ComputerFollow`), acknowledged with `Request::ComputerFrameAck`.
    /// Capability `computer_use`.
    ComputerFrame {
        thread: ThreadId,
        seq: u64,
        width: u32,
        height: u32,
        window: String,
        mime: String,
        data: String,
    },
    /// High-visibility indicator that Computer Use is actively controlling a
    /// window on this computer (or has stopped). Capability `computer_use`.
    ComputerAlert {
        #[serde(default)]
        active: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread: Option<ThreadId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        app: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
}

// ───────────────────────── computer use ─────────────────────────

/// How Computer Use isolates desktop windows on this computer
/// (`Settings::computer_use_mode`).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ComputerMode {
    #[default]
    Scoped,
    VirtualDesktop,
    Sandbox,
}

impl ComputerMode {
    pub fn is_default(&self) -> bool {
        matches!(self, Self::Scoped)
    }
}

/// Who currently holds control of a thread's Computer Use session.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ComputerHolder {
    #[default]
    Idle,
    Ai,
    User,
    Paused,
}

/// Bounding rectangle of a desktop window in screen coordinates.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ComputerRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Metadata for a single desktop window visible to Computer Use.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ComputerWindow {
    pub id: String,
    pub app: String,
    #[serde(default)]
    pub exe: String,
    pub title: String,
    #[serde(default)]
    pub pid: u32,
    #[serde(default)]
    pub bounds: ComputerRect,
    #[serde(default)]
    pub focused: bool,
    #[serde(default)]
    pub minimized: bool,
    #[serde(default)]
    pub virtual_desktop: bool,
    #[serde(default)]
    pub approved: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sentinel: Option<String>,
}

/// Readiness and active status of Computer Use on this computer.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ComputerStatus {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub remote_allowed: bool,
    #[serde(default)]
    pub mode: ComputerMode,
    #[serde(default)]
    pub os: String,
    #[serde(default)]
    pub accessibility_ready: bool,
    #[serde(default)]
    pub screen_capture_ready: bool,
    #[serde(default)]
    pub input_ready: bool,
    #[serde(default)]
    pub virtual_desktop_ready: bool,
    #[serde(default)]
    pub sandbox_backends: Vec<String>,
    #[serde(default)]
    pub missing_tools: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permissions_hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_thread: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_app: Option<String>,
    #[serde(default)]
    pub sandbox_active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_backend: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_display: Option<String>,
    #[serde(default)]
    pub sandbox_note: String,
}

/// Live Computer Use state for one thread.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ComputerState {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub mode: ComputerMode,
    #[serde(default)]
    pub holder: ComputerHolder,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_window: Option<ComputerWindow>,
    #[serde(default)]
    pub approved_apps: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_owner: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_owner_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_reason: Option<String>,
    #[serde(default)]
    pub sandbox_active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_backend: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_display: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// User control action for a thread's Computer Use session
/// (`Request::ComputerControl`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ComputerControlAction {
    TakeOver,
    HandBack,
    Pause,
    EmergencyStop,
    RevokeApp { app: String },
    RevokeAll,
}

/// Direct pointer or keyboard input forwarded to a window during takeover
/// (`Request::ComputerInput`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ComputerInput {
    Click {
        x: i32,
        y: i32,
        #[serde(default)]
        button: String,
        #[serde(default)]
        count: u8,
    },
    Move {
        x: i32,
        y: i32,
    },
    Scroll {
        x: i32,
        y: i32,
        dx: i32,
        dy: i32,
    },
    Type {
        text: String,
    },
    Key {
        key: String,
        #[serde(default)]
        modifiers: Vec<String>,
    },
}

/// Lifecycle action for an optional sandboxed desktop backend
/// (`Request::ComputerSandbox`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ComputerSandboxAction {
    Start {
        backend: String,
        #[serde(default)]
        project_dir: Option<PathBuf>,
        #[serde(default)]
        network: bool,
        #[serde(default)]
        read_only_project: bool,
    },
    Stop,
    Status,
}

// ───────────────────────── a thread's browser ─────────────────────────

/// A tab of a thread's browser.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct BrowserTab {
    /// Its short name in the thread, `t1`, `t2`, … in the order the tabs
    /// were opened; not used again while the browser runs.
    pub id: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub title: String,
    /// The tab whose page opened this one, when a page did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opener: Option<String>,
    /// Its page has crashed: it can be loaded again or closed.
    #[serde(default)]
    pub crashed: bool,
    /// Its page is loading (a window shows Stop instead of Reload).
    /// Capability `browser_more`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub loading: bool,
}

/// Who has a thread's browser.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum BrowserHolder {
    /// The AI: a window only watches.
    #[default]
    Ai,
    /// The person, at any window of theirs that may act.
    Person,
}

/// A dialog a page shows; nothing else can be done on the page until it
/// is answered.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct BrowserDialog {
    /// The tab whose page shows it.
    pub tab: String,
    /// `alert`, `confirm` or `prompt`.
    pub kind: String,
    pub text: String,
    /// The answer a prompt suggests.
    #[serde(default)]
    pub default_text: String,
}

/// The state of a thread's browser, shown by every window.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct BrowserState {
    pub thread: ThreadId,
    #[serde(default)]
    pub control: BrowserHolder,
    /// The dialogs its tabs show now.
    #[serde(default)]
    pub dialogs: Vec<BrowserDialog>,
    /// The size of its pages.
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub dark: bool,
    #[serde(default)]
    pub mobile: bool,
    /// The last sentence worth showing: why the tabs went away, that the
    /// person has the browser since they opened its first page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<String>,
    /// *Keep me signed in here* is on: its pages open in its project's
    /// browser whose sign-ins last on this computer.
    #[serde(default, skip_serializing_if = "is_false")]
    pub kept: bool,
    /// Sign-ins are kept for its project on this computer (*Forget these
    /// sign-ins* can delete them).
    #[serde(default, skip_serializing_if = "is_false")]
    pub kept_any: bool,
    /// Its pages' zoom in percent, one of [`BROWSER_ZOOMS`] (left out when
    /// 100). Capability `browser_more`.
    #[serde(default = "hundred", skip_serializing_if = "is_hundred")]
    pub zoom: u32,
}

fn hundred() -> u32 {
    100
}

fn is_hundred(value: &u32) -> bool {
    *value == 100
}

impl BrowserState {
    /// A thread's browser before anything happened in it: the AI has it,
    /// the pages are 1280 × 800, light, at 100%.
    pub fn new(thread: &str) -> BrowserState {
        BrowserState {
            thread: thread.to_string(),
            control: BrowserHolder::Ai,
            dialogs: Vec::new(),
            width: 1280,
            height: 800,
            dark: false,
            mobile: false,
            said: None,
            kept: false,
            kept_any: false,
            zoom: 100,
        }
    }
}

/// Which browser this computer's threads use (`Response::BrowserStatus`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct BrowserStatus {
    /// The browser the threads use now; none: no browser was found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub using: Option<BrowserFound>,
    /// Octet's own downloaded browser, when there is one (also when an
    /// installed one is used before it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downloaded: Option<BrowserFound>,
    /// What Octet can download for this computer; none when it has nothing
    /// for this kind of computer or the browser cannot run here at all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offer: Option<BrowserOffer>,
    /// Why no browser can run here at all (Octet runs as root), one sentence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cannot: Option<String>,
    /// What this computer lacks for the downloaded browser (Linux), each
    /// with the command that adds it when there is one.
    #[serde(default)]
    pub lacks: Vec<BrowserLack>,
    /// The download under way, or the last one's end while the engine runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installing: Option<BrowserInstall>,
    /// Sentences worth knowing: what the downloaded browser is and is not
    /// (made by Google for testing, it does not update itself), that an
    /// installed Chrome or Edge is the better choice where one can be
    /// installed.
    #[serde(default)]
    pub notes: Vec<String>,
    /// This computer's name, for "into Octet's own folder on …".
    #[serde(default)]
    pub machine: String,
    /// `windows`, `linux` or `macos`.
    #[serde(default)]
    pub system: String,
}

/// A browser that is on this computer.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct BrowserFound {
    /// `edge`, `chrome`, `chromium`, `downloaded`, or `named` (a test's).
    pub kind: String,
    /// Its name for a person ("Microsoft Edge").
    pub name: String,
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// The browser Octet can download for this computer.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct BrowserOffer {
    pub version: String,
    /// The size of the download, in bytes.
    pub bytes: u64,
    /// What it takes once unpacked, in bytes.
    pub unpacked: u64,
    /// Where it comes from (its address).
    pub from: String,
    /// It is newer than Octet's own downloaded browser that is here.
    #[serde(default, skip_serializing_if = "is_false")]
    pub newer: bool,
}

/// Something this computer lacks for the downloaded browser.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct BrowserLack {
    /// `libraries` or `sandbox`.
    pub kind: String,
    /// What is missing and what to do, in a sentence or two.
    pub text: String,
    /// The command to run in a terminal (it may be several lines).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
}

/// How the download of a browser goes (`Notification::BrowserInstall`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct BrowserInstall {
    pub step: BrowserInstallStep,
    /// How far the step is, of `total` (bytes).
    #[serde(default)]
    pub have: u64,
    #[serde(default)]
    pub total: u64,
    /// The version being downloaded.
    #[serde(default)]
    pub version: String,
    /// Why it failed, in a sentence (`Failed`); nothing was installed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// What a download of a browser is doing.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BrowserInstallStep {
    Fetching,
    /// Its size and SHA-256 are being checked.
    Checking,
    Unpacking,
    /// It is in place: the next page opened uses it.
    Done,
    Failed,
    /// It was stopped; nothing of it is left.
    Cancelled,
}

impl BrowserInstallStep {
    /// Whether the download has ended.
    pub fn ended(self) -> bool {
        matches!(self, BrowserInstallStep::Done | BrowserInstallStep::Failed | BrowserInstallStep::Cancelled)
    }
}

/// How a page loaded.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BrowserLoad {
    Loaded,
    /// The time given passed first; the page is still loading.
    TimedOut,
    /// The browser could not load it (its text, like `net::ERR_CONNECTION_REFUSED`).
    Failed {
        text: String,
    },
    /// Loading was stopped (`BrowserGo::Stop`): the page shows what had
    /// come. Capability `browser_more`.
    Stopped,
}

// ───────────────────────── engine ↔ browser helper ─────────────────────────

/// Who asks for something of a thread's browser. The helper decides by
/// this alone what may be done (see [`BrowserCall`]).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BrowserWho {
    /// A person at a window: that window's connection to the engine.
    Person { conn: u64 },
    /// The AI working in the thread.
    Ai,
}

/// What the engine tells the browser's helper. Each command gets exactly
/// one answer with its number (`BrowserMessage::Answer`): a result, or one
/// sentence saying why not.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct BrowserCommand {
    pub id: u64,
    pub op: BrowserOp,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "snake_case")]
pub enum BrowserOp {
    /// Something for a thread's browser, asked by a person or the AI.
    Call { thread: ThreadId, who: BrowserWho, call: BrowserCall },
    /// Which sites the thread's pages may go to while the AI has its
    /// browser (this machine's own pages always). Kept per thread, also
    /// before it has a page; while a person has the browser, any site.
    Sites { thread: ThreadId, sites: BrowserSites },
    /// Make pictures of a tab, at most `width` × `height`; again with
    /// another size, at that size.
    Stream { thread: ThreadId, tab: String, width: u32, height: u32 },
    /// No more pictures of a tab.
    StreamStop { thread: ThreadId, tab: String },
    /// The picture `seq` of a tab was taken: the next may be made.
    StreamAck { thread: ThreadId, tab: String, seq: u64 },
    /// The thread was archived (`deleted: false`: its downloads stay) or is
    /// not there any more (`deleted: true`: they go too): its tabs, cookies
    /// and storage go.
    ThreadGone { thread: ThreadId, deleted: bool },
    /// A window's connection went.
    WindowGone { conn: u64 },
    /// Close the browser and leave.
    Quit {},
    /// Where the thread's pages open: its own compartment that starts clean
    /// (`kept: None`, the start), or the browser of its project's own whose
    /// sign-ins last on this computer (`kept: Some(project key)`, a
    /// folder-safe name). Open tabs are closed and opened again at their
    /// addresses in the new place.
    Place {
        thread: ThreadId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kept: Option<String>,
    },
    /// Forget the sign-ins kept for a project: its browser closes (each
    /// thread whose tabs were there is told) and its folder is deleted.
    Forget { project: String },
    /// Download the browser into Octet's own folder (see
    /// `Request::BrowserInstall`): how it goes is told as it goes
    /// (`BrowserMessage::Install`), its end too, and then this command is
    /// answered (`Done`, or why not). The browsers that run from an older
    /// download close before the new one takes its place.
    Install {},
    /// Stop the download under way (answered at once).
    InstallCancel {},
    /// Close the browsers that run from Octet's own download and delete it.
    RemoveDownload {},
}

/// Which sites a thread's pages may go to (this machine's own always).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BrowserSites {
    Any,
    /// These sites (`other.test`; `www.` and case do not matter). None:
    /// this machine's own pages only, the start.
    Only {
        #[serde(default)]
        sites: Vec<String>,
    },
}

/// What can be asked of a thread's browser. A tab is named by its short
/// name (`t1`); left out, the AI's current tab (the one it used last).
///
/// While the AI has the browser, a person may open the thread's first
/// page, list the tabs, follow them and take a picture of one (`Shot`);
/// everything else a person asks is refused with "Take over first.". While a person has it, the AI may read
/// (`Tabs`, `Snapshot`, `Console`, `Wait`, `Screenshot`) and everything
/// else it asks is refused with a sentence saying the user is using it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum BrowserCall {
    /// A new tab at this address (`BrowserAnswer::Opened`).
    Open {
        address: String,
    },
    /// The thread's tabs (`BrowserAnswer::Tabs`).
    Tabs {},
    Input {
        tab: String,
        input: BrowserInput,
    },
    /// Take the browser over, or hand it back (a person's only).
    Control {
        take: bool,
    },
    /// Go somewhere (`BrowserAnswer::Went`).
    Go {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<String>,
        go: BrowserGo,
    },
    Close {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<String>,
    },
    /// The size of the thread's pages and light or dark.
    Set {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dark: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mobile: Option<bool>,
        /// The zoom in percent (the nearest of [`BROWSER_ZOOMS`] is taken).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        zoom: Option<u32>,
    },
    /// Find text on the page (`BrowserAnswer::Found`; see
    /// `Request::BrowserFind`).
    Find {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<String>,
        text: String,
        #[serde(default = "yes")]
        forward: bool,
        #[serde(default)]
        fresh: bool,
    },
    /// End finding on the page: nothing is selected.
    FindStop {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<String>,
    },
    /// A PNG picture of the page as shown, given back
    /// (`BrowserAnswer::Shot`; a person's, whoever has the browser).
    Shot {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<String>,
    },
    /// Answer a dialog.
    Dialog {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<String>,
        accept: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// The page as text (`BrowserAnswer::Snapshot`): at most `limit`
    /// characters, only the part with this reference (`within`).
    Snapshot {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        within: Option<String>,
    },
    /// Do something on the page by its references (`BrowserAnswer::Acted`).
    Act {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<String>,
        action: BrowserAction,
        /// How long a page it starts loading is waited for.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit_ms: Option<u64>,
    },
    /// Wait for something on the page (`BrowserAnswer::Waited`).
    Wait {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<String>,
        what: BrowserWaitFor,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit_ms: Option<u64>,
    },
    /// Run a script in the page (`BrowserAnswer::Evaluated`).
    Evaluate {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<String>,
        script: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit_ms: Option<u64>,
    },
    /// The page's console after entry number `since`, of these kinds (all
    /// when none; `log`, `error`, `request`, …) (`BrowserAnswer::Console`).
    Console {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<String>,
        #[serde(default)]
        since: u64,
        #[serde(default)]
        kinds: Vec<String>,
    },
    /// A PNG picture of the page, saved at exactly `path` (a file the
    /// engine names) (`BrowserAnswer::Pictured`).
    Screenshot {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<String>,
        path: PathBuf,
        #[serde(default)]
        whole_page: bool,
    },
    /// The downloads the thread's pages started: those under way and the
    /// last that ended (`BrowserAnswer::Downloads`). The AI's (a reading call:
    /// also while a person has the browser).
    Downloads {},
}

/// What to do on a page, by the references of its snapshot.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum BrowserAction {
    Click {
        reference: String,
        #[serde(default)]
        double: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        button: Option<BrowserButton>,
    },
    /// Drag from `reference` to `target` with smooth mouse movement.
    Drag {
        reference: String,
        target: String,
    },
    /// Type into a field: what it holds is replaced, unless `append`; with
    /// `submit`, Enter is pressed after.
    Type {
        reference: String,
        text: String,
        #[serde(default)]
        append: bool,
        #[serde(default)]
        submit: bool,
    },
    /// A key or a chord (`Enter`, `Control+A`) on the thing, or on what has
    /// the focus.
    Press {
        keys: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reference: Option<String>,
    },
    Choose {
        reference: String,
        choices: Vec<String>,
    },
    Check {
        reference: String,
        checked: bool,
    },
    Hover {
        reference: String,
    },
    ScrollIntoView {
        reference: String,
    },
    /// By so many pixels (positive `dy` is down), the page or a part that
    /// scrolls of its own (`within`).
    ScrollBy {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        within: Option<String>,
        #[serde(default)]
        dx: f64,
        #[serde(default)]
        dy: f64,
    },
    ScrollTop {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        within: Option<String>,
    },
    ScrollBottom {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        within: Option<String>,
    },
    /// Answer the page's dialog.
    Dialog {
        accept: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
}

/// What a wait waits for.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BrowserWaitFor {
    /// This text to be on the page.
    Text { text: String },
    /// This text not to be on the page any more.
    TextGone { text: String },
    /// The page to have loaded and gone quiet.
    Settled {},
}

/// What the browser's helper tells the engine: the answers to its
/// commands, and unasked a thread's tabs and state whenever they change and
/// the pictures of followed tabs. On connecting (also to an engine that
/// replaced the last one) it first says every thread's tabs and state.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "snake_case")]
pub enum BrowserMessage {
    Answer {
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ok: Option<BrowserAnswer>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        err: Option<String>,
    },
    Tabs {
        thread: ThreadId,
        #[serde(default)]
        tabs: Vec<BrowserTab>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        current: Option<String>,
    },
    State(BrowserState),
    /// A picture of a tab the engine asked pictures of (`BrowserOp::Stream`).
    Frame {
        thread: ThreadId,
        tab: String,
        seq: u64,
        width: u32,
        height: u32,
        #[serde(default)]
        sharp: bool,
        jpeg: String,
    },
    /// How the download of the browser goes (`BrowserOp::Install`).
    Install(BrowserInstall),
}

/// The result of a [`BrowserCommand`], as data.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum BrowserAnswer {
    Done {},
    Opened {
        tab: BrowserTab,
        load: BrowserLoad,
    },
    Went {
        load: BrowserLoad,
    },
    Tabs {
        #[serde(default)]
        tabs: Vec<BrowserTab>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        current: Option<String>,
        state: BrowserState,
    },
    Snapshot {
        /// The tab it is of.
        tab: String,
        text: String,
        title: String,
        url: String,
        #[serde(default)]
        loading: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dialog: Option<BrowserDialog>,
        /// Characters left out to stay within the limit.
        #[serde(default)]
        left_out: usize,
    },
    Acted {
        tab: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        navigated: Option<BrowserWent>,
        /// Tabs the page opened.
        #[serde(default)]
        opened: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dialog: Option<BrowserDialog>,
        /// Addresses the sites rule stopped the tab going to.
        #[serde(default)]
        stopped: Vec<BrowserStopped>,
        /// Everything, in sentences.
        sentence: String,
    },
    Waited {
        tab: String,
        outcome: BrowserWaitOutcome,
        took_ms: u64,
        sentence: String,
    },
    Evaluated {
        tab: String,
        /// Its value as text, the exception it threw, or what happened instead.
        text: String,
        #[serde(default)]
        threw: bool,
        /// It ran past its time and was stopped.
        #[serde(default)]
        stopped: bool,
        /// The text was cut.
        #[serde(default)]
        cut: bool,
        took_ms: u64,
    },
    Console {
        tab: String,
        #[serde(default)]
        entries: Vec<BrowserConsoleEntry>,
    },
    Pictured {
        tab: String,
        width: u32,
        height: u32,
        /// Only the top of the page was pictured: how high it is.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cut_from: Option<u32>,
    },
    /// The thread's downloads, oldest first (`BrowserCall::Downloads`).
    Downloads {
        #[serde(default)]
        downloads: Vec<BrowserDownload>,
    },
    /// A tab as it is now (`BrowserGo::Stop`).
    Tab {
        tab: BrowserTab,
    },
    /// What finding found (`BrowserCall::Find`).
    Found {
        matches: u32,
        current: u32,
    },
    /// A picture of the page (`BrowserCall::Shot`): a PNG, in base64.
    Shot {
        png: String,
    },
}

/// A download a page of a thread started.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct BrowserDownload {
    /// The browser's own id for it.
    pub id: String,
    /// The name the page or its server gave the file (the page's words).
    pub name: String,
    /// Where it was saved, once it has finished.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    /// `coming_in`, `finished`, `given_up` or `refused`.
    pub state: String,
    /// Bytes received so far, and the whole size when the server said it.
    #[serde(default)]
    pub received: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
    /// Where it comes from.
    #[serde(default)]
    pub url: String,
}

/// Where a tab went because of an action.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct BrowserWent {
    pub url: String,
    pub load: BrowserLoad,
}

/// An address the sites rule stopped, and its site.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct BrowserStopped {
    pub url: String,
    pub site: String,
}

/// How a wait ended.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BrowserWaitOutcome {
    Happened,
    TimedOut,
    /// The page opened a dialog.
    Dialog {
        dialog: BrowserDialog,
    },
    Closed,
    Crashed,
}

/// One entry of a page's console.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct BrowserConsoleEntry {
    pub number: u64,
    pub at: DateTime<Utc>,
    /// `log`, `info`, `warning`, `error`, `debug`, `exception`, `browser`,
    /// `request`, `page` or `octet`.
    pub kind: String,
    pub text: String,
    /// Where it came from: `address:line:column`, an address, or empty.
    #[serde(default)]
    pub source: String,
    /// How many times in a row it was said.
    #[serde(default)]
    pub count: u32,
    /// All of it on one line, as the AI is shown it.
    #[serde(default)]
    pub line: String,
}

// ───────────────────────── engine ↔ runner ─────────────────────────

/// Everything a runner needs to run its thread. Sent when the runner connects
/// and again whenever one of these settings changes.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RunnerConfig {
    pub thread: ThreadId,
    pub project_dir: PathBuf,
    pub target: Target,
    #[serde(default)]
    pub account: Option<AccountSpec>,
    #[serde(default)]
    pub permission: PermissionMode,
    /// Vendor session ids known so far (see `ThreadMeta::backend_sessions`).
    #[serde(default)]
    pub sessions: BTreeMap<String, String>,
    /// Start working through the stored queue straight away (used when a
    /// thread is handed over from a runner of an older version).
    #[serde(default)]
    pub resume_queue: bool,
    /// When the account runs out mid-turn, ask the engine where to carry on
    /// instead of failing the turn (a Model Profile, or account failover).
    #[serde(default)]
    pub reroute: bool,
    #[serde(default)]
    pub read_only: bool,
    /// Offer the AI the tool for starting sub-agents.
    #[serde(default)]
    pub delegate: bool,
    /// The folder to work in when it is not `project_dir`: the thread's own
    /// copy of the project.
    #[serde(default)]
    pub work_dir: Option<PathBuf>,
    /// Record the files before each turn, so that the turn can be undone.
    #[serde(default)]
    pub checkpoints: bool,
    /// Extra instructions for the AI, on top of the user's messages.
    #[serde(default)]
    pub instructions: Option<String>,
    /// Tool servers that are switched off, by name. (The runner reads the
    /// servers themselves from their files: they may hold secrets, which
    /// never travel here.)
    #[serde(default)]
    pub disabled_mcp_servers: BTreeSet<String>,
    /// The user has allowed the tool servers of this thread's project.
    #[serde(default)]
    pub mcp_trusted: bool,
    /// Going back or forking at a point may carry on inside Claude Code's
    /// own conversation cut there (`Settings::claude_keeps_memory`). It
    /// never restarts the program.
    #[serde(default)]
    pub claude_keeps_memory: bool,
    /// A thread that moves from one Codex account that shares its
    /// conversations to another carries on in the same conversation
    /// (`Settings::codex_shared`). Off: it is told what was said, as
    /// before; each account still carries on in its own threads.
    #[serde(default = "yes")]
    pub codex_shared: bool,
    /// Effective extra context folders linked to the thread or its project.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_dirs: Vec<PathBuf>,
    /// Omit `CLAUDE_CODE_ENTRYPOINT` when starting Claude Code for this turn
    /// (set automatically if an account hit a Console API-credit rejection).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub omit_entrypoint: bool,
    /// Effective auto-compact fullness threshold (`50..=95`) for this thread's
    /// provider (`Settings::auto_compact_for`), used by Claude Code to sync
    /// `CLAUDE_CODE_AUTO_COMPACT_WINDOW`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_compact_percent: Option<u8>,
    /// Interrupt running tools immediately when steering a Claude Code turn
    /// (`Settings::fast_steer`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fast_steer: bool,
    /// Whether any child sub-agent of this thread is currently busy
    /// (capability `hard_queue`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub helpers_busy: bool,
    /// Whether Computer Use is enabled on this machine (`Settings::computer_use`),
    /// so toggling it restarts idle backends on the next turn.
    #[serde(default, skip_serializing_if = "is_false")]
    pub computer_use: bool,
    /// On-demand tool loading for API-key accounts (`Settings::tool_search_api`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub tool_search_api: bool,
    /// Immediate MCP tool search in Claude Code (`Settings::claude_tool_search`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub claude_tool_search: bool,
    /// On-demand tool gateway for Codex and ACP CLIs (`Settings::mcp_tool_gateway`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub mcp_tool_gateway: bool,
}

/// The part of an account a runner needs.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct AccountSpec {
    pub id: AccountId,
    pub provider: ProviderId,
    pub kind: AccountKind,
    #[serde(default)]
    pub profile_dir: Option<PathBuf>,
    #[serde(default)]
    pub base_url: Option<String>,
    /// The account's name, for what the thread says of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl From<&Account> for AccountSpec {
    fn from(account: &Account) -> Self {
        Self {
            id: account.id.clone(),
            provider: account.provider.clone(),
            kind: account.kind,
            profile_dir: account.profile_dir.clone(),
            base_url: account.base_url.clone(),
            label: Some(account.label.clone()),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "snake_case")]
pub enum RunnerCommand {
    Configure(Box<RunnerConfig>),
    Send {
        /// What the user typed; this is what the conversation shows.
        text: String,
        /// What the AI is given instead, when that differs: a `/command` or
        /// `/skill` written out in full.
        #[serde(default)]
        prompt: Option<String>,
        /// The files that go with it.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<Attachment>,
        /// One line for the conversation, said before the message: what
        /// the thread's Model Profile skipped on this machine, and why.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
        /// The engine's own lines for the conversation, written before
        /// `note` and the message, in order: what was done to make the
        /// thread's own copy ready (`Info`, and a set-up command as a
        /// `ToolCall` with its `ToolResult`, which the windows fold).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        lines: Vec<EventKind>,
        /// Octet's own message (carrying on by itself): it goes before
        /// anything queued, and the conversation marks it as Octet's. A
        /// runner from before this queues it as the user's.
        #[serde(default, skip_serializing_if = "is_false")]
        by_octet: bool,
        /// Queue this message and hold the queue without starting a turn
        /// (e.g., while waiting for the thread's account to sign in again).
        #[serde(default, skip_serializing_if = "is_false")]
        hold: bool,
        /// Hold this queued message until both the thread and all active child
        /// sub-agents have finished (capability `hard_queue`).
        #[serde(default, skip_serializing_if = "is_false")]
        wait_for_helpers: bool,
        /// Thread ID that sent this message via `thread_send`, if another thread sent it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_thread: Option<String>,
        /// Title of the sending thread at the time it sent the message.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_title: Option<String>,
    },
    Steer {
        #[serde(default)]
        queue_id: Option<u64>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<Attachment>,
        /// Thread ID that sent this message via `thread_send`, if another thread sent it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_thread: Option<String>,
        /// Title of the sending thread at the time it sent the message.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_title: Option<String>,
    },
    Dequeue {
        queue_id: u64,
    },
    /// Let a held queue go on. A runner from before this ignores it.
    ResumeQueue,
    /// Change a queued message's text (and what the AI is given for it);
    /// its files stay. When it is no longer queued, the runner says so in
    /// the conversation. A runner from before this ignores it.
    EditQueued {
        queue_id: u64,
        text: String,
        #[serde(default)]
        prompt: Option<String>,
    },
    Interrupt,
    Approve {
        approval_id: String,
        decision: ApprovalDecision,
    },
    /// Finish the current turn, then exit so a runner of the current version
    /// can take the thread over.
    Retire,
    /// Exit now.
    Shutdown,
    /// Carry on with these settings. Unlike `Configure` this also applies to
    /// a turn that is running: it is moved over and continued.
    Reroute {
        config: Box<RunnerConfig>,
        /// One line for the conversation saying what changed and why.
        note: String,
    },
    /// The answer to `Exhausted` when nothing is left to carry on with.
    NoRoute {
        message: String,
    },
    /// Go back to just before the message stored at `seq`, putting the files
    /// back too when `files` is set and they were recorded.
    Rewind {
        seq: u64,
        files: bool,
    },
    /// Drop the vendors' sessions: the next message starts a fresh one that
    /// is told the recent part of the conversation.
    Compact,
    /// Drop the vendors' sessions and what the AI would be told of the
    /// conversation: the next message starts fresh, told nothing of what was
    /// said before (`EventKind::Cleared`). A runner from before this
    /// ignores it.
    Clear,
    /// Octet's own question to the user, for one of the AI's browser tools:
    /// the runner writes it into the conversation as an ordinary
    /// `ApprovalRequest` (with `id`, `tool`, `summary` and `detail`), and
    /// the user's answer to it (`Approve` with this id) is not given to the
    /// AI's program: the runner writes `ApprovalResolved` and tells the
    /// engine (`RunnerMessage::Answered`). Asked with no turn running, or
    /// still open when the turn ends or is stopped, it is answered `Deny`.
    /// A runner from before this ignores it.
    Ask {
        id: String,
        tool: String,
        summary: String,
        #[serde(default)]
        detail: serde_json::Value,
    },
    /// One line of the engine's own for the conversation (an `Info`):
    /// about carrying on by itself. A runner from before this ignores it.
    Say {
        text: String,
    },
    /// The answer to `RunnerMessage::IdleExit` when the runner should not
    /// leave yet (a sub-agent of its thread is still at work, or a message
    /// for it is being made ready): its quiet
    /// time starts again. A runner from before this ignores it and leaves
    /// when the engine does not answer, as it always did.
    Stay,
    /// Octet's own question with choices (the AI's `ask` tool): the runner
    /// writes it into the conversation as a `QuestionRequest`, holds the
    /// thread at `WaitingApproval` while it is open, and tells the engine
    /// the answer (`RunnerMessage::QuestionAnswered`), never the AI's
    /// program. Asked with no turn running, or still open when the turn
    /// ends, is stopped or moves elsewhere, it is resolved as dismissed.
    /// A runner from before this ignores it.
    Question {
        id: String,
        questions: Vec<Question>,
    },
    /// The person's answer to an open question (`Request::Answer`, already
    /// checked by the engine): the runner writes `QuestionResolved` and
    /// hands the answer to whoever asked (the engine for Octet's own, the
    /// AI's program for its own). A runner from before this ignores it.
    Answer {
        question_id: String,
        #[serde(default)]
        answers: Vec<QuestionAnswer>,
        #[serde(default)]
        dismissed: bool,
    },
    /// Immediately kill the live backend process tree without waiting for
    /// `INTERRUPT_GRACE` or `END_GRACE`, close any active turn as
    /// `StopReason::Interrupted`, and return to `Idle`.
    /// A runner from before this ignores it (and the engine's 3-second
    /// fallback kills the runner tree).
    ForceStop,
    /// Tells the runner whether any child sub-agent of its thread is currently
    /// busy. When `false`, a queued message with `wait_for_helpers` can now be
    /// dispatched (capability `hard_queue`).
    HelpersBusy {
        busy: bool,
    },
    /// Append a non-blocking mid-turn notice (`EventKind::AgentNotice`) to the
    /// thread's event log (capability `notify_user`). A runner from before
    /// this ignores it.
    AgentNotice {
        title: String,
        text: String,
        #[serde(default, skip_serializing_if = "is_false")]
        urgent: bool,
    },
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "snake_case")]
pub enum RunnerMessage {
    Event(Event),
    State(RunnerState),
    /// Nothing has happened for a while; the runner asks to leave. The engine
    /// answers `Shutdown`, or with the work it was about to send.
    IdleExit,
    /// The account ran out in the middle of a turn. The runner holds the
    /// turn and waits for `Reroute` or `NoRoute`.
    Exhausted {
        #[serde(default)]
        account: Option<AccountId>,
        /// What the vendor said.
        message: String,
    },
    /// Last message before the process exits.
    Exiting {
        /// True when the thread should be picked up by a fresh runner.
        #[serde(default)]
        handover: bool,
    },
    /// The answer to Octet's own question (`RunnerCommand::Ask`): what the
    /// user said, or `Deny` when the turn ended or was stopped first.
    Answered {
        id: String,
        decision: ApprovalDecision,
    },
    /// The answer to Octet's own question with choices
    /// (`RunnerCommand::Question`): the person's answers, or `dismissed`
    /// when the person closed it, or the turn ended, was stopped or moved
    /// elsewhere first.
    QuestionAnswered {
        id: String,
        #[serde(default)]
        answers: Vec<QuestionAnswer>,
        #[serde(default)]
        dismissed: bool,
    },
}

/// A question with choices that is open in a thread (`RunnerState::questions`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct OpenQuestion {
    pub id: String,
    pub questions: Vec<Question>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RunnerState {
    pub status: ThreadStatus,
    #[serde(default)]
    pub queue: Vec<QueuedMessage>,
    #[serde(default)]
    pub sessions: BTreeMap<String, String>,
    #[serde(default)]
    pub usage: Option<Usage>,
    /// The thread went back in time: `sessions` (and `usage`) replace what
    /// the engine knows instead of being added to it.
    #[serde(default)]
    pub reset_sessions: bool,
    /// The queue is held: it is not sent until the user says so
    /// (`ThreadSnapshot::queue_held`). A runner from before this never says.
    #[serde(default, skip_serializing_if = "is_false")]
    pub queue_held: bool,
    /// The questions with choices open right now, in the order they were
    /// asked (`ThreadMeta::asks_question`; the engine checks an answer
    /// against them). A runner from before this never says.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub questions: Vec<OpenQuestion>,
    /// The vendor program reports background work (e.g. a shell command
    /// still running after the turn ended). A runner from before this never says.
    #[serde(default, skip_serializing_if = "is_false")]
    pub background: bool,
    /// Set while the runner is executing a compaction turn (manual `/compact`
    /// or automatic compaction), recording when compaction started. Left out
    /// otherwise, and by runners from before this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compacting_since: Option<chrono::DateTime<chrono::Utc>>,
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;
    use crate::model::Workspace;

    fn written<T: Serialize>(value: &T) -> Value {
        serde_json::to_value(value).unwrap()
    }

    #[test]
    fn project_sent_keeps_its_shape() {
        assert_eq!(serde_json::from_value::<ProjectSent>(json!({})).unwrap(), ProjectSent::default());
        let plain = ProjectSent { name: "notes".into(), size: 42, ..Default::default() };
        assert_eq!(written(&plain), json!({ "name": "notes", "git": false, "size": 42 }));
        let full = ProjectSent {
            name: "octet".into(),
            git: true,
            branch: Some("main".into()),
            head: Some("0123456789abcdef0123456789abcdef01234567".into()),
            origin: Some("https://github.com/AceRifle/octet.git".into()),
            upstream: Some("main".into()),
            exclude: Some("AGENTS.md\n".into()),
            size: 12_345,
        };
        let shape = json!({
            "name": "octet",
            "git": true,
            "branch": "main",
            "head": "0123456789abcdef0123456789abcdef01234567",
            "origin": "https://github.com/AceRifle/octet.git",
            "upstream": "main",
            "exclude": "AGENTS.md\n",
            "size": 12_345,
        });
        assert_eq!(written(&full), shape);
        assert_eq!(serde_json::from_value::<ProjectSent>(shape).unwrap(), full);
    }

    /// A project's servers (capability `project_servers`): no request or
    /// answer holds a private key; the passphrase is never written down nor
    /// printed, and comes from this computer only.
    #[test]
    fn the_server_requests_keep_their_shape() {
        assert!(CAPABILITIES.contains(&"project_servers"));
        let request = |value: Value| serde_json::from_value::<Request>(value).unwrap();
        let list = request(json!({ "servers": { "project": "/work/app" } }));
        assert_eq!((list.access(), list.repeat()), (Access::Look, Repeat::Again));
        let made = request(json!({ "server_add": { "project": "/work/app", "name": "staging",
            "host": "203.0.113.5", "user": "deploy", "make": true } }));
        assert_eq!((made.access(), made.repeat()), (Access::Act, Repeat::Engine));
        let Request::ServerAdd { port, rule, locked, id, key, .. } = &made else { panic!() };
        assert_eq!((*port, *rule, *locked, id, key), (22, ServerRule::Ask, false, &None, &None));
        let kept = request(json!({ "server_add": { "project": "/work/app", "name": "staging",
            "host": "203.0.113.5", "port": 2222, "user": "deploy", "note": "the staging box",
            "rule": "thread", "make": false, "locked": true, "id": "srv-1",
            "key": { "algorithm": "ssh-ed25519", "public": "ssh-ed25519 AAAA octet-staging",
                     "fingerprint": "SHA256:abc" } } }));
        assert_eq!((kept.access(), kept.repeat()), (Access::Here, Repeat::Engine));
        for (value, access) in [
            (json!({ "server_set": { "id": "srv-1", "host": "198.51.100.7" } }), Access::Act),
            (json!({ "server_remove": { "id": "srv-1" } }), Access::Act),
            (json!({ "server_lock": { "id": "srv-1" } }), Access::Act),
            (json!({ "server_forget_host": { "id": "srv-1" } }), Access::Act),
        ] {
            let request = request(value.clone());
            assert_eq!((request.access(), request.repeat()), (access, Repeat::Engine), "{value}");
            assert_eq!(written(&request), value);
        }
        let unlock = request(json!({ "server_unlock": { "id": "srv-1", "passphrase": "correct horse" } }));
        assert_eq!((unlock.access(), unlock.repeat()), (Access::Here, Repeat::Unwritten));
        assert!(!format!("{unlock:?}").contains("correct horse"), "{unlock:?}");
        assert_eq!(written(&unlock)["server_unlock"]["passphrase"], "correct horse");
        let tool = request(json!({ "server_tool": { "thread": "t1", "tool": "server_run",
            "input": { "server": "staging", "command": "uptime" } } }));
        assert_eq!((tool.access(), tool.repeat()), (Access::Here, Repeat::Unwritten));

        let info = ServerInfo {
            id: "srv-1".into(),
            project: PathBuf::from("/work/app"),
            name: "staging".into(),
            host: "203.0.113.5".into(),
            port: 22,
            user: "deploy".into(),
            note: String::new(),
            key: ServerKeyInfo {
                algorithm: "ssh-ed25519".into(),
                public: "ssh-ed25519 AAAA octet-staging".into(),
                fingerprint: "SHA256:abc".into(),
            },
            locked: true,
            host_key: None,
            host_key_changed: None,
            rule: ServerRule::Ask,
            last_used: None,
            unlocked: false,
        };
        let info_json = json!({ "id": "srv-1", "project": "/work/app", "name": "staging",
            "host": "203.0.113.5", "port": 22, "user": "deploy", "note": "",
            "key": { "algorithm": "ssh-ed25519", "public": "ssh-ed25519 AAAA octet-staging",
                     "fingerprint": "SHA256:abc" },
            "locked": true, "rule": "ask", "unlocked": false });
        assert_eq!(written(&info), info_json);
        assert_eq!(
            written(&Response::Servers(vec![info.clone()])),
            json!({ "servers": [info_json.clone()] })
        );
        assert_eq!(written(&Response::Server(info.clone())), json!({ "server": info_json.clone() }));
        assert_eq!(
            written(&Response::ServerTool { text: "{}".into(), error: false }),
            json!({ "server_tool": { "text": "{}", "error": false } })
        );
        assert_eq!(
            written(&EngineFrame::Notify(Notification::Servers {
                project: PathBuf::from("/work/app"),
                servers: vec![info]
            })),
            json!({ "notify": { "servers": { "project": "/work/app", "servers": [info_json] } } })
        );
    }

    /// The AI's questions with choices (capability `questions`): the
    /// person's answer is sorted as an approval is (a device that may only
    /// look cannot give one); Octet's own `ask` tool as a server tool. The
    /// runner's commands and messages, and its state, keep their shapes.
    #[test]
    fn the_question_requests_keep_the_contracts_shape() {
        assert!(CAPABILITIES.contains(&"questions"));
        let request = |value: Value| serde_json::from_value::<Request>(value).unwrap();
        let shape = json!({ "answer": { "thread": "t1", "question_id": "q-1",
            "answers": [{ "id": "q1", "labels": ["SQLite"], "text": "" }], "dismissed": false } });
        let answer = request(shape.clone());
        assert_eq!(written(&answer), shape);
        let approve =
            request(json!({ "approve": { "thread": "t1", "approval_id": "a", "decision": "allow" } }));
        assert_eq!((answer.access(), answer.repeat()), (Access::Act, Repeat::Thread("t1")));
        assert_eq!((answer.access(), answer.repeat()), (approve.access(), approve.repeat()));
        let Request::Answer { answers, dismissed, .. } = &answer else { unreachable!() };
        assert_eq!(
            answers[0],
            QuestionAnswer { id: "q1".into(), labels: vec!["SQLite".into()], text: String::new() }
        );
        assert!(!dismissed);
        // The × on the panel: no answers.
        let closed = request(
            json!({ "answer": { "thread": "t1", "question_id": "q-1", "answers": [], "dismissed": true } }),
        );
        assert!(matches!(&closed, Request::Answer { answers, dismissed: true, .. } if answers.is_empty()));

        let ask = request(json!({ "ask_tool": { "thread": "t1", "input": { "questions": [] } } }));
        let server_tool = request(json!({ "server_tool": { "thread": "t1", "tool": "server_list" } }));
        assert_eq!((ask.access(), ask.repeat()), (Access::Here, Repeat::Unwritten));
        assert_eq!((ask.access(), ask.repeat()), (server_tool.access(), server_tool.repeat()));

        let asked = Question {
            id: "q1".into(),
            header: String::new(),
            question: "Which?".into(),
            options: Vec::new(),
            multiple: false,
            other: true,
        };
        assert_eq!(
            written(&RunnerCommand::Question { id: "q-1".into(), questions: vec![asked.clone()] }),
            json!({ "question": { "id": "q-1", "questions": [{ "id": "q1", "header": "", "question": "Which?",
                "options": [], "multiple": false, "other": true }] } })
        );
        assert_eq!(
            written(&RunnerCommand::Answer {
                question_id: "q-1".into(),
                answers: Vec::new(),
                dismissed: true
            }),
            json!({ "answer": { "question_id": "q-1", "answers": [], "dismissed": true } })
        );
        assert_eq!(
            written(&RunnerMessage::QuestionAnswered {
                id: "q-1".into(),
                answers: vec![QuestionAnswer { id: "q1".into(), labels: Vec::new(), text: "typed".into() }],
                dismissed: false
            }),
            json!({ "question_answered": { "id": "q-1",
                "answers": [{ "id": "q1", "labels": [], "text": "typed" }], "dismissed": false } })
        );
        // The open questions ride on the runner's state; an older runner
        // says nothing of them, and none are written when none are open.
        let state = RunnerState {
            status: ThreadStatus::WaitingApproval,
            queue: Vec::new(),
            sessions: BTreeMap::new(),
            usage: None,
            reset_sessions: false,
            queue_held: false,
            questions: vec![OpenQuestion { id: "q-1".into(), questions: vec![asked] }],
            background: false,
            compacting_since: None,
        };
        assert_eq!(written(&state)["questions"][0]["id"], "q-1");
        assert_eq!(serde_json::from_value::<RunnerState>(written(&state)).unwrap(), state);
        let old: RunnerState = serde_json::from_value(json!({ "status": "waiting_approval" })).unwrap();
        assert!(old.questions.is_empty());
        assert!(written(&RunnerState { questions: Vec::new(), ..state }).get("questions").is_none());
    }

    /// The named secrets (capability `secrets`): sorted exactly as their
    /// server twins; what carries a value or a passphrase comes from this
    /// computer only, is never written down and never printed; no answer or
    /// notice holds a value or its length.
    #[test]
    fn the_secret_requests_keep_their_shape() {
        assert!(CAPABILITIES.contains(&"secrets"));
        let request = |value: Value| serde_json::from_value::<Request>(value).unwrap();
        let list = request(json!({ "secrets": {} }));
        assert_eq!((list.access(), list.repeat()), (Access::Look, Repeat::Again));
        let servers = request(json!({ "servers": { "project": "/p" } }));
        assert_eq!((list.access(), list.repeat()), (servers.access(), servers.repeat()));
        for (value, twin) in [
            (
                json!({ "secret_change": { "name": "api-token", "note": "the staging API" } }),
                json!({ "server_set": { "id": "srv-1", "note": "x" } }),
            ),
            (
                json!({ "secret_remove": { "name": "api-token" } }),
                json!({ "server_remove": { "id": "srv-1" } }),
            ),
            (json!({ "secret_lock": {} }), json!({ "server_lock": { "id": "srv-1" } })),
        ] {
            let (secret, twin) = (request(value.clone()), request(twin));
            assert_eq!((secret.access(), secret.repeat()), (Access::Act, Repeat::Engine), "{value}");
            assert_eq!((secret.access(), secret.repeat()), (twin.access(), twin.repeat()), "{value}");
            assert_eq!(written(&secret), value);
        }
        let unlock_twin = request(json!({ "server_unlock": { "id": "srv-1", "passphrase": "x" } }));
        for value in [
            json!({ "secret_add": { "name": "api-token", "note": "the staging API", "rule": "thread",
                "value": "not-a-real-secret-1" } }),
            json!({ "secret_set": { "name": "api-token", "value": "not-a-real-secret-1" } }),
            json!({ "secret_unlock": { "passphrase": "not-a-real-secret-1" } }),
            json!({ "secret_passphrase": { "new": "not-a-real-secret-1" } }),
            json!({ "secret_passphrase": { "old": "not-a-real-secret-1", "new": "not-a-real-secret-2" } }),
            json!({ "secret_passphrase": { "old": "not-a-real-secret-1" } }),
            json!({ "secret_ask_once": { "name": "api-token", "passphrase": "not-a-real-secret-1" } }),
        ] {
            let secret = request(value.clone());
            assert_eq!((secret.access(), secret.repeat()), (Access::Here, Repeat::Unwritten), "{value}");
            assert_eq!((secret.access(), secret.repeat()), (unlock_twin.access(), unlock_twin.repeat()));
            assert_eq!(written(&secret), value);
            assert!(!format!("{secret:?}").contains("not-a-real-secret"), "{secret:?}");
        }
        let Request::SecretAdd { note, rule, .. } =
            request(json!({ "secret_add": { "name": "x", "value": "v" } }))
        else {
            panic!()
        };
        assert_eq!((note.as_str(), rule), ("", ServerRule::Ask));

        let changed = "2026-12-03T10:00:00Z".parse::<DateTime<Utc>>().unwrap();
        let listed = SecretList {
            secrets: vec![SecretInfo {
                name: "api-token".into(),
                note: "the staging API".into(),
                rule: ServerRule::Thread,
                changed,
            }],
            lock: SecretLockState::Locked,
            lock_required: true,
        };
        let listed_json = json!({ "secrets": [{ "name": "api-token", "note": "the staging API",
            "rule": "thread", "changed": "2026-12-03T10:00:00Z" }], "lock": "locked", "lock_required": true });
        assert_eq!(written(&listed), listed_json);
        assert_eq!(written(&Response::Secrets(listed.clone())), json!({ "secrets": listed_json.clone() }));
        assert_eq!(
            written(&EngineFrame::Notify(Notification::Secrets(listed))),
            json!({ "notify": { "secrets": listed_json } })
        );
        for state in ["none", "locked", "open"] {
            let read: SecretLockState = serde_json::from_value(json!(state)).unwrap();
            assert_eq!(written(&read), json!(state));
        }
        assert_eq!(serde_json::from_value::<SecretList>(json!({})).unwrap(), SecretList::default());
    }

    /// The AI's secret tools are passed on as its server tools are, and
    /// answered the same way.
    #[test]
    fn the_secret_tool_request_is_sorted_as_the_server_tool_one() {
        let value = json!({ "secret_tool": { "thread": "t1", "tool": "secret_run",
            "input": { "command": "echo \"$secret(api-token)\"" } } });
        let secret: Request = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(written(&secret), value);
        let twin: Request =
            serde_json::from_value(json!({ "server_tool": { "thread": "t1", "tool": "server_list" } }))
                .unwrap();
        assert_eq!((secret.access(), secret.repeat()), (Access::Here, Repeat::Unwritten));
        assert_eq!((secret.access(), secret.repeat()), (twin.access(), twin.repeat()));
        let Request::SecretTool { input, .. } =
            serde_json::from_value(json!({ "secret_tool": { "thread": "t1", "tool": "secret_list" } }))
                .unwrap()
        else {
            panic!()
        };
        assert_eq!(input, Value::Null);
    }

    /// GitHub accounts and a project's repository (capability `github_accounts`).
    #[test]
    fn the_github_requests_keep_their_shape() {
        assert!(CAPABILITIES.contains(&"github_accounts"));
        let looks = [
            (json!({ "github_accounts": {} }), json!({ "github_accounts": {} })),
            (json!({ "github_logins": {} }), json!({ "github_logins": {} })),
            (
                json!({ "github_repositories": { "account": "g1", "search": "oct" } }),
                json!({ "github_repositories": { "account": "g1", "search": "oct" } }),
            ),
        ];
        for (sent, read) in looks {
            let request: Request = serde_json::from_value(sent).unwrap();
            assert_eq!(written(&request), read);
            assert_eq!((request.access(), request.repeat()), (Access::Look, Repeat::Again));
        }
        // A pasted token's account: only at the computer itself, its key
        // store written there; a `gh` login may be named from another device.
        let token: Request = serde_json::from_value(
            json!({ "github_account_add": { "id": "g1", "label": "Work", "kind": "token" } }),
        )
        .unwrap();
        assert_eq!(
            written(&token),
            json!({ "github_account_add": {
                "id": "g1", "label": "Work", "host": "github.com", "login": "", "kind": "token"
            } })
        );
        assert_eq!((token.access(), token.repeat()), (Access::Here, Repeat::Engine));
        let gh = Request::GithubAccountAdd {
            id: "g2".into(),
            label: "Home".into(),
            host: "github.com".into(),
            login: "me".into(),
            kind: GithubAccountKind::Gh,
        };
        assert_eq!((gh.access(), gh.repeat()), (Access::Act, Repeat::Engine));
        let acts = [
            json!({ "github_account_remove": { "id": "g1" } }),
            json!({ "project_pull": { "dir": "/w" } }),
            json!({ "project_repository_set": { "dir": "/w", "repository": "me/site", "account": "g1" } }),
            json!({ "project_repository_set": { "dir": "/w" } }),
            json!({ "project_repository_create": {
                "dir": "/w", "name": "site", "private": true, "account": "g1"
            } }),
        ];
        for sent in acts {
            let request: Request = serde_json::from_value(sent.clone()).unwrap();
            assert_eq!(written(&request), sent);
            assert_eq!((request.access(), request.repeat()), (Access::Act, Repeat::Engine));
        }
        // Private unless said.
        let create: Request = serde_json::from_value(
            json!({ "project_repository_create": { "dir": "/w", "name": "site", "account": "g1" } }),
        )
        .unwrap();
        assert!(matches!(create, Request::ProjectRepositoryCreate { private: true, .. }));
        // A clone from before accounts still reads; one as an account says so.
        let old: Request = serde_json::from_value(json!({ "project_clone": { "address": "a" } })).unwrap();
        assert!(matches!(old, Request::ProjectClone { account: None, .. }));
        let as_account = Request::ProjectClone {
            address: "me/site".into(),
            branch: None,
            into: None,
            account: Some("g1".into()),
        };
        assert_eq!(
            written(&as_account),
            json!({ "project_clone": { "address": "me/site", "account": "g1" } })
        );

        let account = GithubAccount {
            id: "g1".into(),
            label: "Work".into(),
            host: "github.com".into(),
            login: "me".into(),
            kind: GithubAccountKind::Token,
            usable: true,
        };
        let account_json = json!({ "id": "g1", "label": "Work", "host": "github.com", "login": "me", "kind": "token", "usable": true });
        assert_eq!(
            written(&Response::GithubAccounts(vec![account.clone()])),
            json!({ "github_accounts": [account_json] })
        );
        assert_eq!(
            written(&Response::GithubAccount(account.clone())),
            json!({ "github_account": account_json })
        );
        assert_eq!(
            written(&EngineFrame::Notify(Notification::GithubAccounts(vec![account]))),
            json!({ "notify": { "github_accounts": [account_json] } })
        );
        let login = GithubLogin { host: "github.com".into(), login: "me".into(), active: true };
        assert_eq!(
            written(&Response::GithubLogins(vec![login])),
            json!({ "github_logins": [{ "host": "github.com", "login": "me", "active": true }] })
        );
        let repo = GithubRepo {
            owner: "me".into(),
            name: "site".into(),
            private: true,
            description: None,
            pushed_at: Some("2026-12-01T10:00:00Z".into()),
            default_branch: Some("main".into()),
        };
        assert_eq!(
            written(&Response::GithubRepositories(vec![repo])),
            json!({ "github_repositories": [{
                "owner": "me", "name": "site", "private": true,
                "pushed_at": "2026-12-01T10:00:00Z", "default_branch": "main"
            }] })
        );
        let info = ProjectInfo {
            dir: "/w".into(),
            repository: Some(GithubRepository {
                host: "github.com".into(),
                owner: "me".into(),
                name: "site".into(),
            }),
            remote: Some("origin".into()),
            over_ssh: true,
            github_account: Some("g1".into()),
            ..ProjectInfo::default()
        };
        assert_eq!(
            written(&info),
            json!({
                "dir": "/w", "pinned": false, "exists": true,
                "repository": { "host": "github.com", "owner": "me", "name": "site" },
                "remote": "origin", "over_ssh": true, "github_account": "g1"
            })
        );
        let work = ProjectWork { to_pull: Some(3), ..ProjectWork::default() };
        assert_eq!(written(&work)["to_pull"], json!(3));
    }

    /// What the windows are written against: these shapes may grow, never change.
    #[test]
    fn the_requests_for_copies_and_review_keep_their_shape() {
        let read = |value: Value| written(&serde_json::from_value::<Request>(value).unwrap());
        for request in [
            json!({ "set_isolation": { "thread": "t1", "isolation": "copy" } }),
            json!({ "diff": { "thread": "t1" } }),
            json!({ "commit": { "thread": "t1", "message": "Fix the login page" } }),
            json!({ "push": { "thread": "t1" } }),
            json!({ "pull_request": { "thread": "t1", "title": "Fix the login page" } }),
            json!({ "merge": { "thread": "t1" } }),
        ] {
            assert_eq!(read(request.clone()), request);
        }
        // A pull request without a title, and a thread made the old way.
        assert_eq!(
            read(json!({ "pull_request": { "thread": "t1" } })),
            json!({ "pull_request": { "thread": "t1", "title": "" } })
        );
        let old = read(json!({ "thread_create": { "project_dir": "/work/app" } }));
        assert_eq!(old["thread_create"]["isolation"], Value::Null);
        let new = read(json!({ "thread_create": { "project_dir": "/work/app", "isolation": "folder" } }));
        assert_eq!(new["thread_create"]["isolation"], "folder");
    }

    #[test]
    fn the_answers_for_review_keep_their_shape() {
        let diff = Response::Diff(DiffView {
            files: vec![FileChange { path: "src/login.rs".into(), status: "modified".into() }],
            patch: "diff --git a/src/login.rs b/src/login.rs\n".into(),
            truncated: false,
            work_dir: "/home/me/.octet/worktrees/t1".into(),
            branch: Some("octet/fix-login-1a2b3c4d".into()),
            base: Some("0123abc".into()),
            uncommitted: true,
            ..DiffView::default()
        });
        assert_eq!(
            written(&diff),
            json!({ "diff": {
                "files": [{ "path": "src/login.rs", "status": "modified" }],
                "patch": "diff --git a/src/login.rs b/src/login.rs\n",
                "truncated": false,
                "work_dir": "/home/me/.octet/worktrees/t1",
                "branch": "octet/fix-login-1a2b3c4d",
                "base": "0123abc",
                "uncommitted": true,
            } })
        );
        assert_eq!(
            written(&Response::Done { text: "Committed as 1a2b3c4.".into() }),
            json!({ "done": { "text": "Committed as 1a2b3c4." } })
        );
        // Only the two things every review has are required.
        let bare: DiffView =
            serde_json::from_value(json!({ "files": [], "patch": "", "work_dir": "/w" })).unwrap();
        assert_eq!((bare.branch, bare.base, bare.truncated, bare.uncommitted), (None, None, false, false));
    }

    #[test]
    fn threads_and_runner_settings_from_before_copies_still_read() {
        let meta: ThreadMeta = serde_json::from_value(json!({
            "id": "t1", "title": "Old", "project_dir": "/work/app",
            "target": { "provider": "claude", "model": "opus" },
            "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z",
        }))
        .unwrap();
        assert_eq!((meta.isolation, meta.workspace.clone(), meta.pinned), (Isolation::Auto, None, false));
        assert_eq!(meta.work_dir(), std::path::Path::new("/work/app"));

        let mut copied = meta.clone();
        copied.isolation = Isolation::Copy;
        copied.workspace = Some(Workspace {
            path: "/home/me/.octet/worktrees/t1/apps/web".into(),
            root: "/home/me/.octet/worktrees/t1".into(),
            branch: "octet/old-1a2b3c4d".into(),
            base: "0123abc".into(),
            repo: "/work".into(),
        });
        assert_eq!(copied.work_dir(), std::path::Path::new("/home/me/.octet/worktrees/t1/apps/web"));
        let json = written(&copied);
        assert_eq!(json["isolation"], "copy");
        assert_eq!(json["pinned"], false);
        assert_eq!(
            json["workspace"],
            json!({
                "path": "/home/me/.octet/worktrees/t1/apps/web",
                "root": "/home/me/.octet/worktrees/t1",
                "branch": "octet/old-1a2b3c4d",
                "base": "0123abc",
                "repo": "/work",
            })
        );

        let config: RunnerConfig = serde_json::from_value(json!({
            "thread": "t1", "project_dir": "/work/app", "target": { "provider": "claude", "model": "opus" },
        }))
        .unwrap();
        assert_eq!((config.work_dir, config.checkpoints, config.instructions), (None, false, None));
    }

    #[test]
    fn the_requests_for_going_back_and_forking_keep_their_shape() {
        let read = |value: Value| written(&serde_json::from_value::<Request>(value).unwrap());
        for request in [
            json!({ "rewind_points": { "thread": "t1" } }),
            json!({ "rewind": { "thread": "t1", "seq": 7, "files": false } }),
            json!({ "fork": { "thread": "t1", "seq": 7 } }),
            json!({ "fork": { "thread": "t1", "seq": null } }),
        ] {
            assert_eq!(read(request.clone()), request);
        }
        // Left out, the files are put back, and a fork takes everything so far.
        assert_eq!(
            read(json!({ "rewind": { "thread": "t1", "seq": 7 } })),
            json!({ "rewind": { "thread": "t1", "seq": 7, "files": true } })
        );
        assert_eq!(
            read(json!({ "fork": { "thread": "t1" } })),
            json!({ "fork": { "thread": "t1", "seq": null } })
        );
    }

    #[test]
    fn the_answers_and_runner_messages_for_going_back_keep_their_shape() {
        let points = Response::RewindPoints(vec![RewindPoint {
            seq: 7,
            text: "Make the button blue".into(),
            ts: "2026-01-01T00:00:00Z".parse().unwrap(),
            files: true,
        }]);
        assert_eq!(
            written(&points),
            json!({ "rewind_points": [
                { "seq": 7, "text": "Make the button blue", "ts": "2026-01-01T00:00:00Z", "files": true }
            ] })
        );
        let bare: RewindPoint =
            serde_json::from_value(json!({ "seq": 1, "text": "hi", "ts": "2026-01-01T00:00:00Z" })).unwrap();
        assert!(!bare.files);

        assert_eq!(
            written(&RunnerCommand::Rewind { seq: 7, files: true }),
            json!({ "rewind": { "seq": 7, "files": true } })
        );
        let state = RunnerState {
            status: ThreadStatus::Idle,
            queue: Vec::new(),
            sessions: BTreeMap::new(),
            usage: None,
            reset_sessions: true,
            queue_held: false,
            questions: Vec::new(),
            background: false,
            compacting_since: None,
        };
        assert_eq!(
            written(&state),
            json!({ "status": "idle", "queue": [], "sessions": {}, "usage": null, "reset_sessions": true })
        );
        // A runner from before rewinding says nothing about it.
        let old: RunnerState = serde_json::from_value(json!({ "status": "idle" })).unwrap();
        assert!(!old.reset_sessions);
    }

    #[test]
    fn the_requests_for_skills_rules_and_memory_keep_their_shape() {
        let read = |value: Value| written(&serde_json::from_value::<Request>(value).unwrap());
        for request in [
            json!({ "skills": { "project_dir": "/work/app" } }),
            json!({ "skills": { "project_dir": null } }),
            json!({ "commands": { "project_dir": "/work/app" } }),
            json!("house_rules"),
            json!({ "set_house_rules": { "text": "Be brief." } }),
            json!({ "set_house_rules": { "text": null } }),
            json!({ "memory": { "project_dir": "/work/app" } }),
            json!({ "set_memory": { "project_dir": "/work/app", "text": "- uses pnpm\n" } }),
            json!({ "remember": { "project_dir": "/work/app", "text": "uses pnpm" } }),
            json!({ "compact": { "thread": "t1" } }),
        ] {
            assert_eq!(read(request.clone()), request);
        }
        // What may be left out.
        assert_eq!(read(json!({ "skills": {} })), json!({ "skills": { "project_dir": null } }));
        assert_eq!(read(json!({ "commands": {} })), json!({ "commands": { "project_dir": null } }));
        assert_eq!(read(json!({ "set_house_rules": {} })), json!({ "set_house_rules": { "text": null } }));
    }

    #[test]
    fn the_answers_for_skills_and_text_keep_their_shape() {
        let skills = Response::Skills(vec![SkillInfo {
            name: "debug".into(),
            description: "Find the real cause".into(),
            source: "built-in".into(),
            enabled: true,
            too_big_to_share: false,
            builtin: true,
            changed: false,
        }]);
        assert_eq!(
            written(&skills),
            json!({ "skills": [
                { "name": "debug", "description": "Find the real cause", "source": "built-in", "enabled": true,
                  "builtin": true }
            ] })
        );
        let commands = Response::Commands(vec![CommandInfo {
            name: "init".into(),
            description: "Study this project".into(),
            kind: "command".into(),
            source: "built-in".into(),
            builtin: true,
            changed: false,
        }]);
        assert_eq!(
            written(&commands),
            json!({ "commands": [{ "name": "init", "description": "Study this project", "kind": "command",
                                   "source": "built-in", "builtin": true }] })
        );
        let bare: CommandInfo = serde_json::from_value(json!({ "name": "x", "kind": "skill" })).unwrap();
        assert_eq!(bare.source, "", "an engine from before sources says nothing about it");
        assert_eq!(written(&Response::Text { text: "hello".into() }), json!({ "text": { "text": "hello" } }));
        let bare: SkillInfo = serde_json::from_value(json!({ "name": "x" })).unwrap();
        assert!(bare.enabled, "a skill is on unless it says otherwise");
    }

    #[test]
    fn settings_from_before_skills_still_read() {
        let old: Settings = serde_json::from_value(json!({ "failover": true })).unwrap();
        assert!(old.house_rules && old.disabled_skills.is_empty());
        let mut settings = Settings::default();
        settings.disabled_skills.insert("ship".into());
        settings.house_rules = false;
        let json = written(&settings);
        assert_eq!(json["disabled_skills"], json!(["ship"]));
        assert_eq!(json["house_rules"], false);
    }

    #[test]
    fn a_message_written_out_for_the_ai_keeps_its_shape() {
        let send = RunnerCommand::Send {
            text: "/debug it".into(),
            prompt: Some("Use the skill".into()),
            attachments: Vec::new(),
            note: None,
            lines: Vec::new(),
            by_octet: false,
            hold: false,
            wait_for_helpers: false,
            from_thread: None,
            from_title: None,
        };
        assert_eq!(written(&send), json!({ "send": { "text": "/debug it", "prompt": "Use the skill" } }));
        // An engine from before this says nothing about it.
        let old: RunnerCommand = serde_json::from_value(json!({ "send": { "text": "hi" } })).unwrap();
        assert!(matches!(old, RunnerCommand::Send { prompt: None, .. }));
        assert_eq!(written(&RunnerCommand::Compact), json!("compact"));

        let plain = QueuedMessage {
            id: 1,
            text: "hi".into(),
            prompt: None,
            attachments: Vec::new(),
            by_octet: false,
            queued_at: None,
            wait_for_helpers: false,
            from_thread: None,
            from_title: None,
        };
        assert_eq!(written(&plain), json!({ "id": 1, "text": "hi" }));
        let expanded = QueuedMessage {
            id: 2,
            text: "/debug it".into(),
            prompt: Some("Use the skill".into()),
            attachments: Vec::new(),
            by_octet: false,
            queued_at: None,
            wait_for_helpers: false,
            from_thread: None,
            from_title: None,
        };
        assert_eq!(written(&expanded), json!({ "id": 2, "text": "/debug it", "prompt": "Use the skill" }));
        let old: QueuedMessage = serde_json::from_value(json!({ "id": 3, "text": "old" })).unwrap();
        assert_eq!(old.prompt, None);
    }

    #[test]
    fn the_requests_for_finding_keeping_usage_and_old_chats_keep_their_shape() {
        let read = |value: Value| written(&serde_json::from_value::<Request>(value).unwrap());
        for request in [
            json!({ "search": { "query": "login bug", "include_archived": true } }),
            json!({ "pin": { "thread": "t1", "pinned": true } }),
            json!({ "export": { "thread": "t1" } }),
            json!({ "usage_history": { "days": 7 } }),
            json!({ "importable": { "source": "claude" } }),
            json!({ "importable": { "source": null } }),
            json!({ "import": { "source": "codex", "id": "0199-abc" } }),
        ] {
            assert_eq!(read(request.clone()), request);
        }
        // What may be left out.
        assert_eq!(
            read(json!({ "search": { "query": "x" } })),
            json!({ "search": { "query": "x", "include_archived": false } })
        );
        assert_eq!(read(json!({ "usage_history": {} })), json!({ "usage_history": { "days": 30 } }));
        assert_eq!(read(json!({ "importable": {} })), json!({ "importable": { "source": null } }));
    }

    #[test]
    fn the_answers_for_finding_usage_and_old_chats_keep_their_shape() {
        let hits = Response::SearchHits(vec![SearchHit {
            thread: "t1".into(),
            title: "Fix the login".into(),
            project_dir: "/work/app".into(),
            seq: Some(7),
            snippet: "…the login page is slow…".into(),
            ts: "2026-01-01T00:00:00Z".parse().unwrap(),
        }]);
        assert_eq!(
            written(&hits),
            json!({ "search_hits": [{
                "thread": "t1", "title": "Fix the login", "project_dir": "/work/app", "seq": 7,
                "snippet": "…the login page is slow…", "ts": "2026-01-01T00:00:00Z",
            }] })
        );
        let total = UsageTotal {
            provider: "claude".into(),
            model: "opus".into(),
            account: Some("a1".into()),
            turns: 2,
            input_tokens: 2400,
            output_tokens: 80,
            cost_usd: Some(0.002),
        };
        let history = Response::UsageHistory(UsageHistory {
            days: vec![UsageDay { date: "2026-01-01".into(), rows: vec![total.clone()] }],
            totals: vec![total],
        });
        let row = json!({
            "provider": "claude", "model": "opus", "account": "a1", "turns": 2,
            "input_tokens": 2400, "output_tokens": 80, "cost_usd": 0.002,
        });
        assert_eq!(
            written(&history),
            json!({ "usage_history": {
                "days": [{ "date": "2026-01-01", "rows": [row.clone()] }],
                "totals": [row],
            } })
        );
        let chats = Response::Importable(vec![ImportableChat {
            source: "claude".into(),
            id: "5f0c".into(),
            title: "Fix the login".into(),
            project_dir: Some("/work/app".into()),
            updated_at: "2026-01-01T00:00:00Z".parse().unwrap(),
            messages: 4,
        }]);
        assert_eq!(
            written(&chats),
            json!({ "importable": [{
                "source": "claude", "id": "5f0c", "title": "Fix the login", "project_dir": "/work/app",
                "updated_at": "2026-01-01T00:00:00Z", "messages": 4,
            }] })
        );
        // Only what every answer has is required.
        let bare: UsageTotal =
            serde_json::from_value(json!({ "provider": "codex", "model": "gpt" })).unwrap();
        assert_eq!((bare.account, bare.turns, bare.cost_usd), (None, 0, None));
        let bare: SearchHit = serde_json::from_value(json!({
            "thread": "t1", "title": "T", "project_dir": "/w", "snippet": "T", "ts": "2026-01-01T00:00:00Z",
        }))
        .unwrap();
        assert_eq!(bare.seq, None);
    }

    #[test]
    fn automations_and_the_unread_mark_keep_their_shape() {
        let read = |value: Value| written(&serde_json::from_value::<Request>(value).unwrap());
        let automation = json!({
            "id": "a1", "name": "Morning summary", "prompt": "/summary yesterday",
            "project_dir": "/work/app", "target": { "provider": "claude", "model": "opus" },
            "profile": null, "permission": "full_auto", "isolation": "copy",
            "schedule": { "kind": "daily", "hour": 9, "minute": 0, "days": [1, 2] },
            "enabled": true, "last_run": "2026-01-01T09:00:00Z", "last_thread": "t1",
            "next_run": "2026-01-02T09:00:00Z",
        });
        for request in [
            json!("automations"),
            json!({ "automation_put": { "automation": automation.clone() } }),
            json!({ "automation_remove": { "id": "a1" } }),
            json!({ "automation_run": { "id": "a1" } }),
            json!({ "mark_read": { "thread": "t1", "unread": true } }),
        ] {
            assert_eq!(read(request.clone()), request);
        }
        // What may be left out: a new automation as a window sends it.
        let new: Automation = serde_json::from_value(json!({
            "id": "", "name": "Tidy", "prompt": "Tidy up", "project_dir": "/work/app",
            "schedule": { "kind": "every", "minutes": 30 },
        }))
        .unwrap();
        assert_eq!(
            written(&new),
            json!({
                "id": "", "name": "Tidy", "prompt": "Tidy up", "project_dir": "/work/app",
                "target": null, "profile": null, "permission": null, "isolation": "auto",
                "schedule": { "kind": "every", "minutes": 30 }, "enabled": true,
                "last_run": null, "last_thread": null, "next_run": null,
            })
        );
        assert_eq!(
            read(json!({ "mark_read": { "thread": "t1" } })),
            json!({ "mark_read": { "thread": "t1", "unread": false } })
        );
        let every_day: Schedule =
            serde_json::from_value(json!({ "kind": "daily", "hour": 7, "minute": 30 })).unwrap();
        assert_eq!(every_day, Schedule::Daily { hour: 7, minute: 30, days: Vec::new() });

        assert_eq!(written(&Response::Automations(vec![new.clone()]))["automations"][0]["name"], "Tidy");
        assert_eq!(written(&Notification::Automations(Vec::new())), json!({ "automations": [] }));

        // Threads and settings from before automations still read.
        let meta: ThreadMeta = serde_json::from_value(json!({
            "id": "t1", "title": "Old", "project_dir": "/work/app",
            "target": { "provider": "claude", "model": "opus" },
            "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z",
        }))
        .unwrap();
        assert_eq!((meta.automation.clone(), meta.unread), (None, false));
        let json = written(&meta);
        assert_eq!((&json["automation"], &json["unread"]), (&Value::Null, &json!(false)));
        let old: Settings = serde_json::from_value(json!({ "failover": true })).unwrap();
        assert!(!old.start_with_computer);
        assert_eq!(written(&Settings::default())["start_with_computer"], false);
    }

    #[test]
    fn messages_with_files_keep_their_shape() {
        let read = |value: Value| written(&serde_json::from_value::<Request>(value).unwrap());
        for request in [
            json!({ "send": { "thread": "t1", "text": "look", "attachments": ["/work/shot.png"] } }),
            json!({ "steer": { "thread": "t1", "queue_id": null, "text": "and this",
                               "attachments": ["/work/notes.txt"] } }),
            // Without files, a message is what it always was.
            json!({ "send": { "thread": "t1", "text": "hi" } }),
            json!({ "steer": { "thread": "t1", "queue_id": 4, "text": null } }),
        ] {
            assert_eq!(read(request.clone()), request);
        }
        let shot = json!({ "path": "/work/shot.png", "name": "shot.png", "kind": "image" });
        let send = RunnerCommand::Send {
            text: "look".into(),
            prompt: None,
            attachments: vec![Attachment::of("/work/shot.png")],
            note: None,
            lines: Vec::new(),
            by_octet: false,
            hold: false,
            wait_for_helpers: false,
            from_thread: None,
            from_title: None,
        };
        assert_eq!(
            written(&send),
            json!({ "send": { "text": "look", "prompt": null, "attachments": [shot.clone()] } })
        );
        let steer = RunnerCommand::Steer {
            queue_id: None,
            text: Some("and this".into()),
            attachments: vec![Attachment::of("/work/shot.png")],
            from_thread: None,
            from_title: None,
        };
        assert_eq!(
            written(&steer),
            json!({ "steer": { "queue_id": null, "text": "and this", "attachments": [shot.clone()] } })
        );
        // An engine from before attachments says nothing about them.
        let old: RunnerCommand = serde_json::from_value(json!({ "steer": { "text": "x" } })).unwrap();
        assert!(matches!(old, RunnerCommand::Steer { attachments, .. } if attachments.is_empty()));
        let queued = QueuedMessage {
            id: 3,
            text: "look".into(),
            prompt: None,
            attachments: vec![Attachment::of("/work/shot.png")],
            by_octet: false,
            queued_at: None,
            wait_for_helpers: false,
            from_thread: None,
            from_title: None,
        };
        assert_eq!(written(&queued), json!({ "id": 3, "text": "look", "attachments": [shot] }));
    }

    #[test]
    fn tool_servers_keep_their_shape() {
        let read = |value: Value| written(&serde_json::from_value::<Request>(value).unwrap());
        for request in [
            json!({ "mcp_servers": { "project_dir": "/work/app" } }),
            json!({ "mcp_servers": { "project_dir": null } }),
            json!({ "mcp_test": { "name": "github", "project_dir": null } }),
        ] {
            assert_eq!(read(request.clone()), request);
        }
        assert_eq!(read(json!({ "mcp_servers": {} })), json!({ "mcp_servers": { "project_dir": null } }));
        assert_eq!(
            read(json!({ "mcp_test": { "name": "github" } })),
            json!({ "mcp_test": { "name": "github", "project_dir": null } })
        );
        let listed = Response::McpServers(vec![McpServerInfo {
            name: "github".into(),
            source: "user".into(),
            kind: "stdio".into(),
            summary: "npx -y server-github".into(),
            env_keys: vec!["GITHUB_TOKEN".into()],
            enabled: true,
            needs_trust: false,
            eager: false,
        }]);
        assert_eq!(
            written(&listed),
            json!({ "mcp_servers": [{
                "name": "github", "source": "user", "kind": "stdio", "summary": "npx -y server-github",
                "env_keys": ["GITHUB_TOKEN"], "enabled": true, "needs_trust": false,
            }] })
        );
        // Settings and runner settings from before tool servers still read.
        let old: Settings = serde_json::from_value(json!({ "failover": true })).unwrap();
        assert!(old.disabled_mcp_servers.is_empty() && old.trusted_mcp_projects.is_empty());
        let mut settings = Settings::default();
        settings.disabled_mcp_servers.insert("github".into());
        settings.trusted_mcp_projects.insert("/work/app".into());
        let json = written(&settings);
        assert_eq!(json["disabled_mcp_servers"], json!(["github"]));
        assert_eq!(json["trusted_mcp_projects"], json!(["/work/app"]));
        let config: RunnerConfig = serde_json::from_value(json!({
            "thread": "t1", "project_dir": "/work/app", "target": { "provider": "claude", "model": "opus" },
        }))
        .unwrap();
        assert!(config.disabled_mcp_servers.is_empty() && !config.mcp_trusted);
    }

    #[test]
    fn the_groundwork_for_other_devices_keeps_its_shape() {
        let read = |value: Value| written(&serde_json::from_value::<Request>(value).unwrap());
        for request in [
            json!({ "sign_in_start": { "provider": "claude", "label": "work", "device": true } }),
            json!({ "sign_in_code": { "id": "s1", "code": "abc#def" } }),
            json!({ "sign_in_cancel": { "id": "s1" } }),
        ] {
            assert_eq!(read(request.clone()), request);
        }
        assert_eq!(
            read(json!({ "sign_in_start": { "provider": "codex" } })),
            json!({ "sign_in_start": { "provider": "codex", "label": null, "device": false } })
        );

        // A request as every window sent it before, and one with a name.
        let old: UiFrame = serde_json::from_value(json!({ "id": 3, "req": "status" })).unwrap();
        assert_eq!(old.request_id, None);
        assert_eq!(written(&old), json!({ "id": 3, "req": "status" }));
        let named: UiFrame =
            serde_json::from_value(json!({ "id": 4, "req": "status", "request_id": "r-1" })).unwrap();
        assert_eq!(named.request_id.as_deref(), Some("r-1"));
        assert_eq!(written(&named), json!({ "id": 4, "req": "status", "request_id": "r-1" }));

        // An engine from before capabilities lists none.
        let old: Welcome =
            serde_json::from_value(json!({ "version": "1.1.0", "protocol": 1, "pid": 7 })).unwrap();
        assert!(old.capabilities.is_empty());
        let new = Welcome {
            version: "1.2.0".into(),
            protocol: 1,
            pid: 7,
            capabilities: CAPABILITIES.iter().map(|name| name.to_string()).collect(),
        };
        assert_eq!(
            written(&new)["capabilities"],
            json!([
                "terminals",
                "request_ids",
                "sign_in",
                "stay_on",
                "voice",
                "folders",
                "connect",
                "shared",
                "shared_secrets",
                "accounts_elsewhere",
                "projects",
                "attachments",
                "adopt",
                "services",
                "dictation",
                "browser",
                "browser_servers",
                "browser_kept",
                "browser_download",
                "guard",
                "carry_on",
                "written_texts",
                "step_changes",
                "queue_held",
                "queue_edit",
                "clear",
                "claude_keeps_memory",
                "codex_shared",
                "no_project",
                "sign_in_terminal",
                "pull_requests",
                "provider_updates",
                "thread_delete",
                "browser_more",
                "library_edit",
                "usage_check",
                "provider_install",
                "project_pages",
                "project_merge",
                "github_accounts",
                "project_servers",
                "secrets",
                "questions",
                "project_send",
                "self_update",
                "sign_in_again",
                "project_files",
                "thread_sign_in",
                "extra_dirs",
                "auto_compact",
                "side_question",
                "project_relocate",
                "draft_sync",
                "force_stop",
                "pr_extras",
                "port_forward",
                "alert_controls",
                "automation_extras",
                "synced_app_settings",
                "hard_queue",
                "promote_worktree",
                "pr_check_logs",
                "notify_user",
                "remote_delegate",
                "voice_cleanup",
                "computer_use",
                "tool_search",
                "wait_auto_continue"
            ])
        );

        let approve_remote = Request::DelegateRemoteApprove {
            thread: "t1".into(),
            machine_id: "mac-1".into(),
            machine_name: "Mac Studio".into(),
            summary: "Delegate test-writer to Mac Studio".into(),
            detail: "Machine: Mac Studio\nAgent: test-writer".into(),
        };
        assert_eq!((approve_remote.access(), approve_remote.repeat()), (Access::Here, Repeat::Unwritten));
        let approve_remote_back: Request = serde_json::from_value(written(&approve_remote)).unwrap();
        assert!(matches!(
            approve_remote_back,
            Request::DelegateRemoteApprove {
                ref thread,
                ref machine_id,
                ref machine_name,
                ref summary,
                ref detail,
            } if thread == "t1"
                && machine_id == "mac-1"
                && machine_name == "Mac Studio"
                && summary == "Delegate test-writer to Mac Studio"
                && detail == "Machine: Mac Studio\nAgent: test-writer"
        ));

        let register_remote = Request::RegisterRemoteHelper {
            thread: "t1".into(),
            helper: RemoteHelper {
                machine_id: "mac-1".into(),
                machine_name: "Mac Studio".into(),
                thread_id: "th-remote".into(),
                agent: Some("test-writer".into()),
                title: "test-writer: Run iOS tests".into(),
            },
        };
        assert_eq!((register_remote.access(), register_remote.repeat()), (Access::Here, Repeat::Unwritten));
        let register_remote_back: Request = serde_json::from_value(written(&register_remote)).unwrap();
        assert!(matches!(
            register_remote_back,
            Request::RegisterRemoteHelper { ref thread, ref helper }
                if thread == "t1"
                && helper.machine_id == "mac-1"
                && helper.machine_name == "Mac Studio"
                && helper.thread_id == "th-remote"
                && helper.agent.as_deref() == Some("test-writer")
                && helper.title == "test-writer: Run iOS tests"
        ));

        let notify = Request::NotifyUser {
            thread: "t1".into(),
            title: Some("Milestone".into()),
            text: "Tests pass.".into(),
            urgent: false,
        };
        assert_eq!((notify.access(), notify.repeat()), (Access::Here, Repeat::Unwritten));
        let notify_json = written(&notify);
        assert_eq!(
            notify_json,
            json!({ "notify_user": { "thread": "t1", "title": "Milestone", "text": "Tests pass." } })
        );
        let notify_back: Request = serde_json::from_value(notify_json).unwrap();
        assert!(matches!(
            notify_back,
            Request::NotifyUser { ref thread, ref title, ref text, urgent: false }
                if thread == "t1" && title.as_deref() == Some("Milestone") && text == "Tests pass."
        ));
        let notice_cmd = RunnerCommand::AgentNotice { title: "CI".into(), text: "Red".into(), urgent: true };
        assert_eq!(
            written(&notice_cmd),
            json!({ "agent_notice": { "title": "CI", "text": "Red", "urgent": true } })
        );
        let notice_back: RunnerCommand =
            serde_json::from_value(json!({ "agent_notice": { "title": "CI", "text": "Green" } })).unwrap();
        assert!(matches!(
            notice_back,
            RunnerCommand::AgentNotice { ref title, ref text, urgent: false }
                if title == "CI" && text == "Green"
        ));

        let pr_log = Request::PrCheckLog { thread: "t1".into(), run_id: 98765 };
        assert_eq!((pr_log.access(), pr_log.repeat()), (Access::Look, Repeat::Again));
        let pr_log_back: Request = serde_json::from_value(written(&pr_log)).unwrap();
        assert!(matches!(pr_log_back, Request::PrCheckLog { ref thread, run_id: 98765 } if thread == "t1"));

        let promote = Request::ThreadPromoteWorktree { thread: "t1".into() };
        assert_eq!((promote.access(), promote.repeat()), (Access::Act, Repeat::Engine));
        let promote_back: Request = serde_json::from_value(written(&promote)).unwrap();
        assert!(matches!(promote_back, Request::ThreadPromoteWorktree { ref thread } if thread == "t1"));

        let thread_mute = Request::ThreadMute { thread: "t1".into(), muted: true };
        assert_eq!((thread_mute.access(), thread_mute.repeat()), (Access::Act, Repeat::Again));
        let thread_mute_back: Request = serde_json::from_value(written(&thread_mute)).unwrap();
        assert!(matches!(
            thread_mute_back,
            Request::ThreadMute { ref thread, muted: true } if thread == "t1"
        ));
        let desktop_active = Request::DesktopActive {};
        assert_eq!((desktop_active.access(), desktop_active.repeat()), (Access::Here, Repeat::Again));
        let desktop_active_back: Request = serde_json::from_value(written(&desktop_active)).unwrap();
        assert!(matches!(desktop_active_back, Request::DesktopActive {}));
        let prefs = AlertPrefs::default();
        assert!(prefs.allows(AlertKind::Finished));
        assert!(prefs.allows(AlertKind::Approval));
        assert!(prefs.allows(AlertKind::Failed));
        assert!(prefs.allows(AlertKind::OutOfUsage));
        assert!(prefs.allows(AlertKind::Notice));
        assert!(prefs.quiet_at_desktop);
        let needs_you = AlertPrefs { finished: false, ..AlertPrefs::default() };
        assert!(!needs_you.allows(AlertKind::Notice));
        assert!(needs_you.allows(AlertKind::Approval));
        let old_alert: Notification = serde_json::from_value(json!({
            "alert": { "title": "Done", "text": "Ready" }
        }))
        .unwrap();
        assert!(matches!(old_alert, Notification::Alert { kind: None, quiet_phone: false, .. }));

        let port_open = Request::PortOpen { port: 5173 };
        assert_eq!((port_open.access(), port_open.repeat()), (Access::Act, Repeat::Engine));
        let port_open_back: Request = serde_json::from_value(written(&port_open)).unwrap();
        assert!(matches!(port_open_back, Request::PortOpen { port: 5173 }));
        let port_write = Request::PortWrite { tunnel: "pf-1".into(), data: "aGVsbG8=".into() };
        assert_eq!((port_write.access(), port_write.repeat()), (Access::Act, Repeat::Unwritten));
        let port_write_back: Request = serde_json::from_value(written(&port_write)).unwrap();
        assert!(matches!(
            port_write_back,
            Request::PortWrite { ref tunnel, ref data } if tunnel == "pf-1" && data == "aGVsbG8="
        ));
        let port_close = Request::PortClose { tunnel: "pf-1".into() };
        assert_eq!((port_close.access(), port_close.repeat()), (Access::Act, Repeat::Again));
        let port_opened = Response::PortOpened { tunnel: "pf-1".into() };
        assert_eq!(written(&port_opened), json!({ "port_opened": { "tunnel": "pf-1" } }));
        let port_data = Notification::PortData { tunnel: "pf-1".into(), data: "aGVsbG8=".into() };
        assert_eq!(written(&port_data), json!({ "port_data": { "tunnel": "pf-1", "data": "aGVsbG8=" } }));
        let port_closed = Notification::PortClosed { tunnel: "pf-1".into(), error: None };
        assert_eq!(written(&port_closed), json!({ "port_closed": { "tunnel": "pf-1" } }));

        let pr_details = Request::PullRequestDetails { thread: "t1".into() };
        assert_eq!((pr_details.access(), pr_details.repeat()), (Access::Look, Repeat::Again));
        let pr_details_back: Request = serde_json::from_value(written(&pr_details)).unwrap();
        assert!(matches!(pr_details_back, Request::PullRequestDetails { ref thread } if thread == "t1"));

        let pr_rerun = Request::PullRequestRerunFailed { thread: "t1".into(), run_ids: vec!["42".into()] };
        assert_eq!((pr_rerun.access(), pr_rerun.repeat()), (Access::Act, Repeat::Thread("t1")));
        let pr_rerun_back: Request = serde_json::from_value(written(&pr_rerun)).unwrap();
        assert!(matches!(
            pr_rerun_back,
            Request::PullRequestRerunFailed { ref thread, ref run_ids }
                if thread == "t1" && run_ids == &["42"]
        ));

        let force_stop = Request::ThreadForceStop { thread: "t1".into() };
        assert_eq!((force_stop.access(), force_stop.repeat()), (Access::Act, Repeat::Again));
        let force_stop_back: Request = serde_json::from_value(written(&force_stop)).unwrap();
        assert!(matches!(force_stop_back, Request::ThreadForceStop { ref thread } if thread == "t1"));
        let cmd_back: RunnerCommand = serde_json::from_value(written(&RunnerCommand::ForceStop)).unwrap();
        assert!(matches!(cmd_back, RunnerCommand::ForceStop));
        let silent = Notification::HelperSilent {
            parent: "p1".into(),
            child: "c1".into(),
            title: "worker".into(),
            silent_secs: 600,
            started: true,
        };
        let silent_back: Notification = serde_json::from_value(written(&silent)).unwrap();
        assert!(
            matches!(silent_back, Notification::HelperSilent { ref parent, ref child, ref title, silent_secs: 600, started: true }
                if parent == "p1" && child == "c1" && title == "worker")
        );

        let draft_ts = "2026-12-21T12:00:00Z".parse::<DateTime<Utc>>().unwrap();
        let set_draft =
            Request::ThreadDraftSet { thread: "t1".into(), text: "hello".into(), updated_at: draft_ts };
        assert_eq!((set_draft.access(), set_draft.repeat()), (Access::Act, Repeat::Again));
        let set_draft_back: Request = serde_json::from_value(written(&set_draft)).unwrap();
        assert!(
            matches!(set_draft_back, Request::ThreadDraftSet { ref thread, ref text, updated_at } if thread == "t1" && text == "hello" && updated_at == draft_ts)
        );
        let draft_resp = Response::ThreadDraft {
            thread: "t1".into(),
            draft: Some(ThreadDraft { text: "hello".into(), updated_at: draft_ts }),
        };
        assert_eq!(written(&draft_resp)["thread_draft"]["draft"]["text"], json!("hello"));
        let draft_note = Notification::ThreadDraft { thread: "t1".into(), draft: None };
        assert_eq!(written(&draft_note), json!({ "thread_draft": { "thread": "t1" } }));

        // The projects: listing looks; naming, pinning and removing act,
        // and are answered as the first when sent again.
        let list: Request = serde_json::from_value(json!({ "project_list": {} })).unwrap();
        assert_eq!(written(&list), json!({ "project_list": {} }));
        assert_eq!((list.access(), list.repeat()), (Access::Look, Repeat::Again));
        let set: Request = serde_json::from_value(json!({ "project_set": { "dir": "/work/site" } })).unwrap();
        assert!(matches!(&set, Request::ProjectSet { name: None, pinned: None, .. }));
        assert_eq!(written(&set), json!({ "project_set": { "dir": "/work/site" } }));
        assert_eq!((set.access(), set.repeat()), (Access::Act, Repeat::Engine));
        let named = Request::ProjectSet {
            dir: "/work/site".into(),
            name: Some("Site".into()),
            pinned: Some(true),
            check: None,
        };
        assert_eq!(
            written(&named),
            json!({ "project_set": { "dir": "/work/site", "name": "Site", "pinned": true } })
        );
        let unnamed: Request =
            serde_json::from_value(json!({ "project_set": { "dir": "/w", "name": "", "pinned": null } }))
                .unwrap();
        assert!(
            matches!(&unnamed, Request::ProjectSet { name: Some(name), pinned: None, .. } if name.is_empty())
        );
        let remove = Request::ProjectRemove { dir: "/work/site".into(), files: false };
        assert_eq!(written(&remove), json!({ "project_remove": { "dir": "/work/site" } }));
        assert_eq!((remove.access(), remove.repeat()), (Access::Act, Repeat::Engine));
        // With its files (capability `project_files`): an old message reads
        // as without, and `false` is never written.
        assert!(CAPABILITIES.contains(&"project_files"));
        let old: Request = serde_json::from_value(json!({ "project_remove": { "dir": "/w" } })).unwrap();
        assert!(matches!(&old, Request::ProjectRemove { dir, files: false } if dir == &PathBuf::from("/w")));
        let with_files = Request::ProjectRemove { dir: "/w".into(), files: true };
        assert_eq!(written(&with_files), json!({ "project_remove": { "dir": "/w", "files": true } }));
        assert_eq!((with_files.access(), with_files.repeat()), (Access::Act, Repeat::Engine));
        let removable = ProjectInfo { dir: "/w".into(), files_removable: true, ..ProjectInfo::default() };
        assert_eq!(
            written(&removable),
            json!({ "dir": "/w", "pinned": false, "exists": true, "files_removable": true })
        );
        let kept = Notification::ProjectFilesKept { dir: "/w".into(), error: "Held open.".into() };
        assert_eq!(
            written(&EngineFrame::Notify(kept)),
            json!({ "notify": { "project_files_kept": { "dir": "/w", "error": "Held open." } } })
        );
        assert_eq!(
            remove.access(),
            Request::ThreadDelete { thread: "t1".into(), worktree: true }.access(),
            "the same as deleting a thread"
        );
        let projects = vec![
            ProjectInfo {
                dir: "/work/site".into(),
                name: Some("Site".into()),
                pinned: true,
                exists: true,
                ..ProjectInfo::default()
            },
            ProjectInfo { dir: "/work/gone".into(), exists: false, ..ProjectInfo::default() },
        ];
        let listed = json!([
            { "dir": "/work/site", "name": "Site", "pinned": true, "exists": true },
            { "dir": "/work/gone", "pinned": false, "exists": false },
        ]);
        assert_eq!(written(&Response::Projects(projects.clone())), json!({ "projects": listed }));
        assert_eq!(
            written(&EngineFrame::Notify(Notification::Projects(projects))),
            json!({ "notify": { "projects": listed } })
        );
        // What is left out reads as a folder that is there and not pinned.
        let bare: ProjectInfo = serde_json::from_value(json!({ "dir": "/w" })).unwrap();
        assert_eq!(bare, ProjectInfo { dir: "/w".into(), ..ProjectInfo::default() });

        // A project's threads together (capability `project_merge`): the
        // look is a look; the rest act, as Merge and Push do.
        assert!(CAPABILITIES.contains(&"project_merge"));
        let work: Request = serde_json::from_value(json!({ "project_work": { "dir": "/w" } })).unwrap();
        assert_eq!(written(&work), json!({ "project_work": { "dir": "/w" } }));
        assert_eq!((work.access(), work.repeat()), (Access::Look, Repeat::Again));
        let update: Request = serde_json::from_value(json!({ "thread_update": { "thread": "t1" } })).unwrap();
        assert!(matches!(&update, Request::ThreadUpdate { leave_open: false, .. }));
        assert_eq!(written(&update), json!({ "thread_update": { "thread": "t1", "leave_open": false } }));
        let undo = Request::ThreadUpdateUndo { thread: "t1".into() };
        assert_eq!(written(&undo), json!({ "thread_update_undo": { "thread": "t1" } }));
        for one in [&update, &undo] {
            assert_eq!((one.access(), one.repeat()), (Access::Act, Repeat::Thread("t1")));
        }
        let all: Request = serde_json::from_value(json!({ "project_merge_all": { "dir": "/w" } })).unwrap();
        assert!(matches!(&all, Request::ProjectMergeAll { threads: None, .. }));
        assert_eq!(written(&all), json!({ "project_merge_all": { "dir": "/w" } }));
        let some =
            Request::ProjectMergeAll { dir: "/w".into(), threads: Some(vec!["t2".into(), "t1".into()]) };
        assert_eq!(written(&some), json!({ "project_merge_all": { "dir": "/w", "threads": ["t2", "t1"] } }));
        let push = Request::ProjectPush { dir: "/w".into() };
        assert_eq!(written(&push), json!({ "project_push": { "dir": "/w" } }));
        for one in [&all, &push] {
            assert_eq!((one.access(), one.repeat()), (Access::Act, Repeat::Engine));
        }
        let checked = Request::ProjectSet {
            dir: "/w".into(),
            name: None,
            pinned: None,
            check: Some("cargo test".into()),
        };
        assert_eq!(written(&checked), json!({ "project_set": { "dir": "/w", "check": "cargo test" } }));
        let with_check: ProjectInfo =
            serde_json::from_value(json!({ "dir": "/w", "check": "npm test" })).unwrap();
        assert_eq!(with_check.check.as_deref(), Some("npm test"));
        let seen = ProjectWork {
            branch: Some("main".into()),
            uncommitted: 1,
            to_push: Some(2),
            remote: Some("origin".into()),
            to_pull: None,
            threads: vec![ThreadWork {
                thread: "t1".into(),
                branch: "octet/fix-1".into(),
                ahead: 1,
                behind: 2,
                uncommitted: false,
                clashes: Some(vec!["a.rs".into()]),
                combining: None,
                working: false,
                put_away: false,
                merged: false,
            }],
        };
        let seen_json = json!({
            "branch": "main", "uncommitted": 1, "to_push": 2, "remote": "origin",
            "threads": [{
                "thread": "t1", "branch": "octet/fix-1", "ahead": 1, "behind": 2, "uncommitted": false,
                "clashes": ["a.rs"], "combining": null, "working": false, "put_away": false, "merged": false
            }]
        });
        assert_eq!(written(&Response::ProjectWork(seen.clone())), json!({ "project_work": seen_json }));
        assert_eq!(
            written(&EngineFrame::Notify(Notification::ProjectWork { dir: "/w".into(), work: seen.clone() })),
            json!({ "notify": { "project_work": { "dir": "/w", "work": seen_json } } })
        );
        let thin: ThreadWork = serde_json::from_value(json!({ "thread": "t1", "branch": "b" })).unwrap();
        assert_eq!((thin.clashes, thin.combining, thin.ahead, thin.merged), (None, None, 0, false));
        assert_eq!(
            written(&Response::Clash { files: vec!["a.rs".into()] }),
            json!({ "clash": { "files": ["a.rs"] } })
        );
        let merged = MergedAll {
            merged: vec!["t1".into()],
            skipped: vec![MergeSkipped { thread: "t3".into(), why: "is still working".into() }],
            stopped: Some(MergeStopped { thread: "t2".into(), files: vec!["a.rs".into()], why: "x".into() }),
            left: vec!["t4".into()],
            check: None,
        };
        assert_eq!(
            written(&Response::MergedAll(merged)),
            json!({ "merged_all": {
                "merged": ["t1"],
                "skipped": [{ "thread": "t3", "why": "is still working" }],
                "stopped": { "thread": "t2", "files": ["a.rs"], "why": "x" },
                "left": ["t4"],
                "check": null
            } })
        );

        // Deleting a thread: `worktree` may be left out; a device that may
        // do everything may delete (as it may archive), and the answer is
        // kept for the engine, not with the thread that goes.
        let delete: Request = serde_json::from_value(json!({ "thread_delete": { "thread": "t1" } })).unwrap();
        assert_eq!(written(&delete), json!({ "thread_delete": { "thread": "t1", "worktree": false } }));
        assert_eq!((delete.access(), delete.repeat()), (Access::Act, Repeat::Engine));
        let with_copy = Request::ThreadDelete { thread: "t1".into(), worktree: true };
        assert_eq!(written(&with_copy), json!({ "thread_delete": { "thread": "t1", "worktree": true } }));
        assert_eq!(
            Request::Archive { thread: "t1".into(), archived: true }.access(),
            delete.access(),
            "the same as archiving"
        );
        let look = Request::ThreadDeleteLook { thread: "t1".into() };
        assert_eq!(written(&look), json!({ "thread_delete_look": { "thread": "t1" } }));
        assert_eq!((look.access(), look.repeat()), (Access::Look, Repeat::Again));
        assert_eq!(
            written(&Response::ThreadDeleteLook { files: 3, worktree_alone: true }),
            json!({ "thread_delete_look": { "files": 3, "worktree_alone": true } })
        );
        let bare: Response = serde_json::from_value(json!({ "thread_delete_look": {} })).unwrap();
        assert!(matches!(bare, Response::ThreadDeleteLook { files: 0, worktree_alone: false }));
        let gone = Notification::ThreadDeleted { thread: "t1".into() };
        assert_eq!(written(&gone), json!({ "thread_deleted": { "thread": "t1" } }));
        assert_eq!(
            written(&EngineFrame::Notify(gone)),
            json!({ "notify": { "thread_deleted": { "thread": "t1" } } })
        );

        let step = Response::SignIn(SignInStep {
            id: "s1".into(),
            provider: "claude".into(),
            address: Some("https://vendor.example/sign-in".into()),
            local_address: None,
            opened: true,
            wants_code: true,
            show_code: None,
            ends_with_code: false,
            why_code: None,
        });
        assert_eq!(
            written(&step),
            json!({ "sign_in": {
                "id": "s1", "provider": "claude", "address": "https://vendor.example/sign-in",
                "local_address": null, "opened": true, "wants_code": true, "show_code": null,
                "ends_with_code": false,
            } })
        );
        let bare: SignInStep = serde_json::from_value(json!({ "id": "s1", "provider": "codex" })).unwrap();
        assert_eq!((bare.address, bare.opened, bare.wants_code, bare.show_code), (None, false, false, None));
        assert!(!bare.ends_with_code, "a step from an engine before it");

        // A program's own sign-in in a terminal of no thread's, and how it ended.
        assert_eq!(
            written(
                &serde_json::from_value::<Request>(json!({ "sign_in_terminal": { "provider": "cursor" } }))
                    .unwrap()
            ),
            json!({ "sign_in_terminal": { "provider": "cursor", "cols": 80, "rows": 24 } })
        );
        let terminal = Request::SignInTerminal { provider: "cursor".into(), cols: 80, rows: 24 };
        // Only at the computer itself, and done once, never written down.
        assert_eq!((terminal.access(), terminal.repeat()), (Access::Here, Repeat::Unwritten));
        let ended = Notification::TerminalEnded { id: "t1".into(), code: Some(0) };
        assert_eq!(written(&ended), json!({ "terminal_ended": { "id": "t1", "code": 0 } }));
        let unknown: Notification =
            serde_json::from_value(json!({ "terminal_ended": { "id": "t1" } })).unwrap();
        assert!(matches!(unknown, Notification::TerminalEnded { code: None, .. }));

        // The branches and pull requests of threads: `fresh` may be left out,
        // a device that may only look may ask, and asking twice is asking.
        let asked: Request =
            serde_json::from_value(json!({ "pull_requests": { "threads": ["t1", "t2"] } })).unwrap();
        assert_eq!(written(&asked), json!({ "pull_requests": { "threads": ["t1", "t2"], "fresh": false } }));
        assert_eq!((asked.access(), asked.repeat()), (Access::Look, Repeat::Again));
        let found = ThreadGit {
            thread: "t1".into(),
            branch: Some("octet/fix-it".into()),
            pull_request: Some(PullRequestInfo {
                number: 12,
                url: "https://github.com/me/app/pull/12".into(),
                title: "Fix it".into(),
                state: PullRequestState::Draft,
            }),
        };
        assert_eq!(
            written(&Response::PullRequests { found: vec![found.clone()] }),
            json!({ "pull_requests": { "found": [{
                "thread": "t1", "branch": "octet/fix-it",
                "pull_request": { "number": 12, "url": "https://github.com/me/app/pull/12",
                                  "title": "Fix it", "state": "draft" },
            }] } })
        );
        assert_eq!(
            written(&Notification::ThreadGit(ThreadGit { thread: "t2".into(), ..Default::default() })),
            json!({ "thread_git": { "thread": "t2", "branch": null, "pull_request": null } })
        );
        // Every state as it is written, and one a later build may add.
        for (state, word) in [
            (PullRequestState::Open, "open"),
            (PullRequestState::Draft, "draft"),
            (PullRequestState::Merged, "merged"),
            (PullRequestState::Closed, "closed"),
        ] {
            assert_eq!(written(&state), json!(word));
            assert_eq!(serde_json::from_value::<PullRequestState>(json!(word)).unwrap(), state);
        }
        assert_eq!(
            serde_json::from_value::<PullRequestState>(json!("queued")).unwrap(),
            PullRequestState::Other
        );
        let bare: ThreadGit = serde_json::from_value(json!({ "thread": "t3" })).unwrap();
        assert_eq!(bare, ThreadGit { thread: "t3".into(), ..Default::default() });

        // The programs' versions: `fresh` may be left out, a device that may
        // only look may ask, and asking twice is asking. Updating one is for
        // a device that may do everything (it was for the computer itself
        // before `provider_install`), and asked twice it is one update.
        let asked: Request = serde_json::from_value(json!({ "provider_versions": {} })).unwrap();
        assert_eq!(written(&asked), json!({ "provider_versions": { "fresh": false } }));
        assert_eq!((asked.access(), asked.repeat()), (Access::Look, Repeat::Again));
        let update = Request::ProviderUpdate { provider: "claude".into() };
        assert_eq!(written(&update), json!({ "provider_update": { "provider": "claude" } }));
        assert_eq!((update.access(), update.repeat()), (Access::Act, Repeat::Engine));
        // Installing one: only its name is sent; the same class as updating,
        // and asked twice it is one install. Stopping twice stops once.
        let install = Request::ProviderInstall { provider: "codex".into() };
        assert_eq!(written(&install), json!({ "provider_install": { "provider": "codex" } }));
        assert_eq!((install.access(), install.repeat()), (Access::Act, Repeat::Engine));
        let cancel = Request::ProviderInstallCancel { provider: "codex".into() };
        assert_eq!(written(&cancel), json!({ "provider_install_cancel": { "provider": "codex" } }));
        assert_eq!((cancel.access(), cancel.repeat()), (Access::Act, Repeat::Again));
        // A program that is not installed: its maker's installer, or a page.
        let missing = ProviderVersion {
            provider: "codex".into(),
            install: Some(InstallWay {
                command: "curl -fsSL https://chatgpt.com/codex/install.sh | sh".into(),
                from: "https://chatgpt.com/codex/install.sh".into(),
                lands: "~/.local/bin".into(),
                changes: Some("It adds ~/.local/bin to PATH in your shell's profile.".into()),
            }),
            ..Default::default()
        };
        assert!(missing.missing() && !missing.behind());
        assert_eq!(
            written(&Response::ProviderVersions { found: vec![missing.clone()] }),
            json!({ "provider_versions": { "found": [{
                "provider": "codex", "installed": null, "newest": null, "update": null,
                "busy": false, "checked_at": null,
                "install": { "command": "curl -fsSL https://chatgpt.com/codex/install.sh | sh",
                             "from": "https://chatgpt.com/codex/install.sh",
                             "lands": "~/.local/bin",
                             "changes": "It adds ~/.local/bin to PATH in your shell's profile." },
            }] } })
        );
        let quiet = InstallWay { changes: None, ..missing.install.clone().unwrap() };
        assert!(written(&quiet).get("changes").is_none(), "left out when it changes nothing else");
        let linked = ProviderVersion {
            provider: "cursor".into(),
            page: Some("https://cursor.com/docs/cli/installation".into()),
            ..Default::default()
        };
        assert!(linked.missing());
        assert_eq!(
            written(&Notification::ProviderVersion(linked.clone())),
            json!({ "provider_version": {
                "provider": "cursor", "installed": null, "newest": null, "update": null,
                "busy": false, "checked_at": null, "page": "https://cursor.com/docs/cli/installation",
            } })
        );
        // An entry from an engine before it: installed, maybe without a version.
        let before: ProviderVersion =
            serde_json::from_value(json!({ "provider": "antigravity", "installed": null })).unwrap();
        assert!(!before.missing() && before.install.is_none() && before.page.is_none());
        assert_eq!(serde_json::from_value::<ProviderVersion>(written(&missing)).unwrap(), missing);
        let at = DateTime::parse_from_rfc3339("2026-11-26T10:00:00Z").unwrap().with_timezone(&Utc);
        let found = ProviderVersion {
            provider: "claude".into(),
            installed: Some("2.1.326".into()),
            newest: Some("2.1.400".into()),
            update: Some(UpdateWay { command: "claude update".into(), kind: "native".into() }),
            busy: false,
            checked_at: Some(at),
            in_use: None,
            idle_threads: 0,
            install: None,
            page: None,
        };
        assert!(found.behind() && !found.missing());
        assert_eq!(
            written(&Response::ProviderVersions { found: vec![found.clone()] }),
            json!({ "provider_versions": { "found": [{
                "provider": "claude", "installed": "2.1.326", "newest": "2.1.400",
                "update": { "command": "claude update", "kind": "native" },
                "busy": false, "checked_at": "2026-11-26T10:00:00Z",
            }] } })
        );
        let bare: ProviderVersion = serde_json::from_value(json!({ "provider": "codex" })).unwrap();
        assert_eq!(bare, ProviderVersion { provider: "codex".into(), ..Default::default() });
        assert!(!bare.behind());
        let in_use =
            ProviderVersion { in_use: Some("Claude Code is working in a thread.".into()), ..found.clone() };
        assert_eq!(
            written(&Notification::ProviderVersion(in_use))["provider_version"]["in_use"],
            json!("Claude Code is working in a thread.")
        );
        // Idle threads to put to rest first: said only when there are some.
        let idle = ProviderVersion { idle_threads: 2, ..found };
        assert_eq!(
            written(&Notification::ProviderVersion(idle))["provider_version"]["idle_threads"],
            json!(2)
        );
        let progress = ProviderUpdateProgress {
            provider: "claude".into(),
            lines: vec!["Checking for updates".into()],
            end: None,
        };
        assert_eq!(
            written(&Notification::ProviderUpdate(progress)),
            json!({ "provider_update": { "provider": "claude", "lines": ["Checking for updates"] } })
        );
        let ended = ProviderUpdateProgress {
            provider: "claude".into(),
            lines: vec![],
            end: Some(ProviderUpdateEnd {
                ok: true,
                version: Some("2.1.400".into()),
                text: "Updated to 2.1.400.".into(),
            }),
        };
        assert_eq!(
            written(&Notification::ProviderUpdate(ended))["provider_update"]["end"],
            json!({ "ok": true, "version": "2.1.400", "text": "Updated to 2.1.400." })
        );
        // On unless switched off, shared across Connect devices.
        let old: Settings = serde_json::from_value(json!({})).unwrap();
        assert!(old.provider_updates);
        assert!(crate::shared::SETTINGS.contains(&"provider_updates"));

        let done = Notification::SignInDone {
            id: "s1".into(),
            provider: "codex".into(),
            account: None,
            error: Some("It was not finished in time.".into()),
            note: None,
        };
        assert_eq!(
            written(&done),
            json!({ "sign_in_done": {
                "id": "s1", "provider": "codex", "account": null, "error": "It was not finished in time.",
            } })
        );

        let said = Notification::SignInSaid {
            id: "s1".into(),
            provider: "claude".into(),
            text: "That doesn't look like the full code.".into(),
        };
        assert_eq!(
            written(&said),
            json!({ "sign_in_said": {
                "id": "s1", "provider": "claude", "text": "That doesn't look like the full code.",
            } })
        );

        // Settings from before the switch that keeps the engine up.
        let old: Settings = serde_json::from_value(json!({ "failover": true })).unwrap();
        assert!(!old.stay_on);
        assert_eq!(written(&Settings::default())["stay_on"], false);

        // Settings from before the guard: it is on.
        assert!(old.guard);
        assert_eq!(written(&Settings::default())["guard"], true);
        let off: Settings = serde_json::from_value(json!({ "guard": false })).unwrap();
        assert!(!off.guard);
        assert_eq!(written(&off)["guard"], false);

        // Settings from before carrying on by itself: it waits, a day at most.
        assert!(old.wait_for_reset);
        assert_eq!(old.longest_wait, LongestWait::OneDay);
        assert_eq!(written(&Settings::default())["wait_for_reset"], true);
        assert_eq!(written(&Settings::default())["longest_wait"], "one_day");
        let set: Settings =
            serde_json::from_value(json!({ "wait_for_reset": false, "longest_wait": "six_hours" })).unwrap();
        assert!(!set.wait_for_reset);
        assert_eq!(set.longest_wait.duration(), Some(chrono::Duration::hours(6)));
        assert_eq!(LongestWait::NoLimit.duration(), None);
        assert_eq!(written(&LongestWait::NoLimit), "no_limit");

        // Settings from before written names: they are on.
        assert!(old.written_names);
        assert_eq!(written(&Settings::default())["written_names"], true);
        let off: Settings = serde_json::from_value(json!({ "written_names": false })).unwrap();
        assert!(!off.written_names);

        // Settings from before Claude Code kept its own memory at a point: off.
        assert!(!old.claude_keeps_memory);
        assert_eq!(written(&Settings::default())["claude_keeps_memory"], false);
        let on: Settings = serde_json::from_value(json!({ "claude_keeps_memory": true })).unwrap();
        assert!(on.claude_keeps_memory);
        assert!(crate::shared::SETTINGS.contains(&"claude_keeps_memory"));

        // Settings from before the Codex accounts shared their conversations: on.
        assert!(old.codex_shared);
        assert_eq!(written(&Settings::default())["codex_shared"], true);
        let off: Settings = serde_json::from_value(json!({ "codex_shared": false })).unwrap();
        assert!(!off.codex_shared);
        assert!(crate::shared::SETTINGS.contains(&"codex_shared"));

        // Settings from before dictation: nothing is set up.
        assert_eq!(old.voice, Voice::default());
        assert_eq!(written(&Settings::default())["voice"], json!({ "words": [] }));
        let voice = Voice {
            model: Some("parakeet-ultra".into()),
            language: Some("sv".into()),
            words: vec!["Octet".into(), "Codex".into()],
        };
        let new = Settings { voice: voice.clone(), ..Settings::default() };
        assert_eq!(
            written(&new)["voice"],
            json!({ "model": "parakeet-ultra", "language": "sv", "words": ["Octet", "Codex"] })
        );
        let back: Settings = serde_json::from_value(written(&new)).unwrap();
        assert_eq!(back.voice, voice);
        // A window that names only some of it.
        let some: Settings =
            serde_json::from_value(json!({ "voice": { "model": "parakeet-ultra" } })).unwrap();
        assert_eq!(some.voice, Voice { model: Some("parakeet-ultra".into()), language: None, words: vec![] });
    }

    #[test]
    fn what_another_device_may_do_is_decided_for_each_request() {
        let request = |value: Value| serde_json::from_value::<Request>(value).unwrap();
        for look in [
            json!({ "thread_list": {} }),
            json!({ "thread_subscribe": { "thread": "t1" } }),
            json!("status"),
            json!("settings"),
            json!({ "diff": { "thread": "t1" } }),
            json!({ "terminal_attach": { "id": "x" } }),
            json!({ "mark_read": { "thread": "t1" } }),
            json!({ "mcp_servers": {} }),
            json!({ "browser_tabs": { "thread": "t1" } }),
            json!({ "browser_attach": { "thread": "t1", "tab": "t1", "width": 800, "height": 600 } }),
            json!({ "browser_ack": { "thread": "t1", "tab": "t1", "seq": 3 } }),
            json!({ "browser_detach": { "thread": "t1", "tab": "t1" } }),
        ] {
            assert_eq!(request(look.clone()).access(), Access::Look, "{look}");
        }
        for act in [
            json!({ "thread_create": { "project_dir": "/w" } }),
            json!({ "send": { "thread": "t1", "text": "hi" } }),
            json!({ "interrupt": { "thread": "t1" } }),
            json!({ "approve": { "thread": "t1", "approval_id": "a", "decision": "allow" } }),
            json!({ "set_settings": { "settings": {} } }),
            json!({ "mcp_test": { "name": "notes" } }),
            json!({ "terminal_input": { "id": "x", "text": "ls" } }),
            json!({ "terminal_resize": { "id": "x", "cols": 80, "rows": 24 } }),
            json!({ "terminal_close": { "id": "x" } }),
            json!({ "sign_in_start": { "provider": "claude" } }),
            json!({ "sign_in_cancel": { "id": "s1" } }),
            json!({ "account_remove": { "account": "a" } }),
            json!({ "folders": {} }),
            json!({ "browser_open": { "thread": "t1", "port": 3000 } }),
            json!({ "browser_input": { "thread": "t1", "tab": "t1", "input": { "text": { "text": "hi" } } } }),
            json!({ "browser_control": { "thread": "t1", "take": true } }),
            json!({ "browser_control": { "thread": "t1", "take": false } }),
            json!({ "browser_go": { "thread": "t1", "tab": "t1", "go": { "back": {} } } }),
            json!({ "browser_close": { "thread": "t1", "tab": "t1" } }),
            json!({ "browser_set": { "thread": "t1", "dark": true } }),
            json!({ "browser_dialog": { "thread": "t1", "tab": "t1", "accept": true } }),
        ] {
            assert_eq!(request(act.clone()).access(), Access::Act, "{act}");
        }
        for here in [
            json!({ "quit": {} }),
            json!({ "shutdown": {} }),
            json!({ "account_add": { "provider": "claude", "kind": "subscription", "label": "x" } }),
        ] {
            assert_eq!(request(here.clone()).access(), Access::Here, "{here}");
        }
    }

    #[test]
    fn versions_are_compared_number_by_number() {
        assert!(newer_version("2.1.400", "2.1.99"));
        assert!(newer_version("0.170.0", "0.169.0"));
        assert!(newer_version("2.2", "2.1.9"));
        assert!(newer_version("v1.0.1", "1.0.0"));
        assert!(newer_version("1.0.0", "1.0.0-beta.2"));
        assert!(!newer_version("1.0.0-beta.2", "1.0.0"));
        assert!(!newer_version("2.1.332", "2.1.332"));
        assert!(!newer_version("2.1.0", "2.1"));
        assert!(!newer_version("2.1.99", "2.1.400"));
        assert!(!newer_version("latest", "1.0.0"));
        assert!(!newer_version("1.0.0", ""));
    }

    #[test]
    fn a_thread_without_a_project_folder_keeps_its_shape() {
        assert!(CAPABILITIES.contains(&"no_project"));
        // Asked for with an empty folder.
        let asked: Request =
            serde_json::from_value(json!({ "thread_create": { "project_dir": "" } })).unwrap();
        let Request::ThreadCreate { project_dir, .. } = asked else { panic!("{asked:?}") };
        assert!(project_dir.as_os_str().is_empty());
        // Said only when true; a thread from before reads as one with a project.
        let meta = json!({
            "id": "t1", "title": "Hi", "project_dir": "/home/me/.octet/chats/t1",
            "target": { "provider": "claude", "model": "opus" },
            "created_at": "2026-11-25T10:00:00Z", "updated_at": "2026-11-25T10:00:00Z"
        });
        let before: ThreadMeta = serde_json::from_value(meta.clone()).unwrap();
        assert!(!before.no_project);
        assert!(serde_json::to_value(&before).unwrap().get("no_project").is_none());
        let mut with = meta;
        with["no_project"] = json!(true);
        let own: ThreadMeta = serde_json::from_value(with).unwrap();
        assert!(own.no_project);
        assert_eq!(serde_json::to_value(&own).unwrap()["no_project"], json!(true));
        // Likewise an open question with choices (capability `questions`):
        // said only while one is open; a meta from before has none.
        assert!(!before.asks_question);
        assert!(serde_json::to_value(&before).unwrap().get("asks_question").is_none());
        let asking = ThreadMeta { asks_question: true, ..before };
        assert_eq!(serde_json::to_value(&asking).unwrap()["asks_question"], json!(true));
    }

    #[test]
    fn steps_the_held_queue_and_a_new_conversation_keep_their_shape() {
        for name in ["step_changes", "queue_held", "queue_edit", "clear"] {
            assert!(CAPABILITIES.contains(&name), "{name}");
        }
        let read = |value: Value| serde_json::from_value::<Request>(value).unwrap();

        // One step, a run of steps, and the whole thread as always.
        for asked in [
            json!({ "diff": { "thread": "t1", "from": 4, "to": 4 } }),
            json!({ "diff": { "thread": "t1", "from": 4 } }),
            json!({ "diff": { "thread": "t1", "to": 9 } }),
            json!({ "diff": { "thread": "t1" } }),
        ] {
            let request = read(asked.clone());
            assert_eq!(written(&request), asked);
            assert_eq!(request.repeat(), Repeat::Again);
            assert_eq!(request.access(), Access::Look);
        }
        let step = Request::Diff { thread: "t1".into(), from: Some(4), to: Some(4) };
        assert!(matches!(step, Request::Diff { from: Some(4), to: Some(4), .. }));

        let view = DiffView {
            work_dir: "/w".into(),
            steps: vec![DiffStep {
                seq: 4,
                number: 1,
                text: "Fix the login page".into(),
                ts: "2026-01-01T00:00:00Z".parse().unwrap(),
                changed: true,
            }],
            from: Some(4),
            to: Some(4),
            ..DiffView::default()
        };
        assert_eq!(
            written(&view),
            json!({
                "files": [], "patch": "", "truncated": false, "work_dir": "/w",
                "branch": null, "base": null, "uncommitted": false,
                "steps": [{ "seq": 4, "number": 1, "text": "Fix the login page",
                            "ts": "2026-01-01T00:00:00Z", "changed": true }],
                "from": 4, "to": 4,
            })
        );
        let none = DiffView { no_steps: Some("Not recorded.".into()), ..DiffView::default() };
        assert_eq!(written(&none)["no_steps"], "Not recorded.");
        assert!(written(&DiffView::default()).get("steps").is_none());

        // The queue: let it go on, change one message; both need a device
        // that may act, as taking one out does.
        for asked in [
            json!({ "resume_queue": { "thread": "t1" } }),
            json!({ "edit_queued": { "thread": "t1", "queue_id": 2, "text": "Use the blue one" } }),
            json!({ "clear": { "thread": "t1" } }),
        ] {
            let request = read(asked.clone());
            assert_eq!(written(&request), asked);
            assert_eq!(request.repeat(), Repeat::Thread("t1"), "{asked}");
            assert_eq!(request.access(), Access::Act, "{asked}");
        }

        // A snapshot from before this reads as not held.
        let snapshot: ThreadSnapshot = serde_json::from_value(json!({
            "meta": {
                "id": "t1", "title": "Old", "project_dir": "/work/app",
                "target": { "provider": "claude", "model": "opus" },
                "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z",
            },
        }))
        .unwrap();
        assert!(!snapshot.queue_held);
        assert_eq!(written(&snapshot)["queue_held"], false);
        let held = ThreadSnapshot { queue_held: true, ..snapshot };
        assert_eq!(written(&held)["queue_held"], true);

        let state = RunnerState {
            status: ThreadStatus::Idle,
            queue: Vec::new(),
            sessions: BTreeMap::new(),
            usage: None,
            reset_sessions: false,
            queue_held: true,
            questions: Vec::new(),
            background: false,
            compacting_since: None,
        };
        assert_eq!(written(&state)["queue_held"], true);
        let old: RunnerState = serde_json::from_value(json!({ "status": "idle" })).unwrap();
        assert!(!old.queue_held);

        for (command, shape) in [
            (RunnerCommand::ResumeQueue, json!("resume_queue")),
            (RunnerCommand::Clear, json!("clear")),
            (
                RunnerCommand::EditQueued { queue_id: 2, text: "x".into(), prompt: None },
                json!({ "edit_queued": { "queue_id": 2, "text": "x", "prompt": null } }),
            ),
        ] {
            assert_eq!(written(&command), shape);
        }
    }

    #[test]
    fn a_suggestion_keeps_its_shape() {
        assert!(CAPABILITIES.contains(&"written_texts"));
        let asked: Request =
            serde_json::from_value(json!({ "propose": { "thread": "t1", "what": "pull_request" } })).unwrap();
        assert!(matches!(&asked, Request::Propose { thread, what: Proposal::PullRequest } if thread == "t1"));
        assert_eq!(asked.repeat(), Repeat::Again);
        assert_eq!(asked.access(), Access::Act);
        assert_eq!(
            written(&Request::Propose { thread: "t1".into(), what: Proposal::Commit }),
            json!({ "propose": { "thread": "t1", "what": "commit" } })
        );
        assert_eq!(
            written(&Response::Proposed { title: "Fix the login page".into(), body: String::new() }),
            json!({ "proposed": { "title": "Fix the login page", "body": "" } })
        );
        let none: Response = serde_json::from_value(json!({ "proposed": { "title": "" } })).unwrap();
        assert!(matches!(none, Response::Proposed { title, body } if title.is_empty() && body.is_empty()));
    }

    #[test]
    fn folders_and_what_connect_may_do_keep_their_shape() {
        let read = |value: Value| written(&serde_json::from_value::<Request>(value).unwrap());
        assert_eq!(read(json!({ "folders": {} })), json!({ "folders": { "path": null } }));
        assert_eq!(read(json!({ "folders": { "path": "/srv" } })), json!({ "folders": { "path": "/srv" } }));
        assert_eq!(
            serde_json::from_value::<Request>(json!({ "folders": {} })).unwrap().repeat(),
            Repeat::Again
        );
        let list = Response::Folders(FolderList {
            path: "/home/leo/projects".into(),
            parent: Some("/home/leo".into()),
            roots: vec!["/".into()],
            folders: vec![FolderEntry { name: "octet".into(), git: true }],
        });
        assert_eq!(
            written(&list),
            json!({ "folders": {
                "path": "/home/leo/projects", "parent": "/home/leo", "roots": ["/"],
                "folders": [{ "name": "octet", "git": true }],
            } })
        );
        let bare: FolderList = serde_json::from_value(json!({ "path": "/" })).unwrap();
        assert_eq!((bare.parent, bare.roots.len(), bare.folders.len()), (None, 0, 0));

        // Settings from before Connect: everything, as if at the computer.
        let old: Settings = serde_json::from_value(json!({ "failover": true, "stay_on": true })).unwrap();
        assert_eq!(old.connect, ConnectAccess::Everything);
        assert_eq!(written(&Settings::default())["connect"], "everything");
        for (text, access) in [
            ("everything", ConnectAccess::Everything),
            ("look", ConnectAccess::Look),
            ("copy", ConnectAccess::Copy),
        ] {
            let read: Settings = serde_json::from_value(json!({ "connect": text })).unwrap();
            assert_eq!(read.connect, access);
            assert_eq!(written(&read)["connect"], text);
        }
        assert!(CAPABILITIES.contains(&"folders") && CAPABILITIES.contains(&"connect"));
    }

    #[test]
    fn carrying_on_by_itself_keeps_its_shape() {
        assert!(CAPABILITIES.contains(&"carry_on"));
        assert!(CAPABILITIES.contains(&"wait_auto_continue"));
        for name in ["continue_now", "cancel_wait"] {
            let asked: Request = serde_json::from_value(json!({ name: { "thread": "t1" } })).unwrap();
            // A device that may only look may do neither.
            assert_eq!((asked.access(), asked.repeat()), (Access::Act, Repeat::Thread("t1")), "{name}");
            assert_eq!(written(&asked)[name]["thread"], "t1");
        }
        let toggle: Request = serde_json::from_value(json!({
            "set_wait_auto_continue": { "thread": "t1", "auto_continue": false }
        }))
        .unwrap();
        assert_eq!((toggle.access(), toggle.repeat()), (Access::Act, Repeat::Thread("t1")));
        assert_eq!(written(&toggle)["set_wait_auto_continue"]["thread"], "t1");
        assert_eq!(written(&toggle)["set_wait_auto_continue"]["auto_continue"], false);
        // Octet's own message goes first; an older engine's is the user's.
        let send = RunnerCommand::Send {
            text: "Carry on from where you stopped.".into(),
            prompt: None,
            attachments: Vec::new(),
            note: None,
            lines: Vec::new(),
            by_octet: true,
            hold: false,
            wait_for_helpers: false,
            from_thread: None,
            from_title: None,
        };
        assert_eq!(written(&send)["send"]["by_octet"], true);
        let old: RunnerCommand = serde_json::from_value(json!({ "send": { "text": "hi" } })).unwrap();
        assert!(matches!(old, RunnerCommand::Send { by_octet: false, .. }));
        assert!(!written(&old)["send"].as_object().unwrap().contains_key("by_octet"));
        let say: RunnerCommand = serde_json::from_value(json!({ "say": { "text": "a line" } })).unwrap();
        assert!(matches!(say, RunnerCommand::Say { ref text } if text == "a line"));
        let stay: RunnerCommand = serde_json::from_value(json!("stay")).unwrap();
        assert!(matches!(stay, RunnerCommand::Stay));
        assert_eq!(written(&stay), json!("stay"));
    }

    #[test]
    fn a_sign_in_without_a_code_is_asked_for_and_turns_into_the_code_way_append_only() {
        // An older window does not ask for it: the code way, as before.
        let old: Request =
            serde_json::from_value(json!({ "sign_in_start": { "provider": "antigravity" } })).unwrap();
        assert!(matches!(old, Request::SignInStart { code_free: false, .. }));
        assert!(!written(&old)["sign_in_start"].as_object().unwrap().contains_key("code_free"));
        let asked: Request = serde_json::from_value(
            json!({ "sign_in_start": { "provider": "antigravity", "device": false, "code_free": true } }),
        )
        .unwrap();
        assert!(matches!(asked, Request::SignInStart { code_free: true, .. }));
        assert_eq!(written(&asked)["sign_in_start"]["code_free"], true);
        assert_eq!((asked.access(), asked.repeat()), (Access::Act, Repeat::Unwritten));
        // A step from before has no reason for a code; one that turned has.
        let bare: SignInStep =
            serde_json::from_value(json!({ "id": "s1", "provider": "antigravity" })).unwrap();
        assert_eq!(bare.why_code, None);
        assert!(!written(&bare).as_object().unwrap().contains_key("why_code"));
        let turned = SignInStep {
            id: "s1".into(),
            provider: "antigravity".into(),
            address: Some("https://accounts.google.com/o/oauth2/auth?x=1".into()),
            wants_code: true,
            ends_with_code: true,
            why_code: Some("Antigravity could not open a browser here, so it gives a code instead.".into()),
            ..SignInStep::default()
        };
        assert_eq!(
            written(&Notification::SignInChanged(turned.clone()))["sign_in_changed"]["why_code"],
            "Antigravity could not open a browser here, so it gives a code instead."
        );
        let read: Notification =
            serde_json::from_value(written(&Notification::SignInChanged(turned.clone()))).unwrap();
        assert!(matches!(read, Notification::SignInChanged(step) if step == turned));
    }

    #[test]
    fn sign_in_again_keeps_its_shape() {
        assert!(CAPABILITIES.contains(&"sign_in_again"));
        // A frame without `again` reads as None and is written without the key.
        let old: Request =
            serde_json::from_value(json!({ "sign_in_start": { "provider": "claude" } })).unwrap();
        assert!(matches!(old, Request::SignInStart { again: None, .. }));
        assert!(!written(&old)["sign_in_start"].as_object().unwrap().contains_key("again"));
        // One with `again` round-trips.
        let asked = Request::SignInStart {
            provider: "claude".into(),
            label: None,
            device: true,
            account: None,
            code_free: false,
            again: Some("acct-1".into()),
        };
        let encoded = written(&asked);
        assert_eq!(encoded["sign_in_start"]["again"], "acct-1");
        let decoded: Request = serde_json::from_value(encoded).unwrap();
        assert!(
            matches!(decoded, Request::SignInStart { ref again, .. } if again.as_deref() == Some("acct-1"))
        );
        assert_eq!((decoded.access(), decoded.repeat()), (Access::Act, Repeat::Unwritten));
    }

    #[test]
    fn accounts_elsewhere_keep_their_shape() {
        let asked: Request = serde_json::from_value(json!({ "accounts_elsewhere": {} })).unwrap();
        assert_eq!((asked.access(), asked.repeat()), (Access::Look, Repeat::Again));
        assert!(CAPABILITIES.contains(&"accounts_elsewhere"));
        // A sign-in from an older window has no account; it still acts.
        let old: Request =
            serde_json::from_value(json!({ "sign_in_start": { "provider": "codex", "device": true } }))
                .unwrap();
        assert!(matches!(old, Request::SignInStart { account: None, .. }));
        assert_eq!(old.access(), Access::Act);
        let new = Request::SignInStart {
            provider: "codex".into(),
            label: None,
            device: true,
            account: Some("a1".into()),
            code_free: false,
            again: None,
        };
        assert_eq!(written(&new)["sign_in_start"]["account"], "a1");
        assert_eq!(new.access(), Access::Act, "signing in for another machine's account acts all the same");
        let elsewhere = AccountElsewhere {
            provider: "claude".into(),
            label: "work".into(),
            identity: "me@example.com (max)".into(),
            account: "a1".into(),
            devices: vec!["d_aaaaaaaaaaaa".into()],
        };
        assert_eq!(
            written(&Notification::AccountsElsewhere(vec![elsewhere.clone()])),
            json!({ "accounts_elsewhere": [{ "provider": "claude", "label": "work",
                "identity": "me@example.com (max)", "account": "a1", "devices": ["d_aaaaaaaaaaaa"] }] })
        );
        assert_eq!(written(&Response::AccountsElsewhere(Vec::new())), json!({ "accounts_elsewhere": [] }));
        // A note on a finished sign-in is there only when it says something.
        let done = Notification::SignInDone {
            id: "s".into(),
            provider: "codex".into(),
            account: None,
            error: None,
            note: Some("It was added as its own account.".into()),
        };
        assert_eq!(written(&done)["sign_in_done"]["note"], "It was added as its own account.");
        // A runner of an older build reads a message with a note as one without.
        let send = RunnerCommand::Send {
            text: "hi".into(),
            prompt: None,
            attachments: Vec::new(),
            note: Some("Skipped Codex.".into()),
            lines: Vec::new(),
            by_octet: false,
            hold: false,
            wait_for_helpers: false,
            from_thread: None,
            from_title: None,
        };
        assert_eq!(
            written(&send),
            json!({ "send": { "text": "hi", "prompt": null, "note": "Skipped Codex." } })
        );
        let plain = RunnerCommand::Send {
            text: "hi".into(),
            prompt: None,
            attachments: Vec::new(),
            note: None,
            lines: Vec::new(),
            by_octet: false,
            hold: false,
            wait_for_helpers: false,
            from_thread: None,
            from_title: None,
        };
        assert_eq!(written(&plain), json!({ "send": { "text": "hi", "prompt": null } }));
    }

    #[test]
    fn services_keep_the_shape_of_app_info() {
        let asked: Request = serde_json::from_value(json!({ "services": {} })).unwrap();
        assert!(matches!(asked, Request::Services {}));
        // It only reads: a device that may only look asks it too, and it is simply asked again.
        assert_eq!((asked.access(), asked.repeat()), (Access::Look, Repeat::Again));
        assert_eq!(written(&asked), json!({ "services": {} }));
        assert!(CAPABILITIES.contains(&"services"));
        let answer = Response::Services {
            providers: vec![ServiceProgram {
                id: "codex".into(),
                name: "Codex".into(),
                several_accounts: true,
                untried: false,
                guided_sign_in: true,
            }],
            api_providers: vec![ApiService {
                id: "openai".into(),
                name: "OpenAI".into(),
                needs_base_url: false,
            }],
        };
        assert_eq!(
            written(&answer),
            json!({ "services": {
                "providers": [{ "id": "codex", "name": "Codex", "several_accounts": true, "untried": false,
                    "guided_sign_in": true }],
                "api_providers": [{ "id": "openai", "name": "OpenAI", "needs_base_url": false }],
            } })
        );
        let read: Response = serde_json::from_value(written(&answer)).unwrap();
        assert!(matches!(read, Response::Services { ref providers, .. } if providers.len() == 1));
    }

    #[test]
    fn the_shared_set_keeps_its_shape_and_is_only_for_this_computer() {
        let request = |value: Value| serde_json::from_value::<Request>(value).unwrap();
        let get = json!({ "shared_get": { "keys": [{ "kind": "skill", "name": "review" }] } });
        let apply = json!({ "shared_apply": { "items": [
            { "kind": "setting", "name": "failover", "content": true },
            { "kind": "skill", "name": "review" },
            { "kind": "from-later", "name": "x", "content": { "anything": [1, 2] } },
        ] } });
        for asked in [json!({ "shared_list": {} }), get.clone(), apply.clone()] {
            let read = request(asked.clone());
            assert_eq!(written(&read), asked, "written as it was read");
            assert_eq!(read.access(), Access::Here, "{asked}");
            assert_eq!(read.repeat(), Repeat::Again, "{asked}");
        }
        // An item without content is written without it, not as nothing.
        let Request::SharedApply { items } = request(apply) else { panic!("not an apply") };
        assert_eq!(items[1].content, None);
        assert_eq!(items[2].kind, "from-later", "a kind this build does not know is still read");
        assert_eq!(written(&request(json!({ "shared_get": {} }))), json!({ "shared_get": { "keys": [] } }));

        let list = Response::SharedList {
            items: vec![
                SharedEntry {
                    kind: "rules".into(),
                    name: "rules".into(),
                    hash: "ab".into(),
                    changed: Some("2026-11-18T12:00:00Z".parse().unwrap()),
                    ..SharedEntry::default()
                },
                SharedEntry {
                    kind: "skill".into(),
                    name: "huge".into(),
                    hash: String::new(),
                    unfit: Some("Too big.".into()),
                    changed: None,
                },
            ],
        };
        assert_eq!(
            written(&list),
            json!({ "shared_list": { "items": [
                { "kind": "rules", "name": "rules", "hash": "ab", "changed": "2026-11-18T12:00:00Z" },
                { "kind": "skill", "name": "huge", "hash": "", "unfit": "Too big." },
            ] } })
        );
        // An entry from a build before `unfit` and `changed` is one that
        // can be shared, with no time of change.
        let old: SharedEntry =
            serde_json::from_value(json!({ "kind": "rules", "name": "rules", "hash": "ab" })).unwrap();
        assert_eq!((old.unfit, old.changed), (None, None));
        let shared = Response::Shared {
            items: vec![
                SharedItem {
                    kind: "agent".into(),
                    name: "a".into(),
                    content: Some(json!("text")),
                    ..SharedItem::default()
                },
                SharedItem { kind: "agent".into(), name: "gone".into(), ..SharedItem::default() },
            ],
        };
        assert_eq!(
            written(&shared),
            json!({ "shared": { "items": [
                { "kind": "agent", "name": "a", "content": "text" },
                { "kind": "agent", "name": "gone" },
            ] } })
        );
        let applied = Response::SharedApplied {
            failed: vec![SharedFailure {
                kind: "skill".into(),
                name: "x".into(),
                why: "Too big.".into(),
                changed_here: false,
            }],
        };
        assert_eq!(
            written(&applied),
            json!({ "shared_applied": { "failed": [{ "kind": "skill", "name": "x", "why": "Too big." }] } })
        );
        assert_eq!(written(&Notification::SharedChanged {}), json!({ "shared_changed": {} }));
        assert!(CAPABILITIES.contains(&"shared"));

        // What came with the sealed kinds: only ever added, and left out
        // when it says nothing.
        assert!(CAPABILITIES.contains(&"shared_secrets"));
        let sealed = json!({ "key": "k1", "sealed": "AAAA" });
        let handed = SharedItem {
            kind: "account".into(),
            name: "a1".into(),
            content: Some(sealed.clone()),
            hash: Some("ff".into()),
            was: None,
        };
        assert_eq!(
            serde_json::to_value(&handed).unwrap(),
            json!({ "kind": "account", "name": "a1", "content": sealed, "hash": "ff" })
        );
        let apply: Request = serde_json::from_value(json!({ "shared_apply": { "items": [
            { "kind": "agent", "name": "a", "content": "text", "was": "" },
            { "kind": "agent", "name": "b", "was": "ab" },
            { "kind": "agent", "name": "c", "content": "text" },
        ] } }))
        .unwrap();
        let Request::SharedApply { items } = apply else { panic!("not an apply") };
        let was: Vec<Option<&str>> = items.iter().map(|item| item.was.as_deref()).collect();
        assert_eq!(was, [Some(""), Some("ab"), None], "empty: not here; left out: no condition");
        let changed = SharedFailure {
            kind: "agent".into(),
            name: "a".into(),
            why: "It was changed here.".into(),
            changed_here: true,
        };
        assert_eq!(
            serde_json::to_value(&changed).unwrap(),
            json!({ "kind": "agent", "name": "a", "why": "It was changed here.", "changed_here": true })
        );
        let old: SharedFailure =
            serde_json::from_value(json!({ "kind": "agent", "name": "a", "why": "No." })).unwrap();
        assert!(!old.changed_here);
        // A tool server kept on this computer only: a setting of this machine.
        let mut settings = Settings::default();
        assert!(serde_json::to_value(&settings).unwrap().get("local_mcp_servers").is_none());
        settings.local_mcp_servers.insert("notes".into());
        assert_eq!(serde_json::to_value(&settings).unwrap()["local_mcp_servers"], json!(["notes"]));
    }

    #[test]
    fn what_repeating_a_request_means_is_decided_for_each() {
        let request = |value: Value| serde_json::from_value::<Request>(value).unwrap();
        // Reading, and what belongs to one connection, is simply done again.
        for again in [
            json!("status"),
            json!({ "thread_subscribe": { "thread": "t1" } }),
            json!({ "diff": { "thread": "t1" } }),
            json!({ "terminal_attach": { "id": "x" } }),
        ] {
            assert_eq!(request(again.clone()).repeat(), Repeat::Again, "{again}");
        }
        // What changes a thread is remembered with it.
        for with_thread in [
            json!({ "send": { "thread": "t1", "text": "hi" } }),
            json!({ "interrupt": { "thread": "t1" } }),
            json!({ "approve": { "thread": "t1", "approval_id": "a", "decision": "allow" } }),
            json!({ "commit": { "thread": "t1", "message": "m" } }),
            json!({ "delegate": { "parent": "t1", "prompt": "p" } }),
        ] {
            assert_eq!(request(with_thread.clone()).repeat(), Repeat::Thread("t1"), "{with_thread}");
        }
        assert_eq!(request(json!({ "thread_create": { "project_dir": "/w" } })).repeat(), Repeat::Engine);
        // What is typed, and a sign-in, is never written down.
        for unwritten in [
            json!({ "terminal_input": { "id": "x", "text": "secret" } }),
            json!({ "sign_in_start": { "provider": "claude" } }),
            json!({ "sign_in_code": { "id": "s1", "code": "c" } }),
        ] {
            assert_eq!(request(unwritten.clone()).repeat(), Repeat::Unwritten, "{unwritten}");
        }
        // A thread's browser: looking, following and the switches are done
        // again; opening, input, going somewhere and a dialog's answer are
        // done once and never written down.
        for again in [
            json!({ "browser_tabs": { "thread": "t1" } }),
            json!({ "browser_attach": { "thread": "t1", "tab": "t1", "width": 800, "height": 600 } }),
            json!({ "browser_detach": { "thread": "t1", "tab": "t1" } }),
            json!({ "browser_ack": { "thread": "t1", "tab": "t1", "seq": 3 } }),
            json!({ "browser_control": { "thread": "t1", "take": true } }),
            json!({ "browser_set": { "thread": "t1", "width": 390, "height": 844 } }),
            json!({ "browser_close": { "thread": "t1", "tab": "t2" } }),
        ] {
            assert_eq!(request(again.clone()).repeat(), Repeat::Again, "{again}");
        }
        for unwritten in [
            json!({ "browser_open": { "thread": "t1", "address": "http://127.0.0.1:3000/?q=secret" } }),
            json!({ "browser_input": { "thread": "t1", "tab": "t1", "input": { "text": { "text": "pw" } } } }),
            json!({ "browser_input": { "thread": "t1", "tab": "t1",
                "input": { "key": { "key": "Enter", "down": true } } } }),
            json!({ "browser_go": { "thread": "t1", "tab": "t1", "go": { "address": { "address": "http://x.test/" } } } }),
            json!({ "browser_dialog": { "thread": "t1", "tab": "t1", "accept": true, "text": "a" } }),
        ] {
            assert_eq!(request(unwritten.clone()).repeat(), Repeat::Unwritten, "{unwritten}");
        }
    }

    #[test]
    fn the_browsers_more_keeps_its_shape() {
        let read = |value: Value| written(&serde_json::from_value::<Request>(value).unwrap());
        // What windows send, as they send it.
        for request in [
            json!({ "browser_go": { "thread": "t1", "tab": "t2", "go": { "hard_reload": {} } } }),
            json!({ "browser_go": { "thread": "t1", "tab": "t2", "go": { "stop": {} } } }),
            json!({ "browser_set": { "thread": "t1", "zoom": 150 } }),
            json!({ "browser_find": { "thread": "t1", "tab": "t2", "text": "Apple", "forward": true, "fresh": true } }),
            json!({ "browser_find": { "thread": "t1", "tab": "t2", "text": "Apple", "forward": false, "fresh": false } }),
            json!({ "browser_find_stop": { "thread": "t1", "tab": "t2" } }),
            json!({ "browser_shot": { "thread": "t1", "tab": "t2" } }),
        ] {
            assert_eq!(read(request.clone()), request);
        }
        // Finding: forward unless said, the next match unless said.
        assert_eq!(
            read(json!({ "browser_find": { "thread": "t1", "tab": "t2", "text": "x" } })),
            json!({ "browser_find": { "thread": "t1", "tab": "t2", "text": "x", "forward": true, "fresh": false } })
        );
        // What they are answered and told.
        assert_eq!(
            written(&Response::BrowserFound { matches: 3, current: 1 }),
            json!({ "browser_found": { "matches": 3, "current": 1 } })
        );
        assert_eq!(
            written(&Response::BrowserShot { png: "iVBOR".into() }),
            json!({ "browser_shot": { "png": "iVBOR" } })
        );
        let mut state = BrowserState::new("t1");
        assert!(written(&state).get("zoom").is_none(), "100% is left out");
        state.zoom = 150;
        assert_eq!(written(&state)["zoom"], 150);
        let older: BrowserState =
            serde_json::from_value(json!({ "thread": "t1", "width": 1, "height": 1 })).unwrap();
        assert_eq!(older.zoom, 100);
        let loading = BrowserTab {
            id: "t2".into(),
            url: "http://127.0.0.1:3000/".into(),
            title: String::new(),
            opener: None,
            crashed: false,
            loading: true,
        };
        assert_eq!(written(&loading)["loading"], true);
        let resting = BrowserTab { loading: false, ..loading.clone() };
        assert!(written(&resting).get("loading").is_none());
        let stopped = Response::BrowserTab { tab: resting, load: None };
        assert_eq!(written(&stopped)["browser_tab"]["tab"]["id"], "t2");
        assert_eq!(written(&BrowserLoad::Stopped), json!("stopped"));
        assert!(CAPABILITIES.contains(&"browser_more"));

        // The zoom levels are a browser's; another number takes the nearest.
        assert_eq!(BROWSER_ZOOMS.len(), 17);
        for (asked, taken) in [(100, 100), (0, 25), (30, 33), (105, 100), (106, 110), (140, 150), (9999, 500)]
        {
            assert_eq!(browser_zoom(asked), taken, "{asked}");
        }

        // How they are repeated and who may ask them.
        let request = |value: Value| serde_json::from_value::<Request>(value).unwrap();
        let find = request(json!({ "browser_find": { "thread": "t1", "tab": "t2", "text": "x" } }));
        assert_eq!(find.repeat(), Repeat::Unwritten);
        assert_eq!(find.access(), Access::Act);
        let stop = request(json!({ "browser_find_stop": { "thread": "t1", "tab": "t2" } }));
        assert_eq!(stop.repeat(), Repeat::Again);
        assert_eq!(stop.access(), Access::Act);
        let shot = request(json!({ "browser_shot": { "thread": "t1", "tab": "t2" } }));
        assert_eq!(shot.repeat(), Repeat::Again);
        assert_eq!(shot.access(), Access::Look);

        // Between the engine and the helper.
        for call in [
            json!({ "go": { "tab": "t1", "go": { "stop": {} } } }),
            json!({ "set": { "zoom": 200 } }),
            json!({ "find": { "tab": "t1", "text": "x", "forward": false, "fresh": true } }),
            json!({ "find_stop": { "tab": "t1" } }),
            json!({ "shot": { "tab": "t1" } }),
        ] {
            let back: BrowserCall = serde_json::from_value(call.clone()).unwrap();
            assert_eq!(written(&back), call);
        }
        for answer in [
            json!({ "found": { "matches": 2, "current": 2 } }),
            json!({ "shot": { "png": "iVBOR" } }),
            json!({ "tab": { "tab": { "id": "t1", "url": "", "title": "", "crashed": false } } }),
            json!({ "went": { "load": "stopped" } }),
        ] {
            let back: BrowserAnswer = serde_json::from_value(answer.clone()).unwrap();
            assert_eq!(written(&back), answer);
        }
    }

    #[test]
    fn the_library_keeps_its_shape() {
        let read = |value: Value| written(&serde_json::from_value::<Request>(value).unwrap());
        // What windows send, as the desktop app sends it.
        for request in [
            json!({ "library_read": { "kind": "agent", "name": "reviewer", "project": null } }),
            json!({ "library_read": { "kind": "skill", "name": "debug", "project": "C:\\work\\app" } }),
            json!({ "library_save": { "kind": "command", "name": "init", "description": "", "body": "Go." } }),
            json!({ "library_save": { "kind": "skill", "name": "notes", "new": true,
                "description": "When notes are asked for.", "body": "Write notes." } }),
            json!({ "library_save": { "kind": "agent", "name": "checker", "was": "reviewer",
                "description": "Checks.", "body": "Check.",
                "agent": { "model": "opus", "effort": null, "read_only": true } } }),
            json!({ "library_delete": { "kind": "skill", "name": "debug" } }),
            json!({ "library_delete": { "kind": "skill", "name": "debug", "project": "/work/app" } }),
            json!({ "library_restore": { "kind": "agent", "name": "reviewer" } }),
            json!({ "library_restore": { "kind": "command" } }),
        ] {
            assert_eq!(read(request.clone()), request);
        }
        // What is left out is filled in.
        assert_eq!(
            read(json!({ "library_save": { "kind": "agent", "name": "x", "new": false } })),
            json!({ "library_save": { "kind": "agent", "name": "x", "description": "", "body": "" } })
        );
        assert_eq!(
            read(json!({ "library_read": { "kind": "command", "name": "init" } })),
            json!({ "library_read": { "kind": "command", "name": "init", "project": null } })
        );
        assert!(serde_json::from_value::<Request>(
            json!({ "library_read": { "kind": "rule", "name": "x" } })
        )
        .is_err());

        // What they are answered.
        let item = LibraryItem {
            kind: LibraryKind::Agent,
            name: "reviewer".into(),
            description: "Reviews.".into(),
            body: "Review.".into(),
            source: "user".into(),
            builtin: true,
            changed: true,
            agent: Some(LibraryAgent { model: None, effort: Some("high".into()), read_only: true }),
        };
        assert_eq!(
            written(&Response::LibraryItem(item.clone())),
            json!({ "library_item": { "kind": "agent", "name": "reviewer", "description": "Reviews.",
                "body": "Review.", "source": "user", "builtin": true, "changed": true,
                "agent": { "model": null, "effort": "high", "read_only": true } } })
        );
        let skill = LibraryItem {
            kind: LibraryKind::Skill,
            builtin: false,
            changed: false,
            agent: None,
            source: "project".into(),
            ..item
        };
        assert_eq!(
            written(&skill),
            json!({ "kind": "skill", "name": "reviewer", "description": "Reviews.", "body": "Review.",
                "source": "project", "builtin": false, "changed": false })
        );

        // The lists say which are Octet's own and changed, only when so.
        let plain = AgentInfo { name: "a".into(), ..AgentInfo::default() };
        assert!(written(&plain).get("builtin").is_none());
        assert!(written(&plain).get("changed").is_none());
        let own = AgentInfo { builtin: true, changed: true, ..plain };
        assert_eq!(written(&own)["builtin"], true);
        assert_eq!(written(&own)["changed"], true);
        let skill = SkillInfo { name: "s".into(), builtin: true, ..SkillInfo::default() };
        assert_eq!(written(&skill)["builtin"], true);
        assert!(written(&skill).get("changed").is_none());
        let command = CommandInfo { name: "c".into(), changed: true, ..CommandInfo::default() };
        assert_eq!(written(&command)["changed"], true);
        assert!(written(&command).get("builtin").is_none());
        let older: SkillInfo = serde_json::from_value(json!({ "name": "s" })).unwrap();
        assert!(!older.builtin && !older.changed);

        // The settings: nothing removed is left out; an older file reads with
        // nothing removed.
        let mut settings = Settings::default();
        assert!(written(&settings).get("removed_builtins").is_none());
        let older: Settings = serde_json::from_value(json!({ "failover": true })).unwrap();
        assert!(older.removed_builtins.is_empty());
        settings.removed_builtins.skills.insert("debug".into());
        settings.removed_builtins.agents.insert("reviewer".into());
        assert_eq!(
            written(&settings)["removed_builtins"],
            json!({ "agents": ["reviewer"], "skills": ["debug"] })
        );
        let back: Settings = serde_json::from_value(written(&settings)).unwrap();
        assert_eq!(back, settings);
        assert!(back.removed_builtins.of(LibraryKind::Skill).contains("debug"));
        assert!(back.removed_builtins.of(LibraryKind::Command).is_empty());

        // How they are repeated and who may ask them.
        let request = |value: Value| serde_json::from_value::<Request>(value).unwrap();
        let look = request(json!({ "library_read": { "kind": "agent", "name": "x" } }));
        assert_eq!((look.repeat(), look.access()), (Repeat::Again, Access::Look));
        let save = request(json!({ "library_save": { "kind": "agent", "name": "x", "body": "b" } }));
        assert_eq!((save.repeat(), save.access()), (Repeat::Engine, Access::Act));
        let delete = request(json!({ "library_delete": { "kind": "agent", "name": "x" } }));
        assert_eq!((delete.repeat(), delete.access()), (Repeat::Engine, Access::Act));
        let restore = request(json!({ "library_restore": { "kind": "agent" } }));
        assert_eq!((restore.repeat(), restore.access()), (Repeat::Again, Access::Act));
        assert!(CAPABILITIES.contains(&"library_edit"));
    }

    #[test]
    fn the_usage_check_keeps_its_shape() {
        let request = |value: Value| serde_json::from_value::<Request>(value).unwrap();
        // What windows send: every account (an empty object), or one.
        let all = request(json!({ "usage_check": {} }));
        assert!(matches!(all, Request::UsageCheck { account: None }));
        assert_eq!(written(&all), json!({ "usage_check": {} }));
        let one = request(json!({ "usage_check": { "account": "a1" } }));
        assert!(matches!(&one, Request::UsageCheck { account: Some(id) } if id == "a1"));
        assert_eq!(written(&one), json!({ "usage_check": { "account": "a1" } }));
        assert_eq!(
            written(&request(json!({ "usage_check": { "account": null } }))),
            json!({ "usage_check": {} })
        );
        // Asked twice it asks twice; from another device only where a
        // thread may be started.
        assert_eq!((all.repeat(), all.access()), (Repeat::Again, Access::Act));
        assert!(CAPABILITIES.contains(&"usage_check"));

        // What it is answered: the account list, each account with when its
        // limits were read and whether they can be checked, only when so.
        let mut account: Account = serde_json::from_value(json!({
            "id": "a1", "provider": "codex", "kind": "subscription", "label": "Work",
            "created_at": "2026-12-01T09:00:00Z"
        }))
        .unwrap();
        assert_eq!((account.usage_checked_at, account.usage_check), (None, false));
        let plain = written(&account);
        assert!(plain.get("usage_checked_at").is_none() && plain.get("usage_check").is_none());
        account.usage_checked_at = Some("2026-12-01T10:30:00Z".parse().unwrap());
        account.usage_check = true;
        let answer = written(&Response::Accounts(vec![account.clone()]));
        assert_eq!(answer["accounts"][0]["usage_checked_at"], "2026-12-01T10:30:00Z");
        assert_eq!(answer["accounts"][0]["usage_check"], true);
        let back: Account = serde_json::from_value(answer["accounts"][0].clone()).unwrap();
        assert_eq!(back, account);
    }

    #[test]
    fn a_threads_browser_keeps_its_shape() {
        let read = |value: Value| written(&serde_json::from_value::<Request>(value).unwrap());
        // What windows send, as they send it.
        for request in [
            json!({ "browser_open": { "thread": "t1", "port": 3000 } }),
            json!({ "browser_open": { "thread": "t1", "address": "https://example.test/" } }),
            json!({ "browser_attach": { "thread": "t1", "tab": "t2", "width": 640, "height": 400 } }),
            json!({ "browser_ack": { "thread": "t1", "tab": "t2", "seq": 9 } }),
            json!({ "browser_control": { "thread": "t1", "take": false } }),
            json!({ "browser_go": { "thread": "t1", "tab": "t1", "go": { "reload": {} } } }),
            json!({ "browser_set": { "thread": "t1", "width": 390, "height": 844, "mobile": true } }),
            json!({ "browser_dialog": { "thread": "t1", "tab": "t1", "accept": false } }),
        ] {
            assert_eq!(read(request.clone()), request);
        }
        // Input with what is left out filled in.
        assert_eq!(
            read(json!({ "browser_input": { "thread": "t1", "tab": "t1",
                "input": { "mouse": { "action": "press", "x": 10.5, "y": 20.0, "button": "left", "clicks": 1 } } } })),
            json!({ "browser_input": { "thread": "t1", "tab": "t1",
                "input": { "mouse": { "action": "press", "x": 10.5, "y": 20.0, "button": "left", "clicks": 1,
                    "modifiers": { "alt": false, "ctrl": false, "meta": false, "shift": false } } } } })
        );
        let bare: BrowserInput =
            serde_json::from_value(json!({ "mouse": { "action": "move", "x": 1.0, "y": 2.0 } })).unwrap();
        assert!(matches!(bare, BrowserInput::Mouse { button: BrowserButton::None, clicks: 0, .. }));

        // What windows are told.
        let frame = Notification::BrowserFrame {
            thread: "t1".into(),
            tab: "t1".into(),
            seq: 4,
            width: 640,
            height: 400,
            sharp: true,
            jpeg: "/9j/".into(),
        };
        assert_eq!(
            written(&frame),
            json!({ "browser_frame": { "thread": "t1", "tab": "t1", "seq": 4, "width": 640, "height": 400,
                "sharp": true, "jpeg": "/9j/" } })
        );
        let tab = BrowserTab {
            id: "t2".into(),
            url: "http://127.0.0.1:3000/".into(),
            title: "App".into(),
            opener: Some("t1".into()),
            crashed: false,
            loading: false,
        };
        let tabs = Notification::BrowserTabs { thread: "t1".into(), tabs: vec![tab.clone()], current: None };
        assert_eq!(
            written(&tabs),
            json!({ "browser_tabs": { "thread": "t1", "tabs": [{ "id": "t2", "url": "http://127.0.0.1:3000/",
                "title": "App", "opener": "t1", "crashed": false }] } })
        );
        let mut state = BrowserState::new("t1");
        assert_eq!(
            written(&Notification::BrowserState(state.clone())),
            json!({ "browser_state": { "thread": "t1", "control": "ai", "dialogs": [], "width": 1280,
                "height": 800, "dark": false, "mobile": false } })
        );
        state.control = BrowserHolder::Person;
        state.dialogs.push(BrowserDialog {
            tab: "t1".into(),
            kind: "confirm".into(),
            text: "Delete it?".into(),
            default_text: String::new(),
        });
        state.said = Some("You opened this page, so you have the browser.".into());
        let back: BrowserState = serde_json::from_value(written(&state)).unwrap();
        assert_eq!(back, state);
        // A state with only what every build has.
        let bare: BrowserState =
            serde_json::from_value(json!({ "thread": "t1", "width": 1, "height": 1 })).unwrap();
        assert_eq!((bare.control, bare.dialogs.len(), bare.said), (BrowserHolder::Ai, 0, None));
        let opened = Response::BrowserTab { tab, load: Some(BrowserLoad::Failed { text: "net::X".into() }) };
        assert_eq!(written(&opened)["browser_tab"]["load"], json!({ "failed": { "text": "net::X" } }));
        assert!(CAPABILITIES.contains(&"browser"));

        // Between the engine and the helper.
        let call = BrowserCommand {
            id: 7,
            op: BrowserOp::Call {
                thread: "t1".into(),
                who: BrowserWho::Person { conn: 3 },
                call: BrowserCall::Control { take: true },
            },
        };
        assert_eq!(
            written(&call),
            json!({ "id": 7, "op": { "call": { "thread": "t1", "who": { "person": { "conn": 3 } },
                "call": { "control": { "take": true } } } } })
        );
        let ai = BrowserCommand {
            id: 8,
            op: BrowserOp::Call {
                thread: "t1".into(),
                who: BrowserWho::Ai,
                call: BrowserCall::Act {
                    tab: None,
                    action: BrowserAction::Type {
                        reference: "e4".into(),
                        text: "x".into(),
                        append: false,
                        submit: true,
                    },
                    limit_ms: None,
                },
            },
        };
        let back: BrowserCommand = serde_json::from_value(written(&ai)).unwrap();
        assert!(matches!(
            back.op,
            BrowserOp::Call { who: BrowserWho::Ai, call: BrowserCall::Act { .. }, .. }
        ));
        let sites = BrowserOp::Sites { thread: "t1".into(), sites: BrowserSites::Only { sites: vec![] } };
        assert_eq!(
            written(&sites),
            json!({ "sites": { "thread": "t1", "sites": { "only": { "sites": [] } } } })
        );
        let answer = BrowserMessage::Answer { id: 7, ok: None, err: Some("Take over first.".into()) };
        assert_eq!(written(&answer), json!({ "answer": { "id": 7, "err": "Take over first." } }));
        let waited = BrowserAnswer::Waited {
            tab: "t1".into(),
            outcome: BrowserWaitOutcome::TimedOut,
            took_ms: 10,
            sentence: "It did not happen.".into(),
        };
        assert_eq!(written(&waited)["waited"]["outcome"], "timed_out");
        let hello: Hello =
            serde_json::from_value(json!({ "role": "browser", "version": "1.2.0", "protocol": 1 })).unwrap();
        assert_eq!(hello.role, Role::Browser);
        assert!(hello.thread.is_none() && hello.terminal.is_none());
    }

    #[test]
    fn the_requests_for_files_and_adopting_keep_their_shape_and_are_sorted() {
        let read = |value: Value| serde_json::from_value::<Request>(value).unwrap();
        let put = json!({ "attachment_put": { "id": "u-1", "name": "shot.png", "index": 2, "last": true,
            "data": "iVBORw0KGgo=" } });
        assert_eq!(written(&read(put.clone())), put);
        let bare = read(json!({ "attachment_put": { "id": "u-1" } }));
        assert_eq!(
            written(&bare),
            json!({ "attachment_put": { "id": "u-1", "name": "", "index": 0, "last": false, "data": "" } })
        );
        let get = json!({ "attachment_get": { "thread": "t1", "path": "/home/me/a.png", "offset": 196608 } });
        assert_eq!(written(&read(get.clone())), get);
        let adopt = json!({ "thread_adopt": { "project_dir": "/srv/app", "title": "Login page", "from": "PC",
            "messages": [{ "role": "user", "text": "Fix it", "ts": "2026-03-01T10:00:00Z" },
                         { "role": "assistant", "text": "Fixed." }] } });
        assert_eq!(written(&read(adopt.clone())), adopt);
        // A role this build does not know is read, and refused by the engine in a sentence.
        let odd = read(
            json!({ "thread_adopt": { "project_dir": "/w", "messages": [{ "role": "x", "text": "t" }] } }),
        );
        assert!(matches!(odd, Request::ThreadAdopt { messages, .. } if messages[0].role == "x"));

        // Putting a file here and adopting act; fetching a thread's file looks.
        assert_eq!(read(put.clone()).access(), Access::Act);
        assert_eq!(read(adopt.clone()).access(), Access::Act);
        assert_eq!(read(get.clone()).access(), Access::Look);
        // A piece is safe to send again as it is; one adoption is one thread.
        assert_eq!(read(put).repeat(), Repeat::Again);
        assert_eq!(read(get).repeat(), Repeat::Again);
        assert_eq!(read(adopt).repeat(), Repeat::Engine);
        assert!(CAPABILITIES.contains(&"attachments") && CAPABILITIES.contains(&"adopt"));

        assert_eq!(written(&Response::AttachmentPut { path: None }), json!({ "attachment_put": {} }));
        assert_eq!(
            written(&Response::AttachmentPut { path: Some("/h/attachments/2026-11/abcd1234-a.png".into()) }),
            json!({ "attachment_put": { "path": "/h/attachments/2026-11/abcd1234-a.png" } })
        );
        let piece = Response::AttachmentPiece { data: "aGk=".into(), size: 2, last: true };
        assert_eq!(
            written(&piece),
            json!({ "attachment_piece": { "data": "aGk=", "size": 2, "last": true } })
        );
    }

    fn listed_first(response: &Response) -> SpeechModelInfo {
        match response {
            Response::SpeechModels(list) => list[0].clone(),
            _ => unreachable!(),
        }
    }

    #[test]
    fn the_requests_for_dictation_keep_their_shape_and_are_sorted() {
        let read = |value: Value| serde_json::from_value::<Request>(value).unwrap();
        let put = json!({ "dictation_put": { "id": "r1", "index": 3, "data": "AAAA" } });
        assert_eq!(written(&read(put.clone())), put);
        assert_eq!(
            written(&read(json!({ "dictation_put": { "id": "r1" } }))),
            json!({ "dictation_put": { "id": "r1", "index": 0, "data": "" } })
        );
        let here = json!({ "dictation_write": { "id": "r1", "place": { "computer": { "model": "parakeet" } },
            "language": "en", "words": ["Octet"] } });
        assert_eq!(written(&read(here.clone())), here);
        let bare = read(json!({ "dictation_write": { "id": "r1", "place": { "computer": {} } } }));
        assert!(matches!(&bare, Request::DictationWrite { place: DictationPlace::Computer { model: None },
            language: None, words, .. } if words.is_empty()));
        let service = json!({ "dictation_write": { "id": "r2", "place": { "service": { "provider": "openai-api",
            "account": "acct-1", "model": "whisper-1" } }, "language": null, "words": [] } });
        assert_eq!(written(&read(service.clone())), service);
        let stop = json!({ "dictation_stop": { "id": "r1" } });
        assert_eq!(written(&read(stop.clone())), stop);
        let models = json!({ "speech_models": {} });
        let cloud = json!({ "cloud_speech_models": {} });
        assert_eq!(written(&read(models.clone())), models);
        assert_eq!(written(&read(cloud.clone())), cloud);

        // Making the text of a message acts; the two lists only look.
        for request in [&put, &here, &service, &stop] {
            assert_eq!(read(request.clone()).access(), Access::Act, "{request}");
        }
        assert_eq!(read(models.clone()).access(), Access::Look);
        assert_eq!(read(cloud.clone()).access(), Access::Look);
        // None of them is written down to be done again after a restart: an
        // engine that restarted has forgotten the recording, and the window asks
        // again or says it.
        for request in [put, here, service, stop, models, cloud] {
            assert_eq!(read(request.clone()).repeat(), Repeat::Again, "{request}");
        }
        assert!(CAPABILITIES.contains(&"dictation"));
        assert!(CAPABILITIES.contains(&"voice_cleanup"));

        let cleanup_bare = json!({ "dictation_cleanup": { "text": "hello world" } });
        assert_eq!(written(&read(cleanup_bare.clone())), cleanup_bare);
        let cleanup_full = json!({
            "dictation_cleanup": {
                "text": "check octet proto",
                "thread": "t1",
                "words": ["Octet"]
            }
        });
        assert_eq!(written(&read(cleanup_full.clone())), cleanup_full);
        assert_eq!(read(cleanup_bare).access(), Access::Act);
        assert_eq!(read(cleanup_full.clone()).access(), Access::Act);
        assert_eq!(read(cleanup_full).repeat(), Repeat::Unwritten);

        let listed = Response::SpeechModels(vec![SpeechModelInfo {
            id: "small".into(),
            name: "Small".into(),
            about: "Fast".into(),
            bytes: 10,
            only: None,
            licence: "MIT".into(),
            languages: vec!["en".into()],
            detects: false,
            wrong: BTreeMap::from([("en".to_string(), 0.1)]),
            seconds: 1.5,
            downloaded: true,
            partly: 0,
        }]);
        let shape = written(&listed);
        assert_eq!(shape["speech_models"][0]["id"], "small");
        assert_eq!(shape["speech_models"][0]["downloaded"], true);
        let back = serde_json::from_value::<Response>(shape).unwrap();
        assert!(matches!(back, Response::SpeechModels(list) if list[0] == listed_first(&listed)));
        let services =
            Response::CloudSpeechModels(vec![CloudSpeechModel { id: "a/b".into(), name: "B".into() }]);
        assert_eq!(written(&services), json!({ "cloud_speech_models": [{ "id": "a/b", "name": "B" }] }));
    }

    #[test]
    fn the_request_for_sending_a_project_keeps_its_shape_and_is_sorted() {
        let read = |value: Value| serde_json::from_value::<Request>(value).unwrap();
        let full = json!({
            "project_take": {
                "id": "c1",
                "index": 2,
                "last": true,
                "data": "aGk=",
                "about": {
                    "name": "app",
                    "git": true,
                    "branch": "main",
                    "size": 1024
                },
                "into": "/srv/app"
            }
        });
        assert_eq!(written(&read(full.clone())), full);
        let bare = read(json!({ "project_take": { "id": "c1" } }));
        assert_eq!(
            written(&bare),
            json!({ "project_take": { "id": "c1", "index": 0, "last": false, "data": "" } })
        );
        assert!(matches!(
            bare,
            Request::ProjectTake {
                id,
                index: 0,
                last: false,
                data,
                about: None,
                into: None,
            } if id == "c1" && data.is_empty()
        ));

        assert_eq!(read(full.clone()).access(), Access::Act);
        assert_eq!(read(full).repeat(), Repeat::Again);
        assert!(CAPABILITIES.contains(&"project_send"));

        let answer = Response::ProjectTake { path: "/home/me/projects/app".into() };
        assert_eq!(written(&answer), json!({ "project_take": { "path": "/home/me/projects/app" } }));

        let pack = json!({ "project_pack": { "cwd": "/work/app" } });
        assert_eq!(written(&read(pack.clone())), pack);
        assert_eq!(read(pack.clone()).access(), Access::Here);
        assert_eq!(read(pack).repeat(), Repeat::Engine);

        let drop_pack = json!({ "project_pack_drop": { "id": "pk1" } });
        assert_eq!(written(&read(drop_pack.clone())), drop_pack);
        assert_eq!(read(drop_pack.clone()).access(), Access::Here);
        assert_eq!(read(drop_pack).repeat(), Repeat::Again);

        let pack_answer = Response::ProjectPack { id: "pk1".into() };
        assert_eq!(written(&pack_answer), json!({ "project_pack": { "id": "pk1" } }));

        let said = Notification::ProjectPackSaid { id: "pk1".into(), text: "Packing…".into() };
        assert_eq!(written(&said), json!({ "project_pack_said": { "id": "pk1", "text": "Packing…" } }));

        let done_ok = Notification::ProjectPackDone {
            id: "pk1".into(),
            about: Some(ProjectSent { name: "app".into(), git: true, size: 1024, ..Default::default() }),
            error: None,
        };
        assert_eq!(
            written(&done_ok),
            json!({ "project_pack_done": { "id": "pk1", "about": { "name": "app", "git": true, "size": 1024 } } })
        );
        let done_err =
            Notification::ProjectPackDone { id: "pk1".into(), about: None, error: Some("No.".into()) };
        assert_eq!(written(&done_err), json!({ "project_pack_done": { "id": "pk1", "error": "No." } }));

        // Self-update: checking looks, updating acts (once per request id);
        // auto_update defaults to true and stays per machine.
        assert!(CAPABILITIES.contains(&"self_update"));
        let check = json!({ "octet_update_check": { "now": true } });
        assert_eq!(written(&read(check.clone())), check);
        assert_eq!(
            (read(check).access(), read(json!({ "octet_update_check": {} })).repeat()),
            (Access::Look, Repeat::Again)
        );
        let run = json!({ "octet_update": {} });
        assert_eq!(written(&read(run.clone())), run);
        assert_eq!((read(run.clone()).access(), read(run).repeat()), (Access::Act, Repeat::Engine));
        let status = OctetUpdateStatus {
            current: "1.8.0".into(),
            available: Some("1.9.0".into()),
            installed: None,
            phase: OctetUpdatePhase::Updating,
            error: None,
            checked_at: None,
        };
        assert_eq!(
            written(&Response::OctetUpdate(status.clone())),
            json!({ "octet_update": { "current": "1.8.0", "available": "1.9.0", "phase": "updating" } })
        );
        assert_eq!(
            written(&Notification::OctetUpdate(status)),
            json!({ "octet_update": { "current": "1.8.0", "available": "1.9.0", "phase": "updating" } })
        );
        let old_settings: Settings = serde_json::from_value(json!({})).unwrap();
        assert!(old_settings.auto_update);
        assert!(crate::shared::SETTINGS.contains(&"auto_update"));
        // App settings default cleanly on older payloads and are shared.
        assert!(old_settings.finish_sound);
        assert!(!old_settings.enter_steers);
        assert!(old_settings.shortcuts.is_empty());
        assert_eq!(old_settings.diff_layout, DiffLayout::Inline);
        assert_eq!(old_settings.list_arrange, ListArrange::Latest);
        assert!(!old_settings.show_archived);
        assert!(!old_settings.search_archived);
        assert!(old_settings.voice_languages.is_empty());
        assert!(!old_settings.voice_cleanup);
        for synced in [
            "keep_awake",
            "removed_builtins",
            "voice_language",
            "finish_sound",
            "enter_steers",
            "shortcuts",
            "diff_layout",
            "list_arrange",
            "show_archived",
            "search_archived",
            "voice_languages",
            "voice_cleanup",
        ] {
            assert!(crate::shared::SETTINGS.contains(&synced), "{synced}");
        }
    }

    #[test]
    fn the_requests_for_projects_keep_their_shape_and_are_sorted() {
        let read = |value: Value| serde_json::from_value::<Request>(value).unwrap();
        let clone = json!({ "project_clone": { "address": "https://github.com/me/octet.git" } });
        assert_eq!(written(&read(clone.clone())), clone);
        let full = json!({ "project_clone": { "address": "git@github.com:me/octet.git", "branch": "dev",
            "into": "/srv/octet" } });
        assert_eq!(written(&read(full.clone())), full);
        let cancel = json!({ "project_clone_cancel": { "id": "c1" } });
        let origin = json!({ "project_origin": { "cwd": "/work/app" } });
        // Cloning acts and is done once under one name; looking at where a
        // project came from is looking.
        assert_eq!(read(clone.clone()).access(), Access::Act);
        assert_eq!(read(cancel.clone()).access(), Access::Act);
        assert_eq!(read(origin.clone()).access(), Access::Look);
        assert_eq!(read(clone).repeat(), Repeat::Engine);
        assert_eq!(read(cancel).repeat(), Repeat::Again);
        assert_eq!(read(origin).repeat(), Repeat::Again);
        assert!(CAPABILITIES.contains(&"projects"));

        let answer = Response::ProjectClone { id: "c1".into(), path: "/home/me/projects/octet".into() };
        assert_eq!(
            written(&answer),
            json!({ "project_clone": { "id": "c1", "path": "/home/me/projects/octet" } })
        );
        let plain = Response::ProjectOrigin(Origin::default());
        assert_eq!(
            written(&plain),
            json!({ "project_origin": { "address": null, "branch": null, "unpushed": false, "changes": false } })
        );
        let said = Notification::ProjectCloneSaid { id: "c1".into(), text: "Receiving objects:  50%".into() };
        assert_eq!(
            written(&said),
            json!({ "project_clone_said": { "id": "c1", "text": "Receiving objects:  50%" } })
        );
        let done = Notification::ProjectCloneDone { id: "c1".into(), path: None, error: Some("No.".into()) };
        assert_eq!(written(&done), json!({ "project_clone_done": { "id": "c1", "error": "No." } }));

        // The new settings are left out until they are used, and settings
        // from before them still read.
        let old: Settings = serde_json::from_value(json!({ "failover": true })).unwrap();
        assert!(old.projects_dir.is_none() && old.trusted_setup.is_empty());
        let json = written(&Settings::default());
        assert!(json.get("projects_dir").is_none() && json.get("trusted_setup").is_none(), "{json}");
        let mut settings = Settings { projects_dir: Some("/srv/projects".into()), ..Settings::default() };
        settings.trusted_setup.insert("/work/app".into(), "npm ci".into());
        let json = written(&settings);
        assert_eq!(json["projects_dir"], "/srv/projects");
        assert_eq!(json["trusted_setup"], json!({ "/work/app": "npm ci" }));

        // The engine's own lines before a message, and a runner of an older
        // build reading a message that has some.
        let send = RunnerCommand::Send {
            text: "hi".into(),
            prompt: None,
            attachments: Vec::new(),
            note: None,
            lines: vec![EventKind::Info { text: "Brought .env.".into() }],
            by_octet: false,
            hold: false,
            wait_for_helpers: false,
            from_thread: None,
            from_title: None,
        };
        assert_eq!(
            written(&send),
            json!({ "send": { "text": "hi", "prompt": null, "lines": [{ "type": "info", "text": "Brought .env." }] } })
        );
        let old: RunnerCommand = serde_json::from_value(json!({ "send": { "text": "hi" } })).unwrap();
        assert!(matches!(old, RunnerCommand::Send { lines, .. } if lines.is_empty()));
    }

    #[test]
    fn the_ais_browser_tools_and_octets_own_questions_keep_their_shape() {
        // Asked by the thread's tool server: only here, done once, never
        // written down.
        let asked = json!({ "browser_tool": { "thread": "t1", "tool": "browser_open",
            "input": { "url": "https://example.test/?q=secret" } } });
        let request: Request = serde_json::from_value(asked.clone()).unwrap();
        assert_eq!(written(&request), asked);
        assert_eq!((request.access(), request.repeat()), (Access::Here, Repeat::Unwritten));
        let bare: Request =
            serde_json::from_value(json!({ "browser_tool": { "thread": "t1", "tool": "browser_tabs" } }))
                .unwrap();
        assert!(matches!(bare, Request::BrowserTool { input: Value::Null, .. }));
        let answer = Response::BrowserTool { text: "Opened.".into(), error: false, image: None };
        assert_eq!(written(&answer), json!({ "browser_tool": { "text": "Opened.", "error": false } }));
        let with_image = Response::BrowserTool {
            text: "Shot.".into(),
            error: false,
            image: Some(ToolImage { mime: "image/png".into(), data: "iVBORw0KGgo=".into() }),
        };
        let parsed: Response = serde_json::from_value(written(&with_image)).unwrap();
        assert!(matches!(
            parsed,
            Response::BrowserTool {
                ref text,
                error: false,
                image: Some(ToolImage { ref mime, ref data }),
            } if text == "Shot." && mime == "image/png" && data == "iVBORw0KGgo="
        ));
        let old: Response = serde_json::from_value(json!({ "browser_tool": { "text": "x" } })).unwrap();
        assert!(matches!(old, Response::BrowserTool { error: false, image: None, .. }));
        let drag = BrowserAction::Drag { reference: "e1".into(), target: "e2".into() };
        assert_eq!(serde_json::from_value::<BrowserAction>(written(&drag)).unwrap(), drag);
        let rclick = BrowserAction::Click {
            reference: "e3".into(),
            double: false,
            button: Some(BrowserButton::Right),
        };
        assert_eq!(serde_json::from_value::<BrowserAction>(written(&rclick)).unwrap(), rclick);

        // Between the engine and a runner.
        let ask = RunnerCommand::Ask {
            id: "octet-browser-1".into(),
            tool: "browser_open".into(),
            summary: "Open example.test in the browser".into(),
            detail: json!("https://example.test/"),
        };
        assert_eq!(
            written(&ask),
            json!({ "ask": { "id": "octet-browser-1", "tool": "browser_open",
                "summary": "Open example.test in the browser", "detail": "https://example.test/" } })
        );
        let answered = RunnerMessage::Answered {
            id: "octet-browser-1".into(),
            decision: ApprovalDecision::AllowSession,
        };
        assert_eq!(
            written(&answered),
            json!({ "answered": { "id": "octet-browser-1", "decision": "allow_session" } })
        );
        let back: RunnerMessage = serde_json::from_value(written(&answered)).unwrap();
        assert!(matches!(back, RunnerMessage::Answered { decision: ApprovalDecision::AllowSession, .. }));
    }

    #[test]
    fn a_threads_servers_and_its_kept_sign_ins_keep_their_shape() {
        let read = |value: Value| serde_json::from_value::<Request>(value).unwrap();
        // Which servers the thread's programs run: a look, done again.
        let servers = json!({ "browser_servers": { "thread": "t1" } });
        assert_eq!(written(&read(servers.clone())), servers);
        assert_eq!((read(servers.clone()).access(), read(servers).repeat()), (Access::Look, Repeat::Again));
        // The switch, and forgetting: they act, and are safe to do again.
        for act in [
            json!({ "browser_keep": { "thread": "t1", "keep": true } }),
            json!({ "browser_forget": { "thread": "t1" } }),
        ] {
            assert_eq!(written(&read(act.clone())), act);
            assert_eq!(
                (read(act.clone()).access(), read(act.clone()).repeat()),
                (Access::Act, Repeat::Again),
                "{act}"
            );
        }
        let since = DateTime::parse_from_rfc3339("2026-11-20T10:00:00Z").unwrap().with_timezone(&Utc);
        let answer = Response::BrowserServers {
            thread: "t1".into(),
            servers: vec![
                LocalServer { port: 5173, program: "node".into(), since: Some(since) },
                LocalServer { port: 8000, program: String::new(), since: None },
            ],
        };
        assert_eq!(
            written(&answer),
            json!({ "browser_servers": { "thread": "t1", "servers": [
                { "port": 5173, "program": "node", "since": "2026-11-20T10:00:00Z" },
                { "port": 8000, "program": "" }] } })
        );
        let old: Response = serde_json::from_value(json!({ "browser_servers": { "thread": "t1" } })).unwrap();
        assert!(matches!(old, Response::BrowserServers { servers, .. } if servers.is_empty()));
        // A state from an older engine keeps nothing.
        let state: BrowserState =
            serde_json::from_value(json!({ "thread": "t1", "control": "ai", "width": 1280, "height": 800 }))
                .unwrap();
        assert!(!state.kept && !state.kept_any);
        // What the engine tells the helper.
        let place = BrowserOp::Place { thread: "t1".into(), kept: Some("0a1b".into()) };
        assert_eq!(written(&place), json!({ "place": { "thread": "t1", "kept": "0a1b" } }));
        let shared = BrowserOp::Place { thread: "t1".into(), kept: None };
        assert_eq!(written(&shared), json!({ "place": { "thread": "t1" } }));
        let forget = BrowserOp::Forget { project: "0a1b".into() };
        assert_eq!(written(&forget), json!({ "forget": { "project": "0a1b" } }));
        assert!(CAPABILITIES.contains(&"browser_servers") && CAPABILITIES.contains(&"browser_kept"));
    }

    #[test]
    fn the_browser_download_keeps_its_shape() {
        let read = |value: Value| serde_json::from_value::<Request>(value).unwrap();
        let classes = [
            (json!({ "browser_status": {} }), Access::Look, Repeat::Again),
            (json!({ "browser_install": {} }), Access::Act, Repeat::Engine),
            (json!({ "browser_install_cancel": {} }), Access::Act, Repeat::Again),
            (json!({ "browser_remove": {} }), Access::Act, Repeat::Again),
        ];
        for (request, access, repeat) in classes {
            assert_eq!(written(&read(request.clone())), request);
            assert_eq!(
                (read(request.clone()).access(), read(request.clone()).repeat()),
                (access, repeat),
                "{request}"
            );
        }
        let status = BrowserStatus {
            using: None,
            downloaded: None,
            offer: Some(BrowserOffer {
                version: "158.0.8127.36".into(),
                bytes: 214_927_656,
                unpacked: 470_514_394,
                from: "https://storage.googleapis.com/chrome-for-testing-public/158.0.8127.36/win64/chrome-win64.zip"
                    .into(),
                newer: false,
            }),
            cannot: None,
            lacks: vec![BrowserLack {
                kind: "libraries".into(),
                text: "It needs parts.".into(),
                run: Some("sudo apt-get install -y libnss3".into()),
            }],
            installing: Some(BrowserInstall {
                step: BrowserInstallStep::Fetching,
                have: 10,
                total: 214_927_656,
                version: "158.0.8127.36".into(),
                error: None,
            }),
            notes: vec!["Made by Google for testing.".into()],
            machine: "studio".into(),
            system: "windows".into(),
        };
        assert_eq!(
            written(&Response::BrowserStatus(status.clone())),
            json!({ "browser_status": {
                "offer": { "version": "158.0.8127.36", "bytes": 214_927_656u64, "unpacked": 470_514_394u64,
                    "from": "https://storage.googleapis.com/chrome-for-testing-public/158.0.8127.36/win64/chrome-win64.zip" },
                "lacks": [{ "kind": "libraries", "text": "It needs parts.", "run": "sudo apt-get install -y libnss3" }],
                "installing": { "step": "fetching", "have": 10, "total": 214_927_656u64, "version": "158.0.8127.36" },
                "notes": ["Made by Google for testing."],
                "machine": "studio",
                "system": "windows" } })
        );
        let back: Response =
            serde_json::from_value(written(&Response::BrowserStatus(status.clone()))).unwrap();
        assert!(matches!(back, Response::BrowserStatus(back) if back == status));
        // A status with nothing in it is read whole.
        let empty: Response = serde_json::from_value(json!({ "browser_status": {} })).unwrap();
        assert!(matches!(empty, Response::BrowserStatus(empty) if empty == BrowserStatus::default()));
        let found = BrowserFound {
            kind: "edge".into(),
            name: "Microsoft Edge".into(),
            path: PathBuf::from("/opt/edge"),
            version: Some("142.0.1".into()),
        };
        assert_eq!(
            written(&found),
            json!({ "kind": "edge", "name": "Microsoft Edge", "path": "/opt/edge", "version": "142.0.1" })
        );
        let failed = Notification::BrowserInstall(BrowserInstall {
            step: BrowserInstallStep::Failed,
            have: 0,
            total: 0,
            version: "158.0.8127.36".into(),
            error: Some("Nothing was installed.".into()),
        });
        assert_eq!(
            written(&failed),
            json!({ "browser_install": { "step": "failed", "have": 0, "total": 0, "version": "158.0.8127.36",
                "error": "Nothing was installed." } })
        );
        assert!(BrowserInstallStep::Cancelled.ended() && !BrowserInstallStep::Unpacking.ended());
        // What the engine and the helper tell each other.
        assert_eq!(written(&BrowserOp::Install {}), json!({ "install": {} }));
        assert_eq!(written(&BrowserOp::InstallCancel {}), json!({ "install_cancel": {} }));
        assert_eq!(written(&BrowserOp::RemoveDownload {}), json!({ "remove_download": {} }));
        let message: BrowserMessage = serde_json::from_value(
            json!({ "install": { "step": "unpacking", "have": 5, "total": 9, "version": "1" } }),
        )
        .unwrap();
        assert!(matches!(
            message,
            BrowserMessage::Install(BrowserInstall { step: BrowserInstallStep::Unpacking, .. })
        ));
        assert!(CAPABILITIES.contains(&"browser_download"));
    }

    #[test]
    fn defaults_isolation_is_append_only_and_round_trips() {
        // Legacy JSON from an older engine without `isolation` defaults to `Isolation::Auto`.
        let legacy: Defaults = serde_json::from_value(json!({
            "target": { "provider": "claude", "model": "claude-opus-5-5" },
            "account": "a1",
            "permission": "full_auto",
            "profile": null
        }))
        .unwrap();
        assert_eq!(legacy.isolation, Isolation::Auto);
        assert_eq!(legacy.permission, PermissionMode::FullAuto);
        assert_eq!(legacy.account.as_deref(), Some("a1"));

        for iso in [Isolation::Auto, Isolation::Folder, Isolation::Copy] {
            let defaults = Defaults {
                target: Target::new("codex", "gpt-5"),
                account: Some("c1".into()),
                permission: PermissionMode::AcceptEdits,
                profile: Some("night".into()),
                isolation: iso,
            };
            let back: Defaults = serde_json::from_value(written(&defaults)).unwrap();
            assert_eq!(back, defaults);
        }
    }

    #[test]
    fn extra_dirs_requests_round_trip_and_classify() {
        assert!(CAPABILITIES.contains(&"extra_dirs"));

        let thread_req = Request::ThreadExtraDirsSet {
            thread: "t1".into(),
            dirs: vec![PathBuf::from("/extra/one"), PathBuf::from("/extra/two")],
        };
        assert_eq!(thread_req.repeat(), Repeat::Again);
        assert_eq!(thread_req.access(), Access::Act);
        let thread_back: Request = serde_json::from_value(written(&thread_req)).unwrap();
        assert!(matches!(
            thread_back,
            Request::ThreadExtraDirsSet { ref thread, ref dirs }
                if thread == "t1" && dirs == &vec![PathBuf::from("/extra/one"), PathBuf::from("/extra/two")]
        ));

        let project_req = Request::ProjectExtraDirsSet {
            project_dir: PathBuf::from("/proj"),
            dirs: vec![PathBuf::from("/shared/docs")],
        };
        assert_eq!(project_req.repeat(), Repeat::Again);
        assert_eq!(project_req.access(), Access::Act);
        let project_back: Request = serde_json::from_value(written(&project_req)).unwrap();
        assert!(matches!(
            project_back,
            Request::ProjectExtraDirsSet { ref project_dir, ref dirs }
                if project_dir == &PathBuf::from("/proj") && dirs == &vec![PathBuf::from("/shared/docs")]
        ));

        // Append-only: Settings without project_extra_dirs deserializes empty; non-empty round-trips.
        let legacy_settings: Settings = serde_json::from_value(json!({})).unwrap();
        assert!(legacy_settings.project_extra_dirs.is_empty());
        let mut settings = Settings::default();
        settings.project_extra_dirs.insert(PathBuf::from("/proj"), vec![PathBuf::from("/shared/docs")]);
        let settings_back: Settings = serde_json::from_value(written(&settings)).unwrap();
        assert_eq!(settings_back.project_extra_dirs, settings.project_extra_dirs);
    }

    #[test]
    fn auto_compact_settings_precedence_validation_and_round_trip() {
        assert!(CAPABILITIES.contains(&"auto_compact"));
        assert_eq!(AUTO_COMPACT_MIN, 50);
        assert_eq!(AUTO_COMPACT_MAX, 95);

        // Append-only: legacy settings without auto_compact fields default to off.
        let legacy: Settings = serde_json::from_value(json!({})).unwrap();
        assert_eq!(legacy.auto_compact_percent, None);
        assert!(legacy.auto_compact_by_provider.is_empty());
        assert_eq!(legacy.auto_compact_for("claude"), None);
        assert!(legacy.validate_auto_compact().is_ok());

        // Global threshold applies to all providers without an override.
        let mut settings = Settings { auto_compact_percent: Some(80), ..Settings::default() };
        assert_eq!(settings.auto_compact_for("claude"), Some(80));
        assert_eq!(settings.auto_compact_for("codex"), Some(80));

        // Per-provider Some(None) disables even when global is set.
        settings.auto_compact_by_provider.insert("codex".into(), None);
        assert_eq!(settings.auto_compact_for("codex"), None);
        assert_eq!(settings.auto_compact_for("claude"), Some(80));

        // Per-provider Some(Some(p)) overrides global.
        settings.auto_compact_by_provider.insert("claude".into(), Some(90));
        assert_eq!(settings.auto_compact_for("claude"), Some(90));
        assert_eq!(settings.auto_compact_for("antigravity"), Some(80));

        // Round-trips cleanly (including explicit null value in map).
        let back: Settings = serde_json::from_value(written(&settings)).unwrap();
        assert_eq!(back.auto_compact_percent, Some(80));
        assert_eq!(back.auto_compact_by_provider.get("codex"), Some(&None));
        assert_eq!(back.auto_compact_by_provider.get("claude"), Some(&Some(90)));

        // Validation: 50 and 95 are allowed; 49 and 96 are rejected.
        for ok in [50, 80, 95] {
            let s = Settings { auto_compact_percent: Some(ok), ..Settings::default() };
            assert!(s.validate_auto_compact().is_ok(), "{ok}");
        }
        for bad in [0, 49, 96, 100] {
            let global_bad = Settings { auto_compact_percent: Some(bad), ..Settings::default() };
            assert!(global_bad.validate_auto_compact().is_err(), "global {bad}");
            let mut prov_bad = Settings::default();
            prov_bad.auto_compact_by_provider.insert("claude".into(), Some(bad));
            assert!(prov_bad.validate_auto_compact().is_err(), "provider {bad}");
        }
    }

    #[test]
    fn computer_use_protocol_round_trips_and_classifies() {
        assert!(CAPABILITIES.contains(&"computer_use"));

        // Per-machine Settings defaults & append-only deserialization.
        let defaults = Settings::default();
        assert!(!defaults.computer_use);
        assert!(!defaults.computer_use_remote);
        assert_eq!(defaults.computer_use_mode, ComputerMode::Scoped);
        assert!(defaults.computer_use_mode.is_default());
        assert!(!ComputerMode::VirtualDesktop.is_default());
        assert!(!ComputerMode::Sandbox.is_default());
        assert!(defaults.computer_excluded_apps.is_empty());

        // Strictly per-machine: none of these may be in shared::SETTINGS.
        for local in ["computer_use", "computer_use_remote", "computer_use_mode", "computer_excluded_apps"] {
            assert!(!crate::shared::SETTINGS.contains(&local), "{local} must not be shared");
        }

        let legacy: Settings = serde_json::from_value(json!({})).unwrap();
        assert!(!legacy.computer_use);
        assert!(!legacy.computer_use_remote);
        assert_eq!(legacy.computer_use_mode, ComputerMode::Scoped);
        assert!(legacy.computer_excluded_apps.is_empty());

        // Default fields are omitted on wire; non-default values round-trip.
        let default_json = written(&defaults);
        assert!(default_json.get("computer_use").is_none());
        assert!(default_json.get("computer_use_remote").is_none());
        assert!(default_json.get("computer_use_mode").is_none());
        assert!(default_json.get("computer_excluded_apps").is_none());

        let custom = Settings {
            computer_use: true,
            computer_use_remote: true,
            computer_use_mode: ComputerMode::VirtualDesktop,
            computer_excluded_apps: vec!["1Password".into(), "KeePassXC".into()],
            ..Settings::default()
        };
        let custom_back: Settings = serde_json::from_value(written(&custom)).unwrap();
        assert_eq!(custom_back, custom);

        // All 10 Request variants: serde round-trip + exact repeat() & access().
        let requests = vec![
            (Request::ComputerStatus {}, Repeat::Again, Access::Look),
            (
                Request::ComputerWindows { thread: Some("t1".into()), include_virtual: true },
                Repeat::Again,
                Access::Look,
            ),
            (Request::ComputerState { thread: "t1".into() }, Repeat::Again, Access::Look),
            (
                Request::ComputerFollow {
                    thread: "t1".into(),
                    window: Some("w1".into()),
                    width: 1280,
                    height: 720,
                },
                Repeat::Again,
                Access::Look,
            ),
            (Request::ComputerUnfollow { thread: "t1".into() }, Repeat::Again, Access::Look),
            (Request::ComputerFrameAck { thread: "t1".into(), seq: 42 }, Repeat::Again, Access::Look),
            (
                Request::ComputerControl {
                    thread: "t1".into(),
                    control: ComputerControlAction::RevokeApp { app: "Notepad".into() },
                },
                Repeat::Again,
                Access::Act,
            ),
            (
                Request::ComputerInput {
                    thread: "t1".into(),
                    window: "w1".into(),
                    input: ComputerInput::Click { x: 10, y: 20, button: "left".into(), count: 2 },
                },
                Repeat::Unwritten,
                Access::Act,
            ),
            (
                Request::ComputerSandbox {
                    sandbox: ComputerSandboxAction::Start {
                        backend: "docker".into(),
                        project_dir: Some(PathBuf::from("/work/app")),
                        network: false,
                        read_only_project: true,
                    },
                },
                Repeat::Unwritten,
                Access::Act,
            ),
            (
                Request::ComputerTool {
                    thread: "t1".into(),
                    name: "computer_snapshot".into(),
                    input: json!({ "window": "w1" }),
                },
                Repeat::Unwritten,
                Access::Here,
            ),
        ];

        for (req, expected_repeat, expected_access) in requests {
            assert_eq!(req.repeat(), expected_repeat, "{req:?}");
            assert_eq!(req.access(), expected_access, "{req:?}");
            let serialized = written(&req);
            let back: Request = serde_json::from_value(serialized.clone()).unwrap();
            assert_eq!(written(&back), serialized);
        }

        // Control, input, and sandbox enum variants round-trip with tags.
        for control in [
            ComputerControlAction::TakeOver,
            ComputerControlAction::HandBack,
            ComputerControlAction::Pause,
            ComputerControlAction::EmergencyStop,
            ComputerControlAction::RevokeApp { app: "Calculator".into() },
            ComputerControlAction::RevokeAll,
        ] {
            let back: ComputerControlAction = serde_json::from_value(written(&control)).unwrap();
            assert_eq!(back, control);
        }
        for input in [
            ComputerInput::Click { x: 1, y: 2, button: "right".into(), count: 1 },
            ComputerInput::Move { x: 50, y: 60 },
            ComputerInput::Scroll { x: 50, y: 60, dx: 0, dy: -120 },
            ComputerInput::Type { text: "hello".into() },
            ComputerInput::Key { key: "Enter".into(), modifiers: vec!["ctrl".into()] },
        ] {
            let back: ComputerInput = serde_json::from_value(written(&input)).unwrap();
            assert_eq!(back, input);
        }
        for sandbox in [
            ComputerSandboxAction::Start {
                backend: "xvfb".into(),
                project_dir: None,
                network: true,
                read_only_project: false,
            },
            ComputerSandboxAction::Stop,
            ComputerSandboxAction::Status,
        ] {
            let back: ComputerSandboxAction = serde_json::from_value(written(&sandbox)).unwrap();
            assert_eq!(back, sandbox);
        }

        // Response & Notification round-trips.
        let window = ComputerWindow {
            id: "w1".into(),
            app: "Notepad".into(),
            exe: "notepad.exe".into(),
            title: "Untitled - Notepad".into(),
            pid: 1234,
            bounds: ComputerRect { x: 10, y: 20, width: 800, height: 600 },
            focused: true,
            minimized: false,
            virtual_desktop: false,
            approved: true,
            sentinel: Some("sig-1".into()),
        };
        let status = ComputerStatus {
            enabled: true,
            remote_allowed: false,
            mode: ComputerMode::Sandbox,
            os: "windows".into(),
            accessibility_ready: true,
            screen_capture_ready: true,
            input_ready: true,
            virtual_desktop_ready: true,
            sandbox_backends: vec!["docker".into()],
            missing_tools: Vec::new(),
            permissions_hint: Some("All set.".into()),
            active_thread: Some("t1".into()),
            active_app: Some("Notepad".into()),
            sandbox_active: true,
            sandbox_backend: Some("docker".into()),
            sandbox_display: Some(":99".into()),
            sandbox_note: "Running".into(),
        };
        let state = ComputerState {
            enabled: true,
            mode: ComputerMode::Scoped,
            holder: ComputerHolder::Ai,
            active_window: Some(window.clone()),
            approved_apps: vec!["Notepad".into()],
            lock_owner: Some("t1".into()),
            lock_owner_title: Some("Fix UI".into()),
            last_action: Some("Clicked Save".into()),
            paused_reason: None,
            sandbox_active: false,
            sandbox_backend: None,
            sandbox_display: None,
            note: Some("Active".into()),
        };

        let responses = vec![
            Response::ComputerStatus(status.clone()),
            Response::ComputerWindows { windows: vec![window.clone()] },
            Response::ComputerState(state.clone()),
            Response::ComputerTool { text: "Clicked button.".into(), error: false, image: None },
            Response::ComputerTool {
                text: "Captured screenshot.".into(),
                error: false,
                image: Some(ToolImage { mime: "image/png".into(), data: "iVBORw0=".into() }),
            },
        ];
        for resp in responses {
            let serialized = written(&resp);
            let back: Response = serde_json::from_value(serialized.clone()).unwrap();
            assert_eq!(written(&back), serialized);
        }

        let notifications = vec![
            Notification::ComputerState { thread: "t1".into(), state },
            Notification::ComputerFrame {
                thread: "t1".into(),
                seq: 7,
                width: 640,
                height: 360,
                window: "w1".into(),
                mime: "image/jpeg".into(),
                data: "AQID".into(),
            },
            Notification::ComputerAlert {
                active: true,
                thread: Some("t1".into()),
                app: Some("Notepad".into()),
                message: Some("AI is controlling Notepad".into()),
            },
            Notification::ComputerAlert { active: false, thread: None, app: None, message: None },
        ];
        for notif in notifications {
            let serialized = written(&notif);
            let back: Notification = serde_json::from_value(serialized.clone()).unwrap();
            assert_eq!(written(&back), serialized);
        }
    }

    #[test]
    fn tool_search_settings_and_runner_config_serde_defaults_and_round_trip() {
        let settings: Settings = serde_json::from_value(json!({})).unwrap();
        assert!(!settings.tool_search_api);
        assert!(!settings.claude_tool_search);
        assert!(!settings.mcp_tool_gateway);

        let serialized = serde_json::to_value(&settings).unwrap();
        for key in ["tool_search_api", "claude_tool_search", "mcp_tool_gateway"] {
            assert!(serialized.get(key).is_none(), "{key} should be omitted when false");
        }

        let enabled = Settings {
            tool_search_api: true,
            claude_tool_search: true,
            mcp_tool_gateway: true,
            ..Settings::default()
        };
        let serialized_enabled = serde_json::to_value(&enabled).unwrap();
        for key in ["tool_search_api", "claude_tool_search", "mcp_tool_gateway"] {
            assert_eq!(serialized_enabled[key], json!(true), "{key}");
        }
        let round_trip: Settings = serde_json::from_value(serialized_enabled).unwrap();
        assert!(round_trip.tool_search_api);
        assert!(round_trip.claude_tool_search);
        assert!(round_trip.mcp_tool_gateway);

        let runner: RunnerConfig = serde_json::from_value(json!({
            "thread": "t1",
            "project_dir": "/work/app",
            "target": { "provider": "codex", "model": "gpt-5" }
        }))
        .unwrap();
        assert!(!runner.computer_use);
        assert!(!runner.tool_search_api);
        assert!(!runner.claude_tool_search);
        assert!(!runner.mcp_tool_gateway);

        let serialized_runner = serde_json::to_value(&runner).unwrap();
        for key in ["computer_use", "tool_search_api", "claude_tool_search", "mcp_tool_gateway"] {
            assert!(serialized_runner.get(key).is_none(), "{key} should be omitted when false");
        }

        let mut runner_enabled = runner;
        runner_enabled.computer_use = true;
        runner_enabled.tool_search_api = true;
        runner_enabled.claude_tool_search = true;
        runner_enabled.mcp_tool_gateway = true;
        let serialized_runner_enabled = serde_json::to_value(&runner_enabled).unwrap();
        for key in ["computer_use", "tool_search_api", "claude_tool_search", "mcp_tool_gateway"] {
            assert_eq!(serialized_runner_enabled[key], json!(true), "{key}");
        }
        let runner_round_trip: RunnerConfig = serde_json::from_value(serialized_runner_enabled).unwrap();
        assert!(runner_round_trip.computer_use);
        assert!(runner_round_trip.tool_search_api);
        assert!(runner_round_trip.claude_tool_search);
        assert!(runner_round_trip.mcp_tool_gateway);
    }
}
