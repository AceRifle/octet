//! Talking to a tab's page: calls it must answer (given up when a dialog
//! opens), Octet's own helper in an isolated world, running a caller's
//! script in the page's own world ([`Tab::evaluate`]), and waiting for
//! something to happen on the page ([`Tab::wait_for`]).

use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::browser::{Tab, TabEvent};
use crate::console::{self, cut};
use crate::error::{Error, Result};
use crate::page::Dialog;

/// The name of Octet's isolated world in every frame. A page's own scripts
/// cannot see what runs there, nor change what it sees of the page's
/// globals (they are not shared); they share only the page itself.
pub(crate) const WORLD: &str = "octet";

/// Octet's helper, put into its isolated world of every new document before
/// the page's scripts run (and into an older one when it is first needed).
/// It follows two things only the document knows:
/// - every `<input>` that was a password field at any time (`ever`), so a
///   field a script switched to plain text keeps its value hidden;
/// - when the document last changed (`changed`, for settling).
pub(crate) const HELPER: &str = r#"(() => {
  if (globalThis.__octet) return;
  const ever = new WeakSet();
  const mark = (node) => {
    if (node && node.nodeType === 1) {
      if (node.localName === 'input' && String(node.type).toLowerCase() === 'password') ever.add(node);
      if (node.querySelectorAll) node.querySelectorAll('input').forEach((input) => {
        if (String(input.type).toLowerCase() === 'password') ever.add(input);
      });
    }
  };
  const helper = { ever, changed: performance.now() };
  globalThis.__octet = helper;
  const watch = () => {
    new MutationObserver((records) => {
      helper.changed = performance.now();
      for (const record of records) {
        if (record.type === 'attributes' && record.attributeName === 'type') {
          if (String(record.oldValue || '').toLowerCase() === 'password') ever.add(record.target);
          mark(record.target);
        } else if (record.type === 'childList') {
          record.addedNodes.forEach(mark);
        }
      }
    }).observe(document, { subtree: true, childList: true, attributes: true, characterData: true, attributeOldValue: true });
    mark(document.documentElement);
  };
  watch();
})()"#;

/// How long a call the page must answer may take by default (the page may
/// be busy with a script of its own).
pub(crate) const PAGE_ANSWER: Duration = Duration::from_secs(10);

/// How long a page is given to answer a trivial call, once a script went
/// past its limit, before it is taken to be busy running that script (and
/// the script is stopped). A page that only waits for a promise answers at
/// once on an idle computer, later on a busy one.
pub const BUSY_PROBE: Duration = Duration::from_secs(2);

/// What became of a script that went past its limit.
enum PastLimit {
    /// Its answer came after all, while the page was looked at.
    Answered(Value),
    /// It was stopped, or left waiting.
    Ended(Evaluated),
}

/// How many characters of an evaluated value are given back by default.
pub const EVALUATE_CHARS: usize = 20_000;
/// How long a script may run when the caller says nothing (the tools' default).
pub const EVALUATE_DEFAULT: Duration = Duration::from_secs(10);
/// How long a wait may last when the caller says nothing, and at most (the
/// tools hold to these).
pub const WAIT_DEFAULT: Duration = Duration::from_secs(10);
pub const WAIT_MOST: Duration = Duration::from_secs(60);
/// A page has settled when, for this long, nothing of it changed and no
/// request of its own was under way (see [`WaitFor::Settled`]).
pub const SETTLED_QUIET: Duration = Duration::from_millis(500);
/// How often a wait looks at the page.
const WAIT_POLL: Duration = Duration::from_millis(100);

/// What a script gave back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evaluated {
    /// Its value as text (JSON for what JSON can say), the exception it
    /// threw (message and where), or what happened instead, ending with a
    /// note when it was cut.
    pub text: String,
    /// It threw (or its promise was rejected).
    pub threw: bool,
    /// It ran past its time limit and was stopped, or left waiting.
    pub stopped: bool,
    /// The text was cut at [`EVALUATE_CHARS`].
    pub cut: bool,
    pub took: Duration,
}

/// What [`Tab::wait_for`] waits for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WaitFor {
    /// This text to be on the page (its visible text, spaces and line
    /// breaks taken as one space, upper and lower case as written).
    Text(String),
    /// This text not to be on the page any more.
    TextGone(String),
    /// The page to have settled: it has loaded (`document.readyState` is
    /// `complete`), no request of its own has begun or ended for
    /// [`SETTLED_QUIET`] and none is under way (an event stream or a web
    /// socket that stays open does not count), and nothing in the document
    /// changed for [`SETTLED_QUIET`].
    Settled,
}

impl WaitFor {
    fn what(&self) -> String {
        match self {
            WaitFor::Text(text) => format!("the text \"{}\" to appear", crate::page::one_line(text, 200)),
            WaitFor::TextGone(text) => format!("the text \"{}\" to go", crate::page::one_line(text, 200)),
            WaitFor::Settled => "the page to settle".to_string(),
        }
    }
}

/// How a wait ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WaitOutcome {
    Happened,
    TimedOut,
    /// The page opened a dialog; nothing can happen on it until that is answered.
    Dialog(Dialog),
    Closed,
    Crashed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waited {
    pub outcome: WaitOutcome,
    pub took: Duration,
    /// What happened, in a sentence.
    pub sentence: String,
}

/// Commands that put back what an action changed in the browser (a key
/// held down, a mouse button pressed, objects kept for Octet), sent when
/// this is dropped without waiting for their answers: also when the
/// action ends early (an error, a dialog) or its future is dropped half
/// way (a caller's time limit). An action that puts a thing back itself
/// takes its command out first ([`Undo::take`]).
pub(crate) struct Undo<'t> {
    tab: &'t Tab,
    pending: Vec<(&'static str, Value)>,
}

impl<'t> Undo<'t> {
    pub(crate) fn new(tab: &'t Tab) -> Self {
        Undo { tab, pending: Vec::new() }
    }

    /// Put back with `method` and `params` (the last added is sent first).
    pub(crate) fn push(&mut self, method: &'static str, params: Value) {
        self.pending.push((method, params));
    }

    /// The last command added, now the caller's to send.
    pub(crate) fn take(&mut self) -> Option<(&'static str, Value)> {
        self.pending.pop()
    }

    /// Objects of `group` are released at the end.
    pub(crate) fn release_group(tab: &'t Tab, group: &str) -> Self {
        let mut undo = Undo::new(tab);
        undo.push("Runtime.releaseObjectGroup", json!({ "objectGroup": group }));
        undo
    }
}

impl Drop for Undo<'_> {
    fn drop(&mut self) {
        while let Some((method, params)) = self.pending.pop() {
            self.tab.shared.connection.send(Some(&self.tab.session), method, params);
        }
    }
}

impl Tab {
    /// A call the page itself must answer. Refused while the page shows a
    /// dialog (the page answers nothing then), given up when one opens
    /// meanwhile, and when no answer comes within `limit`.
    pub(crate) async fn page_call(&self, method: &str, params: Value, limit: Duration) -> Result<Value> {
        match self.page_call_or_dialog(method, params, limit).await? {
            Ok(answer) => Ok(answer),
            Err(dialog) => Err(Error::Refused(dialog.blocks())),
        }
    }

    /// [`Tab::page_call`], with a dialog that is open or opens given back
    /// as such.
    pub(crate) async fn page_call_or_dialog(
        &self,
        method: &str,
        params: Value,
        limit: Duration,
    ) -> Result<std::result::Result<Value, Dialog>> {
        self.page_answer_or_dialog(self.call(method, params), limit).await
    }

    /// [`Tab::page_call_or_dialog`] for a call already made (`call` is the
    /// wait for its answer).
    pub(crate) async fn page_answer_or_dialog(
        &self,
        call: impl std::future::Future<Output = Result<Value>>,
        limit: Duration,
    ) -> Result<std::result::Result<Value, Dialog>> {
        let mut told = self.shared.tab_events();
        if let Some(dialog) = self.dialog() {
            return Ok(Err(dialog));
        }
        tokio::pin!(call);
        let deadline = tokio::time::sleep(limit);
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                answer = &mut call => return answer.map(Ok),
                Some(event) = told.recv() => {
                    if let TabEvent::DialogOpened { tab, dialog } = event {
                        if tab == *self.id() {
                            return Ok(Err(dialog));
                        }
                    }
                }
                _ = &mut deadline => return Err(Error::NoAnswer("the page is busy")),
            }
        }
    }

    /// The id of Octet's isolated world in `frame` (made when it is not
    /// there; the same name gives the same world), with the helper in it.
    pub(crate) async fn world(&self, frame: &str) -> Result<i64> {
        let answer = self
            .page_call(
                "Page.createIsolatedWorld",
                json!({ "frameId": frame, "worldName": WORLD, "grantUniveralAccess": false }),
                PAGE_ANSWER,
            )
            .await?;
        let context = answer["executionContextId"]
            .as_i64()
            .ok_or_else(|| Error::Browser("no isolated world was made".into()))?;
        // The helper is there already in every document that began after
        // the tab was set up; this is for one that began before.
        self.page_call(
            "Runtime.evaluate",
            json!({ "expression": HELPER, "contextId": context, "returnByValue": true }),
            PAGE_ANSWER,
        )
        .await?;
        Ok(context)
    }

    /// Run `function` (a function's source) in Octet's world of `frame`
    /// with `args`, and give back its value (awaited).
    pub(crate) async fn in_world(&self, frame: &str, function: &str, args: Vec<Value>) -> Result<Value> {
        let context = self.world(frame).await?;
        let arguments: Vec<Value> = args.into_iter().map(|value| json!({ "value": value })).collect();
        let answer = self
            .page_call(
                "Runtime.callFunctionOn",
                json!({
                    "functionDeclaration": function,
                    "executionContextId": context,
                    "arguments": arguments,
                    "returnByValue": true,
                    "awaitPromise": true,
                }),
                PAGE_ANSWER,
            )
            .await?;
        by_value(answer)
    }

    /// Run `function` with a node as `this` in Octet's world of `frame`.
    pub(crate) async fn on_node(
        &self,
        backend: i64,
        frame: &str,
        function: &str,
        args: Vec<Value>,
    ) -> Result<Value> {
        let context = self.world(frame).await?;
        let resolved = self
            .page_call(
                "DOM.resolveNode",
                json!({ "backendNodeId": backend, "executionContextId": context, "objectGroup": WORLD }),
                PAGE_ANSWER,
            )
            .await;
        let object = match resolved {
            Ok(answer) => answer["object"]["objectId"].as_str().map(str::to_string),
            Err(Error::Browser(_)) => None,
            Err(err) => return Err(err),
        };
        let Some(object) = object else { return Err(Error::Refused(GONE.into())) };
        let mut release = Undo::new(self);
        release.push("Runtime.releaseObject", json!({ "objectId": object }));
        let arguments: Vec<Value> = args.into_iter().map(|value| json!({ "value": value })).collect();
        let answer = self
            .page_call(
                "Runtime.callFunctionOn",
                json!({
                    "functionDeclaration": function,
                    "objectId": object,
                    "arguments": arguments,
                    "returnByValue": true,
                    "awaitPromise": true,
                }),
                PAGE_ANSWER,
            )
            .await;
        drop(release);
        by_value(answer?)
    }

    /// Run `script` in the page's own world (as the page's own scripts
    /// run) and give back what it gave, waiting for a promise it gives. One
    /// that runs longer than `limit` is stopped (an endless loop too: the
    /// page is usable again after), or, when it only waits for a promise,
    /// left waiting; the answer says which. (Telling the two apart takes a
    /// moment after the limit, up to [`BUSY_PROBE`]; a script that ends
    /// meanwhile gives its value.) The text is cut at [`EVALUATE_CHARS`].
    ///
    /// Refused while the page shows a dialog (the page runs nothing then).
    pub async fn evaluate(&self, script: &str, limit: Duration) -> Result<Evaluated> {
        if let Some(dialog) = self.dialog() {
            return Err(Error::Refused(dialog.blocks()));
        }
        let started = Instant::now();
        // What the script gave is kept for Octet until it is read.
        let _release = Undo::release_group(self, "octet-evaluate");
        let mut call = std::pin::pin!(self.call(
            "Runtime.evaluate",
            json!({
                "expression": script,
                "awaitPromise": true,
                "returnByValue": false,
                "objectGroup": "octet-evaluate",
                "replMode": true,
            }),
        ));
        let opened = |dialog: Dialog| {
            finished(format!("The script opened a dialog. {}", dialog.blocks()), false, false, started)
        };
        let mut answer = match self.page_answer_or_dialog(call.as_mut(), limit).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(dialog)) => return Ok(opened(dialog)),
            Err(Error::NoAnswer(_)) => match self.past_limit(call, started, limit).await? {
                PastLimit::Answered(answer) => answer,
                PastLimit::Ended(evaluated) => return Ok(evaluated),
            },
            Err(err) => return Err(err),
        };
        // In the console's way of running (which allows `await` outside a
        // function) a promise the script gives is its value; it is waited for.
        if answer.get("exceptionDetails").is_none() && answer["result"]["subtype"] == "promise" {
            if let Some(promise) = answer["result"]["objectId"].as_str().map(str::to_string) {
                let left = limit.saturating_sub(started.elapsed());
                let mut awaited = std::pin::pin!(self.call(
                    "Runtime.awaitPromise",
                    json!({ "promiseObjectId": promise, "returnByValue": false }),
                ));
                answer = match self.page_answer_or_dialog(awaited.as_mut(), left).await {
                    Ok(Ok(answer)) => answer,
                    Ok(Err(dialog)) => return Ok(opened(dialog)),
                    Err(Error::NoAnswer(_)) => match self.past_limit(awaited, started, limit).await? {
                        PastLimit::Answered(answer) => answer,
                        PastLimit::Ended(evaluated) => return Ok(evaluated),
                    },
                    Err(err) => return Err(err),
                };
            }
        }
        let text = self.evaluated_text(&answer).await;
        let threw = answer.get("exceptionDetails").is_some();
        Ok(finished(text, threw, false, started))
    }

    /// A script ran past its limit (`call` is the wait for its answer):
    /// stop it when it keeps the page busy, leave it when it only waits
    /// for a promise. An answer that comes meanwhile is given back.
    async fn past_limit(
        &self,
        call: std::pin::Pin<&mut impl std::future::Future<Output = Result<Value>>>,
        started: Instant,
        limit: Duration,
    ) -> Result<PastLimit> {
        // A page that answers is not running a script: it waits for a
        // promise. It is given a while to answer, not a moment: on a busy
        // computer an idle page was seen to take longer than 300 ms, and
        // was then taken for busy, told to stop a script it was not running
        // and said to have stopped it.
        let probe = self.call("Runtime.evaluate", json!({ "expression": "0", "returnByValue": true }));
        let busy = tokio::select! {
            biased;
            answer = call => return answer.map(PastLimit::Answered),
            _ = probe => false,
            _ = tokio::time::sleep(BUSY_PROBE) => true,
        };
        Ok(PastLimit::Ended(self.stop_script(busy, started, limit).await))
    }

    /// A script ran past its limit: stop it when it keeps the page busy.
    async fn stop_script(&self, busy: bool, started: Instant, limit: Duration) -> Evaluated {
        let seconds = limit.as_secs_f64();
        if !busy {
            return finished(
                format!(
                    "The script's promise had not settled after {seconds:.1} seconds; it was left waiting (it was not stopped)."
                ),
                false,
                true,
                started,
            );
        }
        let _ = self.call("Runtime.terminateExecution", json!({})).await;
        // The page answers again once the script has stopped.
        let back = tokio::time::timeout(
            Duration::from_secs(3),
            self.call("Runtime.evaluate", json!({ "expression": "0", "returnByValue": true })),
        )
        .await
        .is_ok();
        let text = if back {
            format!("The script ran longer than {seconds:.1} seconds and was stopped; the page goes on.")
        } else {
            format!(
                "The script ran longer than {seconds:.1} seconds; it was told to stop, but the page has not answered since."
            )
        };
        finished(text, false, true, started)
    }

    /// The text of a `Runtime.evaluate` answer.
    async fn evaluated_text(&self, answer: &Value) -> String {
        if let Some(details) = answer.get("exceptionDetails") {
            let description = details["exception"]["description"].as_str().unwrap_or_default();
            let text = if description.is_empty() {
                let value = console::remote(&details["exception"]);
                let said = details["text"].as_str().unwrap_or("Uncaught");
                if value.is_empty() {
                    said.to_string()
                } else {
                    format!("{said} {value}")
                }
            } else {
                description.to_string()
            };
            return format!("The script threw: {text}");
        }
        let result = &answer["result"];
        match result["type"].as_str().unwrap_or_default() {
            "undefined" => "undefined".to_string(),
            "string" | "number" | "boolean" | "bigint" => {
                if let Some(unserializable) = result["unserializableValue"].as_str() {
                    unserializable.to_string()
                } else {
                    serde_json::to_string(&result["value"]).unwrap_or_default()
                }
            }
            "symbol" | "function" => {
                result["description"].as_str().unwrap_or_default().lines().next().unwrap_or("").to_string()
            }
            "object" => {
                if result["subtype"] == "null" {
                    return "null".to_string();
                }
                let described = result["description"].as_str().unwrap_or_default().to_string();
                let plain =
                    matches!(result["subtype"].as_str(), None | Some("array" | "proxy" | "typedarray"));
                let Some(object) = result["objectId"].as_str().filter(|_| plain) else {
                    return described;
                };
                let json = self
                    .call(
                        "Runtime.callFunctionOn",
                        json!({ "functionDeclaration": "function () { return this; }", "objectId": object, "returnByValue": true }),
                    )
                    .await;
                match json {
                    Ok(answer) if answer.get("exceptionDetails").is_none() => {
                        serde_json::to_string(&answer["result"]["value"]).unwrap_or(described)
                    }
                    _ => {
                        let preview = console::remote(result);
                        if preview.is_empty() {
                            described
                        } else {
                            preview
                        }
                    }
                }
            }
            _ => console::remote(result),
        }
    }

    /// Wait up to `limit` for `what`. Ends at once when the tab closes, its
    /// page crashes, or it opens a dialog; the answer says which and how
    /// long it took.
    pub async fn wait_for(&self, what: &WaitFor, limit: Duration) -> Result<Waited> {
        let started = Instant::now();
        let deadline = tokio::time::Instant::now() + limit;
        let mut told = self.shared.tab_events();
        // Why the page could not be looked at, the last time it could not.
        let trouble: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
        let ended = |outcome: WaitOutcome| {
            let took = started.elapsed();
            let seconds = took.as_secs_f64();
            let sentence = match &outcome {
                WaitOutcome::Happened => match what {
                    WaitFor::Text(_) => format!("The text is on the page (after {seconds:.1} seconds)."),
                    WaitFor::TextGone(_) => format!("The text is not on the page any more (after {seconds:.1} seconds)."),
                    WaitFor::Settled => format!("The page has settled (after {seconds:.1} seconds)."),
                },
                WaitOutcome::TimedOut => match trouble.lock().unwrap().as_deref() {
                    None => format!("Waited {seconds:.1} seconds for {}; it did not happen.", what.what()),
                    Some(why) => format!(
                        "Waited {seconds:.1} seconds for {}; it did not happen (the page could not be looked at the last time: {why}).",
                        what.what()
                    ),
                },
                WaitOutcome::Dialog(dialog) => {
                    format!("The wait ended after {seconds:.1} seconds: {}", dialog.blocks())
                }
                WaitOutcome::Closed => format!("The wait ended after {seconds:.1} seconds: the tab was closed."),
                WaitOutcome::Crashed => {
                    format!("The wait ended after {seconds:.1} seconds: the page in the tab crashed.")
                }
            };
            Waited { outcome, took, sentence }
        };
        let needle = match what {
            WaitFor::Text(text) | WaitFor::TextGone(text) => {
                let needle = text.split_whitespace().collect::<Vec<_>>().join(" ");
                if needle.is_empty() {
                    return Err(Error::Refused("There is no text to wait for.".into()));
                }
                needle
            }
            WaitFor::Settled => String::new(),
        };
        loop {
            if !self.is_open() {
                return Ok(ended(WaitOutcome::Closed));
            }
            if self.has_crashed() {
                return Ok(ended(WaitOutcome::Crashed));
            }
            if let Some(dialog) = self.dialog() {
                return Ok(ended(WaitOutcome::Dialog(dialog)));
            }
            let look = async {
                match what {
                    WaitFor::Text(_) => self.has_text(&needle).await.map(|found| found == Some(true)),
                    WaitFor::TextGone(_) => self.has_text(&needle).await.map(|found| found == Some(false)),
                    WaitFor::Settled => self.has_settled().await,
                }
            };
            // Other tabs' events do not cut a look short.
            let looking = Instant::now();
            let looked = tokio::select! {
                looked = look => looked,
                outcome = self.wait_ender(&mut told) => return Ok(ended(outcome)),
                _ = tokio::time::sleep_until(deadline) => return Ok(ended(WaitOutcome::TimedOut)),
            };
            match looked {
                Ok(true) => return Ok(ended(WaitOutcome::Happened)),
                // Which, as the browser's signals have decided it: a tab
                // still there is not crashed until it is counted so.
                Err(Error::TabGone) => {
                    return Ok(ended(if self.has_crashed() {
                        WaitOutcome::Crashed
                    } else {
                        WaitOutcome::Closed
                    }))
                }
                Err(Error::Stopped) => return Err(Error::Stopped),
                // Not yet: look again.
                Ok(false) => *trouble.lock().unwrap() = None,
                // The page could not be asked just now (a new document
                // coming, a busy page): look again.
                Err(err) => {
                    *trouble.lock().unwrap() =
                        Some(format!("{err} after {:.1} seconds", looking.elapsed().as_secs_f64()))
                }
            }
            tokio::select! {
                _ = tokio::time::sleep(WAIT_POLL) => {}
                outcome = self.wait_ender(&mut told) => return Ok(ended(outcome)),
                _ = tokio::time::sleep_until(deadline) => return Ok(ended(WaitOutcome::TimedOut)),
            }
        }
    }

    /// The first of this tab's events that ends a wait.
    async fn wait_ender(&self, told: &mut tokio::sync::mpsc::UnboundedReceiver<TabEvent>) -> WaitOutcome {
        loop {
            match told.recv().await {
                Some(event) => {
                    if let Some(outcome) = self.ends_wait(&event) {
                        return outcome;
                    }
                }
                None => std::future::pending::<()>().await,
            }
        }
    }

    fn ends_wait(&self, event: &TabEvent) -> Option<WaitOutcome> {
        match event {
            TabEvent::Closed(tab) if tab == self.id() => Some(WaitOutcome::Closed),
            TabEvent::Crashed(tab) if tab == self.id() => Some(WaitOutcome::Crashed),
            TabEvent::DialogOpened { tab, dialog } if tab == self.id() => {
                Some(WaitOutcome::Dialog(dialog.clone()))
            }
            _ => None,
        }
    }

    /// Whether the page's visible text holds `needle` (`None`: no page to read).
    async fn has_text(&self, needle: &str) -> Result<Option<bool>> {
        let frame = self.id().0.clone();
        let found = self
            .in_world(
                &frame,
                "function (needle) {
                    const root = document.body || document.documentElement;
                    if (!root) return null;
                    // `innerText`: what is shown (not the text of scripts).
                    const text = (typeof root.innerText === 'string' ? root.innerText : root.textContent || '').replace(/\\s+/g, ' ');
                    return text.includes(needle);
                }",
                vec![json!(needle)],
            )
            .await?;
        Ok(found.as_bool())
    }

    /// Whether the page has settled now (see [`WaitFor::Settled`]).
    pub(crate) async fn has_settled(&self) -> Result<bool> {
        let quiet = self.with_page(|page| page.network_quiet(SETTLED_QUIET)).unwrap_or(false);
        if !quiet {
            return Ok(false);
        }
        let frame = self.id().0.clone();
        let still = self
            .in_world(
                &frame,
                "function (quiet) {
                    if (document.readyState !== 'complete') return false;
                    const helper = globalThis.__octet;
                    return !helper || performance.now() - helper.changed >= quiet;
                }",
                vec![json!(SETTLED_QUIET.as_millis() as u64)],
            )
            .await?;
        // The network once more, now that the page has answered: a request
        // it began before answering was told before the answer (on the same
        // session, in order), but maybe after the first look above, which a
        // busy computer may have taken only just before the page began it.
        let still_quiet = self.with_page(|page| page.network_quiet(SETTLED_QUIET)).unwrap_or(false);
        Ok(still.as_bool() == Some(true) && still_quiet)
    }
}

/// What a `returnByValue` call gave, or the exception it threw as an error.
fn by_value(answer: Value) -> Result<Value> {
    if let Some(details) = answer.get("exceptionDetails") {
        let text =
            details["exception"]["description"].as_str().or(details["text"].as_str()).unwrap_or("an error");
        return Err(Error::Browser(crate::page::one_line(text, 300)));
    }
    Ok(answer["result"]["value"].clone())
}

/// What a node that is gone is refused with.
pub(crate) const GONE: &str = "That reference is no longer on the page; take a new snapshot.";

fn finished(text: String, threw: bool, stopped: bool, started: Instant) -> Evaluated {
    let length = text.chars().count();
    let (text, was_cut) = if length > EVALUATE_CHARS {
        let kept = cut(&text, EVALUATE_CHARS);
        (
            format!(
                "{kept}\n(The value was cut: {EVALUATE_CHARS} of its {length} characters are shown. To read the rest, give back a part of it.)"
            ),
            true,
        )
    } else {
        (text, false)
    };
    Evaluated { text, threw, stopped, cut: was_cut, took: started.elapsed() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_value_is_cut_with_a_note() {
        let long = "x".repeat(EVALUATE_CHARS + 10);
        let evaluated = finished(long, false, false, Instant::now());
        assert!(evaluated.cut);
        assert!(evaluated.text.contains(&format!(
            "{} of its {} characters",
            EVALUATE_CHARS,
            EVALUATE_CHARS + 10
        )));
        let short = finished("42".into(), false, false, Instant::now());
        assert_eq!((short.text.as_str(), short.cut), ("42", false));
    }
}
