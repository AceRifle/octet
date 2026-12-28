// Carrying on by itself (capability `carry_on`; docs/protocols.md, "Carrying
// on by itself"): the words of the card at the end of a waiting thread, of its
// mark in the lists, of Octet's own message, and of the two settings. Kept
// apart from the screens so that they can be tested. The engine's own
// sentence (`waiting.message`) is always the card's text; the page only adds
// when, and how many tries.

import type { Account, ErrorKind, LongestWait, Settings, ThreadMeta, Waiting, WaitReason } from "./types";

/** The capability an engine lists when it can carry on by itself. */
export const CARRY_ON = "carry_on";

/** The capability an engine lists when a waiting thread can toggle automatic continuation. */
export const WAIT_AUTO_CONTINUE = "wait_auto_continue";

/** Whether a wait carries on automatically when it ends (missing from older engines: true). */
export function autoContinueOf(waiting: Pick<Waiting, "auto_continue">): boolean {
  return waiting.auto_continue !== false;
}

/** The capability an engine lists when a signed-out thread holds messages and carries on after sign-in. */
export const THREAD_SIGN_IN = "thread_sign_in";

/** How many times Octet carries on by itself since the person's last message. */
export const MOST_TRIES = 4;

/** The thread's wait, when there is one to show: only from an engine that lists the capability. */
export function waitingOf(meta: Pick<ThreadMeta, "waiting" | "archived">, capable: boolean): Waiting | null {
  if (!capable || meta.archived) return null;
  const waiting = meta.waiting;
  if (waiting === null || waiting === undefined || typeof waiting !== "object") return null;
  return waiting;
}

const pad = (value: number) => String(value).padStart(2, "0");
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const plural = (count: number, one: string) => `${count} ${one}${count === 1 ? "" : "s"}`;

/** The clock time of a moment, the way a person says it: "14:05", "tomorrow 09:10", "26 Nov 14:05" (this computer's time). */
export function clockWords(at: string, now = Date.now()): string {
  const when = new Date(at);
  if (Number.isNaN(when.getTime())) return "";
  const time = `${pad(when.getHours())}:${pad(when.getMinutes())}`;
  const day = (date: Date) => `${date.getFullYear()}-${date.getMonth()}-${date.getDate()}`;
  const today = new Date(now);
  const tomorrow = new Date(now);
  tomorrow.setDate(tomorrow.getDate() + 1);
  if (day(when) === day(today)) return time;
  if (day(when) === day(tomorrow)) return `tomorrow ${time}`;
  const year = when.getFullYear() === today.getFullYear() ? "" : ` ${when.getFullYear()}`;
  return `${when.getDate()} ${MONTHS[when.getMonth()]}${year} ${time}`;
}

/** How long until a moment: "in 45 seconds", "in 12 minutes", "in 2 hours 5 minutes"; `null` once it has come. */
export function countdownWords(at: string, now = Date.now()): string | null {
  const left = Date.parse(at) - now;
  if (Number.isNaN(left)) return null;
  const seconds = Math.ceil(left / 1000);
  if (seconds <= 0) return null;
  if (seconds < 60) return `in ${plural(seconds, "second")}`;
  const minutes = Math.max(1, Math.round(seconds / 60));
  if (minutes < 60) return `in ${plural(minutes, "minute")}`;
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  return rest === 0 ? `in ${plural(hours, "hour")}` : `in ${plural(hours, "hour")} ${plural(rest, "minute")}`;
}

/** How often the card's countdown is worked out again: every second in the last two minutes, else every fifteen. */
export function countdownEvery(at: string | null | undefined, now = Date.now()): number | null {
  if (at === null || at === undefined) return null;
  const left = Date.parse(at) - now;
  if (Number.isNaN(left)) return null;
  return left < 120_000 ? 1000 : 15_000;
}

/** Said when the engine gave no sentence of its own (it always does; this is for one that did not). */
const OWN_SENTENCE: Record<string, string> = {
  limit: "Octet will carry on by itself when the limit resets.",
  overloaded: "The service is busy. Octet will try again by itself.",
  offline: "Octet cannot reach the service. It will carry on when the connection is back.",
  signed_out: "Signed out. Sign in again to carry on.",
};

/** What the card at the end of a waiting thread says. */
export interface WaitCard {
  /** A few words over it. */
  title: string;
  /** The engine's own sentence. */
  text: string;
  /** When it carries on: "In 12 minutes, at 14:05", "Any moment now", "Waiting for the connection". */
  when: string;
  /** "Try 2 of 4", from the second try on; `null` on the first. */
  tries: string | null;
}

export function waitCard(waiting: Waiting, now = Date.now()): WaitCard {
  const said = typeof waiting.message === "string" ? waiting.message.trim() : "";
  if (waiting.reason === "signed_out") {
    const text = said !== "" ? said : OWN_SENTENCE.signed_out!;
    return { title: "Signed out", text, when: "Waiting for sign-in", tries: null };
  }
  const title =
    waiting.reason === "offline"
      ? "Waiting for the connection"
      : waiting.reason === "overloaded"
        ? "Waiting for the service"
        : "Waiting for the limit to reset";
  const auto = autoContinueOf(waiting);
  let text: string;
  if (auto) {
    text = said !== "" ? said : (OWN_SENTENCE[waiting.reason] ?? OWN_SENTENCE.limit!);
  } else if (waiting.reason === "overloaded") {
    text = "The service was busy. Octet will not try again automatically.";
  } else if (waiting.reason === "offline") {
    text = "The service could not be reached. Octet will not continue automatically.";
  } else {
    const until = waiting.until ?? null;
    const hasFutureUntil = until !== null && countdownWords(until, now) !== null;
    text = hasFutureUntil
      ? `The limit resets at ${clockWords(until, now)}. Octet will not continue automatically.`
      : "Octet will not continue automatically. Send a message or press Continue now when you are ready.";
  }
  return { title, text, when: whenWords(waiting, now), tries: triesWords(waiting.attempt) };
}

/** When it carries on, for the card. */
export function whenWords(
  waiting: Pick<Waiting, "until" | "auto_continue"> & { reason?: WaitReason },
  now = Date.now(),
): string {
  const auto = autoContinueOf(waiting);
  const until = waiting.until ?? null;
  if (until === null || Number.isNaN(Date.parse(until))) {
    return auto ? "Waiting for the connection" : "Ready when you are";
  }
  const countdown = countdownWords(until, now);
  if (countdown === null) {
    if (auto) return "Any moment now";
    return waiting.reason === "limit" ? "Limit reset — ready when you are" : "Ready when you are";
  }
  return `${countdown[0]!.toUpperCase()}${countdown.slice(1)}, at ${clockWords(until, now)}`;
}

/** "Try 2 of 4" from the second time on. */
export function triesWords(attempt: number | null | undefined): string | null {
  if (typeof attempt !== "number" || !Number.isFinite(attempt) || attempt < 2) return null;
  return `Try ${Math.min(Math.floor(attempt), MOST_TRIES)} of ${MOST_TRIES}`;
}

/** The quiet words of a waiting thread in the lists: "waiting until 14:05", "waiting for the connection", "signed out". */
export function rowWords(
  waiting: Pick<Waiting, "until" | "auto_continue"> & { reason?: WaitReason },
  now = Date.now(),
): string {
  if (waiting.reason === "signed_out") return "signed out";
  const until = waiting.until ?? null;
  if (until === null || Number.isNaN(Date.parse(until))) return "waiting for the connection";
  if (!autoContinueOf(waiting) && Date.parse(until) <= now) {
    return waiting.reason === "limit" ? "limit reset" : "ready to continue";
  }
  return `waiting until ${clockWords(until, now)}`;
}

/** A thread that needs its subscription account signed in again. */
export interface ThreadSignInNeed {
  accountId: string;
  provider: string;
  label: string;
  waiting: Waiting | null;
}

/**
 * Whether this thread should show the in-thread *Sign in again* card:
 * either `meta.waiting?.reason === "signed_out"` or its subscription account
 * is marked `signed_out` (and the thread is not archived, on an engine that
 * supports `thread_sign_in` or `sign_in_again`).
 */
export function threadNeedsSignIn(
  meta: Pick<ThreadMeta, "archived" | "waiting" | "account" | "target">,
  accounts: readonly Pick<Account, "id" | "provider" | "kind" | "label" | "signed_out">[],
  capabilities: readonly string[] | ReadonlySet<string> | null | undefined,
): ThreadSignInNeed | null {
  if (meta.archived || capabilities == null) return null;
  const has = (name: string) =>
    capabilities instanceof Set ? capabilities.has(name) : Array.isArray(capabilities) && capabilities.includes(name);
  if (!has(THREAD_SIGN_IN) && !has("sign_in_again")) return null;
  const account =
    (meta.account != null ? accounts.find((entry) => entry.id === meta.account) : undefined) ??
    accounts.find((entry) => entry.provider === meta.target.provider && entry.kind === "subscription");
  if (account === undefined || account.kind !== "subscription") return null;
  const waiting = meta.waiting?.reason === "signed_out" ? meta.waiting : null;
  if (waiting !== null) {
    return { accountId: account.id, provider: account.provider, label: account.label, waiting };
  }
  if (account.signed_out === true) {
    return { accountId: account.id, provider: account.provider, label: account.label, waiting: null };
  }
  return null;
}

/** Which mark a thread's row gets, in the order they win: a waiting thread is never shown as failed. */
export type RowMark = "running" | "asks" | "input" | "waiting" | "failed" | "unread" | null;

/**
 * `asking`: the AI's question with choices waits for an answer (capability
 * `questions`): the status is `waiting_approval` as for an OK, and the
 * thread's `asks_question` (or its open question, where its history is here)
 * tells the two apart ("Input", not "Approval"; the store's `asksQuestion`).
 */
export function rowMark(
  meta: Pick<ThreadMeta, "status">,
  waiting: Waiting | null,
  unread: boolean,
  asking = false,
): RowMark {
  if (meta.status === "running") return "running";
  if (meta.status === "waiting_approval") return asking ? "input" : "asks";
  if (waiting !== null) return "waiting";
  if (meta.status === "error") return "failed";
  return unread ? "unread" : null;
}

/** The threads to look at, without those that wait to carry on (they are not done, and nothing is wrong). */
export function notWaiting<T extends { meta: Pick<ThreadMeta, "id" | "waiting" | "archived"> }>(
  threads: readonly T[],
  capable: (thread: string) => boolean,
): T[] {
  return threads.filter((thread) => waitingOf(thread.meta, capable(thread.meta.id)) === null);
}

/** How Octet's own message, and a queued one, is marked: it was not the person who sent it. */
export const BY_OCTET = "Octet · carried on by itself";

/** A few words over a failed turn of the new kinds; `null`: the error's own sentence says it (a limit, too, lasting or not). */
export function failureTitle(kind: ErrorKind): string | null {
  if (kind === "overloaded") return "The service is busy";
  if (kind === "offline") return "The service could not be reached";
  return null;
}

// ───────────────────────── the two settings ─────────────────────────

export const WAIT_TITLE = "Carry on by itself after a limit or a lost connection";
export const WAIT_ABOUT =
  "When a thread stops because a limit was reached, the service was busy or the connection was lost, Octet waits and then carries on by itself: when the limit resets, the service answers again or the connection is back. At most four times since your last message.";

export const LONGEST_TITLE = "Longest wait";
export const LONGEST_ABOUT = "A limit that resets later than this is not waited for; the thread says so.";

export const LONGEST_CHOICES: readonly { value: LongestWait; label: string }[] = [
  { value: "six_hours", label: "6 hours" },
  { value: "one_day", label: "24 hours" },
  { value: "no_limit", label: "No limit" },
];

/** Whether Octet waits: an engine from before it, or a setting it never wrote, counts as on. */
export function waitOn(settings: Pick<Settings, "wait_for_reset"> | null): boolean {
  return settings?.wait_for_reset !== false;
}

/** The longest wait; missing, a day. */
export function longestOf(settings: Pick<Settings, "longest_wait"> | null): LongestWait {
  const value = settings?.longest_wait;
  return LONGEST_CHOICES.some((choice) => choice.value === value) ? value! : "one_day";
}
