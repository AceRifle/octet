//! How a window (the terminal UI, `octet run`, later the desktop app) talks
//! to the engine. Starts the engine when none is running.
//!
//! The engine is usually this computer's, reached over its local socket
//! ([`connect`]). [`Client::over`] makes the same client for an engine that
//! is reached some other way (another computer's, through Octet Connect):
//! whoever calls it carries the lines.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Utc};
use octet_accounts::secrets;
use octet_accounts::server_key::Kept;
use octet_core::event::{ApprovalDecision, Event, QuestionAnswer};
use octet_core::ipc::{self, Conn};
use octet_core::model::{
    Account, AccountKind, AgentInfo, CommandInfo, Isolation, LibraryItem, LibraryKind, McpServerInfo,
    PermissionMode, Profile, ProviderCatalog, RemoteHelper, SkillInfo, Target,
};
use octet_core::paths::Paths;
use octet_core::proc;
use octet_core::proto::{
    Automation, BrowserGo, BrowserInput, BrowserLoad, BrowserState, BrowserTab, ComputerControlAction,
    ComputerInput, ComputerSandboxAction, ComputerState, ComputerStatus, ComputerWindow, Defaults, DiffView,
    EngineFrame, EngineStatus, FolderList, GithubAccount, GithubAccountKind, GithubLogin, GithubRepo, Hello,
    ImportableChat, Notification, Passphrase, Request, Response, RewindPoint, Role, SearchHit, SecretList,
    SecretValue, ServerInfo, ServerKeyInfo, ServerRule, Settings, SignInStep, TerminalInfo, ThreadDraft,
    ThreadSnapshot, UiFrame, UsageHistory, Welcome,
};
use tokio::sync::{mpsc, oneshot};

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Response, String>>>>>;

/// A connection to the engine. Cheap to clone; all clones share it.
#[derive(Clone)]
pub struct Client {
    outgoing: mpsc::UnboundedSender<String>,
    pending: Pending,
    next_id: Arc<AtomicU64>,
    engine: Arc<Welcome>,
    /// Set (while holding `pending`) once nothing more can arrive from the
    /// engine: a request made after that fails at once instead of waiting
    /// for an answer that cannot come.
    ended: Arc<AtomicBool>,
    /// For an engine that is not this computer's ([`Client::over`]): what
    /// to say when the way to it is gone.
    lost: Option<Arc<str>>,
}

/// Where a page is opened (`Client::browser_open`).
#[derive(Debug, Clone, Copy)]
pub enum BrowserAddress<'a> {
    /// A whole address: `http:`, `https:` or `about:blank`.
    Address(&'a str),
    /// A port of the engine's computer: `http://localhost:<port>/`.
    Port(u16),
}

/// What bringing the project's work into a thread came to
/// (`Client::thread_update`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Updated {
    /// It was done (or there was nothing to do): the sentence that says so.
    Done(String),
    /// These files clash; the combining was left open in the copy.
    Clash(Vec<String>),
}

/// An account to register with the engine.
pub struct NewAccount {
    pub provider: String,
    pub kind: AccountKind,
    pub label: String,
    /// Set when the profile folder was created under this id beforehand.
    pub id: Option<String>,
    pub profile_dir: Option<PathBuf>,
    pub identity: Option<String>,
    /// For an API-key account: the service's address, when not the usual one.
    pub base_url: Option<String>,
}

/// A thread to start. What is left out is filled in by the engine.
#[derive(Default)]
pub struct NewThread {
    pub project_dir: PathBuf,
    pub target: Option<Target>,
    pub account: Option<String>,
    pub permission: Option<PermissionMode>,
    /// Follow this Model Profile instead of one fixed model.
    pub profile: Option<String>,
    /// Where the thread works; decided at its first message when left out.
    pub isolation: Option<Isolation>,
}

/// Things the engine tells a window without being asked. The stream ends
/// when the engine goes away.
pub type Notifications = mpsc::UnboundedReceiver<Notification>;

/// Connect to the engine, starting it first when it is not running. An
/// engine left over from an older version is replaced.
pub async fn connect(paths: &Paths) -> Result<(Client, Notifications)> {
    paths.ensure()?;
    for _ in 0..3 {
        let (client, notifications) = connect_or_start(paths).await?;
        if !octet_update::is_newer(octet_core::version(), &client.engine.version) {
            return Ok((client, notifications));
        }
        // Threads keep working through this: only the coordinator restarts.
        let _ = client.request(Request::Shutdown { for_update: true }).await;
        drop(client);
        wait_until_gone(paths).await;
    }
    bail!("could not replace the older Octet engine that is still running")
}

/// Connect only if an engine is already running.
pub async fn connect_existing(paths: &Paths) -> Result<Option<(Client, Notifications)>> {
    match ipc::connect(&paths.socket()).await {
        Ok(conn) => Ok(Some(handshake(conn).await?)),
        Err(err) if ipc::is_absent(&err) => Ok(None),
        Err(err) => Err(err.into()),
    }
}

async fn connect_or_start(paths: &Paths) -> Result<(Client, Notifications)> {
    if let Some(connected) = connect_existing(paths).await? {
        return Ok(connected);
    }
    start_engine(paths)?;
    let mut last_error = None;
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        match ipc::connect(&paths.socket()).await {
            Ok(conn) => return handshake(conn).await,
            Err(err) => last_error = Some(err),
        }
    }
    Err(anyhow!(
        "Octet's background engine did not start ({}). See {}",
        last_error.map(|err| err.to_string()).unwrap_or_default(),
        engine_log(paths).display()
    ))
}

fn engine_log(paths: &Paths) -> std::path::PathBuf {
    paths.logs_dir().join("engine.log")
}

/// Start the engine as a background process of its own.
pub fn start_engine(paths: &Paths) -> Result<()> {
    let exe = proc::current_binary(paths);
    let home = paths.root().to_string_lossy().into_owned();
    proc::spawn_detached(&exe, &["__engine"], &[("OCTET_HOME", &home)], &engine_log(paths))
        .with_context(|| format!("could not start {}", exe.display()))?;
    Ok(())
}

async fn wait_until_gone(paths: &Paths) {
    for _ in 0..100 {
        match ipc::connect(&paths.socket()).await {
            Err(err) if ipc::is_absent(&err) => return,
            _ => tokio::time::sleep(Duration::from_millis(50)).await,
        }
    }
}

async fn handshake(conn: Conn) -> Result<(Client, Notifications)> {
    let Conn { mut reader, mut writer } = conn;
    writer
        .write(&Hello {
            role: Role::Ui,
            version: octet_core::version().to_string(),
            protocol: octet_core::PROTOCOL,
            thread: None,
            terminal: None,
            background: false,
        })
        .await?;
    let welcome = tokio::time::timeout(Duration::from_secs(10), reader.read::<Welcome>())
        .await
        .map_err(|_| anyhow!("the engine did not answer"))??
        .ok_or_else(|| anyhow!("the engine closed the connection"))??;
    can_talk(&welcome)?;

    let (outgoing, mut lines) = mpsc::unbounded_channel::<String>();
    tokio::spawn(async move {
        while let Some(line) = lines.recv().await {
            if writer.write_line(&line).await.is_err() {
                break;
            }
        }
    });

    let pending: Pending = Arc::default();
    let (notify, notifications) = mpsc::unbounded_channel();
    let waiting = pending.clone();
    let ended: Arc<AtomicBool> = Arc::default();
    let over = ended.clone();
    tokio::spawn(async move {
        loop {
            match reader.read::<EngineFrame>().await {
                Ok(Some(Ok(frame))) => deliver(frame, &waiting, &notify),
                // Something a newer engine says that this window does not know.
                Ok(Some(Err(_))) => continue,
                Ok(None) | Err(_) => break,
            }
        }
        end(&waiting, &over);
    });

    Ok((
        Client {
            outgoing,
            pending,
            next_id: Arc::new(AtomicU64::new(1)),
            engine: Arc::new(welcome),
            ended,
            lost: None,
        },
        notifications,
    ))
}

/// Nothing more can arrive from the engine: whoever is still waiting learns
/// that no answer will come, and nobody waits from now on.
fn end(waiting: &Pending, ended: &AtomicBool) {
    let mut waiting = waiting.lock().unwrap();
    ended.store(true, Ordering::SeqCst);
    waiting.clear();
}

/// Hand one thing the engine said to whoever it is for: an answer to the
/// request that waits for it, anything else to the window.
fn deliver(frame: EngineFrame, waiting: &Pending, notify: &mpsc::UnboundedSender<Notification>) {
    match frame {
        EngineFrame::Response { id, ok, err } => {
            if let Some(answer) = waiting.lock().unwrap().remove(&id) {
                let _ = answer.send(match (ok, err) {
                    (Some(response), _) => Ok(response),
                    (None, Some(err)) => Err(err),
                    (None, None) => Err("the engine sent an empty answer".to_string()),
                });
            }
        }
        EngineFrame::Notify(notification) => {
            let _ = notify.send(notification);
        }
    }
}

/// Whether this window and the engine it reached can talk at all. The
/// protocol's number only changes when they cannot; everything else an
/// engine can or cannot do is in its list of capabilities.
fn can_talk(engine: &Welcome) -> Result<()> {
    if engine.protocol == octet_core::PROTOCOL {
        return Ok(());
    }
    let (older, newer) = if engine.protocol < octet_core::PROTOCOL {
        ("the Octet that is running in the background", "this window")
    } else {
        ("this window", "the Octet that is running in the background")
    };
    bail!(
        "Octet {} ({older}) is too old to work with Octet {} ({newer}). Update Octet on this computer          with: octet update",
        if engine.protocol < octet_core::PROTOCOL { engine.version.as_str() } else { octet_core::version() },
        if engine.protocol < octet_core::PROTOCOL { octet_core::version() } else { engine.version.as_str() },
    )
}

impl Client {
    /// A client for an engine that was greeted already and is reached over
    /// lines somebody else carries: another computer's engine, through
    /// Octet Connect. `welcome` is what that engine answered to the
    /// greeting. Every line put into `outgoing` must reach the engine as it
    /// is (a `UiFrame` as JSON), and every line the engine says (an
    /// `EngineFrame` as JSON) goes into `incoming`. When `incoming` ends,
    /// the notifications end and every request, waiting or new, fails with
    /// `lost`: a sentence for a person, such as "The connection to Server
    /// was lost."
    ///
    /// Nothing is started, replaced or checked here: whether the two
    /// versions can talk at all ([`Client::engine_protocol`]) is for the
    /// caller to look at, since only it knows what to call the other side.
    /// Must be called inside a tokio runtime.
    pub fn over(
        welcome: Welcome,
        outgoing: mpsc::UnboundedSender<String>,
        mut incoming: mpsc::UnboundedReceiver<String>,
        lost: &str,
    ) -> (Client, Notifications) {
        let pending: Pending = Arc::default();
        let (notify, notifications) = mpsc::unbounded_channel();
        let waiting = pending.clone();
        let ended: Arc<AtomicBool> = Arc::default();
        let over = ended.clone();
        tokio::spawn(async move {
            while let Some(line) = incoming.recv().await {
                // (What a newer engine says that this window does not know is skipped.)
                if let Ok(frame) = serde_json::from_str::<EngineFrame>(&line) {
                    deliver(frame, &waiting, &notify);
                }
            }
            end(&waiting, &over);
        });
        let client = Client {
            outgoing,
            pending,
            next_id: Arc::new(AtomicU64::new(1)),
            engine: Arc::new(welcome),
            ended,
            lost: Some(Arc::from(lost)),
        };
        (client, notifications)
    }

    /// The number of the protocol the engine speaks. A window and an engine
    /// with different numbers cannot talk at all.
    pub fn engine_protocol(&self) -> u32 {
        self.engine.protocol
    }

    /// Version of the engine this client is connected to.
    pub fn engine_version(&self) -> &str {
        &self.engine.version
    }

    /// What the engine this client reached can do, by name
    /// (`octet_core::proto::CAPABILITIES`). An engine from before the list
    /// names nothing.
    pub fn capabilities(&self) -> &[String] {
        &self.engine.capabilities
    }

    /// Whether the engine can do this. A window offers only what it can.
    pub fn can(&self, capability: &str) -> bool {
        self.engine.capabilities.iter().any(|name| name == capability)
    }

    pub async fn request(&self, request: Request) -> Result<Response> {
        self.send_request(request, None).await
    }

    /// Ask under a name of the window's own choosing (1 to 64 characters):
    /// asking the same thing again under the same name does nothing a
    /// second time and is given the first answer. For windows whose
    /// connection may drop before the answer arrives.
    pub async fn request_as(&self, name: &str, request: Request) -> Result<Response> {
        self.send_request(request, Some(name.to_string())).await
    }

    async fn send_request(&self, request: Request, request_id: Option<String>) -> Result<Response> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (answer, answered) = oneshot::channel();
        // (`lost`: the sentence of a client for an engine somewhere else.)
        let gone = || match &self.lost {
            Some(lost) => anyhow!("{lost}"),
            None => anyhow!("Octet's engine is not running any more"),
        };
        {
            // The connection has ended: nobody would ever answer.
            let mut pending = self.pending.lock().unwrap();
            if self.ended.load(Ordering::SeqCst) {
                return Err(gone());
            }
            pending.insert(id, answer);
        }
        let line = serde_json::to_string(&UiFrame { id, req: request, request_id })?;
        if self.outgoing.send(line).is_err() {
            self.pending.lock().unwrap().remove(&id);
            return Err(gone());
        }
        match (answered.await, &self.lost) {
            (Ok(Ok(response)), _) => Ok(response),
            (Ok(Err(message)), _) => Err(anyhow!(message)),
            (Err(_), Some(lost)) => Err(anyhow!("{lost}")),
            (Err(_), None) => Err(anyhow!("Octet's engine stopped before it answered")),
        }
    }

    async fn expect_ok(&self, request: Request) -> Result<()> {
        self.request(request).await.map(|_| ())
    }

    async fn expect_thread(&self, request: Request) -> Result<ThreadSnapshot> {
        match self.request(request).await? {
            Response::Thread(thread) => Ok(thread),
            other => Err(unexpected(&other)),
        }
    }

    async fn expect_done(&self, request: Request) -> Result<String> {
        match self.request(request).await? {
            Response::Done { text } => Ok(text),
            other => Err(unexpected(&other)),
        }
    }

    pub async fn create_thread(
        &self,
        project_dir: &Path,
        target: Option<Target>,
        account: Option<String>,
        permission: Option<PermissionMode>,
    ) -> Result<ThreadSnapshot> {
        let project_dir = project_dir.to_path_buf();
        self.start_thread(NewThread { project_dir, target, account, permission, ..Default::default() }).await
    }

    /// Start a thread, with a say in everything it starts with.
    pub async fn start_thread(&self, new: NewThread) -> Result<ThreadSnapshot> {
        self.start_thread_with_title(new, None).await
    }

    /// Start a thread with an optional explicit initial title.
    pub async fn start_thread_with_title(
        &self,
        new: NewThread,
        title: Option<String>,
    ) -> Result<ThreadSnapshot> {
        self.expect_thread(Request::ThreadCreate {
            project_dir: new.project_dir,
            target: new.target,
            account: new.account,
            permission: new.permission,
            title,
            profile: new.profile,
            isolation: new.isolation,
        })
        .await
    }

    /// Start a thread that follows a Model Profile.
    pub async fn create_profile_thread(
        &self,
        project_dir: &Path,
        profile: &str,
        permission: Option<PermissionMode>,
    ) -> Result<ThreadSnapshot> {
        self.start_thread(NewThread {
            project_dir: project_dir.to_path_buf(),
            permission,
            profile: Some(profile.to_string()),
            ..Default::default()
        })
        .await
    }

    pub async fn threads(&self, include_archived: bool) -> Result<Vec<ThreadSnapshot>> {
        match self.request(Request::ThreadList { include_archived }).await? {
            Response::Threads(threads) => Ok(threads),
            other => Err(unexpected(&other)),
        }
    }

    /// Start following a thread. Returns its state and its stored events
    /// from `from_seq` on; newer ones arrive as notifications.
    pub async fn subscribe(&self, thread: &str, from_seq: u64) -> Result<(ThreadSnapshot, Vec<Event>)> {
        match self.request(Request::ThreadSubscribe { thread: thread.to_string(), from_seq }).await? {
            Response::Subscribed { thread, events } => Ok((thread, events)),
            other => Err(unexpected(&other)),
        }
    }

    pub async fn unsubscribe(&self, thread: &str) -> Result<()> {
        self.expect_ok(Request::ThreadUnsubscribe { thread: thread.to_string() }).await
    }

    pub async fn send(&self, thread: &str, text: &str) -> Result<()> {
        self.send_with(thread, text, &[]).await
    }

    /// Send a message with files attached: full paths of files that exist.
    pub async fn send_with(&self, thread: &str, text: &str, attachments: &[PathBuf]) -> Result<()> {
        self.expect_ok(Request::Send {
            thread: thread.to_string(),
            text: text.to_string(),
            attachments: attachments.to_vec(),
            wait_for_helpers: false,
            from_thread: None,
            from_title: None,
        })
        .await
    }

    /// Send a message attributed to another thread (`thread_send`).
    pub async fn send_from(
        &self,
        thread: &str,
        text: &str,
        from_thread: &str,
        from_title: Option<&str>,
    ) -> Result<()> {
        self.expect_ok(Request::Send {
            thread: thread.to_string(),
            text: text.to_string(),
            attachments: Vec::new(),
            wait_for_helpers: false,
            from_thread: Some(from_thread.to_string()),
            from_title: from_title.map(str::to_string),
        })
        .await
    }

    /// Save or clear a thread's unsent draft. Newest `updated_at` wins.
    pub async fn set_thread_draft(
        &self,
        thread: &str,
        text: &str,
        updated_at: DateTime<Utc>,
    ) -> Result<Option<ThreadDraft>> {
        match self
            .request(Request::ThreadDraftSet {
                thread: thread.to_string(),
                text: text.to_string(),
                updated_at,
            })
            .await?
        {
            Response::ThreadDraft { draft, .. } => Ok(draft),
            other => Err(unexpected(&other)),
        }
    }

    pub async fn steer_queued(&self, thread: &str, queue_id: u64) -> Result<()> {
        self.expect_ok(Request::Steer {
            thread: thread.to_string(),
            queue_id: Some(queue_id),
            text: None,
            attachments: Vec::new(),
            from_thread: None,
            from_title: None,
        })
        .await
    }

    pub async fn steer_text(&self, thread: &str, text: &str) -> Result<()> {
        self.steer_text_with(thread, text, &[]).await
    }

    /// Push a new message into the running work, with files attached.
    pub async fn steer_text_with(&self, thread: &str, text: &str, attachments: &[PathBuf]) -> Result<()> {
        self.expect_ok(Request::Steer {
            thread: thread.to_string(),
            queue_id: None,
            text: Some(text.to_string()),
            attachments: attachments.to_vec(),
            from_thread: None,
            from_title: None,
        })
        .await
    }

    /// Steer (or politely queue behind an active human turn) a message attributed
    /// to another thread (`thread_send`).
    pub async fn steer_from(
        &self,
        thread: &str,
        text: &str,
        from_thread: &str,
        from_title: Option<&str>,
    ) -> Result<()> {
        self.expect_ok(Request::Steer {
            thread: thread.to_string(),
            queue_id: None,
            text: Some(text.to_string()),
            attachments: Vec::new(),
            from_thread: Some(from_thread.to_string()),
            from_title: from_title.map(str::to_string),
        })
        .await
    }

    /// The user's own tool servers and, with a project folder, that
    /// project's. No secret is part of the list.
    pub async fn mcp_servers(&self, project_dir: Option<&Path>) -> Result<Vec<McpServerInfo>> {
        let request = Request::McpServers { project_dir: project_dir.map(Path::to_path_buf) };
        match self.request(request).await? {
            Response::McpServers(servers) => Ok(servers),
            other => Err(unexpected(&other)),
        }
    }

    /// Try a tool server out. One sentence saying what it offers, or an
    /// error saying why it did not work.
    pub async fn mcp_test(&self, name: &str, project_dir: Option<&Path>) -> Result<String> {
        let request =
            Request::McpTest { name: name.to_string(), project_dir: project_dir.map(Path::to_path_buf) };
        match self.request(request).await? {
            Response::Done { text } => Ok(text),
            other => Err(unexpected(&other)),
        }
    }

    pub async fn dequeue(&self, thread: &str, queue_id: u64) -> Result<()> {
        self.expect_ok(Request::Dequeue { thread: thread.to_string(), queue_id }).await
    }

    /// Let a held queue go on (`ThreadSnapshot::queue_held`).
    pub async fn resume_queue(&self, thread: &str) -> Result<()> {
        self.expect_ok(Request::ResumeQueue { thread: thread.to_string() }).await
    }

    /// Change the text of a message that is still queued.
    pub async fn edit_queued(&self, thread: &str, queue_id: u64, text: &str) -> Result<()> {
        self.expect_ok(Request::EditQueued { thread: thread.to_string(), queue_id, text: text.to_string() })
            .await
    }

    pub async fn interrupt(&self, thread: &str) -> Result<()> {
        self.expect_ok(Request::Interrupt { thread: thread.to_string() }).await
    }

    /// Immediately force-stop a hung or silent turn without waiting for graceful
    /// shutdown.
    pub async fn force_stop(&self, thread: &str) -> Result<()> {
        self.expect_ok(Request::ThreadForceStop { thread: thread.to_string() }).await
    }

    /// Carry on now with a thread that waits to carry on by itself.
    pub async fn continue_now(&self, thread: &str) -> Result<()> {
        self.expect_ok(Request::ContinueNow { thread: thread.to_string() }).await
    }

    /// Stop a thread's wait to carry on by itself.
    pub async fn cancel_wait(&self, thread: &str) -> Result<()> {
        self.expect_ok(Request::CancelWait { thread: thread.to_string() }).await
    }

    /// Toggle whether a waiting thread carries on automatically when its wait ends.
    pub async fn set_wait_auto_continue(&self, thread: &str, auto_continue: bool) -> Result<()> {
        self.expect_ok(Request::SetWaitAutoContinue { thread: thread.to_string(), auto_continue }).await
    }

    pub async fn approve(&self, thread: &str, approval_id: &str, decision: ApprovalDecision) -> Result<()> {
        self.expect_ok(Request::Approve {
            thread: thread.to_string(),
            approval_id: approval_id.to_string(),
            decision,
        })
        .await
    }

    /// The person's answer to an open question of the thread (`answers`,
    /// one per question), or `dismissed` to close it without one.
    pub async fn answer(
        &self,
        thread: &str,
        question_id: &str,
        answers: Vec<QuestionAnswer>,
        dismissed: bool,
    ) -> Result<()> {
        self.expect_ok(Request::Answer {
            thread: thread.to_string(),
            question_id: question_id.to_string(),
            answers,
            dismissed,
        })
        .await
    }

    pub async fn set_target(&self, thread: &str, target: Target) -> Result<ThreadSnapshot> {
        self.expect_thread(Request::SetTarget { thread: thread.to_string(), target }).await
    }

    pub async fn set_account(&self, thread: &str, account: Option<String>) -> Result<ThreadSnapshot> {
        self.expect_thread(Request::SetAccount { thread: thread.to_string(), account }).await
    }

    pub async fn set_permission(&self, thread: &str, mode: PermissionMode) -> Result<ThreadSnapshot> {
        self.expect_thread(Request::SetPermission { thread: thread.to_string(), mode }).await
    }

    pub async fn rename(&self, thread: &str, title: &str) -> Result<ThreadSnapshot> {
        self.expect_thread(Request::Rename { thread: thread.to_string(), title: title.to_string() }).await
    }

    pub async fn archive(&self, thread: &str, archived: bool) -> Result<ThreadSnapshot> {
        self.expect_thread(Request::Archive { thread: thread.to_string(), archived }).await
    }

    pub async fn set_thread_extra_dirs(&self, thread: &str, dirs: Vec<PathBuf>) -> Result<ThreadSnapshot> {
        self.expect_thread(Request::ThreadExtraDirsSet { thread: thread.to_string(), dirs }).await
    }

    pub async fn set_project_extra_dirs(&self, project_dir: &Path, dirs: Vec<PathBuf>) -> Result<Settings> {
        match self
            .request(Request::ProjectExtraDirsSet { project_dir: project_dir.to_path_buf(), dirs })
            .await?
        {
            Response::Settings(settings) => Ok(settings),
            other => Err(unexpected(&other)),
        }
    }

    /// Move an idle thread (without its own git worktree copy) to another
    /// project folder (capability `project_relocate`).
    pub async fn move_thread_project(&self, thread: &str, project_dir: &Path) -> Result<ThreadSnapshot> {
        self.expect_thread(Request::ThreadMoveProject {
            thread: thread.to_string(),
            project_dir: project_dir.to_path_buf(),
        })
        .await
    }

    /// Move an idle folder-mode thread into its own git worktree copy
    /// (capability `promote_worktree`).
    pub async fn promote_worktree(&self, thread: &str) -> Result<ThreadSnapshot> {
        self.expect_thread(Request::ThreadPromoteWorktree { thread: thread.to_string() }).await
    }

    /// Re-point a project whose folder moved on disk from `from` to `to`
    /// (capability `project_relocate`). Returns how many threads moved.
    pub async fn relocate_project(&self, from: &Path, to: &Path) -> Result<usize> {
        match self
            .request(Request::ProjectRelocate { from: from.to_path_buf(), to: to.to_path_buf() })
            .await?
        {
            Response::ProjectRelocated { moved } => Ok(moved),
            other => Err(unexpected(&other)),
        }
    }

    /// Delete a thread for good, with its sub-agent threads (capability
    /// `thread_delete`); `worktree`: its own copy of the project goes too.
    /// Answered once the threads have gone.
    pub async fn delete_thread(&self, thread: &str, worktree: bool) -> Result<()> {
        match self.request(Request::ThreadDelete { thread: thread.to_string(), worktree }).await? {
            Response::Ok => Ok(()),
            other => Err(unexpected(&other)),
        }
    }

    /// What deleting a thread would remove: the number of files in its own
    /// folder (a thread without a project), and whether its copy of the
    /// project is its alone.
    pub async fn thread_delete_look(&self, thread: &str) -> Result<(u64, bool)> {
        match self.request(Request::ThreadDeleteLook { thread: thread.to_string() }).await? {
            Response::ThreadDeleteLook { files, worktree_alone } => Ok((files, worktree_alone)),
            other => Err(unexpected(&other)),
        }
    }

    /// The projects of this computer, saying whether each folder is still
    /// there (capability `project_pages`).
    pub async fn project_list(&self) -> Result<Vec<octet_core::proto::ProjectInfo>> {
        self.projects(Request::ProjectList {}).await
    }

    /// Name or pin a project (`None` leaves a field as it is; an empty
    /// name takes the person's name away); the new list.
    pub async fn project_set(
        &self,
        dir: &Path,
        name: Option<&str>,
        pinned: Option<bool>,
    ) -> Result<Vec<octet_core::proto::ProjectInfo>> {
        let request = Request::ProjectSet {
            dir: dir.to_path_buf(),
            name: name.map(str::to_string),
            pinned,
            check: None,
        };
        self.projects(request).await
    }

    /// Set the command run after a Merge all of the project (an empty one
    /// takes it away); the new list (capability `project_merge`).
    pub async fn project_set_check(
        &self,
        dir: &Path,
        check: &str,
    ) -> Result<Vec<octet_core::proto::ProjectInfo>> {
        let request = Request::ProjectSet {
            dir: dir.to_path_buf(),
            name: None,
            pinned: None,
            check: Some(check.to_string()),
        };
        self.projects(request).await
    }

    /// A project's branch and its threads together; from now on this
    /// connection is told when that changes (capability `project_merge`).
    pub async fn project_work(&self, dir: &Path) -> Result<octet_core::proto::ProjectWork> {
        match self.request(Request::ProjectWork { dir: dir.to_path_buf() }).await? {
            Response::ProjectWork(work) => Ok(work),
            other => Err(unexpected(&other)),
        }
    }

    /// Bring the project's work into the thread's copy: what was done, or,
    /// with `leave_open`, the files that clash (the combining is then left
    /// open in the copy).
    pub async fn thread_update(&self, thread: &str, leave_open: bool) -> Result<Updated> {
        match self.request(Request::ThreadUpdate { thread: thread.to_string(), leave_open }).await? {
            Response::Done { text } => Ok(Updated::Done(text)),
            Response::Clash { files } => Ok(Updated::Clash(files)),
            other => Err(unexpected(&other)),
        }
    }

    /// Undo the combining left open in the thread's copy.
    pub async fn thread_update_undo(&self, thread: &str) -> Result<String> {
        self.expect_done(Request::ThreadUpdateUndo { thread: thread.to_string() }).await
    }

    /// Merge the project's threads one after the other: `threads` in that
    /// order, or every thread with something to merge.
    pub async fn project_merge_all(
        &self,
        dir: &Path,
        threads: Option<Vec<String>>,
    ) -> Result<octet_core::proto::MergedAll> {
        match self.request(Request::ProjectMergeAll { dir: dir.to_path_buf(), threads }).await? {
            Response::MergedAll(merged) => Ok(merged),
            other => Err(unexpected(&other)),
        }
    }

    /// Push the project's branch to `origin`.
    pub async fn project_push(&self, dir: &Path) -> Result<String> {
        self.expect_done(Request::ProjectPush { dir: dir.to_path_buf() }).await
    }

    /// Bring in what the branch the project's branch follows has gained
    /// (forward only): what was done.
    pub async fn project_pull(&self, dir: &Path) -> Result<String> {
        self.expect_done(Request::ProjectPull { dir: dir.to_path_buf() }).await
    }

    /// The GitHub accounts, each with whether it can be used now. The
    /// engine tells this connection of changes from now on
    /// (`Notification::GithubAccounts`).
    pub async fn github_accounts(&self) -> Result<Vec<GithubAccount>> {
        match self.request(Request::GithubAccounts {}).await? {
            Response::GithubAccounts(accounts) => Ok(accounts),
            other => Err(unexpected(&other)),
        }
    }

    /// The logins the `gh` program on the engine's computer has.
    pub async fn github_logins(&self) -> Result<Vec<GithubLogin>> {
        match self.request(Request::GithubLogins {}).await? {
            Response::GithubLogins(logins) => Ok(logins),
            other => Err(unexpected(&other)),
        }
    }

    /// Add (or change) a GitHub account. For a `Token` account its token
    /// must be in this computer's key store already, under `id`.
    pub async fn github_account_add(
        &self,
        id: &str,
        label: &str,
        host: &str,
        login: &str,
        kind: GithubAccountKind,
    ) -> Result<GithubAccount> {
        let request = Request::GithubAccountAdd {
            id: id.to_string(),
            label: label.to_string(),
            host: host.to_string(),
            login: login.to_string(),
            kind,
        };
        match self.request(request).await? {
            Response::GithubAccount(account) => Ok(account),
            other => Err(unexpected(&other)),
        }
    }

    pub async fn github_account_remove(&self, id: &str) -> Result<()> {
        self.expect_ok(Request::GithubAccountRemove { id: id.to_string() }).await
    }

    /// The repositories the account can reach on GitHub, newest first.
    pub async fn github_repositories(&self, account: &str, search: Option<&str>) -> Result<Vec<GithubRepo>> {
        let request =
            Request::GithubRepositories { account: account.to_string(), search: search.map(str::to_string) };
        match self.request(request).await? {
            Response::GithubRepositories(found) => Ok(found),
            other => Err(unexpected(&other)),
        }
    }

    /// Say which repository on GitHub a project is (`None`: the one its
    /// remotes name) and which account acts on it (`None`: none); the new
    /// list of projects.
    pub async fn project_repository_set(
        &self,
        dir: &Path,
        repository: Option<&str>,
        host: Option<&str>,
        account: Option<&str>,
    ) -> Result<Vec<octet_core::proto::ProjectInfo>> {
        self.projects(Request::ProjectRepositorySet {
            dir: dir.to_path_buf(),
            repository: repository.map(str::to_string),
            host: host.map(str::to_string),
            account: account.map(str::to_string),
        })
        .await
    }

    /// Make a repository on GitHub for a project that has no remote yet;
    /// the new list of projects.
    pub async fn project_repository_create(
        &self,
        dir: &Path,
        name: &str,
        private: bool,
        account: &str,
    ) -> Result<Vec<octet_core::proto::ProjectInfo>> {
        self.projects(Request::ProjectRepositoryCreate {
            dir: dir.to_path_buf(),
            name: name.to_string(),
            private,
            account: account.to_string(),
        })
        .await
    }

    /// Remove a project with every thread of it (its files stay); the new
    /// list, once the threads are gone.
    pub async fn project_remove(&self, dir: &Path) -> Result<Vec<octet_core::proto::ProjectInfo>> {
        self.projects(Request::ProjectRemove { dir: dir.to_path_buf(), files: false }).await
    }

    /// Remove a project with every thread of it and delete its folder and
    /// files for good (capability `project_files`); the new list, once they
    /// are gone (or the project still in it, when its folder could not be
    /// deleted whole).
    pub async fn project_remove_with_files(&self, dir: &Path) -> Result<Vec<octet_core::proto::ProjectInfo>> {
        self.projects(Request::ProjectRemove { dir: dir.to_path_buf(), files: true }).await
    }

    async fn projects(&self, request: Request) -> Result<Vec<octet_core::proto::ProjectInfo>> {
        match self.request(request).await? {
            Response::Projects(projects) => Ok(projects),
            other => Err(unexpected(&other)),
        }
    }

    pub async fn accounts(&self) -> Result<Vec<Account>> {
        match self.request(Request::AccountList).await? {
            Response::Accounts(accounts) => Ok(accounts),
            other => Err(unexpected(&other)),
        }
    }

    /// Read the limits of `account`, or of every account whose limits can be
    /// read without a thread, from its program now; the account list once
    /// that is done (capability `usage_check`).
    pub async fn usage_check(&self, account: Option<&str>) -> Result<Vec<Account>> {
        match self.request(Request::UsageCheck { account: account.map(str::to_string) }).await? {
            Response::Accounts(accounts) => Ok(accounts),
            other => Err(unexpected(&other)),
        }
    }

    /// Register an account whose sign-in has already been completed.
    pub async fn add_account(&self, account: NewAccount) -> Result<Account> {
        let request = Request::AccountAdd {
            provider: account.provider,
            kind: account.kind,
            label: account.label,
            id: account.id,
            profile_dir: account.profile_dir,
            identity: account.identity,
            base_url: account.base_url,
        };
        match self.request(request).await? {
            Response::Account(account) => Ok(account),
            other => Err(unexpected(&other)),
        }
    }

    pub async fn remove_account(&self, account: &str) -> Result<()> {
        self.expect_ok(Request::AccountRemove { account: account.to_string() }).await
    }

    pub async fn rename_account(&self, account: &str, label: &str) -> Result<()> {
        self.expect_ok(Request::AccountRename { account: account.to_string(), label: label.to_string() })
            .await
    }

    pub async fn catalog(&self, refresh: bool) -> Result<Vec<ProviderCatalog>> {
        match self.request(Request::Catalog { refresh }).await? {
            Response::Catalog(catalog) => Ok(catalog),
            other => Err(unexpected(&other)),
        }
    }

    pub async fn status(&self) -> Result<EngineStatus> {
        match self.request(Request::Status).await? {
            Response::Status(status) => Ok(status),
            other => Err(unexpected(&other)),
        }
    }

    /// What a new thread would start with if nothing is chosen.
    pub async fn defaults(&self) -> Result<Defaults> {
        match self.request(Request::Defaults).await? {
            Response::Defaults(defaults) => Ok(defaults),
            other => Err(unexpected(&other)),
        }
    }

    /// Stop the engine. Working threads carry on and find the next engine.
    pub async fn shutdown(&self, for_update: bool) -> Result<()> {
        self.expect_ok(Request::Shutdown { for_update }).await
    }

    /// Open a terminal in the folder a thread works in.
    pub async fn terminal_open(&self, thread: &str, cols: u16, rows: u16) -> Result<TerminalInfo> {
        match self.request(Request::TerminalOpen { thread: thread.to_string(), cols, rows }).await? {
            Response::Terminal(terminal) => Ok(terminal),
            other => Err(unexpected(&other)),
        }
    }

    /// The terminals that are open: a thread's, or all of them.
    /// A subscription program's own sign-in in a terminal of this window's
    /// alone (`Request::SignInTerminal`).
    pub async fn sign_in_terminal(&self, provider: &str, cols: u16, rows: u16) -> Result<TerminalInfo> {
        match self.request(Request::SignInTerminal { provider: provider.to_string(), cols, rows }).await? {
            Response::Terminal(terminal) => Ok(terminal),
            other => Err(unexpected(&other)),
        }
    }

    pub async fn terminals(&self, thread: Option<&str>) -> Result<Vec<TerminalInfo>> {
        match self.request(Request::Terminals { thread: thread.map(str::to_string) }).await? {
            Response::Terminals(terminals) => Ok(terminals),
            other => Err(unexpected(&other)),
        }
    }

    /// Follow a terminal. Answers with what it printed lately (pieces of
    /// base64); what it prints from now on arrives as notifications.
    pub async fn terminal_attach(&self, id: &str) -> Result<(TerminalInfo, Vec<String>)> {
        match self.request(Request::TerminalAttach { id: id.to_string() }).await? {
            Response::TerminalAttached { terminal, output, .. } => Ok((terminal, output)),
            other => Err(unexpected(&other)),
        }
    }

    pub async fn terminal_detach(&self, id: &str) -> Result<()> {
        self.expect_ok(Request::TerminalDetach { id: id.to_string() }).await
    }

    pub async fn terminal_input(&self, id: &str, text: &str) -> Result<()> {
        self.expect_ok(Request::TerminalInput { id: id.to_string(), text: text.to_string() }).await
    }

    pub async fn terminal_resize(&self, id: &str, cols: u16, rows: u16) -> Result<()> {
        self.expect_ok(Request::TerminalResize { id: id.to_string(), cols, rows }).await
    }

    pub async fn terminal_close(&self, id: &str) -> Result<()> {
        self.expect_ok(Request::TerminalClose { id: id.to_string() }).await
    }

    /// Open a page in a new tab of a thread's browser: an address, or a
    /// port of the engine's computer. Answers with the tab and how its page
    /// loaded.
    pub async fn browser_open(
        &self,
        thread: &str,
        address: BrowserAddress<'_>,
    ) -> Result<(BrowserTab, BrowserLoad)> {
        let (address, port) = match address {
            BrowserAddress::Address(address) => (Some(address.to_string()), None),
            BrowserAddress::Port(port) => (None, Some(port)),
        };
        match self.request(Request::BrowserOpen { thread: thread.to_string(), address, port }).await? {
            Response::BrowserTab { tab, load } => Ok((tab, load.unwrap_or(BrowserLoad::Loaded))),
            other => Err(unexpected(&other)),
        }
    }

    /// A thread's tabs, the one the AI works in, and the state of its browser.
    pub async fn browser_tabs(
        &self,
        thread: &str,
    ) -> Result<(Vec<BrowserTab>, Option<String>, BrowserState)> {
        match self.request(Request::BrowserTabs { thread: thread.to_string() }).await? {
            Response::BrowserTabs { tabs, current, state, .. } => Ok((tabs, current, state)),
            other => Err(unexpected(&other)),
        }
    }

    /// A project's servers (never a private key). From then on this
    /// connection is told when a project's servers change
    /// (`Notification::Servers`).
    pub async fn servers(&self, project: &Path) -> Result<Vec<ServerInfo>> {
        match self.request(Request::Servers { project: project.to_path_buf() }).await? {
            Response::Servers(servers) => Ok(servers),
            other => Err(unexpected(&other)),
        }
    }

    async fn expect_server(&self, request: Request) -> Result<ServerInfo> {
        match self.request(request).await? {
            Response::Server(server) => Ok(server),
            other => Err(unexpected(&other)),
        }
    }

    /// Add a server whose key the engine makes: an unlocked Ed25519 key,
    /// which only a system key store (Windows') allows.
    pub async fn server_add_made(&self, server: &NewServer) -> Result<ServerInfo> {
        self.expect_server(server.request(true, false, None, None)).await
    }

    /// Add a server with a key made or read here (`server_key::make`,
    /// `server_key::import`): the key is written into this computer's key
    /// store first, then the engine is told the server with the key's
    /// public half. Refused, nothing stays in the key store. The engine
    /// must be the one on this computer (the key store is this computer's).
    pub async fn server_add_kept(&self, paths: &Paths, server: &NewServer, kept: Kept) -> Result<ServerInfo> {
        if !kept.locked && secrets::store_is_files() {
            // Not even for a moment in plain files (the engine refuses it too).
            bail!(octet_accounts::server_key::NEEDS_PASSPHRASE);
        }
        let id = octet_core::new_id();
        let (store_paths, stored_as) = (paths.clone(), id.clone());
        let text = kept.text;
        tokio::task::spawn_blocking(move || secrets::set_server_key(&store_paths, &stored_as, &text))
            .await
            .map_err(|err| anyhow!("{err}"))?
            .context("The key could not be written into this computer's key store")?;
        let request = server.request(false, kept.locked, Some(id.clone()), Some(kept.info));
        let answer = self.expect_server(request).await;
        if answer.is_err() {
            let (store_paths, stored_as) = (paths.clone(), id);
            let _ = tokio::task::spawn_blocking(move || secrets::clear_server_key(&store_paths, &stored_as))
                .await;
        }
        answer
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn server_set(
        &self,
        id: &str,
        name: Option<String>,
        host: Option<String>,
        port: Option<u16>,
        user: Option<String>,
        note: Option<String>,
        rule: Option<ServerRule>,
    ) -> Result<ServerInfo> {
        self.expect_server(Request::ServerSet { id: id.to_string(), name, host, port, user, note, rule })
            .await
    }

    /// Forget a server; its key is cleared from the key store.
    pub async fn server_remove(&self, id: &str) -> Result<()> {
        self.expect_ok(Request::ServerRemove { id: id.to_string() }).await
    }

    pub async fn server_lock(&self, id: &str) -> Result<ServerInfo> {
        self.expect_server(Request::ServerLock { id: id.to_string() }).await
    }

    /// Open a locked key with its passphrase (never kept, never logged).
    pub async fn server_unlock(&self, id: &str, passphrase: &str) -> Result<ServerInfo> {
        self.expect_server(Request::ServerUnlock {
            id: id.to_string(),
            passphrase: Passphrase(passphrase.to_string()),
        })
        .await
    }

    pub async fn server_forget_host(&self, id: &str) -> Result<ServerInfo> {
        self.expect_server(Request::ServerForgetHost { id: id.to_string() }).await
    }

    // ───────────────────────── the named secrets ─────────────────────────

    async fn expect_secrets(&self, request: Request) -> Result<SecretList> {
        match self.request(request).await? {
            Response::Secrets(list) => Ok(list),
            other => Err(unexpected(&other)),
        }
    }

    /// This computer's secrets and their lock (never a value). From then on
    /// this connection is told when they change (`Notification::Secrets`).
    pub async fn secrets(&self) -> Result<SecretList> {
        self.expect_secrets(Request::Secrets {}).await
    }

    /// Keep a new secret. The value goes to this computer's engine only
    /// (never kept in a request, never logged): the engine must be the one
    /// on this computer.
    pub async fn secret_add(
        &self,
        name: &str,
        note: &str,
        rule: ServerRule,
        value: &str,
    ) -> Result<SecretList> {
        self.expect_secrets(Request::SecretAdd {
            name: name.to_string(),
            note: note.to_string(),
            rule,
            value: SecretValue(value.to_string()),
        })
        .await
    }

    /// Replace a secret's value (as [`Client::secret_add`]).
    pub async fn secret_set(&self, name: &str, value: &str) -> Result<SecretList> {
        self.expect_secrets(Request::SecretSet {
            name: name.to_string(),
            value: SecretValue(value.to_string()),
        })
        .await
    }

    pub async fn secret_change(
        &self,
        name: &str,
        note: Option<String>,
        rule: Option<ServerRule>,
    ) -> Result<SecretList> {
        self.expect_secrets(Request::SecretChange { name: name.to_string(), note, rule }).await
    }

    /// Forget a secret; its value is cleared from the key store.
    pub async fn secret_remove(&self, name: &str) -> Result<SecretList> {
        self.expect_secrets(Request::SecretRemove { name: name.to_string() }).await
    }

    /// Open the secrets' lock (the passphrase is never kept, never logged).
    pub async fn secret_unlock(&self, passphrase: &str) -> Result<SecretList> {
        self.expect_secrets(Request::SecretUnlock { passphrase: Passphrase(passphrase.to_string()) }).await
    }

    /// Ask about `name` once per thread, with the secrets' passphrase where
    /// they have one.
    pub async fn secret_ask_once(&self, name: &str, passphrase: &str) -> Result<SecretList> {
        let request =
            Request::SecretAskOnce { name: name.to_string(), passphrase: Passphrase(passphrase.to_string()) };
        self.expect_secrets(request).await
    }

    pub async fn secret_lock(&self) -> Result<SecretList> {
        self.expect_secrets(Request::SecretLock {}).await
    }

    /// Set (`old` none), change, or remove (`new` none) the secrets'
    /// passphrase.
    pub async fn secret_passphrase(&self, old: Option<&str>, new: Option<&str>) -> Result<SecretList> {
        self.expect_secrets(Request::SecretPassphrase {
            old: old.map(|old| Passphrase(old.to_string())),
            new: new.map(|new| Passphrase(new.to_string())),
        })
        .await
    }

    /// One of the AI's server tools, for a thread whose AI is working: what
    /// it says, and whether it could not be done. No time limit here: the
    /// person may take a while to answer.
    pub async fn server_tool(
        &self,
        thread: &str,
        tool: &str,
        input: serde_json::Value,
    ) -> Result<(String, bool)> {
        let request = Request::ServerTool { thread: thread.to_string(), tool: tool.to_string(), input };
        match self.request(request).await? {
            Response::ServerTool { text, error } => Ok((text, error)),
            other => Err(unexpected(&other)),
        }
    }

    /// Octet's own tool `ask`, for a thread whose AI is working: the
    /// person's answers as the AI is given them, and whether the question
    /// could not be asked. No time limit here: the person may take a while.
    pub async fn ask_tool(&self, thread: &str, input: serde_json::Value) -> Result<(String, bool)> {
        match self.request(Request::AskTool { thread: thread.to_string(), input }).await? {
            Response::ServerTool { text, error } => Ok((text, error)),
            other => Err(unexpected(&other)),
        }
    }

    /// Octet's own tool `notify_user`, for a thread whose AI is working:
    /// records a non-blocking mid-turn notice and dispatches a desktop/phone
    /// alert without pausing or ending the turn.
    pub async fn notify_user(
        &self,
        thread: &str,
        title: Option<&str>,
        text: &str,
        urgent: bool,
    ) -> Result<()> {
        self.expect_ok(Request::NotifyUser {
            thread: thread.to_string(),
            title: title.map(str::to_string),
            text: text.to_string(),
            urgent,
        })
        .await
    }

    /// One of the AI's secret tools, for a thread whose AI is working: what
    /// it says (cleaned of every value), and whether it could not be done.
    /// No time limit here: the person may take a while to answer, and the
    /// command has its own.
    pub async fn secret_tool(
        &self,
        thread: &str,
        tool: &str,
        input: serde_json::Value,
    ) -> Result<(String, bool)> {
        let request = Request::SecretTool { thread: thread.to_string(), tool: tool.to_string(), input };
        match self.request(request).await? {
            Response::ServerTool { text, error } => Ok((text, error)),
            other => Err(unexpected(&other)),
        }
    }

    /// One of the AI's browser tools for a thread whose turn is running (as
    /// Octet's tool server asks it): what the tool says, and whether it
    /// could not be done. There is no time limit here: the engine answers
    /// when the page has been waited for, or the user has answered.
    pub async fn browser_tool(
        &self,
        thread: &str,
        tool: &str,
        input: serde_json::Value,
    ) -> Result<(String, bool)> {
        let request = Request::BrowserTool { thread: thread.to_string(), tool: tool.to_string(), input };
        match self.request(request).await? {
            Response::BrowserTool { text, error, .. } => Ok((text, error)),
            other => Err(unexpected(&other)),
        }
    }

    /// Rich variant of [`Self::browser_tool`] that preserves any inline
    /// screenshot image returned alongside the tool's text output.
    pub async fn browser_tool_rich(
        &self,
        thread: &str,
        tool: &str,
        input: serde_json::Value,
    ) -> Result<(String, bool, Option<octet_core::proto::ToolImage>)> {
        let request = Request::BrowserTool { thread: thread.to_string(), tool: tool.to_string(), input };
        match self.request(request).await? {
            Response::BrowserTool { text, error, image } => Ok((text, error, image)),
            other => Err(unexpected(&other)),
        }
    }

    /// Follow a tab as pictures of at most `width` × `height`: they arrive as
    /// `Notification::BrowserFrame`, each after the last was acknowledged
    /// (`browser_ack`).
    pub async fn browser_attach(
        &self,
        thread: &str,
        tab: &str,
        width: u32,
        height: u32,
    ) -> Result<BrowserTab> {
        let request =
            Request::BrowserAttach { thread: thread.to_string(), tab: tab.to_string(), width, height };
        match self.request(request).await? {
            Response::BrowserTab { tab, .. } => Ok(tab),
            other => Err(unexpected(&other)),
        }
    }

    pub async fn browser_detach(&self, thread: &str, tab: &str) -> Result<()> {
        self.expect_ok(Request::BrowserDetach { thread: thread.to_string(), tab: tab.to_string() }).await
    }

    /// The picture `seq` of a tab was shown: the next may come.
    pub async fn browser_ack(&self, thread: &str, tab: &str, seq: u64) -> Result<()> {
        self.expect_ok(Request::BrowserAck { thread: thread.to_string(), tab: tab.to_string(), seq }).await
    }

    pub async fn browser_input(&self, thread: &str, tab: &str, input: BrowserInput) -> Result<()> {
        self.expect_ok(Request::BrowserInput { thread: thread.to_string(), tab: tab.to_string(), input })
            .await
    }

    /// Take a thread's browser over (`take`), or hand it back to the AI.
    pub async fn browser_control(&self, thread: &str, take: bool) -> Result<()> {
        self.expect_ok(Request::BrowserControl { thread: thread.to_string(), take }).await
    }

    /// The servers the thread's own programs are running on this computer.
    pub async fn browser_servers(&self, thread: &str) -> Result<Vec<octet_core::proto::LocalServer>> {
        match self.request(Request::BrowserServers { thread: thread.to_string() }).await? {
            Response::BrowserServers { servers, .. } => Ok(servers),
            other => Err(unexpected(&other)),
        }
    }

    /// *Keep me signed in here*, on or off.
    pub async fn browser_keep(&self, thread: &str, keep: bool) -> Result<()> {
        self.expect_ok(Request::BrowserKeep { thread: thread.to_string(), keep }).await
    }

    /// *Forget these sign-ins* (those kept for the thread's project).
    pub async fn browser_forget(&self, thread: &str) -> Result<()> {
        self.expect_ok(Request::BrowserForget { thread: thread.to_string() }).await
    }

    pub async fn browser_go(&self, thread: &str, tab: &str, go: BrowserGo) -> Result<()> {
        self.expect_ok(Request::BrowserGo { thread: thread.to_string(), tab: tab.to_string(), go }).await
    }

    pub async fn browser_close(&self, thread: &str, tab: &str) -> Result<()> {
        self.expect_ok(Request::BrowserClose { thread: thread.to_string(), tab: tab.to_string() }).await
    }

    /// The size of a thread's pages and light or dark (`None` stays as it is).
    pub async fn browser_set(
        &self,
        thread: &str,
        size: Option<(u32, u32)>,
        dark: Option<bool>,
        mobile: Option<bool>,
    ) -> Result<()> {
        let (width, height) = (size.map(|size| size.0), size.map(|size| size.1));
        let request =
            Request::BrowserSet { thread: thread.to_string(), width, height, dark, mobile, zoom: None };
        self.expect_ok(request).await
    }

    /// Zoom a thread's pages, in percent (the nearest of the browser's
    /// levels is taken).
    pub async fn browser_zoom(&self, thread: &str, zoom: u32) -> Result<()> {
        let request = Request::BrowserSet {
            thread: thread.to_string(),
            width: None,
            height: None,
            dark: None,
            mobile: None,
            zoom: Some(zoom),
        };
        self.expect_ok(request).await
    }

    /// Stop a tab's page loading: answered with the tab as it then is.
    pub async fn browser_stop(&self, thread: &str, tab: &str) -> Result<BrowserTab> {
        let go = BrowserGo::Stop {};
        match self
            .request(Request::BrowserGo { thread: thread.to_string(), tab: tab.to_string(), go })
            .await?
        {
            Response::BrowserTab { tab, .. } => Ok(tab),
            other => Err(unexpected(&other)),
        }
    }

    /// Find `text` on a tab's page: how many places, and which is marked
    /// (1-based; 0 when none).
    pub async fn browser_find(
        &self,
        thread: &str,
        tab: &str,
        text: &str,
        forward: bool,
        fresh: bool,
    ) -> Result<(u32, u32)> {
        let request = Request::BrowserFind {
            thread: thread.to_string(),
            tab: tab.to_string(),
            text: text.to_string(),
            forward,
            fresh,
        };
        match self.request(request).await? {
            Response::BrowserFound { matches, current } => Ok((matches, current)),
            other => Err(unexpected(&other)),
        }
    }

    /// Finding on a tab's page is over: its marking is cleared.
    pub async fn browser_find_stop(&self, thread: &str, tab: &str) -> Result<()> {
        self.expect_ok(Request::BrowserFindStop { thread: thread.to_string(), tab: tab.to_string() }).await
    }

    /// A picture of what a tab shows (PNG, base64).
    pub async fn browser_shot(&self, thread: &str, tab: &str) -> Result<String> {
        match self.request(Request::BrowserShot { thread: thread.to_string(), tab: tab.to_string() }).await? {
            Response::BrowserShot { png } => Ok(png),
            other => Err(unexpected(&other)),
        }
    }

    /// Answer the dialog a tab's page shows.
    pub async fn browser_dialog(
        &self,
        thread: &str,
        tab: &str,
        accept: bool,
        text: Option<&str>,
    ) -> Result<()> {
        let request = Request::BrowserDialog {
            thread: thread.to_string(),
            tab: tab.to_string(),
            accept,
            text: text.map(str::to_string),
        };
        self.expect_ok(request).await
    }

    // ───────────────────────── computer use ─────────────────────────

    /// Readiness and active status of Computer Use on this computer.
    pub async fn computer_status(&self) -> Result<ComputerStatus> {
        match self.request(Request::ComputerStatus {}).await? {
            Response::ComputerStatus(status) => Ok(status),
            other => Err(unexpected(&other)),
        }
    }

    /// Visible, non-excluded desktop windows on this computer.
    pub async fn computer_windows(
        &self,
        thread: Option<&str>,
        include_virtual: bool,
    ) -> Result<Vec<ComputerWindow>> {
        let request = Request::ComputerWindows { thread: thread.map(str::to_string), include_virtual };
        match self.request(request).await? {
            Response::ComputerWindows { windows } => Ok(windows),
            other => Err(unexpected(&other)),
        }
    }

    /// Current Computer Use state for `thread`.
    pub async fn computer_state(&self, thread: &str) -> Result<ComputerState> {
        match self.request(Request::ComputerState { thread: thread.to_string() }).await? {
            Response::ComputerState(state) => Ok(state),
            other => Err(unexpected(&other)),
        }
    }

    /// Follow a thread's Computer Use session as live PNG preview frames
    /// (`Notification::ComputerFrame`), each acknowledged with
    /// [`Client::computer_frame_ack`].
    pub async fn computer_follow(
        &self,
        thread: &str,
        window: Option<&str>,
        width: u32,
        height: u32,
    ) -> Result<ComputerState> {
        let request = Request::ComputerFollow {
            thread: thread.to_string(),
            window: window.map(str::to_string),
            width,
            height,
        };
        match self.request(request).await? {
            Response::ComputerState(state) => Ok(state),
            other => Err(unexpected(&other)),
        }
    }

    /// Stop receiving live Computer Use preview frames for `thread`.
    pub async fn computer_unfollow(&self, thread: &str) -> Result<()> {
        self.expect_ok(Request::ComputerUnfollow { thread: thread.to_string() }).await
    }

    /// Acknowledge receipt of Computer Use preview frame `seq` so the next may be sent.
    pub async fn computer_frame_ack(&self, thread: &str, seq: u64) -> Result<()> {
        self.expect_ok(Request::ComputerFrameAck { thread: thread.to_string(), seq }).await
    }

    /// Control a thread's Computer Use session (take over, hand back, pause,
    /// emergency stop, or revoke approved apps).
    pub async fn computer_control(
        &self,
        thread: &str,
        control: ComputerControlAction,
    ) -> Result<ComputerState> {
        let request = Request::ComputerControl { thread: thread.to_string(), control };
        match self.request(request).await? {
            Response::ComputerState(state) => Ok(state),
            other => Err(unexpected(&other)),
        }
    }

    /// Forward direct pointer or keyboard input to a window while taking over
    /// a Computer Use session.
    pub async fn computer_input(&self, thread: &str, window: &str, input: ComputerInput) -> Result<()> {
        let request =
            Request::ComputerInput { thread: thread.to_string(), window: window.to_string(), input };
        self.expect_ok(request).await
    }

    /// Start, stop, or inspect a sandboxed desktop backend on this computer.
    pub async fn computer_sandbox(&self, sandbox: ComputerSandboxAction) -> Result<ComputerStatus> {
        match self.request(Request::ComputerSandbox { sandbox }).await? {
            Response::ComputerStatus(status) => Ok(status),
            other => Err(unexpected(&other)),
        }
    }

    /// Call one of the AI's 7 Computer Use tools on behalf of an actively
    /// working thread (used by Octet's local MCP tool server).
    pub async fn computer_tool(
        &self,
        thread: &str,
        name: &str,
        input: serde_json::Value,
    ) -> Result<(String, bool)> {
        let (text, error, _image) = self.computer_tool_rich(thread, name, input).await?;
        Ok((text, error))
    }

    /// Run one of the AI's Computer Use tools and also receive any inline
    /// screenshot image returned alongside its text answer.
    pub async fn computer_tool_rich(
        &self,
        thread: &str,
        name: &str,
        input: serde_json::Value,
    ) -> Result<(String, bool, Option<octet_core::proto::ToolImage>)> {
        let request = Request::ComputerTool { thread: thread.to_string(), name: name.to_string(), input };
        match self.request(request).await? {
            Response::ComputerTool { text, error, image } => Ok((text, error, image)),
            other => Err(unexpected(&other)),
        }
    }

    /// The folders inside a folder of the engine's computer (no files, no
    /// dot-folders). `path` left out: `~/projects` when there is one, else
    /// the home folder.
    pub async fn folders(&self, path: Option<&Path>) -> Result<FolderList> {
        match self.request(Request::Folders { path: path.map(Path::to_path_buf) }).await? {
            Response::Folders(list) => Ok(list),
            other => Err(unexpected(&other)),
        }
    }

    /// Put a thread on a Model Profile. (Choosing a model takes it off again.)
    pub async fn set_profile(&self, thread: &str, profile: &str) -> Result<ThreadSnapshot> {
        self.expect_thread(Request::SetProfile { thread: thread.to_string(), profile: profile.to_string() })
            .await
    }

    async fn expect_profiles(&self, request: Request) -> Result<Vec<Profile>> {
        match self.request(request).await? {
            Response::Profiles(profiles) => Ok(profiles),
            other => Err(unexpected(&other)),
        }
    }

    pub async fn profiles(&self) -> Result<Vec<Profile>> {
        self.expect_profiles(Request::ProfileList).await
    }

    /// Create a profile, or replace the one with the same name.
    pub async fn put_profile(&self, profile: Profile) -> Result<Vec<Profile>> {
        self.expect_profiles(Request::ProfilePut { profile }).await
    }

    pub async fn remove_profile(&self, alias: &str) -> Result<Vec<Profile>> {
        self.expect_profiles(Request::ProfileRemove { alias: alias.to_string() }).await
    }

    pub async fn settings(&self) -> Result<Settings> {
        match self.request(Request::Settings).await? {
            Response::Settings(settings) => Ok(settings),
            other => Err(unexpected(&other)),
        }
    }

    pub async fn set_settings(&self, settings: Settings) -> Result<Settings> {
        match self.request(Request::SetSettings { settings }).await? {
            Response::Settings(settings) => Ok(settings),
            other => Err(unexpected(&other)),
        }
    }

    /// Set an account aside (it is treated as out of usage) or take it back.
    pub async fn pause_account(&self, account: &str, paused: bool) -> Result<Vec<Account>> {
        match self.request(Request::AccountPause { account: account.to_string(), paused }).await? {
            Response::Accounts(accounts) => Ok(accounts),
            other => Err(unexpected(&other)),
        }
    }

    /// The agents a thread working in `project_dir` can hand jobs to.
    pub async fn agents(&self, project_dir: Option<&Path>) -> Result<Vec<AgentInfo>> {
        match self.request(Request::Agents { project_dir: project_dir.map(Path::to_path_buf) }).await? {
            Response::Agents(agents) => Ok(agents),
            other => Err(unexpected(&other)),
        }
    }

    /// Start a sub-agent of `parent`. Answers with its thread once the task
    /// has been handed to it; the work itself goes on after that.
    pub async fn delegate(
        &self,
        parent: &str,
        agent: Option<String>,
        model: Option<String>,
        effort: Option<String>,
        prompt: &str,
    ) -> Result<ThreadSnapshot> {
        self.expect_thread(Request::Delegate {
            parent: parent.to_string(),
            agent,
            model,
            effort,
            prompt: prompt.to_string(),
        })
        .await
    }

    /// Ask the local engine for first-time per-`(thread, machine_id)` approval
    /// before delegating a sub-agent onto another computer in Octet Connect
    /// (capability `remote_delegate`).
    pub async fn approve_remote_delegate(
        &self,
        thread: &str,
        machine_id: &str,
        machine_name: &str,
        summary: &str,
        detail: &str,
    ) -> Result<()> {
        self.expect_ok(Request::DelegateRemoteApprove {
            thread: thread.to_string(),
            machine_id: machine_id.to_string(),
            machine_name: machine_name.to_string(),
            summary: summary.to_string(),
            detail: detail.to_string(),
        })
        .await
    }

    /// Record a delegated remote sub-agent on its local parent thread so
    /// windows roll up its live status and list it in the Helpers overview
    /// (capability `remote_delegate`).
    pub async fn register_remote_helper(&self, thread: &str, helper: RemoteHelper) -> Result<ThreadSnapshot> {
        self.expect_thread(Request::RegisterRemoteHelper { thread: thread.to_string(), helper }).await
    }

    /// Choose where a thread works: the project folder or its own copy.
    /// Only possible until the thread gets its first message.
    pub async fn set_isolation(&self, thread: &str, isolation: Isolation) -> Result<ThreadSnapshot> {
        self.expect_thread(Request::SetIsolation { thread: thread.to_string(), isolation }).await
    }

    /// What the thread changed: the files and the changes themselves.
    pub async fn diff(&self, thread: &str) -> Result<DiffView> {
        self.diff_steps(thread, None, None).await
    }

    /// What changed from the start of step `from` to the end of step `to`
    /// (by the `seq` of their messages; see `Request::Diff`). Every answer
    /// lists the thread's steps.
    pub async fn diff_steps(&self, thread: &str, from: Option<u64>, to: Option<u64>) -> Result<DiffView> {
        match self.request(Request::Diff { thread: thread.to_string(), from, to }).await? {
            Response::Diff(diff) => Ok(diff),
            other => Err(unexpected(&other)),
        }
    }

    /// Commit everything the thread changed. Answers with what happened,
    /// as do the three below.
    pub async fn commit(&self, thread: &str, message: &str) -> Result<String> {
        self.expect_done(Request::Commit { thread: thread.to_string(), message: message.to_string() }).await
    }

    pub async fn push(&self, thread: &str) -> Result<String> {
        self.expect_done(Request::Push { thread: thread.to_string() }).await
    }

    /// Open a pull request; an empty `title` means the thread's title.
    pub async fn pull_request(&self, thread: &str, title: &str) -> Result<String> {
        self.expect_done(Request::PullRequest { thread: thread.to_string(), title: title.to_string() }).await
    }

    /// What the engine knows now of the branches of `threads` and their pull
    /// requests (see `Request::PullRequests`); what it finds later comes as
    /// `Notification::ThreadGit`.
    pub async fn pull_requests(
        &self,
        threads: &[&str],
        fresh: bool,
    ) -> Result<Vec<octet_core::proto::ThreadGit>> {
        let threads = threads.iter().map(|thread| thread.to_string()).collect();
        match self.request(Request::PullRequests { threads, fresh }).await? {
            Response::PullRequests { found } => Ok(found),
            other => Err(unexpected(&other)),
        }
    }

    /// Checks and review comments of `thread`'s pull request (see
    /// `Request::PullRequestDetails`).
    pub async fn pull_request_details(&self, thread: &str) -> Result<octet_core::proto::PullRequestDetails> {
        match self.request(Request::PullRequestDetails { thread: thread.to_string() }).await? {
            Response::PullRequestDetails(details) => Ok(details),
            other => Err(unexpected(&other)),
        }
    }

    /// Re-run failed GitHub Actions workflow runs for `thread`'s pull request
    /// (see `Request::PullRequestRerunFailed`).
    pub async fn pull_request_rerun_failed(&self, thread: &str, run_ids: Vec<String>) -> Result<usize> {
        match self.request(Request::PullRequestRerunFailed { thread: thread.to_string(), run_ids }).await? {
            Response::PullRequestRerun { count } => Ok(count),
            other => Err(unexpected(&other)),
        }
    }

    /// What the engine knows now of the subscriptions' programs here (see
    /// `Request::ProviderVersions`); what it finds later comes as
    /// `Notification::ProviderVersion`.
    pub async fn provider_versions(&self, fresh: bool) -> Result<Vec<octet_core::proto::ProviderVersion>> {
        match self.request(Request::ProviderVersions { fresh }).await? {
            Response::ProviderVersions { found } => Ok(found),
            other => Err(unexpected(&other)),
        }
    }

    /// Update `provider`'s program (see `Request::ProviderUpdate`); how it
    /// goes comes as `Notification::ProviderUpdate`.
    pub async fn provider_update(&self, provider: &str) -> Result<()> {
        match self.request(Request::ProviderUpdate { provider: provider.to_string() }).await? {
            Response::Ok => Ok(()),
            other => Err(unexpected(&other)),
        }
    }

    /// Install `provider`'s program, which is not installed, with its
    /// maker's own installer (see `Request::ProviderInstall`); answered once
    /// the script is fetched and started, and how it goes comes as
    /// `Notification::ProviderUpdate`.
    pub async fn provider_install(&self, provider: &str) -> Result<()> {
        match self.request(Request::ProviderInstall { provider: provider.to_string() }).await? {
            Response::Ok => Ok(()),
            other => Err(unexpected(&other)),
        }
    }

    /// Stop the install or update of `provider`'s program under way (see
    /// `Request::ProviderInstallCancel`).
    pub async fn provider_install_cancel(&self, provider: &str) -> Result<()> {
        match self.request(Request::ProviderInstallCancel { provider: provider.to_string() }).await? {
            Response::Ok => Ok(()),
            other => Err(unexpected(&other)),
        }
    }

    /// Check where Octet's own self-update stands on the reached computer
    /// (see `Request::OctetUpdateCheck`).
    pub async fn octet_update_check(&self, now: bool) -> Result<octet_core::proto::OctetUpdateStatus> {
        match self.request(Request::OctetUpdateCheck { now }).await? {
            Response::OctetUpdate(status) => Ok(status),
            other => Err(unexpected(&other)),
        }
    }

    /// Install the newest signed Octet release on the reached computer and
    /// hand over to it (see `Request::OctetUpdate`).
    pub async fn octet_update(&self) -> Result<octet_core::proto::OctetUpdateStatus> {
        match self.request(Request::OctetUpdate {}).await? {
            Response::OctetUpdate(status) => Ok(status),
            other => Err(unexpected(&other)),
        }
    }

    /// A suggestion for a commit message or a pull request, written by a
    /// small model of the thread's own account: `(title, body)`, `None` when
    /// there is none this time (or the engine cannot write one).
    pub async fn propose(
        &self,
        thread: &str,
        what: octet_core::proto::Proposal,
    ) -> Result<Option<(String, String)>> {
        if !self.can("written_texts") {
            return Ok(None);
        }
        match self.request(Request::Propose { thread: thread.to_string(), what }).await? {
            Response::Proposed { title, .. } if title.trim().is_empty() => Ok(None),
            Response::Proposed { title, body } => Ok(Some((title, body))),
            other => Err(unexpected(&other)),
        }
    }

    /// Clean up grammar, punctuation and technical terms in dictated text using
    /// a small model (`Request::DictationCleanup`, capability `voice_cleanup`).
    /// Falls back to the original `text` when the engine does not support it.
    pub async fn dictation_cleanup(
        &self,
        text: &str,
        thread: Option<&str>,
        words: &[String],
    ) -> Result<String> {
        if !self.can("voice_cleanup") {
            return Ok(text.to_string());
        }
        match self
            .request(Request::DictationCleanup {
                text: text.to_string(),
                thread: thread.map(str::to_string),
                words: words.to_vec(),
            })
            .await?
        {
            Response::Text { text } => Ok(text),
            other => Err(unexpected(&other)),
        }
    }

    /// Bring the branch of the thread's own copy into the project folder.
    pub async fn merge(&self, thread: &str) -> Result<String> {
        self.expect_done(Request::Merge { thread: thread.to_string() }).await
    }

    /// The messages the thread can go back to, newest first.
    pub async fn rewind_points(&self, thread: &str) -> Result<Vec<RewindPoint>> {
        match self.request(Request::RewindPoints { thread: thread.to_string() }).await? {
            Response::RewindPoints(points) => Ok(points),
            other => Err(unexpected(&other)),
        }
    }

    /// Go back to just before the message stored at `seq` (one of the
    /// thread's rewind points), putting the files back too when `files` is
    /// set. Answers once the thread has been told to; what happened then
    /// arrives as events (`rewound`, or an error).
    pub async fn rewind(&self, thread: &str, seq: u64, files: bool) -> Result<()> {
        self.expect_ok(Request::Rewind { thread: thread.to_string(), seq, files }).await
    }

    /// Start a new thread from this one: with everything before the message
    /// stored at `seq`, or everything so far when `None`.
    pub async fn fork(&self, thread: &str, seq: Option<u64>) -> Result<ThreadSnapshot> {
        self.expect_thread(Request::Fork { thread: thread.to_string(), seq }).await
    }

    /// Open a read-only side question beside `thread`, optionally choosing a
    /// different model/account/profile.
    pub async fn create_side_thread(
        &self,
        thread: &str,
        target: Option<Target>,
        account: Option<String>,
        profile: Option<String>,
    ) -> Result<ThreadSnapshot> {
        self.expect_thread(Request::ThreadSideCreate { thread: thread.to_string(), target, account, profile })
            .await
    }

    async fn expect_text(&self, request: Request) -> Result<String> {
        match self.request(request).await? {
            Response::Text { text } => Ok(text),
            other => Err(unexpected(&other)),
        }
    }

    /// The skills a thread working in `project_dir` can use, with whether
    /// each is switched on.
    pub async fn skills(&self, project_dir: Option<&Path>) -> Result<Vec<SkillInfo>> {
        match self.request(Request::Skills { project_dir: project_dir.map(Path::to_path_buf) }).await? {
            Response::Skills(skills) => Ok(skills),
            other => Err(unexpected(&other)),
        }
    }

    /// Everything that can be typed as `/name` in front of a message in
    /// `project_dir` and is written out by Octet: the user's own commands
    /// and the skills that are switched on.
    pub async fn commands(&self, project_dir: Option<&Path>) -> Result<Vec<CommandInfo>> {
        match self.request(Request::Commands { project_dir: project_dir.map(Path::to_path_buf) }).await? {
            Response::Commands(commands) => Ok(commands),
            other => Err(unexpected(&other)),
        }
    }

    /// The working rules every AI is given.
    pub async fn house_rules(&self) -> Result<String> {
        self.expect_text(Request::HouseRules).await
    }

    /// Replace the working rules with the user's own; `None` (or nothing
    /// but blanks) brings the built-in ones back.
    pub async fn set_house_rules(&self, text: Option<&str>) -> Result<()> {
        self.expect_ok(Request::SetHouseRules { text: text.map(str::to_string) }).await
    }

    /// One agent, skill or command as a thread in `project` would use it.
    pub async fn library_read(
        &self,
        kind: LibraryKind,
        name: &str,
        project: Option<&Path>,
    ) -> Result<LibraryItem> {
        let request =
            Request::LibraryRead { kind, name: name.to_string(), project: project.map(Path::to_path_buf) };
        self.expect_library_item(request).await
    }

    /// Write the person's own agent, skill or command: `request` is a
    /// `Request::LibrarySave`. Answers the item as saved.
    pub async fn library_save(&self, request: Request) -> Result<LibraryItem> {
        self.expect_library_item(request).await
    }

    /// Remove an agent, skill or command (`project`: where the person looks
    /// from, so that a project's own is refused).
    pub async fn library_delete(&self, kind: LibraryKind, name: &str, project: Option<&Path>) -> Result<()> {
        let request =
            Request::LibraryDelete { kind, name: name.to_string(), project: project.map(Path::to_path_buf) };
        self.expect_ok(request).await
    }

    /// Bring back one of Octet's own as shipped, or (no name) every removed
    /// one of the kind.
    pub async fn library_restore(&self, kind: LibraryKind, name: Option<&str>) -> Result<()> {
        self.expect_ok(Request::LibraryRestore { kind, name: name.map(str::to_string) }).await
    }

    async fn expect_library_item(&self, request: Request) -> Result<LibraryItem> {
        match self.request(request).await? {
            Response::LibraryItem(item) => Ok(item),
            other => Err(unexpected(&other)),
        }
    }

    /// What Octet remembers for a project; empty when nothing.
    pub async fn memory(&self, project_dir: &Path) -> Result<String> {
        self.expect_text(Request::Memory { project_dir: project_dir.to_path_buf() }).await
    }

    pub async fn set_memory(&self, project_dir: &Path, text: &str) -> Result<()> {
        self.expect_ok(Request::SetMemory { project_dir: project_dir.to_path_buf(), text: text.to_string() })
            .await
    }

    /// Add one line to what Octet remembers for a project.
    pub async fn remember(&self, project_dir: &Path, text: &str) -> Result<()> {
        self.expect_ok(Request::Remember { project_dir: project_dir.to_path_buf(), text: text.to_string() })
            .await
    }

    /// Carry on with the recent part of the conversation only. Answers once
    /// the thread has been told to; a line in the conversation says when it
    /// is done.
    pub async fn compact(&self, thread: &str) -> Result<()> {
        self.expect_ok(Request::Compact { thread: thread.to_string() }).await
    }

    /// Start a new conversation in the thread: the AI is told nothing of
    /// what was said before. A divider in the conversation says when it is
    /// done.
    pub async fn clear(&self, thread: &str) -> Result<()> {
        self.expect_ok(Request::Clear { thread: thread.to_string() }).await
    }

    /// Where the words of `query` occur in the titles and messages of the
    /// threads, newest thread first. Every word must be in the same message.
    pub async fn search(&self, query: &str, include_archived: bool) -> Result<Vec<SearchHit>> {
        match self.request(Request::Search { query: query.to_string(), include_archived }).await? {
            Response::SearchHits(hits) => Ok(hits),
            other => Err(unexpected(&other)),
        }
    }

    /// Keep a thread at the top of the thread list, or let it go again.
    pub async fn pin(&self, thread: &str, pinned: bool) -> Result<()> {
        self.expect_ok(Request::Pin { thread: thread.to_string(), pinned }).await
    }

    /// Mute or unmute alerts for a single thread.
    pub async fn set_thread_muted(&self, thread: &str, muted: bool) -> Result<ThreadSnapshot> {
        self.expect_thread(Request::ThreadMute { thread: thread.to_string(), muted }).await
    }

    /// Signal that the user is actively using Octet at this computer, pausing
    /// phone alerts for the desktop quiet window.
    pub async fn desktop_active(&self) -> Result<()> {
        self.expect_ok(Request::DesktopActive {}).await
    }

    /// The thread's conversation as a Markdown document.
    pub async fn export(&self, thread: &str) -> Result<String> {
        self.expect_text(Request::Export { thread: thread.to_string() }).await
    }

    /// What was used in the last `days` days, per day and in all.
    pub async fn usage_history(&self, days: u32) -> Result<UsageHistory> {
        match self.request(Request::UsageHistory { days }).await? {
            Response::UsageHistory(history) => Ok(history),
            other => Err(unexpected(&other)),
        }
    }

    /// The chats of Claude Code (`claude`) and Codex (`codex`) on this
    /// computer that can be brought in, newest first; of both when `None`.
    pub async fn importable(&self, source: Option<&str>) -> Result<Vec<ImportableChat>> {
        match self.request(Request::Importable { source: source.map(str::to_string) }).await? {
            Response::Importable(chats) => Ok(chats),
            other => Err(unexpected(&other)),
        }
    }

    /// Turn one of those chats into a thread of its own.
    pub async fn import(&self, source: &str, id: &str) -> Result<ThreadSnapshot> {
        self.expect_thread(Request::Import { source: source.to_string(), id: id.to_string() }).await
    }

    async fn expect_automations(&self, request: Request) -> Result<Vec<Automation>> {
        match self.request(request).await? {
            Response::Automations(automations) => Ok(automations),
            other => Err(unexpected(&other)),
        }
    }

    /// The automations: messages Octet sends by itself on a schedule.
    pub async fn automations(&self) -> Result<Vec<Automation>> {
        self.expect_automations(Request::Automations).await
    }

    /// Create an automation (an empty id), or replace the one with the same
    /// id. Answers with all of them.
    pub async fn put_automation(&self, automation: Automation) -> Result<Vec<Automation>> {
        self.expect_automations(Request::AutomationPut { automation }).await
    }

    pub async fn remove_automation(&self, id: &str) -> Result<Vec<Automation>> {
        self.expect_automations(Request::AutomationRemove { id: id.to_string() }).await
    }

    /// Run an automation now, whether it is switched on or not. Answers
    /// with the thread it started.
    pub async fn run_automation(&self, id: &str) -> Result<ThreadSnapshot> {
        self.expect_thread(Request::AutomationRun { id: id.to_string() }).await
    }

    /// Say that a thread has been looked at, or (`unread`) that it has not.
    pub async fn mark_read(&self, thread: &str, unread: bool) -> Result<()> {
        self.expect_ok(Request::MarkRead { thread: thread.to_string(), unread }).await
    }

    /// Start signing in to a subscription without a terminal. Answers with
    /// what to show the person; `Notification::SignInDone` with the same
    /// id follows when the vendor's program has finished. `device`: the
    /// person is not at the machine the engine runs on.
    pub async fn sign_in_start(
        &self,
        provider: &str,
        label: Option<String>,
        device: bool,
    ) -> Result<SignInStep> {
        self.sign_in_begin(provider, label, device, false).await
    }

    /// [`sign_in_start`](Self::sign_in_start) for a window that can follow
    /// a sign-in without a code that may turn into the code way
    /// (`Notification::SignInChanged`, `SignInStep::why_code`).
    pub async fn sign_in_start_code_free(
        &self,
        provider: &str,
        label: Option<String>,
        device: bool,
    ) -> Result<SignInStep> {
        self.sign_in_begin(provider, label, device, true).await
    }

    async fn sign_in_begin(
        &self,
        provider: &str,
        label: Option<String>,
        device: bool,
        code_free: bool,
    ) -> Result<SignInStep> {
        let request = Request::SignInStart {
            provider: provider.to_string(),
            label,
            device,
            account: None,
            code_free,
            again: None,
        };
        match self.request(request).await? {
            Response::SignIn(step) => Ok(step),
            other => Err(unexpected(&other)),
        }
    }

    /// Sign an account of that computer in again, in its own folder
    /// (`Request::SignInStart::again`): nothing is added.
    pub async fn sign_in_again(&self, provider: &str, account: &str, device: bool) -> Result<SignInStep> {
        let request = Request::SignInStart {
            provider: provider.to_string(),
            label: None,
            device,
            account: None,
            code_free: false,
            again: Some(account.to_string()),
        };
        match self.request(request).await? {
            Response::SignIn(step) => Ok(step),
            other => Err(unexpected(&other)),
        }
    }

    /// The subscriptions the person has on their other machines and not on
    /// this one.
    pub async fn accounts_elsewhere(&self) -> Result<Vec<octet_core::proto::AccountElsewhere>> {
        match self.request(Request::AccountsElsewhere {}).await? {
            Response::AccountsElsewhere(accounts) => Ok(accounts),
            other => Err(unexpected(&other)),
        }
    }

    /// Pass on the one-time code the vendor's page showed.
    pub async fn sign_in_code(&self, id: &str, code: &str) -> Result<()> {
        self.expect_ok(Request::SignInCode { id: id.to_string(), code: code.to_string() }).await
    }

    pub async fn sign_in_cancel(&self, id: &str) -> Result<()> {
        self.expect_ok(Request::SignInCancel { id: id.to_string() }).await
    }

    /// Start cloning a project onto the engine's computer: the clone's id
    /// and where it goes. Its progress and its end come as notices
    /// (`ProjectCloneSaid`, `ProjectCloneDone`).
    pub async fn project_clone(
        &self,
        address: &str,
        branch: Option<&str>,
        into: Option<&Path>,
    ) -> Result<(String, PathBuf)> {
        self.project_clone_as(address, branch, into, None).await
    }

    /// As [`Client::project_clone`], as a GitHub account (by id): `address`
    /// may then be `owner/name`, and the project is recorded with it.
    pub async fn project_clone_as(
        &self,
        address: &str,
        branch: Option<&str>,
        into: Option<&Path>,
        account: Option<&str>,
    ) -> Result<(String, PathBuf)> {
        let request = Request::ProjectClone {
            address: address.to_string(),
            branch: branch.map(str::to_string),
            into: into.map(Path::to_path_buf),
            account: account.map(str::to_string),
        };
        match self.request(request).await? {
            Response::ProjectClone { id, path } => Ok((id, path)),
            other => Err(unexpected(&other)),
        }
    }

    pub async fn project_clone_cancel(&self, id: &str) -> Result<()> {
        self.expect_ok(Request::ProjectCloneCancel { id: id.to_string() }).await
    }

    /// Where the project in a folder came from, and what a fresh clone of
    /// it would lack.
    pub async fn project_origin(&self, cwd: &Path) -> Result<octet_core::proto::Origin> {
        match self.request(Request::ProjectOrigin { cwd: cwd.to_path_buf() }).await? {
            Response::ProjectOrigin(origin) => Ok(origin),
            other => Err(unexpected(&other)),
        }
    }

    /// Put one piece of a project on the engine's computer; where the project goes.
    pub async fn project_take(
        &self,
        id: &str,
        index: u32,
        last: bool,
        data: String,
        about: Option<&octet_core::proto::ProjectSent>,
        into: Option<&Path>,
    ) -> Result<PathBuf> {
        let request = Request::ProjectTake {
            id: id.to_string(),
            index,
            last,
            data,
            about: about.cloned(),
            into: into.map(Path::to_path_buf),
        };
        match self.request(request).await? {
            Response::ProjectTake { path } => Ok(path),
            other => Err(unexpected(&other)),
        }
    }

    /// Start packing the project in `cwd` on the engine's computer: the pack's id. What is said and the
    /// end come as notices (`ProjectPackSaid`, `ProjectPackDone`).
    pub async fn project_pack(&self, cwd: &Path) -> Result<String> {
        match self.request(Request::ProjectPack { cwd: cwd.to_path_buf() }).await? {
            Response::ProjectPack { id } => Ok(id),
            other => Err(unexpected(&other)),
        }
    }

    /// Give a pack up or away: packing stops if it is under way, and the file is deleted.
    pub async fn project_pack_drop(&self, id: &str) -> Result<()> {
        self.expect_ok(Request::ProjectPackDrop { id: id.to_string() }).await
    }

    /// Put one piece of a file on the engine's computer (`data`: its bytes
    /// in base64). With the last piece, where the whole file now is.
    pub async fn attachment_put(
        &self,
        id: &str,
        name: &str,
        index: u32,
        last: bool,
        data: String,
    ) -> Result<Option<PathBuf>> {
        let request =
            Request::AttachmentPut { id: id.to_string(), name: name.to_string(), index, last, data };
        match self.request(request).await? {
            Response::AttachmentPut { path } => Ok(path),
            other => Err(unexpected(&other)),
        }
    }

    /// A piece of a file the history of `thread` names, from `offset` on:
    /// (its bytes in base64, the whole file's size, whether it is the last).
    pub async fn attachment_get(
        &self,
        thread: &str,
        path: &Path,
        offset: u64,
    ) -> Result<(String, u64, bool)> {
        let request = Request::AttachmentGet { thread: thread.to_string(), path: path.to_path_buf(), offset };
        match self.request(request).await? {
            Response::AttachmentPiece { data, size, last } => Ok((data, size, last)),
            other => Err(unexpected(&other)),
        }
    }

    /// Continue a conversation that was read elsewhere as a new thread here.
    pub async fn thread_adopt(
        &self,
        project_dir: &Path,
        title: Option<&str>,
        from: &str,
        messages: Vec<octet_core::proto::AdoptedMessage>,
    ) -> Result<ThreadSnapshot> {
        self.expect_thread(Request::ThreadAdopt {
            project_dir: project_dir.to_path_buf(),
            title: title.map(str::to_string),
            from: from.to_string(),
            messages,
        })
        .await
    }

    /// Open a loopback-only port-forward tunnel on this engine.
    pub async fn port_open(&self, port: u16) -> Result<String> {
        match self.request(Request::PortOpen { port }).await? {
            Response::PortOpened { tunnel } => Ok(tunnel),
            other => Err(unexpected(&other)),
        }
    }

    /// Write base64-encoded bytes to an open port-forward tunnel.
    pub async fn port_write(&self, tunnel: &str, data: &str) -> Result<()> {
        match self.request(Request::PortWrite { tunnel: tunnel.to_string(), data: data.to_string() }).await? {
            Response::Ok => Ok(()),
            other => Err(unexpected(&other)),
        }
    }

    /// Close an open port-forward tunnel.
    pub async fn port_close(&self, tunnel: &str) -> Result<()> {
        match self.request(Request::PortClose { tunnel: tunnel.to_string() }).await? {
            Response::Ok => Ok(()),
            other => Err(unexpected(&other)),
        }
    }
}

/// A server to be added to a project (`Request::ServerAdd`), without its key.
#[derive(Clone, Debug)]
pub struct NewServer {
    pub project: PathBuf,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub note: String,
    pub rule: ServerRule,
}

impl NewServer {
    fn request(&self, make: bool, locked: bool, id: Option<String>, key: Option<ServerKeyInfo>) -> Request {
        Request::ServerAdd {
            project: self.project.clone(),
            name: self.name.clone(),
            host: self.host.clone(),
            port: self.port,
            user: self.user.clone(),
            note: self.note.clone(),
            rule: self.rule,
            make,
            locked,
            id,
            key,
        }
    }
}

fn unexpected(response: &Response) -> anyhow::Error {
    anyhow!("the engine gave an unexpected answer: {response:?}")
}

/// Stop a running engine (if any) and wait until it has gone.
/// Stop everything Octet has running for this home folder: every thread's
/// worker, every terminal, the engine, and (by telling them) the windows.
/// Workers that carried on without an engine are found first: an engine is
/// started for a moment so that they connect and can be told. Answers with
/// the accounts and threads there were, for whoever cleans up after them.
pub async fn quit_all(paths: &Paths) -> Result<(Vec<Account>, Vec<ThreadSnapshot>)> {
    let was_running = connect_existing(paths).await?.is_some();
    let (client, _notifications) = connect(paths).await?;
    if !was_running {
        // A worker left on its own looks for an engine twice a second.
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
    let accounts = client.accounts().await.unwrap_or_default();
    let threads = client.threads(true).await.unwrap_or_default();
    client.request(Request::Quit {}).await?;
    drop(client);
    // The engine gives the workers a few seconds, then leaves.
    for _ in 0..3 {
        wait_until_gone(paths).await;
    }
    Ok((accounts, threads))
}

pub async fn stop_engine(paths: &Paths, for_update: bool) -> Result<bool> {
    let Some((client, _notifications)) = connect_existing(paths).await? else { return Ok(false) };
    let _ = client.shutdown(for_update).await;
    drop(client);
    wait_until_gone(paths).await;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_and_an_engine_that_cannot_talk_say_which_one_to_update() {
        let engine = |protocol: u32, version: &str| Welcome {
            version: version.to_string(),
            protocol,
            pid: 1,
            capabilities: Vec::new(),
        };
        assert!(can_talk(&engine(octet_core::PROTOCOL, "0.1.0")).is_ok());
        let old = can_talk(&engine(octet_core::PROTOCOL - 1, "0.9.0")).unwrap_err().to_string();
        assert!(
            old.starts_with("Octet 0.9.0 (the Octet that is running in the background) is too old"),
            "{old}"
        );
        assert!(old.ends_with("octet update"), "{old}");
        let new = can_talk(&engine(octet_core::PROTOCOL + 1, "9.0.0")).unwrap_err().to_string();
        assert!(new.contains("(this window) is too old to work with Octet 9.0.0"), "{new}");
    }

    #[tokio::test]
    async fn a_client_works_over_lines_somebody_else_carries() {
        let welcome = Welcome {
            version: "9.9.9".to_string(),
            protocol: octet_core::PROTOCOL,
            pid: 7,
            capabilities: vec!["folders".to_string()],
        };
        let (outgoing, mut sent) = mpsc::unbounded_channel::<String>();
        let (arriving, incoming) = mpsc::unbounded_channel::<String>();
        let lost = "The connection to Server was lost.";
        let (client, mut notifications) = Client::over(welcome, outgoing, incoming, lost);
        assert_eq!((client.engine_version(), client.engine_protocol()), ("9.9.9", octet_core::PROTOCOL));
        assert!(client.can("folders") && !client.can("terminals"));
        let say = |frame: &EngineFrame| arriving.send(serde_json::to_string(frame).unwrap()).unwrap();

        // A typed request goes out as a line and its answer comes back.
        let asking = tokio::spawn({
            let client = client.clone();
            async move { client.threads(true).await }
        });
        let frame: UiFrame = serde_json::from_str(&sent.recv().await.unwrap()).unwrap();
        assert!(matches!(frame.req, Request::ThreadList { include_archived: true }));
        // What this build does not know is skipped; a notification arrives.
        arriving.send(r#"{"notify":{"made_up":{}}}"#.to_string()).unwrap();
        arriving.send("not json".to_string()).unwrap();
        say(&EngineFrame::Notify(Notification::Quitting {}));
        say(&EngineFrame::Response { id: frame.id, ok: Some(Response::Threads(Vec::new())), err: None });
        assert!(asking.await.unwrap().unwrap().is_empty());
        assert!(matches!(notifications.recv().await, Some(Notification::Quitting {})));
        // The engine's own refusal is the error.
        let asking = tokio::spawn({
            let client = client.clone();
            async move { client.send("t-1", "hello").await }
        });
        let frame: UiFrame = serde_json::from_str(&sent.recv().await.unwrap()).unwrap();
        let why = "This device may only look at Server.";
        say(&EngineFrame::Response { id: frame.id, ok: None, err: Some(why.to_string()) });
        assert_eq!(asking.await.unwrap().unwrap_err().to_string(), why);

        // The lines end: the request that waits, and every later one, says
        // so in the caller's sentence, and the notifications end.
        let asking = tokio::spawn({
            let client = client.clone();
            async move { client.status().await }
        });
        sent.recv().await.unwrap();
        drop(arriving);
        assert_eq!(asking.await.unwrap().unwrap_err().to_string(), lost);
        assert!(notifications.recv().await.is_none());
        assert_eq!(client.status().await.unwrap_err().to_string(), lost);
        drop(sent);
        assert_eq!(client.status().await.unwrap_err().to_string(), lost);
    }
}
