// "Go back to here" on one of the person's messages, as the window does it:
// at once, without waiting for the engine. The messages from that point on
// are dimmed (the store's `rewinding`), and the message itself is put into
// the message box with what was attached, to be changed and sent again. When
// the engine says the thread went back, the dimmed part goes. When it says it
// could not, everything is as it was: the text comes out of the box again,
// unless the person has changed it meanwhile, and so do the files.

import { boxes, unsent } from "./dictation";
import { attachPaths, getState, goBack, removeAttachment } from "./store";

/** What the box held before the message was put into it, and after. */
export interface PutInBox {
  before: string;
  after: string;
}

/**
 * Where the dimmed part of a conversation starts while it goes back to the
 * message `seq`: the first item from that message on. `-1`: nothing is dimmed.
 */
export function dimmedFrom(items: readonly { seq: number | null }[], seq: number | undefined): number {
  if (seq === undefined) return -1;
  return items.findIndex((item) => item.seq !== null && item.seq >= seq);
}

/** The message box's text with a line added after whatever it holds (as `addToMessage` does). */
export function withLine(before: string, line: string): string {
  return before === "" || before.endsWith("\n") ? before + line : `${before}\n${line}`;
}

/** The box's text once the message is taken out again; `null`: the person changed it, so it stays. */
export function takenOut(now: string, put: PutInBox): string | null {
  return now === put.after ? put.before : null;
}

function setBox(thread: string, text: string): void {
  if (text === "") unsent.delete(thread);
  else unsent.set(thread, text);
  for (const tell of boxes) tell(thread);
}

/**
 * Go back to just before the message `seq` of `thread` (`files`: and put the
 * files back), with its `text` and `attachments` into the message box at
 * once. Resolves with whether the thread went back.
 */
export async function goBackTo(
  thread: string,
  seq: number,
  files: boolean,
  text: string,
  attachments: readonly string[],
): Promise<boolean> {
  const before = unsent.get(thread) ?? "";
  const put: PutInBox = { before, after: text === "" ? before : withLine(before, text) };
  if (put.after !== before) setBox(thread, put.after);
  const had = new Set((getState().attached[thread] ?? []).map((entry) => entry.path));
  const added = attachments.filter((path) => !had.has(path));
  attachPaths(thread, attachments);

  const went = await goBack(thread, seq, files);
  if (went) return true;
  const left = takenOut(unsent.get(thread) ?? "", put);
  if (left !== null) setBox(thread, left);
  for (const path of added) removeAttachment(thread, path);
  return false;
}
