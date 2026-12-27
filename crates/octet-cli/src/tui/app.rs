//! What the terminal screen knows and does: the threads, the open chat, the
//! typing box, the pop-ups, and what every key and command means.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use crossterm::event::{Event as TermEvent, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use octet_accounts::sign_in_providers;
use octet_backend::provider::{api_provider, resolve_provider, API_PROVIDERS};
use octet_core::event::ApprovalDecision;
use octet_core::model::{
    Account, Attachment, CommandInfo as SlashName, Isolation, ModelInfo, PermissionMode, Profile,
    ProviderCatalog, Target, ThreadMeta, ThreadStatus, MAX_ATTACHMENTS,
};
use octet_core::proto::{
    ComputerControlAction, ComputerSandboxAction, ComputerState, ComputerStatus, Defaults, DiffView,
    Notification, Proposal, Settings, ThreadSnapshot,
};
use octet_engine::{Client, NewThread};
use tokio::sync::mpsc;

use super::input::Input;
use super::menu::{Choice, Mark, Menu, Row};
use super::transcript::{read_answer, Transcript};
use crate::common::{ago, find_account, resolve_target, short_id, spend_summary, usage_summary};
use crate::info::family_order;
use crate::settings::{make_profile, rows_summary, set_agent_model, split_rows, switch, SWITCHES};
use crate::skills::switch_skill;

mod automation;
mod library;

const INFO_SHOWN: Duration = Duration::from_secs(5);
const ERROR_SHOWN: Duration = Duration::from_secs(10);
/// News about a thread that is not on screen stays a little longer.
const ALERT_SHOWN: Duration = Duration::from_secs(15);
/// Keys closer together than this were pasted, not typed.
const PASTE_GAP: Duration = Duration::from_millis(30);
const MENU_HINT: &str = "↑↓ move · Enter choose · Esc cancel";
/// The account menu's row for API keys; it explains rather than connects.
const ADD_API_KEY: &str = "api-key";
/// What `/commit` says when it has no message (and no suggestion came).
const COMMIT_NEEDS_A_MESSAGE: &str = "Say what the commit is about: /commit Fix the login page";
const NO_ACCOUNT: &str = "Connect an account first: /account add claude   (or: /account add codex)";

/// [`NO_ACCOUNT`], or, when this screen shows another computer's Octet
/// (`--on`), where an account is connected instead: there.
fn no_account() -> String {
    match crate::reach::machine() {
        Some(name) => format!(
            "No account is connected on {name} yet. Add one on {name} with: octet account add claude   (or: \
             octet account add codex)"
        ),
        None => NO_ACCOUNT.to_string(),
    }
}

pub struct CommandInfo {
    pub name: &'static str,
    pub args: &'static str,
    pub about: &'static str,
}

const fn command(name: &'static str, args: &'static str, about: &'static str) -> CommandInfo {
    CommandInfo { name, args, about }
}

/// One line of the hints shown while a `/command` is being typed.
pub struct Hint {
    pub name: String,
    pub args: &'static str,
    pub about: String,
}

pub const COMMANDS: &[CommandInfo] = &[
    command("new", "", "Start a new thread"),
    command("model", "[name]", "Choose the model, effort and options"),
    command("account", "[name | add | pause | resume]", "Switch, connect or set aside an account"),
    command("profile", "[name | set | remove]", "Model Profiles: lists of models for long tasks"),
    command("permissions", "[mode]", "How much the AI may do without asking"),
    command("steer", "[text]", "Push a message into the running work right now"),
    command("unqueue", "[number]", "Remove a queued message"),
    command("edit-queued", "<number> <text>", "Change a queued message before it is sent"),
    command("resume", "", "Send the queued messages that are held after a stop"),
    command("stop", "", "Stop the running work"),
    command("continue", "", "Carry on now, when Octet is waiting to carry on by itself"),
    command("cancel-wait", "", "Do not carry on by itself: stop waiting for the limit or the connection"),
    command("rename", "<title>", "Rename this thread"),
    command("archive", "", "Archive this thread"),
    command("unarchive", "<thread>", "Bring an archived thread back"),
    command("isolation", "[auto | folder | copy]", "Where this thread works: the folder or its own copy"),
    command("diff", "", "List the files this thread changed"),
    command("commit", "[message]", "Commit what this thread changed (no message: a suggestion to edit)"),
    command("push", "", "Send this thread's branch to GitHub"),
    command("pr", "[title]", "Open a pull request for this thread's branch"),
    command("merge", "", "Bring this thread's own copy into the project folder"),
    command("rewind", "", "Go back to an earlier message: undo what came after it"),
    command("fork", "", "Start a new thread from where this one stands"),
    command("compact", "", "Summarise the conversation so far to free up memory"),
    command("clear", "", "Start a new conversation here: the AI forgets what was said"),
    command("attach", "<file> | clear", "Send a file or a picture along with your next message"),
    command("mcp", "", "Your tool servers and whether the AI is offered them"),
    command("computer", "[status | on | off | stop]", "Desktop Computer Use status and emergency stop"),
    command("skills", "", "The skills the AI can use here; switch them on or off"),
    command("remember", "<text>", "Remember something about this project for later"),
    command("memory", "", "Show what is remembered about this project"),
    command("threads", "", "Go to the thread list"),
    command("search", "<words>", "Look for words in your threads and open one"),
    command("pin", "", "Keep this thread at the top of the list"),
    command("unpin", "", "Let this thread go back among the others"),
    command("export", "[file]", "Save this conversation as a Markdown file"),
    command("usage", "[days]", "What was used lately, per model and account"),
    command("import", "[claude | codex]", "Bring in a chat from Claude Code or Codex"),
    command("automations", "", "What Octet does by itself on a schedule, and when next"),
    command("settings", "[name on|off]", "Show or change Octet's switches"),
    command("agents", "[model <agent> <model>]", "Agents the AI can hand jobs to, and their models"),
    command("update", "", "Install the newest version of Octet"),
    command("help", "", "Show keys and commands"),
    command("quit", "", "Close this window (threads keep working)"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Input,
    Sidebar,
}

/// Something only the screen's main loop can do.
pub enum Action {
    Quit,
    /// Leave the screen for a moment and run a provider's sign-in.
    AddAccount(String),
    Update,
}

/// The outcome of something that takes a while (git), done off to the side
/// so that the screen stays usable meanwhile.
pub enum Side {
    /// One sentence saying what happened, or why it did not.
    Told(Result<String, String>),
    /// What a thread changed.
    Changes(Result<DiffView, String>),
    /// A new thread started from another one.
    Forked(Result<Box<ThreadSnapshot>, String>),
    /// What a search for these words found.
    Found(Result<(String, Vec<octet_core::proto::SearchHit>), String>),
    /// The chats of other programs that can be brought in.
    Chats(Result<Vec<octet_core::proto::ImportableChat>, String>),
    /// A thread made from one of those chats.
    Imported(Result<Box<ThreadSnapshot>, String>),
    /// A suggestion for `/commit` or `/pr` (the command and its text), or
    /// `None` when there is none this time.
    Proposed { command: &'static str, text: Option<String>, thread: String },
}

pub struct Notice {
    pub text: String,
    pub error: bool,
    until: Instant,
}

pub struct App {
    cwd: PathBuf,
    client: Client,
    /// Threads that are not archived, newest first.
    pub threads: Vec<ThreadSnapshot>,
    pub accounts: Vec<Account>,
    pub catalog: Vec<ProviderCatalog>,
    pub profiles: Vec<Profile>,
    pub settings: Settings,
    /// The skills and the user's own commands that can be typed as `/name`
    /// in front of a message in the open thread's project.
    slash_names: Vec<SlashName>,
    /// The open thread. `None` is a new thread that exists once its first
    /// message is sent.
    pub current: Option<String>,
    /// Settings of the thread about to be created.
    draft: Defaults,
    draft_touched: bool,
    /// Where the thread about to be created is to work.
    draft_isolation: Isolation,
    side: mpsc::UnboundedSender<Side>,
    side_results: Option<mpsc::UnboundedReceiver<Side>>,
    /// The conversation of every thread opened in this window.
    pub views: HashMap<String, Transcript>,
    /// Latest live Computer Use state received per thread.
    pub computer_states: HashMap<String, ComputerState>,
    /// Unsent typed drafts per thread (or `"__new__"` for the new thread).
    drafts: HashMap<String, String>,
    /// Threads that finished or asked something while not on screen.
    pub unread: HashSet<String>,
    pub input: Input,
    /// The files that go with the next message (`/attach`).
    pub attached: Vec<Attachment>,
    pub focus: Focus,
    /// 0 is "New thread"; thread `n` of the list is `n + 1`.
    pub sidebar_index: usize,
    pub show_sidebar: bool,
    /// Whether the thread list fits on screen (set while drawing).
    pub sidebar_visible: bool,
    pub menu: Option<Menu>,
    pub help: bool,
    /// Lines the help is scrolled down.
    pub help_scroll: usize,
    pub notice: Option<Notice>,
    /// Ring the terminal's bell: something wants the user's attention.
    pub bell: bool,
    /// A newer version of Octet that can be installed.
    pub update: Option<String>,
    /// Lines scrolled up from the newest text.
    pub scroll: usize,
    /// Height of the conversation area (set while drawing).
    pub page: usize,
    pub tick: u64,
    pub action: Option<Action>,
    last_key: Instant,
}

impl App {
    pub async fn start(cwd: &Path, client: Client) -> Result<Self> {
        let (side, side_results) = mpsc::unbounded_channel();
        let mut app = Self {
            cwd: cwd.to_path_buf(),
            client,
            threads: Vec::new(),
            accounts: Vec::new(),
            catalog: Vec::new(),
            profiles: Vec::new(),
            settings: Settings::default(),
            slash_names: Vec::new(),
            current: None,
            draft: Defaults::default(),
            draft_touched: false,
            draft_isolation: Isolation::Auto,
            side,
            side_results: Some(side_results),
            views: HashMap::new(),
            computer_states: HashMap::new(),
            drafts: HashMap::new(),
            unread: HashSet::new(),
            input: Input::default(),
            attached: Vec::new(),
            focus: Focus::Input,
            sidebar_index: 0,
            show_sidebar: true,
            sidebar_visible: false,
            menu: None,
            help: false,
            help_scroll: 0,
            notice: None,
            bell: false,
            update: None,
            scroll: 0,
            page: 10,
            tick: 0,
            action: None,
            last_key: Instant::now(),
        };
        app.refresh().await?;
        // Set by a window that closed to reopen on a new version.
        if let Ok(thread) = std::env::var(RESUME_THREAD) {
            std::env::remove_var(RESUME_THREAD);
            let _ = app.open(&thread).await;
        }
        if let Ok(text) = std::env::var(RESUME_DRAFT) {
            std::env::remove_var(RESUME_DRAFT);
            app.input.set(&text);
        }
        if std::env::var_os(RESUMED).is_some() {
            std::env::remove_var(RESUMED);
            // Stays until something else is shown: the update may have
            // happened while nobody was looking.
            let version = octet_core::version();
            app.announce(format!("Octet was updated. This window now runs version {version}."), false);
        }
        Ok(app)
    }

    /// Where the outcomes of work done off to the side arrive. The screen's
    /// main loop takes this once and hands each outcome to [`Self::on_side`].
    pub fn side_results(&mut self) -> mpsc::UnboundedReceiver<Side> {
        self.side_results.take().unwrap_or_else(|| mpsc::unbounded_channel().1)
    }

    pub async fn on_side(&mut self, side: Side) {
        match side {
            side @ (Side::Found(_) | Side::Chats(_) | Side::Imported(_)) => self.on_library_side(side).await,
            Side::Told(Ok(text)) => {
                self.notice = Some(Notice { text, error: false, until: Instant::now() + ALERT_SHOWN });
            }
            Side::Changes(Ok(diff)) if diff.files.is_empty() => self.say("No file has changed."),
            Side::Changes(Ok(diff)) => {
                self.notice = None;
                let rows = diff
                    .files
                    .iter()
                    .map(|file| Row::new(file.path.clone(), file.status.clone(), Mark::None, Choice::Nothing))
                    .collect();
                let title = match &diff.branch {
                    Some(branch) => format!("Changed files · {branch}"),
                    None => "Changed files".to_string(),
                };
                let hint = "↑↓ move · Esc close · the changes themselves: octet diff <thread>";
                self.menu = Some(Menu::new(title, hint, rows, None));
            }
            Side::Forked(Ok(fork)) => {
                let (id, title) = (fork.meta.id.clone(), fork.meta.title.clone());
                self.upsert(*fork);
                match self.open(&id).await {
                    Ok(()) => self.say(format!("This is the fork: {title}")),
                    Err(err) => self.fail(err),
                }
            }
            Side::Proposed { command, text: Some(text), .. } => {
                self.notice = None;
                // Only ever into the box, for the person to edit and send:
                // never over what was typed meanwhile.
                if self.input.is_empty() {
                    self.input.set(&format!("/{command} {text}"));
                    self.say("A suggestion is in the box: edit it, then press Enter.");
                } else {
                    self.say(format!("A suggestion came, but you were typing: /{command} {text}"));
                }
            }
            Side::Proposed { command: "pr", text: None, thread } => {
                // As before suggestions: the thread's name is the title.
                let client = self.client.clone();
                self.aside("Opening a pull request…", async move {
                    Side::Told(client.pull_request(&thread, "").await.map_err(|err| format!("{err:#}")))
                });
            }
            Side::Proposed { text: None, .. } => self.fail(COMMIT_NEEDS_A_MESSAGE),
            Side::Told(Err(err)) | Side::Changes(Err(err)) | Side::Forked(Err(err)) => self.fail(err),
        }
    }

    /// Whether `/commit` and `/pr` without a text ask a small model for one.
    fn suggests(&self) -> bool {
        self.settings.written_names && self.client.can("written_texts")
    }

    /// Ask for a suggestion for `/commit` or `/pr`, off to the side.
    fn propose(&mut self, thread: String, command: &'static str) {
        let what = if command == "pr" { Proposal::PullRequest } else { Proposal::Commit };
        let client = self.client.clone();
        let doing =
            if command == "pr" { "Writing a pull request title…" } else { "Writing a commit message…" };
        self.aside(doing, async move {
            let text = client.propose(&thread, what).await.ok().flatten().map(|(title, body)| match what {
                // A commit message is the whole of it; a pull request's title is its first line only.
                Proposal::Commit if !body.trim().is_empty() => format!("{title}\n\n{body}"),
                _ => title,
            });
            Side::Proposed { command, text, thread }
        });
    }

    /// Do something that takes a while without holding the screen up.
    fn aside(&mut self, doing: &str, work: impl std::future::Future<Output = Side> + Send + 'static) {
        self.announce(doing, false);
        let side = self.side.clone();
        tokio::spawn(async move {
            let _ = side.send(work.await);
        });
    }

    /// What a window reopening after an update should come back to.
    pub fn remember_for_reopen(&self) {
        std::env::set_var(RESUMED, "1");
        if let Some(thread) = &self.current {
            std::env::set_var(RESUME_THREAD, thread);
        }
        if !self.input.text().is_empty() {
            std::env::set_var(RESUME_DRAFT, self.input.text());
        }
    }

    async fn refresh(&mut self) -> Result<()> {
        self.threads = self.client.threads(false).await?;
        self.sort_threads();
        // Connect's copy of a machine that is off only reads: it has no
        // accounts, models or settings to give.
        if self.client.can(octet_connect::wire::MIRROR) {
            return Ok(());
        }
        self.accounts = self.client.accounts().await?;
        self.catalog = self.client.catalog(false).await?;
        self.profiles = self.client.profiles().await?;
        self.settings = self.client.settings().await?;
        self.refresh_defaults().await;
        self.refresh_slash_names().await;
        Ok(())
    }

    /// Ask which skills and commands of the user's can be typed as `/name`
    /// where the open thread works.
    async fn refresh_slash_names(&mut self) {
        let project_dir = self.project_dir().to_path_buf();
        if let Ok(names) = self.client.commands(Some(&project_dir)).await {
            self.slash_names = names;
        }
    }

    /// Keep the new-thread settings in step with the engine, unless the user
    /// chose them and they still make sense.
    async fn refresh_defaults(&mut self) {
        // A profile picks its accounts itself.
        let account_gone = self.draft.profile.is_none()
            && match &self.draft.account {
                Some(id) => !self.accounts.iter().any(|account| &account.id == id),
                None => !self.accounts.is_empty(),
            };
        if self.draft_touched && !account_gone {
            return;
        }
        if let Ok(defaults) = self.client.defaults().await {
            self.draft_isolation = defaults.isolation;
            self.draft = defaults;
            self.draft_touched = false;
        }
    }

    /// Use a new connection after the engine restarted, and catch up on
    /// what happened meanwhile.
    pub async fn reattach(&mut self, client: Client) -> Result<()> {
        self.client = client;
        let open: Vec<(String, u64)> =
            self.views.iter().map(|(id, view)| (id.clone(), view.next_seq())).collect();
        for (id, from) in open {
            match self.client.subscribe(&id, from).await {
                Ok((snapshot, events)) => {
                    if let Some(view) = self.views.get_mut(&id) {
                        for event in &events {
                            view.apply(event);
                        }
                    }
                    self.upsert(snapshot);
                }
                Err(_) => {
                    self.views.remove(&id);
                }
            }
        }
        self.refresh().await
    }

    // ───────────────────────── what is on screen ─────────────────────────

    pub fn thread(&self) -> Option<&ThreadSnapshot> {
        let id = self.current.as_deref()?;
        self.threads.iter().find(|thread| thread.meta.id == id)
    }

    pub fn target(&self) -> &Target {
        self.thread().map(|thread| &thread.meta.target).unwrap_or(&self.draft.target)
    }

    pub fn account(&self) -> Option<&Account> {
        let id = match self.thread() {
            Some(thread) => thread.meta.account.as_deref(),
            None => self.draft.account.as_deref(),
        }?;
        self.accounts.iter().find(|account| account.id == id)
    }

    /// The Model Profile the thread follows, if it follows one.
    pub fn profile(&self) -> Option<&str> {
        match self.thread() {
            Some(thread) => thread.meta.profile.as_deref(),
            None => self.draft.profile.as_deref(),
        }
    }

    /// The model in use, for the bottom line.
    pub fn model_label(&self) -> String {
        match (self.profile(), self.thread()) {
            (Some(alias), Some(thread)) => format!("{alias}: {}", thread.meta.target.label()),
            (Some(alias), None) => format!("profile {alias}"),
            (None, _) => self.target().label(),
        }
    }

    pub fn permission(&self) -> PermissionMode {
        self.thread().map(|thread| thread.meta.permission).unwrap_or(self.draft.permission)
    }

    pub fn project_dir(&self) -> &Path {
        self.thread().map(|thread| thread.meta.project_dir.as_path()).unwrap_or(&self.cwd)
    }

    /// The folder the open thread works in: its own copy when it has one.
    fn work_dir(&self) -> &Path {
        self.thread().map(|thread| thread.meta.work_dir()).unwrap_or(&self.cwd)
    }

    pub fn busy(&self) -> bool {
        self.thread().is_some_and(|thread| thread.meta.status.is_busy())
    }

    /// Commands matching what is being typed, for the hints above the box:
    /// Octet's own, then the skills and the user's own commands.
    pub fn command_hints(&self) -> Vec<Hint> {
        let Some(typed) = self.input.text().strip_prefix('/') else { return Vec::new() };
        if typed.contains(char::is_whitespace) {
            return Vec::new();
        }
        let own = COMMANDS.iter().filter(|command| command.name.starts_with(typed)).map(|command| Hint {
            name: command.name.to_string(),
            args: command.args,
            about: command.about.to_string(),
        });
        let typed_out = self.typed_out().filter(|name| name.name.starts_with(typed)).map(|name| Hint {
            name: name.name.clone(),
            args: "[request]",
            // Where it comes from and what it is: `built-in skill · …`.
            about: format!("{} {} · {}", name.source, name.kind, name.description),
        });
        own.chain(typed_out).collect()
    }

    /// The skills and commands of the user's that are sent as messages. One
    /// with the name of a command of Octet's own cannot be reached from here.
    fn typed_out(&self) -> impl Iterator<Item = &SlashName> {
        self.slash_names.iter().filter(|name| !COMMANDS.iter().any(|command| command.name == name.name))
    }

    fn say(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice { text: text.into(), error: false, until: Instant::now() + INFO_SHOWN });
    }

    fn fail(&mut self, err: impl std::fmt::Display) {
        self.notice =
            Some(Notice { text: format!("{err:#}"), error: true, until: Instant::now() + ERROR_SHOWN });
    }

    /// Show a message that stays until something replaces it.
    pub fn announce(&mut self, text: impl Into<String>, error: bool) {
        let shown = if error { ERROR_SHOWN } else { Duration::from_secs(600) };
        self.notice = Some(Notice { text: text.into(), error, until: Instant::now() + shown });
    }

    /// Called ten times a second. True when the screen must be redrawn.
    pub fn on_tick(&mut self) -> bool {
        self.tick += 1;
        let expired = self.notice.as_ref().is_some_and(|notice| notice.until <= Instant::now());
        if expired {
            self.notice = None;
        }
        expired || self.threads.iter().any(|thread| thread.meta.status == ThreadStatus::Running)
    }

    // ───────────────────────── threads ─────────────────────────

    fn sort_threads(&mut self) {
        self.threads.retain(|thread| !thread.meta.archived);
        // Pinned ones first, then the newest.
        self.threads.sort_by(|a, b| {
            (b.meta.pinned.cmp(&a.meta.pinned))
                .then(b.meta.created_at.cmp(&a.meta.created_at))
                .then(b.meta.id.cmp(&a.meta.id))
        });
        // Sub-agents go right below the thread that started them.
        let place: HashMap<String, usize> = family_order(&self.threads)
            .into_iter()
            .enumerate()
            .map(|(index, thread)| (thread.meta.id.clone(), index))
            .collect();
        self.threads.sort_by_key(|thread| place.get(&thread.meta.id).copied());
        self.sync_sidebar();
    }

    fn sync_sidebar(&mut self) {
        if self.focus == Focus::Sidebar {
            self.sidebar_index = self.sidebar_index.min(self.threads.len());
            return;
        }
        self.sidebar_index = match &self.current {
            Some(id) => {
                self.threads.iter().position(|thread| &thread.meta.id == id).map_or(0, |index| index + 1)
            }
            None => 0,
        };
    }

    /// A thread that was archived or deleted leaves the list (and the
    /// screen, when it is the one shown).
    fn remove_thread(&mut self, id: &str) {
        self.threads.retain(|thread| thread.meta.id != id);
        self.views.remove(id);
        self.computer_states.remove(id);
        self.drafts.remove(id);
        self.unread.remove(id);
        if self.current.as_deref() == Some(id) {
            self.current = None;
            let restored = self.drafts.get(NEW_DRAFT_KEY).map(String::as_str).unwrap_or("");
            self.input.set(restored);
            self.scroll = 0;
        }
        self.sync_sidebar();
    }

    fn upsert(&mut self, snapshot: ThreadSnapshot) {
        let id = snapshot.meta.id.clone();
        if snapshot.meta.archived {
            self.remove_thread(&id);
            return;
        }
        let on_screen = self.current.as_deref() == Some(id.as_str());
        match self.threads.iter_mut().find(|thread| thread.meta.id == id) {
            Some(existing) => {
                let before = existing.meta.status;
                let now = snapshot.meta.status;
                let interrupted = snapshot.meta.last_stop == Some(octet_core::event::StopReason::Interrupted);
                let finished = before.is_busy() && !now.is_busy() && !interrupted;
                let asks = now == ThreadStatus::WaitingApproval && before != ThreadStatus::WaitingApproval;
                if (finished || asks) && !on_screen && snapshot.meta.parent.is_none() {
                    self.unread.insert(id);
                }
                // Pinning or unpinning moves the thread in the list.
                let moved = existing.meta.pinned != snapshot.meta.pinned;
                *existing = snapshot;
                if moved {
                    self.sort_threads();
                }
            }
            None => {
                self.threads.push(snapshot);
                self.sort_threads();
            }
        }
    }

    async fn open(&mut self, id: &str) -> Result<()> {
        if !self.views.contains_key(id) {
            let (snapshot, events) = self.client.subscribe(id, 0).await?;
            if snapshot.meta.archived {
                let _ = self.client.unsubscribe(id).await;
                bail!("That thread is archived.");
            }
            self.views.insert(id.to_string(), Transcript::from_events(&events));
            self.upsert(snapshot);
        }
        switch_draft(&mut self.drafts, &mut self.input, self.current.as_deref(), Some(id));
        self.current = Some(id.to_string());
        self.unread.remove(id);
        // A thread this window already follows keeps its mark for the other
        // windows until it is said to have been looked at.
        if self.threads.iter().any(|thread| thread.meta.id == id && thread.meta.unread) {
            let _ = self.client.mark_read(id, false).await;
        }
        self.scroll = 0;
        self.sync_sidebar();
        // Another thread may be in another project, with other skills.
        self.refresh_slash_names().await;
        Ok(())
    }

    async fn new_thread(&mut self) {
        switch_draft(&mut self.drafts, &mut self.input, self.current.as_deref(), None);
        self.current = None;
        self.scroll = 0;
        self.focus = Focus::Input;
        self.draft_touched = false;
        self.refresh_defaults().await;
        self.refresh_slash_names().await;
        self.sync_sidebar();
    }

    /// Open the sidebar entry `index` (0 is the new thread).
    async fn open_entry(&mut self, index: usize) {
        match index.checked_sub(1).and_then(|index| self.threads.get(index)) {
            Some(thread) => {
                let id = thread.meta.id.clone();
                if let Err(err) = self.open(&id).await {
                    self.fail(err);
                }
            }
            None => self.new_thread().await,
        }
    }

    async fn step_thread(&mut self, down: bool) {
        let current = match &self.current {
            Some(id) => {
                self.threads.iter().position(|thread| &thread.meta.id == id).map_or(0, |index| index + 1)
            }
            None => 0,
        };
        let next = if down { (current + 1).min(self.threads.len()) } else { current.saturating_sub(1) };
        if next != current {
            self.open_entry(next).await;
        }
    }

    /// The open thread, created now if this is still a new one.
    async fn ensure_thread(&mut self) -> Result<String> {
        if let Some(id) = &self.current {
            return Ok(id.clone());
        }
        // (Connect's copy of the machine only reads.)
        if let Some(refusal) = crate::reach::copy_refusal() {
            bail!(refusal);
        }
        if self.accounts.is_empty() {
            bail!(no_account());
        }
        let draft = self.draft.clone();
        // A profile picks its model and account itself.
        let (target, account) = match draft.profile {
            Some(_) => (None, None),
            None => (Some(draft.target), draft.account),
        };
        let new = NewThread {
            project_dir: self.cwd.clone(),
            target,
            account,
            permission: Some(draft.permission),
            profile: draft.profile,
            isolation: Some(self.draft_isolation),
        };
        let thread = self.client.start_thread(new).await?;
        let id = thread.meta.id.clone();
        self.upsert(thread);
        self.open(&id).await?;
        if let Some(pending) = self.drafts.remove(NEW_DRAFT_KEY) {
            self.input.set(&pending);
        }
        Ok(id)
    }

    // ───────────────────────── from the engine ─────────────────────────

    pub async fn on_notification(&mut self, notification: Notification) {
        match notification {
            Notification::Event { thread, event } => {
                if let Some(view) = self.views.get_mut(&thread) {
                    view.apply(&event);
                }
            }
            Notification::Thread(snapshot) => self.upsert(snapshot),
            Notification::ThreadDeleted { thread } => self.remove_thread(&thread),
            Notification::Accounts(accounts) => {
                self.accounts = accounts;
                self.refresh_defaults().await;
            }
            Notification::Catalog(catalog) => self.catalog = catalog,
            Notification::Profiles(profiles) => {
                self.profiles = profiles;
                // A profile that is gone cannot start a new thread.
                let gone = |alias: &String| !self.profiles.iter().any(|profile| &profile.alias == alias);
                if self.draft.profile.as_ref().is_some_and(gone) {
                    self.draft.profile = None;
                }
            }
            Notification::Settings(settings) => {
                // A skill may have been switched on or off.
                self.settings = settings;
                self.refresh_slash_names().await;
            }
            Notification::Alert { thread, title, text, .. } => {
                self.bell = true;
                // What happens in the open thread is on screen already.
                if thread.is_none() || thread != self.current {
                    self.notice = Some(Notice {
                        text: format!("{title} · {text}"),
                        error: false,
                        until: Instant::now() + ALERT_SHOWN,
                    });
                }
            }
            // (Both are acted on by the screen's loop, which sees them first.)
            Notification::Stopping { .. } | Notification::Quitting {} => {}
            // The list is asked for when it is shown (`/automations`).
            Notification::Automations(_) => {}
            // The terminal never asks for the projects, so is never told.
            Notification::Projects(_) => {}
            Notification::ProjectFilesKept { .. } => {}
            Notification::ProjectWork { .. } => {}
            Notification::GithubAccounts(_) => {}
            // A project's servers are a command of their own (`octet server`).
            Notification::Servers { .. } => {}
            // So are the secrets (`octet secret`).
            Notification::Secrets(_) => {}
            // Terminals are shown in the app; here they are a command of
            // their own (`octet terminals`).
            // (A sign-in terminal is the app's sign-in dialog's.)
            Notification::TerminalOutput { .. }
            | Notification::Terminals { .. }
            | Notification::TerminalEnded { .. } => {}
            // A thread's pull request is shown in the app.
            Notification::ThreadGit(_) => {}
            // Only for a window that asked for a sign-in without a code;
            // the terminal screen never does.
            Notification::SignInChanged(_) => {}
            // The programs' versions are shown by `octet account list` and
            // in the app, and updated from the app.
            Notification::ProviderVersion(_) | Notification::ProviderUpdate(_) => {}
            // Octet's own self-update status is shown in the app's Settings.
            Notification::OctetUpdate(_) => {}
            // A thread's browser is watched in the app; a terminal cannot
            // show its pages.
            Notification::BrowserFrame { .. }
            | Notification::BrowserTabs { .. }
            | Notification::BrowserState(_)
            // A download of the browser is followed by `octet browser install`.
            | Notification::BrowserInstall(_) => {}
            // A sign-in is followed where it was started (`/account add`
            // leaves this screen for it); the new account arrives with
            // `Accounts`.
            Notification::SignInSaid { .. } | Notification::SignInDone { .. } => {}
            // A clone is followed by the window that started it.
            Notification::ProjectCloneSaid { .. } | Notification::ProjectCloneDone { .. } => {}
            // Packing a project is followed by the window that asked for it.
            Notification::ProjectPackSaid { .. } | Notification::ProjectPackDone { .. } => {}
            // For the link to Octet Connect; this screen has nothing to carry.
            Notification::SharedChanged {} => {}
            // What is signed in on the other machines is offered in the app
            // and by `octet account list`.
            Notification::AccountsElsewhere(_) => {}
            // Synced composer drafts are used by the desktop/phone UI.
            Notification::ThreadDraft { .. } => {}
            // Silent helper notices also arrive as `EventKind::HelperSilent` in the parent transcript.
            Notification::HelperSilent { .. } => {}
            // Port forwarding notifications are consumed by the local forwarder.
            Notification::PortData { .. } | Notification::PortClosed { .. } => {}
            // Live Computer Use state and alerts.
            Notification::ComputerState { thread, state } => {
                self.computer_states.insert(thread, state);
            }
            Notification::ComputerFrame { .. } => {}
            Notification::ComputerAlert { active, app, message, .. } => {
                if let Some(hint) = computer_alert_notice(active, app.as_deref(), message.as_deref()) {
                    self.notice = Some(Notice {
                        text: hint,
                        error: false,
                        until: Instant::now() + ALERT_SHOWN,
                    });
                } else if self
                    .notice
                    .as_ref()
                    .is_some_and(|n| n.text.starts_with("Computer Use active"))
                {
                    self.notice = None;
                }
            }
        }
    }

    // ───────────────────────── keys ─────────────────────────

    /// Handle everything the terminal delivered in one go.
    pub async fn on_terminal(&mut self, events: Vec<TermEvent>) {
        // Windows delivers pasted text as key presses. Several characters
        // at the same instant, or an Enter right behind another key, is a
        // paste: its line breaks must not send the message.
        let characters = events
            .iter()
            .filter(|event| matches!(event, TermEvent::Key(key) if pressed(key) && matches!(key.code, KeyCode::Char(_))))
            .count();
        let pasting = cfg!(windows) && (characters >= 2 || self.last_key.elapsed() < PASTE_GAP);
        for event in events {
            match event {
                TermEvent::Key(key) if pressed(&key) => {
                    self.on_key(key, pasting).await;
                    self.last_key = Instant::now();
                }
                TermEvent::Paste(text) => {
                    self.focus = Focus::Input;
                    self.input.insert_str(&text);
                }
                _ => {}
            }
        }
    }

    async fn on_key(&mut self, key: KeyEvent, pasting: bool) {
        // AltGr arrives as Ctrl+Alt and types ordinary characters (`@` on
        // many keyboards), so only one of the two alone is a shortcut.
        let ctrl =
            key.modifiers.contains(KeyModifiers::CONTROL) && !key.modifiers.contains(KeyModifiers::ALT);
        let alt = key.modifiers.contains(KeyModifiers::ALT) && !key.modifiers.contains(KeyModifiers::CONTROL);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        let code = match key.code {
            KeyCode::Char(c) if ctrl || alt => KeyCode::Char(c.to_ascii_lowercase()),
            other => other,
        };

        if self.help {
            match code {
                KeyCode::Up => self.help_scroll = self.help_scroll.saturating_sub(1),
                KeyCode::Down => self.help_scroll += 1,
                KeyCode::PageUp => self.help_scroll = self.help_scroll.saturating_sub(10),
                KeyCode::PageDown => self.help_scroll += 10,
                _ => self.help = false,
            }
            return;
        }
        if self.menu.is_some() {
            self.on_menu_key(code).await;
            return;
        }
        match code {
            KeyCode::Char('c') if ctrl => {
                if self.input.text().is_empty() {
                    self.action = Some(Action::Quit);
                } else {
                    self.input.clear();
                }
            }
            KeyCode::Char('d') if ctrl => {
                if self.input.text().is_empty() {
                    self.action = Some(Action::Quit);
                } else {
                    self.input.delete();
                }
            }
            KeyCode::F(1) => self.open_help(),
            KeyCode::F(2) => self.open_model_menu(),
            KeyCode::F(3) => self.open_account_menu(),
            KeyCode::F(4) => self.open_permission_menu(),
            KeyCode::Char('n') if ctrl => self.new_thread().await,
            KeyCode::Char('b') if ctrl => {
                self.show_sidebar = !self.show_sidebar;
                self.focus = Focus::Input;
                self.sync_sidebar();
            }
            KeyCode::Char('s') if ctrl => self.steer(None).await,
            KeyCode::Char('y') if alt => self.approve(ApprovalDecision::Allow).await,
            KeyCode::Char('a') if alt => self.approve(ApprovalDecision::AllowSession).await,
            KeyCode::Char('n') if alt => self.approve(ApprovalDecision::Deny).await,
            KeyCode::Up if ctrl || alt => self.step_thread(false).await,
            KeyCode::Down if ctrl || alt => self.step_thread(true).await,
            KeyCode::PageUp => self.scroll += self.page.saturating_sub(2).max(1),
            KeyCode::PageDown => self.scroll = self.scroll.saturating_sub(self.page.saturating_sub(2).max(1)),
            KeyCode::Esc => self.escape().await,
            code => match self.focus {
                Focus::Sidebar => self.on_sidebar_key(code, ctrl || alt).await,
                Focus::Input => self.on_input_key(code, ctrl, alt, shift, pasting).await,
            },
        }
    }

    fn open_help(&mut self) {
        self.help = true;
        self.help_scroll = 0;
    }

    async fn escape(&mut self) {
        if self.focus == Focus::Sidebar {
            self.focus = Focus::Input;
            self.sync_sidebar();
        } else if self.scroll > 0 {
            self.scroll = 0;
        } else if self.asking() {
            // An open question is closed first: the AI goes on without an answer.
            self.answer_question(None).await;
        } else if self.busy() {
            self.stop().await;
        }
    }

    async fn stop(&mut self) {
        let Some(id) = self.current.clone().filter(|_| self.busy()) else {
            self.say("Nothing is running in this thread.");
            return;
        };
        match self.client.interrupt(&id).await {
            Ok(()) => self.say("Stopping…"),
            Err(err) => self.fail(err),
        }
    }

    /// `/continue`: carry on now instead of waiting.
    async fn continue_now(&mut self) {
        let Some(id) =
            self.current.clone().filter(|_| self.thread().is_some_and(|t| t.meta.waiting.is_some()))
        else {
            self.say("This thread is not waiting to carry on.");
            return;
        };
        match self.client.continue_now(&id).await {
            Ok(()) => self.say("Carrying on…"),
            Err(err) => self.fail(err),
        }
    }

    /// `/cancel-wait`: Octet does not carry on by itself after all.
    async fn cancel_wait(&mut self) {
        let Some(id) =
            self.current.clone().filter(|_| self.thread().is_some_and(|t| t.meta.waiting.is_some()))
        else {
            self.say("This thread is not waiting to carry on.");
            return;
        };
        match self.client.cancel_wait(&id).await {
            Ok(()) => self.say("Octet will not carry on by itself."),
            Err(err) => self.fail(err),
        }
    }

    async fn on_sidebar_key(&mut self, code: KeyCode, modified: bool) {
        match code {
            KeyCode::Up => self.sidebar_index = self.sidebar_index.saturating_sub(1),
            KeyCode::Down => self.sidebar_index = (self.sidebar_index + 1).min(self.threads.len()),
            KeyCode::Home => self.sidebar_index = 0,
            KeyCode::End => self.sidebar_index = self.threads.len(),
            KeyCode::Enter => {
                self.focus = Focus::Input;
                self.open_entry(self.sidebar_index).await;
            }
            KeyCode::Tab | KeyCode::BackTab | KeyCode::Left | KeyCode::Right => {
                self.focus = Focus::Input;
                self.sync_sidebar();
            }
            KeyCode::Char(c) if !modified => {
                self.focus = Focus::Input;
                self.sync_sidebar();
                self.input.insert(c);
            }
            _ => {}
        }
    }

    async fn on_input_key(&mut self, code: KeyCode, ctrl: bool, alt: bool, shift: bool, pasting: bool) {
        match code {
            KeyCode::Enter if shift || alt || pasting => self.input.insert('\n'),
            KeyCode::Enter => self.submit().await,
            KeyCode::Char('j') if ctrl => self.input.insert('\n'),
            KeyCode::Tab if self.input.is_empty() => self.focus_sidebar(),
            KeyCode::Tab => self.complete(),
            KeyCode::BackTab => self.focus_sidebar(),
            KeyCode::Backspace if ctrl || alt => self.input.delete_word(),
            KeyCode::Char('h' | 'w') if ctrl => self.input.delete_word(),
            KeyCode::Char('u') if ctrl => self.input.delete_to_line_start(),
            KeyCode::Char('a') if ctrl => self.input.home(),
            KeyCode::Char('e') if ctrl => self.input.end(),
            KeyCode::Backspace => self.input.backspace(),
            KeyCode::Delete => self.input.delete(),
            KeyCode::Left if ctrl || alt => self.input.word_left(),
            KeyCode::Right if ctrl || alt => self.input.word_right(),
            KeyCode::Left => self.input.left(),
            KeyCode::Right => self.input.right(),
            KeyCode::Home => self.input.home(),
            KeyCode::End => self.input.end(),
            KeyCode::Up => self.input.up(),
            KeyCode::Down => self.input.down(),
            KeyCode::Char(c) if !ctrl && !alt => self.input.insert(c),
            _ => {}
        }
    }

    fn focus_sidebar(&mut self) {
        if !self.show_sidebar {
            self.show_sidebar = true;
        } else if !self.sidebar_visible {
            self.say("Make the window wider to see the thread list, or switch with Ctrl+↑ and Ctrl+↓.");
            return;
        }
        self.sync_sidebar();
        self.focus = Focus::Sidebar;
    }

    async fn on_menu_key(&mut self, code: KeyCode) {
        let Some(menu) = &mut self.menu else { return };
        match code {
            KeyCode::Up => menu.step(false),
            KeyCode::Down | KeyCode::Tab => menu.step(true),
            KeyCode::Home | KeyCode::PageUp => menu.jump(false),
            KeyCode::End | KeyCode::PageDown => menu.jump(true),
            KeyCode::Esc => self.menu = None,
            KeyCode::Enter | KeyCode::Char(' ') => {
                if let Some(choice) = menu.choice() {
                    self.choose(choice).await;
                }
            }
            _ => {}
        }
    }

    // ───────────────────────── sending ─────────────────────────

    async fn submit(&mut self) {
        let text = self.input.text().trim().to_string();
        if text.is_empty() {
            return;
        }
        match parse_command(&text, &self.slash_names) {
            Parsed::Command(name, rest) => {
                self.input.take();
                self.run_command(name, rest).await;
            }
            Parsed::Unknown(word) => self.fail(format!("There is no /{word} command. F1 shows the list.")),
            Parsed::Message if self.asking() => self.answer_question(Some(text)).await,
            Parsed::Message => {
                // The text stays in the box until it is really on its way,
                // and so do the files that go with it.
                let files: Vec<PathBuf> = self.attached.iter().map(|file| file.path.clone()).collect();
                let sent = match self.ensure_thread().await {
                    Ok(id) => self.client.send_with(&id, &text, &files).await,
                    Err(err) => Err(err),
                };
                match sent {
                    Ok(()) => {
                        self.input.take();
                        self.attached.clear();
                        self.scroll = 0;
                    }
                    Err(err) => self.fail(err),
                }
            }
        }
    }

    /// Push a message into the running work: `text`, else what is typed,
    /// else the first queued message.
    async fn steer(&mut self, text: Option<&str>) {
        let Some(thread) = self.thread().filter(|thread| thread.meta.status.is_busy()) else {
            self.say("Nothing is running, so there is nothing to steer. Press Enter to send.");
            return;
        };
        let id = thread.meta.id.clone();
        let first_queued = thread.queue.first().map(|queued| queued.id);
        let typed = self.input.text().trim().to_string();
        let result = match text.map(str::trim).filter(|text| !text.is_empty()) {
            Some(text) => self.client.steer_text(&id, text).await,
            None if !typed.is_empty() => {
                let files: Vec<PathBuf> = self.attached.iter().map(|file| file.path.clone()).collect();
                let result = self.client.steer_text_with(&id, &typed, &files).await;
                if result.is_ok() {
                    self.input.take();
                    self.attached.clear();
                }
                result
            }
            None => match first_queued {
                Some(queued) => self.client.steer_queued(&id, queued).await,
                None => {
                    self.say("Type a message first, then press Ctrl+S to push it into the running work.");
                    return;
                }
            },
        };
        match result {
            Ok(()) => self.scroll = 0,
            Err(err) => self.fail(err),
        }
    }

    /// Whether the thread on screen has a question with choices open.
    fn asking(&self) -> bool {
        self.current.as_ref().and_then(|id| self.views.get(id)).is_some_and(|view| !view.asking.is_empty())
    }

    /// What was typed, as the answer to the open question's next part (sent
    /// once the last part has one); `None` closes the question unanswered.
    async fn answer_question(&mut self, typed: Option<String>) {
        let Some(id) = self.current.clone() else { return };
        let Some(asking) = self.views.get_mut(&id).and_then(|view| view.asking.first_mut()) else { return };
        let question_id = asking.id.clone();
        let dismissed = typed.is_none();
        if let (Some(typed), Some(question)) = (typed, asking.current()) {
            match read_answer(question, &typed) {
                Ok(answer) => {
                    asking.answers.push(answer);
                    self.input.take();
                }
                Err(sentence) => {
                    self.fail(sentence);
                    return;
                }
            }
            if asking.current().is_some() {
                return;
            }
        }
        let answers = if dismissed { Vec::new() } else { std::mem::take(&mut asking.answers) };
        if let Err(err) = self.client.answer(&id, &question_id, answers, dismissed).await {
            if let Some(asking) = self.views.get_mut(&id).and_then(|view| view.asking.first_mut()) {
                asking.answers.clear();
            }
            self.fail(err);
        }
    }

    async fn approve(&mut self, decision: ApprovalDecision) {
        let Some(id) = self.current.clone() else { return };
        let Some(approval) = self.views.get(&id).and_then(|view| view.pending.first()).map(|p| p.id.clone())
        else {
            self.say("The AI is not waiting for an answer right now.");
            return;
        };
        if let Err(err) = self.client.approve(&id, &approval, decision).await {
            self.fail(err);
        }
    }

    // ───────────────────────── commands ─────────────────────────

    async fn run_command(&mut self, name: &str, rest: &str) {
        if let Err(err) = self.try_command(name, rest).await {
            self.fail(err);
        }
    }

    async fn try_command(&mut self, name: &str, rest: &str) -> Result<()> {
        match name {
            "help" => self.open_help(),
            "new" => self.new_thread().await,
            "quit" => self.action = Some(Action::Quit),
            "update" => self.action = Some(Action::Update),
            "threads" => self.focus_sidebar(),
            "stop" => self.stop().await,
            "continue" => self.continue_now().await,
            "cancel-wait" => self.cancel_wait().await,
            "steer" => self.steer(Some(rest)).await,
            "model" if rest.is_empty() => self.open_model_menu(),
            "model" => {
                if self.catalog.is_empty() {
                    bail!(no_account());
                }
                let target = resolve_target(&self.catalog, None, rest)?;
                self.apply_target(target).await;
            }
            "account" => {
                let mut words = rest.split_whitespace();
                match (words.next(), words.next()) {
                    (None, _) => self.open_account_menu(),
                    (Some("add"), Some(provider)) => self.add_account(provider)?,
                    (Some("add"), None) => bail!("Say which provider: /account add claude   (or: codex)"),
                    (Some(word @ ("pause" | "resume")), Some(_)) => {
                        let found = find_account(&self.accounts, rest[word.len()..].trim())?.clone();
                        let paused = word == "pause";
                        self.accounts = self.client.pause_account(&found.id, paused).await?;
                        self.say(if paused {
                            format!("{0} is set aside. Take it back with: /account resume {0}", found.label)
                        } else {
                            format!("{} is in use again.", found.label)
                        });
                    }
                    (Some(word @ ("pause" | "resume")), None) => {
                        bail!("Say which account: /account {word} <name>")
                    }
                    _ => {
                        let id = find_account(&self.accounts, rest)?.id.clone();
                        self.apply_account(id).await;
                    }
                }
            }
            "profile" => self.profile_command(rest).await?,
            "settings" => {
                let mut words = rest.split_whitespace();
                let Some(name) = words.next() else {
                    self.open_settings_menu(None);
                    return Ok(());
                };
                let mut settings = self.settings.clone();
                let Some(current) = switch(&mut settings, name) else {
                    bail!("There is no setting called `{name}`. /settings shows them all.");
                };
                *current = match words.next().map(str::to_ascii_lowercase).as_deref() {
                    Some("on" | "yes") => true,
                    Some("off" | "no") => false,
                    None => !*current,
                    Some(other) => bail!("`{other}` is neither on nor off."),
                };
                let on = if *current { "on" } else { "off" };
                self.settings = self.client.set_settings(settings).await?;
                self.say(format!("{name} is now {on}."));
            }
            "agents" => {
                let mut words = rest.split_whitespace();
                match (words.next(), words.next()) {
                    (None, _) => self.open_agents_menu().await?,
                    (Some("model"), Some(agent)) => {
                        let model = words.collect::<Vec<_>>().join(" ");
                        if model.is_empty() {
                            bail!("Say which model: /agents model {agent} gemini flash   (or: default)");
                        }
                        let agents = self.client.agents(Some(self.project_dir())).await?;
                        let told = set_agent_model(&self.client, &agents, agent, &model).await?;
                        self.settings = self.client.settings().await?;
                        self.say(told);
                    }
                    _ => bail!("Use /agents to see them, or: /agents model <agent> <model>"),
                }
            }
            "permissions" if rest.is_empty() => self.open_permission_menu(),
            "permissions" => match parse_permission(rest) {
                Some(mode) => self.apply_permission(mode).await,
                None => bail!("Choose one of: ask, accept-edits, plan, full-auto"),
            },
            "unqueue" => {
                let Some(thread) = self.thread() else { bail!("Nothing is queued.") };
                let number = match rest {
                    "" => thread.queue.len(),
                    text => text.parse().unwrap_or(0),
                };
                let Some(queued) = number.checked_sub(1).and_then(|index| thread.queue.get(index)) else {
                    bail!("There is no queued message with that number.");
                };
                let (id, queued) = (thread.meta.id.clone(), queued.id);
                self.client.dequeue(&id, queued).await?;
            }
            "edit-queued" => {
                let Some(thread) = self.thread().filter(|thread| !thread.queue.is_empty()) else {
                    bail!("Nothing is queued.")
                };
                let (number, text) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
                let Some(queued) = number
                    .parse::<usize>()
                    .ok()
                    .and_then(|n| n.checked_sub(1))
                    .and_then(|i| thread.queue.get(i))
                else {
                    bail!("Say which queued message and its new text: /edit-queued 1 Use the blue one");
                };
                if text.trim().is_empty() {
                    bail!("Give the new text: /edit-queued {number} Use the blue one");
                }
                let (id, queued) = (thread.meta.id.clone(), queued.id);
                self.client.edit_queued(&id, queued, text.trim()).await?;
            }
            "resume" => {
                let Some(thread) = self.thread() else { bail!("Nothing is queued.") };
                if !thread.queue_held {
                    bail!("Nothing in this thread's queue is being held back.");
                }
                let id = thread.meta.id.clone();
                self.client.resume_queue(&id).await?;
            }
            "rename" => {
                let Some(id) = self.current.clone() else { bail!("This thread has not started yet.") };
                if rest.is_empty() {
                    bail!("Give the new name: /rename My thread");
                }
                let snapshot = self.client.rename(&id, rest).await?;
                self.upsert(snapshot);
            }
            "archive" => {
                let Some(id) = self.current.clone() else { bail!("This thread has not started yet.") };
                if self.busy() {
                    bail!("This thread is still working. Stop it first (Esc), then archive it.");
                }
                let snapshot = self.client.archive(&id, true).await?;
                self.upsert(snapshot);
                self.say(format!("Thread archived. Bring it back with: octet unarchive {}", short_id(&id)));
            }
            "unarchive" => {
                if rest.is_empty() {
                    bail!("Name the archived thread (its id or title): /unarchive <thread>");
                }
                let all = self.client.threads(true).await?;
                let found = crate::common::find_thread(&all, rest)?.clone();
                let snapshot = self.client.archive(&found.meta.id, false).await?;
                let title = snapshot.meta.title.clone();
                let id = snapshot.meta.id.clone();
                self.upsert(snapshot);
                self.open(&id).await?;
                self.say(format!("Unarchived “{title}”."));
            }
            "isolation" => self.isolation_command(rest).await?,
            "diff" => {
                let (id, client) = (self.started_thread()?, self.client.clone());
                self.aside("Looking at what changed…", async move {
                    Side::Changes(client.diff(&id).await.map_err(|err| format!("{err:#}")))
                });
            }
            "commit" => {
                let (id, client) = (self.started_thread()?, self.client.clone());
                if rest.is_empty() && self.suggests() {
                    self.propose(id, "commit");
                    return Ok(());
                }
                if rest.is_empty() {
                    bail!(COMMIT_NEEDS_A_MESSAGE);
                }
                let message = rest.to_string();
                self.aside("Committing…", async move {
                    Side::Told(client.commit(&id, &message).await.map_err(|err| format!("{err:#}")))
                });
            }
            "push" => {
                let (id, client) = (self.started_thread()?, self.client.clone());
                self.aside("Pushing…", async move {
                    Side::Told(client.push(&id).await.map_err(|err| format!("{err:#}")))
                });
            }
            "pr" => {
                let (id, client) = (self.started_thread()?, self.client.clone());
                if rest.is_empty() && self.suggests() {
                    self.propose(id, "pr");
                    return Ok(());
                }
                let title = rest.to_string();
                self.aside("Opening a pull request…", async move {
                    Side::Told(client.pull_request(&id, &title).await.map_err(|err| format!("{err:#}")))
                });
            }
            "merge" => {
                let (id, client) = (self.started_thread()?, self.client.clone());
                self.aside("Merging…", async move {
                    Side::Told(client.merge(&id).await.map_err(|err| format!("{err:#}")))
                });
            }
            "rewind" => {
                let id = self.started_thread()?;
                if self.busy() {
                    bail!("Wait until the AI has finished, or stop it first (Esc).");
                }
                let points = self.client.rewind_points(&id).await?;
                if points.is_empty() {
                    bail!("There is no message to go back to yet.");
                }
                let rows = points
                    .into_iter()
                    .map(|point| {
                        let first = point.text.lines().find(|line| !line.trim().is_empty()).unwrap_or("");
                        let mut detail = ago(point.ts);
                        if !point.files {
                            detail.push_str(" · conversation only");
                        }
                        let choice =
                            Choice::RewindTo { seq: point.seq, text: point.text.clone(), files: point.files };
                        Row::new(first.trim().to_string(), detail, Mark::None, choice)
                    })
                    .collect();
                self.menu = Some(Menu::new("Go back to before which message?", MENU_HINT, rows, None));
            }
            "compact" => {
                let id = self.started_thread()?;
                if self.busy() {
                    bail!("Wait until the AI has finished, or stop it first (Esc).");
                }
                self.client.compact(&id).await?;
            }
            "clear" => {
                let id = self.started_thread()?;
                if self.busy() {
                    bail!("Wait until the AI has finished, or stop it first (Esc).");
                }
                self.client.clear(&id).await?;
            }
            "attach" => self.attach_command(rest).await?,
            "mcp" => self.open_mcp_menu().await?,
            "computer" => self.computer_command(rest).await?,
            "skills" => self.open_skills_menu(None).await?,
            "remember" => {
                if rest.is_empty() {
                    bail!("Say what to remember: /remember we use pnpm, not npm");
                }
                let project_dir = self.project_dir().to_path_buf();
                self.client.remember(&project_dir, rest).await?;
                self.say("Remembered for this project. See it all with /memory");
            }
            "memory" => {
                let project_dir = self.project_dir().to_path_buf();
                let text = self.client.memory(&project_dir).await?;
                if text.is_empty() {
                    self.say(
                        "Nothing is remembered for this project yet. Add something with: /remember <text>",
                    );
                } else {
                    let rows =
                        text.lines().map(|line| Row::new(line, "", Mark::None, Choice::Nothing)).collect();
                    let hint = "↑↓ move · Esc close · add a line with: /remember <text>";
                    self.menu = Some(Menu::new("Remembered about this project", hint, rows, None));
                }
            }
            "search" | "pin" | "unpin" | "export" | "usage" | "import" => {
                self.library_command(name, rest).await?
            }
            "automations" => self.open_automations_menu().await?,
            "fork" => {
                let (id, client) = (self.started_thread()?, self.client.clone());
                self.aside("Forking…", async move {
                    Side::Forked(client.fork(&id, None).await.map(Box::new).map_err(|err| format!("{err:#}")))
                });
            }
            _ => {}
        }
        Ok(())
    }

    /// `/attach <file>`: add a file to what goes with the next message;
    /// `/attach clear`: nothing goes with it after all.
    async fn attach_command(&mut self, rest: &str) -> Result<()> {
        let given = rest.trim().trim_matches('"').trim();
        if given.is_empty() {
            if self.attached.is_empty() {
                bail!("Say which file: /attach screenshots/login.png   (Tab completes the name)");
            }
            let names: Vec<&str> = self.attached.iter().map(|file| file.name.as_str()).collect();
            self.say(format!("Goes with your next message: {}. Remove with /attach clear", names.join(", ")));
            return Ok(());
        }
        if given.eq_ignore_ascii_case("clear") {
            self.attached.clear();
            self.say("Nothing is attached any more.");
            return Ok(());
        }
        // As typed, or as completed from `@`.
        let given = given.strip_prefix('@').unwrap_or(given);
        // With `--on` the thread is on another computer and the file is one
        // of this computer's (a name is looked up from the folder the
        // terminal is in): it is sent there first, and attached as the file
        // it became there.
        let far = crate::reach::machine();
        let path = match Path::new(given) {
            path if path.is_absolute() => path.to_path_buf(),
            path if far.is_some() => std::env::current_dir()?.join(path),
            path => self.work_dir().join(path),
        };
        if !path.is_file() {
            bail!("There is no file at {}.", path.display());
        }
        if self.attached.iter().any(|file| file.path == path) {
            bail!("That file is attached already.");
        }
        if self.attached.len() >= MAX_ATTACHMENTS {
            bail!("A message can have at most {MAX_ATTACHMENTS} files attached.");
        }
        let path = match far {
            Some(name) => crate::reach::send_file(&self.client, &name, &path).await?,
            None => path,
        };
        let file = Attachment::of(path);
        self.say(format!("Attached {}. It goes with your next message.", file.name));
        self.attached.push(file);
        Ok(())
    }

    /// `/computer [status | on | off | stop]`: inspect, toggle, or emergency-stop Computer Use.
    async fn computer_command(&mut self, rest: &str) -> Result<()> {
        match rest.trim().to_ascii_lowercase().as_str() {
            "" | "status" => {
                let status = self.client.computer_status().await?;
                self.say(computer_status_line(&status));
            }
            "on" => {
                let mut settings = self.settings.clone();
                settings.computer_use = true;
                self.settings = self.client.set_settings(settings).await?;
                self.say(
                    "Computer Use is now on. Octet still asks per app; use /computer stop to halt anytime.",
                );
            }
            "off" => {
                let mut settings = self.settings.clone();
                settings.computer_use = false;
                self.settings = self.client.set_settings(settings).await?;
                self.say("Computer Use is now off.");
            }
            "stop" => {
                let status = self.client.computer_status().await?;
                let target_thread = status.active_thread.clone().or_else(|| self.current.clone());
                let mut stopped_thread = false;
                if let Some(tid) = target_thread {
                    self.client.computer_control(&tid, ComputerControlAction::EmergencyStop).await?;
                    stopped_thread = true;
                }
                let mut stopped_sandbox = false;
                if status.sandbox_active && status.enabled {
                    self.client.computer_sandbox(ComputerSandboxAction::Stop).await?;
                    stopped_sandbox = true;
                }
                let msg = match (stopped_thread, stopped_sandbox) {
                    (true, true) => "Stopped Computer Use control and shut down the active sandbox.",
                    (true, false) => "Stopped Computer Use control.",
                    (false, true) => "Stopped the active Computer Use sandbox.",
                    (false, false) => "No active Computer Use control or sandbox was running.",
                };
                self.say(msg);
            }
            _ => bail!("Use /computer [status | on | off | stop]"),
        }
        Ok(())
    }

    /// `/mcp`: the user's tool servers (and this project's) with their state.
    async fn open_mcp_menu(&mut self) -> Result<()> {
        let project_dir = self.project_dir().to_path_buf();
        let servers = self.client.mcp_servers(Some(&project_dir)).await?;
        if servers.is_empty() {
            self.say(format!(
                "No tool servers yet. Add one in a terminal{}: octet mcp add <name> -- <program>",
                crate::reach::there()
            ));
            return Ok(());
        }
        let rows = crate::servers::lines(&servers)
            .into_iter()
            .zip(&servers)
            .map(|((name, state, rest), server)| {
                let mark = if server.enabled && !server.needs_trust { Mark::On } else { Mark::Off };
                Row::new(name, format!("{state} · {rest}"), mark, Choice::Nothing)
            })
            .collect();
        let hint = "↑↓ move · Esc close · change them in a terminal with: octet mcp";
        self.menu = Some(Menu::new("Tool servers", hint, rows, None));
        Ok(())
    }

    /// The open thread, for commands that make no sense before its first message.
    fn started_thread(&self) -> Result<String> {
        match &self.current {
            Some(id) => Ok(id.clone()),
            None => bail!("This thread has not started yet."),
        }
    }

    /// `/isolation` says where the thread works; `/isolation copy` chooses.
    async fn isolation_command(&mut self, rest: &str) -> Result<()> {
        if !rest.is_empty() {
            let Some(isolation) = Isolation::parse(rest) else {
                bail!("Choose one of: auto, folder, copy");
            };
            match self.current.clone() {
                Some(id) => {
                    let snapshot = self.client.set_isolation(&id, isolation).await?;
                    self.upsert(snapshot);
                    self.draft_isolation = isolation;
                }
                None => self.draft_isolation = isolation,
            }
        }
        let told = match self.thread() {
            Some(thread) => where_it_works(&thread.meta),
            None => where_it_will_work(self.draft_isolation).to_string(),
        };
        self.say(told);
        Ok(())
    }

    /// `/profile`, `/profile <name>`, `/profile set …`, `/profile remove …`.
    async fn profile_command(&mut self, rest: &str) -> Result<()> {
        let (word, tail) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let tail = tail.trim();
        match word {
            "" | "list" => self.open_profile_menu(),
            "set" | "new" | "create" => {
                let (alias, models) = tail.split_once(char::is_whitespace).unwrap_or((tail, ""));
                let (models, accounts) = models.split_once("--accounts").unwrap_or((models, ""));
                let rows = split_rows(models);
                if alias.is_empty() || rows.is_empty() {
                    bail!("Name it, then list its models, best first: /profile set coder opus high; codex");
                }
                if self.catalog.is_empty() {
                    bail!(no_account());
                }
                let accounts: Vec<String> = accounts.split(',').map(|name| name.trim().to_string()).collect();
                let profile = make_profile(&self.catalog, &self.accounts, alias, &rows, &accounts)?;
                self.profiles = self.client.put_profile(profile).await?;
                let saved = self.profiles.iter().find(|profile| profile.alias.eq_ignore_ascii_case(alias));
                let told = match saved {
                    Some(saved) => {
                        format!("Profile {}: {}. Pick it with F2.", saved.alias, rows_summary(saved))
                    }
                    None => format!("Saved the profile {alias}."),
                };
                self.say(told);
            }
            "remove" | "delete" => {
                if tail.is_empty() {
                    bail!("Say which one: /profile remove coder");
                }
                self.profiles = self.client.remove_profile(tail).await?;
                self.say(format!("Removed the profile {tail}."));
            }
            _ => {
                let found = self.profiles.iter().find(|profile| profile.alias.eq_ignore_ascii_case(rest));
                let Some(alias) = found.map(|profile| profile.alias.clone()) else {
                    bail!(
                        "There is no profile called `{rest}`. /profile lists them; /profile set makes one."
                    );
                };
                self.apply_profile(alias).await;
            }
        }
        Ok(())
    }

    fn add_account(&mut self, provider: &str) -> Result<()> {
        // An API key: the key is asked for in the plain terminal, like a sign-in.
        if let Some(spec) = api_provider(&provider.trim().to_ascii_lowercase()) {
            if spec.needs_base_url() {
                bail!(
                    "{} needs the address of the service too. Add it from a terminal{}: octet account add {} --base-url <address>",
                    spec.name,
                    crate::reach::there(),
                    spec.id
                );
            }
            self.action = Some(Action::AddAccount(spec.id.to_string()));
            return Ok(());
        }
        let known = sign_in_providers();
        let Some(spec) = resolve_provider(provider).filter(|spec| known.iter().any(|k| k.id == spec.id))
        else {
            let names: Vec<&str> = known.iter().map(|spec| spec.id).collect();
            bail!("Octet cannot sign in to `{provider}` yet. Available: {}", names.join(", "));
        };
        self.action = Some(Action::AddAccount(spec.id.to_string()));
        Ok(())
    }

    /// Complete the `/command` or `@file` being typed.
    fn complete(&mut self) {
        let (start, word) = self.input.word_before_cursor();
        let word = word.to_string();
        if let Some(typed) = word.strip_prefix('/').filter(|_| start == 0) {
            let names: Vec<String> = COMMANDS
                .iter()
                .map(|command| command.name)
                .chain(self.typed_out().map(|name| name.name.as_str()))
                .filter(|name| name.starts_with(typed))
                .map(str::to_string)
                .collect();
            match names.as_slice() {
                [] => {}
                [only] => self.input.replace_before_cursor(start, &format!("/{only} ")),
                several => self.input.replace_before_cursor(start, &format!("/{}", common_prefix(several))),
            }
        } else if let Some((mark, typed)) = word
            .strip_prefix('@')
            .map(|typed| ("@", typed))
            // The file after `/attach` completes the same way, without the @.
            .or_else(|| {
                (start > 0 && self.input.text().starts_with("/attach ")).then_some(("", word.as_str()))
            })
        {
            let (folder, name) = match typed.rfind(['/', '\\']) {
                Some(index) => typed.split_at(index + 1),
                None => ("", typed),
            };
            // (With `--on` the folder is another computer's: nothing of
            // this one is offered in its place.)
            let found = match crate::reach::machine() {
                Some(_) => Vec::new(),
                None => files_starting_with(&self.work_dir().join(folder), name),
            };
            match found.as_slice() {
                [] => self.say("No file matches."),
                [(only, is_dir)] => {
                    let end = if *is_dir { "/" } else { " " };
                    self.input.replace_before_cursor(start, &format!("{mark}{folder}{only}{end}"));
                }
                several => {
                    let names: Vec<String> = several.iter().map(|(name, _)| name.clone()).collect();
                    let common = common_prefix(&names);
                    if common.chars().count() > name.chars().count() {
                        self.input.replace_before_cursor(start, &format!("{mark}{folder}{common}"));
                    }
                    let more =
                        if names.len() > 6 { format!(" … (+{})", names.len() - 6) } else { String::new() };
                    self.say(format!(
                        "{}{more}",
                        names.iter().take(6).cloned().collect::<Vec<_>>().join("  ")
                    ));
                }
            }
        }
    }

    // ───────────────────────── pickers ─────────────────────────

    fn open_model_menu(&mut self) {
        if self.catalog.is_empty() {
            self.say(no_account());
            return;
        }
        let current = self.target().clone();
        // A thread on a profile is on the profile, not on one of the models.
        let on_profile = self.profile().is_some();
        let mut rows = Vec::new();
        let mut preferred = None;
        for catalog in &self.catalog {
            rows.push(Row::heading(catalog.name.clone()));
            for model in &catalog.models {
                let in_use = !on_profile && catalog.provider == current.provider && model.id == current.model;
                // Reopening the model in use starts from its settings.
                let target = if in_use {
                    current.clone()
                } else {
                    Target {
                        provider: catalog.provider.clone(),
                        model: model.id.clone(),
                        effort: model.resolved_default_effort(),
                        options: BTreeMap::new(),
                    }
                };
                if in_use {
                    preferred = Some(rows.len());
                }
                let mark = if in_use { Mark::Current } else { Mark::None };
                rows.push(Row::new(
                    model.name.clone(),
                    model.description.clone(),
                    mark,
                    Choice::Model(target),
                ));
            }
        }
        rows.push(Row::heading("Model Profiles"));
        self.profile_rows(&mut rows, &mut preferred);
        self.menu = Some(Menu::new("Model", MENU_HINT, rows, preferred));
    }

    /// One row per Model Profile, and one for making a new one.
    fn profile_rows(&self, rows: &mut Vec<Row>, preferred: &mut Option<usize>) {
        let in_use = self.profile();
        for profile in &self.profiles {
            let current = in_use == Some(profile.alias.as_str());
            if current {
                *preferred = Some(rows.len());
            }
            let mark = if current { Mark::Current } else { Mark::None };
            let choice = Choice::Profile(profile.alias.clone());
            rows.push(Row::new(profile.alias.clone(), rows_summary(profile), mark, choice));
        }
        rows.push(Row::new(
            "+ New profile",
            "a list of models to work down as usage runs out",
            Mark::None,
            Choice::Prefill("/profile set ".into()),
        ));
    }

    fn open_profile_menu(&mut self) {
        let mut rows = Vec::new();
        let mut preferred = None;
        self.profile_rows(&mut rows, &mut preferred);
        let hint = "↑↓ move · Enter use it in this thread · Esc cancel";
        self.menu = Some(Menu::new("Model Profiles", hint, rows, preferred));
    }

    /// `selected` is the row to stay on after a switch was flipped.
    fn open_settings_menu(&mut self, selected: Option<usize>) {
        let mut settings = self.settings.clone();
        let rows = SWITCHES
            .iter()
            .map(|(name, about)| {
                let on = switch(&mut settings, name).is_some_and(|on| *on);
                let mark = if on { Mark::On } else { Mark::Off };
                Row::new(*name, *about, mark, Choice::ToggleSetting(name))
            })
            .collect();
        let hint = "↑↓ move · Enter or Space switch on/off · Esc close";
        self.menu = Some(Menu::new("Settings", hint, rows, selected));
    }

    /// `selected` is the row to stay on after a skill was switched.
    async fn open_skills_menu(&mut self, selected: Option<usize>) -> Result<()> {
        let project_dir = self.project_dir().to_path_buf();
        let rows = self
            .client
            .skills(Some(&project_dir))
            .await?
            .into_iter()
            .map(|skill| {
                let mark = if skill.enabled { Mark::On } else { Mark::Off };
                let detail = format!("{} · {}", skill.source, skill.description);
                Row::new(skill.name.clone(), detail, mark, Choice::ToggleSkill(skill.name))
            })
            .collect();
        let hint = "Use one with /name · Enter or Space switch on/off · Esc close";
        self.menu = Some(Menu::new("Skills", hint, rows, selected));
        Ok(())
    }

    async fn open_agents_menu(&mut self) -> Result<()> {
        let agents = self.client.agents(Some(self.project_dir())).await?;
        let rows = agents
            .iter()
            .map(|agent| {
                let model = match (&agent.model_setting, &agent.model) {
                    (Some(setting), _) => setting.clone(),
                    (None, Some(model)) => model.clone(),
                    (None, None) => "the thread's model".to_string(),
                };
                let access = if agent.read_only { "read-only" } else { "can edit" };
                let detail = format!("{access} · {model} · {}", agent.description);
                let choice = Choice::Prefill(format!("/agents model {} ", agent.name));
                Row::new(agent.name.clone(), detail, Mark::None, choice)
            })
            .collect();
        let hint = "Helpers a thread can hand jobs to · Enter choose its model · Esc close";
        self.menu = Some(Menu::new("Agents", hint, rows, None));
        Ok(())
    }

    fn model_info(&self, target: &Target) -> Option<&ModelInfo> {
        let catalog = self.catalog.iter().find(|catalog| catalog.provider == target.provider)?;
        catalog.models.iter().find(|model| model.id == target.model)
    }

    fn open_effort_menu(&mut self, target: Target, model: &ModelInfo) {
        let default_effort = model.resolved_default_effort();
        let chosen = target.effort.as_ref().filter(|effort| model.efforts.contains(effort));
        let chosen = chosen.or(default_effort.as_ref()).cloned();
        let mut preferred = None;
        let rows = model
            .efforts
            .iter()
            .enumerate()
            .map(|(index, effort)| {
                let in_use = chosen.as_ref() == Some(effort);
                if in_use {
                    preferred = Some(index);
                }
                let detail = if default_effort.as_ref() == Some(effort) { "default" } else { "" };
                let mark = if in_use { Mark::Current } else { Mark::None };
                let target = Target { effort: Some(effort.clone()), ..target.clone() };
                Row::new(effort.clone(), detail, mark, Choice::Effort(target))
            })
            .collect();
        self.menu = Some(Menu::new(format!("Effort · {}", model.name), MENU_HINT, rows, preferred));
    }

    /// `selected` is the row to stay on after a switch was flipped.
    fn open_options_menu(&mut self, target: Target, model: &ModelInfo, selected: Option<usize>) {
        let mut rows: Vec<Row> = model
            .options
            .iter()
            .map(|option| {
                let mark = if target.option_bool(&option.key) { Mark::On } else { Mark::Off };
                let choice = Choice::ToggleOption(target.clone(), option.key.clone());
                Row::new(option.label.clone(), option.description.clone(), mark, choice)
            })
            .collect();
        let done = rows.len();
        rows.push(Row::new("Done", target.label(), Mark::None, Choice::Apply(target)));
        let hint = "↑↓ move · Space switch on/off · Enter on Done · Esc cancel";
        self.menu = Some(Menu::new(format!("Options · {}", model.name), hint, rows, selected.or(Some(done))));
    }

    fn open_account_menu(&mut self) {
        let in_use = self.account().map(|account| account.id.clone());
        let mut rows = Vec::new();
        let mut preferred = None;
        for spec in sign_in_providers() {
            rows.push(Row::heading(spec.name));
            for account in self.accounts.iter().filter(|account| account.provider == spec.id) {
                let current = in_use.as_deref() == Some(account.id.as_str());
                if current {
                    preferred = Some(rows.len());
                }
                let detail = match &account.identity {
                    Some(identity) if identity != &account.label => {
                        format!("{identity} · {}", usage_summary(account))
                    }
                    _ => usage_summary(account),
                };
                let mark = if current { Mark::Current } else { Mark::None };
                rows.push(Row::new(account.label.clone(), detail, mark, Choice::Account(account.id.clone())));
            }
            let connected = self.accounts.iter().any(|account| account.provider == spec.id);
            if connected && !spec.has_profiles() {
                // One sign-in for the whole computer: there is no second account.
                continue;
            }
            let article = if spec.name.starts_with(['A', 'E', 'I', 'O', 'U']) { "an" } else { "a" };
            let label = format!("+ Connect {article} {} account", spec.name);
            let note = if spec.untried { "not yet tried with the real program" } else { "" };
            rows.push(Row::new(label, note, Mark::None, Choice::AddAccount(spec.id.to_string())));
        }
        // Accounts that work with an API key instead of a subscription.
        rows.push(Row::heading("API keys"));
        for account in self.accounts.iter().filter(|account| api_provider(&account.provider).is_some()) {
            let current = in_use.as_deref() == Some(account.id.as_str());
            if current {
                preferred = Some(rows.len());
            }
            let service = api_provider(&account.provider).map(|spec| spec.name).unwrap_or_default();
            let detail = if account.paused {
                usage_summary(account)
            } else if let Some(spend) = account.spend.as_ref().and_then(spend_summary) {
                format!("{service} · {spend}")
            } else {
                service.to_string()
            };
            let mark = if current { Mark::Current } else { Mark::None };
            rows.push(Row::new(account.label.clone(), detail, mark, Choice::Account(account.id.clone())));
        }
        rows.push(Row::new("+ Add an API key", "", Mark::None, Choice::AddAccount(ADD_API_KEY.to_string())));
        self.menu = Some(Menu::new("Account", MENU_HINT, rows, preferred));
    }

    fn open_permission_menu(&mut self) {
        let current = self.permission();
        let mut preferred = None;
        let rows = PermissionMode::ALL
            .into_iter()
            .enumerate()
            .map(|(index, mode)| {
                let about = match mode {
                    PermissionMode::Ask => "asks before changing files or running commands",
                    PermissionMode::AcceptEdits => "file edits go through; commands still ask",
                    PermissionMode::Plan => "only reads until you approve its plan",
                    PermissionMode::FullAuto => "no questions asked",
                };
                if mode == current {
                    preferred = Some(index);
                }
                let mark = if mode == current { Mark::Current } else { Mark::None };
                Row::new(mode.label(), about, mark, Choice::Permission(mode))
            })
            .collect();
        self.menu = Some(Menu::new("Permissions", MENU_HINT, rows, preferred));
    }

    async fn choose(&mut self, choice: Choice) {
        let selected = self.menu.take().map(|menu| menu.selected);
        match choice {
            Choice::Model(target) => match self.model_info(&target).cloned() {
                Some(model) if !model.efforts.is_empty() => self.open_effort_menu(target, &model),
                Some(model) if !model.options.is_empty() => self.open_options_menu(target, &model, None),
                _ => self.apply_target(target).await,
            },
            Choice::Effort(target) => match self.model_info(&target).cloned() {
                Some(model) if !model.options.is_empty() => self.open_options_menu(target, &model, None),
                _ => self.apply_target(target).await,
            },
            Choice::ToggleOption(mut target, key) => {
                if target.option_bool(&key) {
                    target.options.remove(&key);
                } else {
                    target.options.insert(key, true.into());
                }
                match self.model_info(&target).cloned() {
                    Some(model) => self.open_options_menu(target, &model, selected),
                    None => self.apply_target(target).await,
                }
            }
            Choice::Apply(target) => self.apply_target(target).await,
            Choice::Account(id) => self.apply_account(id).await,
            Choice::AddAccount(provider) if provider == ADD_API_KEY => {
                let ids: Vec<&str> = API_PROVIDERS.iter().map(|spec| spec.id).collect();
                self.say(format!("To add an API key, type /account add and one of: {}", ids.join(", ")));
            }
            Choice::AddAccount(provider) => self.action = Some(Action::AddAccount(provider)),
            Choice::Permission(mode) => self.apply_permission(mode).await,
            Choice::Profile(alias) => self.apply_profile(alias).await,
            Choice::ToggleSetting(name) => {
                let mut settings = self.settings.clone();
                if let Some(on) = switch(&mut settings, name) {
                    *on = !*on;
                }
                match self.client.set_settings(settings).await {
                    Ok(saved) => self.settings = saved,
                    Err(err) => self.fail(err),
                }
                self.open_settings_menu(selected);
            }
            Choice::ToggleSkill(name) => {
                let project_dir = self.project_dir().to_path_buf();
                let switched = match self.client.skills(Some(&project_dir)).await {
                    Ok(skills) => switch_skill(&self.client, &skills, &name, None).await,
                    Err(err) => Err(err),
                };
                if let Err(err) = switched {
                    self.fail(err);
                }
                if let Err(err) = self.open_skills_menu(selected).await {
                    self.fail(err);
                }
            }
            Choice::Prefill(text) => {
                self.focus = Focus::Input;
                self.input.set(&text);
            }
            Choice::RewindTo { seq, text, files } => {
                let mut rows = Vec::new();
                if files {
                    rows.push(Row::new(
                        "Files and conversation",
                        "put the files back as they were before this message",
                        Mark::None,
                        Choice::Rewind { seq, text: text.clone(), files: true },
                    ));
                }
                rows.push(Row::new(
                    "Conversation only",
                    "leave the files as they are now",
                    Mark::None,
                    Choice::Rewind { seq, text, files: false },
                ));
                self.menu = Some(Menu::new("What goes back?", MENU_HINT, rows, None));
            }
            Choice::Rewind { seq, text, files } => {
                let Some(id) = self.current.clone() else { return };
                match self.client.rewind(&id, seq, files).await {
                    Ok(()) => {
                        // The message can be changed and sent again.
                        self.focus = Focus::Input;
                        self.input.set(&text);
                        self.scroll = 0;
                    }
                    Err(err) => self.fail(err),
                }
            }
            Choice::Nothing => {}
            choice @ (Choice::OpenThread(_) | Choice::ImportChat { .. }) => self.library_choice(choice).await,
        }
    }

    async fn apply_profile(&mut self, alias: String) {
        match self.current.clone() {
            Some(id) => match self.client.set_profile(&id, &alias).await {
                Ok(snapshot) => {
                    self.upsert(snapshot);
                    self.say(format!("Now following the profile {alias}.{}", self.when()));
                }
                Err(err) => self.fail(err),
            },
            None => {
                self.draft.profile = Some(alias);
                self.draft_touched = true;
            }
        }
    }

    /// Words added when a change waits for the running step to finish.
    fn when(&self) -> &'static str {
        if self.busy() {
            " It takes over at the next message."
        } else {
            ""
        }
    }

    async fn apply_target(&mut self, target: Target) {
        let label = target.label();
        match self.current.clone() {
            Some(id) => match self.client.set_target(&id, target).await {
                Ok(snapshot) => {
                    self.upsert(snapshot);
                    self.say(format!("Now on {label}.{}", self.when()));
                }
                Err(err) => self.fail(err),
            },
            None => {
                let same_provider = self.account().is_some_and(|account| account.provider == target.provider);
                if !same_provider {
                    let first = self.accounts.iter().find(|account| account.provider == target.provider);
                    self.draft.account = first.map(|account| account.id.clone());
                }
                self.draft.target = target;
                self.draft.profile = None;
                self.draft_touched = true;
            }
        }
    }

    async fn apply_account(&mut self, account: String) {
        let Some(chosen) = self.accounts.iter().find(|known| known.id == account).cloned() else { return };
        match self.current.clone() {
            Some(id) => match self.client.set_account(&id, Some(account)).await {
                Ok(snapshot) => {
                    self.upsert(snapshot);
                    self.say(format!("Now using the account {}.{}", chosen.label, self.when()));
                }
                Err(err) => self.fail(err),
            },
            None => {
                if self.draft.target.provider != chosen.provider {
                    // Another provider's account brings its provider along.
                    let catalog = self.catalog.iter().find(|catalog| catalog.provider == chosen.provider);
                    self.draft.target = catalog
                        .and_then(ProviderCatalog::default_target)
                        .unwrap_or_else(|| Target::new(chosen.provider.clone(), "default"));
                }
                self.draft.account = Some(chosen.id);
                // Choosing the account yourself means one model, not a profile.
                self.draft.profile = None;
                self.draft_touched = true;
            }
        }
    }

    async fn apply_permission(&mut self, mode: PermissionMode) {
        match self.current.clone() {
            Some(id) => match self.client.set_permission(&id, mode).await {
                Ok(snapshot) => {
                    self.upsert(snapshot);
                    self.say(format!("Permissions: {}.{}", mode.label(), self.when()));
                }
                Err(err) => self.fail(err),
            },
            None => {
                self.draft.permission = mode;
                self.draft_touched = true;
            }
        }
    }
}

const RESUME_THREAD: &str = "OCTET_RESUME_THREAD";
const RESUME_DRAFT: &str = "OCTET_RESUME_DRAFT";
const RESUMED: &str = "OCTET_RESUMED";

fn pressed(key: &KeyEvent) -> bool {
    key.kind != KeyEventKind::Release
}

#[derive(Debug, PartialEq)]
enum Parsed<'a> {
    Command(&'static str, &'a str),
    /// Looks like a command, but there is none by that name.
    Unknown(&'a str),
    Message,
}

/// `typed_out` are the skills and commands of the user's that are sent to
/// the AI as messages; Octet's own commands come first.
fn parse_command<'a>(text: &'a str, typed_out: &[SlashName]) -> Parsed<'a> {
    let Some(body) = text.strip_prefix('/') else { return Parsed::Message };
    let (word, rest) = body.split_once(char::is_whitespace).unwrap_or((body, ""));
    let name = match word {
        "clear" => "new",
        "exit" | "q" => "quit",
        "models" => "model",
        "accounts" => "account",
        "profiles" => "profile",
        "setting" => "settings",
        "agent" => "agents",
        "automation" | "inbox" => "automations",
        "permission" | "perms" => "permissions",
        "changes" => "diff",
        "undo" | "back" => "rewind",
        "find" => "search",
        "isolate" => "isolation",
        "interrupt" => "stop",
        "?" => "help",
        other => other,
    };
    match COMMANDS.iter().find(|command| command.name == name) {
        Some(command) => Parsed::Command(command.name, rest.trim()),
        // `/debug the login`: a skill or a command of the user's, which the
        // engine writes out for the AI.
        None if typed_out.iter().any(|known| known.name.eq_ignore_ascii_case(word)) => Parsed::Message,
        // `/etc/hosts is odd` is a message about a path, not a command.
        None if !word.is_empty() && word.chars().all(|c| c.is_ascii_alphabetic()) && !rest.contains('/') => {
            Parsed::Unknown(word)
        }
        None => Parsed::Message,
    }
}

/// One-line summary of Computer Use status for the TUI notice bar.
fn computer_status_line(status: &ComputerStatus) -> String {
    let state = if status.enabled { "on" } else { "off" };
    let mode = crate::computer::mode_name(status.mode);
    let active = match (&status.active_thread, &status.active_app) {
        (Some(tid), Some(app)) => format!("active: {app} ({})", short_id(tid)),
        (Some(tid), None) => format!("active: thread {}", short_id(tid)),
        (None, _) => "idle".to_string(),
    };
    let sandbox = if status.sandbox_active {
        format!("sandbox: {}", status.sandbox_backend.as_deref().unwrap_or("active"))
    } else {
        "sandbox: stopped".to_string()
    };
    format!("Computer Use: {state} · mode: {mode} · {active} · {sandbox}")
}

/// Brief TUI status hint produced from a `Notification::ComputerAlert`.
fn computer_alert_notice(active: bool, app: Option<&str>, message: Option<&str>) -> Option<String> {
    let app = app.map(str::trim).filter(|s| !s.is_empty());
    let message = message.map(str::trim).filter(|s| !s.is_empty());
    if active {
        Some(match (app, message) {
            (Some(app), Some(msg)) => format!("Computer Use active ({app}): {msg} · /computer stop"),
            (Some(app), None) => format!("Computer Use active ({app}) · /computer stop"),
            (None, Some(msg)) => format!("Computer Use active: {msg} · /computer stop"),
            (None, None) => "Computer Use active · /computer stop".to_string(),
        })
    } else {
        message.map(|msg| match app {
            Some(app) => format!("Computer Use ({app}): {msg}"),
            None => format!("Computer Use: {msg}"),
        })
    }
}

/// Where a thread works, in a sentence.
fn where_it_works(meta: &ThreadMeta) -> String {
    match (&meta.workspace, meta.isolation) {
        _ if meta.parent.is_some() => {
            "This is a sub-agent: it works where the thread that started it works.".to_string()
        }
        (Some(workspace), _) => {
            format!("This thread works in its own copy of the project, on the branch {}.", workspace.branch)
        }
        (None, Isolation::Folder) => "This thread works in the project folder itself.".to_string(),
        (None, isolation) => where_it_will_work(isolation).to_string(),
    }
}

/// Where a thread that has not started yet is going to work.
fn where_it_will_work(isolation: Isolation) -> &'static str {
    match isolation {
        Isolation::Auto => {
            "Auto: this thread gets its own copy of the project if another thread is working in the \
             same folder when it starts; otherwise it works in the project folder."
        }
        Isolation::Folder => "This thread will work in the project folder itself.",
        Isolation::Copy => "This thread gets its own copy of the project when it starts.",
    }
}

fn parse_permission(text: &str) -> Option<PermissionMode> {
    let text = text.trim().to_ascii_lowercase().replace([' ', '_'], "-");
    match text.as_str() {
        "edits" | "accept" | "auto-accept" | "auto-accept-edits" => Some(PermissionMode::AcceptEdits),
        "auto" | "full" | "fullauto" => Some(PermissionMode::FullAuto),
        other => PermissionMode::parse(other),
    }
}

/// What all the names start with, compared without regard to case.
fn common_prefix(names: &[String]) -> String {
    let Some(first) = names.first() else { return String::new() };
    let mut length = first.chars().count();
    for name in &names[1..] {
        let same = first
            .chars()
            .zip(name.chars())
            .take_while(|(a, b)| a.to_lowercase().eq(b.to_lowercase()))
            .count();
        length = length.min(same);
    }
    first.chars().take(length).collect()
}

/// Files and folders in `dir` whose name starts with `typed`, folders marked.
/// Hidden ones only show when asked for by their dot.
fn files_starting_with(dir: &Path, typed: &str) -> Vec<(String, bool)> {
    let wanted = typed.to_lowercase();
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut found: Vec<(String, bool)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let hidden = name.starts_with('.') && !typed.starts_with('.');
            let matches = name.to_lowercase().starts_with(&wanted) && !name.contains(char::is_whitespace);
            (matches && !hidden).then(|| (name, entry.path().is_dir()))
        })
        .collect();
    found.sort();
    found
}

const NEW_DRAFT_KEY: &str = "__new__";

/// Save the current thread's unsent text and restore the target thread's draft.
fn switch_draft(
    drafts: &mut HashMap<String, String>,
    input: &mut Input,
    from: Option<&str>,
    to: Option<&str>,
) {
    if from == to {
        return;
    }
    let from_key = from.unwrap_or(NEW_DRAFT_KEY);
    let current = input.text().to_string();
    if current.is_empty() {
        drafts.remove(from_key);
    } else {
        drafts.insert(from_key.to_string(), current);
    }
    let to_key = to.unwrap_or(NEW_DRAFT_KEY);
    let restored = drafts.get(to_key).map(String::as_str).unwrap_or("");
    input.set(restored);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_commands_from_messages() {
        let parse_command = |text| super::parse_command(text, &[]);
        assert_eq!(parse_command("/model sonnet high"), Parsed::Command("model", "sonnet high"));
        assert_eq!(parse_command("/clear"), Parsed::Command("new", ""));
        assert_eq!(parse_command("/exit"), Parsed::Command("quit", ""));
        assert_eq!(parse_command("/modle"), Parsed::Unknown("modle"));
        assert_eq!(parse_command("/etc/hosts looks wrong"), Parsed::Message);
        assert_eq!(parse_command("/usr is read-only under /usr/lib"), Parsed::Message);
        assert_eq!(parse_command("/compact"), Parsed::Command("compact", ""));
        assert_eq!(parse_command("/computer"), Parsed::Command("computer", ""));
        assert_eq!(parse_command("/computer status"), Parsed::Command("computer", "status"));
        assert_eq!(parse_command("/computer on"), Parsed::Command("computer", "on"));
        assert_eq!(parse_command("/computer off"), Parsed::Command("computer", "off"));
        assert_eq!(parse_command("/computer stop"), Parsed::Command("computer", "stop"));
        assert_eq!(parse_command("/remember we use pnpm"), Parsed::Command("remember", "we use pnpm"));

        // A skill or a command of the user's is a message for the AI; one
        // named like a command of Octet's own does not get in its way.
        let name = |name: &str| SlashName { name: name.into(), ..Default::default() };
        let known = [name("debug"), name("model")];
        assert_eq!(parse_command("/debug the login"), Parsed::Unknown("debug"));
        assert_eq!(super::parse_command("/debug the login", &known), Parsed::Message);
        assert_eq!(super::parse_command("/Debug", &known), Parsed::Message);
        assert_eq!(super::parse_command("/model", &known), Parsed::Command("model", ""));
        assert_eq!(super::parse_command("/modle", &known), Parsed::Unknown("modle"));
        assert_eq!(parse_command("fix the / route"), Parsed::Message);
    }

    #[test]
    fn understands_permission_names() {
        assert_eq!(parse_permission("ask"), Some(PermissionMode::Ask));
        assert_eq!(parse_permission("accept-edits"), Some(PermissionMode::AcceptEdits));
        assert_eq!(parse_permission("Full Auto"), Some(PermissionMode::FullAuto));
        assert_eq!(parse_permission("plan"), Some(PermissionMode::Plan));
        assert_eq!(parse_permission("whatever"), None);
    }

    #[test]
    fn finds_what_names_have_in_common() {
        let names = |list: &[&str]| list.iter().map(|name| name.to_string()).collect::<Vec<_>>();
        assert_eq!(common_prefix(&names(&["main.rs", "Makefile", "manifest.toml"])), "ma");
        assert_eq!(common_prefix(&names(&["src"])), "src");
        assert_eq!(common_prefix(&names(&["a", "b"])), "");
    }

    #[test]
    fn completes_file_names_in_a_folder() {
        let dir = std::env::temp_dir().join(format!("octet-complete-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("setup.md"), "").unwrap();
        std::fs::write(dir.join(".secret"), "").unwrap();
        assert_eq!(
            files_starting_with(&dir, "S"),
            [("setup.md".to_string(), false), ("src".to_string(), true)]
        );
        assert_eq!(
            files_starting_with(&dir, ""),
            [("setup.md".to_string(), false), ("src".to_string(), true)]
        );
        assert_eq!(files_starting_with(&dir, ".s"), [(".secret".to_string(), false)]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn preserves_unsent_drafts_when_switching_threads() {
        let mut drafts = HashMap::new();
        let mut input = Input::default();

        // Type in new thread, then switch to thread A.
        input.set("draft for new");
        switch_draft(&mut drafts, &mut input, None, Some("t-a"));
        assert_eq!(input.text(), "");
        assert_eq!(drafts.get(NEW_DRAFT_KEY).map(String::as_str), Some("draft for new"));

        // Type in thread A, switch to thread B.
        input.set("draft for A");
        switch_draft(&mut drafts, &mut input, Some("t-a"), Some("t-b"));
        assert_eq!(input.text(), "");
        assert_eq!(drafts.get("t-a").map(String::as_str), Some("draft for A"));

        // Type in thread B, switch back to thread A.
        input.set("draft for B");
        switch_draft(&mut drafts, &mut input, Some("t-b"), Some("t-a"));
        assert_eq!(input.text(), "draft for A");

        // Clear thread A's draft and switch back to thread B.
        input.set("");
        switch_draft(&mut drafts, &mut input, Some("t-a"), Some("t-b"));
        assert_eq!(input.text(), "draft for B");
        assert!(!drafts.contains_key("t-a"));

        // Switch back to new thread.
        switch_draft(&mut drafts, &mut input, Some("t-b"), None);
        assert_eq!(input.text(), "draft for new");
    }

    #[test]
    fn formats_computer_status_and_alert_hints() {
        let off = ComputerStatus::default();
        assert_eq!(computer_status_line(&off), "Computer Use: off · mode: scoped · idle · sandbox: stopped");
        let active = ComputerStatus {
            enabled: true,
            mode: octet_core::proto::ComputerMode::VirtualDesktop,
            active_thread: Some("thread-abcdef12".into()),
            active_app: Some("calculator".into()),
            sandbox_active: true,
            sandbox_backend: Some("virtual_desktop".into()),
            ..ComputerStatus::default()
        };
        assert_eq!(
            computer_status_line(&active),
            "Computer Use: on · mode: virtual-desktop · active: calculator (abcdef12) · sandbox: virtual_desktop"
        );

        assert_eq!(
            computer_alert_notice(true, Some("calculator"), Some("Clicked e1 in calculator")),
            Some("Computer Use active (calculator): Clicked e1 in calculator · /computer stop".into())
        );
        assert_eq!(
            computer_alert_notice(false, Some("calculator"), Some("Paused because Escape was pressed.")),
            Some("Computer Use (calculator): Paused because Escape was pressed.".into())
        );
        assert_eq!(computer_alert_notice(false, None, None), None);
    }
}
