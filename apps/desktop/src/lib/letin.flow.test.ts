// Letting devices into Connect, played through the page's own store against
// the stand-in (`mock.ts`): this computer joins and waits, then is let in,
// refused, or nobody lets it in in time; Cancel; devices that ask while the
// app runs, one dialog at a time, Escape, a request that goes away, the
// notification; how new devices come in; an older Connect; the phone.

import { beforeEach, describe, expect, it, vi } from "vitest";

import { asksOf, dialogAsk, gateWords, refusedWords, triesWords, waitingCode } from "./letin";
import { openPhone, outsideContract } from "./phone.fixture";

type Store = typeof import("./store");
interface Switches {
  approval(on: boolean): string;
  public(on: boolean): string;
  letMeIn(): string;
  refuseMe(): string;
  tooLate(): string;
  asks(how?: "everything" | "look" | "raise", name?: string): string;
  askGone(name?: string): string;
  tries(day: number, from?: string): string;
  oldHub(old: boolean): string;
  hub(here: boolean): string;
  rights(to: "everything" | "look"): string;
  attention(): string;
}

const switches = () => (globalThis as unknown as { octetMock: Switches }).octetMock;
const tick = (ms = 0) => new Promise<void>((resolve) => setTimeout(resolve, ms));
const LINK = "octet://join/eyJhIjoid3NzOi8vc2VydmVyIn0";
const NOT_LET_IN = "This device was not let in.";
const TOO_LATE = "Nobody let this device in within ten minutes. Ask for a new pairing link.";

async function until(what: () => boolean, why: string): Promise<void> {
  for (let waited = 0; waited < 5000; waited += 20) {
    if (what()) return;
    await tick(20);
  }
  throw new Error(`Waited in vain: ${why}`);
}

/** The page anew against a stand-in of its own (`search`: the address's query). */
async function open(search = ""): Promise<Store> {
  vi.stubGlobal("location", { search });
  vi.resetModules();
  await import("./mock");
  const bridge = await import("./bridge");
  await bridge.backend();
  const store = await import("./store");
  await store.start();
  await until(() => store.getState().phase === "ready" && store.getState().connect !== null, "the page never was ready");
  await tick(50);
  return store;
}

beforeEach(() => {
  const kept = new Map<string, string>();
  vi.stubGlobal("window", {});
  // (Not in front: the notification is shown.)
  vi.stubGlobal("document", { hidden: true });
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => kept.get(key) ?? null,
    setItem: (key: string, value: string) => void kept.set(key, value),
    removeItem: (key: string) => void kept.delete(key),
  });
});

describe("this computer joins a Connect where new devices have to be let in", () => {
  it("waits with its code, and goes on by itself once it is let in", async () => {
    const store = await open("?alone");
    switches().approval(true);
    expect(await store.joinConnect(LINK, "Desk")).toBeNull();
    const code = waitingCode(store.getState().connect);
    expect(code).toMatch(/^[A-Z0-9]{4}-[A-Z0-9]{4}$/);
    expect(store.getState().connect?.state).toBe("waiting");
    // Nothing of the Connect yet.
    expect(store.getState().connect?.machines).toEqual([]);
    await expect(store.loadDevices()).rejects.toThrow("This device has not been let in yet.");

    switches().letMeIn();
    await until(() => store.getState().connect?.state === "up", "it never came in");
    expect(waitingCode(store.getState().connect)).toBeNull();
    expect(store.getState().connect?.joined?.name).toBe("Desk");
    expect((await store.loadDevices()).find((one) => one.name === "Desk")?.waiting ?? null).toBeNull();
  });

  it("is back at the join screen with Connect's sentence when it is refused, and when nobody let it in in time", async () => {
    const store = await open("?alone");
    switches().approval(true);
    await store.joinConnect(LINK, "Desk");
    switches().refuseMe();
    await until(() => store.getState().connect?.joined === null, "it was never turned away");
    expect(refusedWords(store.getState().connect)).toBe(NOT_LET_IN);
    // Joining again: not said any more, and it waits again.
    expect(await store.joinConnect(LINK, "Desk")).toBeNull();
    expect(refusedWords(store.getState().connect)).toBeNull();
    expect(waitingCode(store.getState().connect)).not.toBeNull();
    switches().tooLate();
    await until(() => store.getState().connect?.joined === null, "it was never turned away");
    expect(refusedWords(store.getState().connect)).toBe(TOO_LATE);
  });

  it("forgets that Connect here with Cancel, and says nothing was refused", async () => {
    const store = await open("?alone");
    switches().approval(true);
    await store.joinConnect(LINK, "Desk");
    expect(await store.leaveConnect()).toBeNull();
    const connect = store.getState().connect;
    expect(connect?.joined).toBeNull();
    expect(refusedWords(connect)).toBeNull();
  });
});

describe("a device asks to come in while the app runs", () => {
  it("is shown in one dialog at a time, the first first; Escape puts it aside; a request that goes away goes", async () => {
    const store = await open();
    switches().asks("everything", "Sam's laptop");
    switches().asks("look", "Hall tablet");
    await until(() => asksOf(store.getState().connect).length === 2, "they never asked");
    const asks = asksOf(store.getState().connect);
    const first = asks[0]!;
    const second = asks[1]!;
    expect(dialogAsk(store.getState())?.name).toBe("Sam's laptop");
    // Escape: the next one, and the first still waits in the list.
    store.putAskAside(first);
    expect(dialogAsk(store.getState())?.name).toBe("Hall tablet");
    const listed = await store.loadDevices();
    expect(listed.slice(-2).map((one) => [one.name, one.waiting?.code])).toEqual([
      ["Sam's laptop", first.code],
      ["Hall tablet", second.code],
    ]);
    // The second one goes away (decided elsewhere): its dialog with it; none is left to show.
    switches().askGone("Hall tablet");
    await until(() => asksOf(store.getState().connect).length === 1, "it never went");
    expect(dialogAsk(store.getState())).toBeNull();
    // Let in from the list: it does not ask any more, and what was put aside is forgotten.
    const after = await store.letIn(first.device);
    expect(after.find((one) => one.id === first.device)?.waiting ?? null).toBeNull();
    await until(() => asksOf(store.getState().connect).length === 0, "it still asks");
    expect(store.getState().askAside).toEqual([]);
  });

  it("is refused from the dialog, and the next one is shown", async () => {
    const store = await open();
    switches().asks("everything", "Sam's laptop");
    switches().asks("everything", "Spare PC");
    await until(() => asksOf(store.getState().connect).length === 2, "they never asked");
    const first = dialogAsk(store.getState())!;
    const left = await store.refuseDevice(first.device);
    expect(left.some((one) => one.id === first.device)).toBe(false);
    await until(() => dialogAsk(store.getState())?.name === "Spare PC", "the next one was never shown");
    // Deciding again on one that does not wait: Connect's sentence.
    await expect(store.letIn(first.device)).rejects.toThrow("No device is waiting to be let in");
  });

  it("says so in the app's notification while the window is not in front, and not while it is", async () => {
    const store = await open();
    switches().asks("everything", "Sam's laptop");
    await until(() => asksOf(store.getState().connect).length === 1, "it never asked");
    await tick(20);
    expect(switches().attention()).toBe("Sam's laptop wants to come in.");
    switches().asks("raise");
    await until(() => asksOf(store.getState().connect).length === 2, "it never asked");
    await tick(20);
    expect(switches().attention()).toBe("Sam's laptop wants to come in.\nKitchen tablet wants to be let do everything.");
    // In front: the dialog alone.
    vi.stubGlobal("document", { hidden: false, hasFocus: () => true });
    switches().asks("look", "Hall tablet");
    await until(() => asksOf(store.getState().connect).length === 3, "it never asked");
    await tick(20);
    expect(switches().attention().split("\n")).toHaveLength(2);
    // Notifications switched off: none either.
    vi.stubGlobal("document", { hidden: true });
    await store.changeSettings({ notifications: false });
    switches().asks("everything", "Spare PC");
    await until(() => asksOf(store.getState().connect).length === 4, "it never asked");
    await tick(20);
    expect(switches().attention().split("\n")).toHaveLength(2);
  });

  it("shows no dialog while Add a device is open (it shows the request itself)", async () => {
    const store = await open();
    store.pairingShown(true);
    switches().asks("everything", "Sam's laptop");
    await until(() => asksOf(store.getState().connect).length === 1, "it never asked");
    expect(dialogAsk(store.getState())).toBeNull();
    store.pairingShown(false);
    expect(dialogAsk(store.getState())?.name).toBe("Sam's laptop");
  });

  it("is never told to a device that may only look", async () => {
    const store = await open();
    switches().rights("look");
    switches().asks("everything", "Sam's laptop");
    await tick(50);
    expect(asksOf(store.getState().connect)).toEqual([]);
    expect(dialogAsk(store.getState())).toBeNull();
    expect(switches().attention()).toBe("No notification was shown.");
  });

  it("is the same in the phone layout", async () => {
    const list = { matches: true, addEventListener: () => undefined, removeEventListener: () => undefined };
    vi.stubGlobal("window", { matchMedia: () => list });
    const store = await open();
    switches().asks("everything", "Sam's laptop");
    await until(() => dialogAsk(store.getState()) !== null, "it never asked");
    expect(dialogAsk(store.getState())?.name).toBe("Sam's laptop");
  });
});

describe("how new devices come in, in Settings → Connect", () => {
  it("is said on a joined computer Connect does not run on, as Connect tells it, with the refused tries", async () => {
    const store = await open();
    switches().tries(7, "203.0.113.9");
    expect(store.getState().connect?.hub).toBe(false);
    let gate = await store.loadGate();
    expect(gateWords(gate)).toBe("New devices are in as soon as they use their pairing link.");
    expect(triesWords(gate)).toMatch(/^Refused tries in the last day: 7 \(the last one \d\d:\d\d from 203\.0\.113\.9\)$/);
    // Changed at Connect while connected: the page hears it, and asks again.
    switches().approval(true);
    await until(() => store.getState().connect?.letting_in?.approval === true, "it was never told");
    expect(gateWords(await store.loadGate())).toBe("New devices have to be let in after they use their pairing link.");
    switches().public(true);
    await until(() => store.getState().connect?.letting_in?.public === true, "it was never told");
    expect(gateWords(await store.loadGate())).toBe("Connect is on a public address, so new devices always have to be let in.");
  });

  it("is said on the computer Connect runs on, with the refused tries", async () => {
    const store = await open();
    switches().tries(7, "203.0.113.9");
    switches().hub(true);
    let gate = await store.loadGate();
    expect(gateWords(gate)).toBe("New devices are in as soon as they use their pairing link.");
    expect(triesWords(gate)).not.toBeNull();
    switches().approval(true);
    expect(gateWords(await store.loadGate())).toBe("New devices have to be let in after they use their pairing link.");
    switches().public(true);
    expect(gateWords(await store.loadGate())).toBe("Connect is on a public address, so new devices always have to be let in.");
    // No tries: nothing about them.
    switches().tries(0);
    expect(triesWords(await store.loadGate())).toBeNull();
  });
});

describe("with an older Connect", () => {
  it("shows no dialog and no lines, and no error", async () => {
    const store = await open();
    switches().oldHub(true);
    // (Elsewhere as on the computer it runs on.)
    let gate = await store.loadGate();
    expect([gateWords(gate), triesWords(gate)]).toEqual([null, null]);
    switches().hub(true);
    switches().asks("everything", "Sam's laptop");
    await tick(50);
    expect(dialogAsk(store.getState())).toBeNull();
    gate = await store.loadGate();
    expect([gateWords(gate), triesWords(gate)]).toEqual([null, null]);
    // (The preview's notice of a new Claude Code is no error, and is about something else.)
    expect(store.getState().toasts.filter((entry) => entry.provider === undefined)).toEqual([]);
  });

  it("and an older program, says nothing either", async () => {
    const store = await open();
    const bridge = await import("./bridge");
    const api = await bridge.backend();
    api.connectGate = async () => {
      throw new Error("Command connect_gate not found");
    };
    api.connectLetIn = async () => {
      throw new Error("Command connect_let_in not found");
    };
    expect(await store.loadGate()).toBeNull();
    await expect(store.letIn("d_x")).rejects.toThrow("Octet Connect needs a newer version of Octet");
  });
});

describe("the phone", () => {
  it("waits after it scanned the code, and goes on once it is let in", async () => {
    const page = await openPhone("?phone&alone");
    switches().approval(true);
    expect(await page.store.joinConnect(LINK, "Sam's phone")).toBeNull();
    expect(waitingCode(page.store.getState().connect)).toMatch(/^[A-Z0-9]{4}-[A-Z0-9]{4}$/);
    switches().letMeIn();
    await until(() => page.store.getState().connect?.state === "up", "it never came in");
    expect(waitingCode(page.store.getState().connect)).toBeNull();
    expect(outsideContract(page.used)).toEqual([]);
  });

  it("is back at the pairing screen with why when it is refused", async () => {
    const page = await openPhone("?phone&alone");
    switches().approval(true);
    await page.store.joinConnect(LINK, "Sam's phone");
    switches().refuseMe();
    await until(() => page.store.getState().connect?.joined === null, "it was never turned away");
    expect(refusedWords(page.store.getState().connect)).toBe(NOT_LET_IN);
  });

  it("says how new devices come in under Address, as Connect tells it", async () => {
    const page = await openPhone();
    expect(page.store.getState().connect?.hub).toBe(false);
    expect(gateWords(await page.store.loadGate())).toBe("New devices are in as soon as they use their pairing link.");
    switches().approval(true);
    await until(() => page.store.getState().connect?.letting_in?.approval === true, "it was never told");
    expect(gateWords(await page.store.loadGate())).toBe("New devices have to be let in after they use their pairing link.");
    // An older Connect says nothing of it: nothing is shown.
    switches().oldHub(true);
    await until(() => (page.store.getState().connect?.letting_in ?? null) === null, "it still says it");
    expect(gateWords(await page.store.loadGate())).toBeNull();
    expect(outsideContract(page.used)).toEqual([]);
  });

  it("lets a device in, without a notification of its own", async () => {
    const page = await openPhone();
    switches().asks("everything", "Sam's laptop");
    await until(() => dialogAsk(page.store.getState()) !== null, "it never asked");
    const asking = dialogAsk(page.store.getState())!;
    expect(asking.name).toBe("Sam's laptop");
    await page.store.letIn(asking.device);
    await until(() => asksOf(page.store.getState().connect).length === 0, "it still asks");
    expect(page.used.has("connectLetIn")).toBe(true);
    expect(outsideContract(page.used)).toEqual([]);
  });
});
