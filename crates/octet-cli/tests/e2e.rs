//! End-to-end behaviour of threads: the real engine and runners, with the
//! scripted fake agent in place of the vendor CLIs.

mod common;

use common::*;
use octet_core::event::{ApprovalDecision, ErrorKind, EventKind, StopReason};
use octet_core::model::{PermissionMode, Target, ThreadStatus, WaitReason};

const PROVIDERS: [&str; 3] = ["claude", "codex", "antigravity"];
/// The providers that can take a message mid-turn and ask for permission.
const ASKING: [&str; 2] = ["claude", "codex"];

#[tokio::test(flavor = "multi_thread")]
async fn a_message_gets_an_answer_and_is_remembered() {
    for provider in PROVIDERS {
        let mut h = Harness::start("answer").await;
        h.account(provider, "main").await;
        let thread = h.thread().await;
        assert_eq!(h.snapshot(&thread).await.meta.target.provider, provider);

        let events = h.ask(&thread, "hello there").await;
        assert_eq!(answer(&events), "You said: hello there", "{provider}");
        assert_eq!(streamed(&events), "You said: hello there", "{provider}");
        assert_eq!(stop_reason(&events), StopReason::Completed);

        let snapshot = h.wait_idle(&thread).await;
        assert_eq!(snapshot.meta.title, "hello there");
        assert!(snapshot.meta.backend_session().is_some(), "{provider}: session id not kept");
        if provider != "antigravity" {
            // Antigravity does not say how big its models' memory is.
            assert!(
                snapshot.usage.as_ref().and_then(|usage| usage.context_percent()).is_some(),
                "{provider}"
            );
        }

        // What a window opened later is shown: the stored conversation,
        // without the live fragments.
        let history = h.history(&thread).await;
        assert_eq!(count(&history, |kind| matches!(kind, EventKind::UserMessage { .. })), 1);
        assert_eq!(count(&history, |kind| matches!(kind, EventKind::TurnStarted { .. })), 1);
        assert_eq!(count(&history, |kind| kind.is_ephemeral()), 0);
        assert_eq!(answer(&history), "You said: hello there");
        let numbers: Vec<u64> = history.iter().filter_map(|event| event.seq).collect();
        assert_eq!(numbers.len(), history.len());
        assert!(numbers.windows(2).all(|pair| pair[0] < pair[1]), "history is out of order");
        h.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn sending_without_an_account_explains_what_to_do() {
    let h = Harness::start("no-account").await;
    let thread = h.thread().await;
    let err = h.client.send(&thread, "hello").await.unwrap_err().to_string();
    assert!(err.contains("octet account add"), "unhelpful message: {err}");
    assert!(h.client.catalog(false).await.unwrap().is_empty(), "no provider is connected yet");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn messages_typed_while_busy_wait_their_turn() {
    for provider in PROVIDERS {
        let mut h = Harness::start("queue").await;
        h.account(provider, "main").await;
        let thread = h.thread().await;

        h.client.send(&thread, "[slow] first").await.unwrap();
        h.until(&thread, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
        h.client.send(&thread, "second").await.unwrap();
        h.client.send(&thread, "third").await.unwrap();
        h.client.send(&thread, "fourth").await.unwrap();
        let waiting = h.wait_for(&thread, |snapshot| snapshot.queue.len() == 3).await;
        assert_eq!(waiting.meta.status, ThreadStatus::Running);
        let texts: Vec<&str> = waiting.queue.iter().map(|message| message.text.as_str()).collect();
        assert_eq!(texts, ["second", "third", "fourth"]);

        // Take one back before it is sent.
        h.client.dequeue(&thread, waiting.queue[1].id).await.unwrap();

        let first = h.turn(&thread).await;
        // (Over ACP the stand-in streams `step <n> ` pieces, a space last.)
        assert!(
            answer(&first).trim_end().ends_with("step 20"),
            "{provider}: the first answer was cut short: {:?}",
            answer(&first)
        );
        assert_eq!(answer(&h.turn(&thread).await), "You said: second");
        assert_eq!(answer(&h.turn(&thread).await), "You said: fourth");

        let done = h.wait_for(&thread, |s| s.meta.status == ThreadStatus::Idle && s.queue.is_empty()).await;
        assert_eq!(done.meta.status, ThreadStatus::Idle);
        let history = h.history(&thread).await;
        assert_eq!(count(&history, |kind| matches!(kind, EventKind::TurnStarted { .. })), 3);
        h.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn steer_lands_in_the_running_work() {
    for provider in ASKING {
        let mut h = Harness::start("steer").await;
        h.account(provider, "main").await;
        let thread = h.thread().await;

        h.client.send(&thread, "[slow] build it").await.unwrap();
        h.until(&thread, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
        h.client.send(&thread, "use blue").await.unwrap();
        let waiting = h.wait_for(&thread, |snapshot| snapshot.queue.len() == 1).await;
        h.client.steer_queued(&thread, waiting.queue[0].id).await.unwrap();

        let events = h.turn(&thread).await;
        assert!(
            events.iter().any(|event| matches!(&event.kind,
                EventKind::UserMessage { text, steer: true, .. } if text == "use blue")),
            "{provider}: the steered message is missing from the conversation"
        );
        let text = answer(&events);
        assert!(text.contains("[steered: use blue]"), "{provider}: not steered: {text}");
        assert!(text.ends_with("step 20"), "{provider}: the work was cut short: {text}");
        assert_eq!(stop_reason(&events), StopReason::Completed);

        // It was delivered once: nothing is left to run afterwards.
        let done = h.wait_for(&thread, |s| s.meta.status == ThreadStatus::Idle && s.queue.is_empty()).await;
        assert!(done.queue.is_empty());
        let history = h.history(&thread).await;
        assert_eq!(count(&history, |kind| matches!(kind, EventKind::TurnStarted { .. })), 1, "{provider}");

        // Steering with nothing running simply sends the message.
        h.client.steer_text(&thread, "and now this").await.unwrap();
        assert_eq!(answer(&h.turn(&thread).await), "You said: and now this");
        h.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_interrupts_and_holds_the_queue() {
    for provider in PROVIDERS {
        let mut h = Harness::start("interrupt").await;
        h.account(provider, "main").await;
        let thread = h.thread().await;

        h.client.send(&thread, "[slow] long job").await.unwrap();
        h.until(&thread, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
        h.client.send(&thread, "queued one").await.unwrap();
        h.wait_for(&thread, |snapshot| snapshot.queue.len() == 1).await;
        h.client.interrupt(&thread).await.unwrap();

        let events = h.turn(&thread).await;
        assert_eq!(stop_reason(&events), StopReason::Interrupted, "{provider}");
        assert!(!answer(&events).contains("step 20"), "{provider}: it was not stopped");

        // After a stop the queue waits for you instead of charging on.
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        let held = h.wait_idle(&thread).await;
        assert_eq!(held.queue.len(), 1, "{provider}: the queued message was lost or sent");

        // The next message releases it, in order.
        h.client.send(&thread, "queued two").await.unwrap();
        assert_eq!(answer(&h.turn(&thread).await), "You said: queued one");
        assert_eq!(answer(&h.turn(&thread).await), "You said: queued two");
        h.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn approvals_are_asked_and_obeyed() {
    for provider in ASKING {
        let mut h = Harness::start("approval").await;
        h.account(provider, "main").await;
        let thread = h.thread().await;
        assert_eq!(h.snapshot(&thread).await.meta.permission, PermissionMode::Ask);

        for (decision, expected) in [
            (ApprovalDecision::Allow, "The command printed hi."),
            (ApprovalDecision::Deny, "I did not run the command."),
        ] {
            h.client.send(&thread, "[tool] run it").await.unwrap();
            let asked = h.until(&thread, |kind| matches!(kind, EventKind::ApprovalRequest { .. })).await;
            let Some(EventKind::ApprovalRequest { id, summary, .. }) = asked.last().map(|e| &e.kind) else {
                unreachable!()
            };
            assert!(summary.contains("echo hi"), "{provider}: unclear question: {summary}");
            let blocked = h.wait_for(&thread, |s| s.meta.status == ThreadStatus::WaitingApproval).await;
            assert_eq!(blocked.meta.status, ThreadStatus::WaitingApproval);

            h.client.approve(&thread, id, decision).await.unwrap();
            let events = h.turn(&thread).await;
            assert_eq!(answer(&events), expected, "{provider}");
            assert!(events.iter().any(|event| matches!(&event.kind,
                EventKind::ApprovalResolved { decision: made, .. } if *made == decision)));
            h.wait_idle(&thread).await;
        }

        // In full auto nothing is asked.
        h.client.set_permission(&thread, PermissionMode::FullAuto).await.unwrap();
        let events = h.ask(&thread, "[tool] again").await;
        assert_eq!(count(&events, |kind| matches!(kind, EventKind::ApprovalRequest { .. })), 0, "{provider}");
        assert_eq!(answer(&events), "The command printed hi.");
        h.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn limits_and_sign_in_problems_are_reported_as_such() {
    for provider in PROVIDERS {
        let mut h = Harness::start("errors").await;
        let account = h.account(provider, "main").await;
        let thread = h.thread().await;

        let events = h.ask(&thread, "[limit] do a lot").await;
        assert_eq!(stop_reason(&events), StopReason::Failed);
        let kinds: Vec<ErrorKind> = errors(&events).into_iter().map(|(kind, _)| kind).collect();
        assert_eq!(kinds, [ErrorKind::Limit], "{provider}");
        assert_eq!(h.wait_for(&thread, |s| !s.meta.status.is_busy()).await.meta.status, ThreadStatus::Error);
        if provider == "claude" {
            // Claude says when the limit lifts; the account is marked until then.
            let accounts = h.client.accounts().await.unwrap();
            let marked = accounts.iter().find(|candidate| candidate.id == account.id).unwrap();
            assert!(marked.exhausted_until.is_some(), "the account was not marked as used up");
        }

        let events = h.ask(&thread, "[auth] anything").await;
        let kinds: Vec<ErrorKind> = errors(&events).into_iter().map(|(kind, _)| kind).collect();
        assert_eq!(kinds, [ErrorKind::Auth], "{provider}");
        h.wait_for(&thread, |s| s.meta.waiting.as_ref().is_some_and(|w| w.reason == WaitReason::SignedOut))
            .await;
        h.client.cancel_wait(&thread).await.unwrap();

        // The thread is not broken by either: the next message works.
        assert_eq!(answer(&h.ask(&thread, "still there?").await), "You said: still there?");
        h.wait_idle(&thread).await;

        // An account whose sign-in is missing fails the same clear way.
        if provider == "antigravity" {
            // One sign-in for the whole computer: it is signed out instead.
            std::fs::remove_file(h.agy_home().join("fake-login.json")).unwrap();
        } else {
            let stale = h.signed_out_account(provider, "stale").await;
            h.client.set_account(&thread, Some(stale.id)).await.unwrap();
        }
        let events = h.ask(&thread, "hello").await;
        assert_eq!(errors(&events).first().map(|(kind, _)| *kind), Some(ErrorKind::Auth), "{provider}");
        h.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crashing_agent_fails_the_turn_but_not_the_thread() {
    for provider in PROVIDERS {
        let mut h = Harness::start("crash").await;
        h.account(provider, "main").await;
        let thread = h.thread().await;
        assert!(answer(&h.ask(&thread, "[session]").await).contains("resumed=false"));

        let events = h.ask(&thread, "[crash] now").await;
        assert_eq!(stop_reason(&events), StopReason::Failed, "{provider}");
        assert_eq!(errors(&events).first().map(|(kind, _)| *kind), Some(ErrorKind::Backend), "{provider}");
        assert_eq!(h.wait_for(&thread, |s| !s.meta.status.is_busy()).await.meta.status, ThreadStatus::Error);

        // The agent is started again and picks its own conversation back up.
        let events = h.ask(&thread, "[session]").await;
        assert!(answer(&events).contains("resumed=true"), "{provider}: {}", answer(&events));
        h.wait_idle(&thread).await;
        h.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn model_account_and_provider_can_change_mid_chat() {
    let mut h = Harness::start("switch").await;
    let first = h.account("claude", "first").await;
    let second = h.account("claude", "second").await;
    let thread = h.thread().await;
    assert_eq!(h.snapshot(&thread).await.meta.account.as_deref(), Some(first.id.as_str()));

    let events = h.ask(&thread, "[session] remember the word walrus").await;
    let original = answer(&events);
    assert!(original.contains("resumed=false"));
    let session = original.split_whitespace().next().unwrap().to_string();

    // Another model of the same provider: same conversation, new settings.
    let mut target = Target::new("claude", "sonnet");
    target.effort = Some("high".into());
    let changed = h.client.set_target(&thread, target).await.unwrap();
    assert_eq!(changed.meta.account.as_deref(), Some(first.id.as_str()), "the account must stay");
    assert_eq!(answer(&h.ask(&thread, "[model]").await), "model=sonnet effort=high");
    let resumed = answer(&h.ask(&thread, "[session]").await);
    assert_eq!(resumed, format!("{session} resumed=true"));

    // Another account: its own private folder, and the chat is carried over.
    h.client.set_account(&thread, Some(second.id.clone())).await.unwrap();
    let events = h.ask(&thread, "what was the word?").await;
    let carried = answer(&events);
    assert!(carried.contains("walrus"), "the earlier chat was not handed over: {carried}");
    assert!(carried.contains("what was the word?"));
    // What you typed is stored as you typed it, without the briefing.
    assert!(events.iter().any(|event| matches!(&event.kind,
        EventKind::UserMessage { text, .. } if text == "what was the word?")));
    // The briefing is given once, not with every message.
    assert_eq!(answer(&h.ask(&thread, "ok").await), "You said: ok");
    let env = answer(&h.ask(&thread, "[env]").await);
    assert!(env.contains("acct-second"), "wrong profile folder: {env}");
    assert!(env.contains("leaked=[]"), "vendor settings leaked into the agent: {env}");

    // Another provider altogether.
    let codex = h.account("codex", "work").await;
    let catalog = h.client.catalog(false).await.unwrap();
    let providers: Vec<&str> = catalog.iter().map(|entry| entry.provider.as_str()).collect();
    assert_eq!(providers, ["claude", "codex"], "only connected providers are offered");
    let codex_target = catalog[1].default_target().unwrap();
    let changed = h.client.set_target(&thread, codex_target).await.unwrap();
    assert_eq!(changed.meta.account.as_deref(), Some(codex.id.as_str()));
    let carried = answer(&h.ask(&thread, "and again?").await);
    assert!(carried.contains("walrus") && carried.contains("and again?"), "not handed over: {carried}");

    // And back: Claude continues the conversation it already had.
    h.client.set_account(&thread, Some(first.id.clone())).await.unwrap();
    assert_eq!(h.snapshot(&thread).await.meta.target.provider, "claude");
    let back = answer(&h.ask(&thread, "[session]").await);
    assert!(back.contains(&session) && back.contains("resumed=true"), "did not resume: {back}");

    let history = h.history(&thread).await;
    assert_eq!(count(&history, |kind| matches!(kind, EventKind::TurnStarted { .. })), 8);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn many_threads_work_at_the_same_time() {
    let mut h = Harness::start("parallel").await;
    h.account("claude", "main").await;
    h.account("codex", "main-codex").await;
    let catalog = h.client.catalog(false).await.unwrap();

    let mut threads = Vec::new();
    for index in 0..6 {
        let target = catalog[index % 2].default_target();
        let thread = h.client.create_thread(&h.project, target, None, None).await.unwrap().meta.id;
        h.client.subscribe(&thread, 0).await.unwrap();
        h.client.send(&thread, &format!("[slow] job {index}")).await.unwrap();
        threads.push(thread);
    }
    // All of them are busy together, not one after another.
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        let status = h.client.status().await.unwrap();
        if status.running == threads.len() {
            assert_eq!(status.runners.len(), threads.len());
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "only {} threads ran together", status.running);
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    }
    for thread in &threads {
        let events = h.turn(thread).await;
        assert_eq!(stop_reason(&events), StopReason::Completed);
        assert!(answer(&events).ends_with("step 20"));
    }
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn work_continues_while_no_window_or_engine_is_there() {
    let mut h = Harness::start("detached").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    h.client.send(&thread, "[slow] keep going").await.unwrap();
    h.until(&thread, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;

    // The coordinator goes away mid-answer (as it does during an update).
    assert!(octet_engine::stop_engine(&h.paths, false).await.unwrap());
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    h.reconnect().await;

    let (_, mut events) = h.subscribe(&thread, 0).await;
    if !events.iter().any(|event| matches!(event.kind, EventKind::TurnCompleted { .. })) {
        events.extend(h.turn(&thread).await);
    }
    assert_eq!(stop_reason(&events), StopReason::Completed);
    assert!(answer(&events).ends_with("step 20"), "the answer was cut short: {}", answer(&events));
    assert_eq!(count(&events, |kind| matches!(kind, EventKind::Error { .. })), 0);
    h.wait_idle(&thread).await;

    // And the thread simply carries on afterwards.
    assert_eq!(answer(&h.ask(&thread, "thanks").await), "You said: thanks");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn threads_can_be_renamed_and_archived() {
    let mut h = Harness::start("manage").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    h.ask(&thread, "first message becomes the title").await;
    assert_eq!(h.wait_idle(&thread).await.meta.title, "first message becomes the title");

    h.client.rename(&thread, "My project").await.unwrap();
    h.ask(&thread, "another message").await;
    assert_eq!(h.wait_idle(&thread).await.meta.title, "My project", "a chosen name must stick");

    h.client.archive(&thread, true).await.unwrap();
    assert!(h.client.threads(false).await.unwrap().is_empty());
    assert_eq!(h.client.threads(true).await.unwrap().len(), 1);
    h.finish().await;
}

// ───────────────────────── Antigravity, the old way ─────────────────────────
//
// Run the old way (an Antigravity without its ACP mode), its CLI can
// neither take a message mid-turn nor ask for permission, so those two
// work differently from the other providers. (Over ACP, which the tests
// above use for it, it is like any ACP program: see `antigravity_acp`.)

/// Make the fake Antigravity one without the ACP mode.
fn old_antigravity(h: &Harness) {
    std::fs::write(h.paths.root().join("fake-agy-no-acp"), "").unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn antigravity_lists_its_models_and_uses_the_one_chosen() {
    let mut h = Harness::start("agy-models").await;
    h.account("antigravity", "google").await;
    old_antigravity(&h);
    // The list is asked for in the background.
    h.client.catalog(true).await.unwrap();
    let deadline = tokio::time::Instant::now() + PATIENCE;
    let ids = loop {
        let catalog = h.client.catalog(false).await.unwrap();
        let entry = catalog.iter().find(|entry| entry.provider == "antigravity").expect("not offered");
        let ids: Vec<String> = entry.models.iter().map(|model| model.id.clone()).collect();
        if ids.len() > 1 || tokio::time::Instant::now() > deadline {
            break ids;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    };
    // Families, as `agy models` lists their variants grouped.
    assert_eq!(ids, ["default", "gemini-fake-pro", "gemini-fake-flash", "gemini-fake-orchestrator"]);
    let entry = h
        .client
        .catalog(false)
        .await
        .unwrap()
        .into_iter()
        .find(|entry| entry.provider == "antigravity")
        .unwrap();
    let flash = entry.models.iter().find(|model| model.id == "gemini-fake-flash").unwrap();
    assert_eq!(flash.efforts, ["low", "medium", "high"]);

    let thread = h.thread().await;
    assert_eq!(answer(&h.ask(&thread, "[model]").await), "model=default effort=none");
    let mut target = Target::new("antigravity", "gemini-fake-flash");
    target.effort = Some("high".into());
    h.client.set_target(&thread, target).await.unwrap();
    // The old way is given the variant: the family with that level.
    assert_eq!(answer(&h.ask(&thread, "[model]").await), "model=gemini-fake-flash-high effort=none");
    // The same conversation carries on with the other model.
    assert!(answer(&h.ask(&thread, "[session]").await).contains("resumed=true"));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn antigravity_takes_a_steered_message_right_after_stopping() {
    let mut h = Harness::start("agy-steer").await;
    h.account("antigravity", "google").await;
    old_antigravity(&h);
    let thread = h.thread().await;

    h.client.send(&thread, "[slow] build it").await.unwrap();
    h.until(&thread, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
    h.client.send(&thread, "use blue").await.unwrap();
    let waiting = h.wait_for(&thread, |snapshot| snapshot.queue.len() == 1).await;
    h.client.steer_queued(&thread, waiting.queue[0].id).await.unwrap();

    let stopped = h.turn(&thread).await;
    assert_eq!(stop_reason(&stopped), StopReason::Interrupted);
    let next = h.turn(&thread).await;
    assert_eq!(answer(&next), "You said: use blue");
    let done = h.wait_for(&thread, |s| s.meta.status == ThreadStatus::Idle && s.queue.is_empty()).await;
    assert!(done.queue.is_empty());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn antigravity_cannot_ask_so_the_permission_mode_decides() {
    let mut h = Harness::start("agy-permission").await;
    h.account("antigravity", "google").await;
    old_antigravity(&h);
    let thread = h.thread().await;

    // In "ask" mode it is told up front that nothing needing an OK will run
    // (a note: kept with the thread, shown aside, not in the conversation).
    let events = h.ask(&thread, "[tool] run it").await;
    assert_eq!(count(&events, |kind| matches!(kind, EventKind::ApprovalRequest { .. })), 0);
    assert_eq!(answer(&events), "I did not run the command.");
    let history = h.history(&thread).await;
    assert!(
        history
            .iter()
            .any(|event| matches!(&event.kind, EventKind::Note { text } if text.contains("cannot ask"))),
        "the user was not told why"
    );
    assert!(events.iter().any(|event| matches!(&event.kind, EventKind::ToolResult { is_error: true, .. })));

    h.client.set_permission(&thread, PermissionMode::FullAuto).await.unwrap();
    let events = h.ask(&thread, "[tool] again").await;
    assert_eq!(answer(&events), "The command printed hi.");
    assert!(events.iter().any(|event| matches!(&event.kind,
        EventKind::ToolResult { output, is_error: false, .. } if output.contains("hi"))));
    h.finish().await;
}

/// A window whose engine has gone is told so at once, however often it
/// asks: no request is left waiting for an answer that cannot come.
#[tokio::test(flavor = "multi_thread")]
async fn a_request_after_the_engine_has_gone_fails_at_once() {
    let h = Harness::start("engine-gone").await;
    assert!(h.client.status().await.is_ok());
    assert!(octet_engine::stop_engine(&h.paths, false).await.unwrap());
    for _ in 0..3 {
        let asked = tokio::time::timeout(std::time::Duration::from_secs(1), h.client.status()).await;
        let answer = asked.expect("a request to an engine that has gone never returned");
        let why = answer.expect_err("an engine that has gone answered").to_string();
        assert!(
            why == "Octet's engine is not running any more"
                || why == "Octet's engine stopped before it answered",
            "{why}"
        );
    }
    // (Nothing is left running: the engine was stopped above.)
    h.finish().await;
}
