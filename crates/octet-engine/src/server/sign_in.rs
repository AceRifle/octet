//! Signing in as a short conversation instead of a terminal window.
//!
//! `SignInStart` starts the vendor's own sign-in program for a new account
//! (`octet_accounts::guided`), away from this loop; the answer says where
//! the person has to go. `SignInCode` hands a pasted code to that program.
//! When it has finished, the account is added and every window is told
//! (`Notification::SignInDone`).
//!
//! The vendor's program does the whole sign-in and keeps the login in the
//! account's own folder. The address and the code are passed along and
//! nothing else: they are not kept and never written to a log.

use std::path::PathBuf;

use anyhow::{anyhow, bail, Result};
use chrono::Utc;
use octet_accounts::guided::{self, Input, Shown, Update};
use octet_accounts::{same_sign_in, signed_in_name};
use octet_backend::provider::{provider_name, resolve_provider};
use octet_core::model::{Account, AccountKind};
use octet_core::proc;
use octet_core::proto::{EngineFrame, Notification, Response, SignInStep};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::signed_in::signed_in_as_another;
use super::{Engine, Msg, Reply};

/// A sign-in that is under way.
pub(super) struct SignIn {
    provider: String,
    /// The account it becomes, and the folder its login is kept in.
    account: String,
    /// `None` for a program with one sign-in for the whole computer.
    profile_dir: Option<PathBuf>,
    scratch: PathBuf,
    label: Option<String>,
    /// The id of another machine's account this sign-in is for: the new
    /// account gets it, when it is signed in as the same name.
    wanted: Option<String>,
    /// The id of an existing account on this computer being signed in again,
    /// in its own folder.
    again: Option<String>,
    /// To the vendor's program: a code, or "give up".
    input: mpsc::UnboundedSender<Input>,
    /// The window that asked, when it can follow a sign-in that changes
    /// after the first answer (`SignInStart::code_free`): it alone is told
    /// (`Notification::SignInChanged`).
    follows: Option<u64>,
    /// The request that started it, until it has been answered.
    reply: Option<Reply>,
    /// Given up: when the program has gone, only its folder is tidied away.
    cancelled: bool,
    task: JoinHandle<()>,
}

impl Engine {
    /// A sign-in of `provider`'s is under way (its program runs).
    pub(super) fn signing_in_to(&self, provider: &str) -> bool {
        self.sign_ins.values().any(|sign_in| sign_in.provider == provider)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn sign_in_start(
        &mut self,
        reply: Reply,
        provider: &str,
        label: Option<String>,
        device: bool,
        wanted: Option<String>,
        code_free: bool,
        again: Option<String>,
    ) -> Result<Option<Response>> {
        let Some(spec) = resolve_provider(provider) else {
            bail!("Octet does not know a subscription called `{provider}`.");
        };
        if !spec.guided_sign_in {
            bail!(
                "Octet cannot sign in to {} without a terminal yet. Use this instead: octet account add {}",
                spec.name,
                spec.id
            );
        }
        if self.held_by_update(spec.id) {
            bail!("{} is being updated. Sign in when that has finished.", spec.name);
        }
        // One sign-in for the whole computer: one account of it. With that
        // account here already, this signs the computer in again (its
        // sign-in ran out, say) and the account stays as it is.
        let shared_login = !spec.has_profiles();
        // Signing in here to an account of another machine's: under its id.
        let wanted = wanted.map(|id| id.trim().to_string());
        let again = again.map(|id| id.trim().to_string());
        let again_target = match again {
            Some(id) => {
                if wanted.is_some() {
                    bail!(
                        "Give either the account to sign in again or another computer's account, not both."
                    );
                }
                let existing = self.account_here(&id)?;
                if existing.kind == AccountKind::ApiKey {
                    bail!("“{}” is an API key: there is no sign-in to do again.", existing.label);
                }
                if existing.provider != spec.id {
                    let theirs = provider_name(&existing.provider).unwrap_or(&existing.provider);
                    bail!("“{}” is a {theirs} account, not a {} one.", existing.label, spec.name);
                }
                Some((existing.id.clone(), existing.profile_dir.clone(), existing.identity.clone()))
            }
            None => {
                if let Some(id) = &wanted {
                    let plain = !id.is_empty()
                        && id.len() <= 128
                        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
                    if !plain {
                        bail!("`{id}` is not an account id Octet can use.");
                    }
                    if let Some(here) = self.accounts.iter().find(|account| account.id == *id) {
                        bail!("This computer already has that account (“{}”).", here.label);
                    }
                    if let Some(other) = self.elsewhere_as(id) {
                        if other.provider != spec.id {
                            let theirs = provider_name(&other.provider).unwrap_or(&other.provider);
                            bail!("That account is a {theirs} account, not a {} one.", spec.name);
                        }
                    }
                }
                None
            }
        };
        // One at a time per program: a second one would fight the first
        // (Codex listens on one fixed port). The older one makes way.
        let older: Vec<String> = self
            .sign_ins
            .iter()
            .filter(|(_, sign_in)| sign_in.provider == spec.id && !sign_in.cancelled)
            .map(|(id, _)| id.clone())
            .collect();
        for id in &older {
            self.sign_in_give_up(id, Some("Another sign-in was started in its place."));
        }
        // Their programs must have gone before this one's starts.
        let mut waits = Vec::new();
        for sign_in in self.sign_ins.values_mut().filter(|sign_in| sign_in.provider == spec.id) {
            waits.push(std::mem::replace(&mut sign_in.task, tokio::spawn(async {})));
        }

        let id = octet_core::new_id();
        let (account, profile_dir, again, again_email) = match again_target {
            Some((existing_id, existing_profile, existing_identity)) => {
                let profile_dir = (!shared_login).then_some(existing_profile).flatten();
                let email = existing_identity.as_deref().and_then(email_from_identity);
                (existing_id.clone(), profile_dir, Some(existing_id), email)
            }
            None => {
                let account = octet_core::new_id();
                // (The login's folder is never named after an id from elsewhere.) A
                // program with one sign-in for the computer keeps it where it keeps it.
                let profile_dir = (!shared_login).then(|| self.paths.profile_dir(&account));
                (account, profile_dir, None, None)
            }
        };
        let scratch = self.paths.root().join("sign-in").join(&id);
        let helper = proc::current_binary(&self.paths);
        let temp_root = self.paths.program_temp_dir();
        let (input, heard) = mpsc::unbounded_channel();
        let inbox = self.inbox.clone();
        let task = {
            let (id, profile_dir, scratch) = (id.clone(), profile_dir.clone(), scratch.clone());
            tokio::spawn(async move {
                for wait in waits {
                    let _ = wait.await;
                }
                let tell = {
                    let (inbox, id) = (inbox.clone(), id.clone());
                    move |update: Update| {
                        let id = id.clone();
                        let _ = inbox.send(Msg::Then(Box::new(move |engine| match update {
                            Update::Show(shown) => engine.sign_in_shown(&id, shown),
                            Update::Said(text) => engine.sign_in_said(&id, text),
                        })));
                    }
                };
                let folders = guided::Folders {
                    profile: profile_dir.as_deref(),
                    scratch: &scratch,
                    helper: &helper,
                    temp_root: &temp_root,
                    email: again_email.as_deref(),
                };
                let ran = guided::run(spec, folders, device, code_free, heard, tell).await;
                // The program says it went through; whether somebody is in
                // fact signed in is what counts (for a program with one
                // sign-in for the computer: whoever that is now). A sign-in
                // without a code found that out itself, as a thread would.
                let outcome = match ran {
                    Ok(Some(identity)) => Ok(identity),
                    Ok(None) => match octet_accounts::identity(spec, profile_dir.as_deref()).await {
                        Ok(Some(identity)) => Ok(identity),
                        Ok(None) => Err(format!(
                            "{} said the sign-in went through, but nobody is signed in to it on this computer, \
                             so no account was added.",
                            spec.name
                        )),
                        // Antigravity's own sentence already says what happened.
                        Err(err) if err.is::<octet_backend::antigravity::CouldNotTell>() => Err(err.to_string()),
                        Err(err) => Err(format!("Octet could not check the {} sign-in: {err:#}", spec.name)),
                    },
                    Err(why) => Err(why),
                };
                let _ = inbox.send(Msg::Then(Box::new(move |engine| engine.sign_in_ended(&id, outcome))));
            })
        };
        // Should the engine end without tidying up (a crash, the power),
        // the next one finds here which folder belonged to a sign-in.
        // Never written for a sign-in of an existing account (`again`): its
        // folder is never swept.
        let noted = std::fs::create_dir_all(&scratch).and_then(|()| match (&again, &profile_dir) {
            (None, Some(folder)) => {
                std::fs::write(scratch.join(FOLDER_NOTE), folder.to_string_lossy().as_bytes())
            }
            _ => Ok(()),
        });
        if let Err(err) = noted {
            eprintln!("[{}] could not make a folder for a sign-in: {err}", Utc::now());
        }
        self.sign_ins.insert(
            id,
            SignIn {
                provider: spec.id.to_string(),
                account,
                profile_dir,
                scratch,
                label: if again.is_some() {
                    None
                } else {
                    label.map(|label| label.trim().to_string()).filter(|label| !label.is_empty())
                },
                wanted,
                again,
                input,
                follows: code_free.then_some(reply.conn),
                reply: Some(reply),
                cancelled: false,
                task,
            },
        );
        Ok(None)
    }

    /// The vendor's program has said where the person has to go.
    fn sign_in_shown(&mut self, id: &str, shown: Shown) {
        let Some(sign_in) = self.sign_ins.get_mut(id).filter(|sign_in| !sign_in.cancelled) else { return };
        let step = SignInStep {
            id: id.to_string(),
            provider: sign_in.provider.clone(),
            address: shown.address,
            local_address: shown.local_address,
            opened: shown.opened,
            wants_code: shown.wants_code,
            show_code: shown.show_code,
            ends_with_code: shown.ends_with_code,
            why_code: shown.why_code,
        };
        // The first time: that is what the window was waiting for.
        if let Some(reply) = sign_in.reply.take() {
            self.answer(reply, Ok(Response::SignIn(step)));
            return;
        }
        // Later, only to a window that can follow a change (a sign-in
        // without a code that turned into the code way), and to it alone:
        // an address is for the person who asked.
        let Some(conn) = sign_in.follows else { return };
        let Ok(line) = serde_json::to_string(&EngineFrame::Notify(Notification::SignInChanged(step))) else {
            return;
        };
        if let Some(ui) = self.uis.get(&conn) {
            let _ = ui.tx.send(line);
        }
    }

    /// The vendor's program said something to the person and waits on.
    fn sign_in_said(&mut self, id: &str, text: String) {
        let Some(sign_in) = self.sign_ins.get(id).filter(|sign_in| !sign_in.cancelled) else { return };
        let provider = sign_in.provider.clone();
        self.broadcast(&Notification::SignInSaid { id: id.to_string(), provider, text });
    }

    /// The vendor's program has gone: with who is signed in now, or with
    /// one sentence saying why nobody is.
    fn sign_in_ended(&mut self, id: &str, outcome: Result<String, String>) {
        let Some(sign_in) = self.sign_ins.remove(id) else { return };
        let _ = std::fs::remove_dir_all(&sign_in.scratch);
        let added = match outcome {
            _ if sign_in.cancelled => Err(guided::CANCELLED.to_string()),
            Ok(identity) => self.sign_in_account(&sign_in, identity).map_err(|err| format!("{err:#}")),
            Err(why) => Err(why),
        };
        if let (Err(_), Some(folder)) = (&added, &sign_in.profile_dir) {
            let remove = match &sign_in.again {
                None => true,
                Some(account_id) => {
                    !self.accounts.iter().any(|account| account.id == *account_id)
                        && folder.starts_with(self.paths.profiles_dir())
                }
            };
            if remove {
                // Nobody signed in (or the account was removed meanwhile):
                // the folder goes (as a link, should anything in it be one).
                let _ = octet_core::folder_link::remove_tree(folder);
            }
        }
        if sign_in.cancelled {
            // Whoever gave it up was told then.
            return;
        }
        match (sign_in.reply, added) {
            // It was over before there was anything to show.
            (Some(reply), Err(why)) => self.answer(reply, Err(anyhow!("{why}"))),
            (reply, added) => {
                if let Some(reply) = reply {
                    let step = SignInStep {
                        id: id.to_string(),
                        provider: sign_in.provider.clone(),
                        ..SignInStep::default()
                    };
                    self.answer(reply, Ok(Response::SignIn(step)));
                }
                let (account, error, note) = match added {
                    Ok((account, note)) => (Some(account), None, note),
                    Err(why) => (None, Some(why), None),
                };
                let resumed = account.as_ref().map(|account| (account.id.clone(), account.provider.clone()));
                self.broadcast(&Notification::SignInDone {
                    id: id.to_string(),
                    provider: sign_in.provider,
                    account,
                    error,
                    note,
                });
                if let Some((account_id, provider)) = resumed {
                    self.resume_after_sign_in(&account_id, &provider);
                }
            }
        }
    }

    /// Add the account that was signed in to, with a sentence when it did
    /// not become the other machine's account it was meant to be.
    fn sign_in_account(&mut self, sign_in: &SignIn, identity: String) -> Result<(Account, Option<String>)> {
        let spec = resolve_provider(&sign_in.provider).ok_or_else(|| anyhow!("unknown provider"))?;
        if let Some(again_id) = &sign_in.again {
            let Some(mut account) = self.accounts.iter().find(|account| account.id == *again_id).cloned()
            else {
                bail!("The account was removed while it was being signed in again, so nothing was changed.");
            };
            let old = account.identity.clone();
            let note = match old.as_deref() {
                Some(old) => match (signed_in_name(old), signed_in_name(&identity)) {
                    (Some(old_name), Some(new_name)) if !same_sign_in(old, &identity) => {
                        account.usage.clear();
                        account.exhausted_until = None;
                        account.limit_resets_at = None;
                        account.usage_checked_at = None;
                        account.plan = None;
                        let old_who = old.split(" (").next().unwrap_or(old).trim();
                        let new_who = identity.split(" (").next().unwrap_or(&identity).trim();
                        if account.label == old_who
                            && !new_who.is_empty()
                            && !self
                                .accounts
                                .iter()
                                .any(|other| other.id != account.id && other.label == new_who)
                        {
                            account.label = new_who.to_string();
                        }
                        Some(format!("It is now signed in as {new_name}, not as {old_name}."))
                    }
                    _ => None,
                },
                None => None,
            };
            account.identity = Some(identity);
            let shown = self.add_account(account)?;
            self.usage_ask_now(&shown.id);
            return Ok((shown, note));
        }
        // One sign-in for the whole computer, whose account is here already
        // (or was connected meanwhile, from a terminal say): signed in
        // again, it is that account still.
        if !spec.has_profiles() {
            if let Some(mut account) =
                self.accounts.iter().find(|account| account.provider == spec.id).cloned()
            {
                account.identity = Some(identity);
                return Ok((self.add_account(account)?, None));
            }
        }
        let fresh = sign_in.account.clone();
        let (id, note) = match &sign_in.wanted {
            None => (fresh, None),
            Some(wanted) if self.accounts.iter().any(|account| account.id == *wanted) => (
                fresh,
                Some(
                    "This computer got an account of that id while the sign-in was under way, so it was added \
                     as its own account."
                        .to_string(),
                ),
            ),
            Some(wanted) => match self.elsewhere_as(wanted) {
                // Signed in as somebody else than the account there: its
                // own account, under an id of its own.
                Some(other)
                    if signed_in_name(&identity).is_some()
                        && signed_in_name(&other.identity).is_some()
                        && !same_sign_in(&identity, &other.identity) =>
                {
                    (fresh, Some(signed_in_as_another(&identity, &other)))
                }
                _ => (wanted.clone(), None),
            },
        };
        // The name given; else, as the other machine's account, the name it
        // has there; else who signed in.
        let theirs = sign_in
            .wanted
            .as_deref()
            .filter(|wanted| *wanted == id)
            .and_then(|wanted| self.elsewhere_as(wanted))
            .map(|other| other.label)
            .filter(|label| !label.trim().is_empty());
        let label = match sign_in.label.clone().or(theirs) {
            Some(label) => label,
            None => octet_accounts::default_label(spec, &identity, &self.accounts),
        };
        let account = self.add_account(Account {
            id,
            provider: sign_in.provider.clone(),
            kind: AccountKind::Subscription,
            label,
            profile_dir: sign_in.profile_dir.clone(),
            identity: Some(identity),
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
        })?;
        Ok((account, note))
    }

    pub(super) fn sign_in_code(&mut self, id: &str, code: String) -> Result<Response> {
        let Some(sign_in) = self.sign_ins.get(id).filter(|sign_in| !sign_in.cancelled) else {
            bail!("That sign-in is no longer under way. Start it again.");
        };
        if code.trim().is_empty() {
            bail!("There is no code to pass on.");
        }
        if sign_in.input.send(Input::Code(code)).is_err() {
            bail!("That sign-in is no longer under way. Start it again.");
        }
        Ok(Response::Ok)
    }

    pub(super) fn sign_in_cancel(&mut self, id: &str) -> Response {
        self.sign_in_give_up(id, None);
        Response::Ok
    }

    /// Give up every sign-in that is signing `account` in again.
    pub(super) fn sign_ins_of_account_stop(&mut self, account: &str) {
        let ids: Vec<String> = self
            .sign_ins
            .iter()
            .filter(|(_, sign_in)| sign_in.again.as_deref() == Some(account) && !sign_in.cancelled)
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            self.sign_in_give_up(&id, Some("The account was removed."));
        }
    }

    /// Stop a sign-in. Its folder goes once the vendor's program has
    /// (`sign_in_ended`). `why`: tell the windows, with this sentence.
    fn sign_in_give_up(&mut self, id: &str, why: Option<&str>) {
        let Some(sign_in) = self.sign_ins.get_mut(id).filter(|sign_in| !sign_in.cancelled) else { return };
        sign_in.cancelled = true;
        let _ = sign_in.input.send(Input::Cancel);
        let (reply, provider) = (sign_in.reply.take(), sign_in.provider.clone());
        let said = why.unwrap_or(guided::CANCELLED);
        if let Some(reply) = reply {
            self.answer(reply, Err(anyhow!("{said}")));
        } else if why.is_some() {
            self.broadcast(&Notification::SignInDone {
                id: id.to_string(),
                provider,
                account: None,
                error: Some(said.to_string()),
                note: None,
            });
        }
    }

    /// The engine is leaving: no vendor program is left waiting for a
    /// sign-in nobody can finish, and nothing of one is left lying about.
    pub(super) async fn sign_ins_stop(&mut self) {
        let ids: Vec<String> = self.sign_ins.keys().cloned().collect();
        for id in &ids {
            let name =
                self.sign_ins.get(id).and_then(|sign_in| provider_name(&sign_in.provider)).unwrap_or("it");
            let why =
                format!("Octet was restarted before the sign-in to {name} was finished. Start it again.");
            self.sign_in_give_up(id, Some(&why));
        }
        // Their programs are being stopped; the folders go once they have.
        let left: Vec<SignIn> = self.sign_ins.drain().map(|(_, sign_in)| sign_in).collect();
        for sign_in in left {
            let _ = tokio::time::timeout(STOP_LIMIT, sign_in.task).await;
            let _ = std::fs::remove_dir_all(&sign_in.scratch);
            if sign_in.again.is_none() {
                if let Some(folder) = &sign_in.profile_dir {
                    let _ = octet_core::folder_link::remove_tree(folder);
                }
            }
        }
    }

    /// What an engine that ended without tidying up left of its sign-ins:
    /// the folder of each, and the folder made for the login nobody got.
    pub(super) fn sign_ins_sweep(&self) {
        let Ok(left) = std::fs::read_dir(self.paths.root().join("sign-in")) else { return };
        for entry in left.flatten() {
            let scratch = entry.path();
            if let Ok(folder) = std::fs::read_to_string(scratch.join(FOLDER_NOTE)) {
                let folder = PathBuf::from(folder.trim());
                // Only ever a folder of Octet's own, and never an account's.
                let unused = folder.starts_with(self.paths.profiles_dir())
                    && !self
                        .accounts
                        .iter()
                        .any(|account| account.profile_dir.as_deref() == Some(folder.as_path()));
                if unused {
                    let _ = octet_core::folder_link::remove_tree(&folder);
                }
            }
            let _ = std::fs::remove_dir_all(&scratch);
        }
    }
}

/// The file in a sign-in's own folder that names the folder made for the
/// login.
const FOLDER_NOTE: &str = "folder";
/// How long a vendor's program gets to be stopped when the engine leaves.
const STOP_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Extract a clean email address from an account's stored `identity` string
/// (such as `"me@example.com (max)"` or `"me@example.com"`), returning `None`
/// if no valid email token is present.
fn email_from_identity(identity: &str) -> Option<String> {
    let head = identity.split(" (").next().unwrap_or(identity).trim();
    if !head.is_empty()
        && head.contains('@')
        && !head.starts_with('-')
        && !head.chars().any(char::is_whitespace)
    {
        return Some(head.to_string());
    }
    identity
        .split_whitespace()
        .map(|tok| tok.trim_matches(|c: char| matches!(c, '<' | '>' | '(' | ')' | ',' | ';')))
        .find(|tok| {
            !tok.is_empty()
                && tok.contains('@')
                && !tok.starts_with('-')
                && !tok.chars().any(char::is_whitespace)
        })
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn email_from_identity_trims_plan_suffix_and_rejects_non_emails() {
        assert_eq!(email_from_identity("me@example.com (max)").as_deref(), Some("me@example.com"));
        assert_eq!(email_from_identity("me@example.com").as_deref(), Some("me@example.com"));
        assert_eq!(email_from_identity("Alice <alice@example.com>").as_deref(), Some("alice@example.com"));
        assert_eq!(email_from_identity("signed in"), None);
        assert_eq!(email_from_identity("-flag@example.com"), None);
    }
}
