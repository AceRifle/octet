// Opening the app shows the thread it was on, also when that thread lives on
// another computer whose list arrives only after the page's first refresh has
// finished. Each case is a page of its own, against a stand-in of its own.

import { beforeEach, describe, expect, it, vi } from "vitest";

import type { Handlers } from "./bridge";
import type { ConnectInfo } from "./types";

type Store = typeof import("./store");
type Mock = typeof import("./mock");
interface Switches {
  server(to: "on" | "off" | "unreachable"): string;
  connect(to: "up" | "down"): string;
}

const switches = () => (globalThis as unknown as { octetMock: Switches }).octetMock;
const tick = (ms = 0) => new Promise<void>((resolve) => setTimeout(resolve, ms));

async function until(what: () => boolean, why: string): Promise<void> {
  for (let waited = 0; waited < 5000; waited += 20) {
    if (what()) return;
    await tick(20);
  }
  throw new Error(`Waited in vain: ${why}`);
}

/** What the page keeps between two openings of the app. */
let kept: Map<string, string>;

/**
 * Open the app anew, with what it kept. `before`: what is so before the page
 * starts (which computer is away). Resolves once the page's first refresh has
 * finished, and what is true about Connect then has been taken in.
 */
async function open(before: () => void = () => undefined): Promise<{ store: Store; mock: Mock }> {
  vi.resetModules();
  const mock = await import("./mock");
  const bridge = await import("./bridge");
  await bridge.backend();
  before();
  const store = await import("./store");
  await store.start();
  await until(() => store.getState().phase === "ready" && store.getState().connect !== null, "the page never was ready");
  // (What the first refresh starts on its way out has landed, too.)
  await tick(50);
  return { store, mock };
}

beforeEach(() => {
  kept = new Map();
  // The page is made for a browser: these are the few things of one it touches without a screen.
  vi.stubGlobal("location", { search: "" });
  vi.stubGlobal("window", {});
  vi.stubGlobal("document", { hidden: true });
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => kept.get(key) ?? null,
    setItem: (key: string, value: string) => void kept.set(key, value),
    removeItem: (key: string) => void kept.delete(key),
  });
});

/** The page in the phone layout from now on (the width the layout goes by). */
function narrow(): void {
  const list = { matches: true, addEventListener: () => undefined, removeEventListener: () => undefined };
  vi.stubGlobal("window", { matchMedia: () => list });
}

describe("in the phone layout, after Android stopped the app", () => {
  it("is open again, the list under it, when a thread was open on screen", async () => {
    narrow();
    let { store } = await open();
    await until(() => "t1" in store.getState().threads, "t1 never arrived");
    store.selectThread("t1");
    expect(kept.get("octet.threadOpen")).toBe("1");
    // Its changes were open too: the thread comes back, not them.
    store.setReviewing(true);

    ({ store } = await open());
    expect(store.getState().selected).toBe("t1");
    expect(store.getState().threadOpen).toBe(true);
    expect(store.getState().reviewing).toBe(false);
    // Back goes to the list.
    store.backToList();
    expect(store.getState().threadOpen).toBe(false);
    expect(kept.get("octet.threadOpen")).toBe("");
  });

  it("is the list, with the thread marked, when the person was on the list or in Settings", async () => {
    narrow();
    let { store } = await open();
    await until(() => "t1" in store.getState().threads, "t1 never arrived");
    store.selectThread("t1");
    store.backToList();

    ({ store } = await open());
    expect(store.getState().selected).toBe("t1");
    expect(store.getState().threadOpen).toBe(false);

    store.selectThread("t1");
    store.openSettings();
    expect(kept.get("octet.threadOpen")).toBe("");
    ({ store } = await open());
    expect(store.getState().threadOpen).toBe(false);
    expect(store.getState().view).toBe("chat");
  });

  it("is as before in the wide layout: the thread is shown and nothing more is written down", async () => {
    let { store } = await open();
    await until(() => "t1" in store.getState().threads, "t1 never arrived");
    store.selectThread("t1");
    expect(kept.has("octet.threadOpen")).toBe(false);
    ({ store } = await open());
    expect(store.getState().selected).toBe("t1");
    expect(store.getState().threadOpen).toBe(false);
    expect(kept.has("octet.threadOpen")).toBe(false);
  });
});

describe("the thread that was open last", () => {
  it("is opened again when its computer is reached only after the first refresh has finished", async () => {
    kept.set("octet.thread", "s1");
    // As in the real app: this window's connection to Connect is not up yet when the page starts.
    const { store, mock } = await open(() => switches().connect("down"));
    expect(store.getState().machines[mock.MOCK_SERVER]?.reach).toBe("down");
    expect(store.getState().threads.s1).toBeUndefined();
    expect(store.getState().selected).toBeNull();

    switches().connect("up");
    await until(() => store.getState().machines[mock.MOCK_SERVER]?.ready === true, "Server's lists never arrived");
    expect(store.getState().selected).toBe("s1");
    expect(store.getState().view).toBe("chat");
    await until(() => store.getState().loaded.s1 === true, "the thread was opened but never followed");
  });

  it("is opened again when the program tells of Connect in the order it really does", async () => {
    kept.set("octet.thread", "s1");
    vi.resetModules();
    const mock = await import("./mock");
    const api = await (await import("./bridge")).backend();
    // What the page is told is said by hand here, in the program's order.
    let heard: Handlers | null = null;
    const listen = api.listen.bind(api);
    api.listen = (given) => {
      heard = given;
      return listen(given);
    };
    // The app has only just started: this computer has joined, the connection is being made, nobody is listed yet.
    const really = api.connectInfo.bind(api);
    let connecting = true;
    api.connectInfo = async (): Promise<ConnectInfo> => {
      const now = await really();
      return connecting ? { ...now, state: "connecting", why: null, rights: null, machines: [] } : now;
    };
    const store = await import("./store");
    await store.start();
    await until(() => store.getState().phase === "ready" && store.getState().connect !== null, "the page never was ready");
    await tick(50);
    expect(store.getState().connect?.state).toBe("connecting");
    expect(store.getState().machines).toEqual({});
    expect(store.getState().selected).toBeNull();

    // Connected: the list arrives with Server not reached yet; then Server's
    // line is up, which is told before what Connect looks like now.
    const up = await really();
    connecting = false;
    const told = heard as Handlers | null;
    told!.connect({ ...up, machines: up.machines.map((machine) => (machine.here ? machine : { ...machine, reach: "down" })) });
    await tick(20);
    expect(store.getState().machines[mock.MOCK_SERVER]?.reach).toBe("down");
    told!.remoteConnected(mock.MOCK_SERVER, "0.3.0", false);
    told!.connect(up);
    await until(() => store.getState().machines[mock.MOCK_SERVER]?.ready === true, "Server's lists never arrived");
    expect(store.getState().selected).toBe("s1");
  });

  it("is opened again when its computer was switched off and comes on later", async () => {
    kept.set("octet.thread", "s2");
    const { store, mock } = await open(() => switches().server("off"));
    expect(store.getState().selected).toBeNull();
    switches().server("on");
    await until(() => store.getState().machines[mock.MOCK_SERVER]?.ready === true, "Server's lists never arrived");
    expect(store.getState().selected).toBe("s2");
  });

  it("is opened at once when it is a thread of this computer", async () => {
    kept.set("octet.thread", "t1");
    const { store } = await open(() => switches().server("off"));
    expect(store.getState().selected).toBe("t1");
  });

  it("is left alone when the person has opened another thread in the meantime", async () => {
    kept.set("octet.thread", "s1");
    const { store, mock } = await open(() => switches().server("off"));
    store.selectThread("t1");
    switches().server("on");
    await until(() => store.getState().machines[mock.MOCK_SERVER]?.ready === true, "Server's lists never arrived");
    await tick(50);
    expect(store.getState().selected).toBe("t1");
  });

  it("is left alone when the person has gone to a new thread in the meantime", async () => {
    kept.set("octet.thread", "s1");
    const { store, mock } = await open(() => switches().server("off"));
    store.newThread();
    switches().server("on");
    await until(() => store.getState().machines[mock.MOCK_SERVER]?.ready === true, "Server's lists never arrived");
    await tick(50);
    expect(store.getState().selected).toBeNull();
    expect(store.getState().threads.s1).toBeDefined();
  });

  it("is left alone when the person has started a thread in the meantime", async () => {
    kept.set("octet.thread", "s1");
    const { store, mock } = await open(() => switches().server("off"));
    store.chooseProject("C:\\Users\\sam\\Projects\\shop");
    expect(await store.send("Something else first")).toBe(true);
    const started = store.getState().selected!;
    expect(started).not.toBeNull();
    switches().server("on");
    await until(() => store.getState().machines[mock.MOCK_SERVER]?.ready === true, "Server's lists never arrived");
    await tick(50);
    expect(store.getState().selected).toBe(started);
  });

  // What was wrong: a thread that was started in this window (not clicked on
  // in the list) was never written down as the one on screen.
  it("is a thread that was started in this window, on another computer or on this one", async () => {
    let { store, mock } = await open();
    await until(() => store.getState().machines[mock.MOCK_SERVER]?.ready === true, "Server's lists never arrived");
    store.newThread();
    expect(kept.get("octet.thread")).toBe("");
    store.chooseRunsOn(mock.MOCK_SERVER);
    store.chooseProject("/home/sam/projects/scratch");
    expect(await store.send("Hello from the PC")).toBe(true);
    const there = store.getState().selected!;
    expect(store.getState().home[there]).toBe(mock.MOCK_SERVER);
    expect(kept.get("octet.thread")).toBe(there);

    store.newThread();
    store.chooseRunsOn(null);
    store.chooseProject("C:\\Users\\sam\\Projects\\shop");
    expect(await store.send("And one here")).toBe(true);
    const here = store.getState().selected!;
    expect(here in store.getState().home).toBe(false);
    expect(kept.get("octet.thread")).toBe(here);

    // The app is closed and opened again: it shows a thread that is there. (The
    // stand-in starts afresh, so its own thread stands in for the one started.)
    kept.set("octet.thread", "s3");
    ({ store, mock } = await open());
    await until(() => store.getState().machines[mock.MOCK_SERVER]?.ready === true, "Server's lists never arrived");
    expect(store.getState().selected).toBe("s3");
  });
});
