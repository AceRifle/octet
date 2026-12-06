// "Go back to here", as the window does it against the stand-in engine: at
// once the messages from that point on are dimmed and the message is in the
// message box; the dimmed part goes when the engine says the thread went back;
// a refusal puts everything back as it was (but not over what the person typed
// meanwhile) and says why in a notice.

import { beforeEach, describe, expect, it, vi } from "vitest";

import type { Request } from "./types";

type Store = typeof import("./store");

const tick = (ms = 0) => new Promise<void>((resolve) => setTimeout(resolve, ms));

async function until(what: () => boolean, why: string): Promise<void> {
  for (let waited = 0; waited < 5000; waited += 10) {
    if (what()) return;
    await tick(10);
  }
  throw new Error(`Waited in vain: ${why}`);
}

const pretend = () => (globalThis as unknown as { octetMock: { refuseRewind: (on: boolean) => void } }).octetMock;

let asked: Request[];

interface Page {
  store: Store;
  going: typeof import("./goingback");
  dictation: typeof import("./dictation");
}

async function open(): Promise<Page> {
  vi.resetModules();
  await import("./mock");
  const bridge = await import("./bridge");
  const api = await bridge.backend();
  const request = api.request.bind(api);
  api.request = (req, machine) => {
    asked.push(req);
    return request(req, machine);
  };
  const store = await import("./store");
  const dictation = await import("./dictation");
  const going = await import("./goingback");
  await store.start();
  await until(() => store.getState().phase === "ready" && "t1" in store.getState().threads, "the page never was ready");
  return { store, going, dictation };
}

/** A thread on screen with a message of the person's that can be gone back to: its text and seq. */
async function pointIn(store: Store): Promise<{ thread: string; seq: number; text: string }> {
  const local = Object.values(store.getState().threads).filter(
    (one) => one.meta.parent === null && (one.meta.status === "idle" || one.meta.status === "error") && !(one.meta.id in store.getState().home),
  );
  for (const { meta } of local) {
    const thread = meta.id;
    store.selectThread(thread);
    await until(() => store.getState().loaded[thread] === true, "the thread never arrived");
    const said = store.getState().transcripts[thread]!.items.filter((item) => item.type === "user" && item.seq !== null && item.byOctet !== true);
    const last = said.at(-1);
    if (last?.type === "user" && last.seq !== null && last.steer !== true) return { thread, seq: last.seq, text: last.text };
  }
  throw new Error("no thread to go back in");
}

const rewinds = () => asked.flatMap((req) => (typeof req === "object" && "rewind" in req ? [req.rewind] : []));

beforeEach(() => {
  asked = [];
  vi.stubGlobal("location", { search: "" });
  vi.stubGlobal("window", {});
  vi.stubGlobal("document", { hidden: true });
  vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => undefined, removeItem: () => undefined });
});

describe("the dimmed part", () => {
  it("starts at the message gone back to, and is nothing when nothing goes back", async () => {
    const { going } = await open();
    const items = [{ seq: 1 }, { seq: 2 }, { seq: null }, { seq: 5 }, { seq: null }, { seq: 7 }];
    expect(going.dimmedFrom(items, 5)).toBe(3);
    expect(going.dimmedFrom(items, 4)).toBe(3);
    expect(going.dimmedFrom(items, undefined)).toBe(-1);
    expect(going.dimmedFrom(items, 9)).toBe(-1);
  });

  it("takes the message out of the box again only when the box still holds what was put in", async () => {
    const { going } = await open();
    expect(going.withLine("", "Fix it")).toBe("Fix it");
    expect(going.withLine("Draft", "Fix it")).toBe("Draft\nFix it");
    expect(going.takenOut("Draft\nFix it", { before: "Draft", after: "Draft\nFix it" })).toBe("Draft");
    expect(going.takenOut("Draft\nFix it, please", { before: "Draft", after: "Draft\nFix it" })).toBeNull();
  });
});

describe("going back", () => {
  it("dims at once and puts the message into the box at once, then settles when the engine says it went", async () => {
    const { store, going, dictation } = await open();
    const { thread, seq, text } = await pointIn(store);
    dictation.unsent.set(thread, "half a thought");

    const done = going.goBackTo(thread, seq, false, text, []);
    // Nothing waited for: the part from the message on is dimmed, and the message is in the box.
    expect(store.getState().rewinding[thread]).toBe(seq);
    expect(dictation.unsent.get(thread)).toBe(`half a thought\n${text}`);
    await until(() => rewinds().length === 1, "the engine was never asked");
    expect(rewinds()).toEqual([{ thread, seq, files: false }]);
    // Still dimmed until the engine's word.
    expect(store.getState().rewinding[thread]).toBe(seq);

    expect(await done).toBe(true);
    expect(store.getState().rewinding).not.toHaveProperty(thread);
    const items = store.getState().transcripts[thread]!.items;
    // (Only the line saying it went back is newer than the point.)
    expect(items.some((item) => item.type !== "rewound" && item.seq !== null && item.seq >= seq)).toBe(false);
    expect(items.at(-1)?.type).toBe("rewound");
    // The text stays in the box, to be changed and sent again.
    expect(dictation.unsent.get(thread)).toBe(`half a thought\n${text}`);
  });

  it("puts everything back when the engine refuses at once, and says why", async () => {
    const { store, going, dictation } = await open();
    const { thread, text } = await pointIn(store);
    // A message this thread cannot go back to: the engine says no to the request itself.
    const done = going.goBackTo(thread, 99_999, false, text, []);
    expect(store.getState().rewinding[thread]).toBe(99_999);
    expect(dictation.unsent.get(thread)).toBe(text);
    expect(await done).toBe(false);
    expect(store.getState().rewinding).not.toHaveProperty(thread);
    expect(dictation.unsent.has(thread)).toBe(false);
    expect(store.getState().toasts.at(-1)).toMatchObject({
      kind: "error",
      title: store.NOT_BACK,
      text: "That is not a message this thread can go back to.",
    });
  });

  it("puts everything back when the worker refuses afterwards, but keeps a text the person changed", async () => {
    const { store, going, dictation } = await open();
    const { thread, seq, text } = await pointIn(store);
    const before = store.getState().transcripts[thread]!.items.length;
    pretend().refuseRewind(true);

    // The person did not touch the box: it is as it was.
    let done = going.goBackTo(thread, seq, true, text, []);
    expect(store.getState().rewinding[thread]).toBe(seq);
    expect(await done).toBe(false);
    expect(store.getState().rewinding).not.toHaveProperty(thread);
    expect(dictation.unsent.has(thread)).toBe(false);
    expect(store.getState().toasts.at(-1)).toMatchObject({
      kind: "error",
      title: "Could not go back.",
      text: "The files could not be put back, so nothing was undone.",
    });
    // Nothing of the conversation went.
    const items = store.getState().transcripts[thread]!.items;
    expect(items.slice(0, before).some((item) => item.type === "rewound")).toBe(false);

    // The person changed the text meanwhile: it stays as they made it.
    done = going.goBackTo(thread, seq, true, text, []);
    dictation.unsent.set(thread, `${text} and also the tests`);
    expect(await done).toBe(false);
    expect(dictation.unsent.get(thread)).toBe(`${text} and also the tests`);
  });

  it("attaches what went with the message at once, and takes it off again on a refusal", async () => {
    const { store, going } = await open();
    const { thread, text } = await pointIn(store);
    const done = going.goBackTo(thread, 99_999, false, text, ["C:\\Users\\sam\\shot.png"]);
    expect((store.getState().attached[thread] ?? []).map((entry) => entry.path)).toEqual(["C:\\Users\\sam\\shot.png"]);
    expect(await done).toBe(false);
    expect(store.getState().attached[thread] ?? []).toEqual([]);
  });
});
