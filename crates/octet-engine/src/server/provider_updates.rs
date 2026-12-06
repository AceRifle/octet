//! The subscriptions' programs: which version is installed, the newest one
//! their makers have out, and updating them from the window at the
//! computer (capability `provider_updates`).
//!
//! What is installed is read when a window asks, off the loop: where each
//! program is, how it was installed (`octet_backend::upkeep`), and its own
//! `--version`, which is kept in memory until the program's files change.
//! The newest version is asked of the maker's own page beside the loop, at
//! most every six hours per page (five minutes for a window that asks with
//! `fresh`), and never while `Settings::provider_updates` is off; a look
//! that fails says nothing and is tried again after a rest. A request is
//! answered at once with what is known; what changes later is told to
//! every window (`Notification::ProviderVersion`).
//!
//! An update runs the command its maker documents for that install, once
//! Octet runs nothing of that program (a program that is running cannot be
//! replaced on Windows). It is refused while a thread of it works (runs a
//! turn, waits for an OK, carries on by itself) or it is being signed in
//! to. A runner keeps its program between turns, until it has had nothing
//! to do for `OCTET_RUNNER_IDLE_SECS` (ten minutes): the idle threads of
//! that program are put to rest first, as a quiet thread rests by itself
//! (`RunnerCommand::Shutdown`: its program ends, its conversation is kept,
//! and the next message wakes it), and a look at its models or a one-off
//! run of it under way is waited for, a short while at most. From the
//! moment it is asked for, nothing new of that program starts: a thread's
//! runner waits in the start queue, its models are not looked at, it
//! cannot be signed in to, and no name or suggestion is written with it.
//!
//! A program that is not installed is listed too, with its maker's own
//! installer or page (capability `provider_install`), and Claude Code,
//! Codex and Antigravity can be installed (`install`): reported as an update is, and held
//! the same way. An install or an update under way can be stopped, and is
//! stopped when Octet is, with everything it started.

use std::future::Future;
use std::sync::Mutex;

use octet_backend::provider::{ProviderSpec, PROVIDERS};
use octet_backend::upkeep::{self, Ended, Found, Source, Way};
use octet_core::proto::{
    newer_version, InstallWay, ProviderUpdateEnd, ProviderUpdateProgress, ProviderVersion, UpdateWay,
};

mod install;

use super::pull_requests::seconds;
use super::*;

/// How long a newest version that was found is good for.
const KEEP: Duration = Duration::from_secs(6 * 60 * 60);
/// A request with `fresh` looks again for a newest version older than this.
const FRESH: Duration = Duration::from_secs(5 * 60);
/// How long a page that could not be read is left alone.
const REST: Duration = Duration::from_secs(15 * 60);
/// How long a maker's page is given to answer.
const LOOK_LIMIT: Duration = Duration::from_secs(10);
/// How long a program is given to say its version.
const VERSION_LIMIT: Duration = Duration::from_secs(10);
/// How long an update, or an install, may take.
const UPDATE_LIMIT: Duration = Duration::from_secs(10 * 60);
/// How long the maker's installer script is given to arrive.
const FETCH_LIMIT: Duration = Duration::from_secs(60);
/// How long an update waits for the idle threads it puts to rest, and for
/// a look at the models or a one-off run of that program, to be gone.
const SETTLE_LIMIT: Duration = Duration::from_secs(20);

/// A program found, and the version its `--version` gave (none when it could not be read).
type FoundRead = (Found, Option<String>);

/// The times above; a debug build takes them from `OCTET_PROVIDER_KEEP_SECS`,
/// `OCTET_PROVIDER_FRESH_SECS`, `OCTET_PROVIDER_REST_SECS`,
/// `OCTET_PROVIDER_LOOK_SECS`, `OCTET_PROVIDER_VERSION_SECS`,
/// `OCTET_PROVIDER_UPDATE_SECS`, `OCTET_PROVIDER_SETTLE_SECS` and
/// `OCTET_PROVIDER_FETCH_SECS` (for the tests).
#[derive(Clone, Copy)]
struct Times {
    keep: Duration,
    fresh: Duration,
    rest: Duration,
    look: Duration,
    version: Duration,
    update: Duration,
    settle: Duration,
    fetch: Duration,
}

impl Times {
    fn read() -> Self {
        Times {
            keep: seconds("OCTET_PROVIDER_KEEP_SECS", KEEP),
            fresh: seconds("OCTET_PROVIDER_FRESH_SECS", FRESH),
            rest: seconds("OCTET_PROVIDER_REST_SECS", REST),
            look: seconds("OCTET_PROVIDER_LOOK_SECS", LOOK_LIMIT),
            version: seconds("OCTET_PROVIDER_VERSION_SECS", VERSION_LIMIT),
            update: seconds("OCTET_PROVIDER_UPDATE_SECS", UPDATE_LIMIT),
            settle: seconds("OCTET_PROVIDER_SETTLE_SECS", SETTLE_LIMIT),
            fetch: seconds("OCTET_PROVIDER_FETCH_SECS", FETCH_LIMIT),
        }
    }
}

/// A program as it is installed here.
struct Installed {
    found: Found,
    /// What its `--version` said; None when it could not be read.
    version: Option<String>,
    way: Option<Way>,
    source: Option<Source>,
}

/// A newest version that was found.
struct Newest {
    at: Instant,
    at_utc: DateTime<Utc>,
    version: String,
}

/// Whether a page is asked for its newest version now.
fn wanted(
    newest: Option<&Newest>,
    failed: Option<Instant>,
    fresh: bool,
    times: &Times,
    now: Instant,
) -> bool {
    if failed.is_some_and(|failed| now.duration_since(failed) < times.rest) {
        return false;
    }
    match newest {
        None => true,
        Some(newest) => {
            let age = now.duration_since(newest.at);
            age >= times.keep || (fresh && age >= times.fresh)
        }
    }
}

/// An update that was asked for and waits for its program to be closed:
/// the idle threads it put to rest, a look at the models or a one-off run.
struct Settling {
    way: Way,
    /// The version before it.
    before: Option<String>,
    /// When it gives up.
    until: Instant,
}

/// What the engine knows of the subscriptions' programs.
pub(super) struct ProviderUpdates {
    times: Times,
    installed: HashMap<&'static str, Installed>,
    /// A read of what is installed is under way; `Some` when it is to be
    /// done once more when it ends (with `fresh`, when one asked so).
    reading: bool,
    read_again: Option<bool>,
    newest: HashMap<Source, Newest>,
    /// Pages that could not be read, and when.
    failed: HashMap<Source, Instant>,
    looking: HashSet<Source>,
    /// The programs being updated, each with the window that asked (also
    /// while the update waits for the program to be closed: `settling`).
    updating: HashMap<&'static str, u64>,
    settling: HashMap<&'static str, Settling>,
    /// What every window was last told of each program.
    told: HashMap<String, ProviderVersion>,
    /// A window has asked: from then on what changes is told.
    asked: bool,
    /// One-off runs of each program under way (`written`).
    asks: Arc<Mutex<HashMap<String, usize>>>,
    /// The programs that were looked for and are not installed.
    missing: HashSet<&'static str>,
    /// The programs of `updating` that are being installed.
    installing: HashSet<&'static str>,
    /// What stops each install or update under way (`upkeep::Stop`).
    stops: HashMap<&'static str, tokio::sync::watch::Sender<bool>>,
}

impl Default for ProviderUpdates {
    fn default() -> Self {
        Self {
            times: Times::read(),
            installed: HashMap::new(),
            reading: false,
            read_again: None,
            newest: HashMap::new(),
            failed: HashMap::new(),
            looking: HashSet::new(),
            updating: HashMap::new(),
            settling: HashMap::new(),
            told: HashMap::new(),
            asked: false,
            asks: Arc::default(),
            missing: HashSet::new(),
            installing: HashSet::new(),
            stops: HashMap::new(),
        }
    }
}

/// A one-off run of a provider's program, counted while it lasts.
pub(super) struct Using {
    asks: Arc<Mutex<HashMap<String, usize>>>,
    provider: String,
}

impl Drop for Using {
    fn drop(&mut self) {
        if let Ok(mut asks) = self.asks.lock() {
            if let Some(count) = asks.get_mut(&self.provider) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    asks.remove(&self.provider);
                }
            }
        }
    }
}

/// `duration` in words: "10 minutes", "a minute", "30 seconds".
fn in_words(duration: Duration) -> String {
    let secs = duration.as_secs();
    match secs {
        60 => "a minute".into(),
        _ if secs >= 60 && secs.is_multiple_of(60) => format!("{} minutes", secs / 60),
        1 => "a second".into(),
        _ => format!("{secs} seconds"),
    }
}

impl Engine {
    /// `Request::ProviderVersions`: what is known now; a read of what is
    /// installed, and looks for the newest versions, run beside.
    pub(super) fn provider_versions_asked(&mut self, fresh: bool) -> Response {
        self.updates.asked = true;
        self.read_installs(fresh);
        let found = self.provider_versions();
        for version in &found {
            self.updates.told.insert(version.provider.clone(), version.clone());
        }
        Response::ProviderVersions { found }
    }

    fn provider_versions(&self) -> Vec<ProviderVersion> {
        PROVIDERS.iter().filter_map(|spec| self.provider_version(spec)).collect()
    }

    fn provider_version(&self, spec: &'static ProviderSpec) -> Option<ProviderVersion> {
        let Some(installed) = self.updates.installed.get(spec.id) else {
            return self.missing_version(spec);
        };
        let newest = installed
            .source
            .as_ref()
            .filter(|_| self.settings.provider_updates)
            .and_then(|source| self.updates.newest.get(source));
        Some(ProviderVersion {
            provider: spec.id.to_string(),
            installed: installed.version.clone(),
            newest: newest.map(|newest| newest.version.clone()),
            update: installed
                .way
                .as_ref()
                .map(|way| UpdateWay { command: way.shown.clone(), kind: way.kind.into() }),
            busy: self.updates.updating.contains_key(spec.id),
            checked_at: newest.map(|newest| newest.at_utc),
            in_use: self.provider_in_use(spec),
            idle_threads: u32::try_from(self.idle_threads_of(spec.id).len()).unwrap_or(u32::MAX),
            install: None,
            page: None,
        })
    }

    /// A program that was looked for and is not installed: its maker's
    /// installer when Octet has it, its page otherwise.
    fn missing_version(&self, spec: &'static ProviderSpec) -> Option<ProviderVersion> {
        if !self.updates.missing.contains(spec.id) {
            return None;
        }
        let install = upkeep::install_facts(spec).map(|facts| InstallWay {
            command: facts.command.to_string(),
            from: facts.from,
            lands: facts.lands.to_string(),
            changes: facts.changes.map(str::to_string),
        });
        let page = install.is_none().then(|| spec.page.to_string());
        Some(ProviderVersion {
            provider: spec.id.to_string(),
            busy: self.updates.updating.contains_key(spec.id),
            install,
            page,
            ..Default::default()
        })
    }

    /// Tell every window what changed of the programs since they were
    /// last told (once a window has asked).
    pub(super) fn tell_provider_versions(&mut self) {
        if !self.updates.asked || self.uis.is_empty() {
            return;
        }
        for version in self.provider_versions() {
            if self.updates.told.get(&version.provider) != Some(&version) {
                self.broadcast(&Notification::ProviderVersion(version.clone()));
                self.updates.told.insert(version.provider.clone(), version);
            }
        }
    }

    /// The switch `provider_updates` was turned: look now, or forget.
    pub(super) fn provider_updates_switched(&mut self) {
        if self.settings.provider_updates {
            self.look_for_newest(false);
        }
        self.tell_provider_versions();
    }

    /// Why `spec`'s program cannot be updated now, in one sentence: a
    /// thread of it works (runs a turn, waits for an OK, carries on by
    /// itself, or a message for it is being made ready, or a sub-agent of
    /// it works). None: it can (its idle threads are put to rest first).
    pub(super) fn provider_in_use(&self, spec: &ProviderSpec) -> Option<String> {
        let name = spec.name;
        let working = self
            .threads
            .values()
            .filter(|thread| thread.meta.target.provider == spec.id && self.thread_works(&thread.meta))
            .count();
        match working {
            0 => {}
            1 => {
                return Some(format!(
                    "{name} is working in a thread. Update it when the thread has finished."
                ))
            }
            _ => {
                return Some(format!(
                    "{name} is working in {working} threads. Update it when they have finished."
                ))
            }
        }
        None
    }

    /// A thread that works, as far as an update is concerned.
    fn thread_works(&self, meta: &ThreadMeta) -> bool {
        self.working(meta) || self.keeps_runner(&meta.id)
    }

    /// The threads of `provider` whose runner has a process (it keeps the
    /// program open, or is starting or leaving) while they do not work.
    fn idle_threads_of(&self, provider: &str) -> Vec<String> {
        self.runners
            .iter()
            .filter(|(_, slot)| !matches!(slot.phase, Phase::Starting { pid: None, .. }))
            .filter_map(|(thread, _)| self.threads.get(thread))
            .filter(|thread| thread.meta.target.provider == provider && !self.thread_works(&thread.meta))
            .map(|thread| thread.meta.id.clone())
            .collect()
    }

    /// A look at `provider`'s models or a one-off run of its program is under way.
    fn briefly_used(&self, provider: &str) -> bool {
        self.discovering.contains(provider)
            || self.updates.asks.lock().map(|asks| asks.contains_key(provider)).unwrap_or(false)
    }

    /// Put the idle threads of `provider` to rest, as a quiet thread rests
    /// by itself: its program ends, its conversation is kept, and the next
    /// message starts it again.
    fn rest_idle_threads(&mut self, spec: &ProviderSpec) {
        for thread in self.idle_threads_of(spec.id) {
            let Some(slot) = self.runners.get_mut(&thread) else { continue };
            if let Phase::Connected { conn, tx, .. } = &slot.phase {
                push(tx, &RunnerCommand::Shutdown);
                eprintln!("[{}] {thread} put to rest for the update of {}", Utc::now(), spec.name);
                slot.phase = Phase::Leaving { conn: *conn };
            }
        }
    }

    /// `provider`'s program is being updated: nothing new of it starts.
    pub(super) fn held_by_update(&self, provider: &str) -> bool {
        self.updates.updating.contains_key(provider)
    }

    /// The thread's runner would start a program that is being updated.
    pub(super) fn thread_held(&self, thread: &str) -> bool {
        self.threads.get(thread).is_some_and(|thread| self.held_by_update(&thread.meta.target.provider))
    }

    /// Count a one-off run of `provider`'s program while what is returned
    /// is kept.
    pub(super) fn using(&self, provider: &str) -> Using {
        if let Ok(mut asks) = self.updates.asks.lock() {
            *asks.entry(provider.to_string()).or_default() += 1;
        }
        Using { asks: self.updates.asks.clone(), provider: provider.to_string() }
    }

    /// Run `work` beside the loop, then carry on here with what it gave.
    fn aside<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
        then: impl FnOnce(&mut Engine, T) + Send + 'static,
    ) {
        let inbox = self.inbox.clone();
        tokio::spawn(async move {
            let produced = work.await;
            let _ = inbox.send(Msg::Then(Box::new(move |engine| then(engine, produced))));
        });
    }

    /// Read what is installed, beside the loop: where each program is, and
    /// its version when its files changed since it was last read.
    fn read_installs(&mut self, fresh: bool) {
        if self.updates.reading {
            self.updates.read_again = Some(self.updates.read_again.unwrap_or(false) || fresh);
            return;
        }
        self.updates.reading = true;
        let known: Vec<(&'static ProviderSpec, Option<(upkeep::Stamp, String)>)> = PROVIDERS
            .iter()
            .copied()
            .filter(|spec| !self.held_by_update(spec.id))
            .map(|spec| {
                let before = self.updates.installed.get(spec.id).and_then(|installed| {
                    installed.version.clone().map(|version| (installed.found.stamp.clone(), version))
                });
                (spec, before)
            })
            .collect();
        let limit = self.updates.times.version;
        self.aside(
            async move {
                let mut read = Vec::new();
                for (spec, before) in known {
                    let found = tokio::task::spawn_blocking(move || upkeep::find(spec)).await.ok().flatten();
                    let Some(found) = found else {
                        read.push((spec, None));
                        continue;
                    };
                    let version = match before {
                        Some((stamp, version)) if stamp == found.stamp => Some(version),
                        _ => upkeep::read_version(spec, &found.program, limit).await,
                    };
                    read.push((spec, Some((found, version))));
                }
                read
            },
            move |engine, read| engine.installs_read(read, fresh),
        );
    }

    fn installs_read(&mut self, read: Vec<(&'static ProviderSpec, Option<FoundRead>)>, fresh: bool) {
        self.updates.reading = false;
        for (spec, found) in read {
            // An update that began meanwhile reads its program itself.
            if self.held_by_update(spec.id) {
                continue;
            }
            match found {
                Some((found, version)) => self.keep_install(spec, found, version),
                None => self.lost_install(spec),
            }
        }
        self.look_for_newest(fresh);
        self.tell_provider_versions();
        if let Some(fresh) = self.updates.read_again.take() {
            self.read_installs(fresh);
        }
    }

    fn keep_install(&mut self, spec: &'static ProviderSpec, found: Found, version: Option<String>) {
        let way = upkeep::way(spec, &found);
        let source = upkeep::source(spec, &found.install);
        self.updates.missing.remove(spec.id);
        self.updates.installed.insert(spec.id, Installed { found, version, way, source });
    }

    /// `spec`'s program was looked for and not found.
    fn lost_install(&mut self, spec: &'static ProviderSpec) {
        self.updates.installed.remove(spec.id);
        self.updates.missing.insert(spec.id);
    }

    /// Ask the makers' pages for the newest versions that are due.
    fn look_for_newest(&mut self, fresh: bool) {
        if !self.settings.provider_updates || self.quitting.is_some() || self.stopping {
            return;
        }
        let now = Instant::now();
        let times = self.updates.times;
        let due: HashSet<Source> = self
            .updates
            .installed
            .values()
            .filter_map(|installed| installed.source.clone())
            .filter(|source| {
                !self.updates.looking.contains(source)
                    && wanted(
                        self.updates.newest.get(source),
                        self.updates.failed.get(source).copied(),
                        fresh,
                        &times,
                        now,
                    )
            })
            .collect();
        for source in due {
            self.updates.looking.insert(source.clone());
            let asked = source.clone();
            self.aside(async move { upkeep::newest(&asked, times.look).await }, move |engine, found| {
                engine.newest_found(source, found)
            });
        }
    }

    fn newest_found(&mut self, source: Source, found: Result<String>) {
        self.updates.looking.remove(&source);
        match found {
            Ok(version) => {
                self.updates.failed.remove(&source);
                self.updates
                    .newest
                    .insert(source, Newest { at: Instant::now(), at_utc: Utc::now(), version });
            }
            Err(err) => {
                // Said to nobody but the log; tried again after a rest.
                eprintln!("[{}] could not read the newest version at {}: {err:#}", Utc::now(), source.url);
                self.updates.failed.insert(source, Instant::now());
            }
        }
        self.tell_provider_versions();
    }

    /// `Request::ProviderUpdate`: run the command that updates `provider`'s
    /// program, when nothing of it runs. What it prints and how it ends are
    /// told to window `conn`.
    pub(super) fn provider_update(&mut self, conn: u64, provider: &str) -> Result<Response> {
        let Some(spec) = octet_backend::provider::resolve_provider(provider) else {
            bail!("Octet does not know a subscription called `{provider}`.");
        };
        if self.quitting.is_some() {
            bail!("Octet is being stopped.");
        }
        if self.updates.installing.contains(spec.id) {
            bail!("{} is being installed. Update it when that has finished.", spec.name);
        }
        if self.held_by_update(spec.id) {
            bail!("{} is being updated already.", spec.name);
        }
        let Some(installed) = self.updates.installed.get(spec.id) else {
            bail!("Octet has not found {} on this computer.", spec.name);
        };
        let Some(way) = installed.way.clone() else {
            bail!("Octet knows no way to update {} as it is installed here. Update it the way you installed it.", spec.name);
        };
        if let Some(why) = self.provider_in_use(spec) {
            bail!("{why}");
        }
        if self.signing_in_to(spec.id) || self.sign_in_terminal_of(spec.id) {
            bail!("{} is being signed in to. Update it when the sign-in has finished.", spec.name);
        }
        let before = installed.version.clone();
        // From here nothing new of it starts; what is idle is put to rest,
        // and the update runs once its program is closed (`settle_updates`).
        self.updates.updating.insert(spec.id, conn);
        self.updates.stops.insert(spec.id, tokio::sync::watch::channel(false).0);
        let until = Instant::now() + self.updates.times.settle;
        self.updates.settling.insert(spec.id, Settling { way, before, until });
        self.rest_idle_threads(spec);
        self.settle_updates();
        self.tell_provider_versions();
        Ok(Response::Ok)
    }

    /// The updates that wait for their program to be closed: run each once
    /// nothing of it runs any more; give up on one whose thread started
    /// working meanwhile, or whose program did not close in time. Called
    /// when an update is asked for, when a runner has gone, and every second.
    pub(super) fn settle_updates(&mut self) {
        let waiting: Vec<&'static str> = self.updates.settling.keys().copied().collect();
        for provider in waiting {
            let Some(spec) = octet_backend::provider::resolve_provider(provider) else { continue };
            let works = self
                .threads
                .values()
                .any(|thread| thread.meta.target.provider == provider && thread.meta.status.is_busy());
            let stopped = self.updates.stops.get(provider).is_some_and(|stop| *stop.borrow());
            let gave_up = if stopped {
                Some("The update was stopped before it began.".to_string())
            } else if works {
                Some(format!(
                    "{} started working in a thread, so it was not updated. Update it when the thread has finished.",
                    spec.name
                ))
            } else {
                // A runner that has connected since is put to rest too.
                self.rest_idle_threads(spec);
                if self.idle_threads_of(provider).is_empty() && !self.briefly_used(provider) {
                    if let Some(settling) = self.updates.settling.remove(provider) {
                        self.run_update(spec, settling.way, settling.before);
                    }
                    continue;
                }
                let late = self
                    .updates
                    .settling
                    .get(provider)
                    .is_some_and(|settling| Instant::now() >= settling.until);
                late.then(|| {
                    format!(
                        "{} did not close in time, so it was not updated. Try again in a moment.",
                        spec.name
                    )
                })
            };
            if let Some(text) = gave_up {
                eprintln!("[{}] the update of {} was given up: {text}", Utc::now(), spec.name);
                self.updates.settling.remove(provider);
                let version =
                    self.updates.installed.get(provider).and_then(|installed| installed.version.clone());
                self.tell_update(provider, Vec::new(), Some(ProviderUpdateEnd { ok: false, version, text }));
                self.updates.updating.remove(provider);
                self.updates.stops.remove(provider);
                self.tell_provider_versions();
                self.start_next_runners();
            }
        }
    }

    /// Run the update now: nothing of its program runs.
    fn run_update(&mut self, spec: &'static ProviderSpec, way: Way, before: Option<String>) {
        eprintln!("[{}] updating {} with `{}`", Utc::now(), spec.name, way.shown);
        let (limit, version_limit) = (self.updates.times.update, self.updates.times.version);
        let stop = self.upkeep_stop(spec.id);
        let inbox = self.inbox.clone();
        self.aside(
            async move {
                let ended = upkeep::run(&way, limit, stop, move |line| {
                    let _ = inbox.send(Msg::Then(Box::new(move |engine| engine.update_said(spec, line))));
                })
                .await;
                // The program as it is now, and its version read again.
                let found = tokio::task::spawn_blocking(move || upkeep::find(spec)).await.ok().flatten();
                let version = match &found {
                    Some(found) => upkeep::read_version(spec, &found.program, version_limit).await,
                    None => None,
                };
                (ended, found, version)
            },
            move |engine, (ended, found, version)| engine.update_ended(spec, ended, found, version, before),
        );
    }

    fn tell_update(&self, provider: &str, lines: Vec<String>, end: Option<ProviderUpdateEnd>) {
        let Some(conn) = self.updates.updating.get(provider) else { return };
        let progress = ProviderUpdateProgress { provider: provider.to_string(), lines, end };
        if let Some(ui) = self.uis.get(conn) {
            push(&ui.tx, &EngineFrame::Notify(Notification::ProviderUpdate(progress)));
        }
    }

    fn update_said(&mut self, spec: &'static ProviderSpec, line: String) {
        self.tell_update(spec.id, vec![line], None);
    }

    fn update_ended(
        &mut self,
        spec: &'static ProviderSpec,
        ended: Ended,
        found: Option<Found>,
        version: Option<String>,
        before: Option<String>,
    ) {
        let name = spec.name;
        let newest = self.provider_version(spec).and_then(|known| known.newest);
        let ok = ended == Ended::Exited(Some(0));
        let text = match (&ended, &version) {
            (Ended::Exited(Some(0)), None) => {
                format!("The update ended, but Octet could not read the version of {name} afterwards.")
            }
            (Ended::Exited(Some(0)), Some(now)) => match &before {
                Some(before)
                    if !newer_version(now, before)
                        && newest.as_ref().is_some_and(|newest| newer_version(newest, now)) =>
                {
                    format!("{name} is still {now}. The new version may not be out for this kind of install yet; try again later.")
                }
                Some(before) if !newer_version(now, before) => format!("{name} is up to date ({now})."),
                _ => format!("Updated to {now}."),
            },
            (Ended::Exited(code), _) => format!(
                "The update did not work{}. What it printed is above.",
                code.map(|code| format!(" (it ended with code {code})")).unwrap_or_default()
            ),
            (Ended::TimedOut, _) => format!(
                "The update took longer than {} and was stopped, with everything it started.",
                in_words(self.updates.times.update)
            ),
            (Ended::Stopped, _) => "The update was stopped, with everything it started.".to_string(),
            (Ended::NotStarted(why), _) => format!("The update could not be started. {why}"),
        };
        eprintln!("[{}] the update of {name} ended: {text}", Utc::now());
        self.tell_update(spec.id, Vec::new(), Some(ProviderUpdateEnd { ok, version: version.clone(), text }));
        self.updates.updating.remove(spec.id);
        self.updates.stops.remove(spec.id);
        match found {
            Some(found) => self.keep_install(spec, found, version),
            None => self.lost_install(spec),
        }
        self.tell_provider_versions();
        // What waited for it starts now; its models may have changed.
        self.start_next_runners();
        if ok {
            self.refresh_catalog(spec.id, true);
        }
    }

    /// An update is running (the engine stays for it; one whose window
    /// went carries on, and nobody is told how it ended).
    pub(super) fn updates_under_way(&self) -> bool {
        !self.updates.updating.is_empty()
    }

    /// What stops `provider`'s install or update under way.
    fn upkeep_stop(&self, provider: &str) -> upkeep::Stop {
        match self.updates.stops.get(provider) {
            Some(stop) => stop.subscribe(),
            // (Nothing can stop it: its sender is gone at once.)
            None => tokio::sync::watch::channel(false).1,
        }
    }

    /// `Request::ProviderInstallCancel`: stop `provider`'s install or
    /// update under way, with everything it started. How it ended is told
    /// as usual, once it has.
    pub(super) fn provider_install_cancel(&mut self, provider: &str) -> Result<Response> {
        let Some(spec) = octet_backend::provider::resolve_provider(provider) else {
            bail!("Octet does not know a subscription called `{provider}`.");
        };
        if let Some(stop) = self.updates.stops.get(spec.id) {
            eprintln!("[{}] the install or update of {} is being stopped", Utc::now(), spec.name);
            stop.send_replace(true);
        }
        // An update that still waits for its program to close gives up now.
        self.settle_updates();
        Ok(Response::Ok)
    }

    /// Octet is being stopped: so is every install and update under way.
    pub(super) fn stop_upkeep(&mut self) {
        for stop in self.updates.stops.values() {
            stop.send_replace(true);
        }
        self.settle_updates();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn times() -> Times {
        Times {
            keep: KEEP,
            fresh: FRESH,
            rest: REST,
            look: LOOK_LIMIT,
            version: VERSION_LIMIT,
            update: UPDATE_LIMIT,
            settle: SETTLE_LIMIT,
            fetch: FETCH_LIMIT,
        }
    }

    #[test]
    fn the_newest_version_is_looked_for_every_six_hours_and_after_five_minutes_when_fresh() {
        let (times, now) = (times(), Instant::now() + Duration::from_secs(24 * 60 * 60));
        let found = |ago: u64| Newest {
            at: now - Duration::from_secs(ago),
            at_utc: Utc::now(),
            version: "1.0.0".into(),
        };
        // Never looked: look.
        assert!(wanted(None, None, false, &times, now));
        // Found a minute ago: not even when fresh.
        assert!(!wanted(Some(&found(60)), None, true, &times, now));
        // Found ten minutes ago: only when fresh.
        assert!(!wanted(Some(&found(600)), None, false, &times, now));
        assert!(wanted(Some(&found(600)), None, true, &times, now));
        // Found five hours ago: kept; six hours: looked for again.
        assert!(!wanted(Some(&found(5 * 3600)), None, false, &times, now));
        assert!(wanted(Some(&found(6 * 3600)), None, false, &times, now));
        // A page that could not be read rests a quarter of an hour, fresh or not.
        assert!(!wanted(None, Some(now - Duration::from_secs(60)), true, &times, now));
        assert!(!wanted(Some(&found(7 * 3600)), Some(now - Duration::from_secs(60)), true, &times, now));
        assert!(wanted(None, Some(now - Duration::from_secs(16 * 60)), false, &times, now));
    }

    #[test]
    fn times_are_said_in_words() {
        assert_eq!(in_words(Duration::from_secs(600)), "10 minutes");
        assert_eq!(in_words(Duration::from_secs(60)), "a minute");
        assert_eq!(in_words(Duration::from_secs(30)), "30 seconds");
        assert_eq!(in_words(Duration::from_secs(90)), "90 seconds");
    }
}
