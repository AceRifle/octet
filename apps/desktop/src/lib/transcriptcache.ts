// Bounded LRU retention for loaded thread transcripts in the window's memory.
// Keeps recent, selected, busy, and approval/question-waiting threads instant
// while releasing old idle transcripts (which stay safely on disk in the engine
// and reload automatically if reopened).

export const MAX_CACHED_DESKTOP = 16;
export const MAX_CACHED_PHONE = 8;

/** Record `thread` as the most recently viewed thread (newest first, no duplicates). */
export function touchRecent(order: readonly string[], thread: string): string[] {
  if (order[0] === thread) return order.slice();
  return [thread, ...order.filter((id) => id !== thread)];
}

/** Remove any `gone` thread ids from the recency list. */
export function dropRecent(order: readonly string[], gone: readonly string[]): string[] {
  if (gone.length === 0) return order.slice();
  const dropped = new Set(gone);
  return order.filter((id) => !dropped.has(id));
}

/**
 * Decide which cached transcript ids can be evicted to keep memory bounded
 * at `limit`. Threads where `keep(id)` is true are never evicted; otherwise the
 * least-recently-viewed threads are chosen first.
 */
export function evictableTranscripts({
  cached,
  recent,
  limit,
  keep,
}: {
  cached: readonly string[];
  recent: readonly string[];
  limit: number;
  keep: (id: string) => boolean;
}): string[] {
  if (cached.length <= limit) return [];
  const rank = new Map<string, number>();
  recent.forEach((id, index) => rank.set(id, index));
  const candidates = cached
    .filter((id) => !keep(id))
    .sort((a, b) => (rank.get(b) ?? Number.MAX_SAFE_INTEGER) - (rank.get(a) ?? Number.MAX_SAFE_INTEGER));
  const excess = cached.length - limit;
  return candidates.slice(0, Math.min(excess, candidates.length));
}
