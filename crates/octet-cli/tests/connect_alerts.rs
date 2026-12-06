//! Alerts through Octet Connect, with two Octets on one computer (S: the
//! hub and a machine; P: a machine that joined; `common::connect`): a thread
//! that finishes on S is an `alert` at a window of
//! P that listens for them (as the phone's quiet line does), and not at one
//! that did not ask. The stand-in agent answers; no internet, no Tailscale,
//! no real key store.

mod common;

use common::connect::*;
use common::*;
use octet_accounts::secrets;
use octet_connect::{Kind, PrivateKey, Session, SessionOptions};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_thread_that_finishes_on_one_computer_is_an_alert_at_a_listening_window_of_the_other() {
    // The engines alert about every turn that ends, however quick (the only
    // test of this file: nothing else hears it).
    std::env::set_var("OCTET_NOTIFY_MIN_SECS", "0");
    let two = Two::start("connect-alerts").await;
    let (s, p) = (&two.s, &two.p);
    s.account("claude", "main").await;

    // P listens the way the phone's quiet line does: a window that asks for
    // alerts, on a quiet connection.
    let key = PrivateKey::from_text(&secrets::connect_key(&p.paths, "device").unwrap()).unwrap();
    let mut options = SessionOptions::new(&joined(&p.paths), key, Kind::Window);
    options.alerts = true;
    options.quiet = true;
    let mut listening = Session::start(options).unwrap();
    let mut alerts = listening.alerts().expect("it listens for alerts");
    listening.up().await.expect("the listening window came up");
    let can = listening.hub_capabilities().unwrap_or_default();
    assert!(can.iter().any(|name| name == "alerts"), "{can:?}");
    // A window of P that did not ask has none to take.
    let mut other = window(&p.paths);
    other.up().await.unwrap();
    assert!(other.alerts().is_none());

    // A thread on S: when it is done, S's engine says so, its link passes it
    // to Connect, and Connect to the listening window.
    let thread = s.client.create_thread(&s.project, None, None, None).await.unwrap().meta.id;
    s.client.send(&thread, "Plant the beans").await.unwrap();
    let alert = tokio::time::timeout(PATIENCE, alerts.recv())
        .await
        .expect("no alert came within the patience")
        .expect("the listening window ended");
    assert_eq!(alert.machine, two.server);
    assert_eq!(alert.name, "Server");
    assert_eq!(alert.thread.as_deref(), Some(thread.as_str()));
    assert!(alert.title.starts_with("Finished: "), "{alert:?}");
    assert_eq!(alert.text, "The AI is done and waiting for you.");
    s.wait_idle(&thread).await;

    drop((listening, other));
    two.finish().await;
}
