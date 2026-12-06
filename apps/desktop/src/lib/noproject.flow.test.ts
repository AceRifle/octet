// A thread without a project, as the page starts one against the stand-in
// engine: "No project folder" is chosen, remembered, and sent as an empty
// folder; choosing a folder again takes its place.

import { beforeEach, describe, expect, it, vi } from "vitest";

import type { Request } from "./types";

type Store = typeof import("./store");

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
/** Every request the page made. */
let asked: Request[];

async function open(): Promise<Store> {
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
  await store.start();
  await until(() => store.getState().phase === "ready" && "t1" in store.getState().threads, "the page never was ready");
  return store;
}

beforeEach(() => {
  kept = new Map();
  asked = [];
  vi.stubGlobal("location", { search: "" });
  vi.stubGlobal("window", {});
  vi.stubGlobal("document", { hidden: true });
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => kept.get(key) ?? null,
    setItem: (key: string, value: string) => void kept.set(key, value),
    removeItem: (key: string) => void kept.delete(key),
  });
});

describe("a thread without a project", () => {
  it("is chosen, sent as an empty folder, and remembered until a folder is chosen", async () => {
    let store = await open();
    // This computer has threads: nothing is chosen for the next one yet.
    expect(store.draftFolderOf(store.getState())).toEqual({ kind: "unchosen" });

    store.chooseNoProject();
    expect(store.draftFolderOf(store.getState())).toEqual({ kind: "none" });
    expect(kept.get("octet.noProject")).toBe("1");

    expect(await store.send("What should we cook for twelve people?")).toBe(true);
    const create = asked.find((req): req is Extract<Request, { thread_create: unknown }> => typeof req === "object" && "thread_create" in req);
    expect(create?.thread_create).toMatchObject({ project_dir: "", isolation: "folder" });
    const made = store.getState().threads[store.getState().selected!]!;
    expect(made.meta.no_project).toBe(true);
    expect(made.meta.project_dir).toMatch(/\\chats\\t\d+$/);
    // The next thread is just a conversation too, and no folder of its own is offered as a project.
    expect(store.draftFolderOf(store.getState())).toEqual({ kind: "none" });
    expect(store.getState().recentProjects).toEqual([]);

    // Opened again: still so.
    store = await open();
    expect(store.getState().draft).toMatchObject({ project: null, noProject: true });

    store.chooseProject("C:\\Users\\sam\\Projects\\shop-site");
    expect(store.draftFolderOf(store.getState())).toEqual({ kind: "folder", path: "C:\\Users\\sam\\Projects\\shop-site" });
    expect(kept.get("octet.noProject")).toBe("");
  });

  it("cannot be started before anything is chosen, where the computer has threads", async () => {
    const store = await open();
    expect(await store.send("Hello")).toBe(false);
    expect(asked.some((req) => typeof req === "object" && "thread_create" in req)).toBe(false);
    expect(store.getState().toasts.at(-1)?.text).toBe("Choose the project folder this thread should work in first.");
  });
});
