import { describe, expect, it } from "vitest";

import {
  chartSeries,
  costText,
  dayLabel,
  dayStacks,
  exportFileName,
  fillDays,
  filterImportable,
  groupThreads,
  localDate,
  markedParts,
  markRanges,
  niceMax,
  OTHER,
  searchWords,
  seriesSlot,
  sumUsage,
} from "./library";
import type { ImportableChat, ThreadSnapshot, UsageDay, UsageHistory, UsageTotal } from "./types";

describe("marking what a search found", () => {
  it("splits the words typed, lower case and each once", () => {
    expect(searchWords("  Invoice  twice INVOICE ")).toEqual(["invoice", "twice"]);
    expect(searchWords("   ")).toEqual([]);
  });

  it("finds every occurrence whatever its case", () => {
    expect(markRanges("Round the total; ROUND again", ["round"])).toEqual([
      [0, 5],
      [17, 22],
    ]);
  });

  it("joins places that overlap or touch", () => {
    // "round" inside "rounding", and "ab" + "bc" over "abc".
    expect(markRanges("the rounding", ["round", "rounding"])).toEqual([[4, 12]]);
    expect(markRanges("xabcx", ["ab", "bc"])).toEqual([[1, 4]]);
    expect(markRanges("abab", ["ab"])).toEqual([[0, 4]]);
  });

  it("takes the words as they are, not as a pattern", () => {
    expect(markRanges("a.b a+b (x)", ["a.b", "(x)"])).toEqual([
      [0, 3],
      [8, 11],
    ]);
    expect(markRanges("anything", [".*"])).toEqual([]);
  });

  it("cuts a text into marked and plain parts that add up to the text", () => {
    const parts = markedParts("Why are invoices sent twice?", "TWICE invoice");
    expect(parts).toEqual([
      { text: "Why are ", marked: false },
      { text: "invoice", marked: true },
      { text: "s sent ", marked: false },
      { text: "twice", marked: true },
      { text: "?", marked: false },
    ]);
    expect(parts.map((part) => part.text).join("")).toBe("Why are invoices sent twice?");
  });

  it("leaves a text without the words in one piece", () => {
    expect(markedParts("nothing here", "zebra")).toEqual([{ text: "nothing here", marked: false }]);
    expect(markedParts("nothing here", "")).toEqual([{ text: "nothing here", marked: false }]);
    expect(markedParts("", "x")).toEqual([]);
  });
});

function thread(id: string, project: string, minutesOld: number, more: Partial<ThreadSnapshot["meta"]> = {}): ThreadSnapshot {
  const when = new Date(Date.UTC(2026, 0, 10, 12, 0) - minutesOld * 60_000).toISOString();
  return {
    meta: {
      id,
      title: id,
      project_dir: project,
      target: { provider: "claude", model: "opus" },
      account: null,
      permission: "ask",
      status: "idle",
      archived: false,
      parent: null,
      profile: null,
      agent: null,
      read_only: false,
      created_at: when,
      updated_at: when,
      ...more,
    },
    queue: [],
    usage: null,
  };
}

const byId = (list: ThreadSnapshot[]) => Object.fromEntries(list.map((entry) => [entry.meta.id, entry]));
const ids = (rows: { thread: ThreadSnapshot; depth: number }[]) => rows.map((row) => `${row.thread.meta.id}:${row.depth}`);

describe("the thread list", () => {
  it("groups top-level threads by project folder, newest first, excluding sub-agents", () => {
    const { pinned, groups } = groupThreads(
      byId([
        thread("a", "C:\\p\\shop", 50),
        thread("a-sub", "C:\\p\\shop", 1, { parent: "a" }),
        thread("b", "c:\\P\\Shop", 10),
        thread("c", "C:\\p\\api", 30),
      ]),
    );
    expect(pinned).toEqual([]);
    expect(groups.map((group) => group.project)).toEqual(["c:\\P\\Shop", "C:\\p\\api"]);
    expect(ids(groups[0]!.rows)).toEqual(["b:0", "a:0"]);
    expect(ids(groups[1]!.rows)).toEqual(["c:0"]);
  });

  it("computes project group ordering from top-level threads only, ignoring newer sub-agents", () => {
    const { groups } = groupThreads(
      byId([
        thread("old", "C:\\p\\shop", 500),
        thread("fresh-sub", "C:\\p\\shop", 1, { parent: "old" }),
        thread("mid", "C:\\p\\api", 100),
      ]),
    );
    expect(groups.map((group) => group.project)).toEqual(["C:\\p\\api", "C:\\p\\shop"]);
  });

  it("shows a pinned top-level thread once, in the pinned list, without its sub-agents", () => {
    const { pinned, groups } = groupThreads(
      byId([
        thread("a", "C:\\p\\shop", 50, { pinned: true }),
        thread("a-sub", "C:\\p\\shop", 40, { parent: "a" }),
        thread("b", "C:\\p\\shop", 10),
        thread("c", "C:\\p\\api", 5, { pinned: true }),
      ]),
    );
    expect(ids(pinned)).toEqual(["c:0", "a:0"]);
    // The project whose only thread is pinned has no group left.
    expect(groups.map((group) => group.project)).toEqual(["C:\\p\\shop"]);
    expect(ids(groups[0]!.rows)).toEqual(["b:0"]);
  });

  it("orders the projects by what is left in them, not by pinned threads", () => {
    const { groups } = groupThreads(
      byId([
        thread("old", "C:\\p\\shop", 500),
        thread("new-but-pinned", "C:\\p\\shop", 1, { pinned: true }),
        thread("mid", "C:\\p\\api", 100),
      ]),
    );
    expect(groups.map((group) => group.project)).toEqual(["C:\\p\\api", "C:\\p\\shop"]);
  });

  it("never lists or pins a sub-agent, and reads a missing mark as not pinned", () => {
    const { pinned, groups } = groupThreads(
      byId([thread("a", "C:\\p\\shop", 50), thread("a-sub", "C:\\p\\shop", 40, { parent: "a", pinned: true })]),
    );
    expect(pinned).toEqual([]);
    expect(ids(groups[0]!.rows)).toEqual(["a:0"]);
  });

  it("excludes an orphaned sub-agent whose parent is not listed", () => {
    const { pinned, groups } = groupThreads(byId([thread("orphan", "C:\\p\\shop", 5, { parent: "gone", pinned: true })]));
    expect(pinned).toEqual([]);
    expect(groups).toEqual([]);
  });
});

describe("the name of a saved conversation", () => {
  it("drops what a file name cannot hold", () => {
    expect(exportFileName('Why are "invoices" sent twice?')).toBe("Why are invoices sent twice.md");
    expect(exportFileName("src/cart: fix <total> | a*b")).toBe("src cart fix total a b.md");
    expect(exportFileName("  .hidden.  ")).toBe("hidden.md");
  });

  it("falls back to a plain name and cuts a long one", () => {
    expect(exportFileName("???")).toBe("conversation.md");
    expect(exportFileName("")).toBe("conversation.md");
    expect(exportFileName("x".repeat(200))).toBe(`${"x".repeat(80)}.md`);
  });
});

const row = (provider: string, model: string, input: number, output: number, more: Partial<UsageTotal> = {}): UsageTotal => ({
  provider,
  model,
  account: null,
  turns: 1,
  input_tokens: input,
  output_tokens: output,
  cost_usd: null,
  ...more,
});

describe("usage", () => {
  it("names days in this computer's time", () => {
    expect(localDate(new Date(2026, 2, 9, 23, 59))).toBe("2026-03-09");
    expect(dayLabel("2026-03-09")).toBe("Mar 9");
    expect(dayLabel("2026-12-31")).toBe("Dec 31");
    expect(dayLabel("soon")).toBe("soon");
  });

  it("fills in the days without usage, oldest first, ending today", () => {
    const days: UsageDay[] = [{ date: "2026-03-01", rows: [row("claude", "opus", 10, 1)] }];
    const filled = fillDays(days, 4, new Date(2026, 2, 2, 8));
    expect(filled.map((day) => day.date)).toEqual(["2026-02-27", "2026-02-28", "2026-03-01", "2026-03-02"]);
    expect(filled.map((day) => day.rows.length)).toEqual([0, 0, 1, 0]);
    expect(fillDays([], 7, new Date(2026, 0, 3)).map((day) => day.date)[0]).toBe("2025-12-28");
  });

  it("keeps the providers in a fixed order whatever was used most", () => {
    const history: UsageHistory = {
      days: [{ date: "2026-03-01", rows: [row("zeta", "z", 5, 5)] }],
      totals: [row("codex", "sol", 900, 9), row("alpha", "a", 5, 5), row("claude", "opus", 10, 1)],
    };
    const series = chartSeries(["claude", "codex", "cursor"], history);
    expect(series).toEqual(["claude", "codex", "cursor", "alpha", "zeta"]);
    expect(seriesSlot(series, "claude")).toBe(0);
    expect(seriesSlot(series, "zeta")).toBe(4);
    expect(seriesSlot(series, "unheard-of")).toBeNull();
    expect(seriesSlot([...series, "sixth"], "sixth")).toBeNull();
  });

  it("stacks a day by provider and folds the ones without a colour into other", () => {
    const series = ["a", "b", "c", "d", "e", "f", "g"];
    const days: UsageDay[] = [
      {
        date: "2026-03-01",
        rows: [row("b", "m1", 100, 10), row("a", "m", 20, 2), row("b", "m2", 50, 5), row("f", "m", 7, 0), row("g", "m", 3, 0)],
      },
      { date: "2026-03-02", rows: [] },
    ];
    expect(dayStacks(days, series)).toEqual([
      {
        date: "2026-03-01",
        parts: [
          { provider: "a", tokens: 22 },
          { provider: "b", tokens: 165 },
          { provider: OTHER, tokens: 10 },
        ],
        total: 197,
      },
      { date: "2026-03-02", parts: [], total: 0 },
    ]);
  });

  it("rounds the top of the axis up to a round number", () => {
    expect(niceMax(0)).toBe(1);
    expect(niceMax(1)).toBe(1);
    expect(niceMax(130)).toBe(200);
    expect(niceMax(200)).toBe(200);
    expect(niceMax(4_200)).toBe(5_000);
    expect(niceMax(51_000)).toBe(100_000);
    expect(niceMax(Number.NEGATIVE_INFINITY)).toBe(1);
  });

  it("shows a cost only when there is one", () => {
    expect(costText(null)).toBe("—");
    expect(costText(undefined)).toBe("—");
    expect(costText(0)).toBe("$0.00");
    expect(costText(0.004)).toBe("<$0.01");
    expect(costText(12.345)).toBe("$12.35");
  });

  it("adds everything up, with the cost known when any is", () => {
    expect(sumUsage([])).toEqual({ turns: 0, input_tokens: 0, output_tokens: 0, cost_usd: null });
    expect(sumUsage([row("a", "m", 10, 1), row("b", "m", 5, 2, { turns: 3 })])).toEqual({
      turns: 4,
      input_tokens: 15,
      output_tokens: 3,
      cost_usd: null,
    });
    expect(sumUsage([row("a", "m", 10, 1, { cost_usd: 0.5 }), row("b", "m", 5, 2), row("c", "m", 1, 1, { cost_usd: 0.25 })]).cost_usd).toBe(0.75);
  });
});

describe("the chats that can be brought in", () => {
  const chat = (id: string, source: string, title: string, project: string | null, hoursOld: number): ImportableChat => ({
    source,
    id,
    title,
    project_dir: project,
    updated_at: new Date(Date.UTC(2026, 0, 10) - hoursOld * 3_600_000).toISOString(),
    messages: 2,
  });
  const chats = [
    chat("1", "claude", "Speed up the search", "C:\\p\\shop", 30),
    chat("2", "codex", "Tests for invoices", "C:\\p\\Billing-API", 2),
    chat("3", "claude", "Explain the retries", "C:\\p\\billing-api", 10),
    chat("4", "codex", "A question", null, 50),
  ];
  const found = (source: string | null, text: string) => filterImportable(chats, source, text).map((entry) => entry.id);

  it("lists everything newest first", () => {
    expect(found(null, "")).toEqual(["2", "3", "1", "4"]);
  });

  it("narrows to one program", () => {
    expect(found("claude", "")).toEqual(["3", "1"]);
    expect(found("codex", "  ")).toEqual(["2", "4"]);
  });

  it("looks for every word in the title or the folder, whatever the case", () => {
    expect(found(null, "BILLING")).toEqual(["2", "3"]);
    expect(found(null, "billing tests")).toEqual(["2"]);
    expect(found("claude", "billing tests")).toEqual([]);
    expect(found(null, "question")).toEqual(["4"]);
  });

  it("leaves the list it was given as it was", () => {
    filterImportable(chats, null, "");
    expect(chats.map((entry) => entry.id)).toEqual(["1", "2", "3", "4"]);
  });
});
