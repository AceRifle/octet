import { describe, expect, it } from "vitest";

import {
  appCommand,
  complete,
  completeAt,
  enterCompletes,
  KIND_WORD,
  matching,
  menuEntries,
  menuEntriesFor,
  menuMatch,
  menuQuery,
  step,
  type MenuEntry,
} from "./commands";
import type { CommandInfo } from "./types";

const listed: CommandInfo[] = [
  { name: "brainstorm", description: "Turn a rough idea into a spec", kind: "skill" },
  { name: "plan", description: "Write a plan", kind: "skill" },
  { name: "debug", description: "Find the real cause", kind: "skill" },
  { name: "create-skill", description: "Write your own skill", kind: "skill" },
  { name: "standup", description: "What changed since yesterday", kind: "command" },
];

const names = (entries: MenuEntry[]) => entries.map((entry) => entry.name);

describe("what the menu offers", () => {
  it("lists what the engine gave, then Octet's own commands that apply", () => {
    const entries = menuEntries(listed, { compact: true, remember: true, fork: true });
    expect(names(entries)).toEqual(["brainstorm", "plan", "debug", "create-skill", "standup", "compact", "fork", "remember"]);
    expect(entries.map((entry) => entry.kind)).toEqual(["skill", "skill", "skill", "skill", "command", "octet", "octet", "octet"]);
    expect(entries.find((entry) => entry.name === "fork")?.description).toBe(
      "Branch a new thread from this point in the conversation",
    );
  });

  it("leaves out Octet's own commands when they do not apply", () => {
    expect(names(menuEntries(listed, { compact: false, remember: true }))).not.toContain("compact");
    expect(names(menuEntries(listed, { compact: false, remember: false }))).toEqual(listed.map((entry) => entry.name));
    expect(menuEntries([], { compact: false, remember: false })).toEqual([]);
  });

  it("lets Octet's own command stand in for an engine entry of the same name", () => {
    const entries = menuEntries([{ name: "Compact", description: "mine", kind: "command" }, ...listed], {
      compact: true,
      remember: false,
    });
    expect(entries.filter((entry) => entry.name.toLowerCase() === "compact")).toEqual([
      expect.objectContaining({ name: "compact", kind: "octet" }),
    ]);
    // When Octet's does not apply, the engine's entry is offered as usual.
    expect(names(menuEntries([{ name: "compact", description: "mine", kind: "command" }], { compact: false, remember: false }))).toEqual(["compact"]);
  });

  it("marks a command that comes with Octet as Octet's, and the user's own as theirs", () => {
    const entries = menuEntries(
      [
        { name: "init", description: "", kind: "command", source: "built-in" },
        { name: "standup", description: "", kind: "command", source: "user" },
        { name: "tidy", description: "", kind: "command", source: "project" },
        { name: "old", description: "", kind: "command" },
        { name: "plan", description: "", kind: "skill", source: "built-in" },
      ],
      { compact: false, remember: false },
    );
    expect(entries.map((entry) => entry.kind)).toEqual(["octet", "command", "command", "command", "skill"]);
    expect(entries.map((entry) => KIND_WORD[entry.kind])).toEqual(["Octet", "your command", "your command", "your command", "skill"]);
  });

  it("reads a kind it does not know as a command, and skips entries without a name", () => {
    const entries = menuEntries(
      [
        { name: "odd", description: "", kind: "something-new" },
        { name: "", description: "nameless", kind: "skill" },
      ],
      { compact: false, remember: false },
    );
    expect(entries).toEqual([{ name: "odd", description: "", kind: "command" }]);
  });
});

describe("when the menu is open", () => {
  it("is open for a slash and a name still being typed, at the start or inline", () => {
    expect(menuQuery("/", 1)).toBe("");
    expect(menuQuery("/de", 3)).toBe("de");
    expect(menuQuery("/debug", 2)).toBe("debug");
    expect(menuQuery(" /debug", 7)).toBe("debug");
    expect(menuQuery("see /debug", 10)).toBe("debug");
  });

  it("reports exact token bounds and whether the slash sits at the start", () => {
    expect(menuMatch("/", 1)).toEqual({ query: "", start: 0, end: 1, atStart: true });
    expect(menuMatch("  /pl", 5)).toEqual({ query: "pl", start: 2, end: 5, atStart: true });
    expect(menuMatch("\n/pl", 4)).toEqual({ query: "pl", start: 1, end: 4, atStart: true });
    expect(menuMatch("Do this using /pl", 17)).toEqual({ query: "pl", start: 14, end: 17, atStart: false });
    expect(menuMatch("line1\n/de", 9)).toEqual({ query: "de", start: 6, end: 9, atStart: false });
    expect(menuMatch("Use /pl for this", 6)).toEqual({ query: "pl", start: 4, end: 7, atStart: false });
  });

  it("is closed for ordinary text, paths, URLs, and after whitespace", () => {
    expect(menuQuery("", 0)).toBeNull();
    expect(menuQuery("hello", 5)).toBeNull();
    expect(menuQuery("/debug ", 7)).toBeNull();
    expect(menuQuery("/debug the login", 16)).toBeNull();
    expect(menuQuery("/debug\n", 7)).toBeNull();
    expect(menuMatch("/etc/hosts", 10)).toBeNull();
    expect(menuMatch("/file.md", 8)).toBeNull();
    expect(menuMatch("src/debug", 9)).toBeNull();
    expect(menuMatch("https://x.com/debug", 19)).toBeNull();
  });

  it("is closed while the caret is in front of the slash or outside the text", () => {
    expect(menuQuery("/debug", 0)).toBeNull();
    expect(menuQuery("/debug", 99)).toBeNull();
    expect(menuMatch("see /debug", 4)).toBeNull();
  });

  it("offers commands and skills at the start, and only skills inline", () => {
    const entries = menuEntries(listed, { compact: true, remember: true });
    expect(names(menuEntriesFor(entries, true))).toEqual([
      "brainstorm",
      "plan",
      "debug",
      "create-skill",
      "standup",
      "compact",
      "remember",
    ]);
    expect(names(menuEntriesFor(entries, false))).toEqual(["brainstorm", "plan", "debug", "create-skill"]);
  });
});

describe("matching what was typed", () => {
  const entries = menuEntries(listed, { compact: true, remember: true });

  it("offers everything for a bare slash, in the order given", () => {
    expect(names(matching(entries, ""))).toEqual(names(entries));
  });

  it("puts names that start with it before names that contain it", () => {
    // "create-skill" starts with "c"; "compact" starts with "c"; the rest only contain it or do not.
    expect(names(matching(entries, "c"))).toEqual(["create-skill", "compact"]);
    expect(names(matching(entries, "s"))).toEqual(["standup", "brainstorm", "create-skill"]);
    expect(names(matching(entries, "an"))).toEqual(["plan", "standup"]);
  });

  it("keeps the given order inside each group", () => {
    expect(names(matching(entries, "b"))).toEqual(["brainstorm", "debug", "remember"]);
  });

  it("does not mind capitals", () => {
    expect(names(matching(entries, "DEB"))).toEqual(["debug"]);
    expect(names(matching([{ name: "Deploy", description: "", kind: "command" }], "dep"))).toEqual(["Deploy"]);
  });

  it("offers nothing when nothing matches", () => {
    expect(matching(entries, "zzz")).toEqual([]);
    expect(matching([], "")).toEqual([]);
  });
});

describe("choosing an entry", () => {
  it("writes the name with a space and puts the caret after it", () => {
    expect(complete("debug")).toEqual({ text: "/debug ", caret: 7 });
    expect(complete("create-skill")).toEqual({ text: "/create-skill ", caret: 14 });
  });

  it("replaces an inline token in place without losing surrounding text or doubling spaces", () => {
    const endOfLine = completeAt("Do this using /pl", { start: 14, end: 17 }, "plan");
    expect(endOfLine).toEqual({ text: "Do this using /plan ", caret: 20 });
    expect(menuMatch(endOfLine.text, endOfLine.caret)).toBeNull();

    const midSentence = completeAt("Use /pl for this", { start: 4, end: 7 }, "plan");
    expect(midSentence).toEqual({ text: "Use /plan for this", caret: 10 });
    expect(menuMatch(midSentence.text, midSentence.caret)).toBeNull();

    const beforeNewline = completeAt("Use /pl\nAnd then /de", { start: 4, end: 7 }, "plan");
    expect(beforeNewline).toEqual({ text: "Use /plan \nAnd then /de", caret: 10 });
    expect(menuMatch(beforeNewline.text, beforeNewline.caret)).toBeNull();
  });

  it("closes the menu, since the name is finished", () => {
    const done = complete("plan");
    expect(menuQuery(done.text, done.caret)).toBeNull();
  });

  it("moves up and down, going round at the ends", () => {
    expect(step(0, 1, 3)).toBe(1);
    expect(step(2, 1, 3)).toBe(0);
    expect(step(0, -1, 3)).toBe(2);
    expect(step(0, 1, 0)).toBe(0);
  });
});

describe("what Enter does while the menu is open", () => {
  const entries = menuEntries(
    [
      { name: "review", description: "", kind: "skill" },
      { name: "review-all", description: "", kind: "command" },
      { name: "plan", description: "", kind: "skill" },
    ],
    { compact: true, remember: true },
  );
  const open = (query: string) => matching(entries, query);

  it("sends a name typed in full, even when another entry is highlighted by default", () => {
    expect(enterCompletes(open("review"), "review", 0, false)).toBe(false);
    expect(enterCompletes(open("compact"), "compact", 0, false)).toBe(false);
    // "plan" is typed in full; a longer name happens to be listed first and highlighted.
    const listed = menuEntries(
      [
        { name: "plan-big", description: "", kind: "command" },
        { name: "plan", description: "", kind: "skill" },
      ],
      { compact: false, remember: false },
    );
    expect(matching(listed, "plan")[0]!.name).toBe("plan-big");
    expect(enterCompletes(matching(listed, "plan"), "plan", 0, false)).toBe(false);
  });

  it("does not mind capitals in a name typed in full", () => {
    expect(enterCompletes(open("Review"), "Review", 0, false)).toBe(false);
  });

  it("completes when only part of a name is typed", () => {
    expect(enterCompletes(open("rev"), "rev", 0, false)).toBe(true);
    expect(enterCompletes(open(""), "", 0, false)).toBe(true);
    expect(enterCompletes(open("rev"), "rev", 1, true)).toBe(true);
  });

  it("completes the entry the user moved to, even after a name typed in full", () => {
    expect(open("review").map((entry) => entry.name)).toEqual(["review", "review-all"]);
    expect(enterCompletes(open("review"), "review", 1, true)).toBe(true);
  });

  it("sends when the user moved back onto the name they typed in full", () => {
    expect(enterCompletes(open("review"), "review", 0, true)).toBe(false);
  });
});

describe("Octet's own commands", () => {
  it("knows /compact", () => {
    expect(appCommand("/compact")).toEqual({ kind: "compact" });
    expect(appCommand("  /compact  ")).toEqual({ kind: "compact" });
    expect(appCommand("/Compact now")).toEqual({ kind: "compact" });
  });

  it("knows /fork when given alone", () => {
    expect(appCommand("/fork")).toEqual({ kind: "fork" });
    expect(appCommand("  /FORK  ")).toEqual({ kind: "fork" });
    expect(appCommand("/fork extra")).toBeNull();
  });

  it("knows /remember and what to remember", () => {
    expect(appCommand("/remember we use pnpm")).toEqual({ kind: "remember", text: "we use pnpm" });
    expect(appCommand("/remember  two\nlines ")).toEqual({ kind: "remember", text: "two\nlines" });
    expect(appCommand("/remember")).toEqual({ kind: "remember", text: "" });
  });

  it("leaves everything else for the AI", () => {
    expect(appCommand("/debug the login")).toBeNull();
    expect(appCommand("/compactly")).toBeNull();
    expect(appCommand("please /compact")).toBeNull();
    expect(appCommand("/src/compact is a folder")).toBeNull();
    expect(appCommand("compact")).toBeNull();
    expect(appCommand("")).toBeNull();
  });
});
