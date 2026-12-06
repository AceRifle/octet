// A row of the strip's permission menu, chosen against the stand-in engine:
// it changes the next thread's mode, or the open thread's, through the same
// store function the footer's chip and the model control's permissions use
// (`choosePermission`), so a started thread's engine is asked `set_permission`.

import { beforeAll, describe, expect, it, vi } from "vitest";

import { permissionRows } from "./runstrip";
import type { PermissionMode, Request } from "./types";

vi.setConfig({ testTimeout: 20_000 });

type Store = typeof import("./store");
type Strip = typeof import("../components/RunStrip");

const tick = (ms = 0) => new Promise<void>((resolve) => setTimeout(resolve, ms));

async function until(what: () => boolean, why: string): Promise<void> {
  for (let waited = 0; waited < 5000; waited += 20) {
    if (what()) return;
    await tick(20);
  }
  throw new Error(`Waited in vain: ${why}`);
}

let store: Store;
let strip: Strip;
const asked: Request[] = [];

/** A click on the menu's row for `mode` while `now` is chosen (components/RunStrip.tsx: `PermissionMenu`). */
function clickRow(mode: PermissionMode, now: PermissionMode): void {
  strip.chooseRow(permissionRows(now).find((entry) => entry.mode === mode)!);
}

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
  await import("./mock");
  const bridge = await import("./bridge");
  const api = await bridge.backend();
  const request = api.request.bind(api);
  api.request = (req, machine) => {
    asked.push(req);
    return request(req, machine);
  };
  store = await import("./store");
  strip = await import("../components/RunStrip");
  await store.start();
  await until(() => store.getState().phase === "ready", "the page never was ready");
});

describe("choosing a mode from the strip's menu", () => {
  it("changes the next new thread's mode, and asks the engine nothing", () => {
    store.selectThread(null);
    const before = store.draftOf(store.getState()).permission;
    asked.length = 0;
    clickRow("plan", before);
    expect(store.draftOf(store.getState()).permission).toBe("plan");
    expect(asked.filter((req) => typeof req !== "string" && "set_permission" in req)).toEqual([]);
    clickRow(before, "plan");
    expect(store.draftOf(store.getState()).permission).toBe(before);
  });

  it("changes a started thread's mode through set_permission", async () => {
    store.selectThread("t1");
    await until(() => store.getState().loaded.t1 === true, "t1 was never loaded");
    const before = store.getState().threads.t1!.meta.permission;
    const next: PermissionMode = before === "full_auto" ? "ask" : "full_auto";
    asked.length = 0;
    clickRow(next, before);
    expect(asked).toContainEqual({ set_permission: { thread: "t1", mode: next } });
    await until(() => store.getState().threads.t1?.meta.permission === next, "the new mode never arrived");
  });

  it("does nothing for the row already chosen", () => {
    const now = store.getState().threads.t1!.meta.permission;
    asked.length = 0;
    clickRow(now, now);
    expect(asked).toEqual([]);
  });
});
