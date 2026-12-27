//! A scratch Connect for tests, without a window: a hub started here on
//! 127.0.0.1 with a port the system picks, pretend machines that answer
//! frames the way an engine would, and a window ([`App`]) on a scratch
//! home. No internet, no real key store: [`scratch`] keeps keys in files
//! under the scratch homes (`OCTET_SECRET_STORE=file`).
//!
//! Used by this crate's own tests, and (with the feature `testing`) by the
//! tests of a window's glue: the Windows app's `Membership` and its files.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Once};
use std::time::Duration;

use base64::Engine as _;
use octet_connect::admin::{self, Question, Reply};
use octet_connect::client::{self, MirrorSaid};
use octet_connect::files::{self, HubFile, Joined};
use octet_connect::wire::{MirrorThread, Up};
use octet_connect::{hub, Hub, HubOptions, Invite, Kind, PrivateKey, Session, SessionOptions, Transport};
use octet_core::event::{Event, EventKind};
use octet_core::paths::Paths;
use octet_core::proto::{
    EngineFrame, Notification, ProjectSent, Request, Response, UiFrame, Welcome, ATTACHMENT_GET_PIECE,
};
use serde_json::value::RawValue;
use tokio::task::JoinHandle;

use crate::{
    Connect, ConnectInfo, Later, Local, MachineInfo, Membership, Options, Phase, Reach, RemoteOptions,
    RemoteTold, Tell, Told,
};

/// How many notifications the pretend machine sends when asked to flood.
pub const FLOOD: usize = 1200;

/// Keys go into files under the scratch home, never the Credential Manager.
fn keys_in_files() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| std::env::set_var("OCTET_SECRET_STORE", "file"));
}

/// A fresh scratch home under the temp folder (keys in files).
pub fn scratch(name: &str) -> Paths {
    keys_in_files();
    Paths::at(std::env::temp_dir().join(format!("octet-desktop-connect-{name}-{}", octet_core::new_id())))
}

/// Times short enough for tests, long enough for a busy computer.
pub fn fast() -> Transport {
    Transport { ping: Duration::from_millis(100), dead: Duration::from_secs(3), ..Transport::default() }
}

pub fn quick(options: &mut SessionOptions) {
    options.transport = fast();
    options.waits.first = Duration::from_millis(100);
    options.waits.longest = Duration::from_millis(400);
}

pub async fn until(what: &str, mut holds: impl FnMut() -> bool) {
    for _ in 0..1000 {
        if holds() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("never happened: {what}");
}

/// Connect itself, in a scratch home of its own.
pub struct Server {
    pub paths: Paths,
    pub key: PrivateKey,
    hub: Option<Hub>,
    port: u16,
}

impl Server {
    pub async fn start(name: &str) -> Server {
        Server::start_with(name, |_| {}).await
    }

    /// With the hub's options changed (an older Connect: without the
    /// shared set, say).
    pub async fn start_with(name: &str, change: impl FnOnce(&mut HubOptions)) -> Server {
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
        let hub = hub::start(options).await.unwrap();
        let port = hub.port();
        let server = Server { paths, key, hub: Some(hub), port };
        let set = Question::SetAddress { address: server.address(), tailscale: None, public: None };
        assert_eq!(server.ask(set).await, Reply::Done);
        server
    }

    pub fn address(&self) -> String {
        format!("ws://127.0.0.1:{}", self.port)
    }

    pub async fn ask(&self, question: Question) -> Reply {
        admin::ask(&self.paths, &question).await.unwrap()
    }

    /// A pairing link, as `octet connect pair` prints it.
    pub async fn link(&self, look: bool) -> String {
        let Reply::Pairing { link, .. } = self.ask(Question::Pair { look }).await else { panic!() };
        link
    }

    pub async fn device_names(&self) -> Vec<String> {
        let Reply::Devices(devices) = self.ask(Question::Devices).await else { panic!() };
        devices.into_iter().map(|device| device.name).collect()
    }

    pub async fn stop(&mut self) {
        if let Some(hub) = self.hub.take() {
            hub.stop();
            tokio::time::timeout(Duration::from_secs(20), hub.wait()).await.expect("the hub stops");
        }
    }

    pub async fn end(mut self) {
        self.stop().await;
        let _ = std::fs::remove_dir_all(self.paths.root());
    }
}

pub fn engine_welcome() -> Welcome {
    welcome_with(octet_core::PROTOCOL)
}

pub fn welcome_with(protocol: u32) -> Welcome {
    Welcome {
        version: "9.9.9".into(),
        protocol,
        pid: 42,
        capabilities: vec![
            "request_ids".into(),
            "folders".into(),
            "terminals".into(),
            "attachments".into(),
            "project_send".into(),
        ],
    }
}

/// A device that joined with a link of its own, by hand.
pub struct Member {
    pub joined: Joined,
    pub key: PrivateKey,
}

impl Member {
    pub async fn join(server: &Server, name: &str, machine: bool) -> Member {
        let invite = Invite::parse(&server.link(false).await).unwrap();
        let key = PrivateKey::new();
        let joined = client::join_with(&invite, name, machine, &key, &fast()).await.unwrap();
        Member { joined: joined.record(&invite, machine), key }
    }

    pub fn id(&self) -> String {
        self.joined.device.clone()
    }
}

/// Called after a `ProjectTake` piece is taken and before it is answered.
pub type OnTake = Arc<dyn Fn(&str, u32) + Send + Sync>;

/// What a pretend machine's engine holds and heard: files put on it, the
/// pictures it hands out, every request it was asked.
#[derive(Default)]
pub struct Engine {
    pub asked: Vec<Request>,
    /// Uploads under way: their pieces by number, each taken once.
    pub uploads: HashMap<String, Vec<Vec<u8>>>,
    /// How often a piece was taken, by (upload, piece).
    pub taken: HashMap<(String, u32), u32>,
    /// How often a piece arrived at all, by (upload, piece).
    pub arrived: HashMap<(String, u32), u32>,
    /// Finished files, by their path there.
    pub files: HashMap<PathBuf, Vec<u8>>,
    /// Finished projects copied here, by their take id: (about, into, bytes).
    pub projects: HashMap<String, (ProjectSent, Option<PathBuf>, Vec<u8>)>,
    /// Copies whose `ProjectCloneCancel` arrived, in order.
    pub cancelled: Vec<String>,
    /// Refuse `ProjectTake` with this sentence when set.
    pub refuse: Option<String>,
    /// Called after a `ProjectTake` piece is taken and before it is answered.
    pub on_take: Option<OnTake>,
    /// Project copies under way: (about, into, destination path).
    taking: HashMap<String, (ProjectSent, Option<PathBuf>, PathBuf)>,
    /// The pictures its threads name, by path.
    pub pictures: HashMap<PathBuf, Vec<u8>>,
    /// Cut the line (once) when this piece of an upload first arrives,
    /// after taking it and before answering.
    pub cut_at: Option<u32>,
    /// Take every request and answer none (an engine that is busy for
    /// ever), keeping the line open.
    pub silent: bool,
}

/// What [`answer`] gives for a request a [`Engine::silent`] engine keeps
/// without answering.
const SILENT: &str = "(not answered)";

/// The pretend engine's answer to one request; `None`: cut the line.
fn answer(engine: &Mutex<Engine>, request: &Request) -> Option<Result<Response, String>> {
    let mut engine = engine.lock().unwrap();
    engine.asked.push(request.clone());
    if engine.silent {
        return Some(Err(SILENT.to_string()));
    }
    match request {
        Request::AttachmentPut { id, name, index, last, data } => {
            *engine.arrived.entry((id.clone(), *index)).or_default() += 1;
            let bytes = base64::engine::general_purpose::STANDARD.decode(data).unwrap();
            let pieces = engine.uploads.entry(id.clone()).or_default();
            // A piece that was taken already changes nothing.
            if pieces.len() == *index as usize {
                pieces.push(bytes);
                *engine.taken.entry((id.clone(), *index)).or_default() += 1;
            }
            if engine.cut_at == Some(*index) {
                engine.cut_at = None;
                return None;
            }
            let path = if *last {
                let whole = engine.uploads.get(id).unwrap().concat();
                let path = PathBuf::from(format!("/srv/octet/attachments/{id}-{name}"));
                engine.files.insert(path.clone(), whole);
                Some(path)
            } else {
                None
            };
            Some(Ok(Response::AttachmentPut { path }))
        }
        Request::AttachmentGet { path, offset, .. } => {
            let Some(bytes) = engine.pictures.get(path) else {
                return Some(Err(format!("{} is not a file of that thread.", path.display())));
            };
            let from = (*offset as usize).min(bytes.len());
            let end = (from + ATTACHMENT_GET_PIECE).min(bytes.len());
            Some(Ok(Response::AttachmentPiece {
                data: base64::engine::general_purpose::STANDARD.encode(&bytes[from..end]),
                size: bytes.len() as u64,
                last: end == bytes.len(),
            }))
        }
        Request::ProjectTake { id, index, last, data, about, into } => {
            if let Some(why) = &engine.refuse {
                return Some(Err(why.clone()));
            }
            *engine.arrived.entry((id.clone(), *index)).or_default() += 1;
            let bytes = base64::engine::general_purpose::STANDARD.decode(data).unwrap();
            if *index == 0 {
                if !engine.taking.contains_key(id) {
                    let Some(about) = about.clone() else {
                        return Some(Err("Piece 0 must say what the project is.".into()));
                    };
                    let path = into
                        .clone()
                        .unwrap_or_else(|| PathBuf::from(format!("/srv/projects/{}", about.name)));
                    engine.taking.insert(id.clone(), (about, into.clone(), path));
                }
            } else if !engine.taking.contains_key(id) {
                return Some(Err("No such copy is under way.".into()));
            }
            let pieces = engine.uploads.entry(id.clone()).or_default();
            // A piece that was taken already changes nothing.
            if pieces.len() == *index as usize {
                pieces.push(bytes);
                *engine.taken.entry((id.clone(), *index)).or_default() += 1;
            }
            if engine.cut_at == Some(*index) {
                engine.cut_at = None;
                return None;
            }
            let (about, into, path) = engine.taking.get(id).unwrap().clone();
            if *last {
                let whole = engine.uploads.get(id).unwrap().concat();
                engine.projects.insert(id.clone(), (about, into, whole));
            }
            let hook = engine.on_take.clone();
            drop(engine);
            if let Some(hook) = hook {
                hook(id, *index);
            }
            Some(Ok(Response::ProjectTake { path }))
        }
        Request::ProjectCloneCancel { id } => {
            engine.cancelled.push(id.clone());
            engine.uploads.remove(id);
            engine.taking.remove(id);
            Some(Ok(Response::Ok))
        }
        _ => Some(Ok(Response::Done { text: "Server did it".into() })),
    }
}

/// A thread's summary as a machine sends it to Connect's copy.
fn summary(id: &str, title: &str) -> String {
    let meta = serde_json::json!({
        "id": id, "title": title, "project_dir": "/projects/garden",
        "target": {"provider": "claude", "model": "m"},
        "created_at": "2026-03-01T10:00:00Z", "updated_at": "2026-03-02T10:00:00Z",
    });
    format!(r#"{{"meta":{meta},"queue":[]}}"#)
}

fn raw(text: String) -> Box<RawValue> {
    RawValue::from_string(text).unwrap()
}

/// A pretend machine: a session as a machine that takes every window and
/// answers its frames the way an engine would.
pub struct Pretend {
    pub member: Member,
    running: Option<JoinHandle<()>>,
    /// The protocol number its engine says it speaks.
    pub protocol: u32,
    /// Capabilities its engine says it has (`None`: [`welcome_with`]'s).
    pub capabilities: Option<Vec<String>>,
    /// It sends Connect a copy of one thread ("Plans for the garden").
    pub mirrored: bool,
    engine: Arc<Mutex<Engine>>,
}

impl Pretend {
    pub async fn join(server: &Server, name: &str) -> Pretend {
        Pretend::join_with(server, name, false).await
    }

    /// One whose conversations Connect keeps a copy of.
    pub async fn mirrored(server: &Server, name: &str) -> Pretend {
        Pretend::join_with(server, name, true).await
    }

    async fn join_with(server: &Server, name: &str, mirrored: bool) -> Pretend {
        let mut pretend = Pretend {
            member: Member::join(server, name, true).await,
            running: None,
            protocol: octet_core::PROTOCOL,
            capabilities: None,
            mirrored,
            engine: Arc::default(),
        };
        pretend.on();
        pretend
    }

    pub fn engine(&self) -> std::sync::MutexGuard<'_, Engine> {
        self.engine.lock().unwrap()
    }

    pub fn id(&self) -> String {
        self.member.id()
    }

    pub fn on(&mut self) {
        let mut options = SessionOptions::new(&self.member.joined, self.member.key.clone(), Kind::Machine);
        quick(&mut options);
        options.version = "9.9.9".into();
        options.capabilities = vec!["folders".into()];
        let mut welcome = welcome_with(self.protocol);
        if let Some(capabilities) = &self.capabilities {
            welcome.capabilities = capabilities.clone();
        }
        let (mirrored, engine) = (self.mirrored, self.engine.clone());
        self.running = Some(tokio::spawn(async move {
            let mut session = Session::start(options).unwrap();
            // (Ended with the session.)
            let mirror = mirrored.then(|| session.mirror()).flatten().map(|mut said| {
                tokio::spawn(async move {
                    while let Some(said) = said.recv().await {
                        if let MirrorSaid::Connected { line, .. } = said {
                            let threads = vec![MirrorThread {
                                id: "t1".into(),
                                snapshot: raw(summary("t1", "Plans for the garden")),
                            }];
                            line.send(&Up::MirrorThreads { threads });
                            let event = Event {
                                seq: Some(1),
                                ts: chrono::Utc::now(),
                                kind: EventKind::UserMessage {
                                    text: "Where do the tomatoes go?".into(),
                                    steer: false,
                                    attachments: Vec::new(),
                                    by_octet: false,
                                    from_thread: None,
                                    from_title: None,
                                },
                            };
                            let events = vec![raw(serde_json::to_string(&event).unwrap())];
                            line.send(&Up::MirrorEvents { thread: "t1".into(), after: 0, events });
                        }
                    }
                })
            });
            let _mirror = Ender(mirror);
            while let Some(incoming) = session.incoming().await {
                let Ok(mut channel) = incoming.accept(&welcome) else { continue };
                let engine = engine.clone();
                tokio::spawn(async move {
                    while let Some(text) = channel.next().await {
                        let Ok(frame) = serde_json::from_str::<UiFrame>(&text) else { continue };
                        if matches!(frame.req, Request::ThreadList { include_archived: true }) {
                            for n in 0..FLOOD {
                                let alert = Notification::Alert {
                                    id: None,
                                    thread: None,
                                    kind: None,
                                    quiet_phone: false,
                                    title: n.to_string(),
                                    text: String::new(),
                                };
                                let _ = channel.send(&EngineFrame::Notify(alert));
                            }
                        }
                        let Some(answered) = answer(&engine, &frame.req) else {
                            channel.close_because("The line was cut.");
                            return;
                        };
                        if matches!(&answered, Err(why) if why == SILENT) {
                            continue;
                        }
                        let (ok, err) = match answered {
                            Ok(ok) => (Some(ok), None),
                            Err(why) => (None, Some(why)),
                        };
                        let _ = channel.send(&EngineFrame::Response { id: frame.id, ok, err });
                    }
                });
            }
        }));
    }

    /// Switched off: its session ends, and with it every channel.
    pub fn off(&mut self) {
        if let Some(running) = self.running.take() {
            running.abort();
        }
    }
}

impl Drop for Pretend {
    fn drop(&mut self) {
        self.off();
    }
}

/// Ends a task when it is dropped.
pub struct Ender(pub Option<JoinHandle<()>>);

impl Drop for Ender {
    fn drop(&mut self) {
        if let Some(task) = self.0.take() {
            task.abort();
        }
    }
}

/// This computer's own engine, pretended.
pub struct Here;

impl Local for Here {
    fn request(&self, _request: Request) -> Later<'_, Response> {
        Box::pin(async { Ok(Response::Done { text: "this computer did it".into() }) })
    }

    fn capabilities(&self) -> Later<'_, Vec<String>> {
        Box::pin(async { Ok(vec!["local".to_string()]) })
    }
}

pub fn done(answer: Result<Response, String>) -> String {
    match answer {
        Ok(Response::Done { text }) => text,
        other => panic!("not what was expected: {other:?}"),
    }
}

/// Everything the page was told, in order.
#[derive(Clone, Default)]
pub struct Seen(Arc<Mutex<Vec<Told>>>);

impl Seen {
    pub fn tell(&self) -> Tell {
        let seen = self.0.clone();
        Arc::new(move |told| seen.lock().unwrap().push(told))
    }

    pub fn all(&self) -> Vec<Told> {
        self.0.lock().unwrap().clone()
    }

    pub fn infos(&self) -> Vec<ConnectInfo> {
        self.all()
            .into_iter()
            .filter_map(|told| match told {
                Told::Connect(info) => Some(*info),
                _ => None,
            })
            .collect()
    }

    pub fn remote(&self) -> Vec<RemoteTold> {
        self.all()
            .into_iter()
            .filter_map(|told| match told {
                Told::Remote(said) => Some(said),
                _ => None,
            })
            .collect()
    }

    /// How far each upload was said to be, in order: (id, sent, size).
    pub fn uploads(&self) -> Vec<(String, u64, u64)> {
        self.all()
            .into_iter()
            .filter_map(|told| match told {
                Told::Upload { id, sent, size } => Some((id, sent, size)),
                _ => None,
            })
            .collect()
    }

    /// What was said about one machine's line, in order (`connected` with
    /// `copy` when it reads the copy).
    pub fn story(&self, machine: &str) -> Vec<&'static str> {
        self.remote()
            .iter()
            .filter_map(|said| match said {
                RemoteTold::Connected { machine: id, copy: false, .. } if id == machine => Some("connected"),
                RemoteTold::Connected { machine: id, copy: true, .. } if id == machine => Some("copy"),
                RemoteTold::Disconnected { machine: id, .. } if id == machine => Some("disconnected"),
                _ => None,
            })
            .collect()
    }

    pub fn connected(&self, machine: &str) -> usize {
        self.remote()
            .iter()
            .filter(|said| matches!(said, RemoteTold::Connected { machine: id, .. } if id == machine))
            .count()
    }

    pub fn disconnected(&self, machine: &str) -> Vec<String> {
        self.remote()
            .into_iter()
            .filter_map(|said| match said {
                RemoteTold::Disconnected { machine: id, why } if id == machine => Some(why),
                _ => None,
            })
            .collect()
    }
}

/// The times a window in a test runs with.
pub fn test_options() -> Options {
    Options {
        look_every: Duration::from_millis(200),
        remote: RemoteOptions { first_wait: Duration::from_millis(100), ..RemoteOptions::default() },
        session: Some(Arc::new(quick)),
        ..Options::default()
    }
}

/// A window on one computer (a scratch home), with this computer's engine
/// pretended ([`Here`]) and its place in the Connect kept by `membership`.
pub struct App {
    pub paths: Paths,
    pub connect: Connect,
    pub seen: Seen,
    owner: JoinHandle<()>,
}

impl App {
    pub fn open(paths: Paths, membership: Arc<dyn Membership>) -> App {
        let seen = Seen::default();
        let (connect, owner) = Connect::new(membership, Arc::new(Here), seen.tell(), test_options());
        App { paths, connect, seen, owner: tokio::spawn(owner) }
    }

    /// What the commands read right now.
    pub fn now(&self) -> ConnectInfo {
        self.connect.view.lock().unwrap().info.clone()
    }

    pub fn machine(&self, id: &str) -> Option<MachineInfo> {
        self.now().machines.into_iter().find(|machine| machine.id == id)
    }

    pub async fn up(&self) {
        until("the app's session is up", || self.now().state == Phase::Up).await;
    }

    /// Up, and connected to the machine's engine.
    pub async fn reaches(&self, machine: &str) {
        until("the machine is reached", || {
            self.machine(machine).is_some_and(|machine| machine.reach == Reach::Up)
        })
        .await;
    }

    pub fn close(self) {
        self.owner.abort();
        drop(self.connect);
        let _ = std::fs::remove_dir_all(self.paths.root());
    }
}

pub fn status() -> Request {
    Request::ThreadList { include_archived: false }
}

/// A picture's bytes: how a PNG begins, and then as much as asked.
pub fn png(size: usize) -> Vec<u8> {
    let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    bytes.extend((0..size.saturating_sub(8)).map(|n| (n % 251) as u8));
    bytes
}

pub fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}
