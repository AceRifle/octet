// Recent thread search queries, persisted in localStorage (up to 8, newest first,
// deduplicated case-insensitively).

export const RECENT_SEARCHES_KEY = "octet.recentSearches.v1";

const MAX_RECENT_SEARCHES = 8;

function storage(): Storage | null {
  try {
    return typeof localStorage !== "undefined" ? localStorage : null;
  } catch {
    return null;
  }
}

function writeRecentSearches(list: readonly string[]): void {
  const store = storage();
  if (!store) return;
  try {
    if (list.length === 0) store.removeItem(RECENT_SEARCHES_KEY);
    else store.setItem(RECENT_SEARCHES_KEY, JSON.stringify(list));
  } catch {
    // Storage quota or private browsing must not interrupt search.
  }
}

export function readRecentSearches(): string[] {
  const store = storage();
  if (!store) return [];
  try {
    const raw = store.getItem(RECENT_SEARCHES_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    const out: string[] = [];
    const seen = new Set<string>();
    for (const entry of parsed) {
      if (typeof entry !== "string") continue;
      const trimmed = entry.trim();
      if (trimmed === "") continue;
      const key = trimmed.toLowerCase();
      if (seen.has(key)) continue;
      seen.add(key);
      out.push(trimmed);
      if (out.length >= MAX_RECENT_SEARCHES) break;
    }
    return out;
  } catch {
    return [];
  }
}

export function addRecentSearch(query: string): string[] {
  const trimmed = query.trim();
  const current = readRecentSearches();
  if (trimmed === "") return current;
  const key = trimmed.toLowerCase();
  const next = [trimmed, ...current.filter((entry) => entry.toLowerCase() !== key)].slice(0, MAX_RECENT_SEARCHES);
  writeRecentSearches(next);
  return next;
}

export function removeRecentSearch(query: string): string[] {
  const key = query.trim().toLowerCase();
  const next = readRecentSearches().filter((entry) => entry.toLowerCase() !== key);
  writeRecentSearches(next);
  return next;
}

export function clearRecentSearches(): void {
  writeRecentSearches([]);
}
