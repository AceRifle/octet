//! The model catalog: what the model switcher offers for each provider.
//!
//! Asked live from each vendor CLI (both answer without a turn being run),
//! or from the service itself for an API key, with a small built-in list as
//! a fallback when neither can be asked.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use octet_core::model::{ModelInfo, ModelOption, ProviderCatalog};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::provider::{api_provider, provider, API_PROVIDERS, PROVIDERS};
use crate::{acp, antigravity, api, claude, codex, pi, ApiAccess};

const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(45);

/// Ask the provider which models it offers: its CLI for a subscription
/// (`profile_dir` says whose), the service itself for an API key (`api`).
pub async fn discover(
    provider_id: &str,
    profile_dir: Option<&Path>,
    api: Option<&ApiAccess>,
) -> Result<ProviderCatalog> {
    if let Some(spec) = api_provider(provider_id) {
        let access = api.ok_or_else(|| anyhow!("no API key is stored for this {} account", spec.name))?;
        let models = api::models::list(spec, access).await?;
        if models.is_empty() {
            bail!("{} listed no models", spec.name);
        }
        return Ok(ProviderCatalog {
            provider: provider_id.to_string(),
            name: spec.name.to_string(),
            models,
        });
    }
    let models = match provider_id {
        "claude" => tokio::time::timeout(DISCOVERY_TIMEOUT, claude_models(profile_dir)).await,
        "codex" => tokio::time::timeout(DISCOVERY_TIMEOUT, codex_models(profile_dir)).await,
        // One login for the whole computer: there is no profile to point at.
        "antigravity" => tokio::time::timeout(DISCOVERY_TIMEOUT, antigravity::models()).await,
        "pi" => tokio::time::timeout(DISCOVERY_TIMEOUT, pi::models()).await,
        other => match provider(other).filter(|spec| spec.is_acp()) {
            Some(spec) => tokio::time::timeout(DISCOVERY_TIMEOUT, acp::models(spec, profile_dir)).await,
            None => bail!("unknown provider `{other}`"),
        },
    }
    .map_err(|_| anyhow!("the CLI took too long to answer"))??;
    if models.is_empty() {
        bail!("the CLI returned no models");
    }
    Ok(ProviderCatalog { provider: provider_id.to_string(), name: display_name(provider_id), models })
}

/// Ask every unique Claude profile for its models and merge the results so
/// models or context tiers available on any account are included.
pub async fn discover_claude_profiles(profiles: &[Option<PathBuf>]) -> Result<ProviderCatalog> {
    let mut unique: Vec<Option<&Path>> = Vec::new();
    for profile in profiles {
        let path = profile.as_deref();
        if !unique.contains(&path) {
            unique.push(path);
        }
    }
    if unique.is_empty() {
        bail!("no Claude accounts to ask");
    }
    let mut lists = Vec::new();
    let mut last_err = None;
    for profile in unique {
        match tokio::time::timeout(DISCOVERY_TIMEOUT, claude_models(profile)).await {
            Ok(Ok(models)) if !models.is_empty() => lists.push(models),
            Ok(Ok(_)) => last_err = Some(anyhow!("the CLI returned no models")),
            Ok(Err(err)) => last_err = Some(err),
            Err(_) => last_err = Some(anyhow!("the CLI took too long to answer")),
        }
    }
    if lists.is_empty() {
        return Err(last_err.unwrap_or_else(|| anyhow!("the CLI returned no models")));
    }
    Ok(ProviderCatalog {
        provider: "claude".to_string(),
        name: display_name("claude"),
        models: merge_claude_models(lists),
    })
}

/// A stable fingerprint of a subscription provider's installed CLI binary
/// (`None` for API-key providers or when the CLI is not installed). Used to
/// detect external CLI updates and refresh the cached model catalog automatically.
pub fn program_stamp(provider_id: &str) -> Option<String> {
    let spec = crate::provider::resolve_provider(provider_id)?;
    crate::upkeep::find(spec).map(|found| found.stamp.signature())
}

/// Built-in list used until (or instead of) a live answer.
pub fn fallback(provider_id: &str) -> ProviderCatalog {
    let efforts = |levels: &[&str]| levels.iter().map(|l| l.to_string()).collect::<Vec<_>>();
    let model = |id: &str, name: &str, levels: &[&str], default: bool| {
        let mut info = ModelInfo {
            id: id.into(),
            name: name.into(),
            efforts: efforts(levels),
            is_default: default,
            ..ModelInfo::default()
        };
        info.default_effort = info.resolved_default_effort();
        info
    };
    let models = match provider_id {
        "claude" => {
            let levels = ["low", "medium", "high", "xhigh", "max"];
            vec![
                model("claude-opus-5-6", "Opus 5.6", &levels, true),
                model("claude-fable-5-2", "Fable 5.2", &levels, false),
                model("claude-mythos-5-2", "Mythos 5.2", &levels, false),
                model("claude-mythos-5-1", "Mythos 5.1", &levels, false),
                model("claude-sonnet-5-6", "Sonnet 5.6", &levels, false),
                model("claude-haiku-5-5", "Haiku 5.5", &levels, false),
            ]
        }
        "codex" => {
            let levels = ["low", "medium", "high", "xhigh", "persistent"];
            vec![
                model("gpt-6.3-astra", "GPT-6.3 Astra", &levels, true),
                model("gpt-6.1-sol", "GPT-6.1 Sol", &levels, false),
                model("gpt-6-sol", "GPT-6 Sol", &levels, false),
            ]
        }
        "antigravity" => vec![antigravity::default_model()],
        "pi" => vec![pi::default_model()],
        other => match provider(other).filter(|spec| spec.is_acp()) {
            Some(spec) => vec![acp::default_model(spec)],
            None => api_provider(other).map(api::models::fallback).unwrap_or_default(),
        },
    };
    ProviderCatalog { provider: provider_id.to_string(), name: display_name(provider_id), models }
}

fn display_name(provider_id: &str) -> String {
    match provider_id {
        "claude" => "Claude".to_string(),
        "codex" => "Codex (OpenAI)".to_string(),
        "antigravity" => "Antigravity (Google)".to_string(),
        other => crate::provider::provider_name(other).unwrap_or(other).to_string(),
    }
}

async fn claude_models(profile_dir: Option<&Path>) -> Result<Vec<ModelInfo>> {
    let (mut cmd, probe_dir) = claude::probe_command(profile_dir)?;
    let mut run =
        crate::process::ShortRun::new(cmd.spawn().context("could not start Claude Code")?).holding(probe_dir);
    let outcome = async {
        let mut stdin = run.child().stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
        let stdout = run.child().stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
        let _stderr = run.child().stderr.take().map(crate::collect_stderr);

        let request = json!({ "type": "control_request", "request_id": "octet-init", "request": { "subtype": "initialize" } });
        stdin.write_all(format!("{request}\n").as_bytes()).await?;
        stdin.flush().await?;

        let mut lines = BufReader::new(stdout).lines();
        let mut found = None;
        while let Some(line) = lines.next_line().await? {
            let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
            if message["type"] == "control_response" && message["response"]["request_id"] == "octet-init" {
                found = Some(message["response"]["response"]["models"].clone());
                break;
            }
        }
        drop(stdin);
        let models = found.ok_or_else(|| anyhow!("Claude Code did not list its models"))?;
        Ok(parse_claude_models(&models))
    }
    .await;
    run.end().await;
    outcome
}

/// Strip a trailing `[1m]` context-window suffix (case-insensitive) for
/// base-model deduplication.
fn claude_base_id(id: &str) -> &str {
    let bytes = id.as_bytes();
    if bytes.len() >= 4 && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b"[1m]") {
        &id[..id.len() - 4]
    } else {
        id
    }
}

fn has_1m_suffix(id: &str) -> bool {
    claude_base_id(id).len() != id.len()
}

fn is_first_party_claude_id(id: &str) -> bool {
    claude_base_id(id).as_bytes().get(..7).is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"claude-"))
}

fn format_claude_model_name(id: &str) -> Option<String> {
    let base = claude_base_id(id);
    if !is_first_party_claude_id(base) {
        return None;
    }
    let rest = &base[7..];
    let mut parts = rest.split('-');
    let family = parts.next()?;
    if family.is_empty() || !family.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let major = parts.next()?;
    if major.is_empty() || major.len() > 2 || !major.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let minor = parts
        .next()
        .filter(|part| !part.is_empty() && part.len() <= 2 && part.chars().all(|c| c.is_ascii_digit()));
    let mut family_cap = String::with_capacity(family.len());
    let mut chars = family.chars();
    if let Some(first) = chars.next() {
        family_cap.push(first.to_ascii_uppercase());
        for ch in chars {
            family_cap.push(ch.to_ascii_lowercase());
        }
    }
    let mut formatted = match minor {
        Some(minor) => format!("{family_cap} {major}.{minor}"),
        None => format!("{family_cap} {major}"),
    };
    if has_1m_suffix(id) {
        formatted.push_str(" (1M)");
    }
    Some(formatted)
}

fn merge_claude_entry(existing: &mut ModelInfo, incoming: ModelInfo) {
    existing.is_default |= incoming.is_default;
    if has_1m_suffix(&incoming.id) && !has_1m_suffix(&existing.id) {
        existing.id = incoming.id;
        existing.name = incoming.name;
    }
    if existing.description.is_empty() && !incoming.description.is_empty() {
        existing.description = incoming.description;
    }
    if incoming.efforts.len() > existing.efforts.len() {
        existing.efforts = incoming.efforts;
    }
    for option in incoming.options {
        if !existing.options.iter().any(|opt| opt.key == option.key) {
            existing.options.push(option);
        }
    }
    existing.default_effort = existing.resolved_default_effort();
}

/// Merge Claude model lists from one or more accounts, preserving order and
/// upgrading duplicate base IDs when a later list carries richer metadata
/// (such as a `[1m]` context suffix, description, or effort levels).
pub fn merge_claude_models(lists: Vec<Vec<ModelInfo>>) -> Vec<ModelInfo> {
    let mut merged: Vec<ModelInfo> = Vec::new();
    for list in lists {
        for mut model in list {
            model.default_effort = model.resolved_default_effort();
            if let Some(existing) = merged
                .iter_mut()
                .find(|existing| claude_base_id(&existing.id).eq_ignore_ascii_case(claude_base_id(&model.id)))
            {
                merge_claude_entry(existing, model);
            } else {
                merged.push(model);
            }
        }
    }
    if !merged.is_empty() && !merged.iter().any(|model| model.is_default) {
        merged[0].is_default = true;
    }
    merged
}

struct RawClaudeModel<'a> {
    value: &'a str,
    resolved: Option<&'a str>,
    display_name: &'a str,
    description: &'a str,
    efforts: Vec<String>,
    options: Vec<ModelOption>,
}

/// Known selectable first-party Claude 5.x & 4.x models appended when not
/// already present in the live CLI response.
const KNOWN_CLAUDE_MODELS: &[(&str, &str, bool)] = &[
    ("claude-mythos-5-2", "Mythos 5.2", true),
    ("claude-mythos-5-1", "Mythos 5.1", true),
    ("claude-fable-5-1", "Fable 5.1", true),
    ("claude-fable-5", "Fable 5", true),
    ("claude-opus-5-5", "Opus 5.5", true),
    ("claude-sonnet-5-5", "Sonnet 5.5", true),
    ("claude-opus-5", "Opus 5", true),
    ("claude-sonnet-5", "Sonnet 5", true),
    ("claude-opus-4-8", "Opus 4.8", true),
    ("claude-opus-4-7", "Opus 4.7", true),
    ("claude-opus-4-6", "Opus 4.6", true),
    ("claude-sonnet-4-6", "Sonnet 4.6", true),
    ("claude-haiku-4-5", "Haiku 4.5", false),
];

fn parse_claude_models(models: &Value) -> Vec<ModelInfo> {
    let entries: Vec<RawClaudeModel<'_>> = models
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|model| {
            let value = model["value"]
                .as_str()
                .or_else(|| model["id"].as_str())
                .or_else(|| model["model"].as_str())?;
            let resolved = model["resolvedModel"].as_str().map(str::trim).filter(|s| !s.is_empty());
            let display_name = model["displayName"].as_str().or_else(|| model["name"].as_str()).unwrap_or("");
            let description = model["description"].as_str().unwrap_or_default();
            let efforts = if model["supportsEffort"].as_bool().unwrap_or(false) {
                strings(&model["supportedEffortLevels"])
            } else {
                Vec::new()
            };
            let has_ultracode = model["supportsUltracode"].as_bool().unwrap_or(false)
                || model["supportsUltraCode"].as_bool().unwrap_or(false)
                || model["options"].as_array().into_iter().flatten().any(|opt| {
                    opt.as_str().is_some_and(|s| s.eq_ignore_ascii_case("ultracode"))
                        || opt["key"].as_str().is_some_and(|s| s.eq_ignore_ascii_case("ultracode"))
                        || opt["id"].as_str().is_some_and(|s| s.eq_ignore_ascii_case("ultracode"))
                });
            let options = if has_ultracode {
                vec![ModelOption {
                    key: "ultracode".into(),
                    label: "Ultracode".into(),
                    description: "Deeper coding mode for complex tasks".into(),
                }]
            } else {
                Vec::new()
            };
            Some(RawClaudeModel { value, resolved, display_name, description, efforts, options })
        })
        .collect();

    let first_party = entries.iter().any(|entry| {
        is_first_party_claude_id(entry.value) || entry.resolved.is_some_and(is_first_party_claude_id)
    });

    if !first_party {
        return entries
            .into_iter()
            .map(|entry| {
                let mut info = ModelInfo {
                    id: entry.value.to_string(),
                    name: if entry.display_name.is_empty() {
                        entry.value.to_string()
                    } else {
                        entry.display_name.to_string()
                    },
                    description: entry.description.to_string(),
                    is_default: entry.value == "default",
                    efforts: entry.efforts,
                    default_effort: None,
                    options: entry.options,
                };
                info.default_effort = info.resolved_default_effort();
                info
            })
            .collect();
    }

    let canonical_id = |entry: &RawClaudeModel<'_>| -> String {
        if is_first_party_claude_id(entry.value) {
            entry.value.to_string()
        } else if let Some(resolved) = entry.resolved.filter(|r| is_first_party_claude_id(r)) {
            resolved.to_string()
        } else {
            entry.value.to_string()
        }
    };

    let default_resolved_base = entries
        .iter()
        .find(|entry| entry.value == "default")
        .and_then(|entry| entry.resolved)
        .map(claude_base_id);

    let mut live: Vec<ModelInfo> = Vec::new();
    for entry in &entries {
        let id = canonical_id(entry);
        if entry.value == "default" {
            let has_other = entries.iter().any(|other| {
                other.value != "default"
                    && claude_base_id(&canonical_id(other)).eq_ignore_ascii_case(claude_base_id(&id))
            });
            if has_other {
                continue;
            }
        }
        let name = format_claude_model_name(&id).unwrap_or_else(|| {
            if entry.display_name.is_empty() {
                id.clone()
            } else {
                entry.display_name.to_string()
            }
        });
        let is_default = (entry.value == "default")
            || default_resolved_base.is_some_and(|base| claude_base_id(&id).eq_ignore_ascii_case(base));
        let mut info = ModelInfo {
            id,
            name,
            description: entry.description.to_string(),
            efforts: entry.efforts.clone(),
            default_effort: None,
            options: entry.options.clone(),
            is_default,
        };
        info.default_effort = info.resolved_default_effort();
        if let Some(existing) = live
            .iter_mut()
            .find(|existing| claude_base_id(&existing.id).eq_ignore_ascii_case(claude_base_id(&info.id)))
        {
            merge_claude_entry(existing, info);
        } else {
            live.push(info);
        }
    }

    if !live.is_empty() && !live.iter().any(|model| model.is_default) {
        live[0].is_default = true;
    }

    let default_efforts: Vec<String> = live
        .iter()
        .find(|model| !model.efforts.is_empty())
        .map(|model| model.efforts.clone())
        .unwrap_or_else(|| {
            ["low", "medium", "high", "xhigh", "max"].iter().map(|level| level.to_string()).collect()
        });

    for &(id, name, supports_effort) in KNOWN_CLAUDE_MODELS {
        if live.iter().any(|model| claude_base_id(&model.id).eq_ignore_ascii_case(id)) {
            continue;
        }
        let mut info = ModelInfo {
            id: id.to_string(),
            name: name.to_string(),
            efforts: if supports_effort { default_efforts.clone() } else { Vec::new() },
            ..ModelInfo::default()
        };
        info.default_effort = info.resolved_default_effort();
        live.push(info);
    }

    live
}

async fn codex_models(profile_dir: Option<&Path>) -> Result<Vec<ModelInfo>> {
    let (run, rpc) = codex::start_short_server(profile_dir).await?;
    let mut all = Vec::new();
    let mut cursor: Option<String> = None;
    let outcome = async {
        for _ in 0..10 {
            let params = match &cursor {
                Some(cursor) => json!({ "cursor": cursor }),
                None => json!({}),
            };
            let page = rpc.request("model/list", params).await?;
            all.extend(parse_codex_models(&page["data"]));
            cursor = page["nextCursor"].as_str().map(str::to_string);
            if cursor.is_none() {
                break;
            }
        }
        anyhow::Ok(())
    }
    .await;
    rpc.close().await;
    run.end().await;
    outcome?;
    Ok(all)
}

fn parse_codex_models(models: &Value) -> Vec<ModelInfo> {
    models
        .as_array()
        .into_iter()
        .flatten()
        .filter(|model| !model["hidden"].as_bool().unwrap_or(false))
        .filter_map(|model| {
            let id = model["id"].as_str().or_else(|| model["model"].as_str())?.to_string();
            let efforts = model["supportedReasoningEfforts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|effort| effort["reasoningEffort"].as_str().or_else(|| effort.as_str()))
                .map(str::to_string)
                .collect();
            let speed_tiers = strings(&model["additionalSpeedTiers"]);
            let service_tiers = model["serviceTiers"].as_array();
            let has_fast = speed_tiers.iter().any(|tier| tier == "fast")
                || service_tiers.into_iter().flatten().any(|tier| tier["id"] == "priority");
            let has_ultrafast = speed_tiers.iter().any(|tier| tier == "ultrafast")
                || service_tiers.into_iter().flatten().any(|tier| tier["id"] == "ultrafast");
            let context_window = model["modelContextWindow"]
                .as_u64()
                .or_else(|| model["model_context_window"].as_u64())
                .unwrap_or(0);
            let max_context = model["maxContextWindow"]
                .as_u64()
                .or_else(|| model["max_context_window"].as_u64())
                .unwrap_or(0);
            let has_extended_context = context_window > 400_000
                || max_context >= 800_000
                || id.to_ascii_lowercase().starts_with("gpt-6.3-astra");
            let mut options = Vec::new();
            if has_fast {
                options.push(ModelOption {
                    key: "fast".into(),
                    label: "Fast mode".into(),
                    description: "Quicker answers; uses your limits faster".into(),
                });
            }
            if has_ultrafast {
                options.push(ModelOption {
                    key: "ultrafast".into(),
                    label: "Ultrafast".into(),
                    description: "Fastest response tier".into(),
                });
            }
            if has_extended_context {
                options.push(ModelOption {
                    key: "extended_context".into(),
                    label: "828k context".into(),
                    description: "Use the extended 828k context window".into(),
                });
            }
            let mut info = ModelInfo {
                name: model["displayName"].as_str().unwrap_or(&id).to_string(),
                description: model["description"].as_str().unwrap_or_default().to_string(),
                is_default: model["isDefault"].as_bool().unwrap_or(false),
                default_effort: model["defaultReasoningEffort"].as_str().map(str::to_string),
                efforts,
                options,
                id,
            };
            info.default_effort = info.resolved_default_effort();
            Some(info)
        })
        .collect()
}

fn strings(value: &Value) -> Vec<String> {
    value.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

/// Words that pick a setting rather than name a model.
const SETTING_WORDS: [&str; 11] = [
    "low",
    "medium",
    "high",
    "xhigh",
    "persistent",
    "max",
    "minimal",
    "none",
    "fast",
    "ultrafast",
    "ultracode",
];

/// Turn loose text such as `sonnet high`, `gpt-6.1-sol/medium/fast` or
/// `gemini 3.8 flash high` into a model, effort and options from this
/// catalog. The words before the first setting name the model; words that
/// fit nothing are ignored.
pub fn resolve_model(catalog: &ProviderCatalog, text: &str) -> Option<octet_core::model::Target> {
    let words: Vec<String> = text
        .split(|c: char| c.is_whitespace() || c == '/' || c == ',')
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    let naming = words.iter().take_while(|word| !SETTING_WORDS.contains(&word.as_str())).count().max(1);
    // As many of the naming words as one model fits, most first.
    let (model, used) = (1..=naming.min(words.len()))
        .rev()
        .find_map(|count| find_model(catalog, &words[..count]).map(|model| (model, count)))?;
    let mut target = octet_core::model::Target::new(catalog.provider.clone(), model.id.clone());
    target.effort = model.resolved_default_effort();
    for word in &words[used..] {
        if model.efforts.contains(word) {
            target.effort = Some(word.clone());
        } else if model.options.iter().any(|option| &option.key == word) {
            target.options.insert(word.clone(), Value::Bool(true));
        }
    }
    Some(target)
}

/// The model these words name: one whose id or name is exactly them, or
/// else the first that contains every one of them.
fn find_model<'a>(catalog: &'a ProviderCatalog, words: &[String]) -> Option<&'a ModelInfo> {
    let id = |model: &ModelInfo| model.id.to_lowercase();
    let name = |model: &ModelInfo| model.name.to_lowercase().replace(' ', "-");
    let joined = words.join("-");
    catalog
        .models
        .iter()
        .find(|model| id(model) == joined)
        .or_else(|| catalog.models.iter().find(|model| name(model) == joined))
        .or_else(|| {
            catalog.models.iter().find(|model| {
                let (id, name) = (id(model), name(model));
                words.iter().all(|word| id.contains(word.as_str()) || name.contains(word.as_str()))
            })
        })
}

/// Keep providers in a stable, familiar order: subscriptions first, then
/// the API-key providers.
pub fn provider_order(provider_id: &str) -> usize {
    PROVIDERS
        .iter()
        .map(|spec| spec.id)
        .chain(API_PROVIDERS.iter().map(|spec| spec.id))
        .position(|id| id == provider_id)
        .unwrap_or(usize::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_claude_models() {
        // Non-first-party / fake-agent shape without resolvedModel or claude-* prefix: kept as-is.
        let models = parse_claude_models(&json!([
            {"value":"default","displayName":"Default (recommended)","description":"Opus","supportsEffort":true,
             "supportedEffortLevels":["low","medium","high"]},
            {"value":"sonnet","displayName":"Sonnet","supportsEffort":true,
             "supportedEffortLevels":["low","medium","high"]},
            {"value":"haiku","displayName":"Haiku","supportsEffort":false}
        ]));
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["default", "sonnet", "haiku"]);
        assert!(models[0].is_default);
        assert_eq!(models[0].efforts, vec!["low", "medium", "high"]);
        assert_eq!(models[0].default_effort.as_deref(), Some("medium"));
        assert_eq!(models[1].default_effort.as_deref(), Some("medium"));
        assert!(models[2].efforts.is_empty());
        assert_eq!(models[2].default_effort, None);
    }

    #[test]
    fn parses_first_party_claude_models_with_exact_versions_and_mythos() {
        let levels = json!(["low", "medium", "high", "xhigh", "max"]);
        let models = parse_claude_models(&json!([
            {"value":"default","resolvedModel":"claude-opus-5-5","displayName":"Default (recommended)",
             "description":"Use the default model (currently Opus 5.5)","supportsEffort":true,
             "supportedEffortLevels":levels},
            {"value":"opus","resolvedModel":"claude-opus-5-5","displayName":"Opus",
             "description":"Opus 5.5","supportsEffort":true,"supportedEffortLevels":levels},
            {"value":"claude-fable-5-2[1m]","resolvedModel":"claude-fable-5-2","displayName":"Fable",
             "description":"Fable 5.2","supportsEffort":true,"supportedEffortLevels":levels},
            {"value":"sonnet","resolvedModel":"claude-sonnet-5-5","displayName":"Sonnet",
             "description":"Sonnet 5.5","supportsEffort":true,"supportedEffortLevels":levels},
            {"value":"haiku","resolvedModel":"claude-haiku-5-5","displayName":"Haiku",
             "description":"Haiku 5.5","supportsEffort":false}
        ]));
        // Duplicate `default` collapses into `claude-opus-5-5`.
        assert!(!models.iter().any(|m| m.id == "default"));
        assert_eq!(models[0].id, "claude-opus-5-5");
        assert_eq!(models[0].name, "Opus 5.5");
        assert!(models[0].is_default);
        assert_eq!(models[0].default_effort.as_deref(), Some("medium"));

        assert_eq!(models[1].id, "claude-fable-5-2[1m]");
        assert_eq!(models[1].name, "Fable 5.2 (1M)");
        assert!(!models[1].is_default);
        assert_eq!(models[1].default_effort.as_deref(), Some("medium"));

        assert_eq!(models[2].id, "claude-sonnet-5-5");
        assert_eq!(models[2].name, "Sonnet 5.5");
        assert_eq!(models[3].id, "claude-haiku-5-5");
        assert_eq!(models[3].name, "Haiku 5.5");
        assert!(models[3].efforts.is_empty());
        assert_eq!(models[3].default_effort, None);

        // Known selectable models appended cleanly without duplicates.
        let by_id = |id: &str| models.iter().find(|m| m.id == id);
        assert_eq!(by_id("claude-mythos-5-2").unwrap().name, "Mythos 5.2");
        assert_eq!(by_id("claude-mythos-5-2").unwrap().default_effort.as_deref(), Some("medium"));
        assert_eq!(by_id("claude-mythos-5-1").unwrap().name, "Mythos 5.1");
        assert_eq!(by_id("claude-fable-5-1").unwrap().name, "Fable 5.1");
        assert_eq!(by_id("claude-fable-5").unwrap().name, "Fable 5");
        assert_eq!(by_id("claude-opus-4-8").unwrap().name, "Opus 4.8");
        assert_eq!(by_id("claude-haiku-4-5").unwrap().default_effort, None);

        // `resolve_model` works naturally on the versioned catalog.
        let catalog = ProviderCatalog { provider: "claude".into(), name: "Claude".into(), models };
        let opus = resolve_model(&catalog, "opus").unwrap();
        assert_eq!((opus.model.as_str(), opus.effort.as_deref()), ("claude-opus-5-5", Some("medium")));
        let fable = resolve_model(&catalog, "fable 5.1 high").unwrap();
        assert_eq!((fable.model.as_str(), fable.effort.as_deref()), ("claude-fable-5-1", Some("high")));
        let mythos = resolve_model(&catalog, "mythos 5.2").unwrap();
        assert_eq!((mythos.model.as_str(), mythos.effort.as_deref()), ("claude-mythos-5-2", Some("medium")));
        let sonnet = resolve_model(&catalog, "sonnet").unwrap();
        assert_eq!((sonnet.model.as_str(), sonnet.effort.as_deref()), ("claude-sonnet-5-5", Some("medium")));
    }

    #[test]
    fn preserves_live_reported_mythos_in_order_without_duplicates() {
        let levels = json!(["low", "medium", "high", "xhigh", "max"]);
        let models = parse_claude_models(&json!([
            {"value":"opus","resolvedModel":"claude-opus-5-5","displayName":"Opus","supportsEffort":true,
             "supportedEffortLevels":levels},
            {"value":"mythos","resolvedModel":"claude-mythos-5-2","displayName":"Mythos",
             "description":"Live Mythos 5.2","supportsEffort":true,"supportedEffortLevels":levels},
            {"value":"claude-mythos-5-1","displayName":"Mythos 5.1","description":"Live Mythos 5.1",
             "supportsEffort":true,"supportedEffortLevels":levels}
        ]));
        assert_eq!(models[1].id, "claude-mythos-5-2");
        assert_eq!(models[1].name, "Mythos 5.2");
        assert_eq!(models[1].description, "Live Mythos 5.2");
        assert_eq!(models[2].id, "claude-mythos-5-1");
        assert_eq!(models[2].name, "Mythos 5.1");
        assert_eq!(models[2].description, "Live Mythos 5.1");
        assert_eq!(models.iter().filter(|m| m.id == "claude-mythos-5-2").count(), 1);
        assert_eq!(models.iter().filter(|m| m.id == "claude-mythos-5-1").count(), 1);
    }

    #[test]
    fn formats_claude_model_names_and_merges_accounts() {
        assert_eq!(format_claude_model_name("claude-haiku-4-5-20251001").as_deref(), Some("Haiku 4.5"));
        assert_eq!(format_claude_model_name("claude-fable-5").as_deref(), Some("Fable 5"));
        assert_eq!(format_claude_model_name("claude-fable-5-2[1m]").as_deref(), Some("Fable 5.2 (1M)"));
        assert_eq!(format_claude_model_name("claude-opus-4-8").as_deref(), Some("Opus 4.8"));
        assert_eq!(format_claude_model_name("opus"), None);

        let levels = vec!["low".into(), "medium".into(), "high".into()];
        let account1 = vec![
            ModelInfo {
                id: "claude-opus-5-5".into(),
                name: "Opus 5.5".into(),
                efforts: levels.clone(),
                is_default: true,
                ..ModelInfo::default()
            },
            ModelInfo {
                id: "claude-fable-5-2".into(),
                name: "Fable 5.2".into(),
                efforts: levels.clone(),
                ..ModelInfo::default()
            },
        ];
        let account2 = vec![
            ModelInfo {
                id: "claude-fable-5-2[1m]".into(),
                name: "Fable 5.2 (1M)".into(),
                description: "1M context".into(),
                efforts: levels.clone(),
                ..ModelInfo::default()
            },
            ModelInfo {
                id: "claude-mythos-5-3".into(),
                name: "Mythos 5.3".into(),
                description: "Entitled preview".into(),
                efforts: levels,
                ..ModelInfo::default()
            },
        ];
        let merged = merge_claude_models(vec![account1, account2]);
        let ids: Vec<&str> = merged.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["claude-opus-5-5", "claude-fable-5-2[1m]", "claude-mythos-5-3"]);
        assert_eq!(merged[1].name, "Fable 5.2 (1M)");
        assert_eq!(merged[1].description, "1M context");
        assert!(merged.iter().all(|m| m.default_effort.as_deref() == Some("medium")));
    }

    #[test]
    fn fallback_catalogs_use_versioned_claude_and_medium_default_effort() {
        let claude = fallback("claude");
        let ids: Vec<&str> = claude.models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "claude-opus-5-6",
                "claude-fable-5-2",
                "claude-mythos-5-2",
                "claude-mythos-5-1",
                "claude-sonnet-5-6",
                "claude-haiku-5-5",
            ]
        );
        assert_eq!(claude.models[0].default_effort.as_deref(), Some("medium"));
        assert_eq!(claude.models.last().unwrap().default_effort.as_deref(), Some("medium"));
        assert_eq!(fallback("codex").models[0].default_effort.as_deref(), Some("medium"));
    }

    #[test]
    fn parses_live_claude_5_6_models_and_keeps_5_5_selectable() {
        let levels = json!(["low", "medium", "high", "xhigh", "max"]);
        let models = parse_claude_models(&json!([
            {"value":"default","resolvedModel":"claude-opus-5-6","displayName":"Default (recommended)",
             "description":"Use the default model (currently Opus 5.6)","supportsEffort":true,
             "supportedEffortLevels":levels},
            {"value":"opus","resolvedModel":"claude-opus-5-6","displayName":"Opus",
             "description":"Opus 5.6","supportsEffort":true,"supportedEffortLevels":levels},
            {"value":"fable","resolvedModel":"claude-fable-5-2","displayName":"Fable",
             "description":"Fable 5.2","supportsEffort":true,"supportedEffortLevels":levels},
            {"value":"sonnet","resolvedModel":"claude-sonnet-5-6","displayName":"Sonnet",
             "description":"Sonnet 5.6","supportsEffort":true,"supportedEffortLevels":levels},
            {"value":"haiku","resolvedModel":"claude-haiku-5-5","displayName":"Haiku",
             "description":"Haiku 5.5","supportsEffort":true,"supportedEffortLevels":levels}
        ]));
        assert_eq!(models[0].id, "claude-opus-5-6");
        assert_eq!(models[0].name, "Opus 5.6");
        assert!(models[0].is_default);
        assert_eq!(models[2].id, "claude-sonnet-5-6");
        assert_eq!(models[2].name, "Sonnet 5.6");
        assert_eq!(models[3].id, "claude-haiku-5-5");
        assert_eq!(models[3].efforts, vec!["low", "medium", "high", "xhigh", "max"]);
        assert!(models.iter().any(|m| m.id == "claude-opus-5-5" && m.name == "Opus 5.5"));
        assert!(models.iter().any(|m| m.id == "claude-sonnet-5-5" && m.name == "Sonnet 5.5"));
    }

    #[test]
    fn parses_claude_ultracode_option_and_resolves_word() {
        let levels = json!(["low", "medium", "high", "xhigh", "max"]);
        let models = parse_claude_models(&json!([
            {"value":"opus","resolvedModel":"claude-opus-5-6","displayName":"Opus",
             "supportsEffort":true,"supportedEffortLevels":levels,"supportsUltracode":true},
            {"value":"sonnet","resolvedModel":"claude-sonnet-5-6","displayName":"Sonnet",
             "supportsEffort":true,"supportedEffortLevels":levels,"supportsUltraCode":true},
            {"value":"fable","resolvedModel":"claude-fable-5-2","displayName":"Fable",
             "supportsEffort":true,"supportedEffortLevels":levels,"options":["ultracode"]},
            {"value":"haiku","resolvedModel":"claude-haiku-5-5","displayName":"Haiku",
             "supportsEffort":false}
        ]));
        assert_eq!(models[0].options.len(), 1);
        assert_eq!(models[0].options[0].key, "ultracode");
        assert_eq!(models[0].options[0].label, "Ultracode");
        assert_eq!(models[1].options.len(), 1);
        assert_eq!(models[1].options[0].key, "ultracode");
        assert_eq!(models[2].options.len(), 1);
        assert_eq!(models[2].options[0].key, "ultracode");
        assert!(models[3].options.is_empty());

        let catalog = ProviderCatalog { provider: "claude".into(), name: "Claude".into(), models };
        let target = resolve_model(&catalog, "opus high ultracode").unwrap();
        assert_eq!(target.model, "claude-opus-5-6");
        assert_eq!(target.effort.as_deref(), Some("high"));
        assert!(target.option_bool("ultracode"));
    }

    #[test]
    fn parses_codex_models_and_resolves_text() {
        let models = parse_codex_models(&json!([
            {"id":"gpt-6.1-sol","displayName":"GPT-6.1 Sol","isDefault":true,"hidden":false,
             "supportedReasoningEfforts":[{"reasoningEffort":"low"},{"reasoningEffort":"high"}],
             "defaultReasoningEffort":"low","additionalSpeedTiers":["fast"]},
            {"id":"secret","hidden":true}
        ]));
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].options[0].key, "fast");
        let catalog = ProviderCatalog { provider: "codex".into(), name: "Codex".into(), models };

        let target = resolve_model(&catalog, "sol high fast").unwrap();
        assert_eq!(target.model, "gpt-6.1-sol");
        assert_eq!(target.effort.as_deref(), Some("high"));
        assert!(target.option_bool("fast"));
        assert_eq!(resolve_model(&catalog, "gpt-6.1-sol").unwrap().effort.as_deref(), Some("low"));
        assert!(resolve_model(&catalog, "nothing-like-it").is_none());
        // Junk after the settings changes nothing.
        assert_eq!(resolve_model(&catalog, "sol high please").unwrap().effort.as_deref(), Some("high"));
    }

    #[test]
    fn codex_fallback_and_parser_support_astra_persistent_ultrafast_and_extended_context() {
        let fb = fallback("codex");
        let ids: Vec<&str> = fb.models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["gpt-6.3-astra", "gpt-6.1-sol", "gpt-6-sol"]);
        assert!(fb.models[0].is_default);
        assert_eq!(fb.models[0].name, "GPT-6.3 Astra");
        assert_eq!(fb.models[0].efforts, ["low", "medium", "high", "xhigh", "persistent"]);
        assert_eq!(fb.models[0].default_effort.as_deref(), Some("medium"));

        let models = parse_codex_models(&json!([
            {
                "id": "gpt-6.3-astra",
                "displayName": "GPT-6.3 Astra",
                "isDefault": true,
                "supportedReasoningEfforts": [
                    {"reasoningEffort": "low"},
                    {"reasoningEffort": "medium"},
                    {"reasoningEffort": "high"},
                    {"reasoningEffort": "xhigh"},
                    {"reasoningEffort": "persistent"}
                ],
                "defaultReasoningEffort": "medium",
                "additionalSpeedTiers": ["fast", "ultrafast"]
            },
            {
                "id": "gpt-6.1-sol",
                "displayName": "GPT-6.1 Sol",
                "serviceTiers": [{"id": "ultrafast"}],
                "model_context_window": 828000
            },
            {
                "id": "gpt-6-sol",
                "displayName": "GPT-6 Sol",
                "maxContextWindow": 828000
            }
        ]));
        fn keys(m: &ModelInfo) -> Vec<&str> {
            m.options.iter().map(|o| o.key.as_str()).collect()
        }
        assert_eq!(keys(&models[0]), ["fast", "ultrafast", "extended_context"]);
        assert_eq!(models[0].options[1].label, "Ultrafast");
        assert_eq!(models[0].options[2].label, "828k context");
        assert_eq!(keys(&models[1]), ["ultrafast", "extended_context"]);
        assert_eq!(keys(&models[2]), ["extended_context"]);

        let catalog = ProviderCatalog { provider: "codex".into(), name: "Codex".into(), models };
        let resolved = resolve_model(&catalog, "astra persistent ultrafast").unwrap();
        assert_eq!(resolved.model, "gpt-6.3-astra");
        assert_eq!(resolved.effort.as_deref(), Some("persistent"));
        assert!(resolved.option_bool("ultrafast"));
    }

    #[test]
    fn model_names_may_be_several_words() {
        let model = |id: &str, name: &str| ModelInfo {
            id: id.into(),
            name: name.into(),
            efforts: vec!["low".into(), "medium".into(), "high".into()],
            ..ModelInfo::default()
        };
        let catalog = ProviderCatalog {
            provider: "antigravity".into(),
            name: "Antigravity".into(),
            models: vec![
                antigravity::default_model(),
                model("gemini-3.8-flash-lite", "Gemini 3.8 Flash Lite"),
                model("gemini-3.8-flash", "Gemini 3.8 Flash"),
                model("gemini-4-carbon", "Gemini 4 Carbon"),
            ],
        };
        let target = resolve_model(&catalog, "gemini 3.8 flash high").unwrap();
        assert_eq!((target.model.as_str(), target.effort.as_deref()), ("gemini-3.8-flash", Some("high")));
        assert_eq!(resolve_model(&catalog, "carbon medium").unwrap().model, "gemini-4-carbon");
        assert_eq!(resolve_model(&catalog, "flash lite").unwrap().model, "gemini-3.8-flash-lite");
        assert_eq!(resolve_model(&catalog, "Gemini 4 Carbon").unwrap().model, "gemini-4-carbon");
        // A first word that fits, then words that do not: the first word decides.
        assert_eq!(resolve_model(&catalog, "carbon please").unwrap().model, "gemini-4-carbon");
        assert_eq!(resolve_model(&catalog, "default").unwrap().model, "default");
    }

    #[test]
    fn providers_keep_a_familiar_order() {
        let order = |id: &str| provider_order(id);
        let ids = [
            "claude",
            "codex",
            "antigravity",
            "cursor",
            "opencode",
            "copilot",
            "kimi",
            "grok",
            "kiro",
            "cline",
            "kilo",
            "hermes",
            "droid",
            "vibe",
            "pi",
        ];
        for pair in ids.windows(2) {
            assert!(order(pair[0]) < order(pair[1]), "{pair:?}");
        }
        assert!(order("pi") < order("anthropic-api"));
        assert_eq!(order("nobody"), usize::MAX);
        // Until the program has been asked, an ACP program offers "Default".
        let models = fallback("cursor").models;
        assert_eq!((models.len(), models[0].id.as_str(), models[0].name.as_str()), (1, "default", "Default"));
        assert!(models[0].is_default);
        assert_eq!(fallback("cursor").name, "Cursor");
        let pi_models = fallback("pi").models;
        assert_eq!(
            (pi_models.len(), pi_models[0].id.as_str(), pi_models[0].name.as_str()),
            (1, "default", "Default")
        );
        assert!(pi_models[0].is_default);
        assert_eq!(fallback("pi").name, "Pi");
    }
}
