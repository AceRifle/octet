//! Reading the hub's copy of a machine that cannot answer itself: one that
//! is off, and one that is set to only keep a copy.
//!
//! The machine is a session in the test's hands: it says the mirror's
//! messages one by one (as its link would), comes and goes, and says
//! `mirror_only`. The windows are real sessions, and a real `Remote`.
//! (The same from real engines and links: `octet-cli/tests/connect_copy.rs`.)

use std::path::PathBuf;

use chrono::{DateTime, Utc};
use octet_core::event::{Event, EventKind};
use octet_core::proto::{Request, Response, SearchHit};
use octet_core::search::{self, Shelf};
use serde_json::value::RawValue;
use tokio::sync::mpsc;

use super::*;
use crate::client::{MirrorLine, MirrorSaid};
use crate::remote::{Remote, RemoteEvent, RemoteOptions};
use crate::wire::{Machine, MirrorThread};

// ───────────────────────── helpers ─────────────────────────

fn at(day: u32) -> DateTime<Utc> {
    format!("2026-03-{day:02}T10:00:00Z").parse().unwrap()
}

/// A thread's summary as a machine sends it. The two blanks are the
/// machine's own: the copy must hand them back.
fn summary(id: &str, title: &str, day: u32, more: Value) -> String {
    let mut meta = json!({
        "id": id, "title": title, "project_dir": "/projects/app",
        "target": {"provider": "claude", "model": "m"},
        "created_at": at(1), "updated_at": at(day),
    });
    for (key, value) in more.as_object().unwrap() {
        meta[key] = value.clone();
    }
    format!(r#"{{"meta":{meta},  "queue":[]}}"#)
}

fn stored(seq: u64, kind: EventKind) -> String {
    serde_json::to_string(&Event { seq: Some(seq), ts: at(2), kind }).unwrap()
}

fn user(seq: u64, text: &str) -> String {
    stored(
        seq,
        EventKind::UserMessage {
            text: text.into(),
            steer: false,
            attachments: Vec::new(),
            by_octet: false,
            from_thread: None,
            from_title: None,
        },
    )
}

fn ai(seq: u64, text: &str) -> String {
    stored(seq, EventKind::AssistantMessage { text: text.into() })
}

fn as_is(text: &str) -> Box<RawValue> {
    RawValue::from_string(text.to_string()).unwrap()
}

fn values(texts: &[String]) -> Vec<Value> {
    texts.iter().map(|text| serde_json::from_str(text).unwrap()).collect()
}

/// A machine in the test's hands.
struct Pc {
    session: Session,
    said: mpsc::UnboundedReceiver<MirrorSaid>,
    line: MirrorLine,
}

impl Pc {
    async fn start(member: &Member, change: impl FnOnce(&mut SessionOptions)) -> Pc {
        let mut options = member.options(Kind::Machine);
        options.version = "7.7.7".into();
        change(&mut options);
        let mut session = Session::start(options).unwrap();
        let mut said = session.mirror().unwrap();
        soon(session.up()).await.unwrap();
        let line = loop {
            if let Some(MirrorSaid::Connected { line, .. }) = soon(said.recv()).await {
                break line;
            }
        };
        Pc { session, said, line }
    }

    /// List these threads (and no others), as a link does when it connects.
    async fn list(&mut self, threads: &[(&str, &String)]) {
        let threads = threads
            .iter()
            .map(|(id, text)| MirrorThread { id: id.to_string(), snapshot: as_is(text) })
            .collect();
        assert!(self.line.send(&Up::MirrorThreads { threads }));
        loop {
            if let Some(MirrorSaid::Have(_)) = soon(self.said.recv()).await {
                return;
            }
        }
    }

    /// Send events and wait until the hub stored them.
    async fn events(&mut self, thread: &str, after: u64, texts: &[String]) {
        let events = texts.iter().map(|text| as_is(text)).collect();
        assert!(self.line.send(&Up::MirrorEvents { thread: thread.into(), after, events }));
        let last = after + texts.len() as u64;
        loop {
            match soon(self.said.recv()).await {
                Some(MirrorSaid::Ack { thread: stored, seq }) if stored == thread && seq == last => return,
                Some(MirrorSaid::Have(held)) => panic!("not taken; the hub holds {held:?}"),
                Some(_) => {}
                None => panic!("the session is gone"),
            }
        }
    }

    fn changed(&self, id: &str, text: &str) {
        assert!(self.line.send(&Up::MirrorThread { id: id.into(), snapshot: as_is(text) }));
    }
}

/// A window's channel, asked the way a window asks an engine.
struct Asking {
    channel: Channel,
    next: u64,
    /// What was said unasked, in the order it came.
    notes: Vec<Value>,
}

impl Asking {
    fn of(channel: Channel) -> Asking {
        Asking { channel, next: 0, notes: Vec::new() }
    }

    /// The next frame; what is said unasked is kept. `None`: it closed.
    async fn frame(&mut self) -> Option<(Value, String)> {
        let text = soon(self.channel.next()).await?;
        let value: Value = serde_json::from_str(&text).unwrap();
        if let Some(note) = value.get("notify") {
            self.notes.push(note.clone());
        }
        Some((value, text))
    }

    /// Ask, and give the answer: what is under `response`, and the frame's text.
    async fn ask_text(&mut self, req: Value) -> (Value, String) {
        self.next += 1;
        let id = self.next;
        self.channel.send(&json!({"id": id, "req": req})).unwrap();
        loop {
            let (value, text) = self.frame().await.expect("the channel closed");
            if value["response"]["id"] == id {
                return (value["response"].clone(), text);
            }
            assert!(value.get("response").is_none(), "an answer nobody asked for: {value}");
        }
    }

    async fn ask(&mut self, req: Value) -> Value {
        self.ask_text(req).await.0
    }

    async fn ok(&mut self, req: Value) -> Value {
        let answer = self.ask(req.clone()).await;
        assert!(answer.get("err").is_none(), "{req} was refused: {answer}");
        answer["ok"].clone()
    }

    async fn refused(&mut self, req: Value) -> String {
        let answer = self.ask(req.clone()).await;
        assert!(answer.get("ok").is_none(), "{req} was answered: {answer}");
        answer["err"].as_str().expect("an error without a sentence").to_string()
    }

    /// The titles of a `thread_list`, in the order given.
    async fn titles(&mut self, include_archived: bool) -> Vec<String> {
        let listed = self.ok(json!({"thread_list": {"include_archived": include_archived}})).await;
        listed["threads"]
            .as_array()
            .unwrap()
            .iter()
            .map(|thread| thread["meta"]["title"].as_str().unwrap().to_string())
            .collect()
    }

    async fn search(&mut self, query: &str, include_archived: bool) -> Vec<SearchHit> {
        let found = self.ok(json!({"search": {"query": query, "include_archived": include_archived}})).await;
        serde_json::from_value(found["search_hits"].clone()).unwrap()
    }

    /// Wait until the channel closes, and say why.
    async fn closed(mut self) -> String {
        while self.frame().await.is_some() {}
        self.channel.why().unwrap().to_string()
    }

    /// The numbers of the events said unasked for a thread, in order.
    fn said_events(&self, thread: &str) -> Vec<u64> {
        self.notes
            .iter()
            .filter(|note| note["event"]["thread"] == thread)
            .map(|note| note["event"]["event"]["seq"].as_u64().unwrap())
            .collect()
    }
}

async fn machines(window: &Session, what: &str, wanted: impl Fn(&Machine) -> bool) -> Vec<Machine> {
    let reached = state(
        window,
        what,
        |state| matches!(state, State::Up { machines, .. } if machines.iter().any(&wanted)),
    )
    .await;
    match reached {
        State::Up { machines, .. } => machines,
        _ => unreachable!(),
    }
}

/// Four threads of a PC, as its link would have sent them: a plain one
/// with a going back in it, a pinned one, an archived one and a
/// sub-agent's.
struct Story {
    plain: String,
    pinned: String,
    archived: String,
    sub: String,
    plain_events: Vec<String>,
    pinned_events: Vec<String>,
    archived_events: Vec<String>,
    sub_events: Vec<String>,
}

fn story() -> Story {
    Story {
        plain: summary("t-plain", "Fix the login page", 5, json!({})),
        pinned: summary("t-pinned", "Release notes", 3, json!({"pinned": true})),
        archived: summary("t-archived", "Old heron work", 6, json!({"archived": true})),
        sub: summary("t-sub", "Reviewer", 7, json!({"parent": "t-plain", "agent": "code-reviewer"})),
        plain_events: vec![
            user(1, "Where does the heron nest?"),
            ai(2, "In the reeds by the lake."),
            user(3, "This question about a kingfisher is undone"),
            ai(4, "So is this answer about the kingfisher"),
            stored(5, EventKind::Rewound { to_seq: 3, files: false }),
            user(6, "And the heron in winter?"),
            ai(7, "It stays, mostly."),
        ],
        pinned_events: vec![user(1, "Write the notes"), ai(2, "The notes mention the heron once.")],
        archived_events: vec![user(1, "An archived heron")],
        sub_events: vec![user(1, "A sub-agent's heron")],
    }
}

impl Story {
    async fn told_by(&self, pc: &mut Pc) {
        pc.list(&[
            ("t-plain", &self.plain),
            ("t-pinned", &self.pinned),
            ("t-archived", &self.archived),
            ("t-sub", &self.sub),
        ])
        .await;
        pc.events("t-plain", 0, &self.plain_events[..3]).await;
        pc.events("t-plain", 3, &self.plain_events[3..]).await;
        pc.events("t-pinned", 0, &self.pinned_events).await;
        pc.events("t-archived", 0, &self.archived_events).await;
        pc.events("t-sub", 0, &self.sub_events).await;
    }

    /// What the shared search finds in the same histories, read from
    /// files of the test's own.
    fn found(&self, query: &str, include_archived: bool) -> Vec<SearchHit> {
        let dir = std::env::temp_dir().join(format!("octet-connect-story-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let shelf = |id: &str, title: &str, day: u32, events: &[String]| {
            let file = dir.join(format!("{id}.jsonl"));
            std::fs::write(&file, events.iter().map(|event| format!("{event}\n")).collect::<String>())
                .unwrap();
            Shelf {
                thread: id.into(),
                title: title.into(),
                project_dir: PathBuf::from("/projects/app"),
                updated_at: at(day),
                events: file,
            }
        };
        // By id, as an engine holds them; a sub-agent's is not looked through.
        let mut shelves = Vec::new();
        if include_archived {
            shelves.push(shelf("t-archived", "Old heron work", 6, &self.archived_events));
        }
        shelves.push(shelf("t-pinned", "Release notes", 3, &self.pinned_events));
        shelves.push(shelf("t-plain", "Fix the login page", 5, &self.plain_events));
        let hits = search::look(shelves, &search::words_of(query));
        let _ = std::fs::remove_dir_all(&dir);
        hits
    }
}

const OFF: &str = "PC is off. Connect's copy of its conversations can only be read.";
const CLOSED: &str =
    "PC is closed to other devices right now. Connect's copy of its conversations can only be read.";

// ───────────────────────── a machine that is off ─────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_machine_that_is_off_answers_from_the_copy() {
    let server = Server::start("copy-off").await;
    let pc = server.device("PC", true, false).await;
    // A device that may only look is enough to read a copy.
    let laptop = server.device("Laptop", false, true).await;
    let window = laptop.session(Kind::Window).await;
    let State::Up { machines: before, .. } = window.now() else { panic!() };
    assert_eq!((before[0].online, before[0].copy, before[0].closed), (false, false, false));
    // Nothing is held of it yet: off is off, as it always was.
    let refused = window.open(pc.id()).await.err().unwrap();
    assert_eq!(refused.to_string(), "PC is not connected right now.");

    let story = story();
    let mut machine = Pc::start(&pc, |_| {}).await;
    story.told_by(&mut machine).await;
    // Everyone is told that there is a copy now.
    let listed = machines(&window, "told of the copy", |machine| machine.copy && machine.online).await;
    assert_eq!((listed[0].version.as_str(), listed[0].closed), ("7.7.7", false));
    // While the machine is on it answers itself.
    let (ours, theirs) = channel(&window, &mut machine.session, pc.id()).await;
    assert_eq!(ours.welcome.capabilities, ["terminals"]);
    drop((ours, theirs));

    // The machine goes away. Its copy answers, as an engine that only reads.
    drop(machine);
    machines(&window, "told that the PC is off", |machine| !machine.online && machine.copy).await;
    let opened = soon(window.open(pc.id())).await.unwrap();
    assert_eq!(opened.welcome.capabilities, ["mirror"]);
    assert_eq!((opened.welcome.version.as_str(), opened.welcome.protocol), ("7.7.7", octet_core::PROTOCOL));
    let mut copy = Asking::of(opened);

    // The list: as the engine orders it (pinned first, then the most
    // recently used), archived ones only when asked, each summary exactly
    // as the machine sent it.
    assert_eq!(copy.titles(false).await, ["Release notes", "Reviewer", "Fix the login page"]);
    assert_eq!(
        copy.titles(true).await,
        ["Release notes", "Reviewer", "Old heron work", "Fix the login page"]
    );
    let (listed, text) = copy.ask_text(json!({"thread_list": {"include_archived": true}})).await;
    for sent in [&story.plain, &story.pinned, &story.archived, &story.sub] {
        assert!(text.contains(sent.as_str()), "a summary is not as it was sent:\n{text}");
    }
    assert_eq!(listed["ok"]["threads"][0], serde_json::from_str::<Value>(&story.pinned).unwrap());

    // A history: from the start, and from the middle (that number included,
    // as the engine does it).
    let whole = copy.ok(json!({"thread_subscribe": {"thread": "t-plain", "from_seq": 0}})).await;
    assert_eq!(whole["subscribed"]["thread"], serde_json::from_str::<Value>(&story.plain).unwrap());
    assert_eq!(whole["subscribed"]["events"], Value::Array(values(&story.plain_events)));
    let part = copy.ok(json!({"thread_subscribe": {"thread": "t-plain", "from_seq": 4}})).await;
    assert_eq!(part["subscribed"]["events"], Value::Array(values(&story.plain_events[3..])));
    let beyond = copy.ok(json!({"thread_subscribe": {"thread": "t-plain", "from_seq": 8}})).await;
    assert_eq!(beyond["subscribed"]["events"], json!([]));
    let (_, text) = copy.ask_text(json!({"thread_subscribe": {"thread": "t-pinned", "from_seq": 0}})).await;
    assert!(text.contains(&story.pinned_events[1]), "an event is not as it was sent:\n{text}");
    for unknown in ["t-none", "../t-plain", "..", ""] {
        let refused = copy.refused(json!({"thread_subscribe": {"thread": unknown, "from_seq": 0}})).await;
        assert_eq!(refused, "There is no such thread.", "{unknown}");
    }
    assert_eq!(copy.ok(json!({"thread_unsubscribe": {"thread": "t-plain"}})).await, "ok");
    assert_eq!(copy.ok(json!({"mark_read": {"thread": "t-plain", "unread": false}})).await, "ok");

    // Searching: the hits of the shared search over the same histories.
    for (query, include_archived, hits) in [
        ("heron", false, 3),
        ("HERON winter", false, 1),
        ("heron", true, 5),
        ("login", false, 1),
        ("kingfisher", true, 0),
        ("sub-agent's", true, 0),
        ("nowhere-to-be-found", true, 0),
        ("   ", true, 0),
    ] {
        let found = copy.search(query, include_archived).await;
        assert_eq!(found, story.found(query, include_archived), "{query}");
        assert_eq!(found.len(), hits, "{query}: {found:?}");
    }
    let titled = copy.search("login", false).await;
    assert_eq!((titled[0].seq, titled[0].thread.as_str()), (None, "t-plain"), "a hit in a title");
    let said = copy.search("heron", false).await;
    assert_eq!(
        said.iter().map(|hit| (hit.thread.as_str(), hit.seq)).collect::<Vec<_>>(),
        [("t-plain", Some(1)), ("t-plain", Some(6)), ("t-pinned", Some(2))],
        "the most recently used thread first"
    );

    // Everything else Octet knows: one sentence, at once.
    for req in [
        json!({"send": {"thread": "t-plain", "text": "go on"}}),
        json!({"thread_create": {"project_dir": "/projects/app"}}),
        json!({"archive": {"thread": "t-plain", "archived": true}}),
        json!({"terminal_open": {"thread": "t-plain"}}),
        json!({"folders": {}}),
        json!("settings"),
        json!("status"),
        json!({"shutdown": {}}),
    ] {
        assert_eq!(copy.refused(req).await, OFF);
    }
    // What is no request goes nowhere; one this build does not know is
    // answered under its number, in the link's words; the channel lives on.
    copy.channel.send(&json!({"req": {"thread_list": {}}})).unwrap();
    copy.channel.send(&json!({"id": "seven", "req": "status"})).unwrap();
    copy.channel
        .send(&json!({"role": "runner", "version": "1.2.0", "protocol": 1, "thread": "t-plain"}))
        .unwrap();
    copy.channel.send_text("[1,2]").unwrap();
    let unknown = copy.refused(json!({"made_up": {"x": 1}})).await;
    assert_eq!(
        unknown,
        format!("Home's Octet ({}) does not know this request. Update Octet there.", octet_core::version())
    );
    assert_eq!(copy.titles(false).await.len(), 3);
    assert!(copy.notes.is_empty(), "nothing was said unasked: {:?}", copy.notes);

    // A second device reads the same copy; removed, it does not.
    let phone = server.device("Phone", false, true).await;
    let phone_window = phone.session(Kind::Window).await;
    let mut theirs = Asking::of(soon(phone_window.open(pc.id())).await.unwrap());
    assert_eq!(theirs.titles(false).await.len(), 3);
    assert_eq!(server.ask(Question::Remove { device: "Phone".into() }).await.unwrap(), Reply::Done);
    theirs.closed().await;
    state(&phone_window, "stopped", stopped).await;
    assert!(phone_window.open(pc.id()).await.is_err());
    let gone = Session::start(phone.options(Kind::Window)).unwrap();
    assert!(soon(gone.up()).await.is_err(), "a removed device came in");

    // The machine comes back: the channel to its copy is closed, saying
    // so, and the next one is the machine's own.
    let mut machine = Pc::start(&pc, |_| {}).await;
    assert_eq!(copy.closed().await, "PC is on again.");
    let (ours, theirs) = channel(&window, &mut machine.session, pc.id()).await;
    assert_eq!(ours.welcome.capabilities, ["terminals"]);
    drop((ours, theirs, machine));

    // The machine is removed: whoever reads its copy is told, the copy
    // goes, and there is nothing to open any more.
    machines(&window, "told that the PC is off", |machine| !machine.online && machine.copy).await;
    let reading = Asking::of(soon(window.open(pc.id())).await.unwrap());
    assert_eq!(server.ask(Question::Remove { device: "PC".into() }).await.unwrap(), Reply::Done);
    assert_eq!(reading.closed().await, "PC was removed from Connect.");
    assert_eq!(window.open(pc.id()).await.err().unwrap().to_string(), hub::NOT_PART);
    server.end().await;
}

// ───────────────────────── a kept connection ─────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_remote_reads_the_copy_and_is_on_the_machine_again_when_it_is_back() {
    let server = Server::start("copy-remote").await;
    let pc = server.device("PC", true, false).await;
    let laptop = server.device("Laptop", false, false).await;
    let story = story();
    let mut machine = Pc::start(&pc, |_| {}).await;
    story.told_by(&mut machine).await;
    drop(machine);

    let window = laptop.session(Kind::Window).await;
    let options = RemoteOptions {
        limit: Duration::from_secs(15),
        // (Long: coming back to the machine must not need a wait.)
        first_wait: Duration::from_secs(30),
        longest_wait: Duration::from_secs(30),
    };
    let (remote, mut events) = Remote::start(&window, pc.id(), options);
    let remote = Arc::new(remote);
    // The machine is off: the owner is up all the same, on the copy.
    let Some(RemoteEvent::Up(welcome)) = soon(events.recv()).await else { panic!("not up") };
    assert_eq!(welcome.capabilities, ["mirror"]);
    let Ok(Response::Threads(threads)) =
        remote.request(Request::ThreadList { include_archived: false }).await
    else {
        panic!("the copy did not list its threads")
    };
    assert_eq!(threads.len(), 3);
    assert_eq!(threads[0].meta.title, "Release notes");
    let Ok(Response::Subscribed { events: history, .. }) =
        remote.request(Request::ThreadSubscribe { thread: "t-plain".into(), from_seq: 0 }).await
    else {
        panic!("the copy did not give the history")
    };
    assert_eq!(history.len(), 7);
    // A request that changes something comes back at once, with the sentence.
    let send = || Request::Send {
        thread: "t-plain".into(),
        text: "must never arrive".into(),
        attachments: Vec::new(),
        wait_for_helpers: false,
        from_thread: None,
        from_title: None,
    };
    let asked = tokio::time::Instant::now();
    assert_eq!(remote.request(send()).await.unwrap_err(), OFF);
    assert!(asked.elapsed() < Duration::from_secs(2));

    // The machine comes back: down with the hub's sentence, then up on the
    // machine itself, with no wait in between.
    let back = tokio::time::Instant::now();
    let mut machine = Pc::start(&pc, |_| {}).await;
    let mut there = soon(machine.session.incoming()).await.unwrap().accept(&engine_welcome()).unwrap();
    let Some(RemoteEvent::Down(why)) = soon(events.recv()).await else { panic!("not down") };
    assert_eq!(why, "PC is on again.");
    let Some(RemoteEvent::Up(welcome)) = soon(events.recv()).await else { panic!("not up again") };
    assert_eq!(welcome.capabilities, ["terminals"]);
    assert!(back.elapsed() < Duration::from_secs(2), "it took {:?}", back.elapsed());

    // Nothing that was refused by the copy reaches the machine: the first
    // thing it is sent is what is asked now.
    let listing = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.request(Request::ThreadList { include_archived: true }).await })
    };
    let first: Value = serde_json::from_str(&soon(there.next()).await.unwrap()).unwrap();
    assert_eq!(first["req"], json!({"thread_list": {"include_archived": true}}), "{first}");
    there.send(&json!({"response": {"id": first["id"], "ok": {"threads": []}}})).unwrap();
    assert!(matches!(soon(listing).await.unwrap(), Ok(Response::Threads(threads)) if threads.is_empty()));
    drop(remote);
    assert!(soon(there.next()).await.is_none(), "the machine was sent something more");
    server.end().await;
}

// ───────────────────────── only keep a copy ─────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_machine_that_only_keeps_a_copy_is_read_from_the_copy_as_it_grows() {
    let server = Server::start("copy-closed").await;
    let pc = server.device("PC", true, false).await;
    let laptop = server.device("Laptop", false, false).await;
    let window = laptop.session(Kind::Window).await;
    let story = story();
    // It says so as it arrives.
    let mut machine = Pc::start(&pc, |options| options.mirror_only = true).await;
    story.told_by(&mut machine).await;
    let listed =
        machines(&window, "told that the PC is closed", |machine| machine.closed && machine.copy).await;
    assert!(listed[0].online);

    // The hub answers itself: the machine is not asked at all.
    let mut copy = Asking::of(soon(window.open(pc.id())).await.unwrap());
    assert_eq!(copy.channel.welcome.capabilities, ["mirror"]);
    assert_eq!(copy.refused(json!({"send": {"thread": "t-plain", "text": "go on"}})).await, CLOSED);
    assert!(
        tokio::time::timeout(Duration::from_millis(300), machine.session.incoming()).await.is_err(),
        "the machine was asked"
    );

    // A turn runs on the machine. The window, subscribed from the middle,
    // gets every new event as it is stored: in order, each once, none
    // twice with what `subscribed` carried; and the changed summary.
    let more: Vec<String> = (8..=407).map(|seq| ai(seq, &format!("line {seq}"))).collect();
    let (first, rest) = more.split_at(100);
    machine.events("t-plain", 7, first).await;
    let sending = {
        let line = machine.line.clone();
        let rest: Vec<String> = rest.to_vec();
        tokio::spawn(async move {
            for (batch, events) in rest.chunks(20).enumerate() {
                let after = 107 + batch as u64 * 20;
                let events = events.iter().map(|text| as_is(text)).collect();
                assert!(line.send(&Up::MirrorEvents { thread: "t-plain".into(), after, events }));
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
    };
    let read = copy.ok(json!({"thread_subscribe": {"thread": "t-plain", "from_seq": 50}})).await;
    let mut numbers: Vec<u64> = read["subscribed"]["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|event| event["seq"].as_u64().unwrap())
        .collect();
    assert_eq!(numbers.first(), Some(&50));
    assert!(numbers.len() >= 58, "what was stored before is in the answer");
    soon(sending).await.unwrap();
    let working = summary("t-plain", "Fix the login page", 9, json!({"status": "running"}));
    machine.changed("t-plain", &working);
    // Another thread's events are not this window's; its summary is.
    machine.events("t-pinned", 2, &[ai(3, "not subscribed")]).await;
    let other = summary("t-pinned", "Release notes, again", 9, json!({"pinned": true}));
    machine.changed("t-pinned", &other);
    soon(async {
        while !copy.notes.iter().any(|note| note["thread"]["meta"]["title"] == "Release notes, again") {
            copy.frame().await.expect("the channel closed");
        }
    })
    .await;
    numbers.extend(copy.said_events("t-plain"));
    assert_eq!(numbers, (50..=407).collect::<Vec<u64>>(), "every event once, in order");
    assert!(copy.said_events("t-pinned").is_empty());
    let summaries: Vec<&Value> = copy.notes.iter().filter_map(|note| note.get("thread")).collect();
    assert_eq!(*summaries[0], serde_json::from_str::<Value>(&working).unwrap());
    assert_eq!(summaries.len(), 2);
    let said = copy.notes.iter().find(|note| note["event"]["event"]["seq"] == 407).unwrap();
    assert_eq!(said["event"]["event"], serde_json::from_str::<Value>(&more[399]).unwrap());
    // Unsubscribed, nothing more of that thread is said.
    assert_eq!(copy.ok(json!({"thread_unsubscribe": {"thread": "t-plain"}})).await, "ok");
    machine.events("t-plain", 407, &[ai(408, "after unsubscribing")]).await;
    machine.changed("t-sub", &summary("t-sub", "Reviewer, done", 9, json!({"parent": "t-plain"})));
    soon(async {
        while !copy.notes.iter().any(|note| note["thread"]["meta"]["title"] == "Reviewer, done") {
            copy.frame().await.expect("the channel closed");
        }
    })
    .await;
    assert_eq!(copy.said_events("t-plain").last(), Some(&407));

    // The copy of a thread the window reads is thrown away and sent again:
    // the channel is closed with a sentence, and the next one reads what is
    // there by then. A thread nobody reads here does not close anything.
    copy.ok(json!({"thread_subscribe": {"thread": "t-pinned", "from_seq": 0}})).await;
    assert!(machine.line.send(&Up::MirrorReset { thread: "t-sub".into() }));
    machine.events("t-sub", 0, &story.sub_events).await;
    assert_eq!(copy.titles(false).await.len(), 3);
    assert!(machine.line.send(&Up::MirrorReset { thread: "t-pinned".into() }));
    assert_eq!(copy.closed().await, "Connect's copy of PC's conversations is being brought up to date.");
    machine.events("t-pinned", 0, &story.pinned_events).await;
    let mut copy = Asking::of(soon(window.open(pc.id())).await.unwrap());
    let again = copy.ok(json!({"thread_subscribe": {"thread": "t-pinned", "from_seq": 2}})).await;
    assert_eq!(again["subscribed"]["events"], Value::Array(values(&story.pinned_events[1..])));

    // The machine going away leaves the channel to its copy open: it is
    // off now, and says so.
    drop(machine);
    machines(&window, "told that the PC is off", |machine| !machine.online && !machine.closed).await;
    assert_eq!(copy.refused(json!("settings")).await, OFF);
    // Back, still closed: the channel stays, and says closed again.
    let mut machine = Pc::start(&pc, |options| options.mirror_only = true).await;
    machines(&window, "told that the PC is closed", |machine| machine.online && machine.closed).await;
    assert_eq!(copy.refused(json!("settings")).await, CLOSED);

    // The switch goes back: everyone is told, the channel to the copy is
    // closed with a sentence, and the next one is the machine's own.
    machine.session.mirror_only(false);
    assert_eq!(copy.closed().await, "PC is open to other devices again.");
    machines(&window, "told that the PC is open", |machine| machine.online && !machine.closed).await;
    let (ours, theirs) = channel(&window, &mut machine.session, pc.id()).await;
    assert_eq!(ours.welcome.capabilities, ["terminals"]);
    // And closed again, while it is connected.
    machine.session.mirror_only(true);
    machines(&window, "told that the PC is closed", |machine| machine.closed).await;
    drop((ours, theirs));
    let copy = soon(window.open(pc.id())).await.unwrap();
    assert_eq!(copy.welcome.capabilities, ["mirror"]);

    // A window cannot say a machine is closed, nor another machine for it.
    let mut odd = raw(server.port).await;
    let more = json!({"mirror_only": true});
    hello_by_hand(&mut odd, Kind::Window, laptop.id(), more, &laptop.key, &server.key.public()).await;
    assert!(raw_next(&mut odd).await.unwrap().get("welcome").is_some());
    machine.session.mirror_only(false);
    machines(&window, "told that the PC is open", |machine| !machine.closed).await;
    raw_send(&mut odd, json!({"mirror_only": {"on": true}})).await;
    raw_send(&mut odd, json!({"ask": {"id": 1, "what": "devices"}})).await;
    assert!(raw_next(&mut odd).await.unwrap().get("machines").is_some(), "the last change of the list");
    assert!(raw_next(&mut odd).await.unwrap().get("answer").is_some(), "the hub read all of it");
    let State::Up { machines: now, .. } = window.now() else { panic!() };
    assert!(!now[0].closed, "a window closed a machine");
    server.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_thread_deleted_on_the_machine_is_said_to_a_window_reading_the_copy() {
    let server = Server::start("copy-deleted").await;
    let pc = server.device("PC", true, false).await;
    let laptop = server.device("Laptop", false, false).await;
    let window = laptop.session(Kind::Window).await;
    let story = story();
    let mut machine = Pc::start(&pc, |options| options.mirror_only = true).await;
    story.told_by(&mut machine).await;
    machines(&window, "told that the PC is closed", |machine| machine.closed && machine.copy).await;
    let mut copy = Asking::of(soon(window.open(pc.id())).await.unwrap());
    copy.ok(json!({"thread_subscribe": {"thread": "t-plain", "from_seq": 0}})).await;

    // The plain thread was deleted on the machine, with its sub-agent's:
    // its link lists what is left. The window is told as the machine's own
    // engine tells it, once per thread.
    machine.list(&[("t-pinned", &story.pinned), ("t-archived", &story.archived)]).await;
    let deleted = |copy: &Asking| -> Vec<Value> {
        copy.notes.iter().filter(|note| note.get("thread_deleted").is_some()).cloned().collect()
    };
    soon(async {
        while deleted(&copy).len() < 2 {
            copy.frame().await.expect("the channel closed");
        }
    })
    .await;
    let mut said = deleted(&copy);
    said.sort_by_key(|note| note["thread_deleted"]["thread"].as_str().unwrap().to_string());
    assert_eq!(
        said,
        [json!({"thread_deleted": {"thread": "t-plain"}}), json!({"thread_deleted": {"thread": "t-sub"}})]
    );
    let mut titles = copy.titles(true).await;
    titles.sort();
    assert_eq!(titles, ["Old heron work", "Release notes"]);
    // Nothing more of the deleted thread comes, and the channel stays open.
    machine.changed("t-pinned", &summary("t-pinned", "Release notes, again", 9, json!({"pinned": true})));
    soon(async {
        while !copy.notes.iter().any(|note| note["thread"]["meta"]["title"] == "Release notes, again") {
            copy.frame().await.expect("the channel closed");
        }
    })
    .await;
    assert!(copy.said_events("t-plain").is_empty());
    assert_eq!(deleted(&copy).len(), 2);
    server.end().await;
}

// ───────────────────────── as before this task ─────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn without_a_copy_everything_is_as_it_was() {
    // A hub that keeps no copies: what lies in its folder is not read.
    let mut server = Server::start_with("copy-none", |options| options.mirror = false).await;
    let pc = server.device("PC", true, false).await;
    let laptop = server.device("Laptop", false, false).await;
    let story = story();
    let left = server.paths.connect_mirror_dir().join(pc.id()).join("t-plain");
    std::fs::create_dir_all(&left).unwrap();
    std::fs::write(left.join("thread.json"), &story.plain).unwrap();
    std::fs::write(left.join("events.jsonl"), format!("{}\n", story.plain_events[0])).unwrap();
    let window = laptop.session(Kind::Window).await;
    let State::Up { machines: listed, .. } = window.now() else { panic!() };
    assert!(!listed[0].copy && !listed[0].closed);
    let refused = window.open(pc.id()).await.err().unwrap();
    assert_eq!(refused.to_string(), "PC is not connected right now.");
    // A machine that says it only keeps a copy is asked all the same, and
    // its own sentence reaches the window.
    let mut machine = pc.session(Kind::Machine).await;
    machine.mirror_only(true);
    let sentence = "PC is closed to other devices right now. Nothing there can be opened from outside.";
    let (opened, ()) = soon(async {
        tokio::join!(window.open(pc.id()), async { machine.incoming().await.unwrap().refuse(sentence) })
    })
    .await;
    assert_eq!(opened.err().unwrap().to_string(), sentence);
    drop((machine, window));
    server.stop().await;

    // The same hub keeping copies. A link from before `mirror_only` says
    // nothing and refuses the `open` itself: its sentence reaches the
    // window, although there is a copy.
    server.options.mirror = true;
    server.options.port = Some(server.port);
    server.hub = Some(
        soon(async {
            loop {
                match hub::start(server.options.clone()).await {
                    Ok(hub) => break hub,
                    Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
                }
            }
        })
        .await,
    );
    let window = laptop.session(Kind::Window).await;
    machines(&window, "told of the copy", |machine| machine.copy && !machine.online).await;
    let mut machine = pc.session(Kind::Machine).await;
    machines(&window, "told that the PC is on", |machine| machine.online).await;
    let (opened, ()) = soon(async {
        tokio::join!(window.open(pc.id()), async { machine.incoming().await.unwrap().refuse(sentence) })
    })
    .await;
    assert_eq!(opened.err().unwrap().to_string(), sentence);
    // A machine of which nothing is held, off: refused as it always was.
    let other = server.device("Tower", true, false).await;
    let refused = window.open(other.id()).await.err().unwrap();
    assert_eq!(refused.to_string(), "Tower is not connected right now.");
    // And what a hub from before this task says of its machines is read.
    let old: Machine = serde_json::from_value(json!({"id": "d_1", "name": "PC", "online": true})).unwrap();
    assert!(!old.copy && !old.closed);
    server.end().await;
}

// ───────────────────────── long histories ─────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_history_of_several_megabytes_is_read_whole() {
    let server = Server::start("copy-long").await;
    let pc = server.device("PC", true, false).await;
    let laptop = server.device("Laptop", false, true).await;
    let mut machine = Pc::start(&pc, |_| {}).await;
    let long = summary("t-long", "A long one", 5, json!({}));
    machine.list(&[("t-long", &long)]).await;
    // 7 MiB in six events, each too long for a batch of its own kind, and
    // a few short ones around them.
    let mut events = vec![user(1, "start")];
    for seq in 2..=7 {
        let letter = char::from(b'a' + seq as u8);
        events.push(ai(seq, &letter.to_string().repeat(1_300_000 + seq as usize)));
    }
    events.push(user(8, "end é"));
    for (index, event) in events.iter().enumerate() {
        machine.events("t-long", index as u64, std::slice::from_ref(event)).await;
    }
    drop(machine);
    let window = laptop.session(Kind::Window).await;
    machines(&window, "told that the PC is off", |machine| !machine.online && machine.copy).await;
    let mut copy = Asking::of(soon(window.open(pc.id())).await.unwrap());
    let (read, text) = copy.ask_text(json!({"thread_subscribe": {"thread": "t-long", "from_seq": 0}})).await;
    assert!(text.len() > 7 * 1024 * 1024, "{} bytes", text.len());
    assert_eq!(read["ok"]["subscribed"]["events"], Value::Array(values(&events)));
    let tail = copy.ok(json!({"thread_subscribe": {"thread": "t-long", "from_seq": 7}})).await;
    assert_eq!(tail["subscribed"]["events"], Value::Array(values(&events[6..])));
    server.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_long_search_does_not_hold_up_the_storing() {
    let mut server = Server::start("copy-search").await;
    let big = server.device("Tower", true, false).await;
    let pc = server.device("PC", true, false).await;
    let laptop = server.device("Laptop", false, true).await;
    server.stop().await;
    // Much to read, written while the hub is stopped: 24 threads of 1 MiB.
    let dir = server.paths.connect_mirror_dir().join(big.id());
    for thread in 0..24 {
        let id = format!("t-{thread:02}");
        std::fs::create_dir_all(dir.join(&id)).unwrap();
        std::fs::write(dir.join(&id).join("thread.json"), summary(&id, "Much", 5, json!({}))).unwrap();
        let mut lines = String::new();
        for seq in 1..=100 {
            lines.push_str(&ai(seq, &format!("{thread} {seq} {}", "lorem ipsum ".repeat(850))));
            lines.push('\n');
        }
        std::fs::write(dir.join(&id).join("events.jsonl"), lines).unwrap();
    }
    server.options.port = Some(server.port);
    server.hub = Some(
        soon(async {
            loop {
                match hub::start(server.options.clone()).await {
                    Ok(hub) => break hub,
                    Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
                }
            }
        })
        .await,
    );
    let window = laptop.session(Kind::Window).await;
    machines(&window, "told of the copy", |machine| machine.name == "Tower" && machine.copy).await;
    let mut machine = Pc::start(&pc, |_| {}).await;
    let live = summary("t-live", "Live", 5, json!({}));
    machine.list(&[("t-live", &live)]).await;
    machine.events("t-live", 0, &[user(1, "before")]).await;

    let mut copy = Asking::of(soon(window.open(big.id())).await.unwrap());
    let started = tokio::time::Instant::now();
    copy.channel
        .send(&json!({"id": 1, "req": {"search": {"query": "not-in-there", "include_archived": true}}}))
        .unwrap();
    // While it reads, a machine's batches are stored at once, and the
    // same channel still answers.
    tokio::time::sleep(Duration::from_millis(50)).await;
    let mut slowest = Duration::ZERO;
    for seq in 2..=6 {
        let sent = tokio::time::Instant::now();
        machine.events("t-live", seq - 1, &[ai(seq, "while the search runs")]).await;
        slowest = slowest.max(sent.elapsed());
    }
    let stored_after = started.elapsed();
    copy.channel.send(&json!({"id": 2, "req": {"thread_list": {}}})).unwrap();
    let (first, _) = copy.frame().await.unwrap();
    assert_eq!(first["response"]["id"], 2, "the list is answered while the search still reads");
    let (found, _) = copy.frame().await.unwrap();
    let searched = started.elapsed();
    assert_eq!(found["response"], json!({"id": 1, "ok": {"search_hits": []}}));
    assert!(slowest < Duration::from_secs(1), "a batch took {slowest:?} to be stored");
    assert!(
        stored_after < searched,
        "the search ({searched:?}) was over before the batches were stored ({stored_after:?})"
    );
    server.end().await;
}
