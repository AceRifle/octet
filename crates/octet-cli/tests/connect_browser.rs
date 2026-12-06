//! A thread's browser through Octet Connect, as a terminal is: a device that
//! may act follows a tab and gets its pictures, and takes it over; a device
//! that may only look can follow and cannot take over. The browser's helper
//! is the test's own (`OCTET_BROWSER_NO_START`).

mod common;

use common::browser::PretendHelper;
use common::connect::*;
use common::*;
use octet_connect::{Channel, Session};
use octet_core::paths::Paths;
use octet_core::proto::{
    BrowserAnswer, BrowserCall, BrowserMessage, BrowserOp, BrowserTab, BrowserWho, EngineFrame, Notification,
    Request, Response, UiFrame,
};

const ENV: &[(&str, &str)] = &[("OCTET_BROWSER_NO_START", "1")];

/// A window on another device, through a channel.
struct Far {
    channel: Channel,
    next_id: u64,
    told: Vec<Notification>,
}

impl Far {
    async fn open(session: &Session, machine: &str) -> Far {
        session.up().await.expect("the session did not come up");
        let channel = session.open(machine).await.expect("the machine was not opened");
        Far { channel, next_id: 100, told: Vec::new() }
    }

    async fn frame(&mut self) -> EngineFrame {
        loop {
            let text = tokio::time::timeout(PATIENCE, self.channel.next())
                .await
                .expect("nothing came through the channel")
                .unwrap_or_else(|| panic!("the channel closed: {:?}", self.channel.why()));
            if let Ok(frame) = serde_json::from_str(&text) {
                return frame;
            }
        }
    }

    async fn ask(&mut self, req: Request) -> Result<Response, String> {
        self.next_id += 1;
        let id = self.next_id;
        self.channel.send(&UiFrame { id, req, request_id: None }).expect("the channel is closed");
        loop {
            match self.frame().await {
                EngineFrame::Response { id: answered, ok, err } if answered == id => {
                    return match (ok, err) {
                        (Some(response), _) => Ok(response),
                        (None, err) => Err(err.unwrap_or_default()),
                    }
                }
                EngineFrame::Response { .. } => {}
                EngineFrame::Notify(notification) => self.told.push(notification),
            }
        }
    }

    /// The first picture that comes (or came).
    async fn picture(&mut self) -> (String, u64) {
        let is_picture = |notice: &Notification| matches!(notice, Notification::BrowserFrame { .. });
        let notice = match self.told.iter().position(is_picture) {
            Some(at) => self.told.remove(at),
            None => loop {
                if let EngineFrame::Notify(notice) = self.frame().await {
                    if is_picture(&notice) {
                        break notice;
                    }
                }
            },
        };
        let Notification::BrowserFrame { jpeg, seq, .. } = notice else { unreachable!() };
        (jpeg, seq)
    }
}

fn follow(thread: &str) -> Request {
    Request::BrowserAttach { thread: thread.to_string(), tab: "t1".into(), width: 390, height: 700 }
}

fn frame(thread: &str, seq: u64) -> BrowserMessage {
    BrowserMessage::Frame {
        thread: thread.to_string(),
        tab: "t1".into(),
        seq,
        width: 390,
        height: 244,
        sharp: true,
        jpeg: format!("picture-{seq}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_threads_browser_is_followed_from_another_device() {
    common::setup(ENV);
    let two = Two::start("connect-browser").await;
    let s = &two.s;
    s.account("claude", "main").await;
    let thread = s.thread().await;
    let mut helper = PretendHelper::connect(&s.paths).await;
    let tab = BrowserTab {
        id: "t1".into(),
        url: "http://localhost:5173/".into(),
        title: "The app".into(),
        opener: None,
        crashed: false,
        loading: false,
    };
    helper
        .send(&BrowserMessage::Tabs { thread: thread.clone(), tabs: vec![tab], current: Some("t1".into()) })
        .await;

    // The PC, which may do everything.
    let session = window(&two.p.paths);
    let mut far = Far::open(&session, &two.server).await;
    soon("the tab to be listed", || {
        let ask = s.client.browser_tabs(&thread);
        async move { ask.await.is_ok_and(|(tabs, _, _)| tabs.len() == 1) }
    })
    .await;
    let Ok(Response::BrowserTabs { tabs, current, .. }) =
        far.ask(Request::BrowserTabs { thread: thread.clone() }).await
    else {
        panic!("no tabs")
    };
    assert_eq!((tabs.len(), current.as_deref()), (1, Some("t1")));
    // Following: the helper is asked for pictures, and the device gets them.
    assert!(matches!(far.ask(follow(&thread)).await, Ok(Response::BrowserTab { .. })));
    helper.command_where(|op| matches!(op, BrowserOp::Stream { width: 390, height: 700, .. })).await;
    helper.send(&frame(&thread, 1)).await;
    assert_eq!(far.picture().await, ("picture-1".to_string(), 1));
    // Taking over goes to the helper, as this device's window.
    let take = Request::BrowserControl { thread: thread.clone(), take: true };
    let answering = async {
        let command = helper
            .command_where(|op| matches!(op, BrowserOp::Call { call: BrowserCall::Control { .. }, .. }))
            .await;
        let BrowserOp::Call { who, .. } = &command.op else { unreachable!() };
        assert!(matches!(who, BrowserWho::Person { .. }), "{who:?}");
        helper.answer(command.id, Ok(BrowserAnswer::Done {})).await;
    };
    let (taken, ()) = tokio::join!(far.ask(take), answering);
    assert!(matches!(taken, Ok(Response::Ok)), "{taken:?}");
    // The AI's browser tools are this computer's own business: no other
    // device asks for them, not even one that may do everything.
    let tool = Request::BrowserTool {
        thread: thread.clone(),
        tool: "browser_open".into(),
        input: serde_json::json!({ "url": "https://example.com/" }),
    };
    assert_eq!(far.ask(tool).await.unwrap_err(), "This can only be done at Server itself.");

    // A phone that may only look.
    let phone = s.scratch().join("phone-home");
    std::fs::create_dir_all(&phone).unwrap();
    let paired = ok(s, &["connect", "pair", "--look"]).await;
    let (joined_it, said) =
        octet_at(&phone, &phone, &["connect", "join", &link_in(&paired), "--name", "Phone", "--window-only"])
            .await;
    assert!(joined_it, "{said}");
    let phone_session = window(&Paths::at(&phone));
    let mut looking = Far::open(&phone_session, &two.server).await;
    // It may follow…
    assert!(matches!(looking.ask(follow(&thread)).await, Ok(Response::BrowserTab { .. })));
    // (A window that begins to follow is shown the newest picture at once.)
    assert_eq!(looking.picture().await, ("picture-1".to_string(), 1));
    looking.ask(Request::BrowserAck { thread: thread.clone(), tab: "t1".into(), seq: 1 }).await.unwrap();
    helper.send(&frame(&thread, 2)).await;
    assert_eq!(looking.picture().await.1, 2);
    // …and not take over, type, or open a page.
    for acting in [
        Request::BrowserControl { thread: thread.clone(), take: true },
        Request::BrowserInput {
            thread: thread.clone(),
            tab: "t1".into(),
            input: octet_core::proto::BrowserInput::Text { text: "hi".into() },
        },
        Request::BrowserOpen { thread: thread.clone(), address: None, port: Some(3000) },
    ] {
        assert_eq!(looking.ask(acting).await.unwrap_err(), "This device may only look at Server.");
    }

    drop(looking);
    drop(phone_session);
    drop(far);
    drop(session);
    drop(helper);
    two.finish().await;
}

/// Every file under `dir`, but those under `skip`.
fn files_under(dir: &std::path::Path, skip: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(dir) = todo.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.starts_with(skip) {
                continue;
            }
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => todo.push(path),
                Ok(kind) if kind.is_file() => out.push(path),
                _ => {}
            }
        }
    }
    out
}

/// The sign-ins and downloads a thread's browser keeps never leave the
/// computer: with a Connect of two machines, each with what a browser
/// keeps (written here by the test, as a browser would; Octet never reads
/// it), and their threads in Connect's copy, nothing of it is anywhere in
/// either home outside `browser/`. The servers and the switch work from
/// another computer all the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_a_threads_browser_keeps_is_copied_to_connect() {
    common::setup(ENV);
    let two = Two::start("connect-kept").await;
    let (s, p) = (&two.s, &two.p);
    let marker = format!("octet-kept-sign-in-{}", octet_core::new_id());
    let kept = [
        "browser/kept/0123456789abcdef01234567/Default/Network/Cookies",
        "browser/kept/0123456789abcdef01234567/Default/Local Storage/leveldb/000003.log",
        "browser/downloads/kept/0123456789abcdef01234567/statement.txt",
        "browser/profile/Default/Network/Cookies",
        "browser/downloads/t1/report.txt",
    ];
    for home in [s.paths.root(), p.paths.root()] {
        for file in kept {
            let file = home.join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, format!("{marker} {marker}")).unwrap();
        }
    }
    s.account("claude", "main").await;
    p.account("claude", "main").await;
    let thread = s.thread().await;
    let p_thread = p.thread().await;

    // From the PC: what the server's thread runs, and the switch.
    let session = window(&p.paths);
    let mut far = Far::open(&session, &two.server).await;
    let servers = far.ask(Request::BrowserServers { thread: thread.clone() }).await;
    assert!(
        matches!(&servers, Ok(Response::BrowserServers { servers, .. }) if servers.is_empty()),
        "{servers:?}"
    );
    let keep = far.ask(Request::BrowserKeep { thread: thread.clone(), keep: true }).await;
    assert!(matches!(keep, Ok(Response::Ok)), "{keep:?}");
    let Ok(Response::BrowserTabs { state, .. }) =
        far.ask(Request::BrowserTabs { thread: thread.clone() }).await
    else {
        panic!("no state")
    };
    assert!(state.kept, "{state:?}");

    // Both machines' threads reach Connect's copy (kept on the server).
    for wanted in [&thread, &p_thread] {
        soon("the threads to be in Connect's copy", || {
            let found = files_under(s.paths.root(), &s.paths.root().join("browser")).iter().any(|file| {
                file.to_string_lossy().contains("mirror") && file.to_string_lossy().contains(wanted.as_str())
            });
            async move { found }
        })
        .await;
    }

    // Nothing of what the browsers keep is anywhere else.
    for home in [s.paths.root(), p.paths.root()] {
        let browser = home.join("browser");
        let files = files_under(home, &browser);
        assert!(files.iter().any(|file| file.to_string_lossy().contains("mirror")) || home == p.paths.root());
        for file in files {
            let Ok(bytes) = std::fs::read(&file) else { continue };
            let text = String::from_utf8_lossy(&bytes);
            assert!(!text.contains(&marker), "what a browser keeps is in {}", file.display());
        }
        // (It is still where the browser keeps it: nothing was moved.)
        for file in kept {
            assert!(home.join(file).is_file(), "{file} is gone");
        }
    }

    drop(far);
    drop(session);
    two.finish().await;
}
