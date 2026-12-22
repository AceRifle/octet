//! A machine as a window sees it: one connection to its engine that is
//! kept, on top of a [`Session`] that several of these share.
//!
//! A [`Channel`] dies with the network. A [`Remote`] opens it again by
//! itself, and makes sure that a request sent just before the cut is
//! neither lost nor done twice: the engine does a request it is sent again
//! under the same name (`UiFrame::request_id`) only once and gives the
//! first answer. That is the engine's half; this is the window's.
//!
//! What the owner is told, in order, on one stream ([`RemoteEvent`]):
//! **up** with the machine's `Welcome`, **down** with a sentence, and every
//! `Notification` the machine's engine sends.
//!
//! A machine that is off, or set to only keep a copy, is opened all the
//! same when Connect holds a copy of its conversations
//! (`Machine::copy`): the hub then answers itself, and **up** carries a
//! `Welcome` whose capabilities are `["mirror"]`. Such a connection only
//! reads; anything else is answered with a sentence at once. When the
//! machine can answer itself again the hub closes that connection, and the
//! owner is told **down** (with the hub's sentence) and then **up** with
//! the machine's own `Welcome`, with no wait in between. A request that the
//! copy refused was answered, and is never sent to the machine afterwards.
//!
//! What belongs to one connection is not carried over to the next:
//! `ThreadSubscribe` and `TerminalAttach` are the owner's to ask again
//! after every **up** (each thread from the last event number it holds),
//! exactly as a window does for the engine of its own computer when that
//! one was restarted.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use octet_core::proto::{EngineFrame, Notification, Repeat, Request, Response, UiFrame, Welcome};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;

use crate::client::{Channel, Opener, Session, State, CHANNEL_CLOSED, NOT_CONNECTED};
use crate::keys;

/// The capability of an engine that does a named request only once.
const REQUEST_IDS: &str = "request_ids";

/// The times of a [`Remote`].
#[derive(Clone, Debug)]
pub struct RemoteOptions {
    /// A request fails when the machine could not be reached for this
    /// long in one stretch while the request waited. Time during which the
    /// connection is up does not count: there a request waits for as long
    /// as the engine takes, as it does on the engine's own computer.
    pub limit: Duration,
    /// After a refused `open`: the first wait before the next try.
    pub first_wait: Duration,
    /// The waits double up to this.
    pub longest_wait: Duration,
}

impl Default for RemoteOptions {
    fn default() -> Self {
        Self {
            limit: Duration::from_secs(120),
            first_wait: Duration::from_secs(1),
            longest_wait: Duration::from_secs(30),
        }
    }
}

/// What a [`Remote`] tells its owner.
// (Made, handed over and taken apart one at a time, like the notification inside.)
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug)]
pub enum RemoteEvent {
    /// A connection to the machine's engine is open: what that engine said
    /// of itself. Now is the time to subscribe to threads (again).
    Up(Welcome),
    /// The connection is gone, or could not be opened: why, as a sentence
    /// for a person. The `Remote` keeps trying. It may be said again
    /// before the next `Up`, when the reason is another one by then.
    Down(String),
    /// Something the machine's engine says without being asked.
    Notify(Notification),
}

/// The stream of a [`Remote`]'s events. It ends when the `Remote` is dropped.
pub type RemoteEvents = mpsc::UnboundedReceiver<RemoteEvent>;

/// A kept connection to one machine's engine. Dropping it closes the
/// connection and fails what is still waiting for an answer.
pub struct Remote {
    machine: String,
    asked: mpsc::UnboundedSender<Asked>,
    welcome: Arc<Mutex<Option<Welcome>>>,
}

struct Asked {
    request: Request,
    request_id: Option<String>,
    reply: oneshot::Sender<Result<Response, String>>,
}

impl Remote {
    /// Keep a connection to `machine` (its device id) for as long as the
    /// result lives. Must be called inside a tokio runtime. The session
    /// has to outlive it: without one a `Remote` is down for good.
    pub fn start(session: &Session, machine: &str, options: RemoteOptions) -> (Remote, RemoteEvents) {
        let (asked, asking) = mpsc::unbounded_channel();
        let (events, stream) = mpsc::unbounded_channel();
        let welcome: Arc<Mutex<Option<Welcome>>> = Arc::default();
        let opener = session.opener();
        let task = Task {
            machine: machine.to_string(),
            name: String::new(),
            state: opener.state(),
            options,
            asking,
            events,
            welcome: welcome.clone(),
            waiting: BTreeMap::new(),
            next_id: 0,
            request_ids: false,
            said_down: None,
        };
        tokio::spawn(task.run(opener));
        (Remote { machine: machine.to_string(), asked, welcome }, stream)
    }

    /// The machine's device id.
    pub fn machine(&self) -> &str {
        &self.machine
    }

    /// What the machine's engine said of itself, while the connection is up.
    pub fn welcome(&self) -> Option<Welcome> {
        self.welcome.lock().unwrap().clone()
    }

    /// Ask the machine's engine. The error is a sentence for a person.
    ///
    /// A request made while the machine cannot be reached waits for it,
    /// and fails when the machine has stayed away for
    /// [`RemoteOptions::limit`] in one stretch. One
    /// that was sent and not answered when the connection is lost is sent
    /// again on the next connection, in the order the requests were made,
    /// when that is safe: it only reads, or the engine knows it by a name
    /// and does it once. Otherwise it fails at once, saying so.
    pub async fn request(&self, request: Request) -> Result<Response, String> {
        self.request_with_id(request, None).await
    }

    /// Ask the machine's engine with an optional caller-chosen `request_id`
    /// (1..=64 bytes). When the request is non-idempotent and the remote
    /// engine advertises `request_ids`, that exact ID is used instead of a
    /// freshly minted one so manual retries after a timeout or disconnect
    /// deduplicate against the engine's journal.
    pub async fn request_with_id(
        &self,
        request: Request,
        request_id: Option<String>,
    ) -> Result<Response, String> {
        let (reply, answer) = oneshot::channel();
        if self.asked.send(Asked { request, request_id, reply }).is_err() {
            return Err(CHANNEL_CLOSED.to_string());
        }
        answer.await.unwrap_or_else(|_| Err(CHANNEL_CLOSED.to_string()))
    }
}

/// A request somebody waits for.
struct Waiting {
    /// The request, until it is first sent.
    request: Option<Request>,
    /// Caller-provided `request_id`, until it is first sent.
    request_id: Option<String>,
    /// The frame as it went out (and goes out again).
    line: String,
    /// Doing it twice does no harm.
    again: bool,
    /// It went out with a `request_id`.
    named: bool,
    /// Sent on the connection that is up now, and not answered yet.
    sent: bool,
    reply: oneshot::Sender<Result<Response, String>>,
    /// While the machine cannot be reached: when this request gives up.
    /// Nothing while it is with an engine that is there.
    by: Option<Instant>,
}

struct Task {
    machine: String,
    /// What the machine is called, as last seen in the session's list.
    name: String,
    state: watch::Receiver<State>,
    options: RemoteOptions,
    asking: mpsc::UnboundedReceiver<Asked>,
    events: mpsc::UnboundedSender<RemoteEvent>,
    welcome: Arc<Mutex<Option<Welcome>>>,
    /// By frame id, which is the order the requests were made in.
    waiting: BTreeMap<u64, Waiting>,
    next_id: u64,
    /// Whether the engine reached now does a named request only once.
    request_ids: bool,
    /// The last thing said was this "down".
    said_down: Option<String>,
}

/// Whether the machine (or Connect's copy of it) can be opened right now.
enum Presence {
    Here,
    Away,
}

impl Task {
    async fn run(mut self, opener: Opener) {
        let mut state = opener.state();
        let mut wait = self.options.first_wait;
        loop {
            // Down: until the machine is there and takes an `open`.
            let mut channel = loop {
                match self.presence(&mut state) {
                    Presence::Here => match self.meanwhile(opener.open(&self.machine.clone())).await {
                        None => return self.end(),
                        Some(Ok(channel)) => break channel,
                        Some(Err(why)) => {
                            self.say_down(why.to_string());
                            if self.meanwhile(tokio::time::sleep(wait)).await.is_none() {
                                return self.end();
                            }
                            wait = wait.saturating_mul(2).min(self.options.longest_wait);
                        }
                    },
                    Presence::Away => match self.meanwhile(state.changed()).await {
                        None => return self.end(),
                        Some(Ok(())) => {}
                        // The session is gone: nothing changes any more.
                        Some(Err(_)) => {
                            let why = match &*state.borrow() {
                                State::Stopped { why } => why.clone(),
                                _ => NOT_CONNECTED.to_string(),
                            };
                            self.say_down(why);
                            self.meanwhile(std::future::pending::<()>()).await;
                            return self.end();
                        }
                    },
                }
            };
            wait = self.options.first_wait;
            self.up(&channel);
            // Up: until the channel closes.
            let why = loop {
                let by = self.next_deadline();
                tokio::select! {
                    frame = channel.next() => match frame {
                        Some(text) => self.frame(&text),
                        None => break channel.why().unwrap_or(CHANNEL_CLOSED).to_string(),
                    },
                    asked = self.asking.recv() => match asked {
                        Some(asked) => self.take(asked, Some(&channel)),
                        None => return self.end(),
                    },
                    _ = until(by) => self.expire(),
                }
            };
            drop(channel);
            self.lost(why);
        }
    }

    /// Wait for `what`; requests are taken (to wait for the machine) and
    /// those whose time is up are failed meanwhile. `None`: the `Remote`
    /// was dropped.
    async fn meanwhile<T>(&mut self, what: impl std::future::Future<Output = T>) -> Option<T> {
        tokio::pin!(what);
        loop {
            let by = self.next_deadline();
            tokio::select! {
                done = &mut what => return Some(done),
                asked = self.asking.recv() => self.take(asked?, None),
                _ = until(by) => self.expire(),
            }
        }
    }

    /// Whether the session is up and lists the machine as one that an
    /// `open` reaches: it is online, or Connect holds a copy of its
    /// conversations and answers for it. Its name is taken along.
    fn presence(&mut self, state: &mut watch::Receiver<State>) -> Presence {
        let now = state.borrow_and_update();
        let State::Up { machines, .. } = &*now else { return Presence::Away };
        match machines.iter().find(|known| known.id == self.machine) {
            Some(known) => {
                self.name.clone_from(&known.name);
                if known.online || known.copy {
                    Presence::Here
                } else {
                    Presence::Away
                }
            }
            None => Presence::Away,
        }
    }

    /// What the machine is called, for a sentence.
    fn called(&mut self) -> String {
        if let State::Up { machines, .. } = &*self.state.borrow() {
            if let Some(known) = machines.iter().find(|known| known.id == self.machine) {
                self.name.clone_from(&known.name);
            }
        }
        match self.name.is_empty() {
            true => "That computer".to_string(),
            false => self.name.clone(),
        }
    }

    fn say_down(&mut self, why: String) {
        if self.said_down.as_deref() != Some(why.as_str()) {
            self.said_down = Some(why.clone());
            let _ = self.events.send(RemoteEvent::Down(why));
        }
    }

    /// A connection is open: say so, and send what waits, in order.
    fn up(&mut self, channel: &Channel) {
        self.request_ids = channel.welcome.capabilities.iter().any(|name| name == REQUEST_IDS);
        *self.welcome.lock().unwrap() = Some(channel.welcome.clone());
        self.said_down = None;
        let _ = self.events.send(RemoteEvent::Up(channel.welcome.clone()));
        let ids: Vec<u64> = self.waiting.keys().copied().collect();
        for id in ids {
            self.send(id, channel);
        }
    }

    fn take(&mut self, asked: Asked, channel: Option<&Channel>) {
        self.next_id += 1;
        let id = self.next_id;
        let again = asked.request.repeat() == Repeat::Again;
        self.waiting.insert(
            id,
            Waiting {
                request: Some(asked.request),
                request_id: asked.request_id,
                line: String::new(),
                again,
                named: false,
                sent: false,
                reply: asked.reply,
                // (Made while the machine is away: the wait for it begins now.)
                by: channel.is_none().then(|| Instant::now() + self.options.limit),
            },
        );
        if let Some(channel) = channel {
            self.send(id, channel);
        }
    }

    /// Send one waiting request on the connection that is up: for the
    /// first time, or again exactly as it went out before.
    fn send(&mut self, id: u64, channel: &Channel) {
        let request_ids = self.request_ids;
        let Some(waiting) = self.waiting.get_mut(&id) else { return };
        if let Some(request) = waiting.request.take() {
            // A request that changes something gets a name, where the
            // engine knows what to do with one. Prefer a valid caller-supplied
            // ID so retries after a failure deduplicate end-to-end.
            let caller_id = waiting
                .request_id
                .take()
                .filter(|id| !id.is_empty() && id.len() <= octet_core::proto::REQUEST_ID_MAX);
            let request_id = (!waiting.again && request_ids).then(|| caller_id.unwrap_or_else(new_name));
            waiting.named = request_id.is_some();
            match serde_json::to_string(&UiFrame { id, req: request, request_id }) {
                Ok(line) => waiting.line = line,
                Err(_) => {
                    if let Some(waiting) = self.waiting.remove(&id) {
                        let _ =
                            waiting.reply.send(Err("Octet could not write that request down.".to_string()));
                    }
                    return;
                }
            }
        } else if !waiting.again && !(waiting.named && request_ids) {
            // It went out once already, and the engine reached now would
            // do it a second time.
            let why = lost_before_answer(&self.called());
            if let Some(waiting) = self.waiting.remove(&id) {
                let _ = waiting.reply.send(Err(why));
            }
            return;
        }
        waiting.sent = true;
        // It is with the engine now: it waits as long as that takes.
        waiting.by = None;
        // (A channel that has just closed is noticed where it is read.)
        let _ = channel.send_text(&waiting.line);
    }

    fn frame(&mut self, text: &str) {
        // What this build does not know is skipped, as every window does.
        match serde_json::from_str::<EngineFrame>(text) {
            Ok(EngineFrame::Response { id, ok, err }) => {
                // (An answer nobody waits for, the same one arriving
                // twice for one, is dropped.)
                if let Some(waiting) = self.waiting.remove(&id) {
                    let _ = waiting.reply.send(match (ok, err) {
                        (Some(response), _) => Ok(response),
                        (None, Some(err)) => Err(err),
                        (None, None) => Err("That computer sent an empty answer.".to_string()),
                    });
                }
            }
            Ok(EngineFrame::Notify(notification)) => {
                let _ = self.events.send(RemoteEvent::Notify(notification));
            }
            Err(_) => {}
        }
    }

    /// The connection closed: say so; what was sent and cannot safely be
    /// sent again fails now, the rest waits for the next connection.
    fn lost(&mut self, why: String) {
        *self.welcome.lock().unwrap() = None;
        self.say_down(why);
        let unsafe_ones: Vec<u64> = self
            .waiting
            .iter()
            .filter(|(_, waiting)| waiting.sent && !waiting.again && !waiting.named)
            .map(|(id, _)| *id)
            .collect();
        let sentence = lost_before_answer(&self.called());
        for id in unsafe_ones {
            if let Some(waiting) = self.waiting.remove(&id) {
                let _ = waiting.reply.send(Err(sentence.clone()));
            }
        }
        // The rest waits for the machine, from now, and not for ever.
        let by = Instant::now() + self.options.limit;
        for waiting in self.waiting.values_mut() {
            waiting.sent = false;
            waiting.by = Some(by);
        }
    }

    fn next_deadline(&self) -> Option<Instant> {
        self.waiting.values().filter_map(|waiting| waiting.by).min()
    }

    /// Fail the requests that have waited for the machine long enough.
    fn expire(&mut self) {
        let now = Instant::now();
        let late: Vec<u64> = self
            .waiting
            .iter()
            .filter(|(_, waiting)| waiting.by.is_some_and(|by| by <= now))
            .map(|(id, _)| *id)
            .collect();
        if late.is_empty() {
            return;
        }
        let sentence = format!("{} cannot be reached right now.", self.called());
        for id in late {
            if let Some(waiting) = self.waiting.remove(&id) {
                let _ = waiting.reply.send(Err(sentence.clone()));
            }
        }
    }

    /// The `Remote` was dropped: whoever still waits is told.
    fn end(mut self) {
        *self.welcome.lock().unwrap() = None;
        for (_, waiting) in std::mem::take(&mut self.waiting) {
            let _ = waiting.reply.send(Err(CHANNEL_CLOSED.to_string()));
        }
    }
}

/// What is said when another computer's engine speaks another protocol
/// number than this build (`Welcome::protocol` against
/// `octet_core::PROTOCOL`): the two cannot work together until the older
/// one is updated. `name`: what that computer is called; `version`: the
/// version of Octet there.
pub fn too_far_apart(name: &str, version: &str) -> String {
    format!(
        "Octet on {name} ({version}) and Octet on this computer ({}) are too far apart to work together. Update \
         the older one with: octet update",
        octet_core::version()
    )
}

fn lost_before_answer(name: &str) -> String {
    format!("The connection to {name} was lost before it answered. Look whether it was done before you try again.")
}

/// A fresh name for a request: random, 43 characters.
fn new_name() -> String {
    let mut name = keys::nonce();
    name.truncate(octet_core::proto::REQUEST_ID_MAX);
    name
}

async fn until(by: Option<Instant>) {
    match by {
        Some(by) => tokio::time::sleep_until(by).await,
        None => std::future::pending().await,
    }
}
