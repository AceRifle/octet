//! A thread's browser: the engine's part, with a helper of the test's own
//! (`OCTET_BROWSER_NO_START`: the engine waits for one instead of starting
//! the real one). What a window asks is relayed and answered, what is asked
//! before the helper is there waits for it, pictures go only to the windows
//! that follow a tab, one at a time.

mod common;

use std::time::Duration;

use common::browser::{PretendHelper, Window};
use common::*;
use octet_core::proto::{
    BrowserAnswer, BrowserCall, BrowserGo, BrowserHolder, BrowserLoad, BrowserMessage, BrowserOp,
    BrowserState, BrowserTab, BrowserWho, Notification, Request,
};
use octet_engine::BrowserAddress;

const ENV: &[(&str, &str)] = &[("OCTET_BROWSER_NO_START", "1"), ("OCTET_BROWSER_START_SECS", "3")];

async fn start(name: &str) -> Harness {
    let h = Harness::start_with(name, ENV).await;
    h.account("claude", "main").await;
    h
}

fn tab(id: &str, url: &str) -> BrowserTab {
    BrowserTab {
        id: id.into(),
        url: url.into(),
        title: "A page".into(),
        opener: None,
        crashed: false,
        loading: false,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_window_waits_for_the_helper_and_is_answered() {
    let mut h = start("browser-relay").await;
    assert!(h.client.can("browser"), "the engine does not say it has a browser");
    let thread = h.thread().await;
    // Nothing open yet: the AI has it, at the usual size.
    let (tabs, current, state) = h.client.browser_tabs(&thread).await.unwrap();
    assert!(tabs.is_empty() && current.is_none());
    assert_eq!(state, BrowserState::new(&thread));
    assert_eq!((state.width, state.height, state.control), (1280, 800, BrowserHolder::Ai));

    // Opened before the helper is there: the engine waits for it.
    let paths = h.paths.clone();
    let helper = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let mut helper = PretendHelper::connect(&paths).await;
        let command = helper.command().await;
        let BrowserOp::Call {
            thread: asked,
            who: BrowserWho::Person { .. },
            call: BrowserCall::Open { address },
        } = command.op
        else {
            panic!("the helper was asked something else: {:?}", command.op)
        };
        assert_eq!(asked, thread);
        // A port is a page of this computer.
        assert_eq!(address, "http://localhost:5173/");
        let opened = tab("t1", &address);
        helper
            .send(&BrowserMessage::Tabs { thread: thread.clone(), tabs: vec![opened.clone()], current: None })
            .await;
        let mut state = BrowserState::new(&thread);
        state.control = BrowserHolder::Person;
        state.said = Some("You opened this page, so you have the browser now.".into());
        helper.send(&BrowserMessage::State(state)).await;
        helper.answer(command.id, Ok(BrowserAnswer::Opened { tab: opened, load: BrowserLoad::Loaded })).await;
        helper
    };
    let (opened, mut helper) =
        tokio::join!(h.client.browser_open(&thread, BrowserAddress::Port(5173)), helper);
    let (opened, load) = opened.unwrap();
    assert_eq!((opened.id.as_str(), load), ("t1", BrowserLoad::Loaded));
    // The windows were told, and listing needs no helper.
    let told = h.notice(|notice| matches!(notice, Notification::BrowserState(_))).await;
    let Notification::BrowserState(state) = told else { unreachable!() };
    assert_eq!(state.control, BrowserHolder::Person);
    let (tabs, _, state) = h.client.browser_tabs(&thread).await.unwrap();
    assert_eq!(tabs.len(), 1);
    assert_eq!(state.control, BrowserHolder::Person);

    // What the helper refuses reaches the window as its sentence.
    let control = async {
        let command = helper.command().await;
        assert!(
            matches!(command.op, BrowserOp::Call { call: BrowserCall::Input { .. }, .. }),
            "{:?}",
            command.op
        );
        helper.answer(command.id, Err("Take over first.")).await;
    };
    let text = octet_core::proto::BrowserInput::Text { text: "typed".into() };
    let (refused, ()) = tokio::join!(h.client.browser_input(&thread, "t1", text), control);
    assert_eq!(refused.unwrap_err().to_string(), "Take over first.");

    // A helper that goes before it answers: the window is told, and the
    // tabs it held are gone.
    let gone = async {
        let command = helper.command().await;
        assert!(matches!(command.op, BrowserOp::Call { call: BrowserCall::Control { take: true }, .. }));
        drop(helper);
    };
    let (refused, ()) = tokio::join!(h.client.browser_control(&thread, true), gone);
    assert_eq!(
        refused.unwrap_err().to_string(),
        "The browser's helper stopped before it answered. Try again."
    );
    let (tabs, _, _) = h.client.browser_tabs(&thread).await.unwrap();
    assert!(tabs.is_empty());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_helper_that_never_comes_and_a_second_one_are_said() {
    let h = start("browser-never").await;
    let thread = h.thread().await;
    let refused = h.client.browser_open(&thread, BrowserAddress::Address("http://localhost:1/")).await;
    assert_eq!(
        refused.unwrap_err().to_string(),
        "The browser's helper did not start. Details are in the logs folder."
    );
    // No address at all.
    let none = h.client.request(octet_core::proto::Request::BrowserOpen {
        thread: thread.clone(),
        address: None,
        port: None,
    });
    assert_eq!(none.await.unwrap_err().to_string(), "No address was given.");
    // An archived thread has no browser.
    let archived = h.thread().await;
    h.client.archive(&archived, true).await.unwrap();
    let refused = h.client.browser_control(&archived, true).await.unwrap_err().to_string();
    assert_eq!(refused, "This thread is archived. Take it out of the archive to use its browser.");

    // One helper per home: a second one is told to leave at once.
    let mut first = PretendHelper::connect(&h.paths).await;
    let mut second = PretendHelper::connect(&h.paths).await;
    let told = second.command().await;
    assert_eq!((told.id, matches!(told.op, BrowserOp::Quit {})), (0, true));
    // The first one is still the helper.
    let asking = async {
        let command = first.command().await;
        assert!(matches!(command.op, BrowserOp::Call { call: BrowserCall::Close { .. }, .. }));
        first.answer(command.id, Ok(BrowserAnswer::Done {})).await;
        first
    };
    let (closed, first) = tokio::join!(h.client.browser_close(&thread, "t1"), asking);
    closed.unwrap();
    drop(first);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pictures_go_to_the_windows_that_follow_one_at_a_time() {
    let mut h = start("browser-follow").await;
    let thread = h.thread().await;
    let other = h.thread().await;
    let mut helper = PretendHelper::connect(&h.paths).await;
    for of in [&thread, &other] {
        helper
            .send(&BrowserMessage::Tabs {
                thread: of.clone(),
                tabs: vec![tab("t1", "http://x.test/")],
                current: None,
            })
            .await;
    }
    // (The engine has taken the tabs once it lists them.)
    loop {
        if !h.client.browser_tabs(&thread).await.unwrap().0.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // A tab that is not there cannot be followed.
    assert_eq!(
        h.client.browser_attach(&thread, "t7", 400, 300).await.unwrap_err().to_string(),
        "That tab is closed."
    );
    // A second window, which follows but is slow to take pictures in.
    let mut slow = Window::open(&h.paths).await;
    h.client.browser_attach(&thread, "t1", 400, 300).await.unwrap();
    let follow = Request::BrowserAttach { thread: thread.clone(), tab: "t1".into(), width: 900, height: 200 };
    slow.ask(follow).await.unwrap();
    // Pictures as large as the largest follower needs, each way.
    let asked = helper.command_where(|op| matches!(op, BrowserOp::Stream { width: 900, .. })).await;
    let BrowserOp::Stream { height, .. } = asked.op else { unreachable!() };
    assert_eq!(height, 300);
    let frame = |seq: u64| BrowserMessage::Frame {
        thread: thread.clone(),
        tab: "t1".into(),
        seq,
        width: 900,
        height: 300,
        sharp: seq == 3,
        jpeg: format!("picture-{seq}"),
    };
    let picture = |notice: &Notification| matches!(notice, Notification::BrowserFrame { .. });
    for seq in 1..=3 {
        helper.send(&frame(seq)).await;
        let Notification::BrowserFrame { thread: of, seq: got, jpeg, sharp, .. } = h.notice(picture).await
        else {
            unreachable!()
        };
        assert_eq!(
            (of.as_str(), got, jpeg.as_str(), sharp),
            (thread.as_str(), seq, format!("picture-{seq}").as_str(), seq == 3)
        );
        h.client.browser_ack(&thread, "t1", seq).await.unwrap();
        // The helper makes the next once the quickest has the newest.
        let acked = helper.command_where(|op| matches!(op, BrowserOp::StreamAck { .. })).await;
        assert!(matches!(acked.op, BrowserOp::StreamAck { seq: got, .. } if got == seq));
    }
    // The slow window got the first and nothing since; once it is ready it
    // gets the newest, never a pile of old ones.
    let slow_seqs: Vec<u64> = slow
        .notices_for(Duration::from_millis(300))
        .await
        .into_iter()
        .filter_map(|notice| match notice {
            Notification::BrowserFrame { seq, .. } => Some(seq),
            _ => None,
        })
        .collect();
    assert_eq!(slow_seqs, [1]);
    slow.ask(Request::BrowserAck { thread: thread.clone(), tab: "t1".into(), seq: 1 }).await.unwrap();
    let Notification::BrowserFrame { seq: newest, .. } = slow.notice(picture).await else { unreachable!() };
    assert_eq!(newest, 3);
    // Nobody follows the other thread's tab: it was sent no picture.
    let quiet = h.notices_for(Duration::from_millis(300)).await;
    assert!(!quiet
        .iter()
        .any(|notice| matches!(notice, Notification::BrowserFrame { thread: of, .. } if *of == other)));
    // The slow window goes: smaller pictures. The last one stops following:
    // none.
    drop(slow);
    let smaller = helper
        .command_where(|op| matches!(op, BrowserOp::Stream { .. } | BrowserOp::StreamStop { .. }))
        .await;
    assert!(matches!(smaller.op, BrowserOp::Stream { width: 400, height: 300, .. }), "{:?}", smaller.op);
    h.client.browser_detach(&thread, "t1").await.unwrap();
    helper.command_where(|op| matches!(op, BrowserOp::StreamStop { .. })).await;

    // Archiving a thread closes its browser.
    h.client.archive(&thread, true).await.unwrap();
    let gone = helper.command_where(|op| matches!(op, BrowserOp::ThreadGone { .. })).await;
    assert!(matches!(gone.op, BrowserOp::ThreadGone { thread: ref of, deleted: false } if *of == thread));
    let told = h
        .notice(|notice| matches!(notice, Notification::BrowserTabs { thread: of, .. } if *of == thread))
        .await;
    assert!(matches!(told, Notification::BrowserTabs { tabs, .. } if tabs.is_empty()));
    // What the helper still says of it is not taken, and it is told again.
    helper
        .send(&BrowserMessage::Tabs {
            thread: thread.clone(),
            tabs: vec![tab("t1", "http://x.test/")],
            current: None,
        })
        .await;
    let again = helper.command_where(|op| matches!(op, BrowserOp::ThreadGone { .. })).await;
    assert!(matches!(again.op, BrowserOp::ThreadGone { deleted: false, .. }));
    assert!(h.client.browser_tabs(&thread).await.unwrap().0.is_empty());
    drop(helper);
    h.finish().await;
}

/// The window's next call, as the helper is asked it (a person's, for `t1`
/// of `thread`).
async fn asked(helper: &mut PretendHelper, thread: &str) -> (u64, BrowserCall) {
    let command = helper.command_where(|op| matches!(op, BrowserOp::Call { .. })).await;
    let BrowserOp::Call { thread: of, who: BrowserWho::Person { .. }, call } = command.op else {
        panic!("the helper was asked something else: {:?}", command.op)
    };
    assert_eq!(of, thread);
    (command.id, call)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_browsers_more_is_relayed_and_answered() {
    let mut h = start("browser-more").await;
    assert!(h.client.can("browser_more"), "the engine does not say it has the browser's more");
    let thread = h.thread().await;
    let mut helper = PretendHelper::connect(&h.paths).await;
    helper
        .send(&BrowserMessage::Tabs {
            thread: thread.clone(),
            tabs: vec![tab("t1", "http://x.test/")],
            current: None,
        })
        .await;

    // A hard reload: as a reload, answered when the page has loaded.
    let side = async {
        let (id, call) = asked(&mut helper, &thread).await;
        assert!(
            matches!(&call, BrowserCall::Go { tab: Some(t), go: BrowserGo::HardReload {} } if t == "t1"),
            "{call:?}"
        );
        helper.answer(id, Ok(BrowserAnswer::Went { load: BrowserLoad::Loaded })).await;
    };
    let (done, ()) = tokio::join!(h.client.browser_go(&thread, "t1", BrowserGo::HardReload {}), side);
    done.unwrap();

    // Stopping: answered with the tab as it then is.
    let side = async {
        let (id, call) = asked(&mut helper, &thread).await;
        assert!(matches!(&call, BrowserCall::Go { go: BrowserGo::Stop {}, .. }), "{call:?}");
        helper.answer(id, Ok(BrowserAnswer::Tab { tab: tab("t1", "http://x.test/slow") })).await;
    };
    let (stopped, ()) = tokio::join!(h.client.browser_stop(&thread, "t1"), side);
    let stopped = stopped.unwrap();
    assert_eq!(
        (stopped.id.as_str(), stopped.url.as_str(), stopped.loading),
        ("t1", "http://x.test/slow", false)
    );

    // A zoom: the nearest of the levels is asked for; the state the helper
    // then tells is the windows', with its zoom.
    let side = async {
        let (id, call) = asked(&mut helper, &thread).await;
        assert!(
            matches!(
                call,
                BrowserCall::Set { width: None, height: None, dark: None, mobile: None, zoom: Some(150) }
            ),
            "{call:?}"
        );
        helper.answer(id, Ok(BrowserAnswer::Done {})).await;
        let mut state = BrowserState::new(&thread);
        state.control = BrowserHolder::Person;
        state.zoom = 150;
        helper.send(&BrowserMessage::State(state)).await;
    };
    let (done, ()) = tokio::join!(h.client.browser_zoom(&thread, 140), side);
    done.unwrap();
    let told =
        h.notice(|notice| matches!(notice, Notification::BrowserState(state) if state.zoom == 150)).await;
    let Notification::BrowserState(state) = told else { unreachable!() };
    assert_eq!(state.control, BrowserHolder::Person);
    let (_, _, state) = h.client.browser_tabs(&thread).await.unwrap();
    assert_eq!(state.zoom, 150);

    // Finding: what is asked, and how many places with which one marked.
    let side = async {
        let (id, call) = asked(&mut helper, &thread).await;
        let BrowserCall::Find { tab: Some(t), text, forward, fresh } = call else { panic!("{call:?}") };
        assert_eq!((t.as_str(), text.as_str(), forward, fresh), ("t1", "apple", false, true));
        helper.answer(id, Ok(BrowserAnswer::Found { matches: 4, current: 4 })).await;
    };
    let (found, ()) = tokio::join!(h.client.browser_find(&thread, "t1", "apple", false, true), side);
    assert_eq!(found.unwrap(), (4, 4));
    // What the helper refuses is said as its sentence.
    let side = async {
        let (id, call) = asked(&mut helper, &thread).await;
        assert!(matches!(call, BrowserCall::Find { .. }), "{call:?}");
        helper.answer(id, Err("Take over first.")).await;
    };
    let (refused, ()) = tokio::join!(h.client.browser_find(&thread, "t1", "apple", true, false), side);
    assert_eq!(refused.unwrap_err().to_string(), "Take over first.");
    let side = async {
        let (id, call) = asked(&mut helper, &thread).await;
        assert!(matches!(&call, BrowserCall::FindStop { tab: Some(t) } if t == "t1"), "{call:?}");
        helper.answer(id, Ok(BrowserAnswer::Done {})).await;
    };
    let (done, ()) = tokio::join!(h.client.browser_find_stop(&thread, "t1"), side);
    done.unwrap();

    // A picture: the PNG as the helper gave it.
    let side = async {
        let (id, call) = asked(&mut helper, &thread).await;
        assert!(matches!(&call, BrowserCall::Shot { tab: Some(t) } if t == "t1"), "{call:?}");
        helper.answer(id, Ok(BrowserAnswer::Shot { png: "iVBORw0KGgo=".into() })).await;
    };
    let (png, ()) = tokio::join!(h.client.browser_shot(&thread, "t1"), side);
    assert_eq!(png.unwrap(), "iVBORw0KGgo=");

    // On the wire, as another device sends them (forward and fresh left out).
    let mut window = Window::open(&h.paths).await;
    let side = async {
        let (id, call) = asked(&mut helper, &thread).await;
        let BrowserCall::Find { forward, fresh, .. } = call else { panic!("{call:?}") };
        assert_eq!((forward, fresh), (true, false));
        helper.answer(id, Ok(BrowserAnswer::Found { matches: 0, current: 0 })).await;
    };
    let request: Request = serde_json::from_str(&format!(
        r#"{{"browser_find":{{"thread":"{thread}","tab":"t1","text":"pear"}}}}"#
    ))
    .unwrap();
    let (answer, ()) = tokio::join!(window.ask(request), side);
    let answer = serde_json::to_value(answer.unwrap()).unwrap();
    assert_eq!(answer, serde_json::json!({ "browser_found": { "matches": 0, "current": 0 } }));
    drop(window);
    drop(helper);
    h.finish().await;
}
