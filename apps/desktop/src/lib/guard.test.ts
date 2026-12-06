// The guard's switch in Settings: on unless switched off, named among the
// shared switches, and carried to the engine (the stand-in's) and back.

import { describe, expect, it, vi } from "vitest";

import { GUARD_ABOUT, GUARD_TITLE, guardOn } from "./guard";
import { itemWords } from "./shared";
import type { Settings } from "./types";

describe("the guard's switch", () => {
  it("is on unless it was switched off, also with an engine from before it", () => {
    expect(guardOn(null)).toBe(true);
    expect(guardOn({})).toBe(true);
    expect(guardOn({ guard: true })).toBe(true);
    expect(guardOn({ guard: false })).toBe(false);
  });

  it("says what it does, and that it is no sandbox", () => {
    expect(GUARD_TITLE).toBe("Guard against catastrophic commands");
    expect(GUARD_ABOUT).toContain("not a sandbox");
    expect(GUARD_ABOUT).toContain("octet-guard-test");
    expect(itemWords({ kind: "setting", name: "guard" })).toBe(`the switch “${GUARD_TITLE}”`);
  });

  it("goes to the engine and comes back", async () => {
    // The stand-in is made for a browser: it reads the page's address.
    vi.stubGlobal("location", { search: "" });
    const mock = await import("./mock");
    const api = mock.mockBackend();
    const welcome = (await api.request("settings")) as { settings: Settings };
    expect(guardOn(welcome.settings)).toBe(true);
    await api.request({ set_settings: { settings: { ...welcome.settings, guard: false } } });
    const after = (await api.request("settings")) as { settings: Settings };
    expect(after.settings.guard).toBe(false);
    await api.request({ set_settings: { settings: { ...after.settings, guard: true } } });
    expect(((await api.request("settings")) as { settings: Settings }).settings.guard).toBe(true);
  });
});
