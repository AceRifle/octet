// What is typed in a thread's message box but not sent, kept outside the
// screens (and outside the store, which puts text in from outside too: the
// "Let the AI sort it out" of a project's threads). `dictation.ts` takes a
// deleted thread's text away; the message box listens for text added here.
// Drafts are persisted to localStorage with timestamps so app updates, reloads,
// and cross-device Connect sync (newest timestamp wins) preserve unfinished typing.

import type { ThreadDraft } from "./types";

export const UNSENT_STORAGE_KEY = "octet.unsent.v1";

const MAX_STORED_THREADS = 200;
const MAX_STORED_BYTES = 128 * 1024;
const SAVE_DEBOUNCE_MS = 250;

export interface DraftEntry {
  text: string;
  updatedAt: number;
}

/** What was typed but not sent, per thread, kept while moving between threads. */
export const unsent = new Map<string, string>();

/** Last-edited timestamp (ms since epoch) for each key in `unsent`. */
const unsentUpdatedAt = new Map<string, number>();

/** Message boxes on screen that want to hear when their text is added to from outside. */
export const boxes = new Set<(thread: string) => void>();

let saveTimer: ReturnType<typeof setTimeout> | null = null;

function storage(): Storage | null {
  try {
    return typeof localStorage !== "undefined" ? localStorage : null;
  } catch {
    return null;
  }
}

function scheduleSave(): void {
  if (saveTimer !== null) clearTimeout(saveTimer);
  saveTimer = setTimeout(() => {
    saveTimer = null;
    flushUnsent();
  }, SAVE_DEBOUNCE_MS);
}

/** Read a thread's local draft together with its last-edited timestamp, or null when empty. */
export function getUnsentEntry(key: string): DraftEntry | null {
  const text = unsent.get(key);
  if (text === undefined || text === "") return null;
  return { text, updatedAt: unsentUpdatedAt.get(key) ?? 0 };
}

/**
 * Pure conflict-resolution helper for cross-device draft sync (newest timestamp wins).
 *
 * - `remote === null`: remote snapshot has no draft; keep any non-empty local draft
 *   (so offline typing is never wiped on reconnect).
 * - `remote.text === ""`: remote explicitly cleared the draft at `remote.updated_at`;
 *   clears local only when `remoteTs > local.updatedAt`.
 * - Otherwise: `remoteTs > local.updatedAt` takes remote; `local.updatedAt > remoteTs`
 *   keeps local; matching text returns `"same"`.
 */
export function mergeDraft(
  local: DraftEntry | null,
  remote: ThreadDraft | null,
): { entry: DraftEntry | null; source: "local" | "remote" | "same" } {
  const normLocal = local !== null && local.text !== "" ? local : null;
  if (remote === null) {
    if (normLocal === null) return { entry: null, source: "same" };
    return { entry: normLocal, source: "local" };
  }

  const remoteTs = Date.parse(remote.updated_at);
  if (!Number.isFinite(remoteTs)) {
    return normLocal !== null ? { entry: normLocal, source: "local" } : { entry: null, source: "same" };
  }

  if (remote.text === "") {
    if (normLocal === null) return { entry: null, source: "same" };
    if (remoteTs > normLocal.updatedAt) return { entry: null, source: "remote" };
    return { entry: normLocal, source: "local" };
  }

  if (normLocal === null) {
    return { entry: { text: remote.text, updatedAt: remoteTs }, source: "remote" };
  }

  if (normLocal.text === remote.text) {
    return {
      entry: { text: normLocal.text, updatedAt: Math.max(normLocal.updatedAt, remoteTs) },
      source: "same",
    };
  }

  if (remoteTs > normLocal.updatedAt) {
    return { entry: { text: remote.text, updatedAt: remoteTs }, source: "remote" };
  }
  if (normLocal.updatedAt > remoteTs) {
    return { entry: normLocal, source: "local" };
  }
  return { entry: normLocal, source: "same" };
}

/** Apply an incoming remote draft using `mergeDraft` and notify open message boxes if remote wins. */
export function applyRemoteDraft(
  key: string,
  remote: ThreadDraft | null,
): { entry: DraftEntry | null; source: "local" | "remote" | "same" } {
  const result = mergeDraft(getUnsentEntry(key), remote);
  if (result.source === "remote") {
    if (result.entry === null) {
      deleteUnsent(key);
    } else {
      unsent.delete(key);
      unsent.set(key, result.entry.text);
      unsentUpdatedAt.set(key, result.entry.updatedAt);
      scheduleSave();
      for (const tell of boxes) tell(key);
    }
  } else if (result.source === "same" && result.entry !== null) {
    unsentUpdatedAt.set(key, result.entry.updatedAt);
  }
  return result;
}

/** Write all non-empty drafts to localStorage immediately (bounded to 200 threads / 128 KiB). */
export function flushUnsent(): void {
  if (saveTimer !== null) {
    clearTimeout(saveTimer);
    saveTimer = null;
  }
  const store = storage();
  if (!store) return;

  try {
    const entries = [...unsent.entries()].filter(([, value]) => value !== "");
    if (entries.length === 0) {
      store.removeItem(UNSENT_STORAGE_KEY);
      return;
    }

    // Keep the most recently updated drafts within both entry-count and size caps.
    const selected: Array<[string, DraftEntry]> = [];
    let approxBytes = 2; // "{}"
    for (let i = entries.length - 1; i >= 0 && selected.length < MAX_STORED_THREADS; i--) {
      const [key, text] = entries[i]!;
      const entry: DraftEntry = { text, updatedAt: unsentUpdatedAt.get(key) ?? Date.now() };
      const pairSize = JSON.stringify(key).length + JSON.stringify(entry).length + 2; // `:` + `,`
      if (approxBytes + pairSize > MAX_STORED_BYTES) continue;
      selected.push([key, entry]);
      approxBytes += pairSize;
    }

    if (selected.length === 0) {
      store.removeItem(UNSENT_STORAGE_KEY);
      return;
    }

    selected.reverse();
    const record: Record<string, DraftEntry> = {};
    for (const [key, entry] of selected) record[key] = entry;
    const json = JSON.stringify(record);
    if (json.length <= MAX_STORED_BYTES) {
      store.setItem(UNSENT_STORAGE_KEY, json);
    }
  } catch {
    // Private browsing or storage quota errors must never interrupt typing.
  }
}

/** Restore persisted drafts from localStorage into the in-memory map (supporting legacy plain strings). */
export function hydrateUnsent(): void {
  const store = storage();
  if (!store) return;
  try {
    const raw = store.getItem(UNSENT_STORAGE_KEY);
    if (!raw) return;
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) return;
    for (const [key, value] of Object.entries(parsed as Record<string, unknown>)) {
      if (unsent.has(key)) continue;
      if (typeof value === "string" && value !== "") {
        // Backward compatibility with legacy B11 plain-string entries.
        unsent.set(key, value);
        unsentUpdatedAt.set(key, 0);
      } else if (typeof value === "object" && value !== null) {
        const candidate = value as { text?: unknown; updatedAt?: unknown };
        if (typeof candidate.text === "string" && candidate.text !== "") {
          unsent.set(key, candidate.text);
          const ts =
            typeof candidate.updatedAt === "number" && Number.isFinite(candidate.updatedAt)
              ? candidate.updatedAt
              : 0;
          unsentUpdatedAt.set(key, ts);
        }
      }
    }
  } catch {
    // Ignore malformed or inaccessible storage.
  }
}

/** Set or clear a thread's unsent draft and schedule persistence. */
export function setUnsent(key: string, text: string, updatedAt = Date.now()): void {
  if (text === "") {
    deleteUnsent(key);
    return;
  }
  // Re-insert so Map order tracks recency for eviction.
  unsent.delete(key);
  unsent.set(key, text);
  unsentUpdatedAt.set(key, updatedAt);
  scheduleSave();
}

/** Remove a thread's unsent draft and schedule persistence. */
export function deleteUnsent(key: string): void {
  const removed = unsent.delete(key);
  unsentUpdatedAt.delete(key);
  scheduleSave();
  if (removed) {
    for (const tell of boxes) tell(key);
  }
}

/** Move a draft from one key to another (e.g. from "new" to a newly created thread id). */
export function moveUnsent(from: string, to: string): void {
  if (from === to) return;
  const text = unsent.get(from);
  if (text === undefined || text === "") return;
  const updatedAt = unsentUpdatedAt.get(from) ?? Date.now();
  unsent.delete(from);
  unsentUpdatedAt.delete(from);
  unsent.delete(to);
  unsent.set(to, text);
  unsentUpdatedAt.set(to, updatedAt);
  scheduleSave();
  for (const tell of boxes) {
    tell(from);
    tell(to);
  }
}

/**
 * Add text to what is typed in a thread's message box, after whatever is
 * already there (on a line of its own). Nothing is sent: the person sends it
 * when they are ready.
 */
export function addToUnsent(thread: string, text: string): void {
  const before = unsent.get(thread) ?? "";
  setUnsent(thread, before === "" || before.endsWith("\n") ? before + text : `${before}\n${text}`);
  for (const tell of boxes) tell(thread);
}

hydrateUnsent();

if (typeof window !== "undefined" && typeof window.addEventListener === "function") {
  window.addEventListener("beforeunload", flushUnsent);
  window.addEventListener("pagehide", flushUnsent);
}
