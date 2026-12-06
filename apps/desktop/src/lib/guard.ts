// The guard against catastrophic commands, as Settings shows its switch
// (`octet-core`: `guard`, `Settings::guard`). The switch is the same on all
// the person's computers; off takes effect on the next command, on as well
// for a Claude Code or Codex started while it was on (else at its next start).

import type { Settings } from "./types";

export const GUARD_TITLE = "Guard against catastrophic commands";

export const GUARD_ABOUT =
  "Refuse a short list of commands that are never meant: deleting your home folder or a disk, formatting a disk, deleting a GitHub repository. It is a list of well-known disasters, not a sandbox. The AI is told why, and the test command octet-guard-test shows it at work.";

/** Whether the guard is on: an engine from before it, or a setting it never wrote, counts as on. */
export function guardOn(settings: Pick<Settings, "guard"> | null): boolean {
  return settings?.guard !== false;
}
