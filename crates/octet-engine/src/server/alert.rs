//! Telling the user about things that happen while they look elsewhere.

use octet_core::proto::AlertKind;

use super::*;

/// How long phone alerts are paused after the user is active at this computer
/// (120 s; debug builds may override with `OCTET_DESKTOP_ACTIVE_SECS`).
pub(super) fn desktop_active_window() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(secs) = std::env::var("OCTET_DESKTOP_ACTIVE_SECS").ok().and_then(|v| v.parse::<u64>().ok()) {
        return Duration::from_secs(secs);
    }
    Duration::from_secs(120)
}

/// Whether `thread` itself, or any ancestor along `meta.parent`, has alerts muted.
fn is_thread_muted(threads: &BTreeMap<String, ThreadSnapshot>, thread: &str) -> bool {
    let mut cur = Some(thread);
    for _ in 0..16 {
        let Some(id) = cur else { break };
        let Some(snapshot) = threads.get(id) else { break };
        if snapshot.meta.muted {
            return true;
        }
        cur = snapshot.meta.parent.as_deref();
    }
    false
}

impl Engine {
    /// Whether a window at this computer recently reported desktop activity.
    pub(super) fn is_desktop_active(&self) -> bool {
        self.last_desktop_active.is_some_and(|at| at.elapsed() < self.desktop_active_window)
    }

    /// Mute or unmute alerts for a single thread.
    pub(super) fn thread_mute(&mut self, thread: &str, muted: bool) -> Result<Response> {
        let meta = &mut self.thread_mut(thread)?.meta;
        if meta.parent.is_some() {
            bail!("A sub-agent's thread cannot be muted. Mute the thread that started it.");
        }
        if meta.muted != muted {
            meta.muted = muted;
            self.saved(thread);
        }
        Ok(Response::Thread(self.thread(thread)?.clone()))
    }

    /// Tell every window, and the desktop, when notifications and this alert
    /// kind are enabled and the thread is not muted.
    pub(super) fn alert_kind(&self, thread: Option<&str>, kind: AlertKind, title: &str, text: &str) {
        if !self.settings.notifications {
            return;
        }
        if !self.settings.alert_prefs.allows(kind) {
            return;
        }
        if thread.is_some_and(|id| is_thread_muted(&self.threads, id)) {
            return;
        }
        let quiet_phone = self.settings.alert_prefs.quiet_at_desktop && self.is_desktop_active();
        let id = Some(uuid::Uuid::new_v4().to_string());
        self.broadcast(&Notification::Alert {
            id,
            thread: thread.map(str::to_string),
            kind: Some(kind),
            quiet_phone,
            title: title.to_string(),
            text: text.to_string(),
        });
        crate::notify::show(title, text);
    }

    pub(super) fn approval_wanted(&mut self, thread: &str, summary: &str) {
        // It will wait for as long as nobody looks: that is something to look at.
        self.ended_unwatched(thread);
        let Some(snapshot) = self.threads.get(thread) else { return };
        if snapshot.meta.side_of.is_some() {
            return;
        }
        self.hook(hooks::APPROVAL_NEEDED, thread, summary);
        self.alert_kind(
            Some(thread),
            AlertKind::Approval,
            &format!("Needs your answer: {}", snapshot.meta.title),
            summary,
        );
    }

    /// If `thread` belongs to an automation with `quiet_if_unchanged` and its
    /// latest live assistant message contains the `OCTET_QUIET` sentinel line,
    /// mark it read and archived (unless `reuse_thread`), save & broadcast, and
    /// return `true` so `AlertKind::Finished` is suppressed.
    fn apply_quiet_automation_run(&mut self, thread: &str) -> bool {
        let Some(auto_id) = self
            .threads
            .get(thread)
            .and_then(|snapshot| snapshot.meta.automation.as_deref())
            .map(str::to_string)
        else {
            return false;
        };
        let Some(reuse_thread) = self
            .automations
            .get(&auto_id)
            .filter(|automation| automation.quiet_if_unchanged)
            .map(|automation| automation.reuse_thread)
        else {
            return false;
        };
        let events =
            octet_core::event::live(eventlog::read(&self.paths.events_file(thread), 0).unwrap_or_default());
        let quiet = events.iter().rev().find_map(|event| match &event.kind {
            EventKind::AssistantMessage { text } => Some(super::automation::has_quiet_sentinel(text)),
            _ => None,
        });
        if quiet != Some(true) {
            return false;
        }
        if let Some(snapshot) = self.threads.get_mut(thread) {
            snapshot.meta.unread = false;
            if !reuse_thread {
                snapshot.meta.archived = true;
            }
            snapshot.meta.updated_at = Utc::now();
        }
        self.saved(thread);
        true
    }

    pub(super) fn turn_ended(&mut self, thread: &str, stop: StopReason) {
        // What its project has to merge may have changed (`project_merge`).
        self.project_work_changed_for(thread);
        let started = self.turn_started.remove(thread);
        let already_told = self.out_of_usage.remove(thread).is_some();
        if stop == StopReason::Completed && self.apply_quiet_automation_run(thread) {
            self.hook(hooks::THREAD_FINISHED, thread, "The AI is done and waiting for you.");
            return;
        }
        // Nobody saw it end: it goes on the list of things to look at. An
        // interrupted (stopped) turn is never marked unread / "Done".
        let unattended = if stop == StopReason::Interrupted { false } else { self.ended_unwatched(thread) };
        let Some(snapshot) = self.threads.get(thread) else { return };
        // A sub-agent reports to the thread that started it, not to the user.
        // Side questions are ephemeral helpers beside a thread and never fire alerts.
        if snapshot.meta.parent.is_some() || snapshot.meta.side_of.is_some() {
            return;
        }
        let title = snapshot.meta.title.clone();
        // The user's hooks hear of every turn that ends, whether or not it
        // is worth an alert.
        match stop {
            StopReason::Completed => {
                self.hook(hooks::THREAD_FINISHED, thread, "The AI is done and waiting for you.")
            }
            StopReason::Failed if !already_told => {
                self.hook(hooks::THREAD_FAILED, thread, "The thread stopped with a problem.")
            }
            _ => {}
        }
        match stop {
            StopReason::Failed if !already_told => self.alert_kind(
                Some(thread),
                AlertKind::Failed,
                &format!("Stopped with a problem: {title}"),
                "Open the thread to see why.",
            ),
            // More queued messages means it is not done yet; a quick answer
            // was probably watched as it came.
            StopReason::Completed
                if snapshot.queue.is_empty()
                    && (unattended || started.is_some_and(|at| at.elapsed() >= self.alert_after)) =>
            {
                self.alert_kind(
                    Some(thread),
                    AlertKind::Finished,
                    &format!("Finished: {title}"),
                    "The AI is done and waiting for you.",
                )
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(id: &str, parent: Option<&str>, muted: bool) -> ThreadSnapshot {
        let now = Utc::now();
        ThreadSnapshot {
            meta: ThreadMeta {
                id: id.into(),
                title: id.into(),
                project_dir: PathBuf::from("."),
                target: Target::new("claude", "sonnet"),
                account: None,
                permission: PermissionMode::Ask,
                status: ThreadStatus::Idle,
                backend_sessions: BTreeMap::new(),
                archived: false,
                parent: parent.map(str::to_string),
                profile: None,
                agent: None,
                read_only: false,
                isolation: Isolation::Folder,
                workspace: None,
                pinned: false,
                automation: None,
                unread: false,
                waiting: None,
                carried_on: 0,
                title_auto: false,
                no_project: false,
                asks_question: false,
                last_stop: None,
                extra_dirs: Vec::new(),
                side_of: None,
                side_history_seq: None,
                muted,
                failed_over_from: None,
                last_turn_completed_at: None,
                created_at: now,
                updated_at: now,
            },
            queue: Vec::new(),
            queue_held: false,
            usage: None,
            draft: None,
        }
    }

    #[test]
    fn sub_agent_inherits_muted_state_from_parent_thread() {
        let mut threads = BTreeMap::new();
        threads.insert("parent".into(), snap("parent", None, true));
        threads.insert("child".into(), snap("child", Some("parent"), false));
        threads.insert("grandchild".into(), snap("grandchild", Some("child"), false));
        threads.insert("other".into(), snap("other", None, false));
        threads.insert("other-child".into(), snap("other-child", Some("other"), false));

        assert!(is_thread_muted(&threads, "parent"));
        assert!(is_thread_muted(&threads, "child"));
        assert!(is_thread_muted(&threads, "grandchild"));
        assert!(!is_thread_muted(&threads, "other"));
        assert!(!is_thread_muted(&threads, "other-child"));
        assert!(!is_thread_muted(&threads, "missing"));
    }

    #[tokio::test]
    async fn quiet_if_unchanged_archives_and_suppresses_finished_alert() {
        let home = std::env::temp_dir().join(format!("octet-alert-quiet-{}", octet_core::new_id()));
        let project = home.join("proj");
        std::fs::create_dir_all(&project).unwrap();
        let paths = Paths::at(home.clone());
        paths.ensure().unwrap();
        let (inbox, _) = mpsc::unbounded_channel();
        let mut engine = Engine::load(paths, inbox).unwrap();
        let (ui_tx, mut ui_rx) = mpsc::unbounded_channel();
        engine.uis.insert(1, Ui { tx: ui_tx, subscriptions: HashSet::new(), background: false });

        let make_auto = |reuse_thread: bool| octet_core::proto::Automation {
            id: String::new(),
            name: "Quiet check".into(),
            prompt: "Check".into(),
            project_dir: project.clone(),
            target: None,
            profile: None,
            permission: None,
            isolation: Isolation::Folder,
            schedule: octet_core::proto::Schedule::Every { minutes: 30 },
            enabled: true,
            last_run: None,
            last_thread: None,
            next_run: None,
            reuse_thread,
            thread_id: None,
            effort: None,
            last_error: None,
            gate_command: None,
            quiet_if_unchanged: true,
            single_pin: false,
            follow_model: false,
            last_gate_skipped_at: None,
        };

        // 1. Non-reused quiet automation with OCTET_QUIET: unread=false, archived=true, no Finished alert.
        let Response::Automations(list) = engine.automation_put(make_auto(false)).unwrap() else {
            panic!("expected Automations");
        };
        let auto_id = list[0].id.clone();
        let mut t1 = snap("t-quiet", None, false);
        t1.meta.automation = Some(auto_id.clone());
        t1.meta.unread = true;
        engine.threads.insert("t-quiet".into(), t1);
        let mut log = eventlog::EventLog::open(&engine.paths.events_file("t-quiet")).unwrap();
        log.append(EventKind::AssistantMessage { text: "Nothing changed.\nOCTET_QUIET".into() }).unwrap();

        while ui_rx.try_recv().is_ok() {}
        engine.turn_ended("t-quiet", StopReason::Completed);

        assert!(!engine.threads["t-quiet"].meta.unread);
        assert!(engine.threads["t-quiet"].meta.archived);
        let mut saw_finished_alert = false;
        while let Ok(frame) = ui_rx.try_recv() {
            if let Ok(EngineFrame::Notify(Notification::Alert { kind: Some(AlertKind::Finished), .. })) =
                serde_json::from_str::<EngineFrame>(&frame)
            {
                saw_finished_alert = true;
            }
        }
        assert!(!saw_finished_alert, "quiet run must suppress AlertKind::Finished");

        // 2. Reused quiet automation with OCTET_QUIET: unread=false, stays unarchived, no Finished alert.
        let Response::Automations(list2) = engine.automation_put(make_auto(true)).unwrap() else {
            panic!("expected Automations");
        };
        let reuse_auto_id = list2.last().unwrap().id.clone();
        let mut t2 = snap("t-reuse-quiet", None, false);
        t2.meta.automation = Some(reuse_auto_id);
        engine.threads.insert("t-reuse-quiet".into(), t2);
        let mut log2 = eventlog::EventLog::open(&engine.paths.events_file("t-reuse-quiet")).unwrap();
        log2.append(EventKind::AssistantMessage { text: "octet_quiet".into() }).unwrap();

        while ui_rx.try_recv().is_ok() {}
        engine.turn_ended("t-reuse-quiet", StopReason::Completed);

        assert!(!engine.threads["t-reuse-quiet"].meta.unread);
        assert!(!engine.threads["t-reuse-quiet"].meta.archived);
        let mut saw_finished_alert2 = false;
        while let Ok(frame) = ui_rx.try_recv() {
            if let Ok(EngineFrame::Notify(Notification::Alert { kind: Some(AlertKind::Finished), .. })) =
                serde_json::from_str::<EngineFrame>(&frame)
            {
                saw_finished_alert2 = true;
            }
        }
        assert!(!saw_finished_alert2);

        let _ = std::fs::remove_dir_all(&home);
    }
}
