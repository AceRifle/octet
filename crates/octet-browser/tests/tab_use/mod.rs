//! What the AI uses a tab with: the gate on sites, snapshots, acting,
//! dialogs, waiting, scripts, the console, pictures, downloads and a phone's
//! layout. Part of the browser test program (`tests/browser.rs`), against
//! its browser and its server.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::common::{self, html, Reply, Server};
use octet_browser::{
    Action, Browser, Button, Compartment, ConsoleKind, DialogKind, DownloadState, Error, Navigated, Scroll,
    Sites, Size, SnapshotOptions, Tab, TabEvent, View, WaitFor, WaitOutcome, CONSOLE_FLOOD, CONSOLE_KEPT,
    EVALUATE_CHARS, SETTLED_QUIET, WHOLE_PAGE_MOST,
};
use serde_json::{json, Value};

const LOAD: Duration = Duration::from_secs(10);
const ACT: Duration = Duration::from_secs(10);

/// How long `/t2/slow` takes to answer, and when it was last asked for
/// (its answer is sent `SLOW` after that, not sooner).
const SLOW: Duration = Duration::from_millis(1000);
static SLOW_ASKED: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);

/// The pages of these tests (all under `/t2/`).
pub fn page(path: &str, port: u16) -> Option<Reply> {
    let other = |path: &str| format!("http://other.test:{port}{path}");
    let reply = match path.split('?').next().unwrap_or(path) {
        // The gate.
        "/t2/gate" => html(&format!(
            "<title>gate</title>\
             <a id=out href='{}'>out</a>\
             <a id=hop href='/t2/redirect'>hop</a>\
             <form id=post method=post action='{}'><input name=secret value=never-sent></form>\
             <button id=pop onclick=\"window.open('{}')\">pop</button>",
            other("/t2/gate-link"),
            other("/t2/gate-form"),
            other("/t2/gate-popup"),
        )),
        "/t2/redirect" => Reply::Raw(302, vec![("Location".into(), other("/t2/gate-hop"))], Vec::new()),
        "/t2/gate-link" | "/t2/gate-form" | "/t2/gate-popup" | "/t2/gate-hop" | "/t2/sub" | "/t2/www" => {
            html("<title>arrived</title><p>arrived</p>")
        }
        "/t2/sub-cached" => Reply::Cached(
            "text/html; charset=utf-8".into(),
            b"<!doctype html><title>cached</title><p>cached</p>".to_vec(),
        ),
        // Every kind of thing a snapshot says.
        "/t2/kinds" => html(KINDS),
        "/t2/inner" => html("<title>inner</title><h2>Inside the frame</h2><button>Frame button</button>"),
        "/t2/foreign" => html("<title>foreign</title><p>a page of another site</p>"),
        "/t2/frames" => html(&format!(
            "<title>frames</title><h1>Frames</h1>\
             <iframe title=Same src='/t2/inner' width=300 height=150></iframe>\
             <iframe title=Other src='{}' width=300 height=150></iframe>",
            other("/t2/foreign")
        )),
        "/t2/long" => {
            let items: String = (0..2000).map(|at| format!("<li>Item number {at}</li>")).collect();
            html(&format!("<title>long</title><h1>Long</h1><ul aria-label=Items>{items}</ul><button>After</button>"))
        }
        "/t2/changing" => html(
            "<title>changing</title><div id=top></div><button id=keep>Keep</button>\
             <script>function add(){const b=document.createElement('button');b.textContent='Added';document.getElementById('top').append(b)}</script>",
        ),
        // Acting.
        "/t2/act" => html(ACT_PAGE),
        "/t2/done" => html("<title>done</title><p>done</p>"),
        // Dialogs.
        "/t2/dialogs" => html(
            "<title>dialogs</title><p id=result>none</p>\
             <button id=alert onclick=\"alert('Hello there'); result.textContent='after alert'\">Alert</button>\
             <button id=confirm onclick=\"result.textContent='confirm '+confirm('Delete it?')\">Confirm</button>\
             <button id=prompt onclick=\"result.textContent='prompt '+prompt('Your name?','Bob')\">Prompt</button>\
             <button id=guard onclick=\"onbeforeunload=e=>{e.preventDefault();e.returnValue='stay'};result.textContent='guarded'\">Guard</button>",
        ),
        // Waiting.
        "/t2/later" => html(
            "<title>later</title><p id=p>soon</p>\
             <script>setTimeout(()=>{p.textContent='It has   arrived'},1000)</script>",
        ),
        "/t2/busy" => html(
            "<title>busy</title><p>busy</p>\
             <script>setTimeout(()=>fetch('/t2/slow').then(r=>r.text()).then(t=>{document.body.append(t)}),300)</script>",
        ),
        "/t2/slow" => {
            *SLOW_ASKED.lock().unwrap() = Some(Instant::now());
            Reply::After(SLOW, Box::new(html("slow answer")))
        }
        // The console.
        "/t2/console" => html(&format!(
            "<title>console</title>\
             <script>console.log('one', 2, {{a: 1}});console.info('two');console.warn('three');console.error('four');console.debug('five');\
             setTimeout(()=>{{throw new Error('thrown later')}},10);Promise.reject(new Error('refused promise'));\
             fetch('http://127.0.0.1:{}/nothing').catch(()=>{{}});</script>\
             <img src='/t2/missing.png'>",
            common::closing_port()
        )),
        "/t2/quiet" => html("<title>quiet</title><p>quiet</p>"),
        // One block of colour as large as the view, for pictures that
        // differ plainly.
        "/t2/block" => html(
            "<title>block</title><style>html,body{margin:0;height:100%}</style>\
             <div id=block style='height:100%;background:#d00000'></div>\
             <script>function paint(colour){block.style.background=colour}</script>",
        ),
        // Pictures.
        // Plain colours: a gradient drawn again after the whole-page picture
        // came out a few bytes different in the stream's JPEG (looking the
        // same), which would read as a change.
        "/t2/tall" => html("<title>tall</title><style>body{margin:0}div{height:1000px}</style><div style='background:red'></div><div style='background:green'></div><div style='background:blue'></div>"),
        "/t2/very-tall" => html("<title>very tall</title><style>body{margin:0}div{height:20000px}</style><div></div>"),
        // Downloads.
        "/t2/downloads" => html("<title>downloads</title><a id=get href='/t2/big.bin'>get</a>"),
        "/t2/big.bin" => Reply::Slowly {
            headers: vec![
                ("Content-Type".into(), "application/octet-stream".into()),
                ("Content-Disposition".into(), "attachment; filename=\"octet-t2-big.bin\"".into()),
            ],
            total: 400_000,
            pieces: 8,
            pause: Duration::from_millis(250),
        },
        // A phone's layout.
        "/t2/narrow" => html("<title>narrow</title><meta name=viewport content='width=device-width'><p>narrow</p>"),
        "/t2/wide" => html("<title>wide</title><p>wide</p>"),
        _ => return None,
    };
    Some(reply)
}

const KINDS: &str = r#"<title>Shop</title>
<header><nav aria-label="Main"><a href="/t2/done">Home</a> <a href="https://other.test/prices">Prices</a></nav></header>
<main>
<h1>Shop</h1>
<p>Everything <strong>on one</strong> page.</p>
<form aria-label="Order">
  <label>Name <input id=name placeholder="Your name" required></label>
  <label>Email <input id=email type=email value="not an address" aria-invalid=true></label>
  <label>Password <input id=pw type=password></label>
  <label>Secret <input id=switch type=password></label>
  <label>Size <select id=size><option>S</option><option selected>M</option><option>L</option></select></label>
  <label>Extras <select id=extras multiple><option selected>Cheese</option><option>Ham</option></select></label>
  <label><input type=checkbox id=gift checked> Gift wrap</label>
  <label><input type=radio name=ship id=fast> Fast</label>
  <label><input type=radio name=ship id=slow> Slow</label>
  <textarea id=note placeholder="A note"></textarea>
  <button type=button disabled>Order</button>
</form>
<div role=tablist><button role=tab aria-selected=true>One</button><button role=tab aria-selected=false>Two</button></div>
<div role=menu aria-label=Actions><div role=menuitem tabindex=0>Open</div><div role=menuitem tabindex=-1>Close</div></div>
<details open><summary>More</summary><p>Hidden text shown</p></details>
<details><summary>Less</summary><p>Never shown text</p></details>
<table><caption>Prices</caption><tr><th>Item</th><th>Price</th></tr><tr><td>Tea</td><td>3</td></tr></table>
<img alt="A red bicycle" src="data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7" width=20 height=20>
<img alt="" src="data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7" width=20 height=20>
<p hidden>Not shown at all</p>
<div style="display:none">Hidden by style</div>
</main>
<footer><p>The end</p></footer>
<script>
document.getElementById('pw').value = 'hunter2secret';
const s = document.getElementById('switch');
s.value = 'switched-secret';
s.type = 'text'; s.type = 'password'; s.type = 'text';
</script>"#;

const ACT_PAGE: &str = r#"<title>act</title>
<style>body{margin:0;height:4000px} .box{display:block;width:200px;height:30px;margin:4px}</style>
<p id=out>nothing</p>
<button class=box id=count onclick="window.clicks=(window.clicks||0)+1;out.textContent='clicked '+clicks" oncontextmenu="event.preventDefault();out.textContent='right-clicked'">Count</button>
<div class=box id=twice role=button tabindex=0 ondblclick="out.textContent='double'">Twice</div>
<div style="display:flex;gap:16px;margin:4px">
  <div id=drag-src role=button tabindex=0 draggable=true style="width:120px;height:36px;background:#eef"
    ondragstart="event.dataTransfer.setData('text/plain','card-42');window.dragEvents=(window.dragEvents||[]);dragEvents.push('start')">Drag me</div>
  <div id=drag-dst role=region aria-label="Drop zone" style="width:140px;height:36px;background:#efe"
    ondragover="event.preventDefault()" ondrop="event.preventDefault();out.textContent='dropped '+event.dataTransfer.getData('text/plain')">Drop here</div>
</div>
<div style="display:flex;gap:16px;margin:4px">
  <div id=ptr-src role=button tabindex=0 style="width:120px;height:36px;background:#fee"
    onmousedown="window.ptrDrag=true">Slide me</div>
  <div id=ptr-dst role=region aria-label="Slide target" style="width:140px;height:36px;background:#ffe"
    onmouseup="if(window.ptrDrag){window.ptrDrag=false;out.textContent='slid ok'}">Slide target</div>
</div>
<input class=box id=field value=old aria-label=Field>
<textarea class=box id=area aria-label=Area></textarea>
<form action=/t2/done><input class=box name=q aria-label=Query></form>
<select class=box id=one aria-label=One><option value=s>Small</option><option value=m>Medium</option><option value=l>Large</option></select>
<select class=box id=many aria-label=Many multiple><option>Red</option><option>Green</option><option>Blue</option></select>
<label class=box><input type=checkbox id=agree> Agree</label>
<label class=box><input type=checkbox id=styled style="opacity:0;position:absolute;width:1px;height:1px"> Styled</label>
<label class=box><input type=radio name=size id=r1> First</label>
<label class=box><input type=radio name=size id=r2> Second</label>
<div class=box id=hover role=button onmouseover="out.textContent='hovered'">Hover me</div>
<button class=box id=hidden-later>Hide me</button>
<button class=box id=gone-later>Remove me</button>
<button class=box id=off disabled>Off</button>
<div style="position:relative"><button class=box id=under>Under</button><div id=cover style="position:absolute;left:0;top:0;width:300px;height:40px;background:#888">Cover</div></div>
<a class=box id=newtab href=/t2/done target=_blank>New tab</a>
<a class=box id=away href=/t2/done>Away</a>
<div id=scroller role=region aria-label=Scroller style="height:100px;overflow:auto"><div style="height:1000px">tall inside</div></div>
<div id=hscroller role=region aria-label="Wide scroller" style="width:120px;height:40px;overflow:auto"><div style="width:800px;height:20px">wide inside</div></div>
<button id=far style="position:absolute;top:3500px">Far away</button>
<script>
window.keys = [];
addEventListener('keydown', e => keys.push((e.ctrlKey ? 'Control+' : '') + (e.shiftKey ? 'Shift+' : '') + e.key));
</script>"#;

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

async fn snapshot(tab: &Tab) -> String {
    tab.snapshot(&SnapshotOptions::default()).await.expect("no snapshot").text
}

/// The reference on the line of a snapshot that holds `what` (`e12`).
fn reference(text: &str, what: &str) -> String {
    let line = text
        .lines()
        .find(|line| line.contains(what))
        .unwrap_or_else(|| panic!("no line with {what}:\n{text}"));
    let start = line.find("[e").unwrap_or_else(|| panic!("no reference on {line}")) + 1;
    let end = line[start..].find(']').unwrap() + start;
    line[start..end].to_string()
}

fn click(reference: &str) -> Action {
    Action::Click { reference: reference.to_string(), double: false, button: Button::Left }
}

fn refused(result: Result<octet_browser::Acted, Error>) -> String {
    match result {
        Err(Error::Refused(why)) => why,
        other => panic!("not refused: {other:?}"),
    }
}

fn asked_of(server: &Server, path: &str) -> Vec<String> {
    server
        .asked
        .lock()
        .unwrap()
        .iter()
        .filter(|(asked, _)| asked == path)
        .map(|(_, host)| host.clone())
        .collect()
}

/// The next `NotAllowed` of `tab` within `limit`.
async fn not_allowed(
    events: &mut tokio::sync::mpsc::UnboundedReceiver<TabEvent>,
    tab: &Tab,
    limit: Duration,
) -> (String, String) {
    let deadline = Instant::now() + limit;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match tokio::time::timeout(left, events.recv()).await {
            Ok(Some(TabEvent::NotAllowed { tab: id, url, site })) if &id == tab.id() => return (url, site),
            Ok(Some(_)) => {}
            other => panic!("the gate did not stop the tab: {other:?}"),
        }
    }
}

async fn path_of(tab: &Tab) -> String {
    eval(tab, "location.pathname").await.as_str().unwrap_or_default().to_string()
}

// ---- The gate ----

pub async fn the_gate_keeps_a_compartment_to_its_sites(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment = browser.compartment(None).await.unwrap();
    assert_eq!(compartment.sites(), Sites::none());
    // Opening another site is refused before anything is sent.
    match compartment.open(&server.other("/t2/gate-link"), LOAD).await {
        Err(Error::NotAllowed { site, .. }) => assert_eq!(site, "other.test"),
        other => panic!("another site was opened: {:?}", other.map(|(_, navigated)| navigated)),
    }
    assert!(compartment.tabs().is_empty(), "a tab was opened for a site not allowed");
    let mut events = browser.tab_events();
    let (tab, _) = compartment.open(&server.url("/t2/gate"), LOAD).await.unwrap();

    // A link: stopped before it leaves, the tab stays.
    eval(&tab, "document.getElementById('out').click()").await;
    let (url, site) = not_allowed(&mut events, &tab, LOAD).await;
    assert_eq!((url.as_str(), site.as_str()), (server.other("/t2/gate-link").as_str(), "other.test"));
    // A redirect of this machine's own page to another site: stopped at the hop.
    eval(&tab, "document.getElementById('hop').click()").await;
    let (url, _) = not_allowed(&mut events, &tab, LOAD).await;
    assert_eq!(url, server.other("/t2/gate-hop"));
    assert_eq!(asked_of(&server, "/t2/redirect").len(), 1);
    // A form sent: stopped, its body never leaves.
    eval(&tab, "document.getElementById('post').submit()").await;
    let (url, _) = not_allowed(&mut events, &tab, LOAD).await;
    assert_eq!(url, server.other("/t2/gate-form"));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(path_of(&tab).await, "/t2/gate", "the tab left its page");
    // A tab the page opens: its first page is stopped too.
    // As a person's click (a page may open a tab only then).
    let answer = tab
        .call(
            "Runtime.evaluate",
            json!({ "expression": "document.getElementById('pop').click()", "userGesture": true }),
        )
        .await
        .unwrap();
    assert!(answer.get("exceptionDetails").is_none());
    let deadline = Instant::now() + LOAD;
    let popup = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match tokio::time::timeout(left, events.recv()).await {
            // (Events of every compartment come here: a test running beside
            // this one is stopped at other sites too.)
            Ok(Some(TabEvent::NotAllowed { tab: id, url, .. }))
                if &id != tab.id() && url == server.other("/t2/gate-popup") =>
            {
                break id;
            }
            Ok(Some(_)) => {}
            other => panic!("the page's new tab was not stopped: {other:?}"),
        }
    };
    let opened = compartment.tabs().into_iter().find(|info| info.id == popup).expect("the new tab");
    assert_eq!(opened.opener.as_ref(), Some(tab.id()));
    // Asked for by Octet: its own error, with the site.
    match tab.navigate(&server.other("/t2/gate-link"), LOAD).await {
        Err(err @ Error::NotAllowed { .. }) => {
            assert_eq!(
                err.to_string(),
                "The site other.test is not allowed yet, so the tab did not go there."
            )
        }
        other => panic!("{other:?}"),
    }
    match tab.navigate(&server.url("/t2/redirect"), LOAD).await {
        Err(Error::NotAllowed { url, site }) => {
            assert_eq!((url.as_str(), site.as_str()), (server.other("/t2/gate-hop").as_str(), "other.test"))
        }
        other => panic!("the redirect's hop was not stopped: {other:?}"),
    }
    assert_eq!(path_of(&tab).await, "/t2/gate");
    // Nothing reached the other site.
    for path in ["/t2/gate-link", "/t2/gate-form", "/t2/gate-popup", "/t2/gate-hop"] {
        assert!(asked_of(&server, path).is_empty(), "{path} was asked for");
    }
    // The console says what the gate stopped.
    let said = tab.console(0, &[ConsoleKind::Octet]);
    assert!(
        said.iter().any(|entry| entry.text.contains("the site other.test is not allowed yet")),
        "{said:?}"
    );

    // Allowed: from the next request on. `www.` is the same site, a
    // subdomain is another.
    compartment.set_sites(Sites::only(["Other.Test"]));
    eval(&tab, "document.getElementById('out').click()").await;
    common::until(LOAD, "the link to arrive", || !asked_of(&server, "/t2/gate-link").is_empty()).await;
    assert!(asked_of(&server, "/t2/gate-link")[0].starts_with("other.test:"));
    let www = format!("http://www.other.test:{}/t2/www", server.port);
    assert_eq!(tab.navigate(&www, LOAD).await.unwrap(), Navigated::Loaded);
    let sub = format!("http://sub.other.test:{}/t2/sub", server.port);
    assert!(
        matches!(tab.navigate(&sub, LOAD).await, Err(Error::NotAllowed { site, .. }) if site == "sub.other.test")
    );
    compartment.set_sites(Sites::Any);
    assert_eq!(tab.navigate(&sub, LOAD).await.unwrap(), Navigated::Loaded);
    assert_eq!(asked_of(&server, "/t2/sub").len(), 1);
    // A step back is held like any other (whether fetched again or cached).
    assert_eq!(tab.navigate(&server.url("/t2/gate"), LOAD).await.unwrap(), Navigated::Loaded);
    compartment.set_sites(Sites::none());
    match tab.back(LOAD).await {
        Err(Error::NotAllowed { site, .. }) => assert_eq!(site, "sub.other.test"),
        other => panic!("the step back was not stopped: {other:?}"),
    }
    assert_eq!(path_of(&tab).await, "/t2/gate");
    assert_eq!(asked_of(&server, "/t2/sub").len(), 1);

    // Also in a clean tab (eligible for the back-forward cache) with a
    // cacheable page: neither `tab.back` nor the page's own `history.back()`
    // can bring back a site that is no longer allowed.
    let sub_cached = format!("http://sub.other.test:{}/t2/sub-cached", server.port);
    compartment.set_sites(Sites::Any);
    let (bf_tab, _) = compartment.open(&sub_cached, LOAD).await.unwrap();
    assert_eq!(bf_tab.navigate(&server.url("/t2/gate"), LOAD).await.unwrap(), Navigated::Loaded);
    compartment.set_sites(Sites::none());
    match bf_tab.back(LOAD).await {
        Err(Error::NotAllowed { site, .. }) => assert_eq!(site, "sub.other.test"),
        other => panic!("the cached step back was not stopped: {other:?}"),
    }
    assert_eq!(path_of(&bf_tab).await, "/t2/gate");
    eval(&bf_tab, "history.back(); 1").await;
    let (url, site) = not_allowed(&mut events, &bf_tab, LOAD).await;
    assert_eq!((url.as_str(), site.as_str()), (sub_cached.as_str(), "sub.other.test"));
    let deadline = Instant::now() + LOAD;
    loop {
        if let Ok(answer) = bf_tab
            .call("Runtime.evaluate", json!({ "expression": "location.pathname", "returnByValue": true }))
            .await
        {
            if answer["result"]["value"] == "/t2/gate" {
                break;
            }
        }
        assert!(Instant::now() < deadline, "the tab did not return to /t2/gate after history.back()");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(path_of(&bf_tab).await, "/t2/gate");
    assert_eq!(asked_of(&server, "/t2/sub-cached").len(), 1);
    compartment.dispose().await.unwrap();
}

// ---- Snapshots ----

pub async fn a_snapshot_says_what_the_page_shows(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/t2/kinds"), LOAD).await.unwrap();
    eval(&tab, "document.getElementById('name').focus()").await;
    let read = tab.snapshot(&SnapshotOptions::default()).await.unwrap();
    let text = &read.text;
    println!("snapshot of /t2/kinds:\n{text}\n(end of the snapshot)");
    assert_eq!(read.title, "Shop");
    assert!(text.starts_with(&format!("Title: Shop\nAddress: {}\n", server.url("/t2/kinds"))), "{text}");
    for wanted in [
        "- banner [e",
        "- navigation \"Main\" [e",
        "- link \"Home\" [e",
        "] -> /t2/done",
        "] -> https://other.test/prices",
        "- main [e",
        "- heading \"Shop\": level 1",
        "- text: Everything on one page.",
        "- form \"Order\" [e",
        "- textbox \"Name\" [e",
        "placeholder \"Your name\", required, focused",
        "- textbox \"Email\" [e",
        "type email, \"not an address\", invalid",
        "- password field \"Password\" [e",
        "- password field \"Secret\" [e",
        "- choice list \"Size\" [e",
        ": \"M\" chosen",
        "- option \"M\": chosen",
        "- list box \"Extras\" [e",
        "several can be chosen",
        "- option \"Cheese\"",
        "- checkbox \"Gift wrap\" [e",
        "]: checked",
        "- radio \"Fast\" [e",
        "]: not checked",
        "- textbox \"A note\" [e",
        "- button \"Order\" [e",
        "]: disabled",
        "- tab list [e",
        "- tab \"One\" [e",
        "]: selected",
        "- menu \"Actions\" [e",
        "- menu item \"Open\" [e",
        "- disclosure \"More\" [e",
        "]: expanded",
        "- disclosure \"Less\" [e",
        "]: collapsed",
        "- text: Hidden text shown",
        "- table \"Prices\" [e",
        "- row: Item | Price",
        "- row: Tea | 3",
        "- image \"A red bicycle\"",
        "- footer [e",
        "- text: The end",
    ] {
        assert!(text.contains(wanted), "the snapshot lacks {wanted:?}:\n{text}");
    }
    for never in
        ["hunter2secret", "switched-secret", "•", "Not shown at all", "Hidden by style", "Never shown text"]
    {
        assert!(!text.contains(never), "the snapshot holds {never:?}:\n{text}");
    }
    // The field a script switched to plain text (now) keeps its value
    // hidden, and so does the password field after a person typed into it.
    assert_eq!(eval(&tab, "document.getElementById('switch').type").await, "text");
    let password = reference(text, "password field \"Password\"");
    tab.act(
        &Action::Type { reference: password, text: "typed-secret".into(), append: true, submit: false },
        ACT,
    )
    .await
    .unwrap();
    let again = snapshot(&tab).await;
    assert!(!again.contains("typed-secret") && !again.contains("hunter2"), "{again}");
    compartment.dispose().await.unwrap();
}

pub async fn references_stay_for_a_document_and_start_over_with_a_new_one(
    browser: Arc<Browser>,
    server: Arc<Server>,
) {
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/t2/changing"), LOAD).await.unwrap();
    let first = snapshot(&tab).await;
    let keep = reference(&first, "button \"Keep\"");
    eval(&tab, "add()").await;
    let second = snapshot(&tab).await;
    assert_eq!(reference(&second, "button \"Keep\""), keep, "{first}\n{second}");
    assert!(second.contains("button \"Added\""));
    // A new document: new numbers, and the old one is refused.
    tab.reload(LOAD).await.unwrap();
    let third = snapshot(&tab).await;
    let renewed = reference(&third, "button \"Keep\"");
    assert_ne!(renewed, keep);
    let number = |reference: &str| reference[1..].parse::<u64>().unwrap();
    assert!(number(&renewed) > number(&reference(&second, "button \"Added\"")));
    assert_eq!(
        refused(tab.act(&click(&keep), ACT).await),
        "That reference is no longer on the page; take a new snapshot."
    );
    // Another tab's reference is not this tab's.
    let (other, _) = compartment.open(&server.url("/t2/changing"), LOAD).await.unwrap();
    let theirs = reference(&snapshot(&other).await, "button \"Keep\"");
    assert_eq!(
        refused(tab.act(&click(&theirs), ACT).await),
        "That reference is from another tab's snapshot; take a snapshot of this tab."
    );
    assert!(refused(tab.act(&click("e999999"), ACT).await).contains("No snapshot gave that reference"));
    assert!(refused(tab.act(&click("Keep"), ACT).await).contains("is not a reference"));
    compartment.dispose().await.unwrap();
}

pub async fn a_long_snapshot_is_cut_and_read_in_parts(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/t2/long"), LOAD).await.unwrap();
    let whole = tab.snapshot(&SnapshotOptions::default()).await.unwrap();
    assert!(whole.text.chars().count() <= octet_browser::SNAPSHOT_CHARS, "{}", whole.text.len());
    assert!(whole.left_out > 0);
    let note = whole.text.lines().last().unwrap();
    assert!(note.starts_with(&format!("{} more lines are left out.", whole.left_out)), "{note}");
    assert!(note.contains("take a snapshot within a part's reference (for example [e"), "{note}");
    let small = tab.snapshot(&SnapshotOptions { limit: 2_000, within: None }).await.unwrap();
    assert!(small.text.chars().count() <= 2_000);
    assert!(small.left_out > whole.left_out);
    // Only the list: its lines, and nothing before it.
    let list = reference(&small.text, "list \"Items\"");
    let part =
        tab.snapshot(&SnapshotOptions { limit: 1_000_000, within: Some(format!("[{list}]")) }).await.unwrap();
    assert_eq!(part.left_out, 0);
    assert!(
        !part.text.contains("heading \"Long\"") && !part.text.contains("button \"After\""),
        "{}",
        part.text
    );
    assert!(part.text.contains("- item: Item number 1999"));
    assert!(part.text.contains(&format!("Only the part [{list}]:")));
    compartment.dispose().await.unwrap();
}

pub async fn frames_of_the_same_site_are_read_and_others_named(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/t2/frames"), LOAD).await.unwrap();
    // The other site's frame loads (frames are not held by the gate). Wait
    // until Chrome has finished attaching both frames into the snapshot
    // rather than sleeping a fixed 300 ms.
    common::until(LOAD, "the other site's frame", || !asked_of(&server, "/t2/foreign").is_empty()).await;
    let deadline = Instant::now() + LOAD;
    let text = loop {
        let snap = snapshot(&tab).await;
        if !snap.contains("(The page is still loading.)") && snap.contains("a frame from other.test") {
            break snap;
        }
        if Instant::now() >= deadline {
            break snap;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    };
    println!("snapshot of /t2/frames:\n{text}\n(end of the snapshot)");
    assert!(text.contains("- frame \"Same\" [e"), "{text}");
    assert!(text.contains("] -> /t2/inner:"), "{text}");
    assert!(text.contains("  - heading \"Inside the frame\": level 2"), "{text}");
    assert!(text.contains("- a frame from other.test, not read"), "{text}");
    assert!(!text.contains("a page of another site"), "{text}");
    // What is in the frame can be acted on.
    let button = reference(&text, "button \"Frame button\"");
    eval(&tab, "frames[0].document.querySelector('button').onclick = () => { top.document.title = 'from the frame' }; 1").await;
    tab.act(&click(&button), ACT).await.unwrap();
    assert_eq!(eval(&tab, "document.title").await, "from the frame");
    compartment.dispose().await.unwrap();
}

// ---- Acting ----

pub async fn acting_does_what_it_says(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/t2/act"), LOAD).await.unwrap();
    let text = snapshot(&tab).await;
    let out = || async { eval(&tab, "out.textContent").await };
    // Click, double click, and right click.
    let acted = tab.act(&click(&reference(&text, "button \"Count\"")), ACT).await.unwrap();
    assert_eq!(out().await, "clicked 1");
    assert!(acted.sentence.starts_with("Clicked button \"Count\" [e"), "{}", acted.sentence);
    let acted = tab
        .act(
            &Action::Click {
                reference: reference(&text, "button \"Count\""),
                double: false,
                button: Button::Right,
            },
            ACT,
        )
        .await
        .unwrap();
    assert_eq!(out().await, "right-clicked");
    assert!(acted.sentence.starts_with("Right-clicked button \"Count\" [e"), "{}", acted.sentence);
    tab.act(
        &Action::Click { reference: reference(&text, "\"Twice\""), double: true, button: Button::Left },
        ACT,
    )
    .await
    .unwrap();
    assert_eq!(out().await, "double");
    // Pointer drag (mousedown/mousemove/mouseup) and HTML5 drag-and-drop.
    let acted = tab
        .act(
            &Action::Drag {
                from: reference(&text, "\"Slide me\""),
                to: reference(&text, "\"Slide target\""),
            },
            ACT,
        )
        .await
        .unwrap();
    assert_eq!(out().await, "slid ok");
    assert!(acted.sentence.starts_with("Dragged "), "{}", acted.sentence);
    let acted = tab
        .act(
            &Action::Drag { from: reference(&text, "\"Drag me\""), to: reference(&text, "\"Drop zone\"") },
            ACT,
        )
        .await
        .unwrap();
    assert_eq!(out().await, "dropped card-42", "HTML5 drag-and-drop should fire drop event");
    assert!(acted.sentence.starts_with("Dragged "), "{}", acted.sentence);
    // Typing: replacing, adding to, emptying.
    let field = reference(&text, "textbox \"Field\"");
    tab.act(
        &Action::Type { reference: field.clone(), text: "new".into(), append: false, submit: false },
        ACT,
    )
    .await
    .unwrap();
    assert_eq!(eval(&tab, "field.value").await, "new");
    tab.act(
        &Action::Type { reference: field.clone(), text: " more".into(), append: true, submit: false },
        ACT,
    )
    .await
    .unwrap();
    assert_eq!(eval(&tab, "field.value").await, "new more");
    let area = reference(&text, "textbox \"Area\"");
    tab.act(
        &Action::Type {
            reference: area.clone(),
            text: "line one\nline two".into(),
            append: false,
            submit: false,
        },
        ACT,
    )
    .await
    .unwrap();
    assert_eq!(eval(&tab, "area.value").await, "line one\nline two");
    tab.act(&Action::Type { reference: area, text: String::new(), append: false, submit: false }, ACT)
        .await
        .unwrap();
    assert_eq!(eval(&tab, "area.value").await, "");
    // A chord on a field, and keys on what has the focus.
    tab.act(&Action::Press { keys: "Control+A".into(), reference: Some(field.clone()) }, ACT).await.unwrap();
    tab.act(&Action::Press { keys: "Backspace".into(), reference: None }, ACT).await.unwrap();
    assert_eq!(eval(&tab, "field.value").await, "");
    tab.act(&Action::Press { keys: "Shift+Tab".into(), reference: None }, ACT).await.unwrap();
    let keys = eval(&tab, "keys").await;
    assert!(keys.as_array().unwrap().iter().any(|key| key == "Control+a"), "{keys}");
    assert!(keys.as_array().unwrap().iter().any(|key| key == "Shift+Tab"), "{keys}");
    // Choosing: by the visible text, by value; several; what is not there.
    let one = reference(&text, "choice list \"One\"");
    tab.act(&Action::Choose { reference: one.clone(), choices: vec!["Large".into()] }, ACT).await.unwrap();
    assert_eq!(eval(&tab, "one.value").await, "l");
    tab.act(&Action::Choose { reference: one.clone(), choices: vec!["m".into()] }, ACT).await.unwrap();
    assert_eq!(eval(&tab, "one.value").await, "m");
    let why =
        refused(tab.act(&Action::Choose { reference: one.clone(), choices: vec!["Huge".into()] }, ACT).await);
    assert!(why.contains("has no option \"Huge\"; it has \"Small\", \"Medium\", \"Large\"."), "{why}");
    let why = refused(
        tab.act(&Action::Choose { reference: one, choices: vec!["Small".into(), "Large".into()] }, ACT).await,
    );
    assert!(why.ends_with("takes one option only."), "{why}");
    let many = reference(&text, "list box \"Many\"");
    tab.act(&Action::Choose { reference: many, choices: vec!["Red".into(), "Blue".into()] }, ACT)
        .await
        .unwrap();
    assert_eq!(eval(&tab, "[...many.selectedOptions].map(o => o.text)").await, json!(["Red", "Blue"]));
    eval(&tab, "window.changed = 0; one.addEventListener('change', () => changed++); 1").await;
    let one = reference(&snapshot(&tab).await, "choice list \"One\"");
    tab.act(&Action::Choose { reference: one, choices: vec!["Small".into()] }, ACT).await.unwrap();
    assert_eq!(eval(&tab, "changed").await, 1, "the page did not hear the change");
    // Checking.
    let agree = reference(&text, "checkbox \"Agree\"");
    tab.act(&Action::Check { reference: agree.clone(), checked: true }, ACT).await.unwrap();
    assert_eq!(eval(&tab, "agree.checked").await, true);
    let acted = tab.act(&Action::Check { reference: agree.clone(), checked: true }, ACT).await.unwrap();
    assert!(acted.sentence.contains("was checked already"), "{}", acted.sentence);
    tab.act(&Action::Check { reference: agree, checked: false }, ACT).await.unwrap();
    assert_eq!(eval(&tab, "agree.checked").await, false);
    // A checkbox the page hides behind its label: the label is clicked.
    tab.act(&Action::Check { reference: reference(&text, "checkbox \"Styled\""), checked: true }, ACT)
        .await
        .unwrap();
    assert_eq!(eval(&tab, "styled.checked").await, true);
    let second = reference(&text, "radio \"Second\"");
    tab.act(&Action::Check { reference: second.clone(), checked: true }, ACT).await.unwrap();
    assert_eq!(eval(&tab, "r2.checked").await, true);
    assert!(refused(tab.act(&Action::Check { reference: second, checked: false }, ACT).await)
        .contains("radio button"));
    // Hovering.
    tab.act(&Action::Hover { reference: reference(&text, "\"Hover me\"") }, ACT).await.unwrap();
    assert_eq!(out().await, "hovered");
    // Scrolling: the page by an amount, to the bottom and the top, a part
    // of its own, and a thing into view.
    let acted = tab.act(&Action::Scroll(Scroll::By { within: None, dx: 0.0, dy: 500.0 }), ACT).await.unwrap();
    assert_eq!(eval(&tab, "scrollY").await, 500);
    assert!(acted.sentence.contains("The page is scrolled 500 of"), "{}", acted.sentence);
    tab.act(&Action::Scroll(Scroll::Bottom { within: None }), ACT).await.unwrap();
    assert_eq!(eval(&tab, "scrollY + innerHeight >= document.documentElement.scrollHeight - 1").await, true);
    tab.act(&Action::Scroll(Scroll::Top { within: None }), ACT).await.unwrap();
    assert_eq!(eval(&tab, "scrollY").await, 0);
    let scroller = reference(&text, "\"Scroller\"");
    tab.act(&Action::Scroll(Scroll::By { within: Some(scroller.clone()), dx: 0.0, dy: 250.0 }), ACT)
        .await
        .unwrap();
    assert_eq!(eval(&tab, "scroller.scrollTop").await, 250);
    tab.act(&Action::Scroll(Scroll::Bottom { within: Some(scroller) }), ACT).await.unwrap();
    assert_eq!(eval(&tab, "scroller.scrollTop").await, 900);
    let hscroller = reference(&text, "\"Wide scroller\"");
    let acted = tab
        .act(&Action::Scroll(Scroll::By { within: Some(hscroller), dx: 200.0, dy: 0.0 }), ACT)
        .await
        .unwrap();
    assert_eq!(eval(&tab, "hscroller.scrollLeft").await, 200);
    assert!(acted.sentence.contains("200 pixels to the right"), "{}", acted.sentence);
    assert!(!acted.sentence.contains("does not scroll up or down"), "{}", acted.sentence);
    tab.act(&Action::Scroll(Scroll::IntoView(reference(&text, "button \"Far away\""))), ACT).await.unwrap();
    assert!(eval(&tab, "scrollY").await.as_f64().unwrap() > 2500.0);
    // A field with submit: Enter sends the form, and the tab goes on.
    let query = reference(&snapshot(&tab).await, "textbox \"Query\"");
    let acted = tab
        .act(&Action::Type { reference: query, text: "hello".into(), append: false, submit: true }, ACT)
        .await
        .unwrap();
    let went = acted.navigated.expect("the form was not sent");
    assert_eq!(
        (went.url.as_str(), &went.load),
        (server.url("/t2/done?q=hello").as_str(), &Navigated::Loaded)
    );
    assert!(acted.sentence.contains("and it loaded."), "{}", acted.sentence);
    assert_eq!(path_of(&tab).await, "/t2/done");
    compartment.dispose().await.unwrap();
}

pub async fn acting_refuses_what_cannot_be_done(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/t2/act"), LOAD).await.unwrap();
    let text = snapshot(&tab).await;
    let hidden = reference(&text, "button \"Hide me\"");
    let gone = reference(&text, "button \"Remove me\"");
    eval(&tab, "document.getElementById('hidden-later').style.display = 'none'; document.getElementById('gone-later').remove(); 1").await;
    assert_eq!(
        refused(tab.act(&click(&gone), ACT).await),
        "That reference is no longer on the page; take a new snapshot."
    );
    let why = refused(tab.act(&click(&hidden), ACT).await);
    assert_eq!(
        why,
        format!("button \"Hide me\" [{hidden}] is not shown on the page, so it cannot be acted on.")
    );
    let off = reference(&text, "button \"Off\"");
    assert_eq!(
        refused(tab.act(&click(&off), ACT).await),
        format!("button \"Off\" [{off}] is disabled, so it cannot be acted on.")
    );
    let under = reference(&text, "button \"Under\"");
    let why = refused(tab.act(&click(&under), ACT).await);
    assert_eq!(why, format!("button \"Under\" [{under}] is covered by div#cover (\"Cover\"), so a click would land on that instead."));
    assert!(refused(
        tab.act(
            &Action::Type {
                reference: reference(&text, "button \"Count\""),
                text: "x".into(),
                append: false,
                submit: false
            },
            ACT
        )
        .await
    )
    .ends_with("does not take text."));
    assert_eq!(
        refused(tab.act(&Action::Dialog { accept: true, text: None }, ACT).await),
        "The page shows no dialog."
    );
    assert_eq!(eval(&tab, "window.clicks || 0").await, 0, "a refused action clicked");
    compartment.dispose().await.unwrap();
}

pub async fn a_click_opens_a_tab_or_takes_the_tab_elsewhere(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/t2/act"), LOAD).await.unwrap();
    let text = snapshot(&tab).await;
    let acted = tab.act(&click(&reference(&text, "link \"New tab\"")), ACT).await.unwrap();
    assert_eq!(acted.opened.len(), 1, "{acted:?}");
    assert!(acted.navigated.is_none(), "{acted:?}");
    assert!(acted.sentence.contains("The page opened a new tab ("), "{}", acted.sentence);
    let opened = browser.tab(&acted.opened[0]).await.unwrap();
    common::until(LOAD, "the new tab's page", || {
        opened.info().is_some_and(|info| info.url.ends_with("/t2/done"))
    })
    .await;
    let acted = tab.act(&click(&reference(&text, "link \"Away\"")), ACT).await.unwrap();
    let went = acted.navigated.expect("the tab did not go");
    assert_eq!((went.url, went.load), (server.url("/t2/done"), Navigated::Loaded));
    assert_eq!(snapshot(&tab).await.lines().next().unwrap(), "Title: done");
    compartment.dispose().await.unwrap();
}

// ---- Dialogs ----

pub async fn dialogs_wait_for_their_answer(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/t2/dialogs"), LOAD).await.unwrap();
    let mut events = browser.tab_events();
    let text = snapshot(&tab).await;
    let result = || async { eval(&tab, "result.textContent").await };
    // An alert: told, said first, everything but answering it refused.
    let acted = tab.act(&click(&reference(&text, "button \"Alert\"")), ACT).await.unwrap();
    let dialog = acted.dialog.clone().expect("no dialog");
    assert_eq!((dialog.kind, dialog.message.as_str()), (DialogKind::Alert, "Hello there"));
    assert_eq!(tab.dialog(), Some(dialog.clone()));
    let deadline = Instant::now() + LOAD;
    loop {
        match tokio::time::timeout(deadline.saturating_duration_since(Instant::now()), events.recv()).await {
            Ok(Some(TabEvent::DialogOpened { tab: id, dialog: told })) if &id == tab.id() => {
                assert_eq!(told, dialog);
                break;
            }
            Ok(Some(_)) => {}
            other => panic!("the dialog was not told: {other:?}"),
        }
    }
    let shown = tab.snapshot(&SnapshotOptions::default()).await.unwrap();
    assert_eq!(shown.dialog, Some(dialog.clone()));
    let third = shown.text.lines().nth(2).unwrap();
    assert!(third.starts_with("The page shows an alert dialog: \"Hello there\"."), "{}", shown.text);
    let why = refused(tab.act(&click(&reference(&text, "button \"Confirm\"")), ACT).await);
    assert!(
        why.starts_with(
            "The page shows an alert dialog: \"Hello there\". The page waits until it is answered"
        ),
        "{why}"
    );
    assert!(why.contains("answer it with the dialog action"), "{why}");
    assert!(
        matches!(tab.evaluate("1", Duration::from_secs(2)).await, Err(Error::Refused(why)) if why.contains("Hello there"))
    );
    assert!(matches!(
        tab.screenshot(&common::scratch("browser-t2-dialog").join("x.png"), false).await,
        Err(Error::Refused(_))
    ));
    let waited = tab.wait_for(&WaitFor::Text("anything".into()), Duration::from_secs(5)).await.unwrap();
    assert!(matches!(waited.outcome, WaitOutcome::Dialog(_)), "{waited:?}");
    tab.act(&Action::Dialog { accept: true, text: None }, ACT).await.unwrap();
    assert_eq!(tab.dialog(), None);
    assert_eq!(result().await, "after alert");
    // A confirm, dismissed.
    let acted = tab.act(&click(&reference(&text, "button \"Confirm\"")), ACT).await.unwrap();
    assert_eq!(acted.dialog.as_ref().map(|dialog| dialog.kind), Some(DialogKind::Confirm));
    let acted = tab.act(&Action::Dialog { accept: false, text: None }, ACT).await.unwrap();
    assert!(acted.sentence.contains("dismissed it"), "{}", acted.sentence);
    assert_eq!(result().await, "confirm false");
    // A prompt, with what it suggests, answered with a text.
    let acted = tab.act(&click(&reference(&text, "button \"Prompt\"")), ACT).await.unwrap();
    let prompt = acted.dialog.expect("no prompt");
    assert_eq!((prompt.kind, prompt.default_text.as_str()), (DialogKind::Prompt, "Bob"));
    assert!(prompt.sentence().contains("It suggests the answer \"Bob\"."));
    tab.act(&Action::Dialog { accept: true, text: Some("Ann".into()) }, ACT).await.unwrap();
    assert_eq!(result().await, "prompt Ann");
    // "Leave this page?" is answered yes at once.
    tab.act(&click(&reference(&text, "button \"Guard\"")), ACT).await.unwrap();
    assert_eq!(result().await, "guarded");
    assert_eq!(tab.navigate(&server.url("/t2/done"), LOAD).await.unwrap(), Navigated::Loaded);
    assert_eq!(path_of(&tab).await, "/t2/done");
    assert_eq!(tab.dialog(), None);
    // A dialog goes with its page.
    tab.navigate(&server.url("/t2/dialogs"), LOAD).await.unwrap();
    let text = snapshot(&tab).await;
    tab.act(&click(&reference(&text, "button \"Alert\"")), ACT).await.unwrap();
    assert!(tab.dialog().is_some());
    assert_eq!(tab.navigate(&server.url("/t2/done"), LOAD).await.unwrap(), Navigated::Loaded);
    assert_eq!(tab.dialog(), None, "the dialog stayed after its page went");
    assert_eq!(snapshot(&tab).await.lines().next().unwrap(), "Title: done");
    compartment.dispose().await.unwrap();
}

// ---- Waiting ----

pub async fn waiting_ends_when_it_should(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment = browser.compartment(None).await.unwrap();
    // (Timed from before the page is opened: its timer begins as it loads.)
    let began = Instant::now();
    let (tab, _) = compartment.open(&server.url("/t2/later"), LOAD).await.unwrap();
    // Spaces in the page's text are one space.
    let waited = tab.wait_for(&WaitFor::Text("It has arrived".into()), LOAD).await.unwrap();
    assert_eq!(waited.outcome, WaitOutcome::Happened, "{waited:?}");
    assert!(began.elapsed() >= Duration::from_secs(1), "{waited:?}");
    assert!(waited.sentence.starts_with("The text is on the page (after "), "{}", waited.sentence);
    // (Timed from before the script that sets the timer: its answer may come
    // a while after the timer began, on a busy computer.)
    let removing = Instant::now();
    eval(&tab, "setTimeout(() => { document.title = 'gone'; p.remove() }, 800); 1").await;
    let waited = tab.wait_for(&WaitFor::TextGone("It has arrived".into()), LOAD).await.unwrap();
    assert_eq!(waited.outcome, WaitOutcome::Happened, "{waited:?}");
    assert!(removing.elapsed() >= Duration::from_millis(800), "{waited:?}");
    assert!(
        waited.took > Duration::ZERO && waited.sentence.contains("not on the page any more"),
        "{waited:?}"
    );
    assert_eq!(eval(&tab, "document.title").await, "gone");
    // Not happening: the limit, said.
    let waited = tab.wait_for(&WaitFor::Text("never there".into()), Duration::from_secs(1)).await.unwrap();
    assert_eq!(waited.outcome, WaitOutcome::TimedOut);
    assert!(waited.took >= Duration::from_secs(1) && waited.took < Duration::from_secs(3), "{waited:?}");
    assert_eq!(
        waited.sentence,
        format!(
            "Waited {:.1} seconds for the text \"never there\" to appear; it did not happen.",
            waited.took.as_secs_f64()
        )
    );
    // Settling waits for a request under way: the page begins one 300 ms
    // after it loads, answered `SLOW` after it reached the server; the page
    // has settled only `SETTLED_QUIET` after that answer, not sooner.
    // (The wait begins once the request has reached the server. Begun at
    // once, the wait may well say "settled" before the request begins: a
    // busy computer fires the page's timer late, and a page that has been
    // quiet for `SETTLED_QUIET` has settled as Octet means it, which cannot
    // know of a timer still to come. Seen on GitHub's Windows machine:
    // settled 0.47 s after the page loaded.)
    *SLOW_ASKED.lock().unwrap() = None;
    tab.navigate(&server.url("/t2/busy"), LOAD).await.unwrap();
    common::until(LOAD, "the page's late request", || SLOW_ASKED.lock().unwrap().is_some()).await;
    let waited = tab.wait_for(&WaitFor::Settled, LOAD).await.unwrap();
    let settled = Instant::now();
    assert_eq!(waited.outcome, WaitOutcome::Happened, "{waited:?}");
    let answered = SLOW_ASKED.lock().unwrap().expect("asked") + SLOW;
    assert!(
        settled >= answered + SETTLED_QUIET,
        "settled {:?} too soon: before the late request had ended and been quiet for {SETTLED_QUIET:?}; {waited:?}",
        (answered + SETTLED_QUIET).saturating_duration_since(settled)
    );
    // What the answer brought is on the page (a script of the page's puts
    // it there once the answer is in: on a busy computer, maybe a while
    // after it).
    let shown = Instant::now();
    while eval(&tab, "document.body.textContent.includes('slow answer')").await != true {
        assert!(shown.elapsed() < LOAD, "the late answer never reached the page");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // A dialog ends a wait at once.
    eval(&tab, "setTimeout(() => alert('wake up'), 300); 1").await;
    let waited = tab.wait_for(&WaitFor::Text("never there".into()), LOAD).await.unwrap();
    assert!(
        matches!(&waited.outcome, WaitOutcome::Dialog(dialog) if dialog.message == "wake up"),
        "{waited:?}"
    );
    assert!(waited.took < Duration::from_secs(3));
    tab.act(&Action::Dialog { accept: true, text: None }, ACT).await.unwrap();
    // So does the tab closing.
    let closing = tab.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(400)).await;
        closing.close().await.unwrap();
    });
    let waited = tab.wait_for(&WaitFor::Text("never there".into()), LOAD).await.unwrap();
    assert_eq!(waited.outcome, WaitOutcome::Closed, "{waited:?}");
    assert!(waited.took < Duration::from_secs(3), "{waited:?}");
    compartment.dispose().await.unwrap();
}

// ---- Scripts ----

pub async fn a_script_gives_back_its_value(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/t2/quiet"), LOAD).await.unwrap();
    let limit = Duration::from_secs(5);
    let text = |script: &'static str| {
        let tab = tab.clone();
        async move { tab.evaluate(script, limit).await.unwrap() }
    };
    assert_eq!(text("1 + 2").await.text, "3");
    assert_eq!(text("'a' + 'b'").await.text, "\"ab\"");
    assert_eq!(
        text("({ a: 1, b: [2, 'three'], c: null })").await.text,
        r#"{"a":1,"b":[2,"three"],"c":null}"#
    );
    assert_eq!(text("undefined").await.text, "undefined");
    assert_eq!(text("NaN").await.text, "NaN");
    assert_eq!(text("10n ** 20n").await.text, "100000000000000000000n");
    assert_eq!(text("new Promise(ok => setTimeout(() => ok('done'), 200))").await.text, "\"done\"");
    assert_eq!(text("await Promise.resolve(5)").await.text, "5");
    assert_eq!(text("document.querySelector('p')").await.text, "p");
    let thrown = text("(function where() { throw new Error('boom') })()").await;
    assert!(thrown.threw && thrown.text.starts_with("The script threw: Error: boom"), "{thrown:?}");
    assert!(thrown.text.contains("at where"), "{thrown:?}");
    let rejected = text("Promise.reject(new TypeError('no'))").await;
    assert!(rejected.threw && rejected.text.contains("TypeError: no"), "{rejected:?}");
    // (The short limits below are where being stopped is the point; every
    // script that must finish has the generous one above.)
    // An endless loop is stopped, and the page goes on: after its limit,
    // the while it takes to tell a busy page from a waiting one, and up to
    // 3 seconds for the page to answer again (with room for a busy computer).
    let began = Instant::now();
    let endless = tab.evaluate("while (true) {}", Duration::from_secs(1)).await.unwrap();
    assert!(endless.stopped, "{endless:?}");
    assert!(endless.text.contains("was stopped"), "{endless:?}");
    let most = Duration::from_secs(1) + octet_browser::BUSY_PROBE + Duration::from_secs(3 + 2);
    assert!(began.elapsed() < most, "{:?}", began.elapsed());
    assert_eq!(text("2 + 2").await.text, "4");
    // A promise that never settles is left waiting, and said so (never
    // said to have been stopped, also on a busy computer: nothing was
    // running); the page runs the next script as ever.
    let waiting = tab.evaluate("new Promise(() => {})", Duration::from_millis(500)).await.unwrap();
    assert!(waiting.stopped && waiting.text.contains("left waiting"), "{waiting:?}");
    assert_eq!(text("3 + 3").await.text, "6");
    // A script that runs past its limit but ends while the page is looked
    // at gives its value; it was not stopped.
    let slow = "(() => { const end = Date.now() + 800; while (Date.now() < end) {} return 'ended' })()";
    let slow = tab.evaluate(slow, Duration::from_millis(300)).await.unwrap();
    assert!(!slow.stopped && slow.text == "\"ended\"", "{slow:?}");
    // A long value is cut.
    let long = text("'x'.repeat(50000)").await;
    assert!(long.cut, "{}", long.text.len());
    assert!(
        long.text.contains(&format!("{EVALUATE_CHARS} of its 50002 characters are shown")),
        "{}",
        &long.text[long.text.len() - 200..]
    );
    compartment.dispose().await.unwrap();
}

// ---- The console ----

pub async fn the_console_keeps_what_the_page_said(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment = browser.compartment(None).await.unwrap();
    // (Not the first page of the tab: seen in a browser just started, the
    // first page of its first tab came without its first requests' events;
    // see the notes.)
    let (tab, _) = compartment.open(&server.url("/t2/quiet"), LOAD).await.unwrap();
    tab.navigate(&server.url("/t2/console"), LOAD).await.unwrap();
    common::until(LOAD, "the failed requests", || {
        tab.console(0, &[ConsoleKind::Request]).len() >= 2
            && tab.console(0, &[ConsoleKind::Exception]).len() >= 2
    })
    .await;
    let all = tab.console(0, &[]);
    let lines: Vec<String> = all.iter().map(|entry| entry.to_string()).collect();
    println!("console of /t2/console:\n{}", lines.join("\n"));
    let kinds: Vec<ConsoleKind> = all.iter().map(|entry| entry.kind).collect();
    let said: Vec<ConsoleKind> = kinds
        .iter()
        .copied()
        .filter(|kind| {
            matches!(
                kind,
                ConsoleKind::Log
                    | ConsoleKind::Info
                    | ConsoleKind::Warning
                    | ConsoleKind::Error
                    | ConsoleKind::Debug
            )
        })
        .take(5)
        .collect();
    assert_eq!(
        said,
        [ConsoleKind::Log, ConsoleKind::Info, ConsoleKind::Warning, ConsoleKind::Error, ConsoleKind::Debug]
    );
    assert!(all.windows(2).all(|pair| pair[0].number < pair[1].number));
    let all: Vec<_> = all.into_iter().skip_while(|entry| !entry.text.ends_with("/t2/console")).collect();
    assert_eq!(all[0].kind, ConsoleKind::Page, "{lines:?}");
    let find = |kind: ConsoleKind, words: &str| {
        all.iter().find(|entry| entry.kind == kind && entry.text.contains(words)).cloned()
    };
    assert!(
        find(ConsoleKind::Log, "one 2 {a: 1}").is_some() || find(ConsoleKind::Log, "one 2").is_some(),
        "{lines:?}"
    );
    let thrown = find(ConsoleKind::Exception, "thrown later").expect("the uncaught error");
    assert!(thrown.source.contains("/t2/console:"), "{thrown:?}");
    assert!(find(ConsoleKind::Exception, "refused promise").is_some(), "{lines:?}");
    let missing = find(ConsoleKind::Request, "/t2/missing.png").expect("the 404");
    assert!(missing.text.contains("GET ") && missing.text.contains("404 (Not Found)"), "{missing:?}");
    // (A request to a port that closes every connection unanswered: always
    // the same reason, whatever else runs on the computer.)
    let unanswered = find(ConsoleKind::Request, "/nothing").expect("the request closed unanswered");
    assert!(unanswered.text.starts_with("GET http://127.0.0.1:"), "{unanswered:?}");
    assert!(unanswered.text.ends_with("/nothing failed: net::ERR_EMPTY_RESPONSE."), "{unanswered:?}");
    assert!(unanswered.number > all[0].number, "{lines:?}");
    // What the gate stopped.
    let mut events = browser.tab_events();
    eval(&tab, &format!("location.href = '{}'; 1", server.other("/t2/gate-link"))).await;
    not_allowed(&mut events, &tab, LOAD).await;
    let stopped = tab.console(all.last().unwrap().number, &[ConsoleKind::Octet]);
    assert!(stopped.iter().any(|entry| entry.text.contains("is not allowed yet")), "{stopped:?}");
    // Repeats are one entry with a count.
    let before = tab.console(0, &[]).last().unwrap().number;
    eval(&tab, "for (let i = 0; i < 10; i++) console.log('again'); 1").await;
    common::until(LOAD, "the repeats", || tab.console(before, &[]).iter().any(|entry| entry.count == 10))
        .await;
    let after = tab.console(before, &[]);
    assert_eq!(after.len(), 1, "{after:?}");
    // A page that says much (but less than a flood): the last CONSOLE_KEPT
    // entries only, and reading never waits for the page.
    let before = tab.console(0, &[]).last().unwrap().number;
    eval(&tab, "for (let i = 0; i < 800; i++) console.log('line ' + i); 1").await;
    common::until(LOAD, "the 800 lines", || {
        tab.console(0, &[]).last().is_some_and(|entry| entry.text == "line 799")
    })
    .await;
    let reading = Instant::now();
    let kept = tab.console(0, &[]);
    assert!(reading.elapsed() < Duration::from_millis(200));
    assert_eq!(kept.len(), CONSOLE_KEPT);
    assert!(kept.windows(2).all(|pair| pair[0].number < pair[1].number));
    assert_eq!(kept.last().unwrap().number, before + 800);
    assert!(tab
        .console(0, &[ConsoleKind::Octet])
        .iter()
        .all(|entry| !entry.text.contains("stopped listening")));
    tab.clear_console();
    assert!(tab.console(0, &[]).is_empty());
    eval(&tab, "console.log('after clearing'); 1").await;
    common::until(LOAD, "a line after clearing", || !tab.console(0, &[]).is_empty()).await;
    assert!(tab.console(0, &[]).last().unwrap().number > kept.last().unwrap().number);
    compartment.dispose().await.unwrap();
}

/// Ends the flood of [`a_flooding_page_is_no_longer_listened_to`] when the
/// test ends, also by failing: the waves after it are not to run beside it.
struct EndFlood(Tab);

impl Drop for EndFlood {
    fn drop(&mut self) {
        let tab = self.0.clone();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                let _ = tab.call("Runtime.evaluate", json!({ "expression": "floodUntil = 0" })).await;
            });
        }
    }
}

/// A page that floods its console: Octet stops listening to it (an entry
/// says so), and another tab is not slowed while it goes on. (Run alone, in
/// the last wave: the flood slows the whole browser, see the notes. What it
/// has done is written to standard error as it goes, so a run cut off still
/// shows where it was.)
pub async fn a_flooding_page_is_no_longer_listened_to(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/t2/quiet"), LOAD).await.unwrap();
    eval(&tab, "console.log('before the flood'); 1").await;
    // (Heard among what the tab's console has, not only as its last entry:
    // the browser may add a line of its own after it, such as a request
    // answered 404. When it is not heard, what was heard is said.)
    let heard = tokio::time::timeout(LOAD, async {
        while !tab.console(0, &[]).iter().any(|entry| entry.text == "before the flood") {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        heard.is_ok(),
        "waited {LOAD:?} for a line before the flood; the console: {:?}",
        tab.console(0, &[])
    );
    // (Another site, in another compartment: a page of the same site may
    // share the flooding page's process, and its time, by the browser's
    // own choice.)
    let elsewhere = browser.compartment(None).await.unwrap();
    elsewhere.set_sites(Sites::Any);
    let (other, _) = elsewhere.open(&server.other("/t2/quiet"), LOAD).await.unwrap();
    let mut quiet_answers = Vec::new();
    for _ in 0..5 {
        let asked = Instant::now();
        assert_eq!(other.evaluate("6 * 7", LOAD).await.unwrap().text, "42");
        quiet_answers.push(asked.elapsed());
    }
    let before = tab.console(0, &[]).last().unwrap().number;
    let flooding = Instant::now();
    let progress = |step: &str| eprintln!("flood: {} ms, {step}", flooding.elapsed().as_millis());
    // It logs a few thousand lines at a time, for 10 s at most whatever the
    // test does (a longer flood once starved the tests after it on a
    // computer with two processors), or until the test ends it sooner: at
    // its end, or when it fails half way (`EndFlood`). Between them the page
    // goes on (its timers, its answers), and says whether it still floods.
    // (A loop that never lets the page go on is not reached this way: see
    // the notes.)
    eval(
        &tab,
        "window.flooded = 0; window.flooding = true; window.floodUntil = performance.now() + 10000; \
         (function burst() { for (let i = 0; i < 2000; i++) console.log('flood ' + i); flooded += 2000; \
         if (performance.now() < floodUntil) setTimeout(burst, 0); else flooding = false })(); 1",
    )
    .await;
    progress("the flood began");
    let _end = EndFlood(tab.clone());
    let noticed = tokio::time::timeout(LOAD, async {
        while !tab
            .console(before, &[ConsoleKind::Octet])
            .iter()
            .any(|entry| entry.text.contains("stopped listening"))
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    if noticed.is_err() {
        let heard = tab.console(before, &[]);
        let said = eval(&tab, "flooded").await;
        panic!(
            "the flood was not noticed: {} entries after #{before}, the last {:?}; the page said {said} lines",
            heard.len(),
            heard.last()
        );
    }
    let noticed = flooding.elapsed();
    progress("Octet noticed it");
    // While the page goes on logging, the other tab answers (asked until 3 s
    // after the flood began, and at least once), on every computer within
    // `ANSWER` each time, and the browser goes on.
    const ANSWER: Duration = Duration::from_secs(30);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut flood_answers = Vec::new();
    while flooding.elapsed() < Duration::from_millis(3000) || flood_answers.is_empty() {
        let asked = Instant::now();
        let answer = other.evaluate("6 * 7", ANSWER).await;
        assert_eq!(
            answer.as_ref().map(|answer| answer.text.as_str()),
            Ok("42"),
            "the other tab, asked {:?} after the flood began, answered in {:?} before that",
            asked - flooding,
            flood_answers
        );
        assert!(!browser.has_stopped(), "the browser stopped while a page flooded its console");
        flood_answers.push(asked.elapsed());
        progress(&format!("the other tab answered in {} ms", asked.elapsed().as_millis()));
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // It still logs: its own count goes on (looked at until it has grown),
    // if the flood still runs when the test gets there.
    let counted_at = |answer: Value| (answer[0].as_u64().unwrap(), answer[1].as_bool().unwrap());
    let (count, still) = counted_at(eval(&tab, "[flooded, flooding]").await);
    let counted = flooding.elapsed();
    progress(&format!("its count read: {count}, flooding still: {still}"));
    let timings = format!(
        "noticed {noticed:?} after the flood began, counted after {counted:?}, the other tab's answers {flood_answers:?}"
    );
    let later = if still {
        let grown = tokio::time::timeout(LOAD, async {
            loop {
                let (later, _) = counted_at(eval(&tab, "[flooded, flooding]").await);
                if later > count {
                    return later;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
        let Ok(later) = grown else {
            let running = eval(&tab, "flooding").await;
            panic!(
                "the page's count stayed at {count} (flooding still by its own word: {running}); {timings}"
            );
        };
        progress(&format!("its count grew to {later}"));
        assert!(count > 10_000, "{count} then {later}; {timings}");
        later
    } else {
        println!(
            "note: the flood was over when its count was read ({count} lines), so it was not looked at further; {timings}"
        );
        count
    };
    eval(&tab, "floodUntil = 0; 1").await;
    let slowest = flood_answers.iter().max().copied().unwrap();
    let mut sorted = flood_answers.clone();
    sorted.sort();
    let (processors, small) = common::processors();
    println!(
        "console: a flood was noticed {noticed:?} after it began; while it went on another tab answered {} times, in {:?} at the middle and {slowest:?} at most (before the flood at most in {:?}); its own count was read {counted:?} after it began; {processors} processors{}",
        flood_answers.len(),
        sorted[sorted.len() / 2],
        quiet_answers.iter().max().unwrap(),
        if small { " (a small computer: the times are only printed)" } else { "" },
    );
    // The browser's own work for every line the page logs, which Octet does not
    // stop (see the notes), takes the processors from the other tab: how long
    // its answers take depends on how many there are, and on what the browser
    // did before. Measured on the PC Octet is developed on (12 processors), the
    // slowest answer: 0.18 to 0.49 s with the test in the first wave, 1.45 to
    // 2.06 s in the last (where it is now), and a few milliseconds without a
    // flood. Held to two of its processors, before the console events of a deaf
    // tab were let go unread (`cdp`): 0.8 to 11.9 s, and in 3 runs of 20 no
    // answer within 10 s; after, 0.7 to 3.9 s, and every run answered. So
    // everywhere the answers must come (within `ANSWER`, above); where there are
    // processors to spare, within `TIGHT` as well, which catches a tab that
    // hardly answers any more, not the browser's pace late in the file; below
    // that the times are only printed (`common::processors`: Windows counts
    // all of the computer's processors here, also for a program held to
    // fewer, so such a run says so itself). GitHub's Windows machine (two
    // processors) once answered only after 15.4 s, asked 0.5 s after the
    // flood was noticed: after the page's ten seconds of flooding were over.
    const TIGHT: Duration = Duration::from_secs(5);
    if !small {
        assert!(slowest < TIGHT, "{timings}");
    }
    let flooded = tab.console(before, &[]);
    let said = flooded.iter().filter(|entry| entry.kind == ConsoleKind::Log).count();
    let notes: Vec<_> = flooded.iter().filter(|entry| entry.kind == ConsoleKind::Octet).collect();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(
        notes[0].text,
        format!(
            "This page wrote more than {CONSOLE_FLOOD} lines to its console in a second; Octet stopped listening to its console until the next page loads."
        )
    );
    // Only what came before the flood was noticed: the numbers stop there,
    // at most `CONSOLE_FLOOD` lines after the last before it, and then the
    // entry that says so. (The page says its first 2,000 lines within a few
    // milliseconds, and Octet counts a second by when the page said its
    // lines. Counted by when Octet read them, a two-processor computer that
    // reads fewer than a thousand a second kept them on and on: on GitHub's
    // Windows machine the entry came only as number 2,076; here once 1,745
    // lines were kept.)
    assert!(
        flooded.last().unwrap().number <= before + u64::from(CONSOLE_FLOOD) + 1,
        "{} lines kept after #{before}: {:?}",
        flooded.len(),
        flooded.last()
    );
    println!("console: {said} of the flood's lines kept, then nothing more, of {later} it said");
    // The page is still used as before, without its console: scripts,
    // promises, Octet's own world (snapshot, wait).
    assert_eq!(tab.evaluate("1 + 1", LOAD).await.unwrap().text, "2");
    assert_eq!(tab.evaluate("new Promise(ok => setTimeout(() => ok(3), 50))", LOAD).await.unwrap().text, "3");
    eval(&tab, "document.body.append('still here'); 1").await;
    assert!(tab.snapshot(&SnapshotOptions::default()).await.unwrap().text.contains("still here"));
    let waited = tab.wait_for(&WaitFor::Text("still here".into()), LOAD).await.unwrap();
    assert_eq!(waited.outcome, WaitOutcome::Happened);
    // Not heard on this page any more.
    let deaf = tab.console(0, &[]).last().unwrap().number;
    eval(&tab, "console.log('not heard'); 1").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(tab.console(0, &[]).last().unwrap().number, deaf);
    // A new page is a line of its own, and is heard again.
    tab.navigate(&server.url("/t2/quiet"), LOAD).await.unwrap();
    let page = tab.console(0, &[ConsoleKind::Page]);
    assert!(page.last().unwrap().text.ends_with("/t2/quiet"), "{page:?}");
    eval(&tab, "console.log('heard again'); 1").await;
    common::until(LOAD, "the console heard again", || {
        tab.console(0, &[]).last().is_some_and(|entry| entry.text == "heard again")
    })
    .await;
    progress("heard again after the next page");
    elsewhere.dispose().await.unwrap();
    compartment.dispose().await.unwrap();
}

// ---- Pictures ----

pub async fn a_picture_is_saved_where_it_is_asked(browser: Arc<Browser>, server: Arc<Server>) {
    let folder = common::scratch("browser-t2-pictures");
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/t2/tall"), LOAD).await.unwrap();
    // While a stream of the tab runs.
    let mut stream = tab.stream(Size { width: 640, height: 640 }).await.unwrap();
    let mut first = stream.next().await.unwrap();
    while !first.sharp {
        stream.ack();
        first = stream.next().await.unwrap();
    }
    stream.ack();
    let view = folder.join("view.png");
    let pictured = tab.screenshot(&view, false).await.unwrap();
    assert_eq!(pictured.size, Size { width: 1280, height: 800 });
    let bytes = std::fs::read(&view).unwrap();
    assert_eq!(octet_browser::png_size(&bytes), Some(pictured.size));
    let whole = folder.join("deeper").join("whole.png");
    // The page is as it was after: its size, its scroll bar, where it is.
    let shape = "[innerWidth, innerHeight, document.documentElement.clientWidth, scrollY]";
    let before = eval(&tab, shape).await;
    // The browser's frames from here on, when they reached this program,
    // to be said should the stream hand one out.
    let mut raw = tab.events();
    let pictures_began = Instant::now();
    let pictured = tab.screenshot(&whole, true).await.unwrap();
    let pictures_ended = Instant::now();
    let pictures_ended_clock = std::time::SystemTime::now();
    // The browser's frames since the picture began: their size and when
    // they were drawn (by the browser's clock, ms after the picture ended).
    let frames_since = |raw: &mut tokio::sync::mpsc::UnboundedReceiver<octet_browser::Event>| {
        let mut frames = Vec::new();
        while let Ok(event) = raw.try_recv() {
            if event.method == "Page.screencastFrame" {
                let meta = &event.params["metadata"];
                let drawn = meta["timestamp"].as_f64().unwrap_or(0.0) * 1000.0;
                let ended = pictures_ended_clock.duration_since(std::time::UNIX_EPOCH).unwrap();
                frames.push(format!(
                    "{}x{} drawn at {:+.0} ms",
                    meta["deviceWidth"],
                    meta["deviceHeight"],
                    drawn - ended.as_secs_f64() * 1000.0
                ));
            }
        }
        frames
    };
    assert_eq!(eval(&tab, shape).await, before);
    assert_eq!((pictured.size.height, pictured.cut_from), (3000, None), "{pictured:?}");
    assert!(pictured.size.width >= 1200, "{pictured:?}");
    assert_eq!(octet_browser::png_size(&std::fs::read(&whole).unwrap()), Some(pictured.size));
    // The stream hands out nothing for the pictures: the page did not change.
    // Also when its watcher asks a while later (the browser's drawings of
    // the picture are then long waiting to be read), and however late the
    // browser draws the page again (seen on GitHub's Linux computer: at
    // +1410 and +1777 ms, the second handed out as a change when only a
    // time decided): a redraw showing the page as it was is no change, and
    // one showing what was not seen is looked at, whose still is the same.
    tokio::time::sleep(Duration::from_millis(600)).await;
    match tokio::time::timeout(Duration::from_millis(1500), stream.next()).await {
        Err(_) => println!(
            "picture: the whole-page picture took {:?}; the browser's frames since it began {:?}; {} looks, {} \
             dropped; nothing handed out",
            pictures_ended - pictures_began,
            frames_since(&mut raw),
            stream.looks(),
            stream.dropped()
        ),
        Ok(frame) => {
            let frame = frame.unwrap();
            let frames = frames_since(&mut raw);
            assert!(
                frame.sharp && frame.jpeg_base64 == first.jpeg_base64,
                "the pictures disturbed the stream: sharp {} size {:?} first {:?}; the whole-page picture took \
                 {:?}, handed out {:?} after it; the browser's frames since it began {frames:?}; {} looks, {} dropped",
                frame.sharp,
                frame.size,
                first.size,
                pictures_ended - pictures_began,
                pictures_ended.elapsed(),
                stream.looks(),
                stream.dropped()
            );
            println!("picture: the same still again; the browser's frames since it began {frames:?}");
        }
    }
    stream.stop().await.unwrap();
    // A very long page: its top, and the answer says so.
    tab.navigate(&server.url("/t2/very-tall"), LOAD).await.unwrap();
    let cut = tab.screenshot(&folder.join("cut.png"), true).await.unwrap();
    assert_eq!((cut.size.height, cut.cut_from), (WHOLE_PAGE_MOST, Some(20_000)));
    compartment.dispose().await.unwrap();
    common::remove(&folder);
}

pub async fn a_picture_given_up_half_way_leaves_the_tab_as_it_was(
    browser: Arc<Browser>,
    server: Arc<Server>,
) {
    let folder = common::scratch("browser-t2-given-up");
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/t2/tall"), LOAD).await.unwrap();
    let mut stream = tab.stream(Size { width: 640, height: 640 }).await.unwrap();
    let mut first = stream.next().await.unwrap();
    while !first.sharp {
        stream.ack();
        first = stream.next().await.unwrap();
    }
    stream.ack();
    let shape = "[innerWidth, innerHeight, document.documentElement.clientWidth, scrollY]";
    let before = eval(&tab, shape).await;
    assert_eq!(before[1], 800, "{before}");
    // Whole-page pictures whose caller stops waiting: at once (before the
    // browser answers anything), and at moments during the picture.
    let mut sized_back = Instant::now();
    for after in [0, 2, 5, 10, 20, 40, 80] {
        let path = folder.join(format!("given-up-{after}.png"));
        let given_up = tokio::time::timeout(Duration::from_millis(after), tab.screenshot(&path, true)).await;
        if given_up.is_ok() {
            // Done before the time was up: nothing was given up.
            continue;
        }
        // The page has its own size again: at once, or (given up while the
        // browser was drawing the picture) once the browser has answered.
        let given_back = Instant::now();
        let mut now = eval(&tab, shape).await;
        while now != before && given_back.elapsed() < LOAD {
            tokio::time::sleep(Duration::from_millis(20)).await;
            now = eval(&tab, shape).await;
        }
        assert_eq!(now, before, "given up after {after} ms");
        println!("picture given up after {after} ms: its own size again in {:?}", given_back.elapsed());
        sized_back = Instant::now();
    }
    // What the page draws a while later is a change again, handed out as
    // the stream's frames (not dropped as a picture's echo; a dropped one
    // would bring a sharp still instead).
    tokio::time::sleep(octet_browser::ECHO + Duration::from_millis(150)).await;
    // Past the time a whole-page picture's late echo may take, too (within
    // it, a frame showing what was not seen before may be a redraw half
    // done, and is looked at: a change then comes as the look's still, by
    // design). Before the looks below: a stream not read meanwhile looks at
    // once when read.
    let echo_over = sized_back + octet_browser::PICTURE_ECHO_MOST;
    tokio::time::sleep(echo_over.saturating_duration_since(Instant::now())).await;
    // (What the pictures made the stream send first is taken away, until
    // the stream has stopped looking: a frame that comes within ECHO of a
    // look of its own is that look's echo, and the next look would bring
    // the change as a still.)
    loop {
        let looks = stream.looks();
        match tokio::time::timeout(Duration::from_secs(1), stream.next()).await {
            Ok(frame) => {
                frame.unwrap();
                stream.ack();
            }
            Err(_) if stream.looks() == looks => break,
            Err(_) => {}
        }
    }
    tokio::time::sleep(octet_browser::ECHO + Duration::from_millis(150)).await;
    let mut raw = tab.events();
    let looks = stream.looks();
    let changed = Instant::now();
    let changed_clock = std::time::SystemTime::now();
    eval(&tab, "document.querySelector('div').style.background = 'yellow'; 1").await;
    // The change comes, as the browser's frame or (should a look of the
    // stream's come first, or the frame be taken for an echo) as a still.
    let frame = tokio::time::timeout(Duration::from_secs(5), stream.next()).await.unwrap().unwrap();
    let after = changed.elapsed();
    stream.ack();
    assert_ne!(frame.jpeg_base64, first.jpeg_base64, "the change did not come");
    let mut frames = Vec::new();
    while let Ok(event) = raw.try_recv() {
        if event.method == "Page.screencastFrame" {
            let drawn = event.params["metadata"]["timestamp"].as_f64().unwrap_or(0.0);
            let at = changed_clock.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
            frames.push(format!("drawn at {:+.0} ms", (drawn - at) * 1000.0));
        }
    }
    let how = format!(
        "a change after given-up pictures came {} after {after:?} ({} looks meanwhile; the browser's frames since \
         the change: {frames:?})",
        if frame.sharp { "as a still" } else { "as the browser's frame" },
        stream.looks() - looks
    );
    println!("picture: {how}");
    // Where there are processors to spare, past the picture's time, as the
    // browser's frame. (On two processors the browser's frames take up to
    // a second and more to come, and the stream's next look may bring the
    // change first, as a still: measured, not asserted.)
    let (_, small) = common::processors();
    if !small {
        assert!(!frame.sharp, "{how}");
    }
    stream.stop().await.unwrap();
    compartment.dispose().await.unwrap();
    common::remove(&folder);
}

pub async fn a_second_picture_is_refused_while_the_first_is_taken(
    browser: Arc<Browser>,
    server: Arc<Server>,
) {
    let folder = common::scratch("browser-t2-second-picture");
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/t2/tall"), LOAD).await.unwrap();
    let refusal = "A picture of this page is still being taken. Try again in a moment.";
    let whole =
        |pictured: &octet_browser::Pictured| pictured.size.height == 3000 && pictured.cut_from.is_none();
    let (mut refused, mut pictured) = (0, 0);
    for after in [1, 2, 3, 5, 8, 12, 20, 30] {
        let first = folder.join(format!("first-{after}.png"));
        let second = folder.join(format!("second-{after}.png"));
        let given_up = tokio::time::timeout(Duration::from_millis(after), tab.screenshot(&first, true)).await;
        // Asked again at once: refused, or (the first was done or never
        // began) a picture of the whole page, never one of the view.
        match tab.screenshot(&second, true).await {
            Err(Error::Refused(text)) => {
                assert_eq!(text, refusal);
                refused += 1;
            }
            Ok(answer) => {
                assert!(whole(&answer), "given up after {after} ms ({:?}): {answer:?}", given_up.is_ok());
                pictured += 1;
            }
            Err(other) => panic!("given up after {after} ms: {other}"),
        }
        // Once the first is answered, a picture works and is of the whole
        // page.
        let asked = Instant::now();
        loop {
            match tab.screenshot(&second, true).await {
                Ok(answer) => {
                    assert!(whole(&answer), "{answer:?}");
                    break;
                }
                Err(Error::Refused(text)) if text == refusal && asked.elapsed() < LOAD => {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                Err(other) => panic!("after giving up after {after} ms: {other}"),
            }
        }
    }
    println!(
        "pictures: a second picture asked at once was refused {refused} times and taken {pictured} times"
    );
    assert!(refused > 0, "never refused: the first was always done in time");
    compartment.dispose().await.unwrap();
    common::remove(&folder);
}

// ---- The stream: a page's last change ----

/// Read `stream`, acknowledging at once, until it hands out nothing for
/// `quiet` (at most for `most`). Each wait is given up after `give_up` (when
/// given) and asked again. The last sharp still handed out, and how many
/// pictures came.
async fn watch_until_quiet(
    stream: &mut octet_browser::Stream,
    quiet: Duration,
    most: Duration,
    give_up: Option<Duration>,
) -> (Option<String>, usize) {
    let began = Instant::now();
    let mut handed = Instant::now();
    let (mut sharp, mut came) = (None, 0);
    while handed.elapsed() < quiet && began.elapsed() < most {
        let left = quiet.saturating_sub(handed.elapsed());
        let wait = give_up.map_or(left, |give_up| give_up.min(left));
        if let Ok(frame) = tokio::time::timeout(wait, stream.next()).await {
            let frame = frame.unwrap();
            stream.ack();
            came += 1;
            handed = Instant::now();
            if frame.sharp {
                sharp = Some(frame.jpeg_base64);
            }
        }
    }
    (sharp, came)
}

const RED: &str = "#d00000";
const GREEN: &str = "#00a000";
const BLUE: &str = "#0000c0";
/// Nothing handed out for this long: the page is at rest for the stream.
const QUIET: Duration = Duration::from_millis(1500);

/// A tab of `/t2/block`, and the sharp still of each colour (each the first
/// still of a stream begun when the page showed it).
async fn block_and_stills(
    browser: &Browser,
    server: &Server,
) -> (Compartment, Tab, Vec<(&'static str, String)>) {
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/t2/block"), LOAD).await.unwrap();
    let mut stills = Vec::new();
    for colour in [GREEN, BLUE, RED] {
        let (stream, still) = resting_on(&tab, colour).await;
        stream.stop().await.unwrap();
        stills.push((colour, still));
    }
    assert!(stills[0].1 != stills[1].1 && stills[1].1 != stills[2].1 && stills[0].1 != stills[2].1);
    (compartment, tab, stills)
}

/// The block painted `colour`, a new stream of it, read until it rests:
/// the stream, and its last still.
async fn resting_on(tab: &Tab, colour: &str) -> (octet_browser::Stream, String) {
    eval(tab, &format!("paint('{colour}'); 1")).await;
    let mut stream = tab.stream(Size { width: 640, height: 640 }).await.unwrap();
    let (sharp, _) = watch_until_quiet(&mut stream, QUIET, Duration::from_secs(20), None).await;
    (stream, sharp.expect("a still once the page rested"))
}

/// A stream of the red page at rest (its still and second look taken),
/// then green, then after `delay` blue, then rest: the last still the
/// stream hands out must be the blue one. The delays at which it was not.
async fn last_change_by_delay(
    tab: &Tab,
    stills: &[(&'static str, String)],
    delays: impl IntoIterator<Item = u64>,
    give_up: Option<Duration>,
) -> Vec<(u64, &'static str)> {
    let of = |still: &Option<String>| {
        stills
            .iter()
            .find(|(_, known)| Some(known) == still.as_ref())
            .map_or("none of the three", |(colour, _)| *colour)
    };
    let mut lost = Vec::new();
    for delay in delays {
        let (mut stream, red) = resting_on(tab, RED).await;
        assert_eq!(of(&Some(red)), RED);
        eval(tab, &format!("paint('{GREEN}'); setTimeout(() => paint('{BLUE}'), {delay}); 1")).await;
        let most = Duration::from_millis(delay) + Duration::from_secs(12);
        let blue = &stills.iter().find(|(colour, _)| *colour == BLUE).unwrap().1;
        let (sharp, came, slowly) = watch_for(&mut stream, blue, most, give_up).await;
        let shown = of(&sharp);
        let how = if slowly { " (by a slow look)" } else { "" };
        println!("stream: blue {delay} ms after green, {came} pictures, the last still {shown}{how}");
        if shown != BLUE {
            lost.push((delay, shown));
        }
        stream.stop().await.unwrap();
    }
    lost
}

/// Nothing handed out for this long, while the page's last change has not
/// come: then it never comes. A slow look ([`octet_browser::LOOK_EVERY`])
/// brings it within that, always.
const UNTIL_A_SLOW_LOOK: Duration = Duration::from_secs(octet_browser::LOOK_EVERY.as_secs() + 1);

/// [`watch_until_quiet`] for a page whose last change should show `last`:
/// quiet means [`QUIET`] once that still has come, [`UNTIL_A_SLOW_LOOK`]
/// before. Whether it came after a wait of more than 2 seconds (a slow look
/// brought it) is the third.
async fn watch_for(
    stream: &mut octet_browser::Stream,
    last: &str,
    most: Duration,
    give_up: Option<Duration>,
) -> (Option<String>, usize, bool) {
    let began = Instant::now();
    let mut handed = Instant::now();
    let (mut sharp, mut came, mut slowly) = (None::<String>, 0, false);
    loop {
        let quiet = if sharp.as_deref() == Some(last) { QUIET } else { UNTIL_A_SLOW_LOOK };
        if handed.elapsed() >= quiet || began.elapsed() >= most {
            break;
        }
        let left = quiet.saturating_sub(handed.elapsed());
        let wait = give_up.map_or(left, |give_up| give_up.min(left));
        if let Ok(frame) = tokio::time::timeout(wait, stream.next()).await {
            let frame = frame.unwrap();
            stream.ack();
            came += 1;
            if frame.sharp {
                if frame.jpeg_base64 == last && sharp.as_deref() != Some(last) {
                    slowly = handed.elapsed() > Duration::from_secs(2);
                }
                sharp = Some(frame.jpeg_base64);
            }
            handed = Instant::now();
        }
    }
    (sharp, came, slowly)
}

/// The delays from 400 ms to 1,100 ms in steps of 50, in three parts run
/// side by side (`part` 0, 1 or 2).
fn delays(part: u64) -> impl Iterator<Item = u64> {
    (0..15).filter(move |at| at % 3 == part).map(|at| 400 + 50 * at)
}

async fn a_stream_hands_out_the_last_change(browser: Arc<Browser>, server: Arc<Server>, part: u64) {
    let (compartment, tab, stills) = block_and_stills(&browser, &server).await;
    let lost = last_change_by_delay(&tab, &stills, delays(part), None).await;
    assert!(lost.is_empty(), "the last change was not handed out: {lost:?}");
    compartment.dispose().await.unwrap();
}

pub async fn a_stream_hands_out_the_last_change_1(browser: Arc<Browser>, server: Arc<Server>) {
    a_stream_hands_out_the_last_change(browser, server, 0).await;
}

pub async fn a_stream_hands_out_the_last_change_2(browser: Arc<Browser>, server: Arc<Server>) {
    a_stream_hands_out_the_last_change(browser, server, 1).await;
}

pub async fn a_stream_hands_out_the_last_change_3(browser: Arc<Browser>, server: Arc<Server>) {
    a_stream_hands_out_the_last_change(browser, server, 2).await;
}

pub async fn a_stream_given_up_every_40_ms_hands_out_the_last_change(
    browser: Arc<Browser>,
    server: Arc<Server>,
) {
    let (compartment, tab, stills) = block_and_stills(&browser, &server).await;
    let give_up = Some(Duration::from_millis(40));
    let lost = last_change_by_delay(&tab, &stills, [500, 650, 750, 850, 1000], give_up).await;
    assert!(lost.is_empty(), "the last change was not handed out: {lost:?}");
    compartment.dispose().await.unwrap();
}

/// After the still of a page at rest, at most this many more looks: the
/// stream's bound on looks in a row that show nothing new.
const RESTING_LOOKS_MOST: u64 = octet_browser::FRUITLESS_LOOKS_MOST as u64;

/// How long a resting page is followed at the slow pace.
const RESTING_FOLLOWED: Duration = Duration::from_secs(10);

/// A new stream of the block painted `colour`, read until its still.
async fn until_its_still(tab: &Tab, colour: &str) -> octet_browser::Stream {
    eval(tab, &format!("paint('{colour}'); 1")).await;
    let mut stream = tab.stream(Size { width: 640, height: 640 }).await.unwrap();
    loop {
        let frame = tokio::time::timeout(LOAD, stream.next()).await.unwrap().unwrap();
        stream.ack();
        if frame.sharp {
            return stream;
        }
    }
}

pub async fn a_stream_of_a_resting_page_looks_only_slowly(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/t2/block"), LOAD).await.unwrap();
    let mut stream = until_its_still(&tab, GREEN).await;
    let (looks, dropped) = (stream.looks(), stream.dropped());
    // Nothing is handed out, and the quick looks end (the first slow look
    // is `LOOK_EVERY` after the last of them, later than this).
    assert!(tokio::time::timeout(Duration::from_secs(2), stream.next()).await.is_err());
    let (quick_looks, quick_dropped) = (stream.looks(), stream.dropped());
    assert!(quick_looks - looks <= RESTING_LOOKS_MOST, "{} looks", quick_looks - looks);
    // Then, followed for 10 seconds: nothing handed out, and one look
    // every `LOOK_EVERY`, no more (their echoes start no quick looks).
    let followed = Instant::now();
    let handed = tokio::time::timeout(RESTING_FOLLOWED, stream.next()).await;
    assert!(handed.is_err(), "a picture of a resting page was handed out after {:?}", followed.elapsed());
    let slow_looks = stream.looks() - quick_looks;
    let all_looks = stream.looks() - looks;
    let every = octet_browser::LOOK_EVERY.as_millis() as u64;
    let span = RESTING_FOLLOWED.as_millis() as u64;
    let (least, most) = (span / every, span.div_ceil(every));
    println!(
        "stream: a resting page, after its still: {} quick looks, {} frames dropped; then in {RESTING_FOLLOWED:?} \
         {slow_looks} looks, {} frames dropped, nothing handed out",
        quick_looks - looks,
        quick_dropped - dropped,
        stream.dropped() - quick_dropped
    );
    // While followed, at least one look every `LOOK_EVERY`. Over the whole
    // time since the still, at most the quick looks after it and one look
    // every `LOOK_EVERY` while followed (none comes sooner than `LOOK_EVERY`
    // after the still): a quick look that a busy computer took only after
    // the wait above is still one of the quick looks, not one more slow one.
    assert!(slow_looks >= least, "{slow_looks} looks in {RESTING_FOLLOWED:?}, fewer than {least}");
    assert!(
        all_looks <= RESTING_LOOKS_MOST + most,
        "{all_looks} looks since the still ({} in the {:?} after it, then {slow_looks} in {RESTING_FOLLOWED:?}), \
         more than {RESTING_LOOKS_MOST} quick looks and {most} slow ones",
        quick_looks - looks,
        Duration::from_secs(2)
    );
    stream.stop().await.unwrap();
    compartment.dispose().await.unwrap();
}

/// A page at rest for this long (past the quick looks and a slow one) that
/// then changes once.
const RESTING_THEN_CHANGES: Duration = Duration::from_secs(5);

pub async fn a_resting_page_that_changes_is_handed_out_by_the_browsers_frame(
    browser: Arc<Browser>,
    server: Arc<Server>,
) {
    let compartment = browser.compartment(None).await.unwrap();
    let (tab, _) = compartment.open(&server.url("/t2/block"), LOAD).await.unwrap();
    let mut stream = until_its_still(&tab, RED).await;
    let mut still_at = Instant::now();
    let mut took = Vec::new();
    let (_, small) = common::processors();
    // `RESTING_THEN_CHANGES` after the still: the quick looks are over, a
    // slow look is `LOOK_EVERY` after the last of them; the change comes
    // between two slow looks, clear of them (`CLEAR_OF_LOOKS`), as the
    // browser's own frame.
    for colour in [GREEN, BLUE] {
        // The browser's frames, when drawn and when they reached this
        // program (ms after the change), to be said should the change come
        // late or as a still.
        let arrivals = Arc::new(std::sync::Mutex::new(Vec::<(Instant, f64)>::new()));
        let collect = {
            let arrivals = arrivals.clone();
            let mut raw = tab.events();
            tokio::spawn(async move {
                while let Some(event) = raw.recv().await {
                    if event.method == "Page.screencastFrame" {
                        let drawn = event.params["metadata"]["timestamp"].as_f64().unwrap_or(0.0);
                        arrivals.lock().unwrap().push((Instant::now(), drawn));
                    }
                }
            })
        };
        let looked_at = resting_until(&mut stream, still_at, RESTING_THEN_CHANGES).await;
        let looks = stream.looks();
        let dropped = stream.dropped();
        let changed_clock = std::time::SystemTime::now();
        let changed = Instant::now();
        eval(&tab, &format!("paint('{colour}'); 1")).await;
        // Everywhere the change reaches the watcher (at the latest with the
        // next slow look, `LOOK_EVERY`); where there are processors to
        // spare, as the browser's own frame within 500 ms. (Held to two
        // processors, the browser's frames take up to a second and more from
        // drawn to here: the slow look's echo, drawn 0.77 s before the
        // change, came 3 ms after it. What the page draws while a frame is on
        // its way is never sent, so the next slow look brought the change, as
        // a still, 2.3 s after it: in every run, for one of the two colours.)
        let frame = tokio::time::timeout(Duration::from_secs(5), stream.next()).await.unwrap().unwrap();
        let after = changed.elapsed();
        stream.ack();
        collect.abort();
        let epoch =
            |at: std::time::SystemTime| at.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
        let frames: Vec<String> = arrivals
            .lock()
            .unwrap()
            .iter()
            .map(|(came, drawn)| {
                let came = came.saturating_duration_since(changed).as_millis() as f64
                    - changed.saturating_duration_since(*came).as_millis() as f64;
                format!("drawn {:+.0} came {came:+.0}", (drawn - epoch(changed_clock)) * 1000.0)
            })
            .collect();
        let why = format!(
            "{colour}: the change came {} after {after:?} ({} looks and {} frames dropped meanwhile; the browser's \
             frames, ms after the change: {frames:?}; looks at {looked_at:?} ms after the still)",
            if frame.sharp { "as a still" } else { "as a frame" },
            stream.looks() - looks,
            stream.dropped() - dropped
        );
        if small {
            if frame.sharp || after >= Duration::from_millis(500) {
                println!("note: a small computer: {why}");
            }
        } else {
            assert!(!frame.sharp, "{why}");
            assert!(after < Duration::from_millis(500), "{colour}: {after:?}");
        }
        took.push((after, looked_at));
        still_at = if frame.sharp {
            // (The browser's late frame of the change may still come, and
            // its still after it: read until the stream is quiet.)
            watch_until_quiet(&mut stream, QUIET, LOAD, None).await;
            Instant::now()
        } else {
            until_sharp(&mut stream).await
        };
    }
    println!(
        "stream: a change {RESTING_THEN_CHANGES:?} after the still of a resting page: its frame handed out after \
         (time, the looks before in ms after the still) {took:?}"
    );
    // Once more, just after a slow look, when its echo may hide the change:
    // it comes all the same, soon after, as a still.
    // (A look begun more than 2 s after the still: the quick looks end
    // about a second after it.)
    let mut looks = stream.looks();
    loop {
        let handed = tokio::time::timeout(Duration::from_millis(10), stream.next()).await;
        assert!(handed.is_err(), "a picture at rest");
        assert!(still_at.elapsed() < Duration::from_secs(10), "no slow look");
        if stream.looks() != looks {
            if still_at.elapsed() > Duration::from_secs(2) {
                break;
            }
            looks = stream.looks();
        }
    }
    let slow_look = still_at.elapsed();
    let changed = Instant::now();
    eval(&tab, &format!("paint('{RED}'); 1")).await;
    let frame = tokio::time::timeout(Duration::from_secs(2), stream.next()).await.unwrap().unwrap();
    stream.ack();
    println!(
        "stream: a change just after a slow look ({slow_look:?} after the still): handed out after {:?}, {}",
        changed.elapsed(),
        if frame.sharp { "as a still" } else { "as the browser's frame" }
    );
    stream.stop().await.unwrap();
    compartment.dispose().await.unwrap();
}

/// How long after a look began a change is clear of it and its echo. A
/// change drawn as the echo of a look comes is taken for the echo, and the
/// quick look after a slow one asks for no more: the change then comes
/// with the next slow look, as a still (the stream's own limit, see its
/// notes). Seen with all twelve processors: a slow look 4.3 s after the
/// still, its quick look at 4.7 s, and the change at 5 s came 4 ms after
/// that look's echo, and as a still 2.9 s later.
const CLEAR_OF_LOOKS: Duration = Duration::from_secs(1);

/// Read `stream` while its page rests, until `until` after `from` (its
/// still) and [`CLEAR_OF_LOOKS`] after the last look began: nothing may be
/// handed out. When it looked (ms after `from`).
async fn resting_until(stream: &mut octet_browser::Stream, from: Instant, until: Duration) -> Vec<u128> {
    let mut seen = stream.looks();
    let mut looked_at: Vec<u128> = Vec::new();
    let clear = CLEAR_OF_LOOKS.as_millis();
    while from.elapsed() < until
        || looked_at.last().is_some_and(|&at| from.elapsed().as_millis() < at + clear)
    {
        let left = match until.saturating_sub(from.elapsed()) {
            Duration::ZERO => Duration::from_millis(20),
            left => left.min(Duration::from_millis(20)),
        };
        let handed = tokio::time::timeout(left, stream.next()).await;
        assert!(handed.is_err(), "a picture of a resting page, {:?} after its still", from.elapsed());
        if stream.looks() != seen {
            seen = stream.looks();
            looked_at.push(from.elapsed().as_millis());
        }
    }
    looked_at
}

/// Read `stream`, acknowledging at once, until a sharp still: when it came.
async fn until_sharp(stream: &mut octet_browser::Stream) -> Instant {
    loop {
        let frame = tokio::time::timeout(LOAD, stream.next()).await.unwrap().unwrap();
        stream.ack();
        if frame.sharp {
            return Instant::now();
        }
    }
}

// ---- Downloads ----

pub async fn downloads_are_listed_as_they_come_in(browser: Arc<Browser>, server: Arc<Server>) {
    let folder = common::scratch("browser-t2-downloads");
    let compartment = browser.compartment(Some(&folder)).await.unwrap();
    let mut events = browser.tab_events();
    let (tab, _) = compartment.open(&server.url("/t2/downloads"), LOAD).await.unwrap();
    eval(&tab, "document.getElementById('get').click()").await;
    common::until(LOAD, "the download to come in", || {
        compartment
            .downloads()
            .iter()
            .any(|download| download.state == DownloadState::ComingIn && download.received > 0)
    })
    .await;
    let coming = compartment.downloads().into_iter().next().unwrap();
    assert_eq!(coming.suggested_name, "octet-t2-big.bin");
    assert_eq!(coming.tab.as_ref(), Some(tab.id()));
    assert!(coming.received < 400_000, "{coming:?}");
    assert_eq!(coming.total, Some(400_000));
    common::until(Duration::from_secs(20), "the download to finish", || {
        compartment.downloads().iter().any(|download| download.state == DownloadState::Finished)
    })
    .await;
    let done = compartment.downloads().into_iter().next().unwrap();
    assert_eq!(done.received, 400_000);
    let path = done.path.clone().expect("no path");
    assert_eq!(std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0), 400_000, "{path:?}");
    let mut told = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let TabEvent::Download(download) = event {
            if download.tab.as_ref() == Some(tab.id()) {
                told.push(download.state);
            }
        }
    }
    assert_eq!(told, [DownloadState::ComingIn, DownloadState::Finished]);
    compartment.dispose().await.unwrap();

    // Without a folder: refused, and said so.
    let without = browser.compartment(None).await.unwrap();
    let mut events = browser.tab_events();
    let (tab, _) = without.open(&server.url("/t2/downloads"), LOAD).await.unwrap();
    eval(&tab, "document.getElementById('get').click()").await;
    let deadline = Instant::now() + LOAD;
    loop {
        match tokio::time::timeout(deadline.saturating_duration_since(Instant::now()), events.recv()).await {
            Ok(Some(TabEvent::Download(download))) if download.tab.as_ref() == Some(tab.id()) => {
                assert_eq!(download.state, DownloadState::Refused);
                break;
            }
            Ok(Some(_)) => {}
            other => panic!("the refused download was not told: {other:?}"),
        }
    }
    assert_eq!(without.downloads()[0].state, DownloadState::Refused);
    let said = tab.console(0, &[ConsoleKind::Octet]);
    assert!(said.iter().any(|entry| entry.text.contains("takes no downloads")), "{said:?}");
    without.dispose().await.unwrap();
    common::remove(&folder);
}

// ---- A phone's layout ----

pub async fn a_phone_layout_honours_the_viewport_tag(browser: Arc<Browser>, server: Arc<Server>) {
    let compartment: Compartment = browser.compartment(None).await.unwrap();
    let (narrow, _) = compartment.open(&server.url("/t2/narrow"), LOAD).await.unwrap();
    let (wide, _) = compartment.open(&server.url("/t2/wide"), LOAD).await.unwrap();
    let touch = eval(&wide, "[navigator.maxTouchPoints, 'ontouchstart' in window]").await;
    let phone = View { width: 390, height: 844, dark: false, mobile: true, zoom: 100 };
    compartment.set_view(phone).await.unwrap();
    narrow.reload(LOAD).await.unwrap();
    wide.reload(LOAD).await.unwrap();
    assert_eq!(eval(&narrow, "innerWidth").await, 390);
    assert_eq!(eval(&wide, "innerWidth").await, 980, "a page without the tag is laid out wide");
    assert_eq!(
        eval(&wide, "[navigator.maxTouchPoints, 'ontouchstart' in window]").await,
        touch,
        "touch is pretended"
    );
    // A tab opened later is a phone too.
    let (later, _) = compartment.open(&server.url("/t2/wide"), LOAD).await.unwrap();
    assert_eq!(eval(&later, "innerWidth").await, 980);
    compartment.set_view(View { mobile: false, ..phone }).await.unwrap();
    wide.reload(LOAD).await.unwrap();
    assert_eq!(eval(&wide, "innerWidth").await, 390);
    compartment.dispose().await.unwrap();
}
