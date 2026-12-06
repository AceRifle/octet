// The store with several computers, against the stand-in backend: a second
// machine, "Server", comes up, is talked to, goes away and comes back, and
// is left behind when this computer leaves the Connect.

import { beforeAll, describe, expect, it, vi } from "vitest";

import type { Backend } from "./bridge";
import type { Item } from "./transcript";
import type { Request } from "./types";

type Store = typeof import("./store");
type Mock = typeof import("./mock");
interface Switches {
  server(to: "on" | "off" | "unreachable"): string;
  connect(to: "up" | "down"): string;
  rights(to: "everything" | "look"): string;
}

let store: Store;
let mock: Mock;
let api: Backend;
/** Every request the page made, with the computer it was sent to. */
const asked: { req: Request; machine: string | null }[] = [];
const switches = () => (globalThis as unknown as { octetMock: Switches }).octetMock;

const tick = (ms = 0) => new Promise<void>((resolve) => setTimeout(resolve, ms));

/** Wait until something is so (the stand-in answers after a moment, as an engine does). */
async function until(what: () => boolean, why: string): Promise<void> {
  for (let waited = 0; waited < 5000; waited += 20) {
    if (what()) return;
    await tick(20);
  }
  throw new Error(`Waited in vain: ${why}`);
}

const kindOf = (req: Request) => (typeof req === "string" ? req : Object.keys(req)[0]!);
const sentTo = (kind: string) => asked.filter((entry) => kindOf(entry.req) === kind).map((entry) => entry.machine);
const said = (thread: string) =>
  (store.getState().transcripts[thread]?.items ?? []).flatMap((item: Item) =>
    item.type === "user" || item.type === "assistant" ? [`${item.type}: ${item.text}`] : [],
  );

beforeAll(async () => {
  // The page is made for a browser: these are the few things of one it touches without a screen.
  const kept = new Map<string, string>();
  vi.stubGlobal("location", { search: "" });
  vi.stubGlobal("window", {});
  vi.stubGlobal("document", { hidden: true });
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => kept.get(key) ?? null,
    setItem: (key: string, value: string) => void kept.set(key, value),
    removeItem: (key: string) => void kept.delete(key),
  });
  mock = await import("./mock");
  const bridge = await import("./bridge");
  api = await bridge.backend();
  const request = api.request.bind(api);
  api.request = (req, machine) => {
    asked.push({ req, machine: machine ?? null });
    return request(req, machine);
  };
  store = await import("./store");
  await store.start();
  await until(() => store.getState().machines[mock.MOCK_SERVER]?.ready === true, "Server's lists never arrived");
});

describe("the store with a second computer", () => {
  it("lists a machine's threads with their machine once it is up", () => {
    const state = store.getState();
    expect(state.connect?.joined?.device).toBe(mock.MOCK_THIS_PC);
    // This computer itself is not one of "the others".
    expect(Object.keys(state.machines)).toEqual([mock.MOCK_SERVER]);
    for (const id of ["s1", "s2", "s3"]) {
      expect(state.threads[id]?.meta.id).toBe(id);
      expect(state.home[id]).toBe(mock.MOCK_SERVER);
    }
    // This computer's threads are there as before, and belong to nobody else.
    expect(state.threads.t1).toBeDefined();
    expect("t1" in state.home).toBe(false);
    // What belongs to Server's engine is kept with Server; the top level stays this computer's.
    const server = state.machines[mock.MOCK_SERVER]!;
    expect(server.accounts.map((account) => account.id)).toEqual(["sa1", "sa2"]);
    expect(server.profiles.map((profile) => profile.alias)).toEqual(["night-shift"]);
    expect(server.catalog.map((entry) => entry.provider)).toEqual(["claude", "codex"]);
    expect(server.draft).toMatchObject({ target: { provider: "claude", model: "opus" }, account: "sa1" });
    expect(state.accounts.some((account) => account.id === "sa1")).toBe(false);
    expect(store.can(state, "folders", mock.MOCK_SERVER)).toBe(true);
    expect(store.can(state, "folders")).toBe(false);
    expect(store.can(state, "terminals")).toBe(true);
  });

  it("fills the name field for joining with what the program says this computer is called", async () => {
    const machines = await import("./machines");
    await until(() => store.getState().info !== null, "the program never said anything about itself");
    expect(machines.nameOffered(null, store.getState().info)).toBe(mock.MOCK_COMPUTER_NAME);
    expect(machines.nameOffered("Desk", store.getState().info)).toBe("Desk");
  });

  it("sends a message for one of them to that machine and not to this computer", async () => {
    store.selectThread("s1");
    await until(() => store.getState().loaded.s1 === true, "s1 was never loaded");
    expect(sentTo("thread_subscribe").at(-1)).toBe(mock.MOCK_SERVER);
    asked.length = 0;
    expect(await store.send("Run the updates again")).toBe(true);
    expect(sentTo("send")).toEqual([mock.MOCK_SERVER]);
    await until(() => said("s1").some((line) => line.startsWith("assistant: Done, on Server")), "Server never answered");
    expect(said("s1").filter((line) => line === "user: Run the updates again")).toHaveLength(1);
    // Everything else about that thread goes there too.
    store.renameThread("s1", "Updates");
    await until(() => store.getState().threads.s1?.meta.title === "Updates", "the new title never arrived");
    expect(sentTo("rename")).toEqual([mock.MOCK_SERVER]);
    // And a thread of this computer is asked about here.
    store.interrupt("t1");
    await tick(20);
    expect(sentTo("interrupt")).toEqual([null]);
  });

  it("starts a new thread on the machine it runs on, with a folder of that machine", async () => {
    store.selectThread(null);
    store.chooseRunsOn(mock.MOCK_SERVER);
    expect(store.runsOnNow(store.getState())).toBe(mock.MOCK_SERVER);
    const folders = await store.loadFolders(mock.MOCK_SERVER, null);
    expect(folders.path).toBe("/home/sam/projects");
    store.chooseProject("/home/sam/projects/scratch");
    // The folder is remembered for that machine; this computer's own stays what it was.
    expect(store.draftOf(store.getState()).project).toBe("/home/sam/projects/scratch");
    expect(store.getState().draft.project).not.toBe("/home/sam/projects/scratch");
    asked.length = 0;
    expect(await store.send("Hello from the PC")).toBe(true);
    expect(sentTo("thread_create")).toEqual([mock.MOCK_SERVER]);
    expect(sentTo("send")).toEqual([mock.MOCK_SERVER]);
    const created = store.getState().selected!;
    expect(store.getState().home[created]).toBe(mock.MOCK_SERVER);
    expect(store.getState().threads[created]?.meta.project_dir).toBe("/home/sam/projects/scratch");
    store.chooseRunsOn(null);
    expect(store.draftOf(store.getState())).toBe(store.getState().draft);
  });

  // (Stage 2 refused this; since stage 3 the files are sent there. `farfiles.test.ts` has the rest.)
  it("sends files for a thread on another machine there, and fetches its pictures from there", async () => {
    store.selectThread("s3");
    store.attachPaths("s3", ["C:\\Users\\sam\\Pictures\\a.png", "C:\\Users\\sam\\Pictures\\b.png"]);
    expect(store.getState().attached.s3?.map((entry) => entry.name)).toEqual(["a.png", "b.png"]);
    await until(
      () => (store.getState().attached.s3 ?? []).every((entry) => entry.upload?.there != null),
      "the files never arrived on Server",
    );
    for (const entry of store.getState().attached.s3!) expect(entry.upload!.there).toMatch(/^\/home\/sam\/\.octet\/attachments\//);
    store.clearAttachments("s3");
    // A picture of such a thread is a file there: it is fetched from there.
    expect(await store.loadImage("s3", "/home/sam/shot.png")).toMatch(/^data:image\//);
  });

  it("ends up with every event once when the machine goes away and comes back", async () => {
    store.selectThread("s2");
    await until(() => store.getState().loaded.s2 === true, "s2 was never loaded");
    const before = said("s2");
    expect(await store.send("Count the products again")).toBe(true);
    await until(() => said("s2").includes("user: Count the products again"), "the message never showed");
    // The line is lost while Server is still working: its answer is not heard.
    switches().server("unreachable");
    await until(() => store.getState().machines[mock.MOCK_SERVER]?.reach === "down", "the loss was never noticed");
    await tick(1100);
    expect(said("s2").some((line) => line.startsWith("assistant: Done, on Server"))).toBe(false);
    // Its threads stay in the list meanwhile.
    expect(store.getState().threads.s2).toBeDefined();
    const connection = store.getState().machines[mock.MOCK_SERVER]!.connection;

    switches().server("on");
    await until(() => store.getState().machines[mock.MOCK_SERVER]!.connection > connection, "Server was never asked again");
    await until(() => said("s2").some((line) => line.startsWith("assistant: Done, on Server")), "the answer was never caught up on");
    // Nothing twice, nothing missing.
    expect(said("s2")).toEqual([
      ...before,
      "user: Count the products again",
      "assistant: Done, on Server. This is a **sample answer** from the pretend second computer.",
    ]);
    const numbers = (store.getState().transcripts.s2?.items ?? []).flatMap((item) => (item.seq === null ? [] : [item.seq]));
    expect(new Set(numbers).size).toBe(numbers.length);
    expect(store.getState().machines[mock.MOCK_SERVER]).toMatchObject({ reach: "up", why: null });

    // Away and back once more, with nothing new: still every event once.
    switches().connect("down");
    await until(() => store.getState().machines[mock.MOCK_SERVER]?.reach === "down", "the loss was never noticed");
    switches().connect("up");
    await until(() => store.getState().machines[mock.MOCK_SERVER]!.connection > connection + 1, "Server was never asked again");
    await tick(100);
    expect(said("s2").filter((line) => line === "user: Count the products again")).toHaveLength(1);
    expect(said("s2").filter((line) => line.startsWith("assistant: Done, on Server"))).toHaveLength(1);
  });

  it("keeps a machine's threads while it is off, and asks it for nothing", async () => {
    switches().server("off");
    await until(() => store.getState().machines[mock.MOCK_SERVER]?.reach === "off", "it was never seen to be off");
    expect(store.getState().threads.s1).toBeDefined();
    expect(store.getState().transcripts.s2?.items.length).toBeGreaterThan(0);
    asked.length = 0;
    const errors = store.getState().toasts.filter((entry) => entry.kind === "error").length;
    // Opening one of its threads that was never read here asks nobody: it is followed when Server is back.
    store.selectThread("s3");
    await tick(50);
    expect(asked.filter((entry) => entry.machine === mock.MOCK_SERVER && kindOf(entry.req) === "thread_subscribe")).toEqual([]);
    expect(store.getState().toasts.filter((entry) => entry.kind === "error")).toHaveLength(errors);
    switches().server("on");
    await until(() => store.getState().loaded.s3 === true, "s3 was never followed after Server came back");
  });

  it("drops the other machine's threads when this computer leaves the Connect", async () => {
    store.selectThread("s1");
    expect(await store.leaveConnect()).toBeNull();
    const state = store.getState();
    expect(state.connect?.joined).toBeNull();
    expect(state.machines).toEqual({});
    expect(state.home).toEqual({});
    expect(Object.keys(state.threads).filter((id) => id.startsWith("s"))).toEqual([]);
    expect(state.transcripts.s1).toBeUndefined();
    expect(state.transcripts.s2).toBeUndefined();
    // The thread of it that was on screen gives way to the new-thread screen.
    expect(state.selected).toBeNull();
    expect(store.runsOnNow(state)).toBeNull();
    // This computer's threads are untouched.
    expect(state.threads.t1).toBeDefined();
    // What Server says afterwards is not taken in.
    await tick(100);
    expect(Object.keys(store.getState().threads).filter((id) => id.startsWith("s"))).toEqual([]);
  });

  it("takes them in again after joining again", async () => {
    expect(await store.joinConnect("hello", "")).toContain("not a pairing link");
    expect(await store.joinConnect("octet://join/eyJhIjoid3NzOi8vc2VydmVyIn0", "Desk")).toBeNull();
    await until(() => store.getState().machines[mock.MOCK_SERVER]?.ready === true, "Server's lists never arrived");
    expect(store.getState().connect?.joined?.name).toBe("Desk");
    expect(store.getState().home.s1).toBe(mock.MOCK_SERVER);
  });
});
