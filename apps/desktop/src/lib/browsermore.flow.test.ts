// The browser's more (capability `browser_more`) against the stand-in's
// pretend browser: Stop while a page loads (a page opened that was stopped is
// no error), a hard reload, the zoom (and clicks divided by it, as the engine
// does), find on page with its count and its going round, a screenshot saved
// with T3 Code's notice, and an engine without the capability.

import { describe, expect, it, vi } from "vitest";

import { SHOT_SAVED } from "./browsermore";
import { TAKE_OVER_FIRST } from "./mockbrowser";
import { kindOf, openWithOthers, tick, until, type Page } from "./others.fixture";
import type { BrowserTab, Request } from "./types";

vi.setConfig({ testTimeout: 20_000 });

interface Pretend {
  browserPage(thread: string): string;
  browserSlow(thread: string): string;
  without(name: string | null): string;
}
const pretend = () => (globalThis as unknown as { octetMock: Pretend }).octetMock;

const tabOf = (page: Page, thread: string, tab: string): BrowserTab | undefined =>
  page.store.browserOf(page.store.getState(), thread).tabs.find((entry) => entry.id === tab);

const sent = (page: Page, from: number, kind: string): Request[] =>
  page.asked.slice(from).flatMap(({ req }) => (kindOf(req) === kind ? [req] : []));

async function personHas(page: Page, thread = "t3") {
  await page.store.loadBrowser(thread);
  await page.store.takeBrowser(thread, true);
  await until(() => page.store.browserOf(page.store.getState(), thread).state?.control === "person", "taking over was not told");
}

describe("the browser's more on this computer", () => {
  it("is offered by this computer's engine, not by Server's from before it", async () => {
    const page = await openWithOthers();
    const { store } = page;
    expect(store.canBrowseMore(store.getState(), "t3")).toBe(true);
    // Server's threads: an engine without `browser_more`.
    expect(store.canBrowseMore(store.getState(), "s2")).toBe(false);
  });

  it("says a page loads on its tab, and Stop stops it: what waited for it ends without an error", async () => {
    const page = await openWithOthers();
    const { store } = page;
    await personHas(page);
    // An address that keeps loading: the tab says so (Refresh is Stop then).
    const going = store.goInBrowser("t3", "t1", { address: { address: "http://localhost:3000/slow" } });
    await until(() => tabOf(page, "t3", "t1")?.loading === true, "the tab never said it loads");
    expect(tabOf(page, "t3", "t1")?.url).toBe("http://localhost:3000/slow");
    const from = page.asked.length;
    await store.stopBrowserPage("t3", "t1");
    expect(sent(page, from, "browser_go")).toEqual([{ browser_go: { thread: "t3", tab: "t1", go: { stop: {} } } }]);
    await going;
    expect(tabOf(page, "t3", "t1")?.loading).toBeUndefined();
    expect(store.getState().browserProblem["t3"]).toBeUndefined();

    // The AI's page loading: shown the same way.
    pretend().browserSlow("t3");
    await until(() => tabOf(page, "t3", "t1")?.loading === true, "the AI's loading page was not told");
    await store.stopBrowserPage("t3", "t1");
    await until(() => tabOf(page, "t3", "t1")?.loading !== true, "stopping was not told");
  });

  it("opens a page that was stopped while it loaded as an open tab, not as an error", async () => {
    const page = await openWithOthers();
    const { store } = page;
    // t1 has no page yet: the first one gives the person the browser.
    const opening = store.openInBrowser("t1", "http://localhost:5173/slow");
    await until(() => (store.browserOf(store.getState(), "t1").tabs[0]?.loading ?? false) === true, "the new tab never said it loads");
    const tab = store.browserOf(store.getState(), "t1").tabs[0]!.id;
    await store.stopBrowserPage("t1", tab);
    expect(await opening).toBe(true);
    expect(store.getState().browserProblem["t1"]).toBeUndefined();
    expect(store.getState().browserTab["t1"]).toBe(tab);
  });

  it("hard reloads, and refuses it, find and the zoom while the AI has the browser", async () => {
    const page = await openWithOthers();
    const { store } = page;
    await store.loadBrowser("t3");
    await store.goInBrowser("t3", "t1", { hard_reload: {} });
    expect(store.getState().browserProblem["t3"]).toBe(TAKE_OVER_FIRST);
    store.clearBrowserProblem("t3");
    expect(await store.findInBrowser("t3", "t1", "re", true, true)).toBeNull();
    expect(store.getState().browserProblem["t3"]).toBe(TAKE_OVER_FIRST);
    store.clearBrowserProblem("t3");
    await store.zoomBrowser("t3", 150);
    expect(store.getState().browserProblem["t3"]).toBe(TAKE_OVER_FIRST);

    await personHas(page);
    store.clearBrowserProblem("t3");
    const from = page.asked.length;
    await store.goInBrowser("t3", "t1", { hard_reload: {} });
    expect(sent(page, from, "browser_go")).toEqual([{ browser_go: { thread: "t3", tab: "t1", go: { hard_reload: {} } } }]);
    expect(store.getState().browserProblem["t3"]).toBeUndefined();
  });

  it("zooms to the engine's levels, left out of the state at 100, and clicks land where they were at 100%", async () => {
    const page = await openWithOthers();
    const { store } = page;
    await personHas(page);
    const zoom = () => store.browserOf(store.getState(), "t3").state?.zoom;
    await store.zoomBrowser("t3", 150);
    await until(() => zoom() === 150, "the zoom was not told");
    // Another number: the nearest level.
    await store.zoomBrowser("t3", 130);
    await until(() => zoom() === 125, "the nearest level was not taken");
    await store.zoomBrowser("t3", 100);
    await until(() => zoom() === undefined, "100 is not left out");
    expect(sent(page, 0, "browser_set").slice(-3)).toEqual([
      { browser_set: { thread: "t3", zoom: 150 } },
      { browser_set: { thread: "t3", zoom: 130 } },
      { browser_set: { thread: "t3", zoom: 100 } },
    ]);

    // At 200% a click sent as at 100% lands at half the place on the page (the engine divides).
    await store.zoomBrowser("t3", 200);
    await until(() => zoom() === 200, "the zoom was not told");
    store.browserInput("t3", "t1", { mouse: { action: "press", x: 700, y: 500, button: "left", clicks: 1 } });
    store.browserInput("t3", "t1", { mouse: { action: "release", x: 700, y: 500, button: "left", clicks: 1 } });
    await until(() => pretend().browserPage("t3").includes("click at 350, 250"), "the click did not land where it was at 100%");
  });

  it("finds on the page: a fresh search from the first match, next and previous going round, nothing as 0/0", async () => {
    const page = await openWithOthers();
    const { store } = page;
    await personHas(page);
    // "re" is four times on the pretend page: pRetend, pREview, pictuRE, heRE.
    expect(await store.findInBrowser("t3", "t1", "re", true, true)).toEqual({ matches: 4, current: 1 });
    const next = [];
    for (let step = 0; step < 4; step++) next.push((await store.findInBrowser("t3", "t1", "re", true, false))?.current);
    expect(next).toEqual([2, 3, 4, 1]);
    expect((await store.findInBrowser("t3", "t1", "re", false, false))?.current).toBe(4);
    // Case does not matter; a fresh search starts again at the first.
    expect(await store.findInBrowser("t3", "t1", "RE", true, true)).toEqual({ matches: 4, current: 1 });
    expect(await store.findInBrowser("t3", "t1", "zebra", true, true)).toEqual({ matches: 0, current: 0 });
    expect(await store.findInBrowser("t3", "t1", "", true, true)).toEqual({ matches: 0, current: 0 });
    const from = page.asked.length;
    store.stopFindingInBrowser("t3", "t1");
    await tick(50);
    expect(sent(page, from, "browser_find_stop")).toEqual([{ browser_find_stop: { thread: "t3", tab: "t1" } }]);
    expect(store.getState().browserProblem["t3"]).toBeUndefined();
  });

  it("saves a screenshot whoever has the browser, and says so with T3 Code's notice", async () => {
    const page = await openWithOthers();
    const { store } = page;
    await store.loadBrowser("t3");
    const save = vi.spyOn(page.api, "saveScreenshot");
    // The AI has the browser: a picture is still allowed.
    await store.takeBrowserShot("t3", "t1", "http://localhost:3000/");
    expect(save).toHaveBeenCalledTimes(1);
    const [name, png] = save.mock.calls[0]!;
    expect(name).toMatch(/^localhost-3000 \d{4}-\d{2}-\d{2} \d{2}\.\d{2}\.\d{2}\.png$/);
    expect(png.length).toBeGreaterThan(0);
    const notice = store.getState().toasts.at(-1)!;
    expect(notice).toMatchObject({ kind: "info", title: SHOT_SAVED, text: name });
    expect(notice.shot).toEqual({ path: `C:\\Users\\sam\\Pictures\\Octet\\${name}`, png });

    // The same name again: never over the first.
    save.mockClear();
    vi.useFakeTimers({ toFake: ["Date"], now: new Date(2026, 11, 1, 14, 5, 9) });
    try {
      await store.takeBrowserShot("t3", "t1", "http://localhost:3000/");
      await store.takeBrowserShot("t3", "t1", "http://localhost:3000/");
    } finally {
      vi.useRealTimers();
    }
    expect(save.mock.calls.map(([asked]) => asked)).toEqual(["localhost-3000 2026-12-01 14.05.09.png", "localhost-3000 2026-12-01 14.05.09.png"]);
    expect(store.getState().toasts.at(-1)!.shot?.path).toBe("C:\\Users\\sam\\Pictures\\Octet\\localhost-3000 2026-12-01 14.05.09 (2).png");
    expect(sent(page, 0, "browser_shot").length).toBe(3);
  });

  it("is not offered by an engine without it", async () => {
    const page = await openWithOthers();
    const { store } = page;
    pretend().without("browser_more");
    await until(() => !store.canBrowseMore(store.getState(), "t3"), "the capability did not go");
    await personHas(page);
    expect(await store.findInBrowser("t3", "t1", "re", true, true)).toBeNull();
    expect(store.getState().browserProblem["t3"]).toMatch(/unknown variant/);
    // Its tabs never say they load.
    void store.goInBrowser("t3", "t1", { reload: {} });
    await tick(100);
    expect(tabOf(page, "t3", "t1")?.loading).toBeUndefined();
    pretend().without(null);
  });
});
