// The conversation as the thread page lays it out: what the person wrote,
// what the AI answered, and the AI's work of each turn (its tools, its
// thoughts, what it said between them) folded under one quiet line, "Worked
// for 2m 14s". Nothing here touches the screen, so it can be tested on its own.

import { toolCategory, type Item, type ToolCategory, type TurnTime } from "./transcript";

/** What the AI does on the way to an answer: folded away once the turn is done. */
const WORK = new Set<Item["type"]>(["tool", "thinking"]);

/** Where a turn ends and the next begins: something the person (or Octet for them) did. */
function startsTurn(item: Item): boolean {
  return item.type === "user" || item.type === "rewound" || item.type === "cleared" || item.type === "compacted";
}

/**
 * The lines that keep their place and meaning whether the work is folded or
 * not: a request for an OK, an error, a note of Octet's, the switch to
 * another model or account, "Stopped".
 */
export function keepsItsPlace(item: Item): boolean {
  return (
    item.type === "approval" ||
    // (The AI's question with choices, with the person's answer: theirs, as their message is.)
    item.type === "question" ||
    item.type === "error" ||
    item.type === "info" ||
    item.type === "switch" ||
    item.type === "stopped" ||
    item.type === "rewound" ||
    item.type === "cleared" ||
    item.type === "compacted" ||
    item.type === "agent_notice" ||
    item.type === "user"
  );
}

/** One entry of the conversation as it is drawn. */
export type Entry =
  | { kind: "item"; item: Item; index: number }
  | {
      kind: "work";
      /** The key of its first item: the same for as long as the work is there. */
      key: number;
      /** Everything from the first piece of work to the last, in order (the lines that keep their place among them). */
      items: readonly { item: Item; index: number }[];
      /** How many tool calls and thoughts. */
      steps: number;
      /** How long the turn took, in milliseconds, when its start and end are known. */
      took: number | null;
      /** The ISO timestamp of the first turn in this group, when known (for a live elapsed timer). */
      startedAt: string | null;
      /** Still under way: the thread is working on this turn. */
      live: boolean;
      /** It asks for an OK that has not been answered. */
      asks: boolean;
      /** Something in it failed (an error, a tool that failed). */
      failed: boolean;
    };

export interface TimelineFacts {
  /** The AI is working in the thread right now (on its newest turn). */
  busy: boolean;
  /** The questions the AI is waiting on. */
  pending: readonly string[];
  /** The thread is currently compacting rather than running a regular turn. */
  compacting?: boolean;
}

/**
 * The conversation's items laid out: each turn's work (from its first tool
 * call or thought to its last, with what the AI said in between) as one
 * entry; everything else as it is.
 */
export function timeline(items: readonly Item[], times: readonly TurnTime[], facts: TimelineFacts): Entry[] {
  const orderedTimes = orderedByAt(times);
  let timeIdx = 0;
  const entries: Entry[] = [];
  let start = 0;
  while (start < items.length) {
    // One turn: from where it starts up to (not including) where the next one starts.
    let end = start + 1;
    while (end < items.length && !startsTurn(items[end]!)) end++;
    while (timeIdx < orderedTimes.length && orderedTimes[timeIdx]!.at < start) timeIdx++;
    const timeStart = timeIdx;
    while (timeIdx < orderedTimes.length && orderedTimes[timeIdx]!.at < end) timeIdx++;
    const timeEnd = timeIdx;

    const opener = startsTurn(items[start]!) ? start : -1;
    if (opener !== -1) entries.push({ kind: "item", item: items[start]!, index: start });
    const from = opener === -1 ? start : start + 1;
    let first = -1;
    let last = -1;
    for (let at = from; at < end; at++) {
      if (!WORK.has(items[at]!.type)) continue;
      if (first === -1) first = at;
      last = at;
    }
    if (first === -1) {
      for (let at = from; at < end; at++) entries.push({ kind: "item", item: items[at]!, index: at });
    } else {
      for (let at = from; at < first; at++) entries.push({ kind: "item", item: items[at]!, index: at });
      const inside = items.slice(first, last + 1).map((item, offset) => ({ item, index: first + offset }));
      const newest = end === items.length;
      const live = newest && facts.busy && facts.compacting !== true;
      entries.push({
        kind: "work",
        key: items[first]!.key,
        items: inside,
        steps: inside.filter((entry) => WORK.has(entry.item.type)).length,
        took: tookOfRange(orderedTimes, timeStart, timeEnd, live),
        startedAt: timeStart < timeEnd ? orderedTimes[timeStart]!.started : null,
        live,
        asks: items
          .slice(from, end)
          .some((item) => item.type === "approval" && item.decision === null && facts.pending.includes(item.id)),
        failed: items
          .slice(from, end)
          .some((item) => item.type === "error" || (item.type === "tool" && item.result?.isError === true)),
      });
      for (let at = last + 1; at < end; at++) entries.push({ kind: "item", item: items[at]!, index: at });
    }
    start = end;
  }
  return entries;
}

/** Return `times` ordered by `at` without copying when already monotonic. */
function orderedByAt(times: readonly TurnTime[]): readonly TurnTime[] {
  for (let i = 1; i < times.length; i++) {
    if (times[i]!.at < times[i - 1]!.at) {
      return [...times].sort((a, b) => a.at - b.at);
    }
  }
  return times;
}

/** How long the turns in `times[from..to)` took together; `null` when that is not known. */
function tookOfRange(times: readonly TurnTime[], from: number, to: number, live: boolean): number | null {
  if (live || from >= to) return null;
  const started = Date.parse(times[from]!.started);
  const lastEnd = times[to - 1]!.ended;
  if (lastEnd === null) return null;
  for (let i = from; i < to; i++) {
    if (times[i]!.ended === null) return null;
  }
  const ended = Date.parse(lastEnd);
  if (Number.isNaN(started) || Number.isNaN(ended) || ended < started) return null;
  return ended - started;
}

/** Whether a turn's work is shown open when it is first drawn: while it runs, and when it asks or failed. */
export function opensByItself(entry: Extract<Entry, { kind: "work" }>): boolean {
  return entry.live || entry.asks || entry.failed;
}

/** `2m 14s`, `45s`, `1h 5m`. */
export function duration(ms: number): string {
  const seconds = Math.round(ms / 1000);
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m ${seconds % 60}s`;
  return `${Math.floor(minutes / 60)}h ${minutes % 60}m`;
}

/** The quiet line over a turn's work, as T3 Code says it: "Worked for 2m 14s", else "Worked" ("Working…" while it runs). */
export function workLine(entry: Pick<Extract<Entry, { kind: "work" }>, "took" | "live">): string {
  if (entry.live) return "Working…";
  // (Less than a second is not a time worth saying: the start and end were written together.)
  if (entry.took !== null && entry.took >= 1000) return `Worked for ${duration(entry.took)}`;
  return "Worked";
}

/** How many steps a turn's work took ("12 steps"), for the work line's tooltip. */
export function workSteps(entry: Pick<Extract<Entry, { kind: "work" }>, "steps">): string {
  return `${entry.steps} ${entry.steps === 1 ? "step" : "steps"}`;
}

/** Action-oriented summary of a turn's work (e.g. "Ran 5 commands, read 2 files · 1m 12s"). */
export function workSummary(entry: Pick<Extract<Entry, { kind: "work" }>, "items" | "took" | "live" | "steps">): string {
  if (entry.live) return "Working…";
  const counts: Record<ToolCategory, number> = {
    command: 0,
    read: 0,
    edit: 0,
    search: 0,
    browser: 0,
    agent: 0,
    other: 0,
  };
  for (const inside of entry.items) {
    if (inside.item.type === "tool") {
      counts[toolCategory(inside.item)]++;
    }
  }
  const phrases: string[] = [];
  if (counts.command > 0) phrases.push(counts.command === 1 ? "ran a command" : `ran ${counts.command} commands`);
  if (counts.read > 0) phrases.push(counts.read === 1 ? "read a file" : `read ${counts.read} files`);
  if (counts.edit > 0) phrases.push(counts.edit === 1 ? "edited a file" : `edited ${counts.edit} files`);
  if (counts.search > 0) phrases.push(counts.search === 1 ? "searched" : `ran ${counts.search} searches`);
  if (counts.browser > 0) phrases.push(counts.browser === 1 ? "used the browser" : `used the browser ${counts.browser} times`);
  if (counts.agent > 0) phrases.push(counts.agent === 1 ? "ran a sub-agent" : `ran ${counts.agent} sub-agents`);
  if (counts.other > 0) phrases.push(counts.other === 1 ? "ran a tool" : `ran ${counts.other} tools`);

  const hasDuration = entry.took !== null && entry.took >= 1000;
  if (phrases.length === 0) {
    return hasDuration ? `Thought for ${duration(entry.took!)}` : "Thought";
  }
  const joined = phrases.join(", ");
  const actions = joined[0]!.toUpperCase() + joined.slice(1);
  return hasDuration ? `${actions} · ${duration(entry.took!)}` : actions;
}

/**
 * Reuse previous `"work"` Entry object references when a finished turn's work
 * has not changed, so `React.memo(WorkEntry)` skips re-rendering older turns.
 */
export function stabilizeTimeline(prev: readonly Entry[], next: Entry[]): Entry[] {
  if (prev.length === 0) return next;
  const prevWork = new Map<number, Extract<Entry, { kind: "work" }>>();
  for (const entry of prev) {
    if (entry.kind === "work") prevWork.set(entry.key, entry);
  }
  if (prevWork.size === 0) return next;
  for (let i = 0; i < next.length; i++) {
    const entry = next[i]!;
    if (entry.kind !== "work") continue;
    const old = prevWork.get(entry.key);
    if (
      old !== undefined &&
      old.took === entry.took &&
      old.startedAt === entry.startedAt &&
      old.live === entry.live &&
      old.asks === entry.asks &&
      old.failed === entry.failed &&
      old.items.length === entry.items.length &&
      old.items[0]?.item === entry.items[0]?.item &&
      old.items[old.items.length - 1]?.item === entry.items[entry.items.length - 1]?.item &&
      old.items.every((inside, idx) => inside.item === entry.items[idx]!.item && inside.index === entry.items[idx]!.index)
    ) {
      next[i] = old;
    }
  }
  return next;
}
