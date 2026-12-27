//! Reaching another machine through Octet Connect: a connection that is
//! kept across an unkind line (`octet_connect::Remote`), and the terminal
//! commands with `--on <machine>`.
//!
//! Two scratch Octets on this computer (see `common::connect`): S plays the
//! server, P the PC. The unkind line is a small forwarder of the test's own
//! between the window and the hub: it can be cut, taken down, and made to
//! hold back what the hub says. No internet, no Tailscale, no real key
//! store.

mod common;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use common::connect::*;
use common::terminal::Terminal;
use common::*;
use octet_accounts::secrets;
use octet_connect::{
    Kind, PrivateKey, Remote, RemoteEvent, RemoteEvents, RemoteOptions, Session, SessionOptions,
};
use octet_core::event::{Event, EventKind};
use octet_core::paths::Paths;
use octet_core::proto::{Notification, Request, Response, Welcome};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

// ───────────────────────── an unkind line ─────────────────────────

/// A forwarder between a window and the hub, on 127.0.0.1.
struct Line {
    port: u16,
    /// Whether new connections are passed on at all.
    open: Arc<AtomicBool>,
    /// While set, nothing the hub says reaches the window.
    held: Arc<AtomicBool>,
    /// Counts the cuts: every connection ends when it changes.
    cuts: watch::Sender<u64>,
    listening: tokio::task::JoinHandle<()>,
}

impl Line {
    async fn start(hub: u16) -> Line {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let open = Arc::new(AtomicBool::new(true));
        let held = Arc::new(AtomicBool::new(false));
        let (cuts, _) = watch::channel(0u64);
        let (is_open, is_held, cutting) = (open.clone(), held.clone(), cuts.clone());
        let listening = tokio::spawn(async move {
            loop {
                let Ok((near, _)) = listener.accept().await else { break };
                if !is_open.load(Ordering::SeqCst) {
                    continue;
                }
                let Ok(far) = TcpStream::connect(("127.0.0.1", hub)).await else { continue };
                let (mut from_window, mut to_window) = near.into_split();
                let (mut from_hub, mut to_hub) = far.into_split();
                let (mut cut_up, mut cut_down) = (cutting.subscribe(), cutting.subscribe());
                tokio::spawn(async move {
                    tokio::select! {
                        _ = tokio::io::copy(&mut from_window, &mut to_hub) => {}
                        _ = cut_up.changed() => {}
                    }
                });
                let held = is_held.clone();
                tokio::spawn(async move {
                    let mut buffer = vec![0u8; 16 * 1024];
                    loop {
                        let read = tokio::select! {
                            biased;
                            _ = cut_down.changed() => return,
                            read = from_hub.read(&mut buffer) => read,
                        };
                        let Ok(read) = read else { return };
                        if read == 0 {
                            return;
                        }
                        while held.load(Ordering::SeqCst) {
                            tokio::select! {
                                biased;
                                _ = cut_down.changed() => return,
                                _ = tokio::time::sleep(Duration::from_millis(20)) => {}
                            }
                        }
                        // (What was held back when the line was cut is lost.)
                        if cut_down.has_changed().unwrap_or(true) {
                            return;
                        }
                        if to_window.write_all(&buffer[..read]).await.is_err() {
                            return;
                        }
                    }
                });
            }
        });
        Line { port, open, held, cuts, listening }
    }

    /// Every connection through the line ends now; what was held back is lost.
    fn cut(&self) {
        self.cuts.send_modify(|cuts| *cuts += 1);
    }

    /// The line is cut and stays dead until [`Line::back`].
    fn down(&self) {
        self.open.store(false, Ordering::SeqCst);
        self.cut();
    }

    fn back(&self) {
        self.open.store(true, Ordering::SeqCst);
    }

    /// Hold back (or let through again) what the hub says to the window.
    fn hold(&self, held: bool) {
        self.held.store(held, Ordering::SeqCst);
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        self.cut();
        self.listening.abort();
    }
}

/// A session with the identity of a scratch home whose way to the hub
/// leads through the line.
fn window_through(paths: &Paths, line: &Line) -> Session {
    let mut joined = joined(paths);
    joined.address = format!("ws://127.0.0.1:{}", line.port);
    let key = PrivateKey::from_text(&secrets::connect_key(paths, "device").unwrap()).unwrap();
    let mut options = SessionOptions::new(&joined, key, Kind::Window);
    options.waits.first = Duration::from_millis(200);
    options.waits.longest = Duration::from_secs(1);
    Session::start(options).unwrap()
}

// ───────────────────────── the owner of a Remote ─────────────────────────

/// What an app does with a `Remote`: it follows threads, keeps what it was
/// told, and subscribes again after every "up" from the last number it has.
struct Owner {
    remote: Arc<Remote>,
    events: RemoteEvents,
    /// The stored events it holds, per thread, in the order they came.
    stored: HashMap<String, Vec<Event>>,
    /// Fragments of answers (they are not stored), per thread.
    fragments: HashMap<String, usize>,
}

impl Owner {
    fn start(session: &Session, machine: &str, options: RemoteOptions) -> Owner {
        let (remote, events) = Remote::start(session, machine, options);
        Owner { remote: Arc::new(remote), events, stored: HashMap::new(), fragments: HashMap::new() }
    }

    fn last(&self, thread: &str) -> u64 {
        self.stored.get(thread).and_then(|events| events.last()).and_then(|event| event.seq).unwrap_or(0)
    }

    /// Like every window: a stored event it already has (one that landed
    /// while it was subscribing) is not taken a second time.
    fn keep(&mut self, thread: &str, event: Event) {
        match event.seq {
            Some(seq) if seq <= self.last(thread) => {}
            Some(_) => self.stored.entry(thread.to_string()).or_default().push(event),
            None => *self.fragments.entry(thread.to_string()).or_default() += 1,
        }
    }

    async fn next(&mut self) -> RemoteEvent {
        tokio::time::timeout(PATIENCE, self.events.recv())
            .await
            .unwrap_or_else(|_| panic!("the remote said nothing for {PATIENCE:?}"))
            .expect("the remote's events ended")
    }

    /// Take what comes until `done` says yes to an event of a thread.
    async fn until(&mut self, thread: &str, done: impl Fn(&EventKind) -> bool) {
        loop {
            match self.next().await {
                RemoteEvent::Notify(Notification::Event { thread: from, event }) => {
                    let finished = from == thread && done(&event.kind);
                    self.keep(&from, event);
                    if finished {
                        return;
                    }
                }
                RemoteEvent::Notify(_) => {}
                other => panic!("the connection changed while waiting for events: {other:?}"),
            }
        }
    }

    /// The next "down": its sentence. (Events that were on their way are kept.)
    async fn down(&mut self) -> String {
        loop {
            match self.next().await {
                RemoteEvent::Down(why) => return why,
                RemoteEvent::Notify(Notification::Event { thread, event }) => self.keep(&thread, event),
                RemoteEvent::Notify(_) => {}
                RemoteEvent::Up(_) => panic!("up, without having been down"),
            }
        }
    }

    /// The next "up": the machine's welcome.
    async fn up(&mut self) -> Welcome {
        loop {
            match self.next().await {
                RemoteEvent::Up(welcome) => return welcome,
                // (Down may be said again, with a newer reason.)
                RemoteEvent::Down(_) => {}
                RemoteEvent::Notify(Notification::Event { thread, event }) => self.keep(&thread, event),
                RemoteEvent::Notify(_) => {}
            }
        }
    }

    async fn ask(&self, request: Request) -> Result<Response, String> {
        tokio::time::timeout(PATIENCE, self.remote.request(request)).await.expect("the request never ended")
    }

    /// Ask, away from the test's own thread.
    fn asking(&self, request: Request) -> tokio::task::JoinHandle<Result<Response, String>> {
        let remote = self.remote.clone();
        tokio::spawn(async move { remote.request(request).await })
    }

    /// Follow a thread from the event after the last one held.
    async fn subscribe(&mut self, thread: &str) {
        let from_seq = self.last(thread) + 1;
        match self.ask(Request::ThreadSubscribe { thread: thread.to_string(), from_seq }).await {
            Ok(Response::Subscribed { events, .. }) => {
                for event in events {
                    self.keep(thread, event);
                }
            }
            other => panic!("not subscribed: {other:?}"),
        }
    }

    fn held(&self, thread: &str) -> Vec<serde_json::Value> {
        as_json(self.stored.get(thread).map(Vec::as_slice).unwrap_or_default())
    }
}

fn as_json(events: &[Event]) -> Vec<serde_json::Value> {
    events.iter().map(|event| serde_json::to_value(event).unwrap()).collect()
}

fn send(thread: &str, text: &str) -> Request {
    Request::Send {
        thread: thread.to_string(),
        text: text.to_string(),
        attachments: Vec::new(),
        wait_for_helpers: false,
        from_thread: None,
        from_title: None,
    }
}

fn rename(thread: &str, title: &str) -> Request {
    Request::Rename { thread: thread.to_string(), title: title.to_string() }
}

fn said(events: &[Event], text: &str) -> usize {
    count(events, |kind| matches!(kind, EventKind::UserMessage { text: said, .. } if said == text))
}

// ───────────────────────── a connection that is kept ─────────────────────────

/// 1: a cut while an answer is being written; 2: an answer that is held
/// back and then lost; 3: requests made while the line is down; 4: a
/// machine that does not come back; 6: the machine's engine is replaced.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_kept_connection_loses_nothing_and_does_nothing_twice_on_an_unkind_line() {
    let mut two = Two::start("reach-line").await;
    two.s.account("claude", "main").await;
    let line = Line::start(two.port).await;
    let session = window_through(&two.p.paths, &line);
    session.up().await.expect("the session did not come up through the line");
    let options = RemoteOptions {
        limit: PATIENCE,
        first_wait: Duration::from_millis(100),
        longest_wait: Duration::from_secs(1),
    };
    let mut owner = Owner::start(&session, &two.server, options.clone());
    let welcome = owner.up().await;
    assert_eq!(welcome.version, octet_core::version());
    assert!(welcome.capabilities.iter().any(|name| name == "request_ids"), "{welcome:?}");
    assert_eq!(owner.remote.welcome().map(|welcome| welcome.pid), Some(welcome.pid));
    // A second one on the same session, with little patience (for 4).
    let mut impatient = Owner::start(
        &session,
        &two.server,
        RemoteOptions { limit: Duration::from_secs(2), ..options.clone() },
    );
    impatient.up().await;

    let create = Request::ThreadCreate {
        project_dir: two.s.project.clone(),
        target: None,
        account: None,
        permission: None,
        title: None,
        profile: None,
        isolation: None,
    };
    let Ok(Response::Thread(thread)) = owner.ask(create).await else { panic!("no thread") };
    let thread = thread.meta.id;
    owner.subscribe(&thread).await;

    // 1. The line is cut while the answer is being written.
    two.s.hold(true);
    owner.ask(send(&thread, "[slow] count for me")).await.expect("the message was not taken");
    owner.until(&thread, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
    owner.until(&thread, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
    line.cut();
    let why = owner.down().await;
    assert!(!why.is_empty(), "down without a sentence");
    assert!(owner.remote.welcome().is_none());
    owner.up().await;
    // The owner asks again for what came after the last number it holds.
    let before = owner.last(&thread);
    assert!(before > 0);
    owner.subscribe(&thread).await;
    two.s.hold(false);
    owner.until(&thread, |kind| matches!(kind, EventKind::TurnCompleted { .. })).await;
    two.s.wait_idle(&thread).await;
    // What it holds is exactly what the thread has stored: nothing twice,
    // nothing missing.
    let history = two.s.history(&thread).await;
    assert!(history.len() >= 3 && history.iter().all(|event| event.seq.is_some()), "{history:?}");
    assert_eq!(owner.held(&thread), as_json(&history));
    assert!(owner.fragments.get(&thread).copied().unwrap_or(0) >= 2);

    // 2. The answer to `send` is held back; the engine has done it; then
    // the line is cut and restored.
    const ONCE: &str = "this must be said exactly once";
    line.hold(true);
    let asking = owner.asking(send(&thread, ONCE));
    let s = &two.s;
    soon("the server to have taken the message", || async { said(&s.history(&thread).await, ONCE) == 1 })
        .await;
    assert!(!asking.is_finished(), "the answer came through a held line");
    line.cut();
    line.hold(false);
    owner.down().await;
    owner.up().await;
    owner.subscribe(&thread).await;
    // The request gets its answer: it was sent again under its name, and
    // the engine answered what it had answered the first time.
    let answer = tokio::time::timeout(PATIENCE, asking).await.expect("the request never ended").unwrap();
    assert!(matches!(answer, Ok(Response::Ok)), "{answer:?}");
    // (The turn may have ended while the line was down: then it is in what
    // subscribing again brought.)
    let turns = |events: &[Event]| count(events, |kind| matches!(kind, EventKind::TurnCompleted { .. }));
    if turns(owner.stored.get(&thread).unwrap()) < 2 {
        owner.until(&thread, |kind| matches!(kind, EventKind::TurnCompleted { .. })).await;
    }
    two.s.wait_idle(&thread).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let history = two.s.history(&thread).await;
    assert_eq!(said(&history, ONCE), 1, "the message is in the thread more than once");
    assert_eq!(turns(&history), 2, "{history:?}");
    assert!(two.s.snapshot(&thread).await.queue.is_empty());
    assert_eq!(answer_count(&history, &format!("You said: {ONCE}")), 1);
    assert_eq!(owner.held(&thread), as_json(&history));

    // 3. Requests made while the line is down are answered after it is
    // back, in the order they were made.
    while impatient.events.try_recv().is_ok() {}
    line.down();
    owner.down().await;
    let mut asked = Vec::new();
    for title in ["first", "second", "third"] {
        asked.push(owner.asking(rename(&thread, title)));
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert!(asked.iter().all(|asking| !asking.is_finished()), "a request was answered through a dead line");

    // 4. A machine that does not come back in time: the request fails with
    // its sentence when its time is up.
    impatient.down().await;
    let began = std::time::Instant::now();
    assert_eq!(impatient.ask(Request::Status).await.unwrap_err(), "Server cannot be reached right now.");
    assert!(began.elapsed() >= Duration::from_millis(1500), "{:?}", began.elapsed());

    line.back();
    owner.up().await;
    impatient.up().await;
    for (asking, title) in asked.into_iter().zip(["first", "second", "third"]) {
        match tokio::time::timeout(PATIENCE, asking).await.expect("the request never ended").unwrap() {
            Ok(Response::Thread(renamed)) => assert_eq!(renamed.meta.title, title),
            other => panic!("renaming to {title} was answered with {other:?}"),
        }
    }
    assert_eq!(two.s.snapshot(&thread).await.meta.title, "third");
    assert!(matches!(impatient.ask(Request::Status).await, Ok(Response::Status(_))));

    // 6. The machine's engine is stopped and started again while the
    // remote is up: down, then up again with the new engine's welcome.
    let old_engine = owner.remote.welcome().expect("the remote is not up").pid;
    assert_eq!(old_engine, two.s.client.status().await.unwrap().pid);
    assert!(octet_engine::stop_engine(&two.s.paths, false).await.unwrap());
    let why = owner.down().await;
    assert!(!why.is_empty());
    two.s.reconnect().await;
    let new_engine = two.s.client.status().await.unwrap().pid;
    assert_ne!(new_engine, old_engine);
    // (While the engine is away Connect answers from its copy of the
    // server's conversations: the owner may be up on that in between.)
    let mut welcome = owner.up().await;
    while welcome.capabilities.iter().any(|name| name == "mirror") {
        welcome = owner.up().await;
    }
    assert_eq!(welcome.pid, new_engine);
    let Ok(Response::Threads(threads)) = owner.ask(Request::ThreadList { include_archived: true }).await
    else {
        panic!("no thread list from the new engine")
    };
    assert!(threads.iter().any(|known| known.meta.id == thread));
    owner.subscribe(&thread).await;
    assert_eq!(owner.held(&thread), as_json(&two.s.history(&thread).await));

    // Dropping a remote ends its events.
    let Owner { remote, mut events, .. } = impatient;
    drop(remote);
    let ended = async { while events.recv().await.is_some() {} };
    tokio::time::timeout(PATIENCE, ended).await.expect("the events of a dropped remote did not end");
    drop(owner);
    drop(session);
    drop(line);
    two.finish().await;
}

fn answer_count(events: &[Event], text: &str) -> usize {
    count(events, |kind| matches!(kind, EventKind::AssistantMessage { text: said } if said == text))
}

// ───────────────────────── the commands ─────────────────────────

fn refusal(command: &str) -> String {
    format!("`octet {command}` works on the computer itself. Run it on Server.")
}

/// 7: `octet machines`; 8: `--on`; 9: the commands that refuse; 10: the
/// machine's own switch; 11: `connect devices` and `connect pair` from a
/// computer that joined, and from a device that may only look.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_commands_work_on_another_machine_with_on() {
    let two = Two::start("reach-commands").await;
    let (s, p) = (&two.s, &two.p);
    // A hint that names a command for the computer itself says where:
    // there, not here.
    let nowhere = s.project.to_string_lossy().into_owned();
    let (worked, said) = octet(p, &["--on", "Server", "run", "anybody", "--cwd", &nowhere]).await;
    assert!(!worked && said.contains("Add one on Server with: octet account add claude"), "{said}");
    for args in [&["--on", "Server", "models"][..], &["--on", "Server", "account", "list"]] {
        let said = ok(p, args).await;
        assert!(said.contains("one on Server with: octet account add claude"), "{args:?}: {said}");
    }
    let said = ok(p, &["--on", "Server", "mcp", "list", "--cwd", &nowhere]).await;
    assert!(said.contains("No tool servers yet. Add one on Server with:"), "{said}");
    assert!(ok(p, &["models"]).await.contains("Add one with: octet account add claude"));
    s.account("claude", "main").await;
    let version = octet_core::version();

    // 7. The machines, from either side, and from a computer that has not joined.
    let on_pc = ok(p, &["machines"]).await;
    let row = |said: &str, name: &str| {
        said.lines()
            .find(|line| line.starts_with(name))
            .unwrap_or_else(|| panic!("no {name} in:\n{said}"))
            .to_string()
    };
    let server_row = row(&on_pc, "Server");
    assert!(server_row.contains(" on ") && server_row.ends_with(&format!("Octet {version}")), "{on_pc}");
    let pc_row = row(&on_pc, "PC");
    assert!(pc_row.contains(" on ") && pc_row.ends_with("(this computer)"), "{on_pc}");
    assert!(on_pc.contains("octet --on <name>"), "{on_pc}");
    let on_server = ok(s, &["machines"]).await;
    assert!(row(&on_server, "Server").ends_with("(this computer)"), "{on_server}");
    assert!(!row(&on_server, "PC").contains("this computer"), "{on_server}");
    let alone = s.scratch().join("alone-home");
    std::fs::create_dir_all(&alone).unwrap();
    for args in [&["machines"][..], &["--on", "Server", "threads"], &["connect", "devices"]] {
        let (worked, said) = octet_at(&alone, &alone, args).await;
        assert!(!worked, "{args:?}: {said}");
        if args[0] != "connect" {
            assert!(
                said.contains("has not joined a Connect") && said.contains("octet connect join"),
                "{said}"
            );
        }
    }

    // 8. A command talks to the server's engine instead of this computer's.
    let none = ok(p, &["--on", "Server", "threads"]).await;
    assert!(none.contains("No threads yet"), "{none}");
    let folder = s.project.to_string_lossy().into_owned();
    let ran = ok(p, &["--on", "Server", "run", "hello from far away", "--cwd", &folder]).await;
    assert!(ran.contains("You said: hello from far away"), "{ran}");
    let there = s.client.threads(true).await.unwrap();
    assert_eq!(there.len(), 1, "the thread is not on the server");
    assert_eq!(there[0].meta.project_dir, s.project);
    assert!(p.client.threads(true).await.unwrap().is_empty(), "the thread was started on the PC");
    s.wait_idle(&there[0].meta.id).await;
    // By name without regard to case, and by id; the general option may
    // stand after the command too.
    let title = there[0].meta.title.clone();
    for args in [
        &["--on", "server", "threads"][..],
        &["threads", "--on", "SERVER"],
        &["--on", &two.server, "threads"],
    ] {
        let listed = ok(p, args).await;
        assert!(listed.contains(&title) && listed.contains("idle"), "{args:?}:\n{listed}");
    }
    // Other commands that only talk to the engine.
    let models = ok(p, &["--on", "Server", "models"]).await;
    assert!(models.contains("(claude)"), "{models}");
    let accounts = ok(p, &["--on", "Server", "account", "list"]).await;
    assert!(accounts.contains("main"), "{accounts}");
    let settings = ok(p, &["--on", "Server", "settings"]).await;
    assert!(settings.contains("stay-on") && settings.contains("on"), "{settings}");
    assert!(ok(p, &["settings", "stay-on"]).await.trim() == "off", "the PC's own switch was read instead");
    let short = &there[0].meta.id[there[0].meta.id.len() - 8..];
    let exported = ok(p, &["--on", "Server", "export", short]).await;
    assert!(exported.contains("hello from far away"), "{exported}");
    // (What the server's engine refuses is the error, in its words.)
    let (worked, diff) = octet(p, &["--on", "Server", "diff", short]).await;
    assert!(!worked && diff.contains("This project is not a git repository"), "{diff}");
    let skills = ok(p, &["--on", "Server", "skills", "--cwd", &folder]).await;
    assert!(!skills.trim().is_empty());
    // Carrying a thread on, from here.
    let more = ok(p, &["--on", "Server", "run", "--thread", short, "and once more"]).await;
    assert!(more.contains("You said: and once more"), "{more}");
    assert_eq!(s.client.threads(true).await.unwrap().len(), 1);
    s.wait_idle(&there[0].meta.id).await;

    // A folder is one of that computer's: it has to be said, and the one
    // the terminal is in is never used.
    let (worked, said) = octet(p, &["--on", "Server", "run", "where am I"]).await;
    assert!(
        !worked && said.contains("With --on, say which folder on Server: --cwd <folder there>"),
        "{said}"
    );
    let (worked, said) = octet(p, &["--on", "Server", "skills"]).await;
    assert!(
        !worked && said.contains("With --on, say which folder on Server: --cwd <folder there>"),
        "{said}"
    );
    let (worked, said) = octet(p, &["--on", "Server"]).await;
    assert!(
        !worked && said.contains("With --on, say which folder on Server: --cwd <folder there>"),
        "{said}"
    );
    assert_eq!(s.client.threads(true).await.unwrap().len(), 1);
    assert!(p.client.threads(true).await.unwrap().is_empty());
    // A file of this computer is sent there first, and attached as the
    // file it became there.
    std::fs::write(p.project.join("note.txt"), "a note from the PC").unwrap();
    let attached =
        ok(p, &["--on", "Server", "run", "--thread", short, "read it", "--attach", "note.txt"]).await;
    assert!(attached.contains("You said: read it"), "{attached}");
    s.wait_idle(&there[0].meta.id).await;
    let (_, events) = s.client.subscribe(&there[0].meta.id, 0).await.unwrap();
    let files: Vec<std::path::PathBuf> = events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::UserMessage { attachments, .. } => Some(attachments.clone()),
            _ => None,
        })
        .flatten()
        .map(|file| file.path)
        .collect();
    assert_eq!(files.len(), 1, "{files:?}");
    assert!(files[0].starts_with(s.paths.attachments_dir()), "a path on the server: {files:?}");
    assert_eq!(std::fs::read_to_string(&files[0]).unwrap(), "a note from the PC");
    assert_eq!(s.client.threads(true).await.unwrap().len(), 1);
    // One that is not there is said so, and nothing is sent.
    let (worked, said) =
        octet(p, &["--on", "Server", "run", "--thread", short, "read it", "--attach", "nowhere.txt"]).await;
    assert!(!worked && said.contains("There is no file at"), "{said}");

    // A name nobody has lists the names there are.
    let (worked, said) = octet(p, &["--on", "Laptop", "threads"]).await;
    assert!(!worked, "{said}");
    assert!(said.contains("No computer in your Connect is called `Laptop`. There are: "), "{said}");
    assert!(said.contains("Server") && said.contains("PC"), "{said}");
    // This computer's own name is the same as no option at all.
    let own = ok(p, &["--on", "pc", "threads"]).await;
    assert!(own.contains("No threads yet"), "{own}");
    let own = ok(p, &["--on", "PC", "engine", "status"]).await;
    assert!(own.contains("Engine "), "{own}");

    // 9. A command that does something on the computer it runs on refuses.
    for (args, command) in [
        (&["account", "add", "claude"][..], "account add"),
        (&["account", "add", "openai-api", "--key-stdin"], "account add"),
        (&["mcp", "add", "notes", "--", "some-program"], "mcp add"),
        (&["mcp", "remove", "notes"], "mcp remove"),
        (&["mcp", "trust"], "mcp trust"),
        (&["connect", "status"], "connect"),
        (&["connect", "leave"], "connect"),
        (&["machines"], "machines"),
        (&["engine", "stop"], "engine"),
        (&["update", "--clear-token"], "update"),
        (&["uninstall", "--yes"], "uninstall"),
        (&["version"], "version"),
    ] {
        let mut whole = vec!["--on", "Server"];
        whole.extend_from_slice(args);
        let (worked, said) = octet(p, &whole).await;
        assert!(!worked, "octet {whole:?} was not refused:\n{said}");
        assert_eq!(said.trim(), format!("octet: {}", refusal(command)), "octet {whole:?}");
    }
    // Nothing of it happened, here or there.
    assert!(octet_connect::files::read_joined(&p.paths).unwrap().is_some());
    assert_eq!(p.client.accounts().await.unwrap().len(), 0);
    assert_eq!(s.client.accounts().await.unwrap().len(), 1);

    // 10. The server lets other devices only look: its own sentence is the error.
    ok(s, &["settings", "connect", "look"]).await;
    // (The link hears of the switch a moment after the command returns.)
    let only_looking = "octet: Server lets other devices only look right now.";
    soon("the server's link to hear of the switch", || async {
        octet(p, &["--on", "Server", "pin", short]).await.1.trim() == only_looking
    })
    .await;
    let (worked, said) = octet(p, &["--on", "Server", "run", "may I", "--cwd", &folder]).await;
    assert!(!worked, "the server took a message while it only lets others look:\n{said}");
    assert_eq!(said.trim(), only_looking);
    assert!(ok(p, &["--on", "Server", "threads"]).await.contains(&title));
    ok(s, &["settings", "connect", "everything"]).await;

    // 11. The devices, and a pairing link, from a computer that joined.
    let devices = ok(p, &["connect", "devices"]).await;
    let rows: Vec<&str> = devices.lines().filter(|line| line.contains("runs threads")).collect();
    assert_eq!(rows.len(), 2, "{devices}");
    assert!(rows.iter().all(|row| row.contains("may do anything")), "{devices}");
    let paired = ok(p, &["connect", "pair", "--look"]).await;
    assert!(paired.contains("only be able to look") && paired.contains("It works once"), "{paired}");
    // A device that may only look joins with that link.
    let phone = s.scratch().join("phone-home");
    std::fs::create_dir_all(&phone).unwrap();
    let (joined_it, said) =
        octet_at(&phone, &phone, &["connect", "join", &link_in(&paired), "--name", "Phone", "--window-only"])
            .await;
    assert!(joined_it && said.contains("This computer joined Server as Phone."), "{said}");
    let devices = ok(p, &["connect", "devices"]).await;
    let row = devices.lines().find(|line| line.starts_with("Phone")).expect("the phone is not listed");
    assert!(row.contains("window only") && row.contains("may only look"), "{devices}");
    // It is told the hub's sentence when it asks for what it may not.
    let only_look = "This device may only look. Managing devices needs a device that may do everything.";
    for args in [&["connect", "devices"][..], &["connect", "pair"], &["connect", "devices", "--remove", "PC"]]
    {
        let (worked, said) = octet_at(&phone, &phone, args).await;
        assert!(!worked, "{args:?}: {said}");
        assert_eq!(said.trim(), format!("octet: {only_look}"), "{args:?}");
    }
    // It sees the machines and may look at one, and nothing more.
    let (worked, from_phone) = octet_at(&phone, &phone, &["machines"]).await;
    assert!(worked, "{from_phone}");
    assert!(
        from_phone.contains("Server") && from_phone.contains("This computer (Phone) is not in the list"),
        "{from_phone}"
    );
    let (worked, said) = octet_at(&phone, &phone, &["--on", "Server", "threads"]).await;
    assert!(worked && said.contains(&title), "{said}");
    let (worked, said) =
        octet_at(&phone, &phone, &["--on", "Server", "run", "let me", "--cwd", &folder]).await;
    assert!(!worked, "{said}");
    assert_eq!(said.trim(), "octet: This device may only look at Server.");
    // Removing a device from a computer that joined.
    let (worked, said) = octet(p, &["connect", "devices", "--remove", "Nobody"]).await;
    assert!(!worked && said.contains("No device here is called Nobody."), "{said}");
    let removed = ok(p, &["connect", "devices", "--remove", "Phone"]).await;
    assert!(removed.contains("Removed Phone. It is cut off now"), "{removed}");
    // It could only look, so it was never given the key for sharing secrets.
    assert!(!removed.contains("octet connect new-key"), "{removed}");
    assert!(!ok(p, &["connect", "devices"]).await.contains("Phone"));
    let (worked, said) = octet_at(&phone, &phone, &["machines"]).await;
    assert!(!worked, "a removed device was let in: {said}");
    assert_eq!(s.client.threads(true).await.unwrap().len(), 1, "something was started after all");

    // 8, the last part: the server's link is not there. Its threads are
    // read from Connect's copy of them; nothing else is done there.
    assert!(octet_engine::stop_engine(&s.paths, false).await.unwrap());
    soon("the server to be listed as off", || async { row_of(p, "Server").await.contains(" off") }).await;
    let row = row_of(p, "Server").await;
    assert!(row.ends_with("its conversations can be read from Connect's copy"), "{row}");
    let (worked, said) = octet(p, &["--on", "Server", "threads"]).await;
    assert!(worked, "{said}");
    assert!(
        said.contains("Server is off. This is Connect's copy of its conversations; it can only be read.")
            && said.contains(&title),
        "{said}"
    );
    let (worked, said) = octet(p, &["--on", "Server", "run", "--thread", short, "not now"]).await;
    assert!(!worked, "{said}");
    assert_eq!(said.trim(), "octet: Server is off. Connect's copy of its conversations can only be read.");

    two.finish().await;
}

/// The line of `octet machines` for one machine.
async fn row_of(h: &Harness, name: &str) -> String {
    let said = ok(h, &["machines"]).await;
    said.lines().find(|line| line.starts_with(name)).unwrap_or_default().to_string()
}

// ───────────────────────── the interactive screen ─────────────────────────

/// 12: the screen with `--on` shows the server's threads, works there, and
/// leaves with the sentence when the server can no longer be reached.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_screen_opens_on_another_machine_and_leaves_when_it_is_lost() {
    let two = Two::start("reach-screen").await;
    let (s, p) = (&two.s, &two.p);
    s.account("claude", "main").await;
    let kept = s.thread().await;
    s.client.rename(&kept, "kept on the server").await.unwrap();
    let folder: PathBuf = s.project.clone();

    let mut term = Terminal::open_with(p, |command| {
        command.arg("--on");
        command.arg("Server");
        command.arg("--cwd");
        command.arg(Path::new(&folder));
    });
    // It shows the server's thread, and the server's account.
    term.see_all(&["kept on the server", "New thread", "main"]);
    // A message typed here is answered there.
    term.say("hello over there");
    term.see("You said: hello over there");
    // A file of this computer is sent there, and goes with the message.
    let note = p.project.join("note.txt");
    std::fs::write(&note, "a note from the PC's screen").unwrap();
    // (A name is looked up in the folder the terminal is in, here.)
    term.say("/attach note.txt");
    term.see("It goes with your next message.");
    term.say("with the note");
    term.see("You said: with the note");
    let there = s.client.threads(false).await.unwrap();
    assert_eq!(there.len(), 2);
    let mut sent = Vec::new();
    for thread in &there {
        s.wait_idle(&thread.meta.id).await;
        for event in s.client.subscribe(&thread.meta.id, 0).await.unwrap().1 {
            if let EventKind::UserMessage { attachments, .. } = event.kind {
                sent.extend(attachments.into_iter().map(|file| file.path));
            }
        }
    }
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].starts_with(s.paths.attachments_dir()), "a path on the server: {sent:?}");
    assert_eq!(std::fs::read_to_string(&sent[0]).unwrap(), "a note from the PC's screen");
    assert!(there.iter().all(|thread| thread.meta.project_dir == s.project));
    assert!(p.client.threads(true).await.unwrap().is_empty(), "the thread was started on the PC");
    // What works on the computer itself says so instead of doing it here.
    term.say("/update");
    term.see("`octet update` works on the computer itself. Run it on Server.");
    for thread in &there {
        s.wait_idle(&thread.meta.id).await;
    }

    // The server goes away: the screen leaves and says why.
    assert!(octet_engine::stop_engine(&s.paths, false).await.unwrap());
    assert_eq!(term.closed(), 1);
    term.see("octet: The connection to Server was lost.");
    assert!(p.client.threads(true).await.unwrap().is_empty());

    drop(term);
    two.finish().await;
}
