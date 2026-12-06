// Going back or forking at a point inside Claude Code's own conversation
// (`octet-core`: capability `claude_keeps_memory`,
// `Settings::claude_keeps_memory`). It rests on an option Claude Code does not
// document, so it is off unless switched on, and it stays with this computer
// (it is not among the settings shared between machines). A fork of
// everything keeps Claude Code's memory either way.

import type { Settings } from "./types";

/** The capability of an engine that has the switch. */
export const KEEPS_MEMORY = "claude_keeps_memory";

export const KEEPS_TITLE = "Claude Code keeps its memory when going back";

export const KEEPS_ABOUT =
  "Going back or forking at a point on Claude Code keeps Claude Code's own memory up to that point, instead of telling it a summary. To be tried: it rests on an option Claude Code does not document. To see that it works, go back and ask the AI what it remembers doing last: it must not know the work that was undone. On this computer only.";

/** Whether the switch is on: an engine from before it, or a setting it never wrote, counts as off. */
export function keepsMemoryOn(settings: Pick<Settings, "claude_keeps_memory"> | null): boolean {
  return settings?.claude_keeps_memory === true;
}
