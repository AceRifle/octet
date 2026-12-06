// The servers a thread's programs run, and *Keep me signed in here*, against
// the stand-in's pretend engine (`mockbrowser.ts`): the list in the empty pane
// and at the address bar, a thread on another computer, a device that may
// only look, the switch (asked first while tabs are open), and forgetting.
// The screens are drawn into text (no browser here): a drawing is the first paint.

import { describe, expect, it, vi } from "vitest";

import {
  aboutLines,
  FORGET,
  KEEP_TITLE,
  keptOffers,
  keptTold,
  moreMenu,
  offersFor,
  serverEntries,
  serverOffers,
  serverRow,
  SERVERS_EVERY_MS,
  switchAsk,
  type MoreEntry,
} from "./browser";
import { FORGOTTEN } from "./mockbrowser";
import { kindOf, openWithOthers, switches, until } from "./others.fixture";

vi.setConfig({ testTimeout: 20_000 });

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

interface ServerSwitch {
  browserServer(thread: string, port: number, program: string | false): string;
}
const pretend = () => (globalThis as unknown as { octetMock: ServerSwitch }).octetMock;

describe("what the pane makes of the servers and of the sign-ins kept", () => {
  it("lists each port once, in order, with its program, opened on the thread's own computer", () => {
    const entries = serverEntries([
      { port: 9229, program: "node" },
      { port: 5173, program: "node", since: "2026-11-20T10:00:00Z" },
      { port: 5173, program: "vite" },
      { port: 8000 },
      { port: 0, program: "nothing" },
    ]);
    expect(entries).toEqual([
      { port: 5173, program: "node", address: "http://localhost:5173/", label: "5173 (node)" },
      { port: 8000, program: "", address: "http://localhost:8000/", label: "8000" },
      { port: 9229, program: "node", address: "http://localhost:9229/", label: "9229 (node)" },
    ]);
    expect(serverEntries(null)).toEqual([]);
    expect(SERVERS_EVERY_MS).toBeLessThanOrEqual(5000);
  });

  it("offers Open only to a device that may act, and the switch only there", () => {
    expect(serverOffers(true, true, true)).toEqual({ list: true, open: true });
    expect(serverOffers(true, false, true)).toEqual({ list: true, open: false });
    expect(serverOffers(true, true, false)).toEqual({ list: true, open: false });
    expect(serverOffers(false, true, true)).toEqual({ list: false, open: false });
    expect(keptOffers(true, true, { kept: true, kept_any: true })).toEqual({ show: true, on: true, forget: true });
    expect(keptOffers(true, false, { kept: true, kept_any: true })).toEqual({ show: false, on: true, forget: false });
    expect(keptOffers(false, true, null)).toEqual({ show: false, on: false, forget: false });
    // The words, as they are to be said: the entry, the one line said once when it is switched on, and *About this browser*.
    expect(KEEP_TITLE).toBe("Keep me signed in here");
    expect(keptTold(null)).toBe("Sites you sign in to here now stay signed in for this project's threads that have this on, only on this computer.");
    expect(keptTold("Studio PC")).toContain("only on Studio PC.");
    expect(aboutLines(false, null).join(" ")).toContain("not your own");
    expect(aboutLines(false, null).join(" ")).toContain("none of your saved sign-ins, history or tabs");
    expect(aboutLines(false, null)[2]).toContain("clean");
    expect(aboutLines(true, "Studio PC")[0]).toContain("on Studio PC");
    expect(aboutLines(true, null)[2]).toContain("keeps its sign-ins");
    expect(FORGET).toBe("Forget these sign-ins");
    for (const keep of [true, false]) expect(switchAsk(keep).split(/[.!?](\s|$)/).filter((part) => part.trim() !== "").length).toBe(1);
  });
});

describe("the servers a thread runs", () => {
  it("are asked of this computer and shown in the empty pane with Open", async () => {
    const page = await openWithOthers();
    const { store } = page;
    expect(store.canListServers(store.getState(), "t1")).toBe(true);
    const servers = await store.loadBrowserServers("t1");
    expect(servers?.map((server) => [server.port, server.program])).toEqual([[5173, "node"]]);
    expect(page.asked.find(({ req }) => kindOf(req) === "browser_servers")?.machine ?? null).toBeNull();
    store.selectThread("t1");
    await until(() => store.getState().loaded["t1"] === true, "t1 was never loaded");
    await store.loadBrowser("t1");
    store.showBrowser(true);
    const text = await draw();
    // T3 Code's "Local servers" rows: the program, then host and port; a click opens it.
    expect(text).toContain("Local servers");
    expect(text).toMatch(/node localhost:5173/);
    expect(text).toContain("Open 5173 (node)");
    expect(text).toContain("Select a live local server to open it in this browser tab.");

    // Opening it opens the port on the thread's computer.
    expect(await store.openInBrowser("t1", serverEntries(servers)[0]!.address)).toBe(true);
    expect(store.browserOf(store.getState(), "t1").tabs.map((tab) => tab.url)).toEqual(["http://localhost:5173/"]);

    // A server that stops is gone at the next look.
    pretend().browserServer("t1", 5173, false);
    expect(await store.loadBrowserServers("t1")).toEqual([]);
    expect(store.localServersOf(store.getState(), "t1")).toEqual([]);
  });

  it("are shown at the address bar while a page is open", async () => {
    const page = await openWithOthers();
    const { store } = page;
    store.selectThread("t3");
    await until(() => store.getState().loaded["t3"] === true, "t3 was never loaded");
    await store.loadBrowser("t3");
    await store.loadBrowserServers("t3");
    store.showBrowser(true);
    const text = await draw();
    // They are in the ⋮ menu (drawn when it is opened): the button is there, the menu holds them.
    expect(text).toContain("Browser menu");
    const entries = serverEntries(store.localServersOf(store.getState(), "t3"));
    expect(entries.map((entry) => serverRow(entry))).toEqual([
      { title: "node", description: "localhost:3000" },
      { title: "node", description: "localhost:9229" },
    ]);
    const state = store.browserOf(store.getState(), "t3");
    const offers = offersFor(true, state.state, state.tabs.length);
    const menu = moreMenu({
      page: true,
      mayAct: true,
      offers,
      deviceBar: false,
      scheme: "light",
      kept: keptOffers(store.canKeepSignIns(store.getState(), "t3"), true, state.state),
      keptBusy: false,
      servers: entries,
      serving: serverOffers(store.canListServers(store.getState(), "t3"), true, offers.open),
      machine: null,
    }).flat();
    expect(menu.find((entry): entry is Extract<MoreEntry, { kind: "servers" }> => entry.kind === "servers")?.servers).toEqual(entries);
  });

  it("of a thread on another computer are asked of that computer", async () => {
    const page = await openWithOthers();
    const { store, mock } = page;
    const servers = await store.loadBrowserServers("s2");
    expect(servers?.map((server) => [server.port, server.program])).toEqual([[8080, "python3"]]);
    expect(page.asked.find(({ req }) => kindOf(req) === "browser_servers")?.machine).toBe(mock.MOCK_SERVER);
  });

  it("are listed without Open, and nothing of the sign-ins shown, on a device that may only look", async () => {
    const page = await openWithOthers();
    const { store } = page;
    switches().rights("look");
    await until(() => store.getState().connect?.rights === "look", "the rights never changed");
    // A look: allowed.
    expect((await store.loadBrowserServers("s2"))?.length).toBe(1);
    // Keeping sign-ins acts: refused by Server itself.
    expect(await store.keepSignedIn("s2", true)).toBe(false);
    expect(store.getState().browserProblem["s2"]).toBeTruthy();
    // With no tab, the empty pane: the list without Open, and no switch.
    pretend().browserServer("s1", 4000, "deno");
    await store.loadBrowserServers("s1");
    store.selectThread("s1");
    await until(() => store.getState().loaded["s1"] === true, "s1 was never loaded");
    await store.loadBrowser("s1");
    store.showBrowser(true);
    const text = await draw();
    expect(text).toMatch(/deno localhost:4000/);
    expect(text).not.toContain("Open 4000");
    expect(text).not.toContain("Select a live local server");
    expect(text).not.toContain(KEEP_TITLE);
    expect(text).toContain("only look");
  });
});

describe("Keep me signed in here", () => {
  it("is switched for a thread, kept for its project, and forgotten for every thread of it", async () => {
    const page = await openWithOthers();
    const { store } = page;
    expect(store.canKeepSignIns(store.getState(), "t1")).toBe(true);
    store.selectThread("t1");
    await until(() => store.getState().loaded["t1"] === true, "t1 was never loaded");
    await store.loadBrowser("t1");
    store.showBrowser(true);
    // The switch is in the ⋮ menu: offered, off, and nothing to forget yet.
    const menu = () => {
      const now = store.browserOf(store.getState(), "t1");
      return moreMenu({
        page: now.tabs.length > 0,
        mayAct: true,
        offers: offersFor(true, now.state, now.tabs.length),
        deviceBar: false,
        scheme: "light",
        kept: keptOffers(store.canKeepSignIns(store.getState(), "t1"), true, now.state),
        keptBusy: false,
        servers: [],
        serving: { list: false, open: false },
        machine: null,
      }).flat();
    };
    let text = await draw();
    expect(text).toContain("Browser menu");
    expect(text).not.toContain(FORGET);
    expect(menu()).toContainEqual({ kind: "keep", on: false, disabled: false });
    expect(menu().some((entry) => entry.kind === "forget")).toBe(false);

    // On, with no tab: nothing to ask.
    expect(await store.keepSignedIn("t1", true)).toBe(true);
    await until(() => store.browserOf(store.getState(), "t1").state?.kept === true, "the switch was not told");
    // A page opened: the project's sign-ins are kept from now on.
    expect(await store.openInBrowser("t1", "http://localhost:3000/")).toBe(true);
    await until(() => store.browserOf(store.getState(), "t1").state?.kept_any === true, "nothing was said kept");
    await store.loadBrowser("t2");
    expect(store.browserOf(store.getState(), "t2").state?.kept_any).toBe(true);
    expect(store.browserOf(store.getState(), "t2").state?.kept).toBe(false);
    await store.loadBrowser("t4");
    expect(store.browserOf(store.getState(), "t4").state?.kept_any).toBe(false);
    text = await draw();
    expect(text).toContain("Browser menu");
    expect(menu()).toContainEqual({ kind: "keep", on: true, disabled: false });
    expect(menu()).toContainEqual({ kind: "forget", disabled: false });

    // Forgotten: the tabs that used them close, with the reason; nothing is kept for the project any more.
    expect(await store.forgetSignIns("t1")).toBe(true);
    await until(() => store.browserOf(store.getState(), "t1").tabs.length === 0, "the tabs did not close");
    expect(store.browserOf(store.getState(), "t1").state?.said).toBe(FORGOTTEN);
    expect(store.browserOf(store.getState(), "t1").state?.kept_any).toBe(false);
    await until(() => store.browserOf(store.getState(), "t2").state?.kept_any === false, "t2 still shows sign-ins kept");
  });

  it("reopens a thread's open tabs at their addresses when switched", async () => {
    const page = await openWithOthers();
    const { store } = page;
    await store.loadBrowser("t3");
    const before = store.browserOf(store.getState(), "t3").tabs.map((tab) => tab.url);
    expect(before.length).toBe(2);
    expect(await store.keepSignedIn("t3", true)).toBe(true);
    await until(() => store.browserOf(store.getState(), "t3").state?.kept === true, "the switch was not told");
    expect(store.browserOf(store.getState(), "t3").tabs.map((tab) => tab.url)).toEqual(before);
    expect(page.asked.filter(({ req }) => kindOf(req) === "browser_keep").length).toBe(1);
    // Off again: the same tabs, where nothing is kept.
    expect(await store.keepSignedIn("t3", false)).toBe(true);
    await until(() => store.browserOf(store.getState(), "t3").state?.kept === false, "the switch was not told");
    expect(store.browserOf(store.getState(), "t3").tabs.map((tab) => tab.url)).toEqual(before);
  });
});
