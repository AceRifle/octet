//! Turning a model name typed by a person (or written in an agent file) into
//! something a thread can run on.

use anyhow::{anyhow, bail, Result};
use octet_backend::catalog;
use octet_backend::provider::resolve_provider_id;
use octet_core::model::{Profile, ProviderCatalog, Target};

/// What a model name can stand for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    /// A Model Profile, by alias.
    Profile(String),
    Target(Target),
}

/// `profile/coder`, the bare alias of an existing profile, or a model as
/// understood by [`resolve_target`].
pub fn resolve_choice(catalogs: &[ProviderCatalog], profiles: &[Profile], text: &str) -> Result<Choice> {
    let text = text.trim();
    let lower = text.to_lowercase();
    let named = ["profile/", "profile:", "profile "].iter().find_map(|prefix| lower.strip_prefix(prefix));
    let find = |alias: &str| profiles.iter().find(|profile| profile.alias.eq_ignore_ascii_case(alias.trim()));
    if let Some(alias) = named {
        return match find(alias) {
            Some(profile) => Ok(Choice::Profile(profile.alias.clone())),
            None => bail!(
                "There is no Model Profile called `{}`. See them with: octet profile list",
                alias.trim()
            ),
        };
    }
    if let Some(profile) = find(text) {
        return Ok(Choice::Profile(profile.alias.clone()));
    }
    resolve_target(catalogs, None, text).map(Choice::Target)
}

/// Turn what the user typed (`sonnet high`, `codex`, `openai gpt-6.1-sol fast`)
/// into a model on one of the connected providers.
pub fn resolve_target(catalogs: &[ProviderCatalog], provider: Option<&str>, text: &str) -> Result<Target> {
    if catalogs.is_empty() {
        bail!(
            "No account is connected yet. Add one in Settings → Accounts, or in a terminal with: octet account \
             add claude"
        );
    }
    let mut words = text.split_whitespace().peekable();
    let mut provider = provider.map(str::to_string);
    if provider.is_none() {
        // A leading provider name, as in `codex gpt-6.1-sol` or `openai/gpt-6.1-sol`.
        let first = words.peek().copied().unwrap_or_default();
        let (head, tail) = match first.split_once(['/', ':']) {
            Some((head, tail)) => (head, Some(tail)),
            None => (first, None),
        };
        if let Some(id) = resolve_provider_id(head) {
            provider = Some(id.to_string());
            words.next();
            let rest: Vec<&str> = tail.filter(|tail| !tail.is_empty()).into_iter().chain(words).collect();
            return resolve_in(catalogs, provider.as_deref(), &rest.join(" "), text);
        }
    }
    let rest = words.collect::<Vec<_>>().join(" ");
    resolve_in(catalogs, provider.as_deref(), &rest, text)
}

fn resolve_in(
    catalogs: &[ProviderCatalog],
    provider: Option<&str>,
    rest: &str,
    text: &str,
) -> Result<Target> {
    let candidates: Vec<&ProviderCatalog> = match provider {
        Some(wanted) => {
            let id = resolve_provider_id(wanted).unwrap_or(wanted);
            let found = catalogs.iter().find(|catalog| catalog.provider == id).ok_or_else(|| {
                anyhow!(
                    "No {id} account is connected. Add one in Settings → Accounts, or in a terminal with: \
                     octet account add {id}"
                )
            })?;
            vec![found]
        }
        None => catalogs.iter().collect(),
    };
    if rest.is_empty() {
        return candidates[0].default_target().ok_or_else(|| anyhow!("That provider offers no models."));
    }
    candidates.iter().find_map(|catalog| catalog::resolve_model(catalog, rest)).ok_or_else(|| {
        let known: Vec<String> = candidates
            .iter()
            .flat_map(|catalog| {
                catalog.models.iter().map(move |model| format!("{} {}", catalog.provider, model.id))
            })
            .collect();
        anyhow!("No model matches `{text}`. Available: {}", known.join(", "))
    })
}

/// Set the effort on a target when its model offers that level.
pub fn with_effort(mut target: Target, catalogs: &[ProviderCatalog], effort: Option<&str>) -> Target {
    let Some(effort) = effort.map(|effort| effort.trim().to_lowercase()).filter(|effort| !effort.is_empty())
    else {
        return target;
    };
    let offered = catalogs
        .iter()
        .find(|catalog| catalog.provider == target.provider)
        .and_then(|catalog| catalog.models.iter().find(|model| model.id == target.model))
        .is_some_and(|model| model.efforts.contains(&effort));
    if offered {
        target.effort = Some(effort);
    }
    target
}

#[cfg(test)]
mod tests {
    use super::*;
    use octet_core::model::ModelInfo;

    fn catalogs() -> Vec<ProviderCatalog> {
        let model = |id: &str, default: bool| ModelInfo {
            id: id.into(),
            name: id.into(),
            efforts: vec!["low".into(), "high".into()],
            is_default: default,
            ..ModelInfo::default()
        };
        vec![
            ProviderCatalog {
                provider: "claude".into(),
                name: "Claude".into(),
                models: vec![model("opus", true), model("sonnet", false)],
            },
            ProviderCatalog {
                provider: "codex".into(),
                name: "Codex".into(),
                models: vec![model("gpt-6.1-sol", true)],
            },
        ]
    }

    #[test]
    fn resolves_models_from_loose_text() {
        let catalogs = catalogs();
        assert_eq!(resolve_target(&catalogs, None, "sonnet high").unwrap().label(), "claude · sonnet · high");
        assert_eq!(resolve_target(&catalogs, None, "sol").unwrap().provider, "codex");
        assert_eq!(resolve_target(&catalogs, None, "openai").unwrap().model, "gpt-6.1-sol");
        assert_eq!(resolve_target(&catalogs, Some("codex"), "").unwrap().model, "gpt-6.1-sol");
        assert_eq!(resolve_target(&catalogs, None, "codex/ sol low").unwrap().effort.as_deref(), Some("low"));
        assert_eq!(resolve_target(&catalogs, None, "openai/gpt-6.1-sol").unwrap().model, "gpt-6.1-sol");
        assert_eq!(resolve_target(&catalogs, None, "anthropic:sonnet").unwrap().model, "sonnet");
        assert!(resolve_target(&catalogs, Some("claude"), "sol").is_err());
        assert!(resolve_target(&catalogs, None, "nonsense").is_err());
        assert!(resolve_target(&[], None, "opus").is_err());
    }

    #[test]
    fn a_name_can_be_a_profile() {
        let catalogs = catalogs();
        let profiles = vec![Profile {
            alias: "coder".into(),
            rows: vec![Target::new("claude", "opus")],
            accounts: None,
        }];
        assert_eq!(
            resolve_choice(&catalogs, &profiles, "profile/Coder").unwrap(),
            Choice::Profile("coder".into())
        );
        assert_eq!(resolve_choice(&catalogs, &profiles, "coder").unwrap(), Choice::Profile("coder".into()));
        assert!(resolve_choice(&catalogs, &profiles, "profile/nope").is_err());
        assert!(
            matches!(resolve_choice(&catalogs, &profiles, "sonnet").unwrap(), Choice::Target(t) if t.model == "sonnet")
        );
    }

    #[test]
    fn without_an_account_the_apps_way_is_named_first() {
        let none = resolve_target(&[], None, "opus").unwrap_err().to_string();
        assert_eq!(
            none,
            "No account is connected yet. Add one in Settings → Accounts, or in a terminal with: octet account add \
             claude"
        );
        let other = resolve_target(&catalogs(), Some("grok"), "").unwrap_err().to_string();
        assert_eq!(
            other,
            "No grok account is connected. Add one in Settings → Accounts, or in a terminal with: octet account add \
             grok"
        );
    }

    #[test]
    fn effort_is_only_set_when_offered() {
        let catalogs = catalogs();
        let target = Target::new("claude", "opus");
        assert_eq!(with_effort(target.clone(), &catalogs, Some("High")).effort.as_deref(), Some("high"));
        assert_eq!(with_effort(target.clone(), &catalogs, Some("ultra")).effort, None);
        assert_eq!(with_effort(target, &catalogs, None).effort, None);
    }
}
