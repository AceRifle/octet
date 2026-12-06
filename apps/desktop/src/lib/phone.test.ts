// The page in the phone app: no engine of its own, one of the person's
// computers stands in for it. Each case is a page of its own against the
// stand-in playing the phone's program (`?phone`).

import { describe, expect, it, vi } from "vitest";

import { kindOf, openPhone, outsideContract, phoneSwitches, tick, until } from "./phone.fixture";
import { CHOSEN_KEY, FIRST_WAIT_MS, NONE_ON, PHONE_TRYING } from "./phone";
import { ALL, HERE, threadsShown } from "./machines";
import type { Request } from "./types";

const names = (list: readonly { req: Request }[]) => list.map((entry) => kindOf(entry.req));

// Some cases open the phone twice.
vi.setConfig({ testTimeout: 20_000 });

describe("a phone that has not joined", () => {
  it("is only the pairing state, says Connect's sentence for a bad link, and lists every machine once it has joined", async () => {
    const { store, mock, used } = await openPhone("?phone&alone");
    const state = store.getState();
    expect(state.connect?.joined).toBeNull();
    expect(state.phase).toBe("ready");
    expect(state.engineError).toBeNull();
    expect(store.noneOn(state)).toBe(false);
    expect(state.threads).toEqual({});

    expect(await store.joinConnect("https://example.com/not-a-link", "")).toBe(
      "That is not a pairing link. One starts with octet://join/ and comes from `octet connect pair`.",
    );
    expect(await store.joinConnect(mock.MOCK_PAIR_LINK, "Sam's phone")).toBeNull();
    await until(() => store.standInOf(store.getState())?.id === mock.MOCK_SERVER, "Server never stood in");
    await until(
      () => ["s1", "s2", "s3", "t1", "l1", "l2", "w1"].every((id) => id in store.getState().threads),
      "the machines' threads never all arrived",
    );
    expect(store.getState().connect?.joined?.machine).toBe(false);
    expect(outsideContract(used)).toEqual([]);
  });
});

describe("the machine that stands in", () => {
  it("is the one Connect runs on at first, gets every request that names no machine, and is marked here", async () => {
    const { store, mock, asked, sent, used } = await openPhone();
    const state = store.getState();
    expect(store.standInOf(state)?.id).toBe(mock.MOCK_SERVER);
    expect(state.connect!.machines.filter((machine) => machine.here).map((machine) => machine.id)).toEqual([mock.MOCK_SERVER]);
    // Server's things are this computer's on the page; PC is one of the others.
    expect(state.accounts.map((account) => account.id)).toEqual(["sa1", "sa2"]);
    expect(state.settings?.projects_dir).toBe("/home/sam/projects");
    expect(state.home.s1).toBeUndefined();
    expect(state.home.t1).toBe(mock.MOCK_THIS_PC);
    expect(Object.keys(state.machines).sort()).toEqual([mock.MOCK_LAPTOP, mock.MOCK_THIS_PC, mock.MOCK_WORKSHOP].sort());
    // What the page asked without a machine reached the program with Server's id; nothing went without one.
    expect(asked.some((entry) => entry.machine === null && kindOf(entry.req) === "thread_list")).toBe(true);
    expect(sent.filter((entry) => entry.machine === null)).toEqual([]);
    expect(sent.some((entry) => entry.machine === mock.MOCK_SERVER && kindOf(entry.req) === "settings")).toBe(true);
    // The programs it can sign in to are Server's Octet's.
    expect(state.info?.phone).toBe(true);
    await until(() => (store.getState().info?.providers.length ?? 0) > 0, "Server's services never arrived");
    expect(names(sent)).toContain("services");
    expect(outsideContract(used)).toEqual([]);
  });

  it("brings what it says unasked as this computer's engine", async () => {
    const { store, said } = await openPhone();
    store.selectThread("s2");
    await until(() => store.getState().loaded.s2 === true, "s2 was never loaded");
    expect(await store.send("Once more, please")).toBe(true);
    await until(() => said("s2").includes("assistant: Done, on Server. This is a **sample answer** from the pretend second computer."), "Server's answer never arrived");
    expect(store.getState().home.s2).toBeUndefined();
  });

  it("keeps the one the person chose, and the choice also decides where a new thread runs", async () => {
    const first = await openPhone();
    first.store.chooseStandIn(first.mock.MOCK_THIS_PC);
    await until(() => first.store.standInOf(first.store.getState())?.id === first.mock.MOCK_THIS_PC, "PC never stood in");
    expect(first.kept.get(CHOSEN_KEY)).toBe(first.mock.MOCK_THIS_PC);
    // Chosen by hand: nothing is announced.
    expect(first.store.getState().toasts).toEqual([]);

    const again = await openPhone("?phone", first.kept);
    const { store, mock, sent } = again;
    expect(store.standInOf(store.getState())?.id).toBe(mock.MOCK_THIS_PC);
    expect(store.getState().home.t1).toBeUndefined();
    expect(store.getState().home.s1).toBe(mock.MOCK_SERVER);
    store.chooseProject("C:\\Users\\sam\\Projects\\shop-site");
    sent.length = 0;
    expect(await store.send("Start here")).toBe(true);
    expect(sent.find((entry) => kindOf(entry.req) === "thread_create")?.machine).toBe(mock.MOCK_THIS_PC);
  });
});

describe("the list's choice of computer, after the app was stopped", () => {
  it("still names the machine that stood in, whether or not it stands in again, and is all once it left", async () => {
    const first = await openPhone();
    expect(first.store.standInOf(first.store.getState())?.id).toBe(first.mock.MOCK_SERVER);
    first.store.chooseMachineFilter(HERE);
    expect(first.kept.get("octet.machineFilter")).toBe(first.mock.MOCK_SERVER);

    // Server stands in again: it is "here" again.
    const again = await openPhone("?phone", first.kept);
    expect(again.store.machineFilterNow(again.store.getState())).toBe(HERE);
    const shown = threadsShown(again.store.getState().threads, again.store.getState().home, HERE);
    expect(Object.keys(shown).sort()).toEqual(["s1", "s2", "s3"]);

    // PC stands in this time: the list still shows Server's threads.
    first.kept.set(CHOSEN_KEY, first.mock.MOCK_THIS_PC);
    const other = await openPhone("?phone", first.kept);
    expect(other.store.standInOf(other.store.getState())?.id).toBe(first.mock.MOCK_THIS_PC);
    expect(other.store.machineFilterNow(other.store.getState())).toBe(first.mock.MOCK_SERVER);

    // A machine that is not part of the Connect any more: all.
    first.kept.set("octet.machineFilter", "d_gone0000000");
    const gone = await openPhone("?phone", first.kept);
    expect(gone.store.machineFilterNow(gone.store.getState())).toBe(ALL);
  });
});

describe("when the machine that stands in goes away", () => {
  it("moves to one that is on, says so once, keeps every thread once and the open one open", async () => {
    const kept = new Map([[CHOSEN_KEY, "d_thispc7k2m9q"]]);
    const { store, mock, said } = await openPhone("?phone", kept);
    expect(store.standInOf(store.getState())?.id).toBe(mock.MOCK_THIS_PC);
    store.selectThread("t4");
    await until(() => store.getState().loaded.t4 === true, "t4 was never loaded");
    const before = said("t4");
    const all = Object.keys(store.getState().threads).sort();

    phoneSwitches().pc("off");
    await until(() => store.standInOf(store.getState())?.id === mock.MOCK_SERVER, "the page never moved to Server");
    await until(() => store.getState().settings?.projects_dir === "/home/sam/projects", "Server's settings never arrived");
    await tick(200);
    const state = store.getState();
    expect(state.toasts.map((toast) => toast.text)).toEqual(["PC is off. Showing Server's settings meanwhile."]);
    expect(Object.keys(state.threads).sort()).toEqual(all);
    expect(state.home.t4).toBe(mock.MOCK_THIS_PC);
    expect(state.home.s1).toBeUndefined();
    expect(state.selected).toBe("t4");
    expect(said("t4")).toEqual(before);
    // PC is an ordinary machine now: off, read from Connect's copy.
    await until(() => store.getState().machines[mock.MOCK_THIS_PC]?.reading === "copy", "PC's copy was never read");
    expect(store.getState().machines[mock.MOCK_THIS_PC]?.ready).toBe(true);

    // Back on: no hopping back.
    phoneSwitches().pc("on");
    await until(() => store.getState().machines[mock.MOCK_THIS_PC]?.reading === "machine", "PC itself never answered again");
    await tick(200);
    expect(store.standInOf(store.getState())?.id).toBe(mock.MOCK_SERVER);
    expect(store.getState().toasts).toHaveLength(1);
    expect(said("t4")).toEqual(before);

    // Chosen by hand: it moves.
    store.chooseStandIn(mock.MOCK_THIS_PC);
    await until(() => store.standInOf(store.getState())?.id === mock.MOCK_THIS_PC, "the page never moved back to PC");
    await until(() => store.getState().settings?.projects_dir !== "/home/sam/projects" && store.getState().settings !== null, "PC's settings never arrived");
    const after = store.getState();
    expect(Object.keys(after.threads).sort()).toEqual(all);
    expect(after.home.t4).toBeUndefined();
    expect(after.home.s1).toBe(mock.MOCK_SERVER);
    expect(after.selected).toBe("t4");
    expect(said("t4")).toEqual(before);
    expect(after.toasts).toHaveLength(1);
  });
});

describe("after a blip, the machine that stood in", () => {
  it("stands in again when Connect is back, though PC's line comes back before Server's: nothing moves, nothing is said", async () => {
    const { store, mock, told, sent } = await openPhone();
    expect(store.standInOf(store.getState())?.id).toBe(mock.MOCK_SERVER);
    told.length = 0;
    phoneSwitches().late("server", 1500);
    phoneSwitches().connect("down");
    await until(() => store.phoneTrying(store.getState()), "the page never saw the phone's connection drop");
    await tick(200);
    expect(store.standInOf(store.getState())?.id).toBe(mock.MOCK_SERVER);

    phoneSwitches().connect("up");
    await until(() => store.getState().connect?.state === "up", "Connect never came back");
    await until(() => store.getState().machines[mock.MOCK_THIS_PC]?.reach === "up", "PC's line never came back");
    // PC is up, Server not yet: Server is waited for, and the page is not told that none is on.
    const meanwhile = store.getState();
    expect(meanwhile.connect?.machines.find((machine) => machine.id === mock.MOCK_SERVER)?.reach).not.toBe("up");
    expect(store.standInOf(meanwhile)?.id).toBe(mock.MOCK_SERVER);
    expect(store.noneOn(meanwhile)).toBe(false);
    await until(() => store.getState().connect?.machines.find((machine) => machine.id === mock.MOCK_SERVER)?.reach === "up", "Server's line never came back");
    await tick(200);
    const after = store.getState();
    expect(store.standInOf(after)?.id).toBe(mock.MOCK_SERVER);
    expect(after.toasts).toEqual([]);
    expect(told).toEqual([]);
    // And it is Server that is asked again.
    store.selectThread("s2");
    await until(() => store.getState().loaded.s2 === true, "s2 was never loaded");
    sent.length = 0;
    expect(await store.send("Still there?")).toBe(true);
    expect(sent.find((entry) => kindOf(entry.req) === "send")?.machine ?? null).toBe(mock.MOCK_SERVER);
  });

  it("stands in again though it was neither chosen nor the one Connect runs on, and Server's line comes back first", async () => {
    const { store, mock, told } = await openPhone();
    // Server goes off: PC stands in, on its own; Server is back on, and PC stays.
    phoneSwitches().server("off");
    await until(() => store.standInOf(store.getState())?.id === mock.MOCK_THIS_PC, "the page never moved to PC");
    phoneSwitches().server("on");
    await until(() => store.getState().machines[mock.MOCK_SERVER]?.reach === "up", "Server's line never came back");
    await tick(200);
    expect(store.standInOf(store.getState())?.id).toBe(mock.MOCK_THIS_PC);
    const toasts = store.getState().toasts.length;
    told.length = 0;

    phoneSwitches().late("pc", 1500);
    phoneSwitches().connect("down");
    await until(() => store.phoneTrying(store.getState()), "the page never saw the phone's connection drop");
    await tick(200);
    phoneSwitches().connect("up");
    await until(() => store.getState().connect?.machines.find((machine) => machine.id === mock.MOCK_SERVER)?.reach === "up", "Server's line never came back");
    await until(() => store.getState().connect?.machines.find((machine) => machine.id === mock.MOCK_THIS_PC)?.reach === "up", "PC's line never came back");
    await tick(200);
    expect(store.standInOf(store.getState())?.id).toBe(mock.MOCK_THIS_PC);
    expect(store.getState().toasts).toHaveLength(toasts);
    expect(told).toEqual([]);
  });

  it("is asked afresh once it is reached again, and the thread on screen is followed again from where it stopped", async () => {
    const { store, mock, told, sent } = await openPhone();
    store.selectThread("s2");
    await until(() => store.getState().loaded.s2 === true, "s2 was never loaded");
    told.length = 0;
    phoneSwitches().connect("down");
    await until(() => store.phoneTrying(store.getState()), "the page never saw the phone's connection drop");
    await tick(200);
    sent.length = 0;
    phoneSwitches().connect("up");
    await until(() => store.getState().connect?.machines.find((machine) => machine.id === mock.MOCK_SERVER)?.reach === "up", "Server's line never came back");
    await until(
      () => sent.some((entry) => entry.machine === mock.MOCK_SERVER && kindOf(entry.req) === "thread_subscribe"),
      "s2 was never followed again",
    );
    expect(sent.some((entry) => entry.machine === mock.MOCK_SERVER && kindOf(entry.req) === "thread_list")).toBe(true);
    // Still nothing moved: the page was not told of another machine standing in.
    expect(store.standInOf(store.getState())?.id).toBe(mock.MOCK_SERVER);
    expect(told).toEqual([]);
  });

  it("is waited for when only its own line drops and comes back in a moment while it stays on", async () => {
    const { store, mock, told } = await openPhone();
    told.length = 0;
    phoneSwitches().server("unreachable");
    await tick(1000);
    const meanwhile = store.getState();
    expect(store.standInOf(meanwhile)?.id).toBe(mock.MOCK_SERVER);
    expect(store.noneOn(meanwhile)).toBe(false);
    expect(store.phoneTrying(meanwhile)).toBe(false);
    phoneSwitches().server("on");
    await until(() => store.getState().connect?.machines.find((machine) => machine.id === mock.MOCK_SERVER)?.reach === "up", "Server's line never came back");
    // Past the end of the wait: still Server.
    await tick(FIRST_WAIT_MS);
    expect(store.standInOf(store.getState())?.id).toBe(mock.MOCK_SERVER);
    expect(store.getState().toasts).toEqual([]);
    expect(told).toEqual([]);
  });

  it("is left once the wait has run out, and its line coming back later shows in the list", async () => {
    const { store, mock } = await openPhone();
    phoneSwitches().server("unreachable");
    await until(() => store.standInOf(store.getState())?.id === mock.MOCK_THIS_PC, "the page never moved to PC", FIRST_WAIT_MS + 3000);
    await tick(200);
    expect(store.getState().toasts).toHaveLength(1);
    // Server's line comes back after what Connect says alongside.
    phoneSwitches().late("server", 800);
    phoneSwitches().server("on");
    await until(() => store.getState().connect?.machines.find((machine) => machine.id === mock.MOCK_SERVER)?.reach === "up", "Server's line never showed again");
    await tick(200);
    expect(store.standInOf(store.getState())?.id).toBe(mock.MOCK_THIS_PC);
    expect(store.getState().machines[mock.MOCK_SERVER]?.reading).toBe("machine");
    expect(store.getState().toasts).toHaveLength(1);
  });

  it("is left at once, and that is said, when its line drops and Connect says it is off", async () => {
    const { store, mock, told } = await openPhone();
    told.length = 0;
    const from = Date.now();
    phoneSwitches().server("off");
    await until(() => store.standInOf(store.getState())?.id === mock.MOCK_THIS_PC, "the page never moved to PC");
    expect(Date.now() - from).toBeLessThan(FIRST_WAIT_MS);
    await tick(200);
    expect(store.getState().toasts.map((toast) => toast.text)).toEqual(["Server is off. Showing PC's settings meanwhile."]);
    expect(told).toEqual(["disconnected", "connected"]);
  });
});

describe("while the phone itself is not connected to Connect", () => {
  it("is trying, not 'none is on', and refuses what names no machine with that sentence", async () => {
    const { store, mock } = await openPhone();
    const all = Object.keys(store.getState().threads).sort();
    phoneSwitches().connect("down");
    await until(() => store.phoneTrying(store.getState()), "the page never saw the phone's connection drop");
    await tick(300);
    const state = store.getState();
    expect(store.noneOn(state)).toBe(false);
    expect(store.nobodyHere(state)).toBe(PHONE_TRYING);
    expect(state.phase).toBe("ready");
    expect(state.engineError).toBeNull();
    expect(store.standInOf(state)?.id).toBe(mock.MOCK_SERVER);
    expect(Object.keys(state.threads).sort()).toEqual(all);
    store.selectThread(null);
    store.chooseProject("/somewhere");
    expect(await store.send("Hello")).toBe(false);
    expect(store.getState().toasts.at(-1)?.text).toBe(PHONE_TRYING);
    expect(store.getState().toasts.some((toast) => toast.text === NONE_ON)).toBe(false);
  });

  it("is trying at the very start, while it connects", async () => {
    const { store } = await openPhone();
    // (What the program says while it connects: joined, not up yet.)
    const connect = store.getState().connect!;
    const connecting = { ...store.getState(), connect: { ...connect, state: "connecting" as const } };
    expect(store.phoneTrying(connecting)).toBe(true);
    expect(store.noneOn(connecting)).toBe(false);
    expect(store.nobodyHere(connecting)).toBe(PHONE_TRYING);
  });
});

describe("with none of the computers on", () => {
  it("says so in one line, lists and reads what Connect kept, searches it, and refuses to send with the same sentence", async () => {
    const { store, mock, said } = await openPhone();
    phoneSwitches().pc("off");
    phoneSwitches().server("off");
    await until(() => store.noneOn(store.getState()), "the page never saw that none is on");
    await tick(300);
    const state = store.getState();
    expect(state.phase).toBe("ready");
    expect(state.engineError).toBeNull();
    // Every machine's threads are still listed, each once, each with its machine.
    for (const id of ["s1", "t1", "l1", "w1"]) expect(id in state.threads).toBe(true);
    expect(state.home.s1).toBe(mock.MOCK_SERVER);
    expect(state.home.t1).toBe(mock.MOCK_THIS_PC);
    expect(Object.keys(state.threads).every((id) => id in state.home)).toBe(true);
    // PC's conversations are read from Connect's copy.
    store.selectThread("t4");
    await until(() => store.getState().loaded.t4 === true, "t4 was never read from the copy");
    expect(said("t4").length).toBeGreaterThan(0);
    const found = await store.searchEverywhere("invoices", false);
    expect(found.hits.some((hit) => hit.thread === "t4")).toBe(true);
    // Starting a thread says the same as the line.
    store.selectThread(null);
    store.chooseProject("/somewhere");
    expect(await store.send("Hello")).toBe(false);
    expect(store.getState().toasts.at(-1)?.text).toBe(NONE_ON);
  });
});
