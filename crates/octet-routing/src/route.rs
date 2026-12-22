//! Choosing the model and account a thread works on next.
//!
//! A [`Plan`] is a priority list: rows of models, and for each row the
//! accounts of that row's provider. The first entry whose account still has
//! usage wins. A Model Profile is a plan with the rows the user wrote; the
//! same-provider failover switch is a plan with one row.

use anyhow::{bail, Result};
use chrono::{DateTime, Utc};
use octet_core::model::{Account, AccountId, Profile, Target};

/// One model on one account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub target: Target,
    pub account: AccountId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    rows: Vec<Target>,
    /// Accounts the plan may use; `None` means all.
    allowed: Option<Vec<AccountId>>,
}

impl Plan {
    pub fn profile(profile: &Profile) -> Self {
        Self { rows: without_repeats(profile.rows.clone()), allowed: profile.accounts.clone() }
    }

    /// A profile's rows with the accounts of this machine it may use, when
    /// the profile names its accounts by ids that are not all this
    /// machine's own (`None`: all of them). An empty list allows nothing.
    pub fn profile_using(profile: &Profile, allowed: Option<Vec<AccountId>>) -> Self {
        Self { rows: without_repeats(profile.rows.clone()), allowed }
    }

    /// The rows that have no account at all here (none of their provider,
    /// or none the plan may use), with their place in the list. Such a row
    /// is passed over by everything else in here.
    pub fn rows_without_accounts<'a>(
        &'a self,
        accounts: &'a [Account],
    ) -> impl Iterator<Item = (usize, &'a Target)> + 'a {
        self.rows.iter().enumerate().filter(move |(_, row)| {
            !accounts.iter().any(|account| account.provider == row.provider && self.allows(account))
        })
    }

    /// The place in the list of the first row of this model.
    pub fn row_of(&self, target: &Target) -> Option<usize> {
        self.rows.iter().position(|row| row == target)
    }

    /// One model, moving between the accounts of its provider.
    pub fn failover(target: &Target) -> Self {
        Self { rows: vec![target.clone()], allowed: None }
    }

    fn allows(&self, account: &Account) -> bool {
        self.allowed.as_ref().is_none_or(|allowed| allowed.contains(&account.id))
    }

    /// Every model-and-account the plan covers, best first. Accounts keep
    /// the order they were connected in.
    pub fn candidates<'a>(
        &'a self,
        accounts: &'a [Account],
    ) -> impl Iterator<Item = (&'a Target, &'a Account)> {
        self.rows.iter().flat_map(move |row| {
            accounts
                .iter()
                .filter(move |account| account.provider == row.provider && self.allows(account))
                .map(move |account| (row, account))
        })
    }

    /// The best candidate that has usage left.
    pub fn pick(&self, accounts: &[Account], now: DateTime<Utc>) -> Option<Candidate> {
        self.candidates(accounts)
            .find(|(_, account)| account.is_available(now))
            .map(|(target, account)| Candidate { target: target.clone(), account: account.id.clone() })
    }

    /// Whether the plan covers this exact model on this account.
    pub fn covers(&self, accounts: &[Account], target: &Target, account: &str) -> bool {
        self.candidates(accounts).any(|(row, candidate)| row == target && candidate.id == account)
    }

    /// Where to start when nothing has usage left: the top of the list.
    pub fn first(&self, accounts: &[Account]) -> Option<Candidate> {
        self.candidates(accounts)
            .next()
            .map(|(target, account)| Candidate { target: target.clone(), account: account.id.clone() })
    }

    /// When the first exhausted candidate is expected back. `None` when
    /// nothing is known (or everything was set aside by hand).
    pub fn back_at(&self, accounts: &[Account]) -> Option<DateTime<Utc>> {
        self.candidates(accounts)
            .filter(|(_, account)| !account.paused)
            .filter_map(|(_, account)| account.exhausted_until)
            .min()
    }
}

/// The rows without exact repeats: a row with the same provider, model,
/// effort and options as one above it is left out (the first is kept, in
/// its place). Rows that differ only in effort or options are not repeats.
pub fn without_repeats(rows: Vec<Target>) -> Vec<Target> {
    let mut kept: Vec<Target> = Vec::with_capacity(rows.len());
    for row in rows {
        if !kept.contains(&row) {
            kept.push(row);
        }
    }
    kept
}

/// A profile as it is listed and routed by: its rows without repeats
/// (profiles saved by an earlier version may have them).
pub fn tidy_profile(mut profile: Profile) -> Profile {
    profile.rows = without_repeats(profile.rows);
    profile
}

/// Check a profile before it is stored, and tidy its alias and its rows.
pub fn validate_profile(mut profile: Profile) -> Result<Profile> {
    profile = tidy_profile(profile);
    profile.alias = profile.alias.trim().to_string();
    if profile.alias.is_empty() {
        bail!("A profile needs a name.");
    }
    if !profile.alias.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_') {
        bail!("A profile name may only contain letters, digits, `-` and `_` (no spaces).");
    }
    if profile.rows.is_empty() {
        bail!("A profile needs at least one model.");
    }
    if profile.accounts.as_ref().is_some_and(Vec::is_empty) {
        bail!("Pick at least one account for the profile, or let it use all of them.");
    }
    Ok(profile)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;
    use octet_core::model::AccountKind;

    fn account(id: &str, provider: &str) -> Account {
        Account {
            id: id.into(),
            provider: provider.into(),
            kind: AccountKind::Subscription,
            label: id.into(),
            profile_dir: None,
            identity: None,
            usage: Vec::new(),
            exhausted_until: None,
            paused: false,
            base_url: None,
            created_at: Utc::now(),
            limit_resets_at: None,
            sharing: None,
            usage_checked_at: None,
            usage_check: false,
            plan: None,
            spend: None,
            signed_out: false,
            usage_check_failed: false,
        }
    }

    fn coder() -> Profile {
        Profile {
            alias: "coder".into(),
            rows: vec![
                Target::new("claude", "opus"),
                Target::new("codex", "sol"),
                Target::new("claude", "haiku"),
            ],
            accounts: None,
        }
    }

    fn picked(plan: &Plan, accounts: &[Account]) -> Option<(String, String)> {
        plan.pick(accounts, Utc::now()).map(|c| (c.target.model, c.account))
    }

    #[test]
    fn walks_accounts_before_rows() {
        let now = Utc::now();
        let mut accounts = vec![account("c1", "claude"), account("x1", "codex"), account("c2", "claude")];
        let plan = Plan::profile(&coder());
        assert_eq!(picked(&plan, &accounts), Some(("opus".into(), "c1".into())));

        accounts[0].exhausted_until = Some(now + Duration::hours(2));
        assert_eq!(picked(&plan, &accounts), Some(("opus".into(), "c2".into())));

        accounts[2].paused = true;
        assert_eq!(picked(&plan, &accounts), Some(("sol".into(), "x1".into())));

        // The third row is Claude again, and both Claude accounts are out.
        accounts[1].exhausted_until = Some(now + Duration::hours(1));
        assert_eq!(picked(&plan, &accounts), None);
        assert_eq!(plan.back_at(&accounts), Some(now + Duration::hours(1)));
        assert_eq!(plan.first(&accounts).unwrap().account, "c1");
    }

    #[test]
    fn an_account_is_back_once_its_limit_has_reset() {
        let mut accounts = vec![account("c1", "claude")];
        accounts[0].exhausted_until = Some(Utc::now() - Duration::minutes(1));
        assert_eq!(picked(&Plan::profile(&coder()), &accounts), Some(("opus".into(), "c1".into())));
    }

    #[test]
    fn keeps_to_the_allowed_accounts() {
        let accounts = vec![account("c1", "claude"), account("c2", "claude"), account("x1", "codex")];
        let mut profile = coder();
        profile.accounts = Some(vec!["c2".into()]);
        let plan = Plan::profile(&profile);
        assert_eq!(picked(&plan, &accounts), Some(("opus".into(), "c2".into())));
        assert!(plan.covers(&accounts, &Target::new("claude", "haiku"), "c2"));
        assert!(!plan.covers(&accounts, &Target::new("claude", "opus"), "c1"));
        assert!(!plan.covers(&accounts, &Target::new("codex", "sol"), "x1"));
    }

    #[test]
    fn rows_without_an_account_here_are_passed_over_and_named() {
        let accounts = vec![account("x1", "codex"), account("c2", "claude")];
        // The profile names an account of another machine for Claude, and
        // this machine's own for Codex.
        let plan = Plan::profile_using(&coder(), Some(vec!["x1".into()]));
        assert_eq!(picked(&plan, &accounts), Some(("sol".into(), "x1".into())));
        let without: Vec<(usize, String)> =
            plan.rows_without_accounts(&accounts).map(|(at, row)| (at, row.model.clone())).collect();
        assert_eq!(without, [(0, "opus".to_string()), (2, "haiku".to_string())]);
        assert_eq!(plan.row_of(&Target::new("codex", "sol")), Some(1));
        // Nothing of this machine's at all: nothing is picked, not everything.
        let none = Plan::profile_using(&coder(), Some(Vec::new()));
        assert_eq!(picked(&none, &accounts), None);
        assert_eq!(none.first(&accounts), None);
        assert_eq!(none.rows_without_accounts(&accounts).count(), 3);
        // A service that is not here at all is a row without accounts too.
        let all = Plan::profile(&coder());
        let without: Vec<usize> =
            all.rows_without_accounts(&[account("x1", "codex")]).map(|(at, _)| at).collect();
        assert_eq!(without, [0, 2]);
    }

    #[test]
    fn failover_stays_on_one_model() {
        let now = Utc::now();
        let mut accounts = vec![account("c1", "claude"), account("x1", "codex"), account("c2", "claude")];
        let plan = Plan::failover(&Target::new("claude", "sonnet"));
        accounts[0].exhausted_until = Some(now + Duration::hours(2));
        assert_eq!(picked(&plan, &accounts), Some(("sonnet".into(), "c2".into())));
        accounts[2].exhausted_until = Some(now + Duration::hours(2));
        assert_eq!(picked(&plan, &accounts), None, "never moves to another provider");
    }

    #[test]
    fn profiles_are_checked() {
        assert_eq!(validate_profile(Profile { alias: " coder ".into(), ..coder() }).unwrap().alias, "coder");
        assert!(validate_profile(Profile { alias: "my coder".into(), ..coder() }).is_err());
        assert!(validate_profile(Profile { rows: Vec::new(), ..coder() }).is_err());
        assert!(validate_profile(Profile { accounts: Some(Vec::new()), ..coder() }).is_err());
    }

    fn with(provider: &str, model: &str, effort: Option<&str>, fast: bool) -> Target {
        let mut target = Target::new(provider, model);
        target.effort = effort.map(str::to_string);
        if fast {
            target.options.insert("fast".into(), serde_json::Value::Bool(true));
        }
        target
    }

    #[test]
    fn a_saved_profile_keeps_each_row_once() {
        let rows = vec![
            with("claude", "opus", Some("high"), false),
            with("codex", "sol", None, false),
            with("claude", "opus", Some("high"), false),
            with("codex", "sol", None, false),
            with("claude", "haiku", None, false),
            with("claude", "opus", Some("high"), false),
        ];
        let saved = validate_profile(Profile { rows, ..coder() }).unwrap();
        // The first of each is kept, in its place.
        assert_eq!(
            saved.rows,
            [
                with("claude", "opus", Some("high"), false),
                with("codex", "sol", None, false),
                with("claude", "haiku", None, false)
            ]
        );
    }

    #[test]
    fn rows_that_differ_in_effort_or_options_are_not_repeats() {
        let rows = vec![
            with("claude", "opus", Some("high"), false),
            with("claude", "opus", Some("low"), false),
            with("claude", "opus", None, false),
            with("claude", "opus", Some("high"), true),
            // Same model name, another provider.
            with("cursor", "opus", Some("high"), false),
        ];
        let saved = validate_profile(Profile { rows: rows.clone(), ..coder() }).unwrap();
        assert_eq!(saved.rows, rows);
    }

    #[test]
    fn a_profile_read_with_repeats_is_listed_and_routed_without_them() {
        // As an earlier version may have saved it.
        let stored = Profile {
            rows: vec![
                with("claude", "opus", None, false),
                with("claude", "opus", None, false),
                with("codex", "sol", None, false),
                with("claude", "opus", None, false),
            ],
            ..coder()
        };
        let listed = tidy_profile(stored.clone());
        assert_eq!(listed.rows, [with("claude", "opus", None, false), with("codex", "sol", None, false)]);
        assert_eq!((listed.alias.as_str(), listed.accounts.clone()), ("coder", None));
        // Routing goes by the same rows: the Codex row is the second one.
        let accounts = vec![account("x1", "codex"), account("c1", "claude")];
        let plan = Plan::profile(&stored);
        assert_eq!(plan.row_of(&with("codex", "sol", None, false)), Some(1));
        assert_eq!(plan.candidates(&accounts).count(), 2, "one per row and account");
        let plan = Plan::profile_using(&stored, Some(vec!["x1".into()]));
        let without: Vec<usize> = plan.rows_without_accounts(&accounts).map(|(at, _)| at).collect();
        assert_eq!(without, [0]);
        // Already without repeats: as it was.
        assert_eq!(tidy_profile(coder()), coder());
    }
}
