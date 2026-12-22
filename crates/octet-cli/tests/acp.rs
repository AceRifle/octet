//! The programs driven through the one ACP adapter (Cursor, OpenCode,
//! GitHub Copilot, Kimi Code, Grok): the real engine and runners, with the
//! fake agent speaking the Agent Client Protocol in their place.

mod common;

use std::process::{Command, Stdio};

use common::*;
use octet_core::event::{ApprovalDecision, ErrorKind, Event, EventKind, StopReason};
use octet_core::model::{PermissionMode, Profile, Target};
use serde_json::Value;

/// One program for each way of being started: `acp`, `--acp`, `--acp --stdio`,
/// `agent stdio`, `exec --output-format acp`, and a separate ACP binary with
/// empty args (`vibe-acp`).
const STARTED_EACH_WAY: [&str; 7] = ["cursor", "opencode", "copilot", "grok", "cline", "droid", "vibe"];

/// A new thread on `target`, already being followed.
async fn thread_on(h: &Harness, target: Target, permission: Option<PermissionMode>) -> String {
    let thread = h.client.create_thread(&h.project, Some(target), None, permission).await.unwrap().meta.id;
    h.client.subscribe(&thread, 0).await.unwrap();
    thread
}

/// What the fake was sent under this method name.
fn sent(h: &Harness, method: &str) -> Vec<Value> {
    h.acp_record()
        .into_iter()
        .filter(|entry| entry["method"] == method)
        .map(|e| e["params"].clone())
        .collect()
}

/// The sessions the fake was asked to open (or continue) for the test's project.
fn sessions(h: &Harness, method: &str) -> Vec<Value> {
    sent(h, method)
        .into_iter()
        .filter(|params| params["cwd"].as_str().is_some_and(|cwd| std::path::Path::new(cwd) == h.project))
        .collect()
}

fn approvals(events: &[Event]) -> Vec<(String, String, String)> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::ApprovalRequest { id, tool, summary, .. } => {
                Some((id.clone(), tool.clone(), summary.clone()))
            }
            _ => None,
        })
        .collect()
}

/// Send a message, answer the question it leads to, and wait for the end
/// of the turn. Gives back the question (tool, summary) and every event.
async fn ask_and_decide(
    h: &mut Harness,
    thread: &str,
    text: &str,
    decision: ApprovalDecision,
) -> ((String, String), Vec<Event>) {
    h.client.send(thread, text).await.unwrap();
    let mut events = h.until(thread, |kind| matches!(kind, EventKind::ApprovalRequest { .. })).await;
    let (id, tool, summary) = approvals(&events).pop().unwrap();
    h.client.approve(thread, &id, decision).await.unwrap();
    events.extend(h.turn(thread).await);
    ((tool, summary), events)
}

fn octet(h: &Harness, args: &[&str]) -> (bool, String) {
    let output = Command::new(octet_binary())
        .args(args)
        .current_dir(&h.project)
        .env("OCTET_HOME", h.paths.root())
        .stdin(Stdio::null())
        .output()
        .expect("could not run octet");
    let said =
        format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    (output.status.success(), said)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_gets_an_answer_on_each_program() {
    for provider in STARTED_EACH_WAY {
        let mut h = Harness::start("acp-answer").await;
        h.account(provider, "main").await;
        let thread = h.thread().await;
        assert_eq!(h.snapshot(&thread).await.meta.target.provider, provider);

        let events = h.ask(&thread, "hello there").await;
        assert_eq!(answer(&events), "You said: hello there", "{provider}");
        assert_eq!(streamed(&events), "You said: hello there", "{provider}");
        assert_eq!(stop_reason(&events), StopReason::Completed, "{provider}");
        assert!(errors(&events).is_empty(), "{provider}: {:?}", errors(&events));

        let snapshot = h.wait_idle(&thread).await;
        assert!(snapshot.meta.backend_session().is_some(), "{provider}: session id not kept");
        let usage = snapshot.usage.expect("the turn reports its usage");
        assert_eq!((usage.context_used, usage.context_window), (Some(930), Some(100_000)), "{provider}");
        assert_eq!(usage.cost_usd, Some(0.002), "{provider}");

        // The stored conversation is made of the canonical events only.
        let history = h.history(&thread).await;
        assert_eq!(count(&history, |kind| matches!(kind, EventKind::UserMessage { .. })), 1);
        assert_eq!(count(&history, |kind| matches!(kind, EventKind::TurnStarted { .. })), 1);
        assert_eq!(count(&history, |kind| matches!(kind, EventKind::AssistantMessage { .. })), 1);
        assert_eq!(count(&history, |kind| matches!(kind, EventKind::TurnCompleted { .. })), 1);
        assert_eq!(count(&history, |kind| kind.is_ephemeral() || matches!(kind, EventKind::Unknown)), 0);
        assert!(
            history.iter().any(|event| matches!(&event.kind,
                EventKind::BackendSession { provider: named, .. } if named == provider)),
            "{provider}"
        );

        // Octet said what it is and offered no file or terminal methods.
        let hello = sent(&h, "initialize");
        assert!(!hello.is_empty(), "{provider}");
        for params in &hello {
            assert_eq!(params["protocolVersion"], 1, "{provider}");
            let offered = &params["clientCapabilities"];
            assert_eq!(offered["fs"]["readTextFile"], false, "{provider}");
            assert_eq!(offered["fs"]["writeTextFile"], false, "{provider}");
            assert_eq!(offered["terminal"], false, "{provider}");
            assert_eq!(params["clientInfo"]["name"], "octet", "{provider}");
        }
        // The session is in the thread's folder and has Octet's tool server.
        let opened = sessions(&h, "session/new");
        assert_eq!(opened.len(), 1, "{provider}: {opened:?}");
        let server = &opened[0]["mcpServers"][0];
        assert_eq!(server["name"], "octet", "{provider}");
        assert!(std::path::Path::new(server["command"].as_str().unwrap()).is_absolute(), "{provider}");
        assert!(server["args"].is_array() && server["env"] == serde_json::json!([]), "{provider}");
        let prompts = sent(&h, "session/prompt");
        assert_eq!(prompts.len(), 1, "{provider}");
        assert_eq!(prompts[0]["prompt"][0]["type"], "text", "{provider}");
        assert_eq!(prompts[0]["sessionId"], opened_session(&h), "{provider}");
        h.finish().await;
    }
}

/// The id the fake gave the one session of the test's project.
fn opened_session(h: &Harness) -> Value {
    let record = h.acp_record();
    let prompt = record.iter().find(|entry| entry["method"] == "session/prompt").expect("a prompt was sent");
    prompt["params"]["sessionId"].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_permission_mode_decides_what_is_asked() {
    let mut h = Harness::start("acp-permission").await;
    h.account("cursor", "main").await;
    let cursor = || Target::new("cursor", "default");

    // Ask every time: a question for the edit and for the command.
    let thread = thread_on(&h, cursor(), Some(PermissionMode::Ask)).await;
    let ((tool, summary), events) =
        ask_and_decide(&mut h, &thread, "[write:notes.txt=hello]", ApprovalDecision::Allow).await;
    assert_eq!(tool, "edit");
    assert!(summary.ends_with("notes.txt"), "{summary}");
    assert_eq!(answer(&events), "Wrote notes.txt.");
    assert_eq!(std::fs::read_to_string(h.project.join("notes.txt")).unwrap(), "hello");
    assert!(
        events.iter().any(|event| matches!(&event.kind, EventKind::ToolCall { name, .. } if name == "edit")),
        "{events:?}"
    );
    assert!(
        events.iter().any(|event| matches!(&event.kind,
            EventKind::ToolResult { output, is_error: false, .. }
                if output.starts_with("Created ") && output.ends_with("+hello"))),
        "{events:?}"
    );
    assert!(
        events.iter().any(|event| matches!(
            &event.kind,
            EventKind::ApprovalResolved { decision: ApprovalDecision::Allow, .. }
        )),
        "{events:?}"
    );

    let (_, events) = ask_and_decide(&mut h, &thread, "[write:no.txt=x]", ApprovalDecision::Deny).await;
    assert_eq!(answer(&events), "Did not write no.txt.");
    assert!(!h.project.join("no.txt").exists(), "a refused edit must not be made");
    // The refused edit was never announced: its result still has a tool call.
    let call = events.iter().position(|event| matches!(&event.kind, EventKind::ToolCall { .. }));
    let result =
        events.iter().position(|event| matches!(&event.kind, EventKind::ToolResult { is_error: true, .. }));
    assert!(call.is_some() && call < result, "{events:?}");

    let ((tool, summary), events) =
        ask_and_decide(&mut h, &thread, "[run]", ApprovalDecision::AllowSession).await;
    assert_eq!((tool.as_str(), summary.as_str()), ("shell", "echo hi"));
    assert_eq!(answer(&events), "The command printed hi.");
    assert!(
        events.iter().any(|event| matches!(&event.kind,
            EventKind::ToolResult { output, is_error: false, .. } if output == "hi")),
        "{events:?}"
    );
    // The three answers, as the program got them.
    let chosen: Vec<Value> = h
        .acp_record()
        .into_iter()
        .filter(|entry| !entry["response"].is_null())
        .map(|entry| entry["result"]["outcome"]["optionId"].clone())
        .collect();
    assert_eq!(chosen, ["allow", "reject", "allow-always"]);

    // Auto-accept edits: the edit goes through, the command is asked about.
    let thread = thread_on(&h, cursor(), Some(PermissionMode::AcceptEdits)).await;
    let events = h.ask(&thread, "[write:auto.txt=1]").await;
    assert!(approvals(&events).is_empty(), "{:?}", approvals(&events));
    assert_eq!(answer(&events), "Wrote auto.txt.");
    assert!(h.project.join("auto.txt").exists());
    let ((tool, _), events) = ask_and_decide(&mut h, &thread, "[run]", ApprovalDecision::Deny).await;
    assert_eq!(tool, "shell");
    assert_eq!(answer(&events), "I did not run the command.");

    // Plan first: the edit is turned down without a question, and the
    // program is put in its own planning mode.
    let thread = thread_on(&h, cursor(), Some(PermissionMode::Plan)).await;
    let events = h.ask(&thread, "[write:plan.txt=1]").await;
    assert!(approvals(&events).is_empty(), "{:?}", approvals(&events));
    assert_eq!(answer(&events), "Did not write plan.txt.");
    assert!(!h.project.join("plan.txt").exists());
    assert_eq!(answer(&h.ask(&thread, "[mode]").await), "mode=plan");

    // Full auto: nothing is asked.
    let thread = thread_on(&h, cursor(), Some(PermissionMode::FullAuto)).await;
    let events = h.ask(&thread, "[write:full.txt=1]").await;
    assert!(approvals(&events).is_empty());
    assert!(h.project.join("full.txt").exists());
    let events = h.ask(&thread, "[run]").await;
    assert!(approvals(&events).is_empty());
    assert_eq!(answer(&events), "The command printed hi.");
    assert_eq!(answer(&h.ask(&thread, "[mode]").await), "mode=agent", "its own mode is left alone");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_can_be_stopped_and_steered() {
    let mut h = Harness::start("acp-stop").await;
    h.account("opencode", "main").await;
    let thread = h.thread().await;

    h.client.send(&thread, "[slow] long job").await.unwrap();
    h.until(&thread, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
    h.client.interrupt(&thread).await.unwrap();
    let events = h.turn(&thread).await;
    assert_eq!(stop_reason(&events), StopReason::Interrupted);
    let session = opened_session(&h);
    assert_eq!(sent(&h, "session/cancel"), [serde_json::json!({ "sessionId": session })]);
    // What it had written so far is kept.
    assert!(answer(&h.history(&thread).await).starts_with("step 1 "));

    // The same session takes the next message.
    let events = h.ask(&thread, "hello").await;
    assert_eq!((stop_reason(&events), answer(&events).as_str()), (StopReason::Completed, "You said: hello"));

    // A message steered into a running turn stops it and goes next.
    h.client.send(&thread, "[slow] another job").await.unwrap();
    h.until(&thread, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
    h.client.steer_text(&thread, "do this instead").await.unwrap();
    assert_eq!(stop_reason(&h.turn(&thread).await), StopReason::Interrupted);
    let events = h.turn(&thread).await;
    assert_eq!(stop_reason(&events), StopReason::Completed);
    assert_eq!(answer(&events), "You said: do this instead");
    assert_eq!(sent(&h, "session/cancel").len(), 2);
    assert_eq!(sessions(&h, "session/new").len(), 1, "one session all along");

    // A question that is open when the turn is stopped is called off.
    h.client.send(&thread, "[run]").await.unwrap();
    h.until(&thread, |kind| matches!(kind, EventKind::ApprovalRequest { .. })).await;
    h.client.interrupt(&thread).await.unwrap();
    assert_eq!(stop_reason(&h.turn(&thread).await), StopReason::Interrupted);
    let last = h.acp_record().into_iter().rfind(|entry| !entry["response"].is_null()).unwrap();
    assert_eq!(last["result"]["outcome"]["outcome"], "cancelled");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_threads_model_and_effort_are_set_on_the_session() {
    let mut h = Harness::start("acp-model").await;
    h.account("cursor", "main").await;

    // Left to the program: nothing is set.
    let thread = h.thread().await;
    assert_eq!(h.snapshot(&thread).await.meta.target.model, "default");
    assert_eq!(answer(&h.ask(&thread, "[model]").await), "model=fake-auto effort=medium");
    assert!(sent(&h, "session/set_config_option").is_empty());

    let mut target = Target::new("cursor", "fake-deep");
    target.effort = Some("high".into());
    let thread = thread_on(&h, target, None).await;
    assert_eq!(answer(&h.ask(&thread, "[model]").await), "model=fake-deep effort=high");
    let session = sessions(&h, "session/new").len();
    assert_eq!(session, 2);
    let set: Vec<(Value, Value)> = sent(&h, "session/set_config_option")
        .into_iter()
        .map(|params| (params["configId"].clone(), params["value"].clone()))
        .collect();
    assert_eq!(set.len(), 2, "{set:?}");
    assert_eq!((set[0].0.as_str(), set[0].1.as_str()), (Some("model"), Some("fake-deep")));
    assert_eq!((set[1].0.as_str(), set[1].1.as_str()), (Some("thinking"), Some("high")));

    // A model the program does not have: said in plain words.
    let thread = thread_on(&h, Target::new("cursor", "no-such-model"), None).await;
    let events = h.ask(&thread, "hello").await;
    assert_eq!(stop_reason(&events), StopReason::Failed);
    let said = errors(&events);
    assert!(
        said.len() == 1 && said[0].1.contains("Cursor does not offer a model called `no-such-model`"),
        "{said:?}"
    );

    // `octet models` lists what the program offers, "Default" first.
    let deadline = std::time::Instant::now() + PATIENCE;
    let listed = loop {
        let (ok, models) = octet(&h, &["models"]);
        assert!(ok, "{models}");
        if models.contains("fake-fast") {
            break models;
        }
        assert!(std::time::Instant::now() < deadline, "the models never showed up: {models}");
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    let at = |word: &str| listed.find(word).unwrap_or_else(|| panic!("`{word}` missing from:\n{listed}"));
    assert!(at("Cursor") < at("default") && at("default") < at("fake-auto"), "{listed}");
    assert!(at("fake-auto") < at("fake-fast") && at("fake-fast") < at("fake-deep"), "{listed}");
    assert!(listed.contains("effort: low, medium, high"), "{listed}");
    let catalog = h.client.catalog(false).await.unwrap();
    let models = &catalog.iter().find(|entry| entry.provider == "cursor").unwrap().models;
    assert_eq!(
        (models[0].id.as_str(), models[0].name.as_str(), models[0].is_default),
        ("default", "Default", true)
    );
    h.finish().await;

    // A program that still lists its models the older way.
    let mut h = Harness::start("acp-model-old").await;
    h.acp_switches("old");
    h.account("opencode", "main").await;
    let mut target = Target::new("opencode", "fake-fast");
    target.effort = Some("high".into());
    let thread = thread_on(&h, target, Some(PermissionMode::Plan)).await;
    assert_eq!(answer(&h.ask(&thread, "[model]").await), "model=fake-fast effort=none");
    assert_eq!(answer(&h.ask(&thread, "[mode]").await), "mode=plan");
    let session = opened_session(&h);
    assert_eq!(
        sent(&h, "session/set_model"),
        [serde_json::json!({ "sessionId": session, "modelId": "fake-fast" })]
    );
    assert_eq!(sent(&h, "session/set_mode"), [serde_json::json!({ "sessionId": session, "modeId": "plan" })]);
    assert!(sent(&h, "session/set_config_option").is_empty());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_is_continued_after_a_restart() {
    // The program can pick a session up again.
    let mut h = Harness::start("acp-resume").await;
    h.acp_switches("resume");
    h.account("cursor", "main").await;
    let thread = h.thread().await;
    h.ask(&thread, "remember the blue door").await;
    let before = answer(&h.ask(&thread, "[session]").await);
    assert!(before.ends_with("resumed=false"), "{before}");
    h.restart_runner(&thread).await;
    let after = answer(&h.ask(&thread, "[session]").await);
    assert_eq!(after, before.replace("resumed=false", "resumed=true"));
    let resumed = sessions(&h, "session/resume");
    assert_eq!(resumed.len(), 1);
    assert_eq!(format!("session={} resumed=true", resumed[0]["sessionId"].as_str().unwrap()), after);
    assert_eq!(resumed[0]["mcpServers"][0]["name"], "octet");
    assert!(sent(&h, "session/load").is_empty());
    // It knows the conversation already: nothing is told again.
    assert_eq!(answer(&h.ask(&thread, "and now").await), "You said: and now");
    h.finish().await;

    // The program can only load a session, replaying all of it.
    let mut h = Harness::start("acp-load").await;
    h.acp_switches("load replay");
    h.account("cursor", "main").await;
    let thread = h.thread().await;
    h.ask(&thread, "remember the blue door").await;
    h.restart_runner(&thread).await;
    let after = answer(&h.ask(&thread, "[session]").await);
    assert!(after.ends_with("resumed=true"), "{after}");
    assert_eq!(sessions(&h, "session/load").len(), 1);
    assert_eq!(sessions(&h, "session/new").len(), 1);
    assert_eq!(answer(&h.ask(&thread, "and now").await), "You said: and now");
    // The replayed conversation is not in the thread a second time.
    let history = h.history(&thread).await;
    let told = |text: &str| {
        count(
            &history,
            |kind| matches!(kind, EventKind::AssistantMessage { text: said } if said.contains(text)),
        )
    };
    assert_eq!(told("You said: remember the blue door"), 1, "{history:?}");
    assert_eq!(count(&history, |kind| matches!(kind, EventKind::AssistantMessage { .. })), 3);
    h.finish().await;

    // The program can do neither: a fresh session is told what was said.
    let mut h = Harness::start("acp-fresh").await;
    h.account("cursor", "main").await;
    let thread = h.thread().await;
    h.ask(&thread, "remember the blue door").await;
    h.restart_runner(&thread).await;
    let events = h.ask(&thread, "and now").await;
    assert_eq!(stop_reason(&events), StopReason::Completed);
    let text = answer(&events);
    assert!(text.contains("remember the blue door") && text.contains("and now"), "not briefed: {text}");
    assert_eq!(sessions(&h, "session/new").len(), 2);
    assert!(sent(&h, "session/load").is_empty() && sent(&h, "session/resume").is_empty());
    h.finish().await;

    // The session is gone on the program's side: the same.
    let mut h = Harness::start("acp-gone").await;
    h.acp_switches("resume");
    h.account("cursor", "main").await;
    let thread = h.thread().await;
    h.ask(&thread, "remember the blue door").await;
    h.restart_runner(&thread).await;
    std::fs::remove_dir_all(h.acp_home().join("sessions")).unwrap();
    let events = h.ask(&thread, "and now").await;
    assert_eq!(stop_reason(&events), StopReason::Completed);
    assert!(answer(&events).contains("remember the blue door"), "not briefed: {}", answer(&events));
    assert!(
        events.iter().any(|event| matches!(&event.kind,
            EventKind::Info { text } if text.contains("Could not reopen the earlier Cursor session"))),
        "{events:?}"
    );
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_in_is_asked_for_and_done_with_the_programs_own_command() {
    // Not signed in: the thread says what to do.
    let mut h = Harness::start("acp-signed-out").await;
    h.signed_out_account("cursor", "main").await;
    let thread = h.thread().await;
    let events = h.ask(&thread, "hello").await;
    assert_eq!(stop_reason(&events), StopReason::Failed);
    assert_eq!(
        errors(&events),
        [(ErrorKind::Auth, "Sign in to Cursor first, in Settings → Accounts, or in a terminal with: `octet account add cursor`".to_string())]
    );
    // Its model list is the one entry that leaves the choice to the program.
    let catalog = h.client.catalog(true).await.unwrap();
    assert_eq!(catalog[0].models.len(), 1);
    // Signed in meanwhile: the next message works.
    // (A new session, so it is told what was said before.)
    std::fs::write(h.acp_home().join("fake-login.json"), "{}").unwrap();
    let events = h.ask(&thread, "hello again").await;
    assert_eq!(stop_reason(&events), StopReason::Completed);
    assert!(answer(&events).ends_with("hello again"), "{}", answer(&events));
    // A sign-in that ran out in the middle of a conversation.
    let events = h.ask(&thread, "[auth]").await;
    assert_eq!(errors(&events).first().map(|(kind, _)| *kind), Some(ErrorKind::Auth));
    h.finish().await;

    // `octet account add` runs the program's own sign-in command.
    let h = Harness::start("acp-sign-in").await;
    let (ok, said) = octet(&h, &["account", "add", "opencode"]);
    assert!(ok, "{said}");
    assert!(said.contains("Octet has not been tried with the real OpenCode program yet"), "{said}");
    assert!(said.contains("https://github.com/AceRifle/octet/issues"), "{said}");
    assert!(said.contains("Signed in as fake@example.com"), "its own sign-in ran: {said}");
    assert!(said.contains("Connected OpenCode account \"OpenCode\""), "{said}");
    assert!(h.acp_home().join("fake-login.json").is_file());

    let accounts = h.client.accounts().await.unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].provider, "opencode");
    assert_eq!(accounts[0].profile_dir, None, "one sign-in for the whole computer");
    assert_eq!(accounts[0].identity.as_deref(), Some("signed in on this computer (Fake Agent 1.0)"));
    let (ok, listed) = octet(&h, &["account", "list"]);
    assert!(
        ok && listed.contains("opencode") && listed.contains("not yet tried with the real program"),
        "{listed}"
    );

    // One sign-in per computer: a second account is refused in plain words.
    let (ok, said) = octet(&h, &["account", "add", "opencode"]);
    assert!(!ok, "{said}");
    assert!(
        said.contains("OpenCode is connected already")
            && said.contains("keeps one sign-in for the whole computer"),
        "{said}"
    );
    assert_eq!(h.client.accounts().await.unwrap().len(), 1);

    // Kimi Code documents a folder of its own per login: several accounts.
    for label in ["Kimi Code", "Kimi Code 2"] {
        let (ok, said) = octet(&h, &["account", "add", "moonshot"]);
        assert!(ok && said.contains(&format!("Connected Kimi Code account \"{label}\"")), "{said}");
    }
    let accounts = h.client.accounts().await.unwrap();
    let kimi: Vec<_> = accounts.iter().filter(|account| account.provider == "kimi").collect();
    assert_eq!(kimi.len(), 2);
    assert!(kimi.iter().all(|account| account
        .profile_dir
        .as_ref()
        .is_some_and(|dir| dir.join("fake-login.json").is_file())));
    assert_ne!(kimi[0].profile_dir, kimi[1].profile_dir);

    // A thread on the account that was just added works, in its own folder.
    let mut h = h;
    let thread = thread_on(&h, Target::new("kimi", "default"), None).await;
    let said = answer(&h.ask(&thread, "[env]").await);
    assert!(said.contains(&format!("profile={}", kimi[0].profile_dir.as_ref().unwrap().display())), "{said}");

    // The engine takes these programs as subscriptions only.
    let refused = h
        .client
        .add_account(octet_engine::NewAccount {
            provider: "grok".into(),
            kind: octet_core::model::AccountKind::ApiKey,
            label: "key".into(),
            id: None,
            profile_dir: None,
            identity: None,
            base_url: None,
        })
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("Grok is used by signing in with your subscription"), "{refused}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn running_out_moves_a_profile_thread_to_the_next_row() {
    let rows = || vec![Target::new("cursor", "default"), Target::new("claude", "sonnet")];

    // The program answers a message with "usage limit": the thread moves to
    // the profile's next row there and then.
    let mut h = Harness::start("acp-limit").await;
    h.account("cursor", "c1").await;
    let claude = h.account("claude", "k1").await;
    h.client.put_profile(Profile { alias: "coder".into(), rows: rows(), accounts: None }).await.unwrap();
    let thread = h.client.create_profile_thread(&h.project, "coder", None).await.unwrap().meta.id;
    h.client.subscribe(&thread, 0).await.unwrap();
    assert_eq!(answer(&h.ask(&thread, "[model]").await), "model=fake-auto effort=medium");

    let events = h.ask(&thread, "[limit] fix the bug").await;
    assert!(
        events.iter().any(|event| matches!(&event.kind,
            EventKind::Info { text } if text.contains("ran out of usage. Carrying on with claude"))),
        "{events:?}"
    );
    assert!(
        events.iter().any(|event| matches!(&event.kind,
            EventKind::TargetChanged { target } if target.provider == "claude")),
        "{events:?}"
    );
    let moved = h.snapshot(&thread).await;
    assert_eq!(
        (moved.meta.target.provider.as_str(), moved.meta.account.as_deref()),
        ("claude", Some(claude.id.as_str()))
    );
    assert_eq!(moved.meta.profile.as_deref(), Some("coder"));
    // (The message went on to the fake Claude Code marker and all, so that
    // one "ran out" too. Below, only the ACP account is out of usage.)
    assert_eq!(stop_reason(&events), StopReason::Failed);
    h.finish().await;

    let mut h = Harness::start("acp-limit-moved").await;
    let cursor = h.account("cursor", "c1").await;
    h.account("claude", "k1").await;
    h.client.put_profile(Profile { alias: "coder".into(), rows: rows(), accounts: None }).await.unwrap();
    let thread = h.client.create_profile_thread(&h.project, "coder", None).await.unwrap().meta.id;
    h.client.subscribe(&thread, 0).await.unwrap();
    assert_eq!(answer(&h.ask(&thread, "the door is blue").await), "You said: the door is blue");
    h.set_limited(&cursor, true);
    let events = h.ask(&thread, "fix the bug").await;
    assert_eq!(stop_reason(&events), StopReason::Completed, "{events:?}");
    let text = answer(&events);
    assert!(text.contains("fix the bug") && text.contains("the door is blue"), "not handed over: {text}");
    assert_eq!(h.snapshot(&thread).await.meta.target.provider, "claude");

    h.finish().await;

    // Running out half-way through an answer: the next row carries on.
    let mut h = Harness::start("acp-limit-midway").await;
    let cursor = h.account("cursor", "c1").await;
    h.account("claude", "k1").await;
    h.client.put_profile(Profile { alias: "coder".into(), rows: rows(), accounts: None }).await.unwrap();
    let again = h.client.create_profile_thread(&h.project, "coder", None).await.unwrap().meta.id;
    h.client.subscribe(&again, 0).await.unwrap();
    h.hold(true);
    h.client.send(&again, "[slow] long job").await.unwrap();
    h.until(&again, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
    h.set_limited(&cursor, true);
    h.hold(false);
    let events = h.turn(&again).await;
    assert_eq!(stop_reason(&events), StopReason::Completed, "{events:?}");
    let text = answer(&events);
    assert!(text.contains("Took over:") && text.contains("long job"), "not carried on: {text}");
    h.finish().await;

    // Without anywhere to go, running out is said as what it is.
    let mut h = Harness::start("acp-limit-alone").await;
    h.account("cursor", "c1").await;
    let thread = h.thread().await;
    let events = h.ask(&thread, "[limit] fix the bug").await;
    assert_eq!(stop_reason(&events), StopReason::Failed);
    assert_eq!(errors(&events).first().map(|(kind, _)| *kind), Some(ErrorKind::Limit));
    // The other ways a turn can end.
    let events = h.ask(&thread, "[stop:refusal]").await;
    assert_eq!(stop_reason(&events), StopReason::Failed);
    assert_eq!(errors(&events), [(ErrorKind::Other, "The AI declined to answer this.".to_string())]);
    let events = h.ask(&thread, "[stop:max_tokens]").await;
    assert_eq!(stop_reason(&events), StopReason::Completed);
    assert!(
        events
            .iter()
            .any(|event| matches!(&event.kind, EventKind::Info { text } if text.contains("length limit"))),
        "{events:?}"
    );
    let events = h.ask(&thread, "[think] hard").await;
    assert_eq!(
        count(&events, |kind| matches!(kind, EventKind::Reasoning { text } if text == "Let me think.")),
        1
    );
    // The program dying in the middle of a turn is an error, not a hang.
    let events = h.ask(&thread, "[crash]").await;
    assert_eq!(stop_reason(&events), StopReason::Failed);
    assert!(
        errors(&events).iter().any(|(_, message)| message.contains("simulated crash")),
        "{:?}",
        errors(&events)
    );
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sub_agents_work_from_and_on_an_acp_program() {
    let mut h = Harness::start("acp-delegate").await;
    h.account("cursor", "main").await;
    h.account("codex", "work").await;
    let thread = thread_on(&h, Target::new("cursor", "default"), None).await;

    // The AI on the ACP program hands a job to a reviewer on another provider.
    let text = answer(&h.ask(&thread, "[delegate:code-reviewer:codex] [access] look at this").await);
    assert!(text.starts_with("Delegate said:") && text.contains("access=read-only"), "{text}");
    let threads = h.client.threads(true).await.unwrap();
    let child = threads.iter().find(|other| other.meta.parent.as_deref() == Some(thread.as_str())).unwrap();
    assert_eq!(child.meta.target.provider, "codex");

    // A reviewer on the ACP program itself may only look: the program is
    // put in a mode of its own that changes nothing, and an edit it asks
    // for anyway is turned down without a question.
    let text = answer(&h.ask(&thread, "[delegate:code-reviewer:cursor] [access] look again").await);
    assert!(text.starts_with("Delegate said:") && text.contains("access=read-only"), "{text}");
    let text = answer(&h.ask(&thread, "[delegate:code-reviewer:cursor] [write:sneaky.txt=1]").await);
    assert!(text.contains("Did not write sneaky.txt."), "{text}");
    assert!(!h.project.join("sneaky.txt").exists());

    // Nor may it run a command that does more than look, even where
    // nothing is asked: in Full auto the command is turned down, and one
    // that only looks runs.
    let auto = thread_on(&h, Target::new("cursor", "default"), Some(PermissionMode::FullAuto)).await;
    let events = h.ask(&auto, "[delegate:code-reviewer:cursor] [run:rm -rf build]").await;
    assert!(approvals(&events).is_empty());
    assert!(answer(&events).contains("I did not run the command."), "{}", answer(&events));
    let events = h.ask(&auto, "[delegate:code-reviewer:cursor] [run:git status]").await;
    assert!(answer(&events).contains("The command printed hi."), "{}", answer(&events));
    // The thread itself, which may change things, runs what it likes there.
    assert_eq!(answer(&h.ask(&auto, "[run:rm -rf build]").await), "The command printed hi.");
    let answers: Vec<(Value, Value)> = h
        .acp_record()
        .into_iter()
        .filter(|entry| !entry["response"].is_null())
        .map(|entry| entry["result"]["outcome"]["optionId"].clone())
        .zip(["reject", "reject", "allow", "allow"].map(Value::from))
        .collect();
    assert_eq!(answers.len(), 4, "{answers:?}");
    assert!(answers.iter().all(|(got, expected)| got == expected), "{answers:?}");
    h.finish().await;
}

/// What the run of the fake that served the test's project was sent, in
/// order: (method, params). The newest run when there were several.
fn served(h: &Harness) -> Vec<(String, Value)> {
    let record = h.acp_record();
    let run = record
        .iter()
        .rfind(|entry| {
            entry["method"] == "session/new"
                && entry["params"]["cwd"].as_str().is_some_and(|cwd| std::path::Path::new(cwd) == h.project)
        })
        .map(|entry| entry["run"].clone())
        .expect("no session was asked for in the project");
    record
        .into_iter()
        .filter(|entry| entry["run"] == run && entry["method"].is_string())
        .map(|entry| (entry["method"].as_str().unwrap().to_string(), entry["params"].clone()))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_is_asked_to_pick_up_the_login_it_keeps() {
    let methods = |h: &Harness| served(h).into_iter().map(|(method, _)| method).collect::<Vec<_>>();
    let sign_in_first = (
        ErrorKind::Auth,
        "Sign in to Cursor first, in Settings → Accounts, or in a terminal with: `octet account add cursor`"
            .to_string(),
    );

    // A program that wants `authenticate` before it opens a session.
    let mut h = Harness::start("acp-handshake").await;
    h.acp_switches("handshake");
    h.account("cursor", "main").await;
    let thread = h.thread().await;
    let events = h.ask(&thread, "hello").await;
    assert_eq!((stop_reason(&events), answer(&events).as_str()), (StopReason::Completed, "You said: hello"));
    assert_eq!(
        methods(&h),
        ["initialize", "session/new", "authenticate", "session/new", "session/prompt"],
        "one `authenticate`, with the advertised method, before the session that worked"
    );
    let asked: Vec<Value> =
        served(&h).into_iter().filter(|(method, _)| method == "authenticate").map(|(_, p)| p).collect();
    assert_eq!(asked, [serde_json::json!({ "methodId": "fake_login" })]);
    // Its models were read through the same handshake.
    let deadline = std::time::Instant::now() + PATIENCE;
    while !h.client.catalog(false).await.unwrap()[0].models.iter().any(|model| model.id == "fake-fast") {
        assert!(std::time::Instant::now() < deadline, "the models never showed up");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    // A continued session goes through it as well.
    h.acp_switches("handshake resume");
    h.restart_runner(&thread).await;
    let said = answer(&h.ask(&thread, "[session]").await);
    assert!(said.ends_with("resumed=true"), "{said}");
    assert_eq!(sent(&h, "session/resume").len(), 2, "refused, then continued");
    h.finish().await;

    // Never signed in: one try, then the user is told what to do.
    let mut h = Harness::start("acp-handshake-refused").await;
    h.acp_switches("auth");
    h.account("cursor", "main").await;
    let thread = h.thread().await;
    let events = h.ask(&thread, "hello").await;
    assert_eq!(stop_reason(&events), StopReason::Failed);
    assert_eq!(errors(&events), std::slice::from_ref(&sign_in_first));
    assert_eq!(methods(&h), ["initialize", "session/new", "authenticate"]);
    h.finish().await;

    // The only sign-in it offers needs a terminal: Octet does not try it.
    let mut h = Harness::start("acp-handshake-terminal").await;
    h.acp_switches("handshake terminalauth");
    h.account("cursor", "main").await;
    let thread = h.thread().await;
    let events = h.ask(&thread, "hello").await;
    assert_eq!(stop_reason(&events), StopReason::Failed);
    assert_eq!(errors(&events), [sign_in_first]);
    assert_eq!(methods(&h), ["initialize", "session/new"]);
    assert!(sent(&h, "authenticate").is_empty());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_speaks_a_newer_protocol_is_not_guessed_at() {
    let mut h = Harness::start("acp-newer").await;
    h.acp_switches("newer");
    h.account("grok", "main").await;
    let thread = h.thread().await;
    let events = h.ask(&thread, "hello").await;
    assert_eq!(stop_reason(&events), StopReason::Failed);
    let said = errors(&events);
    assert!(
        said.len() == 1
            && said[0].1.contains("This version of Grok speaks a newer protocol than Octet understands"),
        "{said:?}"
    );
    assert!(sent(&h, "session/new").is_empty(), "nothing more is asked of it");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn kiro_runs_over_acp_with_sign_in_hint_and_untried_notice() {
    // Signed out: the thread surfaces Kiro's sign-in hint.
    let mut h = Harness::start("acp-kiro-signed-out").await;
    h.signed_out_account("kiro", "main").await;
    let thread = h.thread().await;
    let events = h.ask(&thread, "hello").await;
    assert_eq!(stop_reason(&events), StopReason::Failed);
    assert_eq!(
        errors(&events),
        [(
            ErrorKind::Auth,
            "Sign in to Kiro first, in Settings → Accounts, or in a terminal with: `octet account add kiro`"
                .to_string(),
        )]
    );
    h.finish().await;

    // `octet account add kiro` runs `kiro-cli login`, surfaces `untried: true`,
    // keeps one computer-wide login, and then drives `kiro-cli acp` end-to-end.
    let mut h = Harness::start("acp-kiro").await;
    let (ok, said) = octet(&h, &["account", "add", "kiro"]);
    assert!(ok, "{said}");
    assert!(said.contains("Octet has not been tried with the real Kiro program yet"), "{said}");
    assert!(said.contains("https://github.com/AceRifle/octet/issues"), "{said}");
    assert!(said.contains("Signed in as fake@example.com"), "its own sign-in ran: {said}");
    assert!(said.contains("Connected Kiro account \"Kiro\""), "{said}");
    assert!(h.acp_home().join("fake-login.json").is_file());

    let accounts = h.client.accounts().await.unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].provider, "kiro");
    assert_eq!(accounts[0].profile_dir, None, "one sign-in for the whole computer");
    let (ok, listed) = octet(&h, &["account", "list"]);
    assert!(
        ok && listed.contains("kiro") && listed.contains("not yet tried with the real program"),
        "{listed}"
    );

    let (ok, second) = octet(&h, &["account", "add", "kiro-cli"]);
    assert!(!ok, "{second}");
    assert!(
        second.contains("Kiro is connected already")
            && second.contains("keeps one sign-in for the whole computer"),
        "{second}"
    );

    let thread = h.thread().await;
    assert_eq!(h.snapshot(&thread).await.meta.target.provider, "kiro");
    let events = h.ask(&thread, "hello kiro").await;
    assert_eq!(answer(&events), "You said: hello kiro");
    assert_eq!(streamed(&events), "You said: hello kiro");
    assert_eq!(stop_reason(&events), StopReason::Completed);
    assert!(errors(&events).is_empty(), "{:?}", errors(&events));

    let snapshot = h.wait_idle(&thread).await;
    assert!(snapshot.meta.backend_session().is_some(), "session id not kept");
    let usage = snapshot.usage.expect("the turn reports its usage");
    assert_eq!((usage.context_used, usage.context_window), (Some(930), Some(100_000)));
    assert_eq!(usage.cost_usd, Some(0.002));

    assert!(!sent(&h, "initialize").is_empty());
    assert_eq!(sessions(&h, "session/new").len(), 1);
    assert_eq!(sent(&h, "session/prompt").len(), 1);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cline_runs_over_acp_with_sign_in_hint_and_untried_notice() {
    // Signed out: the thread surfaces Cline's sign-in hint.
    let mut h = Harness::start("acp-cline-signed-out").await;
    h.signed_out_account("cline", "main").await;
    let thread = h.thread().await;
    let events = h.ask(&thread, "hello").await;
    assert_eq!(stop_reason(&events), StopReason::Failed);
    assert_eq!(
        errors(&events),
        [(
            ErrorKind::Auth,
            "Sign in to Cline first, in Settings → Accounts, or in a terminal with: `octet account add cline`"
                .to_string(),
        )]
    );
    h.finish().await;

    // `octet account add cline` runs `cline auth`, surfaces `untried: true`,
    // keeps one computer-wide login, and then drives `cline --acp` end-to-end.
    let mut h = Harness::start("acp-cline").await;
    let (ok, said) = octet(&h, &["account", "add", "cline"]);
    assert!(ok, "{said}");
    assert!(said.contains("Octet has not been tried with the real Cline program yet"), "{said}");
    assert!(said.contains("https://github.com/AceRifle/octet/issues"), "{said}");
    assert!(said.contains("Signed in as fake@example.com"), "its own sign-in ran: {said}");
    assert!(said.contains("Connected Cline account \"Cline\""), "{said}");
    assert!(h.acp_home().join("fake-login.json").is_file());

    let accounts = h.client.accounts().await.unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].provider, "cline");
    assert_eq!(accounts[0].profile_dir, None, "one sign-in for the whole computer");
    let (ok, listed) = octet(&h, &["account", "list"]);
    assert!(
        ok && listed.contains("cline") && listed.contains("not yet tried with the real program"),
        "{listed}"
    );

    let (ok, second) = octet(&h, &["account", "add", "cline-cli"]);
    assert!(!ok, "{second}");
    assert!(
        second.contains("Cline is connected already")
            && second.contains("keeps one sign-in for the whole computer"),
        "{second}"
    );

    let thread = h.thread().await;
    assert_eq!(h.snapshot(&thread).await.meta.target.provider, "cline");
    let events = h.ask(&thread, "hello cline").await;
    assert_eq!(answer(&events), "You said: hello cline");
    assert_eq!(streamed(&events), "You said: hello cline");
    assert_eq!(stop_reason(&events), StopReason::Completed);
    assert!(errors(&events).is_empty(), "{:?}", errors(&events));

    let snapshot = h.wait_idle(&thread).await;
    assert!(snapshot.meta.backend_session().is_some(), "session id not kept");
    let usage = snapshot.usage.expect("the turn reports its usage");
    assert_eq!((usage.context_used, usage.context_window), (Some(930), Some(100_000)));
    assert_eq!(usage.cost_usd, Some(0.002));

    assert!(!sent(&h, "initialize").is_empty());
    assert_eq!(sessions(&h, "session/new").len(), 1);
    assert_eq!(sent(&h, "session/prompt").len(), 1);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn kilo_runs_over_acp_with_sign_in_hint_and_untried_notice() {
    // Signed out: the thread surfaces Kilo Code's sign-in hint.
    let mut h = Harness::start("acp-kilo-signed-out").await;
    h.signed_out_account("kilo", "main").await;
    let thread = h.thread().await;
    let events = h.ask(&thread, "hello").await;
    assert_eq!(stop_reason(&events), StopReason::Failed);
    assert_eq!(
        errors(&events),
        [(
            ErrorKind::Auth,
            "Sign in to Kilo Code first, in Settings → Accounts, or in a terminal with: `octet account add kilo`"
                .to_string(),
        )]
    );
    h.finish().await;

    // `octet account add kilo` runs `kilo auth login`, surfaces `untried: true`,
    // keeps one computer-wide login, and then drives `kilo acp` end-to-end.
    let mut h = Harness::start("acp-kilo").await;
    let (ok, said) = octet(&h, &["account", "add", "kilo"]);
    assert!(ok, "{said}");
    assert!(said.contains("Octet has not been tried with the real Kilo Code program yet"), "{said}");
    assert!(said.contains("https://github.com/AceRifle/octet/issues"), "{said}");
    assert!(said.contains("Signed in as fake@example.com"), "its own sign-in ran: {said}");
    assert!(said.contains("Connected Kilo Code account \"Kilo Code\""), "{said}");
    assert!(h.acp_home().join("fake-login.json").is_file());

    let accounts = h.client.accounts().await.unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].provider, "kilo");
    assert_eq!(accounts[0].profile_dir, None, "one sign-in for the whole computer");
    let (ok, listed) = octet(&h, &["account", "list"]);
    assert!(
        ok && listed.contains("kilo") && listed.contains("not yet tried with the real program"),
        "{listed}"
    );

    let (ok, second) = octet(&h, &["account", "add", "kilocode"]);
    assert!(!ok, "{second}");
    assert!(
        second.contains("Kilo Code is connected already")
            && second.contains("keeps one sign-in for the whole computer"),
        "{second}"
    );

    let thread = h.thread().await;
    assert_eq!(h.snapshot(&thread).await.meta.target.provider, "kilo");
    let events = h.ask(&thread, "hello kilo").await;
    assert_eq!(answer(&events), "You said: hello kilo");
    assert_eq!(streamed(&events), "You said: hello kilo");
    assert_eq!(stop_reason(&events), StopReason::Completed);
    assert!(errors(&events).is_empty(), "{:?}", errors(&events));

    let snapshot = h.wait_idle(&thread).await;
    assert!(snapshot.meta.backend_session().is_some(), "session id not kept");
    let usage = snapshot.usage.expect("the turn reports its usage");
    assert_eq!((usage.context_used, usage.context_window), (Some(930), Some(100_000)));
    assert_eq!(usage.cost_usd, Some(0.002));

    assert!(!sent(&h, "initialize").is_empty());
    assert_eq!(sessions(&h, "session/new").len(), 1);
    assert_eq!(sent(&h, "session/prompt").len(), 1);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn hermes_runs_over_acp_with_sign_in_hint_and_untried_notice() {
    // Signed out: the thread surfaces Hermes's sign-in hint.
    let mut h = Harness::start("acp-hermes-signed-out").await;
    h.signed_out_account("hermes", "main").await;
    let thread = h.thread().await;
    let events = h.ask(&thread, "hello").await;
    assert_eq!(stop_reason(&events), StopReason::Failed);
    assert_eq!(
        errors(&events),
        [(
            ErrorKind::Auth,
            "Sign in to Hermes first, in Settings → Accounts, or in a terminal with: `octet account add hermes`"
                .to_string(),
        )]
    );
    h.finish().await;

    // `octet account add hermes` runs `hermes setup`, surfaces `untried: true`,
    // keeps one computer-wide login, and then drives `hermes acp` end-to-end.
    let mut h = Harness::start("acp-hermes").await;
    let (ok, said) = octet(&h, &["account", "add", "hermes"]);
    assert!(ok, "{said}");
    assert!(said.contains("Octet has not been tried with the real Hermes program yet"), "{said}");
    assert!(said.contains("https://github.com/AceRifle/octet/issues"), "{said}");
    assert!(said.contains("Signed in as fake@example.com"), "its own sign-in ran: {said}");
    assert!(said.contains("Connected Hermes account \"Hermes\""), "{said}");
    assert!(h.acp_home().join("fake-login.json").is_file());

    let accounts = h.client.accounts().await.unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].provider, "hermes");
    assert_eq!(accounts[0].profile_dir, None, "one sign-in for the whole computer");
    let (ok, listed) = octet(&h, &["account", "list"]);
    assert!(
        ok && listed.contains("hermes") && listed.contains("not yet tried with the real program"),
        "{listed}"
    );

    let (ok, second) = octet(&h, &["account", "add", "hermes-agent"]);
    assert!(!ok, "{second}");
    assert!(
        second.contains("Hermes is connected already")
            && second.contains("keeps one sign-in for the whole computer"),
        "{second}"
    );

    let thread = h.thread().await;
    assert_eq!(h.snapshot(&thread).await.meta.target.provider, "hermes");
    let events = h.ask(&thread, "hello hermes").await;
    assert_eq!(answer(&events), "You said: hello hermes");
    assert_eq!(streamed(&events), "You said: hello hermes");
    assert_eq!(stop_reason(&events), StopReason::Completed);
    assert!(errors(&events).is_empty(), "{:?}", errors(&events));

    let snapshot = h.wait_idle(&thread).await;
    assert!(snapshot.meta.backend_session().is_some(), "session id not kept");
    let usage = snapshot.usage.expect("the turn reports its usage");
    assert_eq!((usage.context_used, usage.context_window), (Some(930), Some(100_000)));
    assert_eq!(usage.cost_usd, Some(0.002));

    assert!(!sent(&h, "initialize").is_empty());
    assert_eq!(sessions(&h, "session/new").len(), 1);
    assert_eq!(sent(&h, "session/prompt").len(), 1);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn droid_runs_over_acp_with_sign_in_hint_and_untried_notice() {
    // Signed out: the thread surfaces Factory Droid's sign-in hint.
    let mut h = Harness::start("acp-droid-signed-out").await;
    h.signed_out_account("droid", "main").await;
    let thread = h.thread().await;
    let events = h.ask(&thread, "hello").await;
    assert_eq!(stop_reason(&events), StopReason::Failed);
    assert_eq!(
        errors(&events),
        [(
            ErrorKind::Auth,
            "Sign in to Factory Droid first, in Settings → Accounts, or in a terminal with: `octet account add droid`"
                .to_string(),
        )]
    );
    h.finish().await;

    // `octet account add droid` starts `droid` with empty `sign_in_args`,
    // surfaces `untried: true`, keeps one computer-wide login, and then drives
    // `droid exec --output-format acp` end-to-end.
    let mut h = Harness::start("acp-droid").await;
    let output = Command::new(octet_binary())
        .args(["account", "add", "droid"])
        .current_dir(&h.project)
        .env("OCTET_HOME", h.paths.root())
        .env("OCTET_FAKE_ACP_HOME", h.acp_home())
        .stdin(Stdio::null())
        .output()
        .expect("could not run octet");
    let said =
        format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success(), "{said}");
    assert!(said.contains("Octet has not been tried with the real Factory Droid program yet"), "{said}");
    assert!(said.contains("https://github.com/AceRifle/octet/issues"), "{said}");
    assert!(said.contains("Signed in as fake@example.com"), "its own sign-in ran: {said}");
    assert!(said.contains("Connected Factory Droid account \"Factory Droid\""), "{said}");
    assert!(h.acp_home().join("fake-login.json").is_file());

    let accounts = h.client.accounts().await.unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].provider, "droid");
    assert_eq!(accounts[0].profile_dir, None, "one sign-in for the whole computer");
    let (ok, listed) = octet(&h, &["account", "list"]);
    assert!(
        ok && listed.contains("droid") && listed.contains("not yet tried with the real program"),
        "{listed}"
    );

    let (ok, second) = octet(&h, &["account", "add", "factory"]);
    assert!(!ok, "{second}");
    assert!(
        second.contains("Factory Droid is connected already")
            && second.contains("keeps one sign-in for the whole computer"),
        "{second}"
    );

    let thread = h.thread().await;
    assert_eq!(h.snapshot(&thread).await.meta.target.provider, "droid");
    let events = h.ask(&thread, "hello droid").await;
    assert_eq!(answer(&events), "You said: hello droid");
    assert_eq!(streamed(&events), "You said: hello droid");
    assert_eq!(stop_reason(&events), StopReason::Completed);
    assert!(errors(&events).is_empty(), "{:?}", errors(&events));

    let snapshot = h.wait_idle(&thread).await;
    assert!(snapshot.meta.backend_session().is_some(), "session id not kept");
    let usage = snapshot.usage.expect("the turn reports its usage");
    assert_eq!((usage.context_used, usage.context_window), (Some(930), Some(100_000)));
    assert_eq!(usage.cost_usd, Some(0.002));

    assert!(!sent(&h, "initialize").is_empty());
    assert_eq!(sessions(&h, "session/new").len(), 1);
    assert_eq!(sent(&h, "session/prompt").len(), 1);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn vibe_runs_over_acp_with_sign_in_hint_and_untried_notice() {
    // Signed out: the thread surfaces Mistral Vibe's sign-in hint.
    let mut h = Harness::start("acp-vibe-signed-out").await;
    h.signed_out_account("vibe", "main").await;
    let thread = h.thread().await;
    let events = h.ask(&thread, "hello").await;
    assert_eq!(stop_reason(&events), StopReason::Failed);
    assert_eq!(
        errors(&events),
        [(
            ErrorKind::Auth,
            "Sign in to Mistral Vibe first, in Settings → Accounts, or in a terminal with: `octet account add vibe`"
                .to_string(),
        )]
    );
    h.finish().await;

    // `octet account add vibe` starts `vibe` with empty `sign_in_args`,
    // surfaces `untried: true`, keeps one computer-wide login, and then drives
    // `vibe-acp` (separate ACP executable, empty `acp_args`) end-to-end.
    let mut h = Harness::start("acp-vibe").await;
    let output = Command::new(octet_binary())
        .args(["account", "add", "vibe"])
        .current_dir(&h.project)
        .env("OCTET_HOME", h.paths.root())
        .env("OCTET_FAKE_ACP_HOME", h.acp_home())
        .stdin(Stdio::null())
        .output()
        .expect("could not run octet");
    let said =
        format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success(), "{said}");
    assert!(said.contains("Octet has not been tried with the real Mistral Vibe program yet"), "{said}");
    assert!(said.contains("https://github.com/AceRifle/octet/issues"), "{said}");
    assert!(said.contains("Signed in as fake@example.com"), "its own sign-in ran: {said}");
    assert!(said.contains("Connected Mistral Vibe account \"Mistral Vibe\""), "{said}");
    assert!(h.acp_home().join("fake-login.json").is_file());

    let accounts = h.client.accounts().await.unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].provider, "vibe");
    assert_eq!(accounts[0].profile_dir, None, "one sign-in for the whole computer");
    let (ok, listed) = octet(&h, &["account", "list"]);
    assert!(
        ok && listed.contains("vibe") && listed.contains("not yet tried with the real program"),
        "{listed}"
    );

    let (ok, second) = octet(&h, &["account", "add", "mistral"]);
    assert!(!ok, "{second}");
    assert!(
        second.contains("Mistral Vibe is connected already")
            && second.contains("keeps one sign-in for the whole computer"),
        "{second}"
    );

    let thread = h.thread().await;
    assert_eq!(h.snapshot(&thread).await.meta.target.provider, "vibe");
    let events = h.ask(&thread, "hello vibe").await;
    assert_eq!(answer(&events), "You said: hello vibe");
    assert_eq!(streamed(&events), "You said: hello vibe");
    assert_eq!(stop_reason(&events), StopReason::Completed);
    assert!(errors(&events).is_empty(), "{:?}", errors(&events));

    let snapshot = h.wait_idle(&thread).await;
    assert!(snapshot.meta.backend_session().is_some(), "session id not kept");
    let usage = snapshot.usage.expect("the turn reports its usage");
    assert_eq!((usage.context_used, usage.context_window), (Some(930), Some(100_000)));
    assert_eq!(usage.cost_usd, Some(0.002));

    assert!(!sent(&h, "initialize").is_empty());
    assert_eq!(sessions(&h, "session/new").len(), 1);
    assert_eq!(sent(&h, "session/prompt").len(), 1);
    h.finish().await;
}
