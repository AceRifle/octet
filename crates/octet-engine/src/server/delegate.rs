//! Sub-agents: a thread hands a job to a child thread, on any model.
//!
//! This only ever happens because the AI in the parent thread called Octet's
//! `delegate` tool, which it may use when it judges that a job is better
//! handed on (and only while sub-agents are switched on in the settings).

use octet_core::event::ApprovalDecision;
use octet_core::model::{AgentInfo, RemoteHelper};
use octet_routing::agents::{self, Agent};
use octet_routing::resolve::{resolve_choice, with_effort, Choice};
use serde_json::Value;

use super::*;

/// Prefix for engine-owned approval questions asking whether a thread may
/// delegate a sub-agent onto another computer in Octet Connect.
const REMOTE_DELEGATE_PREFIX: &str = "remote-delegate:";

/// Pending approval question for cross-machine `delegate`.
pub(super) struct RemoteDelegateQuestion {
    pub(super) thread: String,
    pub(super) machine_id: String,
    pub(super) machine_name: String,
    pub(super) reply: Reply,
}

/// In-memory approval state for cross-machine `delegate`, following the same
/// per-thread caching discipline as `project_servers.rs`.
#[derive(Default)]
pub(super) struct RemoteDelegateState {
    /// `(thread_id, machine_id)` pairs already approved in this thread.
    pub(super) allowed: HashSet<(String, String)>,
    /// Open approval questions keyed by `"remote-delegate:<uuid>"`.
    pub(super) questions: HashMap<String, RemoteDelegateQuestion>,
}

/// How long a delegated helper may go without starting or producing output
/// before its parent thread is warned once.
pub(super) const HELPER_SILENT_LIMIT: Duration = Duration::from_secs(10 * 60);

/// Silent limit for delegated helpers. Overridable ONLY in debug builds via
/// `OCTET_HELPER_SILENT_SECS` (parsed as `u64`, `>= 1`).
pub(super) fn helper_silent_limit() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(secs) = std::env::var("OCTET_HELPER_SILENT_SECS")
        .ok()
        .and_then(|text| text.parse::<u64>().ok())
        .filter(|&secs| secs >= 1)
    {
        return Duration::from_secs(secs);
    }
    HELPER_SILENT_LIMIT
}

/// Active watchdog state for a delegated sub-agent thread.
pub(super) struct HelperWatch {
    pub(super) parent: String,
    pub(super) title: String,
    pub(super) started: bool,
    pub(super) last_activity: Instant,
    pub(super) warned: bool,
}

impl Engine {
    fn load_agents(&self, project_dir: Option<&Path>) -> Vec<Agent> {
        agents::load(project_dir, &self.paths.agents_dir(), &self.settings.removed_builtins.agents)
    }

    /// The model chosen for an agent in settings, if any.
    fn agent_model(&self, agent: &str) -> Option<&String> {
        self.settings
            .agent_models
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(agent))
            .map(|(_, model)| model)
            .filter(|model| !model.trim().is_empty())
    }

    /// Resolve a sub-agent model string against `Settings::router_tiers`
    /// (`"tier/fast"` or `"fast"`, matched ASCII case-insensitively).
    pub(super) fn resolve_router_tier(&self, raw: &str) -> Option<&str> {
        let trimmed = raw.trim();
        let stripped = if trimmed.len() >= 5 && trimmed[..5].eq_ignore_ascii_case("tier/") {
            trimmed[5..].trim()
        } else {
            trimmed
        };
        if stripped.is_empty() {
            return None;
        }
        self.settings
            .router_tiers
            .iter()
            .find(|(tier, _)| tier.eq_ignore_ascii_case(stripped))
            .map(|(_, target)| target.trim())
            .filter(|target| !target.is_empty())
    }

    pub(super) fn agents(&self, project_dir: Option<&Path>) -> Vec<AgentInfo> {
        self.load_agents(project_dir).iter().map(|agent| agent.info(self.agent_model(&agent.name))).collect()
    }

    pub(super) fn delegate(
        &mut self,
        parent: &str,
        agent: Option<String>,
        model: Option<String>,
        effort: Option<String>,
        prompt: String,
    ) -> Result<Response> {
        if !self.settings.sub_agents {
            bail!("Sub-agents are switched off in Octet's settings.");
        }
        let parent_meta = self.thread(parent)?.meta.clone();
        if parent_meta.parent.is_some() {
            bail!("A sub-agent cannot start sub-agents of its own.");
        }
        if prompt.trim().is_empty() {
            bail!("A sub-agent needs a task.");
        }
        // Nothing starts working while the project is being merged.
        self.refuse_start_while_merging(parent)?;
        let wanted = |text: Option<String>| text.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());

        let known = self.load_agents(Some(&parent_meta.project_dir));
        let agent = match wanted(agent) {
            Some(name) => Some(agents::find(&known, &name).cloned().ok_or_else(|| {
                anyhow!("There is no agent called `{name}`. {}", agents::describe_available(&known))
            })?),
            None => None,
        };

        // Which model: what was asked for in this call (resolving any
        // `router_tiers` name first), else the user's setting for the agent,
        // else what the agent's file says, else the same as the parent thread.
        let catalogs = self.catalog_list();
        let requested_model =
            wanted(model).map(|raw| self.resolve_router_tier(&raw).map(str::to_string).unwrap_or(raw));
        let chosen =
            requested_model.or_else(|| agent.as_ref().and_then(|a| self.agent_model(&a.name).cloned()));
        let choice = match chosen {
            Some(text) => Some(resolve_choice(&catalogs, &self.profiles, &text)?),
            // An agent file may name a model of a provider that is not
            // connected here; such an agent simply follows its parent.
            None => agent
                .as_ref()
                .and_then(|a| a.model.as_deref())
                .and_then(|text| resolve_choice(&catalogs, &self.profiles, text).ok()),
        };
        let effort = wanted(effort).or_else(|| agent.as_ref().and_then(|a| a.effort.clone()));

        let (profile, target, account) = match choice {
            Some(Choice::Profile(alias)) => {
                let start = self.profile_start(&alias)?;
                (Some(alias), start.target, Some(start.account))
            }
            Some(Choice::Target(target)) => {
                let target = with_effort(target, &catalogs, effort.as_deref());
                let account = match &parent_meta.account {
                    Some(id) if target.provider == parent_meta.target.provider => Some(id.clone()),
                    _ => self.usable_account(&target.provider),
                };
                if account.is_none() {
                    bail!("No {} account is connected.", target.provider);
                }
                (None, target, account)
            }
            None => (
                parent_meta.profile.clone(),
                with_effort(parent_meta.target.clone(), &catalogs, effort.as_deref()),
                parent_meta.account.clone(),
            ),
        };

        let role = agent.as_ref().map_or("sub-agent", |agent| agent.name.as_str());
        let now = Utc::now();
        let meta = ThreadMeta {
            id: octet_core::new_id(),
            title: format!("{role}: {}", title_from(&prompt)),
            project_dir: parent_meta.project_dir.clone(),
            target,
            account,
            permission: parent_meta.permission,
            status: ThreadStatus::Idle,
            backend_sessions: BTreeMap::new(),
            archived: false,
            parent: Some(parent.to_string()),
            profile,
            agent: agent.as_ref().map(|agent| agent.name.clone()),
            read_only: agent.as_ref().is_some_and(|agent| agent.read_only),
            // It works where the thread that started it works, and has no
            // copy of its own.
            isolation: parent_meta.isolation,
            workspace: None,
            pinned: false,
            automation: None,
            unread: false,
            created_at: now,
            updated_at: now,
            carried_on: 0,
            waiting: None,
            title_auto: false,
            // (In the folder of a thread without a project, it has none either.)
            no_project: parent_meta.no_project,
            asks_question: false,
            last_stop: None,
            extra_dirs: Vec::new(),
            side_of: None,
            side_history_seq: None,
            muted: false,
            failed_over_from: None,
            last_turn_completed_at: None,
            compacting_since: None,
            remote_helpers: Vec::new(),
        };
        let id = meta.id.clone();
        let title = meta.title.clone();
        self.threads.insert(
            id.clone(),
            ThreadSnapshot { meta, queue: Vec::new(), usage: None, queue_held: false, draft: None },
        );
        self.saved(&id);
        let text = agents::brief(agent.as_ref(), &prompt);
        let brief = RunnerCommand::Send {
            text,
            prompt: None,
            attachments: Vec::new(),
            lines: Vec::new(),
            note: None,
            by_octet: false,
            hold: false,
            wait_for_helpers: false,
            from_thread: None,
            from_title: None,
        };
        self.command_runner(&id, brief, true)?;
        self.helper_watch.insert(
            id.clone(),
            HelperWatch {
                parent: parent.to_string(),
                title,
                started: false,
                last_activity: Instant::now(),
                warned: false,
            },
        );
        Ok(Response::Thread(self.thread(&id)?.clone()))
    }

    /// Update or clear the watchdog entry when a delegated child emits an event.
    pub(super) fn helper_watch_event(&mut self, thread: &str, kind: &EventKind) {
        if !self.helper_watch.contains_key(thread) {
            return;
        }
        match kind {
            EventKind::TurnStarted { .. } => {
                if let Some(watch) = self.helper_watch.get_mut(thread) {
                    watch.started = true;
                    watch.last_activity = Instant::now();
                }
            }
            EventKind::TurnCompleted { .. } => {
                self.helper_watch.remove(thread);
            }
            _ => {
                if let Some(watch) = self.helper_watch.get_mut(thread) {
                    watch.last_activity = Instant::now();
                }
            }
        }
    }

    /// Remove any watchdog entries for a deleted or force-stopped thread.
    pub(super) fn helper_watch_forget(&mut self, thread: &str) {
        self.helper_watch.remove(thread);
        self.helper_watch.retain(|_, watch| watch.parent != thread);
    }

    /// Warn a helper's parent thread ONCE if the helper never started or has
    /// emitted no events for `helper_silent_limit()`. Helpers waiting on the
    /// user (`WaitingApproval` or `asks_question`) are never considered silent.
    pub(super) fn check_helper_watch(&mut self, now: Instant) {
        let limit = helper_silent_limit();
        let mut expired = Vec::new();
        for (child, watch) in &mut self.helper_watch {
            if watch.warned {
                continue;
            }
            let Some(snapshot) = self.threads.get(child) else {
                continue;
            };
            if snapshot.meta.status == ThreadStatus::WaitingApproval || snapshot.meta.asks_question {
                watch.last_activity = now;
                continue;
            }
            let silent = now.duration_since(watch.last_activity);
            if silent >= limit {
                watch.warned = true;
                expired.push((
                    watch.parent.clone(),
                    child.clone(),
                    watch.title.clone(),
                    silent.as_secs().max(1),
                    watch.started,
                ));
            }
        }
        for (parent, child, title, silent_secs, started) in expired {
            if !self.threads.contains_key(&parent) {
                continue;
            }
            self.broadcast(&Notification::HelperSilent {
                parent: parent.clone(),
                child: child.clone(),
                title: title.clone(),
                silent_secs,
                started,
            });
            let kind = EventKind::HelperSilent { child, title, silent_secs, started };
            let written = eventlog::EventLog::open(&self.paths.events_file(&parent))
                .and_then(|mut log| log.append(kind.clone()))
                .ok();
            self.forward_event(&parent, written.unwrap_or_else(|| Event::ephemeral(kind)));
        }
    }

    // ───────────────────────── cross-machine delegate ─────────────────────────

    /// `Request::DelegateRemoteApprove`: first-time per-`(thread, machine_id)`
    /// approval before delegating a sub-agent onto another Connect computer.
    pub(super) fn approve_remote_delegate(
        &mut self,
        reply: Reply,
        thread: &str,
        machine_id: String,
        machine_name: String,
        summary: String,
        detail: String,
    ) -> Result<Option<Response>> {
        if !self.settings.sub_agents {
            bail!("Sub-agents are switched off in Octet's settings.");
        }
        let snapshot = self.thread(thread)?;
        let working = snapshot.meta.status.is_busy() || self.turn_started.contains_key(thread);
        if !working
            || !matches!(self.runners.get(thread).map(|slot| &slot.phase), Some(Phase::Connected { .. }))
        {
            bail!("Remote delegation works only while this thread's AI is working.");
        }
        if snapshot.meta.read_only {
            bail!("This thread may only look, so it cannot delegate to another computer.");
        }
        if snapshot.meta.parent.is_some() {
            bail!("A sub-agent cannot start sub-agents of its own.");
        }
        let machine_id = machine_id.trim().to_string();
        if machine_id.is_empty() {
            bail!("Say which computer to delegate to.");
        }
        let machine_name = {
            let trimmed = machine_name.trim();
            if trimmed.is_empty() {
                machine_id.clone()
            } else {
                trimmed.to_string()
            }
        };
        if snapshot.meta.permission == PermissionMode::FullAuto
            || self.remote_delegate.allowed.contains(&(thread.to_string(), machine_id.clone()))
        {
            return Ok(Some(Response::Ok));
        }

        let id = format!("{REMOTE_DELEGATE_PREFIX}{}", octet_core::new_uuid());
        self.remote_delegate.questions.insert(
            id.clone(),
            RemoteDelegateQuestion { thread: thread.to_string(), machine_id, machine_name, reply },
        );
        let ask = RunnerCommand::Ask {
            id: id.clone(),
            tool: "delegate".to_string(),
            summary,
            detail: Value::String(detail),
        };
        if self.command_runner(thread, ask, false).is_err() {
            self.remote_delegate_answered(thread, &id, ApprovalDecision::Deny);
        }
        Ok(None)
    }

    /// Whether an answer is to one of Octet's questions about cross-machine delegation.
    pub(super) fn is_remote_delegate_question(id: &str) -> bool {
        id.starts_with(REMOTE_DELEGATE_PREFIX)
    }

    /// The user answered a cross-machine delegation prompt (`RunnerMessage::Answered`).
    pub(super) fn remote_delegate_answered(&mut self, thread: &str, id: &str, decision: ApprovalDecision) {
        let Some(question) = self.remote_delegate.questions.remove(id) else { return };
        if question.thread != thread {
            self.remote_delegate.questions.insert(id.to_string(), question);
            return;
        }
        match decision {
            ApprovalDecision::Allow | ApprovalDecision::AllowSession => {
                self.remote_delegate.allowed.insert((question.thread, question.machine_id));
                self.answer(question.reply, Ok(Response::Ok));
            }
            ApprovalDecision::Deny => {
                self.answer(
                    question.reply,
                    Err(anyhow!("The user declined delegating to {}.", question.machine_name)),
                );
            }
        }
    }

    /// The thread's runner went away: fail any open cross-machine delegation
    /// approval questions for that thread so waiting callers are released.
    pub(super) fn remote_delegate_runner_gone(&mut self, thread: &str) {
        let mut open: Vec<String> = self
            .remote_delegate
            .questions
            .iter()
            .filter(|(_, question)| question.thread == thread)
            .map(|(id, _)| id.clone())
            .collect();
        open.sort();
        for id in open {
            self.remote_delegate_answered(thread, &id, ApprovalDecision::Deny);
        }
    }

    /// Forget cached per-thread remote-delegate approvals once a thread is
    /// archived or deleted.
    pub(super) fn check_remote_delegate(&mut self) {
        let threads = &self.threads;
        self.remote_delegate
            .allowed
            .retain(|(thread, _)| threads.get(thread).is_some_and(|snapshot| !snapshot.meta.archived));
    }

    /// `Request::RegisterRemoteHelper`: record a remote delegated worker on its
    /// local parent thread, deduplicating by `(machine_id, thread_id)`.
    pub(super) fn register_remote_helper(
        &mut self,
        thread: &str,
        mut helper: RemoteHelper,
    ) -> Result<Response> {
        helper.machine_id = helper.machine_id.trim().to_string();
        helper.machine_name = helper.machine_name.trim().to_string();
        helper.thread_id = helper.thread_id.trim().to_string();
        if helper.machine_id.is_empty() || helper.thread_id.is_empty() {
            bail!("A remote helper needs both `machine_id` and `thread_id`.");
        }
        if helper.machine_name.is_empty() {
            helper.machine_name = helper.machine_id.clone();
        }
        let snapshot = self.thread_mut(thread)?;
        if let Some(existing) = snapshot
            .meta
            .remote_helpers
            .iter_mut()
            .find(|h| h.machine_id == helper.machine_id && h.thread_id == helper.thread_id)
        {
            *existing = helper;
        } else {
            snapshot.meta.remote_helpers.push(helper);
        }
        self.saved(thread);
        Ok(Response::Thread(self.thread(thread)?.clone()))
    }
}

#[cfg(test)]
mod remote_delegate_tests {
    use super::*;

    fn test_engine() -> (PathBuf, Engine, mpsc::UnboundedReceiver<String>) {
        let dir = std::env::temp_dir().join(format!("octet-remote-delegate-{}", octet_core::new_uuid()));
        let paths = Paths::at(&dir);
        paths.ensure().unwrap();
        let (inbox, _rx) = mpsc::unbounded_channel();
        let mut engine = Engine::load(paths, inbox).unwrap();
        let (ui_tx, ui_rx) = mpsc::unbounded_channel();
        engine.uis.insert(1, Ui { tx: ui_tx, subscriptions: HashSet::new(), background: false });
        (dir, engine, ui_rx)
    }

    fn insert_working_thread(
        engine: &mut Engine,
        id: &str,
        permission: PermissionMode,
        read_only: bool,
        parent: Option<&str>,
    ) -> mpsc::UnboundedReceiver<String> {
        let now = Utc::now();
        let snapshot: ThreadSnapshot = serde_json::from_value(serde_json::json!({
            "meta": {
                "id": id,
                "title": "Captain",
                "project_dir": ".",
                "target": { "provider": "claude", "model": "claude-sonnet-4" },
                "permission": permission,
                "status": "running",
                "read_only": read_only,
                "parent": parent,
                "created_at": now,
                "updated_at": now
            },
            "queue": [],
            "usage": null
        }))
        .unwrap();
        engine.threads.insert(id.into(), snapshot);
        let (tx, rx_runner) = mpsc::unbounded_channel();
        engine.runners.insert(
            id.into(),
            Slot {
                phase: Phase::Connected { conn: 10, tx, version: octet_core::VERSION.into() },
                pid: None,
                pending: Vec::new(),
                resume_queue: false,
                handover: false,
                instructions: None,
                background: false,
                work_pending: false,
                last_work_at: None,
            },
        );
        rx_runner
    }

    fn recv_response(rx: &mut mpsc::UnboundedReceiver<String>) -> (u64, Option<Response>, Option<String>) {
        let line = rx.try_recv().expect("expected UI frame");
        let frame: EngineFrame = serde_json::from_str(&line).unwrap();
        match frame {
            EngineFrame::Response { id, ok, err } => (id, ok, err),
            other => panic!("expected Response frame, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn first_time_prompts_allow_caches_deny_fails_and_full_auto_skips_prompt() {
        let (dir, mut engine, mut ui_rx) = test_engine();
        let mut runner_rx = insert_working_thread(&mut engine, "th-ask", PermissionMode::Ask, false, None);

        // 1. First-time call sends RunnerCommand::Ask and defers the response.
        engine.dispatch(
            Reply { conn: 1, id: 1, token: 0 },
            Request::DelegateRemoteApprove {
                thread: "th-ask".into(),
                machine_id: "mac-1".into(),
                machine_name: "Mac Studio".into(),
                summary: "Delegate test-writer to Mac Studio".into(),
                detail: "Run iOS tests".into(),
            },
        );
        assert!(ui_rx.try_recv().is_err(), "response waits for user approval");
        let cmd: RunnerCommand = serde_json::from_str(&runner_rx.try_recv().unwrap()).unwrap();
        let ask_id = match cmd {
            RunnerCommand::Ask { id, tool, summary, detail } => {
                assert!(Engine::is_remote_delegate_question(&id), "{id}");
                assert_eq!(tool, "delegate");
                assert_eq!(summary, "Delegate test-writer to Mac Studio");
                assert_eq!(detail, Value::String("Run iOS tests".into()));
                id
            }
            other => panic!("expected RunnerCommand::Ask, got {other:?}"),
        };

        // 2. Deny returns an error naming the machine and does NOT cache approval.
        engine.on_runner_message(
            10,
            "th-ask",
            RunnerMessage::Answered { id: ask_id, decision: ApprovalDecision::Deny },
        );
        let (rid, ok, err) = recv_response(&mut ui_rx);
        assert_eq!(rid, 1);
        assert!(ok.is_none());
        assert_eq!(err.as_deref(), Some("The user declined delegating to Mac Studio."));
        assert!(!engine.remote_delegate.allowed.contains(&("th-ask".into(), "mac-1".into())));

        // 3. Second attempt prompts again; Allow answers Ok and caches (thread, machine_id).
        engine.dispatch(
            Reply { conn: 1, id: 2, token: 0 },
            Request::DelegateRemoteApprove {
                thread: "th-ask".into(),
                machine_id: "mac-1".into(),
                machine_name: "Mac Studio".into(),
                summary: "Delegate test-writer to Mac Studio".into(),
                detail: "Run iOS tests".into(),
            },
        );
        let cmd2: RunnerCommand = serde_json::from_str(&runner_rx.try_recv().unwrap()).unwrap();
        let ask_id2 = match cmd2 {
            RunnerCommand::Ask { id, .. } => id,
            other => panic!("expected RunnerCommand::Ask, got {other:?}"),
        };
        engine.on_runner_message(
            10,
            "th-ask",
            RunnerMessage::Answered { id: ask_id2, decision: ApprovalDecision::Allow },
        );
        let (rid, ok, err) = recv_response(&mut ui_rx);
        assert_eq!(rid, 2);
        assert!(matches!(ok, Some(Response::Ok)));
        assert!(err.is_none());

        // 4. Subsequent call for the same (thread, machine_id) answers Ok without prompting!
        engine.dispatch(
            Reply { conn: 1, id: 3, token: 0 },
            Request::DelegateRemoteApprove {
                thread: "th-ask".into(),
                machine_id: "mac-1".into(),
                machine_name: "Mac Studio".into(),
                summary: "Delegate reviewer to Mac Studio".into(),
                detail: "Check logs".into(),
            },
        );
        assert!(runner_rx.try_recv().is_err(), "cached approval must not prompt again");
        let (rid, ok, err) = recv_response(&mut ui_rx);
        assert_eq!(rid, 3);
        assert!(matches!(ok, Some(Response::Ok)));
        assert!(err.is_none());

        // 5. A different machine on the same thread still prompts.
        engine.dispatch(
            Reply { conn: 1, id: 4, token: 0 },
            Request::DelegateRemoteApprove {
                thread: "th-ask".into(),
                machine_id: "linux-1".into(),
                machine_name: "Build Box".into(),
                summary: "Delegate debugger to Build Box".into(),
                detail: "Run cargo test".into(),
            },
        );
        let cmd3: RunnerCommand = serde_json::from_str(&runner_rx.try_recv().unwrap()).unwrap();
        assert!(matches!(cmd3, RunnerCommand::Ask { .. }));
        // Dropping the runner cleans up the pending prompt with a decline error.
        engine.on_runner_gone(10, "th-ask");
        // Drain notifications before reading the response frame.
        let mut got_err = None;
        while let Ok(raw) = ui_rx.try_recv() {
            if let EngineFrame::Response { id: 4, err, .. } = serde_json::from_str(&raw).unwrap() {
                got_err = err;
            }
        }
        assert_eq!(got_err.as_deref(), Some("The user declined delegating to Build Box."));

        // 6. FullAuto skips prompting immediately.
        let mut full_rx =
            insert_working_thread(&mut engine, "th-auto", PermissionMode::FullAuto, false, None);
        engine.dispatch(
            Reply { conn: 1, id: 5, token: 0 },
            Request::DelegateRemoteApprove {
                thread: "th-auto".into(),
                machine_id: "mac-1".into(),
                machine_name: "Mac Studio".into(),
                summary: "Delegate to Mac Studio".into(),
                detail: "Run tests".into(),
            },
        );
        assert!(full_rx.try_recv().is_err(), "FullAuto must skip prompting");
        let (rid, ok, err) = recv_response(&mut ui_rx);
        assert_eq!(rid, 5);
        assert!(matches!(ok, Some(Response::Ok)));
        assert!(err.is_none());

        // 7. Read-only thread and sub-agent thread are refused.
        let _ro_rx = insert_working_thread(&mut engine, "th-ro", PermissionMode::FullAuto, true, None);
        engine.dispatch(
            Reply { conn: 1, id: 6, token: 0 },
            Request::DelegateRemoteApprove {
                thread: "th-ro".into(),
                machine_id: "mac-1".into(),
                machine_name: "Mac Studio".into(),
                summary: "Delegate".into(),
                detail: "Test".into(),
            },
        );
        let (rid, ok, err) = recv_response(&mut ui_rx);
        assert_eq!(rid, 6);
        assert!(ok.is_none() && err.as_deref().unwrap_or("").contains("only look"));

        let _sub_rx =
            insert_working_thread(&mut engine, "th-sub", PermissionMode::FullAuto, false, Some("th-auto"));
        engine.dispatch(
            Reply { conn: 1, id: 7, token: 0 },
            Request::DelegateRemoteApprove {
                thread: "th-sub".into(),
                machine_id: "mac-1".into(),
                machine_name: "Mac Studio".into(),
                summary: "Delegate".into(),
                detail: "Test".into(),
            },
        );
        let (rid, ok, err) = recv_response(&mut ui_rx);
        assert_eq!(rid, 7);
        assert!(ok.is_none() && err.as_deref().unwrap_or("").contains("sub-agent"));

        drop(engine);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn register_remote_helper_deduplicates_and_persists_on_thread_meta() {
        let (dir, mut engine, _ui_rx) = test_engine();
        let _rx = insert_working_thread(&mut engine, "th-parent", PermissionMode::Ask, false, None);

        let helper1 = RemoteHelper {
            machine_id: "mac-1".into(),
            machine_name: "Mac Studio".into(),
            thread_id: "th-r1".into(),
            agent: Some("test-writer".into()),
            title: "test-writer: Run iOS tests".into(),
        };
        let res1 = engine
            .request(1, Request::RegisterRemoteHelper { thread: "th-parent".into(), helper: helper1.clone() })
            .unwrap();
        let Response::Thread(snap1) = res1 else { panic!("expected Response::Thread") };
        assert_eq!(snap1.meta.remote_helpers, vec![helper1.clone()]);

        // Re-registering the same (machine_id, thread_id) updates in place without duplicating.
        let helper1_updated = RemoteHelper { title: "test-writer: Updated title".into(), ..helper1 };
        let res2 = engine
            .request(
                1,
                Request::RegisterRemoteHelper { thread: "th-parent".into(), helper: helper1_updated.clone() },
            )
            .unwrap();
        let Response::Thread(snap2) = res2 else { panic!("expected Response::Thread") };
        assert_eq!(snap2.meta.remote_helpers, vec![helper1_updated.clone()]);

        // A second distinct remote thread appends alongside the first.
        let helper2 = RemoteHelper {
            machine_id: "linux-1".into(),
            machine_name: "Build Box".into(),
            thread_id: "th-r2".into(),
            agent: None,
            title: "sub-agent: Build release".into(),
        };
        let res3 = engine
            .request(1, Request::RegisterRemoteHelper { thread: "th-parent".into(), helper: helper2.clone() })
            .unwrap();
        let Response::Thread(snap3) = res3 else { panic!("expected Response::Thread") };
        assert_eq!(snap3.meta.remote_helpers, vec![helper1_updated.clone(), helper2.clone()]);

        // Verify persistence in SQLite store.
        let stored = engine.store.threads().unwrap();
        let persisted = stored.into_iter().find(|t| t.meta.id == "th-parent").unwrap();
        assert_eq!(persisted.meta.remote_helpers, vec![helper1_updated, helper2]);

        drop(engine);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn unknown_or_ambiguous_agent_error_lists_descriptions_and_paths() {
        let (dir, mut engine, _ui_rx) = test_engine();
        let project = dir.join("proj");
        std::fs::create_dir_all(project.join(".octet/agents")).unwrap();
        std::fs::write(
            project.join(".octet/agents/ui-consistency.md"),
            "---\nname: ui-consistency\ndescription: Reviews website UI components, layout, and styling\npaths: apps/desktop/src/**, *.tsx\nsandbox: read-only\n---\nCheck UI.\n",
        )
        .unwrap();

        let listed = engine.agents(Some(&project));
        let ui = listed.iter().find(|a| a.name == "ui-consistency").unwrap();
        assert_eq!(ui.paths, vec!["apps/desktop/src/**", "*.tsx"]);

        // Insert a parent thread pointing at `project`.
        let now = Utc::now();
        let snapshot: ThreadSnapshot = serde_json::from_value(serde_json::json!({
            "meta": {
                "id": "th-parent-err",
                "title": "Parent",
                "project_dir": project,
                "target": { "provider": "claude", "model": "claude-sonnet-4" },
                "permission": "ask",
                "status": "running",
                "created_at": now,
                "updated_at": now
            },
            "queue": [],
            "usage": null
        }))
        .unwrap();
        engine.threads.insert("th-parent-err".into(), snapshot);

        // Ambiguous query `"reviewer"` fails with descriptions and paths included.
        let err = engine
            .delegate("th-parent-err", Some("reviewer".into()), None, None, "Review this".into())
            .unwrap_err()
            .to_string();
        assert!(err.contains("There is no agent called `reviewer`."), "{err}");
        assert!(
            err.contains(
                "- ui-consistency (paths: apps/desktop/src/**, *.tsx): Reviews website UI components, layout, and styling"
            ),
            "{err}"
        );
        assert!(err.contains("- security-reviewer: Reviews changes for vulnerabilities"), "{err}");

        drop(engine);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
