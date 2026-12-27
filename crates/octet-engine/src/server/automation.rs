//! Automations: messages Octet sends by itself on a schedule, each in a new
//! thread; and the mark on threads the user has not looked at yet.
//!
//! The list is kept as one setting in the engine's database. The engine's
//! tick looks at it every so often and starts what is due. A run is an
//! ordinary thread that is sent an ordinary message, so everything a
//! message from a window gets (`/name` written out, its own copy of the
//! project, checkpoints) applies here too.

use chrono::{Datelike, Local, LocalResult, NaiveDateTime, TimeZone, Timelike};
use octet_backend::provider::is_known;
use octet_core::proto::{Automation, Schedule};

use super::*;

/// The setting the list is stored under.
const SETTING: &str = "automations";
/// How often the tick looks for automations that are due.
const CHECK_EVERY: Duration = Duration::from_secs(20);
/// The shortest time between two runs of an `Every` schedule.
const SHORTEST_MINUTES: u32 = 5;
/// Where the answer to a message goes that no window sent: nowhere.
/// (Connections are numbered from 1.)
const NOBODY: Reply = Reply { conn: 0, id: 0, token: 0 };
/// Standing note appended to an automation's prompt when `quiet_if_unchanged` is true.
const QUIET_NOTE: &str = "\n\n[Octet automation: If nothing needs action or attention, end your reply with the single line OCTET_QUIET so this run stays quiet.]";
/// How long an automation's gate command may run before being killed and skipped.
const GATE_TIMEOUT: Duration = Duration::from_secs(60);

/// Whether a completed assistant reply contains a trimmed line equal to
/// `OCTET_QUIET` (case-insensitive).
pub(super) fn has_quiet_sentinel(text: &str) -> bool {
    text.lines().any(|line| line.trim().eq_ignore_ascii_case("OCTET_QUIET"))
}

/// Run an automation's shell gate command in `project_dir` with a scrubbed
/// environment, closed stdin, ignored stdout/stderr, and a hard timeout.
/// Returns `true` only when the command exits with code 0 before `timeout`.
fn run_gate_command(cmd: &str, project_dir: &Path, timeout: Duration) -> bool {
    #[cfg(windows)]
    let mut command = {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut c = std::process::Command::new("cmd");
        c.arg("/C").arg(cmd).creation_flags(CREATE_NO_WINDOW);
        c
    };
    #[cfg(not(windows))]
    let mut command = {
        let mut c = std::process::Command::new("sh");
        c.arg("-c").arg(cmd);
        c
    };
    for name in octet_backend::process::leaked_vars() {
        command.env_remove(name);
    }
    for name in octet_backend::mcp::octets_secrets() {
        command.env_remove(name);
    }
    command
        .current_dir(project_dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let Ok(mut child) = command.spawn() else {
        return false;
    };
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) => {
                if Instant::now() >= deadline {
                    octet_backend::process::kill_tree_now(child.id());
                    let _ = child.kill();
                    let _ = child.wait();
                    return false;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => return false,
        }
    }
}

/// Return IDs of other pinned threads belonging to `automation_id` that should
/// be unpinned when `single_pin` is active for `active_thread`.
fn single_pin_unpin_ids(
    threads: &BTreeMap<String, ThreadSnapshot>,
    automation_id: &str,
    active_thread: &str,
) -> Vec<String> {
    threads
        .iter()
        .filter(|(id, snapshot)| {
            id.as_str() != active_thread
                && snapshot.meta.pinned
                && snapshot.meta.automation.as_deref() == Some(automation_id)
        })
        .map(|(id, _)| id.clone())
        .collect()
}

pub(super) struct Automations {
    list: Vec<Automation>,
    next_check: Instant,
    /// Runs whose project is being looked at right now, by automation id.
    starting: HashSet<String>,
    /// How many seconds a minute of an `Every` schedule lasts. Tests make
    /// it one, so that a run that is due can be watched happening.
    unit_secs: i64,
}

impl Automations {
    pub(super) fn load(store: &Store) -> Self {
        let unit_secs = std::env::var("OCTET_AUTOMATION_UNIT_SECS")
            .ok()
            .and_then(|value| value.parse::<i64>().ok())
            .filter(|secs| *secs >= 1)
            .unwrap_or(60);
        let mut list = store.setting::<Vec<Automation>>(SETTING).unwrap_or_default();
        let now = Utc::now();
        for automation in &mut list {
            if !automation.enabled {
                automation.next_run = None;
            } else if automation.next_run.is_none() {
                automation.next_run =
                    next_after(&automation.schedule, now, automation.last_run, &Local, unit_secs);
            }
        }
        Self { list, next_check: Instant::now(), starting: HashSet::new(), unit_secs }
    }

    /// While this is so, the engine has a reason to stay although nobody is
    /// watching and nothing is working.
    pub(super) fn any_enabled(&self) -> bool {
        self.list.iter().any(|automation| automation.enabled)
    }

    pub(super) fn get(&self, id: &str) -> Option<&Automation> {
        self.list.iter().find(|automation| automation.id == id)
    }

    fn check_every(&self) -> Duration {
        if self.unit_secs < 60 {
            Duration::from_secs(1)
        } else {
            CHECK_EVERY
        }
    }
}

/// The first moment after `from` (and never at or before `last_run`) at which
/// the schedule says to run.
///
/// `Every` counts its minutes from `max(from, last_run)`. `Daily` is the next
/// time the clock in `zone` shows `hour:minute` on one of its days; a time the
/// clock skips that day (when the clocks go forward) becomes the next minute
/// that exists, a time the clock shows twice is taken the first time, and a
/// local `(date, hour, minute)` slot that `last_run` already fired on is
/// skipped so DST fall-back or backward clock steps never double-fire. `Once`
/// returns `Some(at)` only when `at > floor`.
pub(super) fn next_after<Tz: TimeZone>(
    schedule: &Schedule,
    from: DateTime<Utc>,
    last_run: Option<DateTime<Utc>>,
    zone: &Tz,
    unit_secs: i64,
) -> Option<DateTime<Utc>> {
    let floor = match last_run {
        Some(last) if last > from => last,
        _ => from,
    };
    match schedule {
        Schedule::Every { minutes } => {
            floor.checked_add_signed(chrono::Duration::seconds(i64::from(*minutes) * unit_secs))
        }
        Schedule::Daily { hour, minute, days } => {
            let today = floor.with_timezone(zone).date_naive();
            let last_local = last_run.map(|last| last.with_timezone(zone));
            (0..=14).find_map(|ahead| {
                let date = today.checked_add_days(chrono::Days::new(ahead))?;
                let weekday = date.weekday().number_from_monday() as u8;
                if !days.is_empty() && !days.contains(&weekday) {
                    return None;
                }
                if let Some(ref last) = last_local {
                    if last.date_naive() == date
                        && last.hour() == u32::from(*hour)
                        && last.minute() == u32::from(*minute)
                    {
                        return None;
                    }
                }
                let wanted = date.and_hms_opt(u32::from(*hour), u32::from(*minute), 0)?;
                let at = on_the_clock(zone, wanted)?.with_timezone(&Utc);
                (at > floor).then_some(at)
            })
        }
        Schedule::Once { at } => (*at > floor).then_some(*at),
    }
}

/// The moment the clock in `zone` shows `wanted`, or the first minute after
/// it that the clock does show.
fn on_the_clock<Tz: TimeZone>(zone: &Tz, wanted: NaiveDateTime) -> Option<DateTime<Tz>> {
    (0..=180).find_map(|later| match zone.from_local_datetime(&(wanted + chrono::Duration::minutes(later))) {
        LocalResult::Single(at) => Some(at),
        LocalResult::Ambiguous(first, _) => Some(first),
        LocalResult::None => None,
    })
}

/// Refuse a schedule that makes no sense, in a sentence; tidy one that does.
fn check_schedule(schedule: &mut Schedule) -> Result<()> {
    match schedule {
        Schedule::Every { minutes } => {
            if *minutes < SHORTEST_MINUTES {
                bail!("An automation can run every {SHORTEST_MINUTES} minutes at the most.");
            }
        }
        Schedule::Daily { hour, minute, days } => {
            if *hour >= 24 {
                bail!("The hour must be between 0 and 23.");
            }
            if *minute >= 60 {
                bail!("The minute must be between 0 and 59.");
            }
            if days.iter().any(|day| !(1..=7).contains(day)) {
                bail!("The days of the week are numbered 1 (Monday) to 7 (Sunday).");
            }
            days.sort_unstable();
            days.dedup();
        }
        Schedule::Once { .. } => {}
    }
    Ok(())
}

/// Refuse saving an enabled `Once` schedule in the past or present when it is
/// being created, re-enabled, or rescheduled.
fn check_once_future(before: Option<&Automation>, saved: &Automation, now: DateTime<Utc>) -> Result<()> {
    let Schedule::Once { at } = saved.schedule else {
        return Ok(());
    };
    if !saved.enabled {
        return Ok(());
    }
    let newly_scheduled = match before {
        None => true,
        Some(prev) => !prev.enabled || prev.schedule != saved.schedule,
    };
    if newly_scheduled && at <= now {
        bail!("Choose a date and time in the future.");
    }
    Ok(())
}

/// When an automation that was just saved runs next. Nothing while it is
/// switched off. One whose schedule is as it was keeps its time. A new one,
/// one that is switched on again and one whose schedule was changed count
/// from now (never earlier than `last_run`): saving a change never starts a
/// run there and then.
fn next_on_put<Tz: TimeZone>(
    before: Option<&Automation>,
    saved: &Automation,
    now: DateTime<Utc>,
    zone: &Tz,
    unit_secs: i64,
) -> Option<DateTime<Utc>> {
    if !saved.enabled {
        return None;
    }
    match before {
        Some(before) if before.enabled && before.schedule == saved.schedule && before.next_run.is_some() => {
            before.next_run
        }
        _ => next_after(&saved.schedule, now, saved.last_run, zone, unit_secs),
    }
}

/// Advance any due automations at `at`, clamp `Every` schedules if the clock
/// stepped backward while waiting, persist via `persist`, and return the due
/// automations along with whether the list changed. If persisting fails, the
/// list is reverted and no automations are launched.
fn advance_due<Tz: TimeZone, F>(
    list: &mut Vec<Automation>,
    at: DateTime<Utc>,
    zone: &Tz,
    unit_secs: i64,
    persist: F,
) -> Result<(Vec<Automation>, bool)>
where
    F: FnOnce(&[Automation]) -> Result<()>,
{
    let previous = list.clone();
    let mut changed = false;
    let mut due = Vec::new();
    for automation in list.iter_mut() {
        if !automation.enabled {
            continue;
        }
        // If the system clock stepped backward while an `Every` automation was
        // waiting, pull `next_run` back to `(at + interval).max(last_run + interval)`
        // so it recovers instead of stalling for hours, while never firing
        // earlier than `last_run + interval`.
        if let Schedule::Every { minutes } = automation.schedule {
            if let Some(next) = automation.next_run {
                let interval = chrono::Duration::seconds(i64::from(minutes) * unit_secs);
                if let Some(ideal_max) = at.checked_add_signed(interval) {
                    let min_next = automation.last_run.and_then(|last| last.checked_add_signed(interval));
                    let clamped = match min_next {
                        Some(min_n) if min_n > ideal_max => min_n,
                        _ => ideal_max,
                    };
                    if next > clamped {
                        automation.next_run = Some(clamped);
                        changed = true;
                    }
                }
            }
        }
        if automation.next_run.is_some_and(|next| next <= at) {
            // However many times were missed (the engine was not running, the
            // computer slept), it runs once, and the next time is counted from
            // now (or disabled for `Once`).
            automation.last_run = Some(at);
            match automation.schedule {
                Schedule::Once { .. } => {
                    automation.enabled = false;
                    automation.next_run = None;
                }
                _ => {
                    automation.next_run =
                        next_after(&automation.schedule, at, automation.last_run, zone, unit_secs);
                }
            }
            changed = true;
            due.push(automation.clone());
        }
    }
    if !changed {
        return Ok((Vec::new(), false));
    }
    if let Err(err) = persist(list) {
        *list = previous;
        return Err(err);
    }
    Ok((due, true))
}

/// `<name> · 16 Nov 09:00`: what a run's thread is called.
fn run_title<Tz: TimeZone>(name: &str, at: &DateTime<Tz>) -> String
where
    Tz::Offset: std::fmt::Display,
{
    format!("{name} · {}", at.format("%-d %b %H:%M"))
}

impl Engine {
    fn automation(&self, id: &str) -> Result<&Automation> {
        self.automations
            .list
            .iter()
            .find(|automation| automation.id == id)
            .ok_or_else(|| anyhow!("There is no such automation."))
    }

    /// Store the list and tell every window about it.
    fn automations_changed(&mut self) {
        if let Err(err) = self.store.set_setting(SETTING, &self.automations.list) {
            eprintln!("could not save the automations: {err:#}");
        }
        self.broadcast(&Notification::Automations(self.automations.list.clone()));
    }

    /// The thread was deleted: an automation whose last run it was names
    /// no last run any more (its next run makes a thread of its own, as
    /// it always does).
    pub(super) fn automation_thread_deleted(&mut self, thread: &str) {
        let mut changed = false;
        for automation in &mut self.automations.list {
            if automation.last_thread.as_deref() == Some(thread) {
                automation.last_thread = None;
                changed = true;
            }
            if automation.thread_id.as_deref() == Some(thread) {
                automation.thread_id = None;
                changed = true;
            }
        }
        if changed {
            self.automations_changed();
        }
    }

    pub(super) fn has_automations_for_project(&self, project_key: &str) -> bool {
        self.automations
            .list
            .iter()
            .any(|automation| super::project_pages::key(&automation.project_dir) == project_key)
    }

    /// A project's folder moved on disk: update every automation pointing at it.
    pub(super) fn automations_project_relocated(&mut self, from_key: &str, to: &Path) {
        let mut changed = false;
        for automation in &mut self.automations.list {
            if super::project_pages::key(&automation.project_dir) == from_key {
                automation.project_dir = to.to_path_buf();
                changed = true;
            }
        }
        if changed {
            self.automations_changed();
        }
    }

    // ───────────────────────── requests ─────────────────────────

    pub(super) fn automation_list(&self) -> Response {
        Response::Automations(self.automations.list.clone())
    }

    /// Create an automation, or replace the one with the same id.
    pub(super) fn automation_put(&mut self, mut automation: Automation) -> Result<Response> {
        automation.name = automation.name.trim().to_string();
        if automation.name.is_empty() {
            bail!("An automation needs a name.");
        }
        if automation.prompt.trim().is_empty() {
            bail!("An automation needs a message to send.");
        }
        automation.project_dir = existing_dir(&automation.project_dir)?;
        check_schedule(&mut automation.schedule)?;
        if let Some(target) = &automation.target {
            if !is_known(&target.provider) {
                bail!("Octet does not know a provider called `{}`.", target.provider);
            }
            if target.model.trim().is_empty() {
                bail!("Choose a model for the automation, or leave the choice to Octet.");
            }
        }
        if let Some(alias) = &automation.profile {
            automation.profile = Some(self.profile(alias)?.alias.clone());
        }
        automation.effort = automation
            .effort
            .take()
            .map(|effort| effort.trim().to_string())
            .filter(|effort| !effort.is_empty());
        automation.gate_command =
            automation.gate_command.take().map(|cmd| cmd.trim().to_string()).filter(|cmd| !cmd.is_empty());

        automation.id = automation.id.trim().to_string();
        if automation.id.is_empty() {
            automation.id = octet_core::new_id();
        }
        let place = self.automations.list.iter().position(|existing| existing.id == automation.id);
        // When it ran and what came of it is the engine's to say, never a window's.
        let before = place.map(|index| self.automations.list[index].clone());
        automation.last_run = before.as_ref().and_then(|before| before.last_run);
        automation.last_thread = before.as_ref().and_then(|before| before.last_thread.clone());
        automation.last_error = before.as_ref().and_then(|before| before.last_error.clone());
        automation.last_gate_skipped_at = before.as_ref().and_then(|before| before.last_gate_skipped_at);
        automation.thread_id = if automation.reuse_thread {
            before.as_ref().filter(|b| b.reuse_thread).and_then(|b| b.thread_id.clone())
        } else {
            None
        };
        let now = Utc::now();
        check_once_future(before.as_ref(), &automation, now)?;
        automation.next_run =
            next_on_put(before.as_ref(), &automation, now, &Local, self.automations.unit_secs);
        match place {
            Some(index) => self.automations.list[index] = automation,
            None => self.automations.list.push(automation),
        }
        self.automations_changed();
        Ok(self.automation_list())
    }

    pub(super) fn automation_remove(&mut self, id: &str) -> Result<Response> {
        self.automation(id)?;
        self.automations.list.retain(|automation| automation.id != id);
        self.automations_changed();
        Ok(self.automation_list())
    }

    /// Run an automation now. Answered with its thread once the message has
    /// been handed over.
    pub(super) fn automation_run(&mut self, reply: Reply, id: &str) -> Result<Option<Response>> {
        let automation = self.automation(id)?.clone();
        self.start_run(automation, Some(reply));
        Ok(None)
    }

    // ───────────────────────── running ─────────────────────────

    /// Called from the engine's tick: start what is due.
    pub(super) fn check_automations(&mut self) {
        let now = Instant::now();
        // Not before the engine knows which threads are really working.
        if !self.reconciled || now < self.automations.next_check {
            return;
        }
        self.automations.next_check = now + self.automations.check_every();
        let at = Utc::now();
        let unit_secs = self.automations.unit_secs;
        let store = &self.store;
        let (due, changed) = match advance_due(&mut self.automations.list, at, &Local, unit_secs, |list| {
            store.set_setting(SETTING, &list)
        }) {
            Ok(outcome) => outcome,
            Err(err) => {
                eprintln!("[{at}] could not save the automations; skipping due runs: {err:#}");
                return;
            }
        };
        if changed {
            self.broadcast(&Notification::Automations(self.automations.list.clone()));
        }
        if due.is_empty() {
            return;
        }
        for automation in due {
            if automation.reuse_thread {
                if let Some(reused) = automation
                    .thread_id
                    .as_deref()
                    .and_then(|id| self.threads.get(id))
                    .filter(|snapshot| !snapshot.meta.archived)
                {
                    if !self.at_rest(&reused.meta) {
                        if let Some(entry) =
                            self.automations.list.iter_mut().find(|entry| entry.id == automation.id)
                        {
                            entry.last_error = Some(
                                "Skipped this run because the automation's thread was still working.".into(),
                            );
                            self.automations_changed();
                        }
                        eprintln!(
                            "[{}] the automation “{}” was skipped because its reused thread is still working",
                            Utc::now(),
                            automation.name
                        );
                        continue;
                    }
                }
            }
            if self.still_working(&automation) {
                eprintln!(
                    "[{}] the automation “{}” is still working on its last run; this run is skipped",
                    Utc::now(),
                    automation.name
                );
                continue;
            }
            self.start_run(automation, None);
        }
    }

    /// Whether the automation's latest run is still under way.
    fn still_working(&self, automation: &Automation) -> bool {
        if self.automations.starting.contains(&automation.id) {
            return true;
        }
        let thread = automation.last_thread.as_ref().and_then(|id| self.threads.get(id)).or_else(|| {
            automation
                .reuse_thread
                .then(|| automation.thread_id.as_ref().and_then(|id| self.threads.get(id)))
                .flatten()
        });
        let Some(thread) = thread else {
            return false;
        };
        !self.at_rest(&thread.meta)
    }

    /// Record that a scheduled run was skipped at 0 tokens by `gate_command`.
    fn record_gate_skip(&mut self, automation_id: &str) {
        if let Some(entry) = self.automations.list.iter_mut().find(|entry| entry.id == automation_id) {
            let now = Utc::now();
            let skipped_at = match entry.last_run {
                Some(last_run) if now <= last_run => last_run + chrono::Duration::milliseconds(1),
                _ => now,
            };
            entry.last_gate_skipped_at = Some(skipped_at);
            entry.last_error = None;
            self.automations_changed();
        }
    }

    /// Pin `active_thread` and unpin any prior threads of `automation_id`.
    fn apply_single_pin(&mut self, automation_id: &str, active_thread: &str) {
        let to_unpin = single_pin_unpin_ids(&self.threads, automation_id, active_thread);
        for other in to_unpin {
            if let Some(snapshot) = self.threads.get_mut(&other) {
                snapshot.meta.pinned = false;
            }
            self.saved(&other);
        }
        if let Some(snapshot) = self.threads.get_mut(active_thread) {
            if !snapshot.meta.pinned {
                snapshot.meta.pinned = true;
                self.saved(active_thread);
            }
        }
    }

    /// Start a run: run the optional gate command (for scheduled runs only),
    /// then decide where it works (which means a look at the project, off this
    /// loop), then make its thread and send the message. `reply` is the window
    /// that asked for it; a run that was due has none.
    fn start_run(&mut self, automation: Automation, reply: Option<Reply>) {
        self.automations.starting.insert(automation.id.clone());
        if reply.is_none() {
            if let Some(gate) = automation
                .gate_command
                .as_deref()
                .map(str::trim)
                .filter(|cmd| !cmd.is_empty())
                .map(str::to_string)
            {
                let project_dir = automation.project_dir.clone();
                self.off_loop(
                    move || Ok(run_gate_command(&gate, &project_dir, GATE_TIMEOUT)),
                    move |engine, passed| {
                        if matches!(passed, Ok(true)) {
                            engine.start_run_after_gate(automation, None);
                        } else {
                            engine.automations.starting.remove(&automation.id);
                            engine.record_gate_skip(&automation.id);
                        }
                    },
                );
                return;
            }
        }
        self.start_run_after_gate(automation, reply);
    }

    fn start_run_after_gate(&mut self, automation: Automation, reply: Option<Reply>) {
        let wanted = automation.isolation;
        let project_dir = automation.project_dir.clone();
        let existing_isolation = if automation.reuse_thread {
            automation
                .thread_id
                .as_deref()
                .and_then(|id| self.threads.get(id))
                .filter(|snapshot| !snapshot.meta.archived)
                .map(|snapshot| snapshot.meta.isolation)
        } else {
            None
        };
        let finish = move |engine: &mut Engine, isolation: Result<Isolation>| {
            engine.automations.starting.remove(&automation.id);
            // Set when the run got a thread that says why it did not start
            // (and the alert that goes with it).
            let mut told = false;
            let started = isolation.and_then(|isolation| engine.launch(&automation, isolation, &mut told));
            match (reply, started) {
                (Some(reply), started) => engine.answer(reply, started.map(Response::Thread)),
                (None, Ok(_)) => {}
                (None, Err(_)) if told => {}
                (None, Err(err)) => {
                    eprintln!(
                        "[{}] the automation “{}” could not start: {err:#}",
                        Utc::now(),
                        automation.name
                    );
                    engine.alert_kind(
                        None,
                        octet_core::proto::AlertKind::Failed,
                        &format!("Could not start: {}", automation.name),
                        &format!("{err:#}"),
                    );
                }
            }
        };
        if wanted == Isolation::Folder {
            return finish(self, Ok(Isolation::Folder));
        }
        // Reusing an existing non-archived thread keeps its existing workspace/isolation.
        if let Some(existing_isolation) = existing_isolation {
            return finish(self, Ok(existing_isolation));
        }
        // Work nobody watches should not be done in the folder the user is
        // working in when that can be avoided: a project that can be copied
        // is, unless the automation says otherwise.
        self.off_loop(
            move || Ok(workspace::can_copy(&project_dir).map(|_| ())),
            move |engine, looked| {
                let isolation = match looked {
                    Ok(Ok(())) => Ok(Isolation::Copy),
                    Ok(Err(err)) if wanted == Isolation::Copy => Err(err),
                    Ok(Err(_)) => Ok(Isolation::Folder),
                    Err(err) => Err(err),
                };
                finish(engine, isolation)
            },
        );
    }

    /// Make the thread of a run and send it the automation's message, just
    /// as a window would. A run that gets a thread but cannot start says
    /// why in that thread (`told` is then set).
    fn launch(
        &mut self,
        automation: &Automation,
        isolation: Isolation,
        told: &mut bool,
    ) -> Result<ThreadSnapshot> {
        self.refuse_while_removing(&automation.project_dir)?;
        self.refuse_run_while_merging(&automation.project_dir)?;
        let project_dir = existing_dir(&automation.project_dir)?;
        // A profile when the automation names one; one model when it names
        // that; else whatever new threads start on.
        let profile = match (&automation.profile, &automation.target) {
            (Some(alias), _) => Some(self.profile(alias)?.clone()),
            (None, Some(_)) => None,
            (None, None) => self.last_profile().and_then(|alias| self.profile(&alias).ok().cloned()),
        };
        // Whether there is an account to work with is found out when the
        // message is handed over, so that the thread can say what is missing.
        let (target, account) = match &profile {
            Some(profile) => match self.profile_start(&profile.alias) {
                Ok(start) => (start.target, Some(start.account)),
                Err(_) => (profile.rows.first().cloned().unwrap_or_else(|| self.default_target()), None),
            },
            None => {
                let mut target = automation.target.clone().unwrap_or_else(|| self.default_target());
                if automation.follow_model && automation.target.is_some() {
                    let catalog = self.provider_catalog(&target.provider);
                    target.model = octet_routing::resolve::follow_model_family(&target.model, &catalog);
                }
                let account = self.usable_account(&target.provider);
                (target, account)
            }
        };
        let catalogs = [self.provider_catalog(&target.provider)];
        let target = octet_routing::resolve::with_effort(target, &catalogs, automation.effort.as_deref());
        let profile = profile.map(|profile| profile.alias);
        let now = Utc::now();

        // Reuse the same thread when requested and it still exists and is not archived.
        let reused_id = if automation.reuse_thread {
            automation
                .thread_id
                .as_deref()
                .and_then(|id| self.threads.get(id))
                .filter(|snapshot| !snapshot.meta.archived)
                .map(|snapshot| snapshot.meta.id.clone())
        } else {
            None
        };

        let id = if let Some(id) = reused_id {
            let meta = self.thread(&id)?.meta.clone();
            if !self.at_rest(&meta) {
                if let Some(entry) = self.automations.list.iter_mut().find(|entry| entry.id == automation.id)
                {
                    entry.last_error =
                        Some("Skipped this run because the automation's thread was still working.".into());
                    self.automations_changed();
                }
                bail!("Skipped this run because the automation's thread was still working.");
            }
            if self.has_history(&id) {
                self.thread_mut(&id)?.meta.backend_sessions.clear();
                self.saved(&id);
                self.command_runner(&id, RunnerCommand::Clear, true)?;
            }
            {
                let snapshot = self.thread_mut(&id)?;
                snapshot.meta.target = target;
                snapshot.meta.account = account;
                snapshot.meta.profile = profile;
                snapshot.meta.permission = automation.permission.unwrap_or_default();
                snapshot.meta.unread = false;
                snapshot.meta.updated_at = now;
            }
            self.settings_changed(&id);
            id
        } else {
            let title = if automation.reuse_thread {
                automation.name.clone()
            } else {
                run_title(&automation.name, &now.with_timezone(&Local))
            };
            let meta = ThreadMeta {
                id: octet_core::new_id(),
                title,
                project_dir,
                target,
                account,
                permission: automation.permission.unwrap_or_default(),
                status: ThreadStatus::Idle,
                backend_sessions: BTreeMap::new(),
                archived: false,
                parent: None,
                profile,
                agent: None,
                read_only: false,
                isolation,
                workspace: None,
                pinned: automation.single_pin,
                automation: Some(automation.id.clone()),
                unread: false,
                created_at: now,
                updated_at: now,
                carried_on: 0,
                waiting: None,
                title_auto: false,
                no_project: false,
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
            self.threads.insert(
                id.clone(),
                ThreadSnapshot { meta, queue: Vec::new(), usage: None, queue_held: false, draft: None },
            );
            self.saved(&id);
            id
        };
        if automation.single_pin {
            self.apply_single_pin(&automation.id, &id);
        }
        if let Some(entry) = self.automations.list.iter_mut().find(|entry| entry.id == automation.id) {
            entry.last_run = Some(now);
            entry.last_thread = Some(id.clone());
            entry.last_error = None;
            if entry.reuse_thread {
                entry.thread_id = Some(id.clone());
            }
            self.automations_changed();
        }
        let prompt = if automation.quiet_if_unchanged {
            format!("{}{QUIET_NOTE}", automation.prompt)
        } else {
            automation.prompt.clone()
        };
        let message = Request::Send {
            thread: id.clone(),
            text: prompt,
            attachments: Vec::new(),
            wait_for_helpers: false,
            from_thread: None,
            from_title: None,
        };
        if let Err(err) = self.message(NOBODY, id.clone(), message) {
            self.run_failed(&id, &format!("{err:#}"));
            *told = true;
            return Err(err);
        }
        Ok(self.thread(&id)?.clone())
    }

    /// A message that no window sent (an automation's) could not be handed
    /// over after all: its thread's folder could not be made ready.
    pub(super) fn unanswered(&mut self, reply: Reply, thread: &str, err: &anyhow::Error) {
        if reply.conn == NOBODY.conn {
            self.run_failed(thread, &format!("{err:#}"));
        }
    }

    /// A run has a thread but could not start. The thread says why when it
    /// is opened, is marked as failed and as not looked at, and an alert is
    /// raised.
    fn run_failed(&mut self, thread: &str, reason: &str) {
        let Some(meta) = self.threads.get(thread).map(|snapshot| snapshot.meta.clone()) else { return };
        let name = meta
            .automation
            .as_deref()
            .and_then(|id| self.automation(id).ok())
            .map_or_else(|| meta.title.clone(), |automation| automation.name.clone());
        eprintln!("[{}] the automation “{name}” could not start: {reason}", Utc::now());
        let error = EventKind::Error { message: reason.to_string(), kind: ErrorKind::Other, lasting: false };
        // A thread's log belongs to its worker. None was started for this
        // thread, so the engine writes the reason down itself (as it writes
        // the log of a fork or of a chat that was brought in).
        let written = if self.runners.contains_key(thread) {
            None
        } else {
            eventlog::EventLog::open(&self.paths.events_file(thread))
                .and_then(|mut log| log.append(error.clone()))
                .map_err(|err| eprintln!("could not write to the log of thread {thread}: {err}"))
                .ok()
        };
        if let Some(snapshot) = self.threads.get_mut(thread) {
            snapshot.meta.status = ThreadStatus::Error;
            snapshot.meta.updated_at = Utc::now();
        }
        self.ended_unwatched(thread);
        self.saved(thread);
        self.forward_event(thread, written.unwrap_or_else(|| Event::ephemeral(error)));
        self.alert_kind(
            Some(thread),
            octet_core::proto::AlertKind::Failed,
            &format!("Could not start: {name}"),
            reason,
        );
    }

    // ───────────────────────── the unread mark ─────────────────────────

    /// A thread's turn ended, or it started waiting for an answer. When no
    /// window has the thread open, it goes on the list of things to look
    /// at. True when it is the thread of an automation that nobody is
    /// watching.
    pub(super) fn ended_unwatched(&mut self, thread: &str) -> bool {
        if self.uis.values().any(|ui| ui.subscriptions.contains(thread)) {
            return false;
        }
        let Some(snapshot) = self.threads.get_mut(thread) else { return false };
        // A sub-agent reports to the thread that started it, not to the user.
        // Side questions are ephemeral helpers beside a thread and are never marked unread.
        if snapshot.meta.parent.is_some() || snapshot.meta.side_of.is_some() {
            return false;
        }
        let automation = snapshot.meta.automation.is_some();
        if !snapshot.meta.unread {
            snapshot.meta.unread = true;
            self.saved(thread);
        }
        automation
    }

    /// A window opened the thread: it has been looked at.
    pub(super) fn looked_at(&mut self, thread: &str) {
        let _ = self.mark_read(thread, false);
    }

    pub(super) fn mark_read(&mut self, thread: &str, unread: bool) -> Result<Response> {
        let meta = &mut self.thread_mut(thread)?.meta;
        if meta.unread != unread {
            meta.unread = unread;
            self.saved(thread);
        }
        Ok(Response::Ok)
    }

    // ───────────────────────── starting with the computer ─────────────────────────

    /// The switch for starting with the computer was flipped: register (or
    /// take back) the start-up entry first, off this loop, and change the
    /// settings only when that worked.
    /// Change the switches that are also registered with the system:
    /// starting with the computer, and staying on. The system is asked
    /// off this loop; the settings change once it has agreed.
    pub(super) fn set_with_the_system(
        &mut self,
        reply: Reply,
        settings: Settings,
    ) -> Result<Option<Response>> {
        let paths = self.paths.clone();
        let changed = |new: bool, old: bool| (new != old).then_some(new);
        let start = changed(settings.start_with_computer, self.settings.start_with_computer);
        let stay = changed(settings.stay_on, self.settings.stay_on);
        let switched = |on: bool| if on { "switch on" } else { "switch off" };
        self.later(
            reply,
            move || {
                if let Some(on) = start {
                    crate::autostart::set(&paths, on).map_err(|err| {
                        eprintln!("[{}] could not change the start-up entry: {err:#}", Utc::now());
                        anyhow!("Octet could not {} starting with the computer: {err:#}", switched(on))
                    })?;
                }
                let Some(on) = stay else { return Ok(Vec::new()) };
                let registered = crate::stayon::set(&paths, on).map_err(|err| {
                    eprintln!("[{}] could not change the service that keeps Octet on: {err:#}", Utc::now());
                    anyhow!("Octet could not {} staying on: {err:#}", switched(on))
                })?;
                Ok(registered.notes)
            },
            move |engine, notes| {
                let notes = notes?;
                let response = engine.set_settings(settings)?;
                // What the system would not do is said before the answer,
                // so that whoever asked has it when the answer arrives.
                for text in notes {
                    eprintln!("[{}] {text}", Utc::now());
                    engine.broadcast(&Notification::Alert {
                        id: Some(uuid::Uuid::new_v4().to_string()),
                        thread: None,
                        kind: None,
                        quiet_phone: false,
                        title: "Staying on".into(),
                        text,
                    });
                }
                Ok(response)
            },
        );
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use chrono::{FixedOffset, NaiveDate};

    use super::*;

    fn utc(text: &str) -> DateTime<Utc> {
        text.parse().unwrap()
    }

    /// Two hours ahead of UTC, all year.
    fn zone() -> FixedOffset {
        FixedOffset::east_opt(2 * 3600).unwrap()
    }

    fn daily(hour: u8, minute: u8, days: &[u8]) -> Schedule {
        Schedule::Daily { hour, minute, days: days.to_vec() }
    }

    fn make_automation(schedule: Schedule, enabled: bool) -> Automation {
        Automation {
            id: "a1".into(),
            name: "Tidy".into(),
            prompt: "Tidy up".into(),
            project_dir: "/work/app".into(),
            target: None,
            profile: None,
            permission: None,
            isolation: Isolation::Auto,
            schedule,
            enabled,
            last_run: None,
            last_thread: None,
            next_run: None,
            reuse_thread: false,
            thread_id: None,
            effort: None,
            last_error: None,
            gate_command: None,
            quiet_if_unchanged: false,
            single_pin: false,
            follow_model: false,
            last_gate_skipped_at: None,
        }
    }

    /// Deterministic synthetic DST time zone modeled after US Eastern in 2026:
    /// - Standard time (EST): UTC-5
    /// - Daylight time (EDT): UTC-4
    /// - Spring forward on 2026-03-08: 02:00..03:00 local does not exist
    ///   (06:59Z = 01:59 EST, 07:00Z = 03:00 EDT).
    /// - Fall back on 2026-11-01: 01:00..02:00 local happens twice
    ///   (05:00Z..06:00Z = 01:00..02:00 EDT, 06:00Z..07:00Z = 01:00..02:00 EST).
    #[derive(Clone, Copy, Debug)]
    struct DstZone;

    impl DstZone {
        fn est() -> FixedOffset {
            FixedOffset::west_opt(5 * 3600).unwrap()
        }

        fn edt() -> FixedOffset {
            FixedOffset::west_opt(4 * 3600).unwrap()
        }

        fn spring_utc() -> NaiveDateTime {
            NaiveDate::from_ymd_opt(2026, 3, 8).unwrap().and_hms_opt(7, 0, 0).unwrap()
        }

        fn fall_utc() -> NaiveDateTime {
            NaiveDate::from_ymd_opt(2026, 11, 1).unwrap().and_hms_opt(6, 0, 0).unwrap()
        }
    }

    impl TimeZone for DstZone {
        type Offset = FixedOffset;

        fn from_offset(_offset: &Self::Offset) -> Self {
            DstZone
        }

        fn offset_from_local_date(&self, local: &NaiveDate) -> LocalResult<Self::Offset> {
            let dt = local.and_hms_opt(12, 0, 0).unwrap();
            self.offset_from_local_datetime(&dt)
        }

        fn offset_from_local_datetime(&self, local: &NaiveDateTime) -> LocalResult<Self::Offset> {
            let spring_start = NaiveDate::from_ymd_opt(2026, 3, 8).unwrap().and_hms_opt(2, 0, 0).unwrap();
            let spring_end = NaiveDate::from_ymd_opt(2026, 3, 8).unwrap().and_hms_opt(3, 0, 0).unwrap();
            let fall_start = NaiveDate::from_ymd_opt(2026, 11, 1).unwrap().and_hms_opt(1, 0, 0).unwrap();
            let fall_end = NaiveDate::from_ymd_opt(2026, 11, 1).unwrap().and_hms_opt(2, 0, 0).unwrap();
            if *local >= spring_start && *local < spring_end {
                LocalResult::None
            } else if *local >= fall_start && *local < fall_end {
                LocalResult::Ambiguous(Self::edt(), Self::est())
            } else if *local >= spring_end && *local < fall_start {
                LocalResult::Single(Self::edt())
            } else {
                LocalResult::Single(Self::est())
            }
        }

        fn offset_from_utc_date(&self, utc: &NaiveDate) -> Self::Offset {
            self.offset_from_utc_datetime(&utc.and_hms_opt(12, 0, 0).unwrap())
        }

        fn offset_from_utc_datetime(&self, utc: &NaiveDateTime) -> Self::Offset {
            if *utc >= Self::spring_utc() && *utc < Self::fall_utc() {
                Self::edt()
            } else {
                Self::est()
            }
        }
    }

    #[test]
    fn every_counts_its_minutes_from_the_last_run() {
        let every = Schedule::Every { minutes: 30 };
        let from = utc("2026-11-16T09:00:00Z");
        assert_eq!(next_after(&every, from, None, &zone(), 60), Some(utc("2026-11-16T09:30:00Z")));
        // Tests shorten the minute.
        assert_eq!(next_after(&every, from, None, &zone(), 1), Some(utc("2026-11-16T09:00:30Z")));
        let daily_ish = Schedule::Every { minutes: 24 * 60 };
        assert_eq!(next_after(&daily_ish, from, None, &zone(), 60), Some(utc("2026-11-17T09:00:00Z")));
    }

    #[test]
    fn daily_is_later_today_or_else_tomorrow_by_the_local_clock() {
        // 2026-11-16 is a Monday. 09:00 on the clock is 07:00 UTC here.
        let nine = daily(9, 0, &[]);
        let before = utc("2026-11-16T06:59:00Z");
        assert_eq!(next_after(&nine, before, None, &zone(), 60), Some(utc("2026-11-16T07:00:00Z")));
        // At the time itself, and after it, the next one is tomorrow's.
        let at = utc("2026-11-16T07:00:00Z");
        assert_eq!(next_after(&nine, at, None, &zone(), 60), Some(utc("2026-11-17T07:00:00Z")));
        let after = utc("2026-11-16T07:00:01Z");
        assert_eq!(next_after(&nine, after, None, &zone(), 60), Some(utc("2026-11-17T07:00:00Z")));
        // The local day counts, not the UTC one: 23:30 UTC on Monday is
        // already Tuesday here, and Tuesday's 00:30 has passed.
        let late = utc("2026-11-16T23:30:00Z");
        assert_eq!(
            next_after(&daily(0, 30, &[]), late, None, &zone(), 60),
            Some(utc("2026-11-17T22:30:00Z"))
        );
        assert_eq!(next_after(&daily(2, 0, &[]), late, None, &zone(), 60), Some(utc("2026-11-17T00:00:00Z")));
    }

    #[test]
    fn daily_keeps_to_its_days_of_the_week() {
        let monday_morning = utc("2026-11-16T05:00:00Z");
        // Weekdays only, asked on Friday after the time: Monday.
        let weekdays = daily(9, 0, &[1, 2, 3, 4, 5]);
        let friday_noon = utc("2026-11-20T10:00:00Z");
        assert_eq!(next_after(&weekdays, friday_noon, None, &zone(), 60), Some(utc("2026-11-23T07:00:00Z")));
        assert_eq!(
            next_after(&weekdays, monday_morning, None, &zone(), 60),
            Some(utc("2026-11-16T07:00:00Z"))
        );
        // Only on Sundays (7).
        let sundays = daily(18, 15, &[7]);
        assert_eq!(
            next_after(&sundays, monday_morning, None, &zone(), 60),
            Some(utc("2026-11-22T16:15:00Z"))
        );
        // Only on Mondays, asked on Monday after the time: a week later.
        let mondays = daily(6, 0, &[1]);
        assert_eq!(
            next_after(&mondays, monday_morning, None, &zone(), 60),
            Some(utc("2026-11-23T04:00:00Z"))
        );
    }

    #[test]
    fn daily_goes_across_the_end_of_a_month_and_of_a_year() {
        let nine = daily(9, 0, &[]);
        assert_eq!(
            next_after(&nine, utc("2026-11-30T12:00:00Z"), None, &zone(), 60),
            Some(utc("2026-12-01T07:00:00Z"))
        );
        assert_eq!(
            next_after(&nine, utc("2026-12-31T12:00:00Z"), None, &zone(), 60),
            Some(utc("2027-01-01T07:00:00Z"))
        );
        // The 28th of February in a year without a 29th, on Saturdays only.
        assert_eq!(
            next_after(&daily(9, 0, &[6]), utc("2027-02-27T12:00:00Z"), None, &zone(), 60),
            Some(utc("2027-03-06T07:00:00Z"))
        );
    }

    #[test]
    fn schedules_that_make_no_sense_are_refused_in_a_sentence() {
        let refused = |mut schedule: Schedule| check_schedule(&mut schedule).unwrap_err().to_string();
        assert!(refused(Schedule::Every { minutes: 4 }).contains("every 5 minutes"));
        assert!(refused(daily(24, 0, &[])).contains("hour"));
        assert!(refused(daily(9, 60, &[])).contains("minute"));
        assert!(refused(daily(9, 0, &[0])).contains("1 (Monday) to 7 (Sunday)"));
        assert!(refused(daily(9, 0, &[8])).contains("1 (Monday) to 7 (Sunday)"));
        assert!(check_schedule(&mut Schedule::Every { minutes: 5 }).is_ok());
        // Days are kept in order, each once.
        let mut tidy = daily(23, 59, &[5, 1, 5]);
        check_schedule(&mut tidy).unwrap();
        assert_eq!(tidy, daily(23, 59, &[1, 5]));
    }

    #[test]
    fn saving_a_changed_schedule_counts_from_now() {
        let now = utc("2026-11-16T09:00:00Z");
        let automation = |minutes, enabled| {
            let mut a = make_automation(Schedule::Every { minutes }, enabled);
            a.last_run = Some(utc("2026-11-16T08:10:00Z"));
            a
        };
        let next =
            |before: Option<&Automation>, saved: &Automation| next_on_put(before, saved, now, &zone(), 60);
        // It last ran 50 minutes ago and runs every hour: ten minutes to go.
        let mut hourly = automation(60, true);
        hourly.next_run = Some(utc("2026-11-16T09:10:00Z"));
        // Changed to every 30 minutes: 30 minutes from now, not 20 minutes
        // ago (which would start a run at once).
        let half_hourly = automation(30, true);
        assert_eq!(next(Some(&hourly), &half_hourly), Some(utc("2026-11-16T09:30:00Z")));
        // Saved with the schedule as it was (a new name, say): no change.
        assert_eq!(next(Some(&hourly), &hourly), hourly.next_run);
        // Switched off: nothing; switched on again, or new: from now.
        assert_eq!(next(Some(&hourly), &automation(60, false)), None);
        assert_eq!(next(Some(&automation(60, false)), &hourly), Some(utc("2026-11-16T10:00:00Z")));
        assert_eq!(next(None, &hourly), Some(utc("2026-11-16T10:00:00Z")));
    }

    #[test]
    fn a_run_is_named_after_its_automation_and_the_local_time() {
        let at = utc("2026-11-16T07:00:00Z").with_timezone(&zone());
        assert_eq!(run_title("Morning summary", &at), "Morning summary · 16 Nov 09:00");
        let early = utc("2026-03-04T22:05:00Z").with_timezone(&zone());
        assert_eq!(run_title("Tidy", &early), "Tidy · 5 Mar 00:05");
    }

    #[test]
    fn dst_spring_forward_advances_to_first_existing_minute_and_fires_once() {
        // On 2026-03-08 in DstZone, 02:30 does not exist; 03:00 EDT = 07:00Z is first valid minute.
        let sched = daily(2, 30, &[]);
        let before = utc("2026-03-08T06:00:00Z"); // 01:00 EST
        assert_eq!(next_after(&sched, before, None, &DstZone, 60), Some(utc("2026-03-08T07:00:00Z")));
        // Once it fires at 07:00Z (03:00 EDT), the next run is 2026-03-09 02:30 EDT = 06:30Z.
        assert_eq!(
            next_after(&sched, utc("2026-03-08T07:00:00Z"), Some(utc("2026-03-08T07:00:00Z")), &DstZone, 60),
            Some(utc("2026-03-09T06:30:00Z"))
        );
    }

    #[test]
    fn dst_fall_back_ambiguous_hour_fires_once_even_after_edit_or_reenable() {
        // On 2026-11-01 in DstZone, 01:30 occurs at 05:30Z (EDT) and 06:30Z (EST).
        let sched = daily(1, 30, &[]);
        // Before the first 01:30: schedules the first 01:30 (05:30Z).
        assert_eq!(
            next_after(&sched, utc("2026-11-01T05:00:00Z"), None, &DstZone, 60),
            Some(utc("2026-11-01T05:30:00Z"))
        );
        // After firing at the first 01:30 (05:30Z): advances to NEXT day (2026-11-02 01:30 EST = 06:30Z).
        let fired = utc("2026-11-01T05:30:00Z");
        assert_eq!(next_after(&sched, fired, Some(fired), &DstZone, 60), Some(utc("2026-11-02T06:30:00Z")));
        // Re-enabled or edited right after fall-back (at 06:15Z = second 01:15 EST, before second 01:30):
        // must STILL skip today and schedule 2026-11-02 01:30 EST!
        let mut disabled = make_automation(sched.clone(), false);
        disabled.last_run = Some(fired);
        let mut reenabled = make_automation(sched, true);
        reenabled.last_run = Some(fired);
        assert_eq!(
            next_on_put(Some(&disabled), &reenabled, utc("2026-11-01T06:15:00Z"), &DstZone, 60),
            Some(utc("2026-11-02T06:30:00Z"))
        );
    }

    #[test]
    fn backward_clock_step_never_double_fires_and_every_recovers_without_stalling() {
        // Daily 09:00 (+02:00 = 07:00Z) already ran at 07:00Z; clock steps back to 06:30Z (08:30 local).
        let nine = daily(9, 0, &[]);
        let ran = utc("2026-11-16T07:00:00Z");
        let stepped_back = utc("2026-11-16T06:30:00Z");
        assert_eq!(
            next_after(&nine, stepped_back, Some(ran), &zone(), 60),
            Some(utc("2026-11-17T07:00:00Z"))
        );

        // Every 30m: clock stepped backward before last_run -> never schedules earlier than last_run + 30m.
        let every = Schedule::Every { minutes: 30 };
        assert_eq!(
            next_after(&every, utc("2026-11-16T06:30:00Z"), Some(utc("2026-11-16T07:00:00Z")), &zone(), 60),
            Some(utc("2026-11-16T07:30:00Z"))
        );

        // Every 30m waiting for 12:30Z (last_run = 10:00Z); clock steps back to 10:05Z ->
        // advance_due clamps next_run to 10:35Z so it recovers instead of stalling for hours!
        let mut stalled = make_automation(Schedule::Every { minutes: 30 }, true);
        stalled.last_run = Some(utc("2026-11-16T10:00:00Z"));
        stalled.next_run = Some(utc("2026-11-16T12:30:00Z"));
        let mut list = vec![stalled];
        let (due, changed) =
            advance_due(&mut list, utc("2026-11-16T10:05:00Z"), &zone(), 60, |_| Ok(())).unwrap();
        assert!(due.is_empty());
        assert!(changed);
        assert_eq!(list[0].next_run, Some(utc("2026-11-16T10:35:00Z")));

        // Every 30m where last_run = 12:00Z and next_run = 12:30Z; clock steps back to 10:05Z ->
        // must NOT clamp below last_run + 30m (stays 12:30Z).
        let mut recent = make_automation(Schedule::Every { minutes: 30 }, true);
        recent.last_run = Some(utc("2026-11-16T12:00:00Z"));
        recent.next_run = Some(utc("2026-11-16T12:30:00Z"));
        let mut list2 = vec![recent];
        let (due2, changed2) =
            advance_due(&mut list2, utc("2026-11-16T10:05:00Z"), &zone(), 60, |_| Ok(())).unwrap();
        assert!(due2.is_empty());
        assert!(!changed2);
        assert_eq!(list2[0].next_run, Some(utc("2026-11-16T12:30:00Z")));
    }

    #[test]
    fn failed_persist_before_launch_aborts_and_reverts() {
        let mut item = make_automation(Schedule::Every { minutes: 30 }, true);
        let original_next = utc("2026-11-16T09:00:00Z");
        item.next_run = Some(original_next);
        let mut list = vec![item];
        let result = advance_due(&mut list, utc("2026-11-16T09:00:01Z"), &zone(), 60, |_| {
            bail!("disk full");
        });
        assert!(result.is_err());
        // State is reverted and nothing is returned to launch.
        assert_eq!(list[0].next_run, Some(original_next));
        assert_eq!(list[0].last_run, None);
    }

    #[test]
    fn once_schedule_runs_once_disables_and_rejects_past_on_create() {
        let now = utc("2026-11-16T09:00:00Z");
        let past = utc("2026-11-16T08:59:00Z");
        let future = utc("2026-11-16T10:00:00Z");

        // Past or present rejected on new enabled creation.
        let past_auto = make_automation(Schedule::Once { at: past }, true);
        assert!(check_once_future(None, &past_auto, now).unwrap_err().to_string().contains("in the future"));
        let now_auto = make_automation(Schedule::Once { at: now }, true);
        assert!(check_once_future(None, &now_auto, now).unwrap_err().to_string().contains("in the future"));
        // Disabled past Once is allowed.
        let disabled_past = make_automation(Schedule::Once { at: past }, false);
        assert!(check_once_future(None, &disabled_past, now).is_ok());

        // Future Once schedules at `future`, then disables after firing.
        let mut future_auto = make_automation(Schedule::Once { at: future }, true);
        assert!(check_once_future(None, &future_auto, now).is_ok());
        assert_eq!(next_after(&future_auto.schedule, now, None, &zone(), 60), Some(future));
        future_auto.next_run = Some(future);
        let mut list = vec![future_auto];
        let (due, changed) = advance_due(&mut list, future, &zone(), 60, |_| Ok(())).unwrap();
        assert_eq!(due.len(), 1);
        assert!(changed);
        assert!(!list[0].enabled);
        assert_eq!(list[0].next_run, None);
        assert_eq!(list[0].last_run, Some(future));
        // Once it has run, next_after returns None even if the clock steps back before `future`.
        assert_eq!(next_after(&list[0].schedule, now, list[0].last_run, &zone(), 60), None);

        // Re-enabling a spent Once with its old date is refused.
        let spent = list[0].clone();
        let mut reenabled_old = spent.clone();
        reenabled_old.enabled = true;
        let later = utc("2026-11-16T11:00:00Z");
        assert!(check_once_future(Some(&spent), &reenabled_old, later)
            .unwrap_err()
            .to_string()
            .contains("Choose a date and time in the future."));

        // Rescheduling a spent Once to a new future date and enabling it schedules Some(new_future).
        let new_future = utc("2026-11-17T10:00:00Z");
        let mut rescheduled = spent.clone();
        rescheduled.enabled = true;
        rescheduled.schedule = Schedule::Once { at: new_future };
        assert!(check_once_future(Some(&spent), &rescheduled, later).is_ok());
        assert_eq!(next_on_put(Some(&spent), &rescheduled, later, &zone(), 60), Some(new_future));
    }

    #[test]
    fn gate_command_exit_zero_allows_and_nonzero_skips() {
        let dir = std::env::temp_dir();
        assert!(run_gate_command("exit 0", &dir, Duration::from_secs(5)));
        assert!(!run_gate_command("exit 1", &dir, Duration::from_secs(5)));
        assert!(has_quiet_sentinel("All good.\n  octet_quiet  \n"));
        assert!(has_quiet_sentinel("OCTET_QUIET"));
        assert!(!has_quiet_sentinel("Not quiet: OCTET_QUIET inline"));

        // Verify Octet's own secrets (`OCTET_TOKEN`, `OCTET_API_KEY_*`) are stripped.
        let prev_token = std::env::var_os("OCTET_TOKEN");
        let prev_key = std::env::var_os("OCTET_API_KEY_TEST");
        std::env::set_var("OCTET_TOKEN", "top-secret-token");
        std::env::set_var("OCTET_API_KEY_TEST", "top-secret-key");
        #[cfg(windows)]
        let check_stripped =
            "if defined OCTET_TOKEN (exit 1) else if defined OCTET_API_KEY_TEST (exit 1) else (exit 0)";
        #[cfg(not(windows))]
        let check_stripped = "test -z \"${OCTET_TOKEN:-}${OCTET_API_KEY_TEST:-}\"";
        let stripped = run_gate_command(check_stripped, &dir, Duration::from_secs(5));
        match prev_token {
            Some(val) => std::env::set_var("OCTET_TOKEN", val),
            None => std::env::remove_var("OCTET_TOKEN"),
        }
        match prev_key {
            Some(val) => std::env::set_var("OCTET_API_KEY_TEST", val),
            None => std::env::remove_var("OCTET_API_KEY_TEST"),
        }
        assert!(stripped, "OCTET_TOKEN and OCTET_API_KEY_TEST must be stripped from gate subprocess");
    }

    #[tokio::test]
    async fn gate_skip_stamps_last_gate_skipped_at_without_creating_thread() {
        let home = std::env::temp_dir().join(format!("octet-auto-gate-{}", octet_core::new_id()));
        let project = home.join("proj");
        std::fs::create_dir_all(&project).unwrap();
        let paths = Paths::at(home.clone());
        paths.ensure().unwrap();
        let (inbox, mut rx) = mpsc::unbounded_channel();
        let mut engine = Engine::load(paths, inbox).unwrap();

        let mut auto = make_automation(Schedule::Every { minutes: 30 }, true);
        auto.id = String::new();
        auto.project_dir = project;
        auto.gate_command = Some("exit 1".into());
        let Response::Automations(list) = engine.automation_put(auto).unwrap() else {
            panic!("expected Automations response");
        };
        let saved = list[0].clone();

        engine.start_run(saved.clone(), None);
        // Drain the off-loop callback posted to inbox.
        let done = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.unwrap().unwrap();
        if let Msg::Then(apply) = done {
            apply(&mut engine);
        } else {
            panic!("expected Msg::Then callback from gate check");
        }

        assert!(engine.threads.is_empty(), "gate skip must not create a thread");
        let updated = engine.automations.get(&saved.id).unwrap();
        assert!(updated.last_gate_skipped_at.is_some());
        assert_eq!(updated.last_error, None);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[tokio::test]
    async fn single_pin_pins_latest_and_unpins_prior_threads_of_same_automation() {
        let home = std::env::temp_dir().join(format!("octet-auto-pin-{}", octet_core::new_id()));
        let paths = Paths::at(home.clone());
        paths.ensure().unwrap();
        let (inbox, _) = mpsc::unbounded_channel();
        let mut engine = Engine::load(paths, inbox).unwrap();

        let make_thread = |id: &str, automation: Option<&str>, pinned: bool| {
            let now = Utc::now();
            ThreadSnapshot {
                meta: ThreadMeta {
                    id: id.into(),
                    title: id.into(),
                    project_dir: home.clone(),
                    target: Target::new("claude", "sonnet"),
                    account: None,
                    permission: PermissionMode::Ask,
                    status: ThreadStatus::Idle,
                    backend_sessions: BTreeMap::new(),
                    archived: false,
                    parent: None,
                    profile: None,
                    agent: None,
                    read_only: false,
                    isolation: Isolation::Folder,
                    workspace: None,
                    pinned,
                    automation: automation.map(str::to_string),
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
                    muted: false,
                    failed_over_from: None,
                    last_turn_completed_at: None,
                    compacting_since: None,
                    remote_helpers: Vec::new(),
                    created_at: now,
                    updated_at: now,
                },
                queue: Vec::new(),
                queue_held: false,
                usage: None,
                draft: None,
            }
        };

        engine.threads.insert("old-run".into(), make_thread("old-run", Some("a1"), true));
        engine.threads.insert("new-run".into(), make_thread("new-run", Some("a1"), false));
        engine.threads.insert("other-auto".into(), make_thread("other-auto", Some("a2"), true));
        engine.threads.insert("manual".into(), make_thread("manual", None, true));

        engine.apply_single_pin("a1", "new-run");

        assert!(!engine.threads["old-run"].meta.pinned);
        assert!(engine.threads["new-run"].meta.pinned);
        assert!(engine.threads["other-auto"].meta.pinned);
        assert!(engine.threads["manual"].meta.pinned);
        let _ = std::fs::remove_dir_all(&home);
    }
}
