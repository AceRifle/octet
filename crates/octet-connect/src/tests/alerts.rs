//! Alerts through the hub (a machine's engine said `alert`; the windows
//! that asked hear it), quiet connections, and what the hub says about how
//! new devices come in (`approval`, `public`).

use std::sync::Mutex;

use octet_core::ipc;
use octet_core::proto::{EngineFrame, Notification, Response, Settings, UiFrame};

use super::*;
use crate::client::{Alert, HubGate};

// ───────────────────────── helpers ─────────────────────────

/// A window session of `member` that asks for alerts (and may be quiet).
async fn listening(member: &Member, quiet: bool) -> Session {
    let mut options = member.options(Kind::Window);
    options.alerts = true;
    options.quiet = quiet;
    let session = Session::start(options).unwrap();
    soon(session.up()).await.unwrap();
    session
}

/// The next alert within `wait`, or none.
async fn alert_within(
    alerts: &mut tokio::sync::mpsc::UnboundedReceiver<Alert>,
    wait: Duration,
) -> Option<Alert> {
    tokio::time::timeout(wait, alerts.recv()).await.ok().flatten()
}

/// Everything (but pings and pongs) a raw socket hears within `wait`.
async fn heard_within(socket: &mut Raw, wait: Duration) -> Vec<Value> {
    let mut heard = Vec::new();
    let until = tokio::time::Instant::now() + wait;
    while let Ok(Some(said)) = tokio::time::timeout_at(until, socket.next()).await {
        heard.push(said);
    }
    heard
}

fn is_alert(value: &Value) -> bool {
    value.get("alert").is_some()
}

async fn set_approval(server: &Server, on: bool) {
    assert_eq!(server.ask(Question::SetApproval { on }).await.unwrap(), Reply::Done);
}

// ───────────────────────── A2: who hears an alert ─────────────────────────

#[tokio::test]
async fn an_alert_reaches_the_windows_that_asked_and_no_one_else() {
    let server = Server::start("alerts").await;
    let home = server.device("Server", true, false).await;
    let pc = server.device("PC", false, false).await;
    let phone = server.device("Phone", false, true).await;
    let quiet = server.device("Tablet", false, false).await;
    let deaf = server.device("Other", false, false).await;

    let mut machine = home.session(Kind::Machine).await;
    // The machine's own window, which asked: it never hears its own machine.
    let mut own = listening(&home, false).await;
    let mut asked = listening(&pc, false).await;
    // A device that may only look hears them too (it may read the threads).
    let mut looking = listening(&phone, false).await;
    let mut quietly = listening(&quiet, true).await;
    // A window that did not ask, by hand: the hub sends it nothing.
    let mut not_asked = raw(server.port).await;
    hello_by_hand(&mut not_asked, Kind::Window, deaf.id(), json!({}), &deaf.key, &server.key.public()).await;
    assert!(not_asked.next().await.unwrap().get("welcome").is_some());
    // A device that waits to be let in, which asked: nothing either.
    set_approval(&server, true).await;
    let invite = server.invite(false).await;
    let waiting_key = PrivateKey::new();
    let waiting = client::join_with(&invite, "Waits", false, &waiting_key, &fast()).await.unwrap();
    assert!(waiting.waiting.is_some());
    let mut outside = raw(server.port).await;
    hello_by_hand(
        &mut outside,
        Kind::Window,
        &waiting.device,
        json!({"alerts": true}),
        &waiting_key,
        &server.key.public(),
    )
    .await;
    assert!(outside.next().await.unwrap().get("waiting").is_some());
    // A window that says `alert` itself is not taken for a machine.
    let mut pretender = raw(server.port).await;
    hello_by_hand(&mut pretender, Kind::Window, deaf.id(), json!({}), &deaf.key, &server.key.public()).await;
    assert!(pretender.next().await.unwrap().get("welcome").is_some());
    pretender.send(json!({"alert": {"title": "Finished: not mine", "text": "no"}})).await;

    let mut own_alerts = own.alerts().unwrap();
    let mut asked_alerts = asked.alerts().unwrap();
    let mut looking_alerts = looking.alerts().unwrap();
    let mut quiet_alerts = quietly.alerts().unwrap();
    assert!(machine.alerts().is_none(), "a machine does not listen for alerts");

    machine.alert(
        Some("t_1".into()),
        "Finished: Fix the tests".into(),
        "The AI is done and waiting for you.".into(),
    );
    let wanted = Alert {
        id: None,
        machine: home.id().to_string(),
        name: "Server".into(),
        thread: Some("t_1".into()),
        title: "Finished: Fix the tests".into(),
        text: "The AI is done and waiting for you.".into(),
    };
    for alerts in [&mut asked_alerts, &mut looking_alerts, &mut quiet_alerts] {
        assert_eq!(alert_within(alerts, Duration::from_secs(10)).await.as_ref(), Some(&wanted));
    }
    // Only the one alert: the pretender's went nowhere.
    for alerts in [&mut asked_alerts, &mut looking_alerts, &mut quiet_alerts, &mut own_alerts] {
        assert_eq!(alert_within(alerts, Duration::from_millis(500)).await, None);
    }
    for socket in [&mut not_asked, &mut outside, &mut pretender] {
        let heard = heard_within(socket, Duration::from_millis(300)).await;
        assert!(!heard.iter().any(is_alert), "{heard:?}");
    }

    // The hub keeps none: a window that comes later hears nothing of it.
    drop(asked);
    let mut later = listening(&pc, false).await;
    let mut later_alerts = later.alerts().unwrap();
    assert_eq!(alert_within(&mut later_alerts, Duration::from_millis(500)).await, None);
    // And a session that did not ask has nothing to take.
    assert!(pc.session(Kind::Window).await.alerts().is_none());

    // Without a thread, and cut when it is endless.
    machine.alert(None, "x".repeat(5000), "Ran out of usage.".into());
    let alert = alert_within(&mut later_alerts, Duration::from_secs(10)).await.unwrap();
    assert_eq!(alert.thread, None);
    assert_eq!(alert.title.chars().count(), 300);
    server.end().await;
}

#[tokio::test]
async fn the_name_is_the_machines_name_at_that_moment_and_a_welcome_lists_alerts() {
    let server = Server::start("alerts-name").await;
    let home = server.device("Server", true, false).await;
    let pc = server.device("PC", false, false).await;
    let machine = home.session(Kind::Machine).await;
    let mut window = listening(&pc, false).await;
    assert!(window.hub_capabilities().unwrap().iter().any(|it| it == wire::ALERTS));
    let mut alerts = window.alerts().unwrap();
    machine.alert(Some("t_2".into()), "Needs your answer: Deploy".into(), "Run the tests?".into());
    let alert = alert_within(&mut alerts, Duration::from_secs(10)).await.unwrap();
    assert_eq!((alert.machine.as_str(), alert.name.as_str()), (home.id(), "Server"));
    assert_eq!(alert.title, "Needs your answer: Deploy");
    server.end().await;
}

// ───────────────────────── A1: through the link, from its engine ─────────────────────────

/// A stand-in for a machine's engine on its local socket: it greets every
/// connection, answers the questions a link asks (what Connect may do, the
/// threads: none), and says `alert` to every connection when told.
struct StandInEngine {
    writers: Arc<Mutex<Vec<tokio::sync::mpsc::UnboundedSender<String>>>>,
}

impl StandInEngine {
    fn start(paths: &Paths) -> StandInEngine {
        let mut listener = ipc::Listener::bind(&paths.socket()).unwrap();
        let writers: Arc<Mutex<Vec<tokio::sync::mpsc::UnboundedSender<String>>>> = Arc::default();
        let kept = writers.clone();
        tokio::spawn(async move {
            while let Ok(conn) = listener.accept().await {
                let ipc::Conn { mut reader, mut writer } = conn;
                let (say, mut said) = tokio::sync::mpsc::unbounded_channel::<String>();
                kept.lock().unwrap().push(say.clone());
                tokio::spawn(async move {
                    while let Some(line) = said.recv().await {
                        if writer.write_line(&line).await.is_err() {
                            break;
                        }
                    }
                });
                tokio::spawn(async move {
                    // The hello first; then the questions.
                    if !matches!(reader.line().await, Ok(Some(_))) {
                        return;
                    }
                    let welcome = octet_core::proto::Welcome {
                        version: "9.9.9".into(),
                        protocol: octet_core::PROTOCOL,
                        pid: 42,
                        capabilities: Vec::new(),
                    };
                    let _ = say.send(serde_json::to_string(&welcome).unwrap());
                    while let Ok(Some(Ok(frame))) = reader.read::<UiFrame>().await {
                        let answer = match frame.req {
                            octet_core::proto::Request::Settings => EngineFrame::Response {
                                id: frame.id,
                                ok: Some(Response::Settings(Settings::default())),
                                err: None,
                            },
                            octet_core::proto::Request::ThreadList { .. } => EngineFrame::Response {
                                id: frame.id,
                                ok: Some(Response::Threads(Vec::new())),
                                err: None,
                            },
                            _ => {
                                EngineFrame::Response { id: frame.id, ok: None, err: Some("not here".into()) }
                            }
                        };
                        let _ = say.send(serde_json::to_string(&answer).unwrap());
                    }
                });
            }
        });
        StandInEngine { writers }
    }

    fn connections(&self) -> usize {
        self.writers.lock().unwrap().iter().filter(|say| !say.is_closed()).count()
    }

    /// Say `alert` to every window, as the engine does.
    fn alert(&self, thread: &str, title: &str, text: &str) {
        let frame = EngineFrame::Notify(Notification::Alert {
            id: None,
            thread: Some(thread.to_string()),
            kind: None,
            quiet_phone: false,
            title: title.to_string(),
            text: text.to_string(),
        });
        let line = serde_json::to_string(&frame).unwrap();
        for say in self.writers.lock().unwrap().iter() {
            let _ = say.send(line.clone());
        }
    }
}

struct NoKey;

impl crate::grants::Keeper for NoKey {
    fn read(&self) -> Result<Option<String>, String> {
        Ok(None)
    }
    fn keep(&self, _text: &str) -> Result<(), String> {
        Ok(())
    }
}

#[tokio::test]
async fn an_alert_of_a_machines_engine_goes_through_its_link_to_a_listening_window() {
    let server = Server::start("alerts-link").await;
    let home = server.device("Server", true, false).await;
    let pc = server.device("PC", false, false).await;
    // The machine's own home: what it joined, and its engine.
    let machine_home = scratch("alerts-link-machine");
    files::write_joined(&machine_home, &home.joined).unwrap();
    let engine = StandInEngine::start(&machine_home);
    let link = tokio::spawn(crate::link::run(machine_home.clone(), home.key.clone(), Arc::new(NoKey)));

    let mut window = listening(&pc, false).await;
    let mut alerts = window.alerts().unwrap();
    let online = |session: &Session| matches!(session.now(), State::Up { machines, .. } if machines.iter().any(|m| m.online));
    until("the machine is on", || online(&window)).await;
    until("the link listens to its engine", || engine.connections() >= 1).await;

    engine.alert("t_9", "Finished: Write the notes", "The AI is done and waiting for you.");
    let alert = alert_within(&mut alerts, Duration::from_secs(10)).await.expect("the alert came through");
    assert_eq!(
        alert,
        Alert {
            id: None,
            machine: home.id().to_string(),
            name: "Server".into(),
            thread: Some("t_9".into()),
            title: "Finished: Write the notes".into(),
            text: "The AI is done and waiting for you.".into(),
        }
    );
    link.abort();
    let _ = std::fs::remove_dir_all(machine_home.root());
    server.end().await;
}

// ───────────────────────── A3: quiet connections ─────────────────────────

/// Normal: a ping every 100 ms, dead after 1 s. Quiet: 600 ms and 4 s.
fn paced() -> Transport {
    Transport {
        ping: Duration::from_millis(100),
        dead: Duration::from_secs(1),
        quiet_ping: Duration::from_millis(600),
        quiet_dead: Duration::from_secs(4),
        ..Transport::default()
    }
}

/// How many pings a raw socket hears within `wait`, and whether it was
/// still open at the end.
async fn pings_within(socket: &mut Raw, wait: Duration) -> (usize, bool) {
    let until = tokio::time::Instant::now() + wait;
    let mut pings = 0;
    loop {
        match tokio::time::timeout_at(until, socket.next_text()).await {
            Err(_) => return (pings, true),
            Ok(None) => return (pings, false),
            Ok(Some(text)) => {
                if text.contains("\"ping\"") {
                    pings += 1;
                }
            }
        }
    }
}

#[tokio::test]
async fn the_hub_pings_a_quiet_window_at_its_own_times_and_waits_longer_for_it() {
    let server = Server::start_with("quiet-hub", |options| options.transport = paced()).await;
    let pc = server.device("PC", false, false).await;
    let tablet = server.device("Tablet", false, false).await;

    // Two windows by hand that never answer a ping and say nothing more.
    let mut quiet = raw(server.port).await;
    hello_by_hand(&mut quiet, Kind::Window, pc.id(), json!({"quiet": true}), &pc.key, &server.key.public())
        .await;
    let mut normal = raw(server.port).await;
    hello_by_hand(&mut normal, Kind::Window, tablet.id(), json!({}), &tablet.key, &server.key.public()).await;

    let started = std::time::Instant::now();
    let ((quiet_pings, quiet_open), (normal_pings, normal_open)) = tokio::join!(
        pings_within(&mut quiet, Duration::from_millis(2500)),
        pings_within(&mut normal, Duration::from_millis(2500))
    );
    // The normal one was dropped after a second of silence, with a ping
    // every 100 ms until then; the quiet one is still there, with a ping
    // every 600 ms.
    assert!(!normal_open, "a normal connection that says nothing is dropped");
    assert!(normal_pings >= 5, "{normal_pings}");
    assert!(quiet_open, "a quiet connection survives 2.5 s of silence");
    assert!((2..=5).contains(&quiet_pings), "{quiet_pings} pings in 2.5 s");
    // In the end the quiet one goes too, after its own longer silence.
    let (_, still_open) = pings_within(&mut quiet, Duration::from_secs(5)).await;
    assert!(!still_open);
    let lasted = started.elapsed();
    assert!(lasted >= Duration::from_millis(3500) && lasted < Duration::from_secs(7), "{lasted:?}");
    server.end().await;
}

/// Something that greets like the hub, says `welcome`, then never speaks
/// again; it counts the pings a device sends it, and gives the number of
/// connections it has taken.
async fn counting_hub(key: PrivateKey) -> (u16, Arc<AtomicUsize>, Arc<AtomicUsize>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let taken = Arc::new(AtomicUsize::new(0));
    let pings = Arc::new(AtomicUsize::new(0));
    let (count, heard) = (taken.clone(), pings.clone());
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = Raw::new(tokio_tungstenite::accept_async(stream).await.unwrap());
            let hello = challenge_by_hand(&mut socket, &key).await;
            assert_eq!(hello["hello"]["quiet"], json!(true), "{hello}");
            assert_eq!(hello["hello"]["alerts"], json!(true), "{hello}");
            let device = hello["hello"]["device"].as_str().unwrap().to_string();
            assert!(socket.next().await.unwrap().get("proof").is_some());
            socket
                .send(json!({"welcome": {"hub_version": "1.0.0", "machines": [],
                    "you": {"device": device, "name": "Phone", "rights": "everything"}}}))
                .await;
            count.fetch_add(1, Ordering::SeqCst);
            let heard = heard.clone();
            tokio::spawn(async move {
                while let Some(text) = socket.next_text().await {
                    if text.contains("\"ping\"") {
                        heard.fetch_add(1, Ordering::SeqCst);
                    }
                }
            });
        }
    });
    (port, taken, pings)
}

#[tokio::test]
async fn a_quiet_session_pings_at_its_own_times_and_survives_a_silence_a_normal_one_would_not() {
    let hub_key = PrivateKey::new();
    let (port, taken, pings) = counting_hub(hub_key.clone()).await;
    let joined = Joined {
        address: format!("ws://127.0.0.1:{port}"),
        hub_key: hub_key.public(),
        device: "d_abcdefghijkl".into(),
        name: "Phone".into(),
        machine: false,
    };
    let mut options = SessionOptions::new(&joined, PrivateKey::new(), Kind::Window);
    options.transport = paced();
    options.waits.first = Duration::from_millis(100);
    options.alerts = true;
    options.quiet = true;
    let session = Session::start(options).unwrap();
    soon(session.up()).await.unwrap();
    // 2.5 s of a silent hub: a normal session is down after 1 s.
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert!(matches!(session.now(), State::Up { .. }), "{:?}", session.now());
    assert_eq!(taken.load(Ordering::SeqCst), 1);
    let sent = pings.load(Ordering::SeqCst);
    assert!((2..=5).contains(&sent), "{sent} pings in 2.5 s");
    // After its own longer silence it gives up, and comes back by itself.
    state(&session, "down", |state| matches!(state, State::Down { .. })).await;
    state(&session, "up again", |state| matches!(state, State::Up { .. })).await;
    assert!(taken.load(Ordering::SeqCst) >= 2);
}

// ───────────────────────── A0: approval and public, told to every device ─────────────────────────

#[tokio::test]
async fn every_device_hears_whether_new_devices_have_to_be_let_in_and_when_that_changes() {
    let server = Server::start("gate").await;
    let pc = server.device("PC", false, false).await;
    let phone = server.device("Phone", false, true).await;
    let window = pc.session(Kind::Window).await;
    let looking = phone.session(Kind::Window).await;
    for session in [&window, &looking] {
        assert_eq!(session.hub_gate(), Some(HubGate { approval: false, public: false }));
    }
    set_approval(&server, true).await;
    for session in [&window, &looking] {
        until("approval is told", || session.hub_gate() == Some(HubGate { approval: true, public: false }))
            .await;
    }
    let address = server.address();
    let public = Question::SetAddress { address, tailscale: None, public: Some(true) };
    assert_eq!(server.ask(public).await.unwrap(), Reply::Done);
    until("public is told", || window.hub_gate() == Some(HubGate { approval: true, public: true })).await;
    // A device that comes now hears it in its welcome.
    let later = pc.session(Kind::Window).await;
    assert_eq!(later.hub_gate(), Some(HubGate { approval: true, public: true }));
    server.end().await;
}

#[test]
fn the_new_messages_look_as_agreed() {
    assert_eq!(
        serde_json::to_value(Up::Alert {
            id: None,
            thread: Some("t_1".into()),
            title: "T".into(),
            text: "x".into(),
        })
        .unwrap(),
        json!({"alert": {"thread": "t_1", "title": "T", "text": "x"}})
    );
    let down = Down::Alert {
        id: None,
        machine: "d_1".into(),
        name: "PC".into(),
        thread: None,
        title: "T".into(),
        text: "x".into(),
    };
    assert_eq!(
        serde_json::to_value(down).unwrap(),
        json!({"alert": {"machine": "d_1", "name": "PC", "title": "T", "text": "x"}})
    );
    assert_eq!(
        serde_json::to_value(Down::Gate { approval: true, public: false }).unwrap(),
        json!({"gate": {"approval": true, "public": false}})
    );
    // A hub of before says neither in its welcome: nothing is known.
    let old = json!({"welcome": {"hub_version": "1.0.0", "machines": [],
        "you": {"device": "d_1", "name": "PC", "rights": "everything"}}});
    let Down::Welcome { approval, public, .. } = serde_json::from_value(old).unwrap() else { panic!() };
    assert_eq!((approval, public), (None, None));
    // A hello of before asks for neither.
    let hello: Up =
        serde_json::from_value(json!({"hello": {"kind": "window", "device": "d_1", "version": "1.0.0",
        "protocol": PROTOCOL, "nonce": "n", "seal": "s"}}))
        .unwrap();
    assert!(matches!(hello, Up::Hello { alerts: false, quiet: false, .. }));
}

#[tokio::test]
async fn a_device_with_two_listening_connections_receives_an_alert_once_on_the_newer_one() {
    let server = Server::start("alerts-dedup-device").await;
    let home = server.device("Server", true, false).await;
    let phone = server.device("Phone", false, false).await;

    let machine = home.session(Kind::Machine).await;
    // Simulate a stale quiet listening connection still open when a newer one arrives.
    let mut older = listening(&phone, true).await;
    let mut newer = listening(&phone, true).await;
    let mut older_alerts = older.alerts().unwrap();
    let mut newer_alerts = newer.alerts().unwrap();

    machine.alert_with_id(
        Some("alert-42".into()),
        Some("t_1".into()),
        "Finished: Build".into(),
        "The AI is done and waiting for you.".into(),
    );

    let got = alert_within(&mut newer_alerts, Duration::from_secs(10)).await;
    assert_eq!(
        got,
        Some(Alert {
            id: Some("alert-42".into()),
            machine: home.id().to_string(),
            name: "Server".into(),
            thread: Some("t_1".into()),
            title: "Finished: Build".into(),
            text: "The AI is done and waiting for you.".into(),
        })
    );
    assert_eq!(
        alert_within(&mut older_alerts, Duration::from_millis(500)).await,
        None,
        "older listening connection of the same device must not receive a duplicate alert"
    );
    server.end().await;
}
