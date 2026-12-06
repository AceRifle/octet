//! A thread's browser with the real browser of this computer (Edge or
//! Chrome; on a profile folder of the test's own, never the user's). These
//! pass without running, after one line saying so, when no browser is
//! found here, unless `OCTET_BROWSER_REQUIRED=1`. They run one at a time.
//!
//! - A window: opens a first page (and so has the browser), follows it,
//!   clicks and types, hands back; the engine is replaced; the browser is
//!   killed from outside; archiving; stopping Octet.
//! - The AI's tools, asked as the engine does (no window can): reading what
//!   the person typed, refused while the person has the browser, two
//!   threads' cookies kept apart, tab names, a person who keeps the browser
//!   when an address of theirs is refused, a thread that goes.
//! - The browser's more (`browser_more`), from a window through the engine
//!   and the helper: a zoom that clicks land in, a picture, finding, stopping
//!   a load that never ends, a hard reload.

mod common;

use std::time::Duration;

use base64::Engine as _;
use common::browser::{
    all_gone, browser_or_skip, kept, logged, running_with, PretendEngine, Site, Window, ONE_BROWSER,
};
use common::*;
use octet_core::paths::Paths;
use octet_core::proto::{
    BrowserAction, BrowserAnswer, BrowserButton, BrowserCall, BrowserGo, BrowserHolder, BrowserInput,
    BrowserLoad, BrowserMessage, BrowserModifiers, BrowserMouse, BrowserOp, BrowserWaitFor,
    BrowserWaitOutcome, Notification, Request, Response,
};
use octet_engine::BrowserAddress;

const ENV: &[(&str, &str)] = &[
    ("OCTET_BROWSER_ORPHAN_SECS", "60"),
    ("OCTET_BROWSER_IDLE_SECS", "120"),
    ("OCTET_BROWSER_HAND_BACK_SECS", "120"),
];

const USER_HAS_IT: &str =
    "The user is using the browser in this thread. Wait, or do something else, and try again later.";
const DIED: &str =
    "The browser stopped by itself, so this thread's tabs closed. Opening a page starts it again.";
const TYPED: &str = "typed by the person";

fn click(action: BrowserMouse, x: f64, y: f64) -> BrowserInput {
    BrowserInput::Mouse {
        action,
        x,
        y,
        button: BrowserButton::Left,
        clicks: 1,
        modifiers: BrowserModifiers::default(),
    }
}

/// Click into the text box at the top left of the test page.
fn into_the_box() -> [BrowserInput; 2] {
    [click(BrowserMouse::Press, 100.0, 30.0), click(BrowserMouse::Release, 100.0, 30.0)]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_window_opens_follows_takes_over_and_hands_back() {
    let _one = ONE_BROWSER.lock().await;
    if !browser_or_skip("browser-window") {
        return;
    }
    let site = Site::start();
    let mut h = Harness::start_kept("browser-window", ENV).await;
    h.account("claude", "main").await;
    let thread = h.thread().await;

    // A first page from a window: theirs, and the state says so.
    let (tab, load) = h.client.browser_open(&thread, BrowserAddress::Address(&site.url("/"))).await.unwrap();
    assert_eq!((tab.id.as_str(), load), ("t1", BrowserLoad::Loaded));
    let (tabs, _, state) = h.client.browser_tabs(&thread).await.unwrap();
    assert_eq!(tabs.len(), 1);
    assert_eq!(tabs[0].url, site.url("/"));
    assert_eq!(state.control, BrowserHolder::Person);
    assert!(state.said.as_deref().unwrap_or_default().starts_with("You opened this page"), "{state:?}");

    // Following: pictures, each acknowledged, no larger than asked, and a
    // sharp one once the page is still.
    h.client.browser_attach(&thread, "t1", 800, 500).await.unwrap();
    let mut pictures = 0;
    loop {
        let told = h.notice(|notice| matches!(notice, Notification::BrowserFrame { .. })).await;
        let Notification::BrowserFrame { thread: of, tab, seq, width, height, sharp, jpeg } = told else {
            unreachable!()
        };
        assert_eq!((of.as_str(), tab.as_str()), (thread.as_str(), "t1"));
        assert!(width <= 800 && height <= 500 && width > 0, "{width}x{height}");
        let bytes = base64::engine::general_purpose::STANDARD.decode(jpeg).unwrap();
        assert_eq!(&bytes[..2], &[0xFF, 0xD8], "not a JPEG picture");
        pictures += 1;
        h.client.browser_ack(&thread, "t1", seq).await.unwrap();
        if sharp {
            break;
        }
    }
    println!("following: {pictures} pictures up to the sharp one");

    // Clicking and typing, in the page's own pixels.
    for input in into_the_box() {
        h.client.browser_input(&thread, "t1", input).await.unwrap();
    }
    h.client.browser_input(&thread, "t1", BrowserInput::Text { text: "hello window".into() }).await.unwrap();
    // The new title reaches the windows, and pictures of the change come
    // (each acknowledged, or the next would not).
    let (mut titled, mut pictured) = (false, false);
    while !(titled && pictured) {
        let told = h
            .notice(|notice| {
                matches!(notice, Notification::BrowserFrame { .. } | Notification::BrowserTabs { .. })
            })
            .await;
        match told {
            Notification::BrowserFrame { seq, .. } => {
                pictured = true;
                h.client.browser_ack(&thread, "t1", seq).await.unwrap();
            }
            Notification::BrowserTabs { tabs, .. } => {
                titled |= tabs.first().is_some_and(|tab| tab.title == "typed: hello window");
            }
            _ => unreachable!(),
        }
    }

    // Handing back: the window only watches again.
    h.client.browser_control(&thread, false).await.unwrap();
    let typed = h.client.browser_input(&thread, "t1", BrowserInput::Text { text: "more".into() }).await;
    assert_eq!(typed.unwrap_err().to_string(), "Take over first.");
    h.client.browser_control(&thread, true).await.unwrap();
    h.client.browser_go(&thread, "t1", BrowserGo::Reload {}).await.unwrap();
    h.client.browser_detach(&thread, "t1").await.unwrap();

    // The engine is replaced: the tab carries on, still the person's.
    let (helpers, browsers) = logged(&h.paths);
    assert_eq!((helpers.len(), browsers.len()), (1, 1), "{}", common::browser::browser_log(&h.paths));
    octet_engine::stop_engine(&h.paths, true).await.unwrap();
    h.reconnect().await;
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        let (tabs, _, state) = h.client.browser_tabs(&thread).await.unwrap();
        if tabs.len() == 1 && state.control == BrowserHolder::Person {
            assert_eq!(tabs[0].id, "t1");
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "the next engine never heard of the tab");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(logged(&h.paths), (helpers.clone(), browsers.clone()), "the helper or its browser changed");

    // The browser is killed from outside: the tabs are gone, with why.
    common::browser::kill(browsers[0].pid);
    let told = h
        .notice(|notice| matches!(notice, Notification::BrowserState(state) if state.said.as_deref() == Some(DIED)))
        .await;
    assert!(matches!(told, Notification::BrowserState(state) if state.thread == thread));
    assert!(h.client.browser_tabs(&thread).await.unwrap().0.is_empty());
    // The next page starts it again (the person still has it), and the
    // windows are told the sentence about the closed tabs is over.
    let (tab, _) = h.client.browser_open(&thread, BrowserAddress::Address(&site.url("/"))).await.unwrap();
    let told = h
        .notice(|notice| matches!(notice, Notification::BrowserState(state) if state.thread == thread))
        .await;
    let Notification::BrowserState(told) = told else { unreachable!() };
    assert_ne!(told.said.as_deref(), Some(DIED), "{told:?}");
    let (tabs, _, state) = h.client.browser_tabs(&thread).await.unwrap();
    assert_eq!(tabs[0].id, tab.id);
    assert_eq!(state, told);
    assert_eq!(state.control, BrowserHolder::Person);
    let (_, browsers) = logged(&h.paths);
    assert_eq!(browsers.len(), 2);

    // Archiving the thread closes its tabs; its downloads stay.
    let downloads = h.paths.root().join("browser").join("downloads").join(&thread);
    h.client.archive(&thread, true).await.unwrap();
    h.notice(|notice| matches!(notice, Notification::BrowserTabs { thread: of, tabs, .. } if *of == thread && tabs.is_empty()))
        .await;
    assert!(downloads.is_dir(), "the thread's downloads went");

    // Stopping Octet leaves nothing running.
    octet_engine::quit_all(&h.paths).await.unwrap();
    all_gone("the helper and its browsers to leave", &[helpers, browsers].concat()).await;
    common::browser::until("no browser of the test's own to be left", || {
        running_with(&["octet-browser-cli", "browser-window"]).is_empty()
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_ais_tools_read_act_and_keep_threads_apart() {
    let _one = ONE_BROWSER.lock().await;
    if !browser_or_skip("browser-ai") {
        return;
    }
    common::setup(ENV);
    let site = Site::start();
    let root = kept("browser-ai");
    let paths = Paths::at(root.join("home"));
    let mut engine = PretendEngine::start(&paths).await;

    // The AI opens a page: its current tab.
    let Ok(BrowserAnswer::Opened { tab, load }) =
        engine.ai("a", BrowserCall::Open { address: site.url("/") }).await
    else {
        panic!("the page did not open")
    };
    assert_eq!((tab.id.as_str(), load), ("t1", BrowserLoad::Loaded));
    let Ok(BrowserAnswer::Tabs { current, state, .. }) = engine.ai("a", BrowserCall::Tabs {}).await else {
        panic!()
    };
    assert_eq!((current.as_deref(), state.control), (Some("t1"), BrowserHolder::Ai));

    // The person takes over and types.
    engine.person("a", 9, BrowserCall::Control { take: true }).await.unwrap();
    for input in into_the_box() {
        engine.person("a", 9, BrowserCall::Input { tab: "t1".into(), input }).await.unwrap();
    }
    let text = BrowserInput::Text { text: TYPED.into() };
    engine.person("a", 9, BrowserCall::Input { tab: "t1".into(), input: text }).await.unwrap();
    // The AI can read it…
    let Ok(BrowserAnswer::Snapshot { text, title, .. }) =
        engine.ai("a", BrowserCall::Snapshot { tab: None, limit: None, within: None }).await
    else {
        panic!("no snapshot")
    };
    assert!(text.contains(TYPED), "the snapshot does not show what was typed:\n{text}");
    assert_eq!(title, format!("typed: {TYPED}"));
    // …and cannot act.
    let press = || BrowserCall::Act {
        tab: None,
        action: BrowserAction::Press { keys: "End".into(), reference: None },
        limit_ms: None,
    };
    assert_eq!(engine.ai("a", press()).await.unwrap_err(), USER_HAS_IT);
    // Handed back, it can.
    engine.person("a", 9, BrowserCall::Control { take: false }).await.unwrap();
    let Ok(BrowserAnswer::Acted { tab, .. }) = engine.ai("a", press()).await else {
        panic!("it could not act")
    };
    assert_eq!(tab, "t1");
    let script = "document.getElementById('box').value".to_string();
    let Ok(BrowserAnswer::Evaluated { text, threw, .. }) =
        engine.ai("a", BrowserCall::Evaluate { tab: None, script, limit_ms: None }).await
    else {
        panic!()
    };
    assert!(!threw && text.contains(TYPED), "{text}");
    let Ok(BrowserAnswer::Console { entries, .. }) =
        engine.ai("a", BrowserCall::Console { tab: None, since: 0, kinds: Vec::new() }).await
    else {
        panic!()
    };
    assert!(entries.iter().any(|entry| entry.text.contains("hello console")), "{entries:?}");
    let wait = BrowserCall::Wait {
        tab: None,
        what: BrowserWaitFor::Text { text: "A page to type into".into() },
        limit_ms: None,
    };
    let Ok(BrowserAnswer::Waited { outcome, .. }) = engine.ai("a", wait).await else { panic!() };
    assert!(matches!(outcome, BrowserWaitOutcome::Happened), "{outcome:?}");
    let picture = root.join("page.png");
    let shot = BrowserCall::Screenshot { tab: None, path: picture.clone(), whole_page: false };
    let Ok(BrowserAnswer::Pictured { width, .. }) = engine.ai("a", shot).await else { panic!() };
    assert!(width > 0 && picture.is_file());

    // Two threads, two compartments: their cookies are their own.
    let go = |address: String| BrowserCall::Go { tab: None, go: BrowserGo::Address { address } };
    engine.ai("a", go(site.url("/set-apple"))).await.unwrap();
    engine.ai("a", go(site.url("/show"))).await.unwrap();
    let Ok(BrowserAnswer::Opened { tab: b_tab, .. }) =
        engine.ai("b", BrowserCall::Open { address: site.url("/show") }).await
    else {
        panic!()
    };
    assert_eq!(b_tab.id, "t1", "each thread names its own tabs");
    let cookie = || BrowserCall::Evaluate { tab: None, script: "document.cookie".into(), limit_ms: None };
    let Ok(BrowserAnswer::Evaluated { text: a_cookie, .. }) = engine.ai("a", cookie()).await else {
        panic!()
    };
    let Ok(BrowserAnswer::Evaluated { text: b_cookie, .. }) = engine.ai("b", cookie()).await else {
        panic!()
    };
    assert!(a_cookie.contains("flavor=apple"), "{a_cookie}");
    assert!(!b_cookie.contains("flavor"), "the other thread sees the cookie: {b_cookie}");

    // A name is not given again while the browser runs.

    engine.ai("a", BrowserCall::Close { tab: None }).await.unwrap();
    engine.said(|message| matches!(message, BrowserMessage::Tabs { thread, tabs, .. } if thread == "a" && tabs.is_empty())).await;
    let Ok(BrowserAnswer::Opened { tab, .. }) =
        engine.ai("a", BrowserCall::Open { address: site.url("/") }).await
    else {
        panic!()
    };

    assert_eq!(tab.id, "t2");

    // A person who has the browser keeps it when an address of theirs is
    // refused, also with no tab open: only the first page that gave it to
    // them could hand it back by failing.
    let holder = |answer: Result<BrowserAnswer, String>| match answer {
        Ok(BrowserAnswer::Tabs { tabs, state, .. }) => (tabs.len(), state.control),
        other => panic!("{other:?}"),
    };
    let Ok(BrowserAnswer::Opened { tab, .. }) =
        engine.person("c", 9, BrowserCall::Open { address: site.url("/") }).await
    else {
        panic!("the person's first page did not open")
    };
    assert_eq!(holder(engine.ai("c", BrowserCall::Tabs {}).await), (1, BrowserHolder::Person));
    engine.person("c", 9, BrowserCall::Close { tab: Some(tab.id) }).await.unwrap();
    engine.said(|message| matches!(message, BrowserMessage::Tabs { thread, tabs, .. } if thread == "c" && tabs.is_empty())).await;
    let refused = engine.person("c", 9, BrowserCall::Open { address: "javascript:alert(1)".into() }).await;
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(holder(engine.ai("c", BrowserCall::Tabs {}).await), (0, BrowserHolder::Person));

    // The helper carries on with the next engine, and tells it what is open.
    engine.go();
    tokio::time::sleep(Duration::from_secs(1)).await;
    engine.accept().await;
    // In no set order: the helper tells each thread it knows.
    let mut told = std::collections::BTreeMap::new();
    while told.len() < 2 {
        let message = engine
            .said(|message| matches!(message, BrowserMessage::Tabs { thread, .. } if thread == "a" || thread == "b"))
            .await;
        let BrowserMessage::Tabs { thread, tabs, .. } = message else { unreachable!() };

        told.insert(thread, tabs.len());
    }
    assert_eq!(told, [("a".to_string(), 1), ("b".to_string(), 1)].into());

    // Archived: the tabs go, the downloads stay. Gone for good: they go too.
    let downloads = paths.root().join("browser").join("downloads");
    assert!(downloads.join("a").is_dir() && downloads.join("b").is_dir());
    engine.ask(BrowserOp::ThreadGone { thread: "b".into(), deleted: false }).await.unwrap();
    let Ok(BrowserAnswer::Tabs { tabs, .. }) = engine.ai("b", BrowserCall::Tabs {}).await else { panic!() };
    assert!(tabs.is_empty());
    engine.ask(BrowserOp::ThreadGone { thread: "a".into(), deleted: true }).await.unwrap();
    common::browser::until("the gone thread's downloads to go", || !downloads.join("a").exists()).await;
    assert!(downloads.join("b").is_dir());

    // Stopping Octet: the helper closes the browser and leaves.
    let (_, browsers) = logged(&paths);
    engine.ask(BrowserOp::Quit {}).await.unwrap();
    assert!(engine.helper_ended_within(PATIENCE).await, "the helper stayed");
    all_gone("the browser to stop", &browsers).await;
    common::browser::until("no browser of the test's own to be left", || {
        running_with(&["octet-browser-cli", "browser-ai"]).is_empty()
    })
    .await;
    // Its log has where pages were, never what they said or what was typed.
    let log = common::browser::browser_log(&paths);
    for never in [TYPED, "apple", "/set-", "/show", "hello console"] {
        assert!(!log.contains(never), "`{never}` is in the helper's log:\n{log}");
    }
    assert!(log.contains(&format!("a page at http://127.0.0.1:{}", site.port)), "{log}");
}

/// A PNG's width and height (its first chunk).
fn png_size(png: &str) -> (u32, u32) {
    let bytes = base64::engine::general_purpose::STANDARD.decode(png).unwrap();
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "not a PNG picture");
    let number = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
    (number(16), number(20))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_window_zooms_finds_takes_a_picture_and_stops_a_load() {
    let _one = ONE_BROWSER.lock().await;
    if !browser_or_skip("browser-more") {
        return;
    }
    let site = Site::start();
    let mut h = Harness::start_kept("browser-more", ENV).await;
    h.account("claude", "main").await;
    assert!(h.client.can("browser_more"));
    let thread = h.thread().await;
    let (tab, _) = h.client.browser_open(&thread, BrowserAddress::Address(&site.url("/"))).await.unwrap();
    assert_eq!(tab.id, "t1");

    // At 200%: the state says so, the picture stays the pane's size, and a
    // click where the person sees the box lands in it (the box is the page's
    // 400 × 60 at its top left: 800 × 120 here, so 700, 100 is in it only
    // when zoomed).
    h.client.browser_zoom(&thread, 190).await.unwrap();
    let (_, _, state) = h.client.browser_tabs(&thread).await.unwrap();
    assert_eq!((state.zoom, state.width, state.height), (200, 1280, 800));
    assert_eq!(png_size(&h.client.browser_shot(&thread, "t1").await.unwrap()), (1280, 800));
    for input in [click(BrowserMouse::Press, 700.0, 100.0), click(BrowserMouse::Release, 700.0, 100.0)] {
        h.client.browser_input(&thread, "t1", input).await.unwrap();
    }
    h.client.browser_input(&thread, "t1", BrowserInput::Text { text: "zoomed".into() }).await.unwrap();
    h.notice(|notice| {
        matches!(notice, Notification::BrowserTabs { tabs, .. } if tabs.first().is_some_and(|tab| tab.title == "typed: zoomed"))
    })
    .await;

    // Finding: counted, nothing for what is not there, and over.
    assert_eq!(h.client.browser_find(&thread, "t1", "PAGE to type", true, true).await.unwrap(), (1, 1));
    assert_eq!(h.client.browser_find(&thread, "t1", "PAGE to type", true, false).await.unwrap(), (1, 1));
    assert_eq!(h.client.browser_find(&thread, "t1", "not on it", true, true).await.unwrap(), (0, 0));
    assert_eq!(h.client.browser_find(&thread, "t1", "", true, true).await.unwrap(), (0, 0));
    h.client.browser_find_stop(&thread, "t1").await.unwrap();
    // Back to 100%: left out of the state on the wire.
    h.client.browser_zoom(&thread, 100).await.unwrap();
    let (_, _, state) = h.client.browser_tabs(&thread).await.unwrap();
    assert_eq!(state.zoom, 100);
    assert!(serde_json::to_value(&state).unwrap().get("zoom").is_none());

    // A page that never finishes: the tabs say it loads; Stop ends it, the
    // tab is answered not loading, and the window that went there is
    // answered without a failure.
    let mut other = Window::open(&h.paths).await;
    let go = Request::BrowserGo {
        thread: thread.clone(),
        tab: "t1".into(),
        go: BrowserGo::Address { address: site.url("/hang") },
    };
    let stopping = async {
        h.notice(|notice| {
            matches!(notice, Notification::BrowserTabs { tabs, .. }
                if tabs.first().is_some_and(|tab| tab.loading && tab.url.ends_with("/hang")))
        })
        .await;
        h.client.browser_stop(&thread, "t1").await
    };
    let (went, stopped) = tokio::join!(other.ask(go), stopping);
    let stopped = stopped.unwrap();
    assert!(!stopped.loading, "{stopped:?}");
    assert!(stopped.url.ends_with("/hang"), "{stopped:?}");
    assert!(matches!(went, Ok(Response::Ok)), "{went:?}");
    h.notice(|notice| {
        matches!(notice, Notification::BrowserTabs { tabs, .. } if tabs.first().is_some_and(|tab| !tab.loading))
    })
    .await;
    drop(other);

    // A hard reload of a page that loads: answered once it has.
    h.client.browser_go(&thread, "t1", BrowserGo::Address { address: site.url("/") }).await.unwrap();
    h.client.browser_go(&thread, "t1", BrowserGo::HardReload {}).await.unwrap();

    // Stopping Octet leaves nothing running.
    let (helpers, browsers) = logged(&h.paths);
    octet_engine::quit_all(&h.paths).await.unwrap();
    all_gone("the helper and its browsers to leave", &[helpers, browsers].concat()).await;
    common::browser::until("no browser of the test's own to be left", || {
        running_with(&["octet-browser-cli", "browser-more"]).is_empty()
    })
    .await;
}
