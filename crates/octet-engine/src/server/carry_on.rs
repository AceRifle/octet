//! Carrying on by itself: after a turn stopped because the account's limit
//! was reached (with nothing left to move to), because the service was
//! busy, or because it could not be reached, Octet waits and then sends the
//! thread "Carry on from where you stopped." of its own accord.
//!
//! The wait is part of the thread's stored meta (`ThreadMeta::waiting`), so
//! it survives the engine stopping; the engine's tick looks at it, as it
//! does at automations. Only a reset time the service itself gave is ever
//! waited for, never Octet's guess. A limit that does not pass by itself,
//! a sign-in problem, a stop by the user, an archived thread, a sub-agent
//! whose parent is gone, or a fifth time since the user's own last message:
//! no wait.

use chrono::Local;
use octet_core::model::{WaitReason, Waiting};

use super::*;

/// What Octet sends when it carries on.
pub(super) const CARRY_ON: &str = "Carry on from where you stopped.";
/// The most times Octet carries on by itself since the user's last message.
const MOST: u8 = 4;
/// The first wait after the service was busy, in seconds; it doubles.
const BUSY_FIRST: u64 = 30;
/// Percentage jitter added to exponential overload backoff (inclusive) so
/// multiple threads hitting 529/overloaded do not retry in lockstep.
const OVERLOAD_JITTER_PCT: (u64, u64) = (10, 35);
/// How often the connection is tried while it is down, in seconds.
const CHECK_EVERY: u64 = 15;
/// How many good tries in a row count as the connection being back.
const GOOD_IN_A_ROW: u8 = 2;
/// How long Octet waits for a connection before it gives up (six hours).
const GIVE_UP: u64 = 6 * 60 * 60;
/// Without a known address to try: wait this long, doubling up to the next.
const BLIND_FIRST: u64 = 30;
const BLIND_LONGEST: u64 = 5 * 60;
/// After the reset time, a little more (seconds), different each time, so
/// that many threads do not all start at the same moment.
const SPREAD: (u64, u64) = (10, 90);
/// When the service still refuses the thread at its time: try again then.
const NOT_YET: u64 = 5 * 60;
/// How long one try at the connection may take.
const TRY_LIMIT: Duration = Duration::from_secs(5);
/// Where the answer goes when nobody asked (connections count from 1).
const NOBODY: Reply = Reply { conn: 0, id: 0, token: 0 };

/// The length of one of the seconds above. A debug build may shorten it
/// (`OCTET_WAIT_UNIT_MS`), so that tests need not wait for minutes.
fn unit() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(ms) = std::env::var("OCTET_WAIT_UNIT_MS").ok().and_then(|ms| ms.parse().ok()) {
        return Duration::from_millis(ms);
    }
    Duration::from_secs(1)
}

fn units(seconds: u64) -> chrono::Duration {
    chrono::Duration::from_std(unit() * seconds.min(u32::MAX as u64) as u32).unwrap_or(chrono::Duration::MAX)
}

/// A random 10 to 90 seconds.
fn spread() -> chrono::Duration {
    let (low, high) = SPREAD;
    units(low + (uuid::Uuid::new_v4().as_u128() % u128::from(high - low + 1)) as u64)
}

/// Exponential overload delay in logical seconds (`BUSY_FIRST << (attempt - 1)`)
/// plus random `OVERLOAD_JITTER_PCT` jitter (`+10%..=35%`).
fn overloaded_delay_seconds(attempt: u8) -> u64 {
    let base = BUSY_FIRST << attempt.saturating_sub(1);
    let (low_pct, high_pct) = OVERLOAD_JITTER_PCT;
    let pct = low_pct + (uuid::Uuid::new_v4().as_u128() % u128::from(high_pct - low_pct + 1)) as u64;
    base + (base * pct) / 100
}

/// "30 seconds", "2 minutes".
fn spoken(seconds: u64) -> String {
    match seconds {
        1 => "1 second".into(),
        s if s < 60 => format!("{s} seconds"),
        60 => "1 minute".into(),
        s if s % 60 == 0 => format!("{} minutes", s / 60),
        s => format!("{s} seconds"),
    }
}

/// "at 14:05" today or tomorrow, else "on Friday at 14:05".
fn when(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let local = at.with_timezone(&Local);
    if at - now < chrono::Duration::hours(20) {
        local.format("at %H:%M").to_string()
    } else {
        local.format("on %A at %H:%M").to_string()
    }
}

/// What went wrong in a turn that is under way.
struct Failure {
    kind: ErrorKind,
    lasting: bool,
    message: String,
}

/// The connection checks of a thread that waits for the network.
#[derive(Default)]
struct Check {
    good: u8,
    next: Option<Instant>,
    running: bool,
}

#[derive(Default)]
pub(super) struct CarryOn {
    /// The last error of each thread's turn under way.
    failed: HashMap<String, Failure>,
    /// Threads whose next `Send` is Octet's own.
    sending: HashSet<String>,
    checks: HashMap<String, Check>,
}

/// What a failed turn leads to.
enum Outcome {
    Wait(Waiting),
    /// No wait; the line says why, when there is something to say.
    No(Option<String>),
    /// No wait: Octet carried on as often as it does.
    GaveUp(String),
}

impl Engine {
    /// Note what a thread's worker wrote, for when its turn ends.
    pub(super) fn carry_on_noted(&mut self, thread: &str, kind: &EventKind) {
        match kind {
            EventKind::TurnStarted { .. } => {
                self.carry.failed.remove(thread);
            }
            EventKind::Error { kind, lasting, message } => {
                let failure = Failure { kind: *kind, lasting: *lasting, message: message.clone() };
                self.carry.failed.insert(thread.to_string(), failure);
            }
            _ => {}
        }
    }

    /// A thread's turn ended: when it failed for a reason that passes,
    /// start waiting to carry on. Called before the windows hear of the end.
    pub(super) fn carry_on_after(&mut self, thread: &str, stop: StopReason) {
        let failure = self.carry.failed.remove(thread);
        if stop != StopReason::Failed {
            return;
        }
        let Some(failure) = failure else { return };
        let Some(meta) = self.threads.get(thread).map(|snapshot| snapshot.meta.clone()) else { return };
        let limit = failure.kind == ErrorKind::Limit;
        // A plan that had nothing left already fired the usage hook; a
        // thread on one account only hears of its limit here.
        let told = self.out_of_usage.get_mut(thread).map(Option::take);
        if limit && told.is_none() {
            self.hook(hooks::OUT_OF_USAGE, thread, &failure.message);
        }
        let usage_alert = limit.then(|| told.flatten().unwrap_or_else(|| failure.message.clone()));
        match self.wait_for(thread, &meta, &failure) {
            Outcome::Wait(waiting) => {
                let line = waiting.message.clone();
                let until = waiting.until;
                let reason = waiting.reason;
                self.carry.checks.remove(thread);
                if reason == WaitReason::Offline && until.is_none() {
                    let first = Instant::now() + unit() * CHECK_EVERY as u32;
                    self.carry
                        .checks
                        .insert(thread.to_string(), Check { next: Some(first), ..Check::default() });
                }
                if let Some(snapshot) = self.threads.get_mut(thread) {
                    snapshot.meta.waiting = Some(waiting);
                }
                self.saved(thread);
                self.say(thread, line.clone());
                // Not a failure for the alerts and hooks: it goes on by itself.
                self.out_of_usage.insert(thread.to_string(), None);
                if let (WaitReason::Limit, Some(until)) = (reason, until) {
                    let at = until.with_timezone(&Local).format("%H:%M");
                    self.alert_kind(
                        Some(thread),
                        octet_core::proto::AlertKind::OutOfUsage,
                        &format!("Waiting until {at}: {}", meta.title),
                        &line,
                    );
                }
            }
            Outcome::No(why) => {
                if let Some(why) = why {
                    self.say(thread, why);
                }
                if let Some(text) = usage_alert {
                    self.out_of_usage.insert(thread.to_string(), None);
                    self.alert_kind(
                        Some(thread),
                        octet_core::proto::AlertKind::OutOfUsage,
                        &format!("Out of usage: {}", meta.title),
                        &text,
                    );
                }
            }
            Outcome::GaveUp(why) => {
                self.say(thread, why.clone());
                self.out_of_usage.insert(thread.to_string(), None);
                self.hook(hooks::THREAD_FAILED, thread, "The thread stopped with a problem.");
                self.alert_kind(
                    Some(thread),
                    octet_core::proto::AlertKind::Failed,
                    &format!("Gave up carrying on: {}", meta.title),
                    &why,
                );
            }
        }
    }

    /// The `Waiting` card for a thread whose subscription account is signed out
    /// (only for providers that support guided sign-in).
    pub(super) fn signed_out_waiting(&self, meta: &ThreadMeta) -> Option<Waiting> {
        let account = meta
            .account
            .as_deref()
            .and_then(|id| self.accounts.iter().find(|account| account.id == id))
            .or_else(|| {
                self.accounts.iter().find(|account| {
                    account.provider == meta.target.provider && account.kind == AccountKind::Subscription
                })
            })?;
        if account.kind != AccountKind::Subscription {
            return None;
        }
        let spec = octet_backend::provider::resolve_provider(&account.provider)?;
        if !spec.guided_sign_in {
            return None;
        }
        Some(Waiting {
            reason: WaitReason::SignedOut,
            until: None,
            since: Utc::now(),
            attempt: 0,
            message: format!("Signed out of {} ({}). Sign in again to carry on.", spec.name, account.label),
            auto_continue: true,
        })
    }

    /// Whether this thread is currently waiting on a signed-out account, or its
    /// subscription account is marked signed out from a usage check.
    pub(super) fn thread_is_signed_out(&self, meta: &ThreadMeta) -> Option<Waiting> {
        if meta.waiting.as_ref().is_some_and(|w| w.reason == WaitReason::SignedOut) {
            return meta.waiting.clone();
        }
        let account_id = meta.account.as_deref().or_else(|| {
            self.accounts
                .iter()
                .find(|account| {
                    account.provider == meta.target.provider && account.kind == AccountKind::Subscription
                })
                .map(|account| account.id.as_str())
        })?;
        if self.usage_checks.signed_out.contains(account_id) {
            return self.signed_out_waiting(meta);
        }
        None
    }

    /// Whether the next `Send` on this thread is Octet's own carry-on message.
    pub(super) fn is_carry_sending(&self, thread: &str) -> bool {
        self.carry.sending.contains(thread)
    }

    /// Whether, and how long, to wait after this failure.
    fn wait_for(&self, thread: &str, meta: &ThreadMeta, failure: &Failure) -> Outcome {
        if failure.kind == ErrorKind::Auth {
            if meta.archived {
                return Outcome::No(None);
            }
            return match self.signed_out_waiting(meta) {
                Some(waiting) => Outcome::Wait(waiting),
                None => Outcome::No(None),
            };
        }
        let reason = match failure.kind {
            ErrorKind::Limit if failure.lasting => {
                let why = "This limit does not reset by itself, so Octet does not wait for it.";
                return Outcome::No(self.settings.wait_for_reset.then(|| why.to_string()));
            }
            ErrorKind::Limit => WaitReason::Limit,
            ErrorKind::Overloaded => WaitReason::Overloaded,
            ErrorKind::Offline => WaitReason::Offline,
            _ => return Outcome::No(None),
        };
        if !self.settings.wait_for_reset || meta.archived {
            return Outcome::No(None);
        }
        // A sub-agent carries on only for a thread that is still there.
        if let Some(parent) = &meta.parent {
            if !self.threads.get(parent).is_some_and(|parent| !parent.meta.archived) {
                return Outcome::No(None);
            }
        }
        let attempt = meta.carried_on.saturating_add(1);
        if attempt > MOST {
            return Outcome::GaveUp(format!(
                "Octet carried on by itself {MOST} times since your last message, so it stops here. Send a \
                 message to carry on."
            ));
        }
        let now = Utc::now();
        let service = self.service_name(meta);
        let (until, message) = match reason {
            WaitReason::Limit => {
                let Some((at, label)) = self.earliest_reset(thread, meta, now) else {
                    return Outcome::No(Some(
                        "The service did not say when the limit resets, so Octet cannot carry on by itself."
                            .into(),
                    ));
                };
                if let Some(longest) = self.settings.longest_wait.duration() {
                    if at - now > longest {
                        return Outcome::No(Some(format!(
                            "The limit resets {}, which is further away than Octet waits ({} hours). \
                             `octet settings longest-wait` changes that.",
                            when(at, now),
                            longest.num_hours()
                        )));
                    }
                }
                let until = at + spread();
                (
                    Some(until),
                    format!(
                        "Octet will carry on by itself {}, when the limit of “{label}” resets.",
                        when(until, now)
                    ),
                )
            }
            WaitReason::Overloaded => {
                let base = BUSY_FIRST << (attempt - 1);
                let seconds = overloaded_delay_seconds(attempt);
                (
                    Some(now + units(seconds)),
                    format!("{service} is busy. Octet will try again in {}.", spoken(base)),
                )
            }
            WaitReason::Offline if self.reach_address(meta).is_some() => {
                (None, format!("Octet cannot reach {service}. It will carry on when the connection is back."))
            }
            WaitReason::Offline => {
                let seconds = (BLIND_FIRST << (attempt - 1)).min(BLIND_LONGEST);
                (
                    Some(now + units(seconds)),
                    format!("Octet cannot reach {service}. It will try again in {}.", spoken(seconds)),
                )
            }
            WaitReason::SignedOut => return Outcome::No(None),
        };
        Outcome::Wait(Waiting { reason, until, since: now, attempt, message, auto_continue: true })
    }

    /// The earliest reset the service gave among the accounts the thread
    /// may carry on with (its plan's, else its own), with that account's name.
    fn earliest_reset(
        &self,
        thread: &str,
        meta: &ThreadMeta,
        now: DateTime<Utc>,
    ) -> Option<(DateTime<Utc>, String)> {
        let ids: Vec<String> = match self.plan(thread) {
            Some(plan) => plan.candidates(&self.accounts).map(|(_, account)| account.id.clone()).collect(),
            None => meta.account.iter().cloned().collect(),
        };
        self.accounts
            .iter()
            .filter(|account| !account.paused && ids.contains(&account.id))
            .filter_map(|account| {
                account.limit_resets_at.filter(|at| *at > now).map(|at| (at, account.label.clone()))
            })
            .min_by_key(|(at, _)| *at)
    }

    fn service_name(&self, meta: &ThreadMeta) -> String {
        octet_backend::provider::provider_name(&meta.target.provider)
            .map(str::to_string)
            .unwrap_or_else(|| meta.target.provider.clone())
    }

    /// Where to try a connection while waiting for the network: the
    /// service's own host. Nothing is sent over it.
    fn reach_address(&self, meta: &ThreadMeta) -> Option<(String, u16)> {
        #[cfg(debug_assertions)]
        if let Ok(address) = std::env::var("OCTET_REACH_ADDRESS") {
            let (host, port) = address.rsplit_once(':')?;
            return Some((host.to_string(), port.parse().ok()?));
        }
        let account = meta.account.as_deref().and_then(|id| self.account(id).ok());
        if let Some(account) = account.filter(|account| account.kind == AccountKind::ApiKey) {
            let base = account.base_url.clone().or_else(|| {
                octet_backend::provider::api_provider(&account.provider).map(|spec| spec.base_url.to_string())
            })?;
            let url = url::Url::parse(&base).ok()?;
            return Some((url.host_str()?.to_string(), url.port_or_known_default()?));
        }
        match meta.target.provider.as_str() {
            "claude" => Some(("api.anthropic.com".into(), 443)),
            "codex" => Some(("chatgpt.com".into(), 443)),
            _ => None,
        }
    }

    /// From the tick: carry on with the threads whose time has come (one at
    /// most each time, so a crowd of overdue waits is spread out), try the
    /// connection for those that wait for it.
    pub(super) fn check_waits(&mut self) {
        let now = Utc::now();
        let mut waiting: Vec<(String, Waiting, bool)> = self
            .threads
            .values()
            .filter_map(|snapshot| {
                let busy = snapshot.meta.status.is_busy() || self.preparing.contains_key(&snapshot.meta.id);
                snapshot.meta.waiting.clone().map(|waiting| (snapshot.meta.id.clone(), waiting, busy))
            })
            .collect();
        if waiting.is_empty() {
            return;
        }
        waiting.sort_by_key(|(_, waiting, _)| waiting.until.unwrap_or(DateTime::<Utc>::MAX_UTC));
        let mut carried = false;
        for (thread, waiting, busy) in waiting {
            if waiting.reason == WaitReason::SignedOut || !waiting.auto_continue {
                continue;
            }
            match waiting.until {
                Some(until) => {
                    if until <= now && !carried && !busy {
                        carried = true;
                        self.carry_on_due(&thread);
                    }
                }
                None => {
                    if now - waiting.since > units(GIVE_UP) {
                        self.give_up_waiting(&thread);
                        continue;
                    }
                    let check = self.carry.checks.entry(thread.clone()).or_default();
                    if check.good >= GOOD_IN_A_ROW {
                        if !carried && !busy {
                            carried = true;
                            self.carry_on_due(&thread);
                        }
                        continue;
                    }
                    if !check.running && check.next.is_none_or(|next| next <= Instant::now()) {
                        check.running = true;
                        self.try_connection(&thread);
                    }
                }
            }
        }
    }

    /// One plain TCP connection to the service's host, off the loop.
    fn try_connection(&self, thread: &str) {
        let Some(meta) = self.threads.get(thread).map(|snapshot| &snapshot.meta) else { return };
        let address = self.reach_address(meta);
        let inbox = self.inbox.clone();
        let thread = thread.to_string();
        tokio::spawn(async move {
            let reached = match address {
                Some((host, port)) => {
                    matches!(
                        tokio::time::timeout(
                            TRY_LIMIT,
                            tokio::net::TcpStream::connect((host.as_str(), port))
                        )
                        .await,
                        Ok(Ok(_))
                    )
                }
                None => false,
            };
            let _ = inbox.send(Msg::Then(Box::new(move |engine| engine.connection_tried(&thread, reached))));
        });
    }

    fn connection_tried(&mut self, thread: &str, reached: bool) {
        let Some(check) = self.carry.checks.get_mut(thread) else { return };
        check.running = false;
        check.good = if reached { check.good.saturating_add(1) } else { 0 };
        check.next = Some(Instant::now() + unit() * CHECK_EVERY as u32);
    }

    /// The time has come. When the thread still cannot go on (its
    /// accounts are all used up after all), say so and try again later.
    fn carry_on_due(&mut self, thread: &str) {
        if let Err(err) = self.carry_now(thread) {
            let now = Utc::now();
            let later = now + units(NOT_YET);
            if let Some(waiting) = self.threads.get_mut(thread).and_then(|s| s.meta.waiting.as_mut()) {
                waiting.until = Some(later);
            }
            self.saved(thread);
            self.say(
                thread,
                format!("Octet could not carry on yet: {err:#} It will try again {}.", when(later, now)),
            );
        }
    }

    /// Send the thread Octet's own message now. The wait stays when the
    /// message is refused.
    fn carry_now(&mut self, thread: &str) -> Result<()> {
        let Some(waiting) = self.thread_mut(thread)?.meta.waiting.take() else {
            bail!("This thread is not waiting to carry on.");
        };
        self.carry.checks.remove(thread);
        self.carry.sending.insert(thread.to_string());
        let send = Request::Send {
            thread: thread.to_string(),
            text: CARRY_ON.into(),
            attachments: Vec::new(),
            wait_for_helpers: false,
            from_thread: None,
            from_title: None,
        };
        match self.message(NOBODY, thread.to_string(), send) {
            Ok(_) => {
                if let Some(snapshot) = self.threads.get_mut(thread) {
                    snapshot.meta.carried_on = waiting.attempt;
                }
                self.saved(thread);
                Ok(())
            }
            Err(err) => {
                self.carry.sending.remove(thread);
                if let Some(snapshot) = self.threads.get_mut(thread) {
                    snapshot.meta.waiting = Some(waiting);
                }
                self.saved(thread);
                Err(err)
            }
        }
    }

    /// Whether the `Send` being handled is Octet's own message. Any other
    /// is the user's: it ends a wait, and Octet may carry on four times again.
    pub(super) fn sent_by_octet(&mut self, thread: &str) -> bool {
        if self.carry.sending.remove(thread) {
            return true;
        }
        self.user_spoke(thread);
        false
    }

    /// The user wrote to the thread.
    pub(super) fn user_spoke(&mut self, thread: &str) {
        self.carry.checks.remove(thread);
        let Some(snapshot) = self.threads.get_mut(thread) else { return };
        let changed = snapshot.meta.waiting.is_some() || snapshot.meta.carried_on != 0;
        snapshot.meta.waiting = None;
        snapshot.meta.carried_on = 0;
        if changed {
            self.saved(thread);
        }
    }

    /// Send Octet's own carry-on message on a thread without requiring an active
    /// `meta.waiting` entry (used when resuming after sign-in).
    pub(super) fn carry_on_send(&mut self, thread: &str) -> Result<()> {
        self.carry.checks.remove(thread);
        self.carry.sending.insert(thread.to_string());
        let send = Request::Send {
            thread: thread.to_string(),
            text: CARRY_ON.into(),
            attachments: Vec::new(),
            wait_for_helpers: false,
            from_thread: None,
            from_title: None,
        };
        match self.message(NOBODY, thread.to_string(), send) {
            Ok(_) => Ok(()),
            Err(err) => {
                self.carry.sending.remove(thread);
                Err(err)
            }
        }
    }

    /// After an account signs in again, resume every non-archived thread waiting
    /// on that account with `WaitReason::SignedOut`: run any messages queued
    /// while signed out, or send `CARRY_ON` if none were queued.
    pub(super) fn resume_after_sign_in(&mut self, account_id: &str, provider: &str) {
        let waiting_threads: Vec<(String, bool)> = self
            .threads
            .values()
            .filter(|snapshot| {
                !snapshot.meta.archived
                    && snapshot.meta.waiting.as_ref().is_some_and(|w| w.reason == WaitReason::SignedOut)
                    && (snapshot.meta.account.as_deref() == Some(account_id)
                        || (snapshot.meta.account.is_none() && snapshot.meta.target.provider == provider))
            })
            .map(|snapshot| (snapshot.meta.id.clone(), !snapshot.queue.is_empty()))
            .collect();
        for (thread, has_queued) in waiting_threads {
            self.carry.checks.remove(&thread);
            if let Some(snapshot) = self.threads.get_mut(&thread) {
                snapshot.meta.waiting = None;
            }
            self.saved(&thread);
            if has_queued {
                let _ = self.route(&thread);
                let _ = self.command_runner(&thread, RunnerCommand::ResumeQueue, true);
            } else {
                let _ = self.carry_on_send(&thread);
            }
        }
    }

    /// `ContinueNow`.
    pub(super) fn continue_now(&mut self, thread: &str) -> Result<Response> {
        let meta = &self.thread(thread)?.meta;
        let Some(waiting) = meta.waiting.as_ref() else {
            bail!("This thread is not waiting to carry on.");
        };
        if waiting.reason == WaitReason::SignedOut {
            bail!("Sign in again first, then Octet will carry on.");
        }
        if meta.status.is_busy() || self.preparing.contains_key(thread) {
            bail!("The thread is working already.");
        }
        self.carry_now(thread).map_err(|err| anyhow!("Octet cannot carry on yet: {err:#}"))?;
        Ok(Response::Ok)
    }

    /// `SetWaitAutoContinue`: toggle whether a waiting thread carries on
    /// automatically when its wait ends. Re-enabling after the wait time has
    /// already passed carries on right away.
    pub(super) fn set_wait_auto_continue(&mut self, thread: &str, auto_continue: bool) -> Result<Response> {
        let snapshot = self.thread_mut(thread)?;
        let Some(waiting) = snapshot.meta.waiting.as_mut() else {
            bail!("This thread is not waiting to carry on.");
        };
        if waiting.reason == WaitReason::SignedOut {
            bail!("Sign in again first, then Octet will carry on.");
        }
        if waiting.auto_continue != auto_continue {
            waiting.auto_continue = auto_continue;
            self.saved(thread);
            if auto_continue {
                self.check_waits();
            }
        }
        Ok(Response::Ok)
    }

    /// End a thread's wait, with a line saying why when there is one.
    pub(super) fn cancel_wait(&mut self, thread: &str, why: Option<&str>) {
        self.carry.checks.remove(thread);
        let Some(snapshot) = self.threads.get_mut(thread) else { return };
        if snapshot.meta.waiting.take().is_none() {
            return;
        }
        self.saved(thread);
        if let Some(why) = why {
            self.say(thread, why.to_string());
        }
    }

    /// The thread was deleted: nothing of a wait, a failure or Octet's own
    /// next message is kept for it.
    pub(super) fn carry_forget(&mut self, thread: &str) {
        self.carry.checks.remove(thread);
        self.carry.failed.remove(thread);
        self.carry.sending.remove(thread);
    }

    /// Every thread that waits on this account stops waiting.
    pub(super) fn cancel_waits_on(&mut self, account: &Account) {
        let on: Vec<String> = self
            .threads
            .values()
            .filter(|t| t.meta.waiting.is_some() && t.meta.account.as_deref() == Some(account.id.as_str()))
            .map(|t| t.meta.id.clone())
            .collect();
        let why =
            format!("The account “{}” was removed, so Octet will not carry on by itself.", account.label);
        for thread in on {
            self.cancel_wait(&thread, Some(&why));
        }
    }

    /// The settings changed: with waiting switched off, no thread waits.
    pub(super) fn waits_switched(&mut self, before: &Settings) {
        if !before.wait_for_reset || self.settings.wait_for_reset {
            return;
        }
        let on: Vec<String> = self
            .threads
            .values()
            .filter(|t| t.meta.waiting.as_ref().is_some_and(|w| w.reason != WaitReason::SignedOut))
            .map(|t| t.meta.id.clone())
            .collect();
        for thread in on {
            self.cancel_wait(
                &thread,
                Some("Waiting to carry on was switched off, so Octet will not carry on by itself."),
            );
        }
    }

    /// The thread was moved to another model or account: a wait for a
    /// limit ends, and the thread carries on at once on the new one when
    /// automatic continuation is enabled.
    pub(super) fn moved_while_waiting(&mut self, thread: &str) {
        let waiting_limit = self
            .threads
            .get(thread)
            .and_then(|snapshot| snapshot.meta.waiting.as_ref())
            .filter(|waiting| waiting.reason == WaitReason::Limit)
            .map(|waiting| waiting.auto_continue);
        let Some(auto_continue) = waiting_limit else {
            return;
        };
        if !auto_continue {
            self.cancel_wait(thread, None);
            return;
        }
        if let Err(err) = self.carry_now(thread) {
            self.say(thread, format!("Octet could not carry on yet: {err:#}"));
        }
    }

    /// Six hours without a connection: stop waiting.
    fn give_up_waiting(&mut self, thread: &str) {
        let Some(meta) = self.threads.get(thread).map(|snapshot| snapshot.meta.clone()) else { return };
        let why = format!(
            "Octet could not reach {} for six hours, so it stopped waiting. Send a message to carry on.",
            self.service_name(&meta)
        );
        self.cancel_wait(thread, Some(&why));
        self.alert_kind(
            Some(thread),
            octet_core::proto::AlertKind::Failed,
            &format!("Gave up waiting: {}", meta.title),
            &why,
        );
    }

    /// Whether any thread waits to carry on automatically (a reason for the engine to stay).
    pub(super) fn any_waiting(&self) -> bool {
        self.threads.values().any(|snapshot| {
            snapshot
                .meta
                .waiting
                .as_ref()
                .is_some_and(|w| w.reason != WaitReason::SignedOut && w.auto_continue)
        })
    }

    /// One line of Octet's own in the thread. Its worker writes it when it
    /// has one; otherwise the engine does (as for an automation that could
    /// not start).
    pub(super) fn say(&mut self, thread: &str, text: String) {
        if self.runners.contains_key(thread) {
            let _ = self.command_runner(thread, RunnerCommand::Say { text }, false);
            return;
        }
        let line = EventKind::Info { text };
        let written = eventlog::EventLog::open(&self.paths.events_file(thread))
            .and_then(|mut log| log.append(line.clone()))
            .map_err(|err| eprintln!("could not write to the log of thread {thread}: {err}"))
            .ok();
        self.forward_event(thread, written.unwrap_or_else(|| Event::ephemeral(line)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_are_said_in_plain_words() {
        assert_eq!(spoken(30), "30 seconds");
        assert_eq!(spoken(60), "1 minute");
        assert_eq!(spoken(120), "2 minutes");
        assert_eq!(spoken(240), "4 minutes");
        assert_eq!(spoken(90), "90 seconds");
        let now = Utc::now();
        assert!(when(now + chrono::Duration::hours(2), now).starts_with("at "));
        assert!(when(now + chrono::Duration::days(3), now).starts_with("on "));
    }

    #[test]
    fn the_spread_after_a_reset_is_ten_to_ninety_seconds() {
        for _ in 0..200 {
            let spread = spread();
            assert!(spread >= units(10) && spread <= units(90), "{spread}");
        }
    }

    #[test]
    fn overloaded_delay_is_jittered_within_bounds_and_grows_exponentially() {
        let mut seen_attempt_1 = std::collections::HashSet::new();
        for _ in 0..200 {
            let mut prev = 0u64;
            for attempt in 1..=MOST {
                let base = BUSY_FIRST << (attempt - 1);
                let min = base + (base * OVERLOAD_JITTER_PCT.0) / 100;
                let max = base + (base * OVERLOAD_JITTER_PCT.1) / 100;
                let delay = overloaded_delay_seconds(attempt);
                assert!(
                    delay >= min && delay <= max,
                    "attempt {attempt}: delay {delay}s outside [{min}..={max}]"
                );
                assert!(delay > prev, "attempt {attempt}: delay {delay}s did not exceed previous {prev}s");
                if attempt == 1 {
                    seen_attempt_1.insert(delay);
                }
                prev = delay;
            }
        }
        assert!(seen_attempt_1.len() > 1, "expected jittered variation, saw {seen_attempt_1:?}");
    }
}
