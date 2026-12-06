import { createElement } from "react";
import { renderToString } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { MarkedText, SlashCard, TextLayer } from "../components/SlashMark";
import {
  boxAt,
  caretIn,
  markedParts,
  SENT,
  sameName,
  slashMarks,
  spoken,
  typable,
  type SlashMark,
  type SlashPlace,
} from "./slashmark";
import type { CommandInfo } from "./types";

const listed: CommandInfo[] = [
  { name: "standup", description: "What changed since yesterday", kind: "command", source: "user" },
  { name: "init", description: "Write the project's AGENTS.md", kind: "command", source: "built-in" },
  { name: "debug", description: "Find the real cause of a failure", kind: "skill", source: "built-in" },
  { name: "plan", description: "Write a plan, then wait", kind: "skill" },
  { name: "plan-big", description: "A plan for a large change", kind: "skill" },
  { name: "code_review", description: "Review the changes", kind: "skill", source: "project" },
];

/** The message box of an idle thread in a project, where Enter sends. */
const BOX: SlashPlace = { thread: true, busy: false, clears: true, project: true, steers: false };

const named = (text: string, place: SlashPlace = BOX, list: readonly CommandInfo[] | null = listed) =>
  slashMarks(text, list ?? undefined, place).map((mark) => [text.slice(mark.start, mark.end), mark.entry.kind]);

describe("the engine's rule: a listed name at the start (octet-routing skills.rs `slash`)", () => {
  it("knows a skill at the start, alone or with what follows", () => {
    expect(named("/debug")).toEqual([["/debug", "skill"]]);
    expect(named("/debug the login is broken")).toEqual([["/debug", "skill"]]);
    expect(named("/plan\n  several\nlines ")).toEqual([["/plan", "skill"]]);
    expect(named("/debug\tnow")).toEqual([["/debug", "skill"]]);
  });

  it("knows the user's commands and those that come with Octet, by the menu's kinds", () => {
    expect(named("/standup")).toEqual([["/standup", "command"]]);
    expect(named("/init please")).toEqual([["/init", "octet"]]);
  });

  it("takes the name whatever its capitals and with _ for - (the engine's `same`)", () => {
    expect(named("/DEBUG it")).toEqual([["/DEBUG", "skill"]]);
    expect(named("/code-review")).toEqual([["/code-review", "skill"]]);
    expect(named("/Code_Review now")).toEqual([["/Code_Review", "skill"]]);
  });

  it("allows spaces and new lines before the slash: the text is trimmed before it is sent", () => {
    const marks = slashMarks("  \n/debug x", listed, BOX);
    expect(marks.map((mark) => [mark.start, mark.end])).toEqual([[3, 9]]);
  });

  it("leaves an unknown name plain", () => {
    expect(named("/nothing here")).toEqual([]);
    expect(named("/debugger")).toEqual([]);
  });

  it("takes the whole name, never a listed name it begins with or a longer one", () => {
    expect(named("/plan-big now")).toEqual([["/plan-big", "skill"]]);
    expect(named("/pla now")).toEqual([]);
    expect(named("/plan-bigger")).toEqual([]);
  });

  it("leaves a path or a web address plain", () => {
    expect(named("/etc/hosts is wrong")).toEqual([]);
    expect(named("/debug/more")).toEqual([]);
    expect(named("see https://example.com/debug")).toEqual([]);
    expect(named("look in src/debug")).toEqual([]);
    expect(named("/debug.md")).toEqual([]);
  });

  it("marks skills inline, across lines, repeated, and with trailing punctuation", () => {
    const multi = "Do this using /plan\nAnd this using /debug";
    const marks = slashMarks(multi, listed, BOX);
    expect(marks.map((mark) => [mark.start, mark.end, multi.slice(mark.start, mark.end), mark.entry.kind])).toEqual([
      [14, 19, "/plan", "skill"],
      [35, 41, "/debug", "skill"],
    ]);

    const repeated = "First /plan then /plan";
    const repMarks = slashMarks(repeated, listed, BOX);
    expect(repMarks.map((mark) => [mark.start, mark.end, repeated.slice(mark.start, mark.end)])).toEqual([
      [6, 11, "/plan"],
      [17, 22, "/plan"],
    ]);

    expect(named("Use /plan, then /debug.")).toEqual([
      ["/plan", "skill"],
      ["/debug", "skill"],
    ]);
    expect(named("Use /debug. Next line")).toEqual([["/debug", "skill"]]);
  });

  it("marks commands only at the start, never inline, and combines a leading command with inline skills", () => {
    expect(named("please /standup")).toEqual([]);
    expect(named("please /init")).toEqual([]);
    expect(named("please /compact")).toEqual([]);
    expect(named("please /clear")).toEqual([]);
    expect(named("please /remember x")).toEqual([]);
    expect(named("/init and /debug")).toEqual([
      ["/init", "octet"],
      ["/debug", "skill"],
    ]);
    expect(named("/")).toEqual([]);
    expect(named("/ debug")).toEqual([]);
    expect(named("debug this")).toEqual([]);
    expect(named("")).toEqual([]);
  });

  it("knows nothing of the engine's names while its list is not loaded", () => {
    expect(named("/debug x", BOX, null)).toEqual([]);
    expect(named("/debug x", BOX, [])).toEqual([]);
  });

  it("leaves a name plain where the message would be steered in (not written out then)", () => {
    expect(named("/debug x", { ...BOX, busy: true, steers: true })).toEqual([]);
    // Queued while the AI works, it is written out.
    expect(named("/debug x", { ...BOX, busy: true })).toEqual([["/debug", "skill"]]);
  });
});

describe("Octet's own commands (Composer.tsx `submit`, `appCommand`)", () => {
  it("knows /compact in a thread at rest", () => {
    expect(named("/compact")).toEqual([["/compact", "octet"]]);
    expect(named("/Compact now")).toEqual([["/Compact", "octet"]]);
    expect(named("/compact", { ...BOX, busy: true })).toEqual([]);
    // In a new thread it goes to the engine like any other text.
    expect(named("/compact", { ...BOX, thread: false })).toEqual([]);
  });

  it("knows /clear alone, where the thread's engine can start a new conversation", () => {
    expect(named("/clear")).toEqual([["/clear", "octet"]]);
    expect(named("/clear", { ...BOX, clears: false })).toEqual([]);
    expect(named("/clear now")).toEqual([]);
    expect(named("/clear", { ...BOX, busy: true })).toEqual([]);
  });

  it("knows /remember in a project", () => {
    expect(named("/remember we use pnpm")).toEqual([["/remember", "octet"]]);
    expect(named("/remember we use pnpm", { ...BOX, project: false })).toEqual([]);
    // Octet's own act before a message is steered.
    expect(named("/remember x", { ...BOX, busy: true, steers: true })).toEqual([["/remember", "octet"]]);
  });

  it("does not take a name that only starts like one of them", () => {
    expect(named("/compactly")).toEqual([]);
    expect(named("/compact/x")).toEqual([]);
  });

  it("lets a listed command of the same name through where Octet's does not act", () => {
    const own = [{ name: "clear", description: "Mine", kind: "command" }];
    expect(named("/clear now", BOX, own)).toEqual([["/clear", "command"]]);
    expect(named("/compact", { ...BOX, thread: false }, [{ name: "compact", description: "", kind: "skill" }])).toEqual([
      ["/compact", "skill"],
    ]);
  });
});

describe("a message in the conversation", () => {
  it("is marked by the engine's rule only", () => {
    expect(named("/debug x", SENT)).toEqual([["/debug", "skill"]]);
    expect(named("/remember x", SENT)).toEqual([]);
    expect(named("/debug x", { ...SENT, steers: true })).toEqual([]);
  });
});

describe("the pieces", () => {
  it("agrees with the engine on names", () => {
    expect(sameName("Code_Review", "code-review")).toBe(true);
    expect(sameName(" plan ", "PLAN")).toBe(true);
    expect(sameName("plan", "plan-big")).toBe(false);
    expect(typable("code-review_2")).toBe(true);
    expect(typable("etc/hosts")).toBe(false);
    expect(typable("")).toBe(false);
  });

  it("cuts the text at the mark and keeps every character", () => {
    const text = "/debug the login";
    const marks = slashMarks(text, listed, BOX);
    const parts = markedParts(text, marks);
    expect(parts.map((part) => [part.text, part.mark !== null])).toEqual([
      ["/debug", true],
      [" the login", false],
    ]);
    expect(markedParts("plain", [])).toEqual([{ text: "plain", mark: null }]);
    expect(markedParts("", [])).toEqual([{ text: "", mark: null }]);
  });

  it("finds the pointer on the name's rectangles and not beside them", () => {
    // A name wrapped over two lines has two rectangles.
    const boxes = [
      { left: 100, top: 10, right: 160, bottom: 32 },
      { left: 0, top: 32, right: 30, bottom: 54 },
    ];
    expect(boxAt(boxes, 120, 20)).toBe(boxes[0]);
    expect(boxAt(boxes, 10, 40)).toBe(boxes[1]);
    expect(boxAt(boxes, 170, 20)).toBeNull();
    expect(boxAt(boxes, 60, 40)).toBeNull();
    expect(boxAt(boxes, 120, 60)).toBeNull();
  });

  it("tells a screen reader what the name is while the caret is in it", () => {
    const marks = slashMarks("  /debug x", listed, BOX);
    expect(caretIn(marks, 2)).toBeNull();
    expect(caretIn(marks, 3)?.entry.name).toBe("debug");
    expect(caretIn(marks, 8)?.entry.name).toBe("debug");
    expect(caretIn(marks, 9)).toBeNull();
    expect(spoken(marks[0]!.entry)).toBe("Skill: /debug: Find the real cause of a failure");
    expect(spoken({ name: "x", description: "", kind: "command" })).toBe("Your command: /x");
  });
});

/** What a rendered piece shows as text. */
const shown = (html: string) =>
  html
    .replace(/<[^>]*>/g, "")
    .replace(/&amp;/g, "&")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#x27;/g, "'");

describe("the layer behind the message box", () => {
  const sample = "  /debug the login\nis broken <b>&</b>\n\n";

  it("repeats the box's text exactly, keystroke by keystroke", () => {
    for (let typed = 0; typed <= sample.length; typed++) {
      const text = sample.slice(0, typed);
      const marks = slashMarks(text, listed, BOX);
      const html = renderToString(createElement(TextLayer, { text, marks }));
      // A zero-width space after the text keeps a final new line's line, as in the box.
      expect(shown(html)).toBe(`${text}​`);
      const hasSpan = html.includes('class="slash-mark"');
      expect(hasSpan).toBe(marks.length > 0);
      // The name is marked once it is typed in full, and not before.
      expect(hasSpan).toBe(typed >= "  /debug".length);
    }
  });

  it("drops the mark when the name changes into another word", () => {
    const marks = slashMarks("/debugx", listed, BOX);
    expect(marks).toEqual([]);
    expect(renderToString(createElement(TextLayer, { text: "/debugx", marks }))).not.toContain("slash-mark");
  });

  it("is hidden from screen readers (the box itself is read)", () => {
    const text = "/debug";
    expect(renderToString(createElement(TextLayer, { text, marks: slashMarks(text, listed, BOX) }))).toContain(
      'aria-hidden="true"',
    );
  });
});

describe("the card and the sent message", () => {
  const mark: SlashMark = slashMarks("/plan now", listed, BOX)[0]!;

  it("shows the name, its kind as the menu says it, and the description", () => {
    const html = renderToString(createElement(SlashCard, { mark, anchor: { left: 10, top: 100, right: 50, bottom: 120 } }));
    expect(html).toContain('role="tooltip"');
    expect(shown(html)).toBe("/planskillWrite a plan, then wait");
    expect(html).toContain("slash-card-about");
  });

  it("has no description line for an entry without one", () => {
    const bare: SlashMark = { ...mark, entry: { name: "x", description: " ", kind: "command" } };
    const html = renderToString(createElement(SlashCard, { mark: bare, anchor: { left: 0, top: 0, right: 0, bottom: 0 } }));
    expect(shown(html)).toBe("/xyour command");
    expect(html).not.toContain("slash-card-about");
  });

  it("marks the name of a sent message, reachable by the keyboard and read out", () => {
    const text = "/debug the login";
    const html = renderToString(createElement(MarkedText, { text, marks: slashMarks(text, listed, SENT) }));
    expect(shown(html)).toBe(text);
    expect(html).toMatch(/<span class="slash-mark" tabindex="0" aria-description="Skill: \/debug: Find the real cause of a failure">\/debug<\/span>/);
  });

  it("leaves a message without a recognised name as it was", () => {
    const text = "please /standup this";
    expect(renderToString(createElement(MarkedText, { text, marks: slashMarks(text, listed, SENT) }))).toBe(text);
  });

  it("renders multiple inline marks in TextLayer and MarkedText while preserving every character", () => {
    const text = "Do this using /plan\nAnd this using /debug.";
    const marks = slashMarks(text, listed, SENT);
    expect(marks).toHaveLength(2);

    const layerHtml = renderToString(createElement(TextLayer, { text, marks }));
    expect(shown(layerHtml)).toBe(`${text}​`);
    expect(layerHtml.match(/class="slash-mark"/g)).toHaveLength(2);

    const markedHtml = renderToString(createElement(MarkedText, { text, marks }));
    expect(shown(markedHtml)).toBe(text);
    expect(markedHtml.match(/class="slash-mark"/g)).toHaveLength(2);
  });
});
