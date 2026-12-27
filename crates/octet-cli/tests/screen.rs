//! The interactive screen, driven like a person would: the real `octet`
//! program runs inside a virtual terminal, keys are typed into it, and what
//! it draws is read back.

mod common;

use common::terminal::*;
use common::Harness;
use octet_core::model::{PermissionMode, ThreadStatus};

#[tokio::test(flavor = "multi_thread")]
async fn a_whole_session_at_the_keyboard() {
    let h = Harness::start("screen").await;
    h.account("claude", "work").await;
    h.account("codex", "play").await;
    let mut term = Terminal::open(&h);

    // It opens on a new thread and says what to do; the bottom line shows
    // the model and the account.
    term.see_all(&["Type what you want done", "New thread", "claude · ", "work"]);

    // A message gets an answer, and the thread appears in the list.
    term.say("hello there");
    term.see("You said: hello there");
    let threads = h.client.threads(false).await.unwrap();
    assert_eq!(threads.len(), 1);
    let first = threads[0].meta.id.clone();
    assert_eq!(threads[0].meta.target.provider, "claude");

    // The model switcher: another model, then its effort (starts on medium).
    term.press(F2);
    term.see_all(&["Enter choose", "Claude", "Codex"]);
    term.press(DOWN);
    term.press(ENTER);
    term.see_all(&["Effort · ", "low", "high"]);
    term.press(DOWN);
    term.press(ENTER);
    term.wait("the model to change", |screen| screen.contains("Now on claude · "));
    let changed = h.snapshot(&first).await.meta.target;
    assert_ne!(changed.model, threads[0].meta.target.model, "the model did not change");
    assert_eq!(changed.effort.as_deref(), Some("high"));

    // Typing while the AI works queues the message; steering pushes it in.
    term.say("[slow] count for me");
    term.see("working…");
    term.say("and add a twist");
    term.see("Queued (1)");
    term.press(CTRL_S);
    term.see("[steered: and add a twist]");
    h.wait_idle(&first).await;
    term.settled("the queue to empty", |screen| !screen.contains("Queued ("));

    // The AI asks before running a command; Alt+Y allows it.
    term.say("[tool] run it");
    term.see_all(&["Alt+Y allow", "Needs your OK", "echo hi"]);
    term.press(ALT_Y);
    term.see("The command printed hi.");
    h.wait_idle(&first).await;

    // Stopping a running answer holds what was queued behind it, until
    // /resume lets it go on.
    h.hold(true);
    term.say("[slow] this takes a while");
    term.see("working…");
    h.wait_for(&first, |thread| thread.meta.status == ThreadStatus::Running).await;
    term.say("after the stop");
    term.see("Queued (1), not sent yet");
    term.press(ESC);
    term.see("■ stopped");
    h.hold(false);
    h.wait_idle(&first).await;
    term.see("held — /resume to go on");
    term.say("/resume");
    term.see("You said: after the stop");
    h.wait_idle(&first).await;
    term.settled("the held queue to go", |screen| !screen.contains("Queued ("));

    // The account picker moves the thread to the other provider's account.
    // API keys have their place in it too.
    term.press(F3);
    term.see_all(&["Connect a Codex account", "work", "play", "+ Add an API key"]);
    // Past "connect another Claude account", onto the Codex account.
    term.press(DOWN);
    term.press(DOWN);
    term.press(ENTER);
    term.see("Now using the account play");
    let moved = h.snapshot(&first).await.meta;
    assert_eq!(moved.target.provider, "codex");
    term.say("still with me?");
    term.see("still with me?");
    h.wait_idle(&first).await;
    // The other provider was handed the conversation so far.
    term.see("End of the earlier conversation. The user's new message:");

    // Permissions, by command this time.
    term.say("/permissions full-auto");
    term.see("Permissions: Full auto");
    assert_eq!(h.snapshot(&first).await.meta.permission, PermissionMode::FullAuto);
    term.press(F4);
    term.see("no questions asked");
    term.press(ESC);

    // Where the thread works, and what it changed. (This project is not a
    // git repository, which the screen says instead of showing nothing.)
    command(&mut term, "/isolation");
    term.see("This thread works in the project folder itself.");
    command(&mut term, "/diff");
    term.see("This project is not a git repository");

    // Going back: choose the message, then what goes back. (Outside git
    // only the conversation can.) The message returns to the typing box.
    h.wait_idle(&first).await;
    command(&mut term, "/rewind");
    term.see_all(&["Go back to before which message?", "still with me?", "conversation only"]);
    term.press(ENTER);
    let screen = term.see_all(&["What goes back?", "Conversation only"]);
    assert!(!screen.contains("Files and conversation"), "{screen}");
    term.press(ENTER);
    let screen = term.settled("the thread to go back and the message to return to the box", |screen| {
        screen.contains("Went back to before: “still with me?”") && screen.contains("› still with me?")
    });
    assert!(
        !screen.contains("End of the earlier conversation"),
        "the undone answer is still shown:\n{screen}"
    );
    term.press("\x15"); // Ctrl+U clears the line

    // A fork starts a new thread from here and opens it.
    command(&mut term, "/fork");
    term.see("This is the fork: hello there (fork)");
    term.see("Forked from “hello there”.");
    assert_eq!(h.client.threads(false).await.unwrap().len(), 2);

    // Another thread runs next to them.
    term.press(CTRL_N);
    term.see("Type what you want done");
    term.say("second thread here");
    term.see("You said: second thread here");
    assert_eq!(h.client.threads(false).await.unwrap().len(), 3);

    // Unknown commands are caught instead of being sent to the AI.
    term.say("/modle");
    term.see("There is no /modle command");
    term.press("\x15"); // Ctrl+U clears the line

    // Skills: the list (Enter switches one off), and a skill's name typed
    // in front of a message is sent to the AI, written out in full.
    term.press("/ver");
    term.see("built-in skill · Check that work");
    term.press("\x15");
    command(&mut term, "/skills");
    term.see_all(&["Enter or Space switch on/off", "brainstorm", "built-in"]);
    term.press(ENTER);
    let deadline = std::time::Instant::now() + common::PATIENCE;
    while !h.client.settings().await.unwrap().disabled_skills.contains("brainstorm") {
        assert!(std::time::Instant::now() < deadline, "the skill was not switched off");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    term.press(ESC);
    term.say("/verify the build");
    // (The skill's instructions are long: the end of them is what shows.)
    term.see("The request:");
    let second = h.client.threads(false).await.unwrap()[0].meta.id.clone();
    h.wait_idle(&second).await;

    // What is remembered about the project, and compacting the conversation.
    term.say("/remember we use pnpm here");
    term.see("Remembered for this project.");
    command(&mut term, "/memory");
    term.see("- we use pnpm here");
    term.press(ESC);
    command(&mut term, "/compact");
    term.see("Conversation compacted");

    // Closing the window leaves the threads where they are.
    term.say("/quit");
    assert_eq!(term.closed(), 0);
    assert_eq!(h.client.threads(false).await.unwrap().len(), 3);
    h.finish().await;
}

/// Send a command that takes no words after it.
fn command(term: &mut Terminal, text: &str) {
    term.say(text);
}

#[tokio::test(flavor = "multi_thread")]
async fn finding_keeping_usage_and_old_chats_at_the_keyboard() {
    let h = Harness::start("screen-library").await;
    h.account("claude", "work").await;
    // A chat Claude Code "had" in this project, for `/import` to find.
    let (claude, _) = common::import_dirs();
    let chat = claude.join("projects").join("-work-project").join("5e55-10n.jsonl");
    std::fs::create_dir_all(chat.parent().unwrap()).unwrap();
    let line = |kind: &str, content: serde_json::Value| {
        serde_json::json!({ "type": kind, "cwd": h.project, "sessionId": "5e55-10n",
                            "timestamp": "2026-03-01T10:00:00Z", "message": { "role": kind, "content": content } })
    };
    let lines = [
        serde_json::json!({ "type": "summary", "summary": "Fixing the login page" }),
        line("user", serde_json::json!("Fix the login page")),
        line("assistant", serde_json::json!([{ "type": "text", "text": "It is fixed now." }])),
    ];
    std::fs::write(&chat, lines.iter().map(|line| format!("{line}\n")).collect::<String>()).unwrap();

    let mut term = Terminal::open(&h);
    term.see("Type what you want done");
    term.say("the zebra crossing");
    term.see("You said: the zebra crossing");
    let first = h.client.threads(false).await.unwrap()[0].meta.id.clone();
    h.wait_idle(&first).await;

    // Pinning marks the thread in the list; unpinning takes the mark away.
    command(&mut term, "/pin");
    term.see("Pinned: this thread stays at the top of the list.");
    term.see("★ the zebra crossing");
    assert!(h.snapshot(&first).await.meta.pinned);
    command(&mut term, "/unpin");
    term.settled("the mark to go", |screen| {
        screen.contains("This thread is no longer pinned.") && !screen.contains('★')
    });

    // What was used, in a list of its own.
    command(&mut term, "/usage");
    term.see_all(&["Used in the last 30 days", "work · 1 turns", "Accounts now"]);
    term.press(ESC);

    // The conversation as a file in the project folder, named after the thread.
    command(&mut term, "/export");
    term.see("Saved the conversation as");
    let saved = std::fs::read_to_string(h.project.join("the zebra crossing.md")).unwrap();
    assert!(saved.starts_with("# the zebra crossing\n") && saved.contains("## You\n\nthe zebra crossing\n"));

    // Searching from another thread opens the one that was found.
    term.press(CTRL_N);
    term.see("Type what you want done");
    term.say("/search zebra");
    term.see_all(&["Found for “zebra”", "Enter open the thread"]);
    term.press(ENTER);
    term.see("You said: the zebra crossing");
    term.say("/search walrus");
    term.see("Nothing found for “walrus”.");

    // A chat from Claude Code is brought in and opened.
    command(&mut term, "/import");
    term.see_all(&["Bring in a chat", "Fixing the login page", "Claude Code · "]);
    term.press(ENTER);
    term.see("Brought in: Fixing the login page.");
    term.see_all(&["Brought in from Claude Code (2 messages).", "Fix the login page", "It is fixed now."]);
    assert_eq!(h.client.threads(false).await.unwrap().len(), 2);

    term.say("/quit");
    assert_eq!(term.closed(), 0);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_in_its_own_copy_at_the_keyboard() {
    let h = Harness::start("screen-copy").await;
    common::make_repo(&h.project);
    h.account("claude", "work").await;
    let mut term = Terminal::open(&h);
    term.see("Type what you want done");

    // Chosen before the first message, the copy is made when it is sent.
    term.say("/isolation copy");
    term.see("This thread gets its own copy of the project when it starts.");
    term.say("[write:note.txt=hello]");
    term.see("Wrote note.txt.");
    // The bottom line says which branch the thread is on.
    term.see("branch octet/write-note");
    let thread = h.client.threads(false).await.unwrap()[0].meta.id.clone();
    let copy = h.wait_idle(&thread).await.meta.workspace.expect("the thread has no copy");
    assert!(copy.path.join("note.txt").is_file());
    assert!(!h.project.join("note.txt").exists(), "the file landed in the project folder");

    // What it changed, then commit and merge, all from the typing box.
    command(&mut term, "/diff");
    term.see_all(&["Changed files", "note.txt", "added"]);
    term.press(ESC);
    term.say("/commit Add a note");
    term.see("Committed as ");
    command(&mut term, "/merge");
    term.see("Merged octet/write-note");
    assert!(h.project.join("note.txt").is_file(), "the merge did not reach the project folder");
    command(&mut term, "/isolation");
    term.see("works in its own copy of the project");

    term.say("/quit");
    assert_eq!(term.closed(), 0);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_an_account_it_says_how_to_connect_one() {
    let h = Harness::start("screen-empty").await;
    let mut term = Terminal::open(&h);
    term.see_all(&["/account add claude", "no account connected"]);
    term.say("hello?");
    term.see("Connect an account first");
    assert!(h.client.threads(true).await.unwrap().is_empty(), "no thread is made for a refused message");
    term.press("\x03"); // Ctrl+C clears what was typed.

    // Connecting an account from inside: the screen steps aside while the
    // provider's own sign-in is followed, and comes back afterwards.
    // (The hint on the screen already shows these words: `say` waits for
    // them in the box.)
    term.say("/account add claude");
    term.see("Signing in to Claude Code with its own sign-in.");
    term.see("Connected Claude Code account \"fake@example.com\"");
    term.see("Press Enter to continue.");
    term.press(ENTER);
    let screen = term.see_all(&["Type what you want done"]);
    assert!(!screen.contains("no account connected"), "{screen}");
    assert_eq!(h.client.accounts().await.unwrap().len(), 1);
    term.say("now it works");
    term.see("You said: now it works");

    term.press("\x03"); // With nothing typed, Ctrl+C closes the window.
    assert_eq!(term.closed(), 0);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn profiles_switches_and_sub_agents_at_the_keyboard() {
    let h = Harness::start("screen-routing").await;
    h.account("claude", "work").await;
    h.account("codex", "play").await;
    // Wait for background catalog discovery from the stand-in so `sonnet`
    // resolves deterministically to the stand-in's `sonnet` rather than the
    // built-in fallback (`claude-sonnet-5-6`) under heavy CPU load.
    let deadline = std::time::Instant::now() + common::PATIENCE;
    while !h
        .client
        .catalog(false)
        .await
        .unwrap()
        .iter()
        .any(|c| c.provider == "claude" && c.models.iter().any(|m| m.id == "sonnet"))
    {
        assert!(std::time::Instant::now() < deadline, "stand-in claude catalog never arrived");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let mut term = Terminal::open(&h);
    term.see("Type what you want done");

    // A Model Profile, made by command, is offered in the model switcher.
    term.say("/profile set coder sonnet high; codex");
    term.see("Profile coder:");
    term.press(F2);
    term.see_all(&["Model Profiles", "coder", "New profile"]);
    term.press(ESC);

    // A new thread on the profile starts on its first row.
    term.say("/profile coder");
    term.see("profile coder");
    term.say("[model]");
    term.see("model=sonnet effort=high");
    term.see("coder: ");
    let threads = h.client.threads(false).await.unwrap();
    assert_eq!(threads[0].meta.profile.as_deref(), Some("coder"));
    let first = threads[0].meta.id.clone();
    h.wait_idle(&first).await;

    // Switches: Enter flips the one under the cursor.
    assert!(!h.client.settings().await.unwrap().failover);
    term.say("/settings");
    term.see_all(&["Enter or Space switch on/off", "failover", "keep-awake"]);
    term.press(ENTER);
    let deadline = std::time::Instant::now() + common::PATIENCE;
    while !h.client.settings().await.unwrap().failover {
        assert!(std::time::Instant::now() < deadline, "the switch did not change");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    term.press(ESC);
    term.say("/settings notifications off");
    term.see("notifications is now off.");

    // The agents, and a sub-agent shown under the thread that asked for it.
    term.say("/agents");
    term.see_all(&["code-reviewer", "read-only"]);
    term.press(ESC);
    term.say("[delegate:explorer:codex] [model]");
    term.see("Delegate said:");
    term.see("↳ ");
    h.wait_idle(&first).await;

    // Setting an account aside from the chat box.
    term.say("/account pause play");
    term.see("play is set aside");
    term.say("/account resume play");
    term.see("play is in use again");

    term.say("/quit");
    assert_eq!(term.closed(), 0);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn automations_and_threads_to_look_at_at_the_keyboard() {
    use octet_core::model::Isolation;
    use octet_core::proto::{Automation, Schedule};

    let h = Harness::start("screen-automations").await;
    h.account("claude", "work").await;
    // An automation (switched off, so it only runs when asked) whose run
    // finished while no window was open.
    let wanted = Automation {
        id: String::new(),
        name: "Owl".into(),
        prompt: "hello from the night".into(),
        project_dir: h.project.clone(),
        target: None,
        profile: None,
        permission: None,
        isolation: Isolation::Folder,
        schedule: Schedule::Every { minutes: 60 },
        enabled: false,
        last_run: None,
        last_thread: None,
        next_run: None,
        reuse_thread: false,
        thread_id: None,
        effort: None,
        last_error: None,
        gate_command: None,
        quiet_if_unchanged: false,
        single_pin: false,
        follow_model: false,
        last_gate_skipped_at: None,
    };
    let made = h.client.put_automation(wanted).await.unwrap().remove(0);
    let run = h.client.run_automation(&made.id).await.unwrap().meta.id;
    h.wait_for(&run, |thread| thread.meta.status == ThreadStatus::Idle && thread.meta.unread).await;

    // Its thread is marked in the list as not looked at yet.
    let mut term = Terminal::open(&h);
    term.see("Type what you want done");
    term.see("• Owl · ");

    // The automations, when each runs next, and what waits to be looked at.
    command(&mut term, "/automations");
    term.see_all(&["To look at", "Automations", "every hour · switched off", "last run just now"]);

    // Enter opens the latest run, and opening it is looking at it.
    term.press(ENTER);
    term.see("You said: hello from the night");
    h.wait_for(&run, |thread| !thread.meta.unread).await;
    term.settled("the mark to go", |screen| !screen.contains("• Owl"));

    term.say("/quit");
    assert_eq!(term.closed(), 0);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn attaching_a_file_and_the_tool_servers_at_the_keyboard() {
    let h = Harness::start("screen-attach").await;
    h.account("claude", "work").await;
    std::fs::write(h.project.join("notes.txt"), "the word is heron\n").unwrap();
    let (ok, said) =
        h.octet(&["mcp", "add", "github", "--env", "TOKEN=tok-s3cret-zebra", "--", "npx", "server-github"]);
    assert!(ok, "{said}");
    let mut term = Terminal::open(&h);
    term.see("Type what you want done");

    // A file is attached by name (Tab completes it) and waits above the box.
    term.press("/attach not");
    term.typed("/attach not");
    term.press(TAB);
    term.typed("/attach notes.txt");
    term.press(ENTER);
    term.see_all(&[
        "Attached notes.txt. It goes with your next message.",
        "notes.txt   · /attach clear removes them",
    ]);
    term.say("/attach nothing-here.txt");
    term.see("There is no file at ");

    // It goes with the next message, and the conversation shows it.
    term.say("what is in it?");
    term.see_all(&["Attached files:", "You said: what is in it?"]);
    term.settled("the file to be on its way", |screen| !screen.contains("/attach clear removes them"));
    let thread = h.client.threads(false).await.unwrap().remove(0).meta.id;
    h.wait_idle(&thread).await;
    let sent = h.history(&thread).await;
    let attached = sent.iter().find_map(|event| match &event.kind {
        octet_core::event::EventKind::UserMessage { attachments, .. } => Some(attachments.clone()),
        _ => None,
    });
    assert_eq!(attached.unwrap()[0].path, h.project.join("notes.txt"));

    // Attached and taken off again.
    term.say("/attach notes.txt");
    term.see("/attach clear removes them");
    term.say("/attach clear");
    term.see("Nothing is attached any more.");
    term.settled("the line to go", |screen| !screen.contains("/attach clear removes them"));

    // The tool servers and their state; never a value.
    command(&mut term, "/mcp");
    let screen = term.see_all(&["Tool servers", "github", "npx server-github", "(values: TOKEN)"]);
    assert!(!screen.contains("zebra"), "{screen}");
    term.press(ESC);

    term.say("/quit");
    assert_eq!(term.closed(), 0);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stopped_thread_is_not_marked_unread_or_done() {
    let h = Harness::start("stop-unread").await;
    h.account("claude", "work").await;
    // Create the thread without subscribing so no window is watching it.
    let id = h.client.create_thread(&h.project, None, None, None).await.unwrap().meta.id;

    // Start a slow turn with no window subscribed, then stop it.
    h.hold(true);
    h.client.send(&id, "[slow] take a while").await.unwrap();
    h.wait_for(&id, |thread| thread.meta.status == ThreadStatus::Running).await;
    h.client.interrupt(&id).await.unwrap();
    h.hold(false);
    h.wait_idle(&id).await;

    let snap = h.snapshot(&id).await;
    assert_eq!(snap.meta.last_stop, Some(octet_core::event::StopReason::Interrupted));
    assert!(!snap.meta.unread, "a stopped (interrupted) thread must not be marked unread / Done");

    // By contrast, a completed unwatched turn sets last_stop = Completed and unread = true.
    h.client.send(&id, "finish normally").await.unwrap();
    h.wait_for(&id, |thread| {
        thread.meta.status == ThreadStatus::Idle
            && thread.meta.last_stop == Some(octet_core::event::StopReason::Completed)
    })
    .await;
    let done = h.snapshot(&id).await;
    assert_eq!(done.meta.last_stop, Some(octet_core::event::StopReason::Completed));
    assert!(done.meta.unread, "an unwatched completed turn should be marked unread");

    h.finish().await;
}
