// What can be done with what a thread changed: commit, push, open a pull
// request, merge its own copy into the project. One definition for the
// Changes pane's buttons and the details card's menu, so that both offer the
// same actions, at the same times, for the same reasons.

import type { DiffView } from "./types";

export type GitAction = "commit" | "push" | "pull_request" | "merge";

/** Said while the AI works: nothing can be committed, pushed or merged under it. */
export const BUSY_REASON = "Wait until the AI has finished, or stop it first.";
/** Said while the pane has not heard what changed yet. */
export const LOOKING = "Looking at what changed…";
/** Said of Commit when nothing is left to commit. */
export const ALL_COMMITTED = "Everything is already committed.";

export interface GitFacts {
  /** The AI is working in the thread. */
  busy: boolean;
  /** One of the actions is under way. */
  running: boolean;
  /** What changed, once heard; `null` before (or when it could not be said). */
  diff: Pick<DiffView, "uncommitted"> | null;
  /** Why there are no changes to act on, in the engine's words. */
  problem: string | null;
  /** The thread works in its own copy: it can be merged into the project. */
  ownCopy: boolean;
}

export interface GitChoice {
  action: GitAction;
  /** The word on the pane's button. */
  label: string;
  /** The word in the details card's menu (an action that asks something first ends in "…"). */
  menuLabel: string;
  /** It asks something first (a message, a title, a yes): a small form opens. */
  asks: boolean;
  enabled: boolean;
  /** What it does, or why it cannot be done now. */
  title: string;
}

/** The actions offered for a thread's changes, in order. Merge only for a thread with its own copy. */
export function gitActions(facts: GitFacts): GitChoice[] {
  const unavailable = facts.busy || facts.running || facts.diff === null;
  const why = facts.busy ? BUSY_REASON : facts.diff === null ? (facts.problem ?? LOOKING) : null;
  const nothingNew = facts.diff !== null && facts.diff.uncommitted === false;
  const choices: GitChoice[] = [
    {
      action: "commit",
      label: "Commit",
      menuLabel: "Commit…",
      asks: true,
      enabled: !unavailable && !nothingNew,
      title: why ?? (nothingNew ? ALL_COMMITTED : "Save the changes as a commit"),
    },
    {
      action: "push",
      label: "Push",
      menuLabel: "Push",
      asks: false,
      enabled: !unavailable,
      title: why ?? "Send the commits to the project's server",
    },
    {
      action: "pull_request",
      label: "Pull request",
      menuLabel: "Pull request…",
      asks: true,
      enabled: !unavailable,
      title: why ?? "Open a pull request for these changes",
    },
  ];
  if (facts.ownCopy) {
    choices.push({
      action: "merge",
      label: "Merge into project",
      menuLabel: "Merge…",
      asks: true,
      enabled: !unavailable,
      title: why ?? "Bring this thread's changes into your project folder",
    });
  }
  return choices;
}
