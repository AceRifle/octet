// Pure helpers for read-only side questions beside a thread (capability `side_question`).

/**
 * Parse a `/btw` command at the start of a composer message.
 * - `"/btw what does this do?"` -> `"what does this do?"`
 * - `"/btw"` (with optional whitespace) -> `""` (opens the side panel empty)
 * - anything else (including `"/btwsomething"` or mid-message `/btw`) -> `null`
 */
export function parseBtwCommand(text: string): string | null {
  const match = text.match(/^\s*\/btw(?:\s+([\s\S]*))?\s*$/i);
  if (!match) return null;
  return (match[1] ?? "").trim();
}

/**
 * Format selected transcript text cleanly as a blockquote for the side-question
 * composer, with a trailing blank line so the user can type their question right below.
 */
export function formatSideQuote(selected: string): string {
  const trimmed = selected.trim();
  if (trimmed === "") return "";
  const quoted = trimmed
    .split(/\r?\n/)
    .map((line) => `> ${line}`)
    .join("\n");
  return `${quoted}\n\n`;
}

/**
 * Return only the events or transcript items produced in the side question itself
 * (after the parent thread's snapshotted `historySeq`), hiding the copied background history.
 */
export function sideOnlyEvents<T extends { seq?: number | null }>(
  events: readonly T[],
  historySeq?: number | null,
): T[] {
  const cutoff = historySeq ?? 0;
  if (cutoff <= 0) return [...events];
  return events.filter((event) => event.seq === undefined || event.seq === null || event.seq > cutoff);
}
