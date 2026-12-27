//! Reading Octet Connect's copy of a machine that cannot answer itself,
//! the whole way from real engines: two scratch Octets on this computer
//! (see `common::connect`), S playing the server (the hub and a machine)
//! and P the PC, with the stand-in agent. A window on S asks P's engine,
//! then P is stopped and the same questions are asked of the copy the hub
//! on S keeps; and P is set to *only keep a copy* while a turn runs on it.
//!
//! (What a copy does with every kind of request, with devices that may
//! only look or were removed, with long histories and long searches is
//! tried against the same hub in `octet-connect/src/tests/copy.rs`.)
//! No internet, no Tailscale, no real key store.

mod common;

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use common::connect::*;
use common::*;
use octet_connect::{Channel, Machine, Remote, RemoteEvent, RemoteOptions, Session, State};
use octet_core::event::EventKind;
use octet_core::paths::Paths;
use octet_core::proto::{ConnectAccess, Request, Response};
use serde_json::{json, Value};

/// The stored events in a file, parsed, in order.
fn stored(file: &Path) -> Vec<Value> {
    let Ok(text) = std::fs::read_to_string(file) else { return Vec::new() };
    text.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|value| value.get("seq").is_some_and(Value::is_u64))
        .collect()
}

/// What is not yet the same between a machine's threads and the hub's
/// copy of them; `None` when the copy is the machine's own.
async fn difference(hub: &Paths, machine: &Harness, device: &str) -> Option<String> {
    let copies = hub.connect_mirror_dir().join(device);
    let threads = machine.client.threads(true).await.unwrap();
    for thread in &threads {
        let id = &thread.meta.id;
        let own = stored(&machine.paths.events_file(id));
        let theirs = stored(&copies.join(id).join("events.jsonl"));
        if own != theirs {
            return Some(format!("thread {id}: {} events here, {} in the copy", own.len(), theirs.len()));
        }
        let summary = std::fs::read_to_string(copies.join(id).join("thread.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok());
        if summary != Some(serde_json::to_value(thread).unwrap()) {
            return Some(format!("thread {id}: its summary in the copy is not the engine's"));
        }
    }
    let listed: BTreeSet<String> = threads.iter().map(|thread| thread.meta.id.clone()).collect();
    let kept: BTreeSet<String> = std::fs::read_dir(&copies)
        .map(|entries| {
            entries.flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).collect()
        })
        .unwrap_or_default();
    (listed != kept).then(|| format!("the copy has {} threads, the machine {}", kept.len(), listed.len()))
}

/// Wait until the hub's copy of this machine's conversations is its own.
async fn copied(hub: &Paths, machine: &Harness, device: &str) {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        let Some(different) = difference(hub, machine, device).await else { return };
        assert!(
            tokio::time::Instant::now() < deadline,
            "the copy never became the machine's own: {different}"
        );
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

/// Wait until the window is told this of a machine.
async fn told(session: &Session, device: &str, what: &str, wanted: impl Fn(&Machine) -> bool) {
    let mut state = session.state();
    let reached = tokio::time::timeout(
        PATIENCE,
        state.wait_for(|state| {
            matches!(state, State::Up { machines, .. }
                if machines.iter().any(|machine| machine.id == device && wanted(machine)))
        }),
    )
    .await;
    assert!(matches!(reached, Ok(Ok(_))), "the window was never told that {what}: {:?}", session.now());
}

/// A window's channel, asked in the engine's protocol as JSON, so that
/// answers can be compared as they came.
struct Asking {
    channel: Channel,
    next: u64,
    /// What was said unasked, in the order it came.
    notes: Vec<Value>,
}

impl Asking {
    async fn open(session: &Session, machine: &str) -> Asking {
        let channel = tokio::time::timeout(PATIENCE, session.open(machine))
            .await
            .expect("the hub did not answer")
            .expect("the machine was not opened");
        Asking { channel, next: 0, notes: Vec::new() }
    }

    /// The next frame; what is said unasked is kept. `None`: it closed.
    async fn frame(&mut self) -> Option<Value> {
        let text = tokio::time::timeout(PATIENCE, self.channel.next())
            .await
            .unwrap_or_else(|_| panic!("nothing came through the channel for {PATIENCE:?}"))?;
        let value: Value = serde_json::from_str(&text).unwrap();
        if let Some(note) = value.get("notify") {
            self.notes.push(note.clone());
        }
        Some(value)
    }

    /// Ask, and give the answer without its number: `{"ok": …}` or `{"err": …}`.
    async fn ask(&mut self, req: &Value) -> Value {
        self.next += 1;
        let id = self.next;
        self.channel.send(&json!({"id": id, "req": req})).unwrap();
        loop {
            let frame = self.frame().await.unwrap_or_else(|| panic!("closed: {:?}", self.channel.why()));
            if frame["response"]["id"] == id {
                let mut answer = frame["response"].clone();
                answer.as_object_mut().unwrap().remove("id");
                return answer;
            }
        }
    }

    /// Wait until the channel closes, and say why.
    async fn closed(mut self) -> String {
        while self.frame().await.is_some() {}
        self.channel.why().unwrap().to_string()
    }
}

/// The messages a person sent in a thread, as its own file has them.
fn sent_there(paths: &Paths, thread: &str) -> Vec<String> {
    stored(&paths.events_file(thread))
        .iter()
        .filter(|event| event["kind"]["type"] == "user_message")
        .map(|event| event["kind"]["text"].as_str().unwrap_or_default().to_string())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pc_that_is_off_is_read_from_connects_copy() {
    let mut two = Two::start("copy").await;
    let hub = two.s.paths.clone();
    let pc = joined(&two.p.paths).device;
    let (s, p) = (&mut two.s, &mut two.p);
    p.account("claude", "main").await;
    p.account("codex", "work").await;

    // The PC's threads: a plain one, one in which a message was gone back
    // on, a pinned one, an archived one, one that started a sub-agent, and
    // one with a word only in its title.
    let plain = p.thread().await;
    p.ask(&plain, "the heron flies at dusk").await;
    p.ask(&plain, "and the heron sleeps at noon").await;
    let rewound = p.thread().await;
    p.ask(&rewound, "otters first").await;
    p.ask(&rewound, "badgers second, never to be found").await;
    p.wait_idle(&rewound).await;
    let points = p.client.rewind_points(&rewound).await.unwrap();
    let point = points.iter().find(|point| point.text.contains("badgers")).expect("no point to go back to");
    p.client.rewind(&rewound, point.seq, false).await.unwrap();
    p.until(&rewound, |kind| matches!(kind, EventKind::Rewound { .. })).await;
    let pinned = p.thread().await;
    p.ask(&pinned, "a pinned heron").await;
    p.client.pin(&pinned, true).await.unwrap();
    let archived = p.thread().await;
    p.ask(&archived, "an archived heron").await;
    p.wait_idle(&archived).await;
    p.client.archive(&archived, true).await.unwrap();
    let catalog = p.client.catalog(false).await.unwrap();
    let parent =
        p.client.create_thread(&p.project, catalog[0].default_target(), None, None).await.unwrap().meta.id;
    p.client.subscribe(&parent, 0).await.unwrap();
    p.ask(&parent, "[delegate:code-reviewer:codex] look at the heron").await;
    let titled = p.thread().await;
    p.client.rename(&titled, "Zebra crossing plans").await.unwrap();
    for thread in [&plain, &rewound, &pinned, &archived, &parent] {
        p.wait_idle(thread).await;
    }
    let threads = p.client.threads(true).await.unwrap();
    assert_eq!(threads.len(), 7, "six threads and a sub-agent's");
    let middle = stored(&p.paths.events_file(&plain)).len() as u64 / 2;
    assert!(middle > 1);

    let questions: Vec<Value> = vec![
        json!({"thread_list": {"include_archived": false}}),
        json!({"thread_list": {"include_archived": true}}),
        json!({"thread_subscribe": {"thread": plain, "from_seq": 0}}),
        json!({"thread_subscribe": {"thread": plain, "from_seq": middle}}),
        json!({"thread_subscribe": {"thread": rewound, "from_seq": 0}}),
        json!({"thread_subscribe": {"thread": parent, "from_seq": 3}}),
        json!({"thread_subscribe": {"thread": "no-such-thread", "from_seq": 0}}),
        json!({"search": {"query": "heron", "include_archived": false}}),
        json!({"search": {"query": "HERON  noon", "include_archived": true}}),
        json!({"search": {"query": "heron", "include_archived": true}}),
        json!({"search": {"query": "zebra", "include_archived": false}}),
        json!({"search": {"query": "badgers", "include_archived": true}}),
        json!({"search": {"query": "otters", "include_archived": true}}),
        json!({"search": {"query": "nowhere-to-be-found-71c", "include_archived": true}}),
        json!({"thread_unsubscribe": {"thread": plain}}),
    ];

    // A window on the server asks the PC's own engine. Opening a thread
    // there is looking at it, which marks it as read: so everything is
    // opened once first, and the answers are taken when nothing changes
    // any more and the copy is the machine's own.
    let session = window(&s.paths);
    session.up().await.unwrap();
    told(&session, &pc, "the PC is on", |machine| machine.online && !machine.closed).await;
    let mut there = Asking::open(&session, &pc).await;
    assert!(!there.channel.welcome.capabilities.iter().any(|name| name == "mirror"));
    for question in &questions {
        there.ask(question).await;
    }
    copied(&hub, p, &pc).await;
    let mut from_the_machine = Vec::new();
    for question in &questions {
        from_the_machine.push(there.ask(question).await);
    }
    assert_eq!(difference(&hub, p, &pc).await, None, "asking changed something on the PC");
    // (The questions are worth asking: there is something to find.)
    let hits = |answer: &Value| answer["ok"]["search_hits"].as_array().map(Vec::len);
    assert_eq!(from_the_machine[0]["ok"]["threads"].as_array().unwrap().len(), 6);
    assert_eq!(from_the_machine[1]["ok"]["threads"].as_array().unwrap().len(), 7);
    assert_eq!(from_the_machine[0]["ok"]["threads"][0]["meta"]["id"], pinned.as_str(), "pinned ones first");
    assert!(from_the_machine[2]["ok"]["subscribed"]["events"].as_array().unwrap().len() > 3);
    assert_eq!(from_the_machine[3]["ok"]["subscribed"]["events"][0]["seq"], middle);
    assert_eq!(from_the_machine[6], json!({"err": "There is no such thread."}));
    assert!(hits(&from_the_machine[7]).unwrap() >= 4, "{}", from_the_machine[7]);
    assert!(hits(&from_the_machine[9]) > hits(&from_the_machine[7]), "archived ones only when asked");
    assert_eq!(from_the_machine[10]["ok"]["search_hits"][0]["thread"], titled.as_str(), "a word in a title");
    assert_eq!(from_the_machine[10]["ok"]["search_hits"][0]["seq"], Value::Null);
    assert_eq!(hits(&from_the_machine[11]), Some(0), "what was gone back on is not found");
    assert!(hits(&from_the_machine[12]).unwrap() >= 1);
    assert_eq!(hits(&from_the_machine[13]), Some(0));

    // The PC's Octet is stopped: its engine, and with it its link.
    assert!(octet_engine::stop_engine(&p.paths, false).await.unwrap());
    soon("the PC's link to end", || async { link_gone(&p.paths) }).await;
    // (Its link says so as it ends, or the hub does when the link is gone.)
    let why = there.closed().await;
    assert!(why == "PC's Octet was stopped or is starting again." || why == "PC went away.", "{why}");
    told(&session, &pc, "the PC is off and has a copy", |machine| !machine.online && machine.copy).await;

    // The same questions through a new channel: Connect answers from its
    // copy, as an engine that only reads, and says the same. Nothing is
    // left out of the comparison but each answer's number.
    let mut copy = Asking::open(&session, &pc).await;
    assert_eq!(copy.channel.welcome.capabilities, ["mirror"]);
    assert_eq!(copy.channel.welcome.version, octet_core::version());
    for (question, said) in questions.iter().zip(&from_the_machine) {
        assert_eq!(&copy.ask(question).await, said, "{question}");
    }
    let off = "PC is off. Connect's copy of its conversations can only be read.";
    assert_eq!(copy.ask(&json!({"send": {"thread": plain, "text": "not this"}})).await, json!({"err": off}));
    assert_eq!(copy.ask(&json!("settings")).await, json!({"err": off}));
    drop(copy);

    // A window that stays reads the copy too, and what it asks to be
    // changed there comes back at once with the sentence.
    let (remote, mut events) = Remote::start(&session, &pc, RemoteOptions::default());
    let Some(RemoteEvent::Up(welcome)) = tokio::time::timeout(PATIENCE, events.recv()).await.unwrap() else {
        panic!("the copy was not opened")
    };
    assert_eq!(welcome.capabilities, ["mirror"]);
    let Ok(Response::Subscribed { events: history, .. }) =
        remote.request(Request::ThreadSubscribe { thread: plain.clone(), from_seq: 0 }).await
    else {
        panic!("the copy did not give the history")
    };
    assert_eq!(history.len(), stored(&p.paths.events_file(&plain)).len());
    let before = sent_there(&p.paths, &plain);
    let refused = remote
        .request(Request::Send {
            thread: plain.clone(),
            text: "this must never reach the PC".into(),
            attachments: Vec::new(),
            wait_for_helpers: false,
            from_thread: None,
            from_title: None,
        })
        .await;
    assert_eq!(refused.unwrap_err(), off);

    // The PC comes back: the owner is told down, with the hub's sentence,
    // and then up on the PC's own engine, without a wait in between.
    p.reconnect().await;
    let Some(RemoteEvent::Down(why)) = tokio::time::timeout(PATIENCE, events.recv()).await.unwrap() else {
        panic!("the copy's connection was not closed")
    };
    assert_eq!(why, "PC is on again.");
    let down = tokio::time::Instant::now();
    let Some(RemoteEvent::Up(welcome)) = tokio::time::timeout(PATIENCE, events.recv()).await.unwrap() else {
        panic!("the PC was not opened again")
    };
    assert!(down.elapsed() < Duration::from_secs(2), "back on the PC only after {:?}", down.elapsed());
    assert!(welcome.capabilities.iter().any(|name| name == "request_ids"), "{welcome:?}");
    // On the PC itself again: a request that changes something is done.
    let renamed = remote
        .request(Request::Rename { thread: titled.clone(), title: "Zebra, renamed from afar".into() })
        .await;
    assert!(renamed.is_ok(), "{renamed:?}");
    // What the copy refused was not kept and delivered behind the
    // person's back: the thread on the PC has no new message.
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(sent_there(&p.paths, &plain), before);
    assert!(!std::fs::read_to_string(p.paths.events_file(&plain)).unwrap().contains("never reach the PC"));
    drop(remote);
    drop(session);

    two.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pc_that_only_keeps_a_copy_is_read_from_it_while_it_works() {
    let mut two = Two::start("copy-only").await;
    let hub = two.s.paths.clone();
    let pc = joined(&two.p.paths).device;
    let (s, p) = (&mut two.s, &mut two.p);
    p.account("claude", "main").await;
    let thread = p.thread().await;
    p.ask(&thread, "said before the PC was closed").await;
    p.wait_idle(&thread).await;
    copied(&hub, p, &pc).await;

    let session = window(&s.paths);
    session.up().await.unwrap();
    told(&session, &pc, "the PC is on", |machine| machine.online && !machine.closed && machine.copy).await;
    let own = Asking::open(&session, &pc).await;
    assert!(!own.channel.welcome.capabilities.iter().any(|name| name == "mirror"));

    // The PC is set to only keep a copy: its link closes what was open,
    // everyone is told, and the next `open` is answered from the copy.
    let mut settings = p.client.settings().await.unwrap();
    settings.connect = ConnectAccess::Copy;
    p.client.set_settings(settings.clone()).await.unwrap();
    let why = own.closed().await;
    assert!(why.starts_with("PC is closed to other devices right now."), "{why}");
    told(&session, &pc, "the PC is closed", |machine| machine.online && machine.closed).await;
    let mut copy = Asking::open(&session, &pc).await;
    assert_eq!(copy.channel.welcome.capabilities, ["mirror"]);
    let read = copy.ask(&json!({"thread_subscribe": {"thread": thread, "from_seq": 0}})).await;
    let mut events: Vec<Value> = read["ok"]["subscribed"]["events"].as_array().unwrap().clone();
    assert_eq!(events, stored(&p.paths.events_file(&thread)));
    let closed =
        "PC is closed to other devices right now. Connect's copy of its conversations can only be read.";
    assert_eq!(copy.ask(&json!({"send": {"thread": thread, "text": "no"}})).await, json!({"err": closed}));

    // A turn runs on the PC, started at the PC itself. The window gets
    // every stored event as a notice: in order, each once, none missing;
    // and the changed summary.
    p.ask(&thread, "[slow] said at the PC while it only keeps a copy").await;
    p.ask(&thread, "and once more").await;
    p.wait_idle(&thread).await;
    copied(&hub, p, &pc).await;
    let own_events = stored(&p.paths.events_file(&thread));
    let last = own_events.last().unwrap()["seq"].clone();
    let summary = serde_json::to_value(p.snapshot(&thread).await).unwrap();
    let all_said = |copy: &Asking| {
        copy.notes.iter().any(|note| note["event"]["event"]["seq"] == last)
            && copy.notes.iter().rev().find_map(|note| note.get("thread")) == Some(&summary)
    };
    while !all_said(&copy) {
        copy.frame().await.expect("the channel to the copy closed");
    }
    for note in &copy.notes {
        if let Some(said) = note.get("event") {
            assert_eq!(said["thread"], thread.as_str());
            events.push(said["event"].clone());
        }
    }
    assert!(events.len() > own_events.len() / 2 + 2, "most of it came as notices");
    assert_eq!(events, own_events, "every event once, in order, as the PC stored it");
    assert_eq!(sent_there(&p.paths, &thread).len(), 3, "nothing from outside was sent there");

    // The switch goes back: the channel to the copy is closed with a
    // sentence, and the next one is the PC's own engine.
    settings.connect = ConnectAccess::Everything;
    p.client.set_settings(settings).await.unwrap();
    assert_eq!(copy.closed().await, "PC is open to other devices again.");
    told(&session, &pc, "the PC is open again", |machine| machine.online && !machine.closed).await;
    let mut own = Asking::open(&session, &pc).await;
    assert!(own.channel.welcome.capabilities.iter().any(|name| name == "request_ids"));
    let status = own.ask(&json!("status")).await;
    assert!(status["ok"]["status"].is_object(), "{status}");
    drop(own);
    drop(session);

    two.finish().await;
}
