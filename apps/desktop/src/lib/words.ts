// The one place that decides what the page calls the computer whose engine it
// shows first. On a computer that is the computer itself ("This PC", "this
// computer"): every sentence stays exactly as it is written. In the phone app
// it is the machine that stands in (`phone.ts`), and it is called by its name:
// nothing a person reads there says "this computer" or "This PC" about it.

import { THIS_PC } from "./machines";
import { onPhone } from "./phone";

/** What the phone calls the place it shows while none of the computers is on. */
export const NONE_NAME = "your computers";

/** Where the phone itself is meant. */
export const THIS_PHONE = "this phone";

/**
 * A sentence as the page says it: on a computer as it is written, on a phone
 * with "this computer" and "This PC" replaced by the name of the machine
 * that stands in.
 */
export function sayAbout(name: string, text: string): string {
  if (!onPhone()) return text;
  return text
    .replace(/\b[Tt]his computer's\b/g, `${name}'s`)
    .replace(/\b[Tt]his computer\b/g, name)
    .replace(/\b[Tt]his PC\b/g, name);
}

/** The name of the machine that stands in, as the store last moved it (for sentences made outside a screen). */
let hereNow = NONE_NAME;

/** The store says which machine stands in now (`null`: none). */
export function standsInNow(name: string | null): void {
  hereNow = name ?? NONE_NAME;
}

/** `sayAbout` with the machine that stands in now: for the sentences the lists and helpers make. */
export function sayHere(text: string): string {
  return sayAbout(hereNow, text);
}

/** What a device of the Connect is called when it is the one this window runs on. */
export function ownDeviceName(): string {
  return onPhone() ? THIS_PHONE : "this computer";
}

/** The name of the computer itself in lists and pickers: "This PC" on a computer, the stand-in's name on a phone. */
export function hereLabel(name: string): string {
  return onPhone() ? name : THIS_PC;
}
