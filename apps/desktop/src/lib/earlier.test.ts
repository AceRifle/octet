// The rules behind the earlier list of the page (stage 7 Q-b), without a
// screen: which steps the Changes pane offers and how it names them, what
// Enter does with "Enter steers", how a large paste goes as a file and comes
// back, putting a message aside, the command palette's matching and order,
// `/clear`, and the line a new conversation leaves in the transcript.

import { describe, expect, it } from "vitest";

import { asideStep, hasSomething } from "./aside";
import { appCommand, CLEAR_ABOUT, menuEntries } from "./commands";
import { entryScore, matchScore, moveIn, openedNow, OPENED_KEPT, paletteList, ranked, RECENT_SHOWN, SHOWN_AT_MOST, threadOrder } from "./palette";
import { bytesOf, PASTE_AS_FILE_BYTES, pastedFileName, pastedLine, pastesAsFile, sizeWords, undoInto } from "./paste";
import { enterDoes, keyFor, keysHint } from "./queue";
import { nothingInStep, stepChosen, stepLabel, stepsOffered, stepText } from "./steps";
import { applyEvents, CLEARED_DIVIDER, COMPACTED_DIVIDER, EMPTY } from "./transcript";
import { CLEARED_TEXT, COMPACTED_TEXT, type DiffStep, type DiffView, type OctetEvent } from "./types";

const NOW = Date.parse("2026-11-24T12:00:00Z");
const step = (seq: number, number: number, text: string, changed: boolean, hoursAgo = 2): DiffStep => ({
  seq,
  number,
  text,
  ts: new Date(NOW - hoursAgo * 3_600_000).toISOString(),
  changed,
});
const view = (extra: Partial<DiffView>): DiffView => ({
  files: [],
  patch: "",
  truncated: false,
  work_dir: "/work",
  branch: null,
  base: null,
  uncommitted: true,
  ...extra,
});

describe("the steps the Changes pane offers", () => {
  const steps = [step(0, 1, "Why are invoices sent twice?", false, 26), step(4, 2, "Fix it.\nKeep it small.", true, 25), step(11, 3, "Docs", true, 24)];

  it("offers nothing without the capability, and nothing before the answer", () => {
    expect(stepsOffered(view({ steps }), false)).toEqual({ kind: "none" });
    expect(stepsOffered(null, true)).toEqual({ kind: "none" });
  });

  it("offers every step, oldest first, when the engine lists them", () => {
    expect(stepsOffered(view({ steps }), true)).toEqual({ kind: "steps", steps });
  });

  it("says why there are none in the engine's sentence, and stays quiet without one", () => {
    expect(stepsOffered(view({ no_steps: "Octet did not record this thread's files." }), true)).toEqual({
      kind: "no_steps",
      text: "Octet did not record this thread's files.",
    });
    expect(stepsOffered(view({ no_steps: "  " }), true)).toEqual({ kind: "none" });
    expect(stepsOffered(view({}), true)).toEqual({ kind: "none" });
  });

  it("names a step by number, first line and time, and an empty one says so", () => {
    expect(stepLabel(steps[1]!, NOW)).toBe("Step 2 · Fix it. · 1d ago");
    expect(stepLabel(step(7, 4, "Look", false), NOW)).toBe("Step 4 · Look · 2h ago · nothing changed");
    expect(stepLabel(step(7, 5, "   \n", true), NOW)).toBe("Step 5 · 2h ago");
  });

  it("cuts a long first line to about fifty characters", () => {
    const long = "a".repeat(80);
    expect(stepText({ text: long })).toBe("a".repeat(49) + "…");
    expect(stepText({ text: "\n\n  Second line first  \nthird" })).toBe("Second line first");
    expect(Array.from(stepText({ text: "é".repeat(60) })).length).toBe(50);
  });

  it("keeps the step chosen only while it is one of the thread's", () => {
    expect(stepChosen(steps, 4)).toBe(steps[1]);
    expect(stepChosen(steps, 9)).toBeNull();
    expect(stepChosen(steps, null)).toBeNull();
    expect(nothingInStep(1)).toBe("Nothing changed in step 1.");
  });
});

describe("Enter and Ctrl+Enter, with and without \"Enter steers\"", () => {
  // busy, enterSteers, Ctrl → what it does
  const table: [boolean, boolean, boolean, "send" | "steer"][] = [
    [false, false, false, "send"],
    [false, false, true, "send"],
    [false, true, false, "send"],
    [false, true, true, "send"],
    [true, false, false, "send"],
    [true, false, true, "steer"],
    [true, true, false, "steer"],
    [true, true, true, "send"],
  ];
  it.each(table)("busy %s, Enter steers %s, Ctrl %s: %s", (busy, enterSteers, ctrl, does) => {
    expect(enterDoes(busy, enterSteers, ctrl)).toBe(does);
  });

  it("names the keys as the buttons say them", () => {
    expect(keyFor("steer", false)).toBe("Ctrl+Enter");
    expect(keyFor("send", false)).toBe("Enter");
    expect(keyFor("steer", true)).toBe("Enter");
    expect(keyFor("send", true)).toBe("Ctrl+Enter");
  });

  it("says under the box which key does what", () => {
    expect(keysHint(false, false)).toBe("Enter sends · Shift+Enter: new line · Ctrl+Shift+S: put the message aside");
    expect(keysHint(false, true)).toBe(keysHint(false, false));
    expect(keysHint(true, false)).toMatch(/^Enter queues · Ctrl\+Enter steers · /);
    expect(keysHint(true, true)).toMatch(/^Enter steers · Ctrl\+Enter queues · /);
  });
});

describe("a large paste", () => {
  it("goes as a file from 32 KiB, counted in bytes as saved", () => {
    expect(PASTE_AS_FILE_BYTES).toBe(32_768);
    expect(pastesAsFile("a".repeat(32_767))).toBe(false);
    expect(pastesAsFile("a".repeat(32_768))).toBe(true);
    // Three bytes each: fewer characters are enough.
    const wide = "€".repeat(Math.ceil(32_768 / 3));
    expect(bytesOf(wide)).toBeGreaterThanOrEqual(32_768);
    expect(pastesAsFile(wide)).toBe(true);
    expect(pastesAsFile("€".repeat(10_000))).toBe(false);
    expect(pastesAsFile("")).toBe(false);
  });

  it("is named and said in words", () => {
    expect(pastedFileName(3)).toBe("pasted-3.txt");
    expect(sizeWords(34 * 1024)).toBe("34 KB");
    expect(sizeWords(200)).toBe("1 KB");
    expect(sizeWords(1.25 * 1024 * 1024)).toBe("1.3 MB");
    expect(pastedLine("pasted-1.txt", 40_000)).toBe("The pasted text (39 KB) goes with the message as pasted-1.txt.");
  });

  it("comes back into the box where the cursor is on Undo", () => {
    expect(undoInto("Look at this: please", 14, "LOG")).toEqual({ text: "Look at this: LOGplease", caret: 17 });
    expect(undoInto("", 0, "LOG")).toEqual({ text: "LOG", caret: 3 });
    expect(undoInto("ab", 99, "X")).toEqual({ text: "abX", caret: 3 });
    expect(undoInto("ab", -4, "X")).toEqual({ text: "Xab", caret: 1 });
  });
});

describe("putting a message aside", () => {
  const file = { path: "/tmp/a.txt", name: "a.txt", kind: "file" as const };
  it("puts aside, brings back, asks before a swap, and does nothing with nothing", () => {
    expect(asideStep(true, false)).toBe("put");
    expect(asideStep(false, true)).toBe("bring");
    expect(asideStep(true, true)).toBe("ask");
    expect(asideStep(false, false)).toBe("nothing");
  });
  it("counts text that is not only spaces, and files", () => {
    expect(hasSomething("  \n ", [])).toBe(false);
    expect(hasSomething(" hi ", [])).toBe(true);
    expect(hasSomething("", [file])).toBe(true);
  });
});

describe("the command palette's matching and order", () => {
  it("matches letters in order, ignoring case and spaces", () => {
    expect(matchScore("inv", "Why are invoices sent twice?")).not.toBeNull();
    expect(matchScore("IST", "Why are invoices sent twice?")).not.toBeNull();
    expect(matchScore("w a i", "Why are invoices")).not.toBeNull();
    expect(matchScore("zz", "Why are invoices")).toBeNull();
    expect(matchScore("", "anything")).toBe(0);
  });

  it("likes a tight match, one that starts a word, and one that starts early", () => {
    const tight = matchScore("set", "Settings")!;
    const loose = matchScore("set", "Sent twice")!;
    expect(tight).toBeLessThan(loose);
    expect(matchScore("ar", "Why are")!).toBeLessThan(matchScore("ar", "Why bar")!);
    expect(matchScore("new", "New thread")!).toBeLessThan(matchScore("new", "A new thread")!);
  });

  it("counts the detail less than the title", () => {
    const entry = { title: "Fix the cart", detail: "shop · Server" };
    expect(entryScore(entry, "fix")).toBe(matchScore("fix", "Fix the cart"));
    expect(entryScore(entry, "server")).toBe(matchScore("server", "shop · Server")! + 100);
    expect(entryScore(entry, "qq")).toBeNull();
  });

  it("lists the best first, equal ones in the order given, at most fifty", () => {
    const entries = [{ title: "Archive this thread" }, { title: "Search the threads" }, { title: "Settings: General" }, { title: "Stop the AI" }];
    // (s-e…t in "Search the threads" matches too, less tightly.)
    expect(ranked(entries, "set").map((entry) => entry.title)).toEqual(["Settings: General", "Search the threads"]);
    expect(ranked(entries, "thr").map((entry) => entry.title)).toEqual(["Search the threads", "Archive this thread"]);
    expect(ranked(entries, "th").map((entry) => entry.title)).toEqual(["Stop the AI", "Search the threads", "Archive this thread"]);
    expect(ranked(entries, "")).toEqual(entries);
    const many = Array.from({ length: 80 }, (_, index) => ({ title: `Thread ${index}` }));
    expect(ranked(many, "thread")).toHaveLength(SHOWN_AT_MOST);
  });

  it("puts the threads opened here last first, then the latest active", () => {
    const threads = [
      { id: "a", updated: "2026-11-20T00:00:00Z" },
      { id: "b", updated: "2026-11-23T00:00:00Z" },
      { id: "c", updated: "2026-11-21T00:00:00Z" },
      { id: "d", updated: "2026-11-22T00:00:00Z" },
    ];
    expect(threadOrder(threads, ["c", "a"]).map((thread) => thread.id)).toEqual(["c", "a", "b", "d"]);
    expect(threadOrder(threads, []).map((thread) => thread.id)).toEqual(["b", "d", "c", "a"]);
  });

  it("remembers the threads opened, newest first, without doubles, fifty at most", () => {
    expect(openedNow(["a", "b", "c"], "b")).toEqual(["b", "a", "c"]);
    expect(openedNow([], "a")).toEqual(["a"]);
    const long = Array.from({ length: OPENED_KEPT }, (_, index) => `t${index}`);
    expect(openedNow(long, "new")).toHaveLength(OPENED_KEPT);
    expect(openedNow(long, "new")[0]).toBe("new");
  });

  it("shows the recent threads then every action with nothing typed, everything that matches after", () => {
    const threads = Array.from({ length: 12 }, (_, index) => ({ title: `Thread ${index}` }));
    const actions = [{ title: "New thread" }, { title: "Settings: General" }];
    const empty = paletteList(threads, actions, " ");
    expect(empty).toHaveLength(RECENT_SHOWN + actions.length);
    expect(empty.slice(RECENT_SHOWN)).toEqual(actions);
    expect(paletteList(threads, actions, "thread 11").map((entry) => entry.title)).toEqual(["Thread 11"]);
    expect(paletteList(threads, actions, "general").map((entry) => entry.title)).toEqual(["Settings: General"]);
  });

  it("moves round at the ends", () => {
    expect(moveIn(0, -1, 3)).toBe(2);
    expect(moveIn(2, 1, 3)).toBe(0);
    expect(moveIn(0, 1, 0)).toBe(0);
  });
});

describe("/clear", () => {
  it("is Octet's own only where the engine starts new conversations, and only alone", () => {
    expect(appCommand("/clear", true)).toEqual({ kind: "clear" });
    expect(appCommand("  /CLEAR  ", true)).toEqual({ kind: "clear" });
    expect(appCommand("/clear", false)).toBeNull();
    expect(appCommand("/clear")).toBeNull();
    expect(appCommand("/clear the cache", true)).toBeNull();
  });

  it("is in the menu when it applies, after /compact", () => {
    const names = (clear?: boolean) => menuEntries([], { compact: true, remember: false, ...(clear === undefined ? {} : { clear }) }).map((entry) => entry.name);
    expect(names(true)).toEqual(["compact", "clear"]);
    expect(names(false)).toEqual(["compact"]);
    expect(names()).toEqual(["compact"]);
    expect(menuEntries([], { compact: false, remember: false, clear: true })[0]).toEqual({ name: "clear", description: CLEAR_ABOUT, kind: "octet" });
  });
});

describe("a new conversation in the transcript", () => {
  const at = (seq: number, kind: OctetEvent["kind"]): OctetEvent => ({ seq, ts: "2026-11-24T10:00:00Z", kind });
  it("leaves a line where it started, and not the engine's sentence about it", () => {
    const after = applyEvents(EMPTY, [
      at(0, { type: "user_message", text: "Hello" }),
      at(1, { type: "assistant_message", text: "Hi" }),
      at(2, { type: "cleared" }),
      at(3, { type: "info", text: CLEARED_TEXT }),
      at(4, { type: "info", text: "Something else" }),
    ]);
    const kinds = after.items.map((item) => item.type);
    expect(kinds).toEqual(["user", "assistant", "cleared", "info"]);
    expect(CLEARED_DIVIDER).toBe("New conversation from here");
  });

  it("ends an answer that was still being written", () => {
    const after = applyEvents(EMPTY, [
      at(0, { type: "user_message", text: "Hello" }),
      at(1, { type: "assistant_delta", text: "Hal" }),
      at(2, { type: "cleared" }),
    ]);
    expect(after.items.map((item) => item.type)).toEqual(["user", "assistant", "cleared"]);
  });

  it("shows compacted as a divider with its summary and skips the duplicate fallback info", () => {
    const after = applyEvents(EMPTY, [
      at(0, { type: "user_message", text: "Hello" }),
      at(1, { type: "assistant_message", text: "Hi" }),
      at(2, { type: "compacted", summary: "  Goal: build feature X.  " }),
      at(3, { type: "info", text: COMPACTED_TEXT }),
      at(4, { type: "info", text: "Another notice" }),
    ]);
    expect(after.items.map((item) => item.type)).toEqual(["user", "assistant", "compacted", "info"]);
    expect(after.items[2]).toMatchObject({ type: "compacted", summary: "Goal: build feature X." });
    expect(COMPACTED_DIVIDER).toBe("Conversation compacted");

    // Vendor native compaction info immediately following `compacted` is also suppressed,
    // while standalone legacy info lines from older logs still display.
    const native = applyEvents(EMPTY, [
      at(0, { type: "compacted" }),
      at(1, { type: "info", text: "Claude Code summarised the earlier conversation to make room." }),
    ]);
    expect(native.items.map((item) => item.type)).toEqual(["compacted"]);
    const legacy = applyEvents(EMPTY, [
      at(0, { type: "info", text: "Claude Code summarised the earlier conversation to make room." }),
    ]);
    expect(legacy.items.map((item) => item.type)).toEqual(["info"]);
  });
});
