// Several computers in one window: where a request goes, whose thread is
// whose, what the list shows, what is offered, and the sentences.

import { describe, expect, it } from "vitest";

import {
  ALL,
  awayConversation,
  awayInList,
  awayInThread,
  awayKind,
  awayShort,
  connectionWords,
  copyLine,
  deviceWords,
  fileElsewhere,
  draftFrom,
  filterChoices,
  filterNow,
  folderInside,
  groupMachine,
  HERE,
  hubTag,
  JOIN_AGAIN,
  lookOnly,
  machineFor,
  machinesFrom,
  machineWords,
  markFor,
  mergeDraftWithDefaults,
  nameOffered,
  needsUpdateForFolders,
  noAttaching,
  offeredFor,
  parseRememberedIsolation,
  parseRememberedPermission,
  parseRememberedTarget,
  readsCopy,
  removable,
  runChoices,
  searchedBy,
  STOPPED,
  stoppedWhy,
  terminalOf,
  threadOf,
  threadsShown,
  withLocalThreads,
  withMachineTerminals,
  withMachineThreads,
  without,
  withoutMachine,
  type MachineState,
} from "./machines";
import type { ConnectInfo, MachineInfo, Request, TerminalInfo, ThreadSnapshot } from "./types";

const SERVER = "d_server";
const LAPTOP = "d_laptop";
const PC = "d_pc";

function thread(id: string, project = "/p"): ThreadSnapshot {
  return {
    meta: {
      id,
      title: id,
      project_dir: project,
      target: { provider: "claude", model: "opus" },
      account: null,
      permission: "ask",
      status: "idle",
      archived: false,
      parent: null,
      profile: null,
      agent: null,
      read_only: false,
      created_at: "2026-11-18T10:00:00Z",
      updated_at: "2026-11-18T10:00:00Z",
    },
    queue: [],
    usage: null,
  };
}

function terminal(id: string, of: string): TerminalInfo {
  return { id, thread: of, cwd: "/p", shell: "bash", cols: 80, rows: 24, started_at: "2026-11-18T10:00:00Z" };
}

function said(id: string, name: string, more: Partial<MachineInfo> = {}): MachineInfo {
  return {
    id,
    name,
    online: true,
    version: "1.2.0",
    capabilities: ["folders"],
    last_seen: null,
    here: false,
    reach: "up",
    why: null,
    copy: false,
    closed: false,
    reading: more.reach === undefined || more.reach === "up" ? "machine" : null,
    ...more,
  };
}

function connect(machines: MachineInfo[], more: Partial<ConnectInfo> = {}): ConnectInfo {
  return {
    joined: { address: "wss://server.example", name: "Desk", device: PC, machine: true },
    state: "up",
    why: null,
    rights: "everything",
    hub: false,
    machines: [said(PC, "Desk", { here: true }), ...machines],
    shared: null,
    secrets: null,
    ...more,
  };
}

function machine(id: string, name: string, more: Partial<MachineState> = {}): MachineState {
  return { ...machinesFrom({}, connect([said(id, name)])).machines[id]!, ...more };
}

describe("where a request goes", () => {
  const known = {
    home: { s1: SERVER, l1: LAPTOP },
    terminals: { s1: [terminal("term-s", "s1")], t1: [terminal("term-t", "t1")] },
  };

  // Every request that names a thread, with a thread that lives on Server.
  const withThread: Request[] = [
    { thread_subscribe: { thread: "s1", from_seq: 0 } },
    { thread_unsubscribe: { thread: "s1" } },
    { send: { thread: "s1", text: "hello" } },
    { steer: { thread: "s1", text: "now" } },
    { dequeue: { thread: "s1", queue_id: 1 } },
    { resume_queue: { thread: "s1" } },
    { edit_queued: { thread: "s1", queue_id: 1, text: "x" } },
    { interrupt: { thread: "s1" } },
    { approve: { thread: "s1", approval_id: "a", decision: "allow" } },
    { set_target: { thread: "s1", target: { provider: "claude", model: "opus" } } },
    { set_account: { thread: "s1", account: null } },
    { set_permission: { thread: "s1", mode: "ask" } },
    { set_profile: { thread: "s1", profile: "p" } },
    { set_isolation: { thread: "s1", isolation: "copy" } },
    { rename: { thread: "s1", title: "x" } },
    { archive: { thread: "s1", archived: true } },
    { pin: { thread: "s1", pinned: true } },
    { mark_read: { thread: "s1" } },
    { diff: { thread: "s1" } },
    { diff: { thread: "s1", from: 4, to: 4 } },
    { commit: { thread: "s1", message: "m" } },
    { push: { thread: "s1" } },
    { pull_request: { thread: "s1", title: "" } },
    { merge: { thread: "s1" } },
    { propose: { thread: "s1", what: "commit" } },
    { rewind_points: { thread: "s1" } },
    { rewind: { thread: "s1", seq: 3, files: true } },
    { fork: { thread: "s1" } },
    { compact: { thread: "s1" } },
    { clear: { thread: "s1" } },
    { export: { thread: "s1" } },
    { terminal_open: { thread: "s1" } },
    { terminals: { thread: "s1" } },
  ];

  it.each(withThread.map((req) => [Object.keys(req)[0]!, req] as const))("%s goes to its thread's computer", (_name, req) => {
    expect(threadOf(req)).toBe("s1");
    expect(machineFor(req, known)).toBe(SERVER);
  });

  it("goes to this computer for a thread that lives here", () => {
    expect(machineFor({ send: { thread: "t1", text: "hello" } }, known)).toBeNull();
    expect(machineFor({ diff: { thread: "never-heard-of" } }, known)).toBeNull();
  });

  it("goes where the parent lives when a request names a parent and no thread", () => {
    // (No request does today; one that will is sorted without anybody remembering to.)
    const req = { delegate: { parent: "l1", text: "x" } } as unknown as Request;
    expect(threadOf(req)).toBe("l1");
    expect(machineFor(req, known)).toBe(LAPTOP);
    const both = { delegate: { thread: "s1", parent: "l1" } } as unknown as Request;
    expect(machineFor(both, known)).toBe(SERVER);
  });

  const withTerminal: Request[] = [
    { terminal_attach: { id: "term-s" } },
    { terminal_detach: { id: "term-s" } },
    { terminal_input: { id: "term-s", text: "ls\r" } },
    { terminal_resize: { id: "term-s", cols: 90, rows: 30 } },
    { terminal_close: { id: "term-s" } },
  ];

  it.each(withTerminal.map((req) => [Object.keys(req)[0]!, req] as const))("%s goes to its terminal's computer", (_name, req) => {
    expect(terminalOf(req)).toBe("term-s");
    expect(machineFor(req, known)).toBe(SERVER);
  });

  it("goes to this computer for a terminal of a thread here, and for one nobody knows", () => {
    expect(machineFor({ terminal_input: { id: "term-t", text: "x" } }, known)).toBeNull();
    expect(machineFor({ terminal_close: { id: "term-gone" } }, known)).toBeNull();
  });

  it("does not take the id of a sign-in for a terminal", () => {
    expect(terminalOf({ sign_in_code: { id: "term-s", code: "1" } })).toBeNull();
    expect(machineFor({ sign_in_cancel: { id: "term-s" } }, known)).toBeNull();
  });

  it("lets the computer it was told win", () => {
    expect(machineFor({ send: { thread: "s1", text: "x" } }, known, LAPTOP)).toBe(LAPTOP);
    expect(machineFor({ thread_list: { include_archived: false } }, known, SERVER)).toBe(SERVER);
    expect(machineFor("account_list", known, SERVER)).toBe(SERVER);
    // Told nothing: the request finds its own way.
    expect(machineFor({ send: { thread: "s1", text: "x" } }, known, null)).toBe(SERVER);
    expect(machineFor({ send: { thread: "s1", text: "x" } }, known, "")).toBe(SERVER);
  });

  it("goes to this computer when nothing is known", () => {
    const requests: Request[] = [
      "account_list",
      "defaults",
      "settings",
      { thread_list: { include_archived: false } },
      { thread_create: { project_dir: "/p" } },
      { catalog: { refresh: false } },
      { commands: { project_dir: "/p" } },
      { memory: { project_dir: "/p" } },
      { folders: {} },
      { search: { query: "x" } },
      { terminals: {} },
    ];
    for (const req of requests) expect(machineFor(req, known)).toBeNull();
  });
});

describe("the threads of several computers in one list", () => {
  it("puts a computer's threads in and drops the ones it no longer has", () => {
    const before = { t1: thread("t1"), s1: thread("s1"), s2: thread("s2"), l1: thread("l1") };
    const home = { s1: SERVER, s2: SERVER, l1: LAPTOP };
    const renamed = { ...thread("s2"), meta: { ...thread("s2").meta, title: "renamed" } };
    const now = withMachineThreads(before, home, SERVER, [renamed, thread("s3")]);
    expect(Object.keys(now.threads).sort()).toEqual(["l1", "s2", "s3", "t1"]);
    expect(now.threads.s2!.meta.title).toBe("renamed");
    expect(now.home).toEqual({ s2: SERVER, s3: SERVER, l1: LAPTOP });
    expect(now.gone).toEqual(["s1"]);
    // What was handed in is left as it was.
    expect(Object.keys(before)).toHaveLength(4);
    expect(home).toEqual({ s1: SERVER, s2: SERVER, l1: LAPTOP });
  });

  it("takes all of a computer's threads along when it leaves", () => {
    const now = withoutMachine({ t1: thread("t1"), s1: thread("s1"), l1: thread("l1") }, { s1: SERVER, l1: LAPTOP }, SERVER);
    expect(Object.keys(now.threads).sort()).toEqual(["l1", "t1"]);
    expect(now.home).toEqual({ l1: LAPTOP });
    expect(now.gone).toEqual(["s1"]);
  });

  it("keeps the other computers' threads when this computer lists its own", () => {
    const now = withLocalThreads({ t1: thread("t1"), t2: thread("t2"), s1: thread("s1") }, { s1: SERVER }, [thread("t2"), thread("t3")]);
    // t1 is no longer listed here (archived, say); Server's thread stays.
    expect(Object.keys(now).sort()).toEqual(["s1", "t2", "t3"]);
  });

  it("replaces only that computer's terminals", () => {
    const terminals = { t1: [terminal("a", "t1")], s1: [terminal("b", "s1")], l1: [terminal("c", "l1")] };
    const home = { s1: SERVER, s2: SERVER, l1: LAPTOP };
    const server = withMachineTerminals(terminals, home, SERVER, [terminal("d", "s2")]);
    expect(Object.keys(server).sort()).toEqual(["l1", "s2", "t1"]);
    const here = withMachineTerminals(terminals, home, null, []);
    expect(Object.keys(here).sort()).toEqual(["l1", "s1"]);
  });

  it("drops keys, and hands back the same record when there is nothing to drop", () => {
    const record = { a: 1, b: 2 };
    expect(without(record, ["a", "x"])).toEqual({ b: 2 });
    expect(without(record, ["x"])).toBe(record);
  });
});

describe("what Connect says, kept per computer", () => {
  it("knows nobody when this computer has not joined", () => {
    const none: ConnectInfo = { joined: null, state: "none", why: null, rights: null, hub: false, machines: [], shared: null, secrets: null };
    expect(machinesFrom({}, none)).toEqual({ machines: {}, left: [] });
    expect(machinesFrom({}, null)).toEqual({ machines: {}, left: [] });
    expect(filterChoices(none, {})).toEqual([]);
    expect(runChoices(none, {})).toEqual([]);
  });

  it("leaves this computer out, and starts a new one empty with what was remembered for it", () => {
    const { machines, left } = machinesFrom({}, connect([said(SERVER, "Server")]), () => ({ project: "/srv/app", recent: ["/srv/app"] }));
    expect(left).toEqual([]);
    expect(Object.keys(machines)).toEqual([SERVER]);
    expect(machines[SERVER]).toMatchObject({
      name: "Server",
      reach: "up",
      ready: false,
      connection: 0,
      accounts: [],
      capabilities: ["folders"],
      recent: ["/srv/app"],
      draft: { project: "/srv/app", target: null, permission: "ask", isolation: "auto" },
    });
  });

  it("keeps what this window has of a computer that is known, and says who left", () => {
    const first = machinesFrom({}, connect([said(SERVER, "Server"), said(LAPTOP, "Laptop")])).machines;
    const loaded = { ...first, [SERVER]: { ...first[SERVER]!, ready: true, connection: 2, accounts: [{ id: "sa1" } as never] } };
    const now = machinesFrom(loaded, connect([said(SERVER, "Big server", { online: false, reach: "off", version: "" })]));
    expect(now.left).toEqual([LAPTOP]);
    expect(now.machines[SERVER]).toMatchObject({ name: "Big server", reach: "off", online: false, ready: true, connection: 2, version: "1.2.0" });
    expect(now.machines[SERVER]!.accounts).toHaveLength(1);
    // This computer left: everybody is gone.
    expect(machinesFrom(loaded, { ...connect([]), joined: null }).left.sort()).toEqual([LAPTOP, SERVER].sort());
  });

  it("starts a thread there with that computer's defaults", () => {
    const defaults = { target: { provider: "codex", model: "gpt" }, account: "sa2", permission: "plan" as const, profile: "night" };
    expect(draftFrom(defaults, { project: "/p", isolation: "copy" })).toEqual({
      project: "/p",
      target: { provider: "codex", model: "gpt" },
      account: "sa2",
      permission: "plan",
      profile: "night",
      isolation: "copy",
    });
    // No model to offer yet.
    expect(draftFrom({ ...defaults, target: { provider: "", model: "" } }, { project: null, isolation: "auto" }).target).toBeNull();
    expect(draftFrom(null, { project: null, isolation: "auto" })).toMatchObject({ target: null, permission: "ask" });
    // Engine-provided isolation is adopted; omitted isolation (older engine) keeps `before.isolation`.
    expect(draftFrom({ ...defaults, isolation: "folder" }, { project: "/p", isolation: "copy" }).isolation).toBe("folder");
    expect(draftFrom({ ...defaults, isolation: undefined }, { project: "/p", isolation: "copy" }).isolation).toBe("copy");
  });

  it("parses and merges remembered draft settings with engine defaults", () => {
    expect(parseRememberedPermission("full_auto")).toBe("full_auto");
    expect(parseRememberedPermission("invalid")).toBeUndefined();
    expect(parseRememberedPermission(null)).toBeUndefined();

    expect(parseRememberedIsolation("copy")).toBe("copy");
    expect(parseRememberedIsolation("nope")).toBeUndefined();
    expect(parseRememberedIsolation(null)).toBeUndefined();

    expect(parseRememberedTarget('{"provider":"claude","model":"claude-opus-5-5","effort":"medium"}')).toEqual({
      provider: "claude",
      model: "claude-opus-5-5",
      effort: "medium",
    });
    expect(
      parseRememberedTarget(
        JSON.stringify({ provider: "codex", model: "gpt-6.1-sol", effort: "medium", options: { fast: true } }),
      ),
    ).toEqual({
      provider: "codex",
      model: "gpt-6.1-sol",
      effort: "medium",
      options: { fast: true },
    });
    expect(parseRememberedTarget("{bad json")).toBeUndefined();
    expect(parseRememberedTarget('{"provider":"","model":"x"}')).toBeUndefined();
    expect(parseRememberedTarget("")).toBeUndefined();

    const engineDefaults = {
      target: { provider: "codex", model: "gpt-5", effort: "medium" },
      account: "c1",
      permission: "ask" as const,
      profile: null,
      isolation: "auto" as const,
    };
    // Empty remembered state adopts engine defaults completely.
    expect(mergeDraftWithDefaults(engineDefaults, { project: "/p", isolation: "auto" }, {})).toEqual({
      project: "/p",
      target: { provider: "codex", model: "gpt-5", effort: "medium" },
      account: "c1",
      permission: "ask",
      profile: null,
      isolation: "auto",
    });
    // Remembered permission alone leaves target, profile, account, and isolation from engine defaults.
    expect(
      mergeDraftWithDefaults(
        { ...engineDefaults, profile: "night", isolation: "folder" },
        { project: "/p", isolation: "auto" },
        { permission: "full_auto" },
      ),
    ).toEqual({
      project: "/p",
      target: { provider: "codex", model: "gpt-5", effort: "medium" },
      account: "c1",
      permission: "full_auto",
      profile: "night",
      isolation: "folder",
    });
    // Remembered permission, isolation, model, and account override engine defaults.
    expect(
      mergeDraftWithDefaults(engineDefaults, { project: "/p", isolation: "auto" }, {
        permission: "full_auto",
        isolation: "copy",
        target: { provider: "claude", model: "claude-opus-5-5", effort: "medium" },
        profile: null,
        account: "a2",
      }),
    ).toEqual({
      project: "/p",
      target: { provider: "claude", model: "claude-opus-5-5", effort: "medium" },
      account: "a2",
      permission: "full_auto",
      profile: null,
      isolation: "copy",
    });
    // Remembered profile wins over engine target/account and clears account.
    expect(
      mergeDraftWithDefaults(engineDefaults, { project: "/p", isolation: "auto" }, {
        profile: "night",
        permission: "accept_edits",
      }),
    ).toEqual({
      project: "/p",
      target: { provider: "codex", model: "gpt-5", effort: "medium" },
      account: null,
      permission: "accept_edits",
      profile: "night",
      isolation: "auto",
    });
    // Switching provider via remembered target without remembered account drops mismatched engine account.
    expect(
      mergeDraftWithDefaults(engineDefaults, { project: "/p", isolation: "auto" }, {
        target: { provider: "claude", model: "claude-sonnet-5-5", effort: "medium" },
      }).account,
    ).toBeNull();
    // Remote machines seed their draft from remembered settings on initialization.
    const seeded = machinesFrom({}, connect([said(SERVER, "Server")]), () => ({
      project: "/srv/app",
      recent: ["/srv/app"],
      draft: { permission: "full_auto", isolation: "copy" },
    })).machines[SERVER]!;
    expect(seeded.draft).toMatchObject({
      project: "/srv/app",
      permission: "full_auto",
      isolation: "copy",
    });
  });
});

describe("the thread list", () => {
  const machines = {
    [SERVER]: machine(SERVER, "Server"),
    [LAPTOP]: machine(LAPTOP, "Laptop", { reach: "off", online: false }),
  };
  const home = { s1: SERVER, l1: LAPTOP };
  const threads = { t1: thread("t1"), s1: thread("s1"), l1: thread("l1") };

  it("offers all, this PC and each other computer, and shows which cannot be reached", () => {
    const choices = filterChoices(connect([]), machines);
    expect(choices.map((choice) => [choice.id, choice.label, choice.away])).toEqual([
      [ALL, "All", false],
      [HERE, "This PC", false],
      [SERVER, "Server", false],
      [LAPTOP, "Laptop", true],
    ]);
    // This computer's name in the Connect is what hovering "This PC" says.
    expect(choices[1]!.title).toContain("Desk");
    expect(choices[3]!.title).toBe("Laptop is off.");
  });

  it("offers nothing without another computer", () => {
    expect(filterChoices(connect([]), {})).toEqual([]);
    expect(filterChoices(null, machines)).toEqual([]);
  });

  it("filters by computer", () => {
    expect(Object.keys(threadsShown(threads, home, ALL)).sort()).toEqual(["l1", "s1", "t1"]);
    expect(Object.keys(threadsShown(threads, home, HERE))).toEqual(["t1"]);
    expect(Object.keys(threadsShown(threads, home, SERVER))).toEqual(["s1"]);
    expect(threadsShown(threads, home, ALL)).toBe(threads);
  });

  it("falls back to all when the remembered choice is not there (any more)", () => {
    expect(filterNow(SERVER, machines)).toBe(SERVER);
    expect(filterNow(HERE, machines)).toBe(HERE);
    expect(filterNow("d_gone", machines)).toBe(ALL);
    expect(filterNow(HERE, {})).toBe(ALL);
    expect(filterNow(SERVER, {})).toBe(ALL);
  });

  it("marks a thread of another computer with its name, greyed while that one is away", () => {
    expect(markFor("t1", home, machines)).toBeNull();
    expect(markFor("s1", home, machines)).toEqual({ name: "Server", away: null });
    expect(markFor("l1", home, machines)).toEqual({ name: "Laptop", away: "Laptop is off." });
  });

  it("knows which computer a project's group belongs to", () => {
    expect(groupMachine(["s1"], home)).toBe(SERVER);
    expect(groupMachine(["t1"], home)).toBeNull();
    // The same folder name on two computers: a new thread there starts here.
    expect(groupMachine(["s1", "t1"], home)).toBeNull();
    expect(groupMachine([], home)).toBeNull();
  });
});

describe("the sentences for off and cannot be reached", () => {
  const up = { name: "Server", reach: "up" as const, online: true, why: null };
  const off = { name: "Server", reach: "off" as const, online: false, why: null };
  const down = { name: "Server", reach: "down" as const, online: true, why: "Server cannot be reached right now." };
  const apart = { ...down, why: "Server's Octet (0.9.0) and this one (2.0.0) are too far apart to work together. Update Octet there." };

  it("says nothing for a computer that is reached", () => {
    expect(awayKind(up)).toBeNull();
    for (const say of [awayShort, awayInThread, awayInList, awayConversation]) expect(say(up)).toBeNull();
  });

  it("says a computer is off", () => {
    expect(awayKind(off)).toBe("off");
    expect(awayShort(off)).toBe("Server is off.");
    expect(awayInThread(off)).toBe("Server is off. You can read what is here; to continue it has to be on.");
    expect(awayInList(off)).toBe("Server is off. Its threads show when it is on.");
    expect(awayConversation(off)).toBe("Server is off. This conversation shows when it is on.");
    // Not connected to Connect is off, whatever the line said last.
    expect(awayKind({ ...up, online: false })).toBe("off");
  });

  it("says a computer cannot be reached, and that Octet keeps trying", () => {
    expect(awayKind(down)).toBe("unreachable");
    expect(awayShort(down)).toBe("Server cannot be reached right now.");
    expect(awayInThread(down)).toBe("Server cannot be reached right now. Octet keeps trying.");
    expect(awayInList(down)).toBe("Server cannot be reached right now. Its threads show when it can be.");
    expect(awayInThread({ ...down, why: null })).toBe("Server cannot be reached right now. Octet keeps trying.");
  });

  it("passes on the reason when Connect gave one that says more", () => {
    expect(awayInThread(apart)).toBe(`Server cannot be reached right now. Octet keeps trying. ${apart.why}`);
    expect(awayInList(apart)).toContain("too far apart");
  });

  // After this computer was removed from the Connect, nothing is tried any more.
  const REMOVED = "This device was removed from Connect. Join again with a new pairing link.";

  it("gives the reason alone once the connection has stopped for good", () => {
    // As the program tells it: the machine is listed as on, with the same reason.
    const stopped = { ...down, why: REMOVED, stopped: REMOVED };
    expect(awayKind(stopped)).toBe("unreachable");
    for (const say of [awayShort, awayInThread, awayInList, awayConversation]) {
      expect(say(stopped)).toBe(REMOVED);
      expect(say({ ...off, stopped: REMOVED })).toBe(REMOVED);
    }
    // The same computer while the connection is only down for the moment: as before.
    const lost = { ...down, why: "The connection to Connect was lost.", stopped: null };
    expect(awayInThread(lost)).toBe("Server cannot be reached right now. Octet keeps trying. The connection to Connect was lost.");
    expect(awayShort(lost)).toBe("Server cannot be reached right now.");
  });

  it("knows when the connection has stopped for good, and keeps that with every computer", () => {
    expect(stoppedWhy({ state: "stopped", why: REMOVED })).toBe(REMOVED);
    expect(stoppedWhy({ state: "stopped", why: null })).toBe(STOPPED);
    for (const state of ["up", "connecting", "down", "none"] as const) expect(stoppedWhy({ state, why: "x" })).toBeNull();

    const server = said(SERVER, "Server", { reach: "down", why: REMOVED });
    const gone = machinesFrom({}, connect([server], { state: "stopped", why: REMOVED })).machines[SERVER]!;
    expect(gone.stopped).toBe(REMOVED);
    expect(awayInThread(gone)).toBe(REMOVED);
    expect(markFor("s1", { s1: SERVER }, { [SERVER]: gone })).toEqual({ name: "Server", away: REMOVED });
    expect(filterChoices(connect([server], { state: "stopped", why: REMOVED }), { [SERVER]: gone })[2]!.title).toBe(REMOVED);
    // Down for the moment, and back: nothing of it is left.
    const lost = machinesFrom({ [SERVER]: gone }, connect([server], { state: "down", why: "lost" })).machines[SERVER]!;
    expect(lost.stopped).toBeNull();
    expect(awayInThread(lost)).toContain("Octet keeps trying.");
  });

  it("has the other sentences", () => {
    expect(lookOnly("Server")).toBe("This device may only look at Server.");
    expect(noAttaching("Server")).toBe("Octet on Server needs an update before files can be attached to a thread there.");
    expect(needsUpdateForFolders("Server")).toContain("Octet on Server needs an update");
  });
});

describe("what is offered", () => {
  const up = { name: "Server", reach: "up" as const, online: true, why: null };

  it("offers everything for a thread of this computer", () => {
    expect(offeredFor(undefined, null)).toEqual({ here: true, change: true, send: true });
    // What this device may do on the others says nothing about this computer.
    expect(offeredFor(null, "look")).toEqual({ here: true, change: true, send: true });
  });

  it("offers a thread on another computer everything but what belongs to this one", () => {
    expect(offeredFor(up, "everything")).toEqual({ here: false, change: true, send: true });
  });

  it("does not send while its computer is off or cannot be reached", () => {
    expect(offeredFor({ ...up, reach: "down" }, "everything")).toEqual({ here: false, change: true, send: false });
    expect(offeredFor({ ...up, reach: "off", online: false }, "everything")).toEqual({ here: false, change: true, send: false });
  });

  it("offers a device that may only look nothing that changes something", () => {
    expect(offeredFor(up, "look")).toEqual({ here: false, change: false, send: false });
  });

  it("starts threads only on computers that are reached, and never from a device that may only look", () => {
    const machines = {
      [SERVER]: machine(SERVER, "Server"),
      [LAPTOP]: machine(LAPTOP, "Laptop", { reach: "down" }),
    };
    expect(runChoices(connect([]), machines).map((entry) => entry.id)).toEqual([SERVER]);
    expect(runChoices(connect([], { rights: "look" }), machines)).toEqual([]);
    expect(runChoices(null, machines)).toEqual([]);
  });
});

describe("Settings → Connect, in words", () => {
  it("says how the connection is", () => {
    expect(connectionWords({ state: "up", why: null })).toEqual({ kind: "ok", text: "Connected", detail: null, todo: null });
    expect(connectionWords({ state: "connecting", why: null })).toMatchObject({ kind: "trying", text: "Connecting…" });
    expect(connectionWords({ state: "down", why: "The connection was lost." })).toEqual({
      kind: "trying",
      text: "Trying again…",
      detail: "The connection was lost.",
      todo: null,
    });
    // Stopped for good: the reason, and under it what to do.
    expect(JOIN_AGAIN).toBe("To join again, leave this Connect below and join with a new link.");
    expect(connectionWords({ state: "stopped", why: "This device was removed." })).toEqual({
      kind: "stopped",
      text: "Not connected",
      detail: "This device was removed.",
      todo: JOIN_AGAIN,
    });
    // (Where Connect itself runs there is no leaving below to point at.)
    expect(connectionWords({ state: "stopped", why: "x", hub: true }).todo).toBeNull();
  });

  it("lists a computer as on or off, and as neither once the connection has stopped", () => {
    const now = Date.parse("2026-11-18T12:00:00Z");
    const on = said(SERVER, "Server");
    expect(machineWords(on, false, now)).toBe("On · Octet 1.2.0");
    expect(machineWords({ ...on, online: false, reach: "off", last_seen: "2026-11-18T09:00:00Z" }, false, now)).toBe(
      "Off · Octet 1.2.0 · last seen 3h ago",
    );
    expect(machineWords({ ...on, reach: "down", why: null }, false, now)).toBe("On · Octet 1.2.0 · cannot be reached right now");
    expect(machineWords({ ...on, reach: "down", why: "The connection to Connect was lost." }, false, now)).toBe(
      "On · Octet 1.2.0 · The connection to Connect was lost.",
    );
    // What was last known is not shown as current.
    for (const last of [on, { ...on, reach: "down" as const, why: "removed" }, { ...on, online: false, last_seen: "2026-11-18T09:00:00Z" }]) {
      expect(machineWords(last, true, now)).toBe("Octet 1.2.0");
    }
    expect(machineWords({ ...on, version: "" }, true, now)).toBe("");
  });

  it("tags the computer Connect runs on, and offers no Remove for it", () => {
    const server = { id: SERVER, hub: true };
    const phone = { id: "d_phone", hub: false };
    // A Connect from before it said so: nothing is tagged, and it is removed as before.
    const old = { id: "d_old" };
    expect(hubTag(server, PC)).toBe("Connect runs there");
    expect(hubTag({ id: PC, hub: true }, PC)).toBe("Connect runs here");
    expect(hubTag(phone, PC)).toBeNull();
    expect(hubTag(old, PC)).toBeNull();

    expect(removable(server, PC, "everything")).toBe(false);
    expect(removable(phone, PC, "everything")).toBe(true);
    expect(removable(old, PC, "everything")).toBe(true);
    // This computer leaves instead; a device that may only look removes nobody.
    expect(removable({ id: PC, hub: false }, PC, "everything")).toBe(false);
    expect(removable(phone, PC, "look")).toBe(false);
    expect(removable(phone, PC, null)).toBe(false);
  });

  it("fills the name field with this computer's own name until something is typed", () => {
    expect(nameOffered(null, { computer_name: "SAM-DESKTOP" })).toBe("SAM-DESKTOP");
    // Still changeable, also to nothing (the computer's own name is used then).
    expect(nameOffered("Desk", { computer_name: "SAM-DESKTOP" })).toBe("Desk");
    expect(nameOffered("", { computer_name: "SAM-DESKTOP" })).toBe("");
    // Before the program has said it, and with a program from before it did.
    expect(nameOffered(null, null)).toBe("");
    expect(nameOffered(null, {})).toBe("");
  });

  it("says what a device is, what it may do and when it was there", () => {
    const now = Date.parse("2026-11-18T12:00:00Z");
    expect(deviceWords({ machine: true, rights: "everything", online: true, last_seen: null }, now)).toBe(
      "Runs threads · may do anything · connected now",
    );
    expect(deviceWords({ machine: false, rights: "look", online: false, last_seen: "2026-11-18T09:00:00Z" }, now)).toBe(
      "Only a window · may only look · last seen 3h ago",
    );
    expect(deviceWords({ machine: false, rights: "look", online: false, last_seen: null }, now)).toContain("not connected");
  });
});

describe("a folder inside a folder of another computer", () => {
  it("is written the way that computer writes paths", () => {
    expect(folderInside("/home/sam", "projects")).toBe("/home/sam/projects");
    expect(folderInside("/", "home")).toBe("/home");
    expect(folderInside("C:\\Users\\sam", "Projects")).toBe("C:\\Users\\sam\\Projects");
    expect(folderInside("C:\\", "Users")).toBe("C:\\Users");
    expect(folderInside("D:", "work")).toBe("D:\\work");
  });
});

describe("a computer read from what Connect kept of it", () => {
  const off = { name: "Laptop", reach: "down", online: false, why: null, reading: "copy", closed: false } as const;
  const closed = { ...off, name: "Workshop", online: true, closed: true } as const;

  it("is said to be off or closed, everywhere it shows", () => {
    expect(readsCopy(off)).toBe(true);
    expect(awayKind(off)).toBe("copy");
    expect(awayShort(off)).toBe("Laptop is off. You are reading what Connect kept of its conversations.");
    expect(awayShort(closed)).toBe(
      "Workshop is closed to other devices right now. You are reading what Connect kept of its conversations.",
    );
    expect(copyLine(closed)).toBe("Workshop is closed to other devices right now. You can read this conversation.");
    expect(copyLine({ ...off, reading: "machine", reach: "up", online: true })).toBeNull();
    expect(fileElsewhere(off)).toBe("(on Laptop, which is off)");
    expect(fileElsewhere(closed)).toBe("(on Workshop, which is closed to other devices)");
    // Its threads are listed and can be read: no line in the list, none over the conversation.
    expect(awayInList(off)).toBeNull();
    expect(awayConversation(off)).toBeNull();
    expect(offeredFor(off, "everything")).toEqual({ here: false, change: false, send: false });
  });

  it("says in the list of computers when its conversations can be read", () => {
    const now = Date.parse("2026-11-18T12:00:00Z");
    expect(
      machineWords(said(LAPTOP, "Laptop", { online: false, reach: "off", copy: true, last_seen: "2026-11-18T11:00:00Z" }), false, now),
    ).toBe("Off · Octet 1.2.0 · last seen 1h ago · its conversations can be read");
    expect(machineWords(said(LAPTOP, "Workshop", { closed: true, copy: true, reach: "down" }), false, now)).toBe(
      "Closed to other devices · Octet 1.2.0 · its conversations can be read",
    );
    // While it answers itself, the copy is not mentioned.
    expect(machineWords(said(LAPTOP, "Laptop", { copy: true }), false, now)).toBe("On · Octet 1.2.0");
  });

  it("is searched with the others, unless the list is narrowed", () => {
    const { machines } = machinesFrom(
      {},
      connect([said(SERVER, "Server"), said(LAPTOP, "Laptop", { reach: "off", online: false, copy: true })]),
    );
    expect(searchedBy(ALL, machines)).toMatchObject({ here: true, others: [{ id: SERVER }, { id: LAPTOP }] });
    expect(searchedBy(HERE, machines)).toEqual({ here: true, others: [] });
    expect(searchedBy(LAPTOP, machines)).toMatchObject({ here: false, others: [{ id: LAPTOP }] });
  });
});
