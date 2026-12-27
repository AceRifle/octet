//! Which models an API-key provider offers, and what Octet knows about them.

use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use octet_core::model::ModelInfo;
use serde_json::Value;

use super::http;
use super::wire::{auth_headers, classify, join};
use crate::provider::{ApiSpec, Wire};
use crate::ApiAccess;

const LIST_TIMEOUT: Duration = Duration::from_secs(30);
const EFFORTS: [&str; 3] = ["low", "medium", "high"];

/// The address requests for this provider go to.
pub fn base_url(spec: &ApiSpec, access: &ApiAccess) -> Result<String> {
    let given = access.base_url.as_deref().map(str::trim).filter(|url| !url.is_empty());
    match given.or(Some(spec.base_url).filter(|url| !url.is_empty())) {
        Some(url) => Ok(url.trim_end_matches('/').to_string()),
        None => bail!("This {} account has no address. Remove it and add it again with one.", spec.name),
    }
}

/// THE rule for which models are offered effort levels (low / medium / high):
///
/// - Anthropic: every model except the ones from before effort levels
///   (Claude 3.x, and the 4.0 / 4.1 / 4.5 generation).
/// - Everything else: only models whose id looks like a reasoning model:
///   OpenAI's `o1` / `o3` / `o4`… family, `gpt-5` and later, Gemini 2.5 and
///   later, or an id that says so (`thinking`, `reasoning`, `reasoner`).
///   For ids with a vendor in front (`openai/gpt-5` on OpenRouter) the part
///   after the last `/` counts.
///
/// The same rule decides whether a request carries the effort at all.
pub fn takes_effort(wire: Wire, model: &str) -> bool {
    let id = model.rsplit('/').next().unwrap_or(model).to_ascii_lowercase();
    match wire {
        Wire::Anthropic => {
            let old = id.starts_with("claude-3")
                || id.starts_with("claude-2")
                || ["-4-0", "-4-1", "-4-5", "-4-2025"].iter().any(|generation| id.contains(generation))
                || id.ends_with("-4");
            id.starts_with("claude") && !old
        }
        Wire::OpenAi => {
            let o_series =
                id.strip_prefix('o').and_then(|rest| rest.chars().next()).is_some_and(|c| c.is_ascii_digit());
            // The number that follows `prefix`, as in `gpt-5.1` → 5.1.
            let version = |prefix: &str| -> Option<f32> {
                let rest = id.strip_prefix(prefix)?;
                let digits: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
                digits.trim_end_matches('.').parse().ok()
            };
            o_series
                || version("gpt-").is_some_and(|v| v >= 5.0)
                || version("gemini-").is_some_and(|v| v >= 2.5)
                || ["thinking", "reasoning", "reasoner"].iter().any(|word| id.contains(word))
        }
    }
}

/// Whether an Anthropic model supports native Tool Search (`defer_loading`
/// with `tool_search_tool_bm25_20251119`): Claude 4.5 and newer (including
/// 4.6+, 5+, Fable, Mythos), excluding older Claude 2.x / 3.x / 4.0 / 4.1.
pub fn supports_anthropic_tool_search(model: &str) -> bool {
    let id = model.rsplit('/').next().unwrap_or(model).to_ascii_lowercase();
    let old = id.starts_with("claude-3")
        || id.starts_with("claude-2")
        || ["-4-0", "-4-1", "-4-2025"].iter().any(|generation| id.contains(generation))
        || id.ends_with("-4");
    id.starts_with("claude") && !old
}

fn efforts(wire: Wire, model: &str) -> Vec<String> {
    if takes_effort(wire, model) {
        EFFORTS.iter().map(|level| level.to_string()).collect()
    } else {
        Vec::new()
    }
}

/// How much a model can hold in mind at once, in tokens, for the models
/// Octet knows. `None` for the rest: the context meter then stays empty and
/// the conversation is only summarised when the service says it is too long.
pub fn context_window(model: &str) -> Option<u64> {
    let id = model.rsplit('/').next().unwrap_or(model).to_ascii_lowercase();
    // The first entry an id starts with decides, so longer names come first.
    const TABLE: &[(&str, u64)] = &[
        ("claude-haiku-4-5", 200_000),
        ("claude-fable-", 1_000_000),
        ("claude-mythos-", 1_000_000),
        ("claude-opus-5", 1_000_000),
        ("claude-opus-4-6", 1_000_000),
        ("claude-opus-4-7", 1_000_000),
        ("claude-opus-4-8", 1_000_000),
        ("claude-sonnet-5", 1_000_000),
        ("claude-sonnet-4-6", 1_000_000),
        ("claude-haiku-5", 1_000_000),
        ("claude-", 200_000),
        ("gpt-4o", 128_000),
        ("gpt-4.1", 1_047_576),
        ("gpt-4-turbo", 128_000),
        ("gpt-5", 400_000),
        ("o1", 200_000),
        ("o3", 200_000),
        ("o4", 200_000),
        ("gemini-1.5-pro", 2_097_152),
        ("gemini-1.5", 1_048_576),
        ("gemini-2", 1_048_576),
        ("gemini-3", 1_048_576),
        ("grok-3", 131_072),
        ("grok-4", 256_000),
        ("kimi-k2", 262_144),
        ("moonshot-v1-128k", 131_072),
        ("moonshot-v1-32k", 32_768),
    ];
    TABLE.iter().find(|(prefix, _)| id.starts_with(prefix)).map(|(_, window)| *window)
}

fn model(wire: Wire, id: &str, name: &str, is_default: bool) -> ModelInfo {
    let mut info = ModelInfo {
        id: id.to_string(),
        name: if name.is_empty() { id.to_string() } else { name.to_string() },
        efforts: efforts(wire, id),
        is_default,
        ..ModelInfo::default()
    };
    info.default_effort = info.resolved_default_effort();
    info
}

/// The short built-in list shown until the service has been asked (or when
/// it cannot be). `compatible` and `openrouter` have none: what they offer
/// depends entirely on the account.
pub fn fallback(spec: &ApiSpec) -> Vec<ModelInfo> {
    let list: &[(&str, &str)] = match spec.id {
        "anthropic-api" => &[
            ("claude-opus-5-6", "Claude Opus 5.6"),
            ("claude-fable-5-2", "Claude Fable 5.2"),
            ("claude-sonnet-5-6", "Claude Sonnet 5.6"),
            ("claude-haiku-5-5", "Claude Haiku 5.5"),
        ],
        "openai-api" => &[("gpt-6.1-sol", "GPT-6.1 Sol"), ("gpt-6-sol", "GPT-6 Sol")],
        "gemini-api" => &[("gemini-4-carbon", "Gemini 4 Carbon"), ("gemini-3.8-flash", "Gemini 3.8 Flash")],
        "xai-api" => &[("grok-4", "Grok 4")],
        "moonshot-api" => &[("kimi-k2-turbo-preview", "Kimi K2 Turbo")],
        _ => &[],
    };
    list.iter().enumerate().map(|(index, (id, name))| model(spec.wire, id, name, index == 0)).collect()
}

/// Ids in a service's model list that are not for conversations.
fn not_for_chat(id: &str) -> bool {
    let id = id.to_ascii_lowercase();
    [
        "embedding",
        "embed-",
        "tts",
        "whisper",
        "dall-e",
        "image",
        "audio",
        "realtime",
        "moderation",
        "transcribe",
        "babbage",
        "davinci",
        "imagen",
        "veo",
        "aqa",
        "sora",
        "rerank",
    ]
    .iter()
    .any(|word| id.contains(word))
}

/// Read a model list: `{"data": [{"id", "display_name"?}]}` in both formats.
/// Gemini writes its ids as `models/<id>`.
pub fn parse_models(wire: Wire, listing: &Value) -> Vec<ModelInfo> {
    let mut models: Vec<ModelInfo> = listing["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let id = entry["id"].as_str()?.trim();
            let id = id.strip_prefix("models/").unwrap_or(id);
            if id.is_empty() || not_for_chat(id) {
                return None;
            }
            let name = entry["display_name"].as_str().or_else(|| entry["name"].as_str()).unwrap_or(id);
            Some(model(wire, id, name, false))
        })
        .collect();
    let mut seen = std::collections::HashSet::new();
    models.retain(|model| seen.insert(model.id.clone()));
    models
}

/// Ask the service which models this key may use. This is also how a key is
/// checked before an account is added.
pub async fn list(spec: &ApiSpec, access: &ApiAccess) -> Result<Vec<ModelInfo>> {
    let base = base_url(spec, access)?;
    let url = match spec.wire {
        Wire::Anthropic => join(&base, "v1/models?limit=1000"),
        Wire::OpenAi => join(&base, "models"),
    };
    let client = http::client(&base)?;
    let mut request = client.get(&url).timeout(LIST_TIMEOUT);
    for (name, value) in auth_headers(spec.wire, &access.key) {
        request = request.header(name, value);
    }
    let response =
        request.send().await.map_err(|err| anyhow!("{}", http::unreachable(spec.name, &err).message()))?;
    let status = response.status().as_u16();
    let body = response.text().await.unwrap_or_default();
    if !(200..300).contains(&status) {
        let failure = classify(status, None, &body, spec.name);
        // A service without a model list is not a wrong key.
        if status == 404 {
            bail!("{} has no model list at {}.", spec.name, base);
        }
        bail!("{}", super::redact(failure.message(), &access.key));
    }
    let listing: Value = serde_json::from_str(&body)
        .map_err(|_| anyhow!("{} answered, but not with a model list. Is the address right?", spec.name))?;
    let mut models = parse_models(spec.wire, &listing);
    // The provider's usual first choice leads when it is on offer.
    let preferred = fallback(spec)
        .into_iter()
        .find_map(|preferred| models.iter().position(|model| model.id == preferred.id));
    if let Some(first) = models.get_mut(preferred.unwrap_or(0)) {
        first.is_default = true;
    }
    Ok(models)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn effort_levels_follow_the_one_rule() {
        for model in [
            "claude-opus-5-6",
            "claude-opus-5-5",
            "claude-fable-5-2",
            "claude-sonnet-5-6",
            "claude-sonnet-4-6",
            "claude-haiku-5-5",
        ] {
            assert!(takes_effort(Wire::Anthropic, model), "{model}");
        }
        for model in
            ["claude-haiku-4-5", "claude-3-7-sonnet-latest", "claude-opus-4-1", "claude-sonnet-4-5-20250929"]
        {
            assert!(!takes_effort(Wire::Anthropic, model), "{model}");
        }
        for model in [
            "o3",
            "o4-mini",
            "gpt-5",
            "gpt-5.1-codex",
            "gpt-6.1-sol",
            "openai/gpt-5",
            "gemini-2.5-pro",
            "gemini-4-carbon",
            "kimi-thinking-preview",
            "deepseek-reasoner",
        ] {
            assert!(takes_effort(Wire::OpenAi, model), "{model}");
        }
        for model in [
            "gpt-4o",
            "gpt-4.1",
            "gemini-2.0-flash",
            "grok-4",
            "llama3",
            "omni-chat",
            "kimi-k2-turbo-preview",
        ] {
            assert!(!takes_effort(Wire::OpenAi, model), "{model}");
        }
    }

    #[test]
    fn anthropic_tool_search_support_follows_model_generation() {
        for model in [
            "claude-haiku-4-5",
            "claude-sonnet-4-5-20250929",
            "claude-sonnet-4-6",
            "claude-opus-4-6",
            "claude-opus-5-5",
            "claude-opus-5-6",
            "claude-sonnet-5-6",
            "claude-haiku-5-5",
            "claude-fable-5-2",
            "claude-mythos-5-0",
            "anthropic/claude-sonnet-4-5",
        ] {
            assert!(supports_anthropic_tool_search(model), "{model}");
        }
        for model in [
            "claude-2.1",
            "claude-3-haiku-20240307",
            "claude-3-5-sonnet-20241022",
            "claude-3-7-sonnet-latest",
            "claude-sonnet-4",
            "claude-sonnet-4-0",
            "claude-sonnet-4-20250514",
            "claude-opus-4-1",
            "gpt-5",
            "gemini-2.5-pro",
            "grok-4",
        ] {
            assert!(!supports_anthropic_tool_search(model), "{model}");
        }
    }

    #[test]
    fn context_sizes_are_known_for_some_models_only() {
        assert_eq!(context_window("claude-haiku-4-5"), Some(200_000));
        assert_eq!(context_window("claude-opus-5-5"), Some(1_000_000));
        assert_eq!(context_window("anthropic/claude-sonnet-4-5"), Some(200_000));
        assert_eq!(context_window("gpt-4o-mini"), Some(128_000));
        assert_eq!(context_window("my-local-model"), None);
    }

    #[test]
    fn model_lists_are_read_and_tidied() {
        let anthropic = parse_models(
            Wire::Anthropic,
            &json!({ "data": [
                { "type": "model", "id": "claude-opus-5-5", "display_name": "Claude Opus 5.5", "max_input_tokens": 1000000 },
                { "type": "model", "id": "claude-haiku-4-5", "display_name": "Claude Haiku 4.5" },
            ], "has_more": false }),
        );
        assert_eq!(anthropic[0].name, "Claude Opus 5.5");
        assert_eq!(anthropic[0].efforts, vec!["low", "medium", "high"]);
        assert_eq!(anthropic[0].default_effort.as_deref(), Some("medium"));
        assert!(anthropic[1].efforts.is_empty());
        assert_eq!(anthropic[1].default_effort, None);

        let openai = parse_models(
            Wire::OpenAi,
            &json!({ "object": "list", "data": [
                { "id": "models/gemini-2.5-pro" }, { "id": "gpt-4o" }, { "id": "text-embedding-3-small" },
                { "id": "gpt-4o" }, { "id": "whisper-1" }, { "id": "" },
            ] }),
        );
        let ids: Vec<&str> = openai.iter().map(|model| model.id.as_str()).collect();
        assert_eq!(ids, ["gemini-2.5-pro", "gpt-4o"]);
        assert_eq!(openai[0].default_effort.as_deref(), Some("medium"));
        assert_eq!(openai[1].default_effort, None);
        assert!(parse_models(Wire::OpenAi, &json!({ "error": "no" })).is_empty());
    }

    #[test]
    fn only_some_providers_have_a_built_in_list() {
        for spec in &crate::provider::API_PROVIDERS {
            let models = fallback(spec);
            let empty = matches!(spec.id, "compatible" | "openrouter");
            assert_eq!(models.is_empty(), empty, "{}", spec.id);
            assert_eq!(models.iter().filter(|model| model.is_default).count(), usize::from(!empty));
            assert!(models.iter().all(|model| model.default_effort == model.resolved_default_effort()));
        }
    }
}
