// The command palette (Ctrl+K): every thread and every action the page
// already offers in its menus and settings, found by typing. How typed
// letters match (a simple subsequence) and in which order the entries come
// are here, without a screen, so they can be tested on their own. The
// entries themselves are made from what the page offers (`Palette.tsx`).

/** One line of the palette. */
export interface PaletteEntry {
  /** Unique among the entries: `thread:<id>` or `action:<name>`. */
  id: string;
  kind: "thread" | "action";
  title: string;
  /** Shown quietly after the title, and matched too (less strongly): a thread's folder and computer. */
  detail?: string;
  /** The key that does the same, shown where there is a keyboard (not matched). */
  keys?: string;
  /** What choosing it does. */
  run: () => void;
}

/** At most this many entries are shown at once. */
export const SHOWN_AT_MOST = 50;

/** Where this window keeps the threads opened last, newest first (this device only). */
export const OPENED_KEY = "octet.opened";
/** How many of them it keeps. */
export const OPENED_KEPT = 50;

/** The list of threads opened last, with `thread` now the newest. */
export function openedNow(before: readonly string[], thread: string): string[] {
  return [thread, ...before.filter((id) => id !== thread)].slice(0, OPENED_KEPT);
}

/**
 * How well `query` matches `text` as a subsequence (its letters in order,
 * anything between them): `null` when it does not, else a score where lower
 * is better. Case and spaces in the query do not count. The tightest match
 * wins; one that starts a word, and one that starts early, do better.
 */
export function matchScore(query: string, text: string): number | null {
  const wanted = Array.from(query.toLowerCase().replace(/\s+/g, ""));
  if (wanted.length === 0) return 0;
  const letters = Array.from(text.toLowerCase());
  let best: number | null = null;
  for (let start = 0; start < letters.length; start++) {
    if (letters[start] !== wanted[0]) continue;
    let at = start;
    let found = 1;
    while (found < wanted.length) {
      at += 1;
      if (at >= letters.length) break;
      if (letters[at] === wanted[found]) found += 1;
    }
    if (found < wanted.length) break;
    const gaps = at - start + 1 - wanted.length;
    const wordStart = start === 0 || /[\s\-_/\\.·(“"]/.test(letters[start - 1]!);
    const score = gaps * 10 + Math.min(start, 50) + (wordStart ? 0 : 5);
    if (best === null || score < best) best = score;
  }
  return best;
}

/** How well an entry matches: its title, else (less well) its detail. */
export function entryScore(entry: Pick<PaletteEntry, "title" | "detail">, query: string): number | null {
  const title = matchScore(query, entry.title);
  const detail = entry.detail === undefined ? null : matchScore(query, entry.detail);
  if (title === null) return detail === null ? null : detail + 100;
  return detail === null ? title : Math.min(title, detail + 100);
}

/**
 * The entries shown for what was typed: all of them, in the order given,
 * when nothing is; else those that match, best first (equally good ones in
 * the order given). At most `SHOWN_AT_MOST`.
 */
export function ranked<T extends Pick<PaletteEntry, "title" | "detail">>(entries: readonly T[], query: string): T[] {
  if (query.trim() === "") return entries.slice(0, SHOWN_AT_MOST);
  return entries
    .map((entry, index) => ({ entry, index, score: entryScore(entry, query) }))
    .filter((scored): scored is { entry: T; index: number; score: number } => scored.score !== null)
    .sort((a, b) => a.score - b.score || a.index - b.index)
    .slice(0, SHOWN_AT_MOST)
    .map((scored) => scored.entry);
}

/**
 * The order threads are listed in: those opened most recently here first
 * (newest first), then the others, the latest active first.
 */
export function threadOrder<T extends { id: string; updated: string }>(threads: readonly T[], opened: readonly string[]): T[] {
  const place = new Map(opened.map((id, index) => [id, index]));
  return threads.slice().sort((a, b) => {
    const pa = place.get(a.id);
    const pb = place.get(b.id);
    if (pa !== undefined || pb !== undefined) {
      if (pa === undefined) return 1;
      if (pb === undefined) return -1;
      return pa - pb;
    }
    return Date.parse(b.updated) - Date.parse(a.updated);
  });
}

/** With nothing typed, this many threads (the ones opened last) come before the actions. */
export const RECENT_SHOWN = 8;

/**
 * What the palette lists: with nothing typed, the threads opened last, then
 * every action; once something is typed, every thread and action that
 * matches, best first (`threads` already in `threadOrder`).
 */
export function paletteList<T extends Pick<PaletteEntry, "title" | "detail">>(
  threads: readonly T[],
  actions: readonly T[],
  query: string,
): T[] {
  if (query.trim() === "") return [...threads.slice(0, RECENT_SHOWN), ...actions].slice(0, SHOWN_AT_MOST);
  return ranked([...threads, ...actions], query);
}

/** The next entry up or down, going round at the ends. */
export function moveIn(index: number, by: 1 | -1, count: number): number {
  if (count <= 0) return 0;
  return (((index + by) % count) + count) % count;
}
