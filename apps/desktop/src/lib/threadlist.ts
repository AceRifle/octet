// The thread list's cards, without a screen: a project's mark (its two
// letters and its colour), the words a card says about a thread's state, the
// provider as a short word, the order "Latest first", and the two choices the
// list remembers (how it is arranged, and whether it is hidden). Sidebar.tsx
// draws them. Kept apart from the screens so that they can be tested.

import { clockWords, type RowMark } from "./carryon";
import type { ThreadRowData } from "./library";
import { INPUT_MARK } from "./questions";
import type { StopReason, ThreadSnapshot, Waiting } from "./types";

// ───────────────────────── a project's mark ─────────────────────────

/** How many colours a project's mark is picked from (`--mark-1` … `--mark-8` in styles.css). */
export const MARK_HUES = 8;

export interface ProjectMark {
  /** The first two letters (or digits) of the folder's name, in capitals; "?" when it has none. */
  letters: string;
  /** Which of the colours, 1 to `MARK_HUES`: the same name always gets the same one. */
  hue: number;
}

/** The mark of a project folder, by its name ("billing-api" → "BI"). */
export function projectMark(name: string): ProjectMark {
  const letters = [...name.matchAll(/[\p{L}\p{N}]/gu)]
    .slice(0, 2)
    .map((match) => match[0])
    .join("")
    .toLocaleUpperCase();
  return { letters: letters === "" ? "?" : letters, hue: hueOf(name) };
}

/**
 * The colour of a name, 1 to `MARK_HUES`, from its letters (FNV-1a over the
 * name in lower case: the same folder is written with either case on Windows).
 */
export function hueOf(name: string): number {
  let hash = 0x811c9dc5;
  for (const char of name.toLowerCase()) {
    hash ^= char.codePointAt(0)!;
    hash = Math.imul(hash, 0x01000193) >>> 0;
  }
  return (hash % MARK_HUES) + 1;
}

// ───────────────────────── what a card says of a thread ─────────────────────────

/** A thread's state as its card shows it, at the right end of its first line. */
export interface CardState {
  /** Which look it has: its icon and colour. */
  mark: Exclude<RowMark, null>;
  /** A word or two: "Approval", "Input", "Working", "2 helpers", "Waiting · 14:05", "Failed", "Done". */
  words: string;
}

/** Active and total descendant sub-agents rolled up onto a parent thread. */
export interface HelperRollup {
  /** Total non-archived descendants (direct children, grandchildren, etc.). */
  total: number;
  /** Descendants with `status === "running"`. */
  running: number;
  /** Descendants with `status === "waiting_approval"` and `asks_question !== true`. */
  asks: number;
  /** Descendants with `status === "waiting_approval"` and `asks_question === true`. */
  input: number;
  /** Descendants with `status === "error"`. */
  failed: number;
  /** `running + asks + input`. */
  active: number;
}

const MAX_HELPER_DEPTH = 16;

/**
 * All non-archived descendant sub-agent threads whose `meta.parent` chain leads
 * to `parentId` within `MAX_HELPER_DEPTH` hops (cycle-safe, excludes side questions).
 */
export function helperDescendants(
  threads: Readonly<Record<string, ThreadSnapshot>>,
  parentId: string,
): { thread: ThreadSnapshot; depth: number }[] {
  const result: { thread: ThreadSnapshot; depth: number }[] = [];
  for (const candidate of Object.values(threads)) {
    const { meta } = candidate;
    if (meta.id === parentId || meta.archived || meta.parent === null || (meta.side_of ?? null) !== null) {
      continue;
    }
    let cur: string | null = meta.parent;
    let depth = 1;
    const visited = new Set<string>([meta.id]);
    while (cur !== null && depth <= MAX_HELPER_DEPTH) {
      if (cur === parentId) {
        result.push({ thread: candidate, depth });
        break;
      }
      if (visited.has(cur)) break;
      visited.add(cur);
      const ancestor: ThreadSnapshot | undefined = threads[cur];
      if (ancestor === undefined) break;
      cur = ancestor.meta.parent;
      depth += 1;
    }
  }
  return result;
}

/** Aggregate non-archived descendant and linked remote sub-agent states for a parent thread. */
export function helperRollup(threads: Readonly<Record<string, ThreadSnapshot>>, parentId: string): HelperRollup {
  let total = 0;
  let running = 0;
  let asks = 0;
  let input = 0;
  let failed = 0;
  const seen = new Set<string>([parentId]);

  const countThread = (thread: ThreadSnapshot) => {
    total += 1;
    const { status, asks_question } = thread.meta;
    if (status === "running") {
      running += 1;
    } else if (status === "waiting_approval") {
      if (asks_question === true) input += 1;
      else asks += 1;
    } else if (status === "error") {
      failed += 1;
    }
  };

  for (const { thread } of helperDescendants(threads, parentId)) {
    if (seen.has(thread.meta.id)) continue;
    seen.add(thread.meta.id);
    countThread(thread);
  }

  const remoteHelpers = threads[parentId]?.meta.remote_helpers;
  if (remoteHelpers !== undefined) {
    for (const helper of remoteHelpers) {
      if (seen.has(helper.thread_id)) continue;
      const remoteThread = threads[helper.thread_id];
      if (remoteThread === undefined || remoteThread.meta.archived) continue;
      seen.add(helper.thread_id);
      countThread(remoteThread);
    }
  }

  return { total, running, asks, input, failed, active: running + asks + input };
}

/**
 * What a card says in place of the time: the row's mark (`rowMark`) in
 * words; `null` when the thread is in no state worth saying, and the time
 * since its last change is shown instead. `waiting`: the wait that is shown
 * (`waitingShown`), whose time is said as `rowWords` says it.
 */
export function cardState(
  mark: RowMark,
  waiting: Pick<Waiting, "until"> | null,
  now = Date.now(),
  lastStop?: StopReason | null,
  compacting = false,
  helpers?: HelperRollup | null,
): CardState | null {
  switch (mark) {
    case "running":
      return { mark, words: compacting ? "Compacting" : "Working" };
    case "asks":
      return { mark, words: "Approval" };
    // (The AI's question with choices waits: T3 Code's "Input", in its own colour.)
    case "input":
      return { mark, words: INPUT_MARK };
    case "waiting": {
      const until = waiting?.until ?? null;
      const known = until !== null && !Number.isNaN(Date.parse(until));
      return { mark, words: known ? `Waiting · ${clockWords(until, now)}` : "Waiting" };
    }
    default:
      break;
  }
  if (helpers != null && helpers.active > 0) {
    if (helpers.asks > 0) return { mark: "asks", words: "Approval" };
    if (helpers.input > 0) return { mark: "input", words: INPUT_MARK };
    if (helpers.running > 0) {
      return { mark: "running", words: helpers.running === 1 ? "1 helper" : `${helpers.running} helpers` };
    }
  }
  switch (mark) {
    case "failed":
      return { mark, words: "Failed" };
    case "unread":
      return { mark, words: lastStop === "interrupted" ? "Stopped" : "Done" };
    default:
      return null;
  }
}

/** The providers by the short names a card gives them (the rest by the catalog's name, else as they are called). */
const PROVIDER_WORDS: Readonly<Record<string, string>> = {
  claude: "Claude",
  codex: "Codex",
  antigravity: "Antigravity",
  cursor: "Cursor",
  opencode: "OpenCode",
  copilot: "Copilot",
  kimi: "Kimi",
  grok: "Grok",
  anthropic: "Anthropic",
  openai: "OpenAI",
  gemini: "Gemini",
  xai: "xAI",
  moonshot: "Moonshot",
  openrouter: "OpenRouter",
};

/** The provider a thread runs with, as a short quiet word ("Claude", "Codex"). `catalogName`: what the engine calls it. */
export function providerWord(provider: string, catalogName?: string | null): string {
  const known = PROVIDER_WORDS[provider];
  if (known !== undefined) return known;
  const named = (catalogName ?? "").trim();
  return named !== "" ? named : provider;
}

// ───────────────────────── the order of the list ─────────────────────────

/** How the list is arranged: newest first in one list, or under each project's folder. */
export type Arrange = "latest" | "project";

export const ARRANGE_CHOICES: readonly { value: Arrange; label: string; detail: string }[] = [
  { value: "latest", label: "Latest first", detail: "Every thread in one list, the one that changed last on top" },
  { value: "project", label: "By project", detail: "Under the folder each thread works in" },
];

/**
 * Every top-level thread, the one that changed last first, the pinned ones on
 * top. Sub-agents live inside their parent thread's details card, not in the
 * sidebar thread list.
 */
export function latestFirst(threads: Readonly<Record<string, ThreadSnapshot>>): ThreadRowData[] {
  const changed = (thread: ThreadSnapshot) => Date.parse(thread.meta.updated_at) || 0;
  const pinned = (thread: ThreadSnapshot) => thread.meta.pinned === true;
  return Object.values(threads)
    .filter((thread) => thread.meta.parent === null && (thread.meta.side_of ?? null) === null)
    .sort((a, b) => Number(pinned(b)) - Number(pinned(a)) || changed(b) - changed(a) || a.meta.id.localeCompare(b.meta.id))
    .map((thread) => ({ thread, depth: 0 }));
}

// ───────────────────────── what the list remembers ─────────────────────────

const ARRANGE_KEY = "octet.list.arrange";
const HIDDEN_KEY = "octet.list.hidden";

function read(key: string): string | null {
  try {
    return typeof localStorage === "undefined" ? null : localStorage.getItem(key);
  } catch {
    return null;
  }
}

function write(key: string, value: string | null): void {
  try {
    if (typeof localStorage === "undefined") return;
    if (value === null) localStorage.removeItem(key);
    else localStorage.setItem(key, value);
  } catch {
    // Not remembered: it still holds for as long as the window is open.
  }
}

/** How the list was arranged last time in this window; "Latest first" at first. */
export function arrangeKept(): Arrange {
  return read(ARRANGE_KEY) === "project" ? "project" : "latest";
}

/** A small store of one value, for `useSyncExternalStore`. */
function shared<T>(first: () => T) {
  let value: T | undefined;
  const listeners = new Set<() => void>();
  return {
    get: (): T => (value === undefined ? (value = first()) : value),
    set(next: T) {
      value = next;
      for (const listener of listeners) listener();
    },
    subscribe(listener: () => void) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
}

/** Current sidebar thread list ordering (reactive for Connect sync). */
export const listArrange = shared<Arrange>(arrangeKept);

export function keepArrange(arrange: Arrange): void {
  write(ARRANGE_KEY, arrange === "latest" ? null : arrange);
  listArrange.set(arrange);
}

/** The same small helpers, for the thread page's own choices kept in this window (lib/details.ts). */
export { read as readKept, write as writeKept, shared as keptValue };

/** Whether the thread list is hidden (a computer's layout only; remembered for this window). */
export const listHidden = shared(() => read(HIDDEN_KEY) === "1");

/** Hide the list, or show it again. */
export function hideList(hidden: boolean): void {
  write(HIDDEN_KEY, hidden ? "1" : null);
  listHidden.set(hidden);
}

/** `Ctrl+B`: the key that hides the list and shows it again. Octet uses it for nothing else. */
export function isListKey(event: { key: string; ctrlKey: boolean; metaKey: boolean; altKey: boolean; shiftKey: boolean }): boolean {
  return (event.ctrlKey || event.metaKey) && !event.altKey && !event.shiftKey && event.key.toLowerCase() === "b";
}
