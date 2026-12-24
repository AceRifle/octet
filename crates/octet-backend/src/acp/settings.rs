//! A session's model, effort and mode: reading what an ACP program offers
//! and working out what to set.
//!
//! Programs say it in one of two ways. The current one is `configOptions`
//! (a list of settings, each with a category), set with
//! `session/set_config_option`. Older programs give `models` and `modes`,
//! set with `session/set_model` and `session/set_mode`. Both are read;
//! `configOptions` wins where it has the setting.

use octet_core::model::ModelInfo;
use serde_json::{json, Value};

/// The model entry that leaves the choice to the program itself.
pub const DEFAULT_MODEL: &str = "default";

/// One value a setting can take.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Choice {
    pub value: String,
    pub name: String,
    pub description: String,
}

/// One setting of a session, from `configOptions`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ConfigOption {
    pub id: String,
    pub category: String,
    pub current: String,
    pub choices: Vec<Choice>,
}

/// Read `configOptions`: select settings only, with grouped values laid
/// out flat.
pub(crate) fn config_options(session: &Value) -> Vec<ConfigOption> {
    let choice = |option: &Value| {
        let value = option["value"].as_str()?.to_string();
        Some(Choice {
            name: option["name"].as_str().unwrap_or(&value).to_string(),
            description: option["description"].as_str().unwrap_or_default().to_string(),
            value,
        })
    };
    session["configOptions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|option| option["type"].as_str().unwrap_or("select") == "select")
        .filter_map(|option| {
            let id = option["id"].as_str()?.to_string();
            let choices = option["options"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|entry| match entry["options"].as_array() {
                    // A group of values.
                    Some(group) => group.iter().filter_map(choice).collect::<Vec<_>>(),
                    None => choice(entry).into_iter().collect(),
                })
                .collect();
            Some(ConfigOption {
                // A program that names no category is taken at its id.
                category: option["category"].as_str().unwrap_or(&id).to_string(),
                current: option["currentValue"].as_str().unwrap_or_default().to_string(),
                choices,
                id,
            })
        })
        .collect()
}

fn option_of(session: &Value, category: &str) -> Option<ConfigOption> {
    config_options(session).into_iter().find(|option| option.category == category)
}

/// One thing to set on a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    Config { id: String, value: String },
    Model(String),
    Mode(String),
}

impl Change {
    /// The request that makes this change.
    pub fn request(&self, session_id: &str) -> (&'static str, Value) {
        match self {
            Change::Config { id, value } => (
                "session/set_config_option",
                json!({ "sessionId": session_id, "configId": id, "value": value }),
            ),
            Change::Model(model) => {
                ("session/set_model", json!({ "sessionId": session_id, "modelId": model }))
            }
            Change::Mode(mode) => ("session/set_mode", json!({ "sessionId": session_id, "modeId": mode })),
        }
    }
}

/// The thinking levels a model id can end on (`gemini-4-neon-high`), in the
/// order they are offered. Antigravity lists one such variant per level
/// (`agy models`, `models.availableModels`) while its `model` setting holds
/// the family alone (`gemini-4-neon`) and the level is a setting of its own
/// (`thought_level`), as 1.5.17 does.
pub(crate) const LEVELS: [&str; 4] = ["low", "medium", "high", "xhigh"];

/// A model id that ends on a thinking level, as its family and that level
/// (`gemini-4-neon-high` → `gemini-4-neon`, `high`).
pub(crate) fn split_level(model: &str) -> Option<(&str, &str)> {
    model.rsplit_once('-').filter(|(family, level)| !family.is_empty() && LEVELS.contains(level))
}

/// What to set so the session runs on a model, and the thinking level its
/// id names when it is a variant (`gemini-4-neon-high`) of a family the
/// session offers (`gemini-4-neon`): that family is set, and the level is
/// the thread's effort unless it has one of its own.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ModelChange {
    pub change: Option<Change>,
    pub level: Option<String>,
}

impl ModelChange {
    fn set(change: Change) -> Self {
        Self { change: Some(change), level: None }
    }
}

/// What to set so the session runs on `model`. `Err` when the program
/// offers that model neither as a value of its `model` setting (a variant
/// counts through its family) nor among its `availableModels`.
pub(crate) fn model_change(session: &Value, model: &str) -> Result<ModelChange, ()> {
    if model == DEFAULT_MODEL {
        return Ok(ModelChange::default());
    }
    let models = &session["models"];
    let listed =
        models["availableModels"].as_array().into_iter().flatten().any(|entry| entry["modelId"] == model);
    if let Some(option) = option_of(session, "model") {
        let offered = |value: &str| option.choices.iter().any(|choice| choice.value == value);
        if option.current == model {
            return Ok(ModelChange::default());
        }
        if offered(model) {
            return Ok(ModelChange::set(Change::Config { id: option.id, value: model.to_string() }));
        }
        // A variant kept from before (`gemini-4-neon-high`): its family,
        // and its level.
        if let Some((family, level)) = split_level(model).filter(|(family, _)| offered(family)) {
            let change = (option.current != family)
                .then(|| Change::Config { id: option.id.clone(), value: family.to_string() });
            return Ok(ModelChange { change, level: Some(level.to_string()) });
        }
        return if listed { Ok(ModelChange::set(Change::Model(model.to_string()))) } else { Err(()) };
    }
    if models["currentModelId"] == model {
        return Ok(ModelChange::default());
    }
    if listed {
        Ok(ModelChange::set(Change::Model(model.to_string())))
    } else {
        Err(())
    }
}

/// Whether the program's answer to a change of the setting `id` shows that
/// setting at `value` (as Cloudroom checks it). An answer that does not
/// list the setting says nothing either way.
pub(crate) fn took(answer: &Value, id: &str, value: &str) -> bool {
    let listed = answer["configOptions"].as_array().into_iter().flatten().find(|option| option["id"] == id);
    listed.is_none_or(|option| option["currentValue"] == value)
}

/// What to set for this effort level; nothing when the program does not
/// offer it.
pub(crate) fn effort_change(session: &Value, effort: Option<&str>) -> Option<Change> {
    let effort = effort?;
    let option = option_of(session, "thought_level")?;
    (option.current != effort && option.choices.iter().any(|choice| choice.value == effort))
        .then(|| Change::Config { id: option.id, value: effort.to_string() })
}

/// Fallback for `session/resume` responses that omit `configOptions` (e.g.
/// Antigravity): re-apply `thought_level` directly when an effort was requested
/// so the resumed session does not drop its configured thinking level.
pub(crate) fn resume_effort_fallback(session: &Value, effort: Option<&str>, resumed: bool) -> Option<Change> {
    let effort = effort.filter(|level| !level.is_empty())?;
    (resumed && !session["configOptions"].is_array())
        .then(|| Change::Config { id: "thought_level".into(), value: effort.to_string() })
}

/// The program's own mode to switch to, when Octet's permission mode has a
/// counterpart: its planning mode for "plan first", and a mode that only
/// looks for a thread that may only read. Otherwise its mode is left alone.
pub(crate) fn mode_change(session: &Value, plan: bool, read_only: bool) -> Option<Change> {
    let wanted: &[&str] = match (read_only, plan) {
        (true, _) => &["plan", "ask", "read"],
        (false, true) => &["plan"],
        (false, false) => return None,
    };
    let pick = |modes: &[(String, String)]| {
        wanted.iter().find_map(|word| {
            modes
                .iter()
                .find(|(value, name)| {
                    value.to_lowercase().contains(word) || name.to_lowercase().contains(word)
                })
                .map(|(value, _)| value.clone())
        })
    };
    if let Some(option) = option_of(session, "mode") {
        let modes: Vec<(String, String)> =
            option.choices.iter().map(|choice| (choice.value.clone(), choice.name.clone())).collect();
        let value = pick(&modes)?;
        return (value != option.current).then_some(Change::Config { id: option.id, value });
    }
    let modes: Vec<(String, String)> = session["modes"]["availableModes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|mode| {
            let id = mode["id"].as_str()?;
            Some((id.to_string(), mode["name"].as_str().unwrap_or(id).to_string()))
        })
        .collect();
    let value = pick(&modes)?;
    (session["modes"]["currentModeId"] != value.as_str()).then_some(Change::Mode(value))
}

/// The models a session offers, after the entry that lets the program
/// choose. Every model gets the effort levels the session offers.
pub(crate) fn models(session: &Value, default: ModelInfo) -> Vec<ModelInfo> {
    let efforts: Vec<String> = option_of(session, "thought_level")
        .map(|option| option.choices.into_iter().map(|choice| choice.value).collect())
        .unwrap_or_default();
    let listed: Vec<Choice> = match option_of(session, "model") {
        Some(option) => option.choices,
        None => session["models"]["availableModels"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|model| {
                let value = model["modelId"].as_str()?.to_string();
                Some(Choice {
                    name: model["name"].as_str().unwrap_or(&value).to_string(),
                    description: model["description"].as_str().unwrap_or_default().to_string(),
                    value,
                })
            })
            .collect(),
    };
    let mut first = ModelInfo { efforts: efforts.clone(), ..default };
    first.default_effort = first.resolved_default_effort();
    let mut models = vec![first];
    for choice in listed {
        if models.iter().any(|model| model.id == choice.value) {
            continue;
        }
        let mut info = ModelInfo {
            id: choice.value,
            name: choice.name,
            description: choice.description,
            efforts: efforts.clone(),
            ..ModelInfo::default()
        };
        info.default_effort = info.resolved_default_effort();
        models.push(info);
    }
    models
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Value {
        json!({
            "sessionId": "s1",
            "configOptions": [
                { "id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": "auto",
                  "options": [
                      { "group": "fast", "name": "Fast", "options": [
                          { "value": "auto", "name": "Auto" },
                          { "value": "swift-1", "name": "Swift 1", "description": "Quick" } ] },
                      { "group": "deep", "name": "Deep", "options": [ { "value": "deep-2", "name": "Deep 2" } ] } ] },
                { "id": "effort", "name": "Thinking", "category": "thought_level", "type": "select",
                  "currentValue": "medium",
                  "options": [ { "value": "low", "name": "Low" }, { "value": "medium", "name": "Medium" },
                               { "value": "high", "name": "High" } ] },
                { "id": "mode", "name": "Mode", "category": "mode", "type": "select", "currentValue": "agent",
                  "options": [ { "value": "agent", "name": "Agent" }, { "value": "ask", "name": "Ask" },
                               { "value": "architect", "name": "Plan first" } ] },
                { "id": "telemetry", "name": "Telemetry", "type": "boolean", "currentValue": true }
            ]
        })
    }

    fn old_session() -> Value {
        json!({
            "sessionId": "s1",
            "models": { "currentModelId": "auto", "availableModels": [
                { "modelId": "auto", "name": "Auto" }, { "modelId": "swift-1", "name": "Swift 1", "description": "Quick" } ] },
            "modes": { "currentModeId": "code", "availableModes": [
                { "id": "code", "name": "Code" }, { "id": "plan", "name": "Plan" } ] }
        })
    }

    #[test]
    fn reads_flat_and_grouped_options() {
        let options = config_options(&session());
        assert_eq!(options.len(), 3, "a switch that is not a list of values is left out");
        let model = &options[0];
        assert_eq!(
            (model.id.as_str(), model.category.as_str(), model.current.as_str()),
            ("model", "model", "auto")
        );
        let values: Vec<&str> = model.choices.iter().map(|choice| choice.value.as_str()).collect();
        assert_eq!(values, ["auto", "swift-1", "deep-2"]);
        assert_eq!(model.choices[1].description, "Quick");
        assert_eq!(options[1].choices.len(), 3);
        // No category given: the id stands in.
        let bare = json!({ "configOptions": [ { "id": "model", "currentValue": "a",
                                                "options": [ { "value": "a", "name": "A" } ] } ] });
        assert_eq!(config_options(&bare)[0].category, "model");
        assert!(config_options(&json!({})).is_empty());
    }

    #[test]
    fn works_out_what_to_set() {
        let config = |id: &str, value: &str| Some(Change::Config { id: id.into(), value: value.into() });
        let s = session();
        let change = |model: &str| model_change(&s, model).map(|change| change.change);
        assert_eq!(change("default"), Ok(None));
        assert_eq!(change("auto"), Ok(None), "already on it");
        assert_eq!(change("deep-2"), Ok(config("model", "deep-2")));
        assert_eq!(change("nothing-like-it"), Err(()));
        assert_eq!(model_change(&s, "deep-2").unwrap().level, None);

        assert_eq!(effort_change(&s, Some("high")), config("effort", "high"));
        assert_eq!(effort_change(&s, Some("medium")), None, "already on it");
        assert_eq!(effort_change(&s, Some("xhigh")), None, "not offered");
        assert_eq!(effort_change(&s, None), None);

        assert_eq!(mode_change(&s, false, false), None);
        assert_eq!(mode_change(&s, true, false), config("mode", "architect"), "found by its name");
        assert_eq!(mode_change(&s, false, true), config("mode", "architect"));
        let mut no_plan = s.clone();
        no_plan["configOptions"][2]["options"].as_array_mut().unwrap().pop();
        assert_eq!(mode_change(&no_plan, true, false), None);
        assert_eq!(mode_change(&no_plan, false, true), config("mode", "ask"));

        let (method, params) = config("effort", "high").unwrap().request("s1");
        assert_eq!(method, "session/set_config_option");
        assert_eq!(params, json!({ "sessionId": "s1", "configId": "effort", "value": "high" }));
    }

    #[test]
    fn older_programs_are_set_the_older_way() {
        let s = old_session();
        let change = |session: &Value, model: &str| model_change(session, model).map(|change| change.change);
        assert_eq!(change(&s, "swift-1"), Ok(Some(Change::Model("swift-1".into()))));
        assert_eq!(change(&s, "auto"), Ok(None));
        assert_eq!(change(&s, "deep-2"), Err(()));
        assert_eq!(change(&json!({}), "swift-1"), Err(()), "no list at all");
        assert_eq!(effort_change(&s, Some("high")), None);
        assert_eq!(mode_change(&s, true, false), Some(Change::Mode("plan".into())));
        assert_eq!(mode_change(&s, false, false), None);
        let (method, params) = Change::Model("swift-1".into()).request("s1");
        assert_eq!(
            (method, params),
            ("session/set_model", json!({ "sessionId": "s1", "modelId": "swift-1" }))
        );
        let (method, params) = Change::Mode("plan".into()).request("s1");
        assert_eq!((method, params), ("session/set_mode", json!({ "sessionId": "s1", "modeId": "plan" })));
    }

    /// What `agy acp` 1.5.17 answered to `session/new` (shortened): the
    /// `model` setting holds families, `availableModels` the variants.
    fn antigravity_session() -> Value {
        let variants: Vec<Value> = [
            "gemini-4-neon-high",
            "gemini-4-neon-xhigh",
            "gemini-4-neon-medium",
            "gemini-4-neon-low",
            "gemini-4-carbon-medium",
            "gemini-4-carbon-high",
            "gemini-4-carbon-low",
            "gemini-pro-orchestrator",
        ]
        .iter()
        .map(|id| json!({ "modelId": id, "name": id }))
        .collect();
        json!({
            "sessionId": "s1",
            "models": { "currentModelId": "gemini-4-neon-high", "availableModels": variants },
            "configOptions": [
                { "id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": "gemini-4-neon",
                  "options": [ { "value": "gemini-4-neon", "name": "Gemini 4 Neon" },
                               { "value": "gemini-4-carbon", "name": "Gemini 4 Carbon" },
                               { "value": "gemini-pro-orchestrator", "name": "Orchestrator (Carbon)" } ] },
                { "id": "thought_level", "name": "Thinking Level", "category": "thought_level", "type": "select",
                  "currentValue": "high",
                  "options": [ { "value": "low", "name": "Low" }, { "value": "medium", "name": "Medium" },
                               { "value": "high", "name": "High" }, { "value": "xhigh", "name": "Extra" } ] }
            ]
        })
    }

    #[test]
    fn a_family_is_set_by_its_name_and_a_variant_through_its_family() {
        let s = antigravity_session();
        let config = |id: &str, value: &str| Some(Change::Config { id: id.into(), value: value.into() });
        let family = |change: Option<Change>, level: Option<&str>| ModelChange {
            change,
            level: level.map(str::to_string),
        };
        assert_eq!(model_change(&s, "gemini-4-carbon"), Ok(family(config("model", "gemini-4-carbon"), None)));
        assert_eq!(model_change(&s, "gemini-4-neon"), Ok(family(None, None)), "already on it");
        // A variant kept from before: the family, and its level.
        assert_eq!(
            model_change(&s, "gemini-4-carbon-low"),
            Ok(family(config("model", "gemini-4-carbon"), Some("low")))
        );
        assert_eq!(model_change(&s, "gemini-4-neon-xhigh"), Ok(family(None, Some("xhigh"))));
        // A model without levels; one the account does not have.
        assert_eq!(
            model_change(&s, "gemini-pro-orchestrator"),
            Ok(family(config("model", "gemini-pro-orchestrator"), None))
        );
        assert_eq!(model_change(&s, "gemini-9-ultra"), Err(()));
        assert_eq!(model_change(&s, "gemini-9-ultra-high"), Err(()));
        // Listed only among the variants, with no family of that name.
        let mut lone = s.clone();
        lone["models"]["availableModels"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "modelId": "gpt-oss-120b-medium" }));
        assert_eq!(
            model_change(&lone, "gpt-oss-120b-medium"),
            Ok(family(Some(Change::Model("gpt-oss-120b-medium".into())), None))
        );

        assert_eq!(effort_change(&s, Some("xhigh")), config("thought_level", "xhigh"));
        assert_eq!(effort_change(&s, Some("max")), None, "not offered: dropped");

        assert_eq!(split_level("gemini-4-neon-xhigh"), Some(("gemini-4-neon", "xhigh")));
        assert_eq!(split_level("gemini-pro-orchestrator-argon"), None);
        assert_eq!(split_level("-high"), None);
        assert_eq!(split_level("high"), None);
    }

    #[test]
    fn a_change_counts_only_when_the_answer_shows_it() {
        let answer = antigravity_session();
        assert!(took(&answer, "model", "gemini-4-neon"));
        assert!(!took(&answer, "model", "gemini-4-carbon"));
        assert!(took(&answer, "thought_level", "high"));
        // Not listed, or no list at all: nothing to go by.
        assert!(took(&answer, "mode", "plan"));
        assert!(took(&json!({}), "model", "x"));
    }

    #[test]
    fn lists_the_models_with_default_first() {
        let default = ModelInfo {
            id: "default".into(),
            name: "Default".into(),
            is_default: true,
            ..ModelInfo::default()
        };
        let models = models(&session(), default.clone());
        let ids: Vec<&str> = models.iter().map(|model| model.id.as_str()).collect();
        assert_eq!(ids, ["default", "auto", "swift-1", "deep-2"]);
        assert!(models[0].is_default && !models[1].is_default);
        assert!(models.iter().all(|model| model.efforts == ["low", "medium", "high"]));
        assert!(models.iter().all(|model| model.default_effort.as_deref() == Some("medium")));
        assert_eq!(models[2].name, "Swift 1");

        let old = super::models(&old_session(), default.clone());
        let ids: Vec<&str> = old.iter().map(|model| model.id.as_str()).collect();
        assert_eq!(ids, ["default", "auto", "swift-1"]);
        assert!(old[1].efforts.is_empty());
        assert!(old.iter().all(|model| model.default_effort.is_none()));
        assert_eq!(super::models(&json!({}), default).len(), 1);
    }

    #[test]
    fn resume_effort_fallback_reapplies_thought_level_only_when_config_options_omitted() {
        let omitted = json!({ "sessionId": "s1" });
        assert_eq!(effort_change(&omitted, Some("high")), None);
        assert_eq!(
            resume_effort_fallback(&omitted, Some("high"), true),
            Some(Change::Config { id: "thought_level".into(), value: "high".into() })
        );
        // Not on a brand-new session, not when effort is None/empty, and not when configOptions is present.
        assert_eq!(resume_effort_fallback(&omitted, Some("high"), false), None);
        assert_eq!(resume_effort_fallback(&omitted, None, true), None);
        assert_eq!(resume_effort_fallback(&omitted, Some(""), true), None);
        assert_eq!(resume_effort_fallback(&antigravity_session(), Some("high"), true), None);
    }
}
