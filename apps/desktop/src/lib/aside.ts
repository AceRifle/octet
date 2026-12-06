// Putting the message being typed aside, to send something else first, and
// bringing it back. One per thread; it is never sent by itself. Nothing here
// touches the screen, so it can be tested on its own.

import type { Pending } from "./attachments";

/** A message put aside: its text and the files that were attached to it. */
export interface Aside {
  text: string;
  attachments: readonly Pending[];
}

/** What the key (or the button, or the chip) does now. */
export type AsideStep =
  /** The box has something and nothing is aside: it is put aside, and the box empties. */
  | "put"
  /** Something is aside and the box is empty: it comes back. */
  | "bring"
  /** Something is aside and the box has something too: asked first, then the two swap. */
  | "ask"
  /** Nothing to put aside, nothing to bring back. */
  | "nothing";

/** `box`: the message box has text (that is not only spaces) or files. */
export function asideStep(box: boolean, aside: boolean): AsideStep {
  if (aside) return box ? "ask" : "bring";
  return box ? "put" : "nothing";
}

/** Whether there is anything in a message box to put aside. */
export function hasSomething(text: string, attachments: readonly Pending[]): boolean {
  return text.trim() !== "" || attachments.length > 0;
}

/** The chip over the box while a message is aside. */
export const ASIDE_CHIP = "1 message put aside";
export const ASIDE_CHIP_ABOUT = "Bring back the message you put aside";
export const PUT_ASIDE = "Put the message aside, to send something else first";

/** The question when the box has something while a message is brought back. */
export const SWAP_TITLE = "Bring back the message you put aside?";
export const SWAP_TEXT = "What is in the box now is put aside in its place, so nothing is lost.";
export const SWAP = "Swap them";
