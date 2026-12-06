// What is on screen, as a stack, and what Back does in every state.

import { describe, expect, it } from "vitest";

import { backStep, screens, type OnScreen, type Step } from "./back";

const LIST: OnScreen = {
  narrow: true,
  view: "chat",
  threadOpen: false,
  reviewing: false,
  terminal: false,
  settingsPage: false,
};

const at = (patch: Partial<OnScreen>): OnScreen => ({ ...LIST, ...patch });

describe("what is on screen in the phone layout", () => {
  it("is the list, then a thread over it, then its changes or terminal over that", () => {
    expect(screens(LIST)).toEqual(["list"]);
    expect(screens(at({ threadOpen: true }))).toEqual(["list", "thread"]);
    expect(screens(at({ threadOpen: true, reviewing: true }))).toEqual(["list", "thread", "changes"]);
    expect(screens(at({ threadOpen: true, terminal: true }))).toEqual(["list", "thread", "terminal"]);
    // Both open (from before the layout became narrow): the terminal is the one in front.
    expect(screens(at({ threadOpen: true, reviewing: true, terminal: true }))).toEqual([
      "list",
      "thread",
      "changes",
      "terminal",
    ]);
  });

  it("puts the browser over the thread in the place of the changes, and Back closes it", () => {
    expect(screens(at({ threadOpen: true, browser: true }))).toEqual(["list", "thread", "browser"]);
    expect(backStep(at({ threadOpen: true, browser: true }), false)).toBe("close-browser");
    // A terminal opened over it is closed first.
    expect(screens(at({ threadOpen: true, browser: true, terminal: true }))).toEqual(["list", "thread", "browser", "terminal"]);
    expect(backStep(at({ threadOpen: true, browser: true, terminal: true }), false)).toBe("close-terminal");
    // One side pane at a time: the changes, if both were said to be open.
    expect(screens(at({ threadOpen: true, browser: true, reviewing: true }))).toEqual(["list", "thread", "changes"]);
    expect(screens(at({ browser: true }))).toEqual(["list"]);
    expect(screens(at({ narrow: false, browser: true }))).toEqual(["list", "browser"]);
    expect(backStep(at({ narrow: false, browser: true }), false)).toBe("close-browser");
  });

  it("does not count the changes or a terminal while the list is in front", () => {
    expect(screens(at({ reviewing: true, terminal: true }))).toEqual(["list"]);
  });

  it("puts Settings, and one page of it, over whatever was there", () => {
    expect(screens(at({ view: "settings" }))).toEqual(["list", "settings"]);
    expect(screens(at({ view: "settings", settingsPage: true }))).toEqual(["list", "settings", "settings-page"]);
    // Opened from a thread (a link in the conversation): the thread is under it.
    expect(screens(at({ view: "settings", threadOpen: true, settingsPage: true }))).toEqual([
      "list",
      "thread",
      "settings",
      "settings-page",
    ]);
    // The thread's changes are not on screen while Settings is.
    expect(screens(at({ view: "settings", threadOpen: true, reviewing: true }))).toEqual(["list", "thread", "settings"]);
    expect(screens(at({ view: "automations" }))).toEqual(["list", "automations"]);
  });
});

describe("what is on screen on a wide screen", () => {
  const wide = (patch: Partial<OnScreen>) => at({ narrow: false, ...patch });
  it("has no thread layer and no list of Settings pages: both are beside the list", () => {
    expect(screens(wide({}))).toEqual(["list"]);
    expect(screens(wide({ threadOpen: true }))).toEqual(["list"]);
    expect(screens(wide({ reviewing: true }))).toEqual(["list", "changes"]);
    expect(screens(wide({ terminal: true, reviewing: true }))).toEqual(["list", "changes", "terminal"]);
    expect(screens(wide({ view: "settings", settingsPage: true }))).toEqual(["list", "settings"]);
  });
});

describe("Back", () => {
  const cases: [string, OnScreen, Step][] = [
    ["on the list leaves the app", LIST, "leave"],
    ["in a thread goes to the list", at({ threadOpen: true }), "list"],
    ["in the changes goes to the thread", at({ threadOpen: true, reviewing: true }), "close-changes"],
    ["in the terminal goes to the thread", at({ threadOpen: true, terminal: true }), "close-terminal"],
    ["in the terminal over the changes closes the terminal first", at({ threadOpen: true, reviewing: true, terminal: true }), "close-terminal"],
    ["on the list of Settings pages closes Settings", at({ view: "settings" }), "close-settings"],
    ["on a page of Settings goes to the list of pages", at({ view: "settings", settingsPage: true }), "settings-pages"],
    ["in the automations closes them", at({ view: "automations" }), "close-automations"],
    ["on a wide screen closes the changes", at({ narrow: false, reviewing: true }), "close-changes"],
    ["on a wide screen in Settings closes Settings, page or not", at({ narrow: false, view: "settings", settingsPage: true }), "close-settings"],
    ["on a wide screen with nothing open leaves", at({ narrow: false, threadOpen: true }), "leave"],
  ];
  for (const [what, on, step] of cases) {
    it(what, () => expect(backStep(on, false)).toBe(step));
  }

  it("closes an open dialog or menu first, whatever is under it", () => {
    for (const [, on] of cases) expect(backStep(on, true)).toBe("close");
  });

  it("walks from a page of Settings opened in a thread all the way out, one step at a time", () => {
    let on = at({ view: "settings", threadOpen: true, settingsPage: true, reviewing: true });
    const walked: Step[] = [];
    for (let presses = 0; presses < 6; presses += 1) {
      const step = backStep(on, false);
      walked.push(step);
      if (step === "leave") break;
      if (step === "settings-pages") on = { ...on, settingsPage: false };
      if (step === "close-settings") on = { ...on, view: "chat" };
      if (step === "close-changes") on = { ...on, reviewing: false };
      if (step === "list") on = { ...on, threadOpen: false };
    }
    expect(walked).toEqual(["settings-pages", "close-settings", "close-changes", "list", "leave"]);
  });
});
