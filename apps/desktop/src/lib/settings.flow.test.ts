// Settings as a screen of its own, against the stand-in engine: opening it
// and going back (Back, Escape, the phone's Back) shows the thread that was
// open with its panes, and a search ("notif…") chosen opens the section the
// row is in and marks the row for a moment.

import { beforeEach, describe, expect, it, vi } from "vitest";

vi.setConfig({ testTimeout: 20_000 });

type Store = typeof import("./store");
type Search = typeof import("../components/SettingsSearch");

const tick = (ms = 0) => new Promise<void>((resolve) => setTimeout(resolve, ms));

async function until(what: () => boolean, why: string): Promise<void> {
  for (let waited = 0; waited < 5000; waited += 20) {
    if (what()) return;
    await tick(20);
  }
  throw new Error(`Waited in vain: ${why}`);
}

interface Page {
  store: Store;
  search: Search;
  /** The section on screen, as HTML (first paint). */
  section: () => Promise<string>;
}

async function open(): Promise<Page> {
  vi.resetModules();
  await import("./mock");
  const store = await import("./store");
  const search = await import("../components/SettingsSearch");
  await store.start();
  await until(() => store.getState().phase === "ready" && "t5" in store.getState().threads, "the page never was ready");
  await until(() => store.getState().capabilities !== null, "the engine never said what it can do");
  const section = async () => {
    vi.stubGlobal("self", globalThis);
    const React = await import("react");
    const { renderToString } = await import("react-dom/server");
    return renderToString(React.createElement((await import("../components/SettingsView")).SettingsView));
  };
  return { store, search, section };
}

/** The element with this id, as drawn. */
const element = (html: string, id: string) => new RegExp(`<[a-z0-9]+ id="${id}"[^>]*>`).exec(html)?.[0] ?? null;

beforeEach(() => {
  vi.stubGlobal("location", { search: "" });
  vi.stubGlobal("window", {});
  vi.stubGlobal("document", { hidden: true, querySelector: () => null });
  vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => undefined, removeItem: () => undefined });
});

describe("Settings with the whole window", () => {
  it("goes back to the thread that was open, with its changes beside it, by Back and by Escape", async () => {
    const { store } = await open();
    store.selectThread("t5");
    await until(() => store.getState().loaded.t5 === true, "the thread never arrived");
    store.setReviewing(true);
    const before = store.getState();
    expect(before.reviewing).toBe(true);

    // "Back" at the top of the column (and Escape, which does the same at the computer).
    store.openSettings();
    expect(store.getState().view).toBe("settings");
    store.closeSettings();
    expect(store.getState()).toMatchObject({ view: "chat", selected: "t5", reviewing: true });
    expect(store.getState().transcripts.t5).toBe(before.transcripts.t5);

    // From a section, by the way Back goes (the phone's Back button, Escape in the phone layout).
    store.openSettings("accounts");
    const { stepBack } = await import("../components/Back");
    stepBack();
    expect(store.getState()).toMatchObject({ view: "chat", selected: "t5", reviewing: true });
  });

  it("opens the section of a search result, and marks the row for a moment", async () => {
    const { store, search, section } = await open();
    store.selectThread("t5");
    store.openSettings("accounts");

    // "notif…": the switch in General, first among what is found.
    const { searchSettings, resultsInOrder } = await import("./settingssearch");
    const entries = search.settingsEntries(store.getState(), (words) => words, {});
    const results = resultsInOrder(searchSettings("notif", entries));
    expect(results[0]).toMatchObject({ key: "general:notifications", title: "Notifications", tab: "general" });

    search.chooseResult(results[0]!);
    expect(store.getState()).toMatchObject({ view: "settings", settingsTab: "general", selected: "t5" });
    const html = await section();
    expect(element(html, "setting-general-notifications")).toMatch(/class="setting setting-marked"/);
    // Only that row is marked.
    expect(html.match(/setting-marked/g)).toHaveLength(1);

    // A moment later it is a row as any other.
    const { SETTINGS_MARK_MS } = await import("./store");
    await tick(SETTINGS_MARK_MS + 100);
    expect(store.getState().settingsMark).toBeNull();
    expect(element(await section(), "setting-general-notifications")).toMatch(/class="setting"/);
  });

  it("finds a row of another section and a thing of the person's, and searches no section that is not offered", async () => {
    const { store, search, section } = await open();
    const { searchSettings, resultsInOrder } = await import("./settingssearch");
    const say = (words: string) => words;
    const things = { profiles: store.getState().profiles.map((profile) => ({ alias: profile.alias, detail: "" })) };
    const entries = search.settingsEntries(store.getState(), say, things);

    const remove = resultsInOrder(searchSettings("uninstall", entries))[0]!;
    search.chooseResult(remove);
    expect(store.getState().settingsTab).toBe("updates");
    expect(element(await section(), "setting-updates-remove")).toMatch(/setting-marked/);

    const alias = store.getState().profiles[0]?.alias;
    expect(alias).toBeDefined();
    const profile = resultsInOrder(searchSettings(alias!, entries)).find((entry) => entry.kind === "thing")!;
    search.chooseResult(profile);
    expect(store.getState().settingsTab).toBe("profiles");
    expect(await section()).toMatch(/class="card profile setting-marked"/);

    // An engine without dictation has no Voice section: it is not searched.
    expect(entries.some((entry) => entry.tab === "voice")).toBe(search.tabOffered(store.getState(), "voice"));
  });
});
