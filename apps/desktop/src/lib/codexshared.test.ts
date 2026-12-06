// The Codex accounts on this computer sharing their conversations: on unless
// switched off, offered only by an engine that has it, drawn among the
// switches in Settings, carried to the engine (the stand-in's) and back, and
// what the account list says of each Codex account.

import { describe, expect, it, vi } from "vitest";

import { CODEX_SHARED, CODEX_SHARED_ABOUT, CODEX_SHARED_TITLE, codexSharedOn, sharingText } from "./codexshared";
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

describe("the Codex accounts' shared conversations", () => {
  it("is on unless it was switched off, also with an engine from before it", () => {
    expect(codexSharedOn(null)).toBe(true);
    expect(codexSharedOn({})).toBe(true);
    expect(codexSharedOn({ codex_shared: true })).toBe(true);
    expect(codexSharedOn({ codex_shared: false })).toBe(false);
  });

  it("says that only conversations are shared, and what switching it off does", () => {
    expect(CODEX_SHARED_ABOUT).toContain("carries on in the same Codex conversation");
    expect(CODEX_SHARED_ABOUT).toContain("never a sign-in");
    expect(CODEX_SHARED_ABOUT).toContain("those that joined stay joined");
    expect(CODEX_SHARED_ABOUT).toContain("On this computer only");
  });

  it("says for each Codex account whether it shares", () => {
    expect(sharingText({ sharing: { state: "shared" } })).toBe("Shares conversations with your other Codex accounts");
    expect(sharingText({ sharing: { state: "apart", why: "it joins in a moment" } })).toBe(
      "Keeps its conversations apart: it joins in a moment",
    );
    expect(sharingText({})).toBeNull();
    expect(sharingText({ sharing: null })).toBeNull();
  });

  it("is drawn among the switches when the engine has it, and not otherwise", async () => {
    const page = await openWithOthers();
    const { store } = page;
    expect(store.getState().capabilities).toContain(CODEX_SHARED);
    store.openSettings("general");
    const shown = await generalText();
    expect(shown).toContain(CODEX_SHARED_TITLE);

    const stand = (globalThis as unknown as { octetMock: { without(name: string | null): string } }).octetMock;
    stand.without(CODEX_SHARED);
    await until(
      () => store.getState().capabilities !== null && !store.getState().capabilities!.includes(CODEX_SHARED),
      "the engine went on listing the switch",
    );
    expect(await generalText()).not.toContain(CODEX_SHARED_TITLE);
    stand.without(null);
    await tick(100);
  });

  it("goes to the engine and comes back", async () => {
    vi.stubGlobal("location", { search: "" });
    const mock = await import("./mock");
    const api = mock.mockBackend();
    const welcome = (await api.request("settings")) as { settings: Settings };
    expect(codexSharedOn(welcome.settings)).toBe(true);
    await api.request({ set_settings: { settings: { ...welcome.settings, codex_shared: false } } });
    const after = (await api.request("settings")) as { settings: Settings };
    expect(after.settings.codex_shared).toBe(false);
    await api.request({ set_settings: { settings: { ...after.settings, codex_shared: true } } });
    expect(((await api.request("settings")) as { settings: Settings }).settings.codex_shared).toBe(true);
  });
});
