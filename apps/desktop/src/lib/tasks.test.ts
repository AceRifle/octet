import { describe, expect, it } from "vitest";

import { extractTasks } from "./tasks";
import type { Item } from "./transcript";

function toolItem(key: number, name: string, input: unknown): Item {
  return {
    key,
    seq: key,
    type: "tool",
    id: `tool-${key}`,
    name,
    summary: name,
    result: null,
    input,
  } as Item;
}

describe("extractTasks", () => {
  it("returns empty array when no task tools exist", () => {
    const items: Item[] = [
      { key: 1, seq: 1, type: "assistant", text: "Working on it." },
      toolItem(2, "Bash", { command: "npm test" }),
    ];
    expect(extractTasks(items)).toEqual([]);
  });

  it("extracts Claude Code TodoWrite tasks and normalizes statuses", () => {
    const items: Item[] = [
      toolItem(1, "TodoWrite", {
        todos: [
          { content: "Read brief", status: "completed" },
          { content: "Implement feature", status: "in_progress", activeForm: "Implementing feature" },
          { content: "Run tests", status: "pending" },
        ],
      }),
    ];
    expect(extractTasks(items)).toEqual([
      { label: "Read brief", status: "completed" },
      { label: "Implement feature", status: "in_progress" },
      { label: "Run tests", status: "pending" },
    ]);
  });

  it("extracts Codex update_plan tasks", () => {
    const items: Item[] = [
      toolItem(1, "update_plan", {
        plan: [
          { step: "Inspect search.rs", status: "done" },
          { step: "Add quoted phrase parsing", status: "active" },
          { step: "Verify cargo test", status: "queued" },
        ],
      }),
    ];
    expect(extractTasks(items)).toEqual([
      { label: "Inspect search.rs", status: "completed" },
      { label: "Add quoted phrase parsing", status: "in_progress" },
      { label: "Verify cargo test", status: "pending" },
    ]);
  });

  it("extracts ACP/generic plan and write_todos tasks", () => {
    const items: Item[] = [
      toolItem(1, "write_todos", {
        entries: [
          { title: "First entry", status: "running" },
          { text: "Second entry", status: "pending" },
        ],
      }),
    ];
    expect(extractTasks(items)).toEqual([
      { label: "First entry", status: "in_progress" },
      { label: "Second entry", status: "pending" },
    ]);
  });

  it("keeps the latest non-empty task list and ignores later empty updates", () => {
    const items: Item[] = [
      toolItem(1, "TodoWrite", {
        todos: [{ content: "Old task", status: "pending" }],
      }),
      toolItem(2, "TodoWrite", {
        todos: [
          { content: "Old task", status: "completed" },
          { content: "New task", status: "in_progress" },
        ],
      }),
      toolItem(3, "TodoWrite", { todos: [] }),
    ];
    expect(extractTasks(items)).toEqual([
      { label: "Old task", status: "completed" },
      { label: "New task", status: "in_progress" },
    ]);
  });

  it("handles JSON-stringified tool inputs", () => {
    const items: Item[] = [
      toolItem(
        1,
        "plan",
        JSON.stringify({
          steps: [{ step: "From JSON string", status: "completed" }],
        }),
      ),
    ];
    expect(extractTasks(items)).toEqual([{ label: "From JSON string", status: "completed" }]);
  });
});
