//! The terminal and Connect's copy of a machine's conversations, and the
//! other things the terminal says about the user's other computers: `--on`
//! a machine that is off or closed reads the copy and does nothing else,
//! `octet machines` says which can be read, `search --everywhere` looks on
//! every computer, `account list` names the subscriptions elsewhere, and
//! `connect shared` against a Connect of an older version.
//!
//! Scratch Octets on this computer (see `common::connect`): S plays the
//! server (the hub and a machine), P the PC, and a third one the laptop.
//! No internet, no Tailscale, no real key store.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::connect::*;
use common::terminal::Terminal;
use common::*;
use octet_accounts::secrets;
use octet_connect::hub::{self, HubOptions};
use octet_connect::PrivateKey;
use octet_core::paths::Paths;
use octet_core::proto::Notification;

/// Whether the hub's copy of a machine's conversations holds `words`, in
/// a thread's events and its summary.
fn in_copy(hub: &Paths, device: &str, words: &str, title: &str) -> bool {
    let Ok(threads) = std::fs::read_dir(hub.connect_mirror_dir().join(device)) else { return false };
    threads.flatten().any(|thread| {
        let read = |name: &str| std::fs::read_to_string(thread.path().join(name)).unwrap_or_default();
        read("events.jsonl").contains(words) && read("thread.json").contains(title)
    })
}

/// The line of `octet machines` for one machine, as `h` sees it.
async fn row_of(h: &Harness, name: &str) -> String {
    let said = ok(h, &["machines"]).await;
    said.lines().find(|line| line.starts_with(name)).unwrap_or_default().to_string()
}

/// A thread with a title and one message, answered; its short id.
async fn thread_saying(h: &mut Harness, title: &str, text: &str) -> (String, String) {
    let thread = h.thread().await;
    h.client.rename(&thread, title).await.unwrap();
    h.ask(&thread, text).await;
    h.wait_idle(&thread).await;
    let short = thread[thread.len() - 8..].to_string();
    (thread, short)
}

const OFF: &str = "PC is off. This is Connect's copy of its conversations; it can only be read.";
const OFF_REFUSED: &str = "octet: PC is off. Connect's copy of its conversations can only be read.";
const CLOSED: &str =
    "PC is closed to other devices right now. This is Connect's copy of its conversations; it can only be read.";
const CLOSED_REFUSED: &str =
    "octet: PC is closed to other devices right now. Connect's copy of its conversations can only be read.";

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_machine_that_is_off_or_closed_is_read_from_connects_copy_and_nothing_else_is_done() {
    let mut two = Two::start("reading").await;
    let hub = two.s.paths.clone();
    let pc = joined(&two.p.paths).device;
    let (s, p) = (&mut two.s, &mut two.p);
    p.account("claude", "main").await;
    let (thread, short) = thread_saying(p, "Pelican notes", "the pelican waits at the PC").await;
    soon("the copy to hold the PC's thread", || async {
        in_copy(&hub, &pc, "the pelican waits at the PC", "Pelican notes")
    })
    .await;
    let version = octet_core::version();

    // On and open: it answers itself, and nothing is said of a copy.
    let row = row_of(s, "PC").await;
    assert!(row.contains(" on ") && row.ends_with(&format!("Octet {version}")), "{row}");
    let listed = ok(s, &["--on", "PC", "threads"]).await;
    assert!(listed.contains("Pelican notes") && !listed.contains("Connect's copy"), "{listed}");

    // Closed to other devices (`connect copy`): the copy is read, and said so.
    let set = ok(p, &["settings", "connect", "copy"]).await;
    assert!(
        set.contains(
            "Your other devices can read Connect's copy of this computer's conversations, and nothing else"
        ),
        "{set}"
    );
    soon("the PC to be listed as closed", || async { row_of(s, "PC").await.contains("closed") }).await;
    let row = row_of(s, "PC").await;
    assert!(
        row.ends_with("closed to other devices: its conversations can be read from Connect's copy"),
        "{row}"
    );
    let (worked, said) = octet(s, &["--on", "PC", "threads"]).await;
    assert!(worked && said.contains(CLOSED) && said.contains("Pelican notes"), "{said}");
    let (worked, said) = octet(s, &["--on", "PC", "run", "--thread", &short, "not while closed"]).await;
    assert!(!worked, "{said}");
    assert_eq!(said.trim(), CLOSED_REFUSED);
    let set = ok(p, &["settings", "connect", "everything"]).await;
    assert!(set.contains("connect is now everything"), "{set}");
    soon("the PC to be open again", || async { row_of(s, "PC").await.contains(" on ") }).await;

    // Off: the PC's Octet is stopped.
    assert!(octet_engine::stop_engine(&p.paths, false).await.unwrap());
    soon("the PC's link to end", || async { link_gone(&p.paths) }).await;
    soon("the PC to be listed as off", || async { row_of(s, "PC").await.contains(" off") }).await;
    let row = row_of(s, "PC").await;
    assert!(row.ends_with("its conversations can be read from Connect's copy"), "{row}");

    // What only reads works, and says first what it reads.
    let (worked, said) = octet(s, &["--on", "PC", "threads"]).await;
    assert!(worked && said.contains(OFF) && said.contains("Pelican notes"), "{said}");
    let (worked, said) = octet(s, &["--on", "PC", "search", "pelican"]).await;
    assert!(worked && said.contains(OFF) && said.contains("Pelican notes"), "{said}");
    let (worked, said) = octet(s, &["--on", "PC", "inbox"]).await;
    assert!(worked && said.contains(OFF), "{said}");
    // Everything else is refused with the copy's sentence, before anything
    // is asked.
    for args in [
        &["run", "--thread", short.as_str(), "not now"][..],
        &["export", short.as_str()],
        &["pin", short.as_str()],
        &["models"],
        &["account", "list"],
        &["settings"],
    ] {
        let mut whole = vec!["--on", "PC"];
        whole.extend_from_slice(args);
        let (worked, said) = octet(s, &whole).await;
        assert!(!worked, "octet {whole:?} was not refused:\n{said}");
        assert_eq!(said.trim(), OFF_REFUSED, "octet {whole:?}");
    }

    // The screen shows the copy, says so, and stays usable for reading.
    let folder: PathBuf = s.project.clone();
    let mut term = Terminal::open_with(s, |command| {
        command.arg("--on");
        command.arg("PC");
        command.arg("--cwd");
        command.arg(Path::new(&folder));
    });
    term.see_all(&["Pelican notes", "PC is off. This is Connect's copy"]);
    term.say("anything at all");
    term.see("PC is off. Connect's copy of its conversations can only be read.");
    // The PC comes back: the screen carries on with the PC itself.
    p.reconnect().await;
    soon("the PC's link", || async { link_up(&p.paths) }).await;
    term.settled("the screen to be on the PC itself", |screen| {
        !screen.contains("This is Connect's copy") && screen.contains("Pelican notes")
    });
    drop(term);

    // Nothing that was refused happened on the PC.
    let history = p.history(&thread).await;
    assert_eq!(
        count(&history, |kind| matches!(kind, octet_core::event::EventKind::UserMessage { .. })),
        1,
        "something was sent to the PC after all"
    );
    assert!(!p.snapshot(&thread).await.meta.pinned);

    two.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn search_everywhere_looks_here_on_the_machines_that_are_on_and_in_the_copy_of_those_that_are_off() {
    let mut two = Two::start("everywhere").await;
    let hub = two.s.paths.clone();
    // A third Octet joins as the laptop.
    let mut laptop = Harness::start("everywhere-l").await;
    two.cleanup.homes.push(laptop.paths.root().to_path_buf());
    let paired = ok(&two.s, &["connect", "pair"]).await;
    let joining = ok(&laptop, &["connect", "join", &link_in(&paired), "--name", "Laptop"]).await;
    assert!(joining.contains("as Laptop"), "{joining}");
    soon("the laptop's link", || async { link_up(&laptop.paths) }).await;
    let laptop_device = joined(&laptop.paths).device;

    let server_device = two.server.clone();
    let (s, p) = (&mut two.s, &mut two.p);
    for h in [&mut *s, &mut *p, &mut laptop] {
        h.account("claude", "main").await;
    }
    thread_saying(p, "PC birds", "a pelican on the PC").await;
    thread_saying(s, "Server birds", "a pelican on the server").await;
    thread_saying(&mut laptop, "Laptop birds", "a pelican on the laptop").await;
    soon("the copy to hold the laptop's thread", || async {
        in_copy(&hub, &laptop_device, "a pelican on the laptop", "Laptop birds")
    })
    .await;
    soon("the copy to hold the server's thread", || async {
        in_copy(&hub, &server_device, "a pelican on the server", "Server birds")
    })
    .await;
    // The laptop is off.
    assert!(octet_engine::stop_engine(&laptop.paths, false).await.unwrap());
    soon("the laptop to be listed as off", || async { row_of(p, "Laptop").await.contains(" off") }).await;

    let found = ok(p, &["search", "pelican", "--everywhere"]).await;
    let hit = |machine: &str, title: &str| {
        found.lines().any(|line| line.starts_with(&format!("{machine}  ")) && line.contains(title))
    };
    assert!(hit("PC", "PC birds"), "here:\n{found}");
    assert!(hit("Server", "Server birds"), "a machine that is on:\n{found}");
    assert!(hit("Laptop", "Laptop birds"), "a machine that is off:\n{found}");
    assert!(
        found.contains("Laptop is off: what was found there is from Connect's copy of its conversations."),
        "{found}"
    );
    assert!(!found.contains("Not asked"), "{found}");
    // Without --everywhere: only here.
    let here = ok(p, &["search", "pelican"]).await;
    assert!(here.contains("PC birds") && !here.contains("Server birds"), "{here}");

    // The server's engine is stopped too (Connect, on the server, still
    // runs): its copy answers for it.
    assert!(octet_engine::stop_engine(&s.paths, false).await.unwrap());
    soon("the server to be listed as off", || async { row_of(p, "Server").await.contains(" off") }).await;
    let found = ok(p, &["search", "pelican", "--everywhere"]).await;
    for (machine, title) in [("PC", "PC birds"), ("Server", "Server birds"), ("Laptop", "Laptop birds")] {
        assert!(
            found.lines().any(|line| line.starts_with(&format!("{machine}  ")) && line.contains(title)),
            "{machine}:\n{found}"
        );
    }
    assert!(found.contains("Server is off: what was found there is from Connect's copy"), "{found}");
    // With --on it is refused: it asks all computers from this one.
    let (worked, said) = octet(p, &["--on", "Server", "search", "pelican", "--everywhere"]).await;
    assert!(!worked, "{said}");
    assert_eq!(
        said.trim(),
        "octet: `octet search --everywhere` works on the computer itself. Run it on Server."
    );

    s.reconnect().await;
    laptop.reconnect().await;
    laptop.finish().await;
    two.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn account_list_names_the_subscriptions_elsewhere_with_the_command_that_signs_in_to_them() {
    let mut two = Two::start("listed-elsewhere").await;
    two.p.account("codex", "personal").await;
    two.s.notice(|notice| matches!(notice, Notification::AccountsElsewhere(list) if list.len() == 1)).await;
    let (s, p) = (&two.s, &two.p);

    let listed = ok(s, &["account", "list"]).await;
    assert!(listed.contains("No accounts yet."), "{listed}");
    assert!(
        listed.contains("Subscriptions on your other computers that this computer is not signed in to:"),
        "{listed}"
    );
    let row = listed.lines().find(|line| line.starts_with("codex")).unwrap_or_else(|| panic!("{listed}"));
    assert!(
        row.contains("personal") && row.contains("personal@example.com") && row.ends_with("on PC"),
        "{row}"
    );
    assert!(
        listed.contains("    Sign in to it with: octet account add codex --account acct-personal"),
        "{listed}"
    );
    assert!(listed.contains("Logins are never copied between computers"), "{listed}");
    // The PC lists its own and nothing elsewhere.
    let own = ok(p, &["account", "list"]).await;
    assert!(own.contains("personal") && !own.contains("other computers"), "{own}");
    // With --on: that machine's, and the command is for there.
    let there = ok(p, &["--on", "Server", "account", "list"]).await;
    assert!(
        there.contains("Subscriptions on your other computers that Server is not signed in to:")
            && there.contains(
                "    Sign in to it on Server with: octet account add codex --account acct-personal"
            ),
        "{there}"
    );
    // An API key cannot be one of them.
    let (worked, said) = octet(s, &["account", "add", "openai-api", "--account", "acct-personal"]).await;
    assert!(!worked && said.contains("--account is for a subscription"), "{said}");
    // The command it names signs the server in, under the PC's id. (The
    // server signs in as the same person: nothing of the PC's login came.)
    std::fs::write(s.paths.root().join("fake-sign-in-as"), "Personal@example.com").unwrap();
    let added = ok(s, &["account", "add", "codex", "--account", "acct-personal", "--device"]).await;
    assert!(added.contains("Connected Codex account \"personal\""), "{added}");
    let accounts = s.client.accounts().await.unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!((accounts[0].id.as_str(), accounts[0].label.as_str()), ("acct-personal", "personal"));
    let listed = ok(s, &["account", "list"]).await;
    assert!(!listed.contains("other computers"), "nothing is elsewhere any more:\n{listed}");

    two.finish().await;
}

/// Connect of a version from before the shared set and the copies:
/// `connect shared` says so at once, and a machine that is off cannot be
/// searched (and is named, with why).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connect_shared_says_at_once_when_connect_is_of_an_older_version() {
    let mut two = Two::start("shared-older").await;
    two.s.account("claude", "main").await;
    two.p.account("claude", "main").await;
    thread_saying(&mut two.s, "Server birds", "a pelican on the server").await;
    thread_saying(&mut two.p, "PC birds", "a pelican on the PC").await;
    let (s, p) = (&two.s, &two.p);
    // As it is: the shared set is shown.
    let (worked, said) = octet(p, &["connect", "shared"]).await;
    assert!(worked, "{said}");

    // Connect is replaced by one from before the shared set.
    ok(s, &["connect", "stop"]).await;
    let key = secrets::connect_key(&s.paths, "hub").expect("the server has no hub key");
    let older = hub::start(HubOptions {
        shared: false,
        mirror: false,
        ..HubOptions::new(s.paths.clone(), PrivateKey::from_text(&key).unwrap())
    })
    .await
    .expect("the older Connect did not start");
    let asked = tokio::time::Instant::now();
    let (worked, said) = octet(p, &["connect", "shared"]).await;
    assert!(!worked, "{said}");
    assert_eq!(
        said.trim(),
        "octet: Your Connect does not keep what your computers have in common yet. Update Octet on the \
         computer Connect runs on, then try again."
    );
    assert!(asked.elapsed() < Duration::from_secs(10), "not at once: {:?}", asked.elapsed());
    let (worked, said) = octet(p, &["connect", "shared", "--use", "1"]).await;
    assert!(
        !worked && said.contains("Your Connect does not keep what your computers have in common yet"),
        "{said}"
    );

    // The server is on, then off: without a copy, it cannot be searched.
    soon("the server to be on with the older Connect", || async {
        row_of(p, "Server").await.contains(" on ")
    })
    .await;
    let found = ok(p, &["search", "pelican", "--everywhere"]).await;
    assert!(
        found.lines().any(|line| line.starts_with("Server  ") && line.contains("Server birds")),
        "{found}"
    );
    assert!(octet_engine::stop_engine(&s.paths, false).await.unwrap());
    soon("the server to be listed as off", || async { row_of(p, "Server").await.contains(" off") }).await;
    let row = row_of(p, "Server").await;
    assert!(row.ends_with("Connect keeps no copy of its conversations"), "{row}");
    let found = ok(p, &["search", "pelican", "--everywhere"]).await;
    assert!(found.lines().any(|line| line.starts_with("PC  ") && line.contains("PC birds")), "{found}");
    assert!(
        found.contains("\nNot asked:\n  Server: it is off, and Connect keeps no copy of its conversations."),
        "{found}"
    );
    let (worked, said) = octet(p, &["--on", "Server", "threads"]).await;
    assert!(!worked, "{said}");
    assert_eq!(said.trim(), "octet: Server is not connected right now.");

    older.stop();
    older.wait().await;
    two.finish().await;
}
