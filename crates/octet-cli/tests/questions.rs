//! The AI's questions with choices, end to end: the engine, the thread's
//! runner, Octet's tool server and the stand-in AI. Octet's own tool `ask`
//! (`[ask <json>]`), Claude Code's own `AskUserQuestion`
//! (`[claude-ask <json>]`, through `can_use_tool`), Codex's own
//! `item/tool/requestUserInput` (`[codex-ask <json>]`), Antigravity's
//! form (`elicitation/create`, `[agy-ask]`) and Antigravity's question in a
//! permission request (`[agy-choose]`) all become a `question_request` the
//! person answers with `Request::Answer`.

mod common;

use common::*;
use octet_core::event::{Event, EventKind, Question, QuestionAnswer};
use octet_core::model::{PermissionMode, Target, ThreadStatus};
use serde_json::{json, Value};

const DISMISSED: &str = "The person gave no answer. Go on by your own judgement.";

/// One question with two choices, as the AI gives it to `ask`.
fn database() -> Value {
    json!({ "questions": [{ "header": "Database", "question": "Which database?",
                            "options": [{ "label": "SQLite", "description": "One file." },
                                        { "label": "Postgres" }] }] })
}

fn ask_cue(input: &Value) -> String {
    format!("[ask {input}]")
}

fn answer_of(id: &str, labels: &[&str], text: &str) -> QuestionAnswer {
    QuestionAnswer {
        id: id.into(),
        labels: labels.iter().map(|label| label.to_string()).collect(),
        text: text.into(),
    }
}

/// The question the thread asks next: its id and questions.
async fn asked(h: &mut Harness, thread: &str) -> (String, Vec<Question>, Vec<Event>) {
    let events = h.until(thread, |kind| matches!(kind, EventKind::QuestionRequest { .. })).await;
    let Some(EventKind::QuestionRequest { id, questions }) = events.last().map(|event| event.kind.clone())
    else {
        unreachable!()
    };
    (id, questions, events)
}

/// The resolutions in `events`: (id, answers, dismissed).
fn resolved(events: &[Event]) -> Vec<(String, Vec<QuestionAnswer>, bool)> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::QuestionResolved { id, answers, dismissed } => {
                Some((id.clone(), answers.clone(), *dismissed))
            }
            _ => None,
        })
        .collect()
}

/// What the `ask` tool gave the AI, as the stand-in says it back.
fn ask_said(events: &[Event]) -> String {
    let said = answer(events);
    said.strip_prefix("ask said:\n")
        .unwrap_or_else(|| panic!("the ask tool did not answer: {said}"))
        .to_string()
}

/// The thread's question mark, as the thread list carries it.
async fn marked(h: &Harness, thread: &str) -> bool {
    h.snapshot(thread).await.meta.asks_question
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_waits_for_the_person_and_the_ai_goes_on_with_the_answer() {
    let mut h = Harness::start("q-one").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    assert!(!marked(&h, &thread).await);

    h.client.send(&thread, &ask_cue(&database())).await.unwrap();
    let (id, questions, _) = asked(&mut h, &thread).await;
    assert!(id.starts_with("q-"), "{id}");
    assert_eq!(
        serde_json::to_value(&questions).unwrap(),
        json!([{ "id": "q1", "header": "Database", "question": "Which database?",
                 "options": [{ "label": "SQLite", "description": "One file." }, { "label": "Postgres" }],
                 "multiple": false, "other": true }])
    );
    // The thread waits for the person, says so in the list, and the alert
    // names the question by its header.
    let waiting = h.wait_for(&thread, |snapshot| snapshot.meta.asks_question).await;
    assert_eq!(waiting.meta.status, ThreadStatus::WaitingApproval);
    assert!(
        h.alerts.iter().any(|(from, title, text)| from.as_deref() == Some(thread.as_str())
            && title.starts_with("Needs your answer: ")
            && text == "Database"),
        "{:?}",
        h.alerts
    );

    h.client.answer(&thread, &id, vec![answer_of("q1", &["SQLite"], "")], false).await.unwrap();
    let events = h.turn(&thread).await;
    assert_eq!(resolved(&events), [(id.clone(), vec![answer_of("q1", &["SQLite"], "")], false)]);
    let said: Value = serde_json::from_str(&ask_said(&events)).unwrap();
    assert_eq!(
        said,
        json!({ "answers": [{ "question": "Which database?", "chosen": ["SQLite"], "typed": "" }] })
    );
    assert_eq!(stop_reason(&events), octet_core::event::StopReason::Completed);
    let idle = h.wait_idle(&thread).await;
    assert!(!idle.meta.asks_question);

    // The first answer counts.
    let again = h.client.answer(&thread, &id, vec![answer_of("q1", &["Postgres"], "")], false).await;
    assert_eq!(again.unwrap_err().to_string(), "That question has already been answered or closed.");
    // The stored conversation tells a window opened later the same.
    let history = h.history(&thread).await;
    assert_eq!(resolved(&history).len(), 1);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn three_questions_take_several_choices_and_typed_answers() {
    let mut h = Harness::start("q-three").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    let input = json!({ "questions": [
        { "header": "Database", "question": "Which database?",
          "options": [{ "label": "SQLite" }, { "label": "Postgres" }] },
        { "question": "Which checks?", "multiple": true,
          "options": [{ "label": "Lint" }, { "label": "Tests" }, { "label": "Types" }] },
        { "question": "Anything else?" }
    ] });
    h.client.send(&thread, &ask_cue(&input)).await.unwrap();
    let (id, questions, _) = asked(&mut h, &thread).await;
    let shape: Vec<(String, usize, bool)> = questions
        .iter()
        .map(|question| (question.id.clone(), question.options.len(), question.multiple))
        .collect();
    assert_eq!(shape, [("q1".into(), 2, false), ("q2".into(), 3, true), ("q3".into(), 0, false)]);

    // A typed answer in place of a choice; several choices given out of
    // order come back in the options' order.
    let answers = vec![
        answer_of("q1", &[], " MySQL, if it must be "),
        answer_of("q2", &["Types", "Lint"], ""),
        answer_of("q3", &[], "Keep it small."),
    ];
    h.client.answer(&thread, &id, answers, false).await.unwrap();
    let events = h.turn(&thread).await;
    let kept = vec![
        answer_of("q1", &[], "MySQL, if it must be"),
        answer_of("q2", &["Lint", "Types"], ""),
        answer_of("q3", &[], "Keep it small."),
    ];
    assert_eq!(resolved(&events), [(id, kept, false)]);
    let said: Value = serde_json::from_str(&ask_said(&events)).unwrap();
    assert_eq!(
        said,
        json!({ "answers": [
            { "question": "Which database?", "chosen": [], "typed": "MySQL, if it must be" },
            { "question": "Which checks?", "chosen": ["Lint", "Types"], "typed": "" },
            { "question": "Anything else?", "chosen": [], "typed": "Keep it small." }
        ] })
    );
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_closed_question_tells_the_ai_to_go_on_by_its_own_judgement() {
    let mut h = Harness::start("q-closed").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    h.client.send(&thread, &ask_cue(&database())).await.unwrap();
    let (id, _, _) = asked(&mut h, &thread).await;
    // What comes with a ×, if anything, is not kept.
    h.client.answer(&thread, &id, vec![answer_of("q1", &["SQLite"], "")], true).await.unwrap();
    let events = h.turn(&thread).await;
    assert_eq!(resolved(&events), [(id, Vec::new(), true)]);
    assert_eq!(ask_said(&events), DISMISSED);
    assert!(!h.wait_idle(&thread).await.meta.asks_question);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn each_answer_that_does_not_fit_is_refused_with_its_sentence() {
    let mut h = Harness::start("q-refusals").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;

    // What the AI asks is checked first: a question that does not fit is
    // never shown, the AI is told why.
    for (input, sentence) in [
        (json!({ "questions": [] }), "Ask one to four questions at a time."),
        (
            json!({ "questions": [{ "question": "Which?", "options": [{ "label": "A" }, { "label": "A" }] }] }),
            "The options of a question must each have a different label.",
        ),
    ] {
        let events = h.ask(&thread, &ask_cue(&input)).await;
        assert_eq!(answer(&events), format!("ask failed:\n{sentence}"));
        assert_eq!(count(&events, |kind| matches!(kind, EventKind::QuestionRequest { .. })), 0);
    }

    let input = json!({ "questions": [
        { "header": "Database", "question": "Which database?", "options": [{ "label": "SQLite" }, { "label": "Postgres" }] },
        { "question": "Which checks?", "multiple": true, "options": [{ "label": "Lint" }, { "label": "Tests" }] }
    ] });
    h.client.send(&thread, &ask_cue(&input)).await.unwrap();
    let (id, _, _) = asked(&mut h, &thread).await;
    let second = answer_of("q2", &["Lint"], "");
    let with = |first: QuestionAnswer| vec![first, second.clone()];
    for (question_id, answers, sentence) in [
        (
            "q-not-asked",
            with(answer_of("q1", &["SQLite"], "")),
            "This thread has no such question waiting for an answer.",
        ),
        (id.as_str(), vec![answer_of("q7", &[], "x")], "The answer names a question that was not asked."),
        (
            id.as_str(),
            vec![answer_of("q1", &["SQLite"], ""), answer_of("q1", &["SQLite"], "")],
            "The answer names one question twice.",
        ),
        (
            id.as_str(),
            with(answer_of("q1", &["MySQL"], "")),
            "The answer chooses something that is not one of that question's choices.",
        ),
        (
            id.as_str(),
            with(answer_of("q1", &["SQLite", "Postgres"], "")),
            "That question takes only one choice.",
        ),
        (
            id.as_str(),
            with(answer_of("q1", &["SQLite"], "MySQL")),
            "That question takes one choice or a typed answer, not both.",
        ),
        (
            id.as_str(),
            with(answer_of("q1", &[], "  ")),
            "Every question needs an answer: a choice or some typed text.",
        ),
        (
            id.as_str(),
            vec![answer_of("q1", &["SQLite"], "")],
            "Every question needs an answer: a choice or some typed text.",
        ),
    ] {
        let refused = h.client.answer(&thread, question_id, answers, false).await.unwrap_err().to_string();
        assert_eq!(refused, sentence);
    }
    // None of that closed it: the right answer is still taken.
    assert!(marked(&h, &thread).await);
    h.client.answer(&thread, &id, with(answer_of("q1", &["Postgres"], "")), false).await.unwrap();
    let events = h.turn(&thread).await;
    assert_eq!(resolved(&events).len(), 1);
    assert!(ask_said(&events).contains("\"chosen\":[\"Postgres\"]"), "{}", answer(&events));

    // Without a turn, the tool says so (as the other own tools do).
    h.wait_idle(&thread).await;
    let refused = h.client.ask_tool(&thread, database()).await.unwrap_err().to_string();
    assert_eq!(refused, "The ask tool works only while this thread's AI is working.");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_open_when_the_turn_is_stopped_is_closed_without_an_answer() {
    let mut h = Harness::start("q-stopped").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    h.client.send(&thread, &ask_cue(&database())).await.unwrap();
    let (id, _, _) = asked(&mut h, &thread).await;
    h.client.interrupt(&thread).await.unwrap();
    let events = h.turn(&thread).await;
    assert_eq!(resolved(&events), [(id.clone(), Vec::new(), true)]);
    assert!(answer(&events).contains(DISMISSED), "{}", answer(&events));
    let idle = h.wait_idle(&thread).await;
    assert!(!idle.meta.asks_question);
    let late = h.client.answer(&thread, &id, vec![answer_of("q1", &["SQLite"], "")], false).await;
    assert_eq!(late.unwrap_err().to_string(), "That question has already been answered or closed.");

    // Claude Code's own question goes the same way, and Claude Code is
    // given T3 Code's deny for a cancelled question.
    h.client.send(&thread, &claude_cue()).await.unwrap();
    let (id, _, _) = asked(&mut h, &thread).await;
    h.client.interrupt(&thread).await.unwrap();
    let events = h.turn(&thread).await;
    assert_eq!(resolved(&events), [(id, Vec::new(), true)]);
    assert!(!h.wait_idle(&thread).await.meta.asks_question);
    let told = recorded(&h, |entry| entry["who"] == "claude-asked").await;
    assert_eq!(told["response"], json!({ "behavior": "deny", "message": "User cancelled tool execution." }));
    h.finish().await;
}

/// The first entry of the stand-in's record `wanted` accepts, once it is
/// there.
async fn recorded(h: &Harness, wanted: impl Fn(&Value) -> bool) -> Value {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        if let Some(entry) = h.fake_record().into_iter().find(&wanted) {
            return entry;
        }
        assert!(tokio::time::Instant::now() < deadline, "not in the record: {:?}", h.fake_record());
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    }
}

/// Claude Code's own `AskUserQuestion` input: two questions, the second
/// taking several choices.
fn claude_input() -> Value {
    json!({ "questions": [
        { "question": "Which database?", "header": "Database", "multiSelect": false,
          "options": [{ "label": "SQLite", "description": "One file." },
                      { "label": "Postgres", "description": "A server." }] },
        { "question": "Which checks?", "header": "Checks", "multiSelect": true,
          "options": [{ "label": "Lint", "description": "Style." },
                      { "label": "Tests", "description": "Behaviour." }] }
    ] })
}

fn claude_cue() -> String {
    format!("[claude-ask {}]", claude_input())
}

/// What the stand-in Claude Code was answered.
fn claude_was_answered(events: &[Event]) -> Value {
    let said = answer(events);
    let json = said.strip_prefix("Claude Code was answered: ").unwrap_or_else(|| panic!("{said}"));
    serde_json::from_str(json).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_codes_own_question_is_shown_and_answered_as_t3_code_answers_it() {
    let mut h = Harness::start("q-claude").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;

    h.client.send(&thread, &claude_cue()).await.unwrap();
    let (id, questions, before) = asked(&mut h, &thread).await;
    assert_eq!(id, "ask-1", "Claude Code's request id");
    assert_eq!(
        serde_json::to_value(&questions).unwrap(),
        json!([
            { "id": "q1", "header": "Database", "question": "Which database?",
              "options": [{ "label": "SQLite", "description": "One file." },
                          { "label": "Postgres", "description": "A server." }],
              "multiple": false, "other": true },
            { "id": "q2", "header": "Checks", "question": "Which checks?",
              "options": [{ "label": "Lint", "description": "Style." },
                          { "label": "Tests", "description": "Behaviour." }],
              "multiple": true, "other": true }
        ])
    );
    assert!(
        h.wait_for(&thread, |snapshot| snapshot.meta.asks_question).await.meta.status
            == ThreadStatus::WaitingApproval
    );
    assert!(h
        .alerts
        .iter()
        .any(|(_, title, text)| title.starts_with("Needs your answer: ") && text == "Database"));

    let answers = vec![answer_of("q1", &[], "MySQL"), answer_of("q2", &["Tests", "Lint"], "and a smoke run")];
    h.client.answer(&thread, &id, answers, false).await.unwrap();
    let events = h.turn(&thread).await;
    // T3 Code's answer: the questions as Claude Code gave them, and each
    // answer by its question's text, several joined with ", ".
    assert_eq!(
        claude_was_answered(&events),
        json!({ "behavior": "allow",
                "updatedInput": { "questions": claude_input()["questions"],
                                  "answers": { "Which database?": "MySQL",
                                               "Which checks?": "Lint, Tests, and a smoke run" } },
                "toolUseID": "toolu-ask-1" })
    );
    // Its own tool call and result are the question, not a row of their own.
    for event in before.iter().chain(&events) {
        assert!(
            !matches!(&event.kind, EventKind::ToolCall { name, .. } if name == "AskUserQuestion"),
            "{event:?}"
        );
        assert!(!matches!(&event.kind, EventKind::ToolResult { id, .. } if id == "toolu-ask-1"), "{event:?}");
        assert!(!matches!(&event.kind, EventKind::ApprovalRequest { .. }), "{event:?}");
    }
    let recorded: Vec<Value> = h
        .fake_record()
        .into_iter()
        .filter(|entry| entry["who"] == "claude-asked")
        .map(|e| e["response"].clone())
        .collect();
    assert_eq!(recorded, [claude_was_answered(&events)]);

    // Closed: Claude Code is told no, with the sentence.
    h.client.send(&thread, &claude_cue()).await.unwrap();
    let (id, _, _) = asked(&mut h, &thread).await;
    h.client.answer(&thread, &id, Vec::new(), true).await.unwrap();
    let events = h.turn(&thread).await;
    assert_eq!(resolved(&events), [(id, Vec::new(), true)]);
    assert_eq!(claude_was_answered(&events), json!({ "behavior": "deny", "message": DISMISSED }));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn full_auto_and_plan_still_ask_the_person() {
    let mut h = Harness::start("q-modes").await;
    h.account("claude", "main").await;
    for mode in [PermissionMode::FullAuto, PermissionMode::Plan] {
        let thread = h.client.create_thread(&h.project, None, None, Some(mode)).await.unwrap().meta.id;
        h.client.subscribe(&thread, 0).await.unwrap();

        h.client.send(&thread, &ask_cue(&database())).await.unwrap();
        let (id, _, _) = asked(&mut h, &thread).await;
        h.client.answer(&thread, &id, vec![answer_of("q1", &["Postgres"], "")], false).await.unwrap();
        let events = h.turn(&thread).await;
        assert!(ask_said(&events).contains("\"chosen\":[\"Postgres\"]"), "{mode:?}: {}", answer(&events));

        h.client.send(&thread, &claude_cue()).await.unwrap();
        let (id, _, _) = asked(&mut h, &thread).await;
        let answers = vec![answer_of("q1", &["SQLite"], ""), answer_of("q2", &["Lint"], "")];
        h.client.answer(&thread, &id, answers, false).await.unwrap();
        let events = h.turn(&thread).await;
        let told = claude_was_answered(&events);
        assert_eq!(told["behavior"], "allow", "{mode:?}");
        assert_eq!(
            told["updatedInput"]["answers"],
            json!({ "Which database?": "SQLite", "Which checks?": "Lint" }),
            "{mode:?}"
        );
    }
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_that_may_only_read_may_still_ask() {
    let mut h = Harness::start("q-read-only").await;
    h.account("claude", "main").await;
    let parent = h.thread().await;
    // A reviewer that may only look, started as a sub-agent, asks.
    h.client.send(&parent, &format!("[delegate:code-reviewer:] {}", ask_cue(&database()))).await.unwrap();
    // Followed only once it is asking: its question is already in its
    // history then, as it is when a fast machine starts the sub-agent and
    // asks before the window finds it (GitHub's Linux machines did).
    let deadline = tokio::time::Instant::now() + PATIENCE;
    let child = loop {
        let threads = h.client.threads(true).await.unwrap();
        if let Some(child) = threads
            .iter()
            .find(|other| other.meta.parent.as_deref() == Some(parent.as_str()) && other.meta.asks_question)
        {
            break child.meta.clone();
        }
        assert!(tokio::time::Instant::now() < deadline, "the sub-agent did not ask: {threads:?}");
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    };
    assert!(child.read_only, "{child:?}");
    h.follow(&child.id).await;
    let (id, _, _) = asked(&mut h, &child.id).await;
    h.client.answer(&child.id, &id, vec![answer_of("q1", &["SQLite"], "")], false).await.unwrap();
    let events = h.turn(&parent).await;
    let said = answer(&events);
    assert!(said.starts_with("Delegate said:") && said.contains("ask said:"), "{said}");
    assert!(said.contains("\"chosen\":[\"SQLite\"]"), "{said}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_engine_started_again_still_takes_the_programs_own_question_and_closes_its_own() {
    let mut h = Harness::start("q-engine-again").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;

    // Claude Code's own question is still there, held by the thread's
    // worker: the next engine takes its answer.
    h.client.send(&thread, &claude_cue()).await.unwrap();
    let (id, _, _) = asked(&mut h, &thread).await;
    octet_engine::stop_engine(&h.paths, true).await.unwrap();
    h.reconnect().await;
    h.subscribe(&thread, 0).await;
    h.wait_for(&thread, |snapshot| snapshot.meta.asks_question).await;
    let answers = vec![answer_of("q1", &["SQLite"], ""), answer_of("q2", &["Tests"], "")];
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        // (Until the worker has told the new engine what is open.)
        match h.client.answer(&thread, &id, answers.clone(), false).await {
            Ok(()) => break,
            Err(err) => {
                assert!(tokio::time::Instant::now() < deadline, "{err}");
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        }
    }
    let events = h.until(&thread, |kind| matches!(kind, EventKind::AssistantMessage { text } if text.starts_with("Claude Code was answered"))).await;
    assert_eq!(claude_was_answered(&events)["behavior"], "allow");
    h.wait_idle(&thread).await;

    // Octet's own question was the earlier engine's to answer: nobody is
    // left to give the answer to, so it is closed.
    h.client.send(&thread, &ask_cue(&database())).await.unwrap();
    let (id, _, _) = asked(&mut h, &thread).await;
    octet_engine::stop_engine(&h.paths, true).await.unwrap();
    h.reconnect().await;
    h.subscribe(&thread, 0).await;
    let idle = h.wait_for(&thread, |snapshot| !snapshot.meta.status.is_busy()).await;
    assert!(!idle.meta.asks_question);
    let history = h.history(&thread).await;
    assert!(resolved(&history)
        .iter()
        .any(|(closed, answers, dismissed)| *closed == id && answers.is_empty() && *dismissed));
    h.finish().await;
}

/// Codex's own questions (`params.questions` of its
/// `item/tool/requestUserInput`): one with choices and "Other", one with
/// none.
fn codex_questions() -> Value {
    json!([
        { "id": "schema_preference", "header": "Schema", "question": "Which schema style?",
          "isOther": true, "isSecret": false,
          "options": [{ "label": "Strict schemas (Recommended)", "description": "Fewer surprises." },
                      { "label": "UI flexibility", "description": "Faster changes." }] },
        { "id": "name", "header": "Name", "question": "What should it be called?", "isOther": false,
          "isSecret": false, "options": null }
    ])
}

fn codex_cue(questions: &Value) -> String {
    format!("[codex-ask {questions}]")
}

/// What the stand-in Codex was answered.
fn codex_was_answered(events: &[Event]) -> Value {
    let said = answer(events);
    let json = said.strip_prefix("Codex was answered: ").unwrap_or_else(|| panic!("{said}"));
    serde_json::from_str(json).unwrap()
}

async fn codex_thread(h: &Harness) -> String {
    let target = Target::new("codex", "gpt-fake-sol");
    let thread = h.client.create_thread(&h.project, Some(target), None, None).await.unwrap().meta.id;
    h.client.subscribe(&thread, 0).await.unwrap();
    thread
}

#[tokio::test(flavor = "multi_thread")]
async fn codexs_own_question_is_shown_and_answered_as_t3_code_answers_it() {
    let mut h = Harness::start("q-codex").await;
    h.account("codex", "work").await;
    let thread = codex_thread(&h).await;

    h.client.send(&thread, &codex_cue(&codex_questions())).await.unwrap();
    let (id, questions, before) = asked(&mut h, &thread).await;
    assert!(id.starts_with("codex-"), "{id}");
    assert_eq!(
        serde_json::to_value(&questions).unwrap(),
        json!([
            { "id": "schema_preference", "header": "Schema", "question": "Which schema style?",
              "options": [{ "label": "Strict schemas (Recommended)", "description": "Fewer surprises." },
                          { "label": "UI flexibility", "description": "Faster changes." }],
              "multiple": false, "other": true },
            { "id": "name", "header": "Name", "question": "What should it be called?", "options": [],
              "multiple": false, "other": true }
        ])
    );
    let waiting = h.wait_for(&thread, |snapshot| snapshot.meta.asks_question).await;
    assert_eq!(waiting.meta.status, ThreadStatus::WaitingApproval);
    assert!(h.alerts.iter().any(|(from, title, text)| from.as_deref() == Some(thread.as_str())
        && title.starts_with("Needs your answer: ")
        && text == "Schema"));

    let answers =
        vec![answer_of("schema_preference", &["UI flexibility"], ""), answer_of("name", &[], "notes")];
    h.client.answer(&thread, &id, answers.clone(), false).await.unwrap();
    let events = h.turn(&thread).await;
    assert_eq!(resolved(&events), [(id.clone(), answers, false)]);
    // T3 Code's reply: each answer under Codex's own id of its question.
    let reply = json!({ "answers": { "schema_preference": { "answers": ["UI flexibility"] },
                                     "name": { "answers": ["notes"] } } });
    assert_eq!(codex_was_answered(&events), reply);
    assert_eq!(recorded(&h, |entry| entry["who"] == "codex-asked").await["result"], reply);
    for event in before.iter().chain(&events) {
        assert!(!matches!(&event.kind, EventKind::ApprovalRequest { .. }), "{event:?}");
        assert!(!matches!(&event.kind, EventKind::Error { .. }), "{event:?}");
    }
    assert!(!h.wait_idle(&thread).await.meta.asks_question);

    // A typed answer in place of a choice, then a question closed.
    h.client.send(&thread, &codex_cue(&codex_questions())).await.unwrap();
    let (id, _, _) = asked(&mut h, &thread).await;
    let typed = vec![answer_of("schema_preference", &[], "Neither, keep both"), answer_of("name", &[], "x")];
    h.client.answer(&thread, &id, typed, false).await.unwrap();
    let events = h.turn(&thread).await;
    assert_eq!(
        codex_was_answered(&events)["answers"]["schema_preference"],
        json!({ "answers": ["Neither, keep both"] })
    );
    h.client.send(&thread, &codex_cue(&codex_questions())).await.unwrap();
    let (id, _, _) = asked(&mut h, &thread).await;
    h.client.answer(&thread, &id, Vec::new(), true).await.unwrap();
    let events = h.turn(&thread).await;
    assert_eq!(resolved(&events), [(id, Vec::new(), true)]);
    assert_eq!(codex_was_answered(&events), json!({ "answers": {} }));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_codex_question_open_at_a_stop_is_closed_and_codex_is_sent_nothing() {
    let mut h = Harness::start("q-codex-stop").await;
    h.account("codex", "work").await;
    let thread = codex_thread(&h).await;
    h.client.send(&thread, &codex_cue(&codex_questions())).await.unwrap();
    let (id, _, _) = asked(&mut h, &thread).await;
    h.client.interrupt(&thread).await.unwrap();
    let events = h.turn(&thread).await;
    assert_eq!(resolved(&events), [(id.clone(), Vec::new(), true)]);
    assert_eq!(stop_reason(&events), octet_core::event::StopReason::Interrupted);
    assert!(!h.wait_idle(&thread).await.meta.asks_question);
    recorded(&h, |entry| entry["who"] == "codex-asked" && entry["stopped"] == true).await;
    // As T3 Code: no reply follows the stop. The next turn shows it.
    assert_eq!(answer(&h.ask(&thread, "hello").await), "You said: hello");
    let late: Vec<Value> =
        h.fake_record().into_iter().filter(|entry| entry["who"] == "codex-late-reply").collect();
    assert!(late.is_empty(), "{late:?}");
    let refused = h.client.answer(&thread, &id, vec![answer_of("name", &[], "x")], false).await;
    assert_eq!(refused.unwrap_err().to_string(), "That question has already been answered or closed.");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_codex_question_for_a_secret_is_not_shown_and_the_person_is_told_why() {
    let mut h = Harness::start("q-codex-secret").await;
    h.account("codex", "work").await;
    let thread = codex_thread(&h).await;
    let mut questions = codex_questions();
    questions[1]["isSecret"] = json!(true);
    let events = h.ask(&thread, &codex_cue(&questions)).await;
    assert_eq!(count(&events, |kind| matches!(kind, EventKind::QuestionRequest { .. })), 0);
    let told: Vec<&String> = events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::Info { text } if text.contains("secret") => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(
        told,
        ["Codex asked for a secret in a question. Octet does not show such questions, because the answer \
          would be kept in the thread, so Codex was told you gave no answer."]
    );
    assert_eq!(codex_was_answered(&events), json!({ "answers": {} }));
    assert!(!h.wait_idle(&thread).await.meta.asks_question);
    h.finish().await;
}

/// A thread on the stand-in Antigravity (over ACP), already followed.
async fn agy_thread(h: &Harness) -> String {
    // No check of its limits after a turn (see `antigravity_acp`).
    std::fs::write(h.paths.root().join("fake-agy-no-settings"), "").unwrap();
    let target = Target::new("antigravity", "default");
    let thread = h.client.create_thread(&h.project, Some(target), None, None).await.unwrap().meta.id;
    h.client.subscribe(&thread, 0).await.unwrap();
    thread
}

/// Everything the stand-in Antigravity wrote down so far.
fn agy_record(h: &Harness) -> Vec<Value> {
    std::fs::read_to_string(h.agy_home().join("acp-record.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

/// What the stand-in ACP program was answered for its form.
fn form_was_answered(events: &[Event]) -> Value {
    let said = answer(events);
    let json = said.strip_prefix("The form was answered: ").unwrap_or_else(|| panic!("{said}"));
    serde_json::from_str(json).unwrap()
}

/// The replies to its forms the stand-in Antigravity wrote down.
async fn elicited(h: &Harness, how_many: usize) -> Vec<Value> {
    agy_replies(h, "elicited", how_many).await
}

/// The replies the stand-in Antigravity wrote down under `key`, once there
/// are `how_many`.
async fn agy_replies(h: &Harness, key: &str, how_many: usize) -> Vec<Value> {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        let found: Vec<Value> = agy_record(h)
            .into_iter()
            .filter(|entry| entry.get(key).is_some())
            .map(|entry| entry["result"].clone())
            .collect();
        if found.len() >= how_many {
            return found;
        }
        assert!(tokio::time::Instant::now() < deadline, "{:?}", agy_record(h));
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn antigravitys_own_question_is_shown_and_answered_as_t3_code_fills_its_form() {
    let mut h = Harness::start("q-agy").await;
    h.account("antigravity", "google").await;
    let thread = agy_thread(&h).await;

    h.client.send(&thread, "[agy-ask]").await.unwrap();
    let (id, questions, _) = asked(&mut h, &thread).await;
    assert!(id.starts_with("acp-"), "{id}");
    // Octet said it takes forms, as T3 Code says it.
    let initialize = agy_record(&h).into_iter().find(|entry| entry["method"] == "initialize").unwrap();
    assert_eq!(initialize["params"]["clientCapabilities"]["elicitation"], json!({ "form": {} }));
    assert_eq!(
        serde_json::to_value(&questions).unwrap(),
        json!([
            { "id": "q1", "header": "Question 1", "question": "Which deploy target should we use?",
              "options": [{ "label": "staging" }, { "label": "production" }],
              "multiple": false, "other": true },
            { "id": "q2", "header": "Question 2", "question": "Which verification stages should run automatically?",
              "options": [{ "label": "Type checking" }, { "label": "Unit tests" }, { "label": "Fuzzing" }],
              "multiple": true, "other": true }
        ])
    );
    assert_eq!(
        h.wait_for(&thread, |snapshot| snapshot.meta.asks_question).await.meta.status,
        ThreadStatus::WaitingApproval
    );

    let answers =
        vec![answer_of("q1", &[], "Use canary"), answer_of("q2", &["Fuzzing", "Type checking"], "")];
    h.client.answer(&thread, &id, answers, false).await.unwrap();
    let events = h.turn(&thread).await;
    assert_eq!(resolved(&events).len(), 1);
    // T3 Code's reply: typed text in `qN_other`, choices by their values.
    let reply = json!({ "action": "accept", "content": { "q1_other": "Use canary", "q2": ["1", "3"] } });
    assert_eq!(form_was_answered(&events), reply);
    assert_eq!(elicited(&h, 1).await, std::slice::from_ref(&reply));

    // A choice, and several with typed text beside them.
    h.client.send(&thread, "[agy-ask]").await.unwrap();
    let (id, _, _) = asked(&mut h, &thread).await;
    let answers =
        vec![answer_of("q1", &["production"], ""), answer_of("q2", &["Unit tests"], "and a smoke run")];
    h.client.answer(&thread, &id, answers, false).await.unwrap();
    let events = h.turn(&thread).await;
    assert_eq!(
        form_was_answered(&events),
        json!({ "action": "accept", "content": { "q1": "2", "q2": ["2"], "q2_other": "and a smoke run" } })
    );

    // Closed: cancelled, as T3 Code answers a form without answers.
    h.client.send(&thread, "[agy-ask]").await.unwrap();
    let (id, _, _) = asked(&mut h, &thread).await;
    h.client.answer(&thread, &id, Vec::new(), true).await.unwrap();
    let events = h.turn(&thread).await;
    assert_eq!(resolved(&events), [(id, Vec::new(), true)]);
    assert_eq!(form_was_answered(&events), json!({ "action": "cancel" }));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_antigravity_form_open_at_a_stop_is_cancelled() {
    let mut h = Harness::start("q-agy-stop").await;
    h.account("antigravity", "google").await;
    let thread = agy_thread(&h).await;
    h.client.send(&thread, "[agy-ask]").await.unwrap();
    let (id, _, _) = asked(&mut h, &thread).await;
    h.client.interrupt(&thread).await.unwrap();
    let events = h.turn(&thread).await;
    assert_eq!(resolved(&events), [(id, Vec::new(), true)]);
    assert!(!h.wait_idle(&thread).await.meta.asks_question);
    assert_eq!(elicited(&h, 1).await, [json!({ "action": "cancel" })]);
    // The program goes on with the next message.
    assert_eq!(answer(&h.ask(&thread, "hello").await), "You said: hello");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_form_of_another_shape_and_a_page_to_open_are_declined_at_once() {
    let mut h = Harness::start("q-agy-foreign").await;
    h.account("antigravity", "google").await;
    let thread = agy_thread(&h).await;
    for cue in ["[foreign-form]", "[url-form]"] {
        let events = h.ask(&thread, cue).await;
        assert_eq!(count(&events, |kind| matches!(kind, EventKind::QuestionRequest { .. })), 0, "{cue}");
        assert_eq!(form_was_answered(&events), json!({ "action": "decline" }), "{cue}");
        assert!(!h.wait_idle(&thread).await.meta.asks_question, "{cue}");
    }
    assert_eq!(elicited(&h, 2).await, [json!({ "action": "decline" }), json!({ "action": "decline" })]);
    h.finish().await;
}

/// What the stand-in Antigravity was answered for its question in a
/// permission request.
fn choice_was_answered(events: &[Event]) -> Value {
    let said = answer(events);
    let json = said.strip_prefix("The question was answered: ").unwrap_or_else(|| panic!("{said}"));
    serde_json::from_str(json).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn antigravitys_question_in_a_permission_request_is_answered_with_the_options_id() {
    let mut h = Harness::start("q-agy-choose").await;
    h.account("antigravity", "google").await;
    let thread = agy_thread(&h).await;

    h.client.send(&thread, "[agy-choose]").await.unwrap();
    let (id, questions, events) = asked(&mut h, &thread).await;
    assert!(id.starts_with("acp-"), "{id}");
    // A question, not an approval: T3 Code's `extractAntigravityUserInputQuestion`.
    assert_eq!(count(&events, |kind| matches!(kind, EventKind::ApprovalRequest { .. })), 0);
    assert_eq!(
        serde_json::to_value(&questions).unwrap(),
        json!([{ "id": "interaction_9960062f", "header": "Question",
                 "question": "Which result label should be used for the verification?",
                 "options": [{ "label": "Verified" }, { "label": "Needs review" }],
                 "multiple": false, "other": false }])
    );
    assert!(h.wait_for(&thread, |snapshot| snapshot.meta.asks_question).await.meta.asks_question);

    // Its options are the only answers: a typed one is refused with the
    // common road's sentence, and the question stays open.
    let typed = vec![answer_of("interaction_9960062f", &[], "Something else")];
    let refused = h.client.answer(&thread, &id, typed, false).await.unwrap_err().to_string();
    assert_eq!(refused, "That question takes one of its choices, not a typed answer.");
    assert!(marked(&h, &thread).await);

    // The choice goes back as T3 Code sends it: the option's id.
    let picked = vec![answer_of("interaction_9960062f", &["Needs review"], "")];
    h.client.answer(&thread, &id, picked, false).await.unwrap();
    let events = h.turn(&thread).await;
    assert_eq!(resolved(&events).len(), 1);
    let reply = json!({ "outcome": { "outcome": "selected", "optionId": "2" } });
    assert_eq!(choice_was_answered(&events), reply);
    assert_eq!(agy_replies(&h, "chosen", 1).await, std::slice::from_ref(&reply));

    // Closed: the cancelled outcome, as T3 Code answers it without answers.
    h.client.send(&thread, "[agy-choose]").await.unwrap();
    let (id, _, _) = asked(&mut h, &thread).await;
    h.client.answer(&thread, &id, Vec::new(), true).await.unwrap();
    let events = h.turn(&thread).await;
    assert_eq!(resolved(&events), [(id, Vec::new(), true)]);
    assert_eq!(choice_was_answered(&events), json!({ "outcome": { "outcome": "cancelled" } }));
    assert!(!h.wait_idle(&thread).await.meta.asks_question);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_antigravity_question_in_a_permission_request_open_at_a_stop_is_cancelled() {
    let mut h = Harness::start("q-agy-choose-stop").await;
    h.account("antigravity", "google").await;
    let thread = agy_thread(&h).await;
    h.client.send(&thread, "[agy-choose]").await.unwrap();
    let (id, _, _) = asked(&mut h, &thread).await;
    h.client.interrupt(&thread).await.unwrap();
    let events = h.turn(&thread).await;
    assert_eq!(resolved(&events), [(id, Vec::new(), true)]);
    assert!(!h.wait_idle(&thread).await.meta.asks_question);
    assert_eq!(agy_replies(&h, "chosen", 1).await, [json!({ "outcome": { "outcome": "cancelled" } })]);
    // The program goes on with the next message.
    assert_eq!(answer(&h.ask(&thread, "hello").await), "You said: hello");
    h.finish().await;
}
