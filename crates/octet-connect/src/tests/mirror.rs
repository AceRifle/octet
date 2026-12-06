//! The mirror: the hub's copy of every machine's conversations.
//!
//! First by hand (a machine's session saying the mirror's messages one by
//! one), then with the link's own follower (`follow::run`) reading thread
//! files in a scratch home, against the real hub. The engine's side of the
//! follower (the list of threads, changed summaries) is in the test's
//! hands.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use octet_core::proto::ThreadSnapshot;
use serde_json::value::RawValue;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

use super::*;
use crate::client::{MirrorLine, MirrorSaid};
use crate::follow::{self, Heard, Pace};
use crate::mirror::{Mirror, Size, Stored};
use crate::wire::MirrorThread;

// ───────────────────────── helpers ─────────────────────────

fn snapshot(id: &str, title: &str, working: bool) -> ThreadSnapshot {
    serde_json::from_value(json!({"meta": {
        "id": id, "title": title, "project_dir": "/projects/x",
        "target": {"provider": "claude", "model": "m"},
        "status": if working { "running" } else { "idle" },
        "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z",
    }}))
    .unwrap()
}

fn event(seq: u64, text: &str) -> String {
    format!(r#"{{"seq":{seq},"ts":"2026-01-01T00:00:00Z","kind":{{"type":"info","text":"{text}"}}}}"#)
}

fn as_is(text: &str) -> Box<RawValue> {
    RawValue::from_string(text.to_string()).unwrap()
}

fn listed(id: &str, title: &str) -> MirrorThread {
    MirrorThread { id: id.into(), snapshot: as_is(&json!({"meta": {"id": id, "title": title}}).to_string()) }
}

fn events(thread: &str, after: u64, texts: &[String]) -> Up {
    Up::MirrorEvents { thread: thread.into(), after, events: texts.iter().map(|text| as_is(text)).collect() }
}

/// Add stored events `from..=to` to a thread's own file, as a runner does.
fn write_events(home: &Paths, thread: &str, from: u64, to: u64, text: &str) {
    let file = home.events_file(thread);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let mut lines = String::new();
    for seq in from..=to {
        lines.push_str(&event(seq, &format!("{text} {seq}")));
        lines.push('\n');
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
        .unwrap()
        .write_all(lines.as_bytes())
        .unwrap();
}

/// The stored events in a file, parsed, in order.
fn stored(file: &Path) -> Vec<Value> {
    let Ok(text) = std::fs::read_to_string(file) else { return Vec::new() };
    text.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|value| value.get("seq").is_some_and(Value::is_u64))
        .collect()
}

fn copy_dir(server: &Server, machine: &str, thread: &str) -> PathBuf {
    server.paths.connect_mirror_dir().join(machine).join(thread)
}

fn copy_of(server: &Server, machine: &str, thread: &str) -> PathBuf {
    copy_dir(server, machine, thread).join("events.jsonl")
}

fn summary_of(server: &Server, machine: &str, thread: &str) -> Option<Value> {
    let text = std::fs::read_to_string(copy_dir(server, machine, thread).join("thread.json")).ok()?;
    serde_json::from_str(&text).ok()
}

/// Until the hub's copy of a thread is the machine's own, event for event.
async fn same(server: &Server, machine: &str, home: &Paths, thread: &str) {
    let (theirs, own) = (copy_of(server, machine, thread), home.events_file(thread));
    // (Long histories are only read whole once they are as long as each other.)
    let lines =
        |file: &Path| std::fs::read(file).map(|bytes| bytes.split(|byte| *byte == b'\n').count()).ok();
    until(&format!("the copy of {thread} is the machine's own"), || {
        if lines(&theirs).is_none_or(|theirs| lines(&own).is_none_or(|own| theirs > own || theirs + 3 < own))
        {
            return false;
        }
        let own = stored(&own);
        !own.is_empty() && stored(&theirs) == own
    })
    .await;
    // Nothing twice, nothing missing: line `n` is event `n`.
    let numbers: Vec<u64> = stored(&theirs).iter().map(|event| event["seq"].as_u64().unwrap()).collect();
    assert_eq!(numbers, (1..=numbers.len() as u64).collect::<Vec<_>>());
    let lines = std::fs::read_to_string(&theirs).unwrap().lines().count();
    assert_eq!(lines, numbers.len(), "only stored events are in the copy");
}

async fn said(hub: &mut mpsc::UnboundedReceiver<MirrorSaid>) -> MirrorSaid {
    soon(hub.recv()).await.expect("the session is gone")
}

async fn have(hub: &mut mpsc::UnboundedReceiver<MirrorSaid>) -> BTreeMap<String, u64> {
    match said(hub).await {
        MirrorSaid::Have(threads) => threads,
        MirrorSaid::Ack { thread, seq } => {
            panic!("stored {thread} up to {seq}, where a refusal was expected")
        }
        _ => panic!("the connection changed"),
    }
}

async fn ack(hub: &mut mpsc::UnboundedReceiver<MirrorSaid>) -> (String, u64) {
    match said(hub).await {
        MirrorSaid::Ack { thread, seq } => (thread, seq),
        MirrorSaid::Have(threads) => panic!("not taken; the hub holds {threads:?}"),
        _ => panic!("the connection changed"),
    }
}

async fn connected(hub: &mut mpsc::UnboundedReceiver<MirrorSaid>) -> (Vec<String>, MirrorLine) {
    loop {
        if let MirrorSaid::Connected { capabilities, line } = said(hub).await {
            return (capabilities, line);
        }
    }
}

fn only(thread: &str, number: u64) -> BTreeMap<String, u64> {
    [(thread.to_string(), number)].into()
}

async fn size(server: &Server) -> Option<Size> {
    let Reply::Status(status) = server.ask(Question::Status).await.unwrap() else { panic!() };
    status.mirror
}

/// The same hub again, on the same port, over what is on disk.
async fn start_again(server: &mut Server) {
    let mut options = server.options.clone();
    options.port = Some(server.port);
    let hub = soon(async {
        loop {
            match hub::start(options.clone()).await {
                Ok(hub) => break hub,
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        }
    })
    .await;
    server.hub = Some(hub);
}

/// Every file under a folder, as paths from it with `/` between.
fn files_under(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    every_file(dir, &mut found);
    let mut names: Vec<String> = found
        .into_iter()
        .map(|(name, _)| Path::new(&name).strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/"))
        .collect();
    names.sort();
    names
}

// ───────────────────────── by hand ─────────────────────────

#[tokio::test]
async fn the_hub_stores_what_a_machine_sends_and_checks_it() {
    let mut server = Server::start("mirror-hand").await;
    let pc = server.device("PC", true, false).await;
    let mut session = pc.session(Kind::Machine).await;
    let mut hub = session.mirror().expect("a machine's session has a side for the mirror");
    assert!(session.mirror().is_none(), "it is taken once");
    let (capabilities, line) = connected(&mut hub).await;
    assert_eq!(capabilities, ["mirror", "shared", "grants", "app", "alerts"]);
    assert_eq!(size(&server).await, Some(Size::default()));

    // Listing: the hub says what it holds. A thread whose name cannot be
    // a folder's is not in the answer, and nothing is made for it.
    let threads = vec![listed("t1", "One"), listed("../x", "Out"), listed("t2", "Two")];
    assert!(line.send(&Up::MirrorThreads { threads }));
    assert_eq!(have(&mut hub).await, [("t1".to_string(), 0), ("t2".to_string(), 0)].into());
    assert_eq!(summary_of(&server, pc.id(), "t1").unwrap()["meta"]["title"], "One");

    // Events are stored as they were sent, one per line.
    let odd = r#"{"seq":2,  "kind":{"text":"spaces  and é stay"}}"#.to_string();
    assert!(line.send(&events("t1", 0, &[event(1, "a"), odd.clone(), event(3, "c")])));
    assert_eq!(ack(&mut hub).await, ("t1".to_string(), 3));
    let file = copy_of(&server, pc.id(), "t1");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        format!("{}\n{odd}\n{}\n", event(1, "a"), event(3, "c"))
    );

    // What does not follow the hub's own last number is not stored, and
    // the hub says what it holds.
    let before = std::fs::read(&file).unwrap();
    let refused: Vec<(&str, Up)> = vec![
        ("said again", events("t1", 0, &[event(1, "a")])),
        ("from too far on", events("t1", 4, &[event(5, "e")])),
        ("a gap at the start", events("t1", 3, &[event(5, "e")])),
        ("a gap inside", events("t1", 3, &[event(4, "d"), event(6, "f")])),
        ("the same number twice", events("t1", 3, &[event(4, "d"), event(4, "d")])),
        ("no number", events("t1", 3, &[r#"{"ts":"t","kind":{"type":"assistant_delta"}}"#.to_string()])),
        ("a number that is not whole", events("t1", 3, &[r#"{"seq":4.5}"#.to_string()])),
        ("a number as text", events("t1", 3, &[r#"{"seq":"4"}"#.to_string()])),
        ("not an object", events("t1", 3, &["[4]".to_string()])),
        ("more than one line", events("t1", 3, &["{\"seq\":4,\n\"x\":1}".to_string()])),
        ("too many at once", events("t1", 3, &(4..=260).map(|seq| event(seq, "m")).collect::<Vec<_>>())),
        (
            "too much at once",
            events("t1", 3, &[event(4, &"x".repeat(600_000)), event(5, &"x".repeat(600_000))]),
        ),
    ];
    for (what, message) in refused {
        assert!(line.send(&message));
        assert_eq!(have(&mut hub).await, only("t1", 3), "{what}");
        assert_eq!(std::fs::read(&file).unwrap(), before, "{what}");
    }
    // 256 events are a batch; one event longer than a batch travels alone.
    assert!(line.send(&events("t1", 3, &(4..=259).map(|seq| event(seq, "m")).collect::<Vec<_>>())));
    assert_eq!(ack(&mut hub).await.1, 259);
    assert!(line.send(&events("t1", 259, &[event(260, &"x".repeat(1_500_000))])));
    assert_eq!(ack(&mut hub).await.1, 260);
    assert_eq!(stored(&file).len(), 260);

    // A thread's name that leads elsewhere: refused, unanswered, and
    // nothing is written anywhere.
    for name in ["../x", "..", "a/b", r"a\b", "", "C:x"] {
        assert!(line.send(&events(name, 0, &[event(1, "out")])));
        assert!(line.send(&Up::MirrorThread { id: name.into(), snapshot: as_is("{}") }));
        assert!(line.send(&Up::MirrorReset { thread: name.into() }));
    }
    // (The answer to this comes after all of the above was dealt with.)
    assert!(line.send(&events("t2", 0, &[])));
    assert_eq!(ack(&mut hub).await, ("t2".to_string(), 0));
    let device = pc.id().to_string();
    let expected = vec![
        "connect/devices.json".to_string(),
        "connect/hub.json".to_string(),
        format!("connect/mirror/{device}/t1/events.jsonl"),
        format!("connect/mirror/{device}/t1/thread.json"),
        format!("connect/mirror/{device}/t2/thread.json"),
    ];
    assert_eq!(files_under(server.paths.root()), expected);

    // A window that says the mirror's messages changes nothing.
    let mut window = raw(server.port).await;
    hello_by_hand(&mut window, Kind::Window, pc.id(), json!({}), &pc.key, &server.key.public()).await;
    let welcome = raw_next(&mut window).await.unwrap();
    assert_eq!(welcome["welcome"]["capabilities"], json!(["mirror", "shared", "grants", "app", "alerts"]));
    raw_send(&mut window, json!({"mirror_events": {"thread": "t1", "after": 260, "events": [{"seq": 261}]}}))
        .await;
    raw_send(&mut window, json!({"mirror_events": {"thread": "t9", "after": 0, "events": [{"seq": 1}]}}))
        .await;
    raw_send(&mut window, json!({"mirror_reset": {"thread": "t1"}})).await;
    raw_send(
        &mut window,
        json!({"mirror_thread": {"id": "t1", "snapshot": {"meta": {"title": "Window's"}}}}),
    )
    .await;
    raw_send(&mut window, json!({"mirror_threads": {"threads": []}})).await;
    raw_send(&mut window, json!({"ask": {"id": 1, "what": "devices"}})).await;
    assert!(raw_next(&mut window).await.unwrap().get("answer").is_some(), "the hub read all of it");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(files_under(server.paths.root()), expected);
    assert_eq!(stored(&file).len(), 260);
    assert_eq!(summary_of(&server, pc.id(), "t1").unwrap()["meta"]["title"], "One");
    drop(window);

    // Another machine writes into its own folder, whatever it names.
    let laptop = server.device("Laptop", true, false).await;
    let mut other = laptop.session(Kind::Machine).await;
    let mut other_hub = other.mirror().unwrap();
    let (_, other_line) = connected(&mut other_hub).await;
    assert!(other_line.send(&events("t1", 260, &[event(261, "theirs")])));
    assert_eq!(have(&mut other_hub).await, only("t1", 0), "it holds nothing of that thread of its own");
    assert!(other_line
        .send(&Up::MirrorThread { id: "t1".into(), snapshot: as_is(r#"{"meta":{"title":"Laptop's"}}"#) }));
    assert!(other_line.send(&events("t1", 0, &[event(1, "theirs")])));
    assert_eq!(ack(&mut other_hub).await, ("t1".to_string(), 1));
    assert!(other_line.send(&Up::MirrorReset { thread: "t2".into() }));
    assert_eq!(stored(&copy_of(&server, laptop.id(), "t1")).len(), 1);
    assert_eq!(stored(&file).len(), 260, "the PC's copy is as it was");
    assert_eq!(summary_of(&server, pc.id(), "t1").unwrap()["meta"]["title"], "One");
    let held = size(&server).await.unwrap();
    assert_eq!((held.machines, held.threads), (2, 3));
    let on_disk: u64 = files_under(&server.paths.connect_mirror_dir())
        .iter()
        .map(|name| std::fs::metadata(server.paths.connect_mirror_dir().join(name)).unwrap().len())
        .sum();
    assert_eq!(held.bytes, on_disk);
    assert!(held.bytes > 1_500_000);

    // A changed summary replaces the one that is there; dropping a
    // thread's events leaves its summary, and it is taken again from 1.
    assert!(line
        .send(&Up::MirrorThread { id: "t2".into(), snapshot: as_is(r#"{"meta":{"title":"Two again"}}"#) }));
    assert!(line.send(&Up::MirrorReset { thread: "t1".into() }));
    assert!(line.send(&events("t1", 260, &[event(261, "late")])));
    assert_eq!(have(&mut hub).await, only("t1", 0));
    assert!(line.send(&events("t1", 0, &[event(1, "anew")])));
    assert_eq!(ack(&mut hub).await, ("t1".to_string(), 1));
    assert_eq!(summary_of(&server, pc.id(), "t2").unwrap()["meta"]["title"], "Two again");
    assert_eq!(summary_of(&server, pc.id(), "t1").unwrap()["meta"]["title"], "One");

    // A thread the machine no longer lists goes.
    assert!(line.send(&Up::MirrorThreads { threads: vec![listed("t1", "One")] }));
    assert_eq!(have(&mut hub).await, only("t1", 1));
    assert!(!copy_dir(&server, pc.id(), "t2").exists());

    // The hub is stopped while a line of its copy was half written: the
    // torn end is cut off. A copy with a line missing is dropped whole.
    assert!(line.send(&events("t1", 1, &[event(2, "b"), event(3, "c")])));
    assert_eq!(ack(&mut hub).await.1, 3);
    assert!(
        line.send(&Up::MirrorThread { id: "t3".into(), snapshot: as_is(r#"{"meta":{"title":"Three"}}"#) })
    );
    assert!(line.send(&events("t3", 0, &[event(1, "a"), event(2, "b"), event(3, "c")])));
    assert_eq!(ack(&mut hub).await, ("t3".to_string(), 3));
    server.stop().await;
    std::fs::OpenOptions::new().append(true).open(&file).unwrap().write_all(b"{\"seq\":4,\"ts\"").unwrap();
    let damaged = copy_of(&server, pc.id(), "t3");
    std::fs::write(&damaged, format!("{}\n{}\n", event(1, "a"), event(3, "c"))).unwrap();
    start_again(&mut server).await;
    let (_, line) = connected(&mut hub).await;
    assert!(line.send(&Up::MirrorThreads { threads: vec![listed("t1", "One"), listed("t3", "Three")] }));
    assert_eq!(have(&mut hub).await, [("t1".to_string(), 3), ("t3".to_string(), 0)].into());
    assert_eq!(stored(&file).len(), 3);
    assert!(std::fs::read_to_string(&file).unwrap().ends_with("}\n"), "the torn end is gone");
    assert!(!damaged.exists());
    assert!(line.send(&events("t1", 3, &[event(4, "d")])));
    assert_eq!(ack(&mut hub).await.1, 4);

    // A device that is removed: its copies are deleted, the others stay.
    server.ask(Question::Remove { device: "Laptop".into() }).await.unwrap();
    let theirs = server.paths.connect_mirror_dir().join(laptop.id());
    until("the laptop's copies are gone", || !theirs.exists()).await;
    assert_eq!(stored(&file).len(), 4);
    let held = size(&server).await.unwrap();
    assert_eq!((held.machines, held.threads), (1, 2));
    // What is left of a device nobody knows goes when the hub starts.
    server.stop().await;
    let stray = server.paths.connect_mirror_dir().join("d_nobodyknowsme").join("t1");
    std::fs::create_dir_all(&stray).unwrap();
    std::fs::write(stray.join("events.jsonl"), format!("{}\n", event(1, "a"))).unwrap();
    start_again(&mut server).await;
    until("the stray copies are gone", || !stray.exists()).await;
    assert_eq!(stored(&file).len(), 4);

    // What the next task reads the copies with: the threads of a machine
    // with their summaries, a thread's events from a number on, and being
    // told when something was stored.
    server.stop().await;
    let mirror = Mirror::start(&server.paths);
    let copies = mirror.list(pc.id()).await;
    let seen: Vec<(&str, u64)> = copies.iter().map(|copy| (copy.id.as_str(), copy.last)).collect();
    assert_eq!(seen, [("t1", 4), ("t3", 0)]);
    assert_eq!(serde_json::from_str::<Value>(&copies[0].snapshot).unwrap()["meta"]["title"], "One");
    assert_eq!(mirror.read(pc.id(), "t1", 0).await.len(), 4);
    assert_eq!(mirror.read(pc.id(), "t1", 3).await, [event(3, "c"), event(4, "d")]);
    assert!(mirror.read(pc.id(), "t1", 5).await.is_empty());
    assert!(mirror.read(pc.id(), "../x", 0).await.is_empty() && mirror.list("..").await.is_empty());
    let mut watching = mirror.watch();
    mirror.thread(pc.id(), "t3".into(), as_is(r#"{"meta":{"title":"Three again"}}"#));
    mirror.forget(pc.id());
    assert_eq!(
        soon(watching.recv()).await.unwrap(),
        Stored::Summary { machine: pc.id().into(), thread: "t3".into() }
    );
    assert_eq!(soon(watching.recv()).await.unwrap(), Stored::Forgotten { machine: pc.id().into() });
    assert!(mirror.list(pc.id()).await.is_empty());
    assert_eq!(mirror.size(), Size::default());
    mirror.stop().await;
    assert!(!server.paths.connect_mirror_dir().join(pc.id()).exists());
    server.end().await;
}

// ───────────────────────── with the link's follower ─────────────────────────

/// What a link does for the mirror, with the engine's side in the test's
/// hands: a machine's session and the follower over a scratch home.
struct Follower {
    heard: mpsc::UnboundedSender<Heard>,
    session: Session,
    task: JoinHandle<()>,
    /// Set when the session was ever anything but connected after it came up.
    fell: Arc<AtomicBool>,
    watching: JoinHandle<()>,
}

impl Follower {
    async fn start(
        member: &Member,
        home: &Paths,
        threads: Vec<ThreadSnapshot>,
        through: Option<u16>,
    ) -> Follower {
        Self::start_with(member, home, threads, through, Pace::default()).await
    }

    async fn start_with(
        member: &Member,
        home: &Paths,
        threads: Vec<ThreadSnapshot>,
        through: Option<u16>,
        pace: Pace,
    ) -> Follower {
        let mut options = member.options(Kind::Machine);
        if let Some(port) = through {
            options.address = format!("ws://127.0.0.1:{port}");
        }
        let mut session = Session::start(options).unwrap();
        let (heard, hearing) = mpsc::unbounded_channel();
        heard.send(Heard::Threads(threads)).ok().unwrap();
        let task = tokio::spawn(follow::run(home.clone(), hearing, session.mirror().unwrap(), pace));
        soon(session.up()).await.unwrap();
        let fell = Arc::new(AtomicBool::new(false));
        let (flag, mut state) = (fell.clone(), session.state());
        let watching = tokio::spawn(async move {
            while state.changed().await.is_ok() {
                if !matches!(*state.borrow(), State::Up { .. }) {
                    flag.store(true, Ordering::SeqCst);
                }
            }
        });
        Follower { heard, session, task, fell, watching }
    }

    fn changed(&self, snapshot: ThreadSnapshot) {
        self.heard.send(Heard::Thread(Box::new(snapshot))).ok().unwrap();
    }

    fn deleted(&self, thread: &str) {
        self.heard.send(Heard::Deleted(thread.to_string())).ok().unwrap();
    }

    fn stayed_up(&self) -> bool {
        !self.fell.load(Ordering::SeqCst) && matches!(self.session.now(), State::Up { .. })
    }

    /// The link ends: its follower and its connection.
    async fn stop(self) {
        self.task.abort();
        self.watching.abort();
        let _ = self.task.await;
        drop(self.session);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_machines_conversations_are_copied_event_for_event() {
    let server = Server::start("mirror-follow").await;
    let pc = server.device("PC", true, false).await;
    let home = scratch("mirror-follow-pc");
    // A history far larger than one batch: 3000 events, 6 MB.
    write_events(&home, "big", 1, 3000, &"long ".repeat(400));
    write_events(&home, "small", 1, 300, "short");
    // Lines that are no stored events, and one the runner is still writing.
    let mut file = std::fs::OpenOptions::new().append(true).open(home.events_file("small")).unwrap();
    file.write_all(b"{\"ts\":\"t\",\"kind\":{\"type\":\"assistant_delta\",\"text\":\"not stored\"}}\n")
        .unwrap();
    file.write_all(b"{\"seq\":301,\"ts\"").unwrap();
    let threads = vec![
        snapshot("big", "Big", false),
        snapshot("small", "Small", true),
        snapshot("empty", "Empty", false),
    ];
    let link = Follower::start(&pc, &home, threads, None).await;

    same(&server, pc.id(), &home, "big").await;
    same(&server, pc.id(), &home, "small").await;
    assert_eq!(stored(&copy_of(&server, pc.id(), "big")).len(), 3000);
    assert_eq!(stored(&copy_of(&server, pc.id(), "small")).len(), 300);
    assert!(link.stayed_up(), "the pings were never missed while the long history went out");
    // The summaries are the machine's own; a thread without events has one too.
    for (id, title, working) in [("big", "Big", false), ("small", "Small", true), ("empty", "Empty", false)] {
        let own = serde_json::to_value(snapshot(id, title, working)).unwrap();
        assert_eq!(summary_of(&server, pc.id(), id), Some(own), "{id}");
    }
    assert!(!copy_of(&server, pc.id(), "empty").exists());
    let held = size(&server).await.unwrap();
    assert_eq!((held.machines, held.threads), (1, 3));
    assert!(held.bytes > 6_000_000, "{held:?}");

    // The runner finishes its line and writes on: a thread that is
    // working is looked at every second.
    let before = std::time::Instant::now();
    file.write_all(b":\"2026-01-01T00:00:00Z\",\"kind\":{\"type\":\"info\",\"text\":\"done\"}}\n").unwrap();
    write_events(&home, "small", 302, 310, "later");
    same(&server, pc.id(), &home, "small").await;
    assert_eq!(stored(&copy_of(&server, pc.id(), "small")).len(), 310);
    assert!(before.elapsed() < Duration::from_secs(4), "within about two seconds: {:?}", before.elapsed());

    // A changed summary is sent, and that thread's file is looked at.
    write_events(&home, "big", 3001, 3002, "after the turn");
    link.changed(snapshot("big", "Big, renamed", false));
    same(&server, pc.id(), &home, "big").await;
    let own = serde_json::to_value(snapshot("big", "Big, renamed", false)).unwrap();
    until("the new summary is there", || summary_of(&server, pc.id(), "big").as_ref() == Some(&own)).await;
    // A thread that is new.
    write_events(&home, "new", 1, 5, "new");
    link.changed(snapshot("new", "New", true));
    same(&server, pc.id(), &home, "new").await;
    // One that stopped is looked at once more, shortly after.
    link.changed(snapshot("new", "New", false));
    tokio::time::sleep(Duration::from_millis(300)).await;
    write_events(&home, "new", 6, 6, "the last word");
    same(&server, pc.id(), &home, "new").await;
    assert!(link.stayed_up());

    // The link ends; the machine no longer has one of its threads. After
    // the next connect that thread is gone from the mirror.
    link.stop().await;
    write_events(&home, "small", 311, 320, "while the link was away");
    let threads = vec![snapshot("big", "Big, renamed", false), snapshot("small", "Small", false)];
    let link = Follower::start(&pc, &home, threads, None).await;
    same(&server, pc.id(), &home, "small").await;
    let (gone, empty) = (copy_dir(&server, pc.id(), "new"), copy_dir(&server, pc.id(), "empty"));
    until("the threads that are no longer listed are gone", || !gone.exists() && !empty.exists()).await;
    assert_eq!(stored(&copy_of(&server, pc.id(), "big")).len(), 3002);
    assert_eq!(size(&server).await.unwrap().threads, 2);
    link.stop().await;
    let _ = std::fs::remove_dir_all(home.root());
    server.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_deleted_threads_copy_goes_while_the_link_is_connected() {
    let server = Server::start("mirror-deleted").await;
    let pc = server.device("PC", true, false).await;
    let home = scratch("mirror-deleted-pc");
    for id in ["kept", "deleted", "child"] {
        write_events(&home, id, 1, 20, id);
    }
    let threads = vec![
        snapshot("kept", "Kept", false),
        snapshot("deleted", "Deleted", false),
        snapshot("child", "Child", false),
    ];
    let link = Follower::start(&pc, &home, threads, None).await;
    for id in ["kept", "deleted", "child"] {
        same(&server, pc.id(), &home, id).await;
    }

    // The engine says two threads went (a thread and its sub-agent's), and
    // their files go: the hub's copies go too, without a new connect.
    link.deleted("child");
    link.deleted("deleted");
    for id in ["deleted", "child"] {
        let _ = std::fs::remove_dir_all(home.thread_dir(id));
    }
    let (gone, child) = (copy_dir(&server, pc.id(), "deleted"), copy_dir(&server, pc.id(), "child"));
    until("the deleted threads' copies are gone", || !gone.exists() && !child.exists()).await;
    assert!(summary_of(&server, pc.id(), "deleted").is_none());
    assert_eq!(stored(&copy_of(&server, pc.id(), "kept")).len(), 20);
    assert_eq!(size(&server).await.unwrap().threads, 1);
    // Told twice (an engine says it once per thread): nothing more happens.
    link.deleted("deleted");
    write_events(&home, "kept", 21, 22, "after");
    link.changed(snapshot("kept", "Kept", false));
    same(&server, pc.id(), &home, "kept").await;
    assert!(link.stayed_up());
    link.stop().await;
    let _ = std::fs::remove_dir_all(home.root());
    server.end().await;
}

/// A forwarder between a link and the hub whose connections can be cut.
pub(super) struct Line {
    pub(super) port: u16,
    cuts: watch::Sender<u64>,
    listening: JoinHandle<()>,
}

impl Line {
    pub(super) async fn start(hub: u16) -> Line {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (cuts, _) = watch::channel(0u64);
        let cutting = cuts.clone();
        let listening = tokio::spawn(async move {
            loop {
                let Ok((mut near, _)) = listener.accept().await else { break };
                let Ok(mut far) = TcpStream::connect(("127.0.0.1", hub)).await else { continue };
                let mut cut = cutting.subscribe();
                tokio::spawn(async move {
                    tokio::select! {
                        _ = tokio::io::copy_bidirectional(&mut near, &mut far) => {}
                        _ = cut.changed() => {}
                    }
                });
            }
        });
        Line { port, cuts, listening }
    }

    /// Every connection through the line ends now, whatever is under way.
    pub(super) fn cut(&self) {
        self.cuts.send_modify(|cuts| *cuts += 1);
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        self.cut();
        self.listening.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_copy_survives_a_link_a_hub_and_a_line_that_go_in_the_middle() {
    let mut server = Server::start("mirror-middle").await;
    let pc = server.device("PC", true, false).await;
    let home = scratch("mirror-middle-pc");
    // Batches of about a megabyte each: ten events of 100 KiB.
    write_events(&home, "long", 1, 100, &"x".repeat(100 * 1024));
    write_events(&home, "other", 1, 2000, "short");
    let threads = || vec![snapshot("long", "Long", true), snapshot("other", "Other", false)];
    let theirs = copy_of(&server, pc.id(), "long");
    let some_of = |theirs: &Path, least: u64, most: u64| {
        let size = std::fs::metadata(theirs).map(|file| file.len()).unwrap_or(0);
        size >= least && size < most
    };
    let whole = std::fs::metadata(home.events_file("long")).unwrap().len();

    // 1. The link is stopped in the middle, and started again.
    let link = Follower::start(&pc, &home, threads(), None).await;
    until("a part of the long thread is there", || some_of(&theirs, 1, whole)).await;
    link.stop().await;
    assert!(some_of(&theirs, 1, whole), "it was stopped in the middle");
    write_events(&home, "long", 101, 160, &"y".repeat(100 * 1024));
    let whole = std::fs::metadata(home.events_file("long")).unwrap().len();

    // 2. The line is cut in the middle of a batch, more than once.
    let line = Line::start(server.port).await;
    let link = Follower::start(&pc, &home, threads(), Some(line.port)).await;
    let size_now = || std::fs::metadata(&theirs).map(|file| file.len()).unwrap_or(0);
    let mut cuts = 0;
    while cuts < 3 && size_now() < whole {
        let before = size_now();
        until("more of it arrived", || size_now() > before || size_now() >= whole).await;
        // (A megabyte takes more than a moment: the next batch is under way.)
        tokio::time::sleep(Duration::from_millis(3)).await;
        line.cut();
        cuts += 1;
    }
    assert!(cuts >= 1);
    same(&server, pc.id(), &home, "long").await;
    same(&server, pc.id(), &home, "other").await;
    assert_eq!(stored(&theirs).len(), 160);
    assert!(link.fell.load(Ordering::SeqCst), "the line was cut under it");

    // 3. The hub is stopped in the middle, and started again.
    write_events(&home, "long", 161, 240, &"z".repeat(100 * 1024));
    let whole = std::fs::metadata(home.events_file("long")).unwrap().len();
    let grown = size_now();
    until("the hub has a part of what is new", || some_of(&theirs, grown + 1, whole)).await;
    server.stop().await;
    assert!(some_of(&theirs, grown + 1, whole), "it was stopped in the middle");
    write_events(&home, "other", 2001, 2100, "while the hub was away");
    start_again(&mut server).await;
    same(&server, pc.id(), &home, "long").await;
    same(&server, pc.id(), &home, "other").await;
    assert_eq!(stored(&theirs).len(), 240);
    assert_eq!(stored(&copy_of(&server, pc.id(), "other")).len(), 2100);

    // 4. While the hub is stopped its copies go wrong: one is ahead of
    // the machine, one lost a line, one lost its end. The machine is
    // always right: all are the machine's own afterwards.
    write_events(&home, "third", 1, 50, "third");
    link.changed(snapshot("third", "Third", false));
    same(&server, pc.id(), &home, "third").await;
    server.stop().await;
    let mut ahead = std::fs::OpenOptions::new().append(true).open(&theirs).unwrap();
    ahead
        .write_all(format!("{}\n{}\n", event(241, "never said"), event(242, "never said")).as_bytes())
        .unwrap();
    drop(ahead);
    let damaged = copy_of(&server, pc.id(), "other");
    let text = std::fs::read_to_string(&damaged).unwrap();
    let without: Vec<&str> =
        text.lines().enumerate().filter(|(at, _)| *at != 1000).map(|(_, line)| line).collect();
    std::fs::write(&damaged, format!("{}\n", without.join("\n"))).unwrap();
    let shorter = copy_of(&server, pc.id(), "third");
    let text = std::fs::read_to_string(&shorter).unwrap();
    std::fs::write(&shorter, text.lines().take(20).map(|line| format!("{line}\n")).collect::<String>())
        .unwrap();
    start_again(&mut server).await;
    same(&server, pc.id(), &home, "long").await;
    same(&server, pc.id(), &home, "other").await;
    same(&server, pc.id(), &home, "third").await;
    assert_eq!(stored(&theirs).len(), 240);
    assert!(!std::fs::read_to_string(&theirs).unwrap().contains("never said"));
    assert_eq!(stored(&damaged).len(), 2100);
    assert_eq!(stored(&shorter).len(), 50);

    // 5. The machine's own file is shorter than it was (it never is; but
    // the machine is right): sent whole again.
    let own = home.events_file("third");
    let text = std::fs::read_to_string(&own).unwrap();
    std::fs::write(&own, text.lines().take(10).map(|line| format!("{line}\n")).collect::<String>()).unwrap();
    link.changed(snapshot("third", "Third, shorter", false));
    same(&server, pc.id(), &home, "third").await;
    assert_eq!(stored(&shorter).len(), 10);

    // The device is removed: its copies are deleted.
    server.ask(Question::Remove { device: pc.id().into() }).await.unwrap();
    let folder = server.paths.connect_mirror_dir().join(pc.id());
    until("the copies of the removed device are gone", || !folder.exists()).await;
    assert_eq!(size(&server).await, Some(Size::default()));
    link.stop().await;
    let _ = std::fs::remove_dir_all(home.root());
    server.end().await;
}

#[tokio::test]
async fn a_hub_that_keeps_no_copies_is_sent_none() {
    let server = Server::start_with("mirror-off", |options| options.mirror = false).await;
    let pc = server.device("PC", true, false).await;
    let home = scratch("mirror-off-pc");
    write_events(&home, "t1", 1, 10, "kept at home");

    // It does not say that it mirrors, and does nothing with the messages.
    let mut session = pc.session(Kind::Machine).await;
    let mut hub = session.mirror().unwrap();
    let (capabilities, line) = connected(&mut hub).await;
    assert_eq!(capabilities, ["shared", "grants", "app", "alerts"], "nothing about copies");
    assert!(line.send(&Up::MirrorThreads { threads: vec![listed("t1", "One")] }));
    assert!(line.send(&events("t1", 0, &[event(1, "a")])));
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(hub.try_recv().is_err(), "no answer");
    assert_eq!(size(&server).await, None);
    drop(session);

    // The link's follower sends it nothing at all, and the link is
    // served as before: a window reaches the machine.
    let mut link = Follower::start(&pc, &home, vec![snapshot("t1", "One", true)], None).await;
    let phone = server.device("Phone", false, false).await;
    let window = phone.session(Kind::Window).await;
    let (here, mut there) = channel(&window, &mut link.session, pc.id()).await;
    here.send(&json!("as before")).unwrap();
    assert_eq!(soon(there.next()).await.unwrap(), r#""as before""#);
    write_events(&home, "t1", 11, 12, "more");
    link.changed(snapshot("t1", "One, renamed", true));
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(!server.paths.connect_mirror_dir().exists());
    assert!(link.stayed_up());
    // A session that never takes the mirror's side works as it did.
    let plain = pc.session(Kind::Window).await;
    assert!(matches!(plain.now(), State::Up { .. }));
    link.stop().await;
    let _ = std::fs::remove_dir_all(home.root());
    server.end().await;
}

#[tokio::test]
async fn a_thread_that_cannot_be_copied_is_left_and_tried_again() {
    let server = Server::start("mirror-odd").await;
    let pc = server.device("PC", true, false).await;
    let home = scratch("mirror-odd-pc");
    // A file whose numbers do not follow (a thread's own log never is so):
    // what follows is copied, the rest is not, and the others are.
    write_events(&home, "odd", 1, 2, "fine");
    write_events(&home, "odd", 4, 4, "out of turn");
    write_events(&home, "fine", 1, 3, "fine");
    let pace = Pace { again: Duration::from_millis(1500), ..Pace::default() };
    let threads = vec![snapshot("odd", "Odd", false), snapshot("fine", "Fine", false)];
    let link = Follower::start_with(&pc, &home, threads, None, pace).await;
    same(&server, pc.id(), &home, "fine").await;
    let theirs = copy_of(&server, pc.id(), "odd");
    until("what follows is there", || stored(&theirs).len() == 2).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(stored(&theirs).len(), 2);
    // The file is put right: after a while it is tried again, and goes on
    // from where the copy is.
    let own = home.events_file("odd");
    std::fs::write(&own, format!("{}\n{}\n", event(1, "fine 1"), event(2, "fine 2"))).unwrap();
    write_events(&home, "odd", 3, 6, "put right");
    same(&server, pc.id(), &home, "odd").await;
    assert_eq!(stored(&theirs).len(), 6);
    assert!(link.stayed_up());
    link.stop().await;
    let _ = std::fs::remove_dir_all(home.root());
    server.end().await;
}
