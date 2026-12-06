// The switch for going back or forking at a point inside Claude Code's own
// conversation: off unless switched on, offered only by an engine that has
// it, drawn among the switches in Settings, carried to the engine (the
// stand-in's) and back, and never among the settings shared between machines.

import { describe, expect, it, vi } from "vitest";

import { KEEPS_ABOUT, KEEPS_MEMORY, KEEPS_TITLE, keepsMemoryOn } from "./keepsmemory";
import { openWithOthers, tick, until } from "./others.fixture";
import type { Settings } from "./types";

vi.setConfig({ testTimeout: 20_000 });

/** The General page of Settings as a person reads it (first paint only). */
async function generalText(): Promise<string> {
  vi.stubGlobal("self", globalThis);
  const React = await import("react");
  const { renderToString } = await import("react-dom/server");
  const html = renderToString(React.createElement((await import("../components/SettingsView")).SettingsView));
  return html
    .replace(/<!-- -->/g, "")
    .replace(/<[^>]+>/g, " ")
    .replace(/&#x27;/g, "'")
    .replace(/&quot;/g, '"')
    .replace(/&amp;/g, "&")
    .replace(/\s+/g, " ");
}

describe("the switch for Claude Code's own memory", () => {
  it("is off unless it was switched on, also with an engine from before it", () => {
    expect(keepsMemoryOn(null)).toBe(false);
    expect(keepsMemoryOn({})).toBe(false);
    expect(keepsMemoryOn({ claude_keeps_memory: false })).toBe(false);
    expect(keepsMemoryOn({ claude_keeps_memory: true })).toBe(true);
  });

  it("says what it does, that it is to be tried, and how to tell it worked", () => {
    expect(KEEPS_ABOUT).toContain("Going back or forking at a point on Claude Code keeps Claude Code's own memory up to that point");
    expect(KEEPS_ABOUT).toContain("an option Claude Code does not document");
    expect(KEEPS_ABOUT).toContain("ask the AI what it remembers doing last");
    expect(KEEPS_ABOUT).toContain("On this computer only");
  });

  it("is drawn among the switches when the engine has it, and not otherwise", async () => {
    const page = await openWithOthers();
    const { store } = page;
    expect(store.getState().capabilities).toContain(KEEPS_MEMORY);
    store.openSettings("general");
    const shown = await generalText();
    expect(shown).toContain(KEEPS_TITLE);
    expect(shown).toContain("To be tried");

    // An engine from before the switch.
    const stand = (globalThis as unknown as { octetMock: { without(name: string | null): string } }).octetMock;
    stand.without(KEEPS_MEMORY);
    await until(
      () => store.getState().capabilities !== null && !store.getState().capabilities!.includes(KEEPS_MEMORY),
      "the engine went on listing the switch",
    );
    expect(await generalText()).not.toContain(KEEPS_TITLE);
    stand.without(null);
    await tick(100);
  });

  it("goes to the engine and comes back", async () => {
    vi.stubGlobal("location", { search: "" });
    const mock = await import("./mock");
    const api = mock.mockBackend();
    const welcome = (await api.request("settings")) as { settings: Settings };
    expect(keepsMemoryOn(welcome.settings)).toBe(false);
    await api.request({ set_settings: { settings: { ...welcome.settings, claude_keeps_memory: true } } });
    const after = (await api.request("settings")) as { settings: Settings };
    expect(after.settings.claude_keeps_memory).toBe(true);
    await api.request({ set_settings: { settings: { ...after.settings, claude_keeps_memory: false } } });
    expect(((await api.request("settings")) as { settings: Settings }).settings.claude_keeps_memory).toBe(false);
  });
});
