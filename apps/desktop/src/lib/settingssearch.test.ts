// The search of Settings, as it is worked out (no page): what it can find,
// how typed words find it and how the found words are marked, the order of
// the results, and the key that puts the caret in it.

import { describe, expect, it } from "vitest";

import { markedParts } from "./library";
import { COMPUTER_CAP } from "./computer";
import { LIBRARY_EDIT } from "./libraryedit";
import {
  entryMatches,
  isSettingsFind,
  NOTHING_FOUND,
  resultsInOrder,
  searchSettings,
  settingsIndex,
  type IndexInput,
  type SettingsEntry,
} from "./settingssearch";
import {
  GENERAL,
  sectionTarget,
  SECTIONS,
  settingTarget,
  SKILLS,
  TABLES,
  textOf,
  textShown,
  thingTarget,
  UPDATES,
  VOICE,
} from "./settingstexts";

const same = (words: string) => words;

/** Everything offered, by an engine that can do everything, at the computer, with some of the person's things. */
const EVERYTHING: IndexInput = {
  offered: () => true,
  shown: (text) => textShown(text, () => true, true),
  atComputer: true,
  say: same,
  things: {
    accounts: [{ id: "acc-1", label: "Work", detail: "sam@example.com" }],
    profiles: [{ alias: "coder", detail: "Opus 5.5 · high  →  6.1 Sol" }],
    skills: [{ name: "planning", description: "Plan the work before it starts." }],
    commands: [{ name: "review", description: "Review the change on this branch." }],
    agents: [{ name: "code-reviewer", description: "Reads a change and says what is wrong with it." }],
  },
};

describe("what the search of Settings can find", () => {
  it("has every row and sub-heading of every section's table, as the page says it", () => {
    // (The phone's rows too: here every row is drawn.)
    const index = settingsIndex({ ...EVERYTHING, shown: () => true });
    const byKey = new Map(index.map((entry) => [entry.key, entry]));
    let walked = 0;
    for (const [tab, table] of Object.entries(TABLES)) {
      for (const [id, text] of Object.entries(table ?? {})) {
        walked += 1;
        // Each entry is named as in its table and knows its section.
        expect([text.tab, text.id]).toEqual([tab, id]);
        const entry = byKey.get(`${tab}:${id}`);
        expect(entry, `${tab}.${id} is not found by the search`).toBeDefined();
        expect(entry).toMatchObject({
          tab,
          title: text.title,
          about: text.about,
          target: settingTarget(text),
          kind: text.heading === true ? "heading" : "row",
        });
      }
    }
    expect(walked).toBeGreaterThan(40);
    // Every section, under its own name.
    for (const section of SECTIONS) {
      expect(byKey.get(`section:${section.id}`)).toMatchObject({ title: section.label, target: sectionTarget(section.id), kind: "section" });
    }
    // The targets are all different: one choice marks one row.
    expect(new Set(index.map((entry) => entry.target)).size).toBe(index.length);
  });

  it("has the names of the person's things, in the section that shows them", () => {
    const index = settingsIndex(EVERYTHING);
    const things = index.filter((entry) => entry.kind === "thing").map((entry) => [entry.tab, entry.title, entry.target]);
    expect(things).toEqual([
      ["accounts", "Work", thingTarget("account", "acc-1")],
      ["profiles", "coder", thingTarget("profile", "coder")],
      ["skills", "planning", thingTarget("skill", "planning")],
      ["skills", "/review", thingTarget("command", "review")],
      ["agents", "code-reviewer", thingTarget("agent", "code-reviewer")],
    ]);
    // Not known yet: nothing of them.
    expect(settingsIndex({ ...EVERYTHING, things: { skills: null, agents: null } }).some((entry) => entry.kind === "thing")).toBe(false);
  });

  it("has the tool servers' names, and the computers and devices of Connect, each marked where it is drawn", () => {
    const index = settingsIndex({
      ...EVERYTHING,
      things: {
        tools: [{ name: "github", detail: "npx -y @modelcontextprotocol/server-github" }],
        computers: [{ id: "m-server", name: "Server", detail: "On · Octet 0.3.0" }],
        devices: [{ id: "d-phone", name: "Pixel", detail: "A phone that only looks" }],
      },
    });
    expect(index.filter((entry) => entry.kind === "thing").map((entry) => [entry.tab, entry.title, entry.target])).toEqual([
      ["tools", "github", thingTarget("tool", "github")],
      ["connect", "Server", thingTarget("computer", "m-server")],
      ["connect", "Pixel", thingTarget("device", "d-phone")],
    ]);
    expect(resultsInOrder(searchSettings("pixel", index)).map((entry) => entry.key)).toEqual(["device:d-phone"]);
  });

  it("finds New skill, New command and New agent only with an engine that can change them", () => {
    const keys = (can: (capability: string) => boolean) =>
      settingsIndex({ ...EVERYTHING, shown: (text) => textShown(text, can, true) }).map((entry) => entry.key);
    const news = ["skills:newSkill", "skills:newCommand", "agents:newAgent"];
    expect(keys(() => true)).toEqual(expect.arrayContaining(news));
    expect(keys((capability) => capability !== LIBRARY_EDIT).filter((key) => news.includes(key))).toEqual([]);
    expect(found("new agent").map((entry) => entry.key)).toEqual(["agents:newAgent"]);
    // "Commands" is the sub-heading's name now.
    expect(SKILLS.ownCommands.title).toBe("Commands");
  });

  it("finds Computer Use rows only with an engine that supports computer_use", () => {
    const keys = (can: (capability: string) => boolean) =>
      settingsIndex({ ...EVERYTHING, shown: (text) => textShown(text, can, true) }).map((entry) => entry.key);
    const computerKeys = [
      "computer:enabled",
      "computer:mode",
      "computer:remote",
      "computer:excludedApps",
      "computer:readiness",
      "computer:sandbox",
    ];
    expect(keys(() => true)).toEqual(expect.arrayContaining(computerKeys));
    expect(keys((capability) => capability !== COMPUTER_CAP).filter((key) => computerKeys.includes(key))).toEqual([]);
    expect(found("computer use").map((entry) => entry.tab)).toContain("computer");
    expect(found("blocklist").map((entry) => entry.key)).toEqual(["computer:excludedApps"]);
    expect(found("virtual desktop").map((entry) => entry.key)).toContain("computer:mode");
  });

  it("leaves out a section that is not offered here, and a row that is not drawn", () => {
    // (A phone: no Updates; an engine without dictation: no Voice.)
    const index = settingsIndex({ ...EVERYTHING, offered: (tab) => tab !== "voice" && tab !== "updates" });
    expect(index.some((entry) => entry.tab === "voice" || entry.tab === "updates")).toBe(false);
    // Rows by an engine that lacks what they need, as the page decides it.
    const can = (capability: string) => capability !== "guard";
    const shown = settingsIndex({ ...EVERYTHING, shown: (text) => textShown(text, can, true) });
    expect(shown.some((entry) => entry.key === "general:guard")).toBe(false);
    expect(shown.some((entry) => entry.key === "general:notifications")).toBe(true);
    // A phone's own rows only on a phone, the computer's only at the computer.
    expect(textShown(GENERAL.stayConnected, can, true)).toBe(false);
    expect(textShown(GENERAL.stayConnected, can, false)).toBe(true);
    expect(textShown(VOICE.microphone, can, false)).toBe(false);
  });

  it("says on a phone what the phone says, of the computer that stands in", () => {
    const say = (words: string) => words.replace(/\bthis computer\b/gi, "Server");
    const index = settingsIndex({ ...EVERYTHING, atComputer: false, say });
    expect(index.find((entry) => entry.key === "general:awake")).toMatchObject({
      title: "Keep Server awake",
      about: "Server does not go to sleep while threads are working.",
    });
    expect(textOf(GENERAL.awake, true, same).title).toBe("Keep the computer awake");
  });
});

/** The search's words for a query, flat. */
const found = (query: string, index = settingsIndex(EVERYTHING)) => resultsInOrder(searchSettings(query, index));

describe("typing in the search of Settings", () => {
  it("finds what has every typed word somewhere in its title, its sentence or its further words", () => {
    expect(found("notif").map((entry) => entry.key)).toContain("general:notifications");
    // In any case, in any order, partly typed.
    expect(found("NOTIF tell").map((entry) => entry.key)).toEqual(["general:notifications"]);
    expect(found("tell notif").map((entry) => entry.key)).toEqual(["general:notifications"]);
    // One word that is nowhere: nothing.
    expect(found("notif zebra")).toEqual([]);
    // By the words it is found by, though they are not shown.
    expect(found("uninstall").map((entry) => entry.key)).toEqual(["updates:remove"]);
    expect(found("chime").map((entry) => entry.key)).toEqual(["general:finish_sound"]);
    expect(found("keybinds").map((entry) => entry.key)).toContain("shortcuts:keyboard");
    expect(found("Ctrl+Tab").map((entry) => entry.key)).toContain("shortcuts:keyboard");
    expect(found("jump").map((entry) => entry.key)).toContain("shortcuts:keyboard");
    expect(found("send and go").map((entry) => entry.key)).toContain("shortcuts:keyboard");
    // By its sentence alone.
    expect(found("half an hour").map((entry) => entry.key)).toEqual(["general:stayOn"]);
    // Nothing typed: nothing listed (the sections show instead).
    expect(searchSettings("   ", settingsIndex(EVERYTHING))).toEqual([]);
    expect(NOTHING_FOUND).toBe("No settings found");
  });

  it("finds the person's things by name and by what they say", () => {
    expect(found("coder").map((entry) => entry.key)).toEqual(["profile:coder"]);
    expect(found("sam@").map((entry) => entry.key)).toEqual(["account:acc-1"]);
    expect(found("review").map((entry) => entry.key)).toEqual(["command:review", "agent:code-reviewer"]);
  });

  it("marks the typed words in what a result shows", () => {
    const [hit] = found("notif");
    expect(markedParts(hit!.title, "notif")).toEqual([
      { text: "Notif", marked: true },
      { text: "ications", marked: false },
    ]);
    const about = found("account runs").find((entry) => entry.key === "general:failover")!;
    expect(markedParts(about.about, "account runs").filter((part) => part.marked).map((part) => part.text)).toEqual([
      "account",
      "runs",
      "account",
    ]);
  });
});

describe("the order of the results", () => {
  it("is by section, in the order of the sections", () => {
    const groups = searchSettings("account", settingsIndex(EVERYTHING));
    const order = SECTIONS.map((section) => section.id);
    const tabs = groups.map((group) => group.tab);
    expect(tabs).toEqual([...tabs].sort((a, b) => order.indexOf(a) - order.indexOf(b)));
    expect(tabs[0]).toBe("general");
    expect(groups.map((group) => group.label)).toEqual(tabs.map((tab) => SECTIONS.find((section) => section.id === tab)!.label));
  });

  it("puts first in a section what the title answers best, else keeps the page's order", () => {
    // "Keep…" starts two titles of General; others have it only in the sentence.
    const general = searchSettings("keep", settingsIndex(EVERYTHING)).find((group) => group.tab === "general")!;
    const keys = general.hits.map((entry) => entry.key);
    expect(keys.slice(0, 2)).toEqual(["general:awake", "general:stayOn"]);
    expect(keys.indexOf("general:keepsMemory")).toBeGreaterThan(1);
    // The section's own name comes first when it is what was typed.
    const updates = searchSettings("remove octet", settingsIndex(EVERYTHING)).find((group) => group.tab === "updates")!;
    expect(updates.hits.map((entry) => entry.key)).toEqual(["updates:removeOctet", "updates:remove"]);
    expect(UPDATES.removeOctet.title).toBe("Remove Octet");
  });

  it("goes through the results one after another, section by section, for the arrow keys", () => {
    const groups = searchSettings("on", settingsIndex(EVERYTHING));
    const flat: SettingsEntry[] = resultsInOrder(groups);
    expect(flat).toEqual(groups.flatMap((group) => group.hits));
    expect(flat.every((entry) => entryMatches(entry, ["on"]))).toBe(true);
  });
});

describe("the key of the search of Settings", () => {
  const key = (extra: Partial<KeyboardEvent> = {}) =>
    ({ key: "f", code: "KeyF", ctrlKey: true, metaKey: false, shiftKey: false, altKey: false, ...extra }) as KeyboardEvent;

  it("is Ctrl+F (⌘F) while Settings is open, and only then", () => {
    expect(isSettingsFind(key(), "settings")).toBe(true);
    expect(isSettingsFind(key({ ctrlKey: false, metaKey: true }), "settings")).toBe(true);
    // Another layout's letter on the same key.
    expect(isSettingsFind(key({ key: "a" }), "settings")).toBe(true);
    expect(isSettingsFind(key(), "chat")).toBe(false);
    // Ctrl+Shift+F is the thread list's search.
    expect(isSettingsFind(key({ shiftKey: true }), "settings")).toBe(false);
    expect(isSettingsFind(key({ ctrlKey: false }), "settings")).toBe(false);
  });
});

describe("the sections draw their rows from the tables", () => {
  // A title written into a section by hand would be on the page and never found: there is none.
  const sources = import.meta.glob<string>(
    [
      "../components/SettingsView.tsx",
      "../components/VoiceSettings.tsx",
      "../components/ConnectSettings.tsx",
      "../components/ToolServers.tsx",
      "../components/UsagePage.tsx",
      "../components/ComputerSettings.tsx",
    ],
    { query: "?raw", import: "default", eager: true },
  );

  it("has no setting title, section title or sub-heading in words of its own", () => {
    expect(Object.keys(sources)).toHaveLength(6);
    for (const [file, text] of Object.entries(sources)) {
      const own = [
        ...text.matchAll(/className="setting-title"[^>]*>\s*[A-Za-z][^<{]*/g),
        ...text.matchAll(/<h[23](?: className="[^"]*")?>\s*[A-Za-z][^<{]*/g),
        ...text.matchAll(/<Row\s+title=/g),
      ].map((match) => `${file}: ${match[0].trim()}`);
      expect(own).toEqual([]);
    }
  });
});
