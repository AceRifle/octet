// Extract the AI's own task list (Claude Code's TodoWrite, Codex's update_plan,
// or ACP/generic plan / write_todos calls) from a thread's transcript items.

import type { Item } from "./transcript";

export type AiTaskStatus = "pending" | "in_progress" | "completed";

export interface AiTask {
  label: string;
  status: AiTaskStatus;
}

const TASK_TOOLS = new Set(["todowrite", "todo_write", "update_plan", "write_todos", "plan", "task_list", "update_tasks"]);

function normalizeToolName(name: string): string {
  let bare = name.trim().toLowerCase();
  const lastSlash = Math.max(bare.lastIndexOf("/"), bare.lastIndexOf(":"), bare.lastIndexOf("."));
  if (lastSlash >= 0) bare = bare.slice(lastSlash + 1);
  if (bare.startsWith("mcp__")) {
    const parts = bare.split("__");
    bare = parts[parts.length - 1] ?? bare;
  }
  return bare;
}

function normalizeStatus(raw: unknown): AiTaskStatus {
  if (typeof raw !== "string") return "pending";
  const value = raw.trim().toLowerCase();
  if (value === "completed" || value === "done") return "completed";
  if (value === "in_progress" || value === "in-progress" || value === "running" || value === "active") {
    return "in_progress";
  }
  return "pending";
}

function parseInput(raw: unknown): Record<string, unknown> | null {
  if (typeof raw === "string") {
    try {
      const parsed: unknown = JSON.parse(raw);
      return parsed !== null && typeof parsed === "object" && !Array.isArray(parsed)
        ? (parsed as Record<string, unknown>)
        : null;
    } catch {
      return null;
    }
  }
  return raw !== null && typeof raw === "object" && !Array.isArray(raw) ? (raw as Record<string, unknown>) : null;
}

function listFromInput(fields: Record<string, unknown>): AiTask[] {
  const rawList = fields.todos ?? fields.plan ?? fields.entries ?? fields.tasks ?? fields.steps;
  if (!Array.isArray(rawList)) return [];
  const tasks: AiTask[] = [];
  for (const entry of rawList) {
    if (entry === null || typeof entry !== "object" || Array.isArray(entry)) continue;
    const record = entry as Record<string, unknown>;
    const rawLabel = record.content ?? record.step ?? record.title ?? record.text ?? record.label ?? record.activeForm;
    if (typeof rawLabel !== "string") continue;
    const label = rawLabel.trim();
    if (label === "") continue;
    tasks.push({ label, status: normalizeStatus(record.status) });
  }
  return tasks;
}

/**
 * Scans tool items in chronological order and returns the latest non-empty
 * task list written by the AI, or an empty array if none was recorded.
 */
export function extractTasks(items: readonly Item[]): AiTask[] {
  let latest: AiTask[] = [];
  for (const item of items) {
    if (item.type !== "tool") continue;
    if (!TASK_TOOLS.has(normalizeToolName(item.name))) continue;
    const fields = parseInput(item.input);
    if (fields === null) continue;
    const parsed = listFromInput(fields);
    if (parsed.length > 0) latest = parsed;
  }
  return latest;
}
