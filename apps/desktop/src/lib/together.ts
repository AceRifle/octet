// The list on a phone, as it fills and while it is connected: without the
// screen, so the rules can be tested.
//
// - A list does not jump at the start. Each computer's threads already arrive
//   in one piece (`machineUp`, `refresh`); on top of that, the computers that
//   answer within `TOGETHER_MS` of the first one appear together. One that
//   answers later appears when it answers, in one piece. Once the start is
//   over it is over: reconnecting never hides what is listed.
// - "Connected" and "up to date" are said apart, in one small line at the top
//   of the list.

import { NONE_ON, PHONE_TRYING } from "./phone";

/** How long after the first computer has answered the list waits at the start for the others. */
export const TOGETHER_MS = 2000;

/** While the list waits at the start (nothing of it is shown yet). */
export const GETTING_THREADS = "Getting your threads…";
/** Connected, and every list that was asked for is in. */
export const UP_TO_DATE = "Connected · up to date";
/** Connected, and a list is still on its way. */
export const CATCHING_UP = "Connected · catching up…";

/** A place threads come from: the machine that stands in (`""`), or another computer, by its id. */
export interface Source {
  id: string;
  /** Its threads are in. */
  answered: boolean;
}

export interface Held {
  /** Nothing of the list is shown yet. */
  holding: boolean;
  /** When to look again (the wait ends by itself then), `null`: no need. */
  wakeAt: number | null;
}

export const NOT_HELD: Held = { holding: false, wakeAt: null };

/**
 * The start of the list, for the life of the page: it is held until every
 * place that was asked has answered, or until `TOGETHER_MS` after the first
 * answer, whichever comes first; never again after that.
 */
export class Together {
  private firstAnswer: number | null = null;
  private over = false;

  /** `expected`: the places that are reached right now (each is asked, and answers in one piece). */
  see(expected: readonly Source[], now: number): Held {
    if (this.over) return NOT_HELD;
    if (expected.some((source) => source.answered)) this.firstAnswer ??= now;
    // Nothing has answered: there is nothing to show yet, and the wait has not begun.
    if (this.firstAnswer === null) return { holding: true, wakeAt: null };
    const until = this.firstAnswer + TOGETHER_MS;
    if (expected.every((source) => source.answered) || now >= until) {
      this.over = true;
      return NOT_HELD;
    }
    return { holding: true, wakeAt: until };
  }
}

/** What the line at the top of the list says, and what stands before it: a spinner, a dot for all is well, or a grey one. */
export interface LineSaid {
  text: string;
  mark: "busy" | "ok" | "away";
}

export interface LineFacts {
  /** The phone has joined and is not connected to Connect (Octet keeps trying). */
  trying: boolean;
  /** Connected, and none of the person's computers is on. */
  noneOn: boolean;
  /** Connected, and something is still on its way: the stand-in's lists, another computer's, or the start of the list. */
  catchingUp: boolean;
  /**
   * The screen shows the page's banner beside the list (a wide screen): the
   * two sentences the banner says are not said twice.
   */
  bannerBeside: boolean;
}

/** The line at the top of the list on a phone. `null`: nothing is said there. */
export function listLine(facts: LineFacts): LineSaid | null {
  if (facts.trying) return facts.bannerBeside ? null : { text: PHONE_TRYING, mark: "busy" };
  if (facts.noneOn) return facts.bannerBeside ? null : { text: NONE_ON, mark: "away" };
  return facts.catchingUp ? { text: CATCHING_UP, mark: "busy" } : { text: UP_TO_DATE, mark: "ok" };
}
