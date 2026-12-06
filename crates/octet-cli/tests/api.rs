//! Threads on API keys: Octet's own agent loop, against a stand-in for the
//! services that listens on this computer only (the fake agent's
//! `api-server`). No real key, account or network is involved.

mod common;

use std::path::Path;
use std::process::{Command, Stdio};

use common::*;
use octet_core::event::{ApprovalDecision, ErrorKind, Event, EventKind, QuestionAnswer, StopReason};
use octet_core::model::{PermissionMode, Profile, Target};
use serde_json::Value;

/// One provider for each of the two wire formats.
const PROVIDERS: [&str; 2] = ["anthropic-api", "openai-api"];

fn infos(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::Info { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// What the tools of a turn came to: (output, failed).
fn tool_results(events: &[Event]) -> Vec<(String, bool)> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::ToolResult { output, is_error, .. } => Some((output.clone(), *is_error)),
            _ => None,
        })
        .collect()
}

fn asked(events: &[Event]) -> usize {
    count(events, |kind| matches!(kind, EventKind::ApprovalRequest { .. }))
}

/// Send a message that makes the AI ask for permission; give back the
/// question: (id, tool, summary).
async fn ask_until_question(h: &mut Harness, thread: &str, text: &str) -> (String, String, String) {
    h.client.send(thread, text).await.unwrap();
    let events = h.until(thread, |kind| matches!(kind, EventKind::ApprovalRequest { .. })).await;
    match events.last().map(|event| &event.kind) {
        Some(EventKind::ApprovalRequest { id, tool, summary, .. }) => {
            (id.clone(), tool.clone(), summary.clone())
        }
        _ => unreachable!(),
    }
}

/// The text of everything the user said in a request to the model.
fn user_text(request: &Value) -> String {
    let mut out = String::new();
    for message in request["body"]["messages"].as_array().into_iter().flatten() {
        if message["role"] != "user" {
            continue;
        }
        match &message["content"] {
            Value::String(text) => out.push_str(text),
            Value::Array(blocks) => {
                for block in blocks {
                    out.push_str(block["text"].as_str().unwrap_or_default());
                }
            }
            _ => {}
        }
        out.push('\n');
    }
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_gets_an_answer_on_both_wire_formats() {
    for provider in PROVIDERS {
        let mut h = Harness::start("api-answer").await;
        let api = h.fake_api();
        h.api_account(&api, provider, "api-a").await;
        let thread = h.thread().await;
        assert_eq!(h.snapshot(&thread).await.meta.target.provider, provider);

        let events = h.ask(&thread, "hello there").await;
        assert_eq!(answer(&events), "You said: hello there", "{provider}");
        assert_eq!(streamed(&events), "You said: hello there", "{provider}");
        assert_eq!(stop_reason(&events), StopReason::Completed);
        assert_eq!(count(&events, |kind| matches!(kind, EventKind::TurnCompleted { .. })), 1);
        assert_eq!(count(&events, |kind| matches!(kind, EventKind::Error { .. })), 0);
        let Some(EventKind::TurnCompleted { usage: Some(usage), .. }) =
            events.last().map(|event| &event.kind)
        else {
            panic!("{provider}: the turn reported no usage")
        };
        assert!(usage.input_tokens > 0 && usage.output_tokens > 0, "{provider}: {usage:?}");
        assert!(usage.context_percent().is_some(), "{provider}: {usage:?}");
        assert_eq!(usage.cost_usd, None);

        let snapshot = h.wait_idle(&thread).await;
        assert!(snapshot.meta.backend_session().is_some(), "{provider}: session id not kept");

        // What was sent: the key, Octet's own instructions and its tools
        // (its own, and the ones of Octet's tool server).
        let chats = api.chats();
        assert_eq!(chats.len(), 1, "{provider}");
        let (request, body) = (&chats[0], &chats[0]["body"]);
        assert_eq!(request["key"], API_KEY, "{provider}");
        let system = system_text(request, provider);
        assert!(system.starts_with("You are Octet, a coding agent."), "{provider}: {system}");
        // Where it works is in the instructions; the day and the mode are
        // not (they change), they come in the conversation.
        assert!(system.contains("Working folder:") && !system.contains("Today"), "{provider}: {system}");
        assert!(user_text(request).contains("[Octet] Today is 2"), "{provider}: {}", user_text(request));
        let tools: Vec<&str> = body["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|tool| tool["name"].as_str().or_else(|| tool["function"]["name"].as_str()))
            .collect();
        for expected in
            ["read_file", "write_file", "edit_file", "list_files", "search", "run_command", "skill"]
        {
            assert!(tools.contains(&expected), "{provider}: {expected} is not offered: {tools:?}");
        }
        assert_eq!(body["stream"], true);
        assert!(user_text(request).contains("hello there"));
        // The model list was asked for with the key too.
        assert!(api.requests().iter().any(|r| r["method"] == "GET" && r["key"] == API_KEY), "{provider}");
        h.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_api_thread_asks_the_person_with_octets_own_ask() {
    let mut h = Harness::start("api-ask").await;
    let api = h.fake_api();
    h.api_account(&api, "anthropic-api", "api-a").await;
    let thread = h.thread().await;
    let input = serde_json::json!({ "questions": [{ "header": "Database", "question": "Which database?",
        "options": [{ "label": "SQLite" }, { "label": "Postgres" }] }] });
    h.client.send(&thread, &format!("[ask {input}]")).await.unwrap();
    let events = h.until(&thread, |kind| matches!(kind, EventKind::QuestionRequest { .. })).await;
    let Some(EventKind::QuestionRequest { id, questions }) = events.last().map(|event| event.kind.clone())
    else {
        unreachable!()
    };
    assert!(id.starts_with("q-"), "{id}");
    assert_eq!((questions[0].id.as_str(), questions[0].question.as_str()), ("q1", "Which database?"));
    assert!(h.wait_for(&thread, |snapshot| snapshot.meta.asks_question).await.meta.asks_question);
    let chosen = QuestionAnswer { id: "q1".into(), labels: vec!["Postgres".into()], text: String::new() };
    h.client.answer(&thread, &id, vec![chosen], false).await.unwrap();
    let events = h.turn(&thread).await;
    // The tool's result goes back to the model, which says it back (the
    // stand-in writes the JSON again, with its keys in another order).
    let said = answer(&events);
    let told: Value =
        serde_json::from_str(said.strip_prefix("Tool said: ").unwrap_or_else(|| panic!("{said}")))
            .unwrap_or_else(|_| panic!("{said}"));
    assert_eq!(
        told,
        serde_json::json!({ "answers": [{ "question": "Which database?", "chosen": ["Postgres"], "typed": "" }] })
    );
    assert_eq!(stop_reason(&events), StopReason::Completed);
    assert!(!h.wait_idle(&thread).await.meta.asks_question);
    h.finish().await;
}

/// Octet's instructions in a request to the model.
fn system_text(request: &Value, provider: &str) -> String {
    let body = &request["body"];
    match provider {
        "anthropic-api" => body["system"].as_str().unwrap_or_default().to_string(),
        _ => body["messages"][0]["content"].as_str().unwrap_or_default().to_string(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_of_mode_is_told_in_the_conversation_and_the_instructions_stay() {
    const PLAN: &str = "You are in plan mode: look, then present a plan; you cannot change anything yet.";
    const AUTO_ACCEPT: &str =
        "You may change files inside the project without asking; the user is asked before a command runs.";
    for provider in PROVIDERS {
        let mut h = Harness::start("api-mode").await;
        let api = h.fake_api();
        h.api_account(&api, provider, "api-a").await;
        let thread = h.thread().await;

        h.client.set_permission(&thread, PermissionMode::Plan).await.unwrap();
        assert_eq!(answer(&h.ask(&thread, "one").await), "You said: one", "{provider}");
        h.client.set_permission(&thread, PermissionMode::AcceptEdits).await.unwrap();
        assert_eq!(answer(&h.ask(&thread, "two").await), "You said: two", "{provider}");
        // Nothing changed: nothing more is said.
        assert_eq!(answer(&h.ask(&thread, "three").await), "You said: three", "{provider}");

        let chats = api.chats();
        assert_eq!(chats.len(), 3, "{provider}");
        let system = system_text(&chats[0], provider);
        assert!(system.starts_with("You are Octet, a coding agent."), "{provider}: {system}");
        assert!(!system.contains("plan mode"), "{provider}: {system}");
        for later in &chats[1..] {
            assert_eq!(system_text(later, provider), system, "{provider}: the instructions changed");
        }

        let first = user_text(&chats[0]);
        assert!(
            first.contains(&format!(". {PLAN}")) && first.contains("[Octet] Today is "),
            "{provider}: {first}"
        );
        assert_eq!(first.matches(AUTO_ACCEPT).count(), 0, "{provider}: {first}");
        for later in &chats[1..] {
            let said = user_text(later);
            // What was said before stays as it was; the new note is added once.
            assert_eq!(said.matches(PLAN).count(), 1, "{provider}: {said}");
            assert_eq!(said.matches(AUTO_ACCEPT).count(), 1, "{provider}: {said}");
            assert!(said.find(PLAN) < said.find(AUTO_ACCEPT), "{provider}: {said}");
            assert_eq!(said.matches("[Octet] Today is ").count(), 2, "{provider}: {said}");
        }
        h.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn writing_a_file_follows_the_permission_mode() {
    for provider in PROVIDERS {
        let mut h = Harness::start("api-write").await;
        let api = h.fake_api();
        h.api_account(&api, provider, "api-a").await;
        let thread = h.thread().await;
        let outside = h.project.parent().unwrap().to_path_buf();

        // Ask every time: a question first; "yes" writes the file.
        h.client.set_permission(&thread, PermissionMode::Ask).await.unwrap();
        let (id, tool, summary) = ask_until_question(&mut h, &thread, "[write:note.txt=hello]").await;
        assert_eq!(tool, "write_file", "{provider}");
        assert!(summary.contains("note.txt"), "{provider}: {summary}");
        assert!(!h.project.join("note.txt").exists(), "{provider}: written before the answer");
        h.client.approve(&thread, &id, ApprovalDecision::Allow).await.unwrap();
        let events = h.turn(&thread).await;
        assert_eq!(stop_reason(&events), StopReason::Completed, "{provider}");
        assert_eq!(std::fs::read_to_string(h.project.join("note.txt")).unwrap(), "hello");
        assert!(answer(&events).starts_with("Write said: Created"), "{provider}: {}", answer(&events));

        // "No" does not, and the model is told.
        let (id, ..) = ask_until_question(&mut h, &thread, "[write:no.txt=x]").await;
        h.client.approve(&thread, &id, ApprovalDecision::Deny).await.unwrap();
        let events = h.turn(&thread).await;
        assert!(!h.project.join("no.txt").exists(), "{provider}");
        assert!(answer(&events).contains("The user declined this."), "{provider}: {}", answer(&events));
        let results = tool_results(&events);
        assert!(
            results.len() == 1 && results[0].1 && results[0].0.starts_with("The user declined"),
            "{results:?}"
        );

        // Outside the project it asks as well.
        let (id, ..) = ask_until_question(&mut h, &thread, "[write:../outside-ask.txt=x]").await;
        h.client.approve(&thread, &id, ApprovalDecision::Deny).await.unwrap();
        h.turn(&thread).await;
        assert!(!outside.join("outside-ask.txt").exists(), "{provider}");

        // Auto-accept edits: written without a question.
        h.client.set_permission(&thread, PermissionMode::AcceptEdits).await.unwrap();
        let events = h.ask(&thread, "[write:sub/auto.txt=1][write:auto2.txt=2]").await;
        assert_eq!(asked(&events), 0, "{provider}");
        assert_eq!(std::fs::read_to_string(h.project.join("sub").join("auto.txt")).unwrap(), "1");
        assert_eq!(std::fs::read_to_string(h.project.join("auto2.txt")).unwrap(), "2");
        assert_eq!(count(&events, |kind| matches!(kind, EventKind::ToolCall { .. })), 2, "{provider}");

        // Plan first: refused, and the model is told to present a plan.
        h.client.set_permission(&thread, PermissionMode::Plan).await.unwrap();
        let events = h.ask(&thread, "[write:plan.txt=1]").await;
        assert_eq!(asked(&events), 0, "{provider}");
        assert!(!h.project.join("plan.txt").exists(), "{provider}");
        assert!(answer(&events).contains("plan mode"), "{provider}: {}", answer(&events));

        // Full auto: written; but nothing outside the project.
        h.client.set_permission(&thread, PermissionMode::FullAuto).await.unwrap();
        let events = h.ask(&thread, "[write:full.txt=1]").await;
        assert_eq!(asked(&events), 0, "{provider}");
        assert!(h.project.join("full.txt").exists(), "{provider}");
        let events = h.ask(&thread, "[write:../outside-full.txt=x]").await;
        assert_eq!(asked(&events), 0, "{provider}");
        assert!(!outside.join("outside-full.txt").exists(), "{provider}");
        assert!(answer(&events).contains("outside the project folder"), "{provider}: {}", answer(&events));
        assert_eq!(stop_reason(&events), StopReason::Completed, "{provider}");
        h.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn commands_ask_first_run_and_are_stopped_when_they_take_too_long() {
    let mut h = Harness::start("api-command").await;
    let api = h.fake_api();
    h.api_account(&api, "openai-api", "api-a").await;
    let thread = h.thread().await;

    // Ask every time: a question, then the command runs.
    h.client.set_permission(&thread, PermissionMode::Ask).await.unwrap();
    let (id, tool, summary) = ask_until_question(&mut h, &thread, "[tool] run it").await;
    assert_eq!((tool.as_str(), summary.as_str()), ("run_command", "echo fake-tool-ran"));
    h.client.approve(&thread, &id, ApprovalDecision::Allow).await.unwrap();
    let events = h.turn(&thread).await;
    assert_eq!(tool_results(&events), vec![("Exit code: 0\nfake-tool-ran".to_string(), false)]);
    assert_eq!(answer(&events), "Command said: Exit code: 0\nfake-tool-ran");

    // Full auto: no question; the exit code and the output come back.
    h.client.set_permission(&thread, PermissionMode::FullAuto).await.unwrap();
    let events = h.ask(&thread, "[run:echo before; exit 3]").await;
    assert_eq!(asked(&events), 0);
    assert_eq!(tool_results(&events), vec![("Exit code: 3\nbefore".to_string(), true)]);

    // It runs in the folder the thread works in.
    std::fs::write(h.project.join("here.txt"), "found me").unwrap();
    let show = if cfg!(windows) { "Get-Content here.txt" } else { "cat here.txt" };
    let events = h.ask(&thread, &format!("[run:{show}]")).await;
    assert_eq!(tool_results(&events), vec![("Exit code: 0\nfound me".to_string(), false)]);

    // Over its time: stopped, and the model is told.
    let wait = if cfg!(windows) { "Start-Sleep -Seconds 60" } else { "sleep 60" };
    let started = std::time::Instant::now();
    let events = h.ask(&thread, &format!("[run:{wait}][seconds:1]")).await;
    let results = tool_results(&events);
    assert!(results[0].1 && results[0].0.contains("still running after 1 seconds"), "{results:?}");
    assert!(started.elapsed() < std::time::Duration::from_secs(40), "the command was not stopped");
    assert_eq!(stop_reason(&events), StopReason::Completed);
    h.finish().await;
}

/// A command for the system's shell that writes `x` into a file.
fn write_command(file: &Path) -> String {
    if cfg!(windows) {
        format!("Set-Content -LiteralPath '{}' -Value x", file.display())
    } else {
        format!("echo x > '{}'", file.display())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn commands_are_held_to_the_project() {
    if let Err(why) = octet_sandbox::available() {
        // A computer that cannot do it runs commands as before (the tests above).
        eprintln!("skipped: {why}");
        return;
    }
    let mut h = Harness::start("api-held").await;
    let api = h.fake_api();
    h.api_account(&api, "openai-api", "api-a").await;
    let thread = h.thread().await;
    let outside = h.project.parent().unwrap().join("outside-held");
    std::fs::create_dir_all(&outside).unwrap();
    let kept = outside.join("kept.txt");
    std::fs::write(&kept, "do not touch").unwrap();

    // Full auto: no question, and the command changes what is in the project...
    h.client.set_permission(&thread, PermissionMode::FullAuto).await.unwrap();
    let inside = h.project.join("made-by-command.txt");
    let events = h.ask(&thread, &format!("[run:{}]", write_command(&inside))).await;
    assert_eq!(asked(&events), 0);
    assert!(!tool_results(&events)[0].1, "{:?}", tool_results(&events));
    assert!(inside.is_file());
    // ...but nothing outside it, though it can look there.
    let escaped = outside.join("made-by-command.txt");
    let events = h.ask(&thread, &format!("[run:{}]", write_command(&escaped))).await;
    assert_eq!(asked(&events), 0);
    assert!(tool_results(&events)[0].1, "{:?}", tool_results(&events));
    assert!(!escaped.exists(), "a held command wrote outside the project");
    let delete = if cfg!(windows) {
        format!("Remove-Item -LiteralPath '{}'", kept.display())
    } else {
        format!("rm '{}'", kept.display())
    };
    h.ask(&thread, &format!("[run:{delete}]")).await;
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), "do not touch");
    let show = if cfg!(windows) {
        format!("Get-Content -LiteralPath '{}'", kept.display())
    } else {
        format!("cat '{}'", kept.display())
    };
    let events = h.ask(&thread, &format!("[run:{show}]")).await;
    assert_eq!(tool_results(&events), vec![("Exit code: 0\ndo not touch".to_string(), false)]);
    // Its temporary files have a place, under Octet's own folder.
    let temp = if cfg!(windows) {
        "Set-Content (Join-Path $env:TEMP 't.txt') 1; $env:TEMP"
    } else {
        "echo 1 > \"$TMPDIR/t.txt\" && echo \"$TMPDIR\""
    };
    let events = h.ask(&thread, &format!("[run:{temp}]")).await;
    let results = tool_results(&events);
    assert!(
        !results[0].1 && h.paths.root().join("sandbox").join(&thread).join("t.txt").is_file(),
        "{results:?}"
    );
    // Asking to be let out is refused where nobody is asked.
    let events = h.ask(&thread, &format!("[run:{}][outside]", write_command(&escaped))).await;
    assert_eq!(asked(&events), 0);
    let results = tool_results(&events);
    assert!(results[0].1 && results[0].0.contains("full-auto mode"), "{results:?}");
    assert!(!escaped.exists());

    // Ask every time: a yes "for the session" covers the commands that are held...
    h.client.set_permission(&thread, PermissionMode::Ask).await.unwrap();
    let (id, _, summary) = ask_until_question(&mut h, &thread, "[run:echo one]").await;
    assert_eq!(summary, "echo one");
    h.client.approve(&thread, &id, ApprovalDecision::AllowSession).await.unwrap();
    h.turn(&thread).await;
    let events = h.ask(&thread, &format!("[run:{}]", write_command(&escaped))).await;
    assert_eq!(asked(&events), 0);
    assert!(!escaped.exists(), "a held command wrote outside the project");
    // ...not one that wants out: that is asked about, and says so.
    let (id, tool, summary) =
        ask_until_question(&mut h, &thread, &format!("[run:{}][outside]", write_command(&escaped))).await;
    assert_eq!(tool, "run_command");
    assert!(summary.ends_with("not held to the project: it may change files anywhere"), "{summary}");
    h.client.approve(&thread, &id, ApprovalDecision::Deny).await.unwrap();
    h.turn(&thread).await;
    assert!(!escaped.exists());
    // With the user's yes it runs as the user would run it.
    let (id, ..) =
        ask_until_question(&mut h, &thread, &format!("[run:{}][outside]", write_command(&escaped))).await;
    h.client.approve(&thread, &id, ApprovalDecision::Allow).await.unwrap();
    let events = h.turn(&thread).await;
    assert!(!tool_results(&events)[0].1 && escaped.is_file(), "{:?}", tool_results(&events));

    // Plan first: a command may run, but cannot change the project either.
    h.client.set_permission(&thread, PermissionMode::Plan).await.unwrap();
    let planned = h.project.join("made-while-planning.txt");
    let (id, ..) = ask_until_question(&mut h, &thread, &format!("[run:{}]", write_command(&planned))).await;
    h.client.approve(&thread, &id, ApprovalDecision::Allow).await.unwrap();
    let events = h.turn(&thread).await;
    assert!(tool_results(&events)[0].1 && !planned.exists(), "{:?}", tool_results(&events));
    let events = h.ask(&thread, &format!("[run:{}][outside]", write_command(&planned))).await;
    assert!(tool_results(&events)[0].0.contains("plan mode"), "{:?}", tool_results(&events));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_can_be_stopped_and_steered() {
    for provider in PROVIDERS {
        let mut h = Harness::start("api-steer").await;
        let api = h.fake_api();
        h.api_account(&api, provider, "api-a").await;
        let thread = h.thread().await;

        // Stopped half-way: the turn ends as stopped, and the next message works.
        h.client.send(&thread, "[slow] a long answer").await.unwrap();
        h.until(&thread, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
        h.client.interrupt(&thread).await.unwrap();
        let events = h.turn(&thread).await;
        assert_eq!(stop_reason(&events), StopReason::Interrupted, "{provider}");
        assert!(!streamed(&events).contains("tick 20"), "{provider}: it ran to the end");
        h.wait_idle(&thread).await;
        let events = h.ask(&thread, "and now?").await;
        assert_eq!(answer(&events), "You said: and now?", "{provider}");
        // The model was shown the conversation as it really went: what it
        // had said before it was stopped, then the new message.
        let last = api.chats().pop().unwrap();
        let roles: Vec<&str> =
            last["body"]["messages"].as_array().unwrap().iter().filter_map(|m| m["role"].as_str()).collect();
        let expected: &[&str] = match provider {
            "anthropic-api" => &["user", "assistant", "user"],
            // Octet's note on the day and the mode, then the first message.
            _ => &["system", "user", "user", "assistant", "user"],
        };
        assert_eq!(roles, expected, "{provider}");

        // Steered: the message reaches the model within the same turn.
        h.client.send(&thread, "[slow] another long answer").await.unwrap();
        h.until(&thread, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
        h.client.steer_text(&thread, "also do this").await.unwrap();
        let events = h.turn(&thread).await;
        assert_eq!(stop_reason(&events), StopReason::Completed, "{provider}");
        assert_eq!(count(&events, |kind| matches!(kind, EventKind::TurnCompleted { .. })), 1);
        assert_eq!(count(&events, |kind| matches!(kind, EventKind::UserMessage { steer: true, .. })), 1);
        let text = answer(&events);
        assert!(text.contains("tick 20") && text.ends_with("You said: also do this"), "{provider}: {text}");
        h.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_conversation_survives_a_restart_and_a_lost_session_is_briefed() {
    for provider in PROVIDERS {
        let mut h = Harness::start("api-restart").await;
        let api = h.fake_api();
        h.api_account(&api, provider, "api-a").await;
        let thread = h.thread().await;
        assert_eq!(
            answer(&h.ask(&thread, "remember the word heron").await),
            "You said: remember the word heron"
        );
        let session = h.wait_idle(&thread).await.meta.backend_session().unwrap().to_string();
        let file = h.paths.thread_dir(&thread).join("api").join(format!("{session}.json"));
        assert!(file.is_file(), "{provider}: the conversation was not saved to {}", file.display());

        // A new runner picks the saved conversation up: the model is sent
        // the first exchange as it happened, not a retelling of it.
        h.restart_runner(&thread).await;
        assert_eq!(answer(&h.ask(&thread, "second").await), "You said: second", "{provider}");
        let last = api.chats().pop().unwrap();
        let sent = last["body"]["messages"].to_string();
        assert!(
            sent.contains("remember the word heron") && sent.contains("You said: remember the word heron")
        );
        assert!(!user_text(&last).contains("[Octet] This conversation is being continued"), "{provider}");
        assert_eq!(h.wait_idle(&thread).await.meta.backend_session(), Some(session.as_str()), "{provider}");

        // The saved conversation is gone: a fresh session, told what was said.
        h.restart_runner(&thread).await;
        std::fs::remove_file(&file).unwrap();
        let events = h.ask(&thread, "third").await;
        assert_eq!(stop_reason(&events), StopReason::Completed, "{provider}");
        assert_eq!(answer(&events), "You said: third", "{provider}");
        assert_eq!(count(&events, |kind| matches!(kind, EventKind::Error { .. })), 0, "{provider}");
        let last = api.chats().pop().unwrap();
        let said = user_text(&last);
        assert!(said.contains("[Octet] This conversation is being continued"), "{provider}: {said}");
        assert!(said.contains("remember the word heron") && said.contains("second"), "{provider}: {said}");
        let renewed = h.wait_idle(&thread).await.meta.backend_session().unwrap().to_string();
        assert_ne!(renewed, session, "{provider}: a new session has a new name");
        h.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn running_out_of_credit_moves_a_profile_thread_to_its_next_row() {
    let mut h = Harness::start("api-limit").await;
    let api = h.fake_api();
    let poor = h.api_account(&api, "anthropic-api", "api-a").await;
    let funded = h.api_account(&api, "openai-api", "api-funded").await;
    let rows = vec![Target::new("anthropic-api", "claude-haiku-4-5"), Target::new("openai-api", "gpt-4o")];
    h.client.put_profile(Profile { alias: "keys".into(), rows, accounts: None }).await.unwrap();
    let thread = h.client.create_profile_thread(&h.project, "keys", None).await.unwrap().meta.id;
    h.client.subscribe(&thread, 0).await.unwrap();
    assert_eq!(h.snapshot(&thread).await.meta.account.as_deref(), Some(poor.id.as_str()));

    // Out of credit on the first row: the same message goes to the second.
    let events = h.ask(&thread, "[limit] carry this on").await;
    assert_eq!(stop_reason(&events), StopReason::Completed, "{:?}", errors(&events));
    assert_eq!(answer(&events), "You said: [limit] carry this on");
    assert_eq!(count(&events, |kind| matches!(kind, EventKind::Error { .. })), 0);
    let moved = h.snapshot(&thread).await.meta;
    assert_eq!(
        (moved.target.provider.as_str(), moved.account.as_deref()),
        ("openai-api", Some(funded.id.as_str()))
    );
    let chats = api.chats();
    assert_eq!(chats[0]["path"], "/v1/messages");
    assert_eq!(chats[1]["path"], "/v1/chat/completions");
    assert_eq!(chats[1]["key"], FUNDED_API_KEY);

    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bad_key_and_an_empty_account_are_explained() {
    for provider in PROVIDERS {
        let mut h = Harness::start("api-errors").await;
        let api = h.fake_api();
        h.api_account(&api, provider, "api-a").await;
        let thread = h.thread().await;

        // A key the service does not accept: a readable error about the key.
        let events = h.ask(&thread, "[auth] hello").await;
        assert_eq!(stop_reason(&events), StopReason::Failed, "{provider}");
        let problems = errors(&events);
        assert_eq!(problems[0].0, ErrorKind::Auth, "{provider}: {problems:?}");
        assert!(problems[0].1.contains("did not accept the API key"), "{provider}: {problems:?}");
        assert!(!problems[0].1.contains(API_KEY), "the key must never be shown");
        // The thread is not stuck: the next message works.
        h.wait_for(&thread, |snapshot| !snapshot.meta.status.is_busy()).await;
        assert_eq!(answer(&h.ask(&thread, "still there?").await), "You said: still there?", "{provider}");

        // Out of credit, with nowhere else to go: an error that says so.
        let events = h.ask(&thread, "[limit] hello").await;
        assert_eq!(stop_reason(&events), StopReason::Failed, "{provider}");
        let problems = errors(&events);
        assert_eq!(problems[0].0, ErrorKind::Limit, "{provider}: {problems:?}");
        assert!(problems[0].1.contains("no credit or quota left"), "{provider}: {problems:?}");
        h.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_key_the_thread_says_where_to_add_one() {
    let mut h = Harness::start("api-no-key").await;
    let api = h.fake_api();
    // An account whose key was never stored (and is not in the environment).
    h.client
        .add_account(octet_engine::NewAccount {
            provider: "openai-api".into(),
            kind: octet_core::model::AccountKind::ApiKey,
            label: "keyless".into(),
            id: Some("acct-keyless".into()),
            profile_dir: None,
            identity: None,
            base_url: Some(api.base("openai-api")),
        })
        .await
        .unwrap();
    let thread = h.thread().await;
    let events = h.ask(&thread, "hello").await;
    assert_eq!(stop_reason(&events), StopReason::Failed);
    let problems = errors(&events);
    assert_eq!(problems[0].0, ErrorKind::Auth, "{problems:?}");
    assert!(problems[0].1.contains("octet account add openai-api"), "{problems:?}");
    assert!(api.chats().is_empty(), "nothing is sent without a key");

    // The engine refuses what cannot be: a key for a subscription provider,
    // a sign-in for an API provider.
    let wrong = h
        .client
        .add_account(octet_engine::NewAccount {
            provider: "openai-api".into(),
            kind: octet_core::model::AccountKind::Subscription,
            label: "wrong".into(),
            id: None,
            profile_dir: None,
            identity: None,
            base_url: None,
        })
        .await
        .unwrap_err()
        .to_string();
    assert!(wrong.contains("with an API key"), "{wrong}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_conversation_is_summarised_to_make_room() {
    for provider in PROVIDERS {
        let mut h = Harness::start("api-compact").await;
        let api = h.fake_api();
        h.api_account(&api, provider, "api-a").await;
        let thread = h.thread().await;
        let first = format!(
            "[big] the first long message about herons — {}",
            "long background details about herons and wetlands. ".repeat(15)
        );
        let events = h.ask(&thread, &first).await;
        assert_eq!(stop_reason(&events), StopReason::Completed, "{provider}");
        assert!(infos(&events).is_empty(), "{provider}: nothing to summarise yet");

        // The service said the last request nearly filled the model: before
        // the next one, the older part is summarised.
        let events = h.ask(&thread, "what next?").await;
        assert_eq!(answer(&events), "You said: what next?", "{provider}");
        let notes = infos(&events);
        assert_eq!(notes, ["Older parts of the conversation were summarised to make room."], "{provider}");

        let chats = api.chats();
        assert_eq!(chats.len(), 3, "{provider}: a request, a summary, a request");
        // The request for the summary: no tools, and the conversation in it.
        assert!(chats[1]["body"].get("tools").is_none(), "{provider}");
        assert!(user_text(&chats[1]).contains("the first long message about herons"), "{provider}");
        // The request after it carries the summary instead of the conversation.
        let said = user_text(&chats[2]);
        assert!(said.contains("Summary: the earlier conversation"), "{provider}: {said}");
        assert!(!said.contains("herons"), "{provider}: {said}");
        assert!(said.contains("what next?"), "{provider}: {said}");
        let conversation_len = |request: &Value| -> usize {
            request["body"]["messages"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|message| message["role"] != "system")
                .map(|message| message.to_string().len())
                .sum()
        };
        assert!(
            conversation_len(&chats[2]) < conversation_len(&chats[1]),
            "{provider}: {} vs {}",
            conversation_len(&chats[2]),
            conversation_len(&chats[1])
        );

        // Once: the next message is not summarised again.
        let events = h.ask(&thread, "and then?").await;
        assert!(infos(&events).is_empty(), "{provider}");
        let history = h.history(&thread).await;
        assert_eq!(infos(&history).len(), 1, "{provider}: the note is stored once");
        h.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_on_an_api_key_can_hand_work_to_a_sub_agent() {
    for provider in PROVIDERS {
        let mut h = Harness::start("api-delegate").await;
        let api = h.fake_api();
        h.api_account(&api, provider, "api-a").await;
        h.account("codex", "helper").await;
        let catalog = h.client.catalog(false).await.unwrap();
        let target = catalog.iter().find(|entry| entry.provider == provider).unwrap().default_target();
        let thread = h.client.create_thread(&h.project, target, None, None).await.unwrap().meta.id;
        h.client.subscribe(&thread, 0).await.unwrap();

        // To a sub-agent on a subscription…
        let events = h.ask(&thread, "[delegate::codex] count the files").await;
        assert_eq!(stop_reason(&events), StopReason::Completed, "{provider}: {:?}", errors(&events));
        let text = answer(&events);
        assert!(
            text.starts_with("Delegate said: You said:") && text.ends_with("count the files"),
            "{provider}: {text}"
        );
        assert_eq!(asked(&events), 0, "{provider}: Octet's own tools need no yes");
        let calls: Vec<&str> = events
            .iter()
            .filter_map(|event| match &event.kind {
                EventKind::ToolCall { name, .. } => Some(name.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(calls, ["delegate"], "{provider}");
        let threads = h.client.threads(true).await.unwrap();
        let child =
            threads.iter().find(|other| other.meta.parent.as_deref() == Some(thread.as_str())).unwrap();
        assert_eq!(child.meta.target.provider, "codex", "{provider}");

        // …and to one that runs on the API key itself.
        let events = h.ask(&thread, &format!("[delegate::{provider}] name the folders")).await;
        assert_eq!(answer(&events), "Delegate said: You said: name the folders", "{provider}");
        let children: Vec<_> = h
            .client
            .threads(true)
            .await
            .unwrap()
            .into_iter()
            .filter(|other| other.meta.parent.as_deref() == Some(thread.as_str()))
            .collect();
        assert!(children.iter().any(|child| child.meta.target.provider == provider), "{provider}");
        h.finish().await;
    }
}

/// Every file under `dir` that contains `needle`.
fn files_containing(dir: &Path, needle: &str, found: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            files_containing(&path, needle, found);
        } else if std::fs::read(&path)
            .is_ok_and(|bytes| bytes.windows(needle.len()).any(|window| window == needle.as_bytes()))
        {
            found.push(path);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_api_account_is_added_from_the_command_line_and_its_key_stays_out_of_sight() {
    let h = Harness::start("api-cli").await;
    let api = h.fake_api();
    let key = "sk-octet-cli-secret-777";
    let octet = |args: &[&str], input: &str| {
        use std::io::Write;
        let mut child = Command::new(octet_binary())
            .args(args)
            .current_dir(&h.project)
            .env("OCTET_HOME", h.paths.root())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("could not run octet");
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let output = child.wait_with_output().unwrap();
        let said =
            format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        (output.status.success(), said)
    };

    // A subscription provider takes no key, and an API provider no sign-in.
    let (ok, said) = octet(&["account", "add", "compatible", "--key-stdin"], "x\n");
    assert!(!ok && said.contains("needs the address of the service"), "{said}");
    let (ok, said) =
        octet(&["account", "add", "openai-api", "--key-stdin", "--base-url", &api.base("openai-api")], "\n");
    assert!(!ok && said.contains("No key was given"), "{said}");

    let base = api.base("openai-api");
    let (ok, said) = octet(
        &["account", "add", "openai-api", "--key-stdin", "--base-url", &base, "--label", "test"],
        &format!("{key}\n"),
    );
    assert!(ok, "{said}");
    assert!(
        said.contains("The key works") && said.contains("Connected OpenAI API account \"test\""),
        "{said}"
    );
    assert!(!said.contains(key), "the key is never printed: {said}");

    let accounts = h.client.accounts().await.unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!((accounts[0].provider.as_str(), accounts[0].label.as_str()), ("openai-api", "test"));
    assert_eq!(accounts[0].base_url.as_deref(), Some(base.as_str()));
    let (ok, listed) = octet(&["account", "list"], "");
    assert!(ok && listed.contains("API key") && listed.contains("test"), "{listed}");

    // `octet models` lists what the fake offers (asked in the background).
    let deadline = std::time::Instant::now() + PATIENCE;
    loop {
        let (ok, models) = octet(&["models"], "");
        assert!(ok, "{models}");
        if models.contains("gpt-4o") && models.contains("gpt-5") {
            assert!(!models.contains("text-embedding"), "{models}");
            break;
        }
        assert!(std::time::Instant::now() < deadline, "the models never showed up: {models}");
        std::thread::sleep(std::time::Duration::from_millis(100));
    }

    // The check and the engine's own model list both carried the key.
    assert!(api.requests().iter().filter(|request| request["key"] == key).count() >= 2);

    // A thread on the account works with the stored key.
    let mut h = h;
    let thread = h.thread().await;
    assert_eq!(answer(&h.ask(&thread, "hello").await), "You said: hello");
    assert_eq!(api.chats().pop().unwrap()["key"], key);
    h.wait_idle(&thread).await;

    // The key is in the one place it was stored, and nowhere else under
    // Octet's home: not in the database, not in a log, not in tools.json.
    let mut found = Vec::new();
    files_containing(h.paths.root(), key, &mut found);
    let stored = h.paths.root().join("keys").join(&accounts[0].id);
    assert_eq!(found, vec![stored.clone()], "the key leaked");

    // Removing the account removes the key.
    h.client.remove_account(&accounts[0].id).await.unwrap();
    let deadline = std::time::Instant::now() + PATIENCE;
    while stored.exists() {
        assert!(std::time::Instant::now() < deadline, "the key was left behind");
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    h.finish().await;
}
