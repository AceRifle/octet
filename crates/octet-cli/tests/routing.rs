//! What a thread runs on when usage runs out, and sub-agents: failover,
//! Model Profiles, taking over mid-task, setting accounts aside, the
//! `delegate` tool and alerts. The fake agent plays every provider.

mod common;

use common::*;
use octet_core::event::{ApprovalDecision, ErrorKind, EventKind, StopReason};
use octet_core::model::{Profile, Target};

/// The providers that can have more than one account on a computer.
const MULTI_ACCOUNT: [&str; 2] = ["claude", "codex"];

async fn switch_failover(h: &Harness, on: bool) {
    let mut settings = h.client.settings().await.unwrap();
    settings.failover = on;
    h.client.set_settings(settings).await.unwrap();
}

fn infos(events: &[octet_core::event::Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::Info { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn failover_is_off_until_switched_on() {
    for provider in MULTI_ACCOUNT {
        let mut h = Harness::start("failover").await;
        let first = h.account(provider, "first").await;
        let second = h.account(provider, "second").await;
        let thread = h.thread().await;
        assert!(!h.client.settings().await.unwrap().failover, "failover must start off");

        // Off: the thread stops and says why, and stays where it was.
        h.set_limited(&first, true);
        let events = h.ask(&thread, "hello").await;
        assert_eq!(stop_reason(&events), StopReason::Failed, "{provider}");
        assert_eq!(errors(&events).first().map(|(kind, _)| *kind), Some(ErrorKind::Limit), "{provider}");
        h.wait_for(&thread, |s| !s.meta.status.is_busy()).await;
        assert_eq!(h.snapshot(&thread).await.meta.account.as_deref(), Some(first.id.as_str()), "{provider}");

        // On: the next message goes to the account that has usage left.
        switch_failover(&h, true).await;
        let events = h.ask(&thread, "hello again").await;
        assert_eq!(stop_reason(&events), StopReason::Completed, "{provider}");
        assert!(answer(&events).contains("hello again"), "{provider}: {}", answer(&events));
        assert_eq!(h.snapshot(&thread).await.meta.account.as_deref(), Some(second.id.as_str()), "{provider}");
        h.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_running_task_carries_on_with_the_next_account() {
    for provider in MULTI_ACCOUNT {
        let mut h = Harness::start("takeover").await;
        let first = h.account(provider, "first").await;
        let second = h.account(provider, "second").await;
        switch_failover(&h, true).await;
        let thread = h.thread().await;

        h.hold(true);
        h.client.send(&thread, "[slow] long job").await.unwrap();
        h.until(&thread, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
        // The account runs out half-way through the answer.
        h.set_limited(&first, true);
        h.hold(false);

        let events = h.turn(&thread).await;
        assert_eq!(stop_reason(&events), StopReason::Completed, "{provider}");
        let text = answer(&events);
        assert!(
            text.contains("Took over:") && text.contains("long job"),
            "{provider}: not carried on: {text}"
        );
        let notes = infos(&events);
        assert!(
            notes.iter().any(|note| note.contains("Carrying on with the account “second”")),
            "{provider}: {notes:?}"
        );
        assert_eq!(h.snapshot(&thread).await.meta.account.as_deref(), Some(second.id.as_str()));
        // It stays on what works: the next message is not sent back first.
        h.set_limited(&first, false);
        assert_eq!(answer(&h.ask(&thread, "next").await), "You said: next", "{provider}");
        h.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn setting_an_account_aside_moves_its_work_on() {
    for provider in MULTI_ACCOUNT {
        let mut h = Harness::start("pause").await;
        let first = h.account(provider, "first").await;
        let second = h.account(provider, "second").await;
        switch_failover(&h, true).await;
        let thread = h.thread().await;

        h.hold(true);
        h.client.send(&thread, "[slow] long job").await.unwrap();
        h.until(&thread, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
        let accounts = h.client.pause_account(&first.id, true).await.unwrap();
        assert!(accounts.iter().any(|account| account.id == first.id && account.paused));

        let events = h.turn(&thread).await;
        h.hold(false);
        assert_eq!(stop_reason(&events), StopReason::Completed, "{provider}");
        assert!(answer(&events).contains("Took over:"), "{provider}: {}", answer(&events));
        assert!(infos(&events).iter().any(|note| note.contains("was set aside")), "{provider}");
        assert_eq!(h.snapshot(&thread).await.meta.account.as_deref(), Some(second.id.as_str()));

        // New threads do not start on an account that is set aside.
        let other = h.client.create_thread(&h.project, None, None, None).await.unwrap();
        assert_eq!(other.meta.account.as_deref(), Some(second.id.as_str()), "{provider}");
        let accounts = h.client.pause_account(&first.id, false).await.unwrap();
        assert!(accounts.iter().any(|account| account.id == first.id && !account.paused));
        h.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_profile_works_down_its_list_and_says_when_everything_is_used_up() {
    let mut h = Harness::start("profile").await;
    let claude = h.account("claude", "c1").await;
    let codex = h.account("codex", "x1").await;
    let mut first = Target::new("claude", "sonnet");
    first.effort = Some("high".into());
    let rows = vec![first, Target::new("codex", "gpt-fake-sol")];
    h.client
        .put_profile(Profile { alias: "coder".into(), rows: rows.clone(), accounts: None })
        .await
        .unwrap();

    let thread = h.client.create_profile_thread(&h.project, "coder", None).await.unwrap();
    assert_eq!(thread.meta.profile.as_deref(), Some("coder"));
    let thread = thread.meta.id;
    h.client.subscribe(&thread, 0).await.unwrap();
    assert_eq!(answer(&h.ask(&thread, "[model]").await), "model=sonnet effort=high");

    // The first row runs out before doing anything: the second row gets the
    // message, with the conversation so far.
    h.set_limited(&claude, true);
    let events = h.ask(&thread, "fix the bug").await;
    assert_eq!(stop_reason(&events), StopReason::Completed);
    let text = answer(&events);
    assert!(text.contains("fix the bug") && text.contains("[model]"), "not handed over: {text}");
    let moved = h.snapshot(&thread).await;
    assert_eq!(
        (moved.meta.target.provider.as_str(), moved.meta.account.as_deref()),
        ("codex", Some(codex.id.as_str()))
    );
    assert_eq!(moved.meta.profile.as_deref(), Some("coder"), "the thread must keep following the profile");

    // A new thread on the profile starts on the first row with usage left.
    let fresh = h.client.create_profile_thread(&h.project, "coder", None).await.unwrap();
    assert_eq!(fresh.meta.target.provider, "codex");

    // A profile limited to some accounts uses only those.
    let only_codex = Profile { alias: "codex-only".into(), rows, accounts: Some(vec![codex.id.clone()]) };
    h.client.put_profile(only_codex).await.unwrap();
    h.set_limited(&claude, false);
    let limited = h.client.create_profile_thread(&h.project, "codex-only", None).await.unwrap();
    assert_eq!(limited.meta.account.as_deref(), Some(codex.id.as_str()));

    // Everything has run out: the thread stops, says so, and raises an alert.
    h.set_limited(&codex, true);
    let events = h.ask(&thread, "and more").await;
    assert_eq!(stop_reason(&events), StopReason::Failed);
    assert_eq!(errors(&events).first().map(|(kind, _)| *kind), Some(ErrorKind::Limit));
    let said = infos(&events);
    assert!(
        said.iter().any(|text| text.contains("Every model and account in the profile “coder”")),
        "unclear: {said:?}"
    );
    assert!(
        h.alerts
            .iter()
            .any(|(from, title, _)| from.as_deref() == Some(thread.as_str())
                && title.starts_with("Out of usage")),
        "no alert: {:?}",
        h.alerts
    );

    let profiles = h.client.remove_profile("coder").await.unwrap();
    assert!(profiles.iter().all(|profile| profile.alias != "coder"));
    assert_eq!(h.snapshot(&thread).await.meta.profile, None, "a removed profile is not followed");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sub_agents_run_only_when_asked_and_on_any_provider() {
    let mut h = Harness::start("delegate").await;
    h.account("claude", "main").await;
    h.account("codex", "work").await;
    let catalog = h.client.catalog(false).await.unwrap();
    let thread =
        h.client.create_thread(&h.project, catalog[0].default_target(), None, None).await.unwrap().meta.id;
    h.client.subscribe(&thread, 0).await.unwrap();
    let children = |threads: &[octet_core::proto::ThreadSnapshot]| {
        threads.iter().filter(|other| other.meta.parent.as_deref() == Some(thread.as_str())).count()
    };

    // A plain request starts nothing.
    assert_eq!(answer(&h.ask(&thread, "please review this code").await), "You said: please review this code");
    assert_eq!(children(&h.client.threads(true).await.unwrap()), 0);

    // Told to, the AI hands a job to a read-only reviewer on another provider.
    let events = h.ask(&thread, "[delegate:code-reviewer:codex] [access] look at this").await;
    let text = answer(&events);
    assert!(text.starts_with("Delegate said:") && text.contains("access=read-only"), "{text}");
    let threads = h.client.threads(true).await.unwrap();
    assert_eq!(children(&threads), 1);
    let child = threads.iter().find(|other| other.meta.parent.as_deref() == Some(thread.as_str())).unwrap();
    assert_eq!(child.meta.target.provider, "codex");

    // A sub-agent cannot start sub-agents of its own: Octet's tool server
    // does not offer it that tool.
    let text = answer(&h.ask(&thread, "[delegate::codex] [delegate::claude] nested").await);
    assert!(text.contains("The tool server offers no delegate tool."), "{text}");

    // With the switch off, threads are not offered the tool at all.
    let mut settings = h.client.settings().await.unwrap();
    settings.sub_agents = false;
    h.client.set_settings(settings).await.unwrap();
    let plain = h.thread().await;
    assert_eq!(
        answer(&h.ask(&plain, "[delegate:explorer:] look around").await),
        "The tool server offers no delegate tool."
    );
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn alerts_follow_the_notifications_switch() {
    let mut h = Harness::start("alerts").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;

    for on in [true, false] {
        let mut settings = h.client.settings().await.unwrap();
        settings.notifications = on;
        h.client.set_settings(settings).await.unwrap();
        h.alerts.clear();

        h.client.send(&thread, "[tool] run it").await.unwrap();
        let asked = h.until(&thread, |kind| matches!(kind, EventKind::ApprovalRequest { .. })).await;
        let Some(EventKind::ApprovalRequest { id, .. }) = asked.last().map(|event| &event.kind) else {
            unreachable!()
        };
        h.client.approve(&thread, id, ApprovalDecision::Deny).await.unwrap();
        h.turn(&thread).await;
        h.wait_idle(&thread).await;
        let asked_for_answer = h.alerts.iter().any(|(_, title, _)| title.starts_with("Needs your answer"));
        assert_eq!(asked_for_answer, on, "notifications {on}: {:?}", h.alerts);
    }
    h.finish().await;
}
