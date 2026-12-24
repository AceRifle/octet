//! Claude Code's own ways of doing things that Octet uses when it can:
//! going back and forking inside its own conversation, effort without a
//! restart, a stop that empties its queue, its tools Octet cannot serve
//! taken away, what it says about summarising and other models, and its
//! limits on demand. Each is tried both ways against the stand-in: taken,
//! and refused (Octet then does exactly what it did before).

mod common;

use std::time::Duration;

use common::*;
use octet_core::event::{live, Event, EventKind, StopReason};
use octet_core::model::Target;
use octet_core::session_cut::FALLBACK;
use serde_json::Value;

const BRIEFED: &str = "You said: [Octet] This conversation is being continued";

/// Put a cue file for the stand-in into Octet's home.
fn cue(h: &Harness, name: &str, text: &str) {
    std::fs::create_dir_all(h.paths.root()).unwrap();
    std::fs::write(h.paths.root().join(name), text).unwrap();
}

/// Each start of the fake Claude Code for a conversation: its arguments.
fn starts(h: &Harness) -> Vec<Vec<String>> {
    h.fake_record()
        .into_iter()
        .filter(|entry| entry["who"] == "claude" && entry["args"].is_array())
        .map(|entry| serde_json::from_value(entry["args"].clone()).unwrap())
        .collect()
}

/// The control requests the fake Claude Code was sent, of one subtype.
fn controls(h: &Harness, subtype: &str) -> Vec<Value> {
    h.fake_record()
        .into_iter()
        .filter(|entry| entry["who"] == "claude-control" && entry["request"]["subtype"] == subtype)
        .map(|entry| entry["request"].clone())
        .collect()
}

/// What follows `option` in a start's arguments.
fn value_of(args: &[String], option: &str) -> Option<String> {
    args.iter().position(|arg| arg == option).and_then(|at| args.get(at + 1)).cloned()
}

fn has(args: &[String], option: &str) -> bool {
    args.iter().any(|arg| arg == option)
}

fn fallbacks(events: &[Event]) -> usize {
    count(events, |kind| matches!(kind, EventKind::Info { text } if text == FALLBACK))
}

fn infos(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::Info { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// The points the thread kept: (message, conversation, answer before, last answer).
type Point = (u64, String, Option<String>, Option<String>);

fn points(events: &[Event]) -> Vec<Point> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::SessionPoint { message_seq, session_id, before, after, .. } => {
                Some((*message_seq, session_id.clone(), before.clone(), after.clone()))
            }
            _ => None,
        })
        .collect()
}

/// Go back to just before the message stored at `seq` (conversation only).
async fn go_back(h: &mut Harness, thread: &str, seq: u64) {
    h.wait_idle(thread).await;
    h.client.rewind(thread, seq, false).await.unwrap();
    h.until(thread, |kind| matches!(kind, EventKind::Rewound { .. })).await;
    h.wait_for(thread, |snapshot| snapshot.meta.backend_sessions.is_empty()).await;
}

/// The stored message the user sent with exactly this text.
async fn seq_of(h: &Harness, thread: &str, text: &str) -> u64 {
    h.client.rewind_points(thread).await.unwrap().into_iter().find(|point| point.text == text).unwrap().seq
}

/// Switch `claude-keeps-memory` on or off (it is off unless switched on).
async fn keeps_memory(h: &Harness, on: bool) {
    let mut settings = h.client.settings().await.unwrap();
    settings.claude_keeps_memory = on;
    assert_eq!(h.client.set_settings(settings).await.unwrap().claude_keeps_memory, on);
}

fn cut_at_a_point(h: &Harness) -> bool {
    starts(h).iter().any(|args| has(args, "--resume-session-at"))
}

/// A Claude thread that has said one, two, three to a Claude Code that
/// keeps its conversation by message.
async fn three_messages(h: &mut Harness) -> String {
    cue(h, "fake-claude-memory", "");
    h.account("claude", "main").await;
    let thread = h.thread().await;
    for text in ["one", "two", "three"] {
        assert_eq!(answer(&h.ask(&thread, text).await), format!("You said: {text}"));
    }
    h.wait_idle(&thread).await;
    thread
}

#[tokio::test(flavor = "multi_thread")]
async fn each_message_is_kept_with_where_it_stood_in_claudes_conversation() {
    let mut h = Harness::start("cd-points").await;
    let thread = three_messages(&mut h).await;
    let history = h.history(&thread).await;
    let session = h.snapshot(&thread).await.meta.backend_session().unwrap().to_string();

    let kept = points(&history);
    assert_eq!(kept.len(), 3, "{kept:?}");
    for (index, (message, of, before, after)) in kept.iter().enumerate() {
        assert!(
            matches!(
                history.iter().find(|event| event.seq == Some(*message)).map(|event| &event.kind),
                Some(EventKind::UserMessage { steer: false, .. })
            ),
            "point {index} names no message"
        );
        assert_eq!(of, &session);
        assert!(after.is_some());
        // The answer before each message is the last answer of the one before.
        let expected = if index == 0 { None } else { kept[index - 1].3.clone() };
        assert_eq!(before, &expected, "point {index}");
    }
    // Every message was said back by Claude Code; none is shown twice.
    assert_eq!(count(&history, |kind| matches!(kind, EventKind::UserMessage { .. })), 3);
    assert!(starts(&h).iter().all(|args| has(args, "--replay-user-messages")));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn going_back_keeps_claudes_own_memory_up_to_the_point() {
    let mut h = Harness::start("cd-back").await;
    let thread = three_messages(&mut h).await;
    keeps_memory(&h, true).await;
    let old = h.snapshot(&thread).await.meta.backend_session().unwrap().to_string();
    let three = seq_of(&h, &thread, "three").await;
    let cut_at = points(&h.history(&thread).await).last().unwrap().2.clone().unwrap();

    go_back(&mut h, &thread, three).await;
    // No summary is told: Claude Code remembers the first two, and not the third.
    assert_eq!(answer(&h.ask(&thread, "[memory]").await), "Remembers: one | two");
    let args = starts(&h).pop().unwrap();
    assert_eq!(value_of(&args, "--resume").as_deref(), Some(old.as_str()));
    assert!(has(&args, "--fork-session"), "{args:?}");
    assert_eq!(value_of(&args, "--resume-session-at"), Some(cut_at));
    let new = value_of(&args, "--session-id").unwrap();
    assert_ne!(new, old);
    let snapshot = h.wait_idle(&thread).await;
    assert_eq!(snapshot.meta.backend_session(), Some(new.as_str()), "the new conversation is the thread's");
    assert_eq!(fallbacks(&h.history(&thread).await), 0);

    // It carries on in that conversation.
    assert_eq!(answer(&h.ask(&thread, "[memory]").await), "Remembers: one | two | [memory]");
    assert_eq!(starts(&h).len(), 2, "one start before going back, one after");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restarted_worker_still_goes_back_inside_claudes_conversation() {
    let mut h = Harness::start("cd-back-restart").await;
    let thread = three_messages(&mut h).await;
    keeps_memory(&h, true).await;
    let two = seq_of(&h, &thread, "two").await;
    go_back(&mut h, &thread, two).await;
    h.restart_runner(&thread).await;
    assert_eq!(answer(&h.ask(&thread, "[memory]").await), "Remembers: one");
    assert!(has(&starts(&h).pop().unwrap(), "--resume-session-at"));
    assert_eq!(fallbacks(&h.history(&thread).await), 0);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_go_back_whose_cut_is_refused_starts_a_fresh_told_conversation() {
    let mut h = Harness::start("cd-back-refused").await;
    let thread = three_messages(&mut h).await;
    keeps_memory(&h, true).await;
    let old = h.snapshot(&thread).await.meta.backend_session().unwrap().to_string();
    let three = seq_of(&h, &thread, "three").await;
    let before = starts(&h).len();
    // A Claude Code that does not know `--resume-session-at`: it stops at once.
    cue(&h, "fake-claude-no-resume-at", "");

    go_back(&mut h, &thread, three).await;
    let told = answer(&h.ask(&thread, "what now?").await);
    assert!(told.starts_with(BRIEFED), "{told}");
    assert!(told.contains("one") && told.contains("two") && !told.contains("three"), "{told}");
    // The conversation that answered was a new one: nothing of the old one
    // was picked up (the refused start stopped before it took anything).
    let after: Vec<Vec<String>> = starts(&h).split_off(before);
    assert_eq!(after.len(), 1, "{after:?}");
    assert!(!has(&after[0], "--resume") && !has(&after[0], "--fork-session"), "{:?}", after[0]);
    let snapshot = h.wait_idle(&thread).await;
    assert_ne!(snapshot.meta.backend_session(), Some(old.as_str()));
    let history = h.history(&thread).await;
    assert_eq!(fallbacks(&history), 1, "said once: {:?}", infos(&history));
    assert_eq!(stop_reason(&history), StopReason::Completed);
    // The briefing is given once; it is an ordinary conversation from here.
    assert_eq!(answer(&h.ask(&thread, "and then?").await), "You said: and then?");
    assert_eq!(fallbacks(&h.history(&thread).await), 1);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cut_that_names_another_conversation_is_not_taken() {
    let mut h = Harness::start("cd-back-other").await;
    let thread = three_messages(&mut h).await;
    keeps_memory(&h, true).await;
    let two = seq_of(&h, &thread, "two").await;
    // A Claude Code that picks its own id for the fork.
    cue(&h, "fake-claude-own-session-id", "");
    go_back(&mut h, &thread, two).await;
    let events = h.ask(&thread, "what now?").await;
    let told = answer(&events);
    assert!(told.starts_with(BRIEFED) && told.contains("one") && !told.contains("two"), "{told}");
    // Nothing the refused one did reached the thread.
    assert!(!told.contains("Remembers"), "{told}");
    assert_eq!(count(&events, |kind| matches!(kind, EventKind::AssistantMessage { .. })), 1);
    let all = starts(&h);
    let (refused, fresh) = (&all[all.len() - 2], &all[all.len() - 1]);
    assert!(has(refused, "--fork-session") && has(refused, "--resume-session-at"), "{refused:?}");
    assert!(!has(fresh, "--resume"), "{fresh:?}");
    assert_eq!(fallbacks(&h.history(&thread).await), 1);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_from_before_points_were_kept_is_told_and_says_so() {
    let mut h = Harness::start("cd-back-old").await;
    keeps_memory(&h, true).await;
    // A Claude Code whose answers carry no ids: no point can be cut at.
    h.account("claude", "main").await;
    let thread = h.thread().await;
    h.ask(&thread, "one").await;
    h.ask(&thread, "two").await;
    let two = seq_of(&h, &thread, "two").await;
    go_back(&mut h, &thread, two).await;
    let told = answer(&h.ask(&thread, "what now?").await);
    assert!(told.starts_with(BRIEFED) && told.contains("one") && !told.contains("two"), "{told}");
    assert!(!has(&starts(&h).pop().unwrap(), "--resume"));
    assert_eq!(fallbacks(&h.history(&thread).await), 1);
    // Back to the very first message: simply a new conversation, nothing said.
    let one = seq_of(&h, &thread, "one").await;
    go_back(&mut h, &thread, one).await;
    assert_eq!(answer(&h.ask(&thread, "hello again").await), "You said: hello again");
    assert_eq!(fallbacks(&live(h.history(&thread).await)), 0);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fork_picks_claudes_own_conversation_up_and_leaves_the_sources_alone() {
    let mut h = Harness::start("cd-fork").await;
    let thread = three_messages(&mut h).await;
    let source = h.snapshot(&thread).await.meta.backend_session().unwrap().to_string();

    // Of everything: the whole conversation, without a cut. Only documented
    // options, so with the switch off (as it is unless switched on).
    assert!(!h.client.settings().await.unwrap().claude_keeps_memory);
    let whole = h.client.fork(&thread, None).await.unwrap().meta.id;
    h.subscribe(&whole, 0).await;
    assert_eq!(answer(&h.ask(&whole, "[memory]").await), "Remembers: one | two | three");
    let args = starts(&h).pop().unwrap();
    assert_eq!(value_of(&args, "--resume").as_deref(), Some(source.as_str()));
    assert!(has(&args, "--fork-session") && !has(&args, "--resume-session-at"), "{args:?}");
    let forked = h.wait_idle(&whole).await.meta.backend_session().unwrap().to_string();
    assert_eq!(value_of(&args, "--session-id").as_deref(), Some(forked.as_str()));

    // At a message: cut just before it, with the switch on.
    keeps_memory(&h, true).await;
    let two = seq_of(&h, &thread, "two").await;
    let at_two = h.client.fork(&thread, Some(two)).await.unwrap().meta.id;
    h.subscribe(&at_two, 0).await;
    assert_eq!(answer(&h.ask(&at_two, "[memory]").await), "Remembers: one");
    assert!(has(&starts(&h).pop().unwrap(), "--resume-session-at"));
    h.wait_idle(&at_two).await;
    for fork in [&whole, &at_two] {
        assert_eq!(fallbacks(&h.history(fork).await), 0);
    }

    // The source's own conversation knows nothing of the forks'.
    assert_eq!(answer(&h.ask(&thread, "[memory]").await), "Remembers: one | two | three");
    assert_eq!(h.wait_idle(&thread).await.meta.backend_session(), Some(source.as_str()));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fork_whose_cut_is_refused_is_told_instead() {
    let mut h = Harness::start("cd-fork-refused").await;
    let thread = three_messages(&mut h).await;
    keeps_memory(&h, true).await;
    cue(&h, "fake-claude-no-resume-at", "");
    let three = seq_of(&h, &thread, "three").await;
    let fork = h.client.fork(&thread, Some(three)).await.unwrap().meta.id;
    h.subscribe(&fork, 0).await;
    let told = answer(&h.ask(&fork, "where were we?").await);
    assert!(told.starts_with(BRIEFED) && told.contains("two") && !told.contains("three"), "{told}");
    assert_eq!(fallbacks(&h.history(&fork).await), 1);
    assert!(!has(&starts(&h).pop().unwrap(), "--resume"));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn with_the_switch_off_going_back_and_forking_at_a_point_are_told_as_before() {
    let mut h = Harness::start("cd-off").await;
    // A Claude Code that could cut its conversation, and the switch as it
    // is unless switched on.
    let thread = three_messages(&mut h).await;
    assert!(!h.client.settings().await.unwrap().claude_keeps_memory);
    let before = starts(&h).len();

    let three = seq_of(&h, &thread, "three").await;
    go_back(&mut h, &thread, three).await;
    let told = answer(&h.ask(&thread, "what now?").await);
    assert!(told.starts_with(BRIEFED), "{told}");
    assert!(told.contains("one") && told.contains("two") && !told.contains("three"), "{told}");
    let after = starts(&h).split_off(before);
    assert_eq!(after.len(), 1, "{after:?}");
    assert!(!has(&after[0], "--resume") && !has(&after[0], "--fork-session"), "{:?}", after[0]);
    // Nothing was tried, so nothing new is said.
    assert!(infos(&live(h.history(&thread).await)).is_empty());

    let two = seq_of(&h, &thread, "two").await;
    let fork = h.client.fork(&thread, Some(two)).await.unwrap().meta.id;
    h.subscribe(&fork, 0).await;
    let told = answer(&h.ask(&fork, "where were we?").await);
    assert!(told.starts_with(BRIEFED) && told.contains("one") && !told.contains("two"), "{told}");
    assert!(!has(&starts(&h).pop().unwrap(), "--resume"));
    let fork_title = h.snapshot(&thread).await.meta.title;
    assert_eq!(infos(&h.history(&fork).await), [format!("Forked from “{fork_title}”.")]);
    assert!(!cut_at_a_point(&h), "`--resume-session-at` was passed with the switch off");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cut_made_with_the_switch_on_is_not_used_once_it_is_off() {
    let mut h = Harness::start("cd-off-later").await;
    let thread = three_messages(&mut h).await;
    keeps_memory(&h, true).await;
    let two = seq_of(&h, &thread, "two").await;
    go_back(&mut h, &thread, two).await;
    // Switched off before the next message: going back is as it was before.
    keeps_memory(&h, false).await;
    let told = answer(&h.ask(&thread, "what now?").await);
    assert!(told.starts_with(BRIEFED) && told.contains("one") && !told.contains("two"), "{told}");
    assert!(!cut_at_a_point(&h));
    assert!(!has(&starts(&h).pop().unwrap(), "--resume"));
    assert!(infos(&live(h.history(&thread).await)).is_empty());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_switch_is_listed_off_and_can_be_turned_on_and_off_on_this_computer() {
    let h = Harness::start("cd-switch").await;
    assert!(h.client.can("claude_keeps_memory"));
    let (ok, listed) = h.octet(&["settings"]);
    assert!(ok, "{listed}");
    let line = listed.lines().find(|line| line.starts_with("claude-keeps-memory")).expect("not listed");
    assert!(line.split_whitespace().nth(1) == Some("off"), "{line}");
    assert!(
        line.ends_with(
            "Going back or forking at a point on Claude Code keeps Claude Code's own memory up to that point \
             (to be tried: it rests on an option Claude Code does not document)"
        ),
        "{line}"
    );

    let (ok, said) = h.octet(&["settings", "claude-keeps-memory", "on"]);
    assert!(ok, "{said}");
    assert!(said.contains("claude-keeps-memory is now on."), "{said}");
    assert!(said.contains("ask the AI what it remembers doing last"), "{said}");
    assert!(h.client.settings().await.unwrap().claude_keeps_memory);
    assert_eq!(h.octet(&["settings", "claude-keeps-memory"]).1.trim(), "on");

    let (ok, said) = h.octet(&["settings", "claude-keeps-memory", "off"]);
    assert!(ok && said.contains("claude-keeps-memory is now off."), "{said}");
    assert!(!h.client.settings().await.unwrap().claude_keeps_memory);
    h.finish().await;
}

/// The effort part of a `[model]` answer.
async fn effort_said(h: &mut Harness, thread: &str) -> String {
    let said = answer(&h.ask(thread, "[model]").await);
    said.split_whitespace().find_map(|word| word.strip_prefix("effort=")).unwrap_or_default().to_string()
}

async fn set_effort(h: &Harness, thread: &str, effort: &str) {
    let mut target: Target = h.snapshot(thread).await.meta.target;
    target.effort = Some(effort.into());
    h.client.set_target(thread, target).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_effort_changes_without_starting_claude_code_again() {
    let mut h = Harness::start("cd-effort").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    effort_said(&mut h, &thread).await;
    set_effort(&h, &thread, "high").await;
    assert_eq!(effort_said(&mut h, &thread).await, "high");
    assert_eq!(starts(&h).len(), 1, "it was started again");
    let effort_asked: Vec<_> = controls(&h, "apply_flag_settings")
        .into_iter()
        .filter(|c| c["settings"].get("effortLevel").is_some())
        .collect();
    assert_eq!(effort_asked.len(), 1);
    assert_eq!(effort_asked[0]["settings"]["effortLevel"], "high");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_effort_claude_code_refuses_starts_it_again_as_before() {
    let mut h = Harness::start("cd-effort-refused").await;
    cue(&h, "fake-claude-no-flag-settings", "");
    h.account("claude", "main").await;
    let thread = h.thread().await;
    effort_said(&mut h, &thread).await;
    set_effort(&h, &thread, "low").await;
    assert_eq!(effort_said(&mut h, &thread).await, "low");
    let all = starts(&h);
    assert_eq!(all.len(), 2);
    assert_eq!(value_of(&all[1], "--effort").as_deref(), Some("low"));
    let effort_asked: Vec<_> = controls(&h, "apply_flag_settings")
        .into_iter()
        .filter(|c| c["settings"].get("effortLevel").is_some())
        .collect();
    assert_eq!(effort_asked.len(), 1);
    h.finish().await;
}

/// Start a `[slow]` answer, stop it half-way, and give back the turn.
async fn stopped(h: &mut Harness, thread: &str) -> Vec<Event> {
    h.client.send(thread, "[slow] long job").await.unwrap();
    h.until(thread, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
    h.client.interrupt(thread).await.unwrap();
    h.turn(thread).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_also_empties_claudes_own_queue_and_says_what_it_could_not() {
    let mut h = Harness::start("cd-stop").await;
    cue(&h, "fake-claude-cancel-queued", "msg-1\n");
    h.account("claude", "main").await;
    let thread = h.thread().await;
    let turn = stopped(&mut h, &thread).await;
    assert_eq!(stop_reason(&turn), StopReason::Interrupted);
    h.wait_idle(&thread).await;
    let said = infos(&h.history(&thread).await);
    assert_eq!(said, ["Claude Code still has a message of yours waiting, which it may answer next."]);
    let asked = controls(&h, "interrupt");
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["cancel_queued"], true);
    // The thread goes on as after any stop.
    assert_eq!(answer(&h.ask(&thread, "next").await), "You said: next");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_the_capability_a_stop_is_as_before() {
    let mut h = Harness::start("cd-stop-plain").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    let turn = stopped(&mut h, &thread).await;
    assert_eq!(stop_reason(&turn), StopReason::Interrupted);
    let asked = controls(&h, "interrupt");
    assert_eq!(asked.len(), 1);
    assert!(asked[0].get("cancel_queued").is_none(), "{:?}", asked[0]);
    assert_eq!(answer(&h.ask(&thread, "next").await), "You said: next");
    assert!(infos(&h.history(&thread).await).is_empty(), "{:?}", infos(&h.history(&thread).await));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn tools_octet_cannot_serve_are_taken_away_and_the_updater_is_off() {
    let mut h = Harness::start("cd-walls").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    h.ask(&thread, "hello").await;
    let started = h
        .fake_record()
        .into_iter()
        .find(|entry| entry["who"] == "claude" && entry["args"].is_array())
        .unwrap();
    let args: Vec<String> = serde_json::from_value(started["args"].clone()).unwrap();
    assert_eq!(args.iter().filter(|arg| *arg == "--disallowedTools").count(), 1, "{args:?}");
    let refused: Vec<String> =
        value_of(&args, "--disallowedTools").unwrap().split(',').map(str::to_string).collect();
    assert_eq!(
        refused,
        ["ScheduleWakeup", "CronCreate", "CronDelete", "CronList", "RemoteTrigger", "Monitor"]
    );
    // Its own question with choices is left to it: Octet shows it.
    assert!(!refused.iter().any(|tool| tool == "AskUserQuestion"));
    // Claude's own sub-agents are left as they are.
    assert!(!refused.iter().any(|tool| tool == "Agent" || tool == "Task"));
    assert_eq!(started["disable_autoupdater"], "1");
    // The thread may still change files.
    assert_eq!(answer(&h.ask(&thread, "[access]").await), "access=normal");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn summarising_and_another_model_answering_are_said_in_the_thread() {
    let mut h = Harness::start("cd-said").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    let turn = h.ask(&thread, "[compact]").await;
    assert_eq!(infos(&turn), ["Claude Code summarised the earlier conversation to make room."]);
    match &turn.last().unwrap().kind {
        EventKind::TurnCompleted { usage: Some(usage), .. } => assert_eq!(usage.context_used, Some(12000)),
        other => panic!("{other:?}"),
    }
    let turn = h.ask(&thread, "[refusal]").await;
    assert_eq!(
        infos(&turn),
        ["claude-fake-opus declined to answer; this reply came from claude-fake-sonnet."]
    );
    assert_eq!(answer(&turn), "Answered by the other model.");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_limits_claude_code_gives_on_demand_are_shown_and_change_nothing_else() {
    let mut h = Harness::start("cd-usage").await;
    cue(&h, "fake-claude-usage", "good");
    let account = h.account("claude", "main").await;
    let thread = h.thread().await;
    h.ask(&thread, "hello").await;
    let deadline = tokio::time::Instant::now() + PATIENCE;
    let shown = loop {
        let accounts = h.client.accounts().await.unwrap();
        let found = accounts.into_iter().find(|known| known.id == account.id).unwrap();
        if found.usage.len() >= 4 {
            break found;
        }
        assert!(tokio::time::Instant::now() < deadline, "no usage was shown: {:?}", found.usage);
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let windows: Vec<(String, Option<f64>)> =
        shown.usage.iter().map(|window| (window.name.clone(), window.used_percent)).collect();
    assert_eq!(
        windows,
        [
            ("5 hour".to_string(), Some(42.0)),
            ("weekly".to_string(), Some(7.5)),
            ("weekly (Fake Opus)".to_string(), Some(90.0)),
            ("weekly (Fable)".to_string(), Some(55.0)),
        ]
    );
    assert!(shown.usage.iter().all(|window| window.resets_at.is_some()));
    assert!(shown.exhausted_until.is_none() && shown.limit_resets_at.is_none());
    // Asked after every turn of a running Claude Code; never stored.
    h.ask(&thread, "again").await;
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while controls(&h, "get_usage").len() < 2 {
        assert!(tokio::time::Instant::now() < deadline, "not asked again");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let history = h.history(&thread).await;
    assert_eq!(count(&history, |kind| matches!(kind, EventKind::UsageWindows { .. })), 0);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_claude_code_that_cannot_give_its_limits_is_not_asked_again() {
    for how in ["error", "silent", "empty"] {
        let mut h = Harness::start(&format!("cd-usage-{how}")).await;
        cue(&h, "fake-claude-usage", how);
        let account = h.account("claude", "main").await;
        let thread = h.thread().await;
        assert_eq!(answer(&h.ask(&thread, "one").await), "You said: one");
        // Longer than it is waited for.
        tokio::time::sleep(Duration::from_millis(3500)).await;
        assert_eq!(answer(&h.ask(&thread, "two").await), "You said: two");
        assert_eq!(answer(&h.ask(&thread, "three").await), "You said: three");
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(controls(&h, "get_usage").len(), 1, "{how}");
        let accounts = h.client.accounts().await.unwrap();
        let known = accounts.into_iter().find(|known| known.id == account.id).unwrap();
        assert!(known.usage.is_empty(), "{how}: {:?}", known.usage);
        let history = h.history(&thread).await;
        assert!(errors(&history).is_empty() && infos(&history).is_empty(), "{how}: {history:?}");
        h.finish().await;
    }
}
