// The phone's notifications while Octet is not on the screen, the page's side:
// the switch *Stay connected for notifications* (Android may refuse; leaving
// Connect, or being removed there, turns it off; a computer has none), and a
// tap on a notification, which opens that thread of that machine. Each case is
// a page of its own against the stand-in playing the phone's program.

import { describe, expect, it, vi } from "vitest";

import { openPhone, outsideContract, phoneSwitches, tick, until } from "./phone.fixture";

vi.setConfig({ testTimeout: 20_000 });

describe("Stay connected for notifications", () => {
  it("is off at first, goes on and off, and stays off when Android refuses notifications", async () => {
    const { store, used } = await openPhone();
    expect(await store.loadStayConnected()).toEqual({ on: false, refused: false });
    expect(await store.changeStayConnected(true)).toEqual({ on: true, refused: false });
    expect(phoneSwitches().stay()).toBe("The phone stays connected for notifications.");
    expect(await store.loadStayConnected()).toEqual({ on: true, refused: false });
    expect(await store.changeStayConnected(false)).toEqual({ on: false, refused: false });

    phoneSwitches().notificationsAllowed(false);
    expect(await store.changeStayConnected(true)).toEqual({ on: false, refused: true });
    // (The way to allow them stays said until the switch is changed again.)
    expect(await store.loadStayConnected()).toEqual({ on: false, refused: true });
    phoneSwitches().notificationsAllowed(true);
    expect(await store.changeStayConnected(false)).toEqual({ on: false, refused: false });
    expect(await store.loadStayConnected()).toEqual({ on: false, refused: false });
    expect(store.NOTIFICATIONS_REFUSED).toContain("Settings, then Apps → Octet → Notifications");
    expect(outsideContract(used)).toEqual([]);
  });

  it("goes off, with the way to allow them, when notifications were switched off in Android's settings", async () => {
    const { store } = await openPhone();
    await store.changeStayConnected(true);
    expect(store.getState().stay).toEqual({ on: true, refused: false });
    // Switched off in Android's settings while the app was away; it comes to the front.
    phoneSwitches().notificationsAllowed(false);
    store.probeConnect();
    await until(() => store.getState().stay?.on === false, "the switch never went off");
    expect(store.getState().stay).toEqual({ on: false, refused: true });
    expect(phoneSwitches().stay()).toBe("The phone does not stay connected for notifications.");
    // Settings opened later: still off, and still saying how to allow them.
    expect(await store.loadStayConnected()).toEqual({ on: false, refused: true });
  });

  it("goes off when the phone leaves its Connect, and when it is removed there", async () => {
    const left = await openPhone();
    await left.store.changeStayConnected(true);
    expect(await left.store.leaveConnect()).toBeNull();
    expect(await left.store.loadStayConnected()).toEqual({ on: false, refused: false });

    const removed = await openPhone();
    await removed.store.changeStayConnected(true);
    phoneSwitches().removed();
    await until(() => removed.store.getState().connect?.state === "stopped", "it was never removed");
    expect(await removed.store.loadStayConnected()).toEqual({ on: false, refused: false });
  });

  it("is not there on a computer", async () => {
    vi.stubGlobal("location", { search: "" });
    vi.stubGlobal("window", {});
    vi.stubGlobal("document", { hidden: true });
    vi.resetModules();
    await import("./mock");
    const store = await import("./store");
    await store.start();
    await until(() => store.getState().phase === "ready", "the page never was ready");
    expect(await store.loadStayConnected()).toBeNull();
    // (And the desktop's program has none of it.)
    const program = await (await import("./bridge")).backend();
    await expect(program.stayConnected()).rejects.toThrow("Command stay_connected not found");
  });
});

describe("a tap on one of the phone's notifications", () => {
  it("opens that thread, on the machine that stands in and on another one", async () => {
    const { store, mock, used } = await openPhone();
    expect(store.standInOf(store.getState())?.id).toBe(mock.MOCK_SERVER);
    expect(store.getState().selected).not.toBe("s2");
    phoneSwitches().tapped("server", "s2");
    store.probeConnect();
    await until(() => store.getState().selected === "s2", "s2 was never opened");
    expect(store.getState().threadOpen).toBe(true);

    phoneSwitches().tapped("pc", "t1");
    store.probeConnect();
    await until(() => store.getState().selected === "t1", "t1 was never opened");
    expect(store.getState().home.t1).toBe(mock.MOCK_THIS_PC);
    expect(outsideContract(used)).toEqual([]);
  });

  it("that started the app opens its thread, not the one that was open last time", async () => {
    // The thread of last time is brought back when the first list arrives; the tap was taken
    // before that, and wins.
    const kept = new Map([
      ["octet.thread", "s1"],
      ["octet.threadOpen", "1"],
    ]);
    const { store } = await openPhone("?phone&tapped=server:s2", kept);
    await until(() => store.getState().selected === "s2", "s2 was never opened");
    await tick(300);
    expect(store.getState().selected).toBe("s2");
    expect(store.getState().threadOpen).toBe(true);
  });

  it("just opens the app when the thread is not that machine's, or names none", async () => {
    const { store } = await openPhone();
    const before = store.getState().selected;
    // s2 is Server's, not PC's.
    phoneSwitches().tapped("pc", "s2");
    store.probeConnect();
    phoneSwitches().tapped("server", null);
    await tick(400);
    store.probeConnect();
    await tick(400);
    expect(store.getState().selected).toBe(before);
    // A later tap is not held up by the one still waited for.
    phoneSwitches().tapped("server", "s3");
    store.probeConnect();
    await until(() => store.getState().selected === "s3", "s3 was never opened");
  });

  it("gives way when the person goes elsewhere meanwhile", async () => {
    const { store } = await openPhone();
    phoneSwitches().tapped("pc", "gone-thread");
    store.probeConnect();
    await tick(200);
    store.selectThread("s1");
    await tick(300);
    expect(store.getState().selected).toBe("s1");
  });
});
