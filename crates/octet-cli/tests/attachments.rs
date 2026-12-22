//! Files and pictures sent along with a message: what is stored, what each
//! kind of AI is given, and what is refused. Everything runs against the
//! fake agent; the "pictures" are a few bytes written by the tests.

mod common;

use std::path::{Path, PathBuf};

use common::*;
use octet_core::event::{Event, EventKind, StopReason};
use octet_core::model::{Attachment, PermissionMode, Target, ThreadStatus};
use serde_json::Value;

/// The start of a PNG file, and enough after it to be "a picture".
const PNG: [u8; 16] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0x0D, b'I', b'H', b'D', b'R'];
/// How those bytes begin in base64.
const PNG_BASE64: &str = "iVBORw0KGgo";

/// A text file and a picture, outside the project and outside Octet's home.
fn files(h: &Harness) -> (PathBuf, PathBuf) {
    let folder = h.scratch().join("to attach");
    std::fs::create_dir_all(&folder).unwrap();
    let (notes, shot) = (folder.join("notes.txt"), folder.join("Shot 1.PNG"));
    std::fs::write(&notes, "the word is heron\n").unwrap();
    std::fs::write(&shot, PNG).unwrap();
    (notes, shot)
}

/// The list of attached files as every AI is given it under the text.
fn block(notes: &Path, shot: &Path) -> String {
    format!("\n\nAttached files:\n- {}\n- {} (picture)", notes.display(), shot.display())
}

/// The one folder of the thread's own that Claude Code reads pictures from.
fn pictures_folder(h: &Harness, thread: &str) -> PathBuf {
    h.paths.thread_dir(thread).join("pictures")
}

/// What Claude Code was given for its pictures: the text before the lines,
/// and the path each line names. Each is checked to be a copy of `shot` in
/// the thread's pictures folder, under a name that ends with the picture's.
fn picture_lines(h: &Harness, thread: &str, content: &str, shot: &Path) -> (String, Vec<PathBuf>) {
    let (before, lines) =
        content.split_once("\n\n[Attached image: ").unwrap_or_else(|| panic!("no picture line: {content}"));
    let paths: Vec<PathBuf> = format!("[Attached image: {lines}")
        .lines()
        .map(|line| {
            let inner = line.strip_prefix("[Attached image: ").unwrap_or_else(|| panic!("{line}"));
            PathBuf::from(
                inner.strip_suffix("] Use the Read tool to view it.").unwrap_or_else(|| panic!("{line}")),
            )
        })
        .collect();
    let name = shot.file_name().unwrap().to_string_lossy().into_owned();
    for path in &paths {
        assert_eq!(path.parent(), Some(pictures_folder(h, thread).as_path()), "{path:?}");
        assert!(path.file_name().unwrap().to_string_lossy().ends_with(&format!("-{name}")), "{path:?}");
        assert_eq!(std::fs::read(path).unwrap(), PNG);
    }
    (before.to_string(), paths)
}

/// The folders a start of the fake Claude Code was given with `--add-dir`.
fn added_dirs(start: &Value) -> Vec<PathBuf> {
    let args: Vec<String> = serde_json::from_value(start["args"].clone()).unwrap();
    args.windows(2).filter(|pair| pair[0] == "--add-dir").map(|pair| PathBuf::from(&pair[1])).collect()
}

/// The files of every message the user sent, in order: (text, files, pushed in).
fn user_messages(events: &[Event]) -> Vec<(String, Vec<Attachment>, bool)> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::UserMessage { text, attachments, steer, .. } => {
                Some((text.clone(), attachments.clone(), *steer))
            }
            _ => None,
        })
        .collect()
}

fn infos(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::Info { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// What the fake Claude Code or Codex was sent: the entries of `who` that
/// have `field`.
fn recorded(h: &Harness, who: &str, field: &str) -> Vec<Value> {
    h.fake_record().into_iter().filter(|entry| entry["who"] == who && !entry[field].is_null()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_code_is_given_the_list_and_the_picture_by_its_path() {
    let mut h = Harness::start("attach-claude").await;
    h.account("claude", "work").await;
    let thread = h.thread().await;
    let (notes, shot) = files(&h);

    h.client.send_with(&thread, "what is in these?", &[notes.clone(), shot.clone()]).await.unwrap();
    let events = h.turn(&thread).await;
    assert_eq!(stop_reason(&events), StopReason::Completed);
    // The conversation keeps what was typed and which files went with it.
    let expected = vec![Attachment::of(&notes), Attachment::of(&shot)];
    assert_eq!(
        user_messages(&h.history(&thread).await),
        [("what is in these?".to_string(), expected.clone(), false)]
    );
    assert_eq!(expected[1].name, "Shot 1.PNG");
    assert_eq!(serde_json::to_value(&expected[1]).unwrap()["kind"], "image");
    assert_eq!(serde_json::to_value(&expected[0]).unwrap()["kind"], "file");

    // The AI got the text with the file listed under it, and a line saying
    // where the picture is, to open it with its Read tool: no picture is
    // sent as one. The line names a copy in the thread's own pictures
    // folder, the one folder Claude Code was given to read from.
    let sent = recorded(&h, "claude", "message");
    let content = sent[0]["message"]["content"].as_str().expect("text only, no image block");
    let (before, copies) = picture_lines(&h, &thread, content, &shot);
    assert_eq!(copies.len(), 1);
    assert!(
        before.ends_with(&format!("what is in these?\n\nAttached files:\n- {}", notes.display())),
        "{before}"
    );
    assert!(
        answer(&events).starts_with("You said: what is in these?\n\nAttached files:"),
        "{}",
        answer(&events)
    );
    assert!(!content.contains(PNG_BASE64) && !sent[0].to_string().contains(r#""type":"image""#));
    let start = recorded(&h, "claude", "args").pop().unwrap();
    assert_eq!(added_dirs(&start), [pictures_folder(&h, &thread)]);
    // Nothing was left out, so nothing is said about it.
    assert!(infos(&events).is_empty(), "{:?}", infos(&events));

    // A message without files is the plain text it always was.
    h.ask(&thread, "thanks").await;
    assert_eq!(recorded(&h, "claude", "message")[1]["message"]["content"], "thanks");

    // A picture that has gone by the time the message is its turn is said
    // so and left out; the message goes all the same.
    h.wait_idle(&thread).await;
    h.hold(true);
    h.client.send(&thread, "[slow] first").await.unwrap();
    h.wait_for(&thread, |thread| thread.meta.status == ThreadStatus::Running).await;
    h.client.send_with(&thread, "and this one?", std::slice::from_ref(&shot)).await.unwrap();
    h.wait_for(&thread, |thread| thread.queue.len() == 1).await;
    std::fs::remove_file(&shot).unwrap();
    h.hold(false);
    h.turn(&thread).await;
    let events = h.turn(&thread).await;
    assert_eq!(stop_reason(&events), StopReason::Completed);
    assert_eq!(
        infos(&events),
        ["The picture Shot 1.PNG was left out of the message: it is no longer there."]
    );
    let last = recorded(&h, "claude", "message").pop().unwrap();
    assert!(last["message"]["content"].is_string(), "no picture went with it: {last}");
    assert!(last["message"]["content"].as_str().unwrap().contains("Attached files:"));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_plan_mode_claude_code_is_given_the_picture_by_its_path_and_may_read_it() {
    let mut h = Harness::start("attach-claude-plan").await;
    h.account("claude", "work").await;
    let thread = h.thread().await;
    h.client.set_permission(&thread, PermissionMode::Plan).await.unwrap();
    let (_, shot) = files(&h);

    h.client.send_with(&thread, "plan around this", std::slice::from_ref(&shot)).await.unwrap();
    let events = h.turn(&thread).await;
    assert_eq!(stop_reason(&events), StopReason::Completed);
    let content = recorded(&h, "claude", "message")[0]["message"]["content"].clone();
    let content = content.as_str().expect("text only, no image block");
    // Standing instructions go via `--append-system-prompt`, so the user
    // message itself holds only what was typed and the picture path.
    let (before, copies) = picture_lines(&h, &thread, content, &shot);
    assert_eq!(before, "plan around this");
    assert_eq!(copies.len(), 1);
    // Claude Code was started in Plan mode (which writes nothing, in the
    // pictures folder as anywhere), given that folder to read from, and
    // Read was not taken away.
    let start = recorded(&h, "claude", "args").pop().unwrap();
    let args: Vec<String> = serde_json::from_value(start["args"].clone()).unwrap();
    let mode = args.iter().position(|arg| arg == "--permission-mode").unwrap();
    assert_eq!(args[mode + 1], "plan");
    assert_eq!(added_dirs(&start), [pictures_folder(&h, &thread)]);
    let refused = args.iter().position(|arg| arg == "--disallowedTools").map(|at| args[at + 1].clone());
    assert!(!refused.unwrap_or_default().split(',').any(|tool| tool == "Read"), "{args:?}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_code_is_given_the_threads_pictures_folder_from_its_start() {
    let mut h = Harness::start("attach-claude-folder").await;
    h.account("claude", "work").await;
    let thread = h.thread().await;
    let other = h.thread().await;

    // Before any picture: the folder is there, empty, and is the only one
    // Claude Code is given beside the project.
    assert!(answer(&h.ask(&thread, "[session]").await).contains("resumed=false"));
    let folder = pictures_folder(&h, &thread);
    assert!(folder.is_dir(), "{folder:?}");
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
    let starts = recorded(&h, "claude", "args");
    assert_eq!(starts.len(), 1);
    assert_eq!(added_dirs(&starts[0]), std::slice::from_ref(&folder));
    // Not Octet's home, nor the thread's own folder (its tool-server file).
    assert_ne!(folder, h.paths.thread_dir(&thread));

    // Started again after a crash, picking its conversation back up: the
    // same one folder.
    let events = h.ask(&thread, "[crash] now").await;
    assert_eq!(stop_reason(&events), StopReason::Failed);
    h.wait_for(&thread, |s| !s.meta.status.is_busy()).await;
    assert!(answer(&h.ask(&thread, "[session]").await).contains("resumed=true"));
    let restart = recorded(&h, "claude", "args").pop().unwrap();
    assert!(restart["args"].to_string().contains("--resume"), "{restart}");
    assert_eq!(added_dirs(&restart), std::slice::from_ref(&folder));

    // Another thread is given its own folder, never this one's.
    h.ask(&other, "hello").await;
    let theirs = recorded(&h, "claude", "args").pop().unwrap();
    assert_eq!(added_dirs(&theirs), [pictures_folder(&h, &other)]);
    assert_ne!(pictures_folder(&h, &other), folder);
    h.wait_idle(&thread).await;
    h.wait_idle(&other).await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn codex_is_given_the_list_and_the_picture_by_its_path() {
    let mut h = Harness::start("attach-codex").await;
    h.account("codex", "work").await;
    let thread = h.thread().await;
    let (notes, shot) = files(&h);

    h.client.send_with(&thread, "what is in these?", &[notes.clone(), shot.clone()]).await.unwrap();
    let events = h.turn(&thread).await;
    assert_eq!(stop_reason(&events), StopReason::Completed);
    assert_eq!(
        user_messages(&h.history(&thread).await)[0].1,
        [Attachment::of(&notes), Attachment::of(&shot)]
    );
    assert_eq!(answer(&events), format!("You said: what is in these?{}", block(&notes, &shot)));

    let turns = recorded(&h, "codex", "params");
    let input = turns[0]["params"]["input"].as_array().unwrap();
    assert_eq!(input.len(), 2, "{input:?}");
    assert_eq!(input[0]["type"], "text");
    assert!(input[0]["text"].as_str().unwrap().ends_with(&block(&notes, &shot)));
    assert_eq!(input[1]["type"], "localImage");
    assert_eq!(Path::new(input[1]["path"].as_str().unwrap()), shot);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_reached_with_a_key_is_given_the_picture_on_both_wire_formats() {
    for provider in ["anthropic-api", "openai-api"] {
        let mut h = Harness::start("attach-api").await;
        let api = h.fake_api();
        h.api_account(&api, provider, "api-a").await;
        let thread = h.thread().await;
        let (notes, shot) = files(&h);

        h.client.send_with(&thread, "what is in these?", &[notes.clone(), shot.clone()]).await.unwrap();
        let events = h.turn(&thread).await;
        assert_eq!(stop_reason(&events), StopReason::Completed, "{provider}");
        assert_eq!(
            user_messages(&h.history(&thread).await)[0].1,
            [Attachment::of(&notes), Attachment::of(&shot)],
            "{provider}"
        );
        assert_eq!(
            answer(&events),
            format!("You said: what is in these?{}", block(&notes, &shot)),
            "{provider}"
        );

        // The newest user message of the request: text, then the picture.
        let picture_in = |request: &Value| -> Option<String> {
            let messages = request["body"]["messages"].as_array()?;
            let parts =
                messages.iter().rev().find(|message| message["role"] == "user")?["content"].as_array()?;
            // (What Octet tells the model about the day comes first.)
            let text = parts.iter().rev().find(|part| part["type"] == "text")?["text"].as_str()?;
            assert!(text.contains("Attached files:"), "{provider}: {text}");
            parts.iter().find_map(|part| match provider {
                "anthropic-api" => {
                    let source = &part["source"];
                    (part["type"] == "image"
                        && source["type"] == "base64"
                        && source["media_type"] == "image/png")
                        .then(|| source["data"].as_str().unwrap_or_default().to_string())
                }
                _ => (part["type"] == "image_url").then(|| {
                    let url = part["image_url"]["url"].as_str().unwrap_or_default();
                    url.strip_prefix("data:image/png;base64,").expect("a data address").to_string()
                }),
            })
        };
        let chats = api.chats();
        assert!(picture_in(&chats[0]).expect("a picture was sent").starts_with(PNG_BASE64), "{provider}");

        // The model may read an attached file wherever it is, without the
        // user being asked (the thread asks before reading outside the
        // project otherwise).
        h.wait_idle(&thread).await;
        let events = h.ask(&thread, &format!("[read:{}]", notes.display())).await;
        assert_eq!(count(&events, |kind| matches!(kind, EventKind::ApprovalRequest { .. })), 0, "{provider}");
        assert!(answer(&events).contains("the word is heron"), "{provider}: {}", answer(&events));
        let other = notes.with_file_name("other.txt");
        std::fs::write(&other, "not attached").unwrap();
        h.wait_idle(&thread).await;
        h.client.send(&thread, &format!("[read:{}]", other.display())).await.unwrap();
        let events = h.until(&thread, |kind| matches!(kind, EventKind::ApprovalRequest { .. })).await;
        let Some(EventKind::ApprovalRequest { id, .. }) = events.last().map(|event| &event.kind) else {
            unreachable!()
        };
        h.client.approve(&thread, id, octet_core::event::ApprovalDecision::Deny).await.unwrap();
        h.turn(&thread).await;

        // After a restart the same conversation is sent again, the picture
        // read from disk anew; once the file has gone, a line says so in
        // its place and the turn goes on.
        h.restart_runner(&thread).await;
        h.ask(&thread, "and again").await;
        let again = api.chats().pop().unwrap();
        let first_user = again["body"]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|message| message["content"].to_string().contains("what is in these?"))
            .expect("the first message is still part of the conversation")
            .clone();
        assert!(first_user["content"].to_string().contains(PNG_BASE64), "{provider}: {first_user}");
        std::fs::remove_file(&shot).unwrap();
        h.wait_idle(&thread).await;
        let events = h.ask(&thread, "and once more").await;
        assert_eq!(stop_reason(&events), StopReason::Completed, "{provider}");
        let later = api.chats().pop().unwrap()["body"]["messages"].to_string();
        assert!(!later.contains(PNG_BASE64), "{provider}");
        assert!(later.contains("cannot be shown any more: it is no longer there"), "{provider}: {later}");
        h.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_acp_program_is_given_pictures_only_when_it_takes_them() {
    for takes_pictures in [true, false] {
        let mut h = Harness::start("attach-acp").await;
        if takes_pictures {
            h.acp_switches("image");
        }
        h.account("cursor", "main").await;
        let thread = h.thread().await;
        let (notes, shot) = files(&h);

        h.client.send_with(&thread, "what is in these?", &[notes.clone(), shot.clone()]).await.unwrap();
        let events = h.turn(&thread).await;
        assert_eq!(stop_reason(&events), StopReason::Completed);
        assert_eq!(
            user_messages(&h.history(&thread).await)[0].1,
            [Attachment::of(&notes), Attachment::of(&shot)]
        );
        assert_eq!(answer(&events), format!("You said: what is in these?{}", block(&notes, &shot)));

        let record = h.acp_record();
        let prompt =
            record.iter().find(|entry| entry["method"] == "session/prompt").expect("a prompt was sent")
                ["params"]["prompt"]
                .as_array()
                .unwrap()
                .clone();
        assert_eq!(prompt[0]["type"], "text");
        assert!(prompt[0]["text"].as_str().unwrap().ends_with(&block(&notes, &shot)));
        if takes_pictures {
            assert_eq!(prompt.len(), 2, "{prompt:?}");
            assert_eq!((&prompt[1]["type"], &prompt[1]["mimeType"]), (&"image".into(), &"image/png".into()));
            assert!(prompt[1]["data"].as_str().unwrap().starts_with(PNG_BASE64));
        } else {
            assert_eq!(prompt.len(), 1, "a program that takes no pictures gets the list only: {prompt:?}");
        }
        h.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn queued_and_steered_messages_keep_their_files() {
    let mut h = Harness::start("attach-queue").await;
    h.account("claude", "work").await;
    let thread = h.thread().await;
    let (notes, shot) = files(&h);

    h.hold(true);
    h.client.send(&thread, "[slow] long job").await.unwrap();
    h.wait_for(&thread, |thread| thread.meta.status == ThreadStatus::Running).await;
    // Sent while the AI works: it waits in the queue, with its file.
    h.client.send_with(&thread, "queued one", std::slice::from_ref(&notes)).await.unwrap();
    let waiting = h.wait_for(&thread, |thread| thread.queue.len() == 1).await;
    assert_eq!(waiting.queue[0].attachments, [Attachment::of(&notes)]);
    assert_eq!(
        serde_json::to_value(&waiting.queue[0]).unwrap()["attachments"][0]["name"],
        "notes.txt",
        "a window shows the queued message with its file"
    );
    // Pushed into the running work, with a picture.
    h.client.steer_text_with(&thread, "use blue", std::slice::from_ref(&shot)).await.unwrap();
    h.hold(false);
    let mut events = h.turn(&thread).await;
    events.extend(h.turn(&thread).await);
    assert_eq!(stop_reason(&events), StopReason::Completed);

    let said = user_messages(&h.history(&thread).await);
    assert_eq!(
        said,
        [
            ("[slow] long job".to_string(), vec![], false),
            ("use blue".to_string(), vec![Attachment::of(&shot)], true),
            ("queued one".to_string(), vec![Attachment::of(&notes)], false),
        ]
    );
    // The steered message reached the AI as text with its picture's path.
    let steered: Vec<Value> =
        recorded(&h, "claude", "message").into_iter().filter(|entry| entry["steer"] == true).collect();
    let content = steered[0]["message"]["content"].as_str().expect("text only, no image block");
    let (before, copies) = picture_lines(&h, &thread, content, &shot);
    assert_eq!((before.as_str(), copies.len()), ("use blue", 1));
    // And the queued one with its list.
    let last = recorded(&h, "claude", "message").pop().unwrap();
    assert!(last["message"]["content"].as_str().unwrap().contains(&format!("- {}", notes.display())));

    // A queued message that is pushed in brings its files along.
    h.wait_idle(&thread).await;
    h.hold(true);
    h.client.send(&thread, "[slow] another job").await.unwrap();
    h.wait_for(&thread, |thread| thread.meta.status == ThreadStatus::Running).await;
    h.client.send_with(&thread, "queued two", std::slice::from_ref(&shot)).await.unwrap();
    let waiting = h.wait_for(&thread, |thread| thread.queue.len() == 1).await;
    h.client.steer_queued(&thread, waiting.queue[0].id).await.unwrap();
    h.hold(false);
    h.turn(&thread).await;
    let said = user_messages(&h.history(&thread).await);
    assert_eq!(said.last().unwrap(), &("queued two".to_string(), vec![Attachment::of(&shot)], true));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_cannot_be_attached_is_refused_in_a_sentence_and_nothing_is_sent() {
    let h = Harness::start("attach-refused").await;
    h.account("claude", "work").await;
    let thread = h.thread().await;
    let (notes, shot) = files(&h);
    let refused = |files: Vec<PathBuf>| {
        let (client, thread) = (h.client.clone(), thread.clone());
        async move { client.send_with(&thread, "look", &files).await.unwrap_err().to_string() }
    };

    let gone = notes.with_file_name("gone.txt");
    assert_eq!(
        refused(vec![notes.clone(), gone.clone()]).await,
        format!("There is no file at {}, so the message was not sent.", gone.display())
    );
    let folder = notes.parent().unwrap().to_path_buf();
    assert!(refused(vec![folder]).await.contains("is a folder, not a file"));
    assert!(refused(vec![PathBuf::from("notes.txt")]).await.contains("whole path"));

    let big = notes.with_file_name("big.png");
    std::fs::File::create(&big).unwrap().set_len(10 * 1024 * 1024 + 1).unwrap();
    assert_eq!(
        refused(vec![shot.clone(), big.clone()]).await,
        "The picture big.png is larger than 10 MB, which is the most a picture can be."
    );
    assert_eq!(refused(vec![notes.clone(); 21]).await, "A message can have at most 20 files attached.");
    // A message still needs words, with files or without.
    let err = h.client.send_with(&thread, "  ", std::slice::from_ref(&notes)).await.unwrap_err();
    assert_eq!(err.to_string(), "There is nothing to send.");
    // The same goes for a message pushed into running work.
    let err = h.client.steer_text_with(&thread, "now", &[gone]).await.unwrap_err().to_string();
    assert!(err.starts_with("There is no file at "), "{err}");

    // Nothing of all that became part of the conversation.
    assert!(user_messages(&h.history(&thread).await).is_empty());
    let snapshot = h.snapshot(&thread).await;
    assert_eq!((snapshot.meta.status, snapshot.queue.len()), (ThreadStatus::Idle, 0));
    // No AI was started for a conversation and none was sent a message.
    // (Octet asking the program which models it has is not written down
    // by the fake, so that start, whenever it happens, does not count.)
    let record = h.fake_record();
    assert!(record.is_empty(), "nothing reached an AI: {record:?}");

    // A large file that is not a picture is fine: it stays where it is.
    let large = notes.with_file_name("large.log");
    std::fs::File::create(&large).unwrap().set_len(10 * 1024 * 1024 + 1).unwrap();
    h.client.send_with(&thread, "look", &[large]).await.unwrap();
    h.wait_for(&thread, |thread| thread.meta.backend_session().is_some()).await;
    h.wait_idle(&thread).await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn after_a_model_switch_the_briefing_names_the_earlier_files() {
    let mut h = Harness::start("attach-switch").await;
    h.account("claude", "work").await;
    h.account("codex", "work-codex").await;
    let thread = h.client.create_thread(&h.project, Some(Target::new("claude", "default")), None, None).await;
    let thread = thread.unwrap().meta.id;
    h.subscribe(&thread, 0).await;
    let (notes, shot) = files(&h);

    h.client.send_with(&thread, "remember these", &[notes.clone(), shot.clone()]).await.unwrap();
    h.turn(&thread).await;
    h.wait_idle(&thread).await;

    // Another provider takes the conversation over and is told what was said.
    let catalog = h.client.catalog(false).await.unwrap();
    let codex = catalog.iter().find(|entry| entry.provider == "codex").unwrap().default_target().unwrap();
    h.client.set_target(&thread, codex).await.unwrap();
    let events = h.ask(&thread, "what did I attach?").await;
    let told = answer(&events);
    let earlier = format!("User:\nremember these{}\n", block(&notes, &shot));
    assert!(told.contains(&earlier), "the briefing does not name the files:\n{told}");
    assert!(told.ends_with("what did I attach?"), "{told}");

    // The files are named, not sent again as pictures.
    let turns = recorded(&h, "codex", "params");
    let input = turns[0]["params"]["input"].as_array().unwrap();
    assert_eq!(input.len(), 1, "{input:?}");
    assert_eq!(input[0]["type"], "text");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn octet_run_takes_files_along() {
    let h = Harness::start("attach-run").await;
    h.account("claude", "work").await;
    let (_, shot) = files(&h);
    // One named from where the command is run, one by its whole path.
    std::fs::write(h.project.join("todo.md"), "- ship it\n").unwrap();
    let todo = h.project.join("todo.md");

    let (ok, said) =
        h.octet(&["run", "--attach", "todo.md", "--attach", &shot.to_string_lossy(), "describe these"]);
    assert!(ok, "{said}");
    let listed =
        |path: &Path| said.replace('\\', "/").contains(&format!("- {}", path.display()).replace('\\', "/"));
    assert!(said.contains("You said: describe these") && said.contains("Attached files:"), "{said}");
    assert!(listed(&todo), "{said}");
    assert!(said.contains("[Attached image: ") && said.contains("Shot 1.PNG] Use the Read tool"), "{said}");

    let thread = h.client.threads(false).await.unwrap().remove(0).meta.id;
    let said_before = user_messages(&h.history(&thread).await);
    assert_eq!(said_before.len(), 1);
    let names: Vec<&str> = said_before[0].1.iter().map(|file| file.name.as_str()).collect();
    assert_eq!(names, ["todo.md", "Shot 1.PNG"]);
    assert!(said_before[0].1.iter().all(|file| file.path.is_absolute()));
    let sent = recorded(&h, "claude", "message");
    let content = sent[0]["message"]["content"].as_str().expect("text only, no image block");
    let (_, copies) = picture_lines(&h, &thread, content, &shot);
    assert_eq!(copies.len(), 1);

    // A file that is not there is said before anything is started.
    let (ok, said) = h.octet(&["run", "--attach", "nothing-here.png", "describe it"]);
    assert!(!ok && said.contains("There is no file at "), "{said}");
    assert_eq!(h.client.threads(false).await.unwrap().len(), 1);

    // The full-auto default of `octet run` is unchanged by attachments.
    assert_eq!(h.snapshot(&thread).await.meta.permission, PermissionMode::AcceptEdits);
    h.finish().await;
}

/// A picture file of `bytes` bytes (mostly nothing, but it begins as one).
fn large_picture(h: &Harness, name: &str, bytes: u64) -> PathBuf {
    let (_, shot) = files(h);
    let large = shot.with_file_name(name);
    std::fs::write(&large, PNG).unwrap();
    std::fs::OpenOptions::new().write(true).open(&large).unwrap().set_len(bytes).unwrap();
    large
}

const LEFT_OUT_AS_TOO_LARGE: &str =
    "The picture large.png was left out of the message: it is larger than 7 MB. \
                                     The AI can still open the file from the path in the message.";

#[tokio::test(flavor = "multi_thread")]
async fn a_picture_too_large_to_show_goes_as_a_file() {
    // Larger than a service takes as a picture, small enough to attach.
    const EIGHT_MB: u64 = 8 * 1024 * 1024;
    let mut h = Harness::start("attach-large").await;
    h.account("claude", "work").await;
    h.account("codex", "work-codex").await;
    let api = h.fake_api();
    h.api_account(&api, "anthropic-api", "api-a").await;
    let large = large_picture(&h, "large.png", EIGHT_MB);
    let listed = format!("\n\nAttached files:\n- {} (picture)", large.display());

    // Claude Code: said in a line, and the message goes as text with the list.
    let claude = h.client.create_thread(&h.project, Some(Target::new("claude", "default")), None, None).await;
    let claude = claude.unwrap().meta.id;
    h.subscribe(&claude, 0).await;
    h.client.send_with(&claude, "look", std::slice::from_ref(&large)).await.unwrap();
    let events = h.turn(&claude).await;
    assert_eq!(stop_reason(&events), StopReason::Completed);
    assert_eq!(infos(&events), [LEFT_OUT_AS_TOO_LARGE]);
    let sent = recorded(&h, "claude", "message").pop().unwrap();
    let content = sent["message"]["content"].as_str().expect("text only, no picture");
    assert!(content.ends_with(&format!("look{listed}")), "{content}");

    // A model reached with a key: the same, and no request carries it.
    let catalog = h.client.catalog(false).await.unwrap();
    let target =
        catalog.iter().find(|entry| entry.provider == "anthropic-api").unwrap().default_target().unwrap();
    let keyed = h.client.create_thread(&h.project, Some(target), None, None).await.unwrap().meta.id;
    h.subscribe(&keyed, 0).await;
    h.client.send_with(&keyed, "look", std::slice::from_ref(&large)).await.unwrap();
    let events = h.turn(&keyed).await;
    assert_eq!(stop_reason(&events), StopReason::Completed);
    assert_eq!(infos(&events), [LEFT_OUT_AS_TOO_LARGE]);
    let request = api.chats().pop().unwrap()["body"]["messages"].to_string();
    assert!(request.contains("Attached files:") && !request.contains(r#""type":"image""#), "{request}");

    // Codex reads a picture from disk itself: it is given whatever may be attached.
    let target = catalog.iter().find(|entry| entry.provider == "codex").unwrap().default_target().unwrap();
    let codex = h.client.create_thread(&h.project, Some(target), None, None).await.unwrap().meta.id;
    h.subscribe(&codex, 0).await;
    h.client.send_with(&codex, "look", std::slice::from_ref(&large)).await.unwrap();
    let events = h.turn(&codex).await;
    assert!(infos(&events).is_empty(), "{:?}", infos(&events));
    let input = recorded(&h, "codex", "params").pop().unwrap()["params"]["input"].clone();
    assert_eq!(input[1]["type"], "localImage", "{input}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_service_that_refuses_pictures_does_not_end_the_thread() {
    for provider in ["anthropic-api", "openai-api"] {
        let mut h = Harness::start("attach-blind").await;
        let api = h.fake_api();
        h.api_account(&api, provider, "api-a").await;
        let thread = h.thread().await;
        let (notes, shot) = files(&h);
        let pictures = |request: &Value| -> usize {
            let body = request["body"]["messages"].to_string();
            body.matches(r#""type":"image""#).count() + body.matches(r#""type":"image_url""#).count()
        };

        // The model cannot see: the request with the picture is refused.
        // Octet says so once, goes on without the pictures and the turn ends well.
        h.client.send_with(&thread, "[blind] what is this?", &[notes.clone(), shot.clone()]).await.unwrap();
        let events = h.turn(&thread).await;
        assert_eq!(stop_reason(&events), StopReason::Completed, "{provider}");
        assert_eq!(
            infos(&events),
            [format!(
                "{name} did not take the pictures in this conversation ({name} said: This model does not \
                 support image input.). Octet carries on without them; the AI can still open the files from \
                 the paths in the messages.",
                name = if provider == "anthropic-api" { "Anthropic API" } else { "OpenAI API" }
            )],
            "{provider}"
        );
        assert!(
            answer(&events).starts_with("You said: [blind] what is this?"),
            "{provider}: {}",
            answer(&events)
        );
        let chats = api.chats();
        assert_eq!(chats.len(), 2, "{provider}: refused once, then sent again");
        assert_eq!((pictures(&chats[0]), pictures(&chats[1])), (1, 0), "{provider}");
        // The message as the user sent it is still the one in the history.
        assert_eq!(
            user_messages(&h.history(&thread).await)[0].1,
            [Attachment::of(&notes), Attachment::of(&shot)],
            "{provider}"
        );

        // Every later message goes through at the first try, also after
        // the thread's program was started afresh: no picture is kept.
        h.wait_idle(&thread).await;
        let events = h.ask(&thread, "and now?").await;
        assert_eq!(stop_reason(&events), StopReason::Completed, "{provider}");
        assert!(infos(&events).is_empty(), "{provider}: {:?}", infos(&events));
        h.restart_runner(&thread).await;
        let events = h.ask(&thread, "and after a restart?").await;
        assert_eq!(stop_reason(&events), StopReason::Completed, "{provider}");
        let chats = api.chats();
        assert_eq!(chats.len(), 4, "{provider}");
        assert_eq!((pictures(&chats[2]), pictures(&chats[3])), (0, 0), "{provider}");
        // The AI may still open the file that was a picture.
        assert!(chats[3]["body"]["messages"].to_string().contains("Shot 1.PNG (picture)"), "{provider}");
        h.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_threads_removes_only_unreferenced_attachments_and_prunes_empty_month_dir() {
    let mut h = Harness::start("attach-delete-gc").await;
    h.account("claude", "work").await;

    let month_dir = h.paths.attachments_dir().join("2026-12");
    std::fs::create_dir_all(&month_dir).unwrap();
    let exclusive = month_dir.join("pic.png");
    let shared = month_dir.join("shared.png");
    std::fs::write(&exclusive, PNG).unwrap();
    std::fs::write(&shared, PNG).unwrap();

    // Outside file (user's own file, not under <home>/attachments/) must never be deleted.
    let (outside, _) = files(&h);

    let t1 = h.thread().await;
    h.client.send_with(&t1, "t1 msg", &[exclusive.clone(), shared.clone(), outside.clone()]).await.unwrap();
    assert_eq!(stop_reason(&h.turn(&t1).await), StopReason::Completed);
    h.wait_idle(&t1).await;

    let t2 = h.thread().await;
    h.client.send_with(&t2, "t2 msg", std::slice::from_ref(&shared)).await.unwrap();
    assert_eq!(stop_reason(&h.turn(&t2).await), StopReason::Completed);
    h.wait_idle(&t2).await;

    // Permanently delete thread 1.
    h.client.delete_thread(&t1, false).await.unwrap();
    // Wait briefly for the off-loop disk removal to finish.
    for _ in 0..40 {
        if !h.paths.thread_dir(&t1).exists() && !exclusive.exists() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    assert!(!exclusive.exists(), "exclusive attachment should be deleted when thread 1 is deleted");
    assert!(shared.exists(), "shared attachment referenced by thread 2 must be preserved");
    assert!(outside.exists(), "user file outside attachments/ must never be deleted");
    assert!(month_dir.is_dir(), "month directory still holds shared attachment");

    // Permanently delete thread 2: shared attachment is removed and empty month dir is pruned.
    h.client.delete_thread(&t2, false).await.unwrap();
    for _ in 0..40 {
        if !h.paths.thread_dir(&t2).exists() && !month_dir.exists() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    assert!(!shared.exists(), "shared attachment should be deleted once no thread references it");
    assert!(!month_dir.exists(), "empty month directory should be pruned");
    assert!(outside.exists(), "user file outside attachments/ must still exist");

    h.finish().await;
}
