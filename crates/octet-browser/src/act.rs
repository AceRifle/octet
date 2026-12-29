//! Acting on a page through the references of a snapshot: [`Tab::act`].
//!
//! Everything is done with real input (the mouse and keys of
//! [`crate::Mouse`] and [`crate::Key`], and [`Tab::insert_text`]) at the
//! place the page shows the thing, after it is scrolled into view and
//! checked: still there, shown, not disabled, and not covered by something
//! else that would take the click. Only those checks, choosing in a
//! `<select>`, and scrolling by an amount use a script, and that script runs
//! in Octet's isolated world, where the page cannot reach it.

use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::browser::{Navigated, Tab, TabEvent, TabId};
use crate::cdp::Event;
use crate::error::{Error, Result};
use crate::input::{Button, Key, Modifiers, Mouse, MouseAction};
use crate::page::{one_line, Dialog, Reference};
use crate::script::{Undo, GONE, PAGE_ANSWER};

/// After an action, how long nothing more needs to happen for the page to
/// count as having answered it (a navigation it starts in that time is
/// waited for).
pub const ACT_QUIET: Duration = Duration::from_millis(250);
/// After an action that starts no navigation, how long requests it started
/// are waited for at most (so the next snapshot shows what they brought).
pub const ACT_REQUESTS_MOST: Duration = Duration::from_secs(2);

/// What to do on a page.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Click (twice for a double click) in the middle of the thing.
    Click {
        reference: String,
        double: bool,
        button: Button,
    },
    /// Drag from one element to another with smooth mouse movement (supports
    /// both pointer drags like sliders/sortables and HTML5 drag-and-drop).
    Drag {
        from: String,
        to: String,
    },
    /// Type into a field: what it holds is replaced, unless `append`; with
    /// `submit`, Enter is pressed after.
    Type {
        reference: String,
        text: String,
        append: bool,
        submit: bool,
    },
    /// Press a key or a chord (`Enter`, `Control+A`, `Shift+Tab`) on the
    /// thing, or on what has the focus when there is no reference.
    Press {
        keys: String,
        reference: Option<String>,
    },
    /// Choose options of a list by their visible text or their value (one
    /// for a list that takes one).
    Choose {
        reference: String,
        choices: Vec<String>,
    },
    /// Check (`true`) or uncheck a checkbox, a switch, or a radio button.
    Check {
        reference: String,
        checked: bool,
    },
    /// Move the mouse over the thing.
    Hover {
        reference: String,
    },
    Scroll(Scroll),
    /// Answer the page's dialog: `accept` (OK) or not (Cancel), with the
    /// text to give a prompt.
    Dialog {
        accept: bool,
        text: Option<String>,
    },
}

/// How to scroll.
#[derive(Debug, Clone, PartialEq)]
pub enum Scroll {
    /// Until the thing is in view.
    IntoView(String),
    /// By so many pixels (positive `dy` is down), the page or a part that
    /// scrolls of its own (`within`).
    By {
        within: Option<String>,
        dx: f64,
        dy: f64,
    },
    Top {
        within: Option<String>,
    },
    Bottom {
        within: Option<String>,
    },
}

/// Where the tab went because of an action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Went {
    pub url: String,
    pub load: Navigated,
}

/// What an action did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Acted {
    /// The tab went to another page (or to a part of the same one).
    pub navigated: Option<Went>,
    /// Tabs the page opened.
    pub opened: Vec<TabId>,
    /// A dialog the page opened (it waits for an answer).
    pub dialog: Option<Dialog>,
    /// Addresses the gate stopped the tab going to, with their sites.
    pub stopped: Vec<(String, String)>,
    /// Everything, in sentences.
    pub sentence: String,
}

/// What Octet's helper found of a thing to act on.
#[derive(Debug, Default)]
struct Looked {
    gone: bool,
    shown: bool,
    disabled: bool,
    read_only: bool,
    editable: bool,
    tag: String,
    input_type: String,
    checked: Option<bool>,
    /// A label of a hidden input that is shown, to click instead.
    label_instead: bool,
}

const LOOK: &str = r#"function () {
  if (!this.isConnected) return { gone: true };
  const element = this.nodeType === 1 ? this : this.parentElement;
  if (!element) return { gone: true };
  const shownOf = (el) => {
    const box = el.getBoundingClientRect();
    const visible = el.checkVisibility ? el.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true }) : true;
    return visible && box.width > 0 && box.height > 0;
  };
  let shown = shownOf(element);
  let labelInstead = false;
  if (!shown && element.labels && element.labels.length) {
    labelInstead = Array.from(element.labels).some(shownOf);
  }
  const disabled = (element.matches && element.matches(':disabled')) || !!element.closest('[aria-disabled="true"]') || !!element.closest('fieldset:disabled');
  const tag = element.localName;
  const type = tag === 'input' ? String(element.type || 'text').toLowerCase() : '';
  const textual = tag === 'textarea' || (tag === 'input' && !['checkbox','radio','button','submit','reset','image','file','range','color','hidden'].includes(type));
  const editable = textual || element.isContentEditable;
  const readOnly = textual && element.readOnly;
  let checked = null;
  if (tag === 'input' && (type === 'checkbox' || type === 'radio')) checked = element.checked;
  else if (element.hasAttribute('aria-checked')) checked = element.getAttribute('aria-checked') === 'true';
  else if (element.hasAttribute('aria-pressed')) checked = element.getAttribute('aria-pressed') === 'true';
  return { gone: false, shown, disabled, readOnly, editable, tag, type, checked, labelInstead };
}"#;

/// Whether `other` (what is at the point) is the thing or inside it; a
/// short description of it otherwise.
const COVERED: &str = r#"function (other) {
  if (!other) return null;
  let node = other;
  while (node) {
    if (node === this) return null;
    node = node.parentNode || node.host || null;
  }
  if (other.localName === 'label' && other.control === this) return null;
  if (this.labels && Array.from(this.labels).some((label) => label === other || label.contains(other))) return null;
  const element = other.nodeType === 1 ? other : other.parentElement;
  if (!element) return null;
  let text = element.localName;
  if (element.id) text += '#' + element.id;
  for (const name of Array.from(element.classList).slice(0, 3)) text += '.' + name;
  const words = (element.innerText || element.textContent || '').replace(/\s+/g, ' ').trim();
  if (words) text += ' ("' + (words.length > 40 ? words.slice(0, 40) + '…' : words) + '")';
  return text;
}"#;

const CHOOSE: &str = r#"function (wanted) {
  if (this.localName !== 'select') return { notSelect: true };
  if (this.disabled) return { disabled: true };
  const norm = (text) => String(text).replace(/\s+/g, ' ').trim();
  const options = Array.from(this.options);
  const picked = [];
  for (const want of wanted) {
    const option = options.find((o) => norm(o.label || o.text) === norm(want))
      || options.find((o) => o.value === want)
      || options.find((o) => norm(o.label || o.text).toLowerCase() === norm(want).toLowerCase());
    if (!option) return { missing: want, have: options.map((o) => norm(o.label || o.text)).slice(0, 30) };
    if (option.disabled) return { disabledOption: norm(option.label || option.text) };
    picked.push(option);
  }
  if (!this.multiple && picked.length > 1) return { single: true };
  for (const option of options) option.selected = this.multiple ? picked.includes(option) : option === picked[0];
  this.dispatchEvent(new Event('input', { bubbles: true, composed: true }));
  this.dispatchEvent(new Event('change', { bubbles: true }));
  return { chosen: picked.map((o) => norm(o.label || o.text)) };
}"#;

const SCROLL: &str = r#"function (how, dx, dy) {
  const page = this === undefined || this === null || this === globalThis || this.nodeType === 9;
  const target = page ? (document.scrollingElement || document.documentElement) : this;
  if (how === 'by') target.scrollBy({ left: dx, top: dy, behavior: 'instant' });
  else if (how === 'top') target.scrollTo({ left: target.scrollLeft, top: 0, behavior: 'instant' });
  else target.scrollTo({ left: target.scrollLeft, top: target.scrollHeight, behavior: 'instant' });
  const most = Math.max(0, target.scrollHeight - target.clientHeight);
  return { x: Math.round(target.scrollLeft), y: Math.round(target.scrollTop), most: Math.round(most), scrolls: target.scrollHeight > target.clientHeight || target.scrollWidth > target.clientWidth };
}"#;

impl Tab {
    /// Do `action` on the page, then wait until the page has answered it:
    /// up to `limit` for a page it starts loading, and a short while (see
    /// [`ACT_QUIET`], [`ACT_REQUESTS_MOST`]) otherwise, so that the next
    /// snapshot shows what it did. Ends at once when a dialog opens.
    ///
    /// While the page shows a dialog, only [`Action::Dialog`] is done; the
    /// others are refused with a sentence that quotes the dialog.
    pub async fn act(&self, action: &Action, limit: Duration) -> Result<Acted> {
        if let Some(dialog) = self.dialog() {
            if !matches!(action, Action::Dialog { .. }) {
                return Err(Error::Refused(dialog.blocks()));
            }
        }
        let mut events = self.events();
        let mut told = self.shared.tab_events();
        let began = Instant::now();
        let mut said = Vec::new();
        let outcome = match action {
            Action::Click { reference, double, button } => {
                self.click(reference, *double, *button, &mut said).await
            }
            Action::Drag { from, to } => self.drag(from, to, &mut said).await,
            Action::Type { reference, text, append, submit } => {
                self.type_in(reference, text, *append, *submit, &mut said).await
            }
            Action::Press { keys, reference } => self.press(keys, reference.as_deref(), &mut said).await,
            Action::Choose { reference, choices } => self.choose(reference, choices, &mut said).await,
            Action::Check { reference, checked } => self.check(reference, *checked, &mut said).await,
            Action::Hover { reference } => self.hover(reference, &mut said).await,
            Action::Scroll(scroll) => self.scroll(scroll, &mut said).await,
            Action::Dialog { accept, text } => self.answer_dialog(*accept, text.as_deref(), &mut said).await,
        };
        let dialog = outcome?;
        let mut acted = Acted {
            navigated: None,
            opened: Vec::new(),
            dialog,
            stopped: Vec::new(),
            sentence: String::new(),
        };
        self.aftermath(&mut events, &mut told, began, limit, &mut acted).await;
        if let Some(went) = &acted.navigated {
            said.push(match &went.load {
                Navigated::Loaded => format!("The tab went to {} and it loaded.", one_line(&went.url, 300)),
                Navigated::TimedOut => format!(
                    "The tab went to {}; it was still loading after {:.1} seconds.",
                    one_line(&went.url, 300),
                    limit.as_secs_f64()
                ),
                Navigated::Failed(why) => {
                    format!(
                        "The tab went to {}, which could not be loaded ({why}).",
                        one_line(&went.url, 300)
                    )
                }
                Navigated::Stopped => {
                    format!("The tab went to {}; its loading was stopped.", one_line(&went.url, 300))
                }
            });
        }
        for (url, site) in &acted.stopped {
            said.push(format!(
                "Octet stopped the tab going to {}: the site {site} is not allowed yet.",
                one_line(url, 300)
            ));
        }
        for opened in &acted.opened {
            let url = self
                .shared
                .state
                .lock()
                .unwrap()
                .tabs
                .get(&opened.0)
                .and_then(|tab| tab.info_url())
                .unwrap_or_default();
            said.push(format!(
                "The page opened a new tab ({}){}.",
                opened.0,
                if url.is_empty() { String::new() } else { format!(" at {}", one_line(&url, 300)) }
            ));
        }
        if let Some(dialog) = &acted.dialog {
            said.push(dialog.blocks());
        }
        acted.sentence = said.join(" ");
        Ok(acted)
    }

    /// The node behind a reference of this tab's document.
    fn node_of(&self, reference: &str) -> Result<(u64, Reference)> {
        let number = self.own_reference(reference)?;
        let state = self.shared.state.lock().unwrap();
        let found = state.tabs.get(&self.id().0).and_then(|tab| tab.page.by_number.get(&number)).cloned();
        found.map(|found| (number, found)).ok_or_else(|| Error::Refused(GONE.into()))
    }

    async fn look(&self, node: &Reference) -> Result<Looked> {
        let value = self.on_node(node.backend, &node.frame, LOOK, vec![]).await?;
        Ok(Looked {
            gone: value["gone"].as_bool().unwrap_or(true),
            shown: value["shown"].as_bool().unwrap_or(false),
            disabled: value["disabled"].as_bool().unwrap_or(false),
            read_only: value["readOnly"].as_bool().unwrap_or(false),
            editable: value["editable"].as_bool().unwrap_or(false),
            tag: value["tag"].as_str().unwrap_or_default().to_string(),
            input_type: value["type"].as_str().unwrap_or_default().to_string(),
            checked: value["checked"].as_bool(),
            label_instead: value["labelInstead"].as_bool().unwrap_or(false),
        })
    }

    /// Scroll the thing into view and find the point to act at, or why not.
    async fn ready(&self, number: u64, node: &Reference, looked: &Looked) -> Result<(f64, f64)> {
        let name = format!("{} [e{number}]", node.label);
        if looked.gone {
            return Err(Error::Refused(GONE.into()));
        }
        if looked.disabled {
            return Err(Error::Refused(format!("{name} is disabled, so it cannot be acted on.")));
        }
        // A hidden checkbox or radio button whose label is shown: its label
        // is clicked instead (as a person would).
        let mut backend = node.backend;
        if !looked.shown && looked.label_instead {
            if let Some(found) = self.label_node(node).await? {
                backend = found;
            }
        } else if !looked.shown {
            return Err(Error::Refused(format!(
                "{name} is not shown on the page, so it cannot be acted on."
            )));
        }
        let _ = self
            .page_call("DOM.scrollIntoViewIfNeeded", json!({ "backendNodeId": backend }), PAGE_ANSWER)
            .await;
        let Some((x, y)) = self.viewport_center(backend).await? else {
            return Err(Error::Refused(format!(
                "{name} is not shown on the page, so it cannot be acted on."
            )));
        };
        // What is at that point must be the thing (or inside it).
        let hit = self
            .page_call(
                "DOM.getNodeForLocation",
                json!({ "x": x.round() as i64, "y": y.round() as i64, "includeUserAgentShadowDOM": false, "ignorePointerEventsNone": true }),
                PAGE_ANSWER,
            )
            .await;
        if let Ok(hit) = hit {
            if let Some(other) = hit["backendNodeId"].as_i64().filter(|other| *other != backend) {
                if let Some(covering) = self.covered_by(node, backend, other).await? {
                    return Err(Error::Refused(format!(
                        "{name} is covered by {covering}, so a click would land on that instead."
                    )));
                }
            }
        }
        Ok((x, y))
    }

    /// The centre of `backend`'s first visible quad inside the current CSS
    /// viewport, without scrolling.
    async fn viewport_center(&self, backend: i64) -> Result<Option<(f64, f64)>> {
        let quads =
            self.page_call("DOM.getContentQuads", json!({ "backendNodeId": backend }), PAGE_ANSWER).await;
        let quads = match quads {
            Ok(answer) => answer["quads"].as_array().cloned().unwrap_or_default(),
            Err(Error::Browser(_)) => Vec::new(),
            Err(err) => return Err(err),
        };
        let metrics = self.page_call("Page.getLayoutMetrics", json!({}), PAGE_ANSWER).await?;
        let width = metrics["cssLayoutViewport"]["clientWidth"].as_f64().unwrap_or(1280.0);
        let height = metrics["cssLayoutViewport"]["clientHeight"].as_f64().unwrap_or(800.0);
        Ok(quads.iter().find_map(|quad| {
            let points: Vec<f64> = quad.as_array()?.iter().filter_map(Value::as_f64).collect();
            if points.len() != 8 {
                return None;
            }
            let xs = [points[0], points[2], points[4], points[6]];
            let ys = [points[1], points[3], points[5], points[7]];
            let left = xs.iter().cloned().fold(f64::MAX, f64::min).max(0.0);
            let right = xs.iter().cloned().fold(f64::MIN, f64::max).min(width);
            let top = ys.iter().cloned().fold(f64::MAX, f64::min).max(0.0);
            let bottom = ys.iter().cloned().fold(f64::MIN, f64::max).min(height);
            (right - left >= 1.0 && bottom - top >= 1.0)
                .then_some(((left + right) / 2.0, (top + bottom) / 2.0))
        }))
    }

    /// A label of the thing that is shown, to click instead of it.
    async fn label_node(&self, node: &Reference) -> Result<Option<i64>> {
        let context = self.world(&node.frame).await?;
        let _release = Undo::release_group(self, "octet-act");
        let resolved = self
            .page_call(
                "DOM.resolveNode",
                json!({ "backendNodeId": node.backend, "executionContextId": context, "objectGroup": "octet-act" }),
                PAGE_ANSWER,
            )
            .await?;
        let mut backend = None;
        if let Some(object) = resolved["object"]["objectId"].as_str() {
            // The label as an object of Octet's world (nothing is written
            // into the page to find it).
            let label = self
                .page_call(
                    "Runtime.callFunctionOn",
                    json!({
                        "functionDeclaration": "function () { return Array.from(this.labels || []).find((label) => label.getBoundingClientRect().width > 0) || null; }",
                        "objectId": object,
                        "objectGroup": "octet-act",
                    }),
                    PAGE_ANSWER,
                )
                .await?;
            if let Some(label) = label["result"]["objectId"].as_str() {
                if let Ok(described) =
                    self.page_call("DOM.describeNode", json!({ "objectId": label }), PAGE_ANSWER).await
                {
                    backend = described["node"]["backendNodeId"].as_i64();
                }
            }
        }
        Ok(backend)
    }

    /// What covers the thing at its point, if anything does.
    async fn covered_by(&self, node: &Reference, backend: i64, other: i64) -> Result<Option<String>> {
        let context = self.world(&node.frame).await?;
        let _release = Undo::release_group(self, "octet-act");
        let resolve = |backend: i64| {
            self.page_call(
                "DOM.resolveNode",
                json!({ "backendNodeId": backend, "executionContextId": context, "objectGroup": "octet-act" }),
                PAGE_ANSWER,
            )
        };
        let this = resolve(backend)
            .await
            .ok()
            .and_then(|answer| answer["object"]["objectId"].as_str().map(str::to_string));
        let that = resolve(other)
            .await
            .ok()
            .and_then(|answer| answer["object"]["objectId"].as_str().map(str::to_string));
        let result = match (this, that) {
            (Some(this), Some(that)) => {
                let answer = self
                    .page_call(
                        "Runtime.callFunctionOn",
                        json!({
                            "functionDeclaration": COVERED,
                            "objectId": this,
                            "arguments": [{ "objectId": that }],
                            "returnByValue": true,
                        }),
                        PAGE_ANSWER,
                    )
                    .await?;
                answer["result"]["value"].as_str().map(str::to_string)
            }
            // What is there is in another frame: that frame covers it.
            (Some(_), None) => Some("a frame".to_string()),
            _ => None,
        };
        Ok(result)
    }

    /// Send input, unless a dialog opens meanwhile (then `Some(dialog)`).
    async fn input(&self, method: &str, params: Value) -> Result<Option<Dialog>> {
        match self.page_call_or_dialog(method, params, PAGE_ANSWER).await? {
            Ok(_) => Ok(None),
            Err(dialog) => Ok(Some(dialog)),
        }
    }

    async fn mouse_at(&self, x: f64, y: f64, clicks: u32, button: Button) -> Result<Option<Dialog>> {
        let button = match button {
            Button::None => Button::Left,
            other => other,
        };
        if let Some(dialog) =
            self.input("Input.dispatchMouseEvent", Mouse::new(MouseAction::Move, x, y).params()).await?
        {
            return Ok(Some(dialog));
        }
        for click in 1..=clicks {
            let mut press = Mouse::new(MouseAction::Press, x, y);
            press.button = button;
            press.clicks = click;
            let mut release = Mouse::new(MouseAction::Release, x, y);
            release.button = button;
            release.clicks = click;
            // The button goes up however this ends (see `Undo`).
            let mut up = Undo::new(self);
            up.push("Input.dispatchMouseEvent", release.params());
            if let Some(dialog) = self.input("Input.dispatchMouseEvent", press.params()).await? {
                return Ok(Some(dialog));
            }
            let (method, params) = up.take().expect("the release");
            if let Some(dialog) = self.input(method, params).await? {
                return Ok(Some(dialog));
            }
        }
        Ok(None)
    }

    async fn key_press(&self, key: &str, modifiers: Modifiers, commands: &[&str]) -> Result<Option<Dialog>> {
        let down = Key { key: key.to_string(), down: true, modifiers };
        let Some(mut params) = down.params() else {
            return Err(Error::Refused(format!("\"{key}\" is not a key Octet knows.")));
        };
        if !commands.is_empty() {
            params["commands"] = json!(commands);
        }
        // The key goes up however this ends (see `Undo`).
        let mut up = Undo::new(self);
        up.push(
            "Input.dispatchKeyEvent",
            Key { key: key.to_string(), down: false, modifiers }.params().expect("a key"),
        );
        if let Some(dialog) = self.input("Input.dispatchKeyEvent", params).await? {
            return Ok(Some(dialog));
        }
        let (method, params) = up.take().expect("the key going up");
        self.input(method, params).await
    }

    async fn click(
        &self,
        reference: &str,
        double: bool,
        button: Button,
        said: &mut Vec<String>,
    ) -> Result<Option<Dialog>> {
        let (number, node) = self.node_of(reference)?;
        let looked = self.look(&node).await?;
        let (x, y) = self.ready(number, &node, &looked).await?;
        let verb = match (button, double) {
            (Button::Right, true) => "Double right-clicked",
            (Button::Right, false) => "Right-clicked",
            (Button::Middle, true) => "Double middle-clicked",
            (Button::Middle, false) => "Middle-clicked",
            (_, true) => "Double-clicked",
            (_, false) => "Clicked",
        };
        said.push(format!("{verb} {} [e{number}].", node.label));
        self.mouse_at(x, y, if double { 2 } else { 1 }, button).await
    }

    async fn drag(&self, from: &str, to: &str, said: &mut Vec<String>) -> Result<Option<Dialog>> {
        let (from_num, from_node) = self.node_of(from)?;
        let (to_num, to_node) = self.node_of(to)?;
        let from_looked = self.look(&from_node).await?;
        let to_looked = self.look(&to_node).await?;
        // Verify the target is valid first, then bring the source into view so
        // the pointer starts directly on the source.
        let _ = self.ready(to_num, &to_node, &to_looked).await?;
        let (x0, y0) = self.ready(from_num, &from_node, &from_looked).await?;
        let to_backend = if !to_looked.shown && to_looked.label_instead {
            self.label_node(&to_node).await?.unwrap_or(to_node.backend)
        } else {
            to_node.backend
        };
        let initial_to = self.viewport_center(to_backend).await?;

        said.push(format!("Dragged {} [e{from_num}] to {} [e{to_num}].", from_node.label, to_node.label));

        // 1. Move to the source and let hover state settle.
        if let Some(dialog) =
            self.input("Input.dispatchMouseEvent", Mouse::new(MouseAction::Move, x0, y0).params()).await?
        {
            return Ok(Some(dialog));
        }
        tokio::time::sleep(Duration::from_millis(20)).await;

        // 2. Press left mouse button; Undo ensures release on dialog/error/drop.
        let press = Mouse::new(MouseAction::Press, x0, y0);
        let (tx_hint, ty_hint) = initial_to.unwrap_or((x0, y0));
        let mut up = Undo::new(self);
        up.push("Input.dispatchMouseEvent", Mouse::new(MouseAction::Release, tx_hint, ty_hint).params());
        if let Some(dialog) = self.input("Input.dispatchMouseEvent", press.params()).await? {
            return Ok(Some(dialog));
        }
        tokio::time::sleep(Duration::from_millis(35)).await;

        // 3. If the target fell outside the viewport when scrolling the source
        //    into view, scroll the target in now while holding the button.
        let (x1, y1) = match initial_to {
            Some(point) => point,
            None => self.ready(to_num, &to_node, &to_looked).await?,
        };
        let _ = up.take();
        up.push("Input.dispatchMouseEvent", Mouse::new(MouseAction::Release, x1, y1).params());

        // 4. Cross the browser's drag-start threshold (~8 px) with buttons=1,
        //    then interpolate smoothly across the viewport.
        let move_held = |x: f64, y: f64| {
            let mut m = Mouse::new(MouseAction::Move, x, y);
            m.button = Button::Left;
            m.params()
        };
        let dx = x1 - x0;
        let dy = y1 - y0;
        let dist = dx.hypot(dy);
        if dist > 8.0 {
            let nx = x0 + dx * (8.0 / dist);
            let ny = y0 + dy * (8.0 / dist);
            if let Some(dialog) = self.input("Input.dispatchMouseEvent", move_held(nx, ny)).await? {
                return Ok(Some(dialog));
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let steps = ((dist / 25.0).ceil() as u32).clamp(6, 18);
        for i in 1..=steps {
            let t = f64::from(i) / f64::from(steps);
            let x = x0 + dx * t;
            let y = y0 + dy * t;
            if let Some(dialog) = self.input("Input.dispatchMouseEvent", move_held(x, y)).await? {
                return Ok(Some(dialog));
            }
            tokio::time::sleep(Duration::from_millis(16)).await;
        }
        // 5. Dwell briefly over the target so dragover/hover handlers settle.
        tokio::time::sleep(Duration::from_millis(50)).await;

        let (method, params) = up.take().expect("the release");
        self.input(method, params).await
    }

    async fn type_in(
        &self,
        reference: &str,
        text: &str,
        append: bool,
        submit: bool,
        said: &mut Vec<String>,
    ) -> Result<Option<Dialog>> {
        let (number, node) = self.node_of(reference)?;
        let looked = self.look(&node).await?;
        let name = format!("{} [e{number}]", node.label);
        if !looked.gone && !looked.editable {
            return Err(Error::Refused(format!("{name} does not take text.")));
        }
        if looked.read_only {
            return Err(Error::Refused(format!("{name} is read only.")));
        }
        let (x, y) = self.ready(number, &node, &looked).await?;
        if let Some(dialog) = self.mouse_at(x, y, 1, Button::Left).await? {
            return Ok(Some(dialog));
        }
        // The click may have been taken by the page; the field has the focus
        // either way.
        let _ = self.page_call("DOM.focus", json!({ "backendNodeId": node.backend }), PAGE_ANSWER).await;
        let ctrl = Modifiers { ctrl: true, ..Modifiers::default() };
        let step = if append {
            self.key_press("End", ctrl, &["moveToEndOfDocument"]).await?
        } else {
            self.key_press("a", ctrl, &["selectAll"]).await?
        };
        if let Some(dialog) = step {
            return Ok(Some(dialog));
        }
        if text.is_empty() {
            if !append {
                if let Some(dialog) = self.key_press("Delete", Modifiers::default(), &[]).await? {
                    return Ok(Some(dialog));
                }
            }
        } else if let Some(dialog) = self.input("Input.insertText", json!({ "text": text })).await? {
            return Ok(Some(dialog));
        }
        let password = node.label.starts_with("password field");
        let shown = if password { "the text".to_string() } else { format!("\"{}\"", one_line(text, 100)) };
        said.push(if append {
            format!("Typed {shown} at the end of {name}.")
        } else if text.is_empty() {
            format!("Emptied {name}.")
        } else {
            format!("Typed {shown} into {name}.")
        });
        if submit {
            said.push("Pressed Enter.".into());
            return self.key_press("Enter", Modifiers::default(), &[]).await;
        }
        Ok(None)
    }

    async fn press(
        &self,
        keys: &str,
        reference: Option<&str>,
        said: &mut Vec<String>,
    ) -> Result<Option<Dialog>> {
        let (modifiers, key) = chord(keys)?;
        if let Some(reference) = reference {
            let (number, node) = self.node_of(reference)?;
            let looked = self.look(&node).await?;
            if looked.gone {
                return Err(Error::Refused(GONE.into()));
            }
            if looked.disabled {
                return Err(Error::Refused(format!(
                    "{} [e{number}] is disabled, so it cannot be acted on.",
                    node.label
                )));
            }
            let focused =
                self.page_call("DOM.focus", json!({ "backendNodeId": node.backend }), PAGE_ANSWER).await;
            if let Err(Error::Browser(_)) = focused {
                return Err(Error::Refused(format!("{} [e{number}] cannot take the focus.", node.label)));
            }
            focused?;
            said.push(format!("Pressed {keys} on {} [e{number}].", node.label));
        } else {
            said.push(format!("Pressed {keys}."));
        }
        // Modifiers go down first and up last, as on a keyboard.
        let held: Vec<(&str, Modifiers)> = [
            ("Control", modifiers.ctrl),
            ("Alt", modifiers.alt),
            ("Meta", modifiers.meta),
            ("Shift", modifiers.shift),
        ]
        .into_iter()
        .filter(|(_, down)| *down)
        .scan(Modifiers::default(), |sofar, (name, _)| {
            match name {
                "Control" => sofar.ctrl = true,
                "Alt" => sofar.alt = true,
                "Meta" => sofar.meta = true,
                _ => sofar.shift = true,
            }
            Some((name, *sofar))
        })
        .collect();
        // Each goes up again however this ends (see `Undo`): an error, a
        // dialog, or the caller giving up half way.
        let mut up = Undo::new(self);
        for (name, sofar) in &held {
            let mut after = *sofar;
            match *name {
                "Control" => after.ctrl = false,
                "Alt" => after.alt = false,
                "Meta" => after.meta = false,
                _ => after.shift = false,
            }
            up.push(
                "Input.dispatchKeyEvent",
                Key { key: name.to_string(), down: false, modifiers: after }.params().expect("a key"),
            );
            let params =
                Key { key: name.to_string(), down: true, modifiers: *sofar }.params().expect("a key");
            if let Some(dialog) = self.input("Input.dispatchKeyEvent", params).await? {
                return Ok(Some(dialog));
            }
        }
        let commands: &[&str] =
            if modifiers.ctrl && !modifiers.alt && !modifiers.shift && key.eq_ignore_ascii_case("a") {
                &["selectAll"]
            } else {
                &[]
            };
        let dialog = self.key_press(&key, modifiers, commands).await?;
        if dialog.is_some() {
            // The page waits for its dialog; the keys go up later (sent
            // when `up` is dropped).
            return Ok(dialog);
        }
        while let Some((method, params)) = up.take() {
            if let Some(dialog) = self.input(method, params).await? {
                return Ok(Some(dialog));
            }
        }
        Ok(dialog)
    }

    async fn choose(
        &self,
        reference: &str,
        choices: &[String],
        said: &mut Vec<String>,
    ) -> Result<Option<Dialog>> {
        if choices.is_empty() {
            return Err(Error::Refused("Say which option to choose.".into()));
        }
        let (number, node) = self.node_of(reference)?;
        let looked = self.look(&node).await?;
        let name = format!("{} [e{number}]", node.label);
        if looked.gone {
            return Err(Error::Refused(GONE.into()));
        }
        if looked.disabled {
            return Err(Error::Refused(format!("{name} is disabled, so it cannot be acted on.")));
        }
        if looked.tag == "select" {
            let _ = self
                .page_call(
                    "DOM.scrollIntoViewIfNeeded",
                    json!({ "backendNodeId": node.backend }),
                    PAGE_ANSWER,
                )
                .await;
            let _ = self.page_call("DOM.focus", json!({ "backendNodeId": node.backend }), PAGE_ANSWER).await;
            let answer = self.on_node(node.backend, &node.frame, CHOOSE, vec![json!(choices)]).await?;
            if let Some(missing) = answer["missing"].as_str() {
                let have: Vec<String> = answer["have"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(|option| format!("\"{option}\""))
                    .collect();
                return Err(Error::Refused(format!(
                    "{name} has no option \"{}\"; it has {}.",
                    one_line(missing, 100),
                    if have.is_empty() { "none".to_string() } else { have.join(", ") }
                )));
            }
            if let Some(option) = answer["disabledOption"].as_str() {
                return Err(Error::Refused(format!("The option \"{option}\" of {name} is disabled.")));
            }
            if answer["single"] == true {
                return Err(Error::Refused(format!("{name} takes one option only.")));
            }
            if answer["disabled"] == true {
                return Err(Error::Refused(format!("{name} is disabled, so it cannot be acted on.")));
            }
            let chosen: Vec<String> = answer["chosen"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|option| format!("\"{option}\""))
                .collect();
            said.push(format!("Chose {} in {name}.", chosen.join(", ")));
            return Ok(None);
        }
        // A list of the page's own: open it, then click each option.
        let (x, y) = self.ready(number, &node, &looked).await?;
        if !node.label.starts_with("list box") {
            if let Some(dialog) = self.mouse_at(x, y, 1, Button::Left).await? {
                return Ok(Some(dialog));
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        let document = self.page_call("DOM.getDocument", json!({ "depth": 0 }), PAGE_ANSWER).await?;
        let root = document["root"]["backendNodeId"].as_i64().unwrap_or_default();
        for choice in choices {
            let found = self
                .page_call(
                    "Accessibility.queryAXTree",
                    json!({ "backendNodeId": root, "accessibleName": choice, "role": "option" }),
                    PAGE_ANSWER,
                )
                .await?;
            let option = found["nodes"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|option| !option["ignored"].as_bool().unwrap_or(false))
                .and_then(|option| option["backendDOMNodeId"].as_i64());
            let Some(option) = option else {
                return Err(Error::Refused(format!("{name} shows no option \"{}\".", one_line(choice, 100))));
            };
            let option_node = Reference {
                backend: option,
                frame: node.frame.clone(),
                label: format!("option \"{}\"", one_line(choice, 80)),
            };
            let looked = self.look(&option_node).await?;
            let (x, y) = self.ready(number, &option_node, &looked).await?;
            if let Some(dialog) = self.mouse_at(x, y, 1, Button::Left).await? {
                return Ok(Some(dialog));
            }
        }
        said.push(format!(
            "Chose {} in {name}.",
            choices
                .iter()
                .map(|choice| format!("\"{}\"", one_line(choice, 100)))
                .collect::<Vec<_>>()
                .join(", ")
        ));
        Ok(None)
    }

    async fn check(&self, reference: &str, checked: bool, said: &mut Vec<String>) -> Result<Option<Dialog>> {
        let (number, node) = self.node_of(reference)?;
        let looked = self.look(&node).await?;
        let name = format!("{} [e{number}]", node.label);
        if looked.gone {
            return Err(Error::Refused(GONE.into()));
        }
        let Some(now) = looked.checked else {
            return Err(Error::Refused(format!("{name} is not something that is checked or unchecked.")));
        };
        let word = if checked { "checked" } else { "not checked" };
        if now == checked {
            said.push(format!("{name} was {word} already; nothing was done."));
            return Ok(None);
        }
        if !checked && (looked.input_type == "radio" || node.label.starts_with("radio")) {
            return Err(Error::Refused(format!(
                "{name} is a radio button: it is unchecked by choosing another one of its group."
            )));
        }
        let (x, y) = self.ready(number, &node, &looked).await?;
        if let Some(dialog) = self.mouse_at(x, y, 1, Button::Left).await? {
            return Ok(Some(dialog));
        }
        let after = self.look(&node).await.ok().and_then(|looked| looked.checked);
        said.push(match after {
            Some(after) if after == checked => format!("{name} is {word} now."),
            Some(_) => format!(
                "Clicked {name}, but it is still {}.",
                if checked { "not checked" } else { "checked" }
            ),
            None => format!("Clicked {name}."),
        });
        Ok(None)
    }

    async fn hover(&self, reference: &str, said: &mut Vec<String>) -> Result<Option<Dialog>> {
        let (number, node) = self.node_of(reference)?;
        let looked = self.look(&node).await?;
        let (x, y) = self.ready(number, &node, &looked).await?;
        said.push(format!("The mouse is over {} [e{number}].", node.label));
        self.input("Input.dispatchMouseEvent", Mouse::new(MouseAction::Move, x, y).params()).await
    }

    async fn scroll(&self, scroll: &Scroll, said: &mut Vec<String>) -> Result<Option<Dialog>> {
        let (within, how, dx, dy) = match scroll {
            Scroll::IntoView(reference) => {
                let (number, node) = self.node_of(reference)?;
                let looked = self.look(&node).await?;
                if looked.gone {
                    return Err(Error::Refused(GONE.into()));
                }
                if !looked.shown {
                    return Err(Error::Refused(format!(
                        "{} [e{number}] is not shown on the page, so it cannot be scrolled to.",
                        node.label
                    )));
                }
                self.page_call(
                    "DOM.scrollIntoViewIfNeeded",
                    json!({ "backendNodeId": node.backend }),
                    PAGE_ANSWER,
                )
                .await?;
                said.push(format!("Scrolled {} [e{number}] into view.", node.label));
                return Ok(None);
            }
            Scroll::By { within, dx, dy } => (within, "by", *dx, *dy),
            Scroll::Top { within } => (within, "top", 0.0, 0.0),
            Scroll::Bottom { within } => (within, "bottom", 0.0, 0.0),
        };
        let (answer, what) = match within {
            Some(reference) => {
                let (number, node) = self.node_of(reference)?;
                let answer = self
                    .on_node(node.backend, &node.frame, SCROLL, vec![json!(how), json!(dx), json!(dy)])
                    .await?;
                if answer["scrolls"] == false {
                    return Err(Error::Refused(format!("{} [e{number}] does not scroll.", node.label)));
                }
                (answer, format!("{} [e{number}]", node.label))
            }
            None => {
                let frame = self.id().0.clone();
                let answer = self
                    .in_world(
                        &frame,
                        &format!(
                            "function (how, dx, dy) {{ return ({SCROLL}).call(document, how, dx, dy); }}"
                        ),
                        vec![json!(how), json!(dx), json!(dy)],
                    )
                    .await?;
                (answer, "The page".to_string())
            }
        };
        let y = answer["y"].as_i64().unwrap_or(0);
        let most = answer["most"].as_i64().unwrap_or(0);
        let x = answer["x"].as_i64().unwrap_or(0);
        let what = if what == "The page" { what } else { format!("The part {what}") };
        if most == 0 && x > 0 {
            said.push(format!("{what} is scrolled {x} pixels to the right."));
        } else {
            let place = if most == 0 {
                "it does not scroll up or down".to_string()
            } else if y <= 0 {
                format!("at the top (of {most} pixels to scroll)")
            } else if y >= most {
                format!("at the bottom ({most} pixels down)")
            } else {
                format!("{y} of {most} pixels down")
            };
            let sideways = if x > 0 { format!(", {x} pixels to the right") } else { String::new() };
            said.push(format!("{what} is scrolled {place}{sideways}."));
        }
        Ok(None)
    }

    async fn answer_dialog(
        &self,
        accept: bool,
        text: Option<&str>,
        said: &mut Vec<String>,
    ) -> Result<Option<Dialog>> {
        let Some(dialog) = self.dialog() else {
            return Err(Error::Refused("The page shows no dialog.".into()));
        };
        let mut params = json!({ "accept": accept });
        if let Some(text) = text {
            params["promptText"] = json!(text);
        }
        self.call("Page.handleJavaScriptDialog", params).await?;
        // The page goes on once the browser has said the dialog closed.
        let mut told = self.shared.tab_events();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while self.dialog().is_some() {
            tokio::select! {
                Some(_) = told.recv() => {}
                _ = tokio::time::sleep(Duration::from_millis(50)) => {}
                _ = tokio::time::sleep_until(deadline) => break,
            }
        }
        let how = match (accept, dialog.kind) {
            (true, crate::page::DialogKind::Prompt) => match text {
                Some(text) => format!("answered it with \"{}\"", one_line(text, 100)),
                None => "accepted it".to_string(),
            },
            (true, _) => "accepted it".to_string(),
            (false, _) => "dismissed it".to_string(),
        };
        said.push(format!(
            "The {} dialog \"{}\": {how}.",
            dialog.kind.name(),
            one_line(&dialog.message, 100)
        ));
        Ok(None)
    }

    /// Wait until the page has answered an action (see [`Tab::act`]).
    async fn aftermath(
        &self,
        events: &mut mpsc::UnboundedReceiver<Event>,
        told: &mut mpsc::UnboundedReceiver<TabEvent>,
        began: Instant,
        limit: Duration,
        acted: &mut Acted,
    ) {
        if acted.dialog.is_some() {
            self.take_told(told, acted);
            return;
        }
        let main = self.id().0.clone();
        let hard_end = tokio::time::Instant::now() + limit;
        let mut quiet_until = tokio::time::Instant::now() + ACT_QUIET;
        let requests_end = tokio::time::Instant::from_std(began) + ACT_REQUESTS_MOST;
        let mut navigating: Option<String> = None;
        let mut failed: Option<String> = None;
        loop {
            let deadline = if navigating.is_some() { hard_end } else { quiet_until.min(hard_end) };
            tokio::select! {
                event = events.recv() => {
                    let Some(event) = event else { break };
                    let params = &event.params;
                    match event.method.as_str() {
                        "Page.frameRequestedNavigation" | "Page.frameStartedNavigating" if params["frameId"] == main.as_str() => {
                            let url = params["url"].as_str().unwrap_or_default().to_string();
                            if navigating.is_none() && crate::address::allowed(&url) {
                                navigating = Some(url);
                            }
                        }
                        "Page.frameNavigated" if params["frame"]["id"] == main.as_str() => {
                            let frame = &params["frame"];
                            let url = format!("{}{}", frame["url"].as_str().unwrap_or_default(), frame["urlFragment"].as_str().unwrap_or_default());
                            if let Some(unreachable) = frame["unreachableUrl"].as_str() {
                                acted.navigated = Some(Went { url: unreachable.to_string(), load: Navigated::Failed(failed.clone().unwrap_or_else(|| "the browser could not load it".into())) });
                                navigating = None;
                                quiet_until = tokio::time::Instant::now() + ACT_QUIET;
                            } else {
                                navigating = Some(url);
                                if params["type"] == "BackForwardCacheRestore" {
                                    acted.navigated = Some(Went { url: navigating.take().unwrap_or_default(), load: Navigated::Loaded });
                                    quiet_until = tokio::time::Instant::now() + ACT_QUIET;
                                }
                            }
                        }
                        "Network.loadingFailed" if params["type"] == "Document" => {
                            failed = params["errorText"].as_str().map(str::to_string);
                        }
                        "Page.lifecycleEvent" if params["name"] == "load" && params["frameId"] == main.as_str() => {
                            if let Some(url) = navigating.take() {
                                acted.navigated = Some(Went { url, load: Navigated::Loaded });
                                quiet_until = tokio::time::Instant::now() + ACT_QUIET;
                            }
                        }
                        "Page.navigatedWithinDocument" if params["frameId"] == main.as_str() => {
                            let url = params["url"].as_str().unwrap_or_default().to_string();
                            acted.navigated = Some(Went { url, load: Navigated::Loaded });
                            navigating = None;
                            quiet_until = tokio::time::Instant::now() + ACT_QUIET;
                        }
                        _ => {}
                    }
                }
                Some(event) = told.recv() => {
                    if self.take_one(event, acted) {
                        // A dialog: the page waits for its answer.
                        break;
                    }
                    if !acted.stopped.is_empty() {
                        navigating = None;
                    }
                }
                _ = tokio::time::sleep_until(deadline) => {
                    if let Some(url) = navigating.take() {
                        acted.navigated = Some(Went { url, load: Navigated::TimedOut });
                        break;
                    }
                    // Requests the action started are waited for a while.
                    let busy = self.with_page(|page| page.requests_since(began)).unwrap_or(0) > 0;
                    let now = tokio::time::Instant::now();
                    if busy && now < requests_end && now < hard_end {
                        quiet_until = (now + Duration::from_millis(50)).min(requests_end);
                        continue;
                    }
                    break;
                }
            }
        }
        self.take_told(told, acted);
    }

    fn take_told(&self, told: &mut mpsc::UnboundedReceiver<TabEvent>, acted: &mut Acted) {
        while let Ok(event) = told.try_recv() {
            self.take_one(event, acted);
        }
    }

    /// One tab event after an action; `true` for a dialog.
    fn take_one(&self, event: TabEvent, acted: &mut Acted) -> bool {
        match event {
            TabEvent::NotAllowed { tab, url, site } if tab == *self.id() => {
                if !acted.stopped.iter().any(|(known, _)| *known == url) {
                    acted.stopped.push((url, site));
                }
                false
            }
            TabEvent::Opened(info) if info.opener.as_ref() == Some(self.id()) => {
                if !acted.opened.contains(&info.id) {
                    acted.opened.push(info.id);
                }
                false
            }
            TabEvent::DialogOpened { tab, dialog } if tab == *self.id() => {
                acted.dialog = Some(dialog);
                true
            }
            _ => false,
        }
    }
}

/// A key or a chord (`Control+Shift+K`) as modifiers and a key.
pub(crate) fn chord(keys: &str) -> Result<(Modifiers, String)> {
    let parts: Vec<&str> = keys.split('+').map(str::trim).collect();
    // `+` itself, alone or as the last key (`Control++`).
    let (names, last) = if keys.trim() == "+" {
        (Vec::new(), "+".to_string())
    } else if keys.trim_end().ends_with("++") {
        (parts[..parts.len().saturating_sub(2)].to_vec(), "+".to_string())
    } else {
        let Some((last, names)) = parts.split_last() else {
            return Err(Error::Refused("Say which key to press.".into()));
        };
        (names.to_vec(), last.to_string())
    };
    let mut modifiers = Modifiers::default();
    let alone = names.is_empty();
    for name in names {
        match name.to_ascii_lowercase().as_str() {
            "control" | "ctrl" => modifiers.ctrl = true,
            "shift" => modifiers.shift = true,
            "alt" | "option" => modifiers.alt = true,
            "meta" | "cmd" | "command" | "win" | "super" => modifiers.meta = true,
            "" => return Err(Error::Refused(format!("\"{keys}\" is not a key or a chord (like Control+A)."))),
            other => {
                return Err(Error::Refused(format!(
                    "\"{other}\" is not a modifier key; a chord is modifiers (Control, Shift, Alt, Meta) and one key, like Control+A."
                )))
            }
        }
    }
    let key = match last.to_ascii_lowercase().as_str() {
        "" => return Err(Error::Refused("Say which key to press.".into())),
        "enter" | "return" => "Enter".to_string(),
        "esc" | "escape" => "Escape".to_string(),
        "space" | "spacebar" => " ".to_string(),
        "tab" => "Tab".to_string(),
        "backspace" => "Backspace".to_string(),
        "delete" | "del" => "Delete".to_string(),
        "up" | "arrowup" => "ArrowUp".to_string(),
        "down" | "arrowdown" => "ArrowDown".to_string(),
        "left" | "arrowleft" => "ArrowLeft".to_string(),
        "right" | "arrowright" => "ArrowRight".to_string(),
        "home" => "Home".to_string(),
        "end" => "End".to_string(),
        "pageup" | "pgup" => "PageUp".to_string(),
        "pagedown" | "pgdn" => "PageDown".to_string(),
        "insert" => "Insert".to_string(),
        _ if last.chars().count() == 1 => {
            let c = last.chars().next().expect("one character");
            if modifiers.shift && c.is_ascii_lowercase() {
                c.to_ascii_uppercase().to_string()
            } else if !modifiers.shift && c.is_ascii_uppercase() && !alone {
                c.to_ascii_lowercase().to_string()
            } else {
                c.to_string()
            }
        }
        _ => last,
    };
    if (Key { key: key.clone(), down: true, modifiers }).params().is_none() {
        return Err(Error::Refused(format!("\"{key}\" is not a key Octet knows.")));
    }
    Ok((modifiers, key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chords_are_read_as_a_keyboard_has_them() {
        let (modifiers, key) = chord("Control+A").unwrap();
        assert!(modifiers.ctrl && !modifiers.shift);
        assert_eq!(key, "a");
        let (modifiers, key) = chord("ctrl+shift+k").unwrap();
        assert!(modifiers.ctrl && modifiers.shift);
        assert_eq!(key, "K");
        assert_eq!(chord("Enter").unwrap().1, "Enter");
        assert_eq!(chord("return").unwrap().1, "Enter");
        assert_eq!(chord("A").unwrap().1, "A");
        assert_eq!(
            chord("Shift+Tab").unwrap(),
            (Modifiers { shift: true, ..Modifiers::default() }, "Tab".to_string())
        );
        assert_eq!(chord("Control++").unwrap().1, "+");
        assert!(chord("Hyper+A").unwrap_err().to_string().contains("not a modifier"));
        assert!(chord("Control+NoSuchKey").is_err());
        assert!(chord("").is_err());
    }
}
