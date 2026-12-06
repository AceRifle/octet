//! Subscription accounts across the person's machines.
//!
//! A subscription is never shared: each machine signs in itself, with the
//! vendor's own program. What machines tell each other about one is the
//! `signed_in` kind of the shared set: one item per subscription account of
//! this machine, named `<this device>.<account id>`, holding exactly
//! [`SignedIn`] (service, label, who it is signed in as, its id) and
//! nothing of the login. Connect lets only this machine change those, and
//! deletes them when this device is removed.
//!
//! The other machines' items are kept here as they came (in the database)
//! and listed back unchanged, so that they count as in step; they are
//! never turned into accounts. From them this machine knows:
//!
//! - which subscriptions the person has elsewhere and not here
//!   ([`Engine::accounts_elsewhere`]), to offer "Sign in" for them;
//! - that an account id it does not have stands for its own account of the
//!   same service and the same signed-in name ([`Engine::standing_for`]:
//!   the one place that decides it). Routing goes by that, so a Model
//!   Profile that names the other machine's id uses this machine's own.
//!
//! What was kept belongs to one joining: with another device id it is
//! dropped. While this computer is not part of a Connect it lists none of
//! this and answers that nothing is elsewhere.

use std::collections::{BTreeMap, BTreeSet};

use octet_accounts::{same_sign_in, signed_in_name};
use octet_backend::provider::{api_provider, provider_name};
use octet_core::proto::{AccountElsewhere, SharedItem};
use octet_core::shared::{hash, SignedIn};
use serde_json::Value;

use super::connect::Joined;
use super::shared_secrets::{still, Refusal};
use super::*;

/// The setting the other machines' items are kept under.
const KEPT: &str = "elsewhere";

/// What this machine was told about the others, kept in the database.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
pub(super) struct Elsewhere {
    /// The device id of the joining this belongs to.
    #[serde(default)]
    device: String,
    /// The other machines' `signed_in` items, by name, as they came.
    #[serde(default)]
    items: BTreeMap<String, Value>,
    /// The ids of API-key accounts Connect brought (taken in or not): a
    /// profile may name them before they are here.
    #[serde(default)]
    offered: BTreeSet<String>,
}

impl Elsewhere {
    pub(super) fn load(store: &Store) -> Self {
        store.setting(KEPT).unwrap_or_default()
    }
}

/// Why a `signed_in` item is not taken in, for this computer's own.
const OWN: &str = "That is this computer's own; only this computer says what it is signed in to.";
const NOT_JOINED: &str = "This computer is not part of a Connect.";

impl Engine {
    // ───────────────────────── where this computer is ─────────────────────────

    /// What `connect/joined.json` says now (`None`: not joined). What was
    /// kept for another joining is dropped.
    pub(super) fn joined_now(&mut self, joined: Option<Joined>) {
        if joined == self.joined {
            return;
        }
        if let Some(now) = &joined {
            if now.device != self.elsewhere.device {
                self.elsewhere = Elsewhere { device: now.device.clone(), ..Elsewhere::default() };
                self.elsewhere_kept();
            }
        }
        self.joined = joined;
        self.elsewhere_changed();
    }

    /// The name this computer has in Connect, for sentences.
    pub(super) fn machine_name(&self) -> Option<&str> {
        self.joined.as_ref().map(|joined| joined.name.as_str()).filter(|name| !name.is_empty())
    }

    fn elsewhere_kept(&self) {
        if let Err(err) = self.store.set_setting(KEPT, &self.elsewhere) {
            eprintln!("could not save what the other machines are signed in to: {err:#}");
        }
    }

    /// The other machines' items, read, for the joining that is now.
    fn others(&self) -> impl Iterator<Item = SignedIn> + '_ {
        let current = self.joined.as_ref().is_some_and(|joined| joined.device == self.elsewhere.device);
        self.elsewhere
            .items
            .values()
            .filter(move |_| current)
            .filter_map(|content| serde_json::from_value::<SignedIn>(content.clone()).ok())
    }

    // ───────────────────────── the shared set ─────────────────────────

    /// The `signed_in` items as `SharedList` gives them, with `joined` as
    /// this computer is part of Connect: its own subscriptions, and the
    /// other machines' as they came. None when it is not part of one.
    pub(super) fn signed_in_items(&self, joined: Option<&Joined>) -> Vec<(String, Value)> {
        let Some(joined) = joined else { return Vec::new() };
        let own =
            self.accounts.iter().filter(|account| account.kind == AccountKind::Subscription).map(|account| {
                let item = SignedIn {
                    device: joined.device.clone(),
                    account: account.id.clone(),
                    provider: account.provider.clone(),
                    label: account.label.clone(),
                    identity: account.identity.clone().unwrap_or_default(),
                };
                (item.name(), serde_json::to_value(&item).unwrap_or_default())
            });
        let theirs = (joined.device == self.elsewhere.device)
            .then(|| self.elsewhere.items.iter().map(|(name, content)| (name.clone(), content.clone())))
            .into_iter()
            .flatten();
        own.chain(theirs).collect()
    }

    /// One `signed_in` item as it is here.
    pub(super) fn signed_in_read(&self, joined: Option<&Joined>, name: &str) -> Option<Value> {
        self.signed_in_items(joined).into_iter().find(|(have, _)| have == name).map(|(_, content)| content)
    }

    /// Take one of another machine's items in (none: it was removed
    /// there). True when what is kept changed.
    pub(super) fn apply_signed_in(
        &mut self,
        joined: Option<&Joined>,
        item: &SharedItem,
    ) -> Result<bool, Refusal> {
        let Some(joined) = joined else { return Err(Refusal::Why(NOT_JOINED.to_string())) };
        if item.name.split_once('.').is_some_and(|(device, _)| device == joined.device) {
            return Err(Refusal::Why(OWN.to_string()));
        }
        if self.elsewhere.device != joined.device {
            self.elsewhere = Elsewhere { device: joined.device.clone(), ..Elsewhere::default() };
        }
        let here = self.elsewhere.items.get(&item.name);
        let same = here == item.content.as_ref();
        if !same {
            still(item.was.as_deref(), &here.map(hash).unwrap_or_default())?;
        }
        match &item.content {
            _ if same => return Ok(false),
            None => {
                self.elsewhere.items.remove(&item.name);
            }
            Some(content) => {
                let read: SignedIn = serde_json::from_value(content.clone()).map_err(|_| {
                    Refusal::Why(format!("`{}` came in a form this Octet does not know.", item.name))
                })?;
                let plain = |text: &str| !text.trim().is_empty() && !text.contains('.');
                if read.name() != item.name || !plain(&read.device) || read.account.trim().is_empty() {
                    return Err(Refusal::Why(format!(
                        "`{}` does not name the machine and the account it says it is about.",
                        item.name
                    )));
                }
                // As it came: listed back, it is in step.
                self.elsewhere.items.insert(item.name.clone(), content.clone());
            }
        }
        self.elsewhere_kept();
        Ok(true)
    }

    /// API-key accounts Connect brought: a profile may name them already.
    pub(super) fn offered(&mut self, joined: Option<&Joined>, ids: impl Iterator<Item = (String, bool)>) {
        let Some(joined) = joined else { return };
        if self.elsewhere.device != joined.device {
            self.elsewhere = Elsewhere { device: joined.device.clone(), ..Elsewhere::default() };
        }
        let before = self.elsewhere.offered.clone();
        for (id, there) in ids {
            if there {
                self.elsewhere.offered.insert(id);
            } else {
                self.elsewhere.offered.remove(&id);
            }
        }
        if self.elsewhere.offered != before {
            self.elsewhere_kept();
        }
    }

    // ───────────────────────── the same account here ─────────────────────────

    /// The subscription account of this machine that is the same as one of
    /// another machine's: the same id, or the same service and signed-in
    /// name.
    fn here_as(&self, other: &SignedIn) -> Option<&Account> {
        self.accounts.iter().find(|account| account.id == other.account).or_else(|| {
            self.accounts.iter().find(|account| {
                account.kind == AccountKind::Subscription
                    && account.provider == other.provider
                    && account
                        .identity
                        .as_deref()
                        .is_some_and(|identity| same_sign_in(identity, &other.identity))
            })
        })
    }

    /// The account here that this id stands for: the account of that id,
    /// or, when the id is another machine's subscription, this machine's
    /// own subscription of the same service signed in as the same name.
    /// `None`: nothing here.
    pub(super) fn standing_for(&self, id: &str) -> Option<&Account> {
        if let Some(account) = self.accounts.iter().find(|account| account.id == id) {
            return Some(account);
        }
        let other = self.others().find(|other| other.account == id)?;
        self.here_as(&other).filter(|account| account.kind == AccountKind::Subscription)
    }

    /// An account here for an id a window or a profile gave: the one it
    /// stands for, or a sentence.
    pub(super) fn account_here(&self, id: &str) -> Result<&Account> {
        if let Some(account) = self.standing_for(id) {
            return Ok(account);
        }
        match self.others().find(|other| other.account == id) {
            Some(other) => bail!(
                "{} is signed in on another of your machines, not on {}. Sign in to it here first.",
                described(&other),
                self.machine_name().unwrap_or("this computer")
            ),
            None => bail!("There is no such account."),
        }
    }

    /// Whether an id is an account anywhere this machine knows of: here,
    /// another machine's subscription, or an API-key account Connect brought.
    pub(super) fn known_anywhere(&self, id: &str) -> bool {
        self.standing_for(id).is_some()
            || self.others().any(|other| other.account == id)
            || self.elsewhere.offered.contains(id)
    }

    /// The priority list of a profile on this machine: the accounts it
    /// names stand for this machine's own (one that is nowhere here is
    /// left out; none left allows nothing).
    pub(super) fn plan_of(&self, profile: &Profile) -> Plan {
        let allowed = profile.accounts.as_ref().map(|ids| {
            let mut here: Vec<String> = Vec::new();
            for id in ids {
                if let Some(account) = self.standing_for(id) {
                    if !here.contains(&account.id) {
                        here.push(account.id.clone());
                    }
                }
            }
            here
        });
        Plan::profile_using(profile, allowed)
    }

    // ───────────────────────── said in the thread ─────────────────────────

    /// What a profile passes over on this machine before the row at
    /// `before` (all rows: `None`), and why, in plain words. Only rows
    /// that cannot be used here: a service not signed in, or accounts that
    /// are on another machine only. `None`: nothing.
    pub(super) fn skipped(&self, profile: &Profile, plan: &Plan, before: Option<usize>) -> Option<String> {
        // By service, in the order of the list: the models, and the
        // accounts the profile names that are elsewhere only.
        let mut services: Vec<(String, Vec<String>)> = Vec::new();
        for (at, row) in plan.rows_without_accounts(&self.accounts) {
            if before.is_some_and(|before| at >= before) {
                continue;
            }
            match services.iter_mut().find(|(provider, _)| *provider == row.provider) {
                Some((_, models)) => {
                    if !models.contains(&row.model) {
                        models.push(row.model.clone());
                    }
                }
                None => services.push((row.provider.clone(), vec![row.model.clone()])),
            }
        }
        let machine = self.machine_name();
        let on = machine.unwrap_or("this computer");
        let sign_in = match machine {
            Some(machine) => format!("Sign in from Settings → Accounts, or on {machine} itself."),
            None => "Sign in from Settings → Accounts.".to_string(),
        };
        let mut said = Vec::new();
        for (provider, models) in services {
            let service = provider_name(&provider).unwrap_or(&provider);
            let has_own = self.accounts.iter().any(|account| account.provider == provider);
            let named: Vec<String> = profile
                .accounts
                .iter()
                .flatten()
                .filter(|id| self.standing_for(id).is_none())
                .filter_map(|id| {
                    self.others().find(|other| &other.account == id && other.provider == provider)
                })
                .map(|other| other.label)
                .fold(Vec::new(), |mut labels, label| {
                    if !labels.contains(&label) {
                        labels.push(label);
                    }
                    labels
                });
            let line = if !named.is_empty() {
                let they = if named.len() == 1 { "it is" } else { "they are" };
                format!("Skipped {service} ({}): {they} not signed in on {on}. {sign_in}", named.join(", "))
            } else if has_own {
                // The profile keeps to other accounts by choice: not said.
                continue;
            } else if api_provider(&provider).is_some() {
                format!(
                    "Skipped {service} ({}): there is no {service} account on {on}. Add one from Settings → Accounts.",
                    models.join(", ")
                )
            } else {
                format!(
                    "Skipped {service} ({}): {service} is not signed in on {on}. {sign_in}",
                    models.join(", ")
                )
            };
            said.push(line);
        }
        (!said.is_empty()).then(|| said.join(" "))
    }

    /// The line a thread on a profile says before its next turn, when the
    /// profile passed over something on this machine to get to where the
    /// thread is.
    pub(super) fn skipped_note(&self, thread: &str) -> Option<String> {
        let meta = &self.threads.get(thread)?.meta;
        let profile = self.profile(meta.profile.as_deref()?).ok()?;
        let plan = self.plan_of(profile);
        let at = plan.row_of(&meta.target)?;
        self.skipped(profile, &plan, Some(at))
    }

    // ───────────────────────── not signed in here ─────────────────────────

    /// The subscriptions the person has on other machines and not on this
    /// one, one entry per account (the same account on two machines is one
    /// entry with both).
    pub(super) fn accounts_elsewhere(&self) -> Vec<AccountElsewhere> {
        let mut found: Vec<AccountElsewhere> = Vec::new();
        for other in self.others() {
            if self.here_as(&other).is_some() {
                continue;
            }
            let same = found.iter_mut().find(|known| {
                known.account == other.account
                    || (known.provider == other.provider && same_sign_in(&known.identity, &other.identity))
            });
            match same {
                Some(known) => {
                    if !known.devices.contains(&other.device) {
                        known.devices.push(other.device);
                        known.devices.sort();
                    }
                }
                None => found.push(AccountElsewhere {
                    provider: other.provider,
                    label: other.label,
                    identity: other.identity,
                    account: other.account,
                    devices: vec![other.device],
                }),
            }
        }
        found.sort_by(|a, b| (&a.provider, &a.label, &a.account).cmp(&(&b.provider, &b.label, &b.account)));
        found
    }

    /// Tell every window when the answer to `AccountsElsewhere` changed.
    pub(super) fn elsewhere_changed(&mut self) {
        let now = self.accounts_elsewhere();
        if now != self.elsewhere_said {
            self.elsewhere_said = now.clone();
            self.broadcast(&Notification::AccountsElsewhere(now));
        }
    }

    /// The account another machine has under `id`, for a sign-in here.
    pub(super) fn elsewhere_as(&self, id: &str) -> Option<SignedIn> {
        self.others().find(|other| other.account == id)
    }
}

/// "Claude Code (work)": the service and the name the person gave it.
fn described(other: &SignedIn) -> String {
    let service = provider_name(&other.provider).unwrap_or(&other.provider);
    format!("{service} ({})", other.label)
}

/// The sentence when a sign-in for another machine's account ended up
/// signed in as somebody else: it is added as its own account.
pub(super) fn signed_in_as_another(identity: &str, other: &SignedIn) -> String {
    let name = |identity: &str| signed_in_name(identity).unwrap_or_else(|| identity.trim().to_string());
    format!(
        "It is signed in as {}, not as {}, so it was added as its own account.",
        name(identity),
        name(&other.identity)
    )
}
