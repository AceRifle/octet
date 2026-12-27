//! Octet Connect with two Octets on one computer: a scratch home that plays
//! the server (S: the hub and a machine) and one that plays the PC (P: a
//! machine that joined). The hub listens on a free port of 127.0.0.1, the
//! commands are the real `octet connect …`, and the remote window is a
//! `Session` of the test's own. No internet, no Tailscale, no real key
//! store.

mod common;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use common::connect::*;
use common::*;
use octet_accounts::secrets;
use octet_connect::files;
use octet_connect::{link, Channel, Session};
use octet_core::event::{Event, EventKind, StopReason};
use octet_core::paths::Paths;
use octet_core::proto::{EngineFrame, Notification, Request, Response, UiFrame};

// ───────────────────────── a window somewhere else ─────────────────────────

/// Whether a channel was answered by Connect from its copy of a machine
/// that cannot answer itself, rather than by the machine.
fn is_copy(channel: &Channel) -> bool {
    channel.welcome.capabilities.iter().any(|name| name == "mirror")
}

/// A window on another device: requests go out through a channel, answers
/// and notifications come back through it.
struct Remote {
    channel: Channel,
    next_id: u64,
    /// Events received for threads nobody has asked about yet.
    events: Vec<(String, Event)>,
    /// The newest stored event seen per thread (repeats are dropped).
    seen: HashMap<String, u64>,
    /// What the terminals this window follows have printed.
    printed: HashMap<String, Vec<u8>>,
}

impl Remote {
    async fn open(session: &Session, machine: &str) -> Remote {
        session.up().await.expect("the session did not come up");
        let channel = session.open(machine).await.expect("the machine was not opened");
        Remote { channel, next_id: 100, events: Vec::new(), seen: HashMap::new(), printed: HashMap::new() }
    }

    /// The next frame; `None` when the channel has closed.
    async fn frame(&mut self) -> Option<EngineFrame> {
        loop {
            let text = tokio::time::timeout(PATIENCE, self.channel.next())
                .await
                .unwrap_or_else(|_| panic!("nothing came through the channel for {PATIENCE:?}"))?;
            // (What this build does not know is skipped, as a window does.)
            if let Ok(frame) = serde_json::from_str(&text) {
                return Some(frame);
            }
        }
    }

    fn keep(&mut self, notification: Notification) {
        match notification {
            Notification::Event { thread, event } => {
                let repeat =
                    event.seq.is_some_and(|seq| self.seen.get(&thread).is_some_and(|last| seq <= *last));
                if !repeat {
                    if let Some(seq) = event.seq {
                        self.seen.insert(thread.clone(), seq);
                    }
                    self.events.push((thread, event));
                }
            }
            Notification::TerminalOutput { id, data, .. } => {
                let bytes = base64::engine::general_purpose::STANDARD.decode(data).expect("not base64");
                self.printed.entry(id).or_default().extend(bytes);
            }
            _ => {}
        }
    }

    /// The answer to the request with this number.
    async fn answer_to(&mut self, wanted: u64) -> Result<Response, String> {
        loop {
            match self.frame().await {
                Some(EngineFrame::Response { id, ok, err }) if id == wanted => {
                    return match (ok, err) {
                        (Some(response), _) => Ok(response),
                        (None, err) => Err(err.unwrap_or_default()),
                    }
                }
                Some(EngineFrame::Response { .. }) => {}
                Some(EngineFrame::Notify(notification)) => self.keep(notification),
                None => panic!("the channel closed before the answer came: {:?}", self.channel.why()),
            }
        }
    }

    async fn ask(&mut self, req: Request) -> Result<Response, String> {
        self.next_id += 1;
        let id = self.next_id;
        self.channel.send(&UiFrame { id, req, request_id: None }).expect("the channel is closed");
        self.answer_to(id).await
    }

    /// Events of `thread` up to and including the first one `done` accepts.
    async fn until(&mut self, thread: &str, done: impl Fn(&EventKind) -> bool) -> Vec<Event> {
        let mut events = Vec::new();
        loop {
            while let Some(at) = self.events.iter().position(|(from, _)| from == thread) {
                let event = self.events.remove(at).1;
                let finished = done(&event.kind);
                events.push(event);
                if finished {
                    return events;
                }
            }
            match self.frame().await {
                Some(EngineFrame::Notify(notification)) => self.keep(notification),
                Some(_) => {}
                None => panic!("the channel closed while waiting for events: {:?}", self.channel.why()),
            }
        }
    }

    /// Wait until the terminal has printed `text`.
    async fn sees(&mut self, terminal: &str, text: &str) {
        let printed = |remote: &Remote| {
            String::from_utf8_lossy(remote.printed.get(terminal).map(Vec::as_slice).unwrap_or_default())
                .into_owned()
        };
        while !printed(self).contains(text) {
            match self.frame().await {
                Some(EngineFrame::Notify(notification)) => self.keep(notification),
                Some(_) => {}
                None => panic!("the channel closed; the terminal had printed: {}", printed(self)),
            }
        }
    }

    /// Wait for the channel to close, within `limit`: why it did.
    async fn closed(&mut self, limit: Duration) -> String {
        let closing = async { while self.channel.next().await.is_some() {} };
        tokio::time::timeout(limit, closing).await.expect("the channel stayed open");
        self.channel.why().unwrap_or_default().to_string()
    }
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

fn refused(answer: Result<Response, String>) -> String {
    match answer {
        Err(why) => why,
        Ok(response) => panic!("it was not refused: {response:?}"),
    }
}

/// A command that prints a word in the shell of this system, put together
/// by the shell (so that it is not merely the echo of what was typed).
fn say(word_start: &str, word_end: &str) -> String {
    if cfg!(windows) {
        format!("Write-Output ('{word_start}' + '{word_end}')\r")
    } else {
        format!("printf '%s%s\\n' '{word_start}' '{word_end}'\r")
    }
}

// ───────────────────────── the tests ─────────────────────────

/// (a) setting up, pairing and joining by the real commands; (b) a window
/// with the PC's identity drives the server; (f) what is not a request of
/// this build; (h) what the link writes down.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_octets_are_joined_and_one_is_driven_from_the_other() {
    let two = Two::start("connect-drive").await;
    let (s, p) = (&two.s, &two.p);

    // (a) Each says how it is going, and the hub lists two machines.
    let on_server = ok(s, &["connect", "status"]).await;
    assert!(
        on_server.contains(&format!("Connect is running on this computer as Server (port {})", two.port)),
        "{on_server}"
    );
    assert!(on_server.contains("2 devices may come in"), "{on_server}");
    assert!(
        on_server.contains("Server (runs threads)") && on_server.contains("PC (runs threads)"),
        "{on_server}"
    );
    assert!(on_server.contains("This computer is part of it as Server"), "{on_server}");
    assert!(on_server.contains("Its link to Connect is up."), "{on_server}");
    let on_pc = ok(p, &["connect", "status"]).await;
    assert!(
        on_pc.contains(&format!("joined to the Connect at ws://127.0.0.1:{} as PC", two.port)),
        "{on_pc}"
    );
    assert!(on_pc.contains("Its link to Connect is up."), "{on_pc}");
    let devices = ok(s, &["connect", "devices"]).await;
    let rows: Vec<&str> = devices.lines().filter(|line| line.contains("runs threads")).collect();
    assert_eq!(rows.len(), 2, "{devices}");
    assert!(
        rows.iter().all(|row| row.contains("may do anything") && row.contains("connected now")),
        "{devices}"
    );
    // The computer Connect runs on is marked, and only that one.
    let marked: Vec<&str> = devices.lines().filter(|line| line.contains("(Connect runs here)")).collect();
    assert!(marked.len() == 1 && marked[0].starts_with("Server"), "{devices}");
    // Joining twice, and using a link twice, is refused with what to do.
    let (again, said) = octet(p, &["connect", "join", "octet://join/x"]).await;
    assert!(!again && said.contains("Leave it first with: octet connect leave"), "{said}");
    // Setting up again keeps what is there.
    let again = ok(s, &["connect", "setup"]).await;
    assert!(again.contains("Connect is already set up on this computer as Server"), "{again}");
    assert!(again.contains("already part of it as Server"), "{again}");
    assert_eq!(joined(&s.paths).device, two.server);
    // The devices can be asked for from a computer that joined, too: it
    // asks through its own connection (more of it in `connect_reach.rs`).
    let from_pc = ok(p, &["connect", "devices"]).await;
    assert_eq!(from_pc.lines().filter(|line| line.contains("runs threads")).count(), 2, "{from_pc}");
    let marked: Vec<&str> = from_pc.lines().filter(|line| line.contains("(Connect runs there)")).collect();
    assert!(marked.len() == 1 && marked[0].starts_with("Server"), "{from_pc}");

    // (b) A window with the PC's identity opens the server.
    s.account("claude", "main").await;
    let session = window(&p.paths);
    let mut remote = Remote::open(&session, &two.server).await;
    assert_eq!(remote.channel.welcome.version, octet_core::version());
    assert!(remote.channel.welcome.capabilities.iter().any(|name| name == "folders"));
    let Ok(Response::Threads(threads)) = remote.ask(Request::ThreadList { include_archived: true }).await
    else {
        panic!("no thread list")
    };
    assert!(threads.is_empty());

    let create = Request::ThreadCreate {
        project_dir: s.project.clone(),
        target: None,
        account: None,
        permission: None,
        title: None,
        profile: None,
        isolation: None,
    };
    let Ok(Response::Thread(thread)) = remote.ask(create).await else { panic!("no thread") };
    let thread = thread.meta.id;
    assert!(s.client.threads(true).await.unwrap().iter().any(|known| known.meta.id == thread));
    let subscribe = Request::ThreadSubscribe { thread: thread.clone(), from_seq: 0 };
    assert!(matches!(remote.ask(subscribe).await, Ok(Response::Subscribed { .. })));

    // A message, and the stand-in agent's answer as events through the channel.
    const SECRET: &str = "the-words-nobody-else-should-read";
    remote.ask(send(&thread, SECRET)).await.expect("the message was not taken");
    let turn = remote.until(&thread, |kind| matches!(kind, EventKind::TurnCompleted { .. })).await;
    assert_eq!(answer(&turn), format!("You said: {SECRET}"));
    assert_eq!(stop_reason(&turn), StopReason::Completed);
    s.wait_idle(&thread).await;

    // Stopping a long answer from the other device.
    remote.ask(send(&thread, "[slow] long job")).await.unwrap();
    remote.until(&thread, |kind| matches!(kind, EventKind::AssistantDelta { .. })).await;
    remote.ask(Request::Interrupt { thread: thread.clone() }).await.expect("it was not stopped");
    let stopped = remote.until(&thread, |kind| matches!(kind, EventKind::TurnCompleted { .. })).await;
    assert_eq!(stop_reason(&stopped), StopReason::Interrupted);
    s.wait_idle(&thread).await;

    // The folders of the server, for choosing where a thread works.
    let folders = s.scratch().join("folders");
    for name in ["beta", "Alpha", ".hidden"] {
        std::fs::create_dir_all(folders.join(name)).unwrap();
    }
    std::fs::create_dir_all(folders.join("beta").join(".git")).unwrap();
    std::fs::write(folders.join("a-file.txt"), "x").unwrap();
    let Ok(Response::Folders(list)) = remote.ask(Request::Folders { path: Some(folders.clone()) }).await
    else {
        panic!("no folder list")
    };
    assert_eq!(list.path, folders);
    assert_eq!(list.parent, Some(s.scratch()));
    let names: Vec<(&str, bool)> =
        list.folders.iter().map(|folder| (folder.name.as_str(), folder.git)).collect();
    assert_eq!(names, [("Alpha", false), ("beta", true)]);
    assert!(!list.roots.is_empty());
    let missing = refused(remote.ask(Request::Folders { path: Some(folders.join("not-there")) }).await);
    assert!(missing.contains("cannot be opened"), "{missing}");
    // Left out: `projects` in the home folder (the tests have a home of their own).
    let projects = PathBuf::from(std::env::var_os("OCTET_USER_HOME").unwrap()).join("projects");
    std::fs::create_dir_all(projects.join("from-far-away")).unwrap();
    let Ok(Response::Folders(usual)) = remote.ask(Request::Folders { path: None }).await else {
        panic!("no folder list for the usual place")
    };
    assert_eq!(usual.path, projects);
    assert!(usual.folders.iter().any(|folder| folder.name == "from-far-away"), "{usual:?}");

    // A terminal on the server, typed into from the other device.
    let open = Request::TerminalOpen { thread: thread.clone(), cols: 100, rows: 30 };
    let Ok(Response::Terminal(terminal)) = remote.ask(open).await else { panic!("no terminal") };
    let attach = Request::TerminalAttach { id: terminal.id.clone() };
    assert!(matches!(remote.ask(attach).await, Ok(Response::TerminalAttached { .. })));
    let typed = Request::TerminalInput { id: terminal.id.clone(), text: say("typed-from-", "far-away") };
    remote.ask(typed).await.expect("the terminal took nothing");
    remote.sees(&terminal.id, "typed-from-far-away").await;
    remote.ask(Request::TerminalClose { id: terminal.id.clone() }).await.expect("the terminal did not close");

    // (f) A request this build does not know is answered, and the channel
    // goes on working.
    remote.channel.send_text(r#"{"id":5,"req":{"made_up":{}}}"#).unwrap();
    let unknown = refused(remote.answer_to(5).await);
    assert_eq!(
        unknown,
        format!("Server's Octet ({}) does not know this request. Update Octet there.", octet_core::version())
    );
    // Nothing sent through a channel is taken as the greeting of a runner,
    // of a terminal's host or of the browser's helper: the link has said
    // the only `Hello`.
    let helper = serde_json::json!({ "role": "browser", "version": octet_core::version(),
        "protocol": octet_core::PROTOCOL });
    remote.channel.send_text(&helper.to_string()).unwrap();
    let runner = serde_json::json!({ "role": "runner", "version": octet_core::version(),
        "protocol": octet_core::PROTOCOL, "thread": "t-made-up" });
    remote.channel.send_text(&runner.to_string()).unwrap();
    let host = serde_json::json!({ "role": "terminal", "version": octet_core::version(),
        "protocol": octet_core::PROTOCOL });
    remote.channel.send_text(&host.to_string()).unwrap();
    let Ok(Response::Status(status)) = remote.ask(Request::Status).await else { panic!("no status") };
    assert!(status.runners.iter().all(|runner| runner.thread != "t-made-up"), "{:?}", status.runners);
    assert_eq!(status.pid, s.client.status().await.unwrap().pid);

    // (h) The link's log on the server names what acted, and holds none of
    // what was said or typed.
    let log = std::fs::read_to_string(s.paths.logs_dir().join("link.log")).unwrap();
    for named in [
        "PC opened a connection (may do everything)".to_string(),
        "PC: thread_create".to_string(),
        format!("PC: send (thread {thread})"),
        format!("PC: interrupt (thread {thread})"),
        "PC: folders".to_string(),
        format!("PC: terminal_open (thread {thread})"),
        "PC: terminal_input".to_string(),
        "PC: terminal_close".to_string(),
        "PC: a request this Octet does not know refused".to_string(),
    ] {
        assert!(log.contains(&named), "`{named}` is not in the link's log:\n{log}");
    }
    for never in
        [SECRET, "long job", "typed-from", "far-away", "Write-Output", "printf", "made_up", "t-made-up"]
    {
        assert!(!log.contains(never), "`{never}` is in the link's log:\n{log}");
    }
    // Looking is not written down.
    assert!(!log.contains("thread_list") && !log.contains("thread_subscribe"), "{log}");
    // Nor is anything secret anywhere else under the server's logs.
    let hub_log = std::fs::read_to_string(s.paths.logs_dir().join("hub.log")).unwrap();
    assert!(!hub_log.contains(SECRET), "{hub_log}");
    // Coming up is said once, however often the list of machines changed since.
    assert_eq!(log.matches("link: connected as Server").count(), 1, "{log}");
    // Every line of both logs begins with the time, written the same way.
    for (who, text) in [("link", &log), ("connect", &hub_log)] {
        assert!(!text.trim().is_empty());
        for line in text.lines() {
            let timed = line.strip_prefix('[').and_then(|rest| rest.split_once(&format!(" UTC] {who}: ")));
            let time = timed.unwrap_or_else(|| panic!("a line of the {who} log has no time: {line}")).0;
            assert!(time.starts_with("20") && time.contains(':'), "{line}");
        }
    }

    drop(remote);
    drop(session);
    two.finish().await;
}

/// (c) a device that may only look; (d) the server's own switch; (g) the
/// server's engine is stopped and started again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_request_is_held_to_the_device_and_to_the_machines_switch() {
    let two = Two::start("connect-rights").await;
    let (s, p) = (&two.s, &two.p);
    s.account("claude", "main").await;
    let thread = s.thread().await;

    // (c) A window-only device that may only look.
    let phone = s.scratch().join("phone-home");
    std::fs::create_dir_all(&phone).unwrap();
    let paired = ok(s, &["connect", "pair", "--look"]).await;
    assert!(paired.contains("only be able to look"), "{paired}");
    let (joined_it, said) =
        octet_at(&phone, &phone, &["connect", "join", &link_in(&paired), "--name", "Phone", "--window-only"])
            .await;
    assert!(joined_it, "{said}");
    assert!(said.contains("This computer joined Server as Phone."), "{said}");
    assert!(said.contains("It may only look") && said.contains("cannot be reached itself"), "{said}");
    let phone_paths = Paths::at(&phone);
    assert!(!joined(&phone_paths).machine);
    let devices = ok(s, &["connect", "devices"]).await;
    let row = devices.lines().find(|line| line.starts_with("Phone")).expect("the phone is not listed");
    assert!(row.contains("window only") && row.contains("may only look"), "{devices}");

    let phone_session = window(&phone_paths);
    let mut looking = Remote::open(&phone_session, &two.server).await;
    let Ok(Response::Threads(threads)) = looking.ask(Request::ThreadList { include_archived: false }).await
    else {
        panic!("a device that may look got no thread list")
    };
    assert_eq!(threads.len(), 1);
    let subscribe = Request::ThreadSubscribe { thread: thread.clone(), from_seq: 0 };
    assert!(matches!(looking.ask(subscribe).await, Ok(Response::Subscribed { .. })));
    // Acting is answered with the sentence, by the link.
    assert_eq!(refused(looking.ask(send(&thread, "do it")).await), "This device may only look at Server.");
    // Nor may it answer a question with choices.
    let answer = Request::Answer {
        thread: thread.clone(),
        question_id: "q-1".into(),
        answers: Vec::new(),
        dismissed: true,
    };
    assert_eq!(refused(looking.ask(answer).await), "This device may only look at Server.");
    assert_eq!(
        refused(looking.ask(Request::Folders { path: None }).await),
        "This device may only look at Server."
    );
    // Dictation makes the text of a message: a device that may only look
    // cannot hand a recording here; the list of speech models it may see.
    for dictation in [
        Request::DictationPut { id: "rec-1".into(), index: 0, data: "AAAA".into() },
        Request::DictationWrite {
            id: "rec-1".into(),
            place: octet_core::proto::DictationPlace::Computer { model: None },
            language: None,
            words: Vec::new(),
        },
        Request::DictationStop { id: "rec-1".into() },
    ] {
        assert_eq!(refused(looking.ask(dictation).await), "This device may only look at Server.");
    }
    let Ok(Response::SpeechModels(models)) = looking.ask(Request::SpeechModels {}).await else {
        panic!("a device that may look got no list of speech models")
    };
    assert!(!models.is_empty() && models.iter().all(|model| !model.downloaded));
    // The branch of a thread and its pull request it may ask for, as the
    // thread's page shows them (this thread's folder is not in git: no branch).
    let asked = Request::PullRequests { threads: vec![thread.clone(), "not-a-thread".into()], fresh: true };
    let Ok(Response::PullRequests { found }) = looking.ask(asked).await else {
        panic!("a device that may look could not ask for the threads' pull requests")
    };
    assert_eq!(found, [octet_core::proto::ThreadGit { thread: thread.clone(), ..Default::default() }]);
    // Nothing reached the engine: the thread has no event, and is not working.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(s.history(&thread).await.is_empty());
    assert!(s.snapshot(&thread).await.queue.is_empty());
    // A device that may only look cannot manage devices either.
    let asked = phone_session.ask(octet_connect::Ask::Devices).await;
    assert!(asked.is_err(), "{asked:?}");

    // Stopping Octet is for the computer itself, whoever asks.
    let pc_session = window(&p.paths);
    let mut remote = Remote::open(&pc_session, &two.server).await;
    let engine = s.client.status().await.unwrap().pid;
    assert_eq!(refused(remote.ask(Request::Quit {}).await), "This can only be done at Server itself.");
    assert_eq!(
        refused(remote.ask(Request::Shutdown { for_update: false }).await),
        "This can only be done at Server itself."
    );
    // So is a program's own sign-in in a terminal: neither a device that may
    // do everything nor one that may only look starts one there.
    let sign_in_terminal = || Request::SignInTerminal { provider: "claude".into(), cols: 80, rows: 24 };
    assert_eq!(refused(remote.ask(sign_in_terminal()).await), "This can only be done at Server itself.");
    assert_eq!(refused(looking.ask(sign_in_terminal()).await), "This can only be done at Server itself.");
    // Updating (or installing) a program is for a device that may act
    // (since 2026-12-02): it reaches the engine, which answers for itself;
    // a device that may only look is refused. Which versions are there a
    // device that may only look may ask.
    let update = || Request::ProviderUpdate { provider: "claude".into() };
    let updated = refused(remote.ask(update()).await);
    assert_ne!(updated, "This can only be done at Server itself.");
    assert_ne!(updated, "This device may only look at Server.");
    assert_eq!(refused(looking.ask(update()).await), "This device may only look at Server.");
    let install = || Request::ProviderInstall { provider: "claude".into() };
    assert_eq!(refused(looking.ask(install()).await), "This device may only look at Server.");
    let versions = looking.ask(Request::ProviderVersions { fresh: true }).await;
    assert!(matches!(versions, Ok(Response::ProviderVersions { .. })), "{versions:?}");
    // A sign-in asked from another device is that device's: the code way,
    // even when the frame asks for one without a code at the computer
    // (which would open a browser there).
    s.sign_ins_wait();
    let asked = Request::SignInStart {
        provider: "antigravity".into(),
        label: None,
        device: false,
        account: None,
        code_free: true,
        again: None,
    };
    let Ok(Response::SignIn(step)) = remote.ask(asked).await else { panic!("the sign-in did not begin") };
    assert!(!step.opened && step.wants_code && step.why_code.is_none(), "{step:?}");
    let record = std::fs::read_to_string(s.agy_home().join("acp-record.jsonl")).unwrap_or_default();
    let record: Vec<serde_json::Value> =
        record.lines().filter_map(|line| serde_json::from_str(line).ok()).collect();
    let starts: Vec<&serde_json::Value> = record.iter().filter_map(|entry| entry.get("start")).collect();
    assert_eq!(starts.len(), 1, "{record:?}");
    assert_eq!(starts[0]["args"], serde_json::json!(["acp", "--login"]), "{record:?}");
    assert!(record.iter().all(|entry| entry["method"] != "authenticate"), "{record:?}");
    assert!(remote.ask(Request::SignInCancel { id: step.id }).await.is_ok());
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(s.client.status().await.unwrap().pid, engine, "the engine was stopped or replaced");

    // (d) The server lets other devices only look: the PC's next message is
    // refused on the channel it already has.
    let listed = ok(s, &["settings"]).await;
    assert!(
        listed.lines().any(|line| line.starts_with("connect") && line.contains("everything")),
        "{listed}"
    );
    let set = ok(s, &["settings", "connect", "look"]).await;
    assert!(set.contains("connect is now look."), "{set}");
    assert_eq!(ok(s, &["settings", "connect"]).await.trim(), "look");
    // (The link hears of the change a moment after the command returns.)
    let mut answered = remote.ask(send(&thread, "first")).await;
    for _ in 0..50 {
        if answered.is_err() {
            break;
        }
        s.wait_idle(&thread).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        answered = remote.ask(send(&thread, "again")).await;
    }
    assert_eq!(refused(answered), "Server lets other devices only look right now.");
    // Looking still works.
    assert!(remote.ask(Request::ThreadList { include_archived: false }).await.is_ok());

    // Back to everything: it works again, on the same channel.
    ok(s, &["settings", "connect", "everything"]).await;
    s.wait_idle(&thread).await;
    let mut answered = remote.ask(send(&thread, "now it may")).await;
    for _ in 0..50 {
        if answered.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        answered = remote.ask(send(&thread, "now it may")).await;
    }
    answered.expect("the message was refused after the switch went back");
    s.wait_idle(&thread).await;

    // Only a copy: what is open closes, and nothing on the server itself
    // can be opened: Connect answers from its copy of the server's
    // conversations instead, which can only be read.
    let set = ok(s, &["settings", "connect", "copy"]).await;
    assert!(
        set.contains(
            "connect is now copy. Your other devices can read Connect's copy of this computer's conversations, and nothing else: nothing here can be opened or done from another device."
        ),
        "{set}"
    );
    assert!(!set.contains("is kept"), "{set}");
    let copy = "Server is closed to other devices right now. Nothing there can be opened from outside.";
    assert_eq!(remote.closed(PATIENCE).await, copy);
    let opened = pc_session.open(&two.server).await.expect("Connect's copy of the server was not opened");
    assert_eq!(opened.welcome.capabilities, ["mirror"]);
    drop(opened);
    let (wrong, said) = octet(s, &["settings", "connect", "sometimes"]).await;
    assert!(!wrong && said.contains("is not one of: everything, look, copy"), "{said}");
    ok(s, &["settings", "connect", "everything"]).await;
    let mut remote = None;
    for _ in 0..100 {
        match pc_session.open(&two.server).await {
            // (Not Connect's copy of it any more: the server itself.)
            Ok(channel) if !is_copy(&channel) => {
                remote = Some(channel);
                break;
            }
            _ => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
    let channel = remote.expect("the server could not be opened after the switch went back");
    let mut remote =
        Remote { channel, next_id: 500, events: Vec::new(), seen: HashMap::new(), printed: HashMap::new() };
    assert!(matches!(remote.ask(Request::Status).await, Ok(Response::Status(_))));

    // The refusals are in the link's log, by name, without the message.
    let log = std::fs::read_to_string(s.paths.logs_dir().join("link.log")).unwrap();
    assert!(log.contains(&format!("Phone: send (thread {thread}) refused")), "{log}");
    assert!(log.contains("PC: quit refused") && log.contains("PC: shutdown refused"), "{log}");
    assert!(!log.contains("do it") && !log.contains("now it may"), "{log}");

    // (g) The server's engine is stopped and started again: the channel
    // that was open closes with a reason, the old link ends with its engine
    // and a new one arrives at the hub.
    let old_link = link_now(&s.paths);
    assert!(octet_engine::stop_engine(&s.paths, false).await.unwrap());
    let why = remote.closed(Duration::from_secs(20)).await;
    assert!(!why.is_empty(), "the channel closed without a reason");
    let mut two = two;
    two.s.reconnect().await;
    let (s, p) = (&two.s, &two.p);
    soon("a fresh link for the new engine", || async {
        link::read_status(&s.paths).is_some_and(|status| status.pid != old_link.pid || !old_link.runs())
            && link_up(&s.paths)
    })
    .await;
    assert!(!old_link.runs(), "the old link is still running");
    soon("the server to be back at the hub", || async {
        ok(s, &["connect", "status"]).await.contains("Server (runs threads)")
    })
    .await;
    let mut again = None;
    for _ in 0..100 {
        match pc_session.open(&two.server).await {
            // (While its engine is away, Connect answers from its copy.)
            Ok(channel) if !is_copy(&channel) => {
                again = Some(channel);
                break;
            }
            _ => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
    let channel = again.expect("the server could not be opened after its engine came back");
    let mut remote =
        Remote { channel, next_id: 900, events: Vec::new(), seen: HashMap::new(), printed: HashMap::new() };
    let Ok(Response::Threads(threads)) = remote.ask(Request::ThreadList { include_archived: false }).await
    else {
        panic!("no thread list from the new engine")
    };
    assert_eq!(threads.len(), 1);
    assert!(link_up(&p.paths));

    drop(remote);
    drop(looking);
    drop(pc_session);
    drop(phone_session);
    two.finish().await;
}

/// (e) a device that is removed on the server is cut off at once, and its
/// link stops and says why.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_removed_device_is_cut_off_within_seconds() {
    let two = Two::start("connect-remove").await;
    let (s, p) = (&two.s, &two.p);
    let session = window(&p.paths);
    let mut remote = Remote::open(&session, &two.server).await;
    assert!(matches!(remote.ask(Request::Status).await, Ok(Response::Status(_))));

    let (unknown, said) = octet(s, &["connect", "devices", "--remove", "Nobody"]).await;
    assert!(!unknown && said.contains("No device here is called Nobody."), "{said}");
    // The computer Connect runs on is not removed from it, from either side.
    let stays = "Connect runs on Server, so Server cannot be removed from it. To take Connect off that computer, run there: octet connect remove";
    for from in [s, p] {
        let (worked, said) = octet(from, &["connect", "devices", "--remove", "Server"]).await;
        assert!(!worked && said.contains(stays), "{said}");
    }
    assert!(ok(s, &["connect", "devices"]).await.contains("Server"));
    assert!(matches!(remote.ask(Request::Status).await, Ok(Response::Status(_))), "and it is still reached");
    let removed = ok(s, &["connect", "devices", "--remove", "PC"]).await;
    assert!(removed.contains("Removed PC. It is cut off now"), "{removed}");

    // The channel that was open closes, and so does the PC's own way in.
    let why = remote.closed(Duration::from_secs(5)).await;
    assert!(!why.is_empty());
    assert!(session.up().await.is_err(), "a removed device was let in again");
    let devices = ok(s, &["connect", "devices"]).await;
    assert!(!devices.contains("PC"), "{devices}");

    // The PC's link stops, and the PC says why.
    soon("the PC's link to stop", || async {
        link::read_status(&p.paths).is_some_and(|status| status.state == "stopped") && link_gone(&p.paths)
    })
    .await;
    let on_pc = ok(p, &["connect", "status"]).await;
    assert!(on_pc.contains("Its link to Connect has stopped:"), "{on_pc}");
    assert!(
        on_pc.contains("was removed from Connect") || on_pc.contains("does not know this device"),
        "{on_pc}"
    );
    // It is not started again at once to be turned away again.
    let stopped = link::read_status(&p.paths).unwrap();
    tokio::time::sleep(Duration::from_secs(7)).await;
    assert_eq!(link::read_status(&p.paths).unwrap(), stopped);

    // The server itself is still there.
    assert!(link_up(&s.paths));
    drop(remote);
    drop(session);
    two.finish().await;
}

/// (i) leaving: the hub forgets the device, and what the computer kept
/// about Connect is gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn leaving_takes_the_computer_out_again() {
    let two = Two::start("connect-leave").await;
    let (s, p) = (&two.s, &two.p);
    let old_link = link_now(&p.paths);
    assert!(secrets::connect_key(&p.paths, "device").is_some());

    // The computer Connect runs on cannot leave it.
    let (left, said) = octet(s, &["connect", "leave"]).await;
    assert!(!left && said.contains("octet connect stop"), "{said}");
    assert!(files::read_joined(&s.paths).unwrap().is_some());

    let left = ok(p, &["connect", "leave"]).await;
    assert!(left.contains("This computer left its Connect. Your threads stay here"), "{left}");
    assert!(!left.contains("could not be told"), "{left}");
    assert_eq!(files::read_joined(&p.paths).unwrap(), None);
    assert_eq!(secrets::connect_key(&p.paths, "device"), None);
    let devices = ok(s, &["connect", "devices"]).await;
    assert!(!devices.contains("PC") && devices.contains("Server"), "{devices}");
    soon("the PC's link to end", || async { !old_link.runs() }).await;
    let on_pc = ok(p, &["connect", "status"]).await;
    assert!(on_pc.contains("has not joined one"), "{on_pc}");
    assert!(ok(p, &["connect", "leave"]).await.contains("has not joined a Connect"));

    // Stopping and starting Connect on the server: the server comes back by itself.
    let stopped = ok(s, &["connect", "stop"]).await;
    assert!(stopped.contains("Connect is stopped."), "{stopped}");
    assert!(ok(s, &["connect", "status"]).await.contains("but is not running"));
    let (paired, said) = octet(s, &["connect", "pair"]).await;
    assert!(!paired && said.contains("octet connect start"), "{said}");
    let started = ok(s, &["connect", "start"]).await;
    assert!(
        started.contains(&format!("Connect is running on this computer (port {})", two.port)),
        "{started}"
    );
    // Where nothing starts Connect with the computer, that is said (on
    // Linux the service, or the sentences about it, say what holds).
    let after_restart =
        "On this system Connect is not started with the computer. After a restart, start it with: octet connect start";
    assert_eq!(
        started.contains(after_restart),
        cfg!(not(any(target_os = "linux", target_os = "macos"))),
        "{started}"
    );
    let again = ok(s, &["connect", "start"]).await;
    assert!(again.contains("already running") && !again.contains(after_restart), "{again}");
    soon("the server's link to come back", || async { link_up(&s.paths) }).await;

    two.finish().await;
}

/// A computer that has neither says so, and how to begin.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_computer_without_connect_says_how_to_begin() {
    setup(&[]);
    let home: PathBuf =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("connect-none-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    // None of these starts anything.
    let (ok, said) = octet_at(&home, &home, &["connect", "status"]).await;
    assert!(ok && said.contains("octet connect setup") && said.contains("octet connect join"), "{said}");
    let (ok, said) = octet_at(&home, &home, &["connect", "pair"]).await;
    assert!(!ok && said.contains("octet connect setup"), "{said}");
    let (ok, said) = octet_at(&home, &home, &["connect", "start"]).await;
    assert!(!ok && said.contains("octet connect setup"), "{said}");
    let (ok, said) = octet_at(&home, &home, &["connect", "stop"]).await;
    assert!(ok && said.contains("not running"), "{said}");
    let (ok, said) = octet_at(&home, &home, &["connect", "join", "not-a-link"]).await;
    assert!(!ok, "{said}");
    assert_eq!(files::read_joined(&Paths::at(&home)).unwrap(), None);
    assert_eq!(secrets::connect_key(&Paths::at(&home), "device"), None);
    // The hidden programs leave at once where there is nothing for them.
    let (ok, said) = octet_at(&home, &home, &["__link"]).await;
    assert!(ok, "{said}");
    let (ok, said) = octet_at(&home, &home, &["__hub"]).await;
    assert!(!ok && said.contains("octet connect setup"), "{said}");
}
