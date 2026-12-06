// The browser pane against the stand-in's pretend browser (`mockbrowser.ts`):
// the tabs, the pictures and their acknowledgements, taking over, clicking and
// typing as the pretend page sees them, handing back, what is refused without
// control, a page's question, the browser stopping, a thread on another
// computer, a device that may only look, and the phone's layout. The screens
// are drawn into text (no browser here): a drawing is the first paint.

import { afterEach, describe, expect, it, vi } from "vitest";

import { AI_HAS, awayLine, DEVICE_BAR_KEY, EMPTY, EMPTY_TITLE, offersFor, pasted, paneShows, TAKE_OVER_TO_CHANGE, TAKE_OVER_TO_TYPE, YOU_HAVE, type PaneWhen } from "./browser";
import { awayKind } from "./machines";
import { FIRST_PAGE, TAKE_OVER_FIRST } from "./mockbrowser";
import { kindOf, openWithOthers, switches, tick, until, type Page } from "./others.fixture";
import { openPhone, outsideContract, type PhonePage } from "./phone.fixture";

vi.setConfig({ testTimeout: 20_000 });

interface BrowserSwitches {
  browserNone(none: boolean): string;
  browserStops(): string;
  browserAi(thread: string): string;
  browserDialog(thread: string, kind: string): string;
  browserPage(thread: string): string;
}
const pretend = () => (globalThis as unknown as { octetMock: BrowserSwitches }).octetMock;

/** What a person reads of the page: its text, and what hovering and a screen reader say. */
async function draw(): Promise<string> {
  vi.stubGlobal("self", globalThis);
  const React = await import("react");
  const { renderToString } = await import("react-dom/server");
  const html = renderToString(React.createElement((await import("../App")).App));
  const said = [...html.matchAll(/\b(?:title|aria-label|placeholder|alt|value)="([^"]*)"/g)].map((match) => match[1]);
  return [html.replace(/<!-- -->/g, "").replace(/<[^>]+>/g, " "), ...said]
    .join(" ")
    .replace(/&#x27;/g, "'")
    .replace(/&quot;/g, '"')
    .replace(/&amp;/g, "&")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/\s+/g, " ");
}

/** The tabs a pane follows are let go of after each test (the pretend browser stops sending). */
const following: { page: Page | PhonePage; thread: string; tab: string }[] = [];
afterEach(() => {
  for (const { page, thread, tab } of following.splice(0)) page.store.unfollowBrowser(thread, tab);
});

async function follow(page: Page | PhonePage, thread: string, tab: string, width = 640, height = 400) {
  const frames: { seq: number; width: number; height: number; jpeg: string; thread: string; tab: string }[] = [];
  const stop = page.store.onBrowserFrame((frame) => {
    if (frame.thread === thread && frame.tab === tab) frames.push(frame);
  });
  following.push({ page, thread, tab });
  expect(await page.store.followBrowser(thread, tab, width, height)).toBe(true);
  return { frames, stop };
}

const when = (page: Page | PhonePage, thread: string): PaneWhen => {
  const state = page.store.getState();
  const browser = page.store.browserOf(state, thread);
  const machine = page.store.machineOf(state, thread);
  const kind = machine !== undefined ? awayKind(machine) : null;
  return {
    away: kind !== null && machine !== undefined ? awayLine(machine.name, kind) : null,
    known: browser.heard === page.store.connectionOf(state, thread) && browser.heard !== 0,
    tabs: browser.tabs.length,
    opening: state.browserOpening[thread] === true,
    refused: browser.tabs.length === 0 ? (state.browserProblem[thread] ?? null) : null,
    said: browser.state?.said,
    mayAct: true,
  };
};

describe("the browser pane on this computer", () => {
  it("lists the thread's tabs and follows one: every picture acknowledged, the next only then", async () => {
    const page = await openWithOthers();
    const { store } = page;
    expect(store.canBrowse(store.getState(), "t3")).toBe(true);
    await store.loadBrowser("t3");
    const browser = store.browserOf(store.getState(), "t3");
    expect(browser.tabs.map((tab) => tab.url)).toEqual(["http://localhost:3000/", "http://localhost:3000/still"]);
    expect(browser.current).toBe("t1");
    expect(browser.state?.control).toBe("ai");
    expect(paneShows(when(page, "t3"))).toEqual({ kind: "page" });

    const { frames, stop } = await follow(page, "t3", "t1");
    await until(() => frames.length > 0, "no picture came");
    // Not acknowledged: no second one.
    await tick(200);
    expect(frames.length).toBe(1);
    expect(frames[0]!.width).toBeLessThanOrEqual(640);
    // Acknowledged: the next comes.
    store.ackBrowserFrame("t3", "t1", frames[0]!.seq);
    await until(() => frames.length > 1, "no second picture after the acknowledgement");
    expect(frames[1]!.seq).toBeGreaterThan(frames[0]!.seq);
    // A picture is never kept in the state.
    expect(JSON.stringify(store.getState())).not.toContain(frames[0]!.jpeg);
    stop();

    // Let go of: no more pictures, acknowledged or not.
    store.unfollowBrowser("t3", "t1");
    const count = frames.length;
    store.ackBrowserFrame("t3", "t1", frames[frames.length - 1]!.seq);
    await tick(150);
    expect(frames.length).toBe(count);
    expect(page.asked.filter(({ req }) => kindOf(req) === "browser_detach").length).toBe(1);
  });

  it("refuses clicks and keys until the person takes over, then the page sees them", async () => {
    const page = await openWithOthers();
    const { store } = page;
    await store.loadBrowser("t3");
    // Without control: refused, said, and nothing reached the page.
    store.browserInput("t3", "t1", { mouse: { action: "press", x: 10, y: 10, button: "left", clicks: 1 } });
    await until(() => store.getState().browserProblem["t3"] === TAKE_OVER_FIRST, "the refusal was not said");
    expect(pretend().browserPage("t3")).toContain("nothing yet");
    expect(offersFor(true, store.browserOf(store.getState(), "t3").state, 2)).toMatchObject({ takeOver: true, use: false });

    await store.takeBrowser("t3", true);
    await until(() => store.browserOf(store.getState(), "t3").state?.control === "person", "taking over was not told");
    expect(store.getState().browserProblem["t3"]).toBeUndefined();
    expect(offersFor(true, store.browserOf(store.getState(), "t3").state, 2)).toMatchObject({ handBack: true, use: true });

    // A click, a double click, a right click and typing.
    const press = (x: number, y: number, button: "left" | "right", clicks: number) => {
      store.browserInput("t3", "t1", { mouse: { action: "press", x, y, button, clicks } });
      store.browserInput("t3", "t1", { mouse: { action: "release", x, y, button, clicks } });
    };
    press(700, 500, "left", 1);
    await until(() => pretend().browserPage("t3").includes("click at 700, 500"), "the click never reached the page");
    press(700, 500, "left", 2);
    await until(() => pretend().browserPage("t3").includes("double click at 700, 500"), "the double click never reached the page");
    press(710, 520, "right", 1);
    await until(() => pretend().browserPage("t3").includes("right click at 710, 520"), "the right click never reached the page");
    for (const key of ["z", "q", "x", "w", "v"]) {
      store.browserInput("t3", "t1", { key: { key, down: true } });
      store.browserInput("t3", "t1", { key: { key, down: false } });
    }
    store.browserInput("t3", "t1", { text: { text: " wörd" } });
    await until(() => pretend().browserPage("t3").includes('typed "zqxwv wörd"'), "what was typed never reached the page");
    // What was typed is kept nowhere in the page's state.
    expect(JSON.stringify(store.getState())).not.toContain("zqxwv");

    await store.takeBrowser("t3", false);
    await until(() => store.browserOf(store.getState(), "t3").state?.control === "ai", "handing back was not told");
    store.browserInput("t3", "t1", { key: { key: "x", down: true } });
    await until(() => store.getState().browserProblem["t3"] === TAKE_OVER_FIRST, "typing after handing back was not refused");
    expect(pretend().browserPage("t3")).not.toContain("wördx");
  });

  it("pastes this device's clipboard text into the page with control, and keeps it nowhere", async () => {
    const page = await openWithOthers();
    const { store } = page;
    await store.loadBrowser("t3");
    const paste = (text: string) => {
      const { send, nudge } = pasted(text, store.browserOf(store.getState(), "t3").state?.control === "person");
      for (const input of send) store.browserInput("t3", "t1", input);
      return nudge;
    };
    // Without control: nothing is sent, the pane says how to take over.
    const before = page.asked.length;
    expect(paste("s3cret")).toBe(true);
    await tick(100);
    expect(page.asked.slice(before).filter(({ req }) => kindOf(req) === "browser_input")).toEqual([]);
    expect(pretend().browserPage("t3")).not.toContain("s3cret");

    await store.takeBrowser("t3", true);
    await until(() => store.browserOf(store.getState(), "t3").state?.control === "person", "taking over was not told");
    const from = page.asked.length;
    expect(paste("s3cret")).toBe(false);
    await until(() => pretend().browserPage("t3").includes('typed "s3cret"'), "the paste never reached the page");
    // Sent once, as text.
    const sent = page.asked.slice(from).filter(({ req }) => kindOf(req) === "browser_input");
    expect(sent.map(({ req }) => (req as { browser_input: { input: unknown } }).browser_input.input)).toEqual([{ text: { text: "s3cret" } }]);
    expect(JSON.stringify(store.getState())).not.toContain("s3cret");
  });

  it("sends moves of the pointer coalesced, and never repeats what was refused", async () => {
    const page = await openWithOthers();
    const { store } = page;
    await store.loadBrowser("t3");
    await store.takeBrowser("t3", true);
    const before = page.asked.length;
    for (let x = 0; x < 30; x++) store.browserInput("t3", "t1", { mouse: { action: "move", x, y: 5, button: "none" } });
    for (let i = 0; i < 10; i++) store.browserInput("t3", "t1", { wheel: { x: 5, y: 5, dx: 0, dy: 10 } });
    await tick(100);
    const sent = page.asked.slice(before).filter(({ req }) => kindOf(req) === "browser_input");
    // The first move goes at once; the others wait and only the newest is sent; the wheel's turns are added up.
    expect(sent.length).toBe(3);
    const last = sent.map(({ req }) => (req as { browser_input: { input: unknown } }).browser_input.input);
    expect(last[1]).toMatchObject({ mouse: { x: 29 } });
    expect(last[2]).toMatchObject({ wheel: { dy: 100 } });

    // A page that asks: what is done meanwhile is refused once, and not sent again.
    pretend().browserDialog("t3", "confirm");
    await until(() => (store.browserOf(store.getState(), "t3").state?.dialogs ?? []).length === 1, "the question was not told");
    const asked = page.asked.length;
    store.browserInput("t3", "t1", { key: { key: "a", down: true } });
    store.browserInput("t3", "t1", { key: { key: "b", down: true } });
    await until(() => (store.getState().browserProblem["t3"] ?? "").includes("Answer it first"), "the refusal was not said");
    await tick(100);
    expect(page.asked.slice(asked).filter(({ req }) => kindOf(req) === "browser_input").length).toBe(1);
  });

  it("answers a page's question with control", async () => {
    const page = await openWithOthers();
    const { store } = page;
    await store.loadBrowser("t3");
    await store.takeBrowser("t3", true);
    // The red button of the pretend page asks to confirm.
    store.browserInput("t3", "t1", { mouse: { action: "press", x: 60, y: 310, button: "left", clicks: 1 } });
    // Its release is refused while the page asks: not said (the question says it).
    store.browserInput("t3", "t1", { mouse: { action: "release", x: 60, y: 310, button: "left", clicks: 1 } });
    await until(() => (store.browserOf(store.getState(), "t3").state?.dialogs ?? []).length === 1, "the page asked nothing");
    await tick(100);
    expect(store.getState().browserProblem["t3"]).toBeUndefined();
    const dialog = store.browserOf(store.getState(), "t3").state!.dialogs![0]!;
    expect(dialog).toMatchObject({ tab: "t1", kind: "confirm" });
    await store.answerBrowserDialog("t3", "t1", true);
    await until(() => (store.browserOf(store.getState(), "t3").state?.dialogs ?? []).length === 0, "the answer was not told");
    expect(pretend().browserPage("t3")).toContain("answered OK");

    // A prompt, answered with text.
    pretend().browserDialog("t3", "prompt");
    await until(() => (store.browserOf(store.getState(), "t3").state?.dialogs ?? []).length === 1, "the prompt was not told");
    await store.answerBrowserDialog("t3", "t1", true, "1042");
    await until(() => pretend().browserPage("t3").includes('answered OK, "1042"'), "the prompt's answer never reached the page");

    // Without control it cannot be answered.
    pretend().browserDialog("t3", "alert");
    await store.takeBrowser("t3", false);
    await store.answerBrowserDialog("t3", "t1", true);
    expect(store.getState().browserProblem["t3"]).toBe(TAKE_OVER_FIRST);
  });

  it("opens the thread's first page and gives the browser to the person", async () => {
    const page = await openWithOthers();
    const { store } = page;
    await store.loadBrowser("t1");
    expect(paneShows(when(page, "t1"))).toMatchObject({ kind: "empty", why: "none", field: true });
    expect(offersFor(true, store.browserOf(store.getState(), "t1").state, 0)).toMatchObject({ open: true, use: false });
    const opening = store.openInBrowser("t1", "http://localhost:3000/");
    expect(paneShows(when(page, "t1")).kind).toBe("starting");
    expect(await opening).toBe(true);
    await until(() => store.browserOf(store.getState(), "t1").state?.control === "person", "the browser was not given to the person");
    const browser = store.browserOf(store.getState(), "t1");
    expect(browser.tabs.length).toBe(1);
    expect(browser.state?.control).toBe("person");
    expect(browser.state?.said).toBe(FIRST_PAGE);
    expect(store.getState().browserTab["t1"]).toBe(browser.tabs[0]!.id);

    // A page that did not load says so.
    expect(await store.openInBrowser("t1", "http://localhost:3000/refused")).toBe(true);
    expect(store.getState().browserProblem["t1"]).toBe("localhost:3000 could not be opened (net::ERR_CONNECTION_REFUSED).");
  });

  it("says when there is no browser, and when the browser stopped", async () => {
    const page = await openWithOthers();
    const { store } = page;
    await store.loadBrowser("t1");
    pretend().browserNone(true);
    expect(await store.openInBrowser("t1", "http://localhost:3000/")).toBe(false);
    const none = "No browser was found on this computer. Open the browser pane to download one.";
    expect(store.getState().browserProblem["t1"]).toBe(none);
    expect(paneShows(when(page, "t1"))).toMatchObject({ kind: "empty", why: "refused", text: none });
    pretend().browserNone(false);

    await store.loadBrowser("t3");
    expect(store.browserOf(store.getState(), "t3").tabs.length).toBe(2);
    pretend().browserStops();
    await until(() => store.browserOf(store.getState(), "t3").tabs.length === 0, "the tabs did not close");
    const shows = paneShows(when(page, "t3"));
    expect(shows).toMatchObject({ kind: "empty", why: "said" });
    expect(shows.kind === "empty" && shows.text).toBe(
      "The browser stopped by itself, so this thread's tabs closed. Opening a page starts it again.",
    );
  });

  it("draws the Browser button, the tabs, the bar and who has it", async () => {
    const page = await openWithOthers();
    const { store } = page;
    store.selectThread("t3");
    await until(() => store.getState().loaded["t3"] === true, "t3 was never loaded");
    await store.loadBrowser("t3");
    // The button is there before the pane opens (an icon, its words in the tooltip), with the count of tabs.
    let text = await draw();
    expect(text).toContain("Toggle browser (Ctrl+'), 2 tabs open");

    store.showBrowser(true);
    expect(store.getState().reviewing).toBe(false);
    // The device bar was switched on in this window (the \u22ee menu's *Show device toolbar*).
    const kept = new Map<string, string>([[DEVICE_BAR_KEY, "1"]]);
    vi.stubGlobal("localStorage", {
      getItem: (key: string) => kept.get(key) ?? null,
      setItem: (key: string, value: string) => void kept.set(key, value),
      removeItem: (key: string) => void kept.delete(key),
    });
    text = await draw();
    // Who has it is said by the Take over button (its tooltip), not by a line.
    expect(text).toContain(AI_HAS);
    expect(text).toContain("Take over");
    expect(text).not.toContain("Hand back");
    expect(text).not.toContain(YOU_HAVE);
    // Two tabs in the strip, titled by their host, with the AI's marked; the address is only read.
    expect(text).toContain("The AI's tab");
    expect(text).toContain("localhost:3000");
    expect(text).toContain("http://localhost:3000/still");
    expect(text).toContain(TAKE_OVER_TO_TYPE);
    expect(text).toContain("Search or enter URL");
    expect(text).toContain(TAKE_OVER_TO_CHANGE);
    expect(text).toContain("Browser menu");
    // No heading, no close button of the pane's own, no standing line.
    expect(text).not.toContain("Close the browser (its pages stay open)");

    await store.takeBrowser("t3", true);
    await until(() => store.browserOf(store.getState(), "t3").state?.control === "person", "taking over was not told");
    text = await draw();
    expect(text).toContain(YOU_HAVE);
    expect(text).toContain("Hand back");
    expect(text).toContain("Desktop");
    expect(text).not.toContain(TAKE_OVER_TO_CHANGE);
    expect(text).not.toContain(TAKE_OVER_TO_TYPE);
    expect(text).toContain("Close Shop — Products");
    expect(text).toContain("New tab");
    expect(text).toContain("Refresh");
    expect(text).toContain("The page: keys go to it. F6 takes you to the address bar.");
    vi.unstubAllGlobals();

    // The changes take the place of the browser: one side pane at a time.
    store.setReviewing(true);
    expect(store.getState().browsing).toBe(false);
    store.showBrowser(true);
    expect(store.getState().reviewing).toBe(false);
  });

  it("draws the empty pane as T3 Code's: the globe, No preview yet, one sentence, and the bar's field", async () => {
    const page = await openWithOthers();
    const { store } = page;
    store.selectThread("t1");
    await until(() => store.getState().loaded["t1"] === true, "t1 was never loaded");
    await store.loadBrowser("t1");
    store.showBrowser(true);
    const text = await draw();
    expect(text).toContain(EMPTY_TITLE);
    expect(text).toContain(EMPTY);
    expect(text).toContain("Search or enter URL");
    // The second field and its Open are gone; that it is not the person's browser is in *About this browser* (the \u22ee menu).
    expect(text).not.toContain("localhost:3000, or an address");
    expect(text).toContain("Browser menu");
    // With no page there is no tab to take: the strip's one tab closes the pane.
    expect(text).not.toContain(AI_HAS);
    expect(text).toContain("Close the browser (its pages stay open)");
  });

  it("draws the browser's approval cards with the site big and worded answers", async () => {
    const page = await openWithOthers();
    const { store } = page;
    store.selectThread("t9");
    await until(() => store.getState().loaded["t9"] === true, "t9 was never loaded");
    const text = await draw();
    expect(text).toContain("The AI wants to open a page");
    expect(text).toContain("example.com");
    expect(text).toContain("Allow example.com");
    expect(text).toContain("Allow every site in this thread");
    expect(text).toContain("The AI wants to run a script in the page");
    expect(text).toContain("Run this script");
    expect(text).toContain("Allow scripts on every site in this thread");
    expect(text).toContain("Deny");
  });

  it("has no button for an archived thread", async () => {
    const page = await openWithOthers();
    const { store } = page;
    // t7 is archived (and its engine has a browser): no button.
    store.selectThread("t7");
    await until(() => store.getState().threads["t7"]?.meta.archived === true && store.getState().loaded["t7"] === true, "t7 was never loaded");
    expect(store.canBrowse(store.getState(), "t7")).toBe(true);
    const text = await draw();
    expect(text).toContain("Try a faster rounding for the cart");
    expect(text).not.toContain("This thread's browser");
  });
});

describe("the browser of a thread on another computer", () => {
  it("is asked of that computer, and its pictures come from there", async () => {
    const page = await openWithOthers();
    const { store, mock } = page;
    await store.loadBrowser("s2");
    expect(page.asked.find(({ req }) => kindOf(req) === "browser_tabs")?.machine).toBe(mock.MOCK_SERVER);
    expect(store.browserOf(store.getState(), "s2").tabs.map((tab) => tab.url)).toEqual(["http://localhost:8080/still"]);
    const { frames, stop } = await follow(page, "s2", "t1");
    await until(() => frames.length > 0, "no picture came from Server");
    expect(page.asked.find(({ req }) => kindOf(req) === "browser_attach")?.machine).toBe(mock.MOCK_SERVER);
    stop();
  });

  it("says when that computer went away, and comes back by itself on the new connection", async () => {
    const page = await openWithOthers();
    const { store, mock } = page;
    await store.loadBrowser("s2");
    const before = store.connectionOf(store.getState(), "s2");
    expect(paneShows(when(page, "s2"))).toEqual({ kind: "page" });
    switches().server("unreachable");
    await until(() => awayKind(store.getState().machines[mock.MOCK_SERVER]!) !== null, "Server never went away");
    const away = paneShows(when(page, "s2"));
    expect(away.kind).toBe("away");
    expect(away.kind === "away" && away.text).toContain("Server cannot be reached right now.");
    switches().server("on");
    await until(() => awayKind(store.getState().machines[mock.MOCK_SERVER]!) === null, "Server never came back");
    await until(() => store.connectionOf(store.getState(), "s2") > before, "no new connection was counted");
    // The pane asks again (the thread view does, on every new connection), and it shows again.
    expect(paneShows(when(page, "s2")).kind).toBe("page");
    expect(when(page, "s2").known).toBe(false);
    await store.loadBrowser("s2");
    expect(when(page, "s2").known).toBe(true);
  });

  it("may only be watched from a device that may only look there", async () => {
    const page = await openWithOthers();
    const { store } = page;
    switches().rights("look");
    await until(() => store.getState().connect?.rights === "look", "the rights never changed");
    await store.loadBrowser("s2");
    const { frames, stop } = await follow(page, "s2", "t1");
    await until(() => frames.length > 0, "a device that may only look saw no picture");
    stop();
    expect(offersFor(false, store.browserOf(store.getState(), "s2").state, 1)).toEqual({
      watch: true,
      takeOver: false,
      handBack: false,
      use: false,
      open: false,
    });
    // Even asked, the engine refuses.
    await store.takeBrowser("s2", true);
    expect(store.getState().browserProblem["s2"]).toBeTruthy();
    expect(store.browserOf(store.getState(), "s2").state?.control).not.toBe("person");

    store.selectThread("s2");
    await until(() => store.getState().loaded["s2"] === true, "s2 was never loaded");
    store.showBrowser(true);
    const text = await draw();
    expect(text).toContain("The AI is using this browser.");
    expect(text).not.toContain("Take over to click and type yourself.");
    expect(text).not.toContain("Hand back");
    expect(text).toContain("only look");
  });
});

describe("the browser pane on a phone", () => {
  it("is a full screen with Back, takes the place of the terminal, and is on the back stack", async () => {
    const page = await openPhone();
    const { store } = page;
    // The phone layout is a width (a drawing is never narrow: what is drawn there is looked at in the preview).
    (window as unknown as { matchMedia: unknown }).matchMedia = () => ({ matches: true, addEventListener() {}, removeEventListener() {} });
    store.selectThread("s2");
    await until(() => store.getState().loaded["s2"] === true, "s2 was never loaded");
    await store.loadBrowser("s2");
    expect(store.browserOf(store.getState(), "s2").tabs.length).toBe(1);
    store.showTerminals("s2", true);
    store.showBrowser(true);
    expect(store.getState().terminalsShown["s2"]).toBeUndefined();
    const text = await draw();
    expect(text).toContain("The AI is using this browser. Take over to click and type yourself.");
    const { backStep } = await import("./back");
    expect(backStep(store.onScreen(store.getState(), true), false)).toBe("close-browser");
    store.takeStep("close-browser");
    expect(store.getState().browsing).toBe(false);

    await store.takeBrowser("s2", true);
    await until(() => store.browserOf(store.getState(), "s2").state?.control === "person", "taking over was not told");
    store.showBrowser(true);
    const using = await draw();
    expect(using).toContain("Keyboard");
    expect(outsideContract(page.used)).toEqual([]);
  });
});
