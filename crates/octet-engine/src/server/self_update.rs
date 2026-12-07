//! Octet's own self-update inside the engine (capability `self_update`).
//!
//! Each running engine can:
//! - check GitHub for a newer signed release on demand (`Request::OctetUpdateCheck`);
//! - download, verify against Octet's release key, install side-by-side and
//!   hand over to the new version (`Request::OctetUpdate`), from this computer
//!   or from another device through Connect;
//! - keep itself up to date automatically in the background while
//!   `Settings::auto_update` is on (the default), without interrupting running
//!   threads or active transfers.
//!
//! Nothing runs on the engine's loop: network calls, signature checks and file
//! copies run off the loop (`spawn_blocking`), one at a time.

use std::time::{Duration, Instant};

use anyhow::anyhow;
use chrono::Utc;
use octet_accounts::secrets;
use octet_core::paths::Paths;
use octet_core::proto::{Notification, OctetUpdatePhase, OctetUpdateStatus, Response};
use octet_update::release::{self, Source};

use super::{Engine, Reply};

/// Delay after engine start before the first automatic update check.
const FIRST_CHECK: Duration = Duration::from_secs(30);
/// Time between automatic update checks.
const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// Retry interval after a transient network error during an automatic check.
const RETRY_AFTER: Duration = Duration::from_secs(30 * 60);
/// Grace window after answering `Request::OctetUpdate` so the response and
/// final notice flush to local and Connect windows before the engine exits.
const HANDOFF_DELAY: Duration = Duration::from_millis(350);

fn debug_secs(name: &str, default: Duration) -> Duration {
    #[cfg(debug_assertions)]
    if let Some(secs) = std::env::var(name).ok().and_then(|v| v.parse::<u64>().ok()) {
        return Duration::from_secs(secs);
    }
    #[cfg(not(debug_assertions))]
    let _ = name;
    default
}

/// What an off-loop check found.
struct CheckOutcome {
    available: Option<String>,
    installed: Option<String>,
    checked_at: Option<chrono::DateTime<Utc>>,
    error: Option<String>,
}

/// What an off-loop install came to.
enum InstallOutcome {
    /// A newer version was downloaded, verified and installed on disk.
    Installed { version: String, checked_at: chrono::DateTime<Utc> },
    /// Already up to date (nothing newer published).
    UpToDate { checked_at: chrono::DateTime<Utc> },
    /// Failed before installing; nothing on disk changed.
    Failed { error: String, transient: bool },
}

pub(super) struct SelfUpdate {
    status: OctetUpdateStatus,
    in_flight: bool,
    check_waiters: Vec<Reply>,
    update_waiters: Vec<Reply>,
    /// Next time an automatic background check may run.
    next_auto: Instant,
    /// An automatic update installed a newer version on disk and is waiting
    /// for a quiet moment to restart the engine into it.
    pending_auto_restart: bool,
    /// Scheduled moment to stop this engine and hand over to the new version.
    restart_at: Option<Instant>,
    /// Whether this engine has already started its handover shutdown.
    restarting: bool,
}

impl SelfUpdate {
    pub(super) fn load(paths: &Paths) -> Self {
        let current = octet_core::version().to_string();
        let saved = release::load_check(paths);
        let available = saved.latest.filter(|latest| octet_update::is_newer(latest, &current));
        let installed =
            octet_core::proc::current_version(paths).filter(|ver| octet_update::is_newer(ver, &current));
        let first = debug_secs("OCTET_AUTO_UPDATE_FIRST_SECS", FIRST_CHECK);
        Self {
            status: OctetUpdateStatus {
                current,
                available: installed.clone().or(available),
                installed,
                phase: OctetUpdatePhase::Idle,
                error: None,
                checked_at: saved.checked_at,
            },
            in_flight: false,
            check_waiters: Vec::new(),
            update_waiters: Vec::new(),
            next_auto: Instant::now() + first,
            pending_auto_restart: false,
            restart_at: None,
            restarting: false,
        }
    }

    pub(super) fn under_way(&self) -> bool {
        self.in_flight || self.restart_at.is_some()
    }

    pub(super) fn nudge_auto(&mut self) {
        let soon = Instant::now() + Duration::from_secs(2);
        if self.next_auto > soon {
            self.next_auto = soon;
        }
    }
}

fn read_installed_newer(paths: &Paths, current: &str) -> Option<String> {
    octet_core::proc::current_version(paths).filter(|ver| octet_update::is_newer(ver, current))
}

fn run_check(paths: &Paths, now: bool) -> CheckOutcome {
    let current = octet_core::version();
    let installed = read_installed_newer(paths, current);
    let source = Source::new(secrets::update_token(paths));
    if !now {
        let available = release::check_if_due(paths, &source);
        let saved = release::load_check(paths);
        return CheckOutcome {
            available: installed.clone().or(available),
            installed,
            checked_at: saved.checked_at,
            error: None,
        };
    }
    match source.latest() {
        Ok(found) => {
            let version = found.version().to_string();
            release::save_check(paths, &version);
            let checked_at = Some(Utc::now());
            let available = octet_update::is_newer(&version, current).then_some(version);
            CheckOutcome {
                available: available.or_else(|| installed.clone()),
                installed,
                checked_at,
                error: None,
            }
        }
        Err(err) => {
            let saved = release::load_check(paths);
            let available = installed
                .clone()
                .or_else(|| saved.latest.filter(|latest| octet_update::is_newer(latest, current)));
            CheckOutcome {
                available,
                installed,
                checked_at: saved.checked_at,
                error: Some(format!("{err:#}")),
            }
        }
    }
}

fn run_install(paths: &Paths) -> InstallOutcome {
    let current = octet_core::version();
    let source = Source::new(secrets::update_token(paths));
    let found = match source.latest() {
        Ok(found) => found,
        Err(err) => {
            return InstallOutcome::Failed {
                error: format!("{err:#}"),
                transient: release::unreachable(&err),
            };
        }
    };
    let version = found.version().to_string();
    let checked_at = Utc::now();
    release::save_check(paths, &version);
    if !octet_update::is_newer(&version, current) {
        return InstallOutcome::UpToDate { checked_at };
    }
    // Already downloaded and installed on disk? Reuse it without downloading again.
    if read_installed_newer(paths, current).as_deref() == Some(version.as_str()) {
        return InstallOutcome::Installed { version, checked_at };
    }
    match source.download_and_install(paths, &found) {
        Ok(_) => InstallOutcome::Installed { version, checked_at },
        Err(err) => {
            InstallOutcome::Failed { error: format!("{err:#}"), transient: release::unreachable(&err) }
        }
    }
}

impl Engine {
    /// `Request::OctetUpdateCheck`: report current self-update status, checking
    /// GitHub right away when `now` is true.
    pub(super) fn octet_update_check(&mut self, reply: Reply, now: bool) -> anyhow::Result<Option<Response>> {
        if !now {
            // Refresh `installed` in case `octet update` ran on disk outside the engine.
            if let Some(ver) = read_installed_newer(&self.paths, &self.self_update.status.current) {
                self.self_update.status.installed = Some(ver.clone());
                if self.self_update.status.available.is_none() {
                    self.self_update.status.available = Some(ver);
                }
            }
            let snapshot = self.self_update.status.clone();
            // Trigger a quiet background check if idle and due.
            if !self.self_update.in_flight && self.self_update.restart_at.is_none() {
                self.start_check(false, false);
            }
            return Ok(Some(Response::OctetUpdate(snapshot)));
        }

        if self.self_update.restart_at.is_some() {
            return Ok(Some(Response::OctetUpdate(self.self_update.status.clone())));
        }
        self.self_update.check_waiters.push(reply);
        if !self.self_update.in_flight {
            self.start_check(true, true);
        }
        Ok(None)
    }

    /// `Request::OctetUpdate`: install the newest signed Octet release (or hand
    /// over right away if already installed on disk) and restart the engine
    /// cleanly without interrupting running threads.
    pub(super) fn octet_update(&mut self, reply: Reply) -> anyhow::Result<Option<Response>> {
        if self.quitting.is_some() || self.stopping {
            return Err(anyhow!("Octet is being stopped."));
        }
        if self.self_update.restart_at.is_some() {
            return Ok(Some(Response::OctetUpdate(self.self_update.status.clone())));
        }
        // Already downloaded and verified on disk: hand over immediately.
        if let Some(ver) = read_installed_newer(&self.paths, &self.self_update.status.current) {
            self.self_update.status.installed = Some(ver.clone());
            self.self_update.status.available = Some(ver);
            self.self_update.status.error = None;
            self.schedule_handoff();
            return Ok(Some(Response::OctetUpdate(self.self_update.status.clone())));
        }
        self.self_update.update_waiters.push(reply);
        if !self.self_update.in_flight {
            self.start_install(false);
        }
        Ok(None)
    }

    /// Called every second from `Engine::tick`.
    pub(super) fn check_self_update(&mut self, now: Instant) {
        if self.quitting.is_some() || self.stopping {
            return;
        }
        if let Some(at) = self.self_update.restart_at {
            if now >= at && !self.self_update.restarting {
                self.self_update.restarting = true;
                self.restart_for_update = true;
                self.broadcast(&Notification::Stopping { for_update: true });
                self.stop_upkeep();
                self.stopping = true;
            }
            return;
        }
        if self.self_update.pending_auto_restart && !self.busy_for_auto_restart() {
            self.self_update.pending_auto_restart = false;
            self.schedule_handoff();
            return;
        }
        if !self.settings.auto_update || self.self_update.in_flight {
            return;
        }
        if now < self.self_update.next_auto {
            return;
        }
        // If a newer version is already installed on disk, do not re-download.
        if let Some(ver) = read_installed_newer(&self.paths, &self.self_update.status.current) {
            self.self_update.status.installed = Some(ver.clone());
            self.self_update.status.available = Some(ver);
            self.self_update.next_auto = now + debug_secs("OCTET_AUTO_UPDATE_EVERY_SECS", CHECK_EVERY);
            if !self.busy_for_auto_restart() {
                self.schedule_handoff();
            } else {
                self.self_update.pending_auto_restart = true;
                self.broadcast_self_update();
            }
            return;
        }
        self.start_install(true);
    }

    /// Whether an automatic restart should wait (a short-lived transfer, sign-in
    /// or install is running, or a desktop window is open right now). Running
    /// threads and terminals survive an engine restart and never block it.
    fn busy_for_auto_restart(&self) -> bool {
        let short_job = !self.clones.is_empty()
            || self.packs_under_way()
            || self.takes.under_way()
            || !self.sign_ins.is_empty()
            || self.updates_under_way()
            || self.deletions_under_way()
            || self.browser.download.running;
        if short_job {
            return true;
        }
        // On a computer with the desktop app installed, never close an open
        // window out from under the user during a background auto-update: keep
        // the new version ready on disk until no interactive window is connected
        // (or the user clicks Restart / another device asks to update).
        octet_update::install::desktop_installed(&self.paths) && self.uis.values().any(|ui| !ui.background)
    }

    fn schedule_handoff(&mut self) {
        self.self_update.status.phase = OctetUpdatePhase::Restarting;
        self.self_update.status.error = None;
        self.self_update.restart_at = Some(Instant::now() + HANDOFF_DELAY);
        self.broadcast_self_update();
    }

    fn broadcast_self_update(&self) {
        self.broadcast(&Notification::OctetUpdate(self.self_update.status.clone()));
    }

    fn start_check(&mut self, now: bool, loud: bool) {
        self.self_update.in_flight = true;
        if loud {
            self.self_update.status.phase = OctetUpdatePhase::Checking;
            self.self_update.status.error = None;
            self.broadcast_self_update();
        }
        let paths = self.paths.clone();
        self.off_loop(
            move || Ok(run_check(&paths, now)),
            move |engine, outcome| engine.finish_check(outcome, loud),
        );
    }

    fn finish_check(&mut self, outcome: anyhow::Result<CheckOutcome>, loud: bool) {
        self.self_update.in_flight = false;
        self.self_update.status.phase = OctetUpdatePhase::Idle;
        let check_waiters = std::mem::take(&mut self.self_update.check_waiters);
        match outcome {
            Ok(got) => {
                self.self_update.status.available = got.available;
                self.self_update.status.installed = got.installed;
                if got.checked_at.is_some() {
                    self.self_update.status.checked_at = got.checked_at;
                }
                if loud {
                    self.self_update.status.error = got.error.clone();
                }
                self.broadcast_self_update();
                let snapshot = self.self_update.status.clone();
                for waiter in check_waiters {
                    match &got.error {
                        Some(err) if loud => self.answer(waiter, Err(anyhow!("{err}"))),
                        _ => self.answer(waiter, Ok(Response::OctetUpdate(snapshot.clone()))),
                    }
                }
            }
            Err(err) => {
                let text = format!("{err:#}");
                if loud {
                    self.self_update.status.error = Some(text.clone());
                }
                self.broadcast_self_update();
                for waiter in check_waiters {
                    self.answer(waiter, Err(anyhow!("{text}")));
                }
            }
        }
        // If an explicit update arrived while checking, start it now.
        if !self.self_update.update_waiters.is_empty() && self.self_update.restart_at.is_none() {
            self.start_install(false);
        }
    }

    fn start_install(&mut self, automatic: bool) {
        self.self_update.in_flight = true;
        if !automatic {
            self.self_update.status.phase = OctetUpdatePhase::Updating;
            self.self_update.status.error = None;
            self.broadcast_self_update();
        }
        let paths = self.paths.clone();
        self.off_loop(
            move || Ok(run_install(&paths)),
            move |engine, outcome| engine.finish_install(outcome, automatic),
        );
    }

    fn finish_install(&mut self, outcome: anyhow::Result<InstallOutcome>, automatic: bool) {
        self.self_update.in_flight = false;
        let update_waiters = std::mem::take(&mut self.self_update.update_waiters);
        let check_waiters = std::mem::take(&mut self.self_update.check_waiters);
        let explicitly_asked = !automatic || !update_waiters.is_empty();
        let every = debug_secs("OCTET_AUTO_UPDATE_EVERY_SECS", CHECK_EVERY);
        let retry = debug_secs("OCTET_AUTO_UPDATE_RETRY_SECS", RETRY_AFTER);

        match outcome {
            Ok(InstallOutcome::Installed { version, checked_at }) => {
                eprintln!("[{}] installed Octet {version}", Utc::now());
                self.self_update.status.available = Some(version.clone());
                self.self_update.status.installed = Some(version);
                self.self_update.status.checked_at = Some(checked_at);
                self.self_update.status.error = None;
                self.self_update.next_auto = Instant::now() + every;
                if explicitly_asked || !self.busy_for_auto_restart() {
                    self.schedule_handoff();
                } else {
                    self.self_update.status.phase = OctetUpdatePhase::Idle;
                    self.self_update.pending_auto_restart = true;
                    self.broadcast_self_update();
                }
                let snapshot = self.self_update.status.clone();
                for waiter in update_waiters.into_iter().chain(check_waiters) {
                    self.answer(waiter, Ok(Response::OctetUpdate(snapshot.clone())));
                }
            }
            Ok(InstallOutcome::UpToDate { checked_at }) => {
                self.self_update.status.available = None;
                self.self_update.status.installed = None;
                self.self_update.status.checked_at = Some(checked_at);
                self.self_update.status.phase = OctetUpdatePhase::Idle;
                if explicitly_asked {
                    self.self_update.status.error = None;
                }
                self.self_update.next_auto = Instant::now() + every;
                self.broadcast_self_update();
                let snapshot = self.self_update.status.clone();
                for waiter in update_waiters.into_iter().chain(check_waiters) {
                    self.answer(waiter, Ok(Response::OctetUpdate(snapshot.clone())));
                }
            }
            Ok(InstallOutcome::Failed { error, transient }) => {
                self.self_update.status.phase = OctetUpdatePhase::Idle;
                self.self_update.next_auto = Instant::now() + if transient { retry } else { every };
                if explicitly_asked {
                    self.self_update.status.error = Some(error.clone());
                    self.broadcast_self_update();
                }
                for waiter in update_waiters {
                    self.answer(waiter, Err(anyhow!("{error}")));
                }
                let snapshot = self.self_update.status.clone();
                for waiter in check_waiters {
                    self.answer(waiter, Ok(Response::OctetUpdate(snapshot.clone())));
                }
            }
            Err(err) => {
                let error = format!("{err:#}");
                self.self_update.status.phase = OctetUpdatePhase::Idle;
                self.self_update.next_auto = Instant::now() + retry;
                if explicitly_asked {
                    self.self_update.status.error = Some(error.clone());
                    self.broadcast_self_update();
                }
                for waiter in update_waiters {
                    self.answer(waiter, Err(anyhow!("{error}")));
                }
                let snapshot = self.self_update.status.clone();
                for waiter in check_waiters {
                    self.answer(waiter, Ok(Response::OctetUpdate(snapshot.clone())));
                }
            }
        }
    }
}
