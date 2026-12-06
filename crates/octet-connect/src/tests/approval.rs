//! Letting new devices in, and the limits on tries: the hub and devices on
//! 127.0.0.1, through the sealed greeting. Where a try comes from is put in
//! the headers by hand, as a tunnel or a proxy in front of the hub would.

use std::time::Duration;

use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderName, HeaderValue};

use super::sealed::{Middle, Way};
use super::*;
use crate::gate::Limits;
use crate::wire::Asking;

// ───────────────────────── helpers ─────────────────────────

impl Server {
    /// Stop the hub and start the same one again, on the same port.
    async fn restart(&mut self) {
        self.stop().await;
        let mut options = self.options.clone();
        options.port = Some(self.port);
        let hub = soon(async {
            loop {
                match hub::start(options.clone()).await {
                    Ok(hub) => break hub,
                    Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
                }
            }
        })
        .await;
        self.hub = Some(hub);
    }

    async fn approval(&self, on: bool) {
        assert_eq!(self.ask(Question::SetApproval { on }).await.unwrap(), Reply::Done);
    }

    async fn status(&self) -> admin::Status {
        let Reply::Status(status) = self.ask(Question::Status).await.unwrap() else { panic!() };
        status
    }

    async fn asking(&self) -> Vec<Asking> {
        let Reply::Asking(list) = self.ask(Question::Asking).await.unwrap() else { panic!() };
        list
    }

    /// A new device joins with a link of its own; with approval on it waits.
    async fn joins(&self, name: &str, machine: bool, look: bool) -> (Member, Option<String>) {
        let invite = self.invite(look).await;
        let key = PrivateKey::new();
        let joined = client::join_with(&invite, name, machine, &key, &fast()).await.unwrap();
        let waiting = joined.waiting.clone();
        (Member { joined: joined.record(&invite, machine), key }, waiting)
    }

    async fn devices(&self) -> Vec<crate::wire::Device> {
        let Reply::Devices(devices) = self.ask(Question::Devices).await.unwrap() else { panic!() };
        devices
    }
}

/// A raw WebSocket to the hub with these headers in its request; `None`
/// when the hub closed it before the WebSocket was made.
async fn raw_from(port: u16, headers: &[(&str, &str)]) -> Option<Raw> {
    let stream = TcpStream::connect(("127.0.0.1", port)).await.ok()?;
    let mut request = format!("ws://127.0.0.1:{port}/").into_client_request().unwrap();
    for (name, value) in headers {
        request
            .headers_mut()
            .insert(HeaderName::from_bytes(name.as_bytes()).unwrap(), HeaderValue::from_str(value).unwrap());
    }
    let made =
        tokio::time::timeout(Duration::from_secs(5), tokio_tungstenite::client_async(request, stream)).await;
    match made {
        Ok(Ok((socket, _))) => Some(Raw::new(socket)),
        _ => None,
    }
}

fn from(address: &str) -> [(&str, &str); 1] {
    [("X-Forwarded-For", address)]
}

/// The `why` of a plain `refused`.
fn refused_why(value: &Value) -> Option<&str> {
    value.get("refused")?.get("why")?.as_str()
}

/// Knock, and see whether a `challenge` comes back.
async fn challenged(socket: &mut Raw) -> bool {
    socket
        .send(json!({"knock": {"nonce": keys::nonce(), "seal": keys::Fresh::new().public().to_string()}}))
        .await;
    socket.next().await.is_some_and(|said| said.get("challenge").is_some())
}

/// A join by hand on a raw socket, with this code and a good signature:
/// what the hub says to it.
async fn join_by_hand(socket: &mut Raw, hub_key: &str, code: &str) -> Value {
    let nonce = keys::nonce();
    let fresh = keys::Fresh::new();
    let seal = fresh.public().to_string();
    socket.send(json!({"knock": {"nonce": nonce, "seal": seal}})).await;
    let challenge = socket.next().await.expect("a challenge");
    assert!(challenge.get("challenge").is_some(), "{challenge}");
    let text = |name: &str| challenge["challenge"][name].as_str().unwrap().to_string();
    let (hub_nonce, hub_seal) = (text("nonce"), text("seal"));
    let salt = keys::seal_salt_text(hub_key, &nonce, &hub_nonce, &seal, &hub_seal);
    socket.keys(fresh.agree(&hub_seal, &salt).unwrap().device_side());
    let key = PrivateKey::new();
    let public_key = key.public();
    let signature = key.sign(&keys::join_text(&hub_nonce, &nonce, &public_key, &seal, &hub_seal));
    socket
        .send(json!({"join": {"code": code, "name": "Try", "public_key": public_key, "machine": false,
            "version": "1.0.0", "protocol": PROTOCOL, "signature": signature}}))
        .await;
    socket.next().await.unwrap_or(Value::Null)
}

/// Wait for the next message on our transport, pings aside.
async fn next_down(inbox: &mut wire::Inbox) -> Option<Down> {
    tokio::time::timeout(Duration::from_secs(10), inbox.next_known::<Down>())
        .await
        .expect("no answer in time")
}

/// The answer to question `id`, and everything said before it.
async fn answer_to(inbox: &mut wire::Inbox, id: u64) -> (Option<String>, Vec<Down>) {
    let mut before = Vec::new();
    loop {
        match next_down(inbox).await.expect("the connection ended") {
            Down::Answer { id: answered, ok, err } if answered == id => {
                assert!(ok.is_none(), "{ok:?}");
                return (err, before);
            }
            other => before.push(other),
        }
    }
}

// Every message a device can send, as text, by number: a new one has to
// get a number in `number` (the match names every message), and then a
// sample here, or the loop below does not reach `UPS`.

const UPS: usize = 21;

fn number(up: &Up) -> usize {
    match up {
        Up::Hello { .. } => 0,
        Up::Knock { .. } => 1,
        Up::Proof { .. } => 2,
        Up::Join { .. } => 3,
        Up::Open { .. } => 4,
        Up::Opened { .. } => 5,
        Up::Refused { .. } => 6,
        Up::Frame { .. } => 7,
        Up::Close { .. } => 8,
        Up::Closed { .. } => 9,
        Up::Ask { .. } => 10,
        Up::MirrorThreads { .. } => 11,
        Up::MirrorEvents { .. } => 12,
        Up::MirrorThread { .. } => 13,
        Up::MirrorReset { .. } => 14,
        Up::MirrorOnly { .. } => 15,
        Up::SharedList {} => 16,
        Up::SharedGet { .. } => 17,
        Up::SharedPut { .. } => 18,
        Up::Grants { .. } => 19,
        Up::Alert { .. } => 20,
    }
}

fn sample(at: usize, device: &str, machine: &str, code: &str) -> Option<Value> {
    Some(match at {
        0 => json!({"hello": {"kind": "machine", "device": device, "version": "1.0.0", "protocol": PROTOCOL,
            "nonce": keys::nonce(), "seal": keys::Fresh::new().public().to_string()}}),
        1 => json!({"knock": {"nonce": keys::nonce()}}),
        2 => json!({"proof": {"signature": "s"}}),
        3 => json!({"join": {"code": code, "name": "Other", "public_key": PrivateKey::new().public(),
            "version": "1.0.0", "protocol": PROTOCOL, "signature": "s"}}),
        4 => json!({"open": {"channel": 1, "machine": machine}}),
        5 => json!({"opened": {"channel": 1, "welcome": {}}}),
        6 => json!({"refused": {"channel": 1, "why": "no"}}),
        7 => json!({"frame": {"channel": 1, "frame": {"hello": 1}}}),
        8 => json!({"close": {"channel": 1}}),
        9 => json!({"closed": {"channel": 1}}),
        10 => json!({"ask": {"id": 77, "what": {"pair": {"look": false}}}}),
        11 => json!({"mirror_threads": {"threads": []}}),
        12 => json!({"mirror_events": {"thread": "t_1", "after": 0, "events": [{"seq": 1}]}}),
        13 => json!({"mirror_thread": {"id": "t_1", "snapshot": {}}}),
        14 => json!({"mirror_reset": {"thread": "t_1"}}),
        15 => json!({"mirror_only": {"on": true}}),
        16 => json!({"shared_list": {}}),
        17 => json!({"shared_get": {"id": 3, "keys": []}}),
        18 => json!({"shared_put": {"id": 4, "kind": "skill", "name": "x", "hash": "h", "content": {"a": 1},
            "at": "2026-01-01T00:00:00Z"}}),
        19 => json!({"grants": {"key": "k_1", "grants": []}}),
        20 => json!({"alert": {"thread": "t_1", "title": "Finished: x", "text": "done"}}),
        _ => return None,
    })
}

#[test]
fn every_message_a_device_can_send_has_a_sample() {
    for at in 0..UPS {
        let text = sample(at, "d_x", "d_y", "c").unwrap().to_string();
        let up: Up = serde_json::from_str(&text).unwrap_or_else(|err| panic!("{text}: {err}"));
        assert_eq!(number(&up), at, "{text}");
    }
    assert!(sample(UPS, "d_x", "d_y", "c").is_none());
}

#[test]
fn the_new_messages_look_as_agreed() {
    let joined = Down::Joined {
        device: "d_1".into(),
        name: "PC".into(),
        rights: Rights::Everything,
        hub_name: "Home".into(),
        waiting: Some("K7QM-2XFD".into()),
    };
    assert_eq!(
        serde_json::to_value(&joined).unwrap(),
        json!({"joined": {"device": "d_1", "name": "PC", "rights": "everything", "hub_name": "Home",
            "waiting": "K7QM-2XFD"}})
    );
    // In at once, as before: no `waiting`.
    let before: Down = serde_json::from_value(
        json!({"joined": {"device": "d_1", "name": "PC", "rights": "everything", "hub_name": "Home"}}),
    )
    .unwrap();
    assert!(matches!(before, Down::Joined { waiting: None, .. }));
    assert_eq!(
        serde_json::to_value(Down::Waiting { code: "K7QM-2XFD".into() }).unwrap(),
        json!({"waiting": {"code": "K7QM-2XFD"}})
    );
    assert_eq!(serde_json::to_value(Down::LetIn {}).unwrap(), json!({"let_in": {}}));
    let since: chrono::DateTime<chrono::Utc> = "2026-11-24T14:02:00Z".parse().unwrap();
    let asking = Down::Asking {
        devices: vec![Asking {
            device: "d_2".into(),
            name: "Laptop".into(),
            machine: true,
            rights: Rights::Everything,
            code: "K7QM-2XFD".into(),
            since,
            already_in: false,
        }],
    };
    assert_eq!(
        serde_json::to_value(&asking).unwrap(),
        json!({"asking": {"devices": [{"device": "d_2", "name": "Laptop", "machine": true,
            "rights": "everything", "code": "K7QM-2XFD", "since": "2026-11-24T14:02:00Z"}]}})
    );
    assert_eq!(
        serde_json::to_value(Ask::LetIn { device: "Laptop".into() }).unwrap(),
        json!({"let_in": {"device": "Laptop"}})
    );
    assert_eq!(
        serde_json::to_value(Ask::Refuse { device: "Laptop".into() }).unwrap(),
        json!({"refuse": {"device": "Laptop"}})
    );
    assert_eq!(serde_json::to_value(Ask::Tries).unwrap(), json!("tries"));
    let tries =
        Answer::Tries(crate::wire::Tries { day: 7, last: Some(since), from: Some("203.0.113.9".into()) });
    assert_eq!(
        serde_json::to_value(&tries).unwrap(),
        json!({"tries": {"day": 7, "last": "2026-11-24T14:02:00Z", "from": "203.0.113.9"}})
    );
    // The admin line.
    assert_eq!(
        serde_json::to_value(Question::SetApproval { on: true }).unwrap(),
        json!({"set_approval": {"on": true}})
    );
    assert_eq!(serde_json::to_value(Question::Asking).unwrap(), json!("asking"));
    assert_eq!(
        serde_json::to_value(Question::LetIn { device: "d_2".into() }).unwrap(),
        json!({"let_in": {"device": "d_2"}})
    );
    assert_eq!(
        serde_json::to_value(Question::Refuse { device: "d_2".into() }).unwrap(),
        json!({"refuse": {"device": "d_2"}})
    );
    let old: Question =
        serde_json::from_value(json!({"set_address": {"address": "ws://127.0.0.1:1"}})).unwrap();
    assert!(matches!(old, Question::SetAddress { public: None, .. }));
}

// ───────────────────────── 2: approval on ─────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_device_waits_and_can_do_nothing_until_it_is_let_in() {
    let server = Server::start("approval-wait").await;
    let home = server.device("Server", true, false).await;
    let phone = server.device("Phone", false, false).await;
    let looker = server.device("Guest", false, true).await;
    server.approval(true).await;
    assert!(server.status().await.approval);
    let _home = home.session(Kind::Machine).await;
    let admin = phone.session(Kind::Window).await;
    let guest = looker.session(Kind::Window).await;

    // A new machine joins: it waits, with the code it computed itself
    // (`join_with` fails when the hub's differs).
    let (laptop, code) = server.joins("Laptop", true, false).await;
    let code = code.expect("it waits");
    assert_eq!(code.len(), 9);
    assert_eq!(&code[4..5], "-");

    // The device that may do everything is told, with the same code; the
    // one that may only look is not, and cannot let it in.
    let mut asking = admin.asking();
    let list = soon(asking.wait_for(|list| !list.is_empty())).await.unwrap().clone();
    assert_eq!(list.len(), 1);
    assert_eq!(
        (list[0].device.as_str(), list[0].name.as_str(), list[0].code.as_str(), list[0].machine),
        (laptop.id(), "Laptop", code.as_str(), true)
    );
    assert_eq!(list[0].rights, Rights::Everything);
    assert!(!list[0].already_in);
    assert_eq!(server.asking().await, list);
    assert!(guest.asking().borrow().is_empty());
    let looked = guest.ask(Ask::LetIn { device: "Laptop".into() }).await.unwrap_err().to_string();
    assert!(looked.contains("may only look"), "{looked}");
    assert!(guest.ask(Ask::Refuse { device: "Laptop".into() }).await.is_err());
    // Nobody's list of machines has it, nobody can open it, it is not
    // connected, and the hub's own count leaves it out.
    let names = |session: &Session| match session.now() {
        State::Up { machines, .. } => machines.into_iter().map(|m| m.name).collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    assert_eq!(names(&admin), ["Server"]);
    assert_eq!(names(&guest), ["Server"]);
    assert!(admin.open(laptop.id()).await.is_err());
    let status = server.status().await;
    assert_eq!((status.devices, status.waiting), (3, 1));
    let devices = server.devices().await;
    let shown = devices.iter().find(|device| device.name == "Laptop").unwrap();
    assert_eq!(shown.waiting.as_ref().map(|waiting| waiting.code.as_str()), Some(code.as_str()));

    // It arrives by hand: `waiting`, with the code, in place of `welcome`.
    let hub_key = server.key.public();
    let (out, mut inbox, said) =
        by_hand(server.port, Kind::Machine, laptop.id(), PROTOCOL, &laptop.key, &hub_key).await;
    let Down::Waiting { code: told } = said else { panic!("not waiting: {said:?}") };
    assert_eq!(told, code);
    // Everything it can send: nothing is done with it. A question is
    // answered with a sentence, an `open` refused; nothing else comes back.
    let unused = server.invite(false).await;
    for at in 0..UPS {
        let value = sample(at, laptop.id(), home.id(), &unused.code).unwrap();
        let up: Up = serde_json::from_value(value).unwrap();
        out.send(&up);
        // A question after it: whatever the hub said to the message comes
        // before the answer.
        out.send(&Up::Ask { id: 1000 + at as u64, what: Ask::Devices });
        let (err, before) = answer_to(&mut inbox, 1000 + at as u64).await;
        assert_eq!(err.as_deref(), Some(hub::NOT_IN_YET), "after message {at}");
        let wanted = match at {
            4 => vec![format!("{:?}", Down::Refused { channel: Some(1), why: hub::NOT_IN_YET.into() })],
            10 => vec![format!("{:?}", Down::Answer { id: 77, ok: None, err: Some(hub::NOT_IN_YET.into()) })],
            _ => vec![],
        };
        assert_eq!(
            before.iter().map(|down| format!("{down:?}")).collect::<Vec<_>>(),
            wanted,
            "after message {at}"
        );
    }
    // The `join` it sent did not use up that code, and it is still waiting.
    assert_eq!(names(&admin), ["Server"]);
    assert_eq!(server.status().await.waiting, 1);
    let other = client::join_with(&unused, "Other", false, &PrivateKey::new(), &fast()).await.unwrap();
    assert!(other.waiting.is_some());
    server.ask(Question::Refuse { device: other.device.clone() }).await.unwrap();

    // A session of its own waits too.
    let mut options = laptop.options(Kind::Machine);
    options.waits.first = Duration::from_secs(30);
    let mut machine = Session::start(options).unwrap();
    let State::Waiting { code: shown } =
        state(&machine, "waiting", |s| matches!(s, State::Waiting { .. })).await
    else {
        panic!()
    };
    assert_eq!(shown, code);
    assert_eq!(machine.ask(Ask::Devices).await.unwrap_err().to_string(), hub::NOT_IN_YET);

    // Let in: the hand-made connection is told and closed; the session is
    // in within a moment (it does not wait for its next try), and is what
    // any device is.
    assert_eq!(admin.ask(Ask::LetIn { device: "Laptop".into() }).await.unwrap(), Answer::Done);
    assert!(matches!(next_down(&mut inbox).await, Some(Down::LetIn {})));
    assert!(next_down(&mut inbox).await.is_none());
    let up = tokio::time::timeout(Duration::from_secs(2), machine.up()).await;
    assert!(matches!(up, Ok(Ok(()))), "not in within two seconds: {:?}", machine.now());
    assert!(!machine.turned_away());
    soon(asking.wait_for(|list| list.is_empty())).await.unwrap();
    until("the others see it", || names(&admin).contains(&"Laptop".to_string())).await;
    until("the guest sees it", || names(&guest).contains(&"Laptop".to_string())).await;
    let (here, mut there) = channel(&admin, &mut machine, laptop.id()).await;
    here.send(&json!("in")).unwrap();
    assert_eq!(soon(there.next()).await.unwrap(), r#""in""#);
    let status = server.status().await;
    assert_eq!((status.devices, status.waiting), (4, 0));
    assert!(server.devices().await.iter().all(|device| device.waiting.is_none()));
    // Letting in what does not wait says so.
    let again = admin.ask(Ask::LetIn { device: "Laptop".into() }).await.unwrap_err().to_string();
    assert_eq!(again, "No device is waiting to be let in as Laptop.");
    server.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refused_device_is_told_and_forgotten() {
    let server = Server::start("approval-refuse").await;
    let phone = server.device("Phone", false, false).await;
    server.approval(true).await;
    let admin = phone.session(Kind::Window).await;
    let (tablet, code) = server.joins("Tablet", false, false).await;
    assert!(code.is_some());
    let session = Session::start(tablet.options(Kind::Window)).unwrap();
    state(&session, "waiting", |s| matches!(s, State::Waiting { .. })).await;
    assert!(!session.turned_away());

    assert_eq!(admin.ask(Ask::Refuse { device: "Tablet".into() }).await.unwrap(), Answer::Done);
    let State::Stopped { why } = state(&session, "stopped", stopped).await else { panic!() };
    assert_eq!(why, hub::NOT_LET_IN);
    assert!(session.turned_away());
    assert!(server.devices().await.iter().all(|device| device.name != "Tablet"));
    assert!(server.asking().await.is_empty());
    // A later hello with its key is a device the hub does not know.
    let hub_key = server.key.public();
    assert_eq!(
        refusal(arrive_by_hand(server.port, tablet.id(), PROTOCOL, &tablet.key, &hub_key).await),
        hub::UNKNOWN_DEVICE
    );
    // Refusing what does not wait says so.
    let none = admin.ask(Ask::Refuse { device: "Tablet".into() }).await.unwrap_err().to_string();
    assert_eq!(none, "No device is waiting to be let in as Tablet.");
    server.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_nobody_lets_in_is_refused_in_time() {
    let server =
        Server::start_with("approval-late", |options| options.let_in_life = Duration::from_secs(1)).await;
    server.approval(true).await;
    let (tablet, _) = server.joins("Tablet", false, false).await;
    let session = Session::start(tablet.options(Kind::Window)).unwrap();
    let State::Stopped { why } = state(&session, "stopped", stopped).await else { panic!() };
    assert_eq!(why, hub::LET_IN_TOO_LATE);
    assert!(session.turned_away());
    assert!(server.devices().await.is_empty());
    assert_eq!(server.status().await.waiting, 0);
    server.end().await;
}

// ───────────────────────── 3: a restart ─────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_restart_keeps_a_device_waiting_and_its_time_running() {
    let life = Duration::from_secs(6);
    let mut server = Server::start_with("approval-restart", |options| options.let_in_life = life).await;
    server.approval(true).await;
    let (tablet, code) = server.joins("Tablet", false, false).await;
    let before = server.asking().await;
    assert_eq!(before.len(), 1);
    tokio::time::sleep(Duration::from_secs(3)).await;

    server.restart().await;
    let restarted = tokio::time::Instant::now();
    assert_eq!(server.asking().await, before, "the same code, asked at the same time");
    assert!(server.status().await.approval);
    let session = Session::start(tablet.options(Kind::Window)).unwrap();
    let State::Waiting { code: shown } =
        state(&session, "waiting", |s| matches!(s, State::Waiting { .. })).await
    else {
        panic!()
    };
    assert_eq!(Some(shown), code);
    // Its ten minutes (six seconds here) ran on: refused about three
    // seconds after the restart, not six.
    let State::Stopped { why } = state(&session, "stopped", stopped).await else { panic!() };
    assert_eq!(why, hub::LET_IN_TOO_LATE);
    assert!(restarted.elapsed() < Duration::from_millis(5500), "{:?}", restarted.elapsed());
    server.end().await;
}

// ───────────────────────── 4: more rights ─────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_that_asks_for_more_rights_waits_for_them() {
    let server = Server::start("approval-rights").await;
    let phone = server.device("Phone", false, false).await;
    let looker = server.device("Guest", false, true).await;
    server.approval(true).await;
    let admin = phone.session(Kind::Window).await;
    let guest = looker.session(Kind::Window).await;
    let rights = |session: &Session| match session.now() {
        State::Up { you, .. } => Some(you.rights),
        _ => None,
    };
    assert_eq!(rights(&guest), Some(Rights::Look));

    // It joins again, with its own key and a link that may do everything.
    let join = || async {
        let invite = server.invite(false).await;
        client::join_with(&invite, "Guest", false, &looker.key, &fast()).await.unwrap()
    };
    let joined = join().await;
    assert_eq!(joined.device, looker.id());
    assert_eq!(joined.rights, Rights::Look, "look-only until it is let in");
    let code = joined.waiting.expect("it waits for more rights");
    let mut asking = admin.asking();
    let list = soon(asking.wait_for(|list| !list.is_empty())).await.unwrap().clone();
    assert_eq!(
        (list[0].code.as_str(), list[0].already_in, list[0].rights),
        (code.as_str(), true, Rights::Everything)
    );
    // Meanwhile it is in as before, and may still only look.
    assert_eq!(rights(&guest), Some(Rights::Look));
    assert!(guest.ask(Ask::Devices).await.is_err());
    let shown = server.devices().await.into_iter().find(|device| device.name == "Guest").unwrap();
    assert_eq!(shown.rights, Rights::Look);
    assert!(shown.waiting.as_ref().is_some_and(|waiting| waiting.already_in));
    assert_eq!(server.status().await.devices, 2, "it still counts as in");

    // Refused: it stays as it was, connected.
    admin.ask(Ask::Refuse { device: "Guest".into() }).await.unwrap();
    soon(asking.wait_for(|list| list.is_empty())).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(rights(&guest), Some(Rights::Look));
    assert!(!guest.turned_away());
    assert!(server.connected().await.iter().any(|(name, _)| name == "Guest"));
    let shown = server.devices().await.into_iter().find(|device| device.name == "Guest").unwrap();
    assert_eq!((shown.rights, shown.waiting.is_none()), (Rights::Look, true));

    // Asked again and let in: its connections come back with more rights.
    let code = join().await.waiting.expect("it waits again");
    soon(asking.wait_for(|list| list.iter().any(|asking| asking.code == code))).await.unwrap();
    admin.ask(Ask::LetIn { device: "Guest".into() }).await.unwrap();
    until("it may do everything", || rights(&guest) == Some(Rights::Everything)).await;
    assert!(matches!(guest.ask(Ask::Devices).await.unwrap(), Answer::Devices(_)));
    server.end().await;
}

// ───────────────────────── 5: one link, two devices ─────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_link_used_twice_lets_only_the_first_wait() {
    let server = Server::start("approval-twice").await;
    server.approval(true).await;
    let invite = server.invite(false).await;
    let first = client::join_with(&invite, "First", false, &PrivateKey::new(), &fast()).await.unwrap();
    assert!(first.waiting.is_some());
    let second = client::join_with(&invite, "Second", false, &PrivateKey::new(), &fast()).await.unwrap_err();
    assert_eq!(second.to_string(), hub::BAD_CODE);
    let asking = server.asking().await;
    assert_eq!(asking.iter().map(|asking| asking.name.as_str()).collect::<Vec<_>>(), ["First"]);
    server.end().await;
}

// ───────────────────────── 6: a public address ─────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_public_address_always_lets_in() {
    let server = Server::start("approval-public").await;
    assert!(!server.status().await.approval);
    let set =
        |public: Option<bool>| Question::SetAddress { address: server.address(), tailscale: None, public };
    server.ask(set(Some(true))).await.unwrap();
    let status = server.status().await;
    assert_eq!((status.approval, status.public), (true, true));
    let off = server.ask(Question::SetApproval { on: false }).await.unwrap_err().to_string();
    assert_eq!(off, hub::ALWAYS_LET_IN);
    assert!(server.status().await.approval);
    let (_, code) = server.joins("Tablet", false, false).await;
    assert!(code.is_some(), "a new device waits");
    // Not public any more: approval stays on until it is switched off.
    server.ask(set(Some(false))).await.unwrap();
    let status = server.status().await;
    assert_eq!((status.approval, status.public), (true, false));
    // An address set without saying leaves it as it is.
    server.ask(set(None)).await.unwrap();
    assert!(!server.status().await.public);
    server.approval(false).await;
    assert!(!server.status().await.approval);
    let hub = files::read_hub(&server.paths).unwrap().unwrap();
    assert_eq!((hub.approval, hub.public), (false, false));
    let (_, code) = server.joins("Phone", false, false).await;
    assert_eq!(code, None, "in at once");
    server.end().await;
}

// ───────────────────────── 7: limits ─────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_greeting_too_many_is_closed_at_once() {
    let server = Server::start_with("limits-greeting", |options| {
        options.limits = Limits { greeting: 3, ..Limits::default() };
    })
    .await;
    let mut held = Vec::new();
    for _ in 0..3 {
        held.push(raw_from(server.port, &[]).await.expect("in the greeting"));
    }
    // The fourth is closed before anything: at best the WebSocket is made
    // and ends at once.
    match raw_from(server.port, &from("203.0.113.1")).await {
        None => {}
        Some(mut fourth) => assert!(fourth.next().await.is_none()),
    }
    // Once the others are gone there is room again.
    drop(held);
    let mut again = None;
    for _ in 0..100 {
        if let Some(mut socket) = raw_from(server.port, &[]).await {
            if challenged(&mut socket).await {
                again = Some(socket);
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(again.is_some(), "never room again");
    server.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn too_many_greetings_from_one_address_are_refused() {
    let server = Server::start_with("limits-minute", |options| {
        options.limits = Limits { per_minute: 3, ..Limits::default() };
    })
    .await;
    for _ in 0..3 {
        let mut socket = raw_from(server.port, &from("203.0.113.10")).await.unwrap();
        assert!(challenged(&mut socket).await);
    }
    // The fourth is told, plain and before anything is sent, and closed.
    let mut fourth = raw_from(server.port, &from("203.0.113.10")).await.unwrap();
    let said = fourth.next().await.unwrap();
    assert_eq!(refused_why(&said), Some(hub::TOO_MANY_TRIES), "{said}");
    assert!(fourth.next().await.is_none());
    // Another address is served meanwhile, and so is this computer itself.
    let mut other = raw_from(server.port, &[("CF-Connecting-IP", "198.51.100.10")]).await.unwrap();
    assert!(challenged(&mut other).await);
    for _ in 0..5 {
        let mut own = raw_from(server.port, &[]).await.unwrap();
        assert!(challenged(&mut own).await);
    }
    // A tunnel's header that is not an address is the socket's address,
    // and that is limited like any other forwarded one.
    for _ in 0..3 {
        let mut socket = raw_from(server.port, &[("CF-Connecting-IP", "not an address")]).await.unwrap();
        assert!(challenged(&mut socket).await);
    }
    let mut odd = raw_from(server.port, &[("CF-Connecting-IP", "203.0.113.10:443")]).await.unwrap();
    assert_eq!(refused_why(&odd.next().await.unwrap()), Some(hub::TOO_MANY_TRIES));
    // A device is never shown that text (anyone on the way could send it):
    // a join fails once saying Connect is not taking its greeting, in
    // words of its own: a join does not try again by itself.
    let tunnel = Middle::start(server.port).await;
    tunnel.set(|way, message| {
        if way == Way::Down && message.to_text().unwrap_or_default().contains("challenge") {
            return vec![Message::text(json!({"refused": {"why": hub::TOO_MANY_TRIES}}).to_string())];
        }
        vec![message]
    });
    let invite = server.invite(false).await;
    let through =
        Invite { address: tunnel.address(), hub_key: invite.hub_key.clone(), code: invite.code.clone() };
    let failed = client::join_with(&through, "PC", false, &PrivateKey::new(), &fast()).await.unwrap_err();
    assert_eq!(failed.to_string(), client::NOT_TAKING_JOIN);
    assert_eq!(
        client::NOT_TAKING_JOIN,
        "Connect is not taking this device's greeting right now. Wait a minute, then try the link again."
    );
    assert!(!failed.to_string().contains("Trying again"));
    server.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn failed_tries_pause_an_address_and_not_another() {
    let server = Server::start("limits-failed").await;
    let hub_key = server.key.public();
    for _ in 0..5 {
        let mut socket = raw_from(server.port, &from("203.0.113.20")).await.unwrap();
        let said = join_by_hand(&mut socket, &hub_key, "not a code").await;
        assert_eq!(refused_why(&said), Some(hub::BAD_CODE), "{said}");
    }
    // Paused: told so at once, and never sent a challenge, whatever it sends.
    for _ in 0..3 {
        let mut socket = raw_from(server.port, &from("203.0.113.20")).await.unwrap();
        socket
            .send(json!({"knock": {"nonce": keys::nonce(), "seal": keys::Fresh::new().public().to_string()}}))
            .await;
        let said = socket.next().await.unwrap();
        assert_eq!(refused_why(&said), Some(hub::TOO_MANY_FAILED), "{said}");
        assert!(socket.next().await.is_none());
    }
    // Not another address, and a good code from it works.
    let invite = server.invite(false).await;
    let mut other = raw_from(server.port, &from("203.0.113.21")).await.unwrap();
    let said = join_by_hand(&mut other, &hub_key, &invite.code).await;
    assert!(said.get("joined").is_some(), "{said}");
    // This computer's own programs are never paused.
    let invite = server.invite(false).await;
    let wrong = Invite { code: "not a code".into(), ..invite.clone() };
    for _ in 0..8 {
        let failed = client::join_with(&wrong, "PC", false, &PrivateKey::new(), &fast()).await.unwrap_err();
        assert_eq!(failed.to_string(), hub::BAD_CODE);
    }
    client::join_with(&invite, "PC", false, &PrivateKey::new(), &fast()).await.unwrap();
    // Unknown devices and wrong proofs count as failed tries too.
    let mut stranger = raw_from(server.port, &from("203.0.113.22")).await.unwrap();
    hello_by_hand(&mut stranger, Kind::Window, "d_nobodyatall", json!({}), &PrivateKey::new(), &hub_key)
        .await;
    assert_eq!(refused_why(&stranger.next().await.unwrap()), Some(hub::UNKNOWN_DEVICE));
    server.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_so_many_devices_wait_at_once() {
    let server = Server::start_with("limits-waiting", |options| {
        options.limits = Limits { waiting: 2, ..Limits::default() };
    })
    .await;
    server.approval(true).await;
    let (first, _) = server.joins("First", false, false).await;
    server.joins("Second", false, false).await;
    let invite = server.invite(false).await;
    let third = client::join_with(&invite, "Third", false, &PrivateKey::new(), &fast()).await.unwrap_err();
    assert_eq!(third.to_string(), hub::TOO_MANY_WAITING);
    // Its code was not used up: once one is refused, it is taken.
    server.ask(Question::Refuse { device: first.id().to_string() }).await.unwrap();
    let third = client::join_with(&invite, "Third", false, &PrivateKey::new(), &fast()).await.unwrap();
    assert!(third.waiting.is_some());
    assert_eq!(server.status().await.waiting, 2);
    server.end().await;
}

// ───────────────────────── 8: counts ─────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn refused_tries_are_counted_and_kept_without_secrets() {
    let mut server = Server::start("limits-counts").await;
    let hub_key = server.key.public();
    assert_eq!(server.status().await.tries.map(|tries| tries.day), Some(0));
    let phone = server.device("Phone", false, false).await;
    let invite = server.invite(false).await;
    for _ in 0..2 {
        let mut socket = raw_from(server.port, &from("203.0.113.30")).await.unwrap();
        join_by_hand(&mut socket, &hub_key, "not a code").await;
    }
    let mut socket = raw_from(server.port, &[("CF-Connecting-IP", "2001:db8::30")]).await.unwrap();
    hello_by_hand(&mut socket, Kind::Window, "d_nobodyatall", json!({}), &PrivateKey::new(), &hub_key).await;
    socket.next().await;
    let tries = server.status().await.tries.unwrap();
    assert_eq!((tries.day, tries.from.as_deref()), (3, Some("2001:db8::30")));
    assert!(tries.last.is_some_and(|last| chrono::Utc::now() - last < chrono::Duration::minutes(1)));
    // A device that may do everything can ask for them.
    let window = phone.session(Kind::Window).await;
    let Answer::Tries(asked) = window.ask(Ask::Tries).await.unwrap() else { panic!() };
    assert_eq!(asked, tries);

    // They survive a restart.
    server.restart().await;
    assert_eq!(server.status().await.tries.unwrap(), tries);

    // The file holds counts, a time and an address: no code, no key.
    let file = crate::gate::tries_file(&server.paths);
    let text = std::fs::read_to_string(&file).unwrap();
    for secret in [invite.code.as_str(), hub_key.as_str(), phone.key.public().as_str(), "not a code"] {
        assert!(!text.contains(secret), "{text}");
    }
    let kept: Value = serde_json::from_str(&text).unwrap();
    let mut names: Vec<&String> = kept.as_object().unwrap().keys().collect();
    names.sort();
    assert_eq!(names, ["hours", "last"]);
    for hour in kept["hours"].as_array().unwrap() {
        let mut names: Vec<&String> = hour.as_object().unwrap().keys().collect();
        names.sort();
        assert_eq!(names, ["count", "hour"]);
    }
    let mut names: Vec<&String> = kept["last"].as_object().unwrap().keys().collect();
    names.sort();
    assert_eq!(names, ["at", "from"]);
    server.end().await;
}
