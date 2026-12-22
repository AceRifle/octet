// Recently used threads (MRU stack for Ctrl+Tab) and "Send and go to next thread" selector.

import { openQuestion, type Transcript } from "./transcript";
import type { ThreadSnapshot } from "./types";

export const MAX_RECENT_THREADS = 30;

/** Move `id` to the front of the MRU list (no duplicates, capped at `MAX_RECENT_THREADS`). */
export function recordVisit(list: readonly string[], id: string): string[] {
  const next = [id, ...list.filter((entry) => entry !== id)];
  return next.length > MAX_RECENT_THREADS ? next.slice(0, MAX_RECENT_THREADS) : next;
}

/** Keep only ids present in `existingIds`, preserving MRU order. */
export function pruneVisits(list: readonly string[], existingIds: ReadonlySet<string>): string[] {
  return list.filter((id) => existingIds.has(id));
}

/** Step forward (`+1`) or backward (`-1`) through `list` from `currentId`, wrapping around. */
export function stepRecent(list: readonly string[], currentId: string | null, delta: 1 | -1): string | null {
  if (list.length === 0) return null;
  if (list.length === 1) return list[0] === currentId ? null : list[0]!;
  const idx = currentId !== null ? list.indexOf(currentId) : -1;
  if (idx === -1) return delta > 0 ? list[0]! : list[list.length - 1]!;
  const next = (idx + delta + list.length) % list.length;
  return list[next] ?? null;
}

function isEligibleTopLevel(thread: ThreadSnapshot | undefined): thread is ThreadSnapshot {
  return (
    thread !== undefined &&
    !thread.meta.archived &&
    (thread.meta.parent ?? null) === null &&
    (thread.meta.side_of ?? null) === null
  );
}

function updatedTime(thread: ThreadSnapshot): number {
  return Date.parse(thread.meta.updated_at) || 0;
}

/**
 * Ordered list of active top-level threads for the recent-thread switcher:
 * starts with `selected` (if eligible), followed by visited MRU threads,
 * then any remaining active top-level threads sorted by `updated_at` descending.
 */
export function recentList(
  recentThreads: readonly string[],
  threads: Readonly<Record<string, ThreadSnapshot>>,
  selected: string | null,
): ThreadSnapshot[] {
  const seen = new Set<string>();
  const out: ThreadSnapshot[] = [];

  const push = (id: string | null) => {
    if (id === null || seen.has(id)) return;
    const thread = threads[id];
    if (!isEligibleTopLevel(thread)) return;
    seen.add(id);
    out.push(thread);
  };

  push(selected);
  for (const id of recentThreads) push(id);

  const rest = Object.values(threads)
    .filter((thread) => isEligibleTopLevel(thread) && !seen.has(thread.meta.id))
    .sort((a, b) => updatedTime(b) - updatedTime(a) || a.meta.id.localeCompare(b.meta.id));

  for (const thread of rest) out.push(thread);
  return out;
}

export interface NextThreadState {
  threads: Readonly<Record<string, ThreadSnapshot>>;
  unread: Readonly<Record<string, true>>;
  transcripts: Readonly<Record<string, Transcript>>;
}

/**
 * Pick the next thread to visit after "Send and go to next thread":
 * 1. Another non-archived top-level thread needing attention (`waiting_approval`,
 *    open question, or `unread`), most recently updated first.
 * 2. Otherwise the next most recently updated non-archived top-level thread.
 * 3. `null` if no other eligible thread exists.
 */
export function nextThreadAfterSend(state: NextThreadState, currentId: string | null): string | null {
  const candidates = Object.values(state.threads).filter(
    (thread) => isEligibleTopLevel(thread) && thread.meta.id !== currentId,
  );
  if (candidates.length === 0) return null;

  const byRecent = (a: ThreadSnapshot, b: ThreadSnapshot) =>
    updatedTime(b) - updatedTime(a) || a.meta.id.localeCompare(b.meta.id);

  const attention = candidates
    .filter(
      (thread) =>
        thread.meta.status === "waiting_approval" ||
        openQuestion(state.transcripts[thread.meta.id]) !== null ||
        state.unread[thread.meta.id] === true,
    )
    .sort(byRecent);

  if (attention.length > 0) return attention[0]!.meta.id;

  candidates.sort(byRecent);
  return candidates[0]!.meta.id;
}
