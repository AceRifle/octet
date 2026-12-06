//! What a window on another machine needs from this one: putting a file
//! here to attach it (`AttachmentPut`), fetching a file a thread names
//! (`AttachmentGet`), and continuing a conversation that was read
//! elsewhere as a new thread here (`ThreadAdopt`). Everything runs in a
//! scratch home against the fake agent.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use common::*;
use octet_core::event::{Event, EventKind};
use octet_core::model::Attachment;
use octet_core::proto::{AdoptedMessage, Request, Response, ATTACHMENT_GET_PIECE, ATTACHMENT_MOST};

/// Uploads that go quiet are deleted after this long here (ten minutes
/// otherwise). Every harness of this file starts with it.
const QUIET: (&str, &str) = ("OCTET_UPLOAD_QUIET_SECS", "4");

const NOT_PART: &str = "That file is not part of this thread.";

async fn start(name: &str) -> Harness {
    Harness::start_with(name, &[QUIET]).await
}

fn encode(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Some bytes that are not all the same.
fn content(len: usize) -> Vec<u8> {
    (0..len).map(|at| (at * 7 % 251) as u8).collect()
}

/// What is being put together right now.
fn incoming(h: &Harness) -> Vec<String> {
    match std::fs::read_dir(h.paths.attachments_incoming_dir()) {
        Ok(entries) => {
            entries.flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).collect()
        }
        Err(_) => Vec::new(),
    }
}

/// Every file under `dir`.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(files_under(&path));
        } else {
            out.push(path);
        }
    }
    out
}

fn month_dir(h: &Harness) -> PathBuf {
    h.paths.attachments_dir().join(chrono::Local::now().format("%Y-%m").to_string())
}

/// Put `bytes` here in pieces of the size a window uses.
async fn put_all(
    client: &octet_engine::Client,
    id: &str,
    name: &str,
    bytes: &[u8],
) -> anyhow::Result<PathBuf> {
    let pieces: Vec<&[u8]> = bytes.chunks(ATTACHMENT_GET_PIECE).collect();
    let count = pieces.len().max(1);
    let mut place = None;
    for index in 0..count {
        let piece = pieces.get(index).copied().unwrap_or_default();
        place = client.attachment_put(id, name, index as u32, index + 1 == count, encode(piece)).await?;
    }
    Ok(place.expect("the last piece says where the file went"))
}

/// A file fetched whole, piece by piece.
async fn get_all(client: &octet_engine::Client, thread: &str, path: &Path) -> anyhow::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    loop {
        let (data, size, last) = client.attachment_get(thread, path, bytes.len() as u64).await?;
        let piece = base64::engine::general_purpose::STANDARD.decode(data).unwrap();
        assert!(piece.len() <= ATTACHMENT_GET_PIECE);
        bytes.extend(piece);
        if last {
            assert_eq!(bytes.len() as u64, size);
            return Ok(bytes);
        }
        assert!(!bytes.is_empty() && (bytes.len() as u64) < size);
    }
}

fn attachments_sent(events: &[Event]) -> Vec<Vec<Attachment>> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::UserMessage { attachments, .. } => Some(attachments.clone()),
            _ => None,
        })
        .collect()
}

fn said(events: &[Event]) -> Vec<(bool, String)> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::UserMessage { text, .. } => Some((true, text.clone())),
            EventKind::AssistantMessage { text } => Some((false, text.clone())),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_is_put_here_in_pieces_and_attached() {
    let mut h = start("elsewhere-put").await;
    h.account("claude", "work").await;
    let thread = h.thread().await;
    let bytes = content(3 * 1024 * 1024);
    let pieces: Vec<&[u8]> = bytes.chunks(ATTACHMENT_GET_PIECE).collect();
    assert_eq!(pieces.len(), 16);
    let put = |index: usize| {
        let last = index + 1 == pieces.len();
        (index as u32, last, encode(pieces[index]))
    };

    // The first half over one connection, with one piece sent twice …
    for index in 0..8 {
        let (index, last, data) = put(index);
        assert_eq!(
            h.client.attachment_put("plan-1", "Plan 2026.pdf", index, last, data).await.unwrap(),
            None
        );
    }
    let (index, last, data) = put(7);
    assert_eq!(h.client.attachment_put("plan-1", "Plan 2026.pdf", index, last, data).await.unwrap(), None);
    assert_eq!(incoming(&h), ["plan-1"]);

    // … and the rest over another: the upload belongs to its id, not to a connection.
    h.reconnect().await;
    let (index, last, data) = put(7);
    assert_eq!(h.client.attachment_put("plan-1", "Plan 2026.pdf", index, last, data).await.unwrap(), None);
    let mut place = None;
    for index in 8..pieces.len() {
        let (index, last, data) = put(index);
        place = h.client.attachment_put("plan-1", "Plan 2026.pdf", index, last, data).await.unwrap();
    }
    let place = place.expect("the last piece says where the file is");
    assert_eq!(std::fs::read(&place).unwrap(), bytes, "byte for byte");
    assert_eq!(place.parent().unwrap(), month_dir(&h));
    let name = place.file_name().unwrap().to_string_lossy().into_owned();
    let (random, rest) = name.split_once('-').unwrap();
    assert_eq!((random.len(), rest), (8, "Plan 2026.pdf"));
    assert!(incoming(&h).is_empty(), "nothing is left being put together");
    // The last piece again (its answer was lost): the same place, nothing new.
    let (index, last, data) = put(pieces.len() - 1);
    assert_eq!(
        h.client.attachment_put("plan-1", "Plan 2026.pdf", index, last, data).await.unwrap(),
        Some(place.clone())
    );
    assert_eq!(files_under(&h.paths.attachments_dir()), std::slice::from_ref(&place));

    // `send` takes its path like any other, and the message names it.
    h.subscribe(thread.as_str(), 0).await;
    h.client.send_with(thread.as_str(), "what is in this?", std::slice::from_ref(&place)).await.unwrap();
    let events = h.turn(&thread).await;
    assert!(answer(&events).contains(&place.display().to_string()), "{}", answer(&events));
    assert_eq!(attachments_sent(&h.history(&thread).await), [vec![Attachment::of(&place)]]);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_cannot_be_put_here_is_refused_and_leaves_nothing() {
    let h = start("elsewhere-refused").await;
    let piece = |bytes: &[u8]| encode(bytes);
    let refused = |result: anyhow::Result<Option<PathBuf>>| result.expect_err("taken").to_string();

    // A piece that skips ahead: refused, and what was taken is gone.
    h.client.attachment_put("skip", "a.txt", 0, false, piece(b"one")).await.unwrap();
    assert_eq!(incoming(&h), ["skip"]);
    let err = refused(h.client.attachment_put("skip", "a.txt", 2, true, piece(b"three")).await);
    assert_eq!(
        err,
        "A piece of a.txt did not arrive, so the file was not taken. Send it again from the start."
    );
    assert!(incoming(&h).is_empty());
    // (So the upload is over: what comes next of it is refused too.)
    assert!(refused(h.client.attachment_put("skip", "a.txt", 1, true, piece(b"two")).await)
        .contains("did not arrive"));
    // An upload that starts anywhere but at 0.
    assert!(refused(h.client.attachment_put("late", "a.txt", 3, true, piece(b"x")).await)
        .contains("did not arrive"));

    // A piece over the size.
    h.client.attachment_put("big-piece", "a.txt", 0, false, piece(b"one")).await.unwrap();
    let err =
        refused(h.client.attachment_put("big-piece", "a.txt", 1, true, "A".repeat(256 * 1024 + 4)).await);
    assert_eq!(err, "A piece of a.txt was larger than 256 KB, so the file was not taken.");
    assert!(incoming(&h).is_empty());

    // A piece that is not base64.
    let err = refused(h.client.attachment_put("odd", "a.txt", 0, true, "not base64!".into()).await);
    assert!(err.contains("did not arrive whole"), "{err}");

    // An id that is not plain.
    for id in ["../x", "a/b", "", "with space", &"x".repeat(65)] {
        let err = refused(h.client.attachment_put(id, "a.txt", 0, true, piece(b"x")).await);
        assert_eq!(err, "An upload needs a name of 1 to 64 letters, digits, - and _.", "{id:?}");
    }

    // Names cannot choose a folder: they are made safe, and the file lands
    // in the month's folder all the same.
    let sly = put_all(&h.client, "sly-1", "..\\..\\x.exe", b"MZ").await.unwrap();
    assert_eq!(sly.parent().unwrap(), month_dir(&h));
    assert!(sly.file_name().unwrap().to_string_lossy().ends_with("-x.exe"), "{}", sly.display());
    let nested = put_all(&h.client, "sly-2", "a/b.png", b"\x89PNG").await.unwrap();
    assert_eq!(nested.parent().unwrap(), month_dir(&h));
    assert!(nested.file_name().unwrap().to_string_lossy().ends_with("-a b.png"), "{}", nested.display());
    let unnamed = put_all(&h.client, "sly-3", "", b"x").await.unwrap();
    assert!(unnamed.file_name().unwrap().to_string_lossy().ends_with("-untitled"), "{}", unnamed.display());

    // More than 25 MB: refused when the limit is passed, and what was taken is deleted.
    let piece_of = encode(&content(ATTACHMENT_GET_PIECE));
    let pieces = (ATTACHMENT_MOST as usize).div_ceil(ATTACHMENT_GET_PIECE) + 1;
    let mut told = None;
    for index in 0..pieces {
        match h
            .client
            .attachment_put("huge", "big.bin", index as u32, index + 1 == pieces, piece_of.clone())
            .await
        {
            Ok(None) => {}
            Ok(Some(_)) => panic!("a file over the limit was taken"),
            Err(err) => {
                told = Some((index, err.to_string()));
                break;
            }
        }
    }
    let (at, err) = told.expect("refused");
    assert_eq!(at as u64, ATTACHMENT_MOST / ATTACHMENT_GET_PIECE as u64, "refused when the limit is passed");
    assert_eq!(err, "big.bin is larger than 25 MB, which is the most that can be sent to this computer.");
    assert!(incoming(&h).is_empty());

    // Nothing was written anywhere but the attachments' folders.
    let home = files_under(h.paths.root());
    for written in [&sly, &nested, &unnamed] {
        assert!(home.contains(written));
    }
    let outside: Vec<&PathBuf> = home
        .iter()
        .filter(|file| {
            let name = file.file_name().unwrap().to_string_lossy();
            name.contains("x.exe")
                || name.contains("b.png")
                || name.contains("big.bin")
                || name.contains("untitled")
        })
        .filter(|file| !file.starts_with(h.paths.attachments_dir()))
        .collect();
    assert!(outside.is_empty(), "{outside:?}");
    assert_eq!(files_under(&h.paths.attachments_dir()).len(), 3);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_upload_that_goes_quiet_is_deleted() {
    let h = start("elsewhere-quiet").await;
    h.client.attachment_put("quiet", "a.txt", 0, false, encode(b"half of it")).await.unwrap();
    assert_eq!(incoming(&h), ["quiet"]);
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while !incoming(&h).is_empty() {
        assert!(std::time::Instant::now() < deadline, "the quiet upload was never deleted");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let err = h.client.attachment_put("quiet", "a.txt", 1, true, encode(b"the rest")).await.unwrap_err();
    assert!(err.to_string().contains("did not arrive"), "{err}");
    assert!(files_under(&h.paths.attachments_dir()).is_empty());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_file_a_thread_names_is_given_out() {
    let mut h = start("elsewhere-get").await;
    h.account("claude", "work").await;
    let thread = h.thread().await;
    let other = h.thread().await;
    // One put here from elsewhere, one from somewhere else on this computer,
    // and one too large to fetch.
    let bytes = content(500 * 1024 + 17);
    let put = put_all(&h.client, "pic-1", "shot.png", &bytes).await.unwrap();
    let folder = h.scratch().join("to attach");
    std::fs::create_dir_all(&folder).unwrap();
    let notes = folder.join("notes.txt");
    std::fs::write(&notes, "the word is heron\n").unwrap();
    let big = folder.join("big.bin");
    std::fs::File::create(&big).unwrap().set_len(ATTACHMENT_MOST + 1).unwrap();
    let empty = folder.join("empty.txt");
    std::fs::write(&empty, "").unwrap();
    h.client
        .send_with(thread.as_str(), "look", &[put.clone(), notes.clone(), big.clone(), empty.clone()])
        .await
        .unwrap();
    h.turn(&thread).await;
    let unrelated = folder.join("other.txt");
    std::fs::write(&unrelated, "not sent").unwrap();
    h.client.send_with(&other, "and this", std::slice::from_ref(&unrelated)).await.unwrap();
    h.turn(&other).await;

    // What the thread names comes back whole, in pieces.
    assert_eq!(get_all(&h.client, &thread, &put).await.unwrap(), bytes);
    assert_eq!(get_all(&h.client, &thread, &notes).await.unwrap(), b"the word is heron\n");
    assert_eq!(get_all(&h.client, &thread, &empty).await.unwrap(), b"");
    let (data, size, last) = h.client.attachment_get(thread.as_str(), &put, 0).await.unwrap();
    assert_eq!((data.len(), size, last), (256 * 1024, bytes.len() as u64, false));
    let err =
        h.client.attachment_get(thread.as_str(), &put, bytes.len() as u64 + 1).await.unwrap_err().to_string();
    assert!(err.ends_with("-shot.png is shorter than that: it has 512017 bytes."), "{err}");
    let err = h.client.attachment_get(thread.as_str(), &big, 0).await.unwrap_err().to_string();
    assert_eq!(
        err,
        "big.bin is larger than 25 MB, which is the most that can be fetched from this computer."
    );

    // Nothing else, whatever the path looks like: not one byte.
    let key = h.paths.root().join("keys").join("acct_x");
    std::fs::create_dir_all(key.parent().unwrap()).unwrap();
    std::fs::write(&key, "sk-a-secret-key").unwrap();
    let sideways = put
        .parent()
        .unwrap()
        .join("..")
        .join(put.parent().unwrap().file_name().unwrap())
        .join(put.file_name().unwrap());
    let refusals: Vec<(&str, PathBuf)> = vec![
        (other.as_str(), put.clone()),
        (thread.as_str(), unrelated.clone()),
        (thread.as_str(), h.paths.db()),
        (thread.as_str(), key.clone()),
        (thread.as_str(), h.paths.events_file(&thread)),
        (thread.as_str(), sideways),
        (thread.as_str(), PathBuf::from("notes.txt")),
        ("no-such-thread", put.clone()),
        ("../threads", put.clone()),
    ];
    for (asked, path) in refusals {
        let answer = h
            .client
            .request(Request::AttachmentGet { thread: asked.into(), path: path.clone(), offset: 0 })
            .await;
        match answer {
            Err(err) => assert_eq!(err.to_string(), NOT_PART, "{asked} {}", path.display()),
            Ok(Response::AttachmentPiece { data, .. }) => {
                panic!("{} was given out: {} characters", path.display(), data.len())
            }
            Ok(other) => panic!("{other:?}"),
        }
    }

    // A file that was deleted: said so.
    std::fs::remove_file(&notes).unwrap();
    let err = h.client.attachment_get(thread.as_str(), &notes, 0).await.unwrap_err().to_string();
    assert_eq!(err, "notes.txt is no longer on this computer.");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_from_elsewhere_is_continued_here() {
    let mut h = start("elsewhere-adopt").await;
    h.account("claude", "work").await;
    let message = |role: &str, text: &str, ts: Option<&str>| AdoptedMessage {
        role: role.into(),
        text: text.into(),
        ts: ts.map(|ts| ts.parse().unwrap()),
    };
    let talk = vec![
        message("user", "Fix the login page", Some("2026-03-01T10:00:00Z")),
        message("assistant", "Looking at it.", Some("2026-03-01T10:00:05Z")),
        message("user", "and the button?", None),
        message("assistant", "It is fixed.", Some("2026-03-01T10:00:20Z")),
    ];
    let before = h.client.threads(true).await.unwrap().len();

    let thread = h.client.thread_adopt(&h.project, None, "PC", talk.clone()).await.unwrap();
    let id = thread.meta.id.clone();
    assert_eq!(thread.meta.title, "Fix the login page");
    assert!(thread.meta.backend_sessions.is_empty() && !thread.meta.archived);
    let (_, log) = h.subscribe(&id, 0).await;
    assert_eq!(
        said(&log),
        [
            (true, "Fix the login page".to_string()),
            (false, "Looking at it.".to_string()),
            (true, "and the button?".to_string()),
            (false, "It is fixed.".to_string()),
        ]
    );
    assert_eq!(log.len(), 5, "the messages and one line: {log:?}");
    let told = "Brought in from PC (4 messages). The next message continues it here.";
    assert!(matches!(&log[4].kind, EventKind::Info { text } if text == told), "{:?}", log[4]);
    assert_eq!(log[0].ts.to_rfc3339(), "2026-03-01T10:00:00+00:00");
    assert_eq!(log[2].ts, log[1].ts, "a message without a time takes the one before it");

    // The next message reaches the AI with what was said before.
    let answer_text = answer(&h.ask(&id, "and now the tests?").await);
    assert!(
        answer_text.starts_with("You said: [Octet] This conversation is being continued"),
        "{answer_text}"
    );
    for earlier in ["Fix the login page", "Looking at it.", "and the button?", "It is fixed."] {
        assert!(answer_text.contains(earlier), "`{earlier}` was not handed on: {answer_text}");
    }
    assert!(answer_text.ends_with("The user's new message:\n\nand now the tests?"), "{answer_text}");
    h.wait_idle(&id).await;

    // A title of its own, and a name of the other machine that is too long.
    let titled =
        h.client.thread_adopt(&h.project, Some("Login work"), &"S".repeat(200), talk.clone()).await.unwrap();
    assert_eq!(titled.meta.title, "Login work");
    let last = h.history(&titled.meta.id).await.pop().unwrap();
    let told =
        format!("Brought in from {} (4 messages). The next message continues it here.", "S".repeat(60));
    assert!(matches!(&last.kind, EventKind::Info { text } if *text == told), "{last:?}");
    let made = before + 2;

    // What cannot be continued says why, and makes no thread.
    let gone = h.project.with_file_name("gone-folder");
    let err = h.client.thread_adopt(&gone, None, "PC", talk.clone()).await.unwrap_err().to_string();
    assert!(err.contains("is not on this computer") && err.contains("gone-folder"), "{err}");
    let err =
        h.client.thread_adopt(&h.project, None, "PC", vec![message("user", "  ", None)]).await.unwrap_err();
    assert_eq!(err.to_string(), "Message 1 has no text, so the conversation was not continued here.");
    let wrong = vec![message("user", "hi", None), message("system", "be nice", None)];
    let err = h.client.thread_adopt(&h.project, None, "PC", wrong).await.unwrap_err().to_string();
    assert!(err.starts_with("Message 2 is neither the person's"), "{err}");
    let err = h.client.thread_adopt(&h.project, None, "PC", Vec::new()).await.unwrap_err().to_string();
    assert_eq!(err, "There are no messages to continue here.");
    let many = vec![message("user", "hi", None); 5_001];
    let err = h.client.thread_adopt(&h.project, None, "PC", many).await.unwrap_err().to_string();
    assert!(err.contains("at most 5000"), "{err}");
    let long = vec![
        message("user", &"x".repeat(4 * 1024 * 1024), None),
        message("assistant", &"y".repeat(4 * 1024 * 1024 + 1), None),
    ];
    let err = h.client.thread_adopt(&h.project, None, "PC", long).await.unwrap_err().to_string();
    assert!(err.contains("longer than 8 MB"), "{err}");
    assert_eq!(h.client.threads(true).await.unwrap().len(), made);
    let left: Vec<_> = std::fs::read_dir(h.paths.threads_dir()).unwrap().flatten().collect();
    assert!(
        left.iter().all(|entry| !entry.file_name().to_string_lossy().starts_with("import-")),
        "a half-made thread was left behind"
    );

    // The same request under the same name twice, also over another connection: one thread.
    let request = Request::ThreadAdopt {
        project_dir: h.project.clone(),
        title: None,
        from: "PC".into(),
        messages: talk,
    };
    let first = match h.client.request_as("adopt-1", request.clone()).await.unwrap() {
        Response::Thread(thread) => thread.meta.id,
        other => panic!("{other:?}"),
    };
    let again = match h.client.request_as("adopt-1", request.clone()).await.unwrap() {
        Response::Thread(thread) => thread.meta.id,
        other => panic!("{other:?}"),
    };
    h.reconnect().await;
    let once_more = match h.client.request_as("adopt-1", request).await.unwrap() {
        Response::Thread(thread) => thread.meta.id,
        other => panic!("{other:?}"),
    };
    assert_eq!((&again, &once_more), (&first, &first));
    assert_eq!(h.client.threads(true).await.unwrap().len(), made + 1);
    h.finish().await;
}
