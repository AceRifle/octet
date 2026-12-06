// Names and suggestions written by a small model of the thread's account:
// the switch in Settings (on unless switched off, named among the shared
// switches), what goes into the box from a suggestion, when Suggest is
// offered, and the stand-in's answers through the store (a suggestion, and
// none this time). The button is drawn into text (no browser here).

import { describe, expect, it, vi } from "vitest";

import { openWithOthers, tick } from "./others.fixture";
import { itemWords } from "./shared";
import type { Settings } from "./types";
import { NO_SUGGESTION, SUGGESTING, WRITTEN_ABOUT, WRITTEN_TEXTS, WRITTEN_TITLE, suggestionText, writtenOn } from "./written";

vi.setConfig({ testTimeout: 20_000 });

const pretend = () => (globalThis as unknown as { octetMock: { suggest(on: boolean): string } }).octetMock;

/** The Suggest button as drawn, as a person reads it. */
async function drawButton(suggesting: boolean, disabled = false): Promise<string> {
  vi.stubGlobal("self", globalThis);
  const React = await import("react");
  const { renderToString } = await import("react-dom/server");
  const { SuggestButton } = await import("../components/ReviewPane");
  return renderToString(React.createElement(SuggestButton, { what: "commit", suggesting, disabled, onClick: () => undefined }));
}

describe("the switch", () => {
  it("is on unless it was switched off, also with an engine from before it", () => {
    expect(writtenOn(null)).toBe(true);
    expect(writtenOn({})).toBe(true);
    expect(writtenOn({ written_names: true })).toBe(true);
    expect(writtenOn({ written_names: false })).toBe(false);
  });

  it("says what it does, in plain words", () => {
    expect(WRITTEN_ABOUT).toContain("Let a small model of the same account write thread names and suggest commit messages");
    expect(WRITTEN_ABOUT).toContain("not in the usage totals");
    expect(itemWords({ kind: "setting", name: "written_names" })).toBe(`the switch “${WRITTEN_TITLE}”`);
  });

  it("goes to the engine and comes back", async () => {
    vi.stubGlobal("location", { search: "" });
    const mock = await import("./mock");
    const api = mock.mockBackend();
    const welcome = (await api.request("settings")) as { settings: Settings };
    expect(writtenOn(welcome.settings)).toBe(true);
    await api.request({ set_settings: { settings: { ...welcome.settings, written_names: false } } });
    expect(((await api.request("settings")) as { settings: Settings }).settings.written_names).toBe(false);
    await api.request({ set_settings: { settings: { ...welcome.settings, written_names: true } } });
  });
});

describe("a suggestion", () => {
  it("goes into the box whole for a commit, and as a title for a pull request", () => {
    const proposed = { title: "Fix the login page", body: "- Check the password\n- Say why it failed" };
    expect(suggestionText("commit", proposed)).toBe("Fix the login page\n\n- Check the password\n- Say why it failed");
    expect(suggestionText("pull_request", proposed)).toBe("Fix the login page");
    expect(suggestionText("commit", { title: "Fix it", body: "" })).toBe("Fix it");
    expect(suggestionText("commit", { title: "Fix it" })).toBe("Fix it");
  });

  it("is none when nothing came", () => {
    expect(suggestionText("commit", null)).toBeNull();
    expect(suggestionText("commit", { title: "  ", body: "a body alone" })).toBeNull();
    expect(NO_SUGGESTION).toBe("No suggestion this time.");
  });

  it("is asked for with a button that says when it waits", async () => {
    const ready = await drawButton(false);
    expect(ready).toContain(">Suggest</button>");
    expect(ready).toContain("Let a small model of this account suggest a commit message");
    expect(ready).not.toMatch(/\sdisabled(=""|\s|>)/);
    const waiting = await drawButton(true);
    expect(waiting).toContain(SUGGESTING);
    expect(waiting).toMatch(/\sdisabled(=""|\s|>)/);
  });
});

describe("Suggest", () => {
  it("is offered only by an engine that writes suggestions, with the switch on", async () => {
    const page = await openWithOthers();
    const { store } = page;
    const thread = "t1";
    expect(store.getState().capabilities).toContain(WRITTEN_TEXTS);
    expect(store.suggests(store.getState(), thread)).toBe(true);
    const settings = store.getState().settings!;
    expect(store.suggests({ ...store.getState(), settings: { ...settings, written_names: false } }, thread)).toBe(false);
    expect(store.suggests({ ...store.getState(), capabilities: ["terminals"] }, thread)).toBe(false);
  });

  it("brings the stand-in's suggestion, or none this time", async () => {
    const page = await openWithOthers();
    const { store } = page;
    const proposed = await store.propose("t1", "commit");
    expect(proposed?.title).toMatch(/^Update /);
    expect(proposed?.body).not.toBe("");
    expect(page.asked.some(({ req }) => typeof req !== "string" && "propose" in req)).toBe(true);
    const title = await store.propose("t1", "pull_request");
    expect(suggestionText("pull_request", title)).toBe(proposed?.title);

    pretend().suggest(false);
    expect(await store.propose("t1", "commit")).toBeNull();
    pretend().suggest(true);
    // A thread in a folder that is not a repository has nothing to go by.
    expect(store.getState().threads.t6?.meta.project_dir).toMatch(/meeting-notes$/);
    expect(await store.propose("t6", "commit")).toBeNull();
    await tick();
  });
});
