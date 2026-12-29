//! The browser's behaviour, against the real browser found on this computer
//! and pages this program serves on 127.0.0.1. One browser for the whole
//! program; every test has its own compartment.

mod common;
mod person_use;
mod tab_use;

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use common::{html, Reply, Server, TestFn};
use octet_browser::{
    Browser, Error, Frame, Key, Modifiers, Mouse, MouseAction, Navigated, Size, Stream, Tab, TabEvent, View,
    MOVING_EVERY, PROFILE_NAME, SETTLE,
};
use person_use::*;
use serde_json::{json, Value};
use tab_use::*;

/// The test server's port (the pages of `tab_use` name it).
static PORT: OnceLock<u16> = OnceLock::new();

const LOAD: Duration = Duration::from_secs(10);

fn page(path: &str) -> Reply {
    match path {
        "/" | "/blank" => html("<title>plain</title><p>plain</p>"),
        "/one" => html("<title>one</title><p>one</p>"),
        "/two" => html("<title>two</title><p>two</p>"),
        "/three" => html("<title>three</title><p>three</p>"),
        "/set" => html(
            "<title>set</title><script>document.cookie='who=first; path=/';localStorage.setItem('who','first');</script>",
        ),
        "/read" => html("<title>read</title>"),
        "/hangs" | "/hangs-again" => html("<title>hangs</title><img src='/hang'>"),
        "/hang" => Reply::Hang,
        "/silent" => Reply::After(Duration::from_secs(20), Box::new(html("<title>late</title>"))),
        "/opener" => html(
            "<title>opener</title>\
             <a id=link href='/two' target='_blank' style='display:block;width:200px;height:40px'>new tab</a>\
             <button id=open style='display:block;width:200px;height:40px' onclick=\"window.open('/three')\">open</button>",
        ),
        "/self-closing" => html("<title>closing</title>"),
        "/escape" => html("<title>escape</title><p>a page that tries to leave</p>"),
        "/escape-loading" => html("<title>still loading</title><img src='/hang'>"),
        "/asks" => html("<title>asks</title>"),
        "/download" => html(
            "<title>download</title><a id=get href='/file' download='octet-browser-test-download.txt' \
             style='display:block;width:200px;height:40px'>get</a>",
        ),
        "/file" => Reply::Raw(
            200,
            vec![
                ("Content-Type".into(), "application/octet-stream".into()),
                ("Content-Disposition".into(), "attachment; filename=\"octet-browser-test-download.txt\"".into()),
            ],
            b"downloaded by the octet-browser tests".to_vec(),
        ),
        "/animate" => html(
            "<title>animate</title><style>body{margin:0}#box{width:100vw;height:100vh}</style><div id=box></div>\
             <script>let until=0,ended=true,last=0;function go(ms){until=performance.now()+ms;ended=false;requestAnimationFrame(step)}\
             function step(t){const box=document.getElementById('box');\
             if(t>until){box.style.background='';box.textContent='';ended=true;return}last=performance.now();\
             box.style.background='hsl('+Math.floor(t/10)%360+',80%,50%)';box.textContent=t.toFixed(1);requestAnimationFrame(step)}</script>",
        ),
        // A small CSS animation (a spinner) beside some text, moving while
        // the page's `go(true)` has turned it on.
        "/spin" => html(
            "<title>spin</title><style>body{margin:0;font:16px sans-serif}\
             #spinner{width:40px;height:40px;margin:20px;border:6px solid #ccc;border-top-color:#36c;border-radius:50%}\
             .on #spinner{animation:spin .8s linear infinite}@keyframes spin{to{transform:rotate(360deg)}}</style>\
             <div id=spinner></div><p>Text on the page, to be read while the spinner turns.</p>\
             <script>function go(on){document.body.classList.toggle('on',on)}</script>",
        ),
        "/input" => html(
            "<title>input</title><style>body{margin:0;height:3000px}#target{position:absolute;left:100px;top:100px;width:100px;height:50px}\
             #field{position:absolute;left:100px;top:200px;width:300px}</style>\
             <div id=target></div><input id=field>\
             <script>window.got={clicks:[],wheel:0,keys:[]};\
             document.getElementById('target').addEventListener('click',e=>got.clicks.push([e.clientX,e.clientY,e.button]));\
             addEventListener('wheel',e=>got.wheel+=e.deltaY);\
             addEventListener('keydown',e=>got.keys.push(e.key+(e.shiftKey?'+shift':'')+(e.ctrlKey?'+ctrl':'')));</script>",
        ),
        _ => person_use::page(path)
            .or_else(|| tab_use::page(path, PORT.get().copied().unwrap_or_default()))
            .unwrap_or_else(|| Reply::Raw(404, vec![], b"not here".to_vec())),
    }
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

async fn click(tab: &Tab, x: f64, y: f64) {
    tab.mouse(Mouse::new(MouseAction::Move, x, y)).await.unwrap();
    tab.mouse(Mouse::new(MouseAction::Press, x, y)).await.unwrap();
    tab.mouse(Mouse::new(MouseAction::Release, x, y)).await.unwrap();
}

async fn centre_of(tab: &Tab, selector: &str) -> (f64, f64) {
    let rect = eval(
        tab,
        &format!("(()=>{{const r=document.querySelector('{selector}').getBoundingClientRect();return [r.x+r.width/2,r.y+r.height/2]}})()"),
    )
    .await;
    (rect[0].as_f64().unwrap(), rect[1].as_f64().unwrap())
}

macro_rules! tests {
    ($($name:ident),* $(,)?) => {
        &[$((stringify!($name), (|browser, server| Box::pin($name(browser, server))) as TestFn)),*]
    };
}

fn main() {
    // Just before the browser starts: for how long it has been up.
    let began = Instant::now();
    let server = Server::start(page);
    PORT.set(server.port).unwrap();
    common::run_waves(
        "browser",
        &[
            tests![
                nothing_listens_on_a_port,
                compartments_do_not_see_each_other,
                a_tab_a_page_opens_lands_in_its_openers_compartment,
                addresses_octet_does_not_open_are_refused_when_asked_for,
                a_page_cannot_take_its_tab_to_an_address_octet_does_not_open,
                back_forward_and_reload_wait_for_the_page,
                a_page_that_never_finishes_runs_into_the_time_limit,
                a_download_lands_in_the_named_folder_and_nowhere_else,
                size_and_light_or_dark_reach_the_page,
                clicks_wheel_keys_and_text_arrive,
                a_tab_that_closes_itself_is_noticed,
            ],
            // Alone: a busy wave of 11 other tabs can starve `requestAnimationFrame`
            // on virtualised macOS CI runners, leaving zero moving frames before rest.
            tests![a_stream_follows_a_changing_page_and_settles_sharp],
            // Alone: while another tab's stream follows a moving page, this
            // browser answers a page's request for the screen only after
            // seconds, and the moving page stalls meanwhile (seen with the
            // stream before T5b too, once the stream's test moved for 4 s).
            tests![nothing_of_the_computers_is_given_to_a_page],
            // What the AI uses a tab with, once the tests above have ended.
            tests![
                the_gate_keeps_a_compartment_to_its_sites,
                a_snapshot_says_what_the_page_shows,
                references_stay_for_a_document_and_start_over_with_a_new_one,
                a_long_snapshot_is_cut_and_read_in_parts,
                frames_of_the_same_site_are_read_and_others_named,
                acting_does_what_it_says,
                acting_refuses_what_cannot_be_done,
                a_click_opens_a_tab_or_takes_the_tab_elsewhere,
                dialogs_wait_for_their_answer,
                waiting_ends_when_it_should,
                a_script_gives_back_its_value,
                the_console_keeps_what_the_page_said,
                downloads_are_listed_as_they_come_in,
                a_phone_layout_honours_the_viewport_tag,
            ],
            // Screenshot + screencast echo tests in a smaller wave so a busy
            // 17-tab wave on virtualised macOS CI runners does not starve
            // Chrome's compositor while checking capture echoes.
            tests![
                a_picture_is_saved_where_it_is_asked,
                a_picture_given_up_half_way_leaves_the_tab_as_it_was,
                a_second_picture_is_refused_while_the_first_is_taken,
            ],
            // What a person uses a tab with besides going somewhere.
            tests![
                a_hard_reload_fetches_what_the_browser_kept,
                stopping_ends_a_load_that_never_finishes,
                a_zoom_lays_the_page_out_again_and_clicks_land,
                finding_counts_moves_goes_round_and_clears,
                finding_leaves_the_keyboard_to_the_field_being_typed_in,
            ],
            // A page's last change, timed to the stream's looks: split into small
            // waves so virtualised macOS CI runners do not starve Chrome's
            // software compositor across six simultaneous screencast tabs.
            tests![a_stream_hands_out_the_last_change_1, a_stream_hands_out_the_last_change_2,],
            tests![
                a_stream_hands_out_the_last_change_3,
                a_stream_given_up_every_40_ms_hands_out_the_last_change,
            ],
            tests![
                a_stream_of_a_resting_page_looks_only_slowly,
                a_resting_page_that_changes_is_handed_out_by_the_browsers_frame,
            ],
            // A moving page's pictures, each in a wave of its own: what the
            // browser's processes use is measured, and how soon a still
            // comes is compared with and without the cap.
            tests![a_moving_page_gets_at_most_20_pictures_a_second],
            tests![a_page_that_stops_moving_gets_its_still_as_soon_as_before],
            tests![a_slow_watcher_gets_one_picture_per_acknowledgement],
            // Alone, and last: a page flooding its console slows the whole
            // browser (its own work for every line) for a while after it,
            // and with it any test running beside or after it.
            tests![a_flooding_page_is_no_longer_listened_to],
        ],
        server,
        |browser, profile| async move {
            // Starting and stopping: a clean stop leaves nothing running.
            let ids = browser.process_ids();
            assert!(!ids.is_empty());
            assert!(!profile.join("DevToolsActivePort").exists(), "the browser wrote DevToolsActivePort");
            assert!(profile.join(PROFILE_NAME).is_dir(), "the profile has its own name");
            // Edge once signed a new profile in to the computer's Microsoft
            // account by itself (trial findings, question 2); give it the
            // time it took then before looking.
            let up = began.elapsed();
            if up < common::SIGN_IN_WAIT {
                println!("sign-in: waiting {:?} more before looking", common::SIGN_IN_WAIT - up);
                tokio::time::sleep(common::SIGN_IN_WAIT - up).await;
            }
            let stopping = Instant::now();
            browser.stop().await;
            let stopped = Instant::now();
            let left: Vec<u32> = ids.iter().copied().filter(|&pid| common::alive(pid)).collect();
            let gone = left.is_empty();
            println!("stop: {} processes, all gone: {gone}, in {:?}", ids.len(), stopping.elapsed());
            // Once stopped, none of its processes is left: what is, as it
            // was then and a moment later.
            for pid in &left {
                println!(
                    "stop: still there {:?} after the stop: {}",
                    stopped.elapsed(),
                    common::described(*pid)
                );
            }
            if !gone {
                tokio::time::sleep(Duration::from_secs(1)).await;
                for pid in &left {
                    println!("stop: {:?} after the stop: {}", stopped.elapsed(), common::described(*pid));
                }
            }
            // Stopped, it has written its settings: no account in them.
            let signed_out = match common::signed_in_fields(&profile) {
                Ok((filled, looked)) if filled.is_empty() => {
                    println!(
                        "sign-in: none of {looked} account fields of Preferences and Local State is filled \
                         after the browser was up {:?}",
                        began.elapsed() - stopping.elapsed()
                    );
                    true
                }
                Ok((filled, _)) => {
                    println!(
                        "sign-in: THE PROFILE IS SIGNED IN TO AN ACCOUNT; filled: {}",
                        filled.join(", ")
                    );
                    false
                }
                Err(why) => {
                    println!("sign-in: could not be checked: {why}");
                    false
                }
            };
            gone && signed_out
        },
    );
}

async fn nothing_listens_on_a_port(browser: Arc<Browser>, _server: Arc<Server>) {
    let ids = browser.process_ids();
    let listening = common::listening(&ids);
    assert!(listening.is_empty(), "the browser listens: {listening:?}");
    println!("ports: none of the browser's {} processes listens on TCP", ids.len());
}

async fn compartments_do_not_see_each_other(browser: Arc<Browser>, server: Arc<Server>) {
    let began = Instant::now();
    let first = browser.compartment(None).await.unwrap();
    println!("compartments: one made in {:?}", began.elapsed());
    let second = browser.compartment(None).await.unwrap();
    let (one, loaded) = first.open(&server.url("/set"), LOAD).await.unwrap();
    assert_eq!(loaded, Navigated::Loaded);
    assert_eq!(eval(&one, "document.cookie").await, "who=first");
    let (two, _) = second.open(&server.url("/read"), LOAD).await.unwrap();
    assert_eq!(eval(&two, "document.cookie").await, "");
    assert_eq!(eval(&two, "localStorage.getItem('who')").await, Value::Null);
    // Another tab of the same compartment does see them.
    let (again, _) = first.open(&server.url("/read"), LOAD).await.unwrap();
    assert_eq!(eval(&again, "document.cookie").await, "who=first");
    assert_eq!(eval(&again, "localStorage.getItem('who')").await, "first");

    let mut events = browser.tab_events();
    let gone = [one.id().clone(), again.id().clone()];
    first.dispose().await.unwrap();
    assert!(
        browser.tabs().iter().all(|tab| !gone.contains(&tab.id)),
        "a tab of a disposed compartment is listed"
    );
    assert!(one.call("Runtime.evaluate", json!({ "expression": "1" })).await.is_err());
    let mut closed = 0;
    while let Ok(Some(event)) = tokio::time::timeout(Duration::from_secs(2), events.recv()).await {
        if matches!(event, TabEvent::Closed(ref id) if gone.contains(id)) {
            closed += 1;
        }
    }
    assert!(closed >= 2, "the disposed compartment's tabs were not told as closed");
    // A new compartment starts empty; the disposed one's cookie is gone.
    let third = browser.compartment(None).await.unwrap();
    let (fresh, _) = third.open(&server.url("/read"), LOAD).await.unwrap();
    assert_eq!(eval(&fresh, "document.cookie").await, "");
    second.dispose().await.unwrap();
    third.dispose().await.unwrap();
}

async fn a_tab_a_page_opens_lands_in_its_openers_compartment(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment = browser.compartment(None).await.unwrap();
    let other = browser.compartment(None).await.unwrap();
    let (_elsewhere, _) = other.open(&server.url("/one"), LOAD).await.unwrap();
    let (opener, _) = compartment.open(&server.url("/opener"), LOAD).await.unwrap();
    let (x, y) = centre_of(&opener, "#link").await;
    click(&opener, x, y).await;
    let (x, y) = centre_of(&opener, "#open").await;
    click(&opener, x, y).await;
    common::until(LOAD, "two tabs opened by the page", || compartment.tabs().len() == 3).await;
    let tabs = compartment.tabs();
    for path in ["/two", "/three"] {
        let url = server.url(path);
        common::until(LOAD, path, || compartment.tabs().iter().any(|tab| tab.url == url)).await;
        let tab = compartment.tabs().into_iter().find(|tab| tab.url == url).unwrap();
        assert_eq!(&tab.compartment, compartment.id());
        assert_eq!(tab.opener.as_ref(), Some(opener.id()), "{path} does not name its opener");
        // It can be driven like any other.
        let handle = browser.tab(&tab.id).await.unwrap();
        assert_eq!(eval(&handle, "location.pathname").await, path);
    }
    assert_eq!(other.tabs().len(), 1, "a page's tab landed in another compartment: {tabs:?}");
    compartment.dispose().await.unwrap();
    other.dispose().await.unwrap();
}

const REFUSED: &[&str] = &[
    "file:///C:/Windows/win.ini",
    "file:///etc/passwd",
    "chrome://settings",
    "edge://settings",
    "chrome://version",
    "devtools://devtools/bundled/inspector.html",
    "view-source:http://127.0.0.1/",
    "javascript:alert(1)",
    "data:text/html,<p>data</p>",
    "blob:http://127.0.0.1/0f3c",
    "about:settings",
    "chrome-extension://abcdefghijklmnopabcdefghijklmnop/page.html",
];

async fn addresses_octet_does_not_open_are_refused_when_asked_for(
    browser: Arc<Browser>,
    server: Arc<Server>,
) {
    let compartment = browser.compartment(None).await.unwrap();
    for address in REFUSED {
        match compartment.open(address, LOAD).await {
            Err(Error::Refused(why)) => assert!(why.ends_with('.'), "{why}"),
            other => panic!("{address} was not refused: {:?}", other.map(|(_, navigated)| navigated)),
        }
    }
    let (tab, _) = compartment.open(&server.url("/one"), LOAD).await.unwrap();
    for address in REFUSED {
        assert!(matches!(tab.navigate(address, LOAD).await, Err(Error::Refused(_))), "{address}");
    }
    assert_eq!(eval(&tab, "location.pathname").await, "/one");
    // Nothing was opened for any of them.
    assert_eq!(compartment.tabs().len(), 1);
    compartment.dispose().await.unwrap();
}

async fn a_page_cannot_take_its_tab_to_an_address_octet_does_not_open(
    browser: Arc<Browser>,
    server: Arc<Server>,
) {
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/escape"), LOAD).await.unwrap();
    let mut events = browser.tab_events();
    let mut said = Vec::new();
    let tries: Vec<(String, String)> = vec![
        ("file:".into(), "location.href='file:///C:/Windows/win.ini'".into()),
        ("chrome:".into(), "location.href='chrome://settings'".into()),
        ("edge:".into(), "location.href='edge://settings'".into()),
        ("devtools:".into(), "location.href='devtools://devtools/bundled/inspector.html'".into()),
        ("view-source:".into(), "location.href='view-source:'+location.href".into()),
        ("data:".into(), "location.href='data:text/html,<title>data</title>'".into()),
        (
            "blob:".into(),
            "location.href=URL.createObjectURL(new Blob(['<title>blob</title>'],{type:'text/html'}))".into(),
        ),
        ("about:".into(), "location.href='about:settings'".into()),
        ("filesystem:".into(), "location.href='filesystem:'+location.origin+'/temporary/x'".into()),
        ("javascript:".into(), "location.href='javascript:void(document.title=\"ran\")'".into()),
        ("link to file:".into(), "(()=>{const a=document.createElement('a');a.href='file:///C:/';document.body.append(a);a.click()})()".into()),
        ("form to data:".into(), "(()=>{const f=document.createElement('form');f.action='data:text/html,x';document.body.append(f);f.submit()})()".into()),
    ];
    for (kind, script) in &tries {
        let _ = tab.call("Runtime.evaluate", json!({ "expression": script })).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        // Where the browser itself turns the page away (to an empty page),
        // or a page got there after all, Octet takes the tab back.
        let mut href = Value::Null;
        for _ in 0..50 {
            if let Ok(answer) = tab
                .call("Runtime.evaluate", json!({ "expression": "location.href", "returnByValue": true }))
                .await
            {
                href = answer["result"]["value"].clone();
                if href == server.url("/escape") {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let mut stopped_by_octet = Vec::new();
        while let Ok(event) = events.try_recv() {
            if let TabEvent::Refused { tab: id, url } = event {
                if &id == tab.id() {
                    stopped_by_octet.push(url);
                }
            }
        }
        let title = eval(&tab, "document.title").await;
        said.push(format!(
            "{kind}: {}",
            if stopped_by_octet.is_empty() {
                "never left the page (the browser refused it itself)".to_string()
            } else {
                format!("Octet stopped or undid {stopped_by_octet:?}")
            }
        ));
        if href != server.url("/escape") {
            let history = tab.call("Page.getNavigationHistory", json!({})).await.unwrap_or_default();
            panic!(
                "after {kind} the tab is at {href} (Octet stopped or undid {stopped_by_octet:?}; history at {}: {:?}; \
                 before: {said:?})",
                history["currentIndex"],
                history["entries"]
                    .as_array()
                    .map(|entries| entries.iter().map(|entry| entry["url"].to_string()).collect::<Vec<_>>())
            );
        }
        if kind == "javascript:" {
            // A javascript: address runs in the page itself, as script would.
            assert_eq!(title, "ran");
            eval(&tab, "document.title='escape'").await;
        } else {
            assert_eq!(title, "escape", "after {kind}");
        }
    }
    let info = tab.info().unwrap();
    assert_eq!(info.url, server.url("/escape"));
    println!("page-started navigations: {}", said.join("; "));
    // A page that leaves while it still loads: what it goes to takes its
    // place in the history, and the tab is taken back to it all the same
    // (not to the page before, nor to the empty page).
    let loading = server.url("/escape-loading");
    assert_eq!(tab.navigate(&loading, Duration::from_secs(1)).await.unwrap(), Navigated::TimedOut);
    let _ = tab.call("Runtime.evaluate", json!({ "expression": "location.href='about:settings'" })).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut href = Value::Null;
    let began = Instant::now();
    while began.elapsed() < LOAD {
        if let Ok(answer) = tab
            .call("Runtime.evaluate", json!({ "expression": "location.href", "returnByValue": true }))
            .await
        {
            href = answer["result"]["value"].clone();
            if href == loading {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let history = tab.call("Page.getNavigationHistory", json!({})).await.unwrap_or_default();
    let urls: Vec<String> = history["entries"]
        .as_array()
        .map(|entries| entries.iter().map(|entry| entry["url"].to_string()).collect())
        .unwrap_or_default();
    println!(
        "a page that leaves while it loads: back at {href} after {:?}; history {urls:?}",
        began.elapsed()
    );
    assert_eq!(href, loading, "history at {}: {urls:?}", history["currentIndex"]);
    compartment.dispose().await.unwrap();
}

async fn back_forward_and_reload_wait_for_the_page(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/one"), LOAD).await.unwrap();
    assert_eq!(tab.navigate(&server.url("/two"), LOAD).await.unwrap(), Navigated::Loaded);
    assert_eq!(eval(&tab, "location.pathname").await, "/two");
    assert_eq!(tab.back(LOAD).await.unwrap(), Navigated::Loaded);
    assert_eq!(eval(&tab, "location.pathname").await, "/one");
    assert_eq!(tab.forward(LOAD).await.unwrap(), Navigated::Loaded);
    assert_eq!(eval(&tab, "location.pathname").await, "/two");
    assert!(matches!(tab.forward(LOAD).await, Err(Error::Refused(_))), "there is nothing to go forward to");
    eval(&tab, "window.marker = 1").await;
    assert_eq!(tab.reload(LOAD).await.unwrap(), Navigated::Loaded);
    assert_eq!(eval(&tab, "typeof window.marker").await, "undefined", "the page was not loaded again");
    // A place that never answers: the browser says why.
    let nowhere = format!("http://127.0.0.1:{}/", common::closing_port());
    let went = tab.navigate(&nowhere, LOAD).await.unwrap();
    assert!(matches!(&went, Navigated::Failed(text) if text.contains("ERR_EMPTY_RESPONSE")), "{went:?}");
    compartment.dispose().await.unwrap();
}

async fn a_page_that_never_finishes_runs_into_the_time_limit(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment = browser.compartment(None).await.unwrap();
    let limit = Duration::from_millis(1500);
    let (_, small) = common::processors();
    // The limit is the page's: making the tab comes before it (seen held to
    // two processors beside eleven other tests: 5.2 s for the whole open),
    // so the whole open is held to 5 s only where there are processors to
    // spare; going to the page in a tab that is there, everywhere.
    let began = Instant::now();
    let (tab, navigated) = compartment.open(&server.url("/hangs"), limit).await.unwrap();
    assert_eq!(navigated, Navigated::TimedOut);
    let took = began.elapsed();
    let most = if small { limit + LOAD } else { Duration::from_secs(5) };
    assert!(took >= Duration::from_millis(1400) && took < most, "{took:?}");
    // The page itself is there and works while its picture still loads.
    assert_eq!(eval(&tab, "document.title").await, "hangs");
    let began = Instant::now();
    assert_eq!(tab.navigate(&server.url("/hangs-again"), limit).await.unwrap(), Navigated::TimedOut);
    let again = began.elapsed();
    // A server that does not answer at all: the browser's own answer to
    // going there waits for the server's, and that wait is within the limit
    // too (it was not: seen 4.6 s for this 1.5 s limit on two processors).
    let began = Instant::now();
    assert_eq!(tab.navigate(&server.url("/silent"), limit).await.unwrap(), Navigated::TimedOut);
    let silent = began.elapsed();
    println!(
        "time limit: the open ended after {took:?}, going to the page again after {again:?}, \
         to a silent server after {silent:?} (limit {limit:?})"
    );
    let most = limit + Duration::from_secs(2);
    assert!(again >= Duration::from_millis(1400) && again < most, "{again:?}");
    assert!(silent >= Duration::from_millis(1400) && silent < most, "{silent:?}");
    // (Going there goes on, as after any time limit: the browser keeps what
    // is asked of the page until the server answers, so nothing more is
    // asked here.)
    compartment.dispose().await.unwrap();
}

async fn nothing_of_the_computers_is_given_to_a_page(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment = browser.compartment(None).await.unwrap();
    compartment.set_sites(octet_browser::Sites::only(["other.test"]));
    // The other site too: a page that is not this computer's own.
    for url in [server.url("/asks"), server.other("/asks")] {
        let (tab, loaded) = compartment.open(&url, LOAD).await.unwrap();
        assert_eq!(loaded, Navigated::Loaded, "{url}");
        let states = eval(
            &tab,
            "Promise.all(['camera','microphone','geolocation','notifications','clipboard-read','display-capture']\
             .map(n=>navigator.permissions.query({name:n}).then(s=>n+'='+s.state,e=>n+' cannot be asked: '+e.name)))",
        )
        .await;
        let asked = eval(
            &tab,
            "(async()=>{const r=[];\
             const within=p=>Promise.race([p,new Promise((_,no)=>setTimeout(()=>no({name:'no answer in 3 s'}),3000))]);\
             const t=async(n,f)=>{try{await within(f());r.push(n+': given')}catch(e){r.push(n+': '+(e.name||e.code||e))}};\
             if(!navigator.mediaDevices){r.push('camera, microphone, screen: no mediaDevices (not a secure page)')}else{\
             await t('camera',()=>navigator.mediaDevices.getUserMedia({video:true}));\
             await t('microphone',()=>navigator.mediaDevices.getUserMedia({audio:true}));\
             await t('screen',()=>navigator.mediaDevices.getDisplayMedia({video:true}));}\
             await t('location',()=>new Promise((ok,no)=>navigator.geolocation.getCurrentPosition(ok,e=>no({name:'code '+e.code}),{timeout:3000})));\
             try{r.push('notifications: '+await within(Notification.requestPermission()))}catch(e){r.push('notifications: '+e.name)}\
             if(navigator.clipboard){await t('clipboard',()=>navigator.clipboard.readText())}else{r.push('clipboard: no clipboard (not a secure page)')}\
             return r})()",
        )
        .await;
        println!("permissions on {url}: {states} / asked: {asked}");
        let secure = url.contains("127.0.0.1");
        let states: Vec<String> = serde_json::from_value(states).unwrap();
        for state in &states {
            assert!(!state.ends_with("=granted"), "{url}: {state}");
            if secure && !state.starts_with("display-capture") {
                assert!(state.ends_with("=denied"), "{url}: {state}");
            }
        }
        let asked: Vec<String> = serde_json::from_value(asked).unwrap();
        for answer in &asked {
            assert!(!answer.ends_with(": given") && !answer.ends_with(": granted"), "{url}: {answer}");
            assert!(!answer.contains("no answer"), "{url}: {answer} (a question was left open)");
        }
    }
    compartment.dispose().await.unwrap();
}

async fn a_download_lands_in_the_named_folder_and_nowhere_else(browser: Arc<Browser>, server: Arc<Server>) {
    let folder = common::scratch("browser-downloads");
    let name = "octet-browser-test-download.txt";
    let user_downloads = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(|home| std::path::PathBuf::from(home).join("Downloads").join(name));
    let was_in_user_downloads = user_downloads.as_ref().is_some_and(|path| path.exists());
    let with = browser.compartment(Some(&folder)).await.unwrap();
    let mut told = browser.connection().events(Some(None));
    let (tab, _) = with.open(&server.url("/download"), LOAD).await.unwrap();
    let (x, y) = centre_of(&tab, "#get").await;
    click(&tab, x, y).await;
    common::until(LOAD, "the download", || folder.join(name).is_file()).await;
    // Whole, and nothing else beside it once it is done.
    common::until(LOAD, "the download to finish", || {
        std::fs::read(folder.join(name)).is_ok_and(|bytes| bytes == b"downloaded by the octet-browser tests")
            && std::fs::read_dir(&folder).map(|dir| dir.count()).unwrap_or(0) == 1
    })
    .await;
    // Thrown away the moment the file is whole: `dispose` itself waits for
    // the browser to finish the download (this Edge crashed now and then
    // when the compartment went before that; trial findings, question 12).
    let began = Instant::now();
    with.dispose().await.unwrap();
    let took = began.elapsed();
    println!("downloads: the compartment with the just-finished download was disposed in {took:?}");
    assert!(took < octet_browser::DOWNLOADS_FINISH, "dispose never heard the download end: {took:?}");
    // The browser told of the download's beginning and end.
    let mut began_told = false;
    let mut ended_told = false;
    while let Ok(event) = told.try_recv() {
        match event.method.as_str() {
            "Browser.downloadWillBegin" => began_told = true,
            "Browser.downloadProgress" if event.params["state"] == "completed" => ended_told = true,
            _ => {}
        }
    }
    assert!(
        began_told && ended_told,
        "the browser did not tell of the download ({began_told}, {ended_told})"
    );

    // Without a folder: refused, and nothing appears anywhere.
    let asked_before = server.asked.lock().unwrap().iter().filter(|(path, _)| path == "/file").count();
    let without = browser.compartment(None).await.unwrap();
    let (tab, _) = without.open(&server.url("/download"), LOAD).await.unwrap();
    let (x, y) = centre_of(&tab, "#get").await;
    click(&tab, x, y).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let asked_after = server.asked.lock().unwrap().iter().filter(|(path, _)| path == "/file").count();
    println!("downloads: without a folder the file was asked for {} time(s)", asked_after - asked_before);
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1, "something else landed in the folder");
    if let Some(path) = &user_downloads {
        assert!(
            was_in_user_downloads || !path.exists(),
            "a download landed in the user's own Downloads folder"
        );
    }
    assert!(
        !browser.profile().join(name).exists() && !browser.profile().join(PROFILE_NAME).join(name).exists()
    );
    without.dispose().await.unwrap();
    common::remove(&folder);
}

async fn size_and_light_or_dark_reach_the_page(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/one"), LOAD).await.unwrap();
    let seen = "[innerWidth, innerHeight, matchMedia('(prefers-color-scheme: dark)').matches]";
    assert_eq!(eval(&tab, seen).await, json!([1280, 800, false]));
    compartment
        .set_view(View { width: 390, height: 844, dark: true, mobile: false, zoom: 100 })
        .await
        .unwrap();
    assert_eq!(eval(&tab, seen).await, json!([390, 844, true]));
    // A tab opened later gets the same.
    let (later, _) = compartment.open(&server.url("/two"), LOAD).await.unwrap();
    assert_eq!(eval(&later, seen).await, json!([390, 844, true]));
    assert!(compartment
        .set_view(View { width: 0, height: 10, dark: false, mobile: false, zoom: 100 })
        .await
        .is_err());
    compartment.dispose().await.unwrap();
}

/// How long `/animate` moves in the stream's test.
const MOVES: Duration = Duration::from_secs(4);

async fn a_stream_follows_a_changing_page_and_settles_sharp(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/animate"), LOAD).await.unwrap();
    let most = Size { width: 640, height: 640 };
    let mut stream = tab.stream(most).await.unwrap();
    assert_eq!(stream.full_size(), Size { width: 640, height: 400 });
    // Settled at the start: a sharp still comes first, or after one frame.
    let mut first = stream.next().await.unwrap();
    if !first.sharp {
        stream.ack();
        first = stream.next().await.unwrap();
    }
    assert!(first.sharp);
    assert_eq!(first.size, Size { width: 640, height: 400 });
    stream.ack();
    // The page at rest. `/animate` takes its drawing away when it stops
    // moving, so its still then is this picture again, byte for byte.
    let at_rest = first.jpeg_base64.clone();

    // Moving: smaller and quick. For seconds, not a fraction of one: with
    // the cap (at most 20 a second) and a busy computer whose browser stalls
    // now and then (an early still and its echo take some frames away),
    // several frames still come.
    let mut watch = tab.events();
    eval(&tab, &format!("go({})", MOVES.as_millis())).await;
    let began = Instant::now();
    // What was handed out, sharp (S) or moving (f), and when (ms after
    // `began`): for the message if the still never comes.
    let mut handed = Vec::new();
    let mut moving = Vec::new();
    // A page that draws nothing for SETTLE counts as settled, also in the
    // middle of moving (a busy computer); then the frames simply go on.
    let mut early_stills = 0;
    let still = loop {
        let frame = match tokio::time::timeout(Duration::from_secs(10), stream.next()).await {
            Ok(frame) => frame.unwrap(),
            Err(_) => {
                let page = eval(&tab, "[ended, Math.round(performance.now() - last)]").await;
                panic!(
                    "no frame for 10 s, {:?} after the page began to move: {} frames and {early_stills} still(s) \
                     came before, {} dropped, {} looks; the page has stopped: {}, its last drawing {} ms ago; \
                     handed out: {handed:?}",
                    began.elapsed(),
                    moving.len(),
                    stream.dropped(),
                    stream.looks(),
                    page[0],
                    page[1],
                )
            }
        };
        let at = began.elapsed();
        handed.push(format!("{}{}", if frame.sharp { "S" } else { "f" }, at.as_millis()));
        stream.ack();
        // The still after the movement is the one of the page at rest, known
        // by what it shows, not by this test's clock: the page begins to
        // move before `eval` returns and draws only when it gets the
        // processor, so on a busy computer its last drawing can be well
        // before `MOVES` after `began`. (On GitHub's Windows machine the
        // still of the page at rest came 3.6 and 3.9 s after `began`, was
        // counted as an early one, and no other still ever came: the page
        // did not change again.)
        if frame.sharp && frame.jpeg_base64 == at_rest {
            break (frame, at);
        }
        if frame.sharp {
            early_stills += 1;
            assert_eq!(frame.size, Size { width: 640, height: 400 });
            continue;
        }
        moving.push((frame.size, frame.jpeg().len(), at));
    };
    if early_stills > 0 {
        println!("stream: {early_stills} still(s) while the page moved (it drew nothing for {SETTLE:?})");
    }
    let (still, settled_at) = still;
    // By the page's own clock it has stopped (the still shows it at rest);
    // how long ago it last drew, as the page answers just after the still.
    let page = eval(&tab, "[ended, Math.round(performance.now() - last)]").await;
    assert_eq!(page[0], json!(true), "the still of the page at rest came while it moved: {handed:?}");
    let since_drawn = page[1].as_u64().unwrap_or_default();
    // Everywhere the watcher saw the page change while it moved, at least
    // twice (moving frames, or stills of a page the browser drew too slowly
    // to count as moving: see the notes of `octet_browser::stream`); where
    // there are processors to spare, as two moving frames at least. (Held to
    // two processors beside eleven other tests, once 1 moving frame and 4
    // stills came in the 4 s.)
    let (_, small) = common::processors();
    let seen = moving.len() + early_stills;
    assert!(
        seen >= 2 && (small || moving.len() >= 2),
        "only {} frames and {early_stills} still(s) while the page moved; the still {settled_at:?} after it began, \
         {} frames dropped, {} looks",
        moving.len(),
        stream.dropped(),
        stream.looks()
    );
    if moving.len() < 2 {
        println!(
            "note: a small computer: {} moving frame(s) and {early_stills} still(s) while the page moved",
            moving.len()
        );
    }
    // Moving frames keep the full requested size (up to MOVING_WIDEST) so
    // animations and scrolling stay crisp.
    let moving_size = octet_browser::moving(stream.full_size());
    assert_eq!(moving_size, Size { width: 640, height: 400 });
    assert!(moving.iter().all(|(size, ..)| *size == moving_size), "{moving:?}");
    assert_eq!(still.size, Size { width: 640, height: 400 });
    let span = moving.last().map_or(Duration::ZERO, |last| last.2 - moving[0].2);
    let average = moving.iter().map(|(_, bytes, _)| bytes).sum::<usize>() / moving.len().max(1);
    println!(
        "stream: {} frames in {:?} while moving ({:.1} a second), {} bytes on average at {}x{}; \
         the sharp still {} bytes at 640x400, {settled_at:?} after the page was told to move for {MOVES:?} \
         (the page last drew {since_drawn} ms before it answered just after)",
        moving.len(),
        span,
        moving.len() as f64 / span.as_secs_f64().max(0.001),
        average,
        moving_size.width,
        moving_size.height,
        still.jpeg().len(),
    );
    // Settled: nothing more while nothing changes.
    if let Ok(extra) = tokio::time::timeout(Duration::from_millis(800), stream.next()).await {
        let extra = extra.unwrap();
        let same = extra.jpeg_base64 == still.jpeg_base64;
        // The last frames the browser sent: their width as drawn, and when.
        let mut last = Vec::new();
        while let Ok(event) = watch.try_recv() {
            if event.method == "Page.screencastFrame" {
                let meta = &event.params["metadata"];
                last.push(format!(
                    "{}@{:.3}",
                    meta["deviceWidth"],
                    meta["timestamp"].as_f64().unwrap_or(0.0) % 100.0
                ));
            }
        }
        let last = &last[last.len().saturating_sub(5)..];
        panic!(
            "a frame of a still page: sharp {} size {:?}, the same as the still: {same}, {} dropped; last frames {last:?}",
            extra.sharp,
            extra.size,
            stream.dropped()
        );
    }

    // One change right after a still, while the watcher is away and the
    // still's echo waits unacknowledged, still reaches the watcher (the
    // browser itself never sends that drawing; trial findings, question 3).
    let mut last_still = still.jpeg_base64.clone();
    for (round, colour) in ["#c0392b", "#16a085", "#2c3e50"].iter().enumerate() {
        tokio::time::sleep(Duration::from_millis(600)).await;
        eval(&tab, &format!("document.getElementById('box').style.background = '{colour}'; 1")).await;
        let shown = loop {
            let frame = tokio::time::timeout(Duration::from_secs(5), stream.next())
                .await
                .unwrap_or_else(|_| {
                    panic!("round {round}: one change after a still never reached the watcher")
                })
                .unwrap();
            stream.ack();
            if frame.sharp {
                break frame;
            }
        };
        assert_ne!(
            shown.jpeg_base64, last_still,
            "round {round}: the still after the change shows no change"
        );
        last_still = shown.jpeg_base64;
    }

    // A frame not acknowledged holds the next one back.
    // Right after round 2's sharp still, frames that arrive within `ECHO`
    // are dropped as echoes and arm a recheck still; on a busy computer a
    // compositor pause longer than `SETTLE` can hand out a sharp still first.
    // Acknowledge any leading sharp stills and hold the first moving frame.
    let mut raw = tab.events();
    eval(&tab, "go(5000)").await;
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut leading_stills = 0u32;
    let _held = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let frame = tokio::time::timeout(left, stream.next())
            .await
            .unwrap_or_else(|_| {
                panic!(
                    "no moving frame within 5 s to hold ({leading_stills} still(s) came first, \
                     {} dropped, {} looks)",
                    stream.dropped(),
                    stream.looks()
                )
            })
            .unwrap();
        if !frame.sharp {
            break frame;
        }
        leading_stills += 1;
        stream.ack();
    };
    if leading_stills > 0 {
        println!("stream: {leading_stills} still(s) came before the held moving frame");
    }
    // Keep the page animating for at least the full second we hold the frame.
    eval(&tab, "until = Math.max(until, performance.now() + 1500); if (ended) go(1500); 1").await;
    // Count only what comes after the frame handed out.
    while raw.try_recv().is_ok() {}
    tokio::time::sleep(Duration::from_millis(1000)).await;
    let mut more = 0;
    while let Ok(event) = raw.try_recv() {
        if event.method == "Page.screencastFrame" {
            more += 1;
        }
    }
    println!(
        "stream: {more} screencast frame(s) arrived in a second while one was not acknowledged; {} repeated frames dropped",
        stream.dropped()
    );
    assert_eq!(more, 0, "{more} frames came while one was not acknowledged");
    stream.ack();

    // Stopped: nothing at all.
    stream.stop().await.unwrap();
    eval(&tab, "go(1000)").await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let mut after = 0;
    while let Ok(event) = raw.try_recv() {
        if event.method == "Page.screencastFrame" {
            after += 1;
        }
    }
    assert!(after <= 1, "{after} frames after the stream was stopped");
    compartment.dispose().await.unwrap();
}

// ---- The stream of a moving page: how many pictures, and what they cost ----

const MOST: Size = Size { width: 640, height: 640 };

/// Read `stream`, acknowledging each picture at once, until its sharp still.
async fn until_still(stream: &mut Stream) -> Frame {
    loop {
        let frame = tokio::time::timeout(LOAD, stream.next()).await.expect("no still came").unwrap();
        stream.ack();
        if frame.sharp {
            return frame;
        }
    }
}

/// Read `stream`, acknowledging each picture at once, until a moving one.
async fn until_moving(stream: &mut Stream) {
    loop {
        let frame = tokio::time::timeout(LOAD, stream.next()).await.expect("the page does not move").unwrap();
        stream.ack();
        if !frame.sharp {
            return;
        }
    }
}

/// Follow `stream` for `span`, acknowledging each picture at once (a
/// watcher that keeps up): the moving pictures' sizes, and how many stills.
async fn follow(stream: &mut Stream, span: Duration) -> (Vec<Size>, usize) {
    let until = tokio::time::Instant::now() + span;
    let (mut moving, mut stills) = (Vec::new(), 0);
    while let Ok(frame) = tokio::time::timeout_at(until, stream.next()).await {
        let frame = frame.unwrap();
        stream.ack();
        if frame.sharp {
            stills += 1;
        } else {
            moving.push(frame.size);
        }
    }
    (moving, stills)
}

/// The middle of some durations (the mean of the middle two of an even
/// count).
fn middle(mut times: Vec<Duration>) -> Duration {
    times.sort();
    let half = times.len() / 2;
    if times.len().is_multiple_of(2) {
        (times[half - 1] + times[half]) / 2
    } else {
        times[half]
    }
}

/// How long the page is followed while it moves.
const FOLLOWED: Duration = Duration::from_secs(2);

/// With a watcher that acknowledges at once, a moving page gets at most
/// 20 pictures a second (one per `MOVING_EVERY`), each at the moving size.
/// Also measured, without the cap (as the stream was before it) and with
/// it: pictures a second and the processor time of the browser's processes.
async fn a_moving_page_gets_at_most_20_pictures_a_second(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/spin"), LOAD).await.unwrap();
    // The processor time of the browser's processes, and of this program
    // (it reads the pictures as the helper does), over `took`.
    let used = |ids: &[u32], before: (Option<Duration>, Option<Duration>), took: Duration| {
        let mut ids_now = browser.process_ids();
        ids_now.extend(ids.iter().filter(|id| !ids_now.contains(id)).collect::<Vec<_>>());
        let share = |before: Option<Duration>, now: Option<Duration>| {
            before.zip(now).map_or("(not measured)".to_string(), |(before, now)| {
                let cpu = now.saturating_sub(before);
                format!("{cpu:?} ({:.0} % of one core)", 100.0 * cpu.as_secs_f64() / took.as_secs_f64())
            })
        };
        format!(
            "the browser's {} processes used {}, this program {}",
            ids_now.len(),
            share(before.0, common::cpu_time(&ids_now)),
            share(before.1, common::cpu_time(&[std::process::id()]))
        )
    };
    let cpu_now = |ids: &[u32]| (common::cpu_time(ids), common::cpu_time(&[std::process::id()]));
    // The page moving with nobody watching: what the animation itself costs.
    eval(&tab, "go(true); 1").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let ids = browser.process_ids();
    let before = cpu_now(&ids);
    let began = Instant::now();
    tokio::time::sleep(FOLLOWED).await;
    println!("stream, nobody watching the moving page: {}", used(&ids, before, began.elapsed()));
    eval(&tab, "go(false); 1").await;
    for every in [Duration::ZERO, MOVING_EVERY] {
        let mut stream = tab.stream_paced(MOST, every).await.unwrap();
        until_still(&mut stream).await;
        eval(&tab, "go(true); 1").await;
        until_moving(&mut stream).await;
        let ids = browser.process_ids();
        let before = cpu_now(&ids);
        let began = Instant::now();
        let (moving, stills) = follow(&mut stream, FOLLOWED).await;
        let took = began.elapsed();
        let cost = used(&ids, before, took);
        eval(&tab, "go(false); 1").await;
        let rate = moving.len() as f64 / took.as_secs_f64();
        let moving_size = octet_browser::moving(stream.full_size());
        println!(
            "stream, {}: {} moving pictures in {took:?} ({rate:.1} a second), {stills} still(s), at {}x{}; {cost}",
            if every.is_zero() { "without the cap" } else { "with the cap" },
            moving.len(),
            moving_size.width,
            moving_size.height,
        );
        assert!(moving.len() >= 2, "only {} moving pictures in {took:?}", moving.len());
        assert!(moving.iter().all(|size| *size == moving_size), "{moving:?}");
        if !every.is_zero() {
            // One a `MOVING_EVERY` is 20 a second; a busy computer makes
            // fewer, never more. Some room for the measuring.
            assert!(rate <= 22.0, "{rate:.1} pictures a second with the cap");
        }
        stream.stop().await.unwrap();
    }
    compartment.dispose().await.unwrap();
}

/// A page that stops moving gets its sharp still about as soon as without
/// the cap (at most 250 ms later, in the middle of four tries each — wide
/// enough for virtualised macOS CI compositor jitter, tight enough to catch
/// a stuck settle or frame backlog).
async fn a_page_that_stops_moving_gets_its_still_as_soon_as_before(
    browser: Arc<Browser>,
    server: Arc<Server>,
) {
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/spin"), LOAD).await.unwrap();
    let (mut without, mut with) = (Vec::new(), Vec::new());
    for _ in 0..4 {
        for every in [Duration::ZERO, MOVING_EVERY] {
            let mut stream = tab.stream_paced(MOST, every).await.unwrap();
            until_still(&mut stream).await;
            eval(&tab, "go(true); 1").await;
            until_moving(&mut stream).await;
            follow(&mut stream, Duration::from_millis(600)).await;
            eval(&tab, "go(false); 1").await;
            let stopped = Instant::now();
            let still = until_still(&mut stream).await;
            let took = stopped.elapsed();
            assert_eq!(still.size, stream.full_size());
            if every.is_zero() { &mut without } else { &mut with }.push(took);
            stream.stop().await.unwrap();
        }
    }
    println!("stream: the still after the page stopped, without the cap {without:?}, with it {with:?}");
    let (without, with) = (middle(without), middle(with));
    println!("stream: in the middle, without the cap {without:?}, with it {with:?}");
    assert!(
        with <= without + Duration::from_millis(250),
        "the still came {with:?} after the page stopped, against {without:?} without the cap"
    );
    compartment.dispose().await.unwrap();
}

/// A watcher that acknowledges every 300 ms still gets one picture per
/// acknowledgement, and the browser makes none while it waits (no backlog).
async fn a_slow_watcher_gets_one_picture_per_acknowledgement(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/spin"), LOAD).await.unwrap();
    let mut stream = tab.stream(MOST).await.unwrap();
    until_still(&mut stream).await;
    let mut raw = tab.events();
    eval(&tab, "go(true); 1").await;
    until_moving(&mut stream).await;
    let moving_size = octet_browser::moving(stream.full_size());
    let mut waits = Vec::new();
    let mut moving_rounds = 0usize;
    let mut acked = Instant::now();
    for round in 0..7 {
        let frame = tokio::time::timeout(LOAD, stream.next())
            .await
            .expect("no picture after the acknowledgement")
            .unwrap();
        waits.push(acked.elapsed());
        if !frame.sharp {
            moving_rounds += 1;
            assert_eq!(frame.size, moving_size, "round {round}");
        }
        // What came up to the picture handed out; then nothing while it is
        // not acknowledged. While a moving screencast frame is held, Chrome
        // already has its 1 in-flight frame (`maxFramesInFlight: 1`) and must
        // send 0 more; if a busy CPU triggered an early sharp still instead,
        // Chrome has 0 unacknowledged screencast frames and may send at most
        // 1 (echo or next animation tick) before `maxFramesInFlight: 1` stops
        // it — never a backlog.
        while raw.try_recv().is_ok() {}
        tokio::time::sleep(Duration::from_millis(300)).await;
        let mut made = 0;
        while let Ok(event) = raw.try_recv() {
            if event.method == "Page.screencastFrame" {
                made += 1;
            }
        }
        if frame.sharp {
            assert!(
                made <= 1,
                "round {round} (early still): {made} frame(s) made while the watcher had not acknowledged"
            );
        } else {
            assert_eq!(made, 0, "round {round}: {made} frame(s) made while the watcher had not acknowledged");
        }
        stream.ack();
        acked = Instant::now();
    }
    assert!(moving_rounds > 0, "expected at least one moving screencast frame across 7 rounds");
    println!("stream: a watcher acknowledging every 300 ms, the next picture came {waits:?} after each acknowledgement");
    eval(&tab, "go(false); 1").await;
    stream.stop().await.unwrap();
    compartment.dispose().await.unwrap();
}

async fn clicks_wheel_keys_and_text_arrive(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/input"), LOAD).await.unwrap();
    click(&tab, 150.0, 125.0).await;
    assert_eq!(eval(&tab, "got.clicks").await, json!([[150, 125, 0]]));
    tab.mouse(Mouse::new(MouseAction::Wheel { dx: 0.0, dy: 300.0 }, 400.0, 400.0)).await.unwrap();
    common::until(LOAD, "the wheel", || true).await;
    let mut scrolled = Value::Null;
    for _ in 0..40 {
        scrolled = eval(&tab, "[got.wheel, scrollY]").await;
        if scrolled[1].as_f64().unwrap_or(0.0) > 0.0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(scrolled[0], 300);
    assert!(scrolled[1].as_f64().unwrap() > 0.0, "the page did not scroll: {scrolled}");
    eval(&tab, "scrollTo(0,0)").await;

    let (x, y) = centre_of(&tab, "#field").await;
    click(&tab, x, y).await;
    for key in ["h", "i", "Backspace", "o"] {
        tab.key(&Key::down(key)).await.unwrap();
        tab.key(&Key::up(key)).await.unwrap();
    }
    let shift = Modifiers { shift: true, ..Default::default() };
    tab.key(&Key { key: "Shift".into(), down: true, modifiers: shift }).await.unwrap();
    tab.key(&Key { key: "!".into(), down: true, modifiers: shift }).await.unwrap();
    tab.key(&Key { key: "!".into(), down: false, modifiers: shift }).await.unwrap();
    tab.key(&Key { key: "Shift".into(), down: false, modifiers: Modifiers::default() }).await.unwrap();
    for key in ["ArrowLeft", "Home", "End", "Tab", "Escape", "Enter"] {
        tab.key(&Key::down(key)).await.unwrap();
        tab.key(&Key::up(key)).await.unwrap();
    }
    assert_eq!(eval(&tab, "document.getElementById('field').value").await, "ho!");
    let keys = eval(&tab, "got.keys").await;
    assert_eq!(
        keys,
        json!([
            "h",
            "i",
            "Backspace",
            "o",
            "Shift+shift",
            "!+shift",
            "ArrowLeft",
            "Home",
            "End",
            "Tab",
            "Escape",
            "Enter"
        ])
    );
    // A whole piece of text at once, into the field that has the focus.
    let (x, y) = centre_of(&tab, "#field").await;
    click(&tab, x, y).await;
    tab.key(&Key::down("End")).await.unwrap();
    tab.insert_text(" — ünïcödé, 你好 🙂").await.unwrap();
    assert_eq!(eval(&tab, "document.getElementById('field').value").await, "ho! — ünïcödé, 你好 🙂");
    assert!(matches!(tab.key(&Key::down("NoSuchKey")).await, Err(Error::Refused(_))));
    compartment.dispose().await.unwrap();
}

async fn a_tab_that_closes_itself_is_noticed(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment = browser.compartment(None).await.unwrap();
    let mut events = browser.tab_events();
    let (opener, _) = compartment.open(&server.url("/opener"), LOAD).await.unwrap();
    // A window a page opened may close itself.
    eval(&opener, "document.getElementById('open').onclick = () => window.open('/self-closing'); 1").await;
    let (x, y) = centre_of(&opener, "#open").await;
    click(&opener, x, y).await;
    common::until(LOAD, "the opened tab", || compartment.tabs().len() == 2).await;
    let child = compartment.tabs().into_iter().find(|tab| &tab.id != opener.id()).unwrap();
    let handle = browser.tab(&child.id).await.unwrap();
    common::until(LOAD, "the opened page", || {
        handle.info().is_some_and(|info| info.url.ends_with("/self-closing"))
    })
    .await;
    eval(&handle, "setTimeout(() => window.close(), 50); 1").await;
    let deadline = Instant::now() + LOAD;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match tokio::time::timeout(left, events.recv()).await {
            Ok(Some(TabEvent::Closed(id))) if id == child.id => break,
            Ok(Some(_)) => {}
            other => panic!("the tab that closed itself was not noticed: {other:?}"),
        }
    }
    assert_eq!(compartment.tabs().len(), 1);
    // A tab whose page crashes is tried in `tests/lifetime.rs`, with a
    // browser of its own, so that no other test meets a crashed page.
    compartment.dispose().await.unwrap();
}
