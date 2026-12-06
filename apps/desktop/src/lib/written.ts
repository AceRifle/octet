// Names and texts written by a small model of the thread's own account
// (`octet-core`: `written_texts`, `Settings::written_names`). The engine
// names a new thread once its first answer has come; on request it suggests
// a commit message or a pull request's title from what the thread changed,
// which is only ever put into the box for the person to edit.

import type { Proposal, Settings } from "./types";

/** The capability of an engine that writes these. */
export const WRITTEN_TEXTS = "written_texts";

export const WRITTEN_TITLE = "Written names and suggestions";

export const WRITTEN_ABOUT =
  "Let a small model of the same account write thread names and suggest commit messages. It is the account the thread is on, never another, and these short runs are not in the usage totals.";

/** What the Suggest button says while it waits, and when nothing came. */
export const SUGGESTING = "Writing a suggestion…";
export const NO_SUGGESTION = "No suggestion this time.";

/** Whether the switch is on: an engine from before it, or a setting it never wrote, counts as on. */
export function writtenOn(settings: Pick<Settings, "written_names"> | null): boolean {
  return settings?.written_names !== false;
}

/**
 * What goes into the box from a suggestion: a commit message whole (its
 * first line, an empty line, the rest); a pull request's title only, for
 * that box takes a title. `null` when there is none.
 */
export function suggestionText(what: Proposal, proposed: { title: string; body?: string } | null): string | null {
  const title = proposed?.title.trim() ?? "";
  if (title === "") return null;
  const body = proposed?.body?.trim() ?? "";
  return what === "commit" && body !== "" ? `${title}\n\n${body}` : title;
}
