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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_muted_thread_suppresses_alerts_until_unmuted() {
    std::env::set_var("OCTET_NOTIFY_MIN_SECS", "0");
    let two = Two::start("connect-alerts-mute").await;
    let (s, p) = (&two.s, &two.p);
    s.account("claude", "main").await;

    let key = PrivateKey::from_text(&secrets::connect_key(&p.paths, "device").unwrap()).unwrap();
    let mut options = SessionOptions::new(&joined(&p.paths), key, Kind::Window);
    options.alerts = true;
    options.quiet = true;
    let mut listening = Session::start(options).unwrap();
    let mut alerts = listening.alerts().expect("it listens for alerts");
    listening.up().await.expect("the listening window came up");

    let t1 = s.client.create_thread(&s.project, None, None, None).await.unwrap().meta.id;
    let t2 = s.client.create_thread(&s.project, None, None, None).await.unwrap().meta.id;

    // Mute thread 1: its finished turn must not fire an alert.
    let muted = s.client.set_thread_muted(&t1, true).await.unwrap();
    assert!(muted.meta.muted, "thread 1 should be marked muted");
    s.client.send(&t1, "Muted work").await.unwrap();
    s.wait_idle(&t1).await;

    // Unmuted thread 2 still delivers its alert.
    s.client.send(&t2, "Unmuted work").await.unwrap();
    let alert = tokio::time::timeout(PATIENCE, alerts.recv())
        .await
        .expect("no alert for unmuted thread")
        .expect("listening window ended");
    assert_eq!(
        alert.thread.as_deref(),
        Some(t2.as_str()),
        "expected only unmuted thread alert, got {alert:?}"
    );
    assert!(alert.title.starts_with("Finished: "), "{alert:?}");
    s.wait_idle(&t2).await;

    // Unmute thread 1: alerts resume for it.
    let unmuted = s.client.set_thread_muted(&t1, false).await.unwrap();
    assert!(!unmuted.meta.muted, "thread 1 should be unmuted");
    s.client.send(&t1, "Back to alerting").await.unwrap();
    let alert = tokio::time::timeout(PATIENCE, alerts.recv())
        .await
        .expect("no alert after unmuting thread 1")
        .expect("listening window ended");
    assert_eq!(alert.thread.as_deref(), Some(t1.as_str()));
    assert!(alert.title.starts_with("Finished: "), "{alert:?}");
    s.wait_idle(&t1).await;

    drop(listening);
    two.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn alert_prefs_filter_disabled_alert_kinds() {
    std::env::set_var("OCTET_NOTIFY_MIN_SECS", "0");
    let two = Two::start("connect-alerts-kinds").await;
    let (s, p) = (&two.s, &two.p);
    let account = s.account("claude", "main").await;

    let key = PrivateKey::from_text(&secrets::connect_key(&p.paths, "device").unwrap()).unwrap();
    let mut options = SessionOptions::new(&joined(&p.paths), key, Kind::Window);
    options.alerts = true;
    options.quiet = true;
    let mut listening = Session::start(options).unwrap();
    let mut alerts = listening.alerts().expect("it listens for alerts");
    listening.up().await.expect("the listening window came up");

    // Disable `finished` alerts while keeping `out_of_usage` enabled.
    let mut settings = s.client.settings().await.unwrap();
    settings.alert_prefs.finished = false;
    settings.alert_prefs.out_of_usage = true;
    s.client.set_settings(settings).await.unwrap();

    let thread = s.client.create_thread(&s.project, None, None, None).await.unwrap().meta.id;
    s.client.send(&thread, "Quietly finish").await.unwrap();
    s.wait_idle(&thread).await;

    // Trigger an out-of-usage turn: the `OutOfUsage` alert must arrive, and no `Finished` alert should precede it.
    s.set_failing(&account, Some("unknown"));
    s.client.send(&thread, "Fail now").await.unwrap();
    let alert = tokio::time::timeout(PATIENCE, alerts.recv())
        .await
        .expect("no out-of-usage alert arrived")
        .expect("listening window ended");
    assert_eq!(alert.thread.as_deref(), Some(thread.as_str()));
    assert!(
        alert.title.starts_with("Out of usage: "),
        "expected OutOfUsage alert without Finished alert, got {alert:?}"
    );
    s.set_failing(&account, None);

    drop(listening);
    two.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn desktop_active_suppresses_phone_alerts_during_quiet_window() {
    std::env::set_var("OCTET_NOTIFY_MIN_SECS", "0");
    std::env::set_var("OCTET_DESKTOP_ACTIVE_SECS", "2");
    let two = Two::start("connect-alerts-quiet").await;
    let (s, p) = (&two.s, &two.p);
    s.account("claude", "main").await;

    let key = PrivateKey::from_text(&secrets::connect_key(&p.paths, "device").unwrap()).unwrap();
    let mut options = SessionOptions::new(&joined(&p.paths), key, Kind::Window);
    options.alerts = true;
    options.quiet = true;
    let mut listening = Session::start(options).unwrap();
    let mut alerts = listening.alerts().expect("it listens for alerts");
    listening.up().await.expect("the listening window came up");

    let thread = s.client.create_thread(&s.project, None, None, None).await.unwrap().meta.id;

    // Signal desktop presence: phone alerts via Connect must be suppressed while active.
    s.client.desktop_active().await.unwrap();
    s.client.send(&thread, "Done while at desk").await.unwrap();
    s.wait_idle(&thread).await;
    let suppressed = tokio::time::timeout(std::time::Duration::from_millis(600), alerts.recv()).await;
    assert!(suppressed.is_err(), "expected no phone alert while desktop is active, got {suppressed:?}");

    // Wait for the 2-second quiet window to expire, then send another message.
    tokio::time::sleep(std::time::Duration::from_millis(2200)).await;
    s.client.send(&thread, "Done while away").await.unwrap();
    let alert = tokio::time::timeout(PATIENCE, alerts.recv())
        .await
        .expect("expected phone alert after quiet window expired")
        .expect("listening window ended");
    assert_eq!(alert.thread.as_deref(), Some(thread.as_str()));
    assert!(alert.title.starts_with("Finished: "), "{alert:?}");
    s.wait_idle(&thread).await;

    drop(listening);
    two.finish().await;
}
