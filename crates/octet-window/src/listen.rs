//! A line to Connect that only listens for alerts: what the phone keeps
//! open, out of the app, while *Stay connected for notifications* is on.
//!
//! It is a window's session that asks for alerts and is quiet (it pings
//! seldom and waits long for an answer: `Transport::quiet_ping`,
//! `quiet_dead`), and reconnects by itself, like every session. It opens no
//! machine and asks Connect nothing: each alert the hub passes on is handed
//! to the callback, with what happens to the line.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use octet_connect::files::Joined;
use octet_connect::{Alert, Kind, PrivateKey, Session, SessionOptions, State};
use tokio::sync::{mpsc, watch};

use crate::Tune;

/// What a listening line says, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    /// A machine's alert, as the hub passed it.
    Alert(Alert),
    /// The line is up (again).
    Up,
    /// The line is down for now, with the sentence why; it is tried again
    /// by itself.
    Down(String),
    /// The line has stopped for good (this device was removed from its
    /// Connect, say), with Connect's sentence: nothing more comes.
    Stopped(String),
}

/// A listening line. Dropping it closes the line.
pub struct Listening {
    session: Arc<Session>,
    _end: watch::Sender<()>,
}

impl Listening {
    /// The network is back, or the device woke: check the line now (it is
    /// only made anew when no answer comes in time).
    pub fn probe(&self) {
        self.session.probe();
    }

    /// The line as it is now.
    pub fn now(&self) -> State {
        self.session.now()
    }
}

/// Open the line as the device `joined` says, with its key, and hand
/// everything it hears to `heard` (on the runtime's threads, one at a
/// time). Must be called inside a tokio runtime. `tune` changes how the
/// session is run (tests make its waits short). An address Octet would not
/// connect to is refused here, with a sentence.
pub fn listen(
    joined: &Joined,
    key: PrivateKey,
    tune: Option<Tune>,
    heard: impl Fn(Heard) + Send + Sync + 'static,
) -> Result<Listening, String> {
    let mut options = SessionOptions::new(joined, key, Kind::Window);
    if let Some(tune) = &tune {
        tune(&mut options);
    }
    options.alerts = true;
    options.quiet = true;
    let mut session = Session::start(options).map_err(|err| err.to_string())?;
    let Some(alerts) = session.alerts() else {
        return Err("This line cannot listen for alerts.".to_string());
    };
    let session = Arc::new(session);
    let (end, ended) = watch::channel(());
    tokio::spawn(forward(alerts, session.state(), ended, heard));
    Ok(Listening { session, _end: end })
}

const DEDUP_CAP: usize = 64;
const DEDUP_WINDOW: Duration = Duration::from_secs(30);

fn alert_dedup_key(alert: &Alert) -> String {
    if let Some(id) = alert.id.as_deref().filter(|id| !id.is_empty()) {
        format!("id:{id}")
    } else {
        format!("{}\0{:?}\0{}\0{}", alert.machine, alert.thread, alert.title, alert.text)
    }
}

/// Hand on what a session hears until it stops (or the line is dropped).
/// When a session ends, its alerts close and its state says `Stopped`, in
/// either order: the `Stopped` is said whichever comes first.
async fn forward(
    mut alerts: mpsc::UnboundedReceiver<Alert>,
    mut state: watch::Receiver<State>,
    mut ended: watch::Receiver<()>,
    heard: impl Fn(Heard) + Send + Sync + 'static,
) {
    let mut was: Option<Heard> = None;
    let mut alerts_open = true;
    let mut seen: VecDeque<(String, Instant)> = VecDeque::with_capacity(DEDUP_CAP);
    loop {
        tokio::select! {
            _ = ended.changed() => return,
            alert = alerts.recv(), if alerts_open => match alert {
                Some(alert) => {
                    let now = Instant::now();
                    while seen.front().is_some_and(|(_, at)| now.duration_since(*at) >= DEDUP_WINDOW) {
                        seen.pop_front();
                    }
                    let key = alert_dedup_key(&alert);
                    if seen.iter().any(|(existing, _)| existing == &key) {
                        continue;
                    }
                    if seen.len() >= DEDUP_CAP {
                        seen.pop_front();
                    }
                    seen.push_back((key, now));
                    heard(Heard::Alert(alert));
                }
                // (The session has ended: its state is still to be heard.)
                None => alerts_open = false,
            },
            changed = state.changed() => {
                let now = match &*state.borrow_and_update() {
                    State::Up { .. } => Some(Heard::Up),
                    State::Down { why, .. } => Some(Heard::Down(why.clone())),
                    State::Stopped { why } => Some(Heard::Stopped(why.clone())),
                    // (Connecting, and waiting to be let in: nothing to say.)
                    _ => None,
                };
                let stopped = matches!(now, Some(Heard::Stopped(_)));
                if let Some(now) = now {
                    if was.as_ref() != Some(&now) {
                        was = Some(now.clone());
                        heard(now);
                    }
                }
                if stopped || changed.is_err() {
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A removed device's session drops its alerts before (or after) it says
    /// `Stopped`: either way the line says it stopped, once.
    #[tokio::test]
    async fn stopped_is_said_whether_the_alerts_close_first_or_last() {
        for alerts_first in [true, false] {
            let (alert_tx, alert_rx) = mpsc::unbounded_channel::<Alert>();
            let (state_tx, state_rx) = watch::channel(State::Connecting);
            let (_end, ended) = watch::channel(());
            let said = Arc::new(Mutex::new(Vec::new()));
            let keep = said.clone();
            let task = tokio::spawn(forward(alert_rx, state_rx, ended, move |heard| {
                keep.lock().unwrap().push(heard)
            }));
            let stopped = || State::Stopped { why: "removed".into() };
            if alerts_first {
                drop(alert_tx);
                tokio::task::yield_now().await;
                state_tx.send_replace(stopped());
            } else {
                state_tx.send_replace(stopped());
                drop(alert_tx);
            }
            drop(state_tx);
            tokio::time::timeout(std::time::Duration::from_secs(5), task)
                .await
                .expect("the line never said it stopped")
                .unwrap();
            assert_eq!(
                *said.lock().unwrap(),
                [Heard::Stopped("removed".into())],
                "alerts first: {alerts_first}"
            );
        }
    }

    #[tokio::test]
    async fn duplicate_alerts_by_id_or_fallback_are_forwarded_once() {
        let (alert_tx, alert_rx) = mpsc::unbounded_channel::<Alert>();
        let (state_tx, state_rx) = watch::channel(State::Connecting);
        let (_end, ended) = watch::channel(());
        let said = Arc::new(Mutex::new(Vec::new()));
        let keep = said.clone();
        let task =
            tokio::spawn(forward(alert_rx, state_rx, ended, move |heard| keep.lock().unwrap().push(heard)));

        let first = Alert {
            id: Some("alert-1".into()),
            machine: "m1".into(),
            name: "PC".into(),
            thread: Some("t1".into()),
            title: "Finished: Build".into(),
            text: "Done.".into(),
        };
        let dup_same_id = Alert { title: "Finished: Build (retry)".into(), ..first.clone() };
        let distinct_id = Alert { id: Some("alert-2".into()), ..first.clone() };
        let no_id = Alert { id: None, ..first.clone() };
        let dup_no_id = no_id.clone();

        alert_tx.send(first.clone()).unwrap();
        alert_tx.send(dup_same_id).unwrap();
        alert_tx.send(distinct_id.clone()).unwrap();
        alert_tx.send(no_id.clone()).unwrap();
        alert_tx.send(dup_no_id).unwrap();
        drop(alert_tx);
        // Let `forward` drain the closed alerts channel before signaling Stopped.
        tokio::time::sleep(Duration::from_millis(20)).await;
        state_tx.send_replace(State::Stopped { why: "done".into() });
        drop(state_tx);

        tokio::time::timeout(std::time::Duration::from_secs(5), task)
            .await
            .expect("forward did not finish")
            .unwrap();

        let forwarded: Vec<Alert> = said
            .lock()
            .unwrap()
            .iter()
            .filter_map(|item| match item {
                Heard::Alert(alert) => Some(alert.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(forwarded, vec![first, distinct_id, no_id]);
    }
}
