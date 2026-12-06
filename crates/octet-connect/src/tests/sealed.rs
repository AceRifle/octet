//! The sealed connection (protocol 2): what someone in the middle sees,
//! and what they can do. The middle here is a program in the test that the
//! devices connect to and that connects on to the hub, passing WebSocket
//! messages both ways; it records every byte it passes and can change,
//! repeat, drop, reorder or add messages.

use std::collections::HashMap;
use std::sync::Mutex;

use base64::engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD};
use base64::Engine;
use futures::stream::{SplitSink, SplitStream};
use tokio::sync::mpsc;

use super::*;

// ───────────────────────── the middle ─────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Way {
    /// From a device to the hub.
    Up,
    /// From the hub to a device.
    Down,
}

type Change = Box<dyn FnMut(Way, Message) -> Vec<Message> + Send>;

/// What the middle saw: the connection's number, which way, the message.
type Seen = Arc<Mutex<Vec<(usize, Way, Message)>>>;

pub(super) struct Middle {
    port: u16,
    seen: Seen,
    change: Arc<Mutex<Change>>,
    connections: Arc<AtomicUsize>,
}

fn honest() -> Change {
    Box::new(|_, message| vec![message])
}

impl Middle {
    pub(super) async fn start(hub: u16) -> Middle {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let middle = Middle {
            port,
            seen: Arc::default(),
            change: Arc::new(Mutex::new(honest())),
            connections: Arc::new(AtomicUsize::new(0)),
        };
        let (seen, change, connections) =
            (middle.seen.clone(), middle.change.clone(), middle.connections.clone());
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else { return };
                let number = connections.fetch_add(1, Ordering::SeqCst);
                let (seen, change) = (seen.clone(), change.clone());
                tokio::spawn(async move {
                    let config = Some(wire::socket_config());
                    let Ok(device) = tokio_tungstenite::accept_async_with_config(stream, config).await else {
                        return;
                    };
                    let Ok(onward) = TcpStream::connect(("127.0.0.1", hub)).await else { return };
                    let address = format!("ws://127.0.0.1:{hub}/");
                    let Ok((hub_side, _)) =
                        tokio_tungstenite::client_async_with_config(address, onward, config).await
                    else {
                        return;
                    };
                    let (to_device, from_device) = device.split();
                    let (to_hub, from_hub) = hub_side.split();
                    // When one way ends, both do: the two connections are dropped.
                    tokio::select! {
                        _ = pass(Way::Up, number, from_device, to_hub, seen.clone(), change.clone()) => {}
                        _ = pass(Way::Down, number, from_hub, to_device, seen, change) => {}
                    }
                });
            }
        });
        middle
    }

    pub(super) fn address(&self) -> String {
        format!("ws://127.0.0.1:{}", self.port)
    }

    pub(super) fn set(&self, change: impl FnMut(Way, Message) -> Vec<Message> + Send + 'static) {
        *self.change.lock().unwrap() = Box::new(change);
    }

    fn connections(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }

    fn seen(&self) -> Vec<(usize, Way, Message)> {
        self.seen.lock().unwrap().clone()
    }

    fn forget(&self) {
        self.seen.lock().unwrap().clear();
    }

    /// Change the next sealed message of `way` that is longer than a
    /// thousand bytes (one of the test's frames: pings, pongs and the
    /// hub's other messages are shorter) as `trick` says; everything else
    /// passes as it is.
    fn trick(&self, way: Way, trick: Trick) {
        let mut armed = Some(trick);
        let mut held: Option<Message> = None;
        self.set(move |now, message| {
            if now != way {
                return vec![message];
            }
            if let Some(first) = held.take() {
                // The second of two, swapped.
                return vec![message, first];
            }
            if !message.is_binary() || message.len() <= 1000 {
                return vec![message];
            }
            match armed.take() {
                None => vec![message],
                Some(Trick::Flip) => {
                    let mut bytes = message.into_data().to_vec();
                    let at = bytes.len() / 2;
                    bytes[at] ^= 0x10;
                    vec![Message::binary(bytes)]
                }
                Some(Trick::Twice) => vec![message.clone(), message],
                Some(Trick::Swap) => {
                    held = Some(message);
                    vec![]
                }
                Some(Trick::Drop) => vec![],
                Some(Trick::MadeUp) => {
                    let mut bytes = vec![0u8; message.len()];
                    rand_core::RngCore::fill_bytes(&mut rand_core::OsRng, &mut bytes);
                    vec![Message::binary(bytes), message]
                }
                Some(Trick::Plain(text)) => vec![Message::text(text), message],
            }
        });
    }
}

async fn pass(
    way: Way,
    number: usize,
    mut from: SplitStream<WebSocketStream<TcpStream>>,
    mut to: SplitSink<WebSocketStream<TcpStream>, Message>,
    seen: Seen,
    change: Arc<Mutex<Change>>,
) {
    while let Some(Ok(message)) = from.next().await {
        if message.is_close() {
            break;
        }
        if !message.is_text() && !message.is_binary() {
            continue;
        }
        seen.lock().unwrap().push((number, way, message.clone()));
        let passed = (change.lock().unwrap())(way, message);
        for message in passed {
            if to.send(message).await.is_err() {
                return;
            }
        }
    }
}

#[derive(Clone, Debug)]
enum Trick {
    /// One bit changed.
    Flip,
    /// Passed on twice.
    Twice,
    /// Held back and passed on after the next one.
    Swap,
    /// Not passed on (the next one is).
    Drop,
    /// A made-up binary message of the same length, before it.
    MadeUp,
    /// This plain text message, before it.
    Plain(String),
}

/// A session of `member` that goes through the middle.
async fn through(member: &Member, middle: &Middle, kind: Kind) -> Session {
    let mut options = member.options(kind);
    options.address = middle.address();
    let session = Session::start(options).unwrap();
    soon(session.up()).await.unwrap();
    session
}

/// Every frame a channel is handed until it closes.
async fn all_of(channel: &mut Channel) -> Vec<String> {
    let mut frames = Vec::new();
    while let Some(frame) = soon(channel.next()).await {
        frames.push(frame);
    }
    frames
}

/// `needle` as it would look inside base64 text, whatever bytes stand
/// before it (both alphabets, every alignment; the first and last group,
/// which depend on what is around it, left off).
fn in_base64(needle: &[u8]) -> Vec<String> {
    let mut forms = Vec::new();
    for shift in 0..3 {
        let mut bytes = vec![0u8; shift];
        bytes.extend_from_slice(needle);
        for text in [STANDARD_NO_PAD.encode(&bytes), URL_SAFE_NO_PAD.encode(&bytes)] {
            if text.len() > 12 {
                forms.push(text[4..text.len() - 4].to_string());
            }
        }
    }
    forms
}

/// The bytes a message carries.
fn payload(message: &Message) -> Vec<u8> {
    message.clone().into_data().to_vec()
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|window| window == needle)
}

/// Each needle, and its base64 forms, is nowhere in what the middle saw.
fn nowhere(seen: &[(usize, Way, Message)], needles: &[(&str, String)]) {
    for (_, way, message) in seen {
        let bytes = payload(message);
        let bytes = bytes.as_slice();
        for (what, needle) in needles {
            assert!(!contains(bytes, needle.as_bytes()), "{what} passed the middle ({way:?})");
            for form in in_base64(needle.as_bytes()) {
                assert!(!contains(bytes, form.as_bytes()), "{what} passed the middle as base64 ({way:?})");
            }
        }
    }
}

fn is_ping_or_pong(message: &Message) -> bool {
    let Message::Text(text) = message else { return false };
    matches!(text.as_str(), r#"{"ping":{}}"# | r#"{"pong":{}}"#)
}

/// Every connection the middle saw kept to the shape of protocol 2: one
/// plain message each way (the first of the device, the first of the
/// hub), plain pings and pongs only around them, everything else sealed.
/// Gives how many sealed messages went up and down.
fn sealed_after_the_greeting(seen: &[(usize, Way, Message)]) -> (usize, usize) {
    let mut plain: HashMap<(usize, Way), usize> = HashMap::new();
    let mut sealed = (0, 0);
    let mut sealed_on: HashMap<(usize, Way), bool> = HashMap::new();
    for (number, way, message) in seen {
        if message.is_binary() {
            sealed_on.insert((*number, *way), true);
            match way {
                Way::Up => sealed.0 += 1,
                Way::Down => sealed.1 += 1,
            }
            continue;
        }
        assert!(!sealed_on.contains_key(&(*number, *way)), "a plain message after a sealed one: {message}");
        if is_ping_or_pong(message) {
            continue;
        }
        let count = plain.entry((*number, *way)).or_default();
        *count += 1;
        assert_eq!(*count, 1, "a second plain message: {message}");
        let value: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
        let name = value.as_object().unwrap().keys().next().unwrap().clone();
        match way {
            Way::Up => assert!(name == "hello" || name == "knock", "{message}"),
            Way::Down => assert_eq!(name, "challenge", "{message}"),
        }
    }
    sealed
}

// ───────────────────────── 1: through an honest middle ─────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn through_an_honest_middle_everything_works_and_nothing_readable_passes() {
    let server = Server::start("sealed-honest").await;
    let middle = Middle::start(server.port).await;
    const MARKER: &str = "the-sealed-marker-41c7e2-in-a-frame";
    const LAPTOP: &str = "Leo's laptop 7d3e";
    const TOWER: &str = "Tower in the cellar 9b2f";

    // Both join through the middle.
    let join = |name: &'static str, machine: bool| {
        let (server, middle) = (&server, &middle);
        async move {
            let invite = server.invite(false).await;
            let via = Invite { address: middle.address(), ..invite.clone() };
            let key = PrivateKey::new();
            let joined = soon(client::join_with(&via, name, machine, &key, &fast())).await.unwrap();
            assert_eq!(joined.name, name);
            (Member { joined: joined.record(&invite, machine), key }, invite.code)
        }
    };
    let (tower, tower_code) = join(TOWER, true).await;
    let (laptop, laptop_code) = join(LAPTOP, false).await;

    // Both arrive through it; a channel, frames both ways, a big one.
    let mut machine = through(&tower, &middle, Kind::Machine).await;
    let window = through(&laptop, &middle, Kind::Window).await;
    let State::Up { you, machines, .. } = window.now() else { panic!() };
    assert_eq!((you.name.as_str(), machines[0].name.as_str()), (LAPTOP, TOWER));
    let (mut here, mut there) = channel(&window, &mut machine, tower.id()).await;
    for n in 0..20 {
        here.send(&json!({"n": n, "prompt": format!("{MARKER} from the window")})).unwrap();
        there.send(&json!({"n": n, "text": format!("{MARKER} from the machine")})).unwrap();
    }
    for n in 0..20 {
        let up: Value = serde_json::from_str(&soon(there.next()).await.unwrap()).unwrap();
        assert_eq!(up, json!({"n": n, "prompt": format!("{MARKER} from the window")}));
        let down: Value = serde_json::from_str(&soon(here.next()).await.unwrap()).unwrap();
        assert_eq!(down, json!({"n": n, "text": format!("{MARKER} from the machine")}));
    }
    // More than one piece (the usual piece is 256 KiB), each way.
    let big = format!("{MARKER} ").repeat(40_000);
    assert!(big.len() > 3 * Transport::default().part);
    here.send(&json!({"big": big})).unwrap();
    let got: Value = serde_json::from_str(&soon(there.next()).await.unwrap()).unwrap();
    assert!(got["big"].as_str().unwrap() == big);
    there.send(&json!({"big": big})).unwrap();
    let got: Value = serde_json::from_str(&soon(here.next()).await.unwrap()).unwrap();
    assert!(got["big"].as_str().unwrap() == big);
    // Asking the hub works too.
    let Answer::Devices(devices) = soon(window.ask(Ask::Devices)).await.unwrap() else { panic!() };
    assert_eq!(devices.len(), 2);
    drop((here, there, window, machine));

    let seen = middle.seen();
    let (up, down) = sealed_after_the_greeting(&seen);
    assert!(up > 40 && down > 40, "sealed: {up} up, {down} down");
    nowhere(
        &seen,
        &[
            ("what a frame carried", MARKER.to_string()),
            ("a pairing code", tower_code),
            ("another pairing code", laptop_code),
            ("a device's name", LAPTOP.to_string()),
            ("another device's name", TOWER.to_string()),
            ("a proof", r#"{"proof":{"signature":""#.to_string()),
            ("a join", r#"{"join":{"code":""#.to_string()),
            ("a joined", r#"{"joined":{"device":""#.to_string()),
            ("a welcome", r#"{"welcome":{"hub_version":""#.to_string()),
            ("an open", r#"{"open":{"channel":"#.to_string()),
            ("an ask", r#"{"ask":{"id":"#.to_string()),
            ("the devices", r#"{"answer":{"id":"#.to_string()),
        ],
    );
    // What it does see: who knocks and who says hello, plain.
    let plain: Vec<String> =
        seen.iter().filter_map(|(_, _, message)| message.to_text().ok().map(str::to_string)).collect();
    assert!(plain.iter().any(|text| text.contains(tower.id())), "the hello names the device");
    server.end().await;
}

// ───────────────────────── 2: a middle with keys of its own ─────────────────────────

/// Put a fresh key of the middle's own into the `seal` of `hello` / `knock`
/// (`up`) and of `challenge` (`down`).
fn swap_seals(up: bool, down: bool) -> impl FnMut(Way, Message) -> Vec<Message> + Send + 'static {
    move |way, message| {
        let Message::Text(text) = &message else { return vec![message] };
        let mut value: Value = serde_json::from_str(text.as_str()).unwrap();
        let name = ["hello", "knock", "challenge"].into_iter().find(|name| value.get(*name).is_some());
        let Some(name) = name else { return vec![message] };
        let ours = (way == Way::Up && up) || (way == Way::Down && down);
        if !ours {
            return vec![message];
        }
        value[name]["seal"] = json!(keys::Fresh::new().public());
        vec![Message::text(value.to_string())]
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_middle_with_keys_of_its_own_gets_nothing() {
    let server = Server::start("sealed-keys").await;
    let middle = Middle::start(server.port).await;
    let member = server.device("PC", false, false).await;
    for (up, down) in [(true, true), (true, false), (false, true)] {
        // Joining: the device refuses the challenge and sends nothing more,
        // so never the code.
        middle.forget();
        middle.set(swap_seals(up, down));
        let known = files::read_devices(&server.paths).unwrap().len();
        let invite = server.invite(false).await;
        let via = Invite { address: middle.address(), ..invite.clone() };
        let refused =
            soon(client::join_with(&via, "Thief's", false, &PrivateKey::new(), &fast())).await.unwrap_err();
        assert_eq!(refused.to_string(), client::NOT_YOUR_CONNECT, "{up} {down}");
        let seen = middle.seen();
        let ups: Vec<&Message> =
            seen.iter().filter(|(_, way, _)| *way == Way::Up).map(|(_, _, message)| message).collect();
        assert!(ups.iter().all(|message| message.is_text()), "nothing sealed went up");
        assert_eq!(ups.iter().filter(|message| !is_ping_or_pong(message)).count(), 1, "the knock only");
        nowhere(&seen, &[("the pairing code", invite.code.clone())]);
        // The hub let nothing in, and never saw the code: it still works.
        assert_eq!(files::read_devices(&server.paths).unwrap().len(), known);
        middle.set(honest());
        client::join_with(&invite, "Honest", false, &PrivateKey::new(), &fast()).await.unwrap();

        // Arriving: the same; no proof is sent, nobody comes in.
        middle.forget();
        middle.set(swap_seals(up, down));
        let mut options = member.options(Kind::Window);
        options.address = middle.address();
        let session = Session::start(options).unwrap();
        let State::Down { why, .. } =
            state(&session, "down", |state| matches!(state, State::Down { .. })).await
        else {
            panic!()
        };
        assert_eq!(why, client::NOT_YOUR_CONNECT);
        drop(session);
        assert!(middle.seen().iter().all(|(_, way, message)| *way == Way::Down || message.is_text()));
        assert_eq!(server.connected().await, vec![]);
    }
    server.end().await;
}

// ───────────────────────── 3: changing what passes, after a good greeting ─────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn whatever_the_middle_changes_ends_the_connection_and_nothing_of_it_passes() {
    let server = Server::start("sealed-tricks").await;
    let middle = Middle::start(server.port).await;
    let home = server.device("Server", true, false).await;
    let pc = server.device("PC", false, false).await;
    let mut machine = home.session(Kind::Machine).await;
    let window = through(&pc, &middle, Kind::Window).await;
    let frame = |name: &str| json!({"marker": format!("{name}-5e1d"), "pad": "x".repeat(2000)});

    for way in [Way::Up, Way::Down] {
        let mut tricks = vec![
            Trick::Flip,
            Trick::Twice,
            Trick::Swap,
            Trick::Drop,
            Trick::MadeUp,
            Trick::Plain(String::new()),
        ];
        if way == Way::Up {
            // A plain request that would remove a device, were it read.
            let remove = json!({"ask": {"id": 77, "what": {"remove_device": {"device": "Server"}}}});
            tricks.push(Trick::Plain(remove.to_string()));
        }
        for trick in tricks {
            state(&window, "up", |state| matches!(state, State::Up { .. })).await;
            let (mut here, mut there) = channel(&window, &mut machine, home.id()).await;
            // A good exchange first: the channel works.
            here.send(&frame("before-up")).unwrap();
            assert!(soon(there.next()).await.unwrap().contains("before-up-5e1d"));
            there.send(&frame("before-down")).unwrap();
            assert!(soon(here.next()).await.unwrap().contains("before-down-5e1d"));
            // A well-formed frame on this channel, plain.
            let trick = match trick {
                Trick::Plain(text) if text.is_empty() => {
                    let plain = json!({"frame": {"channel": here.number(), "frame": frame("plain")}});
                    Trick::Plain(plain.to_string())
                }
                other => other,
            };
            let before = middle.connections();
            middle.trick(way, trick.clone());
            let got = match way {
                Way::Up => {
                    here.send(&frame("first")).unwrap();
                    // The trick may be found out before the second frame is
                    // sent: by the first frame itself, or (held back or
                    // dropped) by a ping that goes up meanwhile. The hub
                    // then ends the connection, and once the window knows,
                    // the second fails as lost, as it must: a frame belongs
                    // to its channel, which ends with its connection.
                    if let Err(err) = here.send(&frame("second")) {
                        assert_eq!(err.to_string(), client::LOST, "{trick:?}");
                    }
                    let got = all_of(&mut there).await;
                    assert_eq!(there.why(), Some("PC went away."), "{trick:?}");
                    got
                }
                Way::Down => {
                    there.send(&frame("first")).unwrap();
                    there.send(&frame("second")).unwrap();
                    let got = all_of(&mut here).await;
                    assert_eq!(here.why(), Some(client::LOST), "{trick:?}");
                    got
                }
            };
            // Only the honest copy of a repeated message was passed on;
            // of anything else, nothing.
            let markers: Vec<bool> = ["first-5e1d", "second-5e1d", "plain-5e1d"]
                .iter()
                .map(|m| got.iter().any(|f| f.contains(m)))
                .collect();
            let wanted = if matches!(trick, Trick::Twice) { [true, false, false] } else { [false; 3] };
            assert_eq!(markers, wanted, "{way:?} {trick:?}: {} frames", got.len());
            middle.set(honest());
            // The window comes back by itself, through the middle again.
            until("the window connected again", || middle.connections() > before).await;
        }
    }
    // The request that was put in plain did nothing.
    assert_eq!(files::read_devices(&server.paths).unwrap().len(), 2);
    state(&window, "up", |state| matches!(state, State::Up { .. })).await;
    let (here, mut there) = channel(&window, &mut machine, home.id()).await;
    here.send(&json!("still works")).unwrap();
    assert_eq!(soon(there.next()).await.unwrap(), r#""still works""#);
    server.end().await;
}

// ───────────────────────── 4: without a seal ─────────────────────────

#[tokio::test]
async fn a_greeting_without_a_seal_is_refused_plain_and_never_challenged() {
    let server = Server::start("sealed-none").await;
    let member = server.device("PC", false, false).await;
    let hellos = [
        json!({"hello": {"kind": "window", "device": member.id(), "version": "1.0.0", "protocol": 1,
            "nonce": keys::nonce()}}),
        json!({"hello": {"kind": "window", "device": member.id(), "version": "1.0.0", "protocol": PROTOCOL,
            "nonce": keys::nonce(), "seal": "not-a-key"}}),
        json!({"knock": {"nonce": keys::nonce()}}),
        json!({"knock": {"nonce": keys::nonce(), "seal": URL_SAFE_NO_PAD.encode([7u8; 31])}}),
    ];
    for hello in hellos {
        let mut socket = raw(server.port).await;
        socket.send(hello.clone()).await;
        // Plain: the answer is a text message, and the only one.
        let answer = socket.next().await.expect("an answer");
        assert_eq!(answer, json!({"refused": {"why": hub::TOO_OLD}}), "{hello}");
        assert_eq!(socket.next().await, None, "and nothing more: no challenge");
    }
    assert_eq!(server.connected().await, vec![]);
    server.end().await;
}

/// Something that answers like an older hub: its `challenge` has no
/// `seal`. Hands back everything each device sent it.
async fn older_hub(key: PrivateKey) -> (u16, mpsc::UnboundedReceiver<Vec<Message>>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tell, told) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let tell = tell.clone();
            let key = key.clone();
            tokio::spawn(async move {
                let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
                let mut said = Vec::new();
                while let Some(Ok(message)) = socket.next().await {
                    if message.is_close() {
                        break;
                    }
                    if said.is_empty() {
                        let value: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
                        let first = value.get("hello").or_else(|| value.get("knock")).unwrap();
                        let hub_nonce = keys::nonce();
                        // Signed as well as it can be: there is no seal to sign.
                        let nonce = first["nonce"].as_str().unwrap();
                        let signature = key.sign(&keys::hub_text(nonce, &hub_nonce, "", ""));
                        let challenge = json!({"challenge": {"nonce": hub_nonce, "signature": signature}});
                        let _ = socket.send(Message::text(challenge.to_string())).await;
                    }
                    said.push(message);
                }
                let _ = tell.send(said);
            });
        }
    });
    (port, told)
}

#[tokio::test]
async fn a_device_meeting_an_older_hub_says_so_sends_nothing_more_and_tries_again() {
    let key = PrivateKey::new();
    let (port, mut told) = older_hub(key.clone()).await;
    let code = keys::pairing_code();
    let invite =
        Invite { address: format!("ws://127.0.0.1:{port}"), hub_key: key.public(), code: code.clone() };
    let refused =
        soon(client::join_with(&invite, "PC", false, &PrivateKey::new(), &fast())).await.unwrap_err();
    assert_eq!(refused.to_string(), hub::TOO_NEW);
    let said = soon(told.recv()).await.unwrap();
    assert!(said[0].to_text().unwrap().contains("knock"));
    assert!(said[1..].iter().all(is_ping_or_pong), "nothing after the knock: {said:?}");
    assert!(said.iter().all(|message| !contains(&payload(message), code.as_bytes())), "never the code");

    let joined = Joined {
        address: invite.address.clone(),
        hub_key: key.public(),
        device: "d_abcdefghijkl".into(),
        name: "PC".into(),
        machine: false,
    };
    let mut options = SessionOptions::new(&joined, PrivateKey::new(), Kind::Window);
    options.transport = fast();
    options.waits.first = Duration::from_millis(100);
    options.waits.longest = Duration::from_millis(400);
    let session = Session::start(options).unwrap();
    // The challenge without a seal proves nothing (anyone on the way could
    // send it), so it does not stop the session for good: it is down,
    // saying so, and tries again.
    let State::Down { why, .. } = state(&session, "down", |state| matches!(state, State::Down { .. })).await
    else {
        panic!()
    };
    assert_eq!(why, hub::TOO_NEW);
    for connection in ["first", "second"] {
        let said = soon(told.recv()).await.unwrap();
        assert!(said[0].to_text().unwrap().contains("hello"), "{connection}");
        assert!(said[1..].iter().all(is_ping_or_pong), "no proof on the {connection}: {said:?}");
    }
    assert!(!stopped(&session.now()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_plain_refusal_in_place_of_the_challenge_is_not_believed() {
    let server = Server::start("sealed-refused").await;
    let middle = Middle::start(server.port).await;
    let member = server.device("PC", false, false).await;
    let made_up = "some text";
    let refuse = move |way: Way, message: Message| {
        if way == Way::Down
            && message.is_text()
            && message.to_text().unwrap_or_default().contains("challenge")
        {
            return vec![Message::text(json!({"refused": {"why": made_up}}).to_string())];
        }
        vec![message]
    };
    middle.set(refuse);
    let mut options = member.options(Kind::Window);
    options.address = middle.address();
    let session = Session::start(options).unwrap();
    let State::Down { why, .. } = state(&session, "down", |state| matches!(state, State::Down { .. })).await
    else {
        panic!()
    };
    // Its text is never shown: a plain refusal could come from anyone on
    // the way. (A hub that limits tries refuses this way, so it is said as
    // that, and the device tries again.)
    assert_ne!(why, made_up);
    assert_eq!(why, client::NOT_TAKING);
    until("the session tried again", || middle.connections() >= 2).await;
    assert!(!stopped(&session.now()));
    drop(session);
    // Nothing but the hello went up, on any connection: no proof.
    let seen = middle.seen();
    let ups: Vec<&Message> =
        seen.iter().filter(|(_, way, _)| *way == Way::Up).map(|(_, _, message)| message).collect();
    assert!(ups.iter().all(|message| message.is_text()), "nothing sealed went up");
    assert!(
        ups.iter()
            .filter(|message| !is_ping_or_pong(message))
            .all(|message| message.to_text().unwrap().contains("\"hello\"")),
        "the hello only: {ups:?}"
    );
    assert_eq!(server.connected().await, vec![]);

    // Joining: it fails once, with our sentence, not the made-up one.
    let invite = server.invite(false).await;
    let via = Invite { address: middle.address(), ..invite };
    let refused =
        soon(client::join_with(&via, "PC 2", false, &PrivateKey::new(), &fast())).await.unwrap_err();
    assert_eq!(refused.to_string(), client::NOT_TAKING_JOIN);
    server.end().await;
}

// ───────────────────────── 5: a greeting played again ─────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_greeting_played_again_gets_nowhere() {
    // The hub waits long for a silent device: an end that comes soon is
    // the hub refusing, not the dead time.
    let server =
        Server::start_with("sealed-replay", |options| options.transport.dead = Duration::from_secs(30)).await;
    let middle = Middle::start(server.port).await;
    let member = server.device("PC", false, false).await;
    // One honest arrival, and one honest join, recorded.
    let session = through(&member, &middle, Kind::Window).await;
    drop(session);
    let invite = server.invite(false).await;
    let via = Invite { address: middle.address(), ..invite.clone() };
    client::join_with(&via, "Laptop", false, &PrivateKey::new(), &fast()).await.unwrap();
    until("both were gone", || middle.connections() == 2).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let seen = middle.seen();
    for number in [0, 1] {
        let up: Vec<Message> = seen
            .iter()
            .filter(|(n, way, message)| *n == number && *way == Way::Up && !is_ping_or_pong(message))
            .map(|(_, _, message)| message.clone())
            .collect();
        assert!(up[0].is_text() && up[1].is_binary(), "a plain greeting, then its sealed proof or join");
        // Played again later, straight to the hub: a fresh challenge comes,
        // and what was recorded does not open under it.
        let mut socket = raw(server.port).await;
        socket.send_as_is(up[0].clone()).await;
        let challenge = socket.next().await.unwrap();
        assert!(challenge.get("challenge").is_some());
        for message in &up[1..] {
            socket.send_as_is(message.clone()).await;
        }
        // (This socket has no keys: what the hub seals cannot be read here,
        // so the connection is read to its end, which must come at once.)
        let before = std::time::Instant::now();
        loop {
            match soon(socket.socket.next()).await {
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                Some(Ok(_)) => {}
            }
        }
        assert!(before.elapsed() < Duration::from_secs(10), "ended by the hub: {:?}", before.elapsed());
        assert_eq!(server.connected().await, vec![]);
    }
    assert_eq!(server.connected().await, vec![]);
    assert_eq!(files::read_devices(&server.paths).unwrap().len(), 2, "nobody new");
    server.end().await;
}

// ───────────────────────── 7: pings crossing the switch ─────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pings_crossing_the_switch_never_break_a_greeting() {
    let busy = Transport { ping: Duration::from_millis(1), ..fast() };
    let server = Server::start_with("sealed-pings", |options| options.transport = busy.clone()).await;
    let home = server.device("Server", true, false).await;
    let mut options = home.options(Kind::Machine);
    options.transport = busy.clone();
    let mut machine = Session::start(options).unwrap();
    soon(machine.up()).await.unwrap();
    for round in 0..40 {
        let invite = server.invite(round % 2 == 0).await;
        let key = PrivateKey::new();
        let joined =
            soon(client::join_with(&invite, &format!("Window {round}"), false, &key, &busy)).await.unwrap();
        let member = Member { joined: joined.record(&invite, false), key };
        let mut options = member.options(Kind::Window);
        options.transport = busy.clone();
        let window = Session::start(options).unwrap();
        soon(window.up()).await.unwrap();
        let (here, mut there) = channel(&window, &mut machine, home.id()).await;
        here.send(&json!({"round": round})).unwrap();
        assert_eq!(soon(there.next()).await.unwrap(), format!(r#"{{"round":{round}}}"#));
        there.send(&json!({"back": round})).unwrap();
        drop((here, there, window));
    }
    server.end().await;
}

// ───────────────────────── the transport's own rules ─────────────────────────

/// Fast pings, and a dead time far past what a test waits (soon): only
/// the rule under test can end these connections in time.
fn patient() -> Transport {
    Transport { dead: Duration::from_secs(60), ..fast() }
}

#[tokio::test]
async fn before_the_keys_one_whole_plain_message_and_pings_only() {
    // One message, with pings around it, is taken.
    let ((_out, mut inbox), mut raw) = ours_and_raw_plain(&patient()).await;
    raw.send(json!({"ping": {}})).await;
    raw.send(json!({"hello": 1})).await;
    raw.send(json!({"pong": {}})).await;
    assert_eq!(soon(inbox.next()).await.unwrap(), r#"{"hello":1}"#);
    // A second ends the connection, and is not passed on.
    raw.send(json!({"frame": 2})).await;
    assert_eq!(soon(inbox.next()).await, None);

    // A plain piece ends it too.
    let ((_out, mut inbox), mut raw) = ours_and_raw_plain(&patient()).await;
    raw.send(json!({"part": {"id": 1, "index": 0, "last": true, "text": "{}"}})).await;
    assert_eq!(soon(inbox.next()).await, None);

    // Sending: one plain message goes, a second ends the connection.
    let ((out, _inbox), mut raw) = ours_and_raw_plain(&patient()).await;
    assert!(out.send_text(r#"{"challenge":1}"#.into()));
    out.send_text(r#"{"welcome":1}"#.into());
    assert_eq!(raw.next().await, Some(json!({"challenge": 1})));
    assert_eq!(raw.next().await, None, "the second never went out");
    // And nothing too long for one piece goes out plain.
    let transport = Transport { part: 100, ..patient() };
    let ((out, _inbox), mut raw) = ours_and_raw_plain(&transport).await;
    out.send(&json!({"hello": "x".repeat(200)}));
    assert_eq!(raw.next().await, None);
}

#[tokio::test]
async fn once_sealed_everything_goes_sealed_and_nothing_plain_is_taken() {
    let transport = Transport { ping: Duration::from_millis(5), part: 1000, ..patient() };
    let ((out, mut inbox), mut raw) = ours_and_raw_plain(&transport).await;
    let keys = test_keys();
    let (sealer, opener) = keys.hub_side();
    // The greeting's message plain, then everything sealed: messages,
    // pieces, pings.
    out.send_text(r#"{"challenge":1}"#.into());
    out.seal(sealer);
    out.send(&json!({"long": "y".repeat(5000)}));
    out.send(&json!({"after": 1}));
    let mut plain = 0;
    let mut sealed = 0;
    let (mut device_sealer, mut device_opener) = keys.device_side();
    let mut texts = Vec::new();
    while texts.iter().all(|text: &String| !text.contains("after")) {
        match soon(raw.socket.next()).await.unwrap().unwrap() {
            Message::Text(text) => {
                plain += 1;
                assert!(sealed == 0, "plain after sealed: {text}");
                if !is_ping_or_pong(&Message::Text(text.clone())) {
                    assert_eq!(text.as_str(), r#"{"challenge":1}"#);
                }
            }
            Message::Binary(bytes) => {
                sealed += 1;
                texts.push(String::from_utf8(device_opener.open(&bytes).unwrap()).unwrap());
            }
            _ => {}
        }
    }
    assert!(plain >= 1 && sealed > 5, "{plain} plain, {sealed} sealed");
    assert!(texts.iter().any(|text| text.contains(r#""part""#)), "pieces are sealed");
    // Sealed arrives and is opened; then a plain ping ends the connection.
    inbox.seal(opener);
    let up = device_sealer.seal(br#"{"from":"device"}"#).unwrap();
    raw.send_as_is(Message::binary(up)).await;
    assert_eq!(soon(inbox.next()).await.unwrap(), r#"{"from":"device"}"#);
    raw.send_as_is(Message::text(r#"{"ping":{}}"#)).await;
    assert_eq!(soon(inbox.next()).await, None);
    until("the connection is over", || !out.is_open()).await;
}

#[tokio::test]
async fn a_sealed_message_before_the_keys_waits_for_them() {
    let ((_out, mut inbox), mut raw) = ours_and_raw_plain(&patient()).await;
    let keys = test_keys();
    raw.keys(keys.device_side());
    raw.send(json!({"early": 1})).await;
    raw.send(json!({"early": 2})).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    // Neither was dropped nor read as plain: both come once the key does.
    inbox.seal(keys.hub_side().1);
    assert_eq!(soon(inbox.next()).await.unwrap(), r#"{"early":1}"#);
    assert_eq!(soon(inbox.next()).await.unwrap(), r#"{"early":2}"#);

    // Without keys ever coming, the dead time still ends it.
    let transport = Transport { dead: Duration::from_millis(500), ..fast() };
    let ((out, mut inbox), mut raw) = ours_and_raw_plain(&transport).await;
    raw.keys(test_keys().device_side());
    raw.send(json!({"early": 1})).await;
    let before = std::time::Instant::now();
    assert_eq!(soon(inbox.next()).await, None);
    assert!(before.elapsed() < Duration::from_secs(5));
    assert!(!out.is_open());
}
