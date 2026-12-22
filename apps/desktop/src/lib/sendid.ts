// Stable request IDs for sending or steering a message.
//
// When a send or steer fails (the engine dropped, the network blipped, or
// Connect timed out), the draft stays in the box. Retrying the exact same
// draft reuses the same `request_id` so the engine's `repeat` journal
// deduplicates it instead of sending the message a second time. Editing the
// draft or succeeding clears the stored ID so the next intentional message
// gets a fresh one.

export type SendKind = "send" | "steer";

interface Entry {
  fingerprint: string;
  id: string;
}

const pending = new Map<string, Entry>();

function slotKey(threadKey: string, kind: SendKind): string {
  return `${kind}:${threadKey}`;
}

function fingerprintOf(text: string, attachments: readonly string[]): string {
  return JSON.stringify([text, ...attachments]);
}

function mintId(kind: SendKind): string {
  if (typeof globalThis.crypto?.randomUUID === "function") {
    return `${kind}-${globalThis.crypto.randomUUID().replace(/-/g, "")}`;
  }
  const bytes = new Uint8Array(16);
  if (typeof globalThis.crypto?.getRandomValues === "function") {
    globalThis.crypto.getRandomValues(bytes);
  } else {
    for (let i = 0; i < bytes.length; i += 1) {
      bytes[i] = Math.floor(Math.random() * 256);
    }
  }
  const hex = Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
  return `${kind}-${hex}`;
}

/**
 * Return the stable `request_id` for `(threadKey, kind, text, attachments)`.
 * Reuses the previous ID if the exact same payload is retried; mints a fresh
 * one if the payload changed or no attempt is pending.
 */
export function sendIdFor(
  threadKey: string,
  kind: SendKind,
  text: string,
  attachments: readonly string[] = [],
): string {
  const key = slotKey(threadKey, kind);
  const fingerprint = fingerprintOf(text, attachments);
  const existing = pending.get(key);
  if (existing !== undefined && existing.fingerprint === fingerprint) {
    return existing.id;
  }
  const id = mintId(kind);
  pending.set(key, { fingerprint, id });
  return id;
}

/**
 * Clear the stored `request_id` for a thread (on success, or when the user
 * edits the draft). When `kind` is omitted, clears both `send` and `steer`.
 */
export function clearSendId(threadKey: string, kind?: SendKind): void {
  if (kind !== undefined) {
    pending.delete(slotKey(threadKey, kind));
    return;
  }
  pending.delete(slotKey(threadKey, "send"));
  pending.delete(slotKey(threadKey, "steer"));
}

/** Clear all stored IDs (for tests). */
export function resetSendIds(): void {
  pending.clear();
}
