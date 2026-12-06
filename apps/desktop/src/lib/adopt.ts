// Continuing a conversation on another computer ("Continue on…"): what is
// carried over, and where it can go. Kept apart from the screens and the
// store so it can be tested. The engine there makes a new thread of it
// (`thread_adopt`), the way bringing in a chat from another program does.

import { runChoices, THIS_PC, type Machines } from "./machines";
import type { Item } from "./transcript";
import { ADOPT_MESSAGES, ADOPT_TEXT, type AdoptedMessage, type ConnectInfo } from "./types";

/** Said in the dialog before sending, when the start of the conversation does not fit. */
export const EARLIEST_LEFT_OUT = "The earliest part will be left out because this conversation is very long.";
/** Said when there is nothing to carry over. */
export const NOTHING_TO_CONTINUE = "There is nothing to continue yet: the conversation has no messages.";

/** What goes over: the messages, and whether the earliest of them had to stay behind. */
export interface Carried {
  messages: AdoptedMessage[];
  /** The earliest part was left out, so that the rest fits into one request. */
  cut: boolean;
}

const encoder = new TextEncoder();

/**
 * What the person and the AI said, in order, as the conversation shows it:
 * no tool steps, no thoughts, no notes. When it is more than one request
 * can carry (`ADOPT_MESSAGES` messages, `ADOPT_TEXT` bytes of text), the
 * newest part goes and the earliest is left out.
 */
export function carriedOf(items: readonly Item[], most = { messages: ADOPT_MESSAGES, bytes: ADOPT_TEXT }): Carried {
  const all: AdoptedMessage[] = [];
  for (const item of items) {
    if ((item.type === "user" || item.type === "assistant") && item.text.trim() !== "") {
      all.push({ role: item.type, text: item.text });
    }
  }
  let from = all.length;
  let bytes = 0;
  while (from > 0 && all.length - from < most.messages) {
    const size = encoder.encode(all[from - 1]!.text).length;
    if (bytes + size > most.bytes) break;
    bytes += size;
    from -= 1;
  }
  return { messages: all.slice(from), cut: from > 0 };
}

/** A computer a conversation can be continued on. */
export interface Destination {
  /** Its id in the Connect; `null`: this computer. */
  machine: string | null;
  name: string;
  /** What it is, in a few words, under its name. */
  detail: string;
}

/**
 * Where a conversation of a thread on `from` (`null`: this computer) can be
 * continued: this computer, and the other computers that are on and where
 * this device may do everything — each only when its Octet can (`able`).
 * Never on the computer the thread is on. `standIn`, on a phone only: the
 * name of the computer that stands in for "this computer", `null` while none does.
 */
export function destinations(
  connect: ConnectInfo | null,
  machines: Machines,
  from: string | null,
  able: (machine: string | null) => boolean,
  standIn?: string | null,
): Destination[] {
  const list: Destination[] = [];
  if (from !== null && standIn !== null && able(null)) {
    list.push(
      standIn === undefined
        ? { machine: null, name: THIS_PC, detail: "This computer" }
        : { machine: null, name: standIn, detail: "It is on" },
    );
  }
  for (const machine of runChoices(connect, machines)) {
    if (machine.id !== from && able(machine.id)) list.push({ machine: machine.id, name: machine.name, detail: "It is on" });
  }
  return list;
}
