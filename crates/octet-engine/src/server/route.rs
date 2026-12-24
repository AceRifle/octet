//! What a thread runs on: Model Profiles, account failover and the settings
//! that go with them.
//!
//! A thread that follows a priority list (a profile, or one model with the
//! failover switch on) stays on whatever is working until that runs out, then
//! moves down the list — between messages, or in the middle of one.

use chrono::Local;
use octet_backend::provider::{is_known, resolve_provider_id};
use octet_core::proto::Voice;
use octet_routing::route::{validate_profile, Candidate};

use super::*;

/// Minimum elapsed time after a primary account's `exhausted_until` reset
/// before auto-returning a failed-over profile thread to row 0.
const PRIMARY_RETURN_GRACE_SECS: i64 = 60;
/// Minimum cooldown between automatic returns to primary per thread to prevent
/// thrashing if limits immediately re-trigger.
const PRIMARY_RETURN_COOLDOWN: Duration = Duration::from_secs(10 * 60);

impl Engine {
    /// Row 0 of the thread's Model Profile, if it follows one.
    fn primary_row_of(&self, meta: &ThreadMeta) -> Option<Target> {
        let alias = meta.profile.as_deref()?;
        self.profile(alias).ok()?.rows.first().cloned()
    }

    /// Find an available account for `primary` (row 0) whose `exhausted_until`
    /// (if any) passed at least `PRIMARY_RETURN_GRACE_SECS` ago.
    fn primary_ready_candidate(
        &self,
        plan: &Plan,
        primary: &Target,
        now: DateTime<Utc>,
    ) -> Option<Candidate> {
        let grace = chrono::Duration::seconds(PRIMARY_RETURN_GRACE_SECS);
        plan.candidates(&self.accounts)
            .find(|(row, account)| {
                *row == primary
                    && !account.paused
                    && account.is_available(now)
                    && account.exhausted_until.is_none_or(|until| now >= until + grace)
            })
            .map(|(target, account)| Candidate { target: target.clone(), account: account.id.clone() })
    }

    pub(super) fn profile(&self, alias: &str) -> Result<&Profile> {
        let alias = alias.trim();
        self.profiles.iter().find(|profile| profile.alias.eq_ignore_ascii_case(alias)).ok_or_else(|| {
            anyhow!("There is no Model Profile called `{alias}`. See them with: octet profile list")
        })
    }

    /// The profile new threads start on, when the last choice was a profile.
    pub(super) fn last_profile(&self) -> Option<String> {
        let alias = self.store.setting::<Option<String>>("last_profile").flatten()?;
        self.profile(&alias).ok().map(|profile| profile.alias.clone())
    }

    /// The priority list a thread follows, when it follows one.
    pub(super) fn plan(&self, thread: &str) -> Option<Plan> {
        let meta = &self.threads.get(thread)?.meta;
        if let Some(profile) = meta.profile.as_deref().and_then(|alias| self.profile(alias).ok()) {
            return Some(self.plan_of(profile));
        }
        self.settings.failover.then(|| Plan::failover(&meta.target))
    }

    /// Where a new thread on this profile starts: the first row with usage
    /// left, or the top of the list when nothing has any.
    pub(super) fn profile_start(&self, alias: &str) -> Result<Candidate> {
        let profile = self.profile(alias)?;
        let plan = self.plan_of(profile);
        plan.pick(&self.accounts, Utc::now())
            .or_else(|| plan.first(&self.accounts))
            .ok_or_else(|| anyhow!(self.nothing_usable(profile, &plan)))
    }

    /// The sentence for a profile that has nothing at all it can use here:
    /// why, when it is because of what is (not) signed in on this machine.
    fn nothing_usable(&self, profile: &Profile, plan: &Plan) -> String {
        // (Said only on a machine that is part of a Connect: elsewhere the
        // sentence it always had says it all.)
        let why = self.machine_name().and_then(|machine| Some((machine, self.skipped(profile, plan, None)?)));
        match why {
            Some((machine, why)) => {
                format!("The profile “{}” has no account it can use on {machine}. {why}", profile.alias)
            }
            None => format!(
                "The profile “{}” has no account it can use. Connect an account for one of its models, or let \
                 the profile use more of your accounts.",
                profile.alias
            ),
        }
    }

    /// Make sure the thread is on a model and account that can take its next
    /// message. Called before a message is handed to the thread.
    pub(super) fn route(&mut self, thread: &str) -> Result<()> {
        let meta = self.thread(thread)?.meta.clone();
        let Some(plan) = self.plan(thread) else { return self.ensure_account(thread) };
        // A thread that is working sorts itself out when it hits a limit.
        if meta.status.is_busy() {
            return Ok(());
        }
        let now = Utc::now();
        // Opt-in auto-return: if this profile thread previously failed over
        // away from row 0, return to row 0 once its primary account is ready
        // again (+60s grace) and the per-thread 10-minute cooldown has passed.
        if self.settings.failover_return_to_primary
            && meta.profile.is_some()
            && meta.failed_over_from.is_some()
            && self.last_primary_return.get(thread).is_none_or(|at| at.elapsed() >= PRIMARY_RETURN_COOLDOWN)
        {
            if let Some(primary) = self.primary_row_of(&meta) {
                if let Some(candidate) = self.primary_ready_candidate(&plan, &primary, now) {
                    let model_name = candidate.target.model.clone();
                    let snapshot = self.thread_mut(thread)?;
                    snapshot.meta.target = candidate.target;
                    snapshot.meta.account = Some(candidate.account);
                    snapshot.meta.failed_over_from = None;
                    self.last_primary_return.insert(thread.to_string(), Instant::now());
                    self.settings_changed(thread);
                    self.say(
                        thread,
                        format!("Returned to primary model {model_name} now that its limit has reset."),
                    );
                    return Ok(());
                }
            }
        }
        let stays = meta.account.as_ref().is_some_and(|id| {
            plan.covers(&self.accounts, &meta.target, id)
                && self.account(id).is_ok_and(|a| a.is_available(now))
        });
        if stays {
            return Ok(());
        }
        match plan.pick(&self.accounts, now) {
            Some(next) => {
                let primary = self.primary_row_of(&meta);
                let snapshot = self.thread_mut(thread)?;
                snapshot.meta.failed_over_from = match primary {
                    Some(row0) if next.target != row0 => Some(row0),
                    _ => None,
                };
                snapshot.meta.target = next.target;
                snapshot.meta.account = Some(next.account);
                self.settings_changed(thread);
                Ok(())
            }
            None if plan.first(&self.accounts).is_none() && meta.profile.is_none() => {
                self.ensure_account(thread)
            }
            None => bail!(self.nothing_left(&meta, &plan)),
        }
    }

    /// The sentence for "there is nowhere left to carry on".
    fn nothing_left(&self, meta: &ThreadMeta, plan: &Plan) -> String {
        if plan.first(&self.accounts).is_none() {
            return match meta.profile.as_deref().map(|alias| (alias, self.profile(alias))) {
                Some((_, Ok(profile))) => self.nothing_usable(profile, plan),
                Some((alias, Err(_))) => format!(
                    "The profile “{alias}” has no account it can use. Connect an account for one of its \
                     models, or let the profile use more of your accounts."
                ),
                None => format!("No {} account is connected.", meta.target.provider),
            };
        }
        let what = match &meta.profile {
            Some(alias) => format!("Every model and account in the profile “{alias}” has run out of usage."),
            None => format!("Every {} account has run out of usage.", meta.target.provider),
        };
        let now = Utc::now();
        match plan.back_at(&self.accounts).filter(|at| *at > now) {
            Some(at) => {
                let local = at.with_timezone(&Local);
                let when = if at - now < chrono::Duration::hours(20) {
                    local.format("at %H:%M").to_string()
                } else {
                    local.format("on %A at %H:%M").to_string()
                };
                format!("{what} The first one should be back {when}.")
            }
            None => what,
        }
    }

    /// Remember that an account has no usage left. The vendor's own reset
    /// time is used when it has told us; otherwise it is tried again in an hour.
    pub(super) fn mark_exhausted(&mut self, account: &str) {
        let now = Utc::now();
        let Some(found) = self.accounts.iter_mut().find(|existing| existing.id == account) else { return };
        if found.exhausted_until.is_some_and(|until| until > now) {
            return;
        }
        found.exhausted_until = Some(now + chrono::Duration::hours(1));
        let _ = self.store.put_account(found);
        self.accounts_changed();
    }

    /// A runner hit the account's limit in the middle of a turn and is
    /// holding the turn until it hears where to carry on.
    pub(super) fn on_exhausted(&mut self, thread: &str, account: Option<String>, message: &str) {
        let Some(meta) = self.threads.get(thread).map(|snapshot| snapshot.meta.clone()) else { return };
        let account = account.or_else(|| meta.account.clone());
        if let Some(id) = &account {
            self.mark_exhausted(id);
        }
        if account != meta.account {
            // The thread was moved on in the meantime; that answer is under way.
            return;
        }
        if self.move_on(thread, "ran out of usage") {
            return;
        }
        let text = match self.plan(thread) {
            Some(plan) => self.nothing_left(&meta, &plan),
            None => message.to_string(),
        };
        // The alert waits for the turn's end: Octet may wait to carry on
        // (see `carry_on`), and then says that instead.
        self.out_of_usage.insert(thread.to_string(), Some(text.clone()));
        let _ = self.command_runner(thread, RunnerCommand::NoRoute { message: text.clone() }, false);
        self.hook(hooks::OUT_OF_USAGE, thread, &text);
    }

    /// Move a thread to the next model or account on its list, also when it
    /// is in the middle of a turn. False when there is nowhere to go.
    fn move_on(&mut self, thread: &str, why: &str) -> bool {
        let Some(plan) = self.plan(thread) else { return false };
        let Some(meta) = self.threads.get(thread).map(|snapshot| snapshot.meta.clone()) else { return false };
        let Some(next) = plan.pick(&self.accounts, Utc::now()) else { return false };
        if next.target == meta.target && meta.account.as_ref() == Some(&next.account) {
            return false;
        }
        let label = |id: &str| self.account(id).map(|account| account.label.clone()).unwrap_or_default();
        let from = match &meta.account {
            Some(id) => format!("The account “{}” {why}.", label(id)),
            None => format!("The account in use {why}."),
        };
        let to = if next.target == meta.target {
            format!("the account “{}”", label(&next.account))
        } else {
            format!("{} on “{}”", next.target.label(), label(&next.account))
        };
        let note = format!("{from} Carrying on with {to}.");

        let primary = self.primary_row_of(&meta);
        if let Some(snapshot) = self.threads.get_mut(thread) {
            snapshot.meta.failed_over_from = match primary {
                Some(row0) if next.target != row0 => Some(row0),
                _ => None,
            };
            snapshot.meta.target = next.target;
            snapshot.meta.account = Some(next.account);
        }
        self.saved(thread);
        let Some(config) = self.runner_config(thread, false) else { return false };
        let _ = self.command_runner(thread, RunnerCommand::Reroute { config: Box::new(config), note }, false);
        true
    }

    // ───────────────────────── requests ─────────────────────────

    pub(super) fn set_profile(&mut self, thread: &str, alias: &str) -> Result<Response> {
        let alias = self.profile(alias)?.alias.clone();
        let plan = self.plan_of(self.profile(&alias)?);
        let meta = self.thread(thread)?.meta.clone();
        let now = Utc::now();
        let stays = meta.account.as_ref().is_some_and(|id| {
            plan.covers(&self.accounts, &meta.target, id)
                && self.account(id).is_ok_and(|a| a.is_available(now))
        });
        let start = if stays { None } else { Some(self.profile_start(&alias)?) };
        let _ = self.store.set_setting("last_profile", &Some(alias.clone()));
        let snapshot = self.thread_mut(thread)?;
        snapshot.meta.profile = Some(alias);
        snapshot.meta.failed_over_from = None;
        // A thread in the middle of a turn finishes it where it is.
        if let Some(start) = start.filter(|_| !meta.status.is_busy()) {
            snapshot.meta.target = start.target;
            snapshot.meta.account = Some(start.account);
        }
        self.settings_changed(thread);
        self.moved_while_waiting(thread);
        Ok(Response::Thread(self.thread(thread)?.clone()))
    }

    pub(super) fn profile_put(&mut self, profile: Profile) -> Result<Response> {
        let profile = validate_profile(profile)?;
        if resolve_provider_id(&profile.alias).is_some() {
            bail!("`{}` is the name of a provider. Pick another name for the profile.", profile.alias);
        }
        for row in &profile.rows {
            if !is_known(&row.provider) {
                bail!("Octet does not know a provider called `{}`.", row.provider);
            }
        }
        // An account may be one of another machine's (what it is signed in
        // to, or an API-key account Connect brought): it stands for this
        // machine's own, or is passed over here. One known nowhere is not.
        for id in profile.accounts.iter().flatten() {
            if !self.known_anywhere(id) {
                self.account(id)?;
            }
        }
        match self.profiles.iter_mut().find(|existing| existing.alias.eq_ignore_ascii_case(&profile.alias)) {
            Some(existing) => {
                // Threads follow a profile by name; keep the name they know.
                let alias = existing.alias.clone();
                *existing = Profile { alias, ..profile };
            }
            None => self.profiles.push(profile),
        }
        self.profiles_changed();
        Ok(Response::Profiles(self.profiles.clone()))
    }

    pub(super) fn profile_remove(&mut self, alias: &str) -> Result<Response> {
        let alias = self.profile(alias)?.alias.clone();
        self.profiles.retain(|profile| profile.alias != alias);
        // Threads that followed it stay on the model they are on now.
        let followers: Vec<String> = self
            .threads
            .values()
            .filter(|thread| thread.meta.profile.as_deref() == Some(alias.as_str()))
            .map(|thread| thread.meta.id.clone())
            .collect();
        for thread in followers {
            if let Some(snapshot) = self.threads.get_mut(&thread) {
                snapshot.meta.profile = None;
            }
            self.settings_changed(&thread);
        }
        self.profiles_changed();
        Ok(Response::Profiles(self.profiles.clone()))
    }

    pub(super) fn profiles_changed(&mut self) {
        if let Err(err) = self.store.set_setting("profiles", &self.profiles) {
            eprintln!("could not save the profiles: {err:#}");
        }
        self.broadcast(&Notification::Profiles(self.profiles.clone()));
        // Model Profiles are the same on all the person's machines.
        self.shared_changed();
    }

    pub(super) fn set_settings(&mut self, settings: Settings) -> Result<Response> {
        self.save_settings(settings, true)
    }

    /// Save updated settings. `keep_removed_builtins` is true for window
    /// requests (`Request::SetSettings`), which may hold an older copy of
    /// `removed_builtins`, and false when Connect's shared set updates it.
    pub(super) fn save_settings(
        &mut self,
        mut settings: Settings,
        keep_removed_builtins: bool,
    ) -> Result<Response> {
        settings.voice = bounded_voice(settings.voice);
        settings.shortcuts = bounded_shortcuts(settings.shortcuts);
        settings.voice_languages = bounded_voice_languages(settings.voice_languages);
        settings.router_tiers = bounded_router_tiers(settings.router_tiers);
        settings.github_owner_rules = bounded_github_owner_rules(settings.github_owner_rules);
        settings.favorite_models = bounded_favorite_models(settings.favorite_models);
        settings.local_setting_overrides.retain(|name| octet_core::shared::SETTINGS.contains(&name.as_str()));
        if keep_removed_builtins {
            // Which of Octet's own agents, skills and commands were removed is
            // changed only by the library requests (or Connect's shared set): a
            // window sends the whole settings back and may hold an older copy.
            settings.removed_builtins = self.settings.removed_builtins.clone();
        }
        settings.project_extra_dirs = self.settings.project_extra_dirs.clone();
        if let Some(dir) = &settings.projects_dir {
            if !dir.is_absolute() {
                bail!(
                    "{} is not the whole path of a folder, so it cannot be the projects folder.",
                    dir.display()
                );
            }
        }
        // A project's set-up command is allowed for a whole folder.
        if let Some(folder) = settings.trusted_setup.keys().find(|folder| !folder.is_absolute()) {
            bail!("{} is not the whole path of a folder.", folder.display());
        }
        settings.validate_auto_compact().map_err(|msg| anyhow!("{msg}"))?;
        self.store.set_setting("settings", &settings)?;
        // The guard's switch is a file every hook looks at for itself, so
        // it takes effect on the next command (one tiny file).
        if let Err(err) = octet_core::guard::keep_switch(&self.paths.guard_off_file(), settings.guard) {
            eprintln!("could not set the guard's switch: {err}");
        }
        let before = std::mem::replace(&mut self.settings, settings);
        self.broadcast(&Notification::Settings(self.settings.clone()));
        self.waits_switched(&before);
        // Looking for new versions of the programs, switched on or off.
        if before.provider_updates != self.settings.provider_updates {
            self.provider_updates_switched();
        }
        if !before.auto_update && self.settings.auto_update {
            self.self_update.nudge_auto();
        }
        // Some switches are the same on all the person's machines, and a
        // tool server or locally overridden setting changes what is shared.
        if before.local_mcp_servers != self.settings.local_mcp_servers
            || before.local_setting_overrides != self.settings.local_setting_overrides
        {
            self.shared_changed();
        } else {
            self.shared_switches_changed(&before);
        }
        // Live runners learn about switches that concern them.
        let removed_changed = before.removed_builtins != self.settings.removed_builtins;
        let live: Vec<String> = self.runners.keys().cloned().collect();
        for thread in live {
            self.settings_changed(&thread);
            if removed_changed {
                self.refresh_instructions(&thread);
            }
        }
        Ok(Response::Settings(self.settings.clone()))
    }

    /// Set an account aside, or take it back into use. Taking it back also
    /// forgets that it had run out, for when Octet's guess at that is stale.
    pub(super) fn account_pause(&mut self, account: &str, paused: bool) -> Result<Response> {
        let found = self
            .accounts
            .iter_mut()
            .find(|existing| existing.id == account)
            .ok_or_else(|| anyhow!("There is no such account."))?;
        found.paused = paused;
        if !paused {
            found.exhausted_until = None;
            found.limit_resets_at = None;
        }
        self.store.put_account(found)?;
        self.accounts_changed();
        if paused {
            // Threads working on it right now move on, if they have somewhere to go.
            let working: Vec<String> = self
                .threads
                .values()
                .filter(|thread| {
                    thread.meta.status.is_busy() && thread.meta.account.as_deref() == Some(account)
                })
                .map(|thread| thread.meta.id.clone())
                .collect();
            for thread in working {
                self.move_on(&thread, "was set aside");
            }
        }
        Ok(Response::Accounts(self.shown_accounts()))
    }
}

/// The longest a speech model's id or a language code may be.
const VOICE_NAME_CHARS: usize = 40;
/// The longest one of the words for dictation may be.
const VOICE_WORD_CHARS: usize = 60;
/// The most words for dictation that are kept.
const VOICE_WORDS: usize = 200;

/// The most custom shortcut overrides kept in settings.
const SHORTCUTS_MAX: usize = 64;
/// Maximum character length of a shortcut id or combo string.
const SHORTCUT_CHARS: usize = 64;
/// Maximum number of spoken dictation languages kept in settings.
const VOICE_LANGUAGES_MAX: usize = 20;
/// Maximum number of named sub-agent model router tiers kept in settings.
const ROUTER_TIERS_MAX: usize = 32;
/// Maximum character length of a router tier name.
const ROUTER_TIER_NAME_CHARS: usize = 40;
/// Maximum character length of a router tier target model/profile string.
const ROUTER_TIER_TARGET_CHARS: usize = 120;
/// Maximum number of per-owner GitHub account auto-selection rules kept in settings.
const GITHUB_OWNER_RULES_MAX: usize = 64;
/// Maximum character length of a GitHub owner/org name or account ID in a rule.
const GITHUB_OWNER_RULE_CHARS: usize = 100;
/// Maximum number of starred/favorite models kept in settings.
const FAVORITE_MODELS_MAX: usize = 32;
/// Maximum character length of a `"provider/model"` favorite key.
const FAVORITE_MODEL_CHARS: usize = 120;

/// Keep favorite model keys bounded (max 32), trimmed, deduplicated, and well-formed.
pub(super) fn bounded_favorite_models(models: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for raw in models {
        let key = raw.trim().to_string();
        if key.is_empty()
            || !key.contains('/')
            || key.chars().count() > FAVORITE_MODEL_CHARS
            || !seen.insert(key.clone())
        {
            continue;
        }
        out.push(key);
        if out.len() >= FAVORITE_MODELS_MAX {
            break;
        }
    }
    out
}

/// Keep per-owner GitHub account rules bounded (max 64), lowercased, and well-formed.
pub(super) fn bounded_github_owner_rules(
    rules: std::collections::BTreeMap<String, String>,
) -> std::collections::BTreeMap<String, String> {
    rules
        .into_iter()
        .filter_map(|(owner, account_id)| {
            let owner = owner.trim().to_ascii_lowercase();
            let account_id = account_id.trim().to_string();
            if owner.is_empty()
                || account_id.is_empty()
                || owner.chars().count() > GITHUB_OWNER_RULE_CHARS
                || account_id.chars().count() > GITHUB_OWNER_RULE_CHARS
            {
                return None;
            }
            Some((owner, account_id))
        })
        .take(GITHUB_OWNER_RULES_MAX)
        .collect()
}

/// Keep sub-agent model router tiers bounded (max 32) and well-formed.
pub(super) fn bounded_router_tiers(
    tiers: std::collections::BTreeMap<String, String>,
) -> std::collections::BTreeMap<String, String> {
    tiers
        .into_iter()
        .filter_map(|(name, target)| {
            let name = name.trim().to_string();
            let target = target.trim().to_string();
            if name.is_empty()
                || target.is_empty()
                || name.chars().count() > ROUTER_TIER_NAME_CHARS
                || target.chars().count() > ROUTER_TIER_TARGET_CHARS
            {
                return None;
            }
            Some((name, target))
        })
        .take(ROUTER_TIERS_MAX)
        .collect()
}

/// Keep custom shortcut overrides small and well-formed.
pub(super) fn bounded_shortcuts(
    shortcuts: std::collections::BTreeMap<String, Option<String>>,
) -> std::collections::BTreeMap<String, Option<String>> {
    shortcuts
        .into_iter()
        .filter_map(|(id, combo)| {
            let id = id.trim().to_string();
            if id.is_empty() || id.chars().count() > SHORTCUT_CHARS {
                return None;
            }
            let combo = match combo {
                None => None,
                Some(raw) => {
                    let trimmed = raw.trim().to_string();
                    if trimmed.is_empty() || trimmed.chars().count() > SHORTCUT_CHARS {
                        return None;
                    }
                    Some(trimmed)
                }
            };
            Some((id, combo))
        })
        .take(SHORTCUTS_MAX)
        .collect()
}

/// Keep spoken dictation language codes small, trimmed, and unique in order.
pub(super) fn bounded_voice_languages(languages: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for lang in languages {
        let trimmed = lang.trim().to_string();
        if trimmed.is_empty() || trimmed.chars().count() > VOICE_NAME_CHARS {
            continue;
        }
        if !out.contains(&trimmed) {
            out.push(trimmed);
            if out.len() >= VOICE_LANGUAGES_MAX {
                break;
            }
        }
    }
    out
}

/// How dictation is set up, as it is kept: whatever a window sends, it
/// stays small. A model or language that is too long to be one is dropped;
/// the words are trimmed, empty ones left out, long ones cut, and only the
/// first two hundred kept.
pub(super) fn bounded_voice(voice: Voice) -> Voice {
    let name = |given: Option<String>| {
        given
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty() && text.chars().count() <= VOICE_NAME_CHARS)
    };
    Voice {
        model: name(voice.model),
        language: name(voice.language),
        words: voice
            .words
            .iter()
            .map(|word| word.trim().chars().take(VOICE_WORD_CHARS).collect::<String>().trim_end().to_string())
            .filter(|word| !word.is_empty())
            .take(VOICE_WORDS)
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_kept_about_dictation_stays_small() {
        let fine = Voice {
            model: Some("parakeet-ultra".into()),
            language: Some("sv".into()),
            words: vec!["Octet".into(), "Codex".into()],
        };
        assert_eq!(bounded_voice(fine.clone()), fine);
        assert_eq!(bounded_voice(Voice::default()), Voice::default());

        // Forty characters is a name; forty-one is not, and nothing is no name.
        let forty = "m".repeat(40);
        let kept = bounded_voice(Voice {
            model: Some(forty.clone()),
            language: Some("é".repeat(40)),
            words: vec![],
        });
        assert_eq!((kept.model, kept.language), (Some(forty), Some("é".repeat(40))));
        let dropped = bounded_voice(Voice {
            model: Some("m".repeat(41)),
            language: Some("x".repeat(5_000_000)),
            words: vec![],
        });
        assert_eq!((dropped.model, dropped.language), (None, None));
        let blank =
            bounded_voice(Voice { model: Some("  ".into()), language: Some(String::new()), words: vec![] });
        assert_eq!((blank.model, blank.language), (None, None));
        let spaced =
            bounded_voice(Voice { model: Some(" parakeet-ultra ".into()), language: None, words: vec![] });
        assert_eq!(spaced.model.as_deref(), Some("parakeet-ultra"));

        // Words: trimmed, empty ones gone, long ones cut at sixty characters.
        let words = bounded_voice(Voice {
            model: None,
            language: None,
            words: vec![
                "  Octet ".into(),
                String::new(),
                "   ".into(),
                "å".repeat(61),
                "w".repeat(1_000_000),
            ],
        })
        .words;
        assert_eq!(words, ["Octet".to_string(), "å".repeat(60), "w".repeat(60)]);

        // The first two hundred, counted after the empty ones are gone.
        let many: Vec<String> = (0..500).flat_map(|n| [String::new(), format!("word{n}")]).collect();
        let words = bounded_voice(Voice { model: None, language: None, words: many }).words;
        assert_eq!(words.len(), 200);
        assert_eq!((words[0].as_str(), words[199].as_str()), ("word0", "word199"));
    }

    fn test_engine(tag: &str) -> (Engine, PathBuf) {
        let dir = std::env::temp_dir().join(format!("octet-route-{tag}-{}", octet_core::new_id()));
        let paths = Paths::at(&dir);
        paths.ensure().unwrap();
        let (inbox, _rx) = mpsc::unbounded_channel();
        let engine = Engine::load(paths, inbox).unwrap();
        (engine, dir)
    }

    fn test_account(id: &str, provider: &str, exhausted_until: Option<DateTime<Utc>>) -> Account {
        Account {
            id: id.into(),
            provider: provider.into(),
            kind: AccountKind::Subscription,
            label: id.into(),
            profile_dir: None,
            identity: None,
            usage: Vec::new(),
            exhausted_until,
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

    #[tokio::test]
    async fn router_tiers_resolve_case_insensitively_and_are_bounded() {
        let (mut engine, dir) = test_engine("tiers");
        engine.settings.router_tiers.insert("fast".into(), "claude/haiku".into());
        engine.settings.router_tiers.insert("Reasoning".into(), "profile/deep".into());

        assert_eq!(engine.resolve_router_tier("tier/fast"), Some("claude/haiku"));
        assert_eq!(engine.resolve_router_tier("TIER/FAST"), Some("claude/haiku"));
        assert_eq!(engine.resolve_router_tier("fast"), Some("claude/haiku"));
        assert_eq!(engine.resolve_router_tier("reasoning"), Some("profile/deep"));
        assert_eq!(engine.resolve_router_tier("tier/reasoning"), Some("profile/deep"));
        assert_eq!(engine.resolve_router_tier("tier/unknown"), None);

        let mut huge = BTreeMap::new();
        for i in 0..40 {
            huge.insert(format!("tier{i:02}"), "claude/haiku".into());
        }
        huge.insert("  ".into(), "claude/haiku".into());
        huge.insert("empty_target".into(), "   ".into());
        let kept = bounded_router_tiers(huge);
        assert_eq!(kept.len(), ROUTER_TIERS_MAX);
        assert!(!kept.contains_key("empty_target"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn failover_return_to_primary_returns_after_grace_and_respects_manual_switch_and_cooldown() {
        let (mut engine, dir) = test_engine("failover-return");
        let now = Utc::now();
        let primary = Target::new("claude", "opus");
        let fallback = Target::new("codex", "gpt-5");
        engine.profiles.push(Profile {
            alias: "coder".into(),
            rows: vec![primary.clone(), fallback.clone()],
            accounts: None,
        });
        engine.accounts = vec![
            test_account("a-claude", "claude", Some(now + chrono::Duration::minutes(30))),
            test_account("a-codex", "codex", None),
        ];
        engine.settings.failover_return_to_primary = true;

        let snapshot: ThreadSnapshot = serde_json::from_value(serde_json::json!({
            "meta": {
                "id": "t1",
                "title": "work",
                "project_dir": dir,
                "target": primary,
                "account": "a-claude",
                "profile": "coder",
                "permission": "accept_edits",
                "status": "idle",
                "created_at": now,
                "updated_at": now,
            }
        }))
        .unwrap();
        engine.threads.insert("t1".into(), snapshot);

        // 1. Primary is exhausted: route() fails over to row 1 and records failed_over_from.
        engine.route("t1").unwrap();
        assert_eq!(engine.threads["t1"].meta.target, fallback);
        assert_eq!(engine.threads["t1"].meta.account.as_deref(), Some("a-codex"));
        assert_eq!(engine.threads["t1"].meta.failed_over_from, Some(primary.clone()));

        // 2. Primary reset 30s ago (< 60s grace): stays on fallback.
        engine.accounts[0].exhausted_until = Some(Utc::now() - chrono::Duration::seconds(30));
        engine.route("t1").unwrap();
        assert_eq!(engine.threads["t1"].meta.target, fallback);
        assert_eq!(engine.threads["t1"].meta.failed_over_from, Some(primary.clone()));

        // 3. Primary reset 90s ago (>= 60s grace): returns to row 0 and emits Info note.
        engine.accounts[0].exhausted_until = Some(Utc::now() - chrono::Duration::seconds(90));
        engine.route("t1").unwrap();
        assert_eq!(engine.threads["t1"].meta.target, primary);
        assert_eq!(engine.threads["t1"].meta.account.as_deref(), Some("a-claude"));
        assert_eq!(engine.threads["t1"].meta.failed_over_from, None);
        let events = eventlog::read(&engine.paths.events_file("t1"), 0).unwrap();
        assert!(
            events.iter().any(|e| matches!(&e.kind, EventKind::Info { text } if text.contains("Returned to primary model opus"))),
            "expected Info note on auto-return: {events:?}"
        );

        // 4. Fail over again immediately: 10-minute cooldown prevents thrashing back to primary.
        engine.accounts[0].exhausted_until = Some(Utc::now() + chrono::Duration::minutes(30));
        engine.route("t1").unwrap();
        assert_eq!(engine.threads["t1"].meta.target, fallback);
        engine.accounts[0].exhausted_until = None;
        engine.route("t1").unwrap();
        assert_eq!(
            engine.threads["t1"].meta.target, fallback,
            "10-minute cooldown must prevent immediate auto-return"
        );

        // 5. Clear cooldown, then manually switch profile: failed_over_from is cleared so no auto-return.
        engine.last_primary_return.clear();
        engine.set_profile("t1", "coder").unwrap();
        assert_eq!(engine.threads["t1"].meta.failed_over_from, None);
        engine.threads.get_mut("t1").unwrap().meta.target = fallback.clone();
        engine.threads.get_mut("t1").unwrap().meta.account = Some("a-codex".into());
        engine.route("t1").unwrap();
        assert_eq!(
            engine.threads["t1"].meta.target, fallback,
            "manual switch clears failed_over_from and cancels auto-return"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn refused_model_error_triggers_throttled_catalog_refresh() {
        let (mut engine, dir) = test_engine("refused-model");
        let now = Utc::now();
        engine.accounts.push(test_account("a-claude", "claude", None));
        let snapshot: ThreadSnapshot = serde_json::from_value(serde_json::json!({
            "meta": {
                "id": "t-refused",
                "title": "work",
                "project_dir": dir,
                "target": { "provider": "claude", "model": "claude-stale-1" },
                "account": "a-claude",
                "permission": "accept_edits",
                "status": "idle",
                "created_at": now,
                "updated_at": now,
            }
        }))
        .unwrap();
        engine.threads.insert("t-refused".into(), snapshot);

        assert!(Engine::looks_like_refused_model_error(
            "Claude Code does not offer a model called claude-stale-1"
        ));
        assert!(Engine::looks_like_refused_model_error("API error: model_not_found (code 404)"));
        assert!(Engine::looks_like_refused_model_error("This model is deprecated"));
        assert!(!Engine::looks_like_refused_model_error("Network connection timed out"));

        // Unrelated error does not trigger refresh.
        assert!(!engine.maybe_refresh_catalog_on_refused_model("t-refused", "connection timed out"));
        assert!(!engine.discovering.contains("claude"));

        // Refused-model error triggers refresh once and throttles immediate repeats.
        assert!(engine.maybe_refresh_catalog_on_refused_model("t-refused", "model not found: claude-stale-1"));
        assert!(engine.discovering.contains("claude"));
        assert!(
            !engine.maybe_refresh_catalog_on_refused_model("t-refused", "model not found: claude-stale-1"),
            "second refused-model error must be throttled"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
