// Letting devices into Connect, without the screen: the words of a device
// that waits, of the dialog that lets one in, of how new devices come in, and
// which request the dialog shows. The same words on the computer and on the
// phone. A device is "let in" or "refused", never "approved".

import type { ConnectAsking, ConnectDevice, ConnectGate, ConnectInfo } from "./types";

// ───────────────────────── a device that waits ─────────────────────────

export const WAITING_TITLE = "Waiting to be let in";
export const WAITING_CHECK = "Check that the device you let it in from shows this same code.";
/** Its line to Connect is down meanwhile: it goes on waiting once it is back. */
export const WAITING_NOT_REACHED = "Connect cannot be reached right now. Octet keeps trying, and goes on waiting.";
export const WAITING_CANCEL = "Cancel";

/** This device has joined and waits to be let in: its code, else `null`. */
export function waitingCode(connect: ConnectInfo | null): string | null {
  if (connect === null || connect.joined === null) return null;
  return connect.code ?? null;
}

/** Connect's sentence, once this device waited and was not let in; `null` otherwise. */
export function refusedWords(connect: ConnectInfo | null): string | null {
  if (connect === null || connect.joined !== null) return null;
  return connect.refused ?? null;
}

/**
 * A code as a screen reader reads it: letter by letter, a pause at the dash
 * (`K7QM-2XFD` → `K 7 Q M, 2 X F D`).
 */
export function spokenCode(code: string): string {
  return code
    .split("-")
    .map((part) => part.split("").join(" "))
    .join(", ");
}

// ───────────────────────── letting one in ─────────────────────────

export const LET_IN = "Let in";
export const REFUSE = "Refuse";

/** The dialog's title: who wants what. */
export function askTitle(asking: Pick<ConnectAsking, "name" | "already_in">): string {
  return asking.already_in === true ? `${asking.name} wants to be let do everything` : `${asking.name} wants to come in`;
}

/** What it is, and what it asks for. */
export function askWhat(asking: Pick<ConnectAsking, "machine" | "rights" | "already_in">): string {
  const kind = asking.machine ? "a computer that runs threads" : "a window onto your computers";
  if (asking.already_in === true) return `It is ${kind}, in your Connect already, and may only look. It asks to do everything.`;
  return asking.rights === "look" ? `It is ${kind}, and asks only to look.` : `It is ${kind}, and asks to do everything.`;
}

/** The code line, as it is shown. */
export function askCode(code: string): string {
  return `Its code: ${code}. Let it in only if that device shows this same code.`;
}

/** The app's notification while the window is not in front. */
export function askNotice(asking: Pick<ConnectAsking, "name" | "already_in">): string {
  return asking.already_in === true ? `${asking.name} wants to be let do everything.` : `${asking.name} wants to come in.`;
}

/** One request, kept apart from a later one of the same device (it asks again with a new code). */
export function askKey(asking: Pick<ConnectAsking, "device" | "code">): string {
  return `${asking.device}|${asking.code}`;
}

/** The requests of this device's Connect: none for a device that may only look, or an older Connect. */
export function asksOf(connect: ConnectInfo | null): ConnectAsking[] {
  if (connect === null || connect.joined === null || connect.rights !== "everything") return [];
  return connect.asking ?? [];
}

/**
 * The request the dialog shows: the first one that asked and was not put
 * aside with Escape. One at a time; the next one once it is decided.
 */
export function shownAsk(asking: readonly ConnectAsking[], aside: readonly string[]): ConnectAsking | null {
  return asking.find((one) => !aside.includes(askKey(one))) ?? null;
}

/**
 * The request the dialog over the app shows now: none before the page is
 * ready, and none while *Add a device* is open (it shows the request itself).
 */
export function dialogAsk(view: {
  phase: string;
  connect: ConnectInfo | null;
  askAside: readonly string[];
  pairingOpen: boolean;
}): ConnectAsking | null {
  if (view.pairingOpen || view.phase !== "ready") return null;
  return shownAsk(asksOf(view.connect), view.askAside);
}

/** The requests that came since `before`: each one is told once, in a notification. */
export function newAsks(before: readonly ConnectAsking[], now: readonly ConnectAsking[]): ConnectAsking[] {
  const known = new Set(before.map(askKey));
  return now.filter((one) => !known.has(askKey(one)));
}

/** What was put aside, without what does not ask any more. */
export function asideStill(aside: readonly string[], asking: readonly ConnectAsking[]): string[] {
  const now = new Set(asking.map(askKey));
  return aside.filter((key) => now.has(key));
}

/** A device of the list as a request: the same words and buttons as the dialog. */
export function deviceAsks(device: ConnectDevice): ConnectAsking | null {
  if (device.waiting == null) return null;
  return {
    device: device.id,
    name: device.name,
    machine: device.machine,
    rights: device.waiting.rights,
    code: device.waiting.code,
    since: device.waiting.since,
    already_in: device.waiting.already_in,
  };
}

/** The devices, those that wait to be let in first (the one that asked first first), the rest as they were. */
export function waitingFirst(devices: readonly ConnectDevice[]): ConnectDevice[] {
  const waiting = devices
    .filter((device) => device.waiting != null)
    .sort((a, b) => Date.parse(a.waiting!.since) - Date.parse(b.waiting!.since));
  return [...waiting, ...devices.filter((device) => device.waiting == null)];
}

// ───────────────────────── how new devices come in ─────────────────────────

export const ALWAYS_LET_IN = "Connect is on a public address, so new devices always have to be let in.";
export const HAVE_TO_BE_LET_IN = "New devices have to be let in after they use their pairing link.";
export const IN_AT_ONCE = "New devices are in as soon as they use their pairing link.";

/** How new devices come in, in a sentence; `null` when it is not known here. */
export function gateWords(gate: ConnectGate | null): string | null {
  if (gate === null) return null;
  if (gate.public === true) return ALWAYS_LET_IN;
  if (gate.approval === true) return HAVE_TO_BE_LET_IN;
  if (gate.approval === false) return IN_AT_ONCE;
  return null;
}

const twoDigits = (value: number) => String(value).padStart(2, "0");
const shortDateFormatter = new Intl.DateTimeFormat("en-US", { month: "short", day: "numeric" });

/** A time of the last day: `14:02` today, `Nov 23, 14:02` another day. */
export function shortTime(when: string, now = Date.now()): string {
  const at = new Date(when);
  const today = new Date(now);
  const time = `${twoDigits(at.getHours())}:${twoDigits(at.getMinutes())}`;
  const sameDay =
    at.getFullYear() === today.getFullYear() && at.getMonth() === today.getMonth() && at.getDate() === today.getDate();
  if (sameDay) return time;
  return `${shortDateFormatter.format(at)}, ${time}`;
}

/** The refused tries of the last day; `null` when there were none, or they are not known here. */
export function triesWords(gate: ConnectGate | null, now = Date.now()): string | null {
  const tries = gate?.tries ?? null;
  if (tries === null || !(tries.day > 0)) return null;
  const count = `Refused tries in the last day: ${tries.day}`;
  if (tries.last == null || Number.isNaN(Date.parse(tries.last))) return count;
  const from = tries.from == null || tries.from === "" ? "" : ` from ${tries.from}`;
  return `${count} (the last one ${shortTime(tries.last, now)}${from})`;
}
