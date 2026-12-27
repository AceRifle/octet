import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { timeline, type Entry } from "../lib/timeline";
import type { Item } from "../lib/transcript";
import { Tool, WorkGroup, WorkingTimer } from "./Transcript";

type ToolItem = Extract<Item, { type: "tool" }>;
type WorkEntry = Extract<Entry, { kind: "work" }>;

function toolItem(partial: Partial<ToolItem> & { key: number; name: string; summary: string }): ToolItem {
  return {
    type: "tool",
    seq: partial.key,
    id: `call-${partial.key}`,
    result: { output: "ok", isError: false },
    ...partial,
  };
}

function workFrom(
  items: Item[],
  times: readonly { at: number; started: string; ended: string | null }[],
  busy = false,
): WorkEntry {
  const entries = timeline(items, times, { busy, pending: [] });
  const work = entries.find((entry): entry is WorkEntry => entry.kind === "work");
  if (!work) throw new Error("Expected timeline to produce a work entry");
  return work;
}

describe("WorkingTimer", () => {
  it("renders Working… when startedAt is null or invalid", () => {
    expect(renderToStaticMarkup(createElement(WorkingTimer, { startedAt: null }))).toBe("Working…");
    expect(renderToStaticMarkup(createElement(WorkingTimer, { startedAt: "not-a-date" }))).toBe("Working…");
  });

  it("renders elapsed duration when startedAt is valid", () => {
    const startedAt = new Date(Date.now() - 14_500).toISOString();
    const html = renderToStaticMarkup(createElement(WorkingTimer, { startedAt }));
    expect(html).toMatch(/^Working for 1[45]s$/);
  });

  it("supports a custom verb for compacting status", () => {
    expect(renderToStaticMarkup(createElement(WorkingTimer, { startedAt: null, verb: "Compacting" }))).toBe(
      "Compacting…",
    );
    const startedAt = new Date(Date.now() - 8_500).toISOString();
    expect(renderToStaticMarkup(createElement(WorkingTimer, { startedAt, verb: "Compacting" }))).toMatch(
      /^Compacting for [89]s$/,
    );
  });
});

describe("WorkGroup", () => {
  it("renders Worked for … on a finished single-burst turn and opens .work-card directly in one click", () => {
    const items: Item[] = [
      { type: "thinking", key: 1, seq: 1, text: "Inspecting the workspace" },
      toolItem({ key: 2, name: "Bash", summary: "npm test", command: "npm test" }),
      toolItem({ key: 3, name: "Bash", summary: "npm run typecheck", command: "npm run typecheck" }),
      toolItem({ key: 4, name: "Read", summary: "src/index.ts" }),
    ];
    const entry = workFrom(items, [{ at: 0, started: "2026-01-01T00:00:00.000Z", ended: "2026-01-01T00:02:14.000Z" }]);

    const html = renderToStaticMarkup(
      createElement(WorkGroup, {
        entry,
        open: true,
        onToggle: () => {},
        draw: (item) =>
          item.type === "tool"
            ? createElement(Tool, { item, live: false })
            : createElement("div", { className: "item item-detail", "data-key": item.key }, item.type),
      }),
    );

    expect(html).toContain('<span class="work-line-label">Worked for 2m 14s</span>');
    expect(html).toContain('title="Ran 2 commands, read a file · 2m 14s"');
    expect(html).not.toContain("spinner");
    expect(html).not.toContain("work-burst-head");
    expect(html.match(/class="work-card"/g)).toHaveLength(1);
    expect(html).toContain('data-key="1"');
    expect(html).toContain('data-key="2"');
    expect(html).toContain('data-key="3"');
    expect(html).toContain('data-key="4"');
  });

  it("folds opening/intermediate messages and bursts when closed (keeping errors visible), and shows collapsed burst rows when open until revealed", () => {
    const items: Item[] = [
      { type: "assistant", key: 1, seq: 1, text: "Let me check the files first." },
      toolItem({ key: 2, name: "Bash", summary: "ls", command: "ls" }),
      { type: "error", key: 3, seq: 3, kind: "other", message: "Command timed out" },
      { type: "assistant", key: 4, seq: 4, text: "Retrying with a smaller step." },
      toolItem({ key: 5, name: "Read", summary: "README.md" }),
    ];
    const entry = workFrom(items, [{ at: 0, started: "2026-01-01T00:00:00.000Z", ended: "2026-01-01T00:00:10.000Z" }]);

    const draw = (item: Item) =>
      createElement("div", { className: `drawn-${item.type}`, "data-key": item.key }, item.type);

    const closedHtml = renderToStaticMarkup(
      createElement(WorkGroup, { entry, open: false, onToggle: () => {}, draw }),
    );
    expect(closedHtml).toContain('<span class="work-line-label">Worked for 10s</span>');
    expect(closedHtml).not.toContain("work-card");
    expect(closedHtml).not.toContain("work-burst-head");
    expect(closedHtml).toContain('data-key="3"');
    expect(closedHtml).not.toContain('data-key="1"');
    expect(closedHtml).not.toContain('data-key="2"');
    expect(closedHtml).not.toContain('data-key="4"');
    expect(closedHtml).not.toContain('data-key="5"');

    const openHtml = renderToStaticMarkup(
      createElement(WorkGroup, { entry, open: true, onToggle: () => {}, draw }),
    );
    expect(openHtml).toContain('data-key="1"');
    expect(openHtml).toContain('data-key="3"');
    expect(openHtml).toContain('data-key="4"');
    expect(openHtml.match(/class="work-burst-head"/g)).toHaveLength(2);
    expect(openHtml).toContain("Ran a command");
    expect(openHtml).toContain("Read README.md");
    expect(openHtml).not.toContain("work-card");
    expect(openHtml).not.toContain('data-key="2"');
    expect(openHtml).not.toContain('data-key="5"');

    // revealKey expands only the matching burst's .work-card.
    const revealedHtml = renderToStaticMarkup(
      createElement(WorkGroup, { entry, open: true, onToggle: () => {}, draw, revealKey: 5 }),
    );
    expect(revealedHtml.match(/class="work-card"/g)).toHaveLength(1);
    expect(revealedHtml).not.toContain('data-key="2"');
    expect(revealedHtml).toContain('data-key="5"');
  });

  it("renders live WorkGroup with Working for / Working… and collapsed .work-burst-head with live summary", () => {
    const items: Item[] = [
      toolItem({ key: 1, name: "Bash", summary: "npm test", command: "npm test", result: null }),
    ];
    const startedAt = new Date(Date.now() - 8_000).toISOString();
    const timedEntry = workFrom(items, [{ at: 0, started: startedAt, ended: null }], true);

    const timedHtml = renderToStaticMarkup(
      createElement(WorkGroup, {
        entry: timedEntry,
        open: true,
        onToggle: () => {},
        liveThinking: "First thought\nChecking the failing assertion",
        draw: (item) => (item.type === "tool" ? createElement(Tool, { item, live: true }) : null),
      }),
    );

    expect(timedHtml).toContain('class="work-line-label live-shine">Working for ');
    expect(timedHtml).not.toContain("spinner");
    expect(timedHtml).toContain('class="work-burst-head"');
    expect(timedHtml).toContain('class="work-burst-label live-shine">Running a command</span>');
    expect(timedHtml).not.toContain("work-card");

    const expandedLiveHtml = renderToStaticMarkup(
      createElement(WorkGroup, {
        entry: timedEntry,
        open: true,
        onToggle: () => {},
        liveThinking: "First thought\nChecking the failing assertion",
        defaultBurstsOpen: true,
        draw: (item) => (item.type === "tool" ? createElement(Tool, { item, live: true }) : null),
      }),
    );
    expect(expandedLiveHtml.match(/class="work-card"/g)).toHaveLength(1);
    expect(expandedLiveHtml).toContain("item-live-thinking");
    expect(expandedLiveHtml).toContain('<span class="detail-name live-shine">Thinking</span>');
    expect(expandedLiveHtml).toContain('<span class="detail-summary">Checking the failing assertion</span>');

    const untimedEntry: WorkEntry = { ...timedEntry, startedAt: null };
    const untimedHtml = renderToStaticMarkup(
      createElement(WorkGroup, {
        entry: untimedEntry,
        open: true,
        onToggle: () => {},
        draw: (item) => (item.type === "tool" ? createElement(Tool, { item, live: true }) : null),
      }),
    );
    expect(untimedHtml).toContain('class="work-line-label live-shine">Working…</span>');
    expect(untimedHtml).not.toContain("spinner");
  });

  it("renders a quiet non-button static live row for trailing liveThinking when the last item is not a burst item", () => {
    const assistant: Item = { type: "assistant", key: 1, seq: 1, text: "Checking one more file." };
    const entry: WorkEntry = {
      kind: "work",
      key: 1,
      items: [{ item: assistant, index: 0 }],
      steps: 0,
      took: null,
      startedAt: new Date(Date.now() - 3_000).toISOString(),
      live: true,
      asks: false,
      failed: false,
    };

    const html = renderToStaticMarkup(
      createElement(WorkGroup, {
        entry,
        open: true,
        onToggle: () => {},
        liveThinking: "Planning the edit",
        draw: (item) => createElement("div", { className: "drawn-assistant", "data-key": item.key }),
      }),
    );

    expect(html).toContain(
      '<div class="work-body"><div class="drawn-assistant" data-key="1"></div><div class="work-burst"><div class="work-burst-head work-burst-static" data-thinking="true"><span class="work-burst-label live-shine">Thinking</span><span class="detail-summary">Planning the edit</span></div></div></div>',
    );
    expect(html).not.toContain("<button type=\"button\" class=\"work-burst-head\"");
  });
});

describe("Tool", () => {
  it("renders toolSummary as its row headline instead of a raw shell command, and shows full multi-line command inside .work-cmd when open", () => {
    const fullCommand = [
      'python -c "import glob, pathlib',
      "for p in sorted(glob.glob('downloads/*')):",
      '    print(p, pathlib.Path(p).stat().st_size)"',
    ].join("\n");
    const item = toolItem({
      key: 10,
      name: "shell",
      summary: 'shell python -c "import glob, pathlib …',
      label: "Read downloaded files",
      command: fullCommand,
      result: { output: "downloads/report.pdf 4200", isError: false },
    });

    const closedHtml = renderToStaticMarkup(createElement(Tool, { item, live: false }));
    expect(closedHtml).toContain('<span class="detail-name">Read downloaded files</span>');
    expect(closedHtml).not.toContain("shell python -c");
    expect(closedHtml).not.toContain("work-cmd");
    expect(closedHtml).not.toContain("detail-state");

    const openHtml = renderToStaticMarkup(createElement(Tool, { item, live: false, defaultOpen: true }));
    expect(openHtml).toContain('class="work-cmd"');
    expect(openHtml).toContain('<span class="work-cmd-prompt" aria-hidden="true">$</span>');
    expect(openHtml).toContain("import glob, pathlib\nfor p in sorted(glob.glob(");
    expect(openHtml).toContain("stat().st_size)");
    expect(openHtml).toContain('<pre class="tool-output">downloads/report.pdf 4200</pre>');
  });

  it("marks running tools with .live-shine and failed tools with .detail-state", () => {
    const running = toolItem({
      key: 11,
      name: "Bash",
      summary: "npm test",
      command: "npm test",
      result: null,
    });
    const runningHtml = renderToStaticMarkup(createElement(Tool, { item: running, live: true }));
    expect(runningHtml).toContain('class="detail-name live-shine"');
    expect(runningHtml).not.toContain("spinner");
    expect(runningHtml).not.toContain("detail-state");

    const failed = toolItem({
      key: 12,
      name: "Bash",
      summary: "npm test",
      command: "npm test",
      result: { output: "1 failed", isError: true },
    });
    const failedHtml = renderToStaticMarkup(createElement(Tool, { item: failed, live: false }));
    expect(failedHtml).toContain("item-failed");
    expect(failedHtml).toContain('class="detail-state"');
    expect(failedHtml).toContain('aria-label="Failed"');
  });
});
