//! Signing in never opens a console window: Antigravity's own sign-in is
//! followed in the dialog (`agy acp --login`), and every program's own
//! sign-in can run in a terminal of the engine's that belongs to the window
//! that asked and to nothing else (`Request::SignInTerminal`). Stand-ins
//! only: no real program, account or network.

mod common;

use std::path::Path;
use std::time::Duration;

use common::process::Seen;
use common::*;
use octet_core::model::Account;
use octet_core::proto::Request;

/// Every file under `dir` that holds `needle`.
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

/// The starts of the fake `agy` written down so far.
fn agy_starts(h: &Harness) -> Vec<serde_json::Value> {
    std::fs::read_to_string(h.agy_home().join("acp-record.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter_map(|entry| entry.get("start").cloned())
        .collect()
}

/// The process numbers of the fake programs that wrote `who` down.
fn pids_of(h: &Harness, who: &str) -> Vec<u32> {
    h.fake_record()
        .iter()
        .filter(|entry| entry["who"] == who)
        .filter_map(|entry| entry["pid"].as_u64())
        .map(|pid| pid as u32)
        .collect()
}

/// Wait until a fake program has written `who` down `count` times.
async fn started(h: &Harness, who: &str, count: usize) -> Seen {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        let pids = pids_of(h, who);
        if pids.len() >= count {
            return Seen::now(pids[count - 1]);
        }
        assert!(tokio::time::Instant::now() < deadline, "`{who}` was not started");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Wait until the process seen has stopped.
async fn gone(seen: &Seen, what: &str) {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while seen.runs() {
        assert!(tokio::time::Instant::now() < deadline, "{what} still runs");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

const SIGNED_IN: &str = "Google account (signed in to Antigravity on this computer)";

/// A window of its own, on a connection of its own that goes when it is
/// dropped (a `Client`'s stays while the engine does), with a sign-in
/// terminal open: (the connection, the terminal's id).
async fn window_with_a_sign_in_terminal(h: &Harness, provider: &str) -> (octet_core::ipc::Conn, String) {
    use octet_core::proto::{EngineFrame, Hello, Response, Role, UiFrame, Welcome};
    let mut conn = octet_core::ipc::connect(&h.paths.socket()).await.unwrap();
    let hello = Hello {
        role: Role::Ui,
        version: octet_core::version().to_string(),
        protocol: octet_core::PROTOCOL,
        thread: None,
        terminal: None,
        background: false,
    };
    conn.writer.write(&hello).await.unwrap();
    conn.reader.read::<Welcome>().await.unwrap().unwrap().unwrap();
    let asked = Request::SignInTerminal { provider: provider.into(), cols: 80, rows: 24 };
    conn.writer.write(&UiFrame { id: 1, req: asked, request_id: None }).await.unwrap();
    loop {
        let frame = tokio::time::timeout(PATIENCE, conn.reader.read::<EngineFrame>()).await.unwrap();
        if let Ok(Some(Ok(EngineFrame::Response { id: 1, ok, err }))) = frame {
            let Some(Response::Terminal(terminal)) = ok else { panic!("refused: {err:?}") };
            return (conn, terminal.id);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn antigravity_is_signed_in_in_the_dialog_with_its_own_program() {
    let mut h = Harness::start("agy-sign-in").await;
    h.sign_ins_wait();

    // Started as a thread starts it, plus `--login`: Google's page, and a
    // box for the code that page ends with.
    let step = h.client.sign_in_start("antigravity", None, false).await.unwrap();
    let address = step.address.clone().expect("no address");
    assert!(address.starts_with("https://accounts.google.com/o/oauth2/auth?"), "{address}");
    assert!(
        step.wants_code && step.ends_with_code && step.local_address.is_none() && step.show_code.is_none()
    );
    // It opens the browser by itself on Windows (as the real one did).
    assert_eq!(step.opened, cfg!(windows), "{step:?}");
    let start = agy_starts(&h).pop().expect("the fake agy wrote no start down");
    assert_eq!(start["args"], serde_json::json!(["acp", "--login"]));
    assert_eq!(start["update"], "true");
    assert_eq!(start["present"], serde_json::json!([]));
    assert_eq!((start["browser"].as_bool(), start["ssh"].as_bool()), (Some(false), Some(false)));
    let temp = start["temp"].as_str().map(std::path::PathBuf::from).expect("no temporary folder");
    assert!(temp.starts_with(h.paths.program_temp_dir()), "{temp:?}");

    // A code it cannot use ends it in one sentence, without the code.
    h.client.sign_in_code(&step.id, " made-up-code-42 \n").await.unwrap();
    let refused = h.sign_in_done(&step.id).await.unwrap_err();
    assert!(
        refused.starts_with("Antigravity did not finish signing in. It said: couldn't log in"),
        "{refused}"
    );
    assert!(!refused.contains("made-up-code-42") && !refused.contains("http"), "{refused}");
    assert!(h.client.accounts().await.unwrap().is_empty());
    // Its folder for temporary files went with it.
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while temp.exists() {
        assert!(tokio::time::Instant::now() < deadline, "the temporary folder stays");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // The right code: whoever is signed in now is the account.
    let step = h.client.sign_in_start("antigravity", None, false).await.unwrap();
    h.client.sign_in_code(&step.id, "good-code").await.unwrap();
    let account = h.sign_in_done(&step.id).await.unwrap();
    assert_eq!(account.provider, "antigravity");
    assert_eq!(account.profile_dir, None, "its one sign-in is the computer's");
    assert_eq!(account.identity.as_deref(), Some(SIGNED_IN));
    assert!(h.agy_home().join("fake-login.json").is_file());
    // Whether it can be checked is learned beside the sign-in and may turn
    // true between these two answers (`agy_usage` tests it): set it aside.
    let unmarked = |account: &Account| Account { usage_check: false, ..account.clone() };
    let listed: Vec<Account> = h.client.accounts().await.unwrap().iter().map(unmarked).collect();
    assert_eq!(listed, [unmarked(&account)]);

    // Signed out later (its sign-in ran out): signing in again, here with
    // the address the page ended at, keeps that one account.
    std::fs::remove_file(h.agy_home().join("fake-login.json")).unwrap();
    let step = h.client.sign_in_start("antigravity", None, true).await.unwrap();
    assert!(!step.opened && step.wants_code, "from another device nothing opened: {step:?}");
    // Refused on Google's page.
    h.client.sign_in_code(&step.id, "refused").await.unwrap();
    let refused = h.sign_in_done(&step.id).await.unwrap_err();
    assert!(refused.contains("access_denied"), "{refused}");
    let step = h.client.sign_in_start("antigravity", None, true).await.unwrap();
    h.client
        .sign_in_code(&step.id, "https://antigravity.google/oauth-callback?code=good-code")
        .await
        .unwrap();
    let again = h.sign_in_done(&step.id).await.unwrap();
    assert_eq!(again.id, account.id);
    assert_eq!(h.client.accounts().await.unwrap().len(), 1);

    // Given up: the program is stopped.
    let step = h.client.sign_in_start("antigravity", None, false).await.unwrap();
    let pid = agy_starts(&h).pop().and_then(|start| start["pid"].as_u64()).expect("no pid") as u32;
    let running = Seen::now(pid);
    assert!(running.runs());
    h.client.sign_in_cancel(&step.id).await.unwrap();
    gone(&running, "Antigravity's sign-in that was given up").await;
    let late = h.client.sign_in_code(&step.id, "good-code").await.unwrap_err().to_string();
    assert!(late.contains("no longer under way"), "{late}");

    // A page that is not Google's own is never shown: there is nothing to
    // show until a sign-in that names Google's takes its place.
    std::fs::write(h.paths.root().join("fake-agy-login-elsewhere"), "").unwrap();
    let other = h.client.clone();
    let waiting = tokio::spawn(async move { other.sign_in_start("antigravity", None, false).await });
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(!waiting.is_finished(), "a page that is not Google's was shown, or the sign-in ended");
    std::fs::remove_file(h.paths.root().join("fake-agy-login-elsewhere")).unwrap();
    let step = h.client.sign_in_start("antigravity", None, false).await.unwrap();
    let replaced = waiting.await.unwrap().unwrap_err().to_string();
    assert_eq!(replaced, "Another sign-in was started in its place.");
    assert!(step
        .address
        .as_deref()
        .is_some_and(|address| address.starts_with("https://accounts.google.com/")));
    h.client.sign_in_cancel(&step.id).await.unwrap();

    // Neither the codes nor the addresses were written anywhere of Octet's.
    tokio::time::sleep(Duration::from_millis(500)).await;
    for secret in ["made-up-code-42", "good-code", "accounts.google.com", "fake-state", "oauth-callback"] {
        let found = files_holding(h.paths.root(), secret);
        assert!(found.is_empty(), "`{secret}` was written to {found:?}");
    }
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_programs_own_sign_in_runs_in_a_terminal_of_the_window_alone() {
    let mut h = Harness::start("sign-in-terminal").await;
    h.sign_ins_wait();

    // Claude Code's own sign-in, as `octet account add claude --terminal`
    // runs it, in a terminal of no thread's.
    let terminal = h.client.sign_in_terminal("claude", 100, 30).await.unwrap();
    assert!(terminal.thread.is_empty(), "{terminal:?}");
    assert!(h.client.terminals(None).await.unwrap().is_empty(), "a sign-in terminal is never listed");
    let (_, kept) = h.client.terminal_attach(&terminal.id).await.unwrap();
    let so_far: String = kept
        .iter()
        .map(|piece| {
            use base64::Engine as _;
            String::from_utf8_lossy(&base64::engine::general_purpose::STANDARD.decode(piece).unwrap())
                .into_owned()
        })
        .collect();
    let (printed, ended) = h.terminal_until(&terminal.id, so_far, "Paste code here if prompted").await;
    assert_eq!(ended, None, "it ended early: {printed}");

    // Another window can neither see it nor touch it.
    let (other, _heard) = octet_engine::connect(&h.paths).await.unwrap();
    assert!(other.terminals(None).await.unwrap().is_empty());
    for refused in [
        other.terminal_attach(&terminal.id).await.map(|_| ()),
        other.terminal_input(&terminal.id, "good-code\r").await,
        other.terminal_resize(&terminal.id, 90, 20).await,
        other.terminal_close(&terminal.id).await,
    ] {
        let said = refused.unwrap_err().to_string();
        assert!(said.contains("That terminal is not open any more."), "{said}");
    }

    // What is typed reaches the program; its end and exit code arrive.
    h.client.terminal_resize(&terminal.id, 90, 25).await.unwrap();
    h.client.terminal_input(&terminal.id, "good-code\r").await.unwrap();
    let (printed, ended) = h.terminal_until(&terminal.id, printed, "").await;
    assert_eq!(ended, Some(Some(0)), "{printed}");
    assert!(printed.contains("Connected Claude Code account"), "{printed}");
    let accounts = h.client.accounts().await.unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].provider, "claude");
    let late = h.client.terminal_input(&terminal.id, "x").await.unwrap_err().to_string();
    assert!(late.contains("not open any more"), "{late}");

    // A wrong code: it ends otherwise, and says so with its exit code.
    let terminal = h.client.sign_in_terminal("claude", 80, 24).await.unwrap();
    h.client.terminal_attach(&terminal.id).await.unwrap();
    let (printed, _) = h.terminal_until(&terminal.id, String::new(), "Paste code here if prompted").await;
    h.client.terminal_input(&terminal.id, "a-wrong-code\r").await.unwrap();
    let (printed, ended) = h.terminal_until(&terminal.id, printed, "").await;
    assert!(matches!(ended, Some(Some(code)) if code != 0), "{ended:?}: {printed}");
    assert_eq!(h.client.accounts().await.unwrap().len(), 1);

    // A second one of a window takes the place of the first: the first
    // program is stopped with all it started.
    let first = h.client.sign_in_terminal("claude", 80, 24).await.unwrap();
    let first_program = started(&h, "claude-sign-in", 3).await;
    let second = h.client.sign_in_terminal("codex", 80, 24).await.unwrap();
    assert_ne!(first.id, second.id);
    gone(&first_program, "the sign-in that was replaced").await;
    assert!(h.client.terminal_attach(&first.id).await.is_err());
    // Closing one stops its program; the window is told it ended.
    let codex = started(&h, "codex-sign-in", 1).await;
    h.client.terminal_attach(&second.id).await.unwrap();
    h.client.terminal_close(&second.id).await.unwrap();
    let (_, ended) = h.terminal_until(&second.id, String::new(), "").await;
    assert!(ended.is_some());
    gone(&codex, "the sign-in that was closed").await;
    // An approval that comes now is nobody's.
    h.approve_sign_in();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(h.paths.root().join("fake-approve").is_file(), "a stopped sign-in took the approval");
    std::fs::remove_file(h.paths.root().join("fake-approve")).unwrap();
    assert_eq!(h.client.accounts().await.unwrap().len(), 1);

    // The window goes away (its connection closes): its sign-in program is
    // stopped.
    let (window, id) = window_with_a_sign_in_terminal(&h, "codex").await;
    let program = started(&h, "codex-sign-in", 2).await;
    assert!(h.client.terminal_attach(&id).await.is_err(), "another window's sign-in was shown");
    drop(window);
    gone(&program, "the sign-in of a window that went away").await;
    drop((other, _heard));

    // The engine stops: so does the sign-in program.
    h.client.sign_in_terminal("claude", 80, 24).await.unwrap();
    let program = started(&h, "claude-sign-in", 4).await;
    octet_engine::stop_engine(&h.paths, false).await.unwrap();
    gone(&program, "the sign-in of an engine that stopped").await;
    h.reconnect().await;
    assert!(h.client.terminals(None).await.unwrap().is_empty());

    // Only a subscription, and only one Octet knows.
    for provider in ["nobody", "openai-api"] {
        let refused = h.client.sign_in_terminal(provider, 80, 24).await.unwrap_err().to_string();
        assert!(refused.contains("does not know a subscription"), "{refused}");
    }
    let asked = Request::SignInTerminal { provider: "claude".into(), cols: 80, rows: 24 };
    assert_eq!(
        (asked.access(), asked.repeat()),
        (octet_core::proto::Access::Here, octet_core::proto::Repeat::Unwritten)
    );

    // Nothing typed into the terminal or printed by it was written down.
    for secret in ["good-code", "a-wrong-code", "fake.example", "Paste code here"] {
        let found = files_holding(h.paths.root(), secret);
        assert!(found.is_empty(), "`{secret}` was written to {found:?}");
    }
    h.finish().await;
}
