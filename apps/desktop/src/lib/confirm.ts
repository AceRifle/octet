// Octet's own yes/no questions (T3 Code's alert dialog and its queue, MIT;
// see THIRD-PARTY-NOTICES.md): one question at a time, a second one waits
// until the first is answered. The question is its title; what will be lost
// is said under it; the yes button says what it does. No sound, and never
// the operating system's own message box. `components/ConfirmDialog.tsx`
// draws the question that is up; the store holds the queue.

export interface Question {
  /** The question itself ("Delete thread "Plan"?"). */
  title: string;
  /** What will be lost, under the title (its lines kept). */
  body?: string;
  /** More of what is lost, known a moment later (filled in where it stands; the buttons stay put). */
  detail?: string | null;
  /** The word on the yes button ("Delete"). */
  yes: string;
  /** The answer destroys something: the yes button is red, and the keyboard starts on Cancel. */
  destroys?: boolean;
  /** One more choice that goes with the yes, unticked until the person ticks it. */
  check?: Check | null;
}

export interface Check {
  label: string;
  /** What ticking it means, under it. */
  note?: string;
}

export interface Answer {
  yes: boolean;
  /** Whether the question's checkbox was ticked (`false` without one). */
  checked: boolean;
}

/** A question that was asked: its number, to answer it or fill it in by. */
export interface Asked extends Question {
  id: number;
}

export const CANCEL = "Cancel";
export const NO: Answer = Object.freeze({ yes: false, checked: false });

/** Where the keyboard is when a question comes up, and back there when the last one has been answered. */
export interface FocusKeeper {
  save(): void;
  restore(): void;
}

/** Which button has the keyboard when the question shows: Cancel when the yes destroys something. */
export function firstFocus(question: Question): "cancel" | "yes" {
  return question.destroys === true ? "cancel" : "yes";
}

/**
 * What the dialog's controls answer. `close` is what Escape and a press
 * outside the dialog do (`Dialog` calls it): no. Enter presses the button
 * that has the keyboard, as any button.
 */
export function answersOf(id: number, answer: (id: number, answer: Answer) => void, checked: () => boolean) {
  return {
    yes: () => answer(id, { yes: true, checked: checked() }),
    cancel: () => answer(id, NO),
    close: () => answer(id, NO),
  };
}

interface Waiting {
  asked: Asked;
  done: (answer: Answer) => void;
}

/** The questions asked and not answered yet, the one shown first. */
export class Questions {
  #waiting: Waiting[] = [];
  #next = 0;

  constructor(
    /** Shows the question that is up now (`null`: none). */
    private readonly show: (asked: Asked | null) => void,
    private readonly focus: FocusKeeper = { save: () => {}, restore: () => {} },
  ) {}

  /** The question shown now. */
  get shown(): Asked | null {
    return this.#waiting[0]?.asked ?? null;
  }

  /** How many are waiting behind the one shown. */
  get behind(): number {
    return Math.max(0, this.#waiting.length - 1);
  }

  /** Ask; the answer comes when the person gives it. */
  ask(question: Question): { id: number; answer: Promise<Answer> } {
    const id = ++this.#next;
    if (this.#waiting.length === 0) this.focus.save();
    const answer = new Promise<Answer>((done) => {
      this.#waiting.push({ asked: { ...question, id }, done });
    });
    if (this.#waiting.length === 1) this.show(this.shown);
    return { id, answer };
  }

  /** Fill in more of a question (it may be shown already, or still waiting). */
  update(id: number, change: Partial<Question>): void {
    const at = this.#waiting.findIndex((entry) => entry.asked.id === id);
    if (at < 0) return;
    const entry = this.#waiting[at]!;
    entry.asked = { ...entry.asked, ...change, id };
    if (at === 0) this.show(entry.asked);
  }

  /** The person answered (or the question is taken back: no). The next one waiting comes up. */
  answer(id: number, answer: Answer): void {
    const at = this.#waiting.findIndex((entry) => entry.asked.id === id);
    if (at < 0) return;
    const [entry] = this.#waiting.splice(at, 1);
    // (A box that was not shown cannot have been ticked.)
    entry!.done({ yes: answer.yes, checked: answer.yes && answer.checked && entry!.asked.check != null });
    if (at !== 0) return;
    const next = this.shown;
    this.show(next);
    if (next === null) this.focus.restore();
  }
}
