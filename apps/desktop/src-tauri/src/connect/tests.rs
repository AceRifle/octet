//! The app's own glue to Connect, against the scratch Connect of
//! `octet-window` (a hub here on 127.0.0.1, pretend machines, scratch homes
//! with keys in files; no internet, no real key store): where this
//! computer's place is kept ([`Disk`]), and files read from this
//! computer's disk for a thread on another machine (`attach.rs`). The rest
//! of the window's side is tested in `octet-window` itself.

use std::sync::Arc;

use octet_accounts::connect::CANNOT_LEAVE_ITSELF;
use octet_accounts::secrets;
use octet_connect::files::{self, Joined};
use octet_connect::link::{self, LinkStatus};
use octet_core::proto::ProjectSent;
use octet_window::elsewhere::{too_old_for_projects, PIECE_BYTES, SEND_STOPPED};
use octet_window::testing::{b64, done, png, scratch, status, until, App, Pretend, Server};
use octet_window::{ConnectInfo, Membership, Reading};

use super::Disk;
use crate::attach::{send_files, AttachSource, Handed};
use crate::project_send::{send_pack, Sending};

/// A window on a scratch home, its place kept as the app keeps it.
fn open(paths: octet_core::paths::Paths) -> App {
    App::open(paths.clone(), Arc::new(Disk::new(paths)))
}

#[tokio::test]
async fn this_computers_place_is_kept_where_octet_connect_join_keeps_it() {
    let server = Server::start("desktop-disk-hub").await;
    let machine = Pretend::join(&server, "Server").await;
    let paths = scratch("desktop-disk");
    let disk = Disk::new(paths.clone());
    // Not joined: nothing is kept, and nothing is read.
    assert_eq!(disk.joined(), Ok(None));
    assert!(disk.key().is_none() && !disk.hub_here() && disk.link_status().is_none());

    let app = open(paths.clone());
    let info = app.connect.join(server.link(false).await, Some(" This PC ".into())).await.unwrap();
    let device = info.joined.expect("joined").device;
    // As `octet connect join` keeps it: `joined.json`, as a computer that
    // runs threads, and the key in the key store (a file of the scratch home).
    let joined = files::read_joined(&paths).unwrap().expect("joined.json is written");
    assert_eq!(
        (joined.device.as_str(), joined.name.as_str(), joined.machine),
        (device.as_str(), "This PC", true)
    );
    assert_eq!(disk.joined(), Ok(Some(joined.clone())));
    let key = secrets::connect_key(&paths, "device").expect("the key is kept");
    assert_eq!(disk.key().map(|key| key.to_text()), Some(key));
    assert!(paths.root().join("keys").join(".connect-device").is_file());
    assert_eq!(disk.may_leave(&joined), Ok(()));
    // The session runs with that key: the other machine is reached.
    app.reaches(&machine.id()).await;
    assert_eq!(done(app.connect.request(status(), Some(machine.id())).await), "Server did it");
    // What this computer's link writes about itself is what is read.
    let said = LinkStatus {
        pid: std::process::id(),
        state: "up".into(),
        why: None,
        code: None,
        since: chrono::Utc::now(),
        device: device.clone(),
        shared: None,
    };
    std::fs::write(link::status_file(&paths), serde_json::to_string(&said).unwrap()).unwrap();
    assert_eq!(disk.link_status().map(|status| (status.device, status.state)), Some((device, "up".into())));

    // Leaving: Connect forgets the device; the file, the key and the
    // link's status go.
    assert_eq!(app.connect.leave().await.unwrap(), ConnectInfo::default());
    assert_eq!(disk.joined(), Ok(None));
    assert!(disk.key().is_none() && disk.link_status().is_none());
    assert_eq!(server.device_names().await, ["Server"]);
    app.close();

    // On the computer Connect itself runs on: it is said, and leaving is
    // refused with the sentence of the command line.
    let own = Disk::new(server.paths.clone());
    assert!(own.hub_here());
    let there = Joined { hub_key: server.key.public(), ..joined };
    assert_eq!(own.may_leave(&there), Err(CANNOT_LEAVE_ITSELF.to_string()));

    drop(machine);
    server.end().await;
}

#[tokio::test]
async fn files_go_to_another_machine_in_pieces_and_a_cut_line_sends_none_twice() {
    let server = Server::start("attach-hub").await;
    let machine = Pretend::join(&server, "Server").await;
    machine.engine().cut_at = Some(5);
    let app = open(scratch("attach"));
    app.connect.join(server.link(false).await, None).await.unwrap();
    app.reaches(&machine.id()).await;

    let folder = app.paths.root().join("elsewhere");
    std::fs::create_dir_all(&folder).unwrap();
    let big = folder.join("photos.zip");
    let bytes: Vec<u8> = (0..3 * 1024 * 1024 + 1234_u32).map(|n| (n.wrapping_mul(7) % 253) as u8).collect();
    std::fs::write(&big, &bytes).unwrap();
    let handed = Arc::new(Handed::default());
    handed.note(std::slice::from_ref(&big));
    let files = vec![
        AttachSource { id: Some("f1".into()), path: Some(big.clone()), ..Default::default() },
        AttachSource {
            id: Some("f2".into()),
            name: Some("note.txt".into()),
            data: Some(b64(b"hello")),
            ..Default::default()
        },
    ];
    let there = send_files(&app.paths, &handed, &app.connect, Some(machine.id()), files).await.unwrap();
    assert_eq!(there.len(), 2);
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

    // Only what the user handed to this window is read.
    let secret = folder.join("id_rsa");
    std::fs::write(&secret, "a private key").unwrap();
    let asked = vec![AttachSource { path: Some(secret.clone()), ..Default::default() }];
    let refused = send_files(&app.paths, &handed, &app.connect, Some(machine.id()), asked).await.unwrap_err();
    assert!(refused.contains("was not handed to Octet"), "{refused}");
    // Nothing larger than the engine takes.
    let huge = folder.join("huge.bin");
    std::fs::File::create(&huge).unwrap().set_len(octet_core::proto::ATTACHMENT_MOST + 1).unwrap();
    handed.note(std::slice::from_ref(&huge));
    let asked = vec![AttachSource { path: Some(huge), ..Default::default() }];
    let refused = send_files(&app.paths, &handed, &app.connect, Some(machine.id()), asked).await.unwrap_err();
    assert!(refused.contains("larger than 25 MB"), "{refused}");

    // This computer's own thread: a path stays, data is saved here.
    let asked = vec![
        AttachSource { path: Some(big.clone()), ..Default::default() },
        AttachSource { name: Some("shot.png".into()), data: Some(b64(&png(64))), ..Default::default() },
    ];
    let here = send_files(&app.paths, &handed, &app.connect, None, asked).await.unwrap();
    assert_eq!(here[0], big);
    assert!(here[1].starts_with(app.paths.attachments_dir()), "{}", here[1].display());

    app.close();
    drop(machine);
    server.end().await;
}

#[tokio::test]
async fn a_file_is_not_sent_to_connects_copy_of_a_machine() {
    let server = Server::start("desktop-copy-hub").await;
    let mut machine = Pretend::mirrored(&server, "Server").await;
    let app = open(scratch("desktop-copy"));
    app.connect.join(server.link(false).await, None).await.unwrap();
    app.reaches(&machine.id()).await;
    until("Connect holds a copy of it", || app.machine(&machine.id()).is_some_and(|known| known.copy)).await;

    // Off: the line reads Connect's copy.
    machine.off();
    until("the line reads the copy", || {
        app.machine(&machine.id()).is_some_and(|known| known.reading == Some(Reading::Copy))
    })
    .await;
    // A file is not sent to a copy: its own sentence.
    let handed = Arc::new(Handed::default());
    let pasted = AttachSource { name: Some("a.txt".into()), data: Some(b64(b"x")), ..Default::default() };
    let refused =
        send_files(&app.paths, &handed, &app.connect, Some(machine.id()), vec![pasted]).await.unwrap_err();
    assert_eq!(refused, "Server is off. Connect's copy of its conversations can only be read.");

    app.close();
    drop(machine);
    server.end().await;
}

#[tokio::test]
async fn a_pack_is_sent_to_another_computer_and_only_a_pack() {
    let server = Server::start("desktop-send-pack-hub").await;
    let machine = Pretend::join(&server, "Server").await;
    let mut old = Pretend::join(&server, "Old PC").await;
    old.off();
    old.capabilities = Some(vec!["attachments".into()]);
    old.on();

    let app = open(scratch("desktop-send-pack"));
    let joined = app.connect.join(server.link(false).await, None).await.unwrap().joined.unwrap();
    app.reaches(&machine.id()).await;
    app.reaches(&old.id()).await;

    let bytes: Vec<u8> = (0..(PIECE_BYTES + 500) as u32).map(|n| (n.wrapping_mul(5) % 251) as u8).collect();
    let pack_file = app.paths.project_pack_file("pk1");
    std::fs::create_dir_all(pack_file.parent().unwrap()).unwrap();
    std::fs::write(&pack_file, &bytes).unwrap();
    let about =
        ProjectSent { name: "notes".into(), git: true, size: bytes.len() as u64, ..Default::default() };
    let sending = Arc::new(Sending::default());

    let dest = send_pack(
        &app.paths,
        &sending,
        &app.connect,
        machine.id(),
        "pk1".into(),
        "take1".into(),
        about.clone(),
        None,
    )
    .await
    .unwrap();
    assert_eq!(dest, std::path::PathBuf::from("/srv/projects/notes"));
    {
        let engine = machine.engine();
        let (got_about, got_into, got_bytes) = engine.projects.get("take1").expect("project arrived");
        assert_eq!(got_about, &about);
        assert_eq!(got_into, &None);
        assert_eq!(got_bytes, &bytes);
    }

    // Only plain ids are accepted.
    for (pack, take) in [("../x", "take2"), ("pk1", "a/b")] {
        let err = send_pack(
            &app.paths,
            &sending,
            &app.connect,
            machine.id(),
            pack.into(),
            take.into(),
            about.clone(),
            None,
        )
        .await
        .unwrap_err();
        assert_eq!(err, "That is not a copy this window can send.");
    }

    // This computer itself is refused.
    let err = send_pack(
        &app.paths,
        &sending,
        &app.connect,
        joined.device,
        "pk1".into(),
        "take3".into(),
        about.clone(),
        None,
    )
    .await
    .unwrap_err();
    assert_eq!(err, "A project is copied to another computer of yours, not to this one.");

    // A machine without `project_send` gets `too_old_for_projects`.
    let err =
        send_pack(&app.paths, &sending, &app.connect, old.id(), "pk1".into(), "take4".into(), about, None)
            .await
            .unwrap_err();
    assert_eq!(err, too_old_for_projects("Old PC"));

    app.close();
    drop((machine, old));
    server.end().await;
}

#[tokio::test]
async fn stopping_a_copy_this_window_sends() {
    let server = Server::start("desktop-send-stop-hub").await;
    let machine = Pretend::join(&server, "Server").await;
    let app = open(scratch("desktop-send-stop"));
    app.connect.join(server.link(false).await, None).await.unwrap();
    app.reaches(&machine.id()).await;

    let bytes: Vec<u8> =
        (0..(2 * PIECE_BYTES + 500) as u32).map(|n| (n.wrapping_mul(11) % 251) as u8).collect();
    let pack_file = app.paths.project_pack_file("pk1");
    std::fs::create_dir_all(pack_file.parent().unwrap()).unwrap();
    std::fs::write(&pack_file, &bytes).unwrap();
    let about = ProjectSent { name: "notes".into(), size: bytes.len() as u64, ..Default::default() };

    let sending = Arc::new(Sending::default());
    let stopper = sending.clone();
    machine.engine().on_take = Some(Arc::new(move |id, index| {
        if id == "take1" && index == 0 {
            stopper.stop("take1");
        }
    }));

    let err = send_pack(
        &app.paths,
        &sending,
        &app.connect,
        machine.id(),
        "pk1".into(),
        "take1".into(),
        about.clone(),
        None,
    )
    .await
    .unwrap_err();
    assert_eq!(err, SEND_STOPPED);
    assert!(machine.engine().cancelled.iter().any(|id| id == "take1"));

    // The flag was taken out when sending ended, so the same `take` can be sent again.
    machine.engine().on_take = None;
    let dest = send_pack(
        &app.paths,
        &sending,
        &app.connect,
        machine.id(),
        "pk1".into(),
        "take1".into(),
        about,
        None,
    )
    .await
    .unwrap();
    assert_eq!(dest, std::path::PathBuf::from("/srv/projects/notes"));
    assert_eq!(machine.engine().projects.get("take1").map(|(_, _, b)| b.as_slice()), Some(bytes.as_slice()));

    app.close();
    drop(machine);
    server.end().await;
}
