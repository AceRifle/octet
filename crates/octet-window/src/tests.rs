//! The window's side of Connect without a window: a hub started here on
//! 127.0.0.1 with a port the system picks, a pretend machine that answers
//! frames, scratch homes under the temp folder and keys in files
//! ([`crate::testing`]). No internet, no real key store. This computer's
//! place in the Connect is kept the way the command line and the Windows
//! app keep it: by `octet-accounts` ([`Disk`]).

use std::path::PathBuf;
use std::time::Instant;

use octet_accounts::connect as membership;
use octet_accounts::secrets;
use octet_connect::admin::{Question, Reply};
use octet_connect::client::SharedSaid;
use octet_connect::files::{self, Joined};
use octet_connect::link;
use octet_connect::wire::{PutOutcome, Up};
use octet_connect::Invite;
use octet_core::paths::Paths;
use octet_core::proto::ATTACHMENT_GET_PIECE;

use super::*;
use crate::testing::{
    b64, done, engine_welcome, png, quick, scratch, status, until, App, Here, Member, Pretend, Seen, Server,
    FLOOD,
};

// ───────────────────────── this computer's place, kept by octet-accounts ─────────────────────────

/// `joined.json`, the key store and the link's status of a scratch home,
/// through `octet-accounts` and `octet-connect`: the same steps the Windows
/// app's own `Membership` takes (it joins as a machine).
struct Disk(Paths);

impl Membership for Disk {
    fn joined(&self) -> Result<Option<Joined>, String> {
        files::read_joined(&self.0).map_err(told)
    }

    fn key(&self) -> Option<PrivateKey> {
        membership::stored_key(&self.0, membership::DEVICE).ok().flatten()
    }

    fn hub_here(&self) -> bool {
        files::hub_file(&self.0).is_file()
    }

    fn link_status(&self) -> Option<LinkStatus> {
        link::read_status(&self.0)
    }

    fn join(&self, link: String, name: Option<String>) -> Later<'_, Option<String>> {
        Box::pin(async move {
            membership::join(&self.0, &link, name, true).await.map(|joined| joined.waiting).map_err(told)
        })
    }

    fn forget(&self) -> Result<(), String> {
        files::clear_joined(&self.0).map_err(told)?;
        secrets::clear_connect_key(&self.0, membership::DEVICE).map_err(told)?;
        secrets::clear_connect_key(&self.0, octet_accounts::sealed::NETWORK).map_err(told)?;
        link::clear_status(&self.0);
        Ok(())
    }

    fn gate(&self) -> Later<'_, Gate> {
        Box::pin(async move {
            if !files::hub_file(&self.0).is_file() {
                return Ok(Gate::default());
            }
            match octet_connect::admin::ask(&self.0, &Question::Status).await.map_err(told)? {
                Reply::Status(status) => {
                    Ok(Gate { approval: Some(status.approval), public: Some(status.public), tries: None })
                }
                _ => Ok(Gate::default()),
            }
        })
    }

    fn may_leave(&self, joined: &Joined) -> Result<(), String> {
        match membership::runs_here(&self.0, joined).map_err(told)? {
            true => Err(membership::CANNOT_LEAVE_ITSELF.to_string()),
            false => Ok(()),
        }
    }

    fn leave(&self) -> Later<'_, ()> {
        Box::pin(async move { membership::leave(&self.0).await.map(drop).map_err(told) })
    }
}

/// A window on a scratch home, its place kept by [`Disk`].
fn open(paths: Paths) -> App {
    App::open(paths.clone(), Arc::new(Disk(paths)))
}

// ───────────────────────── 1, 2: joining, the machines, requests ─────────────────────────

#[tokio::test]
async fn joining_lists_the_machines_and_requests_reach_them() {
    let server = Server::start("join-hub").await;
    let machine = Pretend::join(&server, "Server").await;
    let app = open(scratch("join"));

    // Not joined: a state, and nothing is said.
    let info = app.connect.info().await;
    assert_eq!(info, ConnectInfo::default());
    assert_eq!(info.state, Phase::None);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(app.seen.all().is_empty(), "nothing to tell while nothing changed");
    assert_eq!(app.connect.request(status(), Some(machine.id())).await.unwrap_err(), NOT_JOINED);
    assert_eq!(app.connect.capabilities(Some(machine.id())).await.unwrap_err(), NOT_JOINED);
    assert_eq!(app.connect.devices().await.unwrap_err(), NOT_JOINED);
    assert_eq!(done(app.connect.request(status(), None).await), "this computer did it");
    app.connect.probe();

    // Something that is not a link is refused with a sentence, and nothing is kept.
    let refused = app.connect.join("octet://join/nonsense".into(), None).await.unwrap_err();
    assert!(!refused.is_empty() && !refused.contains("nonsense"), "{refused}");
    assert_eq!(app.connect.info().await.state, Phase::None);
    assert_eq!(secrets::connect_key(&app.paths, "device"), None);

    // Joining with a real link.
    let link = server.link(false).await;
    let info = app.connect.join(link.clone(), Some("  This PC ".into())).await.unwrap();
    let joined = info.joined.clone().expect("joined");
    assert_eq!(
        (joined.name.as_str(), joined.machine, joined.address.as_str()),
        ("This PC", true, &*server.address())
    );
    assert_ne!(info.state, Phase::None);
    until("both machines are listed", || app.now().state == Phase::Up && app.now().machines.len() == 2).await;
    let info = app.now();
    assert_eq!((info.rights, info.hub, info.why.clone()), (Some(Rights::Everything), false, None));
    let own = app.machine(&joined.device).expect("this computer is in the list");
    assert!(own.here && own.name == "This PC");
    // (Its own link to Connect does not run in this test; its engine is
    // reached directly all the same.)
    assert_eq!((own.online, own.reach, own.why.clone()), (false, Reach::Up, None));
    let other = app.machine(&machine.id()).expect("the other machine is in the list");
    assert!(!other.here && other.online && other.name == "Server");

    // The other machine: `connected`, and then requests reach it.
    app.reaches(&machine.id()).await;
    let said = app.seen.remote();
    assert!(
        matches!(&said[0], RemoteTold::Connected { machine: id, version, copy: false } if *id == machine.id() && version == "9.9.9"),
        "{said:?}"
    );
    let other = app.machine(&machine.id()).unwrap();
    assert_eq!((other.version.as_str(), other.why.clone()), ("9.9.9", None));
    assert_eq!((other.reading, other.copy, other.closed), (Some(Reading::Machine), false, false));
    assert_eq!(own.reading, Some(Reading::Machine), "this computer's own engine is always reached");
    assert_eq!((app.now().shared, app.now().secrets), (None, None), "no link runs here");
    assert_eq!(done(app.connect.request(status(), Some(machine.id())).await), "Server did it");
    assert_eq!(
        done(app.connect.request(status(), Some(format!(" {} ", machine.id()))).await),
        "Server did it"
    );
    // No machine, a blank one, and this computer's own id: the engine here.
    for local in [None, Some(String::new()), Some(joined.device.clone())] {
        assert_eq!(done(app.connect.request(status(), local).await), "this computer did it");
    }
    assert_eq!(app.connect.capabilities(None).await.unwrap(), ["local"]);
    assert_eq!(app.connect.capabilities(Some(joined.device.clone())).await.unwrap(), ["local"]);
    // (What the machine's engine said, not what the list says.)
    assert_eq!(app.connect.capabilities(Some(machine.id())).await.unwrap(), engine_welcome().capabilities);
    assert_eq!(app.connect.request(status(), Some("d_nobody".into())).await.unwrap_err(), NOT_PART);
    assert_eq!(app.connect.capabilities(Some("d_nobody".into())).await.unwrap_err(), NOT_PART);

    // A second join is refused, in the app's words.
    let again = app.connect.join(server.link(false).await, None).await.unwrap_err();
    assert_eq!(again, ALREADY_JOINED);

    // The same again is not said again, and no secret went to the page.
    let infos = app.seen.infos();
    assert!(infos.windows(2).all(|pair| pair[0] != pair[1]), "{infos:?}");
    let key = secrets::connect_key(&app.paths, "device").expect("the key is kept");
    assert!(app.paths.root().join("keys").join(".connect-device").is_file(), "in a file of the scratch home");
    let code = Invite::parse(&link).unwrap().code;
    let mut told = serde_json::to_string(&app.connect.info().await).unwrap();
    for said in app.seen.all() {
        told.push_str(&match said {
            Told::Connect(info) => serde_json::to_string(&info).unwrap(),
            Told::Remote(said) => serde_json::to_string(&said).unwrap(),
            Told::Upload { id, .. } => id,
        });
    }
    assert!(!told.contains(&key) && !told.contains(&code) && !told.contains(&link), "{told}");

    app.close();
    drop(machine);
    server.end().await;
}

/// What the page sees of the two events, letter for letter.
#[test]
fn the_events_as_the_page_sees_them() {
    let json = |told: &RemoteTold| serde_json::to_value(told).unwrap();
    assert_eq!(
        json(&RemoteTold::Connected { machine: "d_1".into(), version: "1.2.3".into(), copy: false }),
        serde_json::json!({"kind": "connected", "machine": "d_1", "version": "1.2.3", "copy": false})
    );
    assert_eq!(
        json(&RemoteTold::Connected { machine: "d_1".into(), version: "1.2.3".into(), copy: true }),
        serde_json::json!({"kind": "connected", "machine": "d_1", "version": "1.2.3", "copy": true})
    );
    assert_eq!(
        json(&RemoteTold::Disconnected { machine: "d_1".into(), why: "Gone.".into() }),
        serde_json::json!({"kind": "disconnected", "machine": "d_1", "why": "Gone."})
    );
    let alert = Notification::Alert {
        id: None,
        thread: None,
        kind: None,
        quiet_phone: false,
        title: "t".into(),
        text: "x".into(),
    };
    assert_eq!(
        json(&RemoteTold::Notify { machine: "d_1".into(), batch: vec![alert] }),
        serde_json::json!({"kind": "notify", "machine": "d_1", "batch": [{"alert": {"thread": null, "title": "t", "text": "x"}}]})
    );
    assert_eq!(
        serde_json::to_value(ConnectInfo::default()).unwrap(),
        serde_json::json!({"joined": null, "state": "none", "why": null, "rights": null, "hub": false, "machines": [],
            "shared": null, "secrets": null, "code": null, "asking": [], "letting_in": null, "refused": null})
    );
    let info = ConnectInfo {
        joined: Some(JoinedInfo {
            address: "wss://x.example".into(),
            name: "This PC".into(),
            device: "d_1".into(),
            machine: true,
        }),
        state: Phase::Up,
        why: None,
        rights: Some(Rights::Look),
        hub: true,
        machines: vec![MachineInfo {
            id: "d_2".into(),
            name: "Server".into(),
            online: true,
            version: "1.2.3".into(),
            capabilities: vec!["folders".into()],
            last_seen: None,
            here: false,
            reach: Reach::Down,
            why: Some("Why.".into()),
            copy: true,
            closed: false,
            reading: None,
        }],
        shared: Some(SharedHere {
            state: "off".into(),
            why: Some("Not now.".into()),
            unfit: vec![SharedNote { kind: "skill".into(), name: "big".into(), why: "Too big.".into() }],
            failed: Vec::new(),
            refused: Vec::new(),
        }),
        secrets: Some("waiting".into()),
        code: Some("K7QM-2XFD".into()),
        asking: vec![Asking {
            device: "d_3".into(),
            name: "Laptop".into(),
            machine: false,
            rights: Rights::Everything,
            code: "AB12-CD34".into(),
            since: "2026-03-01T10:00:00Z".parse().unwrap(),
            already_in: false,
        }],
        letting_in: Some(HubGate { approval: true, public: false }),
        refused: None,
    };
    assert_eq!(
        serde_json::to_value(info).unwrap(),
        serde_json::json!({
            "joined": {"address": "wss://x.example", "name": "This PC", "device": "d_1", "machine": true},
            "state": "up", "why": null, "rights": "look", "hub": true,
            "machines": [{"id": "d_2", "name": "Server", "online": true, "version": "1.2.3",
                "capabilities": ["folders"], "last_seen": null, "here": false, "reach": "down", "why": "Why.",
                "copy": true, "closed": false, "reading": null}],
            "shared": {"state": "off", "why": "Not now.",
                "unfit": [{"kind": "skill", "name": "big", "why": "Too big."}], "failed": [], "refused": []},
            "secrets": "waiting",
            "code": "K7QM-2XFD",
            "asking": [{"device": "d_3", "name": "Laptop", "machine": false, "rights": "everything",
                "code": "AB12-CD34", "since": "2026-03-01T10:00:00Z"}],
            "letting_in": {"approval": true, "public": false},
            "refused": null
        })
    );
    assert_eq!(
        serde_json::to_value(Gate {
            approval: Some(true),
            public: None,
            tries: Some(Tries { day: 0, last: None, from: None })
        })
        .unwrap(),
        serde_json::json!({"approval": true, "public": null, "tries": {"day": 0}})
    );
    assert_eq!(serde_json::to_value(Reading::Copy).unwrap(), "copy");
    assert_eq!(serde_json::to_value(Reading::Machine).unwrap(), "machine");
    let at: DateTime<Utc> = "2026-03-01T10:00:00Z".parse().unwrap();
    let overview = SharedOverview {
        items: vec![SharedItemInfo {
            kind: "skill".into(),
            name: "review".into(),
            deleted: false,
            by: "A".into(),
            at,
        }],
        kept: vec![SharedKeptInfo {
            id: "k1".into(),
            kind: "skill".into(),
            name: "review".into(),
            by: "B".into(),
            at,
            lost_to: "A".into(),
            lost_to_deletion: false,
            newcomer: Some(true),
        }],
    };
    assert_eq!(
        serde_json::to_value(overview).unwrap(),
        serde_json::json!({
            "items": [{"kind": "skill", "name": "review", "deleted": false, "by": "A", "at": "2026-03-01T10:00:00Z"}],
            "kept": [{"id": "k1", "kind": "skill", "name": "review", "by": "B", "at": "2026-03-01T10:00:00Z",
                "lost_to": "A", "lost_to_deletion": false, "newcomer": true}]
        })
    );
    // What the hub says about a newcomer is passed on; a version kept by a
    // hub from before that word has none, and the page then guesses.
    let from_hub = |newcomer: Option<bool>| {
        SharedOverview::from(connect_wire::SharedOverview {
            heads: Vec::new(),
            kept: vec![SharedKept {
                id: "k1".into(),
                kind: "skill".into(),
                name: "review".into(),
                hash: "h".into(),
                by: "B".into(),
                at,
                lost_to: "A".into(),
                lost_to_deletion: false,
                newcomer,
            }],
        })
        .kept[0]
            .newcomer
    };
    assert_eq!(from_hub(Some(true)), Some(true));
    assert_eq!(from_hub(None), None);
    for (phase, word) in [
        (Phase::Connecting, "connecting"),
        (Phase::Waiting, "waiting"),
        (Phase::Down, "down"),
        (Phase::Stopped, "stopped"),
    ] {
        assert_eq!(serde_json::to_value(phase).unwrap(), word);
    }
    assert_eq!(serde_json::to_value(Reach::Off).unwrap(), "off");
    assert_eq!(serde_json::to_value(Reach::Up).unwrap(), "up");
}

// ───────────────────────── 3: notifications ─────────────────────────

fn titles(batch: &[Notification]) -> Vec<usize> {
    batch
        .iter()
        .map(|notification| match notification {
            Notification::Alert { title, .. } => title.parse().unwrap(),
            other => panic!("not an alert: {other:?}"),
        })
        .collect()
}

#[tokio::test]
async fn notifications_arrive_in_order_and_never_more_than_500_in_one() {
    let server = Server::start("notify-hub").await;
    let machine = Pretend::join(&server, "Server").await;
    let app = open(scratch("notify"));
    app.connect.join(server.link(false).await, None).await.unwrap();
    app.reaches(&machine.id()).await;

    let flood = Request::ThreadList { include_archived: true };
    assert_eq!(done(app.connect.request(flood, Some(machine.id())).await), "Server did it");
    let arrived = |seen: &Seen| -> Vec<Vec<usize>> {
        seen.remote()
            .iter()
            .filter_map(|said| match said {
                RemoteTold::Notify { machine: id, batch } => {
                    assert_eq!(*id, machine.id());
                    Some(titles(batch))
                }
                _ => None,
            })
            .collect()
    };
    until("every notification arrived", || arrived(&app.seen).concat().len() == FLOOD).await;
    let batches = arrived(&app.seen);
    assert!(batches.iter().all(|batch| !batch.is_empty() && batch.len() <= BATCH), "a batch is too long");
    assert_eq!(batches.concat(), (0..FLOOD).collect::<Vec<_>>(), "in the order they were sent, none twice");
    // `connected` came before the first of them.
    let said = app.seen.remote();
    let first = |wanted: fn(&RemoteTold) -> bool| said.iter().position(wanted).unwrap();
    assert!(
        first(|said| matches!(said, RemoteTold::Connected { .. }))
            < first(|said| matches!(said, RemoteTold::Notify { .. }))
    );

    app.close();
    drop(machine);
    server.end().await;
}

/// What is already waiting goes in one piece of 500 at most, and what a
/// connection says about itself keeps its place among the notifications.
#[tokio::test]
async fn waiting_notifications_are_taken_in_one_go() {
    let alert = |n: usize| {
        RemoteEvent::Notify(Notification::Alert {
            id: None,
            thread: None,
            kind: None,
            quiet_phone: false,
            title: n.to_string(),
            text: String::new(),
        })
    };
    let (events, stream) = mpsc::unbounded_channel();
    let (out, mut pieces) = mpsc::unbounded_channel();
    events.send(RemoteEvent::Up(engine_welcome())).unwrap();
    for n in 0..1200 {
        events.send(alert(n)).unwrap();
    }
    events.send(RemoteEvent::Down("Lost.".into())).unwrap();
    events.send(RemoteEvent::Up(engine_welcome())).unwrap();
    events.send(alert(1200)).unwrap();
    events.send(alert(1201)).unwrap();
    drop(events);
    forward("d_1".into(), 7, stream, out).await;

    let mut shape = Vec::new();
    let mut seen = Vec::new();
    while let Some((machine, serial, piece)) = pieces.recv().await {
        assert_eq!((machine.as_str(), serial), ("d_1", 7));
        shape.push(match piece {
            Piece::Up(_) => "up".to_string(),
            Piece::Down(why) => format!("down {why}"),
            Piece::Notify(batch) => {
                seen.extend(titles(&batch));
                batch.len().to_string()
            }
        });
    }
    assert_eq!(shape, ["up", "500", "500", "200", "down Lost.", "up", "2"]);
    assert_eq!(seen, (0..1202).collect::<Vec<_>>());
}

// ───────────────────────── 4: a machine goes away and comes back ─────────────────────────

#[tokio::test]
async fn a_machine_that_goes_away_is_said_once_and_comes_back() {
    let server = Server::start("away-hub").await;
    let mut machine = Pretend::join(&server, "Server").await;
    let app = open(scratch("away"));
    app.connect.join(server.link(false).await, None).await.unwrap();
    app.reaches(&machine.id()).await;
    assert_eq!(app.seen.connected(&machine.id()), 1);

    machine.off();
    until("the machine is off", || app.machine(&machine.id()).is_some_and(|known| known.reach == Reach::Off))
        .await;
    until("the page is told", || !app.seen.disconnected(&machine.id()).is_empty()).await;
    let known = app.machine(&machine.id()).expect("it stays in the list while it is off");
    assert_eq!((known.online, known.why.clone()), (false, None));
    // A request fails at once, with its sentence; it is not waited for.
    let asked = Instant::now();
    let refused = app.connect.request(status(), Some(machine.id())).await.unwrap_err();
    assert_eq!(refused, "Server is not connected right now.");
    assert!(asked.elapsed() < Duration::from_secs(1), "{:?}", asked.elapsed());
    // What it can do is what the list says meanwhile.
    assert_eq!(app.connect.capabilities(Some(machine.id())).await.unwrap(), ["folders"]);
    // Said once, whichever was noticed first: the list or the closed connection.
    tokio::time::sleep(Duration::from_millis(800)).await;
    let said = app.seen.disconnected(&machine.id());
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(!said[0].is_empty());

    machine.on();
    until("it is connected again", || app.seen.connected(&machine.id()) == 2).await;
    app.reaches(&machine.id()).await;
    assert_eq!(done(app.connect.request(status(), Some(machine.id())).await), "Server did it");
    assert_eq!(app.seen.disconnected(&machine.id()).len(), 1);
    // Per machine: connected, disconnected, connected.
    let order: Vec<&str> = app
        .seen
        .remote()
        .iter()
        .map(|said| match said {
            RemoteTold::Connected { .. } => "connected",
            RemoteTold::Disconnected { .. } => "disconnected",
            RemoteTold::Notify { .. } => "notify",
        })
        .collect();
    assert_eq!(order, ["connected", "disconnected", "connected"]);
    // (Connect kept no copy of it: never read from one.)
    assert_eq!(app.seen.story(&machine.id()), ["connected", "disconnected", "connected"]);
    assert!(!app.machine(&machine.id()).unwrap().copy);

    app.close();
    drop(machine);
    server.end().await;
}

// ───────────────────────── 5: joined and left from a terminal ─────────────────────────

#[tokio::test]
async fn joining_and_leaving_in_a_terminal_is_noticed() {
    let server = Server::start("terminal-hub").await;
    let machine = Pretend::join(&server, "Server").await;
    let app = open(scratch("terminal"));
    assert_eq!(app.connect.info().await.state, Phase::None);

    // `octet connect join <link> --window-only`, typed while the app is open.
    let joined =
        membership::join(&app.paths, &server.link(false).await, Some("Laptop".into()), false).await.unwrap();
    app.up().await;
    app.reaches(&machine.id()).await;
    let info = app.now();
    let own = info.joined.clone().unwrap();
    assert_eq!(
        (own.device.as_str(), own.name.as_str(), own.machine),
        (joined.device.as_str(), "Laptop", false)
    );
    // (A computer that only reaches the others is not in the list itself.)
    assert_eq!(info.machines.len(), 1);
    assert_eq!(done(app.connect.request(status(), Some(machine.id())).await), "Server did it");

    // Another device in its place: everything is started anew.
    let other = Member::join(&server, "Laptop again", false).await;
    secrets::set_connect_key(&app.paths, "device", &other.key.to_text()).unwrap();
    files::write_joined(&app.paths, &other.joined).unwrap();
    until("the app is the other device", || {
        let info = app.now();
        info.state == Phase::Up && info.joined.is_some_and(|joined| joined.device == other.id())
    })
    .await;
    until("the machine is reached anew", || app.seen.connected(&machine.id()) == 2).await;
    assert_eq!(app.seen.disconnected(&machine.id()), [LEFT]);
    assert_eq!(done(app.connect.request(status(), Some(machine.id())).await), "Server did it");

    // `octet connect leave`.
    let left = membership::leave(&app.paths).await.unwrap().expect("it had joined");
    assert!(left.forgotten);
    until("the app has let go", || app.now().state == Phase::None).await;
    assert_eq!(app.now(), ConnectInfo::default());
    assert_eq!(app.seen.infos().last(), Some(&ConnectInfo::default()), "the page is told");
    // Connect cuts the device off a moment before the file is gone: the
    // page is not told that as something that went wrong.
    assert_eq!(app.seen.disconnected(&machine.id()), [LEFT, LEFT]);
    tokio::time::sleep(Duration::from_millis(900)).await;
    let infos = app.seen.infos();
    assert!(infos.iter().all(|info| info.state != Phase::Stopped), "never told `stopped`: {infos:?}");
    assert_eq!(app.seen.disconnected(&machine.id()), [LEFT, LEFT]);
    assert_eq!(app.connect.request(status(), Some(machine.id())).await.unwrap_err(), NOT_JOINED);
    assert_eq!(done(app.connect.request(status(), None).await), "this computer did it");
    {
        let view = app.connect.view.lock().unwrap();
        assert!(view.session.is_none() && view.remotes.is_empty(), "everything is dropped");
    }

    app.close();
    drop(machine);
    server.end().await;
}

// ───────────────────────── 6: devices, and leaving ─────────────────────────

#[tokio::test]
async fn devices_are_listed_and_removed_and_leaving_works() {
    let server = Server::start("devices-hub").await;
    let app = open(scratch("devices"));
    app.connect.join(server.link(false).await, Some("This PC".into())).await.unwrap();
    app.up().await;
    let phone = Member::join(&server, "Phone", false).await;

    let names = |devices: &[Device]| devices.iter().map(|device| device.name.clone()).collect::<Vec<_>>();
    let devices = app.connect.devices().await.unwrap();
    assert_eq!(names(&devices), ["This PC", "Phone"]);
    let own = app.now().joined.unwrap().device;
    assert!(devices.iter().any(|device| device.id == own && device.machine && device.online));
    // As the page sees one.
    let seen = serde_json::to_value(&devices[1]).unwrap();
    assert_eq!(seen["rights"], "everything");
    assert_eq!(
        (&seen["machine"], &seen["online"], &seen["last_seen"]),
        (&false.into(), &false.into(), &serde_json::Value::Null)
    );
    assert!(seen["added"].is_string() && seen["id"] == phone.id());
    assert_eq!(seen["hub"], false, "Connect does not run on the phone");

    let left = app.connect.remove_device(phone.id()).await.unwrap();
    assert_eq!(names(&left), ["This PC"]);
    assert_eq!(server.device_names().await, ["This PC"]);
    // This computer itself is not removed that way.
    assert_eq!(app.connect.remove_device(own.clone()).await.unwrap_err(), LEAVE_INSTEAD);
    assert_eq!(server.device_names().await, ["This PC"]);

    // A device that may only look gets Connect's own sentence.
    let looking = open(scratch("devices-look"));
    looking.connect.join(server.link(true).await, Some("Guest".into())).await.unwrap();
    looking.up().await;
    assert_eq!(looking.now().rights, Some(Rights::Look));
    let refused = looking.connect.devices().await.unwrap_err();
    assert!(refused.contains("may only look"), "{refused}");
    let refused = looking.connect.remove_device(own.clone()).await.unwrap_err();
    assert!(refused.contains("may only look"), "{refused}");
    assert_eq!(server.device_names().await, ["This PC", "Guest"]);

    // The app's own leave: Connect forgets the device, the file and the key go.
    let info = app.connect.leave().await.unwrap();
    assert_eq!(info, ConnectInfo::default());
    assert_eq!(files::read_joined(&app.paths).unwrap(), None);
    assert_eq!(secrets::connect_key(&app.paths, "device"), None);
    assert_eq!(server.device_names().await, ["Guest"]);
    assert!(
        app.seen.infos().iter().all(|info| info.state != Phase::Stopped),
        "being cut off by its own leaving is not shown as something that went wrong"
    );
    // Leaving again does nothing.
    assert_eq!(app.connect.leave().await.unwrap(), ConnectInfo::default());

    looking.close();
    app.close();
    server.end().await;
}

/// A pairing link from the window, with its QR code: another scratch Octet
/// joins with it, once; a device that may only look gets none.
#[tokio::test]
async fn a_pairing_link_is_made_with_its_code_and_another_octet_joins_with_it() {
    let server = Server::start("pair-hub").await;
    let app = open(scratch("pair"));
    app.connect.join(server.link(false).await, Some("This PC".into())).await.unwrap();
    app.up().await;

    let pairing = app.connect.pair(false).await.unwrap();
    let invite = Invite::parse(&pairing.link).expect("a link Octet takes");
    assert_eq!((invite.address.as_str(), invite.hub_key.clone()), (&*server.address(), server.key.public()));
    assert_eq!(pairing.minutes, Some(5), "Connect's links work for five minutes");
    assert!(pairing.expires > chrono::Utc::now());
    assert_eq!(pairing.squares, octet_connect::qr::squares(&pairing.link).unwrap(), "the link's own code");
    assert!(
        pairing.squares.len() >= 21 && pairing.squares.iter().all(|row| row.len() == pairing.squares.len())
    );
    // As the page gets it; and never in what is printed of it.
    let seen = serde_json::to_value(&pairing).unwrap();
    assert_eq!(seen["link"], pairing.link.as_str());
    assert_eq!(seen["minutes"], 5);
    assert!(seen["expires"].is_string() && seen["squares"][0][0] == true, "{seen}");
    let printed = format!("{pairing:?}");
    assert!(!printed.contains(&pairing.link) && !printed.contains(&invite.code), "{printed}");
    // (Not told to the page as anything else.)
    let told = format!("{:?}", app.seen.all());
    assert!(!told.contains(&invite.code), "{told}");

    // Another Octet joins with it, as a device that may do everything.
    let other = open(scratch("pair-other"));
    other.connect.join(pairing.link.clone(), Some("Laptop".into())).await.unwrap();
    other.up().await;
    assert_eq!(other.now().rights, Some(Rights::Everything));
    assert_eq!(server.device_names().await, ["This PC", "Laptop"]);
    // It works once.
    let again = open(scratch("pair-again"));
    let refused = again.connect.join(pairing.link.clone(), Some("Again".into())).await.unwrap_err();
    assert!(refused.contains("cannot be used"), "{refused}");
    assert_eq!(server.device_names().await, ["This PC", "Laptop"]);

    // A link for a device that may only look; that device gets none itself.
    let looking = app.connect.pair(true).await.unwrap();
    again.connect.join(looking.link, Some("Guest".into())).await.unwrap();
    again.up().await;
    assert_eq!(again.now().rights, Some(Rights::Look));
    let refused = again.connect.pair(false).await.unwrap_err();
    assert!(refused.contains("may only look"), "{refused}");
    assert_eq!(again.connect.pair(true).await.unwrap_err(), refused);
    assert_eq!(server.device_names().await, ["This PC", "Laptop", "Guest"]);

    // Not joined: said, and nothing is asked.
    let alone = open(scratch("pair-alone"));
    assert_eq!(alone.connect.pair(false).await.unwrap_err(), NOT_JOINED);

    alone.close();
    again.close();
    other.close();
    app.close();
    server.end().await;
}

#[test]
fn how_long_a_link_works_is_said_only_when_the_clocks_agree() {
    let now = chrono::Utc::now();
    let after = |seconds: i64| now + chrono::Duration::seconds(seconds);
    assert_eq!(minutes_left(after(300), now), Some(5));
    // (A moment on the way does not make it four.)
    assert_eq!(minutes_left(after(298), now), Some(5));
    assert_eq!(minutes_left(after(60), now), Some(1));
    assert_eq!(minutes_left(after(3600), now), Some(60));
    for odd in [-10, 0, 29, 3601, 86_400] {
        assert_eq!(minutes_left(after(odd), now), None, "{odd} seconds");
    }
}

// ───────────────────────── W1: after this computer was removed ─────────────────────────

/// Once this computer was removed from Connect (its session has stopped
/// for good), a request to another machine is refused at once with the
/// sentence why, and one that was waiting ends the same way; a session that
/// is only down keeps waiting as before.
#[tokio::test]
async fn once_removed_a_request_to_another_machine_ends_at_once_with_the_reason() {
    let server = Server::start("w1-hub").await;
    let machine = Pretend::join(&server, "Server").await;
    let app = open(scratch("w1"));
    app.connect.join(server.link(false).await, Some("This PC".into())).await.unwrap();
    app.reaches(&machine.id()).await;
    let own = app.now().joined.unwrap().device;

    // A request that waits: the machine takes it and does not answer.
    machine.engine().silent = true;
    let waiting = {
        let (connect, id) = (app.connect.clone(), machine.id());
        tokio::spawn(async move { connect.request(status(), Some(id)).await })
    };
    until("the machine has the request", || !machine.engine().asked.is_empty()).await;

    assert_eq!(server.ask(Question::Remove { device: own }).await, Reply::Done);
    let removed = Instant::now();
    let ended = tokio::time::timeout(Duration::from_secs(10), waiting).await;
    let why = ended.expect("the waiting request ends without waiting out its time").unwrap().unwrap_err();
    assert!(removed.elapsed() < Duration::from_secs(5), "{:?}", removed.elapsed());
    assert!(why.contains("removed from Connect"), "{why}");
    assert_eq!(app.now().state, Phase::Stopped);
    assert_eq!(app.now().why.as_deref(), Some(why.as_str()), "the sentence the page has");

    // A new one: refused at once, with the same sentence.
    let asked = Instant::now();
    assert_eq!(app.connect.request(status(), Some(machine.id())).await.unwrap_err(), why);
    assert!(asked.elapsed() < Duration::from_secs(1), "{:?}", asked.elapsed());
    // This computer's own engine still answers.
    assert_eq!(done(app.connect.request(status(), None).await), "this computer did it");
    app.close();
    drop(machine);
    server.end().await;

    // Only down (Connect went away): a request still waits for it to come back.
    let mut server = Server::start("w1-down-hub").await;
    let machine = Pretend::join(&server, "Server").await;
    let app = open(scratch("w1-down"));
    app.connect.join(server.link(false).await, Some("This PC".into())).await.unwrap();
    app.reaches(&machine.id()).await;
    server.stop().await;
    until("the page is told that Connect is away", || app.now().state == Phase::Down).await;
    let waiting =
        tokio::time::timeout(Duration::from_millis(1500), app.connect.request(status(), Some(machine.id())));
    assert!(waiting.await.is_err(), "it is still waiting");
    // (Down, or trying again: never stopped.)
    assert!(matches!(app.now().state, Phase::Down | Phase::Connecting), "{:?}", app.now().state);

    app.close();
    drop(machine);
    server.end().await;
}

#[tokio::test]
async fn the_computer_connect_runs_on_cannot_leave_it() {
    let server = Server::start("own-hub").await;
    // What `octet connect setup` does for the computer itself.
    let key = PrivateKey::new();
    let added = server.ask(Question::AddMachine { name: "Home".into(), public_key: key.public() }).await;
    let Reply::Added { device } = added else { panic!("{added:?}") };
    secrets::set_connect_key(&server.paths, "device", &key.to_text()).unwrap();
    let joined = Joined {
        address: server.address(),
        hub_key: server.key.public(),
        device: device.clone(),
        name: "Home".into(),
        machine: true,
    };
    files::write_joined(&server.paths, &joined).unwrap();

    let (connect, owner) =
        Connect::new(Arc::new(Disk(server.paths.clone())), Arc::new(Here), Seen::default().tell(), {
            Options {
                look_every: Duration::from_millis(200),
                session: Some(Arc::new(quick)),
                ..Options::default()
            }
        });
    let owner = tokio::spawn(owner);
    until("it is up", || connect.view.lock().unwrap().info.state == Phase::Up).await;
    let info = connect.info().await;
    assert!(info.hub, "Connect itself runs here");
    assert!(info.machines.iter().any(|machine| machine.id == device && machine.here));

    assert_eq!(connect.leave().await.unwrap_err(), membership::CANNOT_LEAVE_ITSELF);
    assert_eq!(files::read_joined(&server.paths).unwrap(), Some(joined));
    assert!(secrets::connect_key(&server.paths, "device").is_some());
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(connect.info().await.state, Phase::Up, "and it stays connected");
    // The page is told which device is the computer Connect runs on.
    let devices = connect.devices().await.unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(serde_json::to_value(&devices[0]).unwrap()["hub"], true);

    owner.abort();
    drop(connect);
    server.end().await;
}

// ───────────────────────── nothing stops the app from starting ─────────────────────────

#[tokio::test]
async fn a_missing_key_and_a_connect_that_is_away_are_states() {
    let mut server = Server::start("states-hub").await;
    let member = Member::join(&server, "This PC", false).await;
    let paths = scratch("states");
    // Joined, but the key store has no key.
    files::write_joined(&paths, &member.joined).unwrap();
    let app = open(paths);
    let info = app.connect.info().await;
    assert_eq!((info.state, info.why.as_deref()), (Phase::Stopped, Some(KEY_MISSING)));
    assert_eq!(info.joined.as_ref().map(|joined| joined.device.clone()), Some(member.id()));
    assert_eq!(app.connect.devices().await.unwrap_err(), KEY_MISSING);
    assert_eq!(done(app.connect.request(status(), None).await), "this computer did it");

    // The key turns up: connected without anything else.
    secrets::set_connect_key(&app.paths, "device", &member.key.to_text()).unwrap();
    app.up().await;
    assert_eq!(app.now().why, None);

    // Connect goes away: said with a sentence, and Octet keeps trying.
    server.stop().await;
    until("the page is told that Connect is away", || {
        app.seen.infos().iter().any(|info| info.state == Phase::Down && info.why.is_some())
    })
    .await;
    assert_ne!(app.now().state, Phase::Stopped);
    let refused = app.connect.devices().await.unwrap_err();
    assert!(!refused.is_empty());
    assert_eq!(done(app.connect.request(status(), None).await), "this computer did it");

    // What `joined.json` cannot say is a state too.
    let odd = scratch("states-odd");
    files::write_joined(&odd, &Joined { address: "ftp://nowhere".into(), ..member.joined.clone() }).unwrap();
    secrets::set_connect_key(&odd, "device", &member.key.to_text()).unwrap();
    let odd = open(odd);
    let info = odd.connect.info().await;
    assert_eq!(info.state, Phase::Stopped);
    assert!(info.why.is_some_and(|why| !why.is_empty()));

    odd.close();
    app.close();
    server.end().await;
}

// ───────────────────────── a machine with another protocol number ─────────────────────────

#[tokio::test]
async fn a_machine_too_far_apart_is_not_used_until_it_is_updated() {
    let server = Server::start("apart-hub").await;
    let mut machine = Pretend::join(&server, "Server").await;
    machine.off();
    machine.protocol = octet_core::PROTOCOL + 1;
    machine.on();
    let app = open(scratch("apart"));
    app.connect.join(server.link(false).await, None).await.unwrap();

    let sentence = octet_connect::too_far_apart("Server", "9.9.9");
    assert!(sentence.starts_with("Octet on Server (9.9.9) and Octet on this computer ("), "{sentence}");
    assert!(sentence.ends_with("are too far apart to work together. Update the older one with: octet update"));
    until("the machine is down with the sentence", || {
        app.machine(&machine.id()).is_some_and(|known| known.why.as_deref() == Some(sentence.as_str()))
    })
    .await;
    let known = app.machine(&machine.id()).unwrap();
    assert_eq!((known.online, known.reach), (true, Reach::Down));
    // A request fails at once, with the sentence; the page was not told `connected`.
    let asked = Instant::now();
    assert_eq!(app.connect.request(status(), Some(machine.id())).await.unwrap_err(), sentence);
    assert!(asked.elapsed() < Duration::from_secs(1), "{:?}", asked.elapsed());
    // (What it can do is what the list says, not what that engine said.)
    assert_eq!(app.connect.capabilities(Some(machine.id())).await.unwrap(), ["folders"]);
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(app.seen.connected(&machine.id()), 0);
    assert_eq!(app.machine(&machine.id()).unwrap().reach, Reach::Down);

    // Updated: it comes up with the right number, and is connected as usual.
    machine.off();
    until("the machine is off", || app.machine(&machine.id()).is_some_and(|known| known.reach == Reach::Off))
        .await;
    machine.protocol = octet_core::PROTOCOL;
    machine.on();
    app.reaches(&machine.id()).await;
    assert_eq!(app.seen.connected(&machine.id()), 1);
    assert_eq!(app.machine(&machine.id()).unwrap().why, None);
    assert_eq!(done(app.connect.request(status(), Some(machine.id())).await), "Server did it");

    app.close();
    drop(machine);
    server.end().await;
}

/// A device that Connect removed while this computer still is joined: the
/// page is told that it stopped, after the looks.
#[tokio::test]
async fn a_computer_that_was_removed_elsewhere_is_told_stopped() {
    let server = Server::start("removed-hub").await;
    let machine = Pretend::join(&server, "Server").await;
    let app = open(scratch("removed"));
    app.connect.join(server.link(false).await, Some("This PC".into())).await.unwrap();
    app.reaches(&machine.id()).await;
    let own = app.now().joined.unwrap().device;

    assert_eq!(server.ask(Question::Remove { device: own }).await, Reply::Done);
    until("the page is told that it stopped", || app.now().state == Phase::Stopped).await;
    assert!(app.now().why.is_some_and(|why| why.contains("removed from Connect")));
    until("the machine's connection said so too", || app.seen.disconnected(&machine.id()).len() == 1).await;
    assert_eq!(app.machine(&machine.id()).unwrap().reach, Reach::Down);

    app.close();
    drop(machine);
    server.end().await;
}

// ───────────────────────── a machine that is off: Connect's copy ─────────────────────────

#[tokio::test]
async fn a_machine_that_is_off_is_read_from_connects_copy_until_it_is_back() {
    use crate::elsewhere::Pictures;
    let server = Server::start("copy-hub").await;
    let mut machine = Pretend::mirrored(&server, "Server").await;
    let shot = PathBuf::from("/srv/shots/plan.png");
    let picture = png(300_000);
    machine.engine().pictures.insert(shot.clone(), picture.clone());
    let app = open(scratch("copy"));
    app.connect.join(server.link(false).await, None).await.unwrap();
    app.reaches(&machine.id()).await;
    until("Connect holds a copy of it", || app.machine(&machine.id()).is_some_and(|known| known.copy)).await;
    assert_eq!(app.machine(&machine.id()).unwrap().reading, Some(Reading::Machine));

    // A picture its thread names: fetched in pieces, and kept.
    let pictures = Pictures::default();
    let to = app.connect.elsewhere(Some(machine.id())).await.unwrap().expect("another computer");
    assert_eq!((to.name.as_str(), to.copy, to.closed), ("Server", false, false));
    let url = pictures.fetch(&app.connect, &to, "t1", &shot).await.unwrap();
    assert_eq!(url, format!("data:image/png;base64,{}", b64(&picture)));
    let gets = |machine: &Pretend| {
        machine.engine().asked.iter().filter(|asked| matches!(asked, Request::AttachmentGet { .. })).count()
    };
    assert_eq!(gets(&machine), 300_000_usize.div_ceil(ATTACHMENT_GET_PIECE));
    // Only ever a picture; the machine is not asked for anything else.
    let notes = std::path::Path::new("/srv/notes.txt");
    let refused = pictures.fetch(&app.connect, &to, "t1", notes).await.unwrap_err();
    assert!(refused.contains("is not a picture attached"), "{refused}");
    assert_eq!(gets(&machine), 2);
    // This computer itself is not another computer: its threads stay as they are.
    let own = app.now().joined.unwrap().device;
    assert_eq!(app.connect.elsewhere(Some(own)).await.unwrap(), None);
    assert_eq!(app.connect.elsewhere(None).await.unwrap(), None);

    // Off: the line reads Connect's copy.
    machine.off();
    until("the line reads the copy", || {
        app.machine(&machine.id()).is_some_and(|known| known.reading == Some(Reading::Copy))
    })
    .await;
    let known = app.machine(&machine.id()).unwrap();
    assert_eq!((known.online, known.reach, known.copy), (false, Reach::Off, true));
    assert_eq!(known.version, "9.9.9", "what the machine said of itself, not the copy");
    assert_eq!(app.connect.capabilities(Some(machine.id())).await.unwrap(), ["mirror"]);
    // Its threads can be listed and searched.
    match app.connect.request(status(), Some(machine.id())).await.unwrap() {
        Response::Threads(threads) => {
            let titles: Vec<&str> = threads.iter().map(|thread| thread.meta.title.as_str()).collect();
            assert_eq!(titles, ["Plans for the garden"]);
        }
        other => panic!("not a list of threads: {other:?}"),
    }
    let search = Request::Search { query: "tomatoes".into(), include_archived: false };
    let found = app.connect.request(search, Some(machine.id())).await;
    assert!(matches!(&found, Ok(Response::SearchHits(hits)) if hits.len() == 1), "{found:?}");
    // Anything else gets the copy's sentence, at once.
    let send = Request::Send {
        thread: "t1".into(),
        text: "And the beans?".into(),
        attachments: Vec::new(),
        wait_for_helpers: false,
        from_thread: None,
        from_title: None,
    };
    let refused = app.connect.request(send, Some(machine.id())).await.unwrap_err();
    assert_eq!(refused, "Server is off. Connect's copy of its conversations can only be read.");
    // A picture that was kept is still shown; another one is not, with a sentence.
    assert_eq!(pictures.fetch(&app.connect, &to, "t1", &shot).await.unwrap(), url);
    let to = app.connect.elsewhere(Some(machine.id())).await.unwrap().unwrap();
    assert!(to.copy);
    let other = std::path::Path::new("/srv/shots/other.png");
    let refused = pictures.fetch(&app.connect, &to, "t1", other).await.unwrap_err();
    assert_eq!(refused, "Server is off, so its files cannot be shown now.");
    // A file is not sent to a copy: its own sentence. (How a window reads
    // the file first is its own: the Windows app's is tested there.)
    let refused = crate::elsewhere::upload(&app.connect, &to, "a", "a.txt", b"x").await.unwrap_err();
    assert_eq!(refused, "Server is off. Connect's copy of its conversations can only be read.");

    // Back: down, then up with the machine itself.
    machine.on();
    until("the line reaches the machine again", || {
        app.machine(&machine.id())
            .is_some_and(|known| known.online && known.reading == Some(Reading::Machine))
    })
    .await;
    assert_eq!(done(app.connect.request(status(), Some(machine.id())).await), "Server did it");
    assert_eq!(app.connect.capabilities(Some(machine.id())).await.unwrap(), engine_welcome().capabilities);
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(
        app.seen.story(&machine.id()),
        ["connected", "disconnected", "copy", "disconnected", "connected"]
    );
    // What the copy refused was answered, and never sent to the machine afterwards.
    assert!(
        !machine.engine().asked.iter().any(|asked| matches!(asked, Request::Send { .. })),
        "the refused message was delivered after all"
    );

    app.close();
    drop(machine);
    server.end().await;
}

// ───────────────────────── files for a thread on another machine ─────────────────────────

#[tokio::test]
async fn files_go_to_another_machine_in_pieces_and_a_cut_line_sends_none_twice() {
    use crate::elsewhere::{upload, PIECE_BYTES};
    let server = Server::start("attach-hub").await;
    let machine = Pretend::join(&server, "Server").await;
    machine.engine().cut_at = Some(5);
    let app = open(scratch("attach"));
    app.connect.join(server.link(false).await, None).await.unwrap();
    app.reaches(&machine.id()).await;

    // Bytes with a name, as any window has them in hand (read from a disk,
    // pasted, chosen on a phone).
    let to = app.connect.elsewhere(Some(machine.id())).await.unwrap().expect("another computer");
    let bytes: Vec<u8> = (0..3 * 1024 * 1024 + 1234_u32).map(|n| (n.wrapping_mul(7) % 253) as u8).collect();
    let there = [
        upload(&app.connect, &to, "f1", "photos.zip", &bytes).await.unwrap(),
        upload(&app.connect, &to, "f2", "note.txt", b"hello").await.unwrap(),
    ];
    {
        let engine = machine.engine();
        assert_eq!(engine.files.get(&there[0]).map(Vec::len), Some(bytes.len()));
        assert!(engine.files.get(&there[0]) == Some(&bytes), "the file there is the file here");
        assert_eq!(engine.files.get(&there[1]).map(Vec::as_slice), Some(&b"hello"[..]));
        assert!(there[0].to_string_lossy().ends_with("-photos.zip"), "{}", there[0].display());
        assert!(there[1].to_string_lossy().ends_with("-note.txt"), "{}", there[1].display());
        // Every piece was taken once; the one the line was cut at arrived again.
        let pieces = bytes.len().div_ceil(PIECE_BYTES) + 1;
        assert_eq!(engine.taken.len(), pieces);
        assert!(engine.taken.values().all(|times| *times == 1), "{:?}", engine.taken);
        let again: Vec<u32> =
            engine.arrived.iter().filter(|(_, times)| **times > 1).map(|((_, index), _)| *index).collect();
        assert_eq!(again, [5], "only the piece the line was cut at was sent again");
    }
    // How far each file is, piece by piece, up to all of it.
    let told = app.seen.uploads();
    let first: Vec<_> = told.iter().filter(|(id, ..)| id == "f1").collect();
    assert!(first.windows(2).all(|pair| pair[0].1 <= pair[1].1));
    let size = bytes.len() as u64;
    assert_eq!(first.last().map(|(_, sent, of)| (*sent, *of)), Some((size, size)));
    assert_eq!(told.last(), Some(&("f2".to_string(), 5, 5)));

    // Nothing larger than the engine takes: refused before anything is sent.
    let asked = machine.engine().asked.len();
    let huge = vec![0u8; octet_core::proto::ATTACHMENT_MOST as usize + 1];
    let refused = upload(&app.connect, &to, "f3", "huge.bin", &huge).await.unwrap_err();
    assert_eq!(refused, crate::elsewhere::too_large("huge.bin"));
    assert!(refused.contains("larger than 25 MB"), "{refused}");
    assert_eq!(machine.engine().asked.len(), asked, "nothing went to the machine");

    app.close();
    drop(machine);
    server.end().await;
}

// ───────────────────────── the shared set ─────────────────────────

/// A machine's session that puts items of the shared set by hand.
struct Hand {
    _session: Session,
    said: mpsc::UnboundedReceiver<SharedSaid>,
    line: octet_connect::client::SharedLine,
    next: u64,
}

impl Hand {
    async fn start(member: &Member) -> Hand {
        let mut options = SessionOptions::new(&member.joined, member.key.clone(), Kind::Machine);
        quick(&mut options);
        let mut session = Session::start(options).unwrap();
        let mut said = session.shared().unwrap();
        let line = loop {
            if let Some(SharedSaid::Connected { line, .. }) = said.recv().await {
                break line;
            }
        };
        Hand { _session: session, said, line, next: 0 }
    }

    async fn put(&mut self, name: &str, base: Option<u64>, text: &str, ago: i64) -> PutOutcome {
        self.next += 1;
        let content = serde_json::value::to_raw_value(&serde_json::json!(text)).unwrap();
        assert!(self.line.send(&Up::SharedPut {
            id: self.next,
            kind: "skill".into(),
            name: name.into(),
            base,
            hash: octet_core::shared::hash(&serde_json::json!(text)),
            content: Some(content),
            at: Utc::now() - chrono::Duration::seconds(ago),
        }));
        loop {
            match self.said.recv().await.expect("the session ended") {
                SharedSaid::PutDone { id, outcome, .. } if id == self.next => return outcome,
                _ => continue,
            }
        }
    }
}

/// Two machines changed the same item without seeing each other's change:
/// the later one is the item, the other is kept beside it.
async fn kept_pair(one: &mut Hand, two: &mut Hand, name: &str) {
    assert_eq!(one.put(name, None, "first", 60).await, PutOutcome::Taken);
    assert_eq!(two.put(name, Some(1), "from Two", 10).await, PutOutcome::Taken);
    assert_eq!(one.put(name, Some(1), "from One", 30).await, PutOutcome::Lost);
}

#[tokio::test]
async fn the_shared_set_is_asked_of_connect_and_an_older_one_says_so_at_once() {
    let server = Server::start("shared-hub").await;
    let (a, b) = (Member::join(&server, "One", true).await, Member::join(&server, "Two", true).await);
    let (mut one, mut two) = (Hand::start(&a).await, Hand::start(&b).await);
    let app = open(scratch("shared"));
    assert_eq!(app.connect.shared().await.unwrap_err(), NOT_JOINED);
    app.connect.join(server.link(false).await, Some("This PC".into())).await.unwrap();
    app.up().await;

    kept_pair(&mut one, &mut two, "review").await;
    let overview = app.connect.shared().await.unwrap();
    assert_eq!(overview.items.len(), 1);
    let item = &overview.items[0];
    assert_eq!(
        (item.kind.as_str(), item.name.as_str(), item.deleted, item.by.as_str()),
        ("skill", "review", false, "Two")
    );
    assert_eq!(overview.kept.len(), 1);
    let kept = overview.kept[0].clone();
    assert_eq!(
        (kept.name.as_str(), kept.by.as_str(), kept.lost_to.as_str(), kept.lost_to_deletion),
        ("review", "One", "Two", false)
    );
    // Using it: kept no more, and it is the item.
    let used = app.connect.shared_use(kept.id.clone()).await.unwrap();
    assert!(used.kept.is_empty(), "{used:?}");
    assert_eq!(used.items.len(), 1);
    // Dropping one.
    kept_pair(&mut one, &mut two, "notes").await;
    let overview = app.connect.shared().await.unwrap();
    assert_eq!(overview.kept.len(), 1);
    let dropped = app.connect.shared_drop(overview.kept[0].id.clone()).await.unwrap();
    assert!(dropped.kept.is_empty());
    assert_eq!(dropped.items.len(), 2);
    // A kept version that is not there: Connect's sentence.
    assert!(!app.connect.shared_use("nothing".into()).await.unwrap_err().is_empty());

    // An older Connect: one sentence, at once.
    let old = Server::start_with("shared-old-hub", |options| options.shared = false).await;
    let elsewhere = open(scratch("shared-old"));
    elsewhere.connect.join(old.link(false).await, None).await.unwrap();
    elsewhere.up().await;
    let asked = Instant::now();
    assert_eq!(elsewhere.connect.shared().await.unwrap_err(), SHARED_UNKNOWN);
    assert_eq!(elsewhere.connect.shared_use("k".into()).await.unwrap_err(), SHARED_UNKNOWN);
    assert_eq!(elsewhere.connect.shared_drop("k".into()).await.unwrap_err(), SHARED_UNKNOWN);
    assert!(asked.elapsed() < Duration::from_secs(1), "{:?}", asked.elapsed());

    elsewhere.close();
    app.close();
    old.end().await;
    server.end().await;
}

#[tokio::test]
async fn what_the_link_says_about_the_shared_set_is_shown() {
    use octet_connect::link::{SharedStatus, HAS_KEY, WAITING_FOR_KEY};
    let server = Server::start("link-hub").await;
    let app = open(scratch("link"));
    app.connect.join(server.link(false).await, None).await.unwrap();
    app.up().await;
    let device = app.now().joined.unwrap().device;
    let file = link::status_file(&app.paths);
    let write = |status: &LinkStatus| std::fs::write(&file, serde_json::to_string(status).unwrap()).unwrap();
    let running = |device: &str, state: &str, shared: SharedStatus| LinkStatus {
        pid: std::process::id(),
        state: state.into(),
        why: None,
        code: None,
        since: Utc::now(),
        device: device.into(),
        shared: Some(shared),
    };
    let plain = |state: &str| SharedStatus { state: state.into(), ..SharedStatus::default() };

    let in_step = SharedStatus { secrets: Some(HAS_KEY.into()), ..plain("in_step") };
    write(&running(&device, "up", in_step));
    until("the page is shown it", || app.now().shared.is_some_and(|shared| shared.state == "in_step")).await;
    assert_eq!(app.now().secrets.as_deref(), Some("has_key"));
    assert_eq!(app.seen.infos().last().map(|info| info.secrets.clone()), Some(Some("has_key".into())));

    let note =
        SharedNote { kind: "skill".into(), name: "huge".into(), why: "It is too big to share.".into() };
    let catching_up = SharedStatus {
        why: Some("Waiting for Connect.".into()),
        unfit: vec![note.clone()],
        secrets: Some(WAITING_FOR_KEY.into()),
        ..plain("catching_up")
    };
    write(&running(&device, "up", catching_up));
    until("it follows", || app.now().shared.is_some_and(|shared| shared.state == "catching_up")).await;
    let shared = app.now().shared.unwrap();
    assert_eq!((shared.why.as_deref(), shared.unfit), (Some("Waiting for Connect."), vec![note]));
    assert_eq!(app.now().secrets.as_deref(), Some("waiting"));

    // What a link of another device said, or one that has stopped, is not shown.
    write(&running("d_someone_else", "up", plain("in_step")));
    until("it is not shown", || app.now().shared.is_none()).await;
    write(&running(&device, "stopped", plain("in_step")));
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!((app.now().shared, app.now().secrets), (None, None));
    write(&running(&device, "up", SharedStatus { why: Some("Not here.".into()), ..plain("off") }));
    until("shown again", || app.now().shared.is_some_and(|shared| shared.state == "off")).await;
    assert_eq!(app.now().secrets, None);
    std::fs::remove_file(&file).unwrap();
    until("gone with the file", || app.now().shared.is_none()).await;

    app.close();
    server.end().await;
}

// ───────────────────────── a device without an engine ─────────────────────────

#[tokio::test]
async fn a_device_without_an_engine_says_so_and_still_reaches_the_others() {
    assert_eq!(NoEngine.request(status()).await.unwrap_err(), NO_ENGINE);
    assert_eq!(NoEngine.capabilities().await.unwrap_err(), NO_ENGINE);

    // A window on such a device: its own engine is asked for nothing, the
    // others are reached as from any window.
    let server = Server::start("no-engine-hub").await;
    let machine = Pretend::join(&server, "Server").await;
    let paths = scratch("no-engine");
    let seen = Seen::default();
    let (connect, owner) =
        Connect::new(Arc::new(Disk(paths.clone())), Arc::new(NoEngine), seen.tell(), testing::test_options());
    let owner = tokio::spawn(owner);
    assert_eq!(connect.request(status(), None).await.unwrap_err(), NO_ENGINE);
    assert_eq!(connect.capabilities(None).await.unwrap_err(), NO_ENGINE);
    connect.join(server.link(false).await, None).await.unwrap();
    until("the machine is reached", || {
        connect
            .view
            .lock()
            .unwrap()
            .info
            .machines
            .iter()
            .any(|known| known.id == machine.id() && known.reach == Reach::Up)
    })
    .await;
    assert_eq!(done(connect.request(status(), Some(machine.id())).await), "Server did it");

    owner.abort();
    drop(connect);
    drop(machine);
    let _ = std::fs::remove_dir_all(paths.root());
    server.end().await;
}

// ───────────────────────── a phone's sentences ─────────────────────────

/// The sentences that name the device itself: a computer's stay as they
/// were, a phone says "This phone…" (as the page's stand-in does).
#[test]
fn a_phone_names_itself_a_phone() {
    let computer = ThisDevice::default();
    assert_eq!(computer, ThisDevice::Computer);
    assert_eq!(Options::default().this, ThisDevice::Computer);
    assert_eq!(computer.not_joined(), "This computer has not joined a Connect.");
    assert_eq!(
        computer.already_joined(),
        "This computer is already part of a Connect. Leave that one first."
    );
    assert_eq!(
        computer.key_missing(),
        "This computer's key for Connect is missing. Leave Connect and join again with a new pairing link."
    );
    assert_eq!(
        computer.leave_instead(),
        "That is this computer. To take it out of your Connect, leave Connect here instead."
    );
    assert_eq!(computer.left(), "This computer is not connected to that Connect any more.");

    let phone = ThisDevice::Phone;
    assert_eq!(phone.not_joined(), "This phone has not joined a Connect.");
    assert_eq!(
        phone.already_joined(),
        "This phone is already part of a Connect. Remove it from that one first."
    );
    assert_eq!(
        phone.leave_instead(),
        "That is this phone. To take it out of your Connect, remove it below instead."
    );
    assert_eq!(phone.left(), "This phone is not connected to that Connect any more.");
    for said in
        [phone.not_joined(), phone.already_joined(), phone.key_missing(), phone.leave_instead(), phone.left()]
    {
        assert!(!said.to_lowercase().contains("computer"), "{said}");
    }
}

/// A window that speaks for a phone says so in what it refuses and in
/// what it tells the page; it reaches the machines as any window does.
#[tokio::test]
async fn a_phone_window_says_this_phone() {
    let server = Server::start("phone-words-hub").await;
    let machine = Pretend::join(&server, "Server").await;
    let paths = scratch("phone-words");
    let seen = Seen::default();
    let options = Options { this: ThisDevice::Phone, ..testing::test_options() };
    let (connect, owner) =
        Connect::new(Arc::new(Disk(paths.clone())), Arc::new(NoEngine), seen.tell(), options);
    let owner = tokio::spawn(owner);

    let phone = ThisDevice::Phone;
    assert_eq!(connect.request(status(), Some(machine.id())).await.unwrap_err(), phone.not_joined());
    assert_eq!(connect.devices().await.unwrap_err(), phone.not_joined());
    let info = connect.join(server.link(false).await, None).await.unwrap();
    let own = info.joined.expect("joined").device;
    assert_eq!(connect.join(server.link(false).await, None).await.unwrap_err(), phone.already_joined());
    assert_eq!(connect.remove_device(own).await.unwrap_err(), phone.leave_instead());
    until("the machine is reached", || {
        connect
            .view
            .lock()
            .unwrap()
            .info
            .machines
            .iter()
            .any(|known| known.id == machine.id() && known.reach == Reach::Up)
    })
    .await;
    connect.leave().await.unwrap();
    until("the page was told the machine went", || !seen.disconnected(&machine.id()).is_empty()).await;
    assert_eq!(seen.disconnected(&machine.id()), [phone.left()]);

    owner.abort();
    drop(connect);
    drop(machine);
    let _ = std::fs::remove_dir_all(paths.root());
    server.end().await;
}

// ───────────────────────── what this crate may depend on ─────────────────────────

/// This crate is built for Android as well: it must not depend on the
/// engine, the accounts and the key store, the vendors' programs, the
/// update, speech, or anything of a window toolkit or of Windows. Its tests
/// (this file) may use `octet-accounts`, as a dev-dependency.
#[test]
fn the_crate_names_none_it_must_not() {
    const CRATES: [&str; 11] = [
        "octet-accounts",
        "octet-computer",
        "octet-engine",
        "octet-backend",
        "octet-routing",
        "octet-update",
        "octet-speech",
        "octet-runner",
        "octet-cli",
        "octet-sandbox",
        "octet-workspace",
    ];
    const NOT_FOR_ANDROID: [&str; 4] = ["tauri", "windows", "webview2", "winapi"];
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    let manifest = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
    assert!(!manifest.contains("[target."), "no dependencies of one system only");
    let mut section = String::new();
    let mut named = Vec::new();
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line.to_string();
            continue;
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if section == "[dependencies]" || section == "[build-dependencies]" {
            let name = line.split(['=', '.', ' ']).next().unwrap_or_default().trim().to_string();
            named.push(name);
        }
    }
    assert!(named.iter().any(|name| name == "octet-connect"), "the list was read: {named:?}");
    for name in &named {
        assert!(
            !CRATES.contains(&name.as_str()) && !NOT_FOR_ANDROID.iter().any(|not| name.starts_with(not)),
            "octet-window must not depend on {name}"
        );
    }

    let mut sources = vec![root.join("src")];
    let mut read = 0;
    while let Some(next) = sources.pop() {
        if next.is_dir() {
            sources.extend(std::fs::read_dir(&next).unwrap().map(|entry| entry.unwrap().path()));
            continue;
        }
        // (The tests may name `octet-accounts`; this one names them all.)
        if next == root.join("src").join("tests.rs") || next.extension().is_none_or(|ending| ending != "rs") {
            continue;
        }
        let text = std::fs::read_to_string(&next).unwrap();
        read += 1;
        for name in CRATES
            .iter()
            .map(|name| name.replace('-', "_"))
            .chain(NOT_FOR_ANDROID.map(|name| format!("{name}::")))
        {
            assert!(!text.contains(&name), "{} names {name}", next.display());
        }
        assert!(!text.contains("extern crate"), "{}", next.display());
    }
    assert!(read >= 3, "the sources were read");
}

// ───────────────────────── the phone app Connect keeps ─────────────────────────

/// Have the hub of `server` keep `bytes` as the phone app `version` (the way
/// `octet __hub`'s keeper leaves it: the file and its record).
fn keep_app(server: &Server, version: &str, bytes: &[u8]) -> octet_connect::app::AppRecord {
    let file = octet_connect::app::file(&server.paths, version);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, bytes).unwrap();
    let record = octet_connect::app::AppRecord {
        version: version.into(),
        size: bytes.len() as u64,
        sha256: octet_connect::app::sha256_file(&file).unwrap(),
        signature: "not checked here".into(),
    };
    std::fs::write(
        octet_connect::app::record_file(&server.paths, version),
        serde_json::to_vec(&record).unwrap(),
    )
    .unwrap();
    record
}

fn drop_app(server: &Server, version: &str) {
    let _ = std::fs::remove_file(octet_connect::app::file(&server.paths, version));
    let _ = std::fs::remove_file(octet_connect::app::record_file(&server.paths, version));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_phone_app_is_fetched_in_pieces_resumed_and_checked() {
    use crate::app::{part_file, NOT_WHOLE};
    use octet_connect::app::PIECE;

    let server = Server::start("app-hub").await;
    let app = open(scratch("app"));
    app.connect.join(server.link(false).await, None).await.unwrap();
    app.up().await;

    // Nothing kept yet.
    assert_eq!(app.connect.app_held().await.unwrap(), None);
    let bytes: Vec<u8> = (0..PIECE * 5 + 1234).map(|n| (n % 251) as u8).collect();
    let record = keep_app(&server, "1.5.0", &bytes);
    assert_eq!(app.connect.app_held().await.unwrap(), Some(record.clone()));

    let folder = app.paths.root().join("cache").join("update");
    let file = folder.join("Octet.apk");

    // The line is cut after two pieces (here: Connect stops keeping that
    // version while it is fetched, so the third piece is refused).
    let seen = Mutex::new(Vec::new());
    let cut = app
        .connect
        .app_fetch(&record, &file, |done, size| {
            assert_eq!(size, bytes.len() as u64);
            seen.lock().unwrap().push(done);
            if done == 2 * PIECE as u64 {
                drop_app(&server, "1.5.0");
            }
        })
        .await
        .unwrap_err();
    assert!(cut.starts_with("The phone app stopped coming from Connect: "), "{cut}");
    assert!(
        cut.contains(octet_connect::app::NOT_KEPT) && cut.ends_with("it goes on where it stopped."),
        "{cut}"
    );
    assert_eq!(*seen.lock().unwrap(), [0, PIECE as u64, 2 * PIECE as u64]);
    assert!(!file.exists());
    assert_eq!(std::fs::metadata(part_file(&file)).unwrap().len(), 2 * PIECE as u64);

    // Kept again: the next fetch goes on from the third piece.
    keep_app(&server, "1.5.0", &bytes);
    let seen = Mutex::new(Vec::new());
    app.connect.app_fetch(&record, &file, |done, _| seen.lock().unwrap().push(done)).await.unwrap();
    let seen = seen.into_inner().unwrap();
    assert_eq!(seen.first(), Some(&(2 * PIECE as u64)), "{seen:?}");
    assert_eq!(seen.last(), Some(&(bytes.len() as u64)), "{seen:?}");
    assert_eq!(seen.len(), 1 + 4, "three whole pieces and the short last one: {seen:?}");
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
    assert!(!part_file(&file).exists());

    // A file that is not the one described (here: the record's SHA-256 is
    // wrong) is thrown away, and the one there before stays.
    let wrong = octet_connect::app::AppRecord { sha256: "0".repeat(64), ..record.clone() };
    let refused = app.connect.app_fetch(&wrong, &file, |_, _| {}).await.unwrap_err();
    assert_eq!(refused, NOT_WHOLE);
    assert!(!part_file(&file).exists());
    assert_eq!(std::fs::read(&file).unwrap(), bytes);

    // A part of another file is not gone on with.
    let newer: Vec<u8> = b"Octet 1.6.0".repeat(50_000);
    drop_app(&server, "1.5.0");
    let record = keep_app(&server, "1.6.0", &newer);
    std::fs::write(part_file(&file), &bytes[..PIECE]).unwrap();
    let seen = Mutex::new(Vec::new());
    app.connect.app_fetch(&record, &file, |done, _| seen.lock().unwrap().push(done)).await.unwrap();
    assert_eq!(seen.into_inner().unwrap()[0], 0);
    assert_eq!(std::fs::read(&file).unwrap(), newer);

    // An older Connect (it does not say `app`): nothing is offered, at once.
    let old = Server::start_with("app-old-hub", |options| options.app = false).await;
    keep_app(&old, "1.6.0", &newer);
    let elsewhere = open(scratch("app-old"));
    elsewhere.connect.join(old.link(false).await, None).await.unwrap();
    elsewhere.up().await;
    let asked = Instant::now();
    assert_eq!(elsewhere.connect.app_held().await.unwrap(), None);
    assert!(asked.elapsed() < Duration::from_secs(1), "{:?}", asked.elapsed());

    // Not joined: said.
    let alone = open(scratch("app-alone"));
    assert_eq!(alone.connect.app_held().await.unwrap_err(), NOT_JOINED);

    alone.close();
    elsewhere.close();
    app.close();
    old.end().await;
    server.end().await;
}

// ───────────────────────── letting a device in ─────────────────────────

/// A Connect where a new device has to be let in after its pairing link.
async fn letting_in(name: &str, change: impl FnOnce(&mut octet_connect::HubOptions)) -> Server {
    let server = Server::start_with(name, change).await;
    assert_eq!(server.ask(Question::SetApproval { on: true }).await, Reply::Done);
    server
}

/// `K7QM-2XFD`: four letters or digits, a dash, four more.
fn a_code(code: &str) -> bool {
    code.len() == 9
        && code.chars().enumerate().all(|(at, c)| if at == 4 { c == '-' } else { c.is_ascii_alphanumeric() })
}

/// The device as Connect itself lists it, and what it waits with.
async fn on_the_hub(server: &Server, device: &str) -> Option<Device> {
    let Reply::Devices(devices) = server.ask(Question::Devices).await else { panic!() };
    devices.into_iter().find(|listed| listed.id == device)
}

#[tokio::test]
async fn a_device_that_has_to_wait_shows_its_code_and_goes_on_by_itself_once_let_in() {
    let server = letting_in("wait-hub", |_| {}).await;
    let app = open(scratch("wait"));

    // The code is known as the join answers; joined, but not in yet.
    let info = app.connect.join(server.link(false).await, Some("This PC".into())).await.unwrap();
    let code = info.code.clone().expect("the code, at once");
    assert!(a_code(&code), "{code}");
    let device = info.joined.clone().expect("joined, and waiting").device;
    until("it says it waits", || app.now().state == Phase::Waiting).await;
    let info = app.now();
    assert_eq!((info.code.as_deref(), info.why.clone(), info.refused.clone()), (Some(&*code), None, None));
    assert!(info.machines.is_empty() && info.asking.is_empty(), "{info:?}");
    // Connect shows the same code beside it.
    let waiting = on_the_hub(&server, &device).await.and_then(|listed| listed.waiting).expect("it waits");
    assert_eq!(
        (waiting.code.as_str(), waiting.rights, waiting.already_in),
        (&*code, Rights::Everything, false)
    );
    // What it may not do yet is said, as for any device that is not in.
    assert!(app.connect.devices().await.is_err());

    // Let in from the hub's computer: the app goes on by itself.
    assert_eq!(server.ask(Question::LetIn { device: device.clone() }).await, Reply::Done);
    until("it is in", || app.now().state == Phase::Up).await;
    let info = app.now();
    assert_eq!((info.code, info.rights, info.refused), (None, Some(Rights::Everything), None));
    assert_eq!(on_the_hub(&server, &device).await.and_then(|listed| listed.waiting), None);
    assert!(app.connect.devices().await.is_ok());
    // The code was never a secret, but it was never more than said either.
    assert!(app
        .seen
        .infos()
        .iter()
        .any(|seen| seen.state == Phase::Waiting && seen.code.as_deref() == Some(&*code)));

    app.close();
    server.end().await;
}

#[tokio::test]
async fn a_device_that_is_refused_is_told_why_and_keeps_nothing_of_that_connect() {
    let server = letting_in("refused-hub", |_| {}).await;
    let app = open(scratch("refused"));
    let info = app.connect.join(server.link(false).await, Some("This PC".into())).await.unwrap();
    let device = info.joined.unwrap().device;
    until("it waits", || app.now().state == Phase::Waiting).await;

    assert_eq!(server.ask(Question::Refuse { device: device.clone() }).await, Reply::Done);
    until("it was turned away", || app.now().refused.is_some()).await;
    let info = app.now();
    assert_eq!(info.refused.as_deref(), Some(octet_connect::hub::NOT_LET_IN));
    assert_eq!((info.joined, info.state, info.code), (None, Phase::None, None));
    assert_eq!(files::read_joined(&app.paths).unwrap(), None);
    assert_eq!(secrets::connect_key(&app.paths, "device"), None);
    assert_eq!(on_the_hub(&server, &device).await, None, "Connect forgot it too");
    // Never shown as a line that went wrong.
    assert!(app.seen.infos().iter().all(|seen| seen.state != Phase::Stopped), "{:?}", app.seen.infos());
    // Said until it joins again; then it waits with a new code.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(app.connect.info().await.refused.as_deref(), Some(octet_connect::hub::NOT_LET_IN));
    let again = app.connect.join(server.link(false).await, Some("This PC".into())).await.unwrap();
    assert_eq!(again.refused, None);
    assert!(again.code.is_some());

    app.close();
    server.end().await;
}

#[tokio::test]
async fn a_device_nobody_lets_in_in_time_is_told_so() {
    let server = letting_in("late-hub", |options| options.let_in_life = Duration::from_millis(1500)).await;
    let app = open(scratch("late"));
    app.connect.join(server.link(false).await, None).await.unwrap();
    until("it waits", || app.now().state == Phase::Waiting).await;
    until("it was turned away", || app.now().refused.is_some()).await;
    let info = app.now();
    assert_eq!(info.refused.as_deref(), Some(octet_connect::hub::LET_IN_TOO_LATE));
    assert_eq!((info.joined, info.code), (None, None));
    assert_eq!(files::read_joined(&app.paths).unwrap(), None);
    assert_eq!(secrets::connect_key(&app.paths, "device"), None);
    app.close();
    server.end().await;
}

#[tokio::test]
async fn cancelling_while_it_waits_forgets_that_connect_here_at_once() {
    let server = letting_in("cancel-hub", |_| {}).await;
    let app = open(scratch("cancel"));
    app.connect.join(server.link(false).await, None).await.unwrap();
    until("it waits", || app.now().state == Phase::Waiting).await;
    let asked = Instant::now();
    assert_eq!(app.connect.leave().await.unwrap(), ConnectInfo::default());
    assert!(asked.elapsed() < Duration::from_secs(2), "{:?}", asked.elapsed());
    assert_eq!(files::read_joined(&app.paths).unwrap(), None);
    assert_eq!(secrets::connect_key(&app.paths, "device"), None);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(app.now(), ConnectInfo::default(), "nothing comes back, and nothing is said to be refused");
    app.close();
    server.end().await;
}

#[tokio::test]
async fn devices_that_ask_reach_a_window_that_may_do_everything_and_are_let_in_or_refused_from_it() {
    let server = Server::start("asking-hub").await;
    let app = open(scratch("asking"));
    app.connect.join(server.link(false).await, Some("This PC".into())).await.unwrap();
    app.up().await;
    let looking = open(scratch("asking-look"));
    looking.connect.join(server.link(true).await, Some("Guest".into())).await.unwrap();
    looking.up().await;
    assert_eq!(server.ask(Question::SetApproval { on: true }).await, Reply::Done);

    // One asks: the window that may do everything hears it, with its code.
    let laptop = open(scratch("asking-laptop"));
    let asked = laptop.connect.join(server.link(false).await, Some("Laptop".into())).await.unwrap();
    let laptop_id = asked.joined.clone().unwrap().device;
    until("it is heard", || app.now().asking.len() == 1).await;
    let heard = app.now().asking[0].clone();
    assert_eq!(
        (heard.device.as_str(), heard.name.as_str(), heard.machine, heard.rights, heard.already_in),
        (&*laptop_id, "Laptop", true, Rights::Everything, false)
    );
    assert_eq!(Some(heard.code.clone()), asked.code);
    // A second one queues behind it, the first one first.
    let tablet = open(scratch("asking-tablet"));
    let tablet_id = tablet
        .connect
        .join(server.link(true).await, Some("Tablet".into()))
        .await
        .unwrap()
        .joined
        .unwrap()
        .device;
    until("both are heard", || app.now().asking.len() == 2).await;
    let order: Vec<String> = app.now().asking.iter().map(|asking| asking.name.clone()).collect();
    assert_eq!(order, ["Laptop", "Tablet"]);
    assert_eq!(app.now().asking[1].rights, Rights::Look);
    // A window that may only look hears nothing, and may not decide.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(looking.now().asking.is_empty());
    let refused = looking.connect.let_in(laptop_id.clone()).await.unwrap_err();
    assert!(refused.contains("may only look"), "{refused}");
    assert!(looking.connect.refuse(laptop_id.clone()).await.is_err());
    // (Nor does a device that waits itself.)
    assert!(laptop.now().asking.is_empty());

    // Let in from the window: the list comes back, and the request goes.
    let devices = app.connect.let_in(laptop_id.clone()).await.unwrap();
    let listed = devices.iter().find(|device| device.id == laptop_id).expect("listed");
    assert_eq!(listed.waiting, None);
    assert!(devices.iter().any(|device| device.id == tablet_id && device.waiting.is_some()), "{devices:?}");
    until("it is in", || laptop.now().state == Phase::Up).await;
    until("only the other one asks", || app.now().asking.len() == 1).await;
    assert_eq!(app.now().asking[0].device, tablet_id);
    // Asking for one that does not wait: Connect's sentence.
    assert!(!app.connect.let_in(laptop_id.clone()).await.unwrap_err().is_empty());

    // Refused from the window: it goes, and that device is told.
    let devices = app.connect.refuse(tablet_id.clone()).await.unwrap();
    assert!(devices.iter().all(|device| device.id != tablet_id), "{devices:?}");
    until("nobody asks", || app.now().asking.is_empty()).await;
    until("it was turned away", || tablet.now().refused.is_some()).await;
    assert_eq!(tablet.now().joined, None);

    // Not joined: said.
    let alone = open(scratch("asking-alone"));
    assert_eq!(alone.connect.let_in(laptop_id.clone()).await.unwrap_err(), NOT_JOINED);
    assert_eq!(alone.connect.refuse(laptop_id).await.unwrap_err(), NOT_JOINED);

    alone.close();
    tablet.close();
    laptop.close();
    looking.close();
    app.close();
    server.end().await;
}

#[tokio::test]
async fn how_new_devices_come_in_is_said_where_it_is_known() {
    let server = letting_in("gate-hub", |_| {}).await;
    let app = open(scratch("gate"));
    // (Let in by the hub's computer: approval is on.)
    let device = app.connect.join(server.link(false).await, None).await.unwrap().joined.unwrap().device;
    server.ask(Question::LetIn { device }).await;
    app.up().await;

    // Not the hub's computer: Connect said in its welcome how it lets
    // devices in; the refused tries are known too, for a device that may do
    // everything.
    let Reply::Status(status) = server.ask(Question::Status).await else { panic!() };
    let gate = app.connect.gate().await.unwrap();
    assert_eq!((gate.approval, gate.public), (Some(true), Some(false)));
    assert_eq!(gate.tries, status.tries);
    assert!(gate.tries.is_some());
    assert_eq!(app.now().letting_in, Some(HubGate { approval: true, public: false }));
    // The hub's computer itself knows it from its own line.
    let here = Disk(server.paths.clone()).gate().await.unwrap();
    assert_eq!((here.approval, here.public), (Some(true), Some(false)));

    // A device that may only look: how devices come in, and no tries.
    let pairing = app.connect.pair(true).await.unwrap();
    let looking = open(scratch("gate-look"));
    let device = looking.connect.join(pairing.link, None).await.unwrap().joined.unwrap().device;
    server.ask(Question::LetIn { device }).await;
    looking.up().await;
    let seen = looking.connect.gate().await.unwrap();
    assert_eq!(seen, Gate { approval: Some(true), public: Some(false), tries: None });

    // Changed on the hub while they are connected: both are told, and the
    // page hears it (its `ConnectInfo` changes, and it asks again).
    let told_before = looking.seen.infos().len();
    let public = Question::SetAddress { address: server.address(), tailscale: None, public: Some(true) };
    assert_eq!(server.ask(public).await, Reply::Done);
    let now = Some(HubGate { approval: true, public: true });
    until("the window is told", || app.now().letting_in == now).await;
    until("the looking one is told", || looking.now().letting_in == now).await;
    assert!(looking.seen.infos().len() > told_before);
    assert_eq!(looking.connect.gate().await.unwrap().public, Some(true));

    // Not joined: said.
    let alone = open(scratch("gate-alone"));
    assert_eq!(alone.connect.gate().await.unwrap_err(), NOT_JOINED);

    alone.close();
    looking.close();
    app.close();
    server.end().await;
}

// ───────────────────────── a line that only listens for alerts ─────────────────────────

/// Everything a listening line heard, in order.
#[derive(Clone, Default)]
struct Heard(Arc<std::sync::Mutex<Vec<crate::listen::Heard>>>);

impl Heard {
    fn hand(&self) -> impl Fn(crate::listen::Heard) + Send + Sync + 'static {
        let heard = self.0.clone();
        move |said| heard.lock().unwrap().push(said)
    }

    fn all(&self) -> Vec<crate::listen::Heard> {
        self.0.lock().unwrap().clone()
    }

    fn alerts(&self) -> Vec<octet_connect::Alert> {
        self.all()
            .into_iter()
            .filter_map(|said| match said {
                crate::listen::Heard::Alert(alert) => Some(alert),
                _ => None,
            })
            .collect()
    }
}

#[tokio::test]
async fn a_listening_line_hands_on_every_alert_and_says_when_it_stops() {
    use crate::listen::{listen, Heard as Said};
    let mut server = Server::start("listen-hub").await;
    let machine = Member::join(&server, "Server", true).await;
    let phone = Member::join(&server, "Phone", false).await;
    let tablet = Member::join(&server, "Tablet", false).await;
    let mut options = SessionOptions::new(&machine.joined, machine.key.clone(), Kind::Machine);
    quick(&mut options);
    let session = Session::start(options).unwrap();
    session.up().await.unwrap();

    let (on_phone, on_tablet) = (Heard::default(), Heard::default());
    let quick: Tune = Arc::new(quick);
    let phone_line = listen(&phone.joined, phone.key.clone(), Some(quick.clone()), on_phone.hand()).unwrap();
    let tablet_line = listen(&tablet.joined, tablet.key.clone(), Some(quick), on_tablet.hand()).unwrap();
    until("both lines are up", || on_phone.all() == [Said::Up] && on_tablet.all() == [Said::Up]).await;
    assert!(matches!(phone_line.now(), State::Up { .. }));

    session.alert(
        Some("t_1".into()),
        "Finished: Plant the beans".into(),
        "The AI is done and waiting for you.".into(),
    );
    session.alert(None, "Out of usage".into(), "Claude ran out of usage.".into());
    until("both alerts arrive", || on_phone.alerts().len() == 2 && on_tablet.alerts().len() == 2).await;
    let first = &on_phone.alerts()[0];
    assert_eq!((first.machine.as_str(), first.name.as_str()), (machine.id().as_str(), "Server"));
    assert_eq!((first.thread.as_deref(), first.title.as_str()), (Some("t_1"), "Finished: Plant the beans"));
    assert_eq!(on_phone.alerts()[1].thread, None);
    // Probing a line that is up changes nothing.
    phone_line.probe();

    // Removed at Connect: the line stops for good, and says so once.
    assert_eq!(server.ask(Question::Remove { device: phone.id() }).await, Reply::Done);
    until("the phone's line stops", || on_phone.all().iter().any(|said| matches!(said, Said::Stopped(_))))
        .await;
    // Connect goes away: the other line is down, and keeps trying.
    server.stop().await;
    until("the tablet's line is down", || on_tablet.all().iter().any(|said| matches!(said, Said::Down(_))))
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(on_phone.all().iter().filter(|said| matches!(said, Said::Stopped(_))).count(), 1);
    assert!(!matches!(tablet_line.now(), State::Stopped { .. }));
    drop((phone_line, tablet_line, session));
    server.end().await;
}

// ───────────────────────── copying a project to another machine ─────────────────────────

#[tokio::test]
async fn a_project_goes_to_another_machine_in_pieces_and_a_cut_line_sends_none_twice() {
    use std::sync::atomic::AtomicBool;

    use crate::elsewhere::{send_project, PIECE_BYTES};
    use octet_core::proto::ProjectSent;

    let server = Server::start("project-send-hub").await;
    let machine = Pretend::join(&server, "Server").await;
    machine.engine().cut_at = Some(1);
    let app = open(scratch("project-send"));
    app.connect.join(server.link(false).await, None).await.unwrap();
    app.reaches(&machine.id()).await;

    let to = app.connect.elsewhere(Some(machine.id())).await.unwrap().expect("another computer");
    let bytes: Vec<u8> =
        (0..(2 * PIECE_BYTES + 1000) as u32).map(|n| (n.wrapping_mul(13) % 251) as u8).collect();
    let file = app.paths.root().join("pack-1");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, &bytes).unwrap();
    let about = ProjectSent {
        name: "garden".into(),
        git: true,
        branch: Some("main".into()),
        size: bytes.len() as u64,
        ..Default::default()
    };
    let into = Some(PathBuf::from("/srv/work/garden"));
    let stop = AtomicBool::new(false);
    let dest = send_project(&app.connect, &to, "take1", &about, into.clone(), &file, &stop).await.unwrap();
    assert_eq!(dest, PathBuf::from("/srv/work/garden"));

    {
        let engine = machine.engine();
        let (got_about, got_into, got_bytes) = engine.projects.get("take1").expect("project arrived");
        assert_eq!(got_about, &about);
        assert_eq!(got_into, &into);
        assert_eq!(got_bytes, &bytes);

        let pieces = bytes.len().div_ceil(PIECE_BYTES);
        assert_eq!(pieces, 3);
        assert_eq!(engine.taken.len(), pieces);
        assert!(engine.taken.values().all(|times| *times == 1), "{:?}", engine.taken);
        let again: Vec<u32> =
            engine.arrived.iter().filter(|(_, times)| **times > 1).map(|((_, index), _)| *index).collect();
        assert_eq!(again, [1], "only the piece the line was cut at was sent again");

        let takes: Vec<_> = engine
            .asked
            .iter()
            .filter_map(|req| match req {
                Request::ProjectTake { index, about, into, .. } => {
                    Some((*index, about.is_some(), into.is_some()))
                }
                _ => None,
            })
            .collect();
        assert!(!takes.is_empty());
        for (index, has_about, has_into) in takes {
            assert_eq!(has_about, index == 0, "only piece 0 carries about (index {index})");
            assert_eq!(has_into, index == 0, "only piece 0 carries into (index {index})");
        }
    }

    let told = app.seen.uploads();
    let progress: Vec<_> = told.iter().filter(|(id, ..)| id == "take1").collect();
    assert!(progress.windows(2).all(|pair| pair[0].1 <= pair[1].1));
    let size = bytes.len() as u64;
    assert_eq!(progress.last().map(|(_, sent, of)| (*sent, *of)), Some((size, size)));

    app.close();
    drop(machine);
    server.end().await;
}

#[tokio::test]
async fn a_copy_that_is_stopped_is_given_up_there() {
    use std::sync::atomic::{AtomicBool, Ordering};

    use crate::elsewhere::{send_project, PIECE_BYTES, SEND_STOPPED};
    use octet_core::proto::ProjectSent;

    let server = Server::start("project-stop-hub").await;
    let machine = Pretend::join(&server, "Server").await;
    let app = open(scratch("project-stop"));
    app.connect.join(server.link(false).await, None).await.unwrap();
    app.reaches(&machine.id()).await;

    let to = app.connect.elsewhere(Some(machine.id())).await.unwrap().expect("another computer");
    let bytes: Vec<u8> = (0..(2 * PIECE_BYTES + 1000) as u32).map(|n| (n % 241) as u8).collect();
    let file = app.paths.root().join("pack-stop");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, &bytes).unwrap();
    let about = ProjectSent { name: "garden".into(), size: bytes.len() as u64, ..Default::default() };

    // Stopped before the first piece: cancelled there, no ProjectTake sent.
    let stop_before = AtomicBool::new(true);
    let err = send_project(&app.connect, &to, "stop0", &about, None, &file, &stop_before).await.unwrap_err();
    assert_eq!(err, SEND_STOPPED);
    {
        let engine = machine.engine();
        assert_eq!(engine.cancelled, ["stop0"]);
        assert!(!engine.asked.iter().any(|req| matches!(req, Request::ProjectTake { .. })));
    }

    // Stopped after piece 0: cancelled there, no piece after piece 0 sent.
    let stop_mid = Arc::new(AtomicBool::new(false));
    let trigger = stop_mid.clone();
    machine.engine().on_take = Some(Arc::new(move |id, index| {
        if id == "stop1" && index == 0 {
            trigger.store(true, Ordering::Release);
        }
    }));
    let err = send_project(&app.connect, &to, "stop1", &about, None, &file, &stop_mid).await.unwrap_err();
    assert_eq!(err, SEND_STOPPED);
    {
        let engine = machine.engine();
        assert!(engine.cancelled.iter().any(|id| id == "stop1"));
        assert!(!engine.projects.contains_key("stop1"));
        let sent_indices: Vec<u32> = engine
            .asked
            .iter()
            .filter_map(|req| match req {
                Request::ProjectTake { id, index, .. } if id == "stop1" => Some(*index),
                _ => None,
            })
            .collect();
        assert_eq!(sent_indices, [0], "no piece after the stop was sent");
    }

    app.close();
    drop(machine);
    server.end().await;
}

#[tokio::test]
async fn a_pack_that_is_not_as_it_was_made_is_not_sent() {
    use std::sync::atomic::AtomicBool;

    use crate::elsewhere::send_project;
    use octet_core::proto::ProjectSent;

    let server = Server::start("project-mismatch-hub").await;
    let machine = Pretend::join(&server, "Server").await;
    let app = open(scratch("project-mismatch"));
    app.connect.join(server.link(false).await, None).await.unwrap();
    app.reaches(&machine.id()).await;

    let to = app.connect.elsewhere(Some(machine.id())).await.unwrap().expect("another computer");
    let file = app.paths.root().join("pack-short");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"short").unwrap();

    let stop = AtomicBool::new(false);
    let about = ProjectSent { name: "garden".into(), size: 999, ..Default::default() };
    let expected = "The packed copy of garden is no longer as it was made, so it was not sent. Try again.";
    let asked = machine.engine().asked.len();

    let err = send_project(&app.connect, &to, "t1", &about, None, &file, &stop).await.unwrap_err();
    assert_eq!(err, expected);

    let missing = app.paths.root().join("pack-missing");
    let err = send_project(&app.connect, &to, "t2", &about, None, &missing, &stop).await.unwrap_err();
    assert_eq!(err, expected);
    assert_eq!(machine.engine().asked.len(), asked, "nothing went to the machine");

    app.close();
    drop(machine);
    server.end().await;
}

#[tokio::test]
async fn what_is_too_big_is_not_sent() {
    use std::sync::atomic::AtomicBool;

    use crate::elsewhere::send_project;
    use octet_core::proto::{ProjectSent, PROJECT_SEND_MOST};

    let server = Server::start("project-big-hub").await;
    let machine = Pretend::join(&server, "Server").await;
    let app = open(scratch("project-big"));
    app.connect.join(server.link(false).await, None).await.unwrap();
    app.reaches(&machine.id()).await;

    let to = app.connect.elsewhere(Some(machine.id())).await.unwrap().expect("another computer");
    let file = app.paths.root().join("pack-big");
    let stop = AtomicBool::new(false);
    let about = ProjectSent { name: "giant".into(), size: PROJECT_SEND_MOST + 1, ..Default::default() };
    let asked = machine.engine().asked.len();

    let err = send_project(&app.connect, &to, "t1", &about, None, &file, &stop).await.unwrap_err();
    assert_eq!(err, "giant is larger than 2 GB, which is the most that can be copied to another computer.");
    assert_eq!(machine.engine().asked.len(), asked, "nothing went to the machine");

    app.close();
    drop(machine);
    server.end().await;
}

#[tokio::test]
async fn the_engines_refusal_comes_back_as_it_is() {
    use std::sync::atomic::AtomicBool;

    use crate::elsewhere::send_project;
    use octet_core::proto::ProjectSent;

    let server = Server::start("project-refuse-hub").await;
    let machine = Pretend::join(&server, "Server").await;
    machine.engine().refuse = Some("There is already a folder called garden there.".into());
    let app = open(scratch("project-refuse"));
    app.connect.join(server.link(false).await, None).await.unwrap();
    app.reaches(&machine.id()).await;

    let to = app.connect.elsewhere(Some(machine.id())).await.unwrap().expect("another computer");
    let file = app.paths.root().join("pack-refuse");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"bundle").unwrap();
    let about = ProjectSent { name: "garden".into(), size: 6, ..Default::default() };
    let stop = AtomicBool::new(false);

    let err = send_project(&app.connect, &to, "t1", &about, None, &file, &stop).await.unwrap_err();
    assert_eq!(err, "There is already a folder called garden there.");

    app.close();
    drop(machine);
    server.end().await;
}

#[test]
fn takes_projects_and_too_old_for_projects() {
    use crate::elsewhere::{takes_projects, too_old_for_projects};

    assert!(!takes_projects(&[]));
    assert!(!takes_projects(&["attachments".into(), "folders".into()]));
    assert!(takes_projects(&["attachments".into(), "project_send".into()]));
    assert_eq!(
        too_old_for_projects("Work PC"),
        "Work PC runs an older Octet that cannot take a project from another computer. Update Octet there."
    );
}

#[tokio::test]
async fn a_stop_is_heard_while_a_piece_waits() {
    use std::sync::atomic::{AtomicBool, Ordering};

    use crate::elsewhere::{send_project, SEND_STOPPED};
    use octet_core::proto::ProjectSent;

    let server = Server::start("project-silent-stop-hub").await;
    let machine = Pretend::join(&server, "Server").await;
    machine.engine().silent = true;
    let app = open(scratch("project-silent-stop"));
    app.connect.join(server.link(false).await, None).await.unwrap();
    app.reaches(&machine.id()).await;

    let to = app.connect.elsewhere(Some(machine.id())).await.unwrap().expect("another computer");
    let file = app.paths.root().join("pack-silent");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"bundle-bytes").unwrap();
    let about = ProjectSent { name: "garden".into(), size: 12, ..Default::default() };

    let stop = Arc::new(AtomicBool::new(false));
    let connect = app.connect.clone();
    let flag = stop.clone();
    let task =
        tokio::spawn(async move { send_project(&connect, &to, "silent1", &about, None, &file, &flag).await });

    tokio::time::sleep(Duration::from_millis(300)).await;
    stop.store(true, Ordering::Release);

    let err = tokio::time::timeout(Duration::from_secs(8), task)
        .await
        .expect("stopped copy returns within 8 s")
        .expect("task did not panic")
        .unwrap_err();
    assert_eq!(err, SEND_STOPPED);

    {
        let engine = machine.engine();
        assert!(
            engine
                .asked
                .iter()
                .any(|req| matches!(req, Request::ProjectTake { id, index: 0, .. } if id == "silent1")),
            "piece 0 reached the silent engine"
        );
        assert!(
            engine
                .asked
                .iter()
                .any(|req| matches!(req, Request::ProjectCloneCancel { id } if id == "silent1")),
            "cancel reached the silent engine"
        );
    }

    app.close();
    drop(machine);
    server.end().await;
}
