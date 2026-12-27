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
  it("renders action-oriented summary and groups contiguous tool/thought rows inside .work-card when open", () => {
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

    expect(html).toContain('<span class="work-line-label">Ran 2 commands, read a file · 2m 14s</span>');
    expect(html).not.toContain("spinner");
    expect(html.match(/class="work-card"/g)).toHaveLength(1);
    expect(html).toContain('data-key="1"');
    expect(html).toContain('data-key="2"');
    expect(html).toContain('data-key="3"');
    expect(html).toContain('data-key="4"');
  });

  it("places non-detail items outside .work-card when open and keeps keepsItsPlace items visible when closed without .work-card", () => {
    const items: Item[] = [
      toolItem({ key: 1, name: "Bash", summary: "ls", command: "ls" }),
      { type: "error", key: 2, seq: 2, kind: "other", message: "Command timed out" },
      { type: "assistant", key: 3, seq: 3, text: "Retrying with a smaller step." },
      toolItem({ key: 4, name: "Read", summary: "README.md" }),
    ];
    const entry = workFrom(items, [{ at: 0, started: "2026-01-01T00:00:00.000Z", ended: "2026-01-01T00:00:10.000Z" }]);

    const draw = (item: Item) =>
      createElement("div", { className: `drawn-${item.type}`, "data-key": item.key }, item.type);

    const openHtml = renderToStaticMarkup(
      createElement(WorkGroup, { entry, open: true, onToggle: () => {}, draw }),
    );
    expect(openHtml.match(/class="work-card"/g)).toHaveLength(2);
    expect(openHtml).toContain(
      '<div class="work-body"><div class="work-card"><div class="drawn-tool" data-key="1">tool</div></div><div class="drawn-error" data-key="2">error</div><div class="drawn-assistant" data-key="3">assistant</div><div class="work-card"><div class="drawn-tool" data-key="4">tool</div></div></div>',
    );

    const closedHtml = renderToStaticMarkup(
      createElement(WorkGroup, { entry, open: false, onToggle: () => {}, draw }),
    );
    expect(closedHtml).not.toContain("work-card");
    expect(closedHtml).toContain('data-key="2"');
    expect(closedHtml).not.toContain('data-key="3"');
    expect(closedHtml).not.toContain('data-key="1"');
    expect(closedHtml).not.toContain('data-key="4"');
  });

  it("renders live WorkGroup with Working for / Working… and .live-shine (no spinner) and puts liveThinking inside .work-card", () => {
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
    expect(timedHtml.match(/class="work-card"/g)).toHaveLength(1);
    expect(timedHtml).toContain("item-live-thinking");
    expect(timedHtml).toContain('<span class="detail-name live-shine">Thinking</span>');
    expect(timedHtml).toContain('<span class="detail-summary">Checking the failing assertion</span>');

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

  it("creates a trailing .work-card for liveThinking when the last item is not a card item", () => {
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
      '<div class="work-body"><div class="drawn-assistant" data-key="1"></div><div class="work-card"><div class="item item-detail item-live-thinking" data-thinking="true">',
    );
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
