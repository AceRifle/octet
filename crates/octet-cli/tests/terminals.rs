//! Terminals: a real shell behind the engine, typed into and read back the
//! way a window does it.

mod common;

use std::time::Duration;

use base64::Engine as _;
use common::*;
use octet_core::proto::Notification;
use octet_engine::{Client, Notifications};

/// A window of the test's own, which sees every notification.
struct Window {
    client: Client,
    notifications: Notifications,
    /// What the terminals this window follows have printed, by terminal.
    printed: std::collections::HashMap<String, Vec<u8>>,
    /// The latest list of each thread's terminals the engine announced.
    lists: std::collections::HashMap<String, Vec<String>>,
}

fn bytes(piece: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD.decode(piece).expect("not base64")
}

impl Window {
    async fn open(h: &Harness) -> Self {
        let (client, notifications) = octet_engine::connect(&h.paths).await.expect("no engine");
        Self { client, notifications, printed: Default::default(), lists: Default::default() }
    }

    /// Follow a terminal, starting from what it printed lately.
    async fn attach(&mut self, id: &str) {
        let (_, output) = self.client.terminal_attach(id).await.unwrap();
        let printed = self.printed.entry(id.to_string()).or_default();
        printed.clear();
        for piece in output {
            printed.extend(bytes(&piece));
        }
    }

    fn text(&self, id: &str) -> String {
        String::from_utf8_lossy(self.printed.get(id).map(Vec::as_slice).unwrap_or_default()).into_owned()
    }

    /// Take in notifications until `ready` is satisfied.
    async fn until(&mut self, what: &str, ready: impl Fn(&Self) -> bool) {
        let deadline = tokio::time::Instant::now() + PATIENCE;
        while !ready(self) {
            let next = tokio::time::timeout_at(deadline, self.notifications.recv()).await;
            match next {
                Ok(Some(Notification::TerminalOutput { id, data, .. })) => {
                    self.printed.entry(id).or_default().extend(bytes(&data));
                }
                Ok(Some(Notification::Terminals { thread, terminals })) => {
                    self.lists.insert(thread, terminals.into_iter().map(|terminal| terminal.id).collect());
                }
                Ok(Some(_)) => {}
                Ok(None) => panic!("the engine went away while waiting for {what}"),
                Err(_) => {
                    let printed: Vec<String> = self.printed.keys().map(|id| self.text(id)).collect();
                    panic!("waited in vain for {what}. Printed so far: {printed:?}; lists: {:?}", self.lists)
                }
            }
        }
    }

    /// Wait until the terminal has printed `text`.
    async fn sees(&mut self, id: &str, text: &str) {
        self.until(&format!("the terminal to print `{text}`"), |window| window.text(id).contains(text)).await;
    }
}

/// A command that prints `word` in the shell of this system. The word is
/// put together by the shell, so that it is seen in what the command
/// printed and not merely in the echo of what was typed.
fn say(word_start: &str, word_end: &str) -> String {
    if cfg!(windows) {
        format!("Write-Output ('{word_start}' + '{word_end}')\r")
    } else {
        format!("printf '%s%s\\n' '{word_start}' '{word_end}'\r")
    }
}

#[tokio::test]
async fn a_terminal_is_typed_into_read_back_and_closed() {
    let h = Harness::start("terminals").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    let mut window = Window::open(&h).await;

    assert!(h.client.terminals(None).await.unwrap().is_empty());
    let terminal = h.client.terminal_open(&thread, 100, 30).await.expect("the terminal did not open");
    assert_eq!(terminal.thread, thread);
    assert_eq!((terminal.cols, terminal.rows), (100, 30));
    assert_eq!(terminal.cwd.canonicalize().unwrap(), h.project.canonicalize().unwrap());
    assert!(!terminal.shell.is_empty());
    // Every window hears that the thread has a terminal now.
    let id = terminal.id.clone();
    window
        .until("the list of terminals", |window| window.lists.get(&thread) == Some(&vec![id.clone()]))
        .await;
    assert_eq!(h.client.terminals(Some(&thread)).await.unwrap(), vec![terminal.clone()]);

    // What is typed runs in the shell, in the thread's folder.
    window.attach(&id).await;
    window.client.terminal_input(&id, &say("octet-", "says-hello")).await.unwrap();
    window.sees(&id, "octet-says-hello").await;
    std::fs::write(h.project.join("seen-from-the-terminal.txt"), "").unwrap();
    let list = if cfg!(windows) { "Get-ChildItem -Name\r" } else { "ls\r" };
    window.client.terminal_input(&id, list).await.unwrap();
    window.sees(&id, "seen-from-the-terminal.txt").await;

    // A window that comes later is shown what was printed before it came.
    let mut late = Window::open(&h).await;
    late.attach(&id).await;
    assert!(late.text(&id).contains("octet-says-hello"), "{}", late.text(&id));
    // One that stopped following hears nothing more.
    late.client.terminal_detach(&id).await.unwrap();

    // A change of size reaches the list.
    window.client.terminal_resize(&id, 120, 40).await.unwrap();
    let resized = h.client.terminals(None).await.unwrap();
    assert_eq!((resized[0].cols, resized[0].rows), (120, 40));

    // The `octet terminals` commands see it too.
    let (ok, listed) = h.octet(&["terminals"]);
    assert!(ok && listed.contains(&id[id.len() - 8..]), "{listed}");
    let (ok, shown) = h.octet(&["terminals", "show", &id[id.len() - 8..]]);
    assert!(ok && shown.contains("octet-says-hello"), "{shown}");

    // The engine goes and comes back (as in an update): the terminal is
    // still there, with what it printed, and still takes what is typed.
    assert!(octet_engine::stop_engine(&h.paths, true).await.unwrap());
    let mut window = Window::open(&h).await;
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while window.client.terminals(None).await.unwrap().is_empty() {
        assert!(tokio::time::Instant::now() < deadline, "the terminal did not find the new engine");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    window.attach(&id).await;
    assert!(window.text(&id).contains("octet-says-hello"), "{}", window.text(&id));
    window.client.terminal_input(&id, &say("still-", "here")).await.unwrap();
    window.sees(&id, "still-here").await;

    // The shell ending closes the terminal...
    window.client.terminal_input(&id, "exit\r").await.unwrap();
    window.until("the terminal to go", |window| window.lists.get(&thread) == Some(&Vec::new())).await;
    assert!(window.client.terminal_input(&id, "x").await.is_err());

    // ...and so does closing it, and archiving its thread.
    let second = window.client.terminal_open(&thread, 80, 24).await.unwrap();
    let (ok, said) = h.octet(&["terminals", "close", &second.id]);
    assert!(ok && said.contains("Closed the terminal"), "{said}");
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while !window.client.terminals(None).await.unwrap().is_empty() {
        assert!(tokio::time::Instant::now() < deadline, "the closed terminal is still open");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let third = window.client.terminal_open(&thread, 80, 24).await.unwrap();
    assert_eq!(window.client.terminals(Some(&thread)).await.unwrap().len(), 1);
    window.client.archive(&thread, true).await.unwrap();
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while !window.client.terminals(None).await.unwrap().is_empty() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "an archived thread still has its terminal {}",
            third.id
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(window.client.terminal_open(&thread, 80, 24).await.is_err(), "an archived thread got a terminal");
    assert!(window.client.terminal_open("no-such-thread", 80, 24).await.is_err());
}
