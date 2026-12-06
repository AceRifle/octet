//! Who has a thread's browser: the AI by default; a person who takes it
//! over, until they hand it back or their windows have been gone for a
//! while. Decided by the real helper; no browser is needed for it (none is
//! found here: `OCTET_BROWSER_BIN` names nothing), and the hand-back limit
//! is shortened.

mod common;

use std::time::{Duration, Instant};

use common::browser::{logged, start_helper, until, PretendEngine, Window};
use common::*;
use octet_core::paths::Paths;
use octet_core::proto::{
    BrowserAnswer, BrowserCall, BrowserGo, BrowserHolder, BrowserInput, BrowserMessage, BrowserOp,
    BrowserState, BrowserWaitFor, Notification, Request,
};
use octet_engine::BrowserAddress;

const HAND_BACK: Duration = Duration::from_secs(6);
const ENV: &[(&str, &str)] = &[
    ("OCTET_BROWSER_HAND_BACK_SECS", "6"),
    ("OCTET_BROWSER_ORPHAN_SECS", "30"),
    ("OCTET_BROWSER_IDLE_SECS", "90"),
];

const TAKE_OVER_FIRST: &str = "Take over first.";
const USER_HAS_IT: &str =
    "The user is using the browser in this thread. Wait, or do something else, and try again later.";
const LEFT_ALONE: &str = "Nobody was at the browser any more, so it went back to the AI.";
const NO_BROWSER_PERSON: &str =
    "No browser was found on this computer. Open the browser pane to download one.";
const NO_BROWSER_AI: &str =
    "No browser was found on this computer. Tell the user they can download one from the \
                             browser pane or with `octet browser install`.";

fn no_browser() -> String {
    let nothing = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("no-browser-here.exe");
    nothing.to_string_lossy().into_owned()
}

fn setup_here() {
    let nothing = no_browser();
    let mut env: Vec<(&str, &str)> = ENV.to_vec();
    env.push(("OCTET_BROWSER_BIN", &nothing));
    common::setup(&env);
}

fn is_state(control: BrowserHolder) -> impl Fn(&Notification) -> bool {
    move |notice| matches!(notice, Notification::BrowserState(state) if state.control == control)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_person_takes_the_browser_over_and_hands_it_back() {
    setup_here();
    let mut h = Harness::start("browser-control").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;

    // No browser here: said in a sentence, and the AI keeps it.
    let none = h.client.browser_open(&thread, BrowserAddress::Port(3000)).await.unwrap_err();
    assert_eq!(none.to_string(), NO_BROWSER_PERSON);
    let (_, _, state) = h.client.browser_tabs(&thread).await.unwrap();
    assert_eq!(state.control, BrowserHolder::Ai);
    // (For a moment it was the person's, the first page being theirs.)
    let states: Vec<BrowserHolder> = h
        .notices_for(Duration::from_millis(300))
        .await
        .into_iter()
        .filter_map(|notice| match notice {
            Notification::BrowserState(state) => Some(state.control),
            _ => None,
        })
        .collect();
    assert_eq!(states, [BrowserHolder::Person, BrowserHolder::Ai]);

    // While the AI has it, a window only watches.
    let text = || BrowserInput::Text { text: "hello".into() };
    for refused in [
        h.client.browser_input(&thread, "t1", text()).await,
        h.client.browser_go(&thread, "t1", BrowserGo::Reload {}).await,
        h.client
            .browser_go(&thread, "t1", BrowserGo::Address { address: "http://localhost:1/".into() })
            .await,
        h.client.browser_close(&thread, "t1").await,
        h.client.browser_set(&thread, Some((390, 844)), None, Some(true)).await,
        h.client.browser_dialog(&thread, "t1", true, None).await,
        // The browser's more (`browser_more`): the same.
        h.client.browser_go(&thread, "t1", BrowserGo::HardReload {}).await,
        h.client.browser_stop(&thread, "t1").await.map(|_| ()),
        h.client.browser_zoom(&thread, 150).await,
        h.client.browser_find(&thread, "t1", "hello", true, true).await.map(|_| ()),
        h.client.browser_find_stop(&thread, "t1").await,
    ] {
        assert_eq!(refused.unwrap_err().to_string(), TAKE_OVER_FIRST);
    }
    // A picture changes nothing: whoever has the browser (here there is no
    // tab to take it of).
    let shot = h.client.browser_shot(&thread, "t1").await.unwrap_err();
    assert_eq!(shot.to_string(), "That tab is closed.");

    // Taking over: every window is told.
    h.client.browser_control(&thread, true).await.unwrap();
    h.notice(is_state(BrowserHolder::Person)).await;
    // Now what is refused is about the tab, not about who has it.
    let closed = h.client.browser_go(&thread, "t1", BrowserGo::Back {}).await.unwrap_err();
    assert_eq!(closed.to_string(), "That tab is closed.");
    // The size switch is the person's now.
    h.client.browser_set(&thread, Some((390, 844)), Some(true), Some(true)).await.unwrap();
    let told =
        h.notice(|notice| matches!(notice, Notification::BrowserState(state) if state.width == 390)).await;
    let Notification::BrowserState(state) = told else { unreachable!() };
    assert_eq!((state.height, state.dark, state.mobile, state.zoom), (844, true, true, 100));
    // And the zoom: the nearest of the levels, kept with the rest.
    h.client.browser_zoom(&thread, 140).await.unwrap();
    let told =
        h.notice(|notice| matches!(notice, Notification::BrowserState(state) if state.zoom != 100)).await;
    let Notification::BrowserState(state) = told else { unreachable!() };
    assert_eq!((state.zoom, state.width, state.mobile), (150, 390, true));
    let (_, _, state) = h.client.browser_tabs(&thread).await.unwrap();
    assert_eq!(state.zoom, 150);
    h.client.browser_zoom(&thread, 100).await.unwrap();
    h.notice(|notice| matches!(notice, Notification::BrowserState(state) if state.zoom == 100)).await;
    // What is about a tab says the tab is closed, as the rest.
    for closed in [
        h.client.browser_stop(&thread, "t1").await.map(|_| ()),
        h.client.browser_find(&thread, "t1", "hello", true, true).await.map(|_| ()),
        h.client.browser_find_stop(&thread, "t1").await,
        h.client.browser_shot(&thread, "t1").await.map(|_| ()),
    ] {
        assert_eq!(closed.unwrap_err().to_string(), "That tab is closed.");
    }
    // Handing back.
    h.client.browser_control(&thread, false).await.unwrap();
    h.notice(is_state(BrowserHolder::Ai)).await;
    assert_eq!(h.client.browser_input(&thread, "t1", text()).await.unwrap_err().to_string(), TAKE_OVER_FIRST);

    // A window that took over and went: after a while it is the AI's again.
    let mut other = Window::open(&h.paths).await;
    other.ask(Request::BrowserControl { thread: thread.clone(), take: true }).await.unwrap();
    h.notice(is_state(BrowserHolder::Person)).await;
    let went = Instant::now();
    drop(other);
    let told = h.notice(is_state(BrowserHolder::Ai)).await;
    let took = went.elapsed();
    let Notification::BrowserState(state) = told else { unreachable!() };
    assert_eq!(state.said.as_deref(), Some(LEFT_ALONE));
    assert!(took >= HAND_BACK - Duration::from_secs(1), "it went back after {took:?}");

    // The engine is replaced while the person has it: the helper carries on
    // with the next engine, and since no window could hand it back, it goes
    // back to the AI.
    h.client.browser_control(&thread, true).await.unwrap();
    h.notice(is_state(BrowserHolder::Person)).await;
    let (helpers, _) = logged(&h.paths);
    assert_eq!(helpers.len(), 1, "{}", common::browser::browser_log(&h.paths));
    octet_engine::stop_engine(&h.paths, true).await.unwrap();
    let replaced = Instant::now();
    h.reconnect().await;
    let mut seen = Vec::new();
    loop {
        let (_, _, state) = h.client.browser_tabs(&thread).await.unwrap();
        if seen.last() != Some(&state.control) {
            seen.push(state.control);
        }
        if state.control == BrowserHolder::Ai && state.said.as_deref() == Some(LEFT_ALONE) {
            break;
        }
        assert!(replaced.elapsed() < PATIENCE, "the browser never went back to the AI: {state:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(seen.contains(&BrowserHolder::Person), "the next engine never heard the person had it: {seen:?}");
    // The same helper.
    assert_eq!(logged(&h.paths).0, helpers);
    assert!(helpers[0].runs());

    // A second helper for the same home leaves at once.
    let mut second = start_helper(&h.paths);
    let began = Instant::now();
    until("the second helper to leave", || second.try_wait().unwrap().is_some()).await;
    assert!(began.elapsed() < Duration::from_secs(10));
    assert!(common::browser::browser_log(&h.paths).contains("another helper runs for this Octet home"));
    assert!(helpers[0].runs());

    // Stopping Octet stops the helper too.
    octet_engine::quit_all(&h.paths).await.unwrap();
    common::browser::all_gone("the helper to leave", &helpers).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_ais_tools_wait_while_the_person_has_the_browser() {
    setup_here();
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("browser-ai-side-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let paths = Paths::at(root.join("home"));
    let mut engine = PretendEngine::start(&paths).await;
    let thread = "th";
    let snapshot = || BrowserCall::Snapshot { tab: None, limit: None, within: None };

    // Only a person takes over or hands back.
    let refused = engine.ai(thread, BrowserCall::Control { take: true }).await.unwrap_err();
    assert_eq!(refused, "Only a person takes the browser over or hands it back.");
    // No browser here.
    let none = engine.ai(thread, BrowserCall::Open { address: "http://localhost:3000/".into() }).await;
    assert_eq!(none.unwrap_err(), NO_BROWSER_AI);
    // A person's first page that could not be opened leaves it with the AI.
    let none = engine.person(thread, 5, BrowserCall::Open { address: "http://localhost:3000/".into() }).await;
    assert_eq!(none.unwrap_err(), NO_BROWSER_PERSON);
    let first = engine.said(|message| matches!(message, BrowserMessage::State(_))).await;
    let BrowserMessage::State(first) = first else { unreachable!() };
    assert_eq!(first.control, BrowserHolder::Person);
    assert!(first.said.unwrap().starts_with("You opened this page, so you have the browser now."));
    let again = engine.said(|message| matches!(message, BrowserMessage::State(_))).await;
    assert!(matches!(again, BrowserMessage::State(BrowserState { control: BrowserHolder::Ai, .. })));
    let Ok(BrowserAnswer::Tabs { state, .. }) = engine.ai(thread, BrowserCall::Tabs {}).await else {
        panic!()
    };
    assert_eq!(state.control, BrowserHolder::Ai);
    // What only the AI's tools ask is not for a window.
    let window_asks = engine.person(thread, 5, snapshot()).await.unwrap_err();
    assert_eq!(window_asks, "That is for the AI's tools, not for a window.");
    // A wrong address is said before anything starts.
    let wrong =
        engine.ai(thread, BrowserCall::Open { address: "javascript:alert(1)".into() }).await.unwrap_err();
    assert!(!wrong.is_empty());

    // The person takes over.
    engine.person(thread, 5, BrowserCall::Control { take: true }).await.unwrap();
    let state = engine.said(|message| matches!(message, BrowserMessage::State(_))).await;
    assert!(matches!(state, BrowserMessage::State(BrowserState { control: BrowserHolder::Person, .. })));
    // The AI's acting is refused with the sentence; its reading is not.
    for acting in [
        BrowserCall::Open { address: "http://localhost:3000/".into() },
        BrowserCall::Act {
            tab: None,
            action: octet_core::proto::BrowserAction::Press { keys: "Enter".into(), reference: None },
            limit_ms: None,
        },
        BrowserCall::Evaluate { tab: None, script: "1".into(), limit_ms: None },
        BrowserCall::Set { width: Some(390), height: None, dark: None, mobile: None, zoom: None },
        BrowserCall::Close { tab: None },
        BrowserCall::Go { tab: None, go: BrowserGo::Reload {} },
        BrowserCall::Set { width: None, height: None, dark: None, mobile: None, zoom: Some(200) },
        BrowserCall::Go { tab: None, go: BrowserGo::HardReload {} },
        BrowserCall::Go { tab: None, go: BrowserGo::Stop {} },
        BrowserCall::Find { tab: None, text: "x".into(), forward: true, fresh: true },
        BrowserCall::FindStop { tab: None },
    ] {
        assert_eq!(engine.ai(thread, acting).await.unwrap_err(), USER_HAS_IT);
    }
    let Ok(BrowserAnswer::Tabs { state, .. }) = engine.ai(thread, BrowserCall::Tabs {}).await else {
        panic!()
    };
    assert_eq!(state.control, BrowserHolder::Person);
    let reading = [
        snapshot(),
        BrowserCall::Console { tab: None, since: 0, kinds: Vec::new() },
        BrowserCall::Wait { tab: None, what: BrowserWaitFor::Settled {}, limit_ms: Some(100) },
        BrowserCall::Shot { tab: None },
    ];
    for read in reading {
        assert_eq!(engine.ai(thread, read).await.unwrap_err(), "No page is open in this thread's browser.");
    }

    // The window that took over goes; the engine says so.
    let went = Instant::now();
    engine.ask(BrowserOp::WindowGone { conn: 5 }).await.unwrap();
    let back = engine
        .said(|message| matches!(message, BrowserMessage::State(state) if state.control == BrowserHolder::Ai))
        .await;
    assert!(went.elapsed() >= HAND_BACK - Duration::from_secs(1));
    assert!(matches!(back, BrowserMessage::State(state) if state.said.as_deref() == Some(LEFT_ALONE)));
    engine.ai(thread, BrowserCall::Close { tab: None }).await.unwrap_err();

    // The engine is replaced while the person has it: the helper tells the
    // next one, which can no longer reach that window.
    engine.person(thread, 5, BrowserCall::Control { take: true }).await.unwrap();
    engine.go();
    let replaced = Instant::now();
    tokio::time::sleep(Duration::from_secs(1)).await;
    engine.accept().await;
    let told = engine.said(|message| matches!(message, BrowserMessage::State(_))).await;
    assert!(
        matches!(told, BrowserMessage::State(BrowserState { control: BrowserHolder::Person, .. })),
        "{told:?}"
    );
    engine
        .said(|message| matches!(message, BrowserMessage::State(state) if state.control == BrowserHolder::Ai))
        .await;
    assert!(replaced.elapsed() >= HAND_BACK - Duration::from_secs(1));

    // Stopping Octet: the helper leaves.
    engine.ask(BrowserOp::Quit {}).await.unwrap();
    assert!(engine.helper_ended_within(Duration::from_secs(20)).await, "the helper stayed");
    let log = common::browser::browser_log(&paths);
    assert!(log.contains("leaving: Octet is being stopped"), "{log}");
    // Nothing of what was asked is in its log.
    assert!(!log.contains("javascript") && !log.contains("alert"), "{log}");
}
