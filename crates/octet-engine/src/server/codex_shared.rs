//! The Codex accounts on this computer share one store of conversations
//! (`octet_backend::codex_store`), so that a thread that moves to another
//! of them carries on in the same Codex conversation.
//!
//! The engine joins the accounts: only the Codex accounts Octet signed in
//! itself (their folder is one of Octet's own profiles; the login the user
//! already had is never touched), only from the moment there are two of
//! them, only while the switch `codex-shared` is on, and only while no
//! Codex of the account runs (no runner of a thread that had the account,
//! no model list, identity check or one-off answer of this engine's). A
//! join is file work, done off the loop; an account that cannot join yet is
//! tried again later. A join that was stopped half-way (the engine ended)
//! is finished, or undone, when the engine starts, before any Codex is.
//!
//! What the account lists say of each Codex account (`Account::sharing`)
//! is filled in here, on the copies that are shown, never stored.

use std::sync::Mutex;

use octet_backend::codex_store::{self, Joined};
use octet_core::model::CodexSharing;

use super::*;

/// How soon an account that could not join is tried again.
const APART_AGAIN: Duration = Duration::from_secs(600);

/// Why an account keeps its conversations apart, as the end of a sentence.
const EXISTING_LOGIN: &str =
    "it uses your own Codex folder (the login you already had before Octet) and is left as it is";
const SWITCHED_OFF: &str = "sharing is switched off on this computer (octet settings codex-shared)";
const ONLY_EXISTING: &str =
    "the only other Codex account is the login you already had, whose folder Octet leaves as it is";
const WAITING: &str = "it joins as soon as its Codex has stopped";
const SOON: &str = "it joins in a moment";

#[derive(Default)]
pub(super) struct CodexShared {
    /// The Codex accounts each thread's runner was given, until the runner
    /// has gone: a runner may still have the Codex of an account its
    /// thread has since moved away from.
    used: Mutex<HashMap<String, HashSet<String>>>,
    /// The accounts that share their conversations (as last found).
    shared: HashSet<String>,
    /// Those that could not join, and why.
    apart: HashMap<String, String>,
    /// When each account is looked at again.
    next_try: HashMap<String, Instant>,
    /// Those that are waiting for their Codex to stop.
    waiting: HashSet<String>,
    /// A join is under way, off the loop.
    joining: bool,
}

impl CodexShared {
    /// What was found when the engine started: a join that was stopped is
    /// finished (or undone), and which accounts share. Before the loop
    /// runs and before any Codex is started (a few small files).
    pub(super) fn load(paths: &Paths, accounts: &[Account]) -> Self {
        let store = codex_store::Store::of(paths);
        match store.recover() {
            codex_store::Recovered::Nothing => {}
            codex_store::Recovered::Finished(line) | codex_store::Recovered::Failed(line) => {
                eprintln!("[{}] Codex accounts' shared conversations: {line}", Utc::now());
            }
        }
        let mut found = Self::default();
        for account in accounts.iter().filter(|account| eligible(paths, account)) {
            let Some(profile) = account.profile_dir.as_deref() else { continue };
            codex_store::unmark_joining(profile);
            if store.shares(profile) {
                found.shared.insert(account.id.clone());
            }
        }
        found
    }

    fn used(&self) -> std::sync::MutexGuard<'_, HashMap<String, HashSet<String>>> {
        self.used.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Whether the account is one the engine may join: a Codex account whose
/// folder is one of Octet's own profiles.
fn eligible(paths: &Paths, account: &Account) -> bool {
    account.provider == octet_backend::provider::CODEX.id
        && account.profile_dir.as_deref().is_some_and(|dir| dir.starts_with(paths.profiles_dir()))
}

/// A Codex subscription (one that says whether it shares, when there are
/// others: `Engine::shown_accounts`).
fn codex_subscription(account: &Account) -> bool {
    account.provider == octet_backend::provider::CODEX.id && account.kind == AccountKind::Subscription
}

/// A debug build joins nothing while `OCTET_CODEX_JOINS` is `off` (the
/// tests that are not about sharing set it, so that two Codex accounts of
/// theirs stay as they always were).
fn joins_held() -> bool {
    cfg!(debug_assertions) && std::env::var("OCTET_CODEX_JOINS").is_ok_and(|value| value == "off")
}

/// The step a debug build stops the whole engine at in the middle of a
/// join (`OCTET_CODEX_JOIN_STOP`, for the tests): it ends at once, as if
/// the computer had been switched off there.
fn stop_point() -> impl Fn(&str) + Send + 'static {
    #[cfg(debug_assertions)]
    let wanted = std::env::var("OCTET_CODEX_JOIN_STOP").ok().filter(|step| !step.is_empty());
    move |step: &str| {
        #[cfg(debug_assertions)]
        if wanted.as_deref() == Some(step) {
            eprintln!("[{}] stopping in the middle of a join, at {step} (OCTET_CODEX_JOIN_STOP)", Utc::now());
            std::process::exit(3);
        }
        let _ = step;
    }
}

impl Engine {
    /// A runner of `thread` is given `config`: while it runs, the Codex
    /// account in it counts as in use.
    pub(super) fn codex_given(&self, thread: &str, config: &RunnerConfig) {
        if config.target.provider != octet_backend::provider::CODEX.id {
            return;
        }
        if let Some(account) = &config.account {
            self.codex_shared.used().entry(thread.to_string()).or_default().insert(account.id.clone());
        }
    }

    /// The runner of `thread` has gone, with whatever Codex it had.
    pub(super) fn codex_runner_gone(&mut self, thread: &str) {
        self.codex_shared.used().remove(thread);
    }

    /// Whether a Codex of the account may be running: a runner of a thread
    /// that is on it, or that was given it.
    fn codex_busy(&self, account: &str) -> bool {
        let used = self.codex_shared.used();
        self.runners.keys().any(|thread| {
            self.threads.get(thread).is_some_and(|snapshot| snapshot.meta.account.as_deref() == Some(account))
                || used.get(thread).is_some_and(|accounts| accounts.contains(account))
        })
    }

    /// The Codex accounts the engine may join.
    fn codex_eligible(&self) -> Vec<&Account> {
        self.accounts.iter().filter(|account| eligible(&self.paths, account)).collect()
    }

    /// Join the next Codex account that can be (once a second). Nothing
    /// while there is only one, or the switch is off.
    pub(super) fn check_codex_shared(&mut self, now: Instant) {
        // (Not before the runners that were already working have found
        // this engine again: one of them may have an account's Codex.)
        if self.codex_shared.joining || !self.reconciled || !self.settings.codex_shared || joins_held() {
            return;
        }
        {
            let used = &mut *self.codex_shared.used.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            used.retain(|thread, _| self.runners.contains_key(thread));
        }
        let eligible = self.codex_eligible();
        if eligible.len() < 2 {
            return;
        }
        let candidates: Vec<(String, PathBuf)> = eligible
            .iter()
            .filter(|account| !self.codex_shared.shared.contains(&account.id))
            // (One that could not join is tried again only after a while.)
            .filter(|account| self.codex_shared.next_try.get(&account.id).is_none_or(|at| *at <= now))
            .filter_map(|account| Some((account.id.clone(), account.profile_dir.clone()?)))
            .collect();
        let mut waiting_changed = false;
        // In the order the accounts were added, so that the first one's
        // conversations become the store; one whose Codex runs holds the
        // later ones back until it has stopped.
        for (id, profile) in candidates {
            // (Held while a Codex of it runs in this engine.)
            let hold = match self.codex_busy(&id) {
                true => None,
                false => codex_store::hold_for_join(&profile),
            };
            let Some(hold) = hold else {
                waiting_changed |= self.codex_shared.waiting.insert(id);
                break;
            };
            // A runner started from now on waits for the join before its
            // Codex starts (one tiny file).
            if let Err(err) = codex_store::mark_joining(&profile) {
                self.codex_shared
                    .apart
                    .insert(id.clone(), format!("Octet could not write in its folder ({err})"));
                self.codex_shared.next_try.insert(id, now + APART_AGAIN);
                waiting_changed = true;
                continue;
            }
            self.codex_shared.waiting.remove(&id);
            self.codex_shared.joining = true;
            let store = codex_store::Store::of(&self.paths);
            let stop = stop_point();
            self.off_loop(
                move || {
                    let joined = store.join(&profile, &stop);
                    codex_store::unmark_joining(&profile);
                    drop(hold);
                    Ok(joined)
                },
                move |engine, joined| {
                    engine.codex_joined(&id, joined.unwrap_or_else(|err| Joined::No(format!("{err:#}"))))
                },
            );
            // One at a time.
            break;
        }
        if waiting_changed {
            self.accounts_changed();
        }
    }

    /// What joining an account came to.
    fn codex_joined(&mut self, account: &str, joined: Joined) {
        self.codex_shared.joining = false;
        let label =
            self.account(account).map(|found| found.label.clone()).unwrap_or_else(|_| account.to_string());
        match joined {
            Joined::Yes => {
                if self.codex_shared.shared.insert(account.to_string()) {
                    eprintln!("[{}] the Codex account {label} shares its conversations now", Utc::now());
                }
                self.codex_shared.apart.remove(account);
                self.codex_shared.next_try.remove(account);
            }
            Joined::No(why) => {
                if self.codex_shared.apart.get(account) != Some(&why) {
                    eprintln!(
                        "[{}] the Codex account {label} keeps its conversations apart: {why}",
                        Utc::now()
                    );
                }
                self.codex_shared.apart.insert(account.to_string(), why);
                self.codex_shared.next_try.insert(account.to_string(), Instant::now() + APART_AGAIN);
            }
        }
        self.accounts_changed();
    }

    /// An account was added or removed: look at the others again at once.
    pub(super) fn codex_accounts_changed(&mut self, removed: Option<&str>) {
        if let Some(removed) = removed {
            self.codex_shared.shared.remove(removed);
            self.codex_shared.apart.remove(removed);
            self.codex_shared.waiting.remove(removed);
        }
        self.codex_shared.next_try.clear();
    }

    /// Take the links of an account that is being removed away before its
    /// folder goes: the conversations in the store stay, for the other
    /// accounts and for later. Says where they are when no account shares
    /// them any more.
    pub(super) fn codex_account_removed(&mut self, removed: &Account) {
        let Some(dir) = removed.profile_dir.as_deref() else { return };
        if let Err(err) = codex_store::Store::detach(dir) {
            eprintln!("[{}] could not take the links of {} away: {err}", Utc::now(), dir.display());
        }
        let was_shared = self.codex_shared.shared.contains(&removed.id);
        self.codex_accounts_changed(Some(&removed.id));
        if was_shared && self.codex_shared.shared.is_empty() {
            eprintln!(
                "[{}] no Codex account shares the conversations any more; they stay in {}",
                Utc::now(),
                codex_store::Store::of(&self.paths).root().display()
            );
        }
    }

    /// The accounts as the windows are shown them: with two or more Codex
    /// accounts on this computer, each says whether it shares its
    /// conversations. With one (Octet's or the login the user already had)
    /// nothing is said: there is nothing to share with, and the account
    /// looks as it always did. Each also says whether its limits can be
    /// read without a thread (`usage_check`).
    ///
    /// Every account the engine hands a window or a client goes through
    /// here or [`Engine::shown_account`], so each says the same of it.
    pub(super) fn shown_accounts(&self) -> Vec<Account> {
        let (several, joinable) = self.showing();
        self.accounts.iter().map(|account| self.show(account, several, joinable)).collect()
    }

    /// One account as [`Engine::shown_accounts`] shows it: the one answer
    /// to a request about it, or the account a finished sign-in added.
    pub(super) fn shown_account(&self, account: &Account) -> Account {
        let (several, joinable) = self.showing();
        self.show(account, several, joinable)
    }

    /// Whether there are two or more Codex accounts here, and how many of
    /// them Octet may join.
    fn showing(&self) -> (bool, usize) {
        let several = self.accounts.iter().filter(|account| codex_subscription(account)).count() >= 2;
        (several, self.codex_eligible().len())
    }

    /// What is filled in on an account shown (never stored).
    fn show(&self, account: &Account, several: bool, joinable: usize) -> Account {
        let mut shown = account.clone();
        shown.sharing =
            (several && codex_subscription(account)).then(|| self.codex_sharing(account, joinable));
        shown.usage_check = self.usage_checkable(account);
        shown.signed_out = self.usage_checks.signed_out.contains(&account.id);
        shown.usage_check_failed = self.usage_checks.failed.contains(&account.id);
        if shown.kind == AccountKind::ApiKey && shown.spend.is_none() {
            if let Some(&used) = self.account_costs.get(&shown.id) {
                shown.spend = Some(octet_core::model::AccountSpend {
                    used: Some(used),
                    limit: None,
                    remaining: None,
                    currency: "USD".into(),
                    period: None,
                });
            }
        }
        shown
    }

    /// What a Codex account says, when there are others: `joinable` is how
    /// many of them Octet may join.
    fn codex_sharing(&self, account: &Account, joinable: usize) -> CodexSharing {
        let apart = |why: &str| CodexSharing::Apart { why: why.to_string() };
        if !eligible(&self.paths, account) {
            return apart(EXISTING_LOGIN);
        }
        if self.codex_shared.shared.contains(&account.id) {
            return CodexSharing::Shared;
        }
        if !self.settings.codex_shared {
            return apart(SWITCHED_OFF);
        }
        if let Some(why) = self.codex_shared.apart.get(&account.id) {
            return apart(why);
        }
        if joinable < 2 {
            // (There are others, so they are the login the user had.)
            return apart(ONLY_EXISTING);
        }
        if self.codex_shared.waiting.contains(&account.id) {
            return apart(WAITING);
        }
        apart(SOON)
    }

    /// Tell every window what the accounts are now.
    pub(super) fn accounts_changed(&self) {
        self.broadcast(&Notification::Accounts(self.shown_accounts()));
    }
}
