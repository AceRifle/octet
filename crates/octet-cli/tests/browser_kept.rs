//! *Keep me signed in here*, with the real browser of this computer (Edge
//! or Chrome, on folders of the test's own, never the user's), asked as the
//! engine asks the helper. Pages are on 127.0.0.1, and "another site" is a
//! name under `.test` the browser is told is this computer, so nothing
//! leaves it. These pass without running, after one line saying so, when no
//! browser is found here, unless `OCTET_BROWSER_REQUIRED=1`.
//!
//! Cookies are only ever read the way a page reads them (`document.cookie`):
//! no file of the browser's is opened here either.

mod common;

use std::time::Duration;

use common::browser::{
    all_gone, browser_or_skip, kept, logged, running_with, PretendEngine, Site, ONE_BROWSER,
};
use common::*;
use octet_core::paths::Paths;
use octet_core::proto::{BrowserAnswer, BrowserCall, BrowserGo, BrowserMessage, BrowserOp, BrowserSites};

const ENV: &[(&str, &str)] = &[
    ("OCTET_BROWSER_ORPHAN_SECS", "60"),
    ("OCTET_BROWSER_IDLE_SECS", "120"),
    ("OCTET_BROWSER_HAND_BACK_SECS", "120"),
    ("OCTET_BROWSER_ARGS", "\"--host-resolver-rules=MAP *.test 127.0.0.1\""),
];

const FORGOTTEN: &str =
    "The sign-ins kept for this project were forgotten, so this thread's tabs closed. Opening a page starts afresh.";

fn keep(thread: &str, project: Option<&str>) -> BrowserOp {
    BrowserOp::Place { thread: thread.into(), kept: project.map(str::to_string) }
}

/// What a page of the thread's current tab reads as its cookies.
async fn cookie(engine: &mut PretendEngine, thread: &str) -> String {
    let read = BrowserCall::Evaluate { tab: None, script: "document.cookie".into(), limit_ms: None };
    match engine.ai(thread, read).await {
        // The value comes as JSON text.
        Ok(BrowserAnswer::Evaluated { text, threw: false, .. }) => {
            serde_json::from_str(&text).unwrap_or(text)
        }
        other => panic!("the cookie of {thread} could not be read: {other:?}"),
    }
}

async fn open(engine: &mut PretendEngine, thread: &str, address: String) -> String {
    match engine.ai(thread, BrowserCall::Open { address: address.clone() }).await {
        Ok(BrowserAnswer::Opened { tab, .. }) => tab.id,
        other => panic!("{thread} could not open {address}: {other:?}"),
    }
}

async fn tabs(engine: &mut PretendEngine, thread: &str) -> Vec<String> {
    match engine.ai(thread, BrowserCall::Tabs {}).await {
        Ok(BrowserAnswer::Tabs { tabs, .. }) => tabs.into_iter().map(|tab| tab.url).collect(),
        other => panic!("{other:?}"),
    }
}

/// Wait until the thread's tabs are open again at these addresses.
async fn reopened(engine: &mut PretendEngine, thread: &str, wanted: &[String]) {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        let now = tabs(engine, thread).await;
        if now == wanted {
            return;
        }
        assert!(tokio::time::Instant::now() < deadline, "{thread}'s tabs were not opened again: {now:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Stop Octet (the helper leaves, its browsers close) and start it again.
async fn again(engine: PretendEngine, paths: &Paths) -> PretendEngine {
    let mut engine = engine;
    let (_, browsers) = logged(paths);
    engine.ask(BrowserOp::Quit {}).await.unwrap();
    let most = octet_browser::KEPT_CLOSE_LIMIT + Duration::from_secs(30);
    assert!(engine.helper_ended_within(most).await, "the helper stayed");
    all_gone("the browsers to stop", &browsers).await;
    drop(engine);
    PretendEngine::start(paths).await
}

/// A sign-in made just before Octet is stopped, or just before the switch
/// is turned off and on again, is still there afterwards: the kept browser
/// is closed so that it writes what it keeps, and is not ended before.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_sign_in_made_just_before_octet_stops_is_kept() {
    let _one = ONE_BROWSER.lock().await;
    if !browser_or_skip("browser-kept-soon") {
        return;
    }
    common::setup(ENV);
    let site = Site::start();
    let root = kept("browser-kept-soon");
    let paths = Paths::at(root.join("home"));
    let mut engine = PretendEngine::start(&paths).await;
    let me = std::process::id();

    // Signed in, and Octet stopped two seconds later.
    engine.ask(keep("a1", Some("project-a"))).await.unwrap();
    open(&mut engine, "a1", site.url(&format!("/keep-soon-{me}"))).await;
    let soon = format!("flavor=soon-{me}");
    assert_eq!(cookie(&mut engine, "a1").await, soon);
    tokio::time::sleep(Duration::from_secs(2)).await;
    let mut engine = again(engine, &paths).await;
    engine.ask(keep("a1", Some("project-a"))).await.unwrap();
    open(&mut engine, "a1", site.url("/show")).await;
    assert_eq!(cookie(&mut engine, "a1").await, soon, "the sign-in made just before the stop is gone");

    // Signed in again, and two seconds later the switch off and on again.
    let go = |address: String| BrowserCall::Go { tab: None, go: BrowserGo::Address { address } };
    let flipped = std::time::Instant::now();
    engine.ai("a1", go(site.url(&format!("/keep-flip-{me}")))).await.unwrap();
    engine.ai("a1", go(site.url("/show"))).await.unwrap();
    let flip = format!("flavor=flip-{me}");
    assert_eq!(cookie(&mut engine, "a1").await, flip);
    tokio::time::sleep(Duration::from_secs(2).saturating_sub(flipped.elapsed())).await;
    engine.ask(keep("a1", None)).await.unwrap();
    reopened(&mut engine, "a1", &[site.url("/show")]).await;
    assert!(!cookie(&mut engine, "a1").await.contains("flavor"), "switched off, it has the kept cookie");
    engine.ask(keep("a1", Some("project-a"))).await.unwrap();
    reopened(&mut engine, "a1", &[site.url("/show")]).await;
    assert_eq!(cookie(&mut engine, "a1").await, flip, "the switch lost the sign-in");
    // …and it lasts through a stop too.
    let mut engine = again(engine, &paths).await;
    engine.ask(keep("a1", Some("project-a"))).await.unwrap();
    open(&mut engine, "a1", site.url("/show")).await;
    assert_eq!(cookie(&mut engine, "a1").await, flip);

    let (_, browsers) = logged(&paths);
    engine.ask(BrowserOp::Quit {}).await.unwrap();
    assert!(engine.helper_ended_within(PATIENCE).await, "the helper stayed");
    all_gone("the browsers to stop", &browsers).await;
    common::browser::until("no browser of the test's own to be left", || {
        running_with(&["octet-browser-cli", "browser-kept-soon"]).is_empty()
    })
    .await;
    // The helper said how long the kept browser took to close.
    let log = common::browser::browser_log(&paths);
    assert!(log.contains("a kept browser closed after"), "{log}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sign_ins_kept_for_a_project_are_shared_by_its_threads_and_last() {
    let _one = ONE_BROWSER.lock().await;
    if !browser_or_skip("browser-kept") {
        return;
    }
    common::setup(ENV);
    let site = Site::start();
    let other = |path: &str| format!("http://other.test:{}{path}", site.port);
    let root = kept("browser-kept");
    let paths = Paths::at(root.join("home"));
    let kept_folder = paths.root().join("browser").join("kept");
    let mut engine = PretendEngine::start(&paths).await;

    // a1 and a2 keep the sign-ins of project A; b those of project B; c
    // does not keep them.
    for (thread, project) in [("a1", Some("project-a")), ("a2", Some("project-a")), ("b", Some("project-b"))]
    {
        engine.ask(keep(thread, project)).await.unwrap();
    }
    open(&mut engine, "a1", site.url(&format!("/keep-mint-{}", std::process::id()))).await;
    let mint = format!("flavor=mint-{}", std::process::id());
    assert!(kept_folder.join("project-a").is_dir(), "project A's browser has no folder of its own");
    open(&mut engine, "a2", site.url("/show")).await;
    assert_eq!(cookie(&mut engine, "a2").await, mint, "a thread of the same project does not share it");
    open(&mut engine, "b", site.url("/show")).await;
    assert!(!cookie(&mut engine, "b").await.contains("flavor"), "another project shares it");
    open(&mut engine, "c", site.url("/show")).await;
    assert!(!cookie(&mut engine, "c").await.contains("flavor"), "a thread that keeps nothing shares it");
    #[cfg(windows)]
    {
        // Held commands cannot read what is kept (the folder asks the user's
        // own trust of a reader); `icacls` shows the mark.
        let shown = std::process::Command::new("icacls").arg(&kept_folder).output().unwrap();
        let shown = String::from_utf8_lossy(&shown.stdout).into_owned();
        println!(
            "the kept sign-ins' folder: {}",
            shown.lines().filter(|line| line.contains("Mandatory")).collect::<Vec<_>>().join(" / ")
        );
        assert!(shown.contains("Medium Mandatory Level") && shown.contains("NR"), "{shown}");
    }

    // The gate holds per thread in the shared compartment: a1 may go to
    // other.test, a2 not.
    let only_other = BrowserSites::Only { sites: vec!["other.test".into()] };
    engine.ask(BrowserOp::Sites { thread: "a1".into(), sites: only_other }).await.unwrap();
    let go = |address: String| BrowserCall::Go { tab: None, go: BrowserGo::Address { address } };
    assert!(matches!(engine.ai("a1", go(other("/a1"))).await, Ok(BrowserAnswer::Went { .. })));
    let stopped = engine.ai("a2", go(other("/a2"))).await;
    assert!(stopped.as_ref().is_err_and(|err| err.contains("other.test")), "{stopped:?}");
    assert_eq!(tabs(&mut engine, "a1").await, vec![other("/a1")]);
    assert_eq!(tabs(&mut engine, "a2").await, vec![site.url("/show")], "a2 sees a tab that is not its own");

    // Switching off: a1's tab is opened again at its address, in a
    // compartment of its own that keeps nothing.
    engine.ask(keep("a1", None)).await.unwrap();
    reopened(&mut engine, "a1", &[other("/a1")]).await;
    engine.ai("a1", go(site.url("/show"))).await.unwrap();
    assert!(
        !cookie(&mut engine, "a1").await.contains("flavor"),
        "switched off, it still has the kept cookie"
    );
    // And on again: there again, with the kept cookie.
    engine.ask(keep("a1", Some("project-a"))).await.unwrap();
    reopened(&mut engine, "a1", &[site.url("/show")]).await;
    assert_eq!(cookie(&mut engine, "a1").await, mint);

    // It lasts: the helper leaves (Octet is stopped) and comes back.
    let (_, browsers) = logged(&paths);
    engine.ask(BrowserOp::Quit {}).await.unwrap();
    assert!(engine.helper_ended_within(PATIENCE).await, "the helper stayed");
    all_gone("the browsers to stop", &browsers).await;
    drop(engine);
    let mut engine = PretendEngine::start(&paths).await;
    engine.ask(keep("a2", Some("project-a"))).await.unwrap();
    open(&mut engine, "a2", site.url("/show")).await;
    assert_eq!(cookie(&mut engine, "a2").await, mint, "the kept cookie did not outlive the browser");

    // Forgetting: the browser closes, the thread is told, the folder goes,
    // and the next page starts afresh.
    engine.ask(BrowserOp::Forget { project: "project-a".into() }).await.unwrap();
    assert!(!kept_folder.join("project-a").exists(), "the kept sign-ins' folder is still there");
    let told = engine
        .said(|message| matches!(message, BrowserMessage::State(state) if state.thread == "a2" && state.said.is_some()))
        .await;
    let BrowserMessage::State(state) = told else { unreachable!() };
    assert_eq!(state.said.as_deref(), Some(FORGOTTEN));
    assert!(tabs(&mut engine, "a2").await.is_empty());
    open(&mut engine, "a2", site.url("/show")).await;
    assert!(!cookie(&mut engine, "a2").await.contains("flavor"), "the forgotten cookie is still there");

    let (_, browsers) = logged(&paths);
    engine.ask(BrowserOp::Quit {}).await.unwrap();
    assert!(engine.helper_ended_within(PATIENCE).await, "the helper stayed");
    all_gone("the browsers to stop", &browsers).await;
    common::browser::until("no browser of the test's own to be left", || {
        running_with(&["octet-browser-cli", "browser-kept"]).is_empty()
    })
    .await;
    // Nothing of what pages hold is in the log.
    let log = common::browser::browser_log(&paths);
    for never in ["mint", "/keep-", "/show", "flavor"] {
        assert!(!log.contains(never), "`{never}` is in the helper's log:\n{log}");
    }
}
