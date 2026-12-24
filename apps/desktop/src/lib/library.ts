// Finding, keeping and counting: how search results are marked, how the
// thread list is grouped (with pinned threads first), how usage is added up
// for the Usage page, and how the list of chats to bring in is narrowed.
// Kept apart from the screens so it can be tested.

import type { Account, ImportableChat, ThreadSnapshot, UsageDay, UsageHistory, UsageTotal } from "./types";

// ───────────────────────── search ─────────────────────────

/** The fewest characters worth asking the engine about. */
export const SEARCH_MIN = 2;

/** The words of a search, lower case, each once. */
export function searchWords(query: string): string[] {
  return [...new Set(query.toLowerCase().split(/\s+/).filter((word) => word !== ""))];
}

/**
 * Where the words occur in a text, whatever their case: `[start, end)`
 * pairs in order, with places that touch or overlap joined into one.
 */
export function markRanges(text: string, words: readonly string[]): [number, number][] {
  const found: [number, number][] = [];
  for (const word of words) {
    if (word === "") continue;
    // Matching on the text itself keeps the positions right where changing
    // the case would change a letter's length.
    const pattern = new RegExp(word.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "gi");
    for (const match of text.matchAll(pattern)) {
      if (match[0].length === 0) continue;
      found.push([match.index, match.index + match[0].length]);
    }
  }
  found.sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  const joined: [number, number][] = [];
  for (const [start, end] of found) {
    const last = joined[joined.length - 1];
    if (last && start <= last[1]) last[1] = Math.max(last[1], end);
    else joined.push([start, end]);
  }
  return joined;
}

/** A text cut into the parts that match the search and the parts between. */
export function markedParts(text: string, query: string): { text: string; marked: boolean }[] {
  const parts: { text: string; marked: boolean }[] = [];
  let at = 0;
  for (const [start, end] of markRanges(text, searchWords(query))) {
    if (start > at) parts.push({ text: text.slice(at, start), marked: false });
    parts.push({ text: text.slice(start, end), marked: true });
    at = end;
  }
  if (at < text.length) parts.push({ text: text.slice(at), marked: false });
  return parts;
}

// ───────────────────────── the thread list ─────────────────────────

export interface ThreadRowData {
  thread: ThreadSnapshot;
  /** 0 for a thread of its own, 1 and up for a sub-agent under it. */
  depth: number;
}

export interface ProjectGroup {
  /** The folder; `""` for the threads without a project (`noProject`), each in a folder of its own. */
  project: string;
  /** The threads that are just a conversation: listed under "No project", after the folders. */
  noProject?: true;
  /** Top-level threads, newest first (sub-agents live in their parent thread's details card). */
  rows: ThreadRowData[];
  newest: number;
}

export interface ThreadGroups {
  /** The pinned top-level threads, newest first. They are in no project group. */
  pinned: ThreadRowData[];
  /** Everything else by project folder, the folder with the newest thread first; the threads without one last. */
  groups: ProjectGroup[];
}

/** The key of the group of threads without a project (no folder's path is empty). */
const NO_PROJECT_GROUP = "";

export function groupThreads(threads: Readonly<Record<string, ThreadSnapshot>>): ThreadGroups {
  const created = (thread: ThreadSnapshot) => Date.parse(thread.meta.created_at);
  const pinned: ThreadRowData[] = [];
  const groups = new Map<string, ProjectGroup>();
  const tops = Object.values(threads)
    .filter((thread) => thread.meta.parent === null && (thread.meta.side_of ?? null) === null)
    .sort((a, b) => created(b) - created(a));
  for (const top of tops) {
    if (top.meta.pinned === true) {
      pinned.push({ thread: top, depth: 0 });
      continue;
    }
    const own = top.meta.no_project === true;
    const key = own ? NO_PROJECT_GROUP : top.meta.project_dir.toLowerCase();
    const group =
      groups.get(key) ??
      (own ? { project: "", noProject: true as const, rows: [], newest: 0 } : { project: top.meta.project_dir, rows: [], newest: 0 });
    group.rows.push({ thread: top, depth: 0 });
    group.newest = Math.max(group.newest, created(top));
    groups.set(key, group);
  }
  return {
    pinned,
    groups: [...groups.values()].sort((a, b) => Number(a.noProject === true) - Number(b.noProject === true) || b.newest - a.newest),
  };
}

// ───────────────────────── saving a conversation ─────────────────────────

/** A file name for a thread's conversation: its title without what a file name cannot hold. */
export function exportFileName(title: string): string {
  const safe = title
    .replace(/[\\/:*?"<>|\u0000-\u001f]+/g, " ")
    .replace(/\s+/g, " ")
    .replace(/^[. ]+|[. ]+$/g, "");
  const cut = Array.from(safe).slice(0, 80).join("").trim();
  return `${cut === "" ? "conversation" : cut}.md`;
}

// ───────────────────────── usage ─────────────────────────

export const USAGE_PERIODS = [7, 30, 90] as const;

/** How many providers get a colour of their own in the chart; the rest are "Other". */
export const SERIES_SLOTS = 5;
export const OTHER = "other";

/** A day as the engine names it, in this computer's time: `2026-03-09`. */
export function localDate(when: Date): string {
  const two = (value: number) => String(value).padStart(2, "0");
  return `${when.getFullYear()}-${two(when.getMonth() + 1)}-${two(when.getDate())}`;
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/** `2026-03-09` as `Mar 9`. Anything else is shown as it is. */
export function dayLabel(date: string): string {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(date);
  const month = match ? MONTHS[Number(match[2]) - 1] : undefined;
  return match && month ? `${month} ${Number(match[3])}` : date;
}

/**
 * Every day of the period ending today, oldest first: the engine names only
 * the days with usage, the chart shows the quiet ones too.
 */
export function fillDays(days: readonly UsageDay[], period: number, today: Date): UsageDay[] {
  const known = new Map(days.map((day) => [day.date, day]));
  const filled: UsageDay[] = [];
  for (let back = period - 1; back >= 0; back--) {
    // Noon, so a day with a changed clock is not skipped or met twice.
    const date = localDate(new Date(today.getFullYear(), today.getMonth(), today.getDate() - back, 12));
    filled.push(known.get(date) ?? { date, rows: [] });
  }
  return filled;
}

export function tokensOf(row: Pick<UsageTotal, "input_tokens" | "output_tokens">): number {
  return row.input_tokens + row.output_tokens;
}

/**
 * Which providers the chart tells apart, in a fixed order: the order Octet
 * lists its providers in, then any other by name. A provider keeps its place
 * (and so its colour) whatever was used in the period shown; those beyond
 * the colours there are become "Other".
 */
export function chartSeries(listed: readonly string[], history: UsageHistory): string[] {
  const used = new Set<string>();
  for (const row of history.totals) used.add(row.provider);
  for (const day of history.days) for (const row of day.rows) used.add(row.provider);
  const order = [...listed, ...[...used].filter((provider) => !listed.includes(provider)).sort()];
  return order.filter((provider, index) => order.indexOf(provider) === index);
}

/** The colour slot of a provider (0 and up), or `null` for "Other". */
export function seriesSlot(series: readonly string[], provider: string): number | null {
  const at = series.indexOf(provider);
  return at === -1 || at >= SERIES_SLOTS ? null : at;
}

export interface DayStack {
  date: string;
  /** Tokens per provider, in the order of the series; "Other" last. Providers without usage are left out. */
  parts: { provider: string; tokens: number }[];
  total: number;
}

/** What each day's bar is made of. */
export function dayStacks(days: readonly UsageDay[], series: readonly string[]): DayStack[] {
  return days.map((day) => {
    const sums = new Map<string, number>();
    for (const row of day.rows) {
      const key = seriesSlot(series, row.provider) === null ? OTHER : row.provider;
      sums.set(key, (sums.get(key) ?? 0) + tokensOf(row));
    }
    const order = [...series.slice(0, SERIES_SLOTS), OTHER];
    const parts = order.flatMap((provider) => {
      const tokens = sums.get(provider) ?? 0;
      return tokens > 0 ? [{ provider, tokens }] : [];
    });
    return { date: day.date, parts, total: parts.reduce((sum, part) => sum + part.tokens, 0) };
  });
}

/** A round number at or above the largest value, for the top of the chart's axis: 1, 2 or 5 times a power of ten. */
export function niceMax(value: number): number {
  if (!(value > 0)) return 1;
  const power = 10 ** Math.floor(Math.log10(value));
  for (const step of [1, 2, 5, 10]) {
    if (value <= step * power) return step * power;
  }
  return 10 * power;
}

/** A cost as the provider reported it; `—` when it reported none. */
export function costText(cost: number | null | undefined): string {
  if (cost === null || cost === undefined) return "—";
  if (cost > 0 && cost < 0.01) return "<$0.01";
  return `$${cost.toFixed(2)}`;
}

/** Everything in the period added up. The cost is known when any row's is. */
export function sumUsage(rows: readonly UsageTotal[]): Omit<UsageTotal, "provider" | "model" | "account"> {
  let cost: number | null = null;
  let turns = 0;
  let input = 0;
  let output = 0;
  for (const row of rows) {
    turns += row.turns;
    input += row.input_tokens;
    output += row.output_tokens;
    if (typeof row.cost_usd === "number") cost = (cost ?? 0) + row.cost_usd;
  }
  return { turns, input_tokens: input, output_tokens: output, cost_usd: cost };
}

// ───────────────────────── usage of several computers ─────────────────────────

/** What one computer said it used, with its accounts (to tell the same account on two computers apart). */
export interface UsageFrom {
  /** The computer's name. */
  name: string;
  history: UsageHistory;
  accounts: readonly Pick<Account, "id" | "provider" | "identity" | "label">[];
}

/** One line of the totals of several computers: `account` is the account's place in the merged list. */
export interface MergedTotal extends UsageTotal {
  /** The account's name; `null` for usage without an account. */
  label: string | null;
  /** The account is not on any of the computers any more. */
  removed: boolean;
  /** The computers it was used on, in the order they were given. */
  machines: string[];
}

export interface MergedUsage {
  /** Oldest first; each day's rows name the merged account. */
  days: UsageDay[];
  /** Largest first. */
  totals: MergedTotal[];
}

/** The address an account is signed in as, the one name that tells a person apart; `null` when there is none. */
export function signedInAddress(identity: string | null | undefined): string | null {
  const found = /[^\s()<>,;]+@[^\s()<>,;]+\.[^\s()<>,;]+/.exec(identity ?? "");
  return found === null ? null : found[0].toLowerCase();
}

/**
 * The usage of several computers as one: the same account on two computers
 * is one line — the same id, or the same service signed in as the same
 * address — and the days are added up.
 */
export function mergeUsage(parts: readonly UsageFrom[]): MergedUsage {
  /** Per computer and account id there, the merged account's place. */
  const placeOf = new Map<string, string>();
  const byId = new Map<string, string>();
  const byName = new Map<string, string>();
  const labels = new Map<string, string>();
  const place = (at: number, id: string | null | undefined): string | null => {
    if (id === null || id === undefined || id === "") return null;
    const asked = `${at}\n${id}`;
    const known = placeOf.get(asked);
    if (known !== undefined) return known;
    const record = parts[at]!.accounts.find((account) => account.id === id);
    const address = record === undefined ? null : signedInAddress(record.identity);
    const name = address === null ? null : `${record!.provider}\n${address}`;
    const found = byId.get(id) ?? (name === null ? undefined : byName.get(name)) ?? id;
    placeOf.set(asked, found);
    if (!byId.has(id)) byId.set(id, found);
    if (name !== null && !byName.has(name)) byName.set(name, found);
    if (record !== undefined && !labels.has(found)) labels.set(found, record.label);
    return found;
  };
  const rowKey = (row: UsageTotal) => `${row.provider}\n${row.model}\n${row.account ?? ""}`;
  const add = (into: UsageTotal, row: UsageTotal) => {
    into.turns += row.turns;
    into.input_tokens += row.input_tokens;
    into.output_tokens += row.output_tokens;
    if (typeof row.cost_usd === "number") into.cost_usd = Math.round(((into.cost_usd ?? 0) + row.cost_usd) * 1e6) / 1e6;
  };
  const empty = (row: UsageTotal, account: string | null): UsageTotal => ({
    provider: row.provider,
    model: row.model,
    account,
    turns: 0,
    input_tokens: 0,
    output_tokens: 0,
    cost_usd: null,
  });

  const totals = new Map<string, MergedTotal>();
  const days = new Map<string, Map<string, UsageTotal>>();
  parts.forEach((part, at) => {
    for (const row of part.history.totals) {
      const account = place(at, row.account);
      const now = { ...row, account };
      const key = rowKey(now);
      const sum = totals.get(key) ?? { ...empty(row, account), label: null, removed: false, machines: [] };
      add(sum, row);
      if (!sum.machines.includes(part.name)) sum.machines.push(part.name);
      totals.set(key, sum);
    }
    for (const day of part.history.days) {
      const rows = days.get(day.date) ?? new Map<string, UsageTotal>();
      for (const row of day.rows) {
        const account = place(at, row.account);
        const key = rowKey({ ...row, account });
        const sum = rows.get(key) ?? empty(row, account);
        add(sum, row);
        rows.set(key, sum);
      }
      days.set(day.date, rows);
    }
  });
  for (const sum of totals.values()) {
    if (sum.account === null || sum.account === undefined) continue;
    const label = labels.get(sum.account);
    sum.label = label ?? null;
    sum.removed = label === undefined;
  }
  return {
    days: [...days.entries()]
      .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
      .map(([date, rows]) => ({ date, rows: [...rows.values()] })),
    totals: [...totals.values()].sort((a, b) => tokensOf(b) - tokensOf(a)),
  };
}

/** One computer whose usage is not counted, and why, in a few words ("it is off"). */
export interface NotCounted {
  name: string;
  why: string;
}

/** Said under the usage for the computers that could not be asked; `null` when every one was. */
export function notCountedWords(list: readonly NotCounted[]): string | null {
  if (list.length === 0) return null;
  const names = list.map((entry) => `${entry.name} (${entry.why})`);
  const joined = names.length === 1 ? names[0]! : `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
  return `Not counted: ${joined}.`;
}

// ───────────────────────── bringing in chats ─────────────────────────

/** The programs chats can be brought in from, by the names people know them by. */
export const IMPORT_SOURCES: { id: string; name: string }[] = [
  { id: "claude", name: "Claude Code" },
  { id: "codex", name: "Codex" },
  { id: "cursor", name: "Cursor" },
  { id: "opencode", name: "OpenCode" },
  { id: "antigravity", name: "Antigravity" },
  { id: "pi", name: "Pi" },
  { id: "t3code", name: "T3 Code" },
];

export function importSourceName(source: string): string {
  return IMPORT_SOURCES.find((entry) => entry.id === source)?.name ?? source;
}

/**
 * The chats of one program (`null`: of all), whose title or project folder
 * has every word typed, newest first.
 */
export function filterImportable(
  chats: readonly ImportableChat[],
  source: string | null,
  text: string,
): ImportableChat[] {
  const words = searchWords(text);
  return chats
    .filter((chat) => {
      if (source !== null && chat.source !== source) return false;
      const where = `${chat.title}\n${chat.project_dir ?? ""}`.toLowerCase();
      return words.every((word) => where.includes(word));
    })
    .sort((a, b) => Date.parse(b.updated_at) - Date.parse(a.updated_at));
}
