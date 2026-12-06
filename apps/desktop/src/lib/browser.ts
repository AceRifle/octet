// What the browser pane needs that has nothing to do with the screen: where
// the picture goes and how a point on it becomes a point on the page, which
// keys go to the page, the pacing of the pictures (every one acknowledged,
// only the newest drawn), when the pane follows a tab, the tab row, the
// sentences of every state, and what is offered to whom.
//
// The page in a thread's browser has one size (B10): the pane scales its
// picture to fit and never resizes the page. Positions sent to the engine are
// in the page's own pixels.

import type {
  BrowserDialog,
  BrowserInput,
  BrowserInstall,
  BrowserLack,
  BrowserModifiers,
  BrowserState,
  BrowserStatus,
  BrowserTab,
  LocalServer,
} from "./types";
import { lookOnly } from "./machines";

// ───────────────────────── sizes ─────────────────────────

export interface PageSize {
  width: number;
  height: number;
}

/** The size switch: the sizes a person picks from. */
export const SIZES = [
  { id: "desktop", label: "Desktop", width: 1280, height: 800, mobile: false },
  { id: "tablet", label: "Tablet", width: 820, height: 1180, mobile: false },
  { id: "phone", label: "Phone", width: 390, height: 844, mobile: true },
] as const;

export type SizeId = (typeof SIZES)[number]["id"];

/** The size a page starts with (`BrowserState::new`). */
export const FIRST_SIZE: PageSize = { width: 1280, height: 800 };

/** Which of the sizes the page has now; `null` when the AI chose another one. */
export function sizeOf(state: Pick<BrowserState, "width" | "height" | "mobile"> | null): SizeId | null {
  const now = state ?? { ...FIRST_SIZE, mobile: false };
  const found = SIZES.find((size) => size.width === now.width && size.height === now.height && size.mobile === (now.mobile === true));
  return found?.id ?? null;
}

/** How a size is written on the device bar: "Desktop 1280 × 800". */
export function sizeLabel(size: (typeof SIZES)[number]): string {
  return `${size.label} ${size.width} × ${size.height}`;
}

/** Light or dark, as the menu's *Appearance* offers it (T3 Code's three). */
export type Scheme = "system" | "light" | "dark";

/**
 * Which of *System*, *Light* and *Dark* is ticked: the one chosen in this
 * window while it still holds (the page is as dark as it said), else the
 * page's own.
 */
export function schemeShown(chosen: Scheme | null, dark: boolean | undefined, systemDark: boolean): Scheme {
  const now = dark === true;
  if (chosen === "system" && now === systemDark) return "system";
  return now ? "dark" : "light";
}

/** Whether the page is to be dark for a choice (System: as this device is). */
export function schemeDark(choice: Scheme, systemDark: boolean): boolean {
  return choice === "system" ? systemDark : choice === "dark";
}

// ───────────────────────── where the picture goes ─────────────────────────

/** Where the picture of the page lies in its box, in CSS pixels, and by how much it is scaled. */
export interface Fit {
  /** CSS pixels of the box per page pixel. */
  scale: number;
  left: number;
  top: number;
  width: number;
  height: number;
}

/**
 * The page's picture fitted into a box: as large as fits, never stretched
 * (the same scale both ways) and never larger than the page itself (a small
 * page is not blown up), centred across and at the top.
 */
export function fitInto(page: PageSize, box: PageSize): Fit {
  if (page.width <= 0 || page.height <= 0 || box.width <= 0 || box.height <= 0) {
    return { scale: 1, left: 0, top: 0, width: 0, height: 0 };
  }
  const scale = Math.min(box.width / page.width, box.height / page.height, 1);
  const width = page.width * scale;
  const height = page.height * scale;
  return { scale, left: (box.width - width) / 2, top: 0, width, height };
}

/**
 * The size of picture to ask the engine for: what the fitted picture covers
 * in the screen's own pixels (CSS size × device pixel ratio), never more than
 * the page, never less than one pixel.
 */
export function wantedSize(fit: Pick<Fit, "width" | "height">, ratio: number, page: PageSize): PageSize {
  const dpr = Number.isFinite(ratio) && ratio > 0 ? ratio : 1;
  return {
    width: Math.max(1, Math.min(page.width, Math.round(fit.width * dpr))),
    height: Math.max(1, Math.min(page.height, Math.round(fit.height * dpr))),
  };
}

/** Two wanted sizes are the same (a new one is only sent when it is not). */
export function sameSize(a: PageSize | null, b: PageSize | null): boolean {
  return a !== null && b !== null && a.width === b.width && a.height === b.height;
}

/** The picture's place on screen: its left, top, width and height there (`getBoundingClientRect`). */
export interface Rect {
  left: number;
  top: number;
  width: number;
  height: number;
}

/**
 * A point on the screen (`clientX`, `clientY`) as a point on the page, through
 * wherever the picture is on screen now (also zoomed and moved on a phone),
 * kept inside the page. `null` when the picture has no size yet.
 */
export function toPage(x: number, y: number, picture: Rect, page: PageSize): { x: number; y: number } | null {
  if (picture.width <= 0 || picture.height <= 0) return null;
  const px = ((x - picture.left) / picture.width) * page.width;
  const py = ((y - picture.top) / picture.height) * page.height;
  const clamp = (value: number, most: number) => Math.round(Math.min(Math.max(value, 0), most - 1) * 10) / 10;
  return { x: clamp(px, page.width), y: clamp(py, page.height) };
}

// ───────────────────────── the phone's zoom: the picture only ─────────────────────────

/** How the picture is zoomed and moved on a phone (a CSS transform from its top left): the page keeps its size. */
export interface Zoom {
  scale: number;
  x: number;
  y: number;
}

export const NO_ZOOM: Zoom = { scale: 1, x: 0, y: 0 };
export const MOST_ZOOM = 4;

/** Where the picture is on screen when its fitted place (`at`) is zoomed and moved. */
export function zoomed(at: Rect, zoom: Zoom): Rect {
  return { left: at.left + zoom.x, top: at.top + zoom.y, width: at.width * zoom.scale, height: at.height * zoom.scale };
}

/** Keep the zoom between 1 and `MOST_ZOOM`, and the picture over its place (no empty band beside it). */
export function keepZoom(zoom: Zoom, size: PageSize): Zoom {
  const scale = Math.min(Math.max(zoom.scale, 1), MOST_ZOOM);
  const clamp = (offset: number, length: number) => Math.min(0, Math.max(offset, length - length * scale));
  return { scale, x: clamp(zoom.x, size.width), y: clamp(zoom.y, size.height) };
}

export interface Touch2 {
  ax: number;
  ay: number;
  bx: number;
  by: number;
}

/**
 * Two fingers moved from `from` to `to` (positions relative to the picture's
 * place): the zoom that keeps the point between them under them, scaled by
 * how much further apart they are.
 */
export function pinch(start: Zoom, from: Touch2, to: Touch2, size: PageSize): Zoom {
  const gap = (t: Touch2) => Math.hypot(t.bx - t.ax, t.by - t.ay);
  const mid = (t: Touch2) => ({ x: (t.ax + t.bx) / 2, y: (t.ay + t.by) / 2 });
  const before = gap(from);
  const ratio = before > 0 ? gap(to) / before : 1;
  const scale = Math.min(Math.max(start.scale * ratio, 1), MOST_ZOOM);
  const was = mid(from);
  const now = mid(to);
  // The point of the picture under the fingers' middle at the start stays under it.
  const localX = (was.x - start.x) / start.scale;
  const localY = (was.y - start.y) / start.scale;
  return keepZoom({ scale, x: now.x - localX * scale, y: now.y - localY * scale }, size);
}

// ───────────────────────── keys ─────────────────────────

/** The keys with a name that the engine can send (`octet-browser/src/input.rs`: `NAMED`). */
export const NAMED_KEYS = new Set([
  "Enter",
  "Tab",
  "Backspace",
  "Escape",
  "Delete",
  "Insert",
  "Home",
  "End",
  "PageUp",
  "PageDown",
  "ArrowLeft",
  "ArrowUp",
  "ArrowRight",
  "ArrowDown",
  "Shift",
  "Control",
  "Alt",
  "Meta",
  "CapsLock",
  "ContextMenu",
  "F1",
  "F2",
  "F3",
  "F4",
  "F5",
  "F6",
  "F7",
  "F8",
  "F9",
  "F10",
  "F11",
  "F12",
]);

/** What of a key event is read here. */
export interface KeyLike {
  key: string;
  code?: string;
  ctrlKey: boolean;
  altKey: boolean;
  metaKey: boolean;
  shiftKey: boolean;
  isComposing?: boolean;
  keyCode?: number;
  /** AltGr is held (`getModifierState("AltGraph")`): on Windows it also says Ctrl and Alt. */
  altGraph?: boolean;
}

/** The shortcut that shows and hides the browser pane: Ctrl+' (the key beside Enter on a US keyboard). */
export function isBrowserShortcut(event: KeyLike): boolean {
  const plain = event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey && event.altGraph !== true;
  return plain && (event.key === "'" || event.code === "Quote");
}

/** The key that takes the keyboard from the page to the address bar, as in a browser: F6. */
export function isLeaveKey(event: KeyLike): boolean {
  return event.key === "F6" && !event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey;
}

/**
 * Octet's own shortcuts, which never go to the page: Ctrl+' (this pane),
 * Ctrl+` (the terminals), Ctrl+N, Ctrl+K, Ctrl+, and Ctrl+M (a new thread,
 * the command palette, Settings, dictation), and F6 (to the address bar).
 */
export function isOctetShortcut(event: KeyLike): boolean {
  if (isBrowserShortcut(event) || isLeaveKey(event)) return true;
  if (event.altGraph === true) return false;
  const command = (event.ctrlKey || event.metaKey) && !event.altKey;
  if (!command) return false;
  const key = event.key.toLowerCase();
  if (key === "`" && !event.shiftKey) return true;
  if ((key === "n" || key === "k" || key === "m") && !event.shiftKey) return true;
  return key === ",";
}

/**
 * A paste asked for with the keyboard: Ctrl+V or Cmd+V (also with Shift), or
 * Shift+Insert. It is neither Octet's nor the page's key: the far browser
 * would paste its own computer's clipboard, never this device's. The hidden
 * box's own paste event carries this device's clipboard instead (`pasted`).
 */
export function isPasteKey(event: KeyLike): boolean {
  if (event.altGraph === true || event.altKey) return false;
  const key = event.key.toLowerCase();
  if ((event.ctrlKey || event.metaKey) && (key === "v" || event.code === "KeyV")) return true;
  return event.shiftKey && !event.ctrlKey && !event.metaKey && event.key === "Insert";
}

/**
 * What a paste on this device sends: its text as one text input, once, when
 * the person has the browser (`nudge` without it: say how to take over).
 * Nothing for an empty paste or one without text.
 */
export function pasted(text: string | null | undefined, hasControl: boolean): { send: BrowserInput[]; nudge: boolean } {
  if (text === null || text === undefined || text === "") return { send: [], nudge: false };
  if (!hasControl) return { send: [], nudge: true };
  return { send: [{ text: { text } }], nudge: false };
}

/** A key that belongs to text being composed (an input method, a phone's keyboard, a dead key): the text comes whole later. */
export function isComposing(event: KeyLike): boolean {
  return (
    event.isComposing === true ||
    event.keyCode === 229 ||
    event.key === "Process" ||
    event.key === "Dead" ||
    event.key === "Unidentified"
  );
}

/** Whether `browser_input` can say a key by this name (one character, or a key the engine knows). */
export function sayableKey(key: string): boolean {
  return Array.from(key).length === 1 || NAMED_KEYS.has(key);
}

export function modifiersOf(event: Pick<KeyLike, "ctrlKey" | "altKey" | "metaKey" | "shiftKey" | "altGraph">): BrowserModifiers {
  // AltGr makes a character (@ on a German keyboard): it is not Ctrl and Alt for the page.
  const graph = event.altGraph === true;
  return { alt: event.altKey && !graph, ctrl: event.ctrlKey && !graph, meta: event.metaKey, shift: event.shiftKey };
}

/**
 * What a key going down or up sends to the page: `"octet"` for Octet's own
 * shortcuts (they are left to the app), `"paste"` for a paste (this device's
 * clipboard goes as text, see `pasted`), `null` for one that is not sent
 * (text being composed, which comes whole; a key `browser_input` cannot say),
 * else the key with its modifiers. A key held down comes as more downs, as
 * the browser repeats it.
 */
export function keyInput(event: KeyLike, down: boolean): BrowserInput | "octet" | "paste" | null {
  if (isOctetShortcut(event)) return "octet";
  if (isPasteKey(event)) return "paste";
  if (isComposing(event) || !sayableKey(event.key)) return null;
  return { key: { key: event.key, down, modifiers: modifiersOf(event) } };
}

/**
 * What a phone's keyboard typed, as its `input` event says it (`inputType`,
 * `data`): letters as text, Enter and Backspace as keys. A word being
 * composed is not sent until it is complete (`compositionend`).
 */
export function phoneTyped(inputType: string, data: string | null, composing: boolean): BrowserInput[] {
  if (composing) return [];
  const press = (key: string): BrowserInput[] => [{ key: { key, down: true } }, { key: { key, down: false } }];
  if (inputType === "insertLineBreak" || inputType === "insertParagraph") return press("Enter");
  if (inputType === "deleteContentBackward") return press("Backspace");
  if (inputType === "deleteContentForward") return press("Delete");
  if (inputType.startsWith("insert") && data !== null && data !== "") {
    if (data === "\n") return press("Enter");
    return [{ text: { text: data } }];
  }
  return [];
}

// ───────────────────────── mouse ─────────────────────────

/** The button of a mouse event (`MouseEvent.button`) as the engine names it. */
export function buttonOf(button: number): "left" | "middle" | "right" | "none" {
  return button === 0 ? "left" : button === 1 ? "middle" : button === 2 ? "right" : "none";
}

/**
 * Counts clicks the way a browser does: a press near the last one, soon
 * after it, with the same button, is its second (third, …) click.
 */
export class Clicks {
  private last: { x: number; y: number; at: number; button: string; count: number } | null = null;

  press(x: number, y: number, button: string, at: number): number {
    const was = this.last;
    const again = was !== null && was.button === button && at - was.at < 500 && Math.hypot(x - was.x, y - was.y) < 5;
    const count = again ? was.count + 1 : 1;
    this.last = { x, y, at, button, count };
    return count;
  }

  /** How many clicks the press that is down is part of. */
  now(): number {
    return this.last?.count ?? 1;
  }
}

/** How many pixels a wheel turn moves (`WheelEvent.deltaMode`: pixels, lines, pages). */
export function wheelPixels(delta: number, mode: number, page: number): number {
  return mode === 1 ? delta * 40 : mode === 2 ? delta * page : delta;
}

// ───────────────────────── pictures ─────────────────────────

/** A picture as it arrives (`browser_frame`). */
export interface Frame {
  thread: string;
  tab: string;
  seq: number;
  width: number;
  height: number;
  sharp?: boolean;
  jpeg: string;
}

/**
 * The pacing of the pictures of one tab. Every picture that arrives is
 * acknowledged at once, drawn or not (the engine sends the next only then).
 * One is decoded at a time; of those that arrive meanwhile only the newest
 * waits, the others are dropped without being decoded. A decoded picture is
 * dropped too when a newer one arrived while it was being decoded, unless
 * nothing was drawn for a while (so that a slow decoder still shows
 * something). Nothing older than what was drawn is ever drawn.
 */
export class Pacer {
  private busy: Frame | null = null;
  private waiting: Frame | null = null;
  private drawnSeq = -1;
  private drawnAt = -Infinity;
  /** How many arrived, were drawn, and were dropped (for the numbers). */
  readonly count = { received: 0, drawn: 0, dropped: 0 };

  constructor(private readonly patience = 100) {}

  /** A picture arrived: acknowledge `ack`; decode `decode` now (`null`: one is being decoded, or it is old). */
  receive(frame: Frame): { ack: number; decode: Frame | null } {
    this.count.received += 1;
    if (frame.seq <= this.drawnSeq || (this.busy !== null && frame.seq <= this.busy.seq)) {
      this.count.dropped += 1;
      return { ack: frame.seq, decode: null };
    }
    if (this.busy !== null) {
      if (this.waiting !== null) this.count.dropped += 1;
      this.waiting = frame;
      return { ack: frame.seq, decode: null };
    }
    this.busy = frame;
    return { ack: frame.seq, decode: frame };
  }

  /** The picture being decoded is ready (or could not be decoded: `ok` false): draw it or not, and what to decode next. */
  decoded(frame: Frame, now: number, ok = true): { draw: boolean; next: Frame | null } {
    if (this.busy?.seq === frame.seq) this.busy = null;
    const next = this.waiting;
    this.waiting = null;
    const newer = next !== null && next.seq > frame.seq;
    const starving = now - this.drawnAt >= this.patience;
    const draw = ok && frame.seq > this.drawnSeq && (!newer || starving);
    if (draw) {
      this.drawnSeq = frame.seq;
      this.drawnAt = now;
      this.count.drawn += 1;
    } else {
      this.count.dropped += 1;
    }
    if (next !== null && next.seq > this.drawnSeq) {
      this.busy = next;
      return { draw, next };
    }
    if (next !== null) this.count.dropped += 1;
    return { draw, next: null };
  }

  /** The newest picture drawn. */
  drawn(): number {
    return this.drawnSeq;
  }
}

/** The bytes of a picture in base64 (`null`: not base64). */
export function jpegBytes(base64: string): Uint8Array<ArrayBuffer> | null {
  let text: string;
  try {
    text = atob(base64);
  } catch {
    return null;
  }
  const bytes = new Uint8Array(text.length);
  for (let at = 0; at < text.length; at++) bytes[at] = text.charCodeAt(at);
  return bytes;
}

// ───────────────────────── following ─────────────────────────

export interface Seen {
  /** The pane is open. */
  open: boolean;
  /** Its thread is the one on screen. */
  selected: boolean;
  /** The window is hidden (`document.hidden`). */
  hidden: boolean;
  /** The thread's computer cannot be reached (its line is down, or only Connect's copy answers). */
  away: boolean;
  /** The tab shown; `null`: none. */
  tab: string | null;
}

/** Whether the pane follows its tab now: only while the picture is really seen. Otherwise no pictures are made for it. */
export function follows(seen: Seen): boolean {
  return seen.open && seen.selected && !seen.hidden && !seen.away && seen.tab !== null;
}

// ───────────────────────── tabs ─────────────────────────

/** The tab the pane shows: the one the person chose while it is open, else the AI's, else the newest. */
export function shownTab(tabs: readonly BrowserTab[], current: string | null | undefined, chosen: string | undefined): string | null {
  if (chosen !== undefined && tabs.some((tab) => tab.id === chosen)) return chosen;
  if (current != null && tabs.some((tab) => tab.id === current)) return current;
  return tabs[tabs.length - 1]?.id ?? null;
}

/** The words on a tab, as T3 Code's: the page's host; "New tab" for an empty page. (The tab is cut to its width by its style.) */
export function tabTitle(tab: Pick<BrowserTab, "title" | "url">): string {
  const url = tab.url.trim();
  if (url === "" || url === "about:blank") return "New tab";
  try {
    const host = new URL(url).host;
    if (host !== "") return host;
  } catch {
    // Not an address: said as it is.
  }
  return url;
}

export interface TabEntry {
  id: string;
  title: string;
  /** The page's own title (else its host): what closing it says. */
  name: string;
  /** The whole title and address, for hovering. */
  full: string;
  /** The AI works in this one. */
  ai: boolean;
  /** The pane shows this one. */
  shown: boolean;
  crashed: boolean;
}

/** The strip of tabs at the top of the pane: every tab, also a single one. */
export function tabStrip(tabs: readonly BrowserTab[], current: string | null | undefined, shown: string | null): TabEntry[] {
  return tabs.map((tab) => ({
    id: tab.id,
    title: tabTitle(tab),
    name: tab.title.trim() !== "" ? tab.title.trim() : tabTitle(tab),
    full: [tab.title.trim(), tab.url].filter((part) => part !== "").join(" — "),
    ai: tab.id === current,
    shown: tab.id === shown,
    crashed: tab.crashed === true,
  }));
}

/** The site of an address, for saying it: `example.com`, `localhost:3000`; the address itself when it is not one. */
export function siteOf(address: string): string {
  try {
    const url = new URL(address);
    return url.host !== "" ? url.host : address;
  } catch {
    return address;
  }
}

// (What typing in the address field opens, an address or a search: `addressbar.ts`.)

// ───────────────────────── who may do what ─────────────────────────

/** Who has the browser now (`ai` until its state says otherwise). */
export function holder(state: Pick<BrowserState, "control"> | null | undefined): "ai" | "person" {
  return state?.control === "person" ? "person" : "ai";
}

export interface BrowserOffers {
  /** Watch the pictures (everyone who sees the pane). */
  watch: boolean;
  /** Take over (the AI has it, and this device may act). */
  takeOver: boolean;
  handBack: boolean;
  /** Click, type, go back and forward, load again, close a tab, change the size, answer a page's question. */
  use: boolean;
  /** Type an address and open it: with control, or the thread's first page (which gives control). */
  open: boolean;
}

/**
 * What the pane offers: `mayAct` is false for a device that may only look
 * (and while only Connect's copy of the computer is read). Without control
 * only Take over and opening the thread's first page are offered.
 */
export function offersFor(mayAct: boolean, state: Pick<BrowserState, "control"> | null | undefined, tabs: number): BrowserOffers {
  const person = holder(state) === "person";
  if (!mayAct) return { watch: true, takeOver: false, handBack: false, use: false, open: false };
  return { watch: true, takeOver: !person, handBack: person, use: person, open: person || tabs === 0 };
}

export interface ButtonWhen {
  /** The thread's engine lists `browser`. */
  capable: boolean;
  /** The thread already has tabs (an engine that has them can show them). */
  tabs: number;
  archived: boolean;
}

/** Whether the thread's header shows the Browser button. */
export function browserButton(when: ButtonWhen): boolean {
  return !when.archived && (when.capable || when.tabs > 0);
}

// ───────────────────────── the sentences ─────────────────────────

export const AI_HAS = "The AI is using this browser. Take over to click and type yourself.";
export const AI_HAS_LOOK = "The AI is using this browser.";
export const YOU_HAVE = "You are using this browser. Hand it back when the AI may use it.";
/** For a device that may only look: someone (on another device) has it. */
export const PERSON_HAS_LOOK = "A person is using this browser. The AI waits until it is handed back.";
/** The empty pane's heading and its one sentence (T3 Code's, in Octet's words). */
export const EMPTY_TITLE = "No preview yet";
export const EMPTY = "Type an address or a search above, or ask the AI to open a page. Local servers this thread starts show up here.";
export const EMPTY_LOOK = "The AI opens pages here when it needs one.";
export const STARTING = "The browser is starting…";
export const OPENING = "Opening the page…";
export const LOADING = "Looking for this thread's browser…";
/** Said on the picture when it is clicked without control. */
export const TAKE_OVER_TO_USE = "Take over to click and type yourself.";
/** The engine's answer to acting while the AI has the browser. */
export const TAKE_OVER_FIRST = "Take over first.";
/** Why the size and the address cannot be changed now. */
export const TAKE_OVER_TO_CHANGE = "Take over to change the size of the page";
export const TAKE_OVER_TO_TYPE = "Take over to type an address";

/** The button in the bar that says who has the browser, and takes it over or hands it back. */
export interface TakeButton {
  /** What it does (its name for a screen reader); on a device that may only look, who has it. */
  label: string;
  /** Who has the browser, and what a click does. */
  tooltip: string;
  /** The person has the browser (the button looks pressed). */
  pressed: boolean;
  /** A device that may only look: shown, never clicked. */
  disabled: boolean;
}

/** Who has the browser, said by the Take over button: its look and its tooltip, no line of text. */
export function takeButton(state: Pick<BrowserState, "control"> | null | undefined, mayAct: boolean): TakeButton {
  const person = holder(state) === "person";
  if (!mayAct) return { label: person ? PERSON_HAS_LOOK : AI_HAS_LOOK, tooltip: person ? PERSON_HAS_LOOK : AI_HAS_LOOK, pressed: person, disabled: true };
  return person
    ? { label: "Hand back", tooltip: `${YOU_HAVE} Click to hand it back.`, pressed: true, disabled: false }
    : { label: "Take over", tooltip: AI_HAS, pressed: false, disabled: false };
}

export interface BarWhen {
  /** What the pane shows below the bar. */
  shows: PaneShows["kind"];
  /** A new tab is being started here (the person pressed +): typing opens a tab. */
  newTab: boolean;
  offers: BrowserOffers;
  mayAct: boolean;
  state: Pick<BrowserState, "control"> | null | undefined;
  /** A page is being opened or loaded from this window. */
  loading: boolean;
  /** No page can be opened there yet (the computer's browser is being set up). */
  blocked: boolean;
  /** The name of the computer the browser runs on, when it is not this one. */
  machine: string | null;
  tabs: number;
  /** The engine has stop, hard reload, zoom, find and the picture (`browser_more`). */
  more?: boolean;
  /** The engine says the shown tab's page is loading (`loading` on the tab). */
  pageLoading?: boolean;
  /** This window can save a file (the program on a computer): the screenshot button shows. */
  savesFiles?: boolean;
}

/** The bar's state: what its buttons and field offer in this situation. */
export interface BarState {
  /** Back and Forward can be used. */
  nav: boolean;
  /**
   * Refresh; `stop` while the shown tab's page loads and it may be stopped
   * (`browser_more`, with control); `loading` while a page loads and cannot
   * be stopped from here; `off`: not offered now.
   */
  refresh: "refresh" | "stop" | "loading" | "off";
  /** The screenshot button (T3 Code's camera, before Take over). */
  shot: boolean;
  /** The address field: typed into, only read (the page's address, to copy), or off. */
  field: "edit" | "read" | "off";
  /** Why the field cannot be typed into. */
  fieldTitle: string | undefined;
  take: TakeButton | null;
  /** "+": a new tab. */
  plus: boolean;
  /** The strip's tooltip: the computer the browser runs on. */
  stripTitle: string | undefined;
  /** The one muted line, only on a device that may only look. */
  look: string | null;
}

/** What the bar offers, as T3 Code's PreviewChromeRow with Octet's Take over in the place of its tools. */
export function barState(when: BarWhen): BarState {
  const page = when.shows === "page" && !when.newTab;
  const empty = when.shows === "empty" || (when.shows === "page" && when.newTab);
  const canType = empty ? when.offers.open && !when.blocked : page && when.offers.use;
  const field: BarState["field"] = canType ? "edit" : page ? "read" : "off";
  const holds = holder(when.state) === "person";
  const takes = when.shows !== "away" && (when.tabs > 0 || holds);
  const more = when.more === true;
  const pageLoads = more && when.pageLoading === true;
  const refresh: BarState["refresh"] =
    page && pageLoads && when.offers.use ? "stop" : when.loading || pageLoads ? "loading" : page && when.offers.use ? "refresh" : "off";
  return {
    nav: page && when.offers.use,
    refresh,
    shot: more && page && when.savesFiles === true,
    field,
    fieldTitle: field === "read" && when.mayAct ? TAKE_OVER_TO_TYPE : undefined,
    take: takes ? takeButton(when.state, when.mayAct) : null,
    plus: when.shows === "page" && when.offers.open && !when.blocked,
    stripTitle: when.machine !== null ? `On ${when.machine}` : undefined,
    look: when.mayAct ? null : lookOnly(when.machine ?? "that computer"),
  };
}

/** The question a page asks, for someone without control. */
export function askedLine(dialog: Pick<BrowserDialog, "text">): string {
  const text = dialog.text.trim();
  return `The page is asking: ${text === "" ? "(no text)" : text} The AI answers it, or take over.`;
}

/** What the page's question is, as a heading over it. */
export function dialogHeading(kind: string): string {
  return kind === "confirm" ? "The page asks you to confirm" : kind === "prompt" ? "The page asks for an answer" : "The page says";
}

/** The pane when the thread's computer cannot be seen right now. */
export function awayLine(name: string, kind: "off" | "unreachable" | "copy"): string {
  if (kind === "off") return `${name} is off. Its browser shows again when it is on.`;
  if (kind === "copy") return `${name} cannot be reached from here right now, so its browser cannot be shown. Connect keeps only the conversations.`;
  return `${name} cannot be reached right now. Its browser shows again by itself when it can be.`;
}

/** What the pane shows instead of a page, or `page`. */
export type PaneShows =
  | { kind: "away"; text: string }
  | { kind: "loading"; text: string }
  | { kind: "starting"; text: string }
  /** No tab: `text` says why (nothing yet, the browser stopped, no browser there), with the address field when it may open. */
  | { kind: "empty"; text: string; why: "none" | "said" | "refused"; field: boolean }
  | { kind: "page" };

export interface PaneWhen {
  /** The thread's computer cannot be seen: the sentence for it. */
  away: string | null;
  /** The tabs have been heard of on this connection. */
  known: boolean;
  tabs: number;
  /** A page is being opened from this window. */
  opening: boolean;
  /** Why the last page could not be opened from here (the engine's sentence: no browser there, …). */
  refused: string | null;
  /** The helper's last sentence. */
  said: string | null | undefined;
  mayAct: boolean;
}

export function paneShows(when: PaneWhen): PaneShows {
  if (when.away !== null) return { kind: "away", text: when.away };
  if (when.tabs > 0) return { kind: "page" };
  if (when.opening) return { kind: "starting", text: STARTING };
  if (!when.known) return { kind: "loading", text: LOADING };
  const field = when.mayAct;
  if (when.refused !== null && when.refused.trim() !== "") return { kind: "empty", text: when.refused, why: "refused", field };
  const said = (when.said ?? "").trim();
  if (said !== "") return { kind: "empty", text: said, why: "said", field };
  return { kind: "empty", text: when.mayAct ? EMPTY : EMPTY_LOOK, why: "none", field };
}

/** How a page loaded, when it did not load well: one sentence (`null`: it loaded). */
export function loadLine(load: unknown, address: string): string | null {
  if (load === null || load === undefined || load === "loaded") return null;
  if (load === "timed_out") return `${siteOf(address)} is still loading.`;
  if (typeof load === "object" && load !== null && "failed" in load) {
    const text = (load as { failed?: { text?: unknown } }).failed?.text;
    return `${siteOf(address)} could not be opened${typeof text === "string" && text !== "" ? ` (${text})` : ""}.`;
  }
  return null;
}

// ───────────────────────── no browser: Google's, downloaded ─────────────────────────

/** How the engine's sentence that there is no browser begins (to the person and to the AI). */
export const NO_BROWSER_SAID = "No browser was found on this computer";

/** Which browser a computer uses and its download, as this window knows it (`State.browserSetup`). */
export interface BrowserSetup {
  /** What the computer said last; `null` until it was asked. */
  status: BrowserStatus | null;
  /** The download under way, or how the last one ended (the newest of the status and what every window is told). */
  installing: BrowserInstall | null;
  /** The connection the status was heard on (asked again on a new one). */
  heard: number;
  /** It is being asked right now. */
  asking: boolean;
  /** Why asking, or starting the download, did not work here. */
  problem: string | null;
}

export const NO_SETUP: BrowserSetup = { status: null, installing: null, heard: 0, asking: false, problem: null };

/** Whether a download has ended (done, failed or stopped). */
export function installEnded(install: Pick<BrowserInstall, "step"> | null | undefined): boolean {
  return install !== null && install !== undefined && (install.step === "done" || install.step === "failed" || install.step === "cancelled");
}

/** The setup once the computer said its status. */
export function withStatus(before: BrowserSetup | undefined, status: BrowserStatus, heard: number): BrowserSetup {
  return { ...(before ?? NO_SETUP), status, installing: status.installing ?? null, heard, problem: null };
}

/** The setup once a window was told how the download goes. */
export function withInstall(before: BrowserSetup | undefined, install: BrowserInstall): BrowserSetup {
  const was = before ?? NO_SETUP;
  const status = was.status !== null ? { ...was.status, installing: install } : null;
  return { ...was, status, installing: install, problem: null };
}

/** "about 215 MB" (to the nearest 5 MB, as a person reads a size). */
export function aboutMegabytes(bytes: number): string {
  const megabytes = bytes / 1_000_000;
  return `about ${megabytes >= 20 ? Math.round(megabytes / 5) * 5 : Math.max(1, Math.round(megabytes))} MB`;
}

/** The button that downloads the browser. */
export function downloadLabel(bytes: number | undefined, newer = false): string {
  const what = newer ? "Download the newer version" : "Download Google's browser";
  return bytes !== undefined && bytes > 0 ? `${what} (${aboutMegabytes(bytes)})` : what;
}

/** Where it comes from and goes. */
export function fromLine(machine: string): string {
  return `From Google, into Octet's own folder on ${machine}. It is used only by Octet.`;
}

export const STOPPED_HERE = "The download was stopped. Nothing was installed.";
export const FAILED_HERE = "The download did not work. Nothing was installed.";

/** How the download goes, in a line. */
export function progressLine(install: BrowserInstall): string {
  const have = install.have ?? 0;
  const total = install.total ?? 0;
  const megabytes = (bytes: number) => Math.round(bytes / 1_000_000);
  if (install.step === "fetching") {
    return total > 0 ? `Downloading Google's browser: ${megabytes(have)} of ${megabytes(total)} MB` : "Downloading Google's browser…";
  }
  if (install.step === "checking") return "Checking that the file is the one Octet expects…";
  if (install.step === "unpacking") return "Unpacking it into Octet's folder…";
  if (install.step === "done") return "Google's browser is ready. The next page opened uses it.";
  if (install.step === "cancelled") return STOPPED_HERE;
  return install.error ?? FAILED_HERE;
}

/** How far the download is, from 0 to 1 (`null`: no bar). */
export function progressShare(install: BrowserInstall): number | null {
  const have = install.have ?? 0;
  const total = install.total ?? 0;
  if (install.step === "checking") return 1;
  if (install.step !== "fetching" && install.step !== "unpacking") return null;
  return total > 0 ? Math.min(1, Math.max(0, have / total)) : 0;
}

/** What the pane shows about the computer's browser, in place of (or above) its empty page; `none`: nothing. */
export type SetupShows =
  | { kind: "none" }
  /** No browser can run there at all (Octet runs as root). */
  | { kind: "cannot"; text: string }
  /** No browser: the button that downloads Google's (`button` only for a device that may change things there). */
  | { kind: "offer"; text: string; button: string | null; from: string; notes: readonly string[]; before: string | null }
  /** No browser, and nothing Octet can download for that kind of computer. */
  | { kind: "nothing"; text: string }
  | { kind: "installing"; text: string; share: number | null; cancel: boolean }
  /** The download did not work: its sentence, and *Try again*. */
  | { kind: "failed"; text: string; retry: boolean; from: string | null }
  /** The downloaded browser cannot start there yet: what to run, and *Check again*. */
  | { kind: "lacks"; text: string; lacks: readonly BrowserLack[]; check: boolean }
  /** A newer one can be downloaded in place of Octet's own. */
  | { kind: "newer"; text: string; button: string | null };

export interface SetupWhen {
  setup: BrowserSetup;
  /** The name of the thread's computer (the Connect's name, else what it said, else "this computer"). */
  machine: string;
  /** This device may change things there (start or stop the download). */
  mayAct: boolean;
}

/** What the pane shows of the computer's browser. */
export function setupShows({ setup, machine, mayAct }: SetupWhen): SetupShows {
  const status = setup.status;
  const install = setup.installing ?? status?.installing ?? null;
  if (install !== null && !installEnded(install)) {
    return { kind: "installing", text: progressLine(install), share: progressShare(install), cancel: mayAct };
  }
  if (status === null) {
    // Not known yet; a sentence of its own when even asking did not work.
    return setup.problem !== null ? { kind: "failed", text: setup.problem, retry: false, from: null } : { kind: "none" };
  }
  if (status.cannot !== null && status.cannot !== undefined && status.cannot !== "") return { kind: "cannot", text: status.cannot };
  const offer = status.offer ?? null;
  const using = status.using ?? null;
  const failed = setup.problem ?? (install?.step === "failed" ? progressLine(install) : null);
  if (using === null) {
    // Just put in place: the computer is asked again which browser it uses.
    if (install?.step === "done") return { kind: "installing", text: progressLine(install), share: null, cancel: false };
    if (offer === null) {
      return { kind: "nothing", text: `No browser was found on ${machine}, and Octet has none to download for it. Install Google Chrome or Microsoft Edge there, and the AI uses it.` };
    }
    if (failed !== null) return { kind: "failed", text: failed, retry: mayAct, from: fromLine(machine) };
    return {
      kind: "offer",
      text: `No browser was found on ${machine}.`,
      button: mayAct ? downloadLabel(offer.bytes) : null,
      from: fromLine(machine),
      notes: status.notes ?? [],
      before: install?.step === "cancelled" ? STOPPED_HERE : null,
    };
  }
  const lacks = status.lacks ?? [];
  if (using.kind === "downloaded" && lacks.length > 0) {
    return { kind: "lacks", text: `Google's browser is on ${machine}, but it cannot start there yet.`, lacks, check: true };
  }
  if (failed !== null && install?.step === "failed") return { kind: "failed", text: failed, retry: mayAct && offer !== null, from: null };
  if (using.kind === "downloaded" && offer?.newer === true) {
    return {
      kind: "newer",
      text: `A newer version of Google's browser (${offer.version}) can be downloaded in place of ${using.version ?? "the one there"}.`,
      button: mayAct ? downloadLabel(offer.bytes, true) : null,
    };
  }
  return { kind: "none" };
}

/** Whether what the pane shows of the computer's browser leaves no page to be opened (the address field goes). */
export function setupBlocks(shows: SetupShows): boolean {
  return shows.kind === "cannot" || shows.kind === "offer" || shows.kind === "nothing" || shows.kind === "installing" || shows.kind === "lacks" || (shows.kind === "failed" && shows.from !== null);
}

// ───────────────────────── the servers the thread runs ─────────────────────────

/** How often the pane asks again which servers the thread runs, while it shows them. */
export const SERVERS_EVERY_MS = 4000;

export interface ServerEntry {
  port: number;
  /** `node`, or empty when the program could not be read. */
  program: string;
  /** What opening it opens: the port on the thread's own computer. */
  address: string;
  /** `5173 (node)`, for a title. */
  label: string;
}

/** The servers as the pane lists them: by port, each once. */
export function serverEntries(servers: readonly LocalServer[] | null | undefined): ServerEntry[] {
  const seen = new Set<number>();
  const out: ServerEntry[] = [];
  for (const server of [...(servers ?? [])].sort((a, b) => a.port - b.port)) {
    if (!Number.isInteger(server.port) || server.port <= 0 || server.port > 65535 || seen.has(server.port)) continue;
    seen.add(server.port);
    const program = (server.program ?? "").trim();
    out.push({ port: server.port, program, address: `http://localhost:${server.port}/`, label: program === "" ? String(server.port) : `${server.port} (${program})` });
  }
  return out;
}

/** A server as T3 Code's "Local servers" row says it: the program (or "Listening"), and `host:port`. */
export function serverRow(entry: ServerEntry): { title: string; description: string } {
  return { title: entry.program !== "" ? entry.program : "Listening", description: `localhost:${entry.port}` };
}

export interface ServerOffers {
  /** The list is shown (the thread's engine can say, and the pane can be seen). */
  list: boolean;
  /** Each has an Open (never on a device that may only look). */
  open: boolean;
}

/**
 * What the pane offers of the servers: `capable` when the thread's engine
 * lists `browser_servers`, `mayOpen` when this device may open a page there
 * now (it may act, and has the browser or the thread has no tab yet).
 */
export function serverOffers(capable: boolean, mayAct: boolean, mayOpen: boolean): ServerOffers {
  return { list: capable, open: capable && mayAct && mayOpen };
}

// ───────────────────────── keep me signed in here ─────────────────────────

export const KEEP_TITLE = "Keep me signed in here";
/** Said once, the first time it is switched on in this window. */
export function keptTold(machine: string | null): string {
  return `Sites you sign in to here now stay signed in for this project's threads that have this on, only on ${machine ?? "this computer"}.`;
}
/** Where the window remembers that it said it. */
export const KEPT_TOLD_KEY = "octet.browserKeptTold";
export const FORGET = "Forget these sign-ins";
export const FORGET_ASK = "This signs every thread of this project out of the sites kept here, and closes their tabs that use them.";

/** *About this browser*: the sentences that are true and matter. */
export const ABOUT_TITLE = "About this browser";
export function aboutLines(kept: boolean, machine: string | null): string[] {
  return [
    `This is the AI's own browser${machine !== null ? `, on ${machine}` : ""}, not your own. You can watch it, and take it over to click and type yourself.`,
    "It has none of your saved sign-ins, history or tabs.",
    kept
      ? "This thread keeps its sign-ins: sites you sign in to here stay signed in for this project's threads that keep them."
      : "Each thread starts with a clean one, unless Keep me signed in here is on.",
  ];
}

/** The one sentence asked before switching while the thread has tabs open. */
export function switchAsk(keep: boolean): string {
  return keep
    ? "This thread's tabs close and open again at their addresses, in the browser that keeps this project's sign-ins."
    : "This thread's tabs close and open again at their addresses, in a browser that keeps nothing.";
}

export interface KeptOffers {
  /** The switch is shown (the engine can, and this device may act). */
  show: boolean;
  on: boolean;
  /** *Forget these sign-ins* is offered: some are kept for the project. */
  forget: boolean;
}

/** What the pane offers of the sign-ins kept: only to a device that may act (a device that may only look sees nothing of it). */
export function keptOffers(capable: boolean, mayAct: boolean, state: Pick<BrowserState, "kept" | "kept_any"> | null | undefined): KeptOffers {
  const show = capable && mayAct;
  return { show, on: state?.kept === true, forget: show && state?.kept_any === true };
}

// ───────────────────────── the pane's width ─────────────────────────

export const WIDTH_KEY = "octet.browserWidth";
/** Whether the device bar is shown (a window's own choice). */
export const DEVICE_BAR_KEY = "octet.browserDeviceBar";
/** *Appearance* chosen in this window for a thread's pages. */
export const SCHEME_KEY = "octet.browserScheme.";

// ───────────────────────── recently used ─────────────────────────

/** How many addresses "Recently used" lists (T3 Code's eight). */
export const RECENT_MOST = 8;

/**
 * Where a window keeps the addresses opened in a project's threads: per
 * computer and project folder (a thread without a project keeps its own).
 */
export function recentKey(machine: string | null, project: string | null, thread: string): string {
  return `octet.browserRecent.${machine ?? "here"}.${project ?? `thread:${thread}`}`;
}

/** Only web pages are listed (no `about:blank`, nothing that is not an address). */
function listable(url: string): boolean {
  try {
    const parsed = new URL(url);
    return (parsed.protocol === "http:" || parsed.protocol === "https:") && parsed.host !== "";
  } catch {
    return false;
  }
}

/** The list read back from where it was kept: addresses only, each once, at most eight. */
export function recentFrom(kept: string | null): string[] {
  let value: unknown;
  try {
    value = JSON.parse(kept ?? "[]");
  } catch {
    return [];
  }
  if (!Array.isArray(value)) return [];
  const out: string[] = [];
  for (const entry of value) {
    if (typeof entry === "string" && listable(entry) && !out.includes(entry)) out.push(entry);
    if (out.length === RECENT_MOST) break;
  }
  return out;
}

/** An address opened: first in the list, once; the oldest goes past eight. Unchanged for what is not a web page. */
export function withRecent(list: readonly string[], url: string): string[] {
  if (!listable(url)) return [...list];
  return [url, ...list.filter((entry) => entry !== url)].slice(0, RECENT_MOST);
}

/** An address taken off the list. */
export function withoutRecent(list: readonly string[], url: string): string[] {
  return list.filter((entry) => entry !== url);
}

/** How a recent address is written (T3 Code's card): host, path, query and fragment, without the scheme. */
export function recentLabel(url: string): string {
  try {
    const parsed = new URL(url);
    const path = parsed.pathname === "/" ? "" : parsed.pathname;
    return `${parsed.host}${path}${parsed.search}${parsed.hash}`;
  } catch {
    return url;
  }
}

// ───────────────────────── the "⋮" menu ─────────────────────────

/** One entry of the "⋮" menu (T3 Code's PreviewMoreMenu, with Octet's things in its places). */
export type MoreEntry =
  /** `browser_more`: find on page (Ctrl+F) and a hard reload (Ctrl+Shift+R); disabled while the AI has the browser. */
  | { kind: "find"; disabled: boolean }
  | { kind: "hard_reload"; disabled: boolean }
  /** `browser_more`: T3 Code's Zoom row: −, the percent, +, reset. */
  | { kind: "zoom"; percent: number; disabled: boolean }
  | { kind: "device"; on: boolean }
  | { kind: "appearance"; chosen: Scheme; disabled: boolean }
  | { kind: "keep"; on: boolean; disabled: boolean }
  | { kind: "forget"; disabled: boolean }
  | { kind: "servers"; servers: ServerEntry[]; canOpen: boolean }
  | { kind: "machine"; name: string }
  | { kind: "about" };

export interface MoreWhen {
  /** A page is shown (the device bar and the appearance are about pages). */
  page: boolean;
  mayAct: boolean;
  offers: BrowserOffers;
  deviceBar: boolean;
  scheme: Scheme;
  kept: KeptOffers;
  /** A sign-in switch or forgetting is being done (asked or under way). */
  keptBusy: boolean;
  servers: ServerEntry[];
  serving: ServerOffers;
  machine: string | null;
  /** The engine has find, hard reload and zoom (`browser_more`). */
  more?: boolean;
  /** The pages' zoom in percent. */
  zoom?: number;
}

/**
 * The "⋮" menu, in its groups (a line between two): the page (find, hard
 * reload, device bar, appearance); the zoom; the sign-ins and the servers;
 * this browser. T3 Code's *Open DevTools* and the separate window are left
 * out: Octet cannot do them. Without `browser_more` find, hard reload and
 * the zoom are left out too.
 */
export function moreMenu(when: MoreWhen): MoreEntry[][] {
  const page: MoreEntry[] = [];
  const zoom: MoreEntry[] = [];
  if (when.page && when.mayAct) {
    if (when.more === true) {
      page.push({ kind: "find", disabled: !when.offers.use });
      page.push({ kind: "hard_reload", disabled: !when.offers.use });
      zoom.push({ kind: "zoom", percent: when.zoom ?? 100, disabled: !when.offers.use });
    }
    page.push({ kind: "device", on: when.deviceBar });
    page.push({ kind: "appearance", chosen: when.scheme, disabled: !when.offers.use });
  }
  const kept: MoreEntry[] = [];
  if (when.kept.show) {
    kept.push({ kind: "keep", on: when.kept.on, disabled: when.keptBusy });
    if (when.kept.forget) kept.push({ kind: "forget", disabled: when.keptBusy });
  }
  if (when.serving.list && when.servers.length > 0) kept.push({ kind: "servers", servers: when.servers, canOpen: when.serving.open });
  const about: MoreEntry[] = [];
  if (when.machine !== null) about.push({ kind: "machine", name: when.machine });
  about.push({ kind: "about" });
  return [page, zoom, kept, about].filter((group) => group.length > 0);
}

/** How wide the pane may be made in a thread that is `available` pixels wide. */
export function clampWidth(wanted: number, available: number): number {
  const most = Math.max(320, Math.floor(available - 360));
  return Math.round(Math.min(Math.max(wanted, 320), most));
}

// ───────────────────────── the approval cards of the browser's tools ─────────────────────────

/** What a question of the browser's tools is about. */
export type BrowserAskKind = "open" | "read" | "act" | "script";

/** Which of the browser's tools asked (under each program's naming), or `null` for another tool. */
export function browserTool(tool: string): BrowserAskKind | null {
  const name = tool.replace(/^mcp__octet__/, "").replace(/^octet[_.:/-]+/, "").split(/[./:]/).pop() ?? tool;
  if (name === "browser_open") return "open";
  // Reading a page of a site not allowed yet (its text, its console, waiting on it).
  if (name === "browser_snapshot" || name === "browser_console" || name === "browser_wait_for") return "read";
  if (name === "browser_act") return "act";
  if (name === "browser_evaluate") return "script";
  return null;
}

export interface BrowserAsk {
  question: string;
  /** The site, said big. */
  site: string;
  /** The whole address, or the whole script. */
  detail: string;
  script: boolean;
  allow: string;
  allowAll: string;
}

/** How an approval card of the browser's tools reads, from the event's fields as they are. */
export function browserAsk(kind: BrowserAskKind, summary: string, detail: unknown): BrowserAsk {
  const text = typeof detail === "string" ? detail : detail === null || detail === undefined ? "" : JSON.stringify(detail, null, 2);
  // The site: from the address (open, act), else from the summary ("… on example.com", "… at localhost:3000").
  const fromSummary = /\b(?:on|at|open)\s+(\S+?)(?:\s+in the browser)?\.?$/i.exec(summary.trim())?.[1] ?? "";
  const site = kind !== "script" && /^[a-z]+:\/\//i.test(text.trim()) ? siteOf(text.trim()) : fromSummary !== "" ? siteOf(fromSummary) : "";
  const where = site !== "" ? site : "this site";
  if (kind === "open" || kind === "read") {
    return {
      question: kind === "open" ? "The AI wants to open a page" : "The AI wants to read a page",
      site,
      detail: text,
      script: false,
      allow: `Allow ${where}`,
      allowAll: "Allow every site in this thread",
    };
  }
  if (kind === "act") {
    return {
      question: "The AI wants to click and type on a page",
      site,
      detail: text,
      script: false,
      allow: `Allow on ${where}`,
      allowAll: "Allow on every site in this thread",
    };
  }
  return {
    question: "The AI wants to run a script in the page",
    site,
    detail: text,
    script: true,
    allow: "Run this script",
    allowAll: "Allow scripts on every site in this thread",
  };
}
