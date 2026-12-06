// What changed in each step, for the Changes pane: which steps are offered,
// and the words. A step is one of the user's messages and the work on it, up
// to the next one (capability `step_changes`). Nothing here touches the
// screen, so it can be tested on its own.

import { ago } from "./format";
import type { DiffStep, DiffView } from "./types";

/** The capability an engine lists when it can say what changed in each step. */
export const STEP_CHANGES = "step_changes";

/** The first choice: everything the thread changed, as the pane shows it without steps. */
export const WHOLE_THREAD = "Whole thread";

/** Said under the buttons while one step is shown: they still act on everything. */
export const ACTIONS_ACT_ON_ALL = "Commit, Push and Pull request act on everything the thread changed, not only this step.";

/** What the pane offers above the changes. */
export type StepsOffered =
  /** Nothing: an engine from before steps, or a thread whose answer carries none. */
  | { kind: "none" }
  /** The choice, with every step, oldest first. */
  | { kind: "steps"; steps: readonly DiffStep[] }
  /** A quiet sentence in place of the list: why there are no steps. */
  | { kind: "no_steps"; text: string };

/**
 * What the pane offers for a thread's whole-thread answer. `capable`: the
 * thread's engine lists `step_changes`; without it the pane is as before.
 */
export function stepsOffered(diff: DiffView | null, capable: boolean): StepsOffered {
  if (!capable || diff === null) return { kind: "none" };
  const steps = diff.steps ?? [];
  if (steps.length > 0) return { kind: "steps", steps };
  const why = (diff.no_steps ?? "").trim();
  return why === "" ? { kind: "none" } : { kind: "no_steps", text: why };
}

/** The first line of a step's message, cut to about fifty characters. */
export function stepText(step: Pick<DiffStep, "text">): string {
  const line = (step.text.split("\n").find((entry) => entry.trim() !== "") ?? "").trim();
  const chars = Array.from(line);
  return chars.length > 50 ? chars.slice(0, 49).join("").trimEnd() + "…" : line;
}

/** A step as the choice lists it: `Step 2 · Fix the retry · 3h ago`, and `· nothing changed` for an empty one. */
export function stepLabel(step: DiffStep, now = Date.now()): string {
  const text = stepText(step);
  const parts = [`Step ${step.number}`];
  if (text !== "") parts.push(text);
  parts.push(ago(step.ts, now));
  if (!step.changed) parts.push("nothing changed");
  return parts.join(" · ");
}

/** Shown in place of the files when the step chosen changed none (the terminal's words). */
export function nothingInStep(number: number): string {
  return `Nothing changed in step ${number}.`;
}

/** The step a choice names, while it is still one of the thread's; `null`: the whole thread. */
export function stepChosen(steps: readonly DiffStep[], seq: number | null): DiffStep | null {
  if (seq === null) return null;
  return steps.find((step) => step.seq === seq) ?? null;
}
