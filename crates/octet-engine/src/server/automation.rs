//! Automations: messages Octet sends by itself on a schedule, each in a new
//! thread; and the mark on threads the user has not looked at yet.
//!
//! The list is kept as one setting in the engine's database. The engine's
//! tick looks at it every so often and starts what is due. A run is an
//! ordinary thread that is sent an ordinary message, so everything a
//! message from a window gets (`/name` written out, its own copy of the
//! project, checkpoints) applies here too.

use chrono::{Datelike, Local, LocalResult, NaiveDateTime, TimeZone};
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
                automation.next_run = next_after(&automation.schedule, now, &Local, unit_secs);
            }
        }
        Self { list, next_check: Instant::now(), starting: HashSet::new(), unit_secs }
    }

    /// While this is so, the engine has a reason to stay although nobody is
    /// watching and nothing is working.
    pub(super) fn any_enabled(&self) -> bool {
        self.list.iter().any(|automation| automation.enabled)
    }

    fn check_every(&self) -> Duration {
        if self.unit_secs < 60 {
            Duration::from_secs(1)
        } else {
            CHECK_EVERY
        }
    }
}

/// The first moment after `from` at which the schedule says to run.
///
/// `Every` counts its minutes from `from`. `Daily` is the next time the
/// clock in `zone` shows `hour:minute` on one of its days; a time the clock
/// skips that day (when the clocks go forward) becomes the next minute that
/// exists, and a time the clock shows twice is taken the first time.
pub(super) fn next_after<Tz: TimeZone>(
    schedule: &Schedule,
    from: DateTime<Utc>,
    zone: &Tz,
    unit_secs: i64,
) -> Option<DateTime<Utc>> {
    match schedule {
        Schedule::Every { minutes } => {
            from.checked_add_signed(chrono::Duration::seconds(i64::from(*minutes) * unit_secs))
        }
        Schedule::Daily { hour, minute, days } => {
            let today = from.with_timezone(zone).date_naive();
            (0..=14).find_map(|ahead| {
                let date = today.checked_add_days(chrono::Days::new(ahead))?;
                let weekday = date.weekday().number_from_monday() as u8;
                if !days.is_empty() && !days.contains(&weekday) {
                    return None;
                }
                let wanted = date.and_hms_opt(u32::from(*hour), u32::from(*minute), 0)?;
                let at = on_the_clock(zone, wanted)?.with_timezone(&Utc);
                (at > from).then_some(at)
            })
        }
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
    }
    Ok(())
}

/// When an automation that was just saved runs next. Nothing while it is
/// switched off. One whose schedule is as it was keeps its time. A new one,
/// one that is switched on again and one whose schedule was changed count
/// from now: saving a change never starts a run there and then.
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
        _ => next_after(&saved.schedule, now, zone, unit_secs),
    }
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

        automation.id = automation.id.trim().to_string();
        if automation.id.is_empty() {
            automation.id = octet_core::new_id();
        }
        let place = self.automations.list.iter().position(|existing| existing.id == automation.id);
        // When it ran and what came of it is the engine's to say, never a window's.
        let before = place.map(|index| self.automations.list[index].clone());
        automation.last_run = before.as_ref().and_then(|before| before.last_run);
        automation.last_thread = before.as_ref().and_then(|before| before.last_thread.clone());
        automation.next_run =
            next_on_put(before.as_ref(), &automation, Utc::now(), &Local, self.automations.unit_secs);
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
        let mut due = Vec::new();
        for automation in &mut self.automations.list {
            if automation.enabled && automation.next_run.is_some_and(|next| next <= at) {
                // However many times were missed (the engine was not
                // running, the computer slept), it runs once, and the next
                // time is counted from now.
                automation.next_run = next_after(&automation.schedule, at, &Local, unit_secs);
                due.push(automation.clone());
            }
        }
        if due.is_empty() {
            return;
        }
        self.automations_changed();
        for automation in due {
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
        let Some(thread) = automation.last_thread.as_ref().and_then(|id| self.threads.get(id)) else {
            return false;
        };
        self.working(&thread.meta)
            || self.preparing.contains_key(&thread.meta.id)
            || self.family_busy(&thread.meta.id)
    }

    /// Start a run: decide where it works (which means a look at the
    /// project, off this loop), then make its thread and send the message.
    /// `reply` is the window that asked for it; a run that was due has none.
    fn start_run(&mut self, automation: Automation, reply: Option<Reply>) {
        self.automations.starting.insert(automation.id.clone());
        let wanted = automation.isolation;
        let project_dir = automation.project_dir.clone();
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
                    engine.alert(None, &format!("Could not start: {}", automation.name), &format!("{err:#}"));
                }
            }
        };
        if wanted == Isolation::Folder {
            return finish(self, Ok(Isolation::Folder));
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
                let target = automation.target.clone().unwrap_or_else(|| self.default_target());
                let account = self.usable_account(&target.provider);
                (target, account)
            }
        };
        let profile = profile.map(|profile| profile.alias);
        let now = Utc::now();
        let meta = ThreadMeta {
            id: octet_core::new_id(),
            title: run_title(&automation.name, &now.with_timezone(&Local)),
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
            pinned: false,
            automation: Some(automation.id.clone()),
            unread: false,
            created_at: now,
            updated_at: now,
            carried_on: 0,
            waiting: None,
            title_auto: false,
            no_project: false,
            asks_question: false,
        };
        let id = meta.id.clone();
        self.threads
            .insert(id.clone(), ThreadSnapshot { meta, queue: Vec::new(), usage: None, queue_held: false });
        self.saved(&id);
        if let Some(entry) = self.automations.list.iter_mut().find(|entry| entry.id == automation.id) {
            entry.last_run = Some(now);
            entry.last_thread = Some(id.clone());
            self.automations_changed();
        }
        let message =
            Request::Send { thread: id.clone(), text: automation.prompt.clone(), attachments: Vec::new() };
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
        self.alert(Some(thread), &format!("Could not start: {name}"), reason);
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
        if snapshot.meta.parent.is_some() {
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
                    engine.broadcast(&Notification::Alert { thread: None, title: "Staying on".into(), text });
                }
                Ok(response)
            },
        );
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use chrono::FixedOffset;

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

    #[test]
    fn every_counts_its_minutes_from_the_last_run() {
        let every = Schedule::Every { minutes: 30 };
        let from = utc("2026-11-16T09:00:00Z");
        assert_eq!(next_after(&every, from, &zone(), 60), Some(utc("2026-11-16T09:30:00Z")));
        // Tests shorten the minute.
        assert_eq!(next_after(&every, from, &zone(), 1), Some(utc("2026-11-16T09:00:30Z")));
        let daily_ish = Schedule::Every { minutes: 24 * 60 };
        assert_eq!(next_after(&daily_ish, from, &zone(), 60), Some(utc("2026-11-17T09:00:00Z")));
    }

    #[test]
    fn daily_is_later_today_or_else_tomorrow_by_the_local_clock() {
        // 2026-11-16 is a Monday. 09:00 on the clock is 07:00 UTC here.
        let nine = daily(9, 0, &[]);
        let before = utc("2026-11-16T06:59:00Z");
        assert_eq!(next_after(&nine, before, &zone(), 60), Some(utc("2026-11-16T07:00:00Z")));
        // At the time itself, and after it, the next one is tomorrow's.
        let at = utc("2026-11-16T07:00:00Z");
        assert_eq!(next_after(&nine, at, &zone(), 60), Some(utc("2026-11-17T07:00:00Z")));
        let after = utc("2026-11-16T07:00:01Z");
        assert_eq!(next_after(&nine, after, &zone(), 60), Some(utc("2026-11-17T07:00:00Z")));
        // The local day counts, not the UTC one: 23:30 UTC on Monday is
        // already Tuesday here, and Tuesday's 00:30 has passed.
        let late = utc("2026-11-16T23:30:00Z");
        assert_eq!(next_after(&daily(0, 30, &[]), late, &zone(), 60), Some(utc("2026-11-17T22:30:00Z")));
        assert_eq!(next_after(&daily(2, 0, &[]), late, &zone(), 60), Some(utc("2026-11-17T00:00:00Z")));
    }

    #[test]
    fn daily_keeps_to_its_days_of_the_week() {
        let monday_morning = utc("2026-11-16T05:00:00Z");
        // Weekdays only, asked on Friday after the time: Monday.
        let weekdays = daily(9, 0, &[1, 2, 3, 4, 5]);
        let friday_noon = utc("2026-11-20T10:00:00Z");
        assert_eq!(next_after(&weekdays, friday_noon, &zone(), 60), Some(utc("2026-11-23T07:00:00Z")));
        assert_eq!(next_after(&weekdays, monday_morning, &zone(), 60), Some(utc("2026-11-16T07:00:00Z")));
        // Only on Sundays (7).
        let sundays = daily(18, 15, &[7]);
        assert_eq!(next_after(&sundays, monday_morning, &zone(), 60), Some(utc("2026-11-22T16:15:00Z")));
        // Only on Mondays, asked on Monday after the time: a week later.
        let mondays = daily(6, 0, &[1]);
        assert_eq!(next_after(&mondays, monday_morning, &zone(), 60), Some(utc("2026-11-23T04:00:00Z")));
    }

    #[test]
    fn daily_goes_across_the_end_of_a_month_and_of_a_year() {
        let nine = daily(9, 0, &[]);
        assert_eq!(
            next_after(&nine, utc("2026-11-30T12:00:00Z"), &zone(), 60),
            Some(utc("2026-12-01T07:00:00Z"))
        );
        assert_eq!(
            next_after(&nine, utc("2026-12-31T12:00:00Z"), &zone(), 60),
            Some(utc("2027-01-01T07:00:00Z"))
        );
        // The 28th of February in a year without a 29th, on Saturdays only.
        assert_eq!(
            next_after(&daily(9, 0, &[6]), utc("2027-02-27T12:00:00Z"), &zone(), 60),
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
        let automation = |minutes, enabled| Automation {
            id: "a1".into(),
            name: "Tidy".into(),
            prompt: "Tidy up".into(),
            project_dir: "/work/app".into(),
            target: None,
            profile: None,
            permission: None,
            isolation: Isolation::Auto,
            schedule: Schedule::Every { minutes },
            enabled,
            last_run: Some(utc("2026-11-16T08:10:00Z")),
            last_thread: None,
            next_run: None,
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
}
