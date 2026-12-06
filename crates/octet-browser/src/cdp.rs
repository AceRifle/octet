//! A small client for the browser's remote-control language (the Chrome
//! DevTools Protocol, CDP) over the private pipe.
//!
//! - A request carries a number (`id`); the answer carries the same number
//!   and either a `result` or an `error` with the browser's own text.
//! - Everything without a number is an event (`method`, `params`), handed to
//!   everyone who listens.
//! - A tab is spoken to through a session (`Target.attachToTarget` with
//!   `flatten: true`): the same pipe, with `sessionId` on every message.
//!
//! The reading and the writing are done by two threads of their own, not by
//! a task on someone's runtime: a connection outlives whichever runtime
//! started it, and nothing here waits on the caller's loop. When the browser
//! goes away (the pipe ends), every call that is waiting ends with
//! [`Error::Stopped`] and every listener sees its stream end.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot};

use crate::error::{Error, Result};
use crate::frame::{encode, Framer};

/// One event from the browser.
#[derive(Debug, Clone)]
pub struct Event {
    pub method: String,
    pub params: Value,
    /// The tab's session the event belongs to; `None` for the browser's own.
    pub session: Option<String>,
}

/// Something that looks at every event on the reading thread itself, before
/// any listener sees it, and may answer the browser at once (used for what
/// must happen before a tab goes on: holding its navigations, setting its
/// size). It must not wait for anything.
pub(crate) type Hook = Box<dyn Fn(&Event, &Connection) + Send + Sync>;

type Answer = Result<Value>;

/// Where the answer to a call made with [`Connection::ask`] comes.
pub(crate) type Asked = oneshot::Receiver<Answer>;

/// A call waiting for its answer: the session it was sent to, and where the
/// answer goes.
type Waiting = (Option<String>, oneshot::Sender<Answer>);

struct Listener {
    /// Only events of this session (`Some(None)` for the browser's own), or
    /// everything.
    session: Option<Option<String>>,
    sender: mpsc::UnboundedSender<Event>,
}

struct Inner {
    out: Mutex<Option<std::sync::mpsc::Sender<Vec<u8>>>>,
    next_id: AtomicU64,
    /// Calls waiting for their answer, with the session each was sent to.
    pending: Mutex<HashMap<u64, Waiting>>,
    listeners: Mutex<Vec<Listener>>,
    hook: Mutex<Option<Arc<Hook>>>,
    /// Sessions whose console is no longer listened to: their console
    /// events still on their way are let go unread (see [`Connection::set_deaf`]).
    deaf: Mutex<HashSet<String>>,
    closed: AtomicBool,
}

/// The connection to one browser. Cheap to clone; every clone is the same
/// connection.
#[derive(Clone)]
pub struct Connection {
    inner: Arc<Inner>,
}

impl Connection {
    /// Start talking over a pipe: `from_browser` is read, `to_browser`
    /// written.
    pub(crate) fn new(
        from_browser: impl Read + Send + 'static,
        to_browser: impl Write + Send + 'static,
    ) -> Self {
        let (out, outgoing) = std::sync::mpsc::channel::<Vec<u8>>();
        let connection = Connection {
            inner: Arc::new(Inner {
                out: Mutex::new(Some(out)),
                next_id: AtomicU64::new(1),
                pending: Mutex::new(HashMap::new()),
                listeners: Mutex::new(Vec::new()),
                hook: Mutex::new(None),
                deaf: Mutex::new(HashSet::new()),
                closed: AtomicBool::new(false),
            }),
        };
        std::thread::Builder::new()
            .name("browser-write".into())
            .spawn(move || write_all(to_browser, outgoing))
            .expect("cannot start a thread");
        let reader = connection.clone();
        std::thread::Builder::new()
            .name("browser-read".into())
            .spawn(move || reader.read_all(from_browser))
            .expect("cannot start a thread");
        connection
    }

    pub(crate) fn set_hook(&self, hook: Hook) {
        *self.inner.hook.lock().unwrap() = Some(Arc::new(hook));
    }

    /// Whether the browser has gone away.
    pub fn is_closed(&self) -> bool {
        self.inner.closed.load(Ordering::SeqCst)
    }

    /// Ask the browser something and wait for its answer. `session` names a
    /// tab's session; `None` is the browser itself.
    pub async fn call(&self, session: Option<&str>, method: &str, params: Value) -> Result<Value> {
        let receiver = self.request(session, method, params)?;
        receiver.await.unwrap_or(Err(Error::Stopped))
    }

    /// Ask without waiting for the answer (it is thrown away).
    pub fn send(&self, session: Option<&str>, method: &str, params: Value) {
        let _ = self.request(session, method, params);
    }

    /// Ask, and be given where the answer will come: kept by whoever must
    /// still know when the browser has answered, also when the one who
    /// asked no longer waits.
    pub(crate) fn ask(&self, session: Option<&str>, method: &str, params: Value) -> Result<Asked> {
        self.request(session, method, params)
    }

    /// Ask and wait on this thread, which must not be a runtime's (it is
    /// used from a thread of its own, started off the reading thread).
    pub(crate) fn call_blocking(&self, session: Option<&str>, method: &str, params: Value) -> Result<Value> {
        self.request(session, method, params)?.blocking_recv().unwrap_or(Err(Error::Stopped))
    }

    fn request(
        &self,
        session: Option<&str>,
        method: &str,
        params: Value,
    ) -> Result<oneshot::Receiver<Answer>> {
        if self.is_closed() {
            return Err(Error::Stopped);
        }
        let id = self.inner.next_id.fetch_add(1, Ordering::SeqCst);
        let mut message = json!({ "id": id, "method": method, "params": params });
        if let Some(session) = session {
            message["sessionId"] = json!(session);
        }
        let (sender, receiver) = oneshot::channel();
        self.inner.pending.lock().unwrap().insert(id, (session.map(str::to_string), sender));
        let sent = match self.inner.out.lock().unwrap().as_ref() {
            Some(out) => out.send(encode(&message.to_string())).is_ok(),
            None => false,
        };
        // The browser may have gone between the check and now: whoever ended
        // the connection may have emptied the waiting list before this call
        // was put on it.
        if !sent || self.is_closed() {
            self.inner.pending.lock().unwrap().remove(&id);
            return Err(Error::Stopped);
        }
        Ok(receiver)
    }

    /// Every event from now on (`session: None`), or only those of one
    /// session. The stream ends when the browser goes away.
    pub fn events(&self, session: Option<Option<&str>>) -> mpsc::UnboundedReceiver<Event> {
        let (sender, receiver) = mpsc::unbounded_channel();
        if !self.is_closed() {
            self.inner
                .listeners
                .lock()
                .unwrap()
                .push(Listener { session: session.map(|session| session.map(str::to_string)), sender });
        }
        receiver
    }

    fn read_all(self, mut from_browser: impl Read) {
        let mut framer = Framer::default();
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            let read = match from_browser.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(read) => read,
            };
            let Ok(messages) = framer.push(&buffer[..read]) else { break };
            for message in messages {
                self.take(&message);
            }
        }
        self.close();
    }

    fn take(&self, message: &[u8]) {
        if self.unheard(message) {
            return;
        }
        let Ok(mut value) = serde_json::from_slice::<Value>(message) else { return };
        if let Some(id) = value.get("id").and_then(Value::as_u64) {
            let answer = match value.get_mut("error") {
                Some(error) => Err(Error::Browser(error_text(error))),
                None => Ok(value.get_mut("result").map(Value::take).unwrap_or(Value::Null)),
            };
            if let Some((_, waiting)) = self.inner.pending.lock().unwrap().remove(&id) {
                let _ = waiting.send(answer);
            }
            return;
        }
        let Some(method) = value.get("method").and_then(Value::as_str).map(str::to_string) else { return };
        let event = Event {
            method,
            session: value.get("sessionId").and_then(Value::as_str).map(str::to_string),
            params: value.get_mut("params").map(Value::take).unwrap_or(Value::Null),
        };
        let hook = self.inner.hook.lock().unwrap().clone();
        if let Some(hook) = hook {
            hook(&event, self);
        }
        self.inner.listeners.lock().unwrap().retain(|listener| {
            if listener.sender.is_closed() {
                return false;
            }
            if listener.session.as_ref().is_none_or(|wanted| *wanted == event.session) {
                return listener.sender.send(event.clone()).is_ok();
            }
            true
        });
    }

    /// Stop (`deaf`) or begin again reading the console events of a tab's
    /// session. A page that floods its console has many thousands of them
    /// already on their way when it is told to stop sending them (up to
    /// about 130,000 were seen on two processor cores); they come on the one
    /// pipe before the answers to the other tabs. Read in full, each took
    /// about 0.15 ms there (a test build), seconds in all; let go unread, a
    /// few microseconds.
    pub(crate) fn set_deaf(&self, session: &str, deaf: bool) {
        let mut sessions = self.inner.deaf.lock().unwrap();
        if deaf {
            sessions.insert(session.to_string());
        } else {
            sessions.remove(session);
        }
    }

    /// Whether `message` is a console event of a session that is no longer
    /// listened to, told by its first and last bytes alone: the browser
    /// writes one as `{"method":"Runtime.consoleAPICalled",…,"sessionId":"…"}`.
    /// (The last `}` ends the message, so the string before it is the
    /// message's own last member, `sessionId`; a session id is letters and
    /// digits.) A message written any other way is read in full, as before.
    fn unheard(&self, message: &[u8]) -> bool {
        let deaf = self.inner.deaf.lock().unwrap();
        if deaf.is_empty() {
            return false;
        }
        let console = message.strip_prefix(br#"{"method":""#).is_some_and(|rest| {
            CONSOLE_EVENTS.iter().any(|method| {
                rest.strip_prefix(method.as_bytes()).is_some_and(|after| after.starts_with(br#"","#))
            })
        });
        console
            && deaf.iter().any(|session| {
                message
                    .strip_suffix(br#""}"#)
                    .and_then(|before| before.strip_suffix(session.as_bytes()))
                    .is_some_and(|before| before.ends_with(br#","sessionId":""#))
            })
    }

    /// A tab's session has ended (its page crashed, or it closed): every
    /// call still waiting on it ends with `error`, since its answer will
    /// never come.
    pub(crate) fn end_session(&self, session: &str, error: Error) {
        self.inner.deaf.lock().unwrap().remove(session);
        let mut pending = self.inner.pending.lock().unwrap();
        let ended: Vec<u64> =
            pending.iter().filter(|(_, (to, _))| to.as_deref() == Some(session)).map(|(id, _)| *id).collect();
        for id in ended {
            if let Some((_, waiting)) = pending.remove(&id) {
                let _ = waiting.send(Err(error.clone()));
            }
        }
    }

    /// The browser is gone: nothing more is sent, every waiting call ends
    /// with [`Error::Stopped`], every listener's stream ends.
    pub(crate) fn close(&self) {
        self.inner.closed.store(true, Ordering::SeqCst);
        self.inner.out.lock().unwrap().take();
        self.inner.pending.lock().unwrap().clear();
        self.inner.listeners.lock().unwrap().clear();
        self.inner.hook.lock().unwrap().take();
        self.inner.deaf.lock().unwrap().clear();
    }
}

/// The events that tell of a page's console: all a page that is no longer
/// listened to stops sending (`Runtime.disable`, `Log.disable`).
const CONSOLE_EVENTS: [&str; 3] = ["Runtime.consoleAPICalled", "Runtime.exceptionThrown", "Log.entryAdded"];

fn write_all(mut to_browser: impl Write, outgoing: std::sync::mpsc::Receiver<Vec<u8>>) {
    while let Ok(message) = outgoing.recv() {
        if to_browser.write_all(&message).and_then(|()| to_browser.flush()).is_err() {
            break;
        }
    }
}

/// The browser's error as one line: `{"code":-32000,"message":"…","data":"…"}`.
fn error_text(error: &Value) -> String {
    let message = error.get("message").and_then(Value::as_str).unwrap_or("an error without a message");
    match error.get("data").and_then(Value::as_str) {
        Some(data) if !data.is_empty() => format!("{message} ({data})"),
        _ => message.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};

    /// A pretend browser on two in-memory pipes: it answers every request
    /// with what `answer` makes of it, and can be made to say an event.
    fn pretend(answer: fn(&Value) -> Option<Value>) -> (Connection, std::thread::JoinHandle<()>) {
        let (ours_read, theirs_write) = std::io::pipe().unwrap();
        let (theirs_read, ours_write) = std::io::pipe().unwrap();
        let browser = std::thread::spawn(move || {
            let mut reader = BufReader::new(theirs_read);
            let mut writer = theirs_write;
            loop {
                let mut message = Vec::new();
                if reader.read_until(0, &mut message).unwrap_or(0) == 0 {
                    return;
                }
                message.pop();
                let request: Value = serde_json::from_slice(&message).unwrap();
                if request["method"] == "Quit" {
                    return;
                }
                if let Some(reply) = answer(&request) {
                    writer.write_all(&encode(&reply.to_string())).unwrap();
                }
            }
        });
        (Connection::new(ours_read, ours_write), browser)
    }

    #[tokio::test]
    async fn answers_find_their_question_and_errors_keep_the_browsers_text() {
        let (connection, _browser) = pretend(|request| {
            let id = &request["id"];
            Some(match request["method"].as_str().unwrap() {
                "Echo" => json!({ "id": id, "result": request["params"], "sessionId": request["sessionId"] }),
                _ => json!({ "id": id, "error": { "code": -32601, "message": "'Nope' wasn't found" } }),
            })
        });
        let (one, two) = tokio::join!(
            connection.call(None, "Echo", json!({ "n": 1 })),
            connection.call(Some("S1"), "Echo", json!({ "n": 2 }))
        );
        assert_eq!(one.unwrap(), json!({ "n": 1 }));
        assert_eq!(two.unwrap(), json!({ "n": 2 }));
        let error = connection.call(None, "Nope", json!({})).await.unwrap_err();
        assert_eq!(error, Error::Browser("'Nope' wasn't found".into()));
        assert_eq!(error.to_string(), "The browser answered: 'Nope' wasn't found");
    }

    #[tokio::test]
    async fn events_reach_the_listeners_of_their_session() {
        let (connection, _browser) = pretend(|request| {
            let session = request["params"]["to"].clone();
            Some(json!({ "method": "Said", "params": { "n": request["id"] }, "sessionId": session }))
        });
        let mut all = connection.events(None);
        let mut browser_only = connection.events(Some(None));
        let mut tab = connection.events(Some(Some("T")));
        connection.send(None, "Say", json!({ "to": null }));
        connection.send(None, "Say", json!({ "to": "T" }));
        let first = all.recv().await.unwrap();
        assert_eq!((first.method.as_str(), first.session.as_deref()), ("Said", None));
        assert_eq!(all.recv().await.unwrap().session.as_deref(), Some("T"));
        assert_eq!(browser_only.recv().await.unwrap().session, None);
        assert_eq!(tab.recv().await.unwrap().session.as_deref(), Some("T"));
        assert!(browser_only.try_recv().is_err());
    }

    #[tokio::test]
    async fn console_events_of_a_deaf_session_are_let_go_and_all_else_still_comes() {
        // `Say` makes the browser say the event `method` of session `to`
        // (with a long console line, as a flood has), written as the browser
        // writes it (`{"method":…,"params":…,"sessionId":…}`), or with
        // another member first when `odd`; anything else is answered.
        let (connection, _browser) = pretend(|request| {
            let params = &request["params"];
            Some(match request["method"].as_str().unwrap() {
                "Say" => {
                    let mut event = json!({
                        "method": params["method"],
                        "params": { "type": "log", "args": [{ "type": "string", "value": "x".repeat(300) }] },
                        "sessionId": params["to"],
                    });
                    if params["odd"] == true {
                        event["aside"] = json!(1);
                    }
                    event
                }
                _ => json!({ "id": request["id"], "result": { "n": 7 }, "sessionId": request["sessionId"] }),
            })
        });
        let mut all = connection.events(None);
        let say =
            |method: &str, to: &str| connection.send(None, "Say", json!({ "method": method, "to": to }));
        let say_oddly = |method: &str, to: &str| {
            connection.send(None, "Say", json!({ "method": method, "to": to, "odd": true }))
        };
        let next = |event: Event| (event.method, event.session.unwrap_or_default());
        connection.set_deaf("T", true);
        for method in CONSOLE_EVENTS {
            say(method, "T");
        }
        // The same methods of another session, another method of the deaf
        // one, and an answer to a call of the deaf one still come; so does a
        // console event not written the browser's way (read in full, as
        // before: the tab's page lets it go).
        say("Runtime.consoleAPICalled", "U");
        say("Runtime.executionContextCreated", "T");
        say_oddly("Runtime.consoleAPICalled", "T");
        assert_eq!(connection.call(Some("T"), "Echo", json!({})).await, Ok(json!({ "n": 7 })));
        assert_eq!(next(all.recv().await.unwrap()), ("Runtime.consoleAPICalled".into(), "U".into()));
        assert_eq!(next(all.recv().await.unwrap()), ("Runtime.executionContextCreated".into(), "T".into()));
        assert_eq!(next(all.recv().await.unwrap()), ("Runtime.consoleAPICalled".into(), "T".into()));
        assert!(all.try_recv().is_err());
        // Heard again; and once its session has ended nothing is kept of it.
        connection.set_deaf("T", false);
        say("Log.entryAdded", "T");
        assert_eq!(next(all.recv().await.unwrap()), ("Log.entryAdded".into(), "T".into()));
        connection.set_deaf("T", true);
        connection.end_session("T", Error::TabGone);
        assert!(connection.inner.deaf.lock().unwrap().is_empty());
        say("Runtime.exceptionThrown", "T");
        assert_eq!(next(all.recv().await.unwrap()), ("Runtime.exceptionThrown".into(), "T".into()));
    }

    #[tokio::test]
    async fn the_browser_going_away_ends_every_waiting_call() {
        let (connection, browser) = pretend(|_| None);
        let mut events = connection.events(None);
        let waiting = tokio::spawn({
            let connection = connection.clone();
            async move { connection.call(None, "NeverAnswered", json!({})).await }
        });
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        connection.send(None, "Quit", json!({}));
        browser.join().unwrap();
        let ended = tokio::time::timeout(std::time::Duration::from_secs(5), waiting).await.unwrap().unwrap();
        assert_eq!(ended, Err(Error::Stopped));
        assert!(events.recv().await.is_none());
        assert!(connection.is_closed());
        assert_eq!(connection.call(None, "Later", json!({})).await, Err(Error::Stopped));
    }
}
