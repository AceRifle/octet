//! The hub and the devices together, on 127.0.0.1 with a port the system
//! picks and scratch homes under the temp folder. No internet, no key
//! store.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use octet_core::paths::Paths;
use octet_core::proto::Welcome;
use serde_json::{json, Value};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

use crate::admin::{self, Question, Reply};
use crate::client::{self, Channel, Session, SessionOptions, State};
use crate::files::{self, HubFile, Joined};
use crate::hub::{self, Hub, HubOptions};
use crate::keys::{self, Address, Invite, PrivateKey};
use crate::net;
use crate::wire::{self, Answer, Ask, Down, Kind, Rights, Transport, Up, PROTOCOL};

// ───────────────────────── helpers ─────────────────────────

/// Times short enough for tests, long enough for a busy computer.
fn fast() -> Transport {
    Transport { ping: Duration::from_millis(100), dead: Duration::from_secs(3), ..Transport::default() }
}

fn scratch(name: &str) -> Paths {
    Paths::at(std::env::temp_dir().join(format!("octet-connect-{name}-{}", octet_core::new_id())))
}

/// Wait for something that must happen soon.
async fn soon<T>(what: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(20), what).await.expect("this took too long")
}

async fn until(what: &str, mut holds: impl FnMut() -> bool) {
    for _ in 0..1000 {
        if holds() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("never happened: {what}");
}

struct Server {
    paths: Paths,
    key: PrivateKey,
    options: HubOptions,
    hub: Option<Hub>,
    port: u16,
}

impl Server {
    async fn start(name: &str) -> Server {
        Self::start_with(name, |_| {}).await
    }

    async fn start_with(name: &str, change: impl FnOnce(&mut HubOptions)) -> Server {
        let paths = scratch(name);
        let key = PrivateKey::new();
        let file = HubFile {
            port: 0,
            address: None,
            name: "Home".into(),
            public_key: key.public(),
            tailscale: None,
            own_device: None,
            approval: false,
            public: false,
        };
        files::write_hub(&paths, &file).unwrap();
        let mut options = HubOptions::new(paths.clone(), key.clone());
        options.transport = fast();
        change(&mut options);
        let hub = hub::start(options.clone()).await.unwrap();
        let port = hub.port();
        let server = Server { paths, key, options, hub: Some(hub), port };
        assert_eq!(
            server
                .ask(Question::SetAddress { address: server.address(), tailscale: None, public: None })
                .await
                .unwrap(),
            Reply::Done
        );
        server
    }

    fn address(&self) -> String {
        format!("ws://127.0.0.1:{}", self.port)
    }

    async fn ask(&self, question: Question) -> anyhow::Result<Reply> {
        admin::ask(&self.paths, &question).await
    }

    async fn invite(&self, look: bool) -> Invite {
        let Reply::Pairing { link, .. } = self.ask(Question::Pair { look }).await.unwrap() else { panic!() };
        Invite::parse(&link).unwrap()
    }

    /// A new device, joined with a link of its own.
    async fn device(&self, name: &str, machine: bool, look: bool) -> Member {
        let invite = self.invite(look).await;
        let key = PrivateKey::new();
        let joined = client::join_with(&invite, name, machine, &key, &fast()).await.unwrap();
        Member { joined: joined.record(&invite, machine), key }
    }

    async fn connected(&self) -> Vec<(String, Kind)> {
        let Reply::Status(status) = self.ask(Question::Status).await.unwrap() else { panic!() };
        status.connected.into_iter().map(|c| (c.name, c.kind)).collect()
    }

    async fn stop(&mut self) {
        if let Some(hub) = self.hub.take() {
            hub.stop();
            soon(hub.wait()).await;
        }
    }

    async fn end(mut self) {
        self.stop().await;
        let _ = std::fs::remove_dir_all(self.paths.root());
    }
}

struct Member {
    joined: Joined,
    key: PrivateKey,
}

impl Member {
    fn id(&self) -> &str {
        &self.joined.device
    }

    fn options(&self, kind: Kind) -> SessionOptions {
        let mut options = SessionOptions::new(&self.joined, self.key.clone(), kind);
        options.transport = fast();
        options.waits.first = Duration::from_millis(100);
        options.waits.longest = Duration::from_millis(400);
        options
    }

    async fn session(&self, kind: Kind) -> Session {
        let session = Session::start(self.options(kind)).unwrap();
        soon(session.up()).await.unwrap();
        session
    }
}

async fn state(session: &Session, what: &str, wanted: impl Fn(&State) -> bool) -> State {
    let mut watching = session.state();
    let reached =
        tokio::time::timeout(Duration::from_secs(20), watching.wait_for(|state| wanted(state))).await;
    match reached {
        Ok(Ok(state)) => state.clone(),
        _ => panic!("the session never was {what}; it is {:?}", session.now()),
    }
}

fn stopped(state: &State) -> bool {
    matches!(state, State::Stopped { .. })
}

fn engine_welcome() -> Welcome {
    Welcome { version: "9.9.9".into(), protocol: 7, pid: 42, capabilities: vec!["terminals".into()] }
}

/// A window's channel to a machine, and the machine's end of it.
async fn channel(window: &Session, machine: &mut Session, id: &str) -> (Channel, Channel) {
    let taking = async { machine.incoming().await.unwrap().accept(&engine_welcome()).unwrap() };
    let (opened, there) = soon(async { tokio::join!(window.open(id), taking) }).await;
    (opened.unwrap(), there)
}

/// A WebSocket without our transport under it: it says only what the
/// test says, and never answers a ping. Plain until it is handed keys,
/// then it seals and opens by hand, as the transport does.
pub(crate) struct Raw {
    socket: WebSocketStream<TcpStream>,
    sealer: Option<wire::Sealer>,
    opener: Option<wire::Opener>,
}

impl Raw {
    fn new(socket: WebSocketStream<TcpStream>) -> Self {
        Self { socket, sealer: None, opener: None }
    }

    /// From here on, seal what is sent and open what arrives.
    fn keys(&mut self, (sealer, opener): (wire::Sealer, wire::Opener)) {
        self.sealer = Some(sealer);
        self.opener = Some(opener);
    }

    /// Send one message: sealed once there are keys, plain before.
    async fn send(&mut self, value: Value) {
        let message = match self.sealer.as_mut() {
            Some(sealer) => Message::binary(sealer.seal(value.to_string().as_bytes()).unwrap()),
            None => Message::text(value.to_string()),
        };
        self.socket.send(message).await.unwrap();
    }

    /// Send exactly this WebSocket message (for what the transport would
    /// never send).
    async fn send_as_is(&mut self, message: Message) {
        let _ = self.socket.send(message).await;
    }

    /// The next message as text, pings and pongs included, opened when it
    /// is sealed; `None` when the connection ended (or a sealed message did
    /// not open).
    async fn next_text(&mut self) -> Option<String> {
        loop {
            match soon(self.socket.next()).await {
                Some(Ok(Message::Text(text))) => return Some(text.as_str().to_string()),
                Some(Ok(Message::Binary(bytes))) => {
                    let opened = self.opener.as_mut()?.open(&bytes)?;
                    return Some(String::from_utf8(opened).unwrap());
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return None,
                Some(Ok(_)) => {}
            }
        }
    }

    /// The next message that is not a ping or a pong; `None` when the
    /// connection ended.
    async fn next(&mut self) -> Option<Value> {
        loop {
            let value: Value = serde_json::from_str(&self.next_text().await?).unwrap();
            if value.get("ping").is_none() && value.get("pong").is_none() {
                return Some(value);
            }
        }
    }
}

async fn raw(port: u16) -> Raw {
    let stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    Raw::new(tokio_tungstenite::client_async(format!("ws://127.0.0.1:{port}/"), stream).await.unwrap().0)
}

async fn raw_send(socket: &mut Raw, value: Value) {
    socket.send(value).await;
}

/// The next message that is not a ping; `None` when the connection ended.
async fn raw_next(socket: &mut Raw) -> Option<Value> {
    socket.next().await
}

/// The device's half of a greeting, by hand on a raw socket: `hello` with
/// whatever is in `more`, the hub's challenge checked, and a sealed
/// `proof`. Afterwards the socket seals and opens.
async fn hello_by_hand(
    socket: &mut Raw,
    kind: Kind,
    device: &str,
    more: Value,
    key: &PrivateKey,
    hub_key: &str,
) {
    let nonce = keys::nonce();
    let fresh = keys::Fresh::new();
    let seal = fresh.public().to_string();
    let mut hello = json!({"kind": kind.as_str(), "device": device, "version": "1.0.0", "protocol": PROTOCOL,
        "nonce": nonce, "seal": seal});
    for (name, value) in more.as_object().cloned().unwrap_or_default() {
        hello[name] = value;
    }
    socket.send(json!({ "hello": hello })).await;
    let challenge = socket.next().await.expect("a challenge");
    let text = |name: &str| challenge["challenge"][name].as_str().unwrap().to_string();
    let (hub_nonce, hub_seal) = (text("nonce"), text("seal"));
    let signed = keys::hub_text(&nonce, &hub_nonce, &seal, &hub_seal);
    assert!(keys::verify(hub_key, &signed, &text("signature")), "the hub proves itself");
    let salt = keys::seal_salt_text(hub_key, &nonce, &hub_nonce, &seal, &hub_seal);
    socket.keys(fresh.agree(&hub_seal, &salt).unwrap().device_side());
    let proof = keys::device_text(&hub_nonce, &nonce, kind, device, &seal, &hub_seal);
    socket.send(json!({"proof": {"signature": key.sign(&proof)}})).await;
}

/// The hub's half of a greeting, by hand on a raw socket: the device's
/// first message (`hello` or `knock`) is read and answered with a signed
/// challenge; afterwards the socket seals and opens. The first message.
async fn challenge_by_hand(socket: &mut Raw, key: &PrivateKey) -> Value {
    let first = socket.next().await.expect("a hello");
    let said = first.get("hello").or_else(|| first.get("knock")).expect("a hello or a knock");
    let nonce = said["nonce"].as_str().unwrap().to_string();
    let seal = said["seal"].as_str().unwrap().to_string();
    let fresh = keys::Fresh::new();
    let hub_nonce = keys::nonce();
    let hub_seal = fresh.public().to_string();
    let signature = key.sign(&keys::hub_text(&nonce, &hub_nonce, &seal, &hub_seal));
    socket.send(json!({"challenge": {"nonce": hub_nonce, "seal": hub_seal, "signature": signature}})).await;
    let salt = keys::seal_salt_text(&key.public(), &nonce, &hub_nonce, &seal, &hub_seal);
    socket.keys(fresh.agree(&seal, &salt).unwrap().hub_side());
    first
}

/// Arrive by hand with our own transport: the connection, and what the
/// hub said after the proof.
async fn by_hand(
    port: u16,
    kind: Kind,
    device: &str,
    protocol: u32,
    key: &PrivateKey,
    hub_key: &str,
) -> (wire::Outbox, wire::Inbox, Down) {
    let address = Address::parse(&format!("ws://127.0.0.1:{port}")).unwrap();
    let (out, mut inbox) = net::dial(&address, &fast(), Duration::from_secs(5)).await.unwrap();
    let nonce = keys::nonce();
    let fresh = keys::Fresh::new();
    let seal = fresh.public().to_string();
    out.send(&Up::Hello {
        kind,
        device: device.to_string(),
        version: "1.0.0".into(),
        protocol,
        capabilities: vec![],
        nonce: nonce.clone(),
        mirror_only: false,
        seal: seal.clone(),
        alerts: false,
        quiet: false,
    });
    let Some(Down::Challenge { nonce: hub_nonce, seal: hub_seal, signature }) =
        soon(inbox.next_known::<Down>()).await
    else {
        panic!("no challenge")
    };
    let signed = keys::hub_text(&nonce, &hub_nonce, &seal, &hub_seal);
    assert!(keys::verify(hub_key, &signed, &signature), "the hub proves itself");
    let salt = keys::seal_salt_text(hub_key, &nonce, &hub_nonce, &seal, &hub_seal);
    let (sealer, opener) = fresh.agree(&hub_seal, &salt).unwrap().device_side();
    out.seal(sealer);
    inbox.seal(opener);
    let proof = keys::device_text(&hub_nonce, &nonce, kind, device, &seal, &hub_seal);
    out.send(&Up::Proof { signature: key.sign(&proof) });
    let answer = soon(inbox.next_known::<Down>()).await.expect("an answer");
    (out, inbox, answer)
}

/// Arrive by hand: what the hub says after the proof.
async fn arrive_by_hand(port: u16, device: &str, protocol: u32, key: &PrivateKey, hub_key: &str) -> Down {
    by_hand(port, Kind::Window, device, protocol, key, hub_key).await.2
}

fn refusal(down: Down) -> String {
    match down {
        Down::Refused { channel: None, why } => why,
        other => panic!("not a refusal: {other:?}"),
    }
}

// ───────────────────────── 1, 2: joining ─────────────────────────

#[tokio::test]
async fn joining_with_a_link_works_once() {
    let server = Server::start_with("join", |options| options.code_life = Duration::from_millis(1500)).await;
    let invite = server.invite(false).await;
    assert_eq!(invite.address, server.address());
    assert_eq!(invite.hub_key, server.key.public());

    let key = PrivateKey::new();
    let joined = client::join_with(&invite, "Leo's PC", true, &key, &fast()).await.unwrap();
    assert_eq!(
        (joined.name.as_str(), joined.rights, joined.hub_name.as_str()),
        ("Leo's PC", Rights::Everything, "Home")
    );
    let devices = files::read_devices(&server.paths).unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].id, joined.device);
    assert!(devices[0].id.starts_with("d_") && devices[0].id.len() == 14);
    assert_eq!(devices[0].public_key, key.public());
    assert!(devices[0].machine);
    assert_eq!(devices[0].rights, Rights::Everything);

    // The same link again, a made-up code and a link that is too old: one
    // and the same sentence, which does not say how close it was.
    let again = client::join_with(&invite, "Second", false, &PrivateKey::new(), &fast()).await.unwrap_err();
    assert_eq!(again.to_string(), hub::BAD_CODE);
    let made_up = Invite { code: keys::pairing_code(), ..invite.clone() };
    let invented =
        client::join_with(&made_up, "Third", false, &PrivateKey::new(), &fast()).await.unwrap_err();
    assert_eq!(invented.to_string(), hub::BAD_CODE);
    let old = server.invite(false).await;
    tokio::time::sleep(Duration::from_millis(1800)).await;
    let late = client::join_with(&old, "Fourth", false, &PrivateKey::new(), &fast()).await.unwrap_err();
    assert_eq!(late.to_string(), hub::BAD_CODE);
    assert_eq!(files::read_devices(&server.paths).unwrap().len(), 1);

    // A second device of the same name gets a number; a look link gives look.
    let second = server.device("LEO'S pc", false, true).await;
    assert_eq!(second.joined.name, "LEO'S pc 2");
    let devices = files::read_devices(&server.paths).unwrap();
    assert_eq!(devices[1].rights, Rights::Look);
    assert!(!devices[1].machine);

    // A device that cannot show the key it sends is its own is not let in,
    // and the code is still good afterwards.
    let invite = server.invite(false).await;
    let address = Address::parse(&invite.address).unwrap();
    let (out, mut inbox) = net::dial(&address, &fast(), Duration::from_secs(5)).await.unwrap();
    let nonce = keys::nonce();
    let fresh = keys::Fresh::new();
    let seal = fresh.public().to_string();
    out.send(&Up::Knock { nonce: nonce.clone(), seal: seal.clone() });
    let Some(Down::Challenge { nonce: hub_nonce, seal: hub_seal, .. }) =
        soon(inbox.next_known::<Down>()).await
    else {
        panic!()
    };
    let salt = keys::seal_salt_text(&invite.hub_key, &nonce, &hub_nonce, &seal, &hub_seal);
    let (sealer, opener) = fresh.agree(&hub_seal, &salt).unwrap().device_side();
    out.seal(sealer);
    inbox.seal(opener);
    let stolen = PrivateKey::new().public();
    out.send(&Up::Join {
        code: invite.code.clone(),
        name: "Thief".into(),
        public_key: stolen.clone(),
        machine: false,
        version: "1.0.0".into(),
        protocol: PROTOCOL,
        signature: PrivateKey::new().sign(&keys::join_text(&hub_nonce, &nonce, &stolen, &seal, &hub_seal)),
    });
    assert_eq!(refusal(soon(inbox.next_known::<Down>()).await.unwrap()), hub::BAD_JOIN);
    client::join_with(&invite, "Honest", false, &PrivateKey::new(), &fast()).await.unwrap();
    server.end().await;
}

#[tokio::test]
async fn a_hub_that_is_not_yours_is_never_sent_the_code() {
    let server = Server::start("notyours").await;
    let invite = server.invite(false).await;
    // The link names another hub's key: this hub cannot prove it holds it.
    let wrong = Invite { hub_key: PrivateKey::new().public(), ..invite.clone() };
    let refused = client::join_with(&wrong, "PC", true, &PrivateKey::new(), &fast()).await.unwrap_err();
    assert_eq!(refused.to_string(), "The address answered, but it is not your Connect.");
    assert_eq!(files::read_devices(&server.paths).unwrap(), vec![]);
    // The hub never saw the code: it was not used up, and an honest join works.
    client::join_with(&invite, "PC", true, &PrivateKey::new(), &fast()).await.unwrap();
    assert_eq!(files::read_devices(&server.paths).unwrap().len(), 1);

    // The same for a device that is already in: it does not send its proof.
    let member = server.device("Laptop", false, false).await;
    let mut options = member.options(Kind::Window);
    options.hub_key = PrivateKey::new().public();
    let session = Session::start(options).unwrap();
    let down = state(&session, "down", |state| matches!(state, State::Down { .. })).await;
    let State::Down { why, .. } = down else { panic!() };
    assert_eq!(why, client::NOT_YOUR_CONNECT);
    assert_eq!(server.connected().await, vec![]);
    server.end().await;
}

// ───────────────────────── 3: arriving ─────────────────────────

#[tokio::test]
async fn who_may_not_arrive_is_told_why() {
    let server = Server::start("arrive").await;
    let member = server.device("PC", false, false).await;
    let hub_key = server.key.public();
    let port = server.port;

    let unknown = arrive_by_hand(port, "d_nobodyknowsme", PROTOCOL, &member.key, &hub_key).await;
    assert_eq!(refusal(unknown), hub::UNKNOWN_DEVICE);
    let wrong = arrive_by_hand(port, member.id(), PROTOCOL, &PrivateKey::new(), &hub_key).await;
    assert_eq!(refusal(wrong), hub::WRONG_KEY);
    let newer = arrive_by_hand(port, member.id(), PROTOCOL + 1, &member.key, &hub_key).await;
    assert_eq!(refusal(newer), hub::TOO_NEW);
    let older = arrive_by_hand(port, member.id(), 0, &member.key, &hub_key).await;
    assert_eq!(refusal(older), hub::TOO_OLD);
    // A device that joined as a window cannot come as a machine.
    let as_machine = Session::start(member.options(Kind::Machine)).unwrap();
    assert_eq!(
        state(&as_machine, "stopped", stopped).await,
        State::Stopped { why: hub::NOT_A_MACHINE.into() }
    );
    // And the right one comes in.
    let right = arrive_by_hand(port, member.id(), PROTOCOL, &member.key, &hub_key).await;
    let Down::Welcome { you, hub_version, .. } = right else { panic!("{right:?}") };
    assert_eq!((you.device.as_str(), you.name.as_str(), you.rights), (member.id(), "PC", Rights::Everything));
    assert_eq!(hub_version, octet_core::version());

    // A session whose versions cannot talk stops trying, and says why.
    let mut options = member.options(Kind::Window);
    options.protocol = 0;
    let old = Session::start(options).unwrap();
    assert_eq!(state(&old, "stopped", stopped).await, State::Stopped { why: hub::TOO_OLD.into() });
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(stopped(&old.now()), "it stays stopped");
    assert_eq!(old.open("d_x").await.err().unwrap().to_string(), hub::TOO_OLD);

    // A session whose device is removed while it is up stops; one that
    // starts afterwards stops too.
    let session = member.session(Kind::Window).await;
    assert_eq!(server.ask(Question::Remove { device: member.id().into() }).await.unwrap(), Reply::Done);
    assert_eq!(state(&session, "stopped", stopped).await, State::Stopped { why: client::REMOVED.into() });
    let later = Session::start(member.options(Kind::Window)).unwrap();
    assert_eq!(state(&later, "stopped", stopped).await, State::Stopped { why: hub::UNKNOWN_DEVICE.into() });
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(stopped(&later.now()));
    assert_eq!(server.connected().await, vec![]);
    server.end().await;
}

// ───────────────────────── 4: a window reaches a machine ─────────────────────────

#[tokio::test]
async fn a_window_reaches_a_machine() {
    let server = Server::start("reach").await;
    let home = server.device("Server", true, false).await;
    let pc = server.device("PC", true, false).await;
    let mut machine = home.session(Kind::Machine).await;
    let window = pc.session(Kind::Window).await;

    // `opened` carries the engine's welcome; the machine learns who asks.
    let taking = async {
        let asked = machine.incoming().await.unwrap();
        assert_eq!(
            (asked.device.as_str(), asked.name.as_str(), asked.rights),
            (pc.id(), "PC", Rights::Everything)
        );
        asked.accept(&engine_welcome()).unwrap()
    };
    let (opened, mut there) = soon(async { tokio::join!(window.open(home.id()), taking) }).await;
    let mut here = opened.unwrap();
    assert_eq!(here.welcome.version, "9.9.9");
    assert_eq!((here.welcome.protocol, here.welcome.pid), (7, 42));
    assert_eq!(here.welcome.capabilities, ["terminals"]);

    // Frames both ways, in order, untouched.
    for n in 0..200 {
        here.send(&json!({"id": n, "request": {"ping": {}}})).unwrap();
        there.send_text(&format!(r#"{{"event":  {{"n":{n}}}}}"#)).unwrap();
    }
    for n in 0..200 {
        let got: Value = serde_json::from_str(&soon(there.next()).await.unwrap()).unwrap();
        assert_eq!(got, json!({"id": n, "request": {"ping": {}}}));
        assert_eq!(soon(here.next()).await.unwrap(), format!(r#"{{"event":  {{"n":{n}}}}}"#));
    }
    assert!(there.send_text("not json").is_err());

    // One frame of 3 MiB arrives whole, each way, and what follows it too.
    let big = "é".repeat(3 * 1024 * 1024 / 2);
    here.send(&json!({"big": big})).unwrap();
    here.send(&json!({"after": 1})).unwrap();
    let got: Value = serde_json::from_str(&soon(there.next()).await.unwrap()).unwrap();
    assert!(got["big"].as_str().unwrap() == big);
    assert_eq!(soon(there.next()).await.unwrap(), r#"{"after":1}"#);
    there.sender().send(&json!({"big": big})).unwrap();
    let got: Value = serde_json::from_str(&soon(here.next()).await.unwrap()).unwrap();
    assert!(got["big"].as_str().unwrap() == big);

    // Closing on the window's side closes the machine's.
    drop(here);
    assert_eq!(soon(there.next()).await, None);
    assert!(there.why().is_some());
    assert!(there.send(&json!({})).is_err());
    // Closing on the machine's side closes the window's.
    let (mut here, there) = channel(&window, &mut machine, home.id()).await;
    there.close();
    assert_eq!(soon(here.next()).await, None);
    assert!(here.why().is_some());

    // A machine may refuse, with a sentence.
    let refusing = async { machine.incoming().await.unwrap().refuse("Connect may only keep a copy here.") };
    let (opened, ()) = soon(async { tokio::join!(window.open(home.id()), refusing) }).await;
    assert_eq!(opened.err().unwrap().to_string(), "Connect may only keep a copy here.");

    // To oneself, to something unknown, to a device that is no machine.
    assert_eq!(window.open(pc.id()).await.err().unwrap().to_string(), "That is this computer.");
    assert_eq!(window.open("d_nothing").await.err().unwrap().to_string(), hub::NOT_PART);
    let phone = server.device("Phone", false, false).await;
    assert_eq!(window.open(phone.id()).await.err().unwrap().to_string(), hub::NOT_PART);

    // Two channels at once do not mix.
    let (mut one, mut one_there) = channel(&window, &mut machine, home.id()).await;
    let (mut two, mut two_there) = channel(&window, &mut machine, home.id()).await;
    one.send(&json!("one")).unwrap();
    two.send(&json!("two")).unwrap();
    two_there.send(&json!("back two")).unwrap();
    one_there.send(&json!("back one")).unwrap();
    assert_eq!(soon(one_there.next()).await.unwrap(), r#""one""#);
    assert_eq!(soon(two_there.next()).await.unwrap(), r#""two""#);
    assert_eq!(soon(one.next()).await.unwrap(), r#""back one""#);
    assert_eq!(soon(two.next()).await.unwrap(), r#""back two""#);

    // The machine leaves: the window's channels close, saying so.
    drop(machine);
    assert_eq!(soon(one.next()).await, None);
    assert_eq!(one.why(), Some("Server went away."));
    assert_eq!(soon(two.next()).await, None);
    // And it cannot be reached while it is away.
    until(
        "the machine is gone",
        || matches!(window.now(), State::Up { machines, .. } if machines.iter().all(|m| !m.online)),
    )
    .await;
    assert_eq!(window.open(home.id()).await.err().unwrap().to_string(), "Server is not connected right now.");

    // The window leaves: the machine's end closes.
    let mut machine = home.session(Kind::Machine).await;
    let (here, mut there) = channel(&window, &mut machine, home.id()).await;
    drop(window);
    assert_eq!(soon(there.next()).await, None);
    assert_eq!(there.why(), Some("PC went away."));
    drop(here);
    server.end().await;
}

#[tokio::test]
async fn a_machine_that_does_not_answer_and_one_that_comes_twice() {
    let server = Server::start_with("late", |options| options.open_wait = Duration::from_millis(500)).await;
    let home = server.device("Server", true, false).await;
    let pc = server.device("PC", false, false).await;
    let mut machine = home.session(Kind::Machine).await;
    let window = pc.session(Kind::Window).await;

    // Nobody answers the open: refused after the wait.
    let (opened, asked) = soon(async { tokio::join!(window.open(home.id()), machine.incoming()) }).await;
    assert_eq!(opened.err().unwrap().to_string(), "Server did not answer.");
    // Taking it afterwards gives a channel that is already closed.
    let mut late = asked.unwrap().accept(&engine_welcome()).unwrap();
    assert_eq!(soon(late.next()).await, None);

    // A second machine connection of the same device takes the place of
    // the first, whose channels close.
    let (mut here, _there) = channel(&window, &mut machine, home.id()).await;
    let mut second = home.session(Kind::Machine).await;
    assert_eq!(soon(here.next()).await, None);
    assert_eq!(here.why(), Some("Server connected again."));
    assert_eq!(
        server.connected().await,
        vec![("PC".to_string(), Kind::Window), ("Server".to_string(), Kind::Machine)]
    );
    let (here, mut there) = channel(&window, &mut second, home.id()).await;
    here.send(&json!(1)).unwrap();
    assert_eq!(soon(there.next()).await.unwrap(), "1");
    // (The first one's own session is not stopped for good: it comes
    // back, and then takes the place of the second. Nothing is made to
    // run two links for one computer.)
    drop(machine);
    server.end().await;
}

// ───────────────────────── 5: the list of machines ─────────────────────────

#[tokio::test]
async fn everyone_is_told_when_the_machines_change() {
    let server = Server::start("machines").await;
    let home = server.device("Server", true, false).await;
    let pc = server.device("PC", false, false).await;
    let window = pc.session(Kind::Window).await;
    let other = pc.session(Kind::Window).await;
    let seen = |session: &Session| -> Vec<(String, bool)> {
        match session.now() {
            State::Up { machines, .. } => machines.into_iter().map(|m| (m.name, m.online)).collect(),
            _ => vec![],
        }
    };
    let both = |wanted: Vec<(&str, bool)>| {
        let wanted: Vec<(String, bool)> =
            wanted.into_iter().map(|(name, on)| (name.to_string(), on)).collect();
        let (window, other) = (&window, &other);
        async move {
            until(&format!("{wanted:?}"), || seen(window) == wanted && seen(other) == wanted).await;
        }
    };
    // The welcome has the list: the machine is known, and off.
    both(vec![("Server", false)]).await;

    // It arrives.
    let mut options = home.options(Kind::Machine);
    options.version = "1.2.3".into();
    options.capabilities = vec!["terminals".into(), "voice".into()];
    let machine = Session::start(options).unwrap();
    both(vec![("Server", true)]).await;
    let State::Up { machines, you, .. } = window.now() else { panic!() };
    assert_eq!((machines[0].id.as_str(), machines[0].version.as_str()), (home.id(), "1.2.3"));
    assert_eq!(machines[0].capabilities, ["terminals", "voice"]);
    assert_eq!(you.name, "PC");
    // The machine itself is told as well (it arrived knowing).
    let State::Up { machines, .. } = state(&machine, "up", |s| matches!(s, State::Up { .. })).await else {
        panic!()
    };
    assert_eq!(machines.len(), 1);

    // Another machine joins.
    let laptop = server.device("Laptop", true, false).await;
    both(vec![("Server", true), ("Laptop", false)]).await;
    // One is added on the server itself.
    let own = PrivateKey::new();
    let Reply::Added { device } =
        server.ask(Question::AddMachine { name: "Home".into(), public_key: own.public() }).await.unwrap()
    else {
        panic!()
    };
    both(vec![("Server", true), ("Laptop", false), ("Home", false)]).await;
    // It leaves.
    drop(machine);
    both(vec![("Server", false), ("Laptop", false), ("Home", false)]).await;
    let State::Up { machines, .. } = window.now() else { panic!() };
    assert!(machines[0].last_seen.is_some(), "when it was last seen is known");
    assert_eq!(machines[0].version, "1.2.3", "and what it was");
    // One is removed.
    server.ask(Question::Remove { device: laptop.id().into() }).await.unwrap();
    both(vec![("Server", false), ("Home", false)]).await;
    // The server's own computer stays.
    assert!(server.ask(Question::Remove { device }).await.is_err());
    both(vec![("Server", false), ("Home", false)]).await;
    server.end().await;
}

// ───────────────────────── 6: removing a device ─────────────────────────

#[tokio::test]
async fn a_removed_device_is_cut_off_at_once() {
    let server = Server::start("remove").await;
    let home = server.device("Server", true, false).await;
    let pc = server.device("PC", true, false).await;
    let mut machine = home.session(Kind::Machine).await;
    let window = pc.session(Kind::Window).await;
    let link = pc.session(Kind::Machine).await;
    let (mut here, mut there) = channel(&window, &mut machine, home.id()).await;
    assert_eq!(server.connected().await.len(), 3);

    let before = std::time::Instant::now();
    assert_eq!(server.ask(Question::Remove { device: "pc".into() }).await.unwrap(), Reply::Done);
    // Both its connections end, and its channels close on the other side.
    assert_eq!(state(&window, "stopped", stopped).await, State::Stopped { why: client::REMOVED.into() });
    assert_eq!(state(&link, "stopped", stopped).await, State::Stopped { why: client::REMOVED.into() });
    assert_eq!(soon(there.next()).await, None);
    assert_eq!(there.why(), Some("PC was removed from Connect."));
    assert_eq!(soon(here.next()).await, None);
    assert!(before.elapsed() < Duration::from_secs(2), "within two seconds: {:?}", before.elapsed());
    assert_eq!(server.connected().await, vec![("Server".to_string(), Kind::Machine)]);

    // It is gone from the file, and cannot arrive again.
    let devices = files::read_devices(&server.paths).unwrap();
    assert_eq!(devices.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Server"]);
    let again = arrive_by_hand(server.port, pc.id(), PROTOCOL, &pc.key, &server.key.public()).await;
    assert_eq!(refusal(again), hub::UNKNOWN_DEVICE);
    assert_eq!(
        server.ask(Question::Remove { device: "PC".into() }).await.unwrap_err().to_string(),
        "No device here is called PC."
    );
    // The one that stayed is as it was.
    assert!(matches!(machine.now(), State::Up { .. }));
    server.end().await;
}

// ───────────────────────── 7: what a device may ask ─────────────────────────

#[tokio::test]
async fn only_a_device_that_may_do_everything_manages_devices() {
    let server = Server::start("ask").await;
    let pc = server.device("PC", true, false).await;
    let guest = server.device("Guest", false, true).await;
    let window = pc.session(Kind::Window).await;
    let looking = guest.session(Kind::Window).await;
    let State::Up { you, .. } = looking.now() else { panic!() };
    assert_eq!(you.rights, Rights::Look);

    for what in [Ask::Devices, Ask::RemoveDevice { device: "PC".into() }, Ask::Pair { look: false }] {
        let refused = soon(looking.ask(what.clone())).await.unwrap_err();
        assert_eq!(refused.to_string(), hub::LOOK_ONLY, "{what:?}");
    }
    assert_eq!(files::read_devices(&server.paths).unwrap().len(), 2);

    let Answer::Devices(devices) = soon(window.ask(Ask::Devices)).await.unwrap() else { panic!() };
    let listed: Vec<_> = devices.iter().map(|d| (d.name.as_str(), d.machine, d.rights, d.online)).collect();
    assert_eq!(listed, [("PC", true, Rights::Everything, true), ("Guest", false, Rights::Look, true)]);
    assert!(devices[0].last_seen.is_some());

    // A link from `pair` can be joined with.
    let Answer::Pairing { link, expires } = soon(window.ask(Ask::Pair { look: true })).await.unwrap() else {
        panic!()
    };
    assert!(expires > chrono::Utc::now());
    let invite = Invite::parse(&link).unwrap();
    let joined = client::join_with(&invite, "Phone", false, &PrivateKey::new(), &fast()).await.unwrap();
    assert_eq!(joined.rights, Rights::Look);

    // Removing: the other device is cut off.
    assert_eq!(soon(window.ask(Ask::RemoveDevice { device: "guest".into() })).await.unwrap(), Answer::Done);
    assert_eq!(state(&looking, "stopped", stopped).await, State::Stopped { why: client::REMOVED.into() });
    let refused = soon(window.ask(Ask::RemoveDevice { device: "Nobody".into() })).await.unwrap_err();
    assert_eq!(refused.to_string(), "No device here is called Nobody.");
    let names: Vec<String> =
        files::read_devices(&server.paths).unwrap().into_iter().map(|d| d.name).collect();
    assert_eq!(names, ["PC", "Phone"]);
    server.end().await;
}

/// Keep a version of the phone app under `connect/app/`, as the keeper does.
fn keep_app(paths: &Paths, version: &str, bytes: &[u8]) -> crate::app::AppRecord {
    use sha2::{Digest, Sha256};
    std::fs::create_dir_all(crate::app::dir(paths)).unwrap();
    std::fs::write(crate::app::file(paths, version), bytes).unwrap();
    let record = crate::app::AppRecord {
        version: version.into(),
        size: bytes.len() as u64,
        sha256: crate::app::hex(&Sha256::digest(bytes)),
        signature: "signed".into(),
    };
    std::fs::write(crate::app::record_file(paths, version), serde_json::to_vec(&record).unwrap()).unwrap();
    record
}

#[tokio::test]
async fn the_phone_app_is_handed_to_every_device_in_pieces() {
    use base64::Engine;
    let server = Server::start("app").await;
    let phone = server.device("Phone", false, true).await;
    let looking = phone.session(Kind::Window).await;
    let State::Up { you, .. } = looking.now() else { panic!() };
    assert_eq!(you.rights, Rights::Look, "a phone that may only look");
    assert!(looking.hub_capabilities().unwrap().iter().any(|name| name == wire::APP), "said in the welcome");

    // Nothing kept yet.
    assert_eq!(soon(looking.ask(Ask::App)).await.unwrap(), Answer::App(None));

    let bytes: Vec<u8> = (0..(crate::app::PIECE * 3 + 17)).map(|n| (n * 7 % 251) as u8).collect();
    let record = keep_app(&server.paths, "1.5.0", &bytes);
    assert_eq!(soon(looking.ask(Ask::App)).await.unwrap(), Answer::App(Some(record.clone())));

    let mut whole = Vec::new();
    let mut pieces = 0;
    loop {
        let what = Ask::AppPiece { version: "1.5.0".into(), offset: whole.len() as u64 };
        let Answer::AppPiece { data, last } = soon(looking.ask(what)).await.unwrap() else { panic!() };
        whole.extend(base64::engine::general_purpose::STANDARD.decode(data).unwrap());
        pieces += 1;
        if last {
            break;
        }
    }
    assert_eq!(whole, bytes, "the pieces add up to the file");
    assert_eq!(pieces, 4);

    // Another version, or an offset past the end: a sentence.
    let wrong = Ask::AppPiece { version: "1.4.0".into(), offset: 0 };
    assert_eq!(soon(looking.ask(wrong)).await.unwrap_err().to_string(), crate::app::NOT_KEPT);
    let past = Ask::AppPiece { version: "1.5.0".into(), offset: record.size };
    assert_eq!(soon(looking.ask(past)).await.unwrap_err().to_string(), crate::app::NO_SUCH_PIECE);

    // A newer one replaces it; the old version is not handed out any more.
    let newer = keep_app(&server.paths, "1.6.0", b"newer");
    let _ = std::fs::remove_file(crate::app::file(&server.paths, "1.5.0"));
    assert_eq!(soon(looking.ask(Ask::App)).await.unwrap(), Answer::App(Some(newer)));
    let old = Ask::AppPiece { version: "1.5.0".into(), offset: 0 };
    assert_eq!(soon(looking.ask(old)).await.unwrap_err().to_string(), crate::app::NOT_KEPT);
    drop(looking);
    server.end().await;

    // A Connect from before it says nothing in its welcome (and a window
    // then asks nothing); asked anyway, it says it keeps none.
    let older = Server::start_with("app-older", |options| options.app = false).await;
    let phone = older.device("Phone", false, true).await;
    let looking = phone.session(Kind::Window).await;
    assert!(!looking.hub_capabilities().unwrap().iter().any(|name| name == wire::APP));
    keep_app(&older.paths, "1.5.0", b"kept");
    assert_eq!(soon(looking.ask(Ask::App)).await.unwrap_err().to_string(), hub::NO_APP);
    drop(looking);
    older.end().await;
}

// ───────────────────────── 8: connections that die, and coming back ─────────────────────────

#[tokio::test]
async fn the_hub_drops_a_connection_that_stops_answering() {
    let server = Server::start_with("silent", |options| {
        options.transport.ping = Duration::from_millis(50);
        options.transport.dead = Duration::from_millis(600);
    })
    .await;
    let home = server.device("Server", true, false).await;
    let pc = server.device("PC", false, false).await;
    let window = pc.session(Kind::Window).await;

    // A machine arrives by hand and then says nothing more, not even pong.
    let mut silent = raw(server.port).await;
    hello_by_hand(&mut silent, Kind::Machine, home.id(), json!({}), &home.key, &server.key.public()).await;
    assert!(raw_next(&mut silent).await.unwrap().get("welcome").is_some());
    let online =
        |session: &Session| matches!(session.now(), State::Up { machines, .. } if machines[0].online);
    until("the machine is on", || online(&window)).await;

    // The hub notices by itself, and tells the others.
    let before = std::time::Instant::now();
    until("the machine is off", || !online(&window)).await;
    assert!(before.elapsed() < Duration::from_secs(5), "{:?}", before.elapsed());
    assert_eq!(server.connected().await, vec![("PC".to_string(), Kind::Window)]);
    drop(silent);
    server.end().await;
}

/// Something that greets like the hub with `key` and then never says or
/// reads anything again. Gives the number of connections it has taken.
async fn silent_hub(key: PrivateKey) -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let taken = Arc::new(AtomicUsize::new(0));
    let count = taken.clone();
    tokio::spawn(async move {
        let mut kept = Vec::new();
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = Raw::new(tokio_tungstenite::accept_async(stream).await.unwrap());
            let hello = challenge_by_hand(&mut socket, &key).await;
            let device = hello["hello"]["device"].as_str().unwrap();
            let proof = socket.next().await.unwrap();
            assert!(proof.get("proof").is_some(), "{proof}");
            let welcome = json!({"welcome": {"hub_version": "1.0.0", "machines": [],
                "you": {"device": device, "name": "PC", "rights": "everything"}}});
            socket.send(welcome).await;
            count.fetch_add(1, Ordering::SeqCst);
            kept.push(socket);
        }
    });
    (port, taken)
}

#[tokio::test]
async fn a_session_comes_back_from_a_connection_that_died() {
    let hub_key = PrivateKey::new();
    let (port, taken) = silent_hub(hub_key.clone()).await;
    let joined = Joined {
        address: format!("ws://127.0.0.1:{port}"),
        hub_key: hub_key.public(),
        device: "d_abcdefghijkl".into(),
        name: "PC".into(),
        machine: false,
    };
    let mut options = SessionOptions::new(&joined, PrivateKey::new(), Kind::Window);
    options.transport = Transport {
        ping: Duration::from_millis(50),
        dead: Duration::from_millis(600),
        ..Transport::default()
    };
    options.waits.first = Duration::from_millis(100);
    let session = Session::start(options.clone()).unwrap();
    soon(session.up()).await.unwrap();
    assert_eq!(taken.load(Ordering::SeqCst), 1);

    // Nothing is heard: after the dead time the session says so, and then
    // comes back by itself.
    let down = state(&session, "down", |state| matches!(state, State::Down { .. })).await;
    let State::Down { why, retry_at } = down else { panic!() };
    assert_eq!(why, client::LOST);
    assert!(retry_at <= chrono::Utc::now() + chrono::Duration::seconds(1));
    state(&session, "up again", |state| matches!(state, State::Up { .. })).await;
    assert!(taken.load(Ordering::SeqCst) >= 2);
    drop(session);

    // A probe finds a dead connection long before the dead time does.
    options.transport.dead = Duration::from_secs(30);
    options.probe_wait = Duration::from_millis(300);
    let before = taken.load(Ordering::SeqCst);
    let session = Session::start(options).unwrap();
    soon(session.up()).await.unwrap();
    assert_eq!(taken.load(Ordering::SeqCst), before + 1);
    let asked = std::time::Instant::now();
    session.probe();
    until("it connected anew", || taken.load(Ordering::SeqCst) == before + 2).await;
    assert!(asked.elapsed() < Duration::from_secs(5), "{:?}", asked.elapsed());
}

#[tokio::test]
async fn a_probe_leaves_a_living_connection_alone() {
    let server = Server::start("probe").await;
    let home = server.device("Server", true, false).await;
    let pc = server.device("PC", false, false).await;
    let mut machine = home.session(Kind::Machine).await;
    let mut options = pc.options(Kind::Window);
    options.probe_wait = Duration::from_millis(400);
    let window = Session::start(options).unwrap();
    soon(window.up()).await.unwrap();
    let (here, mut there) = channel(&window, &mut machine, home.id()).await;
    window.probe();
    window.probe();
    tokio::time::sleep(Duration::from_millis(900)).await;
    // The same connection: the channel on it still works.
    assert!(matches!(window.now(), State::Up { .. }));
    here.send(&json!("still here")).unwrap();
    assert_eq!(soon(there.next()).await.unwrap(), r#""still here""#);
    server.end().await;
}

#[tokio::test]
async fn sessions_come_back_when_the_hub_was_stopped_and_started() {
    let mut server = Server::start("restart").await;
    let home = server.device("Server", true, false).await;
    let pc = server.device("PC", false, false).await;
    let mut machine = home.session(Kind::Machine).await;
    let window = pc.session(Kind::Window).await;
    let (mut here, mut there) = channel(&window, &mut machine, home.id()).await;

    server.stop().await;
    // Channels are closed with a reason; the sessions say they are down.
    assert_eq!(soon(here.next()).await, None);
    assert_eq!(here.why(), Some(client::LOST));
    assert_eq!(soon(there.next()).await, None);
    assert!(here.send(&json!(1)).is_err());
    state(&window, "down", |state| matches!(state, State::Down { .. })).await;
    assert_eq!(window.open(home.id()).await.err().unwrap().to_string(), client::NOT_CONNECTED);
    assert_eq!(
        admin::ask(&server.paths, &Question::Status).await.unwrap_err().to_string(),
        "Connect is not running on this computer."
    );

    // The same hub again, on the same port.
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
    assert_eq!(hub.port(), server.port);
    server.hub = Some(hub);
    state(&window, "up again", |state| matches!(state, State::Up { .. })).await;
    state(&machine, "up again", |state| matches!(state, State::Up { .. })).await;
    until("the machine is on", || matches!(window.now(), State::Up { machines, .. } if machines[0].online))
        .await;
    let (here, mut there) = channel(&window, &mut machine, home.id()).await;
    here.send(&json!("again")).unwrap();
    assert_eq!(soon(there.next()).await.unwrap(), r#""again""#);
    server.end().await;
}

// ───────────────────────── 10: what is on disk ─────────────────────────

fn every_file(dir: &std::path::Path, into: &mut Vec<(String, Vec<u8>)>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            every_file(&path, into);
        } else if path.is_file() {
            into.push((path.display().to_string(), std::fs::read(&path).unwrap()));
        }
    }
}

#[tokio::test]
async fn nothing_secret_is_written_under_the_hubs_home() {
    let server = Server::start_with("disk", |options| options.seen_every = Duration::from_millis(100)).await;
    let used = server.invite(false).await;
    let unused = server.invite(true).await;
    let home_key = PrivateKey::new();
    let joined = client::join_with(&used, "Server", true, &home_key, &fast()).await.unwrap();
    let home = Member { joined: joined.record(&used, true), key: home_key };
    let pc = server.device("PC", false, false).await;
    let mut machine = home.session(Kind::Machine).await;
    let window = pc.session(Kind::Window).await;
    let Answer::Pairing { link, .. } = soon(window.ask(Ask::Pair { look: false })).await.unwrap() else {
        panic!()
    };
    let asked = Invite::parse(&link).unwrap();
    let (here, mut there) = channel(&window, &mut machine, home.id()).await;
    here.send(&json!({"prompt": "the-frame-marker-9c41 from the window"})).unwrap();
    there.send(&json!({"text": "the-frame-marker-9c41 from the machine"})).unwrap();
    assert!(soon(there.next()).await.unwrap().contains("the-frame-marker-9c41"));
    // Long enough for `last_seen` to be written while they are connected.
    tokio::time::sleep(Duration::from_millis(500)).await;
    drop(window);
    until("the window left", || {
        files::read_devices(&server.paths).unwrap().iter().all(|device| device.last_seen.is_some())
    })
    .await;

    let mut files_there = Vec::new();
    every_file(server.paths.root(), &mut files_there);
    let names: Vec<&str> = files_there.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(files_there.len(), 2, "hub.json and devices.json only: {names:?}");
    let secrets = [
        ("a used pairing code", used.code.clone()),
        ("an unused pairing code", unused.code.clone()),
        ("a pairing code a device asked for", asked.code.clone()),
        ("the hub's private key", server.key.to_text()),
        ("a device's private key", home.key.to_text()),
        ("another device's private key", pc.key.to_text()),
        ("what a frame carried", "the-frame-marker-9c41".to_string()),
    ];
    for (name, bytes) in &files_there {
        let text = String::from_utf8_lossy(bytes);
        for (what, secret) in &secrets {
            assert!(!text.contains(secret.as_str()), "{name} holds {what}");
        }
        // Not as a hash that could be looked up either.
        for code in [&used.code, &unused.code] {
            let hash: String = keys::code_hash(code).iter().map(|byte| format!("{byte:02x}")).collect();
            assert!(!text.contains(&hash), "{name} holds the hash of a pairing code");
        }
    }
    // What is there: the public halves.
    let devices = std::fs::read_to_string(files::devices_file(&server.paths)).unwrap();
    assert!(devices.contains(&home.key.public()) && devices.contains(&pc.key.public()));
    assert!(std::fs::read_to_string(files::hub_file(&server.paths)).unwrap().contains(&server.key.public()));
    server.end().await;
}

// ───────────────────────── 11: encrypted connections ─────────────────────────

/// A TLS server on 127.0.0.1 with a certificate it signed itself.
async fn self_signed_server() -> u16 {
    let made =
        rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_string(), "localhost".to_string()]).unwrap();
    let certificate = made.cert.der().clone();
    let key = rustls::pki_types::PrivateKeyDer::Pkcs8(made.signing_key.serialize_der().into());
    let config =
        rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![certificate], key)
            .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                if let Ok(stream) = acceptor.accept(stream).await {
                    let _ = tokio_tungstenite::accept_async(stream).await;
                }
            });
        }
    });
    port
}

#[tokio::test]
async fn a_certificate_nobody_signed_is_not_trusted() {
    let port = self_signed_server().await;
    let key = PrivateKey::new();
    for host in ["127.0.0.1", "localhost"] {
        let invite = Invite {
            address: format!("wss://{host}:{port}"),
            hub_key: PrivateKey::new().public(),
            code: keys::pairing_code(),
        };
        let refused = soon(client::join_with(&invite, "PC", false, &key, &fast())).await.unwrap_err();
        assert_eq!(
            refused.to_string(),
            format!(
                "{host} answered, but could not show a certificate Octet trusts. Nothing was sent to it."
            )
        );
    }
    // A session says the same, and keeps trying (the certificate may be put right).
    let joined = Joined {
        address: format!("https://127.0.0.1:{port}"),
        hub_key: PrivateKey::new().public(),
        device: "d_abcdefghijkl".into(),
        name: "PC".into(),
        machine: false,
    };
    let mut options = SessionOptions::new(&joined, key.clone(), Kind::Window);
    options.transport = fast();
    let session = Session::start(options).unwrap();
    let State::Down { why, .. } = state(&session, "down", |s| matches!(s, State::Down { .. })).await else {
        panic!()
    };
    assert!(why.contains("certificate Octet trusts"), "{why}");
}

#[tokio::test]
async fn without_encryption_only_to_this_computer_itself() {
    // Refused before any connection is made: the answer is there at once,
    // although nothing listens at these addresses (10.255.255.1 would
    // otherwise take until the time-out).
    for address in ["ws://10.255.255.1:7300", "ws://example.com", "http://192.168.1.20:7300"] {
        let invite = Invite {
            address: address.into(),
            hub_key: PrivateKey::new().public(),
            code: keys::pairing_code(),
        };
        let before = std::time::Instant::now();
        let refused = client::join_with(&invite, "PC", false, &PrivateKey::new(), &fast()).await.unwrap_err();
        assert!(refused.to_string().contains("without encryption"), "{refused}");
        let joined = Joined {
            address: address.into(),
            hub_key: invite.hub_key.clone(),
            device: "d_abcdefghijkl".into(),
            name: "PC".into(),
            machine: false,
        };
        let refused =
            Session::start(SessionOptions::new(&joined, PrivateKey::new(), Kind::Window)).err().unwrap();
        assert!(refused.to_string().contains("without encryption"), "{refused}");
        assert!(before.elapsed() < Duration::from_millis(500), "{:?}", before.elapsed());
        // And such a link is not a link.
        assert!(Invite::parse(&invite.link()).is_err());
    }
    // Nothing listening on this computer is a sentence too.
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let invite = Invite {
        address: format!("ws://127.0.0.1:{port}"),
        hub_key: PrivateKey::new().public(),
        code: keys::pairing_code(),
    };
    let refused =
        soon(client::join_with(&invite, "PC", false, &PrivateKey::new(), &fast())).await.unwrap_err();
    assert_eq!(refused.to_string(), "127.0.0.1 cannot be reached right now.");
}

// ───────────────────────── 12: the admin line ─────────────────────────

#[tokio::test]
async fn the_admin_line_answers_every_question() {
    // No hub: a sentence.
    let nowhere = scratch("nohub");
    let none = admin::ask(&nowhere, &Question::Status).await.unwrap_err();
    assert_eq!(none.to_string(), "Connect is not running on this computer.");
    assert!(!admin::is_running(&nowhere).await);
    // Not set up, or with a key that is not the one in the settings: it does not start.
    let refused = hub::start(HubOptions::new(nowhere.clone(), PrivateKey::new())).await.err().unwrap();
    assert_eq!(refused.to_string(), hub::NOT_SET_UP);
    let file = HubFile {
        port: 0,
        address: None,
        name: "Home".into(),
        public_key: PrivateKey::new().public(),
        tailscale: None,
        own_device: None,
        approval: false,
        public: false,
    };
    files::write_hub(&nowhere, &file).unwrap();
    assert!(hub::start(HubOptions::new(nowhere.clone(), PrivateKey::new())).await.is_err());
    let _ = std::fs::remove_dir_all(nowhere.root());

    let paths = scratch("admin");
    let key = PrivateKey::new();
    // (Written as an older Octet wrote it: without `own_device`.)
    let old = json!({"port": 0, "name": "Home", "public_key": key.public()});
    std::fs::create_dir_all(paths.connect_dir()).unwrap();
    std::fs::write(files::hub_file(&paths), old.to_string()).unwrap();
    assert_eq!(files::read_hub(&paths).unwrap().unwrap().own_device, None);
    let mut options = HubOptions::new(paths.clone(), key.clone());
    options.transport = fast();
    let hub = hub::start(options.clone()).await.unwrap();
    let port = hub.port();
    let ask = |question: Question| {
        let paths = paths.clone();
        async move { admin::ask(&paths, &question).await }
    };
    assert!(admin::is_running(&paths).await);
    // A second hub for the same home does not start.
    assert_eq!(hub::start(options.clone()).await.err().unwrap().to_string(), hub::ALREADY_RUNNING);

    // status
    let Reply::Status(status) = ask(Question::Status).await.unwrap() else { panic!() };
    assert_eq!((status.port, status.address.as_deref(), status.name.as_str()), (port, None, "Home"));
    assert_eq!((status.connected.len(), status.devices), (0, 0));
    assert_eq!(status.version, octet_core::version());

    // pair, without an address and with one
    assert_eq!(ask(Question::Pair { look: false }).await.unwrap_err().to_string(), hub::NO_ADDRESS);
    let far = ask(Question::SetAddress { address: "ws://example.com".into(), tailscale: None, public: None })
        .await
        .unwrap_err();
    assert!(far.to_string().contains("without encryption"), "{far}");
    assert!(ask(Question::SetAddress { address: "nonsense".into(), tailscale: None, public: None })
        .await
        .is_err());
    let set = Question::SetAddress {
        address: "https://Server.Example.ts.net/".into(),
        tailscale: None,
        public: None,
    };
    assert_eq!(ask(set).await.unwrap(), Reply::Done);
    assert_eq!(
        files::read_hub(&paths).unwrap().unwrap().address.as_deref(),
        Some("wss://server.example.ts.net")
    );
    // What setup switched on in Tailscale is written down with the
    // address, and an address given later leaves it as it is.
    assert_eq!(files::read_hub(&paths).unwrap().unwrap().tailscale, None);
    let served = Some(files::TailscaleServe { https_port: 8443 });
    let set = Question::SetAddress {
        address: "wss://server.example.ts.net:8443".into(),
        tailscale: served,
        public: None,
    };
    assert_eq!(ask(set).await.unwrap(), Reply::Done);
    let written = files::read_hub(&paths).unwrap().unwrap();
    assert_eq!(
        (written.address.as_deref(), written.tailscale),
        (Some("wss://server.example.ts.net:8443"), served)
    );
    let set =
        Question::SetAddress { address: "wss://server.example.ts.net".into(), tailscale: None, public: None };
    assert_eq!(ask(set).await.unwrap(), Reply::Done);
    assert_eq!(files::read_hub(&paths).unwrap().unwrap().tailscale, served);
    let Reply::Pairing { link, expires } = ask(Question::Pair { look: false }).await.unwrap() else {
        panic!()
    };
    let invite = Invite::parse(&link).unwrap();
    assert_eq!((invite.address.as_str(), invite.hub_key), ("wss://server.example.ts.net", key.public()));
    let left = expires - chrono::Utc::now();
    assert!(left > chrono::Duration::seconds(290) && left <= chrono::Duration::seconds(300), "{left}");
    assert_eq!(
        ask(Question::SetAddress {
            address: format!("ws://127.0.0.1:{port}"),
            tailscale: None,
            public: None
        })
        .await
        .unwrap(),
        Reply::Done
    );

    // add_machine: this computer's own engine, without a link
    assert_eq!(ask(Question::Devices).await.unwrap(), Reply::Devices(vec![]));
    let own = PrivateKey::new();
    let add = Question::AddMachine { name: "Home".into(), public_key: own.public() };
    let Reply::Added { device } = ask(add.clone()).await.unwrap() else { panic!() };
    assert_eq!(ask(add).await.unwrap(), Reply::Added { device: device.clone() }, "asked twice, added once");
    assert!(ask(Question::AddMachine { name: "X".into(), public_key: "nonsense".into() }).await.is_err());
    let Reply::Devices(devices) = ask(Question::Devices).await.unwrap() else { panic!() };
    assert_eq!(devices.len(), 1);
    assert_eq!((devices[0].id.as_str(), devices[0].name.as_str()), (device.as_str(), "Home"));
    assert!(devices[0].machine && !devices[0].online && devices[0].rights == Rights::Everything);
    // The hub knows that this is the computer it runs on, and keeps that.
    assert!(devices[0].hub, "marked as the computer Connect runs on");
    assert_eq!(files::read_hub(&paths).unwrap().unwrap().own_device.as_deref(), Some(device.as_str()));
    // It arrives with its key.
    let joined = Joined {
        address: format!("ws://127.0.0.1:{port}"),
        hub_key: key.public(),
        device: device.clone(),
        name: "Home".into(),
        machine: true,
    };
    let member = Member { joined, key: own };
    let session = member.session(Kind::Machine).await;
    let Reply::Status(status) = ask(Question::Status).await.unwrap() else { panic!() };
    assert_eq!(status.devices, 1);
    assert_eq!(status.address.as_deref(), Some(format!("ws://127.0.0.1:{port}").as_str()));
    let connected: Vec<_> =
        status.connected.iter().map(|c| (c.device.as_str(), c.name.as_str(), c.kind)).collect();
    assert_eq!(connected, [(device.as_str(), "Home", Kind::Machine)]);
    let Reply::Devices(devices) = ask(Question::Devices).await.unwrap() else { panic!() };
    assert!(devices[0].online);

    // remove, by name: another device goes, the hub's own computer does
    // not, by name or by id, on this line or asked by a device.
    let invite = {
        let Reply::Pairing { link, .. } = ask(Question::Pair { look: false }).await.unwrap() else {
            panic!()
        };
        Invite::parse(&link).unwrap()
    };
    let laptop_key = PrivateKey::new();
    let laptop = client::join_with(&invite, "Laptop", true, &laptop_key, &fast()).await.unwrap();
    let laptop = Member { joined: laptop.record(&invite, true), key: laptop_key };
    let window = laptop.session(Kind::Window).await;
    let Answer::Devices(devices) = soon(window.ask(Ask::Devices)).await.unwrap() else { panic!() };
    let marked: Vec<_> = devices.iter().map(|d| (d.name.as_str(), d.hub)).collect();
    assert_eq!(marked, [("Home", true), ("Laptop", false)]);
    let sentence = "Connect runs on Home, so Home cannot be removed from it. To take Connect off that computer, run there: octet connect remove";
    assert_eq!(hub::runs_on("Home"), sentence);
    for wanted in ["home", device.as_str()] {
        let refused = ask(Question::Remove { device: wanted.into() }).await.unwrap_err();
        assert_eq!(refused.to_string(), sentence);
        let refused = soon(window.ask(Ask::RemoveDevice { device: wanted.into() })).await.unwrap_err();
        assert_eq!(refused.to_string(), sentence);
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(matches!(session.now(), State::Up { .. }), "and it stays connected");
    assert_eq!(files::read_devices(&paths).unwrap().len(), 2);
    assert_eq!(ask(Question::Remove { device: "laptop".into() }).await.unwrap(), Reply::Done);
    assert_eq!(state(&window, "stopped", stopped).await, State::Stopped { why: client::REMOVED.into() });
    assert!(ask(Question::Remove { device: "laptop".into() }).await.is_err());
    let Reply::Devices(devices) = ask(Question::Devices).await.unwrap() else { panic!() };
    assert_eq!(devices.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Home"]);
    drop(session);

    // What is not a question gets a sentence, not silence.
    let mut line = octet_core::ipc::connect(&paths.hub_socket()).await.unwrap();
    line.writer.write(&json!({"dance": {}})).await.unwrap();
    let answer: Value = soon(line.reader.read()).await.unwrap().unwrap().unwrap();
    assert!(answer["err"].is_string(), "{answer}");

    // stop
    assert_eq!(ask(Question::Stop).await.unwrap(), Reply::Done);
    soon(hub.wait()).await;
    assert_eq!(
        ask(Question::Status).await.unwrap_err().to_string(),
        "Connect is not running on this computer."
    );
    assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err(), "nothing listens any more");
    let _ = std::fs::remove_dir_all(paths.root());
}

// ───────────────────────── 13: long messages, and falling behind ─────────────────────────

/// Two ends of one WebSocket on this computer: ours, and a raw one, plain
/// (as a greeting starts).
async fn ours_and_raw_plain(transport: &Transport) -> ((wire::Outbox, wire::Inbox), Raw) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (accepted, raw) = tokio::join!(
        async {
            let (stream, _) = listener.accept().await.unwrap();
            tokio_tungstenite::accept_async_with_config(stream, Some(wire::socket_config())).await.unwrap()
        },
        raw(port)
    );
    (wire::start(accepted, transport), raw)
}

/// Keys for both ends of a connection in a test of the transport alone.
fn test_keys() -> keys::ConnectionKeys {
    let mut secret = [0u8; 32];
    rand_core::RngCore::fill_bytes(&mut rand_core::OsRng, &mut secret);
    keys::ConnectionKeys::derive(&secret, "a test of the transport")
}

/// Two ends of one WebSocket, sealed both ways from the start (as after a
/// greeting): ours, and a raw one that seals and opens by hand.
async fn ours_and_raw(transport: &Transport) -> ((wire::Outbox, wire::Inbox), Raw) {
    let ((out, mut inbox), mut raw) = ours_and_raw_plain(transport).await;
    let keys = test_keys();
    let (sealer, opener) = keys.hub_side();
    out.seal(sealer);
    inbox.seal(opener);
    raw.keys(keys.device_side());
    ((out, inbox), raw)
}

#[tokio::test]
async fn parts_mixed_with_pings_and_other_messages_come_out_whole() {
    let transport = Transport { part: 1000, ping: Duration::from_millis(2), ..fast() };
    let ((out, mut inbox), mut raw) = ours_and_raw(&transport).await;

    // Receiving: two long messages whose pieces interleave, with a ping,
    // a pong and a whole message in between.
    let part = |id: u64, index: u32, last: bool, text: &str| json!({"part": {"id": id, "index": index, "last": last, "text": text}});
    raw_send(&mut raw, part(1, 0, false, r#"{"first":"#)).await;
    raw_send(&mut raw, json!({"ping": {}})).await;
    raw_send(&mut raw, part(2, 0, false, r#"{"second":"#)).await;
    raw_send(&mut raw, json!({"small": 1})).await;
    raw_send(&mut raw, part(1, 1, false, r#""héllo"#)).await;
    raw_send(&mut raw, json!({"pong": {}})).await;
    raw_send(&mut raw, part(2, 1, true, "2}")).await;
    raw_send(&mut raw, part(1, 2, true, r#""}"#)).await;
    assert_eq!(soon(inbox.next()).await.unwrap(), r#"{"small":1}"#);
    assert_eq!(soon(inbox.next()).await.unwrap(), r#"{"second":2}"#);
    assert_eq!(soon(inbox.next()).await.unwrap(), r#"{"first":"héllo"}"#);
    // The ping was answered.
    let mut ponged = false;
    // Sending: a long message goes out in pieces, pings between them, and
    // what follows it comes after it.
    let long = json!({"long": "é".repeat(600_000)}).to_string();
    assert!(out.send_text(long.clone()));
    assert!(out.send_text(r#"{"after":true}"#.to_string()));
    let mut whole = String::new();
    let mut pieces = 0;
    let mut pings_between = 0;
    loop {
        let Some(text) = raw.next_text().await else { panic!("the connection ended") };
        let value: Value = serde_json::from_str(text.as_str()).unwrap();
        if value.get("pong").is_some() {
            ponged = true;
        } else if value.get("ping").is_some() {
            if pieces > 0 {
                pings_between += 1;
            }
        } else if let Some(piece) = value.get("part") {
            assert!(text.len() < 1200, "a piece is a piece: {}", text.len());
            assert_eq!(piece["index"], pieces);
            whole.push_str(piece["text"].as_str().unwrap());
            pieces += 1;
            if piece["last"] == true {
                break;
            }
        } else {
            panic!("out of turn: {value}");
        }
    }
    assert!(ponged, "a ping is answered with a pong");
    assert_eq!(whole, long);
    assert!(pieces >= 1200, "{pieces} pieces");
    assert!(pings_between > 0, "pings go out between the pieces");
    assert_eq!(raw_next(&mut raw).await.unwrap(), json!({"after": true}));
    assert_eq!(out.behind(), 0);

    // Closing after what is queued: it all arrives, then the end.
    assert!(out.send_text(r#"{"last":1}"#.to_string()));
    out.close();
    assert_eq!(raw_next(&mut raw).await.unwrap(), json!({"last": 1}));
    assert_eq!(raw_next(&mut raw).await, None);
}

#[tokio::test]
async fn a_message_that_is_too_long_ends_the_connection() {
    let transport = Transport { largest: 10_000, ..fast() };
    let ((out, mut inbox), mut raw) = ours_and_raw(&transport).await;
    let piece = "x".repeat(1000);
    for index in 0..10 {
        raw_send(&mut raw, json!({"part": {"id": 1, "index": index, "last": false, "text": piece}})).await;
    }
    assert!(out.is_open(), "ten thousand bytes are held");
    raw_send(&mut raw, json!({"part": {"id": 1, "index": 10, "last": true, "text": "x"}})).await;
    assert_eq!(soon(inbox.next()).await, None, "nothing comes out, and the connection is over");
    until("the connection is over", || !out.is_open()).await;
    assert!(!out.send_text("{}".into()));
    assert_eq!(raw_next(&mut raw).await, None);

    // Pieces out of order end it too.
    let ((out, mut inbox), mut raw) = ours_and_raw(&fast()).await;
    raw_send(&mut raw, json!({"part": {"id": 1, "index": 1, "last": false, "text": "x"}})).await;
    assert_eq!(soon(inbox.next()).await, None);
    assert!(!out.is_open());
}

#[tokio::test]
async fn a_connection_that_falls_too_far_behind_is_closed() {
    let transport = Transport { behind: 1024 * 1024, ..fast() };
    let ((out, _inbox), raw) = ours_and_raw(&transport).await;
    // The other side reads nothing. What is sent piles up, first in the
    // system's own buffers, then with us; past the limit it is over.
    let message = format!(r#"{{"x":"{}"}}"#, "x".repeat(200_000));
    let mut sent = 0;
    while out.send_text(message.clone()) {
        sent += 1;
        assert!(sent < 2000, "it never ended");
        if out.behind() > 600_000 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }
    assert!(!out.is_open());
    assert!(sent >= 5, "a megabyte may wait: {sent}");
    drop(raw);
}

#[tokio::test]
async fn a_silent_other_side_is_dead_after_the_dead_time() {
    let transport = Transport {
        ping: Duration::from_millis(50),
        dead: Duration::from_millis(500),
        ..Transport::default()
    };
    let ((out, mut inbox), mut raw) = ours_and_raw(&transport).await;
    // While the other side says something now and then, it lives.
    for _ in 0..6 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        raw_send(&mut raw, json!({"ping": {}})).await;
    }
    assert!(out.is_open());
    until("six were heard", || out.heard() >= 6).await;
    let before = std::time::Instant::now();
    assert_eq!(soon(inbox.next()).await, None);
    let after = before.elapsed();
    assert!(after >= Duration::from_millis(300) && after < Duration::from_secs(5), "{after:?}");
    assert!(!out.is_open());
}

// A kept connection to a machine.
mod remote;

mod copy;
// The copies the hub keeps of every machine's conversations.
mod mirror;
// What the machines have in common: the hub's set and the link's carrying.
mod shared;
// The sealed connection, and someone in the middle.
mod sealed;

mod approval;
// A public name in front of the hub.
mod publish;
// Alerts through the hub, quiet connections, approval told to every device.
mod alerts;
