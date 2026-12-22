//! The two kinds of the shared set that are secret: the person's API-key
//! accounts (`account`) and their own tool servers (`tool_server`).
//!
//! What such an item is in plain:
//!
//! - `account`, named by the account's id: `{"provider", "label",
//!   "base_url", "key"}`. Here the first three live in the account's
//!   record and the key in the key store. Only API-key accounts: a
//!   subscription account is never one of these, and nothing of a vendor's
//!   login is read here. What belongs to one machine (set aside, usage,
//!   limits) is not part of it.
//! - `tool_server`, named by the server's name: its whole entry in the
//!   user's `mcp.json`, read and written through `octet_routing::mcp`.
//! - `github_account`, named by the account's id: `{"label", "host",
//!   "login", "token"}` of a GitHub account whose token the person pasted
//!   (its record in the setting `github_accounts`, its token in the key
//!   store). An account of the person's own `gh` is never one of these.
//!
//! Nothing of that ever leaves this engine readable: what is handed out is
//! sealed with the machines' network key and what arrives is opened with
//! it (`octet_accounts::sealed`), and an item's hash is made with that key
//! too. The key is read from the key store each time it is needed, so a
//! new one is noticed without a restart.
//!
//! A machine without the key still **lists** what it has, as unfit: a
//! missing key must never read as "these were removed". No sentence here
//! ever holds a key, a token or a content.

use std::collections::BTreeSet;

use anyhow::anyhow;
use octet_accounts::sealed::{self, NetworkKey, NotOpened};
use octet_accounts::secrets;
use octet_core::model::{Account, AccountKind};
use octet_core::paths::Paths;
use octet_core::proto::{SharedEntry, SharedItem};
use octet_core::shared::{ACCOUNT, GITHUB_ACCOUNT, TOOL_SERVER};
use octet_routing::mcp;
use serde_json::{json, Value};

pub(super) const NO_KEY: &str = "This computer has no key for sharing secrets yet.";

/// Why an item was not taken in.
pub(super) enum Refusal {
    /// One plain sentence.
    Why(String),
    /// What is here is no longer what the item said it replaces
    /// (`SharedItem::was`): nothing was changed.
    ChangedHere,
}

impl From<anyhow::Error> for Refusal {
    fn from(err: anyhow::Error) -> Self {
        Refusal::Why(format!("{err:#}"))
    }
}

/// Hold an item to what it says it replaces: `here` is the hash of what
/// is here now (empty: nothing).
pub(super) fn still(was: Option<&str>, here: &str) -> Result<(), Refusal> {
    match was {
        Some(was) if was != here => Err(Refusal::ChangedHere),
        _ => Ok(()),
    }
}

/// The key store's work for accounts, done off the engine's loop one job
/// at a time, in the order it was given. Because nothing overtakes, a key
/// cleared for a removed account can never land after the same id's key was
/// written again (by a quick re-add): the clear is done first, whatever the
/// threads do.
pub(super) struct KeyWork {
    jobs: tokio::sync::mpsc::UnboundedSender<Box<dyn FnOnce() + Send>>,
}

impl KeyWork {
    pub fn start() -> Self {
        let (jobs, mut waiting) = tokio::sync::mpsc::unbounded_channel::<Box<dyn FnOnce() + Send>>();
        tokio::spawn(async move {
            while let Some(job) = waiting.recv().await {
                // (A job that panics is that job's end, not the queue's.)
                let _ = tokio::task::spawn_blocking(job).await;
            }
        });
        Self { jobs }
    }

    /// Queue one piece of key-store work behind everything queued before.
    pub fn run(&self, job: impl FnOnce() + Send + 'static) {
        let _ = self.jobs.send(Box::new(job));
    }
}

/// What the engine's own state says about the secret kinds, as it was
/// when a request came in.
#[derive(Clone, Default)]
pub(super) struct Known {
    /// The API-key accounts. Never a subscription account.
    pub accounts: Vec<AccountFacts>,
    /// The tool servers that stay on this computer (`Settings::local_mcp_servers`).
    pub local: BTreeSet<String>,
    /// The GitHub accounts whose token Octet keeps. Never one of `gh`'s.
    pub github: Vec<GithubFacts>,
}

/// The part of a GitHub account of kind `token` that is shared (with its
/// token, read from the key store when it is shared).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct GithubFacts {
    pub id: String,
    pub label: String,
    pub host: String,
    pub login: String,
}

/// A GitHub account in plain, with the token Octet keeps for it. `Err`:
/// why it cannot be shared from here (a sentence without the token).
pub(super) fn github_content(paths: &Paths, facts: &GithubFacts) -> Result<Value, String> {
    let Some(token) = secrets::github_token(paths, &facts.id) else {
        return Err("its token could not be read from where this computer keeps keys".to_string());
    };
    Ok(json!({ "label": facts.label, "host": facts.host, "login": facts.login, "token": token }))
}

/// A GitHub account as it arrived, read from its plain content.
pub(super) struct ArrivedGithub {
    pub label: String,
    pub host: String,
    pub login: String,
    pub token: String,
}

pub(super) fn arrived_github(name: &str, content: &Value) -> anyhow::Result<ArrivedGithub> {
    let bad = || anyhow!("The GitHub account `{name}` came in a form this Octet does not know.");
    let text = |field: &str| {
        content
            .get(field)
            .and_then(Value::as_str)
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
    };
    let host = octet_workspace::github::check_host(&text("host").ok_or_else(bad)?).map_err(|_| bad())?;
    Ok(ArrivedGithub {
        label: text("label").ok_or_else(bad)?,
        host,
        login: text("login").ok_or_else(bad)?,
        token: text("token").ok_or_else(bad)?,
    })
}

/// What taking one GitHub account in did to the key store (as
/// [`KeyStep`] for an API-key account).
pub(super) enum GithubStep {
    Nothing,
    Written { arrived: ArrivedGithub, previous: Option<String> },
    Cleared { previous: Option<String> },
}

/// The key-store part of taking one GitHub account in (`plain`: its
/// content, opened; none: remove it), with `facts` as the account was on
/// the loop (`None`: there is none of kind `token`).
pub(super) fn github_key_step(
    paths: &Paths,
    key: Option<&NetworkKey>,
    id: &str,
    facts: Option<&GithubFacts>,
    plain: Option<Value>,
    was: Option<&str>,
) -> Result<GithubStep, Refusal> {
    let here = match facts {
        Some(facts) => Some(github_content(paths, facts).map_err(|why| {
            Refusal::Why(format!(
                "The GitHub account `{id}` on this computer cannot be shared ({why}), so it was left as it is."
            ))
        })?),
        None => None,
    };
    if plain == here {
        return Ok(GithubStep::Nothing);
    }
    let Some(key) = key else { return Err(Refusal::Why(NO_KEY.to_string())) };
    if was.is_some() {
        still(was, &here.as_ref().map(|here| sealed::hash(key, here)).unwrap_or_default())?;
    }
    let previous =
        here.as_ref().and_then(|here| here.get("token")).and_then(Value::as_str).map(str::to_string);
    let Some(plain) = plain else {
        secrets::clear_github_token(paths, id).map_err(|err| {
            Refusal::Why(format!(
                "Octet could not remove the token of the GitHub account `{id}` on this computer: {err:#}"
            ))
        })?;
        return Ok(GithubStep::Cleared { previous });
    };
    let arrived = arrived_github(id, &plain)?;
    // The token first: an account must never be offered without one.
    secrets::set_github_token(paths, id, &arrived.token).map_err(|err| {
        Refusal::Why(format!(
            "Octet could not keep the token of the GitHub account `{id}` on this computer: {err:#}"
        ))
    })?;
    Ok(GithubStep::Written { arrived, previous })
}

/// Put the key store back as it was before `step` (see [`undo_key_step`]).
pub(super) fn undo_github_step(paths: &Paths, id: &str, step: &GithubStep) {
    let undone = match step {
        GithubStep::Nothing | GithubStep::Cleared { previous: None } => Ok(()),
        GithubStep::Written { arrived, previous } => {
            if secrets::github_token(paths, id).as_deref() != Some(arrived.token.as_str()) {
                return;
            }
            match previous {
                Some(previous) => secrets::set_github_token(paths, id, previous),
                None => secrets::clear_github_token(paths, id),
            }
        }
        GithubStep::Cleared { previous: Some(previous) } => match secrets::github_token(paths, id) {
            None => secrets::set_github_token(paths, id, previous),
            Some(_) => Ok(()),
        },
    };
    if let Err(err) = undone {
        eprintln!("could not put back the stored token of GitHub account {id}: {err:#}");
    }
}

/// What an item of `kind` is called in a sentence.
fn what(kind: &str) -> &'static str {
    match kind {
        ACCOUNT => "account",
        GITHUB_ACCOUNT => "GitHub account",
        _ => "tool server",
    }
}

/// The part of an API-key account's record that is shared.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AccountFacts {
    pub id: String,
    pub provider: String,
    pub label: String,
    pub base_url: Option<String>,
}

impl AccountFacts {
    /// `None` for anything but an API-key account: a subscription account
    /// has no facts to share, whatever else is asked.
    pub fn of(account: &Account) -> Option<Self> {
        (account.kind == AccountKind::ApiKey).then(|| Self {
            id: account.id.clone(),
            provider: account.provider.clone(),
            label: account.label.clone(),
            base_url: account.base_url.clone(),
        })
    }
}

impl Known {
    pub fn of(accounts: &[Account], local: &BTreeSet<String>) -> Self {
        Self {
            accounts: accounts.iter().filter_map(AccountFacts::of).collect(),
            local: local.clone(),
            github: Vec::new(),
        }
    }

    /// With the GitHub accounts whose token Octet keeps.
    pub fn with_github(mut self, github: Vec<GithubFacts>) -> Self {
        self.github = github;
        self
    }

    /// Whether a tool server of this name stays on this computer (names
    /// are told apart without regard to case everywhere).
    pub fn is_local(&self, name: &str) -> bool {
        self.local.iter().any(|local| local.eq_ignore_ascii_case(name))
    }
}

/// An account in plain, with the key Octet keeps for it. `Err`: why it
/// cannot be shared from here (a sentence without the key).
pub(super) fn account_content(paths: &Paths, facts: &AccountFacts) -> Result<Value, String> {
    if secrets::api_key_in_env(&facts.id) {
        return Err(format!(
            "its key is given to Octet by this computer's surroundings ({}), not kept by Octet",
            secrets::api_key_env(&facts.id)
        ));
    }
    let Some(key) = secrets::kept_api_key(paths, &facts.id) else {
        return Err("its key could not be read from where this computer keeps keys".to_string());
    };
    Ok(json!({ "provider": facts.provider, "label": facts.label, "base_url": facts.base_url, "key": key }))
}

/// An account as it arrived, read from its plain content.
pub(super) struct ArrivedAccount {
    pub provider: String,
    pub label: String,
    pub base_url: Option<String>,
    pub key: String,
}

pub(super) fn arrived_account(name: &str, content: &Value) -> anyhow::Result<ArrivedAccount> {
    let bad = || anyhow!("The account `{name}` came in a form this Octet does not know.");
    let text = |field: &str| content.get(field).and_then(Value::as_str).map(str::to_string);
    let base_url = match content.get("base_url") {
        None | Some(Value::Null) => None,
        Some(Value::String(url)) => Some(url.clone()),
        Some(_) => return Err(bad()),
    };
    let key = text("key").map(|key| key.trim().to_string()).filter(|key| !key.is_empty()).ok_or_else(bad)?;
    Ok(ArrivedAccount {
        provider: text("provider").ok_or_else(bad)?,
        label: text("label").ok_or_else(bad)?,
        base_url,
        key,
    })
}

/// What taking one API-key account in did to the key store. Worked out off
/// the engine's loop (`KeyWork`), from the account's record as the loop had
/// it; the record follows on the loop, which first checks that the record
/// is still that, and otherwise puts the key store back ([`undo_key_step`]).
pub(super) enum KeyStep {
    /// What is here already is what arrived: nothing to do.
    Nothing,
    /// The key that arrived was written; the record is to follow.
    Written { arrived: ArrivedAccount, base_url: Option<String>, previous: Option<String> },
    /// The key was cleared; the record is to go.
    Cleared { previous: Option<String> },
}

/// The key-store part of taking one API-key account in (`plain`: its
/// content, opened; none: remove it), with `facts` as the account's record
/// was on the loop (`None`: there is none). What is here is compared with
/// what the item says it replaces at the moment the key is written.
pub(super) fn account_key_step(
    paths: &Paths,
    key: Option<&NetworkKey>,
    id: &str,
    facts: Option<&AccountFacts>,
    plain: Option<Value>,
    was: Option<&str>,
) -> Result<KeyStep, Refusal> {
    // What is here now, in plain. An account whose key Octet does not
    // keep, or cannot read just now, is the person's and is left alone.
    let here = match facts {
        Some(facts) => Some(account_content(paths, facts).map_err(|why| {
            Refusal::Why(format!(
                "The account `{id}` on this computer cannot be shared ({why}), so it was left as it is."
            ))
        })?),
        None => None,
    };
    // What is there already is left alone.
    if plain == here {
        return Ok(KeyStep::Nothing);
    }
    // Without the key nothing is changed or removed, whatever the item
    // says: what it replaces could not be known.
    let Some(key) = key else { return Err(Refusal::Why(NO_KEY.to_string())) };
    if was.is_some() {
        still(was, &here.as_ref().map(|here| sealed::hash(key, here)).unwrap_or_default())?;
    }
    let previous = here.as_ref().and_then(|here| here.get("key")).and_then(Value::as_str).map(str::to_string);
    let Some(plain) = plain else {
        secrets::clear_api_key(paths, id).map_err(|err| {
            Refusal::Why(format!(
                "Octet could not remove the key of the account `{id}` on this computer: {err:#}"
            ))
        })?;
        return Ok(KeyStep::Cleared { previous });
    };
    let arrived = arrived_account(id, &plain)?;
    let base_url =
        super::check_new_account(&arrived.provider, AccountKind::ApiKey, arrived.base_url.clone())?;
    // The key first: an account must never be offered without one.
    secrets::set_api_key(paths, id, &arrived.key).map_err(|err| {
        Refusal::Why(format!("Octet could not keep the key of the account `{id}` on this computer: {err:#}"))
    })?;
    Ok(KeyStep::Written { arrived, base_url, previous })
}

/// Put the key store back as it was before `step`, when the record could
/// not follow; only while it still holds what the step left there.
pub(super) fn undo_key_step(paths: &Paths, id: &str, step: &KeyStep) {
    let undone = match step {
        KeyStep::Nothing | KeyStep::Cleared { previous: None } => Ok(()),
        KeyStep::Written { arrived, previous, .. } => {
            if secrets::kept_api_key(paths, id).as_deref() != Some(arrived.key.as_str()) {
                return;
            }
            match previous {
                Some(previous) => secrets::set_api_key(paths, id, previous),
                None => secrets::clear_api_key(paths, id),
            }
        }
        KeyStep::Cleared { previous: Some(previous) } => match secrets::kept_api_key(paths, id) {
            None => secrets::set_api_key(paths, id, previous),
            Some(_) => Ok(()),
        },
    };
    if let Err(err) = undone {
        eprintln!("could not put back the stored key of account {id}: {err:#}");
    }
}

fn cannot_be_shared(kind: &str, name: &str, why: &str) -> String {
    format!("The {} `{name}` on this computer cannot be shared: {why}.", what(kind))
}

fn no_key(kind: &str, name: &str) -> String {
    format!("The {} `{name}` is not shared yet: {NO_KEY}", what(kind))
}

/// A secret item that is here: its kind, its name, and its content in
/// plain or why it cannot be shared.
type Here = (&'static str, String, Result<Value, String>);

/// Every secret item that is here, in plain: (kind, name, its content or
/// why it cannot be shared). A tool server that stays on this computer is
/// not among them. `Err`: the list of tool servers cannot be understood,
/// which is not the same as "there are none".
fn here(paths: &Paths, known: &Known) -> anyhow::Result<Vec<Here>> {
    let mut items = Vec::new();
    for facts in &known.accounts {
        items.push((ACCOUNT, facts.id.clone(), account_content(paths, facts)));
    }
    for facts in &known.github {
        items.push((GITHUB_ACCOUNT, facts.id.clone(), github_content(paths, facts)));
    }
    for (name, entry) in mcp::user_entries(paths)? {
        if !known.is_local(&name) {
            items.push((TOOL_SERVER, name, Ok(entry)));
        }
    }
    Ok(items)
}

/// The secret items as `SharedList` gives them. Without the network key
/// every one of them is listed as unfit, never left out.
///
/// A tool server kept on this computer only is listed as unfit too,
/// whether one of that name is here or not: the link then leaves that name
/// alone entirely (it takes none from the other machines and sends none),
/// and picks it up again as soon as it is shared once more.
pub(super) fn listed(paths: &Paths, known: &Known) -> anyhow::Result<Vec<SharedEntry>> {
    let items = here(paths, known)?;
    let kept = kept_here(paths, known)?;
    if items.is_empty() {
        return Ok(kept);
    }
    let key = sealed::network_key(paths);
    Ok(items
        .into_iter()
        .map(|(kind, name, content)| {
            let (hash, unfit) = match (content, &key) {
                (Err(why), _) => (String::new(), Some(cannot_be_shared(kind, &name, &why))),
                (Ok(_), None) => (String::new(), Some(no_key(kind, &name))),
                (Ok(content), Some(key)) => (sealed::hash(key, &content), None),
            };
            SharedEntry { kind: kind.to_string(), name, hash, unfit, changed: None }
        })
        .chain(kept)
        .collect())
}

/// The tool servers kept on this computer only, as unfit entries (under
/// the spelling of the one here, when there is one).
fn kept_here(paths: &Paths, known: &Known) -> anyhow::Result<Vec<SharedEntry>> {
    if known.local.is_empty() {
        return Ok(Vec::new());
    }
    let entries = mcp::user_entries(paths)?;
    let mut kept: Vec<SharedEntry> = Vec::new();
    for local in &known.local {
        let name = entries.keys().find(|name| name.eq_ignore_ascii_case(local)).unwrap_or(local).clone();
        if kept.iter().any(|entry| entry.name.eq_ignore_ascii_case(&name)) {
            continue;
        }
        let why = format!(
            "The tool server `{name}` is kept on this computer only; to share it: octet mcp share {name}"
        );
        kept.push(SharedEntry {
            kind: TOOL_SERVER.to_string(),
            name,
            hash: String::new(),
            unfit: Some(why),
            changed: None,
        });
    }
    Ok(kept)
}

/// One secret item in plain, as it is here now. `Ok(None)`: it is not
/// here. `Err`: it is here but cannot be shared.
pub(super) fn read(paths: &Paths, known: &Known, kind: &str, name: &str) -> Result<Option<Value>, String> {
    if kind == ACCOUNT {
        return match known.accounts.iter().find(|facts| facts.id == name) {
            Some(facts) => account_content(paths, facts).map(Some),
            None => Ok(None),
        };
    }
    if kind == GITHUB_ACCOUNT {
        return match known.github.iter().find(|facts| facts.id == name) {
            Some(facts) => github_content(paths, facts).map(Some),
            None => Ok(None),
        };
    }
    if known.is_local(name) {
        return Ok(None);
    }
    let entries = mcp::user_entries(paths).map_err(|err| format!("{err:#}"))?;
    Ok(entries.get(name).cloned())
}

/// One secret item as `SharedGet` hands it out: sealed with `key` (read
/// once for the whole request), with the hash `SharedList` gives for
/// exactly that content. Without content when it is not here, cannot be
/// shared, or there is no key to seal it with.
pub(super) fn handed(
    paths: &Paths,
    key: Option<&NetworkKey>,
    known: &Known,
    kind: &str,
    name: &str,
) -> SharedItem {
    let mut item = SharedItem { kind: kind.to_string(), name: name.to_string(), ..SharedItem::default() };
    let Some(key) = key else { return item };
    let Ok(Some(content)) = read(paths, known, kind, name) else { return item };
    if let Ok(sealed) = sealed::seal(key, kind, name, &content) {
        item.hash = Some(sealed::hash(key, &content));
        item.content = Some(sealed);
    }
    item
}

/// Open the sealed content of an item that arrived (`None`: it arrived
/// without, to be removed here).
pub(super) fn opened(key: Option<&NetworkKey>, item: &SharedItem) -> Result<Option<Value>, Refusal> {
    let Some(content) = &item.content else { return Ok(None) };
    let Some(key) = key else { return Err(Refusal::Why(NO_KEY.to_string())) };
    match sealed::open(key, &item.kind, &item.name, content) {
        Ok(plain) => Ok(Some(plain)),
        Err(NotOpened::OtherKey(_)) => Err(Refusal::Why(
            "It was sealed with a key for sharing secrets that this computer does not have (yet)."
                .to_string(),
        )),
        Err(NotOpened::Damaged) => Err(Refusal::Why(format!(
            "The {} `{}` could not be opened: it did not arrive the way it was sealed.",
            what(&item.kind),
            item.name
        ))),
    }
}

/// Take one tool server in: write its entry, or remove it. True when the
/// file was changed.
pub(super) fn apply_tool_server(
    paths: &Paths,
    key: Option<&NetworkKey>,
    known: &Known,
    item: &SharedItem,
) -> Result<bool, Refusal> {
    let name = item.name.as_str();
    if known.is_local(name) {
        return Err(Refusal::Why(format!(
            "The tool server `{name}` is kept on this computer only, so the one from your other machines was \
             not taken."
        )));
    }
    let arrived = opened(key, item)?;
    let entries = mcp::user_entries(paths)?;
    let here = entries.get(name);
    if let (Some(arrived), Some(here)) = (&arrived, here) {
        // What is there already is left alone.
        if arrived == here {
            return Ok(false);
        }
    }
    if arrived.is_none() && here.is_none() && item.was.as_deref().is_none_or(str::is_empty) {
        return Ok(false);
    }
    // What it replaces is still what it said: only knowable with the key.
    // Without the key nothing is changed or removed, whatever the item says.
    let Some(key) = key else { return Err(Refusal::Why(NO_KEY.to_string())) };
    if item.was.is_some() {
        still(item.was.as_deref(), &here.map(|here| sealed::hash(key, here)).unwrap_or_default())?;
    }
    match arrived {
        Some(entry) => {
            if let Some(problem) = mcp::entry_problem(name, &entry) {
                return Err(Refusal::Why(format!("The tool server `{name}` cannot be used here: {problem}")));
            }
            mcp::put_user_entry(paths, name, &entry)?;
            Ok(true)
        }
        None => Ok(mcp::remove_user_entry(paths, name)?),
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;

    fn scratch(name: &str) -> Paths {
        let root = std::env::temp_dir().join(format!("octet-shared-secrets-{name}-{}", octet_core::new_id()));
        Paths::at(root)
    }

    fn account(id: &str, kind: AccountKind, provider: &str) -> Account {
        Account {
            id: id.into(),
            provider: provider.into(),
            kind,
            label: "Work".into(),
            profile_dir: (kind == AccountKind::Subscription).then(|| "profiles/x".into()),
            identity: Some("me@example.com".into()),
            usage: Vec::new(),
            exhausted_until: None,
            paused: true,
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

    #[test]
    fn a_subscription_account_is_never_part_of_what_is_shared() {
        let accounts = [
            account("sub-1", AccountKind::Subscription, "claude"),
            account("api-1", AccountKind::ApiKey, "openai-api"),
            account("sub-2", AccountKind::Subscription, "codex"),
        ];
        assert_eq!(AccountFacts::of(&accounts[0]), None);
        let known = Known::of(&accounts, &BTreeSet::new());
        let ids: Vec<&str> = known.accounts.iter().map(|facts| facts.id.as_str()).collect();
        assert_eq!(ids, ["api-1"], "only the API-key account");
        // And what is shared of that one is its service, label and address:
        // nothing that belongs to this machine alone.
        assert_eq!(
            known.accounts[0],
            AccountFacts {
                id: "api-1".into(),
                provider: "openai-api".into(),
                label: "Work".into(),
                base_url: None
            }
        );
    }

    #[test]
    fn an_arriving_account_is_read_strictly() {
        let good = json!({ "provider": "openai-api", "label": "Work", "base_url": null, "key": " sk-1 " });
        let read = arrived_account("a", &good).unwrap();
        assert_eq!((read.provider.as_str(), read.key.as_str(), read.base_url), ("openai-api", "sk-1", None));
        let with = json!({ "provider": "compatible", "label": "L", "base_url": "http://x/v1", "key": "k" });
        assert_eq!(arrived_account("a", &with).unwrap().base_url.as_deref(), Some("http://x/v1"));
        for wrong in [
            json!("text"),
            json!({ "provider": "openai-api", "label": "Work" }),
            json!({ "provider": "openai-api", "label": "Work", "key": "  " }),
            json!({ "provider": "openai-api", "label": "Work", "key": 5 }),
            json!({ "provider": 1, "label": "Work", "key": "k" }),
            json!({ "provider": "openai-api", "label": "Work", "key": "k", "base_url": 5 }),
        ] {
            let said = arrived_account("a", &wrong).err().expect("refused").to_string();
            assert!(said.contains("came in a form") && !said.contains("sk-"), "{wrong}: {said}");
        }
    }

    #[test]
    fn a_change_is_held_to_what_it_says_it_replaces() {
        assert!(still(None, "ab").is_ok(), "no condition");
        assert!(still(Some("ab"), "ab").is_ok());
        assert!(still(Some(""), "").is_ok(), "expected to be absent, and is");
        assert!(matches!(still(Some("ab"), "cd"), Err(Refusal::ChangedHere)));
        assert!(matches!(still(Some(""), "cd"), Err(Refusal::ChangedHere)));
        assert!(matches!(still(Some("ab"), ""), Err(Refusal::ChangedHere)));
    }

    #[test]
    fn a_tool_server_is_listed_sealed_and_taken_in_but_not_one_that_stays_here() {
        let paths = scratch("servers");
        let key = NetworkKey { id: "k1".into(), bytes: [5; 32] };
        let entry = json!({ "command": "npx", "args": ["-y", "gh"], "env": { "TOKEN": "tok-secret-123" } });
        mcp::put_user_entry(&paths, "github", &entry).unwrap();
        mcp::put_user_entry(&paths, "notes", &json!({ "command": "node" })).unwrap();
        let known = Known { local: ["Notes".to_string()].into(), ..Known::default() };
        let all = Known::default();

        // (The key is handed in here; the key store is not part of this test.)
        let names = |known: &Known| -> Vec<String> {
            here(&paths, known).unwrap().into_iter().map(|(_, name, _)| name).collect()
        };
        assert_eq!(names(&all), ["github", "notes"]);
        assert_eq!(names(&known), ["github"], "the one that stays here is not listed, whatever its capitals");
        // It is listed unfit instead, under its spelling here, so that the
        // link leaves that name alone; so is one that is not here (yet).
        let both = Known { local: ["Notes".to_string(), "later".to_string()].into(), ..Known::default() };
        let kept = kept_here(&paths, &both).unwrap();
        let kept: Vec<(&str, &str, &str)> = kept
            .iter()
            .map(|entry| {
                (entry.kind.as_str(), entry.name.as_str(), entry.unfit.as_deref().unwrap_or_default())
            })
            .collect();
        assert_eq!(kept.len(), 2, "{kept:?}");
        assert_eq!((kept[0].0, kept[0].1), (TOOL_SERVER, "notes"));
        assert!(
            kept[0].2.contains("kept on this computer only; to share it: octet mcp share notes"),
            "{kept:?}"
        );
        assert_eq!(kept[1].1, "later");
        assert!(kept_here(&paths, &all).unwrap().is_empty());
        assert_eq!(read(&paths, &known, TOOL_SERVER, "notes"), Ok(None));
        assert_eq!(read(&paths, &known, TOOL_SERVER, "github"), Ok(Some(entry.clone())));

        // Taking one in: sealed for exactly this name, held to what it replaces.
        let arriving = json!({ "command": "node", "args": ["s.js"], "env": { "TOKEN": "tok-other-456" } });
        let item = |name: &str, content: Option<&Value>, was: Option<String>| SharedItem {
            kind: TOOL_SERVER.into(),
            name: name.into(),
            content: content.map(|content| sealed::seal(&key, TOOL_SERVER, name, content).unwrap()),
            hash: None,
            was,
        };
        let why = |refusal: Result<bool, Refusal>| match refusal {
            Err(Refusal::Why(why)) => why,
            Err(Refusal::ChangedHere) => "changed here".to_string(),
            Ok(changed) => panic!("taken ({changed})"),
        };
        // One of the name of a server that stays here is not taken.
        let said = why(apply_tool_server(&paths, Some(&key), &known, &item("notes", Some(&arriving), None)));
        assert!(said.contains("kept on this computer only"), "{said}");
        let said = why(apply_tool_server(&paths, Some(&key), &known, &item("NOTES", None, None)));
        assert!(said.contains("kept on this computer only"), "{said}");
        // Without the key, or with another: said, and nothing is written.
        let said = why(apply_tool_server(&paths, None, &all, &item("new", Some(&arriving), None)));
        assert_eq!(said, NO_KEY);
        let other = NetworkKey { id: "k2".into(), bytes: [6; 32] };
        let said = why(apply_tool_server(&paths, Some(&other), &all, &item("new", Some(&arriving), None)));
        assert!(said.contains("does not have (yet)"), "{said}");
        // Sealed for another name: it does not open.
        let mut moved = item("github", Some(&arriving), None);
        moved.name = "new".into();
        let said = why(apply_tool_server(&paths, Some(&key), &all, &moved));
        assert!(said.contains("could not be opened") && !said.contains("tok-"), "{said}");
        assert_eq!(names(&all), ["github", "notes"], "nothing was written by any of it");

        // A stale `was` changes nothing and says so; the right one is taken.
        let stale = item("github", Some(&arriving), Some(sealed::hash(&key, &json!({ "command": "old" }))));
        assert_eq!(why(apply_tool_server(&paths, Some(&key), &all, &stale)), "changed here");
        let absent = item("github", Some(&arriving), Some(String::new()));
        assert_eq!(why(apply_tool_server(&paths, Some(&key), &all, &absent)), "changed here");
        assert_eq!(read(&paths, &all, TOOL_SERVER, "github"), Ok(Some(entry.clone())));
        let right = item("github", Some(&arriving), Some(sealed::hash(&key, &entry)));
        assert!(matches!(apply_tool_server(&paths, Some(&key), &all, &right), Ok(true)));
        assert_eq!(read(&paths, &all, TOOL_SERVER, "github"), Ok(Some(arriving.clone())));
        // The same again: left alone.
        assert!(matches!(apply_tool_server(&paths, Some(&key), &all, &right), Ok(false)));
        // New, expected to be absent; then removed, held to what it is.
        let new = item("new", Some(&arriving), Some(String::new()));
        assert!(matches!(apply_tool_server(&paths, Some(&key), &all, &new), Ok(true)));
        let gone = item("new", None, Some("not-what-is-here".into()));
        assert_eq!(why(apply_tool_server(&paths, Some(&key), &all, &gone)), "changed here");
        let gone = item("new", None, Some(sealed::hash(&key, &arriving)));
        assert!(matches!(apply_tool_server(&paths, Some(&key), &all, &gone), Ok(true)));
        assert!(matches!(apply_tool_server(&paths, Some(&key), &all, &item("new", None, None)), Ok(false)));
        // A name that differs only in capitals from one here is not taken.
        let said = why(apply_tool_server(&paths, Some(&key), &all, &item("GitHub", Some(&arriving), None)));
        assert!(said.contains("`github` is on this computer's list already"), "{said}");
        // An entry Octet cannot use is not written.
        let odd = json!({ "type": "sse", "url": "https://example.com" });
        let said = why(apply_tool_server(&paths, Some(&key), &all, &item("odd", Some(&odd), None)));
        assert!(said.contains("cannot be used here"), "{said}");
        let _ = std::fs::remove_dir_all(paths.root());
    }

    #[test]
    fn a_list_of_tool_servers_that_cannot_be_read_is_not_an_empty_one() {
        let paths = scratch("broken");
        std::fs::create_dir_all(paths.root()).unwrap();
        std::fs::write(paths.mcp_file(), "{ not json").unwrap();
        assert!(here(&paths, &Known::default()).is_err());
        assert!(listed(&paths, &Known::default()).is_err());
        let _ = std::fs::remove_dir_all(paths.root());
    }
}
