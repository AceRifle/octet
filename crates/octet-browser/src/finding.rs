//! Finding text on a tab's page, as a browser's find bar does
//! ([`Tab::find_text`], [`Tab::find_end`]).
//!
//! It runs in Octet's isolated world of the page's main frame: the page's
//! own scripts see nothing of it but the selection (the match is selected,
//! which is how it is marked in the pictures) and the scrolling that brings
//! the match into view. What it keeps between two calls (the text, the
//! match marked, the element that had the keyboard) lives in that world,
//! with the document: a new document starts afresh.
//!
//! Matches are counted in the page's visible text (what `checkVisibility`
//! says is shown), upper and lower case alike, white space as one space, a
//! match within one block (never across two paragraphs). It does not find
//! text inside frames, inside shadow roots, in form fields' values (an
//! `<input>`'s or `<textarea>`'s text), in pictures or on a canvas. At most
//! [`FIND_MOST`] matches are counted.

use serde_json::json;

use crate::browser::Tab;
use crate::error::Result;

/// At most this many matches are counted (more are not marked either).
pub const FIND_MOST: u32 = 1000;

/// What finding found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextFound {
    /// How many matches the page has (at most [`FIND_MOST`]).
    pub matches: u32,
    /// Which is marked now, from 1; 0 when none is.
    pub current: u32,
}

/// The finding itself, in the page's isolated world.
const FIND: &str = r#"function (text, forward, fresh, most) {
  const state = globalThis.__octetFind || (globalThis.__octetFind = { text: '', range: null, focus: undefined });
  const selection = getSelection();
  const ours = () => {
    if (!state.range || !selection || selection.rangeCount !== 1) return false;
    const now = selection.getRangeAt(0);
    try {
      return now.compareBoundaryPoints(Range.START_TO_START, state.range) === 0
        && now.compareBoundaryPoints(Range.END_TO_END, state.range) === 0;
    } catch (_) { return false; }
  };
  const clear = () => {
    if (ours()) selection.removeAllRanges();
    state.text = '';
    state.range = null;
  };
  const lower = (value) => {
    let out = '';
    for (const c of value) { const l = c.toLowerCase(); out += l.length === c.length ? l : c; }
    return out;
  };
  const needle = lower(String(text).replace(/\s+/g, ' '));
  const root = document.body || document.documentElement;
  if (state.focus === undefined) {
    // What had the keyboard when finding began (given back at its end).
    const active = document.activeElement;
    state.focus = active && active !== document.body && active !== document.documentElement ? active : null;
  }
  if (!root || needle.trim() === '') { clear(); return [0, 0]; }

  // The visible text: each character with the text node and offset it is at.
  const blocks = new Map();
  const blockOf = (element) => {
    let at = element;
    while (at && at !== root) {
      let known = blocks.get(at);
      if (known === undefined) {
        const display = getComputedStyle(at).display;
        known = !(display.startsWith('inline') || display === 'contents' || display === 'ruby');
        blocks.set(at, known);
      }
      if (known) return at;
      at = at.parentElement;
    }
    return root;
  };
  const skip = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEMPLATE', 'TEXTAREA', 'SELECT', 'OPTION']);
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, {
    acceptNode(node) {
      const parent = node.parentElement;
      if (!parent || skip.has(parent.tagName.toUpperCase())) return NodeFilter.FILTER_REJECT;
      const shown = parent.checkVisibility
        ? parent.checkVisibility({ visibilityProperty: true, checkVisibilityCSS: true })
        : parent.getClientRects().length > 0;
      return shown ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_REJECT;
    },
  });
  const LONGEST = 4000000;
  let joined = '';
  const nodes = [];
  const offsets = [];
  let lastBlock = null;
  let space = true;
  for (let node = walker.nextNode(); node && joined.length < LONGEST; node = walker.nextNode()) {
    const block = blockOf(node.parentElement);
    if (lastBlock !== null && block !== lastBlock) {
      // Two blocks: no match goes across.
      joined += '\n'; nodes.push(null); offsets.push(0); space = true;
    }
    lastBlock = block;
    const data = node.data;
    for (let i = 0; i < data.length; i++) {
      const c = data[i];
      if (/\s/.test(c)) {
        if (space) continue;
        joined += ' '; space = true;
      } else {
        const l = c.toLowerCase();
        joined += l.length === 1 ? l : c; space = false;
      }
      nodes.push(node); offsets.push(i);
    }
  }

  // Every match, in the page's order.
  const found = [];
  for (let at = joined.indexOf(needle); at >= 0 && found.length < most; at = joined.indexOf(needle, at + needle.length)) {
    const end = at + needle.length - 1;
    if (!nodes[at] || !nodes[end]) continue;
    const range = document.createRange();
    range.setStart(nodes[at], offsets[at]);
    range.setEnd(nodes[end], offsets[end] + 1);
    found.push(range);
  }
  if (found.length === 0) { clear(); state.text = needle; return [0, 0]; }

  // Which one: the first of a new search; else the one after (or before)
  // the match marked last, going round.
  let index = 0;
  if (!fresh && state.text === needle && state.range) {
    try {
      const after = (range) => range.compareBoundaryPoints(Range.START_TO_START, state.range) > 0;
      const before = (range) => range.compareBoundaryPoints(Range.START_TO_START, state.range) < 0;
      if (forward) {
        index = found.findIndex(after);
        if (index < 0) index = 0;
      } else {
        index = -1;
        for (let i = found.length - 1; i >= 0; i--) { if (before(found[i])) { index = i; break; } }
        if (index < 0) index = found.length - 1;
      }
    } catch (_) { index = 0; }
  }
  const range = found[index];

  // Into view: the element first (in every box that scrolls), then the
  // match itself to the middle of the window when it is still not shown.
  const element = range.startContainer.parentElement;
  const shown = (rect) => rect.bottom > 0 && rect.top < innerHeight && rect.right > 0 && rect.left < innerWidth;
  if (element && !shown(range.getBoundingClientRect())) {
    element.scrollIntoView({ block: 'center', inline: 'nearest' });
    const rect = range.getBoundingClientRect();
    if (!shown(rect)) scrollBy(0, rect.top - innerHeight / 2);
  }
  selection.removeAllRanges();
  selection.addRange(range);
  state.text = needle;
  state.range = range.cloneRange();
  return [found.length, index + 1];
}"#;

/// Ending: the mark goes, and the element that had the keyboard before the
/// search has it again (when nothing else took it meanwhile).
const END: &str = r#"function () {
  const state = globalThis.__octetFind;
  if (!state) return true;
  const selection = getSelection();
  if (state.range && selection && selection.rangeCount === 1) {
    const now = selection.getRangeAt(0);
    try {
      if (now.compareBoundaryPoints(Range.START_TO_START, state.range) === 0
        && now.compareBoundaryPoints(Range.END_TO_END, state.range) === 0) selection.removeAllRanges();
    } catch (_) {}
  }
  const active = document.activeElement;
  const focus = state.focus;
  if (focus && focus.isConnected && (!active || active === document.body || active === document.documentElement)) {
    focus.focus({ preventScroll: true });
  }
  globalThis.__octetFind = undefined;
  return true;
}"#;

impl Tab {
    /// Find `text` on the page (see the module): `fresh`, a new search from
    /// the top; else the match after the one marked now (`forward`) or
    /// before it, going round. The match found is selected and scrolled
    /// into view. An empty text finds nothing and clears the mark.
    /// Refused while the page shows a dialog.
    pub async fn find_text(&self, text: &str, forward: bool, fresh: bool) -> Result<TextFound> {
        let frame = self.id().0.clone();
        let found = self
            .in_world(&frame, FIND, vec![json!(text), json!(forward), json!(fresh), json!(FIND_MOST)])
            .await?;
        let number = |at: usize| found[at].as_u64().unwrap_or(0).min(u32::MAX as u64) as u32;
        Ok(TextFound { matches: number(0), current: number(1) })
    }

    /// End finding: the mark goes (when it is still what is selected), and
    /// a field that had the keyboard before the search has it again.
    pub async fn find_end(&self) -> Result<()> {
        let frame = self.id().0.clone();
        self.in_world(&frame, END, vec![]).await.map(|_| ())
    }
}
