// What is typed in a thread's message box but not sent, kept outside the
// screens (and outside the store, which puts text in from outside too: the
// "Let the AI sort it out" of a project's threads). `dictation.ts` takes a
// deleted thread's text away; the message box listens for text added here.

/** What was typed but not sent, per thread, kept while moving between threads. */
export const unsent = new Map<string, string>();

/** Message boxes on screen that want to hear when their text is added to from outside. */
export const boxes = new Set<(thread: string) => void>();

/**
 * Add text to what is typed in a thread's message box, after whatever is
 * already there (on a line of its own). Nothing is sent: the person sends it
 * when they are ready.
 */
export function addToUnsent(thread: string, text: string): void {
  const before = unsent.get(thread) ?? "";
  unsent.set(thread, before === "" || before.endsWith("\n") ? before + text : `${before}\n${text}`);
  for (const tell of boxes) tell(thread);
}
