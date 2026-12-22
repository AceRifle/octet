// The queue of messages waiting for the current step to end: what it says
// when it is held, what editing a queued message needs, and which key does
// what in the message box ("Enter steers"). Nothing here touches the screen,
// so it can be tested on its own.

/** The capability an engine lists when it holds the queue after a stop, a failure or a restart. */
export const QUEUE_HELD = "queue_held";
/** The capability an engine lists when a queued message can be changed before it goes. */
export const QUEUE_EDIT = "queue_edit";

/** Over a held queue: it does not go by itself. */
export const HELD = "Held — not sent";
/** What the button beside it does. */
export const RESUME_ABOUT = "Send the queued messages now, in order";

/** Where this window keeps "Enter steers" (this device only). */
export const ENTER_STEERS_KEY = "octet.enterSteers";
export const ENTER_STEERS_TITLE = "Enter steers";
export const ENTER_STEERS_ABOUT =
  "While the AI is working, Enter pushes your message into the running work, and Ctrl+Enter puts it in the queue instead. Off: the other way round. This device only.";

/** What a key press in the message box does with the message. */
export type EnterDoes = "send" | "steer";

/**
 * Enter and Ctrl+Enter in the message box. `send` queues while the AI is
 * working. With "Enter steers" on the two swap, and only while it works:
 * with nothing at work both send.
 */
export function enterDoes(busy: boolean, enterSteers: boolean, withCtrl: boolean): EnterDoes {
  if (!busy) return "send";
  return withCtrl === enterSteers ? "send" : "steer";
}

/** The keys named for queueing and for steering, as the buttons' titles say them. */
export function keyFor(does: EnterDoes, enterSteers: boolean): "Enter" | "Ctrl+Enter" {
  return (does === "steer") === enterSteers ? "Enter" : "Ctrl+Enter";
}

/** The key that puts the message being typed aside (and brings it back). */
export const ASIDE_KEY = "Ctrl+Shift+S";

/** The quiet line under the message box: which key does what right now. */
export function keysHint(busy: boolean, enterSteers: boolean): string {
  const keys = busy
    ? enterSteers
      ? "Enter steers · Ctrl+Enter queues"
      : "Enter queues · Ctrl+Enter steers"
    : "Enter sends";
  return `${keys} · Shift+Enter: new line · ${ASIDE_KEY}: put the message aside`;
}

/** The engine's answer to an edit, as it is shown at the message: `null` when it went through. */
export interface QueueRefusal {
  /** The queued message it was about. */
  id: number;
  text: string;
}

/**
 * Quiet wait label for a queued message: `"Waiting since 14:05"` under a minute,
 * `"Waiting since 14:05 · 3m"` after a minute, or `"Waiting since 14:05 · 1h 15m"` after an hour.
 * Returns `null` when `queuedAt` is missing or invalid.
 */
export function queuedSinceWords(queuedAt: string | null | undefined, now = Date.now()): string | null {
  if (!queuedAt) return null;
  const ts = Date.parse(queuedAt);
  if (Number.isNaN(ts)) return null;
  const at = new Date(ts);
  const hh = String(at.getHours()).padStart(2, "0");
  const mm = String(at.getMinutes()).padStart(2, "0");
  const elapsedMs = Math.max(0, now - ts);
  const totalMins = Math.floor(elapsedMs / 60_000);
  if (totalMins < 1) return `Waiting since ${hh}:${mm}`;
  if (totalMins < 60) return `Waiting since ${hh}:${mm} · ${totalMins}m`;
  const hours = Math.floor(totalMins / 60);
  const mins = totalMins % 60;
  return mins > 0 ? `Waiting since ${hh}:${mm} · ${hours}h ${mins}m` : `Waiting since ${hh}:${mm} · ${hours}h`;
}
