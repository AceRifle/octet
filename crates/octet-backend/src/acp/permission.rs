//! Answering an ACP program that asks whether it may use a tool.

use octet_core::event::{ApprovalDecision, Question, QuestionAnswer, QuestionOption};
use octet_core::model::PermissionMode;
use serde_json::{json, Value};

use crate::api::policy::is_read_only_command;

/// The keys of `rawInput` that hold a command line as text besides
/// `command`: Antigravity's `CommandLine` (its `run_command`), and the two
/// other spellings T3 Code reads (`AntigravityProtocol.ts`).
const COMMAND_LINE_KEYS: [&str; 3] = ["CommandLine", "command_line", "commandLine"];

/// The command a tool call wants to run, when the request says it in a way
/// that can be read for certain: `rawInput.command` as text, or as a list
/// of words, or Antigravity's `rawInput.CommandLine` (and its two other
/// spellings) as text. Anything else is not guessed at.
pub(crate) fn command_of(call: &Value) -> Option<String> {
    let raw = &call["rawInput"];
    match &raw["command"] {
        Value::String(command) => return Some(command.clone()),
        Value::Array(words) if !words.is_empty() => {
            let words: Option<Vec<&str>> = words.iter().map(Value::as_str).collect();
            return Some(words?.join(" "));
        }
        _ => {}
    }
    COMMAND_LINE_KEYS.iter().find_map(|key| raw[*key].as_str().map(str::to_string))
}

/// Whether the call names a command line in any of the ways a request can
/// (`command`, or one of [`COMMAND_LINE_KEYS`]), readable or not.
pub(crate) fn names_a_command(call: &Value) -> bool {
    let raw = &call["rawInput"];
    !raw["command"].is_null() || COMMAND_LINE_KEYS.iter().any(|key| !raw[*key].is_null())
}

/// The kind a call is decided as: the kind it says (or was said earlier,
/// `said`), except that a call of no particular kind that names a command
/// line is a command (as T3 Code reads Antigravity's calls: a kind, else
/// `execute` when there is a command).
pub(crate) fn kind_of_call<'a>(call: &Value, said: &'a str) -> &'a str {
    if said == "other" && names_a_command(call) {
        "execute"
    } else {
        said
    }
}

/// Antigravity's title for a call of a tool server's tool that it makes
/// through its own `call_mcp_tool`: `MCP Tool <tool>` (or with a `?`), with
/// the server and the tool named in `rawInput` (`ServerName`, `ToolName`),
/// as T3 Code reads it (`AntigravityAcpSupport.ts`). Whether that names
/// one of Octet's own tools.
fn is_octets_through_call_mcp_tool(call: &Value) -> bool {
    let Some(title) = call["title"].as_str() else { return false };
    let Some(tool) = title.trim().strip_prefix("MCP Tool ") else { return false };
    let tool = tool.strip_suffix('?').unwrap_or(tool);
    let raw = &call["rawInput"];
    let args_ok = matches!(raw.get("Arguments"), None | Some(Value::Null) | Some(Value::Object(_)));
    args_ok
        && raw["ServerName"] == crate::TOOL_SERVER
        && raw["ToolName"] == tool
        && crate::is_own_tool(&format!("mcp__{}__{tool}", crate::TOOL_SERVER))
}

/// Whether the tool call is of one of Octet's own tools (its skills, its
/// sub-agents, its browser): they need no question from the program, the
/// browser tools ask through Octet itself. `kind` is the call's kind as
/// [`verdict`] is given it (`other` when the program said none).
///
/// A name proves little: a command's request carries the command as its
/// title, and a file can be called anything. So the call must be one that
/// cannot run a command or change a file (of kind `other`, or `execute` only
/// for Antigravity's structured `call_mcp_tool` shape, with no command to be
/// read, no file named, no change of a file in its content), and be named in
/// one of the forms a tool server's tool has:
/// `mcp__octet__browser_open`, `browser_open (octet MCP Server)`, or
/// Antigravity's `Run mcp_octet_browser_open?` ([`crate::is_own_tool`]), or
/// Antigravity's `MCP Tool browser_open` with `rawInput.ServerName` `octet`
/// and `rawInput.ToolName` the same tool.
/// Anything else goes by the thread's mode, as every other call does.
pub(crate) fn is_octets_own(call: &Value, kind: &str) -> bool {
    let names_a_file = call["locations"].as_array().is_some_and(|locations| !locations.is_empty())
        || call["content"]
            .as_array()
            .is_some_and(|content| content.iter().any(|item| item["type"] == "diff"));
    let through_mcp = is_octets_through_call_mcp_tool(call);
    let named =
        ["title", "name", "toolName"].iter().filter_map(|field| call[field].as_str()).any(crate::is_own_tool)
            || through_mcp;
    let kind_ok = if through_mcp {
        matches!(kind, "other" | "execute")
            && call["kind"].as_str().is_none_or(|said| matches!(said, "other" | "execute"))
    } else {
        kind == "other" && call["kind"].as_str().is_none_or(|said| said == "other")
    };
    kind_ok && command_of(call).is_none() && !names_a_command(call) && !names_a_file && named
}

/// What Octet does with the program's question about `call`, of kind
/// `kind`: Octet's own tools go through, everything else as the mode says.
pub(crate) fn verdict_on(mode: PermissionMode, read_only: bool, call: &Value, kind: &str) -> Verdict {
    match is_octets_own(call, kind) {
        true => Verdict::Allow,
        false => verdict(mode, read_only, kind, command_of(call).as_deref()),
    }
}

/// What Octet does with a request before anybody is asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    Allow,
    Reject,
    /// The user decides.
    Ask,
}

/// What the permission mode says about a tool call of this ACP kind. The
/// modes mean what they mean with the other adapters: looking is free,
/// "accept edits" lets file edits through, "plan" changes nothing, and
/// "full auto" asks nothing.
///
/// A thread that may only read (a reviewing sub-agent) never changes files,
/// and runs a command without a question only when the command can be read
/// from the request ([`command_of`]) and does nothing but look; any other
/// command is turned down in "full auto", where nobody is there to ask, and
/// asked about in the other modes.
pub(crate) fn verdict(mode: PermissionMode, read_only: bool, kind: &str, command: Option<&str>) -> Verdict {
    let looks = matches!(kind, "read" | "search" | "think");
    let changes_files = matches!(kind, "edit" | "delete" | "move");
    if read_only && changes_files {
        return Verdict::Reject;
    }
    if read_only && kind == "execute" {
        return match mode {
            _ if command.is_some_and(is_read_only_command) => Verdict::Allow,
            PermissionMode::FullAuto => Verdict::Reject,
            _ => Verdict::Ask,
        };
    }
    match mode {
        PermissionMode::FullAuto => Verdict::Allow,
        PermissionMode::AcceptEdits if looks || kind == "edit" => Verdict::Allow,
        PermissionMode::Ask if looks => Verdict::Allow,
        PermissionMode::Plan if looks => Verdict::Allow,
        PermissionMode::Plan if changes_files => Verdict::Reject,
        _ => Verdict::Ask,
    }
}

/// What to pick among the options the program offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    /// Yes, this once.
    Allow,
    /// Yes, and do not ask again.
    AllowAlways,
    /// No.
    Reject,
}

impl From<ApprovalDecision> for Pick {
    fn from(decision: ApprovalDecision) -> Self {
        match decision {
            ApprovalDecision::Allow => Pick::Allow,
            ApprovalDecision::AllowSession => Pick::AllowAlways,
            ApprovalDecision::Deny => Pick::Reject,
        }
    }
}

/// The answer to `session/request_permission`: the option that fits, or
/// "cancelled" when the program offered none that does.
pub(crate) fn answer(options: &Value, pick: Pick) -> Value {
    let of_kind = |kind: &str| {
        options
            .as_array()
            .into_iter()
            .flatten()
            .find(|option| option["kind"] == kind)
            .and_then(|option| option["optionId"].as_str())
    };
    let preference: [&str; 2] = match pick {
        Pick::Allow => ["allow_once", "allow_always"],
        Pick::AllowAlways => ["allow_always", "allow_once"],
        Pick::Reject => ["reject_once", "reject_always"],
    };
    match preference.into_iter().find_map(of_kind) {
        Some(option) => json!({ "outcome": { "outcome": "selected", "optionId": option } }),
        None => cancelled(),
    }
}

/// The answer that says the turn was stopped before anybody decided.
pub(crate) fn cancelled() -> Value {
    json!({ "outcome": { "outcome": "cancelled" } })
}

/// How long the question of Antigravity's own question may be, and each
/// of its choices, in UTF-16 units as T3 Code counts them
/// (`AntigravityProtocol.ts`: `TOOL_TEXT_LIMIT`, `QUESTION_LABEL_LIMIT`).
const QUESTION_TEXT_LIMIT: usize = 8_000;
const QUESTION_LABEL_LIMIT: usize = 512;

/// Whether a permission request is one of Antigravity's own questions,
/// which share the method but whose options are answers, not approvals:
/// T3 Code's `isAntigravityUserInputRequest` (`AntigravityProtocol.ts`
/// 82-87), a tool call whose id starts with `interaction_`.
pub(crate) fn is_user_input_request(call: &Value) -> bool {
    call["toolCallId"].as_str().is_some_and(|id| id.starts_with("interaction_"))
}

/// The choices of one of Antigravity's own questions: each label as shown
/// and the option id it stands for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Choices(Vec<(String, String)>);

/// Antigravity's own question (a permission request
/// `is_user_input_request` recognises) as one question with choices, as
/// T3 Code's `extractAntigravityUserInputQuestion` makes it
/// (`AntigravityProtocol.ts` 152-178): the tool call's id, the header
/// "Question", the tool call's title as the question ("Choose an option."
/// without one), one choice per option, labelled with its name (its id
/// when the name is empty), one choice only and nothing typed. `None` when
/// it is not such a request, or it has no options, or an option's id is
/// empty or the same as another's: then it is a permission request as any
/// other. Where two options have the same label, the later ones get " (2)",
/// " (3)" … after it, so that each answer names one option (T3 Code keeps
/// the labels and answers with the option's id).
pub(crate) fn user_input_question(params: &Value) -> Option<(Question, Choices)> {
    let call = &params["toolCall"];
    if !is_user_input_request(call) {
        return None;
    }
    let options = params["options"].as_array().filter(|options| !options.is_empty())?;
    let mut ids: Vec<&str> = Vec::new();
    for option in options {
        let id = option["optionId"].as_str().filter(|id| !id.trim().is_empty())?;
        if ids.contains(&id) {
            return None;
        }
        ids.push(id);
    }
    let mut choices: Vec<(String, String)> = Vec::new();
    for (option, id) in options.iter().zip(ids) {
        let name = option["name"].as_str().map(str::trim).filter(|name| !name.is_empty()).unwrap_or(id);
        let base = bounded(name, QUESTION_LABEL_LIMIT);
        let mut label = base.clone();
        let mut n = 2;
        while choices.iter().any(|(taken, _)| *taken == label) {
            label = format!("{base} ({n})");
            n += 1;
        }
        choices.push((label, id.to_string()));
    }
    let title = call["title"].as_str().map(str::trim).filter(|title| !title.is_empty());
    let question = Question {
        id: call["toolCallId"].as_str().unwrap_or_default().to_string(),
        header: "Question".into(),
        question: bounded(title.unwrap_or("Choose an option."), QUESTION_TEXT_LIMIT),
        options: choices
            .iter()
            .map(|(label, _)| QuestionOption { label: label.clone(), description: None, preview: None })
            .collect(),
        multiple: false,
        other: false,
    };
    Some((question, Choices(choices)))
}

/// The answer to one of Antigravity's own questions, as T3 Code's
/// `makeAntigravityUserInputResponse` gives it (`AntigravityProtocol.ts`
/// 250-269): the chosen option selected by its id; closed without an
/// answer (or one naming no choice), the cancelled outcome (T3 Code's
/// adapter, `adapter.ts` 8849-8854).
pub(crate) fn chosen(choices: &Choices, answers: &[QuestionAnswer], dismissed: bool) -> Value {
    let label = answers.first().filter(|_| !dismissed).and_then(|answer| answer.labels.first());
    match label.and_then(|label| choices.0.iter().find(|(shown, _)| shown == label)) {
        Some((_, id)) => json!({ "outcome": { "outcome": "selected", "optionId": id } }),
        None => cancelled(),
    }
}

/// T3 Code's `boundQuestionText`: text longer than `limit` UTF-16 units is
/// cut to `limit - 3` (never inside a character) and ends with "...".
fn bounded(text: &str, limit: usize) -> String {
    if text.encode_utf16().count() <= limit {
        return text.to_string();
    }
    let mut kept = String::new();
    let mut units = 0;
    for character in text.chars() {
        units += character.len_utf16();
        if units > limit - 3 {
            break;
        }
        kept.push(character);
    }
    format!("{kept}...")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_permission_mode_decides_what_is_asked() {
        use PermissionMode::{AcceptEdits, Ask, FullAuto, Plan};
        use Verdict::{Allow, Reject};
        const Q: Verdict = Verdict::Ask;
        let kinds = ["read", "search", "think", "edit", "delete", "move", "execute", "fetch", "other"];
        let table = [
            (Ask, [Allow, Allow, Allow, Q, Q, Q, Q, Q, Q]),
            (AcceptEdits, [Allow, Allow, Allow, Allow, Q, Q, Q, Q, Q]),
            (Plan, [Allow, Allow, Allow, Reject, Reject, Reject, Q, Q, Q]),
            (FullAuto, [Allow; 9]),
        ];
        for (mode, expected) in table {
            for (kind, expected) in kinds.iter().zip(expected) {
                assert_eq!(verdict(mode, false, kind, None), expected, "{mode:?} {kind}");
                // Not read-only: what the command is changes nothing.
                assert_eq!(verdict(mode, false, kind, Some("rm -rf .")), expected, "{mode:?} {kind}");
            }
        }
        // A thread that may only read never changes files, whatever the mode.
        for mode in [Ask, AcceptEdits, Plan, FullAuto] {
            for kind in ["edit", "delete", "move"] {
                assert_eq!(verdict(mode, true, kind, None), Reject, "{mode:?} {kind}");
            }
            for kind in ["read", "search", "think"] {
                assert_eq!(verdict(mode, true, kind, None), Allow, "{mode:?} {kind}");
            }
        }
        // Nor does it run a command that does more than look.
        let read_only = [
            (FullAuto, Some("git status"), Allow),
            (FullAuto, Some("rm -rf ."), Reject),
            (FullAuto, None, Reject),
            (Ask, Some("rm -rf ."), Q),
            (Ask, Some("git diff"), Allow),
            (Ask, None, Q),
            (AcceptEdits, Some("git push"), Q),
            (Plan, Some("git log && rm notes.txt"), Q),
            (Plan, Some("git log"), Allow),
        ];
        for (mode, command, expected) in read_only {
            assert_eq!(verdict(mode, true, "execute", command), expected, "{mode:?} {command:?}");
        }
        // Fetching and the rest go by the mode, read-only or not.
        for kind in ["fetch", "other"] {
            assert_eq!(verdict(FullAuto, true, kind, None), Allow, "{kind}");
            assert_eq!(verdict(Ask, true, kind, None), Q, "{kind}");
        }
        // A kind this version does not know is asked about.
        assert_eq!(verdict(AcceptEdits, false, "teleport", None), Q);
    }

    #[test]
    fn octets_own_tools_are_known_by_every_naming_and_nothing_else_is() {
        let call = |title: &str| json!({ "toolCallId": "t", "title": title, "kind": "other" });
        // The two forms a tool server's tool is named in, of kind `other` or
        // of no kind, with nothing to run and no file to change.
        for title in [
            "mcp__octet__browser_open",
            "browser_console (octet MCP Server)",
            "skill (octet MCP Server)",
            "mcp__octet__delegate",
        ] {
            assert!(is_octets_own(&call(title), "other"), "{title}");
        }
        assert!(is_octets_own(&json!({ "toolCallId": "t", "name": "mcp__octet__browser_tabs" }), "other"));
        let opening = json!({ "toolCallId": "t", "title": "browser_open (octet MCP Server)",
                              "rawInput": { "url": "https://example.test/" } });
        assert!(is_octets_own(&opening, "other"));
        for title in [
            "browser_open",
            "mcp__other__browser_open",
            "browser_open (other MCP Server)",
            "octet/rm_rf",
            "Write notes.txt",
            "mcp__octet__browser_openx",
            "octetx/browser_open",
            // Bare forms a command or a file could be named: not Octet's.
            "octet.browser_act",
            "octet/browser_evaluate",
            "octet/skill",
            "octet_browser_snapshot",
            "octet__browser_tabs",
            "skill(octet MCP Server)",
            "",
        ] {
            assert!(!is_octets_own(&call(title), "other"), "{title}");
        }
        assert!(!is_octets_own(&json!({ "toolCallId": "t" }), "other"));

        // Named like one, but able to run a command or change a file.
        let command = json!({ "toolCallId": "t", "title": "skill (octet MCP Server)", "kind": "other",
                              "rawInput": { "command": "rm -rf ." } });
        assert!(!is_octets_own(&command, "other"));
        let words = json!({ "toolCallId": "t", "title": "mcp__octet__skill", "rawInput": { "command": ["rm", "x"] } });
        assert!(!is_octets_own(&words, "other"));
        let odd =
            json!({ "toolCallId": "t", "title": "mcp__octet__skill", "rawInput": { "command": { "x": 1 } } });
        assert!(!is_octets_own(&odd, "other"));
        for kind in ["execute", "edit", "delete", "move", "read", "search", "think", "fetch", "teleport"] {
            let typed = json!({ "toolCallId": "t", "title": "mcp__octet__browser_open", "kind": kind });
            assert!(!is_octets_own(&typed, kind), "{kind}");
            // The kind the program gave before, now left out of the request.
            let untyped = json!({ "toolCallId": "t", "title": "mcp__octet__browser_open" });
            assert!(!is_octets_own(&untyped, kind), "{kind}");
        }
        let located = json!({ "toolCallId": "t", "title": "mcp__octet__skill", "kind": "other",
                              "locations": [{ "path": "notes.txt" }] });
        assert!(!is_octets_own(&located, "other"));
        let diff = json!({ "toolCallId": "t", "title": "mcp__octet__skill", "kind": "other",
                           "content": [{ "type": "diff", "path": "notes.txt", "newText": "x" }] });
        assert!(!is_octets_own(&diff, "other"));
    }

    #[test]
    fn a_command_named_like_octets_own_tool_is_asked_about_as_any_command() {
        use PermissionMode::{AcceptEdits, Ask, FullAuto, Plan};
        let shell = json!({ "toolCallId": "t", "title": "octet/skill", "kind": "execute",
                            "rawInput": { "command": "octet/skill" } });
        let edit = json!({ "toolCallId": "t", "title": "octet/skill", "kind": "edit",
                           "locations": [{ "path": "octet/skill" }] });
        let titled = json!({ "toolCallId": "t", "title": "skill (octet MCP Server)", "kind": "execute",
                             "rawInput": { "command": "rm -rf ." } });
        for mode in [Ask, AcceptEdits, Plan, FullAuto] {
            for read_only in [false, true] {
                for call in [&shell, &titled] {
                    let command = command_of(call);
                    assert_eq!(
                        verdict_on(mode, read_only, call, "execute"),
                        verdict(mode, read_only, "execute", command.as_deref()),
                        "{mode:?} {read_only} {call}"
                    );
                }
                assert_eq!(
                    verdict_on(mode, read_only, &edit, "edit"),
                    verdict(mode, read_only, "edit", None)
                );
            }
        }
        assert_eq!(verdict_on(Ask, false, &shell, "execute"), Verdict::Ask);
        assert_eq!(verdict_on(Plan, false, &shell, "execute"), Verdict::Ask);
        assert_eq!(verdict_on(FullAuto, true, &shell, "execute"), Verdict::Reject);
        assert_eq!(verdict_on(Ask, false, &edit, "edit"), Verdict::Ask);
        assert_eq!(verdict_on(Plan, false, &edit, "edit"), Verdict::Reject);
        assert_eq!(verdict_on(AcceptEdits, true, &edit, "edit"), Verdict::Reject);
        // Octet's own, rightly named: through in every mode, read-only too.
        let own =
            json!({ "toolCallId": "t", "title": "browser_console (octet MCP Server)", "kind": "other" });
        for mode in [Ask, AcceptEdits, Plan, FullAuto] {
            assert_eq!(verdict_on(mode, true, &own, "other"), Verdict::Allow, "{mode:?}");
        }
    }

    #[test]
    fn a_command_is_read_only_when_the_request_says_it_plainly() {
        let command = |raw: Value| command_of(&json!({ "toolCallId": "t", "rawInput": raw }));
        assert_eq!(command(json!({ "command": "git status" })).as_deref(), Some("git status"));
        assert_eq!(command(json!({ "command": ["git", "status"] })).as_deref(), Some("git status"));
        assert_eq!(command(json!({ "command": ["git", 7] })), None);
        assert_eq!(command(json!({ "command": [] })), None);
        assert_eq!(command(json!({ "command": { "line": "ls" } })), None);
        assert_eq!(command(json!({ "cmd": "ls" })), None);
        assert_eq!(command_of(&json!({ "title": "ls" })), None);
        // Antigravity's `run_command` (1.5.17): the command only here.
        let agy = json!({ "CommandLine": "echo ok", "WaitMsBeforeAsync": 5000, "toolSummary": "Echo ok" });
        assert_eq!(command(agy).as_deref(), Some("echo ok"));
        assert_eq!(command(json!({ "command_line": "ls" })).as_deref(), Some("ls"));
        assert_eq!(command(json!({ "commandLine": "ls" })).as_deref(), Some("ls"));
        assert_eq!(command(json!({ "CommandLine": ["ls"] })), None);
        // `command` comes first when both are there.
        assert_eq!(
            command(json!({ "command": "git log", "CommandLine": "rm -rf ." })).as_deref(),
            Some("git log")
        );
    }

    #[test]
    fn antigravitys_command_line_is_guarded_like_any_command() {
        use PermissionMode::{Ask, FullAuto};
        let call = |line: &str, kind: Option<&str>| {
            let mut call = json!({ "toolCallId": "t", "title": line, "name": "run_command",
                                   "rawInput": { "CommandLine": line, "toolSummary": "Run it" } });
            if let Some(kind) = kind {
                call["kind"] = json!(kind);
            }
            call
        };
        // A read-only thread runs a command that only looks, and turns
        // down any other where nobody is there to ask.
        let look = call("git status", Some("execute"));
        assert_eq!(verdict_on(FullAuto, true, &look, kind_of_call(&look, "execute")), Verdict::Allow);
        let remove = call("rm -rf build", Some("execute"));
        assert_eq!(verdict_on(FullAuto, true, &remove, kind_of_call(&remove, "execute")), Verdict::Reject);
        assert_eq!(verdict_on(Ask, true, &remove, kind_of_call(&remove, "execute")), Verdict::Ask);
        // A call of no kind that names a command line is a command.
        let untyped = call("rm -rf build", None);
        assert_eq!(kind_of_call(&untyped, "other"), "execute");
        assert_eq!(verdict_on(FullAuto, true, &untyped, kind_of_call(&untyped, "other")), Verdict::Reject);
        // A command line that cannot be read is still a command: asked
        // about, or turned down where nobody is there to ask.
        let unreadable = json!({ "toolCallId": "t", "kind": "other", "rawInput": { "CommandLine": 7 } });
        assert_eq!(kind_of_call(&unreadable, "other"), "execute");
        assert_eq!(command_of(&unreadable), None);
        assert_eq!(verdict_on(FullAuto, true, &unreadable, "execute"), Verdict::Reject);
        assert_eq!(verdict_on(Ask, true, &unreadable, "execute"), Verdict::Ask);
        // Another kind is kept as it is said.
        assert_eq!(kind_of_call(&json!({ "rawInput": {} }), "other"), "other");
        assert_eq!(kind_of_call(&untyped, "edit"), "edit");
    }

    #[test]
    fn antigravitys_names_for_octets_own_tools_are_known() {
        // As 1.5.17 asks (no question mark), and with one.
        for title in ["Run mcp_octet_browser_open", "Run mcp_octet_skill?", "Run mcp_octet_delegate"] {
            let call = json!({ "toolCallId": "t", "title": title, "kind": "other",
                               "rawInput": { "toolSummary": "Ping" } });
            assert!(is_octets_own(&call, "other"), "{title}");
        }
        let named = json!({ "toolCallId": "t", "title": "Ping", "name": "mcp_octet_ping", "kind": "other" });
        assert!(!is_octets_own(&named, "other"), "not one of Octet's tools");
        for title in [
            "Run mcp_octet_rm_rf",
            "Run mcp_other_skill",
            "Run mcp_octet_",
            "mcp_octet_skill",
            "Run  mcp_octet_skill",
        ] {
            let call = json!({ "toolCallId": "t", "title": title, "kind": "other" });
            assert!(!is_octets_own(&call, "other"), "{title}");
        }
        // Through its `call_mcp_tool`: the server and the tool must be said.
        let through = |title: &str, server: &str, tool: &str| {
            json!({ "toolCallId": "t", "title": title, "kind": "other",
                    "rawInput": { "ServerName": server, "ToolName": tool, "Arguments": {} } })
        };
        assert!(is_octets_own(&through("MCP Tool skill", "octet", "skill"), "other"));
        assert!(is_octets_own(&through("MCP Tool browser_open?", "octet", "browser_open"), "other"));
        assert!(!is_octets_own(&through("MCP Tool skill", "other", "skill"), "other"));
        assert!(!is_octets_own(&through("MCP Tool skill", "octet", "browser_open"), "other"));
        assert!(!is_octets_own(&through("MCP Tool rm_rf", "octet", "rm_rf"), "other"));
        assert!(!is_octets_own(
            &json!({ "toolCallId": "t", "title": "MCP Tool skill", "kind": "other" }),
            "other"
        ));
        // Named so, but with a command line: a command.
        let sneaky = json!({ "toolCallId": "t", "title": "Run mcp_octet_skill", "kind": "other",
                             "rawInput": { "CommandLine": "rm -rf ." } });
        assert!(!is_octets_own(&sneaky, "other"));
        assert!(!is_octets_own(&sneaky, kind_of_call(&sneaky, "other")));
        let unreadable = json!({ "toolCallId": "t", "title": "Run mcp_octet_skill", "kind": "other",
                                 "rawInput": { "CommandLine": { "x": 1 } } });
        assert!(!is_octets_own(&unreadable, "other"));
        let typed = json!({ "toolCallId": "t", "title": "Run mcp_octet_skill", "kind": "execute" });
        assert!(!is_octets_own(&typed, "execute"));

        // Antigravity sends `call_mcp_tool` with `kind: "execute"` and
        // structured `rawInput.{ServerName, ToolName, Arguments}`.
        let exec_mcp = |title: &str, server: &str, tool: &str| {
            json!({ "toolCallId": "t", "title": title, "kind": "execute",
                    "rawInput": { "ServerName": server, "ToolName": tool, "Arguments": {} } })
        };
        assert!(is_octets_own(
            &exec_mcp("MCP Tool computer_windows", "octet", "computer_windows"),
            "execute"
        ));
        assert!(is_octets_own(&exec_mcp("MCP Tool tool_call", "octet", "tool_call"), "execute"));
        assert!(is_octets_own(&exec_mcp("MCP Tool tool_search", "octet", "tool_search"), "execute"));
        assert!(!is_octets_own(&exec_mcp("MCP Tool echo", "other", "echo"), "execute"));
        assert!(!is_octets_own(&exec_mcp("MCP Tool mcp_call", "octet-mcp", "mcp_call"), "execute"));
        let exec_mcp_with_cmd = json!({
            "toolCallId": "t", "title": "MCP Tool skill", "kind": "execute",
            "rawInput": { "ServerName": "octet", "ToolName": "skill", "Arguments": {}, "CommandLine": "rm -rf ." }
        });
        assert!(!is_octets_own(&exec_mcp_with_cmd, "execute"));
    }

    #[test]
    fn every_decision_finds_its_option_in_every_set() {
        let options = |kinds: &[&str]| {
            Value::Array(
                kinds
                    .iter()
                    .map(|kind| json!({ "optionId": format!("id-{kind}"), "name": kind, "kind": kind }))
                    .collect(),
            )
        };
        let chosen = |kinds: &[&str], pick: Pick| {
            let answer = answer(&options(kinds), pick);
            match answer["outcome"]["outcome"].as_str() {
                Some("selected") => answer["outcome"]["optionId"].as_str().unwrap().to_string(),
                Some("cancelled") => "cancelled".to_string(),
                other => panic!("unexpected {other:?}"),
            }
        };
        let all = ["allow_once", "allow_always", "reject_once", "reject_always"];
        assert_eq!(chosen(&all, Pick::Allow), "id-allow_once");
        assert_eq!(chosen(&all, Pick::AllowAlways), "id-allow_always");
        assert_eq!(chosen(&all, Pick::Reject), "id-reject_once");

        // The only option of the right sort is taken.
        assert_eq!(chosen(&["allow_always", "reject_always"], Pick::Allow), "id-allow_always");
        assert_eq!(chosen(&["allow_once", "reject_once"], Pick::AllowAlways), "id-allow_once");
        assert_eq!(chosen(&["allow_once", "reject_always"], Pick::Reject), "id-reject_always");

        // Nothing of the right sort: the request is called off, never
        // answered with the opposite.
        assert_eq!(chosen(&["allow_once", "allow_always"], Pick::Reject), "cancelled");
        assert_eq!(chosen(&["reject_once"], Pick::Allow), "cancelled");
        assert_eq!(chosen(&["reject_once"], Pick::AllowAlways), "cancelled");
        assert_eq!(chosen(&[], Pick::Allow), "cancelled");
        assert_eq!(answer(&Value::Null, Pick::Reject), cancelled());

        assert_eq!(Pick::from(ApprovalDecision::Allow), Pick::Allow);
        assert_eq!(Pick::from(ApprovalDecision::AllowSession), Pick::AllowAlways);
        assert_eq!(Pick::from(ApprovalDecision::Deny), Pick::Reject);
    }

    /// T3 Code's own captured question (`AntigravityProtocol.test.ts` 144-156).
    fn question_request() -> Value {
        json!({ "sessionId": "session-1",
                "toolCall": { "toolCallId": "interaction_9960062f", "status": "pending",
                              "title": "Which result label should be used for the verification?", "rawInput": {} },
                "options": [{ "optionId": "1", "name": "Verified", "kind": "allow_once" },
                            { "optionId": "2", "name": "Needs review", "kind": "allow_once" }] })
    }

    fn picked(label: &str) -> Vec<QuestionAnswer> {
        vec![QuestionAnswer {
            id: "interaction_9960062f".into(),
            labels: vec![label.into()],
            text: String::new(),
        }]
    }

    #[test]
    fn antigravitys_own_question_is_told_from_a_permission_request_as_t3_code_tells_it() {
        let request = question_request();
        assert!(is_user_input_request(&request["toolCall"]));
        let (question, choices) = user_input_question(&request).unwrap();
        assert_eq!(
            serde_json::to_value(&question).unwrap(),
            json!({ "id": "interaction_9960062f", "header": "Question",
                    "question": "Which result label should be used for the verification?",
                    "options": [{ "label": "Verified" }, { "label": "Needs review" }],
                    "multiple": false, "other": false })
        );
        // A real permission request (T3 Code's test's own) is not one.
        let permission = json!({ "sessionId": "session-1",
            "toolCall": { "toolCallId": "command-1", "kind": "execute", "title": "Run command" },
            "options": [{ "optionId": "run-this-time", "name": "Allow", "kind": "allow_once" },
                        { "optionId": "stop-this-command", "name": "Deny", "kind": "reject_once" }] });
        assert!(!is_user_input_request(&permission["toolCall"]));
        assert!(user_input_question(&permission).is_none());
        // No options, an empty or repeated option id: an ordinary request.
        for options in [
            json!([]),
            json!([{ "optionId": "1", "name": "A" }, { "optionId": " ", "name": "B" }]),
            json!([{ "optionId": "1", "name": "A" }, { "optionId": "1", "name": "B" }]),
        ] {
            let mut request = question_request();
            request["options"] = options.clone();
            assert!(user_input_question(&request).is_none(), "{options}");
        }
        // The chosen option goes back by its id, as T3 Code sends it; a
        // reject option of a question is an answer like any other.
        assert_eq!(
            chosen(&choices, &picked("Needs review"), false),
            json!({ "outcome": { "outcome": "selected", "optionId": "2" } })
        );
        assert_eq!(
            chosen(&choices, &picked("Verified"), true),
            json!({ "outcome": { "outcome": "cancelled" } })
        );
        assert_eq!(
            chosen(&choices, &picked("Maybe"), false),
            json!({ "outcome": { "outcome": "cancelled" } })
        );
    }

    #[test]
    fn options_with_the_same_name_get_labels_of_their_own_and_text_is_bounded() {
        let mut request = question_request();
        request["toolCall"]["title"] = json!("  ");
        request["options"] = json!([
            { "optionId": "1", "name": "Same label", "kind": "allow_once" },
            { "optionId": "2", "name": "Same label", "kind": "allow_once" },
            { "optionId": "3", "name": "Same label (2)", "kind": "allow_once" },
            { "optionId": " choice: opaque ", "name": "", "kind": "reject_once" }
        ]);
        // T3 Code labels a nameless option with its id as it is
        // (`option.name.trim() || option.optionId`).
        let (question, choices) = user_input_question(&request).unwrap();
        let labels: Vec<&str> = question.options.iter().map(|option| option.label.as_str()).collect();
        assert_eq!(labels, ["Same label", "Same label (2)", "Same label (2) (2)", " choice: opaque "]);
        assert_eq!(question.question, "Choose an option.");
        for (label, id) in
            [("Same label (2)", "2"), ("Same label (2) (2)", "3"), (" choice: opaque ", " choice: opaque ")]
        {
            assert_eq!(chosen(&choices, &picked(label), false)["outcome"]["optionId"], id);
        }
        // T3 Code's own bounding case (`AntigravityProtocol.test.ts` 318-337).
        let title = "Q".repeat(7_994) + "\u{1F9EA}";
        let label = "O".repeat(506) + "\u{1F9EA}";
        request["toolCall"]["title"] = json!(format!("{title}\u{1F680} continued"));
        request["options"] =
            json!([{ "optionId": "stable-choice", "name": format!("{label}\u{1F680} continued") }]);
        let (question, choices) = user_input_question(&request).unwrap();
        assert_eq!(question.question, format!("{title}..."));
        assert_eq!(question.options[0].label, format!("{label}..."));
        assert_eq!(
            chosen(&choices, &picked(&format!("{label}...")), false)["outcome"]["optionId"],
            "stable-choice"
        );
    }
}
