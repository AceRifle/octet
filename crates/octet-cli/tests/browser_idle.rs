//! When the browser's helper closes tabs and leaves by itself, with its
//! limits shortened (debug builds): a tab nothing used is closed, with a
//! sentence; with no tab open it closes the browser and leaves; with no
//! engine it leaves. The tabs need the real browser (see `browser.rs` for
//! when there is none).

mod common;

use std::time::{Duration, Instant};

use common::browser::{
    all_gone, browser_log, browser_or_skip, kept, logged, running_with, PretendEngine, Site,
};
use common::PATIENCE;
use octet_core::paths::Paths;
use octet_core::proto::{BrowserAnswer, BrowserCall, BrowserMessage};

const IDLE: Duration = Duration::from_secs(8);
const ENV: &[(&str, &str)] = &[
    ("OCTET_BROWSER_IDLE_SECS", "8"),
    ("OCTET_BROWSER_UNUSED_SECS", "3"),
    ("OCTET_BROWSER_ORPHAN_SECS", "3"),
];

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn with_no_engine_the_helper_leaves() {
    common::setup(ENV);
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("browser-orphan-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let paths = Paths::at(root.join("home"));
    let mut engine = PretendEngine::start(&paths).await;
    let went = Instant::now();
    engine.go();
    assert!(engine.helper_ended_within(PATIENCE).await, "the helper stayed");
    // For having no engine, not for having nothing open.
    assert!(went.elapsed() < IDLE, "it left after {:?}", went.elapsed());
    let log = browser_log(&paths);
    assert!(log.contains("leaving: there has been no engine for 3 seconds"), "{log}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tabs_nothing_uses_close_and_then_the_helper_leaves() {
    common::setup(ENV);
    if !browser_or_skip("browser-idle") {
        return;
    }
    let site = Site::start();
    let paths = Paths::at(kept("browser-idle").join("home"));
    let mut engine = PretendEngine::start(&paths).await;
    // The engine stays: only the tabs and the time go.
    let Ok(BrowserAnswer::Opened { .. }) = engine.ai("a", BrowserCall::Open { address: site.url("/") }).await
    else {
        panic!("the page did not open")
    };
    let opened = Instant::now();
    let closed = engine
        .said(|message| matches!(message, BrowserMessage::Tabs { thread, tabs, .. } if thread == "a" && tabs.is_empty()))
        .await;
    assert!(matches!(closed, BrowserMessage::Tabs { .. }));
    assert!(opened.elapsed() >= Duration::from_secs(2), "closed after {:?}", opened.elapsed());
    let Ok(BrowserAnswer::Tabs { state, .. }) = engine.ai("a", BrowserCall::Tabs {}).await else { panic!() };
    assert_eq!(state.said.as_deref(), Some("Tabs nothing had used for 3 seconds were closed."));

    // Nothing open: the browser is closed and the helper leaves.
    let (_, browsers) = logged(&paths);
    assert_eq!(browsers.len(), 1);
    assert!(engine.helper_ended_within(PATIENCE).await, "the helper stayed");
    let log = browser_log(&paths);
    assert!(log.contains("leaving: no tab was open for 8 seconds"), "{log}");
    all_gone("the browser to stop", &browsers).await;
    common::browser::until("no browser of the test's own to be left", || {
        running_with(&["octet-browser-cli", "browser-idle"]).is_empty()
    })
    .await;
}
