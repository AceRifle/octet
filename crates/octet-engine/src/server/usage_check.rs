//! Reading accounts' limits without a thread (`Request::UsageCheck`).
//!
//! Each account is asked by its own program, started for nothing else and
//! ended afterwards (`octet_backend::usage_check`), off the loop. What it
//! says is taken in as a thread's reading is: Codex's limits as
//! `note_usage` takes them, Claude Code's and Antigravity's as `show_usage`
//! does. Everything is in memory: an ask under way, and the requests
//! waiting for it.
//!
//! - Only the accounts whose limits can be read so (`usage_check::can_check`)
//!   are asked; a paused one is not, nor one whose program is being updated
//!   (as the model list and a one-off answer are not asked then).
//! - A thread of the account at work does not hold a check up: the model
//!   list and the identity are asked the same way while one works. (A Codex
//!   account still waits while its folder is being joined to the shared
//!   store, `codex_store::in_use`.)
//! - One ask per account at a time: a second request for an account being
//!   asked waits for the same ask.
//! - Each ask has [`LIMIT`]; an account that did not answer by then is as it
//!   was. A request is answered, with the account list, once every account
//!   it waits for is done, so never later than that.
//! - Antigravity's limits are never told by its threads, so after a turn of
//!   one its account is asked once ([`Engine::usage_after_turn`]) when its
//!   last reading, and the last such ask, are older than [`AFTER_TURN`].
//!   Whether its program can be asked at all is learned from its help, once
//!   per program file (`agy_status::learn`), the first time it matters.

use std::collections::{HashMap, HashSet};

use octet_backend::provider::ANTIGRAVITY;
use octet_backend::{agy_status, usage_check};

use super::*;

/// The longest one account is asked for, its program's start included.
const LIMIT: Duration = Duration::from_secs(20);
/// After a turn of an Antigravity thread its account is asked when its last
/// reading is older than this (and so is the last ask made after a turn).
const AFTER_TURN: Duration = Duration::from_secs(10 * 60);

/// The checks under way and the requests waiting for them.
#[derive(Default)]
pub(super) struct UsageChecks {
    /// The accounts being asked now.
    asking: HashSet<String>,
    /// Each waiting request, with the accounts it still waits for.
    waiting: Vec<(Reply, HashSet<String>)>,
    /// When each account was last asked after a turn (a check that gave no
    /// reading is not made again at every turn).
    after_turn: HashMap<String, Instant>,
    /// Accounts whose last usage check reported nobody signed in. Cleared as
    /// soon as a check, a thread, or a fresh sign-in succeeds (never stored).
    pub(super) signed_out: HashSet<String>,
    /// Accounts whose last usage check a window asked for got no reading.
    /// Cleared as soon as a check, a thread, a signed-out result, or a fresh
    /// sign-in/removal supersedes it (never stored).
    pub(super) failed: HashSet<String>,
}

impl Engine {
    /// Whether this account's limits can be read without a thread. (For an
    /// Antigravity subscription whose program's help is not known yet, it is
    /// learned beside the loop, and the windows are told when it says yes.)
    pub(super) fn usage_checkable(&self, account: &Account) -> bool {
        if account.provider == ANTIGRAVITY.id
            && account.kind == AccountKind::Subscription
            && agy_status::offered().is_none()
        {
            self.learn_status_line();
        }
        usage_check::can_check(&account.provider, account.kind)
    }

    /// Ask Antigravity's help whether it takes a status line (`agy --help`,
    /// nothing else), unless that is being asked already or its program is
    /// being updated; tell the windows the accounts when it does.
    fn learn_status_line(&self) {
        if self.held_by_update(ANTIGRAVITY.id) || tokio::runtime::Handle::try_current().is_err() {
            return;
        }
        if !agy_status::start_learning() {
            return;
        }
        let inbox = self.inbox.clone();
        tokio::spawn(async move {
            if agy_status::learn().await {
                let _ = inbox.send(Msg::Then(Box::new(|engine: &mut Engine| engine.accounts_changed())));
            }
        });
    }

    /// `Request::UsageCheck`: ask `account`, or every account that can be
    /// asked, and answer the account list once they are done.
    pub(super) fn usage_check(&mut self, reply: Reply, account: Option<String>) -> Result<Option<Response>> {
        let accounts: Vec<Account> = match account {
            Some(id) => {
                let account = self.account_here(&id)?.clone();
                if !self.usage_checkable(&account) {
                    let program = octet_backend::provider::provider_name(&account.provider)
                        .unwrap_or(account.provider.as_str());
                    bail!("{program} only reports its limits while a thread runs.");
                }
                vec![account]
            }
            None => self.accounts.iter().filter(|account| self.usage_checkable(account)).cloned().collect(),
        };
        let mut awaited = HashSet::new();
        for account in accounts {
            // Set aside by the person, or its program being updated: as it is.
            if account.paused || self.held_by_update(&account.provider) {
                continue;
            }
            if self.usage_checks.asking.insert(account.id.clone()) {
                self.usage_ask(&account);
            }
            awaited.insert(account.id);
        }
        if awaited.is_empty() {
            return Ok(Some(Response::Accounts(self.shown_accounts())));
        }
        self.usage_checks.waiting.push((reply, awaited));
        Ok(None)
    }

    /// A turn of `thread` has ended: when it is an Antigravity thread, whose
    /// program never tells its limits during a turn, ask its account once
    /// (see [`due_after_turn`]). Nobody waits for the answer; the windows
    /// are told the accounts when it changed something.
    pub(super) fn usage_after_turn(&mut self, thread: &str) {
        let Some(account_id) = self.threads.get(thread).and_then(|t| t.meta.account.clone()) else { return };
        let Some(account) = self.accounts.iter().find(|account| account.id == account_id).cloned() else {
            return;
        };
        if account.provider != ANTIGRAVITY.id {
            return;
        }
        let due = due_after_turn(
            &account,
            self.usage_checkable(&account),
            self.held_by_update(&account.provider),
            self.usage_checks.asking.contains(&account.id),
            self.usage_checks.after_turn.get(&account.id).copied(),
        );
        if due {
            self.usage_checks.after_turn.insert(account.id.clone(), Instant::now());
            self.usage_checks.asking.insert(account.id.clone());
            self.usage_ask(&account);
        }
    }

    /// Ask `account_id`'s limits at once, nobody waiting (e.g. right after
    /// signing an account in again). Does nothing when the account is gone,
    /// cannot be checked, is paused, its program is being updated, or a check
    /// is already under way.
    pub(super) fn usage_ask_now(&mut self, account_id: &str) {
        let Some(account) = self.accounts.iter().find(|account| account.id == account_id).cloned() else {
            return;
        };
        if !self.usage_checkable(&account)
            || account.paused
            || self.held_by_update(&account.provider)
            || self.usage_checks.asking.contains(&account.id)
        {
            return;
        }
        self.usage_checks.asking.insert(account.id.clone());
        self.usage_ask(&account);
    }

    /// Ask one account's program (or spend endpoint for supported API keys),
    /// off the loop, and carry on with what it said in [`Engine::usage_checked`].
    fn usage_ask(&self, account: &Account) {
        let (id, provider, kind, profile_dir, base_url) = (
            account.id.clone(),
            account.provider.clone(),
            account.kind,
            account.profile_dir.clone(),
            account.base_url.clone(),
        );
        // An update of the program waits until the ask is over.
        let using = self.using(&provider);
        let inbox = self.inbox.clone();
        let paths = self.paths.clone();
        tokio::spawn(async move {
            let api = if kind == AccountKind::ApiKey {
                let key_paths = paths.clone();
                let key_id = id.clone();
                tokio::task::spawn_blocking(move || {
                    octet_accounts::secrets::api_key(&key_paths, &key_id)
                        .map(|key| octet_backend::ApiAccess { key, base_url })
                })
                .await
                .ok()
                .flatten()
            } else {
                None
            };
            let said = tokio::time::timeout(
                LIMIT,
                usage_check::check_reading(&provider, profile_dir.as_deref(), api.as_ref(), &paths),
            )
            .await
            .ok()
            .flatten();
            drop(using);
            let _ =
                inbox.send(Msg::Then(Box::new(move |engine: &mut Engine| engine.usage_checked(&id, said))));
        });
    }

    /// A thread's turn failed with an auth error: when its account is a
    /// subscription whose limits can be checked, mark it signed out.
    pub(super) fn usage_auth_failed(&mut self, thread: &str) {
        let Some(account_id) = self.threads.get(thread).and_then(|t| t.meta.account.clone()) else { return };
        let Some(account) = self.accounts.iter().find(|account| account.id == account_id) else {
            return;
        };
        if account.kind != AccountKind::Subscription
            || !usage_check::can_check(&account.provider, account.kind)
        {
            return;
        }
        let changed = self.usage_checks.signed_out.insert(account_id.clone())
            | self.usage_checks.failed.remove(&account_id);
        if changed {
            self.accounts_changed();
        }
    }

    /// A turn of `thread` ended: when it completed (`StopReason::Completed`),
    /// clear any `signed_out` mark on its account. Interrupted and failed turns
    /// leave the mark in place.
    pub(super) fn usage_turn_completed(&mut self, thread: &str, stop: StopReason) {
        if stop != StopReason::Completed {
            return;
        }
        let Some(account_id) = self.threads.get(thread).and_then(|t| t.meta.account.clone()) else { return };
        if self.usage_checks.signed_out.remove(&account_id) {
            self.accounts_changed();
        }
    }

    /// An account's ask is over: take in what its program said, if anything,
    /// and answer the requests that waited for nothing else.
    fn usage_checked(&mut self, id: &str, said: Option<usage_check::Reading>) {
        self.usage_checks.asking.remove(id);
        let awaited = self.usage_checks.waiting.iter().any(|(_, ids)| ids.contains(id));
        match said {
            Some(usage_check::Reading::RateLimit { windows, limited }) => {
                let cleared = self.usage_checks.signed_out.remove(id) | self.usage_checks.failed.remove(id);
                let told = self.account_usage(id, &windows, Some(limited), true);
                if cleared && !told {
                    self.accounts_changed();
                }
            }
            Some(usage_check::Reading::UsageWindows { windows }) if !windows.is_empty() => {
                let cleared = self.usage_checks.signed_out.remove(id) | self.usage_checks.failed.remove(id);
                self.drop_reached_limit_window(id, &windows);
                let told = self.account_usage(id, &windows, None, true);
                if cleared && !told {
                    self.accounts_changed();
                }
            }
            Some(usage_check::Reading::UsageWindows { .. }) => {
                // Successful check with zero quota buckets (e.g. Antigravity
                // Google Workspace returning `SUCCESS` with `buckets: []`):
                // clear signed_out / failed without marking failed or wiping
                // any existing usage windows.
                let cleared = self.usage_checks.signed_out.remove(id) | self.usage_checks.failed.remove(id);
                if cleared {
                    self.accounts_changed();
                }
            }
            Some(usage_check::Reading::Spend(spend)) => {
                self.usage_checks.signed_out.remove(id);
                self.usage_checks.failed.remove(id);
                self.account_spend(id, spend);
            }
            Some(usage_check::Reading::SignedOut) => {
                let changed =
                    self.usage_checks.signed_out.insert(id.to_string()) | self.usage_checks.failed.remove(id);
                if changed {
                    self.accounts_changed();
                }
            }
            None => {
                if awaited && self.usage_checks.failed.insert(id.to_string()) {
                    self.accounts_changed();
                }
            }
        }
        let mut done = Vec::new();
        self.usage_checks.waiting.retain_mut(|(reply, awaited)| {
            awaited.remove(id);
            if awaited.is_empty() {
                done.push(*reply);
            }
            !awaited.is_empty()
        });
        for reply in done {
            let accounts = self.shown_accounts();
            self.answer(reply, Ok(Response::Accounts(accounts)));
        }
    }

    /// Store a live spend/balance reading on an API-key account, persist it,
    /// and notify every window.
    fn account_spend(&mut self, account_id: &str, spend: octet_core::model::AccountSpend) {
        let Some(account) = self.accounts.iter_mut().find(|account| account.id == account_id) else {
            return;
        };
        account.spend = Some(spend);
        account.usage_checked_at = Some(Utc::now());
        let _ = self.store.put_account(account);
        self.accounts_changed();
    }

    /// The window `quota` that a reached limit of Antigravity left on its
    /// account (`acp::translate`, stage 12) goes once its real windows
    /// arrive. (Stored with them: a check's reading always stamps, so the
    /// account is written right after.)
    fn drop_reached_limit_window(&mut self, id: &str, windows: &[RateWindow]) {
        if windows.is_empty() {
            return;
        }
        if let Some(account) =
            self.accounts.iter_mut().find(|account| account.id == id && account.provider == ANTIGRAVITY.id)
        {
            account.usage.retain(|window| window.name != "quota");
        }
    }
}

/// Whether an Antigravity account is asked after a turn of one of its
/// threads: it can be asked, is not paused, its program is not being
/// installed or updated (`held`), it is not being asked already, and both
/// its last reading and the last ask after a turn are older than
/// [`AFTER_TURN`] (or never were).
fn due_after_turn(
    account: &Account,
    checkable: bool,
    held: bool,
    asking: bool,
    asked_at: Option<Instant>,
) -> bool {
    let read_lately = account
        .usage_checked_at
        .is_some_and(|at| (Utc::now() - at).to_std().map_or(true, |age| age < AFTER_TURN));
    let asked_lately = asked_at.is_some_and(|at| at.elapsed() < AFTER_TURN);
    checkable && !account.paused && !held && !asking && !read_lately && !asked_lately
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    type Lines = mpsc::UnboundedReceiver<String>;

    /// An engine in a scratch home with one Codex account `a1`, a thread
    /// `th` on it, and a window that hears what the engine tells.
    fn engine() -> (Engine, Lines) {
        let home = std::env::temp_dir().join(format!("octet-usage-engine-{}", octet_core::new_id()));
        let paths = Paths::at(home);
        paths.ensure().unwrap();
        let (inbox, _) = mpsc::unbounded_channel();
        let mut engine = Engine::load(paths, inbox).unwrap();
        let account: Account = serde_json::from_value(json!({
            "id": "a1", "provider": "codex", "kind": "subscription", "label": "work",
            "created_at": "2026-12-01T09:00:00Z"
        }))
        .unwrap();
        engine.accounts.push(account);
        let thread: ThreadSnapshot = serde_json::from_value(json!({"meta": {
            "id": "th", "title": "th", "project_dir": "/projects/x",
            "target": {"provider": "codex", "model": "m"}, "account": "a1",
            "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z",
        }}))
        .unwrap();
        engine.threads.insert("th".into(), thread);
        let (tx, rx) = mpsc::unbounded_channel();
        engine.uis.insert(1, Ui { tx, subscriptions: HashSet::new(), background: false });
        (engine, rx)
    }

    /// How many times the windows were told of the accounts since last asked.
    fn told(rx: &mut Lines) -> usize {
        let mut count = 0;
        while let Ok(line) = rx.try_recv() {
            if let Ok(EngineFrame::Notify(Notification::Accounts(_))) = serde_json::from_str(&line) {
                count += 1;
            }
        }
        count
    }

    fn windows(used: f64) -> Vec<RateWindow> {
        vec![RateWindow { name: "5 hour".into(), used_percent: Some(used), resets_at: None }]
    }

    fn stamp(engine: &Engine) -> Option<DateTime<Utc>> {
        engine.accounts[0].usage_checked_at
    }

    /// What the store holds of the account (what was written).
    fn stored(engine: &Engine) -> Account {
        engine.store.accounts().unwrap().into_iter().find(|account| account.id == "a1").unwrap()
    }

    #[tokio::test]
    async fn a_threads_reading_that_changes_nothing_is_stored_and_told_once_a_minute() {
        let (mut engine, mut rx) = engine();
        // The first reading: new numbers, stored, stamped and told.
        engine.note_usage("th", &windows(12.0), false);
        assert_eq!(told(&mut rx), 1);
        let first = stamp(&engine).expect("stamped");
        assert_eq!(stored(&engine).usage_checked_at, Some(first));

        // The same reading again within the minute (Codex's notice, Claude
        // Code's answer after a turn): nothing written, nobody told.
        engine.note_usage("th", &windows(12.0), false);
        engine.show_usage("th", &windows(12.0));
        assert_eq!(told(&mut rx), 0);
        assert_eq!(stamp(&engine), Some(first));
        assert_eq!(stored(&engine).usage_checked_at, Some(first));

        // Once the stamp is a minute old, the same reading stamps afresh.
        let old = Utc::now() - chrono::TimeDelta::seconds(61);
        engine.accounts[0].usage_checked_at = Some(old);
        engine.note_usage("th", &windows(12.0), false);
        assert_eq!(told(&mut rx), 1);
        let renewed = stamp(&engine).unwrap();
        assert!(renewed > old + chrono::TimeDelta::seconds(60));
        assert_eq!(stored(&engine).usage_checked_at, Some(renewed));

        // A number that changed, or the limit state, always stamps and tells.
        engine.note_usage("th", &windows(13.0), false);
        assert_eq!(told(&mut rx), 1);
        assert!(stamp(&engine).unwrap() >= renewed);
        engine.note_usage("th", &windows(13.0), true);
        assert_eq!(told(&mut rx), 1);
        assert!(engine.accounts[0].exhausted_until.is_some());
        assert_eq!(stored(&engine).usage, windows(13.0));
    }

    #[tokio::test]
    async fn a_check_right_after_a_threads_reading_moves_the_stamp() {
        let (mut engine, mut rx) = engine();
        engine.note_usage("th", &windows(12.0), false);
        assert_eq!(told(&mut rx), 1);
        let from_thread = stamp(&engine).unwrap();
        // The person pressed "Check now": the same numbers, but read now.
        std::thread::sleep(Duration::from_millis(5));
        engine.usage_checks.asking.insert("a1".into());
        engine.usage_checked(
            "a1",
            Some(usage_check::Reading::RateLimit { windows: windows(12.0), limited: false }),
        );
        let checked = stamp(&engine).unwrap();
        assert!(checked > from_thread, "{checked} {from_thread}");
        assert_eq!(told(&mut rx), 1);
        assert_eq!(stored(&engine).usage_checked_at, Some(checked));
        assert!(engine.usage_checks.asking.is_empty());
        // Claude Code's answer to a check stamps the same way.
        std::thread::sleep(Duration::from_millis(5));
        engine.usage_checked("a1", Some(usage_check::Reading::UsageWindows { windows: windows(12.0) }));
        assert!(stamp(&engine).unwrap() > checked);
        assert_eq!(told(&mut rx), 1);
        // A check with no reading changes nothing.
        let last = stamp(&engine);
        engine.usage_checked("a1", None);
        assert_eq!((stamp(&engine), told(&mut rx)), (last, 0));
    }

    #[tokio::test]
    async fn a_spend_reading_updates_spend_and_stamp_and_persists() {
        let (mut engine, mut rx) = engine();
        engine.discovering.insert("openrouter".into());
        let account: Account = serde_json::from_value(json!({
            "id": "or1", "provider": "openrouter", "kind": "api_key", "label": "or",
            "created_at": "2026-12-01T09:00:00Z"
        }))
        .unwrap();
        engine.add_account(account).unwrap();
        let _ = told(&mut rx);

        let before = Utc::now();
        let reading = octet_core::model::AccountSpend {
            used: Some(12.5),
            limit: Some(50.0),
            remaining: Some(37.5),
            currency: "USD".into(),
            period: Some("monthly".into()),
        };
        engine.usage_checks.asking.insert("or1".into());
        engine.usage_checked("or1", Some(usage_check::Reading::Spend(reading.clone())));

        assert!(engine.usage_checks.asking.is_empty());
        assert_eq!(told(&mut rx), 1);
        let kept = engine.accounts.iter().find(|account| account.id == "or1").unwrap();
        assert_eq!(kept.spend, Some(reading.clone()));
        let checked_at = kept.usage_checked_at.expect("usage_checked_at stamped");
        assert!(checked_at >= before);
        let stored =
            engine.store.accounts().unwrap().into_iter().find(|account| account.id == "or1").unwrap();
        assert_eq!(stored.spend, Some(reading));
        assert_eq!(stored.usage_checked_at, Some(checked_at));
    }

    /// An account handed out on its own (the answer to `AccountAdd`, the
    /// account a finished sign-in added) says what the list says of it, and
    /// none of that is stored.
    #[tokio::test]
    async fn an_account_handed_out_alone_says_what_the_list_says() {
        let (mut engine, _rx) = engine();
        // (No model list is asked of any program here.)
        engine.discovering.extend(["claude".to_string(), "codex".to_string(), "openrouter".to_string()]);
        let account = |id: &str, provider: &str, kind: &str| -> Account {
            serde_json::from_value(json!({
                "id": id, "provider": provider, "kind": kind, "label": id,
                "created_at": "2026-12-01T09:00:00Z"
            }))
            .unwrap()
        };
        let listed = |engine: &Engine, id: &str| {
            engine.shown_accounts().into_iter().find(|account| account.id == id).unwrap()
        };
        let claude = engine.add_account(account("c1", "claude", "subscription")).unwrap();
        assert!(claude.usage_check);
        assert_eq!(claude, listed(&engine, "c1"));
        // A second Codex subscription says whether it shares, as listed.
        let codex = engine.add_account(account("a2", "codex", "subscription")).unwrap();
        assert!(codex.usage_check && codex.sharing.is_some());
        assert_eq!(codex, listed(&engine, "a2"));
        // An API-key account without a spend endpoint cannot be checked so.
        let key = engine.add_account(account("k1", "claude", "api_key")).unwrap();
        assert!(!key.usage_check);
        assert_eq!(key, listed(&engine, "k1"));
        // An OpenRouter API-key account can be checked.
        let openrouter = engine.add_account(account("or1", "openrouter", "api_key")).unwrap();
        assert!(openrouter.usage_check);
        assert_eq!(openrouter, listed(&engine, "or1"));
        // Tracked turn costs attach spend.used on a shown non-live API key
        // without writing it to the store or kept accounts.
        engine.account_costs.insert("k1".into(), 3.25);
        let shown_key = listed(&engine, "k1");
        assert_eq!(
            shown_key.spend,
            Some(octet_core::model::AccountSpend {
                used: Some(3.25),
                limit: None,
                remaining: None,
                currency: "USD".into(),
                period: None,
            })
        );
        // What is shown is never what is kept.
        for stored in engine.store.accounts().unwrap() {
            assert!(!stored.usage_check && stored.sharing.is_none() && stored.spend.is_none(), "{stored:?}");
        }
        assert!(engine
            .accounts
            .iter()
            .all(|kept| !kept.usage_check && kept.sharing.is_none() && kept.spend.is_none()));
    }

    fn agy_account(engine: &mut Engine) -> Account {
        let account: Account = serde_json::from_value(json!({
            "id": "g1", "provider": "antigravity", "kind": "subscription", "label": "google",
            "created_at": "2026-12-01T09:00:00Z"
        }))
        .unwrap();
        engine.accounts.push(account.clone());
        account
    }

    #[test]
    fn an_antigravity_account_is_asked_after_a_turn_only_when_due() {
        let account: Account = serde_json::from_value(json!({
            "id": "g1", "provider": "antigravity", "kind": "subscription", "label": "google",
            "created_at": "2026-12-01T09:00:00Z"
        }))
        .unwrap();
        // Never read, never asked: due.
        assert!(due_after_turn(&account, true, false, false, None));
        // Not when it cannot be asked, is paused, its program is being
        // installed or updated, or it is being asked already.
        assert!(!due_after_turn(&account, false, false, false, None));
        let paused = Account { paused: true, ..account.clone() };
        assert!(!due_after_turn(&paused, true, false, false, None));
        assert!(!due_after_turn(&account, true, true, false, None));
        assert!(!due_after_turn(&account, true, false, true, None));
        // Read in the last ten minutes, or asked after a turn then: not again.
        let read = |minutes: i64| Account {
            usage_checked_at: Some(Utc::now() - chrono::TimeDelta::minutes(minutes)),
            ..account.clone()
        };
        assert!(!due_after_turn(&read(3), true, false, false, None));
        assert!(due_after_turn(&read(11), true, false, false, None));
        assert!(!due_after_turn(&read(11), true, false, false, Some(Instant::now())));
        let long_ago = Instant::now().checked_sub(AFTER_TURN + Duration::from_secs(1));
        if let Some(long_ago) = long_ago {
            assert!(due_after_turn(&read(11), true, false, false, Some(long_ago)));
        }
        // A reading from the future (a clock set back) counts as fresh.
        let ahead = Account { usage_checked_at: Some(Utc::now() + chrono::TimeDelta::minutes(5)), ..account };
        assert!(!due_after_turn(&ahead, true, false, false, None));
    }

    #[tokio::test]
    async fn the_window_a_reached_limit_left_goes_when_the_real_ones_arrive() {
        let (mut engine, mut rx) = engine();
        let account = agy_account(&mut engine);
        let quota = RateWindow { name: "quota".into(), used_percent: Some(100.0), resets_at: None };
        engine.accounts[1].usage = vec![quota.clone()];
        // A check that read nothing leaves it.
        engine.usage_checks.asking.insert(account.id.clone());
        engine.usage_checked(&account.id, Some(usage_check::Reading::UsageWindows { windows: Vec::new() }));
        assert_eq!(engine.accounts[1].usage, vec![quota.clone()]);
        // The status line's windows replace it, stored and told.
        let read = vec![
            RateWindow { name: "5 hour".into(), used_percent: Some(25.0), resets_at: None },
            RateWindow { name: "weekly".into(), used_percent: Some(10.0), resets_at: None },
        ];
        engine.usage_checked(&account.id, Some(usage_check::Reading::UsageWindows { windows: read.clone() }));
        assert_eq!(engine.accounts[1].usage, read);
        let stored = engine.store.accounts().unwrap().into_iter().find(|kept| kept.id == "g1").unwrap();
        assert_eq!(stored.usage, read);
        assert!(told(&mut rx) >= 1);
        // Another program's window of that name is its own.
        engine.accounts[0].usage = vec![quota.clone()];
        engine.usage_checked("a1", Some(usage_check::Reading::UsageWindows { windows: read.clone() }));
        assert!(engine.accounts[0].usage.contains(&quota));
    }

    #[tokio::test]
    async fn signed_out_reading_marks_the_shown_account_and_clears_on_a_later_reading() {
        let (mut engine, mut rx) = engine();
        let shown = |engine: &Engine, id: &str| {
            engine.shown_accounts().into_iter().find(|account| account.id == id).unwrap()
        };
        assert!(!shown(&engine, "a1").signed_out);
        engine.usage_checks.asking.insert("a1".into());
        engine.usage_checked("a1", Some(usage_check::Reading::SignedOut));
        assert!(shown(&engine, "a1").signed_out);
        // Never persisted to SQLite or kept on the stored account.
        assert!(!engine.accounts[0].signed_out);
        assert!(engine.store.accounts().unwrap().is_empty());
        assert_eq!(told(&mut rx), 1);

        // A later reading clears signed_out and notifies windows.
        engine.usage_checks.asking.insert("a1".into());
        engine.usage_checked("a1", Some(usage_check::Reading::UsageWindows { windows: windows(15.0) }));
        assert!(!shown(&engine, "a1").signed_out);
        assert!(!stored(&engine).signed_out);
        assert!(told(&mut rx) >= 1);
    }

    #[tokio::test]
    async fn awaited_no_reading_marks_failed_once_and_unawaited_does_not() {
        let (mut engine, mut rx) = engine();
        let shown = |engine: &Engine, id: &str| {
            engine.shown_accounts().into_iter().find(|account| account.id == id).unwrap()
        };
        let wait_for = |engine: &mut Engine, id: &str| {
            engine.usage_checks.asking.insert(id.into());
            engine
                .usage_checks
                .waiting
                .push((Reply { conn: 1, id: 1, token: 0 }, HashSet::from([id.into()])));
        };

        // An ask nobody waited for sets nothing.
        engine.usage_checks.asking.insert("a1".into());
        engine.usage_checked("a1", None);
        assert!(!shown(&engine, "a1").usage_check_failed);
        assert_eq!(told(&mut rx), 0);

        // An ask a request waited for that got no reading sets usage_check_failed
        // on the shown account only, and tells windows once.
        wait_for(&mut engine, "a1");
        engine.usage_checked("a1", None);
        assert!(shown(&engine, "a1").usage_check_failed);
        assert!(!engine.accounts[0].usage_check_failed);
        assert!(engine.store.accounts().unwrap().is_empty());
        assert_eq!(told(&mut rx), 1);

        // A second awaited no-reading tells nobody.
        wait_for(&mut engine, "a1");
        engine.usage_checked("a1", None);
        assert!(shown(&engine, "a1").usage_check_failed);
        assert_eq!(told(&mut rx), 0);

        // A later reading clears it and tells windows.
        wait_for(&mut engine, "a1");
        engine.usage_checked("a1", Some(usage_check::Reading::UsageWindows { windows: windows(20.0) }));
        assert!(!shown(&engine, "a1").usage_check_failed);
        assert!(!stored(&engine).usage_check_failed);
        assert_eq!(told(&mut rx), 1);

        // SignedOut clears usage_check_failed and sets signed_out; a subsequent
        // no-reading check leaves signed_out set.
        wait_for(&mut engine, "a1");
        engine.usage_checked("a1", None);
        assert!(shown(&engine, "a1").usage_check_failed);
        let _ = told(&mut rx);

        wait_for(&mut engine, "a1");
        engine.usage_checked("a1", Some(usage_check::Reading::SignedOut));
        assert!(shown(&engine, "a1").signed_out);
        assert!(!shown(&engine, "a1").usage_check_failed);
        assert_eq!(told(&mut rx), 1);

        wait_for(&mut engine, "a1");
        engine.usage_checked("a1", None);
        assert!(shown(&engine, "a1").signed_out);
        assert!(shown(&engine, "a1").usage_check_failed);
        assert_eq!(told(&mut rx), 1);
    }

    #[tokio::test]
    async fn thread_auth_error_marks_checkable_account_and_completed_turn_clears_it() {
        let (mut engine, mut rx) = engine();
        let shown = |engine: &Engine, id: &str| {
            engine.shown_accounts().into_iter().find(|account| account.id == id).unwrap()
        };

        // Also add a cursor subscription (cannot be checked) and a thread on it.
        let cursor: Account = serde_json::from_value(json!({
            "id": "cur1", "provider": "cursor", "kind": "subscription", "label": "cursor",
            "created_at": "2026-12-01T09:00:00Z"
        }))
        .unwrap();
        engine.accounts.push(cursor);
        let cursor_thread: ThreadSnapshot = serde_json::from_value(json!({"meta": {
            "id": "th-cur", "title": "th-cur", "project_dir": "/projects/x",
            "target": {"provider": "cursor", "model": "m"}, "account": "cur1",
            "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z",
        }}))
        .unwrap();
        engine.threads.insert("th-cur".into(), cursor_thread);

        // Auth error on checkable subscription sets signed_out, clears failed, tells windows.
        engine.usage_checks.failed.insert("a1".into());
        engine.usage_auth_failed("th");
        assert!(shown(&engine, "a1").signed_out);
        assert!(!shown(&engine, "a1").usage_check_failed);
        assert_eq!(told(&mut rx), 1);

        // Auth error on non-checkable account (cursor) does nothing.
        engine.usage_auth_failed("th-cur");
        assert!(!shown(&engine, "cur1").signed_out);
        assert_eq!(told(&mut rx), 0);

        // A failed turn does not clear signed_out.
        engine.usage_turn_completed("th", StopReason::Failed);
        assert!(shown(&engine, "a1").signed_out);
        assert_eq!(told(&mut rx), 0);

        // An interrupted turn does not clear signed_out.
        engine.usage_turn_completed("th", StopReason::Interrupted);
        assert!(shown(&engine, "a1").signed_out);
        assert_eq!(told(&mut rx), 0);

        // A completed turn clears signed_out and tells windows.
        engine.usage_turn_completed("th", StopReason::Completed);
        assert!(!shown(&engine, "a1").signed_out);
        assert_eq!(told(&mut rx), 1);
    }

    #[tokio::test]
    async fn empty_thread_usage_reading_clears_neither_mark() {
        let (mut engine, mut rx) = engine();
        let shown = |engine: &Engine, id: &str| {
            engine.shown_accounts().into_iter().find(|account| account.id == id).unwrap()
        };
        engine.usage_checks.signed_out.insert("a1".into());
        engine.usage_checks.failed.insert("a1".into());

        engine.show_usage("th", &[]);
        assert!(shown(&engine, "a1").signed_out);
        assert!(shown(&engine, "a1").usage_check_failed);
        assert_eq!(told(&mut rx), 0);

        // A non-empty reading clears both marks and tells windows.
        engine.show_usage("th", &windows(10.0));
        assert!(!shown(&engine, "a1").signed_out);
        assert!(!shown(&engine, "a1").usage_check_failed);
        assert_eq!(told(&mut rx), 1);
    }

    #[tokio::test]
    async fn empty_usage_windows_clears_marks_without_failing_or_wiping_usage() {
        let (mut engine, mut rx) = engine();
        let account = agy_account(&mut engine);
        let existing = vec![RateWindow { name: "5 hour".into(), used_percent: Some(30.0), resets_at: None }];
        engine.accounts[1].usage = existing.clone();
        engine.usage_checks.signed_out.insert(account.id.clone());
        engine.usage_checks.failed.insert(account.id.clone());
        engine.usage_checks.asking.insert(account.id.clone());
        engine
            .usage_checks
            .waiting
            .push((Reply { conn: 1, id: 9, token: 0 }, HashSet::from([account.id.clone()])));

        engine.usage_checked(&account.id, Some(usage_check::Reading::UsageWindows { windows: Vec::new() }));

        let shown_agy =
            engine.shown_accounts().into_iter().find(|a| a.id == account.id).expect("agy account");
        assert!(!shown_agy.signed_out);
        assert!(!shown_agy.usage_check_failed);
        assert_eq!(engine.accounts[1].usage, existing);
        assert_eq!(told(&mut rx), 1);
    }
}
