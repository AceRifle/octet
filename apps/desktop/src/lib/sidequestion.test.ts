import { describe, expect, it } from "vitest";

import { formatSideQuote, parseBtwCommand, sideOnlyEvents } from "./sidequestion";
import { latestFirst } from "./threadlist";
import { recentList } from "./recentthreads";
import type { OctetEvent, ThreadSnapshot } from "./types";

function makeThread(overrides: Partial<ThreadSnapshot["meta"]> = {}): ThreadSnapshot {
  return {
    meta: {
      id: "t-1",
      title: "Main thread",
      project_dir: "/proj",
      target: { provider: "claude", model: "claude-sonnet-4" },
      account: null,
      permission: "ask",
      status: "idle",
      archived: false,
      parent: null,
      profile: null,
      agent: null,
      read_only: false,
      created_at: "2026-12-15T10:00:00Z",
      updated_at: "2026-12-15T10:00:00Z",
      ...overrides,
    },
    queue: [],
    usage: null,
  };
}

describe("parseBtwCommand", () => {
  it("parses /btw with a question", () => {
    expect(parseBtwCommand("/btw what does this regex match?")).toBe("what does this regex match?");
    expect(parseBtwCommand("  /BTW   explain line 42  ")).toBe("explain line 42");
    expect(parseBtwCommand("/btw\nmulti-line question")).toBe("multi-line question");
  });

  it("returns empty string for bare /btw to open side panel", () => {
    expect(parseBtwCommand("/btw")).toBe("");
    expect(parseBtwCommand("  /btw   ")).toBe("");
  });

  it("returns null for non-/btw messages or prefix collisions", () => {
    expect(parseBtwCommand("hello world")).toBeNull();
    expect(parseBtwCommand("/btwsomething")).toBeNull();
    expect(parseBtwCommand("please /btw this")).toBeNull();
  });
});

describe("formatSideQuote", () => {
  it("formats selected text as a clean blockquote with trailing blank line", () => {
    expect(formatSideQuote("first line\nsecond line")).toBe("> first line\n> second line\n\n");
    expect(formatSideQuote("   trimmed   ")).toBe("> trimmed\n\n");
    expect(formatSideQuote("   ")).toBe("");
  });
});

describe("sideOnlyEvents", () => {
  it("keeps only events after historySeq", () => {
    const events: OctetEvent[] = [
      { seq: 1, ts: "2026-12-15T10:00:00Z", kind: { type: "user_message", text: "main Q" } },
      { seq: 2, ts: "2026-12-15T10:00:01Z", kind: { type: "assistant_message", text: "main A" } },
      { seq: 3, ts: "2026-12-15T10:00:02Z", kind: { type: "user_message", text: "side Q" } },
      { seq: 4, ts: "2026-12-15T10:00:03Z", kind: { type: "assistant_message", text: "side A" } },
    ];
    expect(sideOnlyEvents(events, 2).map((e) => e.seq)).toEqual([3, 4]);
    expect(sideOnlyEvents(events, 0).map((e) => e.seq)).toEqual([1, 2, 3, 4]);
    expect(sideOnlyEvents(events, null).map((e) => e.seq)).toEqual([1, 2, 3, 4]);
  });
});

describe("side_of thread exclusion", () => {
  it("excludes side threads from latestFirst and recentList", () => {
    const main = makeThread({ id: "t-main", title: "Main" });
    const side = makeThread({
      id: "t-side",
      title: "Side question",
      side_of: "t-main",
      read_only: true,
      updated_at: "2026-12-15T11:00:00Z",
    });
    const threads = { "t-main": main, "t-side": side };

    expect(latestFirst(threads).map((row) => row.thread.meta.id)).toEqual(["t-main"]);
    expect(recentList(["t-side", "t-main"], threads, "t-main").map((t) => t.meta.id)).toEqual(["t-main"]);
  });
});
