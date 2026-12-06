//! ACP's form elicitation (`elicitation/create`): the program's own
//! questions with choices. A form in the shape Antigravity's `ask_question`
//! sends is read as T3 Code reads it (`apps/server/src/provider/acp/
//! AntigravityProtocol.ts` `extractAntigravityElicitationForm`, on the
//! shared parser `packages/provider-acp/src/server/elicitationForm.ts`)
//! and answered as T3 Code answers it; anything else is declined, as T3
//! Code declines a form it cannot show (`adapter.ts` 9091-9115).

use octet_core::event::{Question, QuestionAnswer, QuestionOption};
use serde_json::{json, Map, Value};

/// What Octet says it offers in `clientCapabilities.elicitation`: forms,
/// as T3 Code's ACP adapter says it (`adapter.ts` 3635: `{ form: {} }`,
/// with `url: {}` only for a program whose links it opens, which Octet
/// does for none).
pub(crate) fn capability() -> Value {
    json!({ "form": {} })
}

/// The reply to a form that was closed without an answer, or was still
/// open when its turn was stopped or ended (T3 Code: `answers === null`,
/// `adapter.ts` 9135-9138).
pub(crate) fn cancelled() -> Value {
    json!({ "action": "cancel" })
}

/// The reply to a form Octet does not show, and to a URL (T3 Code,
/// `adapter.ts` 9083-9085 and 9091-9093, 9115).
pub(crate) fn declined() -> Value {
    json!({ "action": "decline" })
}

/// A form waiting for the person: how its answer is filled in.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Form {
    fields: Vec<Field>,
}

#[derive(Debug, Clone, PartialEq)]
struct Field {
    /// `qN`, which is also the question's id.
    id: String,
    /// Each option's label as shown and the value the form takes for it.
    values: Vec<(String, String)>,
    multiple: bool,
    /// The field typed text goes to (`qN_other`), when there is one.
    other: Option<String>,
}

/// The questions of a form in the shape Antigravity's `ask_question` sends
/// (each question a choice `qN`, or several choices, with an "Other" text
/// field `qN_other`; the question in the field's title, the keys in
/// lexical order: asked in the order of N), and how to answer it. `None`:
/// a URL, or a form of any other shape, which is declined.
pub(crate) fn read(params: &Value) -> Option<(Vec<Question>, Form)> {
    if params["mode"] != "form" {
        return None;
    }
    let properties = params["requestedSchema"]["properties"].as_object().filter(|found| !found.is_empty())?;
    let mut choices = Vec::new();
    for (key, property) in properties {
        if let Some(n) = number(key) {
            choices.push((n, key.as_str(), property));
            continue;
        }
        // Else it must be the "Other" field of a question that is there.
        let choice = key.strip_suffix("_other").filter(|choice| number(choice).is_some())?;
        if !is_other_field(property) || !properties.contains_key(choice) {
            return None;
        }
    }
    choices.sort_by_key(|(n, _, _)| *n);
    let message = text(&params["message"]);
    let mut questions = Vec::new();
    let mut fields = Vec::new();
    for (index, (_, id, property)) in choices.into_iter().enumerate() {
        let (options, multiple) = choice(property)?;
        let other = Some(format!("{id}_other")).filter(|other| properties.contains_key(other));
        // T3 Code: a field with a title and no description is asked as
        // "Question N" with the title as the question.
        let numbered = format!("Question {}", index + 1);
        let (header, question) = match (text(&property["title"]), text(&property["description"])) {
            (Some(title), None) => (numbered, title),
            (title, description) => (
                title.unwrap_or(numbered),
                description.or_else(|| message.clone()).unwrap_or_else(|| "Choose an answer.".into()),
            ),
        };
        questions.push(Question {
            id: id.to_string(),
            header,
            question,
            options: options
                .iter()
                .map(|option| QuestionOption {
                    label: option.label.clone(),
                    description: option.description.clone(),
                    preview: None,
                })
                .collect(),
            multiple,
            other: other.is_some(),
        });
        fields.push(Field {
            id: id.to_string(),
            values: options.into_iter().map(|option| (option.label, option.value)).collect(),
            multiple,
            other,
        });
    }
    Some((questions, Form { fields }))
}

/// The reply to a form: `{ action: "accept", content }` with the fields
/// filled in as T3 Code fills them (a choice's value in `qN`, several in
/// an array; what was typed in `qN_other`, in place of a single choice and
/// beside several), or `cancel` when it was closed without an answer.
pub(crate) fn answer(form: &Form, answers: &[QuestionAnswer], dismissed: bool) -> Value {
    if dismissed {
        return cancelled();
    }
    let mut content = Map::new();
    for field in &form.fields {
        let Some(answer) = answers.iter().find(|answer| answer.id == field.id) else { continue };
        let chosen: Vec<Value> = answer
            .labels
            .iter()
            .filter_map(|label| field.values.iter().find(|(shown, _)| shown == label))
            .map(|(_, value)| Value::String(value.clone()))
            .collect();
        let typed = answer.text.trim();
        let typed = field.other.as_ref().filter(|_| !typed.is_empty()).map(|other| (other, typed));
        if field.multiple {
            if !chosen.is_empty() {
                content.insert(field.id.clone(), Value::Array(chosen));
            }
        } else if typed.is_none() {
            if let Some(value) = chosen.into_iter().next() {
                content.insert(field.id.clone(), value);
            }
        }
        if let Some((other, typed)) = typed {
            content.insert(other.clone(), Value::String(typed.to_string()));
        }
    }
    json!({ "action": "accept", "content": content })
}

/// N of a key `qN`.
fn number(key: &str) -> Option<u64> {
    let digits = key.strip_prefix('q')?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// T3 Code's `isOtherField`: `{ type: "string", title: "Other" }`.
fn is_other_field(property: &Value) -> bool {
    property["type"] == "string" && property["title"] == "Other"
}

/// Trimmed text, when there is some.
fn text(value: &Value) -> Option<String> {
    value.as_str().map(str::trim).filter(|text| !text.is_empty()).map(str::to_string)
}

struct Choice {
    label: String,
    description: Option<String>,
    value: String,
}

/// A choice field (`string` with `oneOf` or `enum`) or a field of several
/// choices (`array` whose items list them in `enum` or `anyOf`), read as
/// T3 Code's `parseField` reads them; `true` for several. `None`: any
/// other field.
fn choice(property: &Value) -> Option<(Vec<Choice>, bool)> {
    match property["type"].as_str()? {
        "string" => {
            let options = match &property["oneOf"] {
                Value::Array(entries) => titled(entries)?,
                _ => plain(property["enum"].as_array()?)?,
            };
            Some((options, false))
        }
        "array" => {
            let items = &property["items"];
            let options = match items["type"].as_str() {
                Some("string") => plain(items["enum"].as_array()?)?,
                None if items.is_object() => titled(items["anyOf"].as_array()?)?,
                _ => return None,
            };
            // Empty-only questions carry no choice worth asking.
            let min = property["minItems"].as_u64().unwrap_or(0);
            let max = property["maxItems"].as_u64().unwrap_or(u64::MAX);
            if max == 0 || min > max || min > options.len() as u64 {
                return None;
            }
            Some((options, true))
        }
        _ => None,
    }
}

/// `{ const, title, description }` entries (T3 Code's `titledOption`):
/// the title is the label, else the value.
fn titled(entries: &[Value]) -> Option<Vec<Choice>> {
    if entries.is_empty() {
        return None;
    }
    entries
        .iter()
        .map(|entry| {
            let value = entry["const"].as_str()?;
            let label = text(&entry["title"])
                .or_else(|| text(&entry["const"]))
                .unwrap_or_else(|| Value::String(value.into()).to_string());
            Some(Choice { label, description: text(&entry["description"]), value: value.to_string() })
        })
        .collect()
}

/// Plain values (T3 Code's `enumOptions`): each its own label, trimmed;
/// one that is empty or the same as another once trimmed is shown quoted,
/// and all are, should a quoted one meet a plain one.
fn plain(entries: &[Value]) -> Option<Vec<Choice>> {
    if entries.is_empty() {
        return None;
    }
    let values: Vec<&str> = entries.iter().map(Value::as_str).collect::<Option<_>>()?;
    let quoted = |value: &str| Value::String(value.into()).to_string();
    let count = |plain: &str| values.iter().filter(|other| other.trim() == plain).count();
    let mut labels: Vec<String> = values
        .iter()
        .map(|value| {
            let plain = value.trim();
            if !plain.is_empty() && count(plain) == 1 {
                plain.to_string()
            } else {
                quoted(value)
            }
        })
        .collect();
    let mut unique = labels.clone();
    unique.sort();
    unique.dedup();
    if unique.len() != labels.len() {
        labels = values.iter().map(|value| quoted(value)).collect();
    }
    Some(
        labels
            .into_iter()
            .zip(values)
            .map(|(label, value)| Choice { label, description: None, value: value.to_string() })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The form T3 Code's own test calls Antigravity's `ask_question` form
    /// (`AntigravityProtocol.test.ts` 341-377): a single choice, several
    /// choices and a single choice numbered past nine, each with "Other".
    fn ask_question() -> Value {
        let other = json!({ "type": "string", "title": "Other", "description": "Optional free-form answer" });
        json!({ "sessionId": "session-1", "mode": "form", "message": "The agent has 3 questions.",
                "requestedSchema": { "type": "object", "properties": {
                    "q1": { "type": "string", "title": "Which deploy target should we use?",
                            "oneOf": [{ "const": "1", "title": "staging" }, { "const": "2", "title": "production" }] },
                    "q1_other": other,
                    "q10": { "type": "string", "title": "Ship it?", "oneOf": [{ "const": "1", "title": "Yes" }] },
                    "q10_other": other,
                    "q2": { "type": "array", "title": "Which verification stages should run automatically?",
                            "items": { "anyOf": [{ "const": "1", "title": "Type checking" },
                                                 { "const": "2", "title": "Unit tests" },
                                                 { "const": "3", "title": "Fuzzing" }] } },
                    "q2_other": other
                } } })
    }

    fn answer_of(id: &str, labels: &[&str], text: &str) -> QuestionAnswer {
        QuestionAnswer {
            id: id.into(),
            labels: labels.iter().map(|label| label.to_string()).collect(),
            text: text.into(),
        }
    }

    #[test]
    fn antigravitys_form_is_asked_in_numeric_order_with_the_title_as_the_question() {
        let (questions, _) = read(&ask_question()).unwrap();
        assert_eq!(
            serde_json::to_value(&questions).unwrap(),
            json!([
                { "id": "q1", "header": "Question 1", "question": "Which deploy target should we use?",
                  "options": [{ "label": "staging" }, { "label": "production" }],
                  "multiple": false, "other": true },
                { "id": "q2", "header": "Question 2",
                  "question": "Which verification stages should run automatically?",
                  "options": [{ "label": "Type checking" }, { "label": "Unit tests" }, { "label": "Fuzzing" }],
                  "multiple": true, "other": true },
                { "id": "q10", "header": "Question 3", "question": "Ship it?",
                  "options": [{ "label": "Yes" }], "multiple": false, "other": true }
            ])
        );
    }

    #[test]
    fn antigravitys_form_is_answered_as_t3_code_fills_it() {
        let (_, form) = read(&ask_question()).unwrap();
        // T3 Code's own expectations (`AntigravityProtocol.test.ts` 396-409).
        let chosen = [
            answer_of("q1", &["production"], ""),
            answer_of("q2", &["Type checking", "Fuzzing"], ""),
            answer_of("q10", &["Yes"], ""),
        ];
        assert_eq!(
            answer(&form, &chosen, false),
            json!({ "action": "accept", "content": { "q1": "2", "q2": ["1", "3"], "q10": "1" } })
        );
        let typed = [
            answer_of("q1", &[], " Use canary "),
            answer_of("q2", &[], "Only integration checks"),
            answer_of("q10", &["Yes"], ""),
        ];
        assert_eq!(
            answer(&form, &typed, false),
            json!({ "action": "accept",
                    "content": { "q1_other": "Use canary", "q2_other": "Only integration checks", "q10": "1" } })
        );
        let both = [answer_of("q2", &["Type checking", "Fuzzing"], "and a smoke run")];
        assert_eq!(
            answer(&form, &both, false),
            json!({ "action": "accept", "content": { "q2": ["1", "3"], "q2_other": "and a smoke run" } })
        );
        assert_eq!(answer(&form, &chosen, true), json!({ "action": "cancel" }));
    }

    #[test]
    fn plain_values_are_their_own_labels_and_a_form_without_other_takes_no_typing() {
        let form = json!({ "mode": "form", "message": "One question.", "requestedSchema": { "properties": {
            "q0": { "type": "string", "title": "Pick", "description": "Which one?", "enum": [" a ", "b", "b "] },
            "q1": { "type": "array", "items": { "type": "string", "enum": ["x", "y"] }, "minItems": 1 }
        } } });
        let (questions, filled) = read(&form).unwrap();
        let shape: Vec<(String, String, String, Vec<String>, bool, bool)> = questions
            .iter()
            .map(|question| {
                (
                    question.id.clone(),
                    question.header.clone(),
                    question.question.clone(),
                    question.options.iter().map(|option| option.label.clone()).collect(),
                    question.multiple,
                    question.other,
                )
            })
            .collect();
        assert_eq!(
            shape,
            [
                (
                    "q0".into(),
                    "Pick".into(),
                    "Which one?".into(),
                    vec!["a".into(), "\"b\"".into(), "\"b \"".into()],
                    false,
                    false
                ),
                (
                    "q1".into(),
                    "Question 2".into(),
                    "One question.".into(),
                    vec!["x".into(), "y".into()],
                    true,
                    false
                ),
            ]
        );
        let answers = [answer_of("q0", &["a"], ""), answer_of("q1", &["y"], "")];
        assert_eq!(
            answer(&filled, &answers, false),
            json!({ "action": "accept", "content": { "q0": " a ", "q1": ["y"] } })
        );
    }

    #[test]
    fn a_url_and_every_other_form_are_not_shown() {
        let url = json!({ "mode": "url", "url": "https://example.test/sign-in", "elicitationId": "e1",
                          "message": "Sign in." });
        assert!(read(&url).is_none());
        let form = |properties: Value| {
            json!({ "mode": "form", "message": "m",
                                               "requestedSchema": { "type": "object", "properties": properties } })
        };
        for foreign in [
            // A form of another program: named fields.
            json!({ "token": { "type": "string", "title": "API token" } }),
            // A text field of its own, a yes or no, a number.
            json!({ "q1": { "type": "string", "title": "Name?" } }),
            json!({ "q1": { "type": "boolean", "title": "Sure?" } }),
            json!({ "q1": { "type": "number", "title": "How many?" } }),
            // An "Other" with no question, or one that is not text.
            json!({ "q1_other": { "type": "string", "title": "Other" } }),
            json!({ "q1": { "type": "string", "title": "A?", "enum": ["a"] },
                    "q1_other": { "type": "number", "title": "Other" } }),
            // No fields; several choices of which none can be taken.
            json!({}),
            json!({ "q1": { "type": "array", "items": { "type": "string", "enum": ["a"] }, "maxItems": 0 } }),
        ] {
            assert!(read(&form(foreign.clone())).is_none(), "{foreign}");
        }
        assert!(read(&json!({ "message": "no mode", "requestedSchema": { "properties": {
            "q1": { "type": "string", "title": "A?", "enum": ["a"] } } } }))
        .is_none());
        assert_eq!(declined(), json!({ "action": "decline" }));
        assert_eq!(capability(), json!({ "form": {} }));
    }
}
