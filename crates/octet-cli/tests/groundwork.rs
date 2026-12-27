//! What reaching Octet from other devices stands on: a request can be sent
//! twice without being done twice, the engine says what it can do, it can
//! be told to stay up, and signing in is a short conversation instead of a
//! terminal window.

mod common;

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use common::*;
use octet_core::event::EventKind;
use octet_core::proto::{Request, Response, SignInStep};

/// Every test of this file starts its engine with these, so that the one
/// about staying on does not have to wait half an hour.
const SETTINGS: [(&str, &str); 1] = [("OCTET_ENGINE_IDLE_SECS", "2")];

fn user_messages(events: &[octet_core::event::Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::UserMessage { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

// ───────────────────────── a request can be repeated safely ─────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn a_request_sent_again_under_its_name_is_not_done_again() {
    let mut h = Harness::start_with("repeat", &SETTINGS).await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    let send = |text: &str| Request::Send {
        thread: thread.clone(),
        text: text.into(),
        attachments: Vec::new(),
        wait_for_helpers: false,
        from_thread: None,
        from_title: None,
    };

    // The same message twice under one name, as a phone does that is not
    // sure its first try arrived: one message, one answer.
    assert!(matches!(h.client.request_as("m-1", send("hello")).await, Ok(Response::Ok)));
    assert!(matches!(h.client.request_as("m-1", send("hello")).await, Ok(Response::Ok)));
    h.turn(&thread).await;
    h.wait_idle(&thread).await;
    // Also long after the answer.
    assert!(matches!(h.client.request_as("m-1", send("hello")).await, Ok(Response::Ok)));
    tokio::time::sleep(Duration::from_millis(500)).await;
    let snapshot = h.wait_idle(&thread).await;
    assert!(snapshot.queue.is_empty(), "the repeated message was queued");
    assert_eq!(user_messages(&h.history(&thread).await), ["hello"]);

    // The same name on something else is a mix-up, and nothing is done.
    let mixed = h.client.request_as("m-1", send("something else")).await.unwrap_err().to_string();
    assert!(mixed.contains("different content"), "{mixed}");
    let stop = h.client.request_as("m-1", Request::Interrupt { thread: thread.clone() }).await;
    assert!(stop.unwrap_err().to_string().contains("different content"));

    // A failure is remembered like any other answer.
    let empty = h.client.request_as("m-2", send("  ")).await.unwrap_err().to_string();
    assert_eq!(empty, "There is nothing to send.");
    assert_eq!(h.client.request_as("m-2", send("  ")).await.unwrap_err().to_string(), empty);

    // Without a name everything is as it always was: twice is twice.
    h.client.send(&thread, "again").await.unwrap();
    h.turn(&thread).await;
    h.client.send(&thread, "again").await.unwrap();
    h.turn(&thread).await;
    h.wait_idle(&thread).await;
    assert_eq!(user_messages(&h.history(&thread).await), ["hello", "again", "again"]);

    // What belongs to no thread: one new thread, however often it is asked for.
    let project = h.project.clone();
    let create = || Request::ThreadCreate {
        project_dir: project.clone(),
        target: None,
        account: None,
        permission: None,
        title: Some("Made once".into()),
        profile: None,
        isolation: None,
    };
    let Response::Thread(made) = h.client.request_as("new-1", create()).await.unwrap() else { panic!() };
    let Response::Thread(same) = h.client.request_as("new-1", create()).await.unwrap() else { panic!() };
    assert_eq!(made.meta.id, same.meta.id);
    let titled = |threads: &[octet_core::proto::ThreadSnapshot]| {
        threads.iter().filter(|thread| thread.meta.title == "Made once").count()
    };
    assert_eq!(titled(&h.client.threads(true).await.unwrap()), 1);

    // A request that is answered later (it copies the conversation), sent
    // twice at the same moment: both get the one answer.
    let fork = || Request::Fork { thread: thread.clone(), seq: None };
    let (first, second) =
        tokio::join!(h.client.request_as("fork-1", fork()), h.client.request_as("fork-1", fork()));
    let (Response::Thread(first), Response::Thread(second)) = (first.unwrap(), second.unwrap()) else {
        panic!()
    };
    assert_eq!(first.meta.id, second.meta.id);
    let before = h.client.threads(true).await.unwrap().len();

    // Reading, and following a thread, is never answered from memory.
    let (_, events) = match h
        .client
        .request_as("read-1", Request::ThreadSubscribe { thread: thread.clone(), from_seq: 0 })
        .await
        .unwrap()
    {
        Response::Subscribed { thread, events } => (thread, events),
        other => panic!("{other:?}"),
    };
    assert!(!events.is_empty());
    assert!(matches!(h.client.request_as("read-1", Request::Status).await, Ok(Response::Status(_))));

    // A name has to be 1 to 64 characters.
    let long = h.client.request_as(&"x".repeat(65), send("no")).await.unwrap_err().to_string();
    assert!(long.contains("1 to 64 characters"), "{long}");
    assert!(h.client.request_as("", send("no")).await.is_err());

    // All of it holds after the engine has been restarted.
    octet_engine::stop_engine(&h.paths, false).await.unwrap();
    h.reconnect().await;
    h.subscribe(&thread, u64::MAX).await;
    assert!(matches!(h.client.request_as("m-1", send("hello")).await, Ok(Response::Ok)));
    assert_eq!(h.client.request_as("m-2", send("  ")).await.unwrap_err().to_string(), empty);
    let Response::Thread(still) = h.client.request_as("new-1", create()).await.unwrap() else { panic!() };
    assert_eq!(still.meta.id, made.meta.id);
    let Response::Thread(forked) = h.client.request_as("fork-1", fork()).await.unwrap() else { panic!() };
    assert_eq!(forked.meta.id, first.meta.id);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(h.client.threads(true).await.unwrap().len(), before);
    assert_eq!(user_messages(&h.history(&thread).await), ["hello", "again", "again"]);
    // And a new name is a new request.
    assert!(matches!(h.client.request_as("m-3", send("after the restart")).await, Ok(Response::Ok)));
    h.turn(&thread).await;
    h.wait_idle(&thread).await;
    assert_eq!(
        user_messages(&h.history(&thread).await).last().map(String::as_str),
        Some("after the restart")
    );
    h.finish().await;
}

// ───────────────────────── what the engine can do ─────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn the_engine_says_what_it_can_do() {
    let h = Harness::start_with("capabilities", &SETTINGS).await;
    for name in
        ["terminals", "request_ids", "sign_in", "stay_on", "voice", "folders", "connect", "shared", "browser"]
    {
        assert!(h.client.can(name), "{name} is missing from {:?}", h.client.capabilities());
    }
    // What is not built yet is not claimed.
    for name in ["sealed_keys", "machines", ""] {
        assert!(!h.client.can(name), "{name}");
    }
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn how_dictation_is_set_up_is_kept_and_kept_small() {
    use octet_core::proto::Voice;

    let h = Harness::start_with("voice-settings", &SETTINGS).await;
    let mut settings = h.client.settings().await.unwrap();
    assert_eq!(settings.voice, Voice::default(), "nothing is set up at first");

    settings.voice = Voice {
        model: Some("parakeet-ultra".into()),
        language: Some("x".repeat(41)),
        words: vec!["  Octet ".into(), String::new(), "w".repeat(100_000)],
    };
    let kept = h.client.set_settings(settings).await.unwrap().voice;
    let expected = Voice {
        model: Some("parakeet-ultra".into()),
        language: None,
        words: vec!["Octet".into(), "w".repeat(60)],
    };
    assert_eq!(kept, expected);
    // It is what the engine has, not only what it answered.
    assert_eq!(h.client.settings().await.unwrap().voice, expected);
    h.finish().await;
}

// ───────────────────────── staying on ─────────────────────────

/// A home folder of its own, and `octet` run in it the way it is typed.
/// (Each command is a window that is gone again when it has answered:
/// a test's own connection would count as somebody looking.)
struct Typed {
    home: std::path::PathBuf,
}

impl Typed {
    fn new(name: &str) -> Self {
        setup(&SETTINGS);
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        std::fs::create_dir_all(&home).unwrap();
        Self { home }
    }

    fn octet(&self, args: &[&str]) -> Command {
        let mut command = Command::new(octet_binary());
        command.args(args).env("OCTET_HOME", &self.home).stdin(Stdio::null());
        command
    }

    /// Everything the command printed.
    fn said(&self, args: &[&str]) -> String {
        let output = self.octet(args).output().expect("could not run octet");
        format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr))
    }

    /// The engine that is serving this home folder, by its process id.
    /// (`engine status` does not start one.)
    fn engine(&self) -> Option<String> {
        let status = self.said(&["engine", "status"]);
        status.split("(pid ").nth(1).and_then(|rest| rest.split(')').next().map(str::to_string))
    }
}

#[test]
fn told_to_stay_on_the_engine_does_not_leave_when_nothing_is_going_on() {
    let typed = Typed::new("stay-on");
    assert!(typed.said(&["settings"]).contains("stay-on              off"), "it is off unless switched on");
    let said = typed.said(&["settings", "stay-on", "on"]);
    assert!(
        said.contains("stay-on is now on.") && said.contains("keeps running in the background"),
        "{said}"
    );
    let engine = typed.engine().expect("no engine is running");
    // On Linux and macOS the system is asked to start it with the computer; a test
    // only gets the file that would be registered.
    let service = typed.home.join("autostart").join(if cfg!(target_os = "macos") {
        "app.octet.engine.plist"
    } else {
        "octet.service"
    });
    if cfg!(target_os = "linux") {
        let text = std::fs::read_to_string(&service).unwrap();
        assert!(
            text.contains(
                " __engine --stay
"
            ) && text.contains("KillMode=process"),
            "{text}"
        );
        assert!(text.contains(&format!("OCTET_HOME={}", typed.home.display())), "{text}");
    } else if cfg!(target_os = "macos") {
        let text = std::fs::read_to_string(&service).unwrap();
        assert!(
            text.contains("<string>app.octet.engine</string>")
                && text.contains("<string>__engine</string>")
                && text.contains("<key>AbandonProcessGroup</key>"),
            "{text}"
        );
        assert!(text.contains(&typed.home.display().to_string()), "{text}");
    } else {
        assert!(!service.exists());
    }

    // Nobody is connected and nothing runs, well past the two seconds
    // after which it would otherwise leave.
    std::thread::sleep(Duration::from_secs(7));
    assert_eq!(typed.engine(), Some(engine), "the engine left although it was told to stay on");

    // Switched off, it leaves again as it always did.
    assert!(typed.said(&["settings", "stay-on", "off"]).contains("stay-on is now off."));
    assert!(!service.exists(), "the service's file is still there");
    std::thread::sleep(Duration::from_secs(7));
    assert_eq!(typed.engine(), None, "the engine never left");
}

#[test]
fn the_engine_started_to_stay_waits_for_the_one_that_is_serving() {
    let typed = Typed::new("staying");
    let said = |args: &[&str]| typed.said(args);
    // An engine a window started is serving. (It is told to stay, so that
    // it is still there when the second one looks.)
    assert!(said(&["settings", "stay-on", "on"]).contains("stay-on is now on."));
    let first = typed.engine().expect("no engine is running");
    // The system's service starts another: it waits instead of leaving.
    let mut staying =
        typed.octet(&["__engine", "--stay"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    std::thread::sleep(Duration::from_secs(3));
    assert!(staying.try_wait().unwrap().is_none(), "the engine that was to stay has left");
    assert_eq!(typed.engine(), Some(first), "the engine that was serving was pushed aside");

    // The first one stops: the one that waited is the engine now.
    assert!(said(&["engine", "stop"]).contains("Engine stopped"));
    let deadline = std::time::Instant::now() + PATIENCE;
    let took_over = loop {
        if let Some(pid) = typed.engine() {
            break pid;
        }
        assert!(std::time::Instant::now() < deadline, "nothing took over");
        std::thread::sleep(Duration::from_millis(300));
    };
    assert_eq!(took_over, staying.id().to_string(), "another engine than the waiting one took over");
    assert!(said(&["settings", "stay-on", "off"]).contains("stay-on is now off."));
    assert!(said(&["engine", "stop"]).contains("Engine stopped"));
    let left = staying.wait().unwrap();
    assert!(left.success(), "the engine that stayed did not end cleanly");
}

// ───────────────────────── signing in without a terminal ─────────────────────────

fn folders_in(dir: &Path) -> usize {
    std::fs::read_dir(dir).map(|entries| entries.count()).unwrap_or(0)
}

/// Every file under `dir` that holds `needle`, as bytes.
fn files_holding(dir: &Path, needle: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(dir) = todo.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                todo.push(path);
            } else if let Ok(bytes) = std::fs::read(&path) {
                if bytes.windows(needle.len()).any(|window| window == needle.as_bytes()) {
                    found.push(path.display().to_string());
                }
            }
        }
    }
    found
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_in_from_another_device_is_a_short_conversation() {
    let mut h = Harness::start_with("sign-in", &SETTINGS).await;
    h.sign_ins_wait();
    let profiles = h.paths.profiles_dir();

    // Claude Code, with nobody at the machine: an address for any device
    // that ends in a code, and (because `octet` stood in for the browser,
    // so that nothing opened here) the one that only works on the machine.
    let step = h.client.sign_in_start("claude", Some("work".into()), true).await.unwrap();
    let address = step.address.clone().expect("no address");
    assert!(address.starts_with("https://fake.example/oauth/authorize?code=true"), "{address}");
    assert!(address.contains("fake.example%2Fcode%2Fcallback"), "{address}");
    let local = step.local_address.clone().expect("the address for the machine itself is missing");
    assert!(local.contains("localhost%3A59308") && !local.contains('"'), "{local}");
    assert!(step.wants_code && !step.opened && step.show_code.is_none(), "{step:?}");
    assert_eq!(step.provider, "claude");

    // Half a code: the vendor's program says so and waits for another.
    // What it says reaches the person; the sign-in goes on.
    h.client.sign_in_code(&step.id, "half-a-code-77").await.unwrap();
    let said = h.sign_in_said(&step.id).await;
    assert_eq!(said, "That doesn't look like the full code. Copy all of it, including the # in the middle.");

    // A wrong code: the vendor's program says no, in a sentence without the code.
    h.client.sign_in_code(&step.id, "a-wrong-code-123").await.unwrap();
    let refused = h.sign_in_done(&step.id).await.unwrap_err();
    assert!(
        refused.starts_with("Claude Code did not finish signing in. It said: Couldn't log in"),
        "{refused}"
    );
    assert!(!refused.contains("a-wrong-code-123") && !refused.contains("http"), "{refused}");
    assert!(h.client.accounts().await.unwrap().is_empty());
    assert_eq!(folders_in(&profiles), 0, "the folder of a sign-in that failed is still there");
    // It is over: a code for it has nowhere to go.
    let late = h.client.sign_in_code(&step.id, "good-code").await.unwrap_err().to_string();
    assert!(late.contains("no longer under way"), "{late}");

    // Again, with the right code. Asked for twice under one name (the
    // phone was not sure): one sign-in, the same answer.
    let start = || Request::SignInStart {
        provider: "claude".into(),
        label: Some("work".into()),
        device: true,
        account: None,
        code_free: false,
        again: None,
    };
    let Response::SignIn(step) = h.client.request_as("sign-in-1", start()).await.unwrap() else { panic!() };
    let Response::SignIn(same) = h.client.request_as("sign-in-1", start()).await.unwrap() else { panic!() };
    assert_eq!(step, same);
    h.client.sign_in_code(&step.id, " good-code \n").await.unwrap();
    let account = h.sign_in_done(&step.id).await.unwrap();
    assert_eq!((account.provider.as_str(), account.label.as_str()), ("claude", "work"));
    assert_eq!(account.identity.as_deref(), Some("fake@example.com (max)"));
    let folder = account.profile_dir.clone().expect("a subscription account has a folder of its own");
    assert!(folder.starts_with(&profiles) && folder.join("fake-login.json").is_file());
    assert_eq!(h.client.accounts().await.unwrap(), std::slice::from_ref(&account));

    // The account works.
    let thread = h.thread().await;
    let said = answer(&h.ask(&thread, "hello").await);
    assert_eq!(said, "You said: hello");

    // Codex from another device: a page, and a code to type in there.
    let step = h.client.sign_in_start("codex", None, true).await.unwrap();
    assert_eq!(
        step,
        SignInStep {
            id: step.id.clone(),
            provider: "codex".into(),
            address: Some("https://fake.example/codex/device".into()),
            show_code: Some("FAKE-C0DE9".into()),
            ..SignInStep::default()
        }
    );
    // There is nothing to paste for this one.
    h.approve_sign_in();
    let codex = h.sign_in_done(&step.id).await.unwrap();
    assert_eq!(codex.provider, "codex");
    assert_eq!(h.client.accounts().await.unwrap().len(), 2);

    // The addresses and the codes went to the person and nowhere else:
    // nothing of them is in Octet's files (its database, its logs, the
    // folder a sign-in uses while it runs).
    h.wait_idle(&thread).await;
    for secret in ["fake.example", "good-code", "a-wrong-code-123", "half-a-code-77", "FAKE-C0DE9"] {
        let found = files_holding(h.paths.root(), secret);
        assert!(found.is_empty(), "`{secret}` was written to {found:?}");
    }
    assert!(!h.paths.root().join("sign-in").read_dir().is_ok_and(|mut left| left.next().is_some()));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_in_at_the_machine_leaves_the_browser_to_the_vendors_program() {
    let mut h = Harness::start_with("sign-in-here", &SETTINGS).await;
    h.sign_ins_wait();
    let profiles = h.paths.profiles_dir();

    // Claude Code opens the browser itself; the address with a code is
    // there for when it could not.
    let step = h.client.sign_in_start("claude", None, false).await.unwrap();
    assert!(step.opened && step.wants_code && step.local_address.is_none(), "{step:?}");
    assert!(step.address.as_deref().is_some_and(|address| address.contains("code%2Fcallback")), "{step:?}");
    h.approve_sign_in();
    let account = h.sign_in_done(&step.id).await.unwrap();
    // No name was given: it is called after who signed in.
    assert_eq!(account.label, "fake@example.com");

    // Codex too, and it says so on its error output.
    let step = h.client.sign_in_start("codex", None, false).await.unwrap();
    let local = step.local_address.clone().expect("no address");
    assert!(local.starts_with("https://fake.example/oauth/authorize?"), "{local}");
    assert!(
        step.opened && !step.wants_code && step.address.is_none() && step.show_code.is_none(),
        "{step:?}"
    );
    assert_eq!(folders_in(&profiles), 2);

    // Given up: the vendor's program is stopped and nothing is left behind.
    h.client.sign_in_cancel(&step.id).await.unwrap();
    let late = h.client.sign_in_code(&step.id, "x").await.unwrap_err().to_string();
    assert!(late.contains("no longer under way"), "{late}");
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while folders_in(&profiles) != 1 {
        assert!(tokio::time::Instant::now() < deadline, "the folder of a sign-in that was given up stays");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // An approval that comes now is nobody's.
    assert_eq!(h.client.accounts().await.unwrap().len(), 1);

    // A second sign-in to the same program takes the place of the first.
    let first = h.client.sign_in_start("codex", None, true).await.unwrap();
    let second = h.client.sign_in_start("codex", Some("second".into()), true).await.unwrap();
    assert_ne!(first.id, second.id);
    let replaced = h.sign_in_done(&first.id).await.unwrap_err();
    assert_eq!(replaced, "Another sign-in was started in its place.");
    h.approve_sign_in();
    let account = h.sign_in_done(&second.id).await.unwrap();
    assert_eq!((account.provider.as_str(), account.label.as_str()), ("codex", "second"));
    assert_eq!(h.client.accounts().await.unwrap().len(), 2);
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while folders_in(&profiles) != 2 {
        assert!(tokio::time::Instant::now() < deadline, "the folder of the replaced sign-in stays");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // The engine is stopped in the middle of a sign-in: the vendor's
    // program is stopped with it, and nothing of the sign-in stays.
    let scratch = h.paths.root().join("sign-in");
    let step = h.client.sign_in_start("claude", None, true).await.unwrap();
    assert!(step.local_address.is_some() && folders_in(&scratch) == 1 && folders_in(&profiles) == 3);
    octet_engine::stop_engine(&h.paths, false).await.unwrap();
    assert_eq!((folders_in(&scratch), folders_in(&profiles)), (0, 2), "a stopped sign-in left something");
    // And what an engine that had no time to tidy up left is cleared away
    // by the next one: the sign-in's own folder, and the folder made for
    // the login nobody got. A folder an account uses is never touched.
    let (lost, orphan) = (scratch.join("lost"), profiles.join("nobody"));
    let wrong = scratch.join("wrong");
    for dir in [&lost, &orphan, &wrong] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(lost.join("address.txt"), "https://fake.example/left-behind").unwrap();
    std::fs::write(lost.join("folder"), orphan.to_string_lossy().as_bytes()).unwrap();
    let in_use = account.profile_dir.clone().unwrap();
    std::fs::write(wrong.join("folder"), in_use.to_string_lossy().as_bytes()).unwrap();
    h.reconnect().await;
    assert_eq!((folders_in(&scratch), folders_in(&profiles)), (0, 2));
    assert!(in_use.join("fake-login.json").is_file() && !orphan.exists());
    assert_eq!(h.client.accounts().await.unwrap().len(), 2);

    // The programs whose sign-in was never followed for real say how it
    // is done instead.
    for provider in ["opencode", "kimi"] {
        let refused = h.client.sign_in_start(provider, None, false).await.unwrap_err().to_string();
        assert!(refused.contains("without a terminal") && refused.contains("octet account add"), "{refused}");
    }
    assert!(h.client.sign_in_start("nobody", None, false).await.is_err());
    assert!(h.client.sign_in_start("openai-api", None, false).await.is_err());
    h.finish().await;
}

#[test]
fn the_account_command_signs_in_the_same_way() {
    setup(&SETTINGS);
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("sign-in-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let home = root.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let octet = |args: &[&str]| {
        let mut command = Command::new(octet_binary());
        command.args(args).env("OCTET_HOME", &home).stdout(Stdio::piped()).stderr(Stdio::piped());
        command
    };
    let finish = |mut child: std::process::Child| {
        let (mut out, mut err) = (String::new(), String::new());
        child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
        child.stderr.take().unwrap().read_to_string(&mut err).unwrap();
        (child.wait().unwrap().success(), out, err)
    };

    // The provider's own program in this terminal, as before, when asked for.
    let old = octet(&["account", "add", "claude", "--terminal", "--label", "old way"])
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let (ok, out, err) = finish(old);
    assert!(
        ok && out.contains("Your browser will open")
            && out.contains("Connected Claude Code account \"old way\""),
        "{out}{err}"
    );

    std::fs::write(home.join("fake-sign-in"), "").unwrap();
    // Codex on another device: the page and the code are shown, and the
    // command waits until the sign-in is approved there.
    let codex = octet(&["account", "add", "codex", "--device"]).stdin(Stdio::null()).spawn().unwrap();
    std::thread::sleep(Duration::from_secs(2));
    std::fs::write(home.join("fake-approve"), "").unwrap();
    let (ok, out, err) = finish(codex);
    assert!(ok, "{out}{err}");
    for expected in ["https://fake.example/codex/device", "FAKE-C0DE9", "Connected Codex account"] {
        assert!(out.contains(expected), "`{expected}` is missing from:\n{out}");
    }

    // Claude Code on another device: the code the page shows is typed here.
    let mut claude = octet(&["account", "add", "claude", "--device", "--label", "typed"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut keyboard = claude.stdin.take().unwrap();
    std::thread::sleep(Duration::from_secs(2));
    // (Half of it first: what the provider's program says to that is
    // shown, and the next line typed is passed on again.)
    keyboard.write_all(b"half-of-it\n").unwrap();
    keyboard.flush().unwrap();
    std::thread::sleep(Duration::from_secs(1));
    keyboard.write_all(b"good-code\n").unwrap();
    keyboard.flush().unwrap();
    let (ok, out, err) = finish(claude);
    drop(keyboard);
    assert!(ok, "{out}{err}");
    for expected in [
        "Claude Code says: That doesn't look like the full code.",
        "Open this page on any device",
        "https://fake.example/oauth/authorize?code=true",
        "Paste the code here",
        "Connected Claude Code account \"typed\"",
    ] {
        assert!(out.contains(expected), "`{expected}` is missing from:\n{out}");
    }

    // A wrong code ends it with what the provider's program said.
    let mut claude = octet(&["account", "add", "claude", "--device"]).stdin(Stdio::piped()).spawn().unwrap();
    let mut keyboard = claude.stdin.take().unwrap();
    std::thread::sleep(Duration::from_secs(2));
    keyboard.write_all(b"not-it\n").unwrap();
    keyboard.flush().unwrap();
    let (ok, out, err) = finish(claude);
    drop(keyboard);
    assert!(
        !ok && err.contains("did not finish signing in") && err.contains("wasn't accepted"),
        "{out}{err}"
    );

    let listed = octet(&["account", "list"]).stdin(Stdio::null()).output().unwrap();
    let listed = String::from_utf8_lossy(&listed.stdout).into_owned();
    assert_eq!(listed.lines().count(), 3, "{listed}");
    let _ = octet(&["engine", "stop"]).stdin(Stdio::null()).output();
}

#[tokio::test(flavor = "multi_thread")]
async fn client_request_as_deduplicates_send_across_reconnect() {
    let mut h = Harness::start_with("send-dedup", &SETTINGS).await;
    h.account("claude", "mine").await;
    let thread = h.thread().await;

    let req = Request::Send {
        thread: thread.clone(),
        text: "only send once".into(),
        attachments: Vec::new(),
        wait_for_helpers: false,
        from_thread: None,
        from_title: None,
    };
    let request_id = "send-dedup-test-id-1";

    // First send succeeds and runs one turn.
    let first = h.client.request_as(request_id, req.clone()).await.unwrap();
    assert!(matches!(first, Response::Ok), "{first:?}");
    let events = h.turn(&thread).await;
    assert!(answer(&events).contains("only send once"), "{events:?}");

    // Reconnect a brand-new local Client and replay the exact same request_id:
    // the engine must return the cached Ok without sending a second message.
    let (client2, _rx2) = octet_engine::connect(&h.paths).await.unwrap();
    let second = client2.request_as(request_id, req).await.unwrap();
    assert!(matches!(second, Response::Ok), "{second:?}");

    // Give the runner a moment in case a duplicate had erroneously been queued.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let all = octet_core::eventlog::read(&h.paths.events_file(&thread), 0).unwrap();
    let user_messages: Vec<_> = all
        .iter()
        .filter(|e| matches!(&e.kind, EventKind::UserMessage { text, .. } if text == "only send once"))
        .collect();
    assert_eq!(
        user_messages.len(),
        1,
        "replayed request_id must not send a second message: {user_messages:?}"
    );

    h.finish().await;
}
