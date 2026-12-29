import { describe, expect, it } from "vitest";
import { resetAllShortcuts, setShortcut } from "./shortcuts";

import {
  AI_HAS,
  AI_HAS_LOOK,
  barState,
  askedLine,
  awayLine,
  browserAsk,
  browserButton,
  browserTool,
  buttonOf,
  clampWidth,
  Clicks,
  dialogHeading,
  EMPTY,
  EMPTY_LOOK,
  fitInto,
  follows,
  isBrowserShortcut,
  isComposing,
  isOctetShortcut,
  isPasteKey,
  jpegBytes,
  keepZoom,
  keyInput,
  LOADING,
  loadLine,
  modifiersOf,
  moreMenu,
  NO_ZOOM,
  offersFor,
  Pacer,
  paneShows,
  pasted,
  phoneTyped,
  PERSON_HAS_LOOK,
  pinch,
  RECENT_MOST,
  recentFrom,
  recentKey,
  recentLabel,
  sameSize,
  schemeDark,
  schemeShown,
  serverRow,
  shownTab,
  siteOf,
  sizeLabel,
  sizeOf,
  SIZES,
  STARTING,
  tabStrip,
  tabTitle,
  TAKE_OVER_TO_TYPE,
  takeButton,
  toPage,
  wantedSize,
  wheelPixels,
  withoutRecent,
  withRecent,
  YOU_HAVE,
  zoomed,
  type Frame,
  type BarWhen,
  type KeyLike,
  type MoreWhen,
  type PaneWhen,
} from "./browser";
import { lookOnly as lookOnlyLine } from "./machines";
import type { BrowserTab } from "./types";

const key = (over: Partial<KeyLike> & { key: string }): KeyLike => ({
  ctrlKey: false,
  altKey: false,
  metaKey: false,
  shiftKey: false,
  ...over,
});

describe("the picture's place", () => {
  it("fits the page into the box without stretching or growing it", () => {
    // A wide box: the height decides; centred across, at the top.
    const fit = fitInto({ width: 1280, height: 800 }, { width: 1000, height: 400 });
    expect(fit.scale).toBe(0.5);
    expect(fit.width).toBe(640);
    expect(fit.height).toBe(400);
    expect(fit.left).toBe(180);
    expect(fit.top).toBe(0);
    // A tall box: the width decides.
    const tall = fitInto({ width: 390, height: 844 }, { width: 195, height: 2000 });
    expect(tall.scale).toBe(0.5);
    expect(tall.height).toBe(422);
    // A box bigger than the page: the page is shown at its own size, never blown up.
    const big = fitInto({ width: 390, height: 844 }, { width: 1200, height: 1200 });
    expect(big.scale).toBe(1);
    expect(big.width).toBe(390);
    expect(big.left).toBe(405);
  });

  it("has nothing to fit before the box or the page has a size", () => {
    expect(fitInto({ width: 1280, height: 800 }, { width: 0, height: 300 }).width).toBe(0);
    expect(fitInto({ width: 0, height: 0 }, { width: 300, height: 300 }).width).toBe(0);
  });

  it("asks for the full native page grid up to 1920px (or higher on larger screens), never more than the page", () => {
    const page = { width: 1280, height: 800 };
    expect(wantedSize({ width: 560, height: 350 }, 1, page)).toEqual(page);
    expect(wantedSize({ width: 640, height: 400 }, 1, page)).toEqual(page);
    expect(wantedSize({ width: 400, height: 250 }, 1.5, page)).toEqual(page);
    expect(wantedSize({ width: 640, height: 400 }, 3, page)).toEqual(page);
    expect(wantedSize({ width: 400, height: 250 }, Number.NaN, page)).toEqual(page);
    // Phone / tablet presets stay 1:1 native even in narrow boxes.
    expect(wantedSize({ width: 195, height: 422 }, 1, { width: 390, height: 844 })).toEqual({ width: 390, height: 844 });
    // Very large custom viewports are bounded at 1920px unless screen pixels demand more.
    expect(wantedSize({ width: 640, height: 320 }, 1, { width: 4000, height: 2000 })).toEqual({ width: 1920, height: 960 });
    expect(wantedSize({ width: 1280, height: 640 }, 2, { width: 4000, height: 2000 })).toEqual({ width: 2560, height: 1280 });
    expect(wantedSize({ width: 0, height: 0 }, 2, page)).toEqual({ width: 1, height: 1 });
    expect(sameSize({ width: 1, height: 2 }, { width: 1, height: 2 })).toBe(true);
    expect(sameSize({ width: 1, height: 2 }, { width: 2, height: 2 })).toBe(false);
    expect(sameSize(null, { width: 1, height: 2 })).toBe(false);
  });

  it("maps a point on the picture to the page's own pixels, kept inside the page", () => {
    const page = { width: 1280, height: 800 };
    const picture = { left: 100, top: 50, width: 640, height: 400 };
    expect(toPage(100, 50, picture, page)).toEqual({ x: 0, y: 0 });
    expect(toPage(420, 250, picture, page)).toEqual({ x: 640, y: 400 });
    expect(toPage(100.25, 50.25, picture, page)).toEqual({ x: 0.5, y: 0.5 });
    // Outside the picture (a drag that left it): at its edge.
    expect(toPage(0, 0, picture, page)).toEqual({ x: 0, y: 0 });
    expect(toPage(2000, 2000, picture, page)).toEqual({ x: 1279, y: 799 });
    expect(toPage(10, 10, { left: 0, top: 0, width: 0, height: 0 }, page)).toBeNull();
  });

  it("maps a tap through the phone's zoom", () => {
    const page = { width: 390, height: 844 };
    const fitted = { left: 0, top: 0, width: 195, height: 422 };
    // Zoomed twice, moved so the page's middle is at the screen's top left.
    const zoom = { scale: 2, x: -195, y: -422 };
    const onScreen = zoomed(fitted, zoom);
    expect(onScreen).toEqual({ left: -195, top: -422, width: 390, height: 844 });
    // The top left of the screen is now the middle of the page.
    expect(toPage(0, 0, onScreen, page)).toEqual({ x: 195, y: 422 });
  });

  it("keeps the zoom between one and four times, and the picture over its place", () => {
    const size = { width: 200, height: 400 };
    expect(keepZoom({ scale: 0.5, x: 30, y: 30 }, size)).toEqual(NO_ZOOM);
    expect(keepZoom({ scale: 9, x: 0, y: 0 }, size).scale).toBe(4);
    // Zoomed twice: it may move left and up by one size, no more, and not right or down.
    expect(keepZoom({ scale: 2, x: -500, y: 50 }, size)).toEqual({ scale: 2, x: -200, y: 0 });
  });

  it("zooms around the point between two fingers", () => {
    const size = { width: 200, height: 400 };
    // Fingers 50 apart around (100, 100), then 100 apart around the same point.
    const from = { ax: 75, ay: 100, bx: 125, by: 100 };
    const to = { ax: 50, ay: 100, bx: 150, by: 100 };
    const zoom = pinch(NO_ZOOM, from, to, size);
    expect(zoom.scale).toBe(2);
    // The point under the fingers (100, 100) stays under them.
    expect(100 * zoom.scale + zoom.x).toBe(100);
    expect(100 * zoom.scale + zoom.y).toBe(100);
    // Pinching in past the whole picture comes back to no zoom.
    expect(pinch(zoom, to, from, size).scale).toBe(1);
    expect(pinch(NO_ZOOM, from, from, size)).toEqual(NO_ZOOM);
  });
});

describe("the size switch", () => {
  it("names the three sizes and knows which the page has", () => {
    expect(SIZES.map(sizeLabel)).toEqual(["Desktop 1280 × 800", "Tablet 820 × 1180", "Phone 390 × 844"]);
    expect(sizeOf(null)).toBe("desktop");
    expect(sizeOf({ width: 1280, height: 800 })).toBe("desktop");
    expect(sizeOf({ width: 390, height: 844, mobile: true })).toBe("phone");
    // A phone's size without the phone's behaviour, or a size the AI chose: none of them.
    expect(sizeOf({ width: 390, height: 844, mobile: false })).toBeNull();
    expect(sizeOf({ width: 1000, height: 700 })).toBeNull();
  });
});

describe("keys", () => {
  it("sends letters, named keys and their modifiers to the page", () => {
    expect(keyInput(key({ key: "a" }), true)).toEqual({
      key: { key: "a", down: true, modifiers: { alt: false, ctrl: false, meta: false, shift: false } },
    });
    expect(keyInput(key({ key: "Enter" }), false)).toEqual({
      key: { key: "Enter", down: false, modifiers: { alt: false, ctrl: false, meta: false, shift: false } },
    });
    expect(keyInput(key({ key: "A", shiftKey: true }), true)).toMatchObject({ key: { key: "A", modifiers: { shift: true } } });
    // Ctrl+A (select all on the page) is the page's.
    expect(keyInput(key({ key: "a", ctrlKey: true }), true)).toMatchObject({ key: { key: "a", modifiers: { ctrl: true } } });
    expect(keyInput(key({ key: "ArrowLeft" }), true)).toMatchObject({ key: { key: "ArrowLeft" } });
    expect(keyInput(key({ key: "F5" }), true)).toMatchObject({ key: { key: "F5" } });
    expect(keyInput(key({ key: "é" }), true)).toMatchObject({ key: { key: "é" } });
  });

  it("leaves Octet's shortcuts to Octet", () => {
    for (const shortcut of [
      key({ key: "'", ctrlKey: true }),
      key({ key: "ä", code: "Quote", ctrlKey: true }),
      key({ key: "`", ctrlKey: true }),
      key({ key: "n", ctrlKey: true }),
      key({ key: "N", ctrlKey: true }),
      key({ key: "k", metaKey: true }),
      key({ key: "m", ctrlKey: true }),
      key({ key: ",", ctrlKey: true }),
      key({ key: "F6" }),
    ]) {
      expect(keyInput(shortcut, true), shortcut.key).toBe("octet");
    }
    expect(isBrowserShortcut(key({ key: "'", ctrlKey: true }))).toBe(true);
    expect(isBrowserShortcut(key({ key: "'", ctrlKey: true, shiftKey: true }))).toBe(false);
    expect(isBrowserShortcut(key({ key: "'" }))).toBe(false);
    // Shift+F6 and Ctrl+Shift+N are the page's.
    expect(isOctetShortcut(key({ key: "F6", shiftKey: true }))).toBe(false);
    expect(isOctetShortcut(key({ key: "N", ctrlKey: true, shiftKey: true }))).toBe(false);
  });

  it("respects customized and unassigned shortcuts in isOctetShortcut and isBrowserShortcut", () => {
    try {
      setShortcut("toggle_browser", null);
      expect(isBrowserShortcut(key({ key: "'", ctrlKey: true }))).toBe(false);
      expect(isOctetShortcut(key({ key: "'", ctrlKey: true }))).toBe(false);
      setShortcut("toggle_browser", "Alt+B");
      expect(isBrowserShortcut(key({ key: "b", altKey: true }))).toBe(true);
      expect(isOctetShortcut(key({ key: "b", altKey: true }))).toBe(true);
    } finally {
      resetAllShortcuts();
    }
  });

  it("does not take AltGr for Ctrl and Alt", () => {
    // `@` on a German keyboard: AltGr+Q, which Windows also reports as Ctrl+Alt.
    const at = key({ key: "@", ctrlKey: true, altKey: true, altGraph: true });
    expect(modifiersOf(at)).toEqual({ alt: false, ctrl: false, meta: false, shift: false });
    expect(keyInput(at, true)).toMatchObject({ key: { key: "@", modifiers: { ctrl: false, alt: false } } });
    // AltGr with the key that has a quote is a character, not the shortcut.
    expect(isBrowserShortcut(key({ key: "'", ctrlKey: true, altGraph: true }))).toBe(false);
    expect(isOctetShortcut(key({ key: "n", ctrlKey: true, altKey: true, altGraph: true }))).toBe(false);
  });

  it("sends nothing for a key it cannot say, or one of text being composed", () => {
    expect(keyInput(key({ key: "NumLock" }), true)).toBeNull();
    expect(keyInput(key({ key: "AudioVolumeUp" }), true)).toBeNull();
    expect(keyInput(key({ key: "F13" }), true)).toBeNull();
    expect(keyInput(key({ key: "a", isComposing: true }), true)).toBeNull();
    expect(keyInput(key({ key: "Process" }), true)).toBeNull();
    expect(keyInput(key({ key: "Dead" }), true)).toBeNull();
    expect(keyInput(key({ key: "a", keyCode: 229 }), true)).toBeNull();
    expect(isComposing(key({ key: "Unidentified" }))).toBe(true);
    expect(isComposing(key({ key: "a" }))).toBe(false);
  });

  it("knows a paste, which is neither Octet's nor a key for the page", () => {
    for (const paste of [
      key({ key: "v", ctrlKey: true }),
      key({ key: "V", ctrlKey: true, shiftKey: true }),
      key({ key: "v", metaKey: true }),
      key({ key: "м", code: "KeyV", ctrlKey: true }),
      key({ key: "Insert", shiftKey: true }),
    ]) {
      expect(isPasteKey(paste), paste.key).toBe(true);
      expect(keyInput(paste, true), paste.key).toBe("paste");
      expect(keyInput(paste, false), paste.key).toBe("paste");
    }
    // Not a paste: a plain v, AltGr+V, Ctrl+Alt+V, Insert alone, Ctrl+Insert (copy).
    for (const other of [
      key({ key: "v" }),
      key({ key: "v", ctrlKey: true, altKey: true, altGraph: true }),
      key({ key: "v", ctrlKey: true, altKey: true }),
      key({ key: "Insert" }),
      key({ key: "Insert", ctrlKey: true }),
    ]) {
      expect(isPasteKey(other), other.key).toBe(false);
    }
    // Copying out of the far page stays keys.
    expect(keyInput(key({ key: "c", ctrlKey: true }), true)).toMatchObject({ key: { key: "c", modifiers: { ctrl: true } } });
  });

  it("sends a paste as exactly one text input, only with control", () => {
    expect(pasted("s3cret", true)).toEqual({ send: [{ text: { text: "s3cret" } }], nudge: false });
    expect(pasted("two\nlines", true).send).toEqual([{ text: { text: "two\nlines" } }]);
    expect(pasted("", true)).toEqual({ send: [], nudge: false });
    expect(pasted(undefined, true)).toEqual({ send: [], nudge: false });
    expect(pasted("s3cret", false)).toEqual({ send: [], nudge: true });
    expect(pasted("", false)).toEqual({ send: [], nudge: false });
  });

  it("sends what a phone's keyboard typed as text, and Enter and Backspace as keys", () => {
    expect(phoneTyped("insertText", "hello", false)).toEqual([{ text: { text: "hello" } }]);
    expect(phoneTyped("insertText", "hello", true)).toEqual([]);
    expect(phoneTyped("insertLineBreak", null, false)).toEqual([{ key: { key: "Enter", down: true } }, { key: { key: "Enter", down: false } }]);
    expect(phoneTyped("insertText", "\n", false)).toEqual([{ key: { key: "Enter", down: true } }, { key: { key: "Enter", down: false } }]);
    expect(phoneTyped("deleteContentBackward", null, false)).toEqual([
      { key: { key: "Backspace", down: true } },
      { key: { key: "Backspace", down: false } },
    ]);
    expect(phoneTyped("deleteContentForward", null, false)[0]).toEqual({ key: { key: "Delete", down: true } });
    expect(phoneTyped("insertText", "", false)).toEqual([]);
    expect(phoneTyped("historyUndo", null, false)).toEqual([]);
  });
});

describe("the mouse", () => {
  it("names the buttons", () => {
    expect([0, 1, 2, 3].map(buttonOf)).toEqual(["left", "middle", "right", "none"]);
  });

  it("counts a double click as the browser does", () => {
    const clicks = new Clicks();
    expect(clicks.press(10, 10, "left", 0)).toBe(1);
    expect(clicks.press(12, 11, "left", 200)).toBe(2);
    expect(clicks.now()).toBe(2);
    expect(clicks.press(12, 11, "left", 400)).toBe(3);
    // Too late, too far, or another button: a new click.
    expect(clicks.press(12, 11, "left", 1000)).toBe(1);
    expect(clicks.press(40, 11, "left", 1100)).toBe(1);
    expect(clicks.press(40, 11, "right", 1200)).toBe(1);
  });

  it("turns the wheel's lines and pages into pixels", () => {
    expect(wheelPixels(100, 0, 800)).toBe(100);
    expect(wheelPixels(3, 1, 800)).toBe(120);
    expect(wheelPixels(1, 2, 800)).toBe(800);
  });
});

describe("the pacing of the pictures", () => {
  const frame = (seq: number): Frame => ({ thread: "t", tab: "t1", seq, width: 10, height: 10, jpeg: "" });

  it("acknowledges every picture and decodes one at a time", () => {
    const pacer = new Pacer();
    expect(pacer.receive(frame(1))).toEqual({ ack: 1, decode: frame(1) });
    // While 1 is decoded, 2 and 3 arrive: both acknowledged, only 3 waits.
    expect(pacer.receive(frame(2))).toEqual({ ack: 2, decode: null });
    expect(pacer.receive(frame(3))).toEqual({ ack: 3, decode: null });
    // 1 is ready; 3 is newer, but nothing was drawn yet: 1 is drawn (something shows), 3 goes next.
    expect(pacer.decoded(frame(1), 0)).toEqual({ draw: true, next: frame(3) });
    expect(pacer.decoded(frame(3), 10)).toEqual({ draw: true, next: null });
    expect(pacer.drawn()).toBe(3);
    expect(pacer.count).toEqual({ received: 3, drawn: 2, dropped: 1 });
  });

  it("drops a decoded picture when a newer one is waiting, unless nothing was drawn for a while", () => {
    const pacer = new Pacer(100);
    pacer.receive(frame(1));
    pacer.decoded(frame(1), 0);
    pacer.receive(frame(2));
    pacer.receive(frame(3));
    // 2 is ready 20 ms after the last picture drawn, and 3 is newer: 2 is dropped.
    expect(pacer.decoded(frame(2), 20)).toEqual({ draw: false, next: frame(3) });
    expect(pacer.decoded(frame(3), 30)).toEqual({ draw: true, next: null });
    pacer.receive(frame(4));
    pacer.receive(frame(5));
    // 4 is ready long after: drawn though 5 is waiting (a slow decoder still shows something).
    expect(pacer.decoded(frame(4), 500)).toEqual({ draw: true, next: frame(5) });
  });

  it("never draws an older picture, nor one that could not be decoded", () => {
    const pacer = new Pacer();
    pacer.receive(frame(5));
    pacer.decoded(frame(5), 0);
    expect(pacer.receive(frame(4))).toEqual({ ack: 4, decode: null });
    pacer.receive(frame(6));
    expect(pacer.decoded(frame(6), 10, false)).toEqual({ draw: false, next: null });
    expect(pacer.drawn()).toBe(5);
  });

  it("reads the base64 of a picture", () => {
    expect(Array.from(jpegBytes("/9j/") ?? [])).toEqual([0xff, 0xd8, 0xff]);
    expect(jpegBytes("not base64!")).toBeNull();
  });
});

describe("following", () => {
  const seen = { open: true, selected: true, hidden: false, away: false, tab: "t1" };
  it("follows only while the picture is really seen", () => {
    expect(follows(seen)).toBe(true);
    expect(follows({ ...seen, open: false })).toBe(false);
    expect(follows({ ...seen, selected: false })).toBe(false);
    expect(follows({ ...seen, hidden: true })).toBe(false);
    expect(follows({ ...seen, away: true })).toBe(false);
    expect(follows({ ...seen, tab: null })).toBe(false);
  });
});

describe("tabs", () => {
  const tabs: BrowserTab[] = [
    { id: "t1", url: "http://localhost:3000/", title: "Shop — home" },
    { id: "t2", url: "https://example.com/pricing", title: "" },
    { id: "t3", url: "about:blank", title: "", crashed: true },
  ];

  it("shows the tab the person chose, else the AI's, else the newest", () => {
    expect(shownTab(tabs, "t1", "t2")).toBe("t2");
    expect(shownTab(tabs, "t1", "gone")).toBe("t1");
    expect(shownTab(tabs, null, undefined)).toBe("t3");
    expect(shownTab([], "t1", "t1")).toBeNull();
  });

  it("draws every tab in the strip, also a single one, titled by its host", () => {
    expect(tabStrip(tabs.slice(0, 1), "t1", "t1").map((entry) => entry.title)).toEqual(["localhost:3000"]);
    const strip = tabStrip(tabs, "t1", "t2");
    expect(strip.map((entry) => [entry.id, entry.title, entry.ai, entry.shown, entry.crashed])).toEqual([
      ["t1", "localhost:3000", true, false, false],
      ["t2", "example.com", false, true, false],
      ["t3", "New tab", false, false, true],
    ]);
    // The whole title and address are its tooltip.
    expect(strip[0]!.full).toBe("Shop — home — http://localhost:3000/");
    expect(strip[1]!.full).toBe("https://example.com/pricing");
    expect(tabStrip([], null, null)).toEqual([]);
  });

  it("names a tab by its host, or New tab for an empty page", () => {
    expect(tabTitle({ title: "A very long title of a page that goes on", url: "https://docs.example.com/a/b?c" })).toBe("docs.example.com");
    expect(tabTitle({ title: "", url: "" })).toBe("New tab");
    expect(tabTitle({ title: "x", url: "about:blank" })).toBe("New tab");
    expect(tabTitle({ title: "", url: "http://[::1]:5173/" })).toBe("[::1]:5173");
  });
});

describe("addresses", () => {
  it("says the site of an address", () => {
    expect(siteOf("https://example.com/pricing")).toBe("example.com");
    expect(siteOf("http://localhost:3000/")).toBe("localhost:3000");
    expect(siteOf("not an address")).toBe("not an address");
  });

  it("says in one sentence how a page did not load", () => {
    expect(loadLine("loaded", "https://example.com")).toBeNull();
    expect(loadLine(undefined, "https://example.com")).toBeNull();
    // Stopped by the person (`browser_more`): never an error.
    expect(loadLine("stopped", "https://example.com")).toBeNull();
    expect(loadLine("timed_out", "https://example.com/a")).toBe("example.com is still loading.");
    expect(loadLine({ failed: { text: "net::ERR_CONNECTION_REFUSED" } }, "http://localhost:3000/")).toBe(
      "localhost:3000 could not be opened (net::ERR_CONNECTION_REFUSED).",
    );
    expect(loadLine({ failed: {} }, "http://localhost:3000/")).toBe("localhost:3000 could not be opened.");
  });
});

describe("what is offered to whom", () => {
  it("offers a device that may only look nothing but watching", () => {
    for (const control of ["ai", "person"] as const) {
      expect(offersFor(false, { control }, 0)).toEqual({ watch: true, takeOver: false, handBack: false, use: false, open: false });
    }
  });

  it("offers Take over while the AI has it, and the first page of the thread", () => {
    expect(offersFor(true, { control: "ai" }, 2)).toEqual({ watch: true, takeOver: true, handBack: false, use: false, open: false });
    expect(offersFor(true, null, 0)).toEqual({ watch: true, takeOver: true, handBack: false, use: false, open: true });
  });

  it("offers using it and handing back to the person who has it", () => {
    expect(offersFor(true, { control: "person" }, 1)).toEqual({ watch: true, takeOver: false, handBack: true, use: true, open: true });
  });

  it("shows the button when the engine has a browser, or the thread has tabs, never for an archived thread", () => {
    expect(browserButton({ capable: true, tabs: 0, archived: false })).toBe(true);
    expect(browserButton({ capable: false, tabs: 2, archived: false })).toBe(true);
    expect(browserButton({ capable: false, tabs: 0, archived: false })).toBe(false);
    expect(browserButton({ capable: true, tabs: 2, archived: true })).toBe(false);
  });
});

describe("the sentences", () => {
  it("says who has the browser by the Take over button, not by a line", () => {
    expect(takeButton(null, true)).toEqual({ label: "Take over", tooltip: AI_HAS, pressed: false, disabled: false });
    expect(takeButton({ control: "person" }, true)).toEqual({
      label: "Hand back",
      tooltip: "You are using this browser. Hand it back when the AI may use it. Click to hand it back.",
      pressed: true,
      disabled: false,
    });
    expect(takeButton({ control: "ai" }, false)).toEqual({ label: AI_HAS_LOOK, tooltip: AI_HAS_LOOK, pressed: false, disabled: true });
    expect(takeButton({ control: "person" }, false)).toEqual({ label: PERSON_HAS_LOOK, tooltip: PERSON_HAS_LOOK, pressed: true, disabled: true });
    expect(YOU_HAVE).toContain("Hand it back");
    expect(AI_HAS).toContain("Take over");
  });

  it("says what a page asks", () => {
    expect(askedLine({ text: "Delete this order?" })).toBe("The page is asking: Delete this order? The AI answers it, or take over.");
    expect(askedLine({ text: " " })).toBe("The page is asking: (no text) The AI answers it, or take over.");
    expect(dialogHeading("alert")).toBe("The page says");
    expect(dialogHeading("confirm")).toBe("The page asks you to confirm");
    expect(dialogHeading("prompt")).toBe("The page asks for an answer");
    expect(dialogHeading("beforeunload")).toBe("The page says");
  });

  it("says why a computer's browser cannot be shown", () => {
    expect(awayLine("Studio PC", "off")).toBe("Studio PC is off. Its browser shows again when it is on.");
    expect(awayLine("Studio PC", "unreachable")).toBe(
      "Studio PC cannot be reached right now. Its browser shows again by itself when it can be.",
    );
    expect(awayLine("Studio PC", "copy")).toContain("Connect keeps only the conversations.");
  });

  it("shows each state of the pane", () => {
    const when: PaneWhen = { away: null, known: true, tabs: 0, opening: false, refused: null, said: null, mayAct: true };
    expect(paneShows({ ...when, away: "Studio PC is off." })).toEqual({ kind: "away", text: "Studio PC is off." });
    expect(paneShows({ ...when, tabs: 1 })).toEqual({ kind: "page" });
    expect(paneShows({ ...when, opening: true })).toEqual({ kind: "starting", text: STARTING });
    expect(paneShows({ ...when, known: false })).toEqual({ kind: "loading", text: LOADING });
    expect(paneShows(when)).toEqual({ kind: "empty", text: EMPTY, why: "none", field: true });
    expect(paneShows({ ...when, mayAct: false })).toEqual({ kind: "empty", text: EMPTY_LOOK, why: "none", field: false });
    const none = "No browser was found on this computer (Microsoft Edge, Google Chrome or Chromium).";
    expect(paneShows({ ...when, refused: none })).toEqual({ kind: "empty", text: none, why: "refused", field: true });
    const died = "The browser stopped by itself, so this thread's tabs closed. Opening a page starts it again.";
    expect(paneShows({ ...when, said: died })).toEqual({ kind: "empty", text: died, why: "said", field: true });
    // The computer away goes before everything else; tabs before what was said.
    expect(paneShows({ ...when, away: "x", tabs: 2 }).kind).toBe("away");
    expect(paneShows({ ...when, tabs: 2, said: died }).kind).toBe("page");
  });
});

describe("the pane's width", () => {
  it("keeps the pane between 320 pixels and leaving the conversation 360", () => {
    expect(clampWidth(100, 1400)).toBe(320);
    expect(clampWidth(600, 1400)).toBe(600);
    expect(clampWidth(2000, 1400)).toBe(1040);
    expect(clampWidth(500, 500)).toBe(320);
  });
});

describe("the approval cards of the browser's tools", () => {
  it("knows the browser's tools under each program's naming", () => {
    expect(browserTool("mcp__octet__browser_open")).toBe("open");
    expect(browserTool("octet_browser_act")).toBe("act");
    expect(browserTool("octet.browser_evaluate")).toBe("script");
    expect(browserTool("browser_open")).toBe("open");
    expect(browserTool("Bash")).toBeNull();
    // Reading a page: its text, its console, waiting on it.
    expect(browserTool("mcp__octet__browser_snapshot")).toBe("read");
    expect(browserTool("browser_console")).toBe("read");
    expect(browserTool("octet.browser_wait_for")).toBe("read");
    // The rest of them never ask.
    for (const tool of ["browser_tabs", "browser_close", "browser_set", "mcp__octet__browser_tabs"]) {
      expect(browserTool(tool)).toBeNull();
    }
  });

  it("asks about reading a page as about opening one", () => {
    const read = browserAsk("read", "Read the page at docs.example.org", "https://docs.example.org/payments/checkout");
    expect(read).toEqual({
      question: "The AI wants to read a page",
      site: "docs.example.org",
      detail: "https://docs.example.org/payments/checkout",
      script: false,
      allow: "Allow docs.example.org",
      allowAll: "Allow every site in this thread",
    });
    // The site from the summary, when the detail holds no address.
    const fromSummary = browserAsk("read", "Read the page at other.test:8080", "");
    expect(fromSummary.site).toBe("other.test:8080");
    expect(fromSummary.allow).toBe("Allow other.test:8080");
  });

  it("says the site big, and what each answer allows", () => {
    const open = browserAsk("open", "Open example.com in the browser", "https://example.com/pricing");
    expect(open).toEqual({
      question: "The AI wants to open a page",
      site: "example.com",
      detail: "https://example.com/pricing",
      script: false,
      allow: "Allow example.com",
      allowAll: "Allow every site in this thread",
    });
    const act = browserAsk("act", "Click on localhost:3000", "http://localhost:3000/cart");
    expect(act.site).toBe("localhost:3000");
    expect(act.allow).toBe("Allow on localhost:3000");
    expect(act.allowAll).toBe("Allow on every site in this thread");
  });

  it("shows a script whole, and the site from the summary", () => {
    const script = browserAsk("script", "Run script in the page at localhost:3000", "document.title\n// and more");
    expect(script.script).toBe(true);
    expect(script.site).toBe("localhost:3000");
    expect(script.detail).toBe("document.title\n// and more");
    expect(script.allow).toBe("Run this script");
    expect(script.allowAll).toBe("Allow scripts on every site in this thread");
    // No site to be found: said plainly.
    expect(browserAsk("open", "Open a page", { url: 1 }).allow).toBe("Allow this site");
  });
});

describe("the bar", () => {
  const offers = (mayAct: boolean, control: "ai" | "person" | null, tabs: number) => offersFor(mayAct, control === null ? null : { control }, tabs);
  const when = (over: Partial<BarWhen> & { mayAct: boolean; control: "ai" | "person" | null; tabs: number }): BarWhen => ({
    shows: over.tabs > 0 ? "page" : "empty",
    newTab: false,
    offers: offers(over.mayAct, over.control, over.tabs),
    state: over.control === null ? null : { control: over.control },
    loading: false,
    blocked: false,
    machine: null,
    ...over,
  });

  it("lets the person who has the browser use all of it", () => {
    const bar = barState(when({ mayAct: true, control: "person", tabs: 2 }));
    expect(bar).toMatchObject({ nav: true, refresh: "refresh", field: "edit", fieldTitle: undefined, plus: true, look: null, stripTitle: undefined });
    expect(bar.take).toMatchObject({ label: "Hand back", pressed: true, disabled: false });
  });

  it("shows the AI's page to read while the AI has it, with Take over", () => {
    const bar = barState(when({ mayAct: true, control: "ai", tabs: 1 }));
    expect(bar).toMatchObject({ nav: false, refresh: "off", field: "read", fieldTitle: TAKE_OVER_TO_TYPE, plus: false, look: null });
    expect(bar.take).toMatchObject({ label: "Take over", pressed: false, disabled: false });
  });

  it("offers typing the thread's first page, and no Take over before there is a page", () => {
    const bar = barState(when({ mayAct: true, control: null, tabs: 0 }));
    expect(bar).toMatchObject({ nav: false, refresh: "off", field: "edit", plus: false, take: null });
    // While the computer's browser is being set up, nothing can be typed.
    expect(barState(when({ mayAct: true, control: null, tabs: 0, blocked: true })).field).toBe("off");
  });

  it("starts a new tab from the bar while the person has the browser", () => {
    const bar = barState(when({ mayAct: true, control: "person", tabs: 1, newTab: true }));
    expect(bar).toMatchObject({ nav: false, refresh: "off", field: "edit", plus: true });
  });

  it("gives a device that may only look one muted line and a button that only says who has it", () => {
    const bar = barState(when({ mayAct: false, control: "ai", tabs: 1, machine: "Studio PC" }));
    expect(bar).toMatchObject({ nav: false, refresh: "off", field: "read", fieldTitle: undefined, plus: false });
    expect(bar.look).toBe(lookOnlyLine("Studio PC"));
    expect(bar.take).toMatchObject({ label: AI_HAS_LOOK, disabled: true });
    expect(barState(when({ mayAct: false, control: null, tabs: 0 })).field).toBe("off");
  });

  it("names another computer in the strip's tooltip", () => {
    const bar = barState(when({ mayAct: true, control: "person", tabs: 1, machine: "Studio PC" }));
    expect(bar.stripTitle).toBe("On Studio PC");
    expect(bar.look).toBeNull();
  });

  it("has nothing to take while the computer cannot be reached", () => {
    const bar = barState(when({ mayAct: true, control: "person", tabs: 1, shows: "away", machine: "Studio PC" }));
    expect(bar).toMatchObject({ nav: false, field: "off", take: null, plus: false });
  });

  it("turns Refresh into a spinner while a page loads", () => {
    expect(barState(when({ mayAct: true, control: "person", tabs: 1, loading: true })).refresh).toBe("loading");
    expect(barState(when({ mayAct: true, control: null, tabs: 0, loading: true })).refresh).toBe("loading");
  });

  it("with browser_more, turns Refresh into Stop while the tab says its page loads, for the person who has it", () => {
    expect(barState(when({ mayAct: true, control: "person", tabs: 1, more: true, pageLoading: true })).refresh).toBe("stop");
    // Also while this window is waiting for it.
    expect(barState(when({ mayAct: true, control: "person", tabs: 1, more: true, pageLoading: true, loading: true })).refresh).toBe("stop");
    // The AI's page loading: the spinner, not to be clicked.
    expect(barState(when({ mayAct: true, control: "ai", tabs: 1, more: true, pageLoading: true })).refresh).toBe("loading");
    expect(barState(when({ mayAct: false, control: "person", tabs: 1, more: true, pageLoading: true })).refresh).toBe("loading");
    // Loaded: Refresh again; without browser_more the tab's word is not heard.
    expect(barState(when({ mayAct: true, control: "person", tabs: 1, more: true, pageLoading: false })).refresh).toBe("refresh");
    expect(barState(when({ mayAct: true, control: "person", tabs: 1, pageLoading: true })).refresh).toBe("refresh");
  });

  it("shows the camera only with browser_more, a page, and a window that saves files", () => {
    expect(barState(when({ mayAct: true, control: "person", tabs: 1, more: true, savesFiles: true })).shot).toBe(true);
    // Whoever has the browser, and on a device that may only look.
    expect(barState(when({ mayAct: true, control: "ai", tabs: 1, more: true, savesFiles: true })).shot).toBe(true);
    expect(barState(when({ mayAct: false, control: "ai", tabs: 1, more: true, savesFiles: true })).shot).toBe(true);
    // Not on the phone or the dev page, not without browser_more, not without a page.
    expect(barState(when({ mayAct: true, control: "person", tabs: 1, more: true, savesFiles: false })).shot).toBe(false);
    expect(barState(when({ mayAct: true, control: "person", tabs: 1, savesFiles: true })).shot).toBe(false);
    expect(barState(when({ mayAct: true, control: null, tabs: 0, more: true, savesFiles: true })).shot).toBe(false);
    expect(barState(when({ mayAct: true, control: "person", tabs: 1, newTab: true, more: true, savesFiles: true })).shot).toBe(false);
  });
});

describe("the \u22ee menu", () => {
  const servers = [{ port: 5173, program: "node", address: "http://localhost:5173/", label: "5173 (node)" }];
  const base: MoreWhen = {
    page: true,
    mayAct: true,
    offers: offersFor(true, { control: "person" }, 1),
    deviceBar: false,
    scheme: "light",
    kept: { show: true, on: false, forget: false },
    keptBusy: false,
    servers: [],
    serving: { list: true, open: true },
    machine: null,
  };
  const kinds = (when: MoreWhen) => moreMenu(when).map((group) => group.map((entry) => entry.kind));

  it("has the page, the sign-ins and this browser, in groups", () => {
    expect(kinds(base)).toEqual([["device", "appearance"], ["keep"], ["about"]]);
    expect(kinds({ ...base, kept: { show: true, on: true, forget: true }, servers, machine: "Studio PC" })).toEqual([
      ["device", "appearance"],
      ["keep", "forget", "servers"],
      ["machine", "about"],
    ]);
  });

  it("says whether the device bar is on and which appearance is chosen", () => {
    const [page] = moreMenu({ ...base, deviceBar: true, scheme: "dark" });
    expect(page).toEqual([
      { kind: "device", on: true },
      { kind: "appearance", chosen: "dark", disabled: false },
    ]);
  });

  it("offers the appearance only to the person who has the browser", () => {
    const [page] = moreMenu({ ...base, offers: offersFor(true, { control: "ai" }, 1) });
    expect(page).toContainEqual({ kind: "appearance", chosen: "light", disabled: true });
  });

  it("offers a device that may only look no switches, only what is true", () => {
    const when = { ...base, mayAct: false, offers: offersFor(false, { control: "ai" }, 1), kept: { show: false, on: true, forget: false }, servers, serving: { list: true, open: false } };
    expect(kinds(when)).toEqual([["servers"], ["about"]]);
    expect(moreMenu(when)[0]![0]).toEqual({ kind: "servers", servers, canOpen: false });
  });

  it("leaves the page's entries out without a page, and the sign-in switches while one is being switched", () => {
    expect(kinds({ ...base, page: false })).toEqual([["keep"], ["about"]]);
    const [, kept] = moreMenu({ ...base, keptBusy: true, kept: { show: true, on: true, forget: true } });
    expect(kept).toEqual([
      { kind: "keep", on: true, disabled: true },
      { kind: "forget", disabled: true },
    ]);
  });

  it("has no entry Octet cannot do", () => {
    const all = moreMenu({ ...base, servers, machine: "x" }).flat().map((entry) => entry.kind as string);
    for (const missing of ["hard_reload", "find", "devtools", "zoom", "window"]) expect(all).not.toContain(missing);
    // With `browser_more`: still no DevTools and no separate window.
    const more = moreMenu({ ...base, servers, machine: "x", more: true }).flat().map((entry) => entry.kind as string);
    for (const missing of ["devtools", "window"]) expect(more).not.toContain(missing);
  });

  it("with browser_more, starts with Find on page and Hard reload, and has T3 Code's Zoom row in a group of its own", () => {
    expect(kinds({ ...base, more: true, zoom: 125 })).toEqual([["find", "hard_reload", "device", "appearance"], ["zoom"], ["keep"], ["about"]]);
    const [page, zoom] = moreMenu({ ...base, more: true, zoom: 125 });
    expect(page!.slice(0, 2)).toEqual([
      { kind: "find", disabled: false },
      { kind: "hard_reload", disabled: false },
    ]);
    expect(zoom).toEqual([{ kind: "zoom", percent: 125, disabled: false }]);
    // Missing zoom: 100.
    expect(moreMenu({ ...base, more: true })[1]).toEqual([{ kind: "zoom", percent: 100, disabled: false }]);
  });

  it("disables find, hard reload and the zoom while the AI has the browser, and leaves them out for a device that may only look", () => {
    const ai = moreMenu({ ...base, more: true, offers: offersFor(true, { control: "ai" }, 1) });
    expect(ai[0]!.slice(0, 2)).toEqual([
      { kind: "find", disabled: true },
      { kind: "hard_reload", disabled: true },
    ]);
    expect(ai[1]).toEqual([{ kind: "zoom", percent: 100, disabled: true }]);
    const look = { ...base, more: true, mayAct: false, offers: offersFor(false, { control: "ai" }, 1) };
    expect(kinds(look).flat()).not.toContain("find");
    expect(kinds(look).flat()).not.toContain("zoom");
    // No page: none of them.
    expect(kinds({ ...base, more: true, page: false })).toEqual([["keep"], ["about"]]);
  });

  it("writes a server as T3 Code's row: the program, then host and port", () => {
    expect(serverRow(servers[0]!)).toEqual({ title: "node", description: "localhost:5173" });
    expect(serverRow({ ...servers[0]!, program: "" })).toEqual({ title: "Listening", description: "localhost:5173" });
  });
});

describe("appearance", () => {
  it("ticks what was chosen here, else what the page has", () => {
    expect(schemeShown("system", false, false)).toBe("system");
    expect(schemeShown("system", true, true)).toBe("system");
    // Changed since (by the AI, or another window): the page's own is ticked.
    expect(schemeShown("system", true, false)).toBe("dark");
    expect(schemeShown(null, true, false)).toBe("dark");
    expect(schemeShown(null, undefined, true)).toBe("light");
    expect(schemeShown("light", false, true)).toBe("light");
    expect(schemeShown("light", true, true)).toBe("dark");
  });

  it("makes System this device's own light or dark", () => {
    expect(schemeDark("system", true)).toBe(true);
    expect(schemeDark("system", false)).toBe(false);
    expect(schemeDark("dark", false)).toBe(true);
    expect(schemeDark("light", true)).toBe(false);
  });
});

describe("recently used", () => {
  it("is kept per computer and project, a thread without a project for itself", () => {
    expect(recentKey(null, "C:/code/shop", "th1")).toBe("octet.browserRecent.here.C:/code/shop");
    expect(recentKey("m2", "/home/a/shop", "th1")).toBe("octet.browserRecent.m2./home/a/shop");
    expect(recentKey(null, null, "th1")).toBe("octet.browserRecent.here.thread:th1");
  });

  it("puts an address opened first, once, and keeps eight", () => {
    let list: string[] = [];
    for (let at = 0; at < 10; at += 1) list = withRecent(list, `http://localhost:${3000 + at}/`);
    expect(list).toHaveLength(RECENT_MOST);
    expect(list[0]).toBe("http://localhost:3009/");
    expect(list).not.toContain("http://localhost:3000/");
    list = withRecent(list, "http://localhost:3005/");
    expect(list[0]).toBe("http://localhost:3005/");
    expect(list.filter((url) => url === "http://localhost:3005/")).toHaveLength(1);
  });

  it("lists web pages only", () => {
    expect(withRecent([], "about:blank")).toEqual([]);
    expect(withRecent([], "chrome://settings")).toEqual([]);
    expect(withRecent([], "https://example.com/a")).toEqual(["https://example.com/a"]);
  });

  it("removes one", () => {
    expect(withoutRecent(["https://a.test/", "https://b.test/"], "https://a.test/")).toEqual(["https://b.test/"]);
  });

  it("reads back only what is right, whatever was kept", () => {
    expect(recentFrom(null)).toEqual([]);
    expect(recentFrom("not json")).toEqual([]);
    expect(recentFrom('{"a":1}')).toEqual([]);
    expect(recentFrom('["https://a.test/", 7, "about:blank", "https://a.test/", "http://localhost:3000/x"]')).toEqual([
      "https://a.test/",
      "http://localhost:3000/x",
    ]);
    const many = JSON.stringify(Array.from({ length: 12 }, (_, at) => `https://s${at}.test/`));
    expect(recentFrom(many)).toHaveLength(RECENT_MOST);
  });

  it("writes an address without its scheme, as T3 Code's card", () => {
    expect(recentLabel("http://localhost:3000/")).toBe("localhost:3000");
    expect(recentLabel("https://example.com/docs/a?x=1#top")).toBe("example.com/docs/a?x=1#top");
  });
});
