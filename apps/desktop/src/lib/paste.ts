// A very large paste goes with the message as a text file instead of filling
// it (and the AI's memory). Nothing here touches the screen, so it can be
// tested on its own.

/** Text this large or larger (in bytes, as it is saved) is attached instead of pasted: 32 KiB. */
export const PASTE_AS_FILE_BYTES = 32 * 1024;

/** How many bytes the text is once saved (UTF-8). */
export function bytesOf(text: string): number {
  return new TextEncoder().encode(text).length;
}

/** Whether pasting this text attaches it as a file. */
export function pastesAsFile(text: string): boolean {
  // (Every character is at least one byte: most text is decided without counting.)
  if (text.length >= PASTE_AS_FILE_BYTES) return true;
  // (At most three bytes for each UTF-16 unit.)
  if (text.length * 3 < PASTE_AS_FILE_BYTES) return false;
  return bytesOf(text) >= PASTE_AS_FILE_BYTES;
}

/** The name of the n-th text attached this way in this window. */
export function pastedFileName(n: number): string {
  return `pasted-${n}.txt`;
}

/** Count lines in a pasted text string (at least 1 for non-empty text). */
export function lineCount(text: string): number {
  if (text.length === 0) return 0;
  let count = 1;
  for (let i = 0; i < text.length; i += 1) {
    if (text.charCodeAt(i) === 10) count += 1;
  }
  return count;
}

/** Format a pasted text attachment chip label with its line count when known. */
export function pastedChipLabel(name: string, lines?: number): string {
  if (lines === undefined || lines <= 0) return name;
  return `${name} (${lines} ${lines === 1 ? "line" : "lines"})`;
}

/** A size in words: `34 KB`, `1.2 MB`. */
export function sizeWords(bytes: number): string {
  if (bytes < 1024 * 1024) return `${Math.max(1, Math.round(bytes / 1024))} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

/** The quiet line in the message box after a large paste was attached. */
export function pastedLine(name: string, bytes: number): string {
  return `The pasted text (${sizeWords(bytes)}) goes with the message as ${name}.`;
}

/** Where the text of an undone paste goes: at the caret, as a paste would have put it. */
export function undoInto(text: string, caret: number, pasted: string): { text: string; caret: number } {
  const at = Math.max(0, Math.min(caret, text.length));
  return { text: text.slice(0, at) + pasted + text.slice(at), caret: at + pasted.length };
}
