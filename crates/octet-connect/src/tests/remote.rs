//! A kept connection to a machine (`Remote`), against a hub and a machine
//! of the test's own: the machine's end of every channel is in the test's
//! hands, so it can answer, not answer, close and refuse as it likes.

use octet_core::proto::{EngineFrame, Notification, Request, Response};

use super::*;
use crate::remote::{Remote, RemoteEvent, RemoteEvents, RemoteOptions};

fn quick() -> RemoteOptions {
    RemoteOptions {
        limit: Duration::from_secs(15),
        first_wait: Duration::from_millis(50),
        longest_wait: Duration::from_millis(200),
    }
}

fn welcome(capabilities: &[&str]) -> Welcome {
    Welcome {
        version: "9.9.9".into(),
        protocol: octet_core::PROTOCOL,
        pid: 42,
        capabilities: capabilities.iter().map(|name| name.to_string()).collect(),
    }
}

fn send(text: &str) -> Request {
    Request::Send {
        thread: "t-1".into(),
        text: text.into(),
        attachments: Vec::new(),
        wait_for_helpers: false,
        from_thread: None,
        from_title: None,
    }
}

/// The machine takes the next window that comes in.
async fn take(machine: &mut Session, welcome: &Welcome) -> Channel {
    soon(machine.incoming()).await.unwrap().accept(welcome).unwrap()
}

/// The next frame the machine's end is sent, as JSON.
async fn sent(there: &mut Channel) -> Value {
    serde_json::from_str(&soon(there.next()).await.expect("the channel closed")).unwrap()
}

fn answer(there: &Channel, id: u64, response: Response) {
    there.send(&EngineFrame::Response { id, ok: Some(response), err: None }).unwrap();
}

async fn up(events: &mut RemoteEvents) -> Welcome {
    match soon(events.recv()).await {
        Some(RemoteEvent::Up(welcome)) => welcome,
        other => panic!("not up: {other:?}"),
    }
}

async fn down(events: &mut RemoteEvents) -> String {
    match soon(events.recv()).await {
        Some(RemoteEvent::Down(why)) => why,
        other => panic!("not down: {other:?}"),
    }
}

#[test]
fn the_sentence_for_two_octets_too_far_apart() {
    assert_eq!(
        crate::too_far_apart("Server", "0.9.0"),
        format!(
            "Octet on Server (0.9.0) and Octet on this computer ({}) are too far apart to work together. \
             Update the older one with: octet update",
            octet_core::version()
        )
    );
}

type Asking = tokio::task::JoinHandle<Result<Response, String>>;

/// Ask, away from the test's own thread.
fn ask(remote: &Arc<Remote>, request: Request) -> Asking {
    let remote = remote.clone();
    tokio::spawn(async move { remote.request(request).await })
}

struct Set {
    server: Server,
    home: Member,
    machine: Session,
    window: Session,
}

async fn set(name: &str) -> Set {
    let server = Server::start(name).await;
    let home = server.device("Server", true, false).await;
    let pc = server.device("PC", true, false).await;
    let machine = home.session(Kind::Machine).await;
    let window = pc.session(Kind::Window).await;
    Set { server, home, machine, window }
}

#[tokio::test]
async fn a_request_is_seen_through_a_lost_connection_and_done_once() {
    let Set { server, home, mut machine, window } = set("remote-through").await;
    let able = welcome(&["terminals", "request_ids"]);
    let (remote, mut events) = Remote::start(&window, home.id(), quick());
    let remote = Arc::new(remote);
    assert_eq!(remote.machine(), home.id());
    let mut there = take(&mut machine, &able).await;
    assert_eq!(up(&mut events).await.capabilities, able.capabilities);
    assert_eq!(remote.welcome().unwrap().pid, 42);

    // A request that changes something goes out under a name of its own.
    let asking = ask(&remote, send("do it"));
    let first = sent(&mut there).await;
    assert_eq!(first["id"], 1);
    assert_eq!(first["req"]["send"]["text"], "do it");
    let name = first["request_id"].as_str().expect("the request has no name").to_string();
    assert!((20..=octet_core::proto::REQUEST_ID_MAX).contains(&name.len()), "{name}");
    // One that only reads has none.
    let listing = ask(&remote, Request::ThreadList { include_archived: false });
    let second = sent(&mut there).await;
    assert_eq!(second["id"], 2);
    assert!(second.get("request_id").is_none(), "{second}");

    // The connection is lost before either is answered: the owner is told,
    // and both go out again on the next one, exactly as they were and in
    // the order they were made.
    there.close_because("The line was cut.");
    assert_eq!(down(&mut events).await, "The line was cut.");
    assert!(remote.welcome().is_none());
    let mut there = take(&mut machine, &able).await;
    up(&mut events).await;
    assert_eq!(sent(&mut there).await, first);
    assert_eq!(sent(&mut there).await, second);
    // The answers arrive; one that arrives a second time is dropped.
    answer(&there, 1, Response::Ok);
    answer(&there, 1, Response::Done { text: "twice".into() });
    answer(&there, 2, Response::Threads(Vec::new()));
    assert!(matches!(soon(asking).await.unwrap(), Ok(Response::Ok)));
    assert!(matches!(soon(listing).await.unwrap(), Ok(Response::Threads(threads)) if threads.is_empty()));
    // An error is the engine's sentence.
    let asking = ask(&remote, send("not this"));
    let frame = sent(&mut there).await;
    assert_ne!(frame["request_id"], first["request_id"], "every request has a name of its own");
    there.send(&json!({"response": {"id": frame["id"], "err": "This thread is archived."}})).unwrap();
    assert_eq!(soon(asking).await.unwrap().unwrap_err(), "This thread is archived.");

    // What the engine says unasked reaches the owner; what this build does
    // not know is skipped.
    there.send(&json!({"notify": {"made_up": {}}})).unwrap();
    there.send(&EngineFrame::Notify(Notification::Quitting {})).unwrap();
    match soon(events.recv()).await {
        Some(RemoteEvent::Notify(Notification::Quitting {})) => {}
        other => panic!("not the notification: {other:?}"),
    }

    // Requests made while the machine cannot be reached wait for it and are
    // answered after it is back, in order.
    drop(there);
    down(&mut events).await;
    let mut waiting: Vec<Asking> = Vec::new();
    for text in ["one", "two", "three"] {
        waiting.push(ask(&remote, send(text)));
        // (Each has been taken before the next is made.)
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(waiting.iter().all(|asking| !asking.is_finished()));
    let mut there = take(&mut machine, &able).await;
    up(&mut events).await;
    for text in ["one", "two", "three"] {
        let frame = sent(&mut there).await;
        assert_eq!(frame["req"]["send"]["text"], text);
        answer(&there, frame["id"].as_u64().unwrap(), Response::Done { text: text.to_string() });
    }
    for (asking, text) in waiting.into_iter().zip(["one", "two", "three"]) {
        assert!(matches!(soon(asking).await.unwrap(), Ok(Response::Done { text: done }) if done == text));
    }

    // Dropping it closes the channel and ends its events.
    let asking = ask(&remote, Request::Status);
    sent(&mut there).await;
    asking.abort();
    let _ = asking.await;
    let remote = Arc::try_unwrap(remote).ok().expect("something still holds the remote");
    drop(remote);
    assert_eq!(soon(there.next()).await, None);
    assert!(soon(events.recv()).await.is_none());
    drop(machine);
    drop(window);
    server.end().await;
}

#[tokio::test]
async fn what_waits_fails_when_the_remote_is_dropped() {
    let Set { server, home, mut machine, window } = set("remote-drop").await;
    let (remote, mut events) = Remote::start(&window, home.id(), quick());
    let mut there = take(&mut machine, &welcome(&["request_ids"])).await;
    up(&mut events).await;
    // The owner lets go of the remote while a request of its own waits.
    let (asked, asking) = tokio::sync::oneshot::channel();
    let owner = tokio::spawn(async move {
        tokio::select! {
            answer = remote.request(Request::Status) => { let _ = asked.send(answer); }
            _ = tokio::time::sleep(Duration::from_millis(300)) => drop(asked),
        }
    });
    sent(&mut there).await;
    soon(owner).await.unwrap();
    assert!(asking.await.is_err(), "the request was answered");
    // The channel is closed, and the stream of events ends.
    assert_eq!(soon(there.next()).await, None);
    assert!(soon(events.recv()).await.is_none());
    drop(machine);
    drop(window);
    server.end().await;
}

#[tokio::test]
async fn an_older_machine_is_not_sent_a_changing_request_twice() {
    let Set { server, home, mut machine, window } = set("remote-older").await;
    // An engine from before `request_ids`.
    let older = welcome(&["terminals"]);
    let (remote, mut events) = Remote::start(&window, home.id(), quick());
    let remote = Arc::new(remote);
    let mut there = take(&mut machine, &older).await;
    up(&mut events).await;

    let changing = ask(&remote, send("do it"));
    let first = sent(&mut there).await;
    assert!(first.get("request_id").is_none(), "an older engine was sent a name: {first}");
    let reading = ask(&remote, Request::ThreadList { include_archived: true });
    let second = sent(&mut there).await;
    drop(there);
    down(&mut events).await;
    // The changing one fails at once, saying what to do.
    assert_eq!(
        soon(changing).await.unwrap().unwrap_err(),
        "The connection to Server was lost before it answered. Look whether it was done before you try again."
    );
    // The reading one is sent again, and nothing else is.
    let mut there = take(&mut machine, &older).await;
    up(&mut events).await;
    assert_eq!(sent(&mut there).await, second);
    answer(&there, 2, Response::Threads(Vec::new()));
    assert!(soon(reading).await.unwrap().is_ok());
    let after = ask(&remote, Request::Status);
    let next = sent(&mut there).await;
    assert_eq!((next["id"].as_u64(), next["req"].as_str()), (Some(3), Some("status")));
    after.abort();

    drop(remote);
    drop(there);
    drop(machine);
    drop(window);
    server.end().await;
}

#[tokio::test]
async fn a_machine_that_stays_away_and_one_that_refuses() {
    let Set { server, home, mut machine, window } = set("remote-away").await;
    let options = RemoteOptions { limit: Duration::from_millis(1500), ..quick() };
    let (remote, mut events) = Remote::start(&window, home.id(), options);
    let remote = Arc::new(remote);

    // A refused `open` is said once and tried again, with growing waits.
    let began = std::time::Instant::now();
    for _ in 0..3 {
        soon(machine.incoming()).await.unwrap().refuse("Server only keeps a copy.");
    }
    assert_eq!(down(&mut events).await, "Server only keeps a copy.");
    let mut there = take(&mut machine, &welcome(&["request_ids"])).await;
    // (Three waits: 50, 100 and 200 ms.)
    assert!(began.elapsed() >= Duration::from_millis(300), "{:?}", began.elapsed());
    up(&mut events).await;

    // The machine goes away and does not come back: a request waits, and
    // fails with its sentence when its time is up.
    let asking = ask(&remote, send("anybody?"));
    sent(&mut there).await;
    drop(there);
    drop(machine);
    assert!(!down(&mut events).await.is_empty());
    let began = std::time::Instant::now();
    let later = ask(&remote, Request::Status);
    assert_eq!(soon(asking).await.unwrap().unwrap_err(), "Server cannot be reached right now.");
    assert_eq!(soon(later).await.unwrap().unwrap_err(), "Server cannot be reached right now.");
    assert!(began.elapsed() >= Duration::from_millis(1000), "{:?}", began.elapsed());

    // It comes back after all: up again, by itself.
    let mut machine = home.session(Kind::Machine).await;
    let mut there = take(&mut machine, &welcome(&["request_ids"])).await;
    up(&mut events).await;
    let asking = ask(&remote, Request::Status);
    let frame = sent(&mut there).await;
    answer(&there, frame["id"].as_u64().unwrap(), Response::Ok);
    assert!(soon(asking).await.unwrap().is_ok());

    // The session goes: down for good, and requests fail when their time is up.
    drop(window);
    assert!(!down(&mut events).await.is_empty());
    assert_eq!(
        soon(remote.request(Request::Status)).await.unwrap_err(),
        "Server cannot be reached right now."
    );
    drop(remote);
    // (Down may have been said once more, with the newer reason.)
    while let Some(event) = soon(events.recv()).await {
        assert!(matches!(event, RemoteEvent::Down(_)), "{event:?}");
    }
    drop(there);
    drop(machine);
    server.end().await;
}

#[tokio::test]
async fn only_the_time_a_machine_is_away_counts_against_a_request() {
    let Set { server, home, mut machine, window } = set("remote-limit").await;
    let able = welcome(&["request_ids"]);
    let limit = Duration::from_millis(800);
    let (remote, mut events) = Remote::start(&window, home.id(), RemoteOptions { limit, ..quick() });
    let remote = Arc::new(remote);
    let mut there = take(&mut machine, &able).await;
    up(&mut events).await;

    // The engine takes longer than the limit over a request, on a line
    // that stays up: the request waits for it, as it would at home.
    let slow = ask(&remote, Request::Status);
    let frame = sent(&mut there).await;
    tokio::time::sleep(limit * 2).await;
    assert!(!slow.is_finished(), "a request failed while its machine was there");
    answer(&there, frame["id"].as_u64().unwrap(), Response::Ok);
    assert!(soon(slow).await.unwrap().is_ok());

    // Away for less than the limit, back, away again for less than the
    // limit: more than the limit in all, and the request does not fail.
    let asking = ask(&remote, send("across two gaps"));
    let first = sent(&mut there).await;
    for _ in 0..2 {
        drop(there);
        down(&mut events).await;
        tokio::time::sleep(limit * 5 / 8).await;
        there = take(&mut machine, &able).await;
        up(&mut events).await;
        assert_eq!(sent(&mut there).await, first);
        // (Being back, however long, is not being away.)
        tokio::time::sleep(limit / 2).await;
    }
    assert!(!asking.is_finished(), "two short gaps were counted as one long one");
    answer(&there, first["id"].as_u64().unwrap(), Response::Ok);
    assert!(soon(asking).await.unwrap().is_ok());

    // Away for the limit in one stretch: the request that was waiting for
    // its answer fails with the sentence, and so does one made meanwhile,
    // each by its own clock.
    let waiting = ask(&remote, send("nobody home"));
    sent(&mut there).await;
    drop(there);
    drop(machine);
    down(&mut events).await;
    let began = std::time::Instant::now();
    tokio::time::sleep(limit / 2).await;
    let later = ask(&remote, Request::Status);
    assert_eq!(soon(waiting).await.unwrap().unwrap_err(), "Server cannot be reached right now.");
    let first_failed = began.elapsed();
    assert!(first_failed >= limit * 3 / 4 && first_failed < limit * 3, "{first_failed:?}");
    assert_eq!(soon(later).await.unwrap().unwrap_err(), "Server cannot be reached right now.");
    assert!(began.elapsed() >= limit * 5 / 4, "{:?}", began.elapsed());

    drop(remote);
    drop(window);
    server.end().await;
}

#[tokio::test]
async fn request_with_id_preserves_caller_id_across_reconnects() {
    let Set { server, home, mut machine, window } = set("remote-caller-id").await;
    let able = welcome(&["request_ids"]);
    let (remote, mut events) = Remote::start(&window, home.id(), quick());
    let remote = Arc::new(remote);
    let mut there = take(&mut machine, &able).await;
    up(&mut events).await;

    let caller_id = "send-caller-chosen-id-12345";
    let r = remote.clone();
    let asking =
        tokio::spawn(
            async move { r.request_with_id(send("hello with id"), Some(caller_id.to_string())).await },
        );
    let first = sent(&mut there).await;
    assert_eq!(first["request_id"], caller_id);

    // Drop the channel before answering; on reconnect the exact same frame and
    // caller request_id must be replayed.
    drop(there);
    down(&mut events).await;
    let mut there = take(&mut machine, &able).await;
    up(&mut events).await;
    let replayed = sent(&mut there).await;
    assert_eq!(replayed, first);
    assert_eq!(replayed["request_id"], caller_id);

    answer(&there, first["id"].as_u64().unwrap(), Response::Ok);
    assert!(soon(asking).await.unwrap().is_ok());

    // A second manual retry with the same caller_id also carries that exact ID.
    let r2 = remote.clone();
    let retry =
        tokio::spawn(
            async move { r2.request_with_id(send("hello with id"), Some(caller_id.to_string())).await },
        );
    let second = sent(&mut there).await;
    assert_eq!(second["request_id"], caller_id);
    answer(&there, second["id"].as_u64().unwrap(), Response::Ok);
    assert!(soon(retry).await.unwrap().is_ok());

    drop(remote);
    drop(there);
    drop(machine);
    drop(window);
    server.end().await;
}
