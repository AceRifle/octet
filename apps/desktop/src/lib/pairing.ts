// Settings → Connect → Add a device, without the screen: who is offered it,
// the steps of the dialog, the QR code as an SVG path, and the words. The
// pairing link lives in the dialog's own state while it is shown and nowhere
// else: not in the store, not in a file; closing the dialog drops it.

import type { ConnectDevice, ConnectInfo, ConnectPairing } from "./types";

/** The light border round a QR code that a scanner needs, in squares (`octet_connect::qr::QUIET`). */
export const QUIET = 4;
/** How large the code is drawn, in pixels. */
export const CODE_PIXELS = 240;

/** Only a device that may do everything adds devices (Connect refuses the others). */
export function mayAddDevice(connect: ConnectInfo | null): boolean {
  return connect !== null && connect.joined !== null && connect.rights === "everything";
}

/** The two kinds of device a link can be for, in the words the page uses for them. */
export const KINDS: { look: boolean; label: string; about: string }[] = [
  {
    look: false,
    label: "May do everything",
    about: "It can start, answer and change threads on your computers, and add or remove devices.",
  },
  { look: true, label: "May only look", about: "It can read the threads and changes on your computers, and change nothing." },
];

export const ON_PHONE = "On your phone: open Octet and point it at this code.";
export const ON_COMPUTER = "On another computer: open Octet → Settings → Connect, and paste the link there.";
export const RAN_OUT = "This code is not good any more. Make another one if you still need it.";

/** How long a link works, in a sentence. */
export function lastingWords(minutes: number | null): string {
  if (minutes === null) return "It works once, for a few minutes.";
  return `It works once, for ${minutes} ${minutes === 1 ? "minute" : "minutes"}.`;
}

/** What is said when a device has come in with the link. */
export function joinedWords(name: string, look: boolean): string {
  return look ? `${name} has joined your Connect. It may only look.` : `${name} has joined your Connect.`;
}

/** How wide and high the code is with its border, in squares. */
export function codeSize(squares: boolean[][]): number {
  return squares.length + 2 * QUIET;
}

/**
 * The dark squares as one SVG path in the code's own units (one square is 1,
 * the border included): each run of dark squares in a row is one rectangle.
 * Drawn black on a white square of `codeSize`, whatever the app's colours.
 */
export function codePath(squares: boolean[][]): string {
  const parts: string[] = [];
  squares.forEach((row, y) => {
    let x = 0;
    while (x < row.length) {
      if (!row[x]) {
        x += 1;
        continue;
      }
      const from = x;
      while (x < row.length && row[x]) x += 1;
      const run = x - from;
      parts.push(`M${from + QUIET} ${y + QUIET}h${run}v1h-${run}z`);
    }
  });
  return parts.join("");
}

/** The dialog's steps. Only `shown` holds a link. */
export type Adding =
  /** Choosing what the new device may do. */
  | { step: "choose"; look: boolean; problem: string | null }
  /** Connect is being asked for a link. */
  | { step: "making"; look: boolean }
  /** The code and the link, until `until` (this computer's clock; `null`: not known). `known`: the devices before. */
  | { step: "shown"; look: boolean; pairing: ConnectPairing; known: string[]; until: number | null }
  /** A device came in with it. */
  | { step: "joined"; look: boolean; name: string }
  /** It is not good any more. */
  | { step: "over"; look: boolean };

/** Where the dialog starts. */
export const START: Adding = { step: "choose", look: false, problem: null };

export function choose(adding: Adding, look: boolean): Adding {
  return adding.step === "choose" ? { ...adding, look, problem: null } : adding;
}

/** Asking Connect for a link (also *Make another*: the link that was shown is dropped). */
export function making(adding: Adding): Adding {
  return { step: "making", look: adding.look };
}

/** Connect gave a link; `devices` were there before it was asked for. */
export function made(adding: Adding, pairing: ConnectPairing, devices: ConnectDevice[], now: number): Adding {
  if (adding.step !== "making") return adding;
  const until = pairing.minutes === null ? null : now + pairing.minutes * 60_000;
  return { step: "shown", look: adding.look, pairing, known: devices.map((device) => device.id), until };
}

/** Connect gave no link: back to the choice, with its sentence. */
export function failed(adding: Adding, problem: string): Adding {
  return adding.step === "making" ? { step: "choose", look: adding.look, problem } : adding;
}

/**
 * The devices as Connect lists them now: one that was not there before has
 * come in with the link (one that still waits to be let in has not, yet).
 */
export function seen(adding: Adding, devices: ConnectDevice[]): Adding {
  if (adding.step !== "shown") return adding;
  const come = devices.find((device) => !adding.known.includes(device.id) && device.waiting == null);
  return come === undefined ? adding : { step: "joined", look: adding.look, name: come.name };
}

/** The time now: a link whose time is up is not shown any more. */
export function ticked(adding: Adding, now: number): Adding {
  if (adding.step !== "shown" || adding.until === null || now < adding.until) return adding;
  return { step: "over", look: adding.look };
}

/** Copy the link that is shown; `false` when none is, or the clipboard said no. */
export async function copyLink(adding: Adding, clipboard: Pick<Clipboard, "writeText">): Promise<boolean> {
  if (adding.step !== "shown") return false;
  try {
    await clipboard.writeText(adding.pairing.link);
    return true;
  } catch {
    return false;
  }
}
