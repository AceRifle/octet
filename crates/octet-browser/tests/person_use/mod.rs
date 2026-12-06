//! What a person uses a tab with beyond going somewhere: loading afresh,
//! stopping, a zoom, finding text, and a picture of what is shown.
//!
//! None of these waits on a race between the test's clock and the page's:
//! each waits for what the page or the server did (a request that came, a
//! state the page is in), with a time limit only against hanging.

use std::sync::Arc;
use std::time::Duration;

use octet_browser::{
    png_size, Browser, Key, Mouse, MouseAction, Navigated, Size, Stream, Tab, TextFound, View,
};
use serde_json::{json, Value};

use crate::common::{self, html, Reply, Server};

const LOAD: Duration = Duration::from_secs(10);
/// How long a held answer is held: longer than any wait here.
const HELD: Duration = Duration::from_secs(40);

/// The pages these tests use, by path.
pub fn page(path: &str) -> Option<Reply> {
    Some(match path {
        "/p/cached-page" => html("<title>cached</title><script src='/p/cached.js'></script><p>cached</p>"),
        "/p/cached.js" => Reply::Cached("text/javascript".into(), b"window.ran = (window.ran || 0) + 1;".to_vec()),
        "/p/start" => html("<title>start</title><p>start</p>"),
        "/p/held" => Reply::After(HELD, Box::new(html("<title>late</title>"))),
        "/p/held-part" => html("<title>held part</title><p>shown</p><img src='/p/held-picture'>"),
        "/p/held-picture" => Reply::After(HELD, Box::new(Reply::Raw(404, vec![], Vec::new()))),
        "/p/zoom" => html(
            "<title>zoom</title><style>body{margin:0}#box{position:absolute;left:300px;top:100px;width:40px;height:40px;background:#36c}</style>\
             <div id=box></div><p style='margin-top:300px'>Some text to be drawn sharp.</p>\
             <script>window.got=[];document.getElementById('box').addEventListener('click',e=>got.push([e.clientX,e.clientY]))</script>",
        ),
        "/p/phone" => html("<title>phone</title><meta name=viewport content='width=device-width'><p>phone</p>"),
        "/p/find" => html(
            "<title>find</title><style>body{margin:8px;font:16px sans-serif}</style>\
             <input id=field style='width:200px'>\
             <p id=first>An Apple a day.</p>\
             <p style='display:none'>apple hidden</p>\
             <p style='visibility:hidden'>apple invisible</p>\
             <div style='height:3000px'></div>\
             <p id=far>APPLE   far below</p>\
             <p>apple <b>pie</b></p>\
             <p>apple</p><p>pie</p>",
        ),
        _ => return None,
    })
}

async fn eval(tab: &Tab, expression: &str) -> Value {
    let answer = tab
        .call(
            "Runtime.evaluate",
            json!({ "expression": expression, "awaitPromise": true, "returnByValue": true }),
        )
        .await
        .expect("the page does not answer");
    if let Some(error) = answer.get("exceptionDetails") {
        panic!("the page threw for {expression}: {error}");
    }
    answer["result"]["value"].clone()
}

async fn until(what: &str, check: impl FnMut() -> bool) {
    common::until(LOAD, what, check).await;
}

// ---- Loading afresh ----

pub async fn a_hard_reload_fetches_what_the_browser_kept(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment = browser.compartment(None).await.unwrap();
    let address = server.url("/p/cached-page");
    let (tab, loaded) = compartment.open(&address, LOAD).await.unwrap();
    assert_eq!(loaded, Navigated::Loaded);
    let script = || server.times_asked("/p/cached.js");
    let first = script();
    assert!(first >= 1, "the script was never asked for");
    // Going there again takes the script from what the browser kept.
    assert_eq!(tab.navigate(&address, LOAD).await.unwrap(), Navigated::Loaded);
    assert_eq!(eval(&tab, "window.ran").await, 1);
    assert_eq!(script(), first, "the script was fetched again on an ordinary visit");
    // An ordinary reload may or may not ask again (the browser's choice).
    assert_eq!(tab.reload(LOAD).await.unwrap(), Navigated::Loaded);
    let after_reload = script();
    println!(
        "hard reload: an ordinary reload asked for the kept script {} more time(s)",
        after_reload - first
    );
    // A hard reload always does, and waits for the page as a reload does.
    let page = server.times_asked("/p/cached-page");
    assert_eq!(tab.hard_reload(LOAD).await.unwrap(), Navigated::Loaded);
    assert_eq!(script(), after_reload + 1, "a hard reload did not fetch the kept script");
    assert_eq!(server.times_asked("/p/cached-page"), page + 1);
    assert_eq!(eval(&tab, "window.ran").await, 1);
    assert!(!tab.is_loading());
    compartment.dispose().await.unwrap();
}

// ---- Stopping ----

pub async fn stopping_ends_a_load_that_never_finishes(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/p/start"), LOAD).await.unwrap();
    // (The browser says a page has stopped loading just after its `load`.)
    until("the first page to stop loading", || !tab.is_loading()).await;
    let mut told = browser.tab_events();

    // A server that never answers: the tab stays where it was.
    let going = tokio::spawn({
        let tab = tab.clone();
        let address = server.url("/p/held");
        async move { tab.navigate(&address, HELD).await }
    });
    until("the held page to be asked for", || server.was_asked("/p/held")).await;
    until("the tab to be loading", || tab.is_loading()).await;
    tab.stop().await.unwrap();
    let went = tokio::time::timeout(LOAD, going).await.expect("the navigation did not end").unwrap();
    assert_eq!(went.unwrap(), Navigated::Stopped);
    assert!(!tab.is_loading());
    assert_eq!(eval(&tab, "document.title").await, "start");
    // Told: loading, then not.
    let mut seen = Vec::new();
    while let Ok(event) = told.try_recv() {
        if let octet_browser::TabEvent::Loading { tab: id, loading } = event {
            if id == *tab.id() {
                seen.push(loading);
            }
        }
    }
    assert_eq!(seen.first(), Some(&true), "{seen:?}");
    assert_eq!(seen.last(), Some(&false), "{seen:?}");

    // A page that came but never finishes (a picture held): what came stays.
    let going = tokio::spawn({
        let tab = tab.clone();
        let address = server.url("/p/held-part");
        async move { tab.navigate(&address, HELD).await }
    });
    until("the held picture to be asked for", || server.was_asked("/p/held-picture")).await;
    assert!(tab.is_loading());
    tab.stop().await.unwrap();
    let went = tokio::time::timeout(LOAD, going).await.expect("the navigation did not end").unwrap();
    assert_eq!(went.unwrap(), Navigated::Stopped);
    assert!(!tab.is_loading());
    assert_eq!(
        eval(&tab, "[document.title, document.querySelector('p').textContent]").await,
        json!(["held part", "shown"])
    );
    // Stopping a tab that is not loading changes nothing.
    tab.stop().await.unwrap();
    assert!(!tab.is_loading());
    assert_eq!(eval(&tab, "document.title").await, "held part");
    compartment.dispose().await.unwrap();
}

// ---- A zoom ----

pub async fn a_zoom_lays_the_page_out_again_and_clicks_land(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/p/zoom"), LOAD).await.unwrap();
    let seen = "[innerWidth, innerHeight, devicePixelRatio]";
    assert_eq!(eval(&tab, seen).await, json!([1280, 800, 1]));
    let picture = |bytes: Vec<u8>| png_size(&bytes).unwrap();
    assert_eq!(picture(tab.picture().await.unwrap()), Size { width: 1280, height: 800 });

    // 200%: a page half as wide, drawn twice as large; the picture keeps its size.
    let twice = View { zoom: 200, ..View::default() };
    compartment.set_view(twice).await.unwrap();
    assert_eq!(eval(&tab, seen).await, json!([640, 400, 2]));
    assert_eq!(picture(tab.picture().await.unwrap()), Size { width: 1280, height: 800 });
    // A click where the person sees the box (its centre, 320 × 120 on the
    // page, is 640 × 240 in the picture) lands on it.
    for action in [MouseAction::Move, MouseAction::Press, MouseAction::Release] {
        tab.pointer(Mouse::new(action, 640.0, 240.0)).await.unwrap();
    }
    assert_eq!(eval(&tab, "got").await, json!([[320, 120]]));
    // The sharp still of a stream is the view's size too.
    let mut stream: Stream = tab.stream(Size { width: 1280, height: 800 }).await.unwrap();
    let still = loop {
        let frame = tokio::time::timeout(LOAD, stream.next()).await.expect("no picture came").unwrap();
        stream.ack();
        if frame.sharp {
            break frame;
        }
    };
    assert_eq!(still.size, Size { width: 1280, height: 800 });
    drop(stream);

    // It lasts: another page, a new tab.
    tab.navigate(&server.url("/p/start"), LOAD).await.unwrap();
    assert_eq!(eval(&tab, seen).await, json!([640, 400, 2]));
    let (later, _) = compartment.open(&server.url("/p/start"), LOAD).await.unwrap();
    assert_eq!(eval(&later, seen).await, json!([640, 400, 2]));

    // Small: a wider page drawn smaller.
    compartment.set_view(View { zoom: 50, ..View::default() }).await.unwrap();
    assert_eq!(eval(&later, "[innerWidth, devicePixelRatio]").await, json!([2560, 0.5]));
    assert_eq!(picture(later.picture().await.unwrap()), Size { width: 1280, height: 800 });

    // With a phone's layout: the page honours its viewport tag at the zoomed width.
    let phone = View { width: 390, height: 844, dark: false, mobile: true, zoom: 200 };
    compartment.set_view(phone).await.unwrap();
    later.navigate(&server.url("/p/phone"), LOAD).await.unwrap();
    assert_eq!(eval(&later, "[innerWidth, devicePixelRatio]").await, json!([195, 2]));
    assert_eq!(picture(later.picture().await.unwrap()), Size { width: 390, height: 844 });
    // A zoom that does not divide the size: the page is whole pixels, so
    // the picture may be a pixel off (844 / 1.5 is 562.7: 563 drawn 1.5
    // times as large).
    compartment.set_view(View { zoom: 150, ..phone }).await.unwrap();
    later.reload(LOAD).await.unwrap();
    assert_eq!(eval(&later, "[innerWidth, devicePixelRatio]").await, json!([260, 1.5]));
    let size = picture(later.picture().await.unwrap());
    assert!(size.width.abs_diff(390) <= 1 && size.height.abs_diff(844) <= 1, "{size:?}");
    compartment.dispose().await.unwrap();
}

// ---- Finding text ----

fn found(matches: u32, current: u32) -> TextFound {
    TextFound { matches, current }
}

const SELECTED: &str = "String(getSelection())";

pub async fn finding_counts_moves_goes_round_and_clears(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/p/find"), LOAD).await.unwrap();
    let page_before = eval(&tab, "document.documentElement.outerHTML").await;
    let unmarked = tab.picture().await.unwrap();

    // Upper and lower case alike; what is not shown is not counted.
    assert_eq!(tab.find_text("APPLE", true, true).await.unwrap(), found(4, 1));
    assert_eq!(eval(&tab, SELECTED).await, "Apple");
    assert_eq!(eval(&tab, "scrollY").await, 0);
    // Marked in the picture.
    let marked = tab.picture().await.unwrap();
    assert_ne!(marked, unmarked, "the match is not marked in the picture");
    // Next: far below, scrolled into view.
    assert_eq!(tab.find_text("apple", true, false).await.unwrap(), found(4, 2));
    assert_eq!(eval(&tab, SELECTED).await, "APPLE");
    let far = eval(&tab, "(() => { const r = document.getElementById('far').getBoundingClientRect(); return [scrollY > 0, r.top >= 0 && r.bottom <= innerHeight] })()").await;
    assert_eq!(far, json!([true, true]));
    assert_eq!(tab.find_text("apple", true, false).await.unwrap(), found(4, 3));
    assert_eq!(tab.find_text("apple", true, false).await.unwrap(), found(4, 4));
    // Round: after the last the first, before the first the last.
    assert_eq!(tab.find_text("apple", true, false).await.unwrap(), found(4, 1));
    assert_eq!(tab.find_text("apple", false, false).await.unwrap(), found(4, 4));
    assert_eq!(tab.find_text("apple", false, false).await.unwrap(), found(4, 3));
    // A new search starts from the top.
    assert_eq!(tab.find_text("apple", true, true).await.unwrap(), found(4, 1));
    // Across the page's elements within a paragraph, never across two;
    // spaces as one.
    assert_eq!(tab.find_text("apple pie", true, true).await.unwrap(), found(1, 1));
    assert_eq!(eval(&tab, SELECTED).await, "apple pie");
    assert_eq!(tab.find_text("apple far", true, true).await.unwrap(), found(1, 1));
    // Nothing found, or nothing to find: no mark.
    assert_eq!(tab.find_text("no such words", true, true).await.unwrap(), found(0, 0));
    assert_eq!(eval(&tab, SELECTED).await, "");
    assert_eq!(tab.find_text("apple", true, true).await.unwrap(), found(4, 1));
    assert_eq!(tab.find_text("", true, false).await.unwrap(), found(0, 0));
    assert_eq!(eval(&tab, SELECTED).await, "");
    // Ending takes the mark away.
    assert_eq!(tab.find_text("apple", true, true).await.unwrap(), found(4, 1));
    tab.find_end().await.unwrap();
    assert_eq!(eval(&tab, SELECTED).await, "");
    // The page is as it was for its own scripts (but for the selection).
    assert_eq!(eval(&tab, "document.documentElement.outerHTML").await, page_before);
    assert_eq!(eval(&tab, "typeof window.__octetFind").await, "undefined");
    compartment.dispose().await.unwrap();
}

pub async fn finding_leaves_the_keyboard_to_the_field_being_typed_in(
    browser: Arc<Browser>,
    server: Arc<Server>,
) {
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/p/find"), LOAD).await.unwrap();
    let field = eval(&tab, "(() => { const r = document.getElementById('field').getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2] })()").await;
    let (x, y) = (field[0].as_f64().unwrap(), field[1].as_f64().unwrap());
    for action in [MouseAction::Move, MouseAction::Press, MouseAction::Release] {
        tab.pointer(Mouse::new(action, x, y)).await.unwrap();
    }
    let typed = |key: &str| {
        let tab = tab.clone();
        let key = key.to_string();
        async move {
            tab.key(&Key::down(&key)).await.unwrap();
            tab.key(&Key::up(&key)).await.unwrap();
        }
    };
    typed("a").await;
    typed("b").await;
    assert_eq!(eval(&tab, "document.getElementById('field').value").await, "ab");
    assert_eq!(tab.find_text("apple", true, true).await.unwrap(), found(4, 1));
    assert_eq!(tab.find_text("apple", true, false).await.unwrap(), found(4, 2));
    tab.find_end().await.unwrap();
    typed("c").await;
    assert_eq!(
        eval(&tab, "[document.activeElement.id, document.getElementById('field').value]").await,
        json!(["field", "abc"])
    );
    compartment.dispose().await.unwrap();
}
