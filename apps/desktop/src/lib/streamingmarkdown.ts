// Split long streaming Markdown into immutable completed top-level blocks and
// a small live tail so each arriving token only re-parses the trailing block
// instead of re-parsing the entire growing answer 60 times a second.

/** Short replies stay as one block: splitting brings no measurable savings below this size. */
export const SPLIT_THRESHOLD = 1200;

const REF_DEF = /^\s{0,3}\[[^\]]+\]:/;
const OPEN_FENCE = /^\s{0,3}(`{3,}|~{3,})(.*)$/;
const LIST_START = /^\s{0,3}(?:[-*+]\s|\d{1,9}[.)]\s)/;
const QUOTE_START = /^\s{0,3}>/;
const SETEXT_UNDERLINE = /^\s{0,3}(?:=+|-+)\s*$/;

interface Fence {
  char: "`" | "~";
  len: number;
}

function updateFence(line: string, fence: Fence | null): Fence | null {
  if (fence === null) {
    const match = OPEN_FENCE.exec(line);
    if (match === null) return null;
    const marker = match[1]!;
    const info = match[2] ?? "";
    const char = marker[0] as "`" | "~";
    // CommonMark: backtick info strings cannot contain backticks (those are inline code).
    if (char === "`" && info.includes("`")) return null;
    return { char, len: marker.length };
  }
  const trimmed = line.replace(/^\s{0,3}/, "").replace(/\s+$/, "");
  if (trimmed.length >= fence.len && [...trimmed].every((ch) => ch === fence.char)) {
    return null;
  }
  return fence;
}

function isContinuation(prevNonBlank: string, nextNonBlank: string): boolean {
  // Indented line could be a loose list continuation or indented code block.
  if (/^(?: {2,}|\t)/.test(nextNonBlank)) return true;
  // Keep loose lists together so ordered list numbering does not reset to 1.
  if (LIST_START.test(prevNonBlank) && LIST_START.test(nextNonBlank)) return true;
  // Keep multi-paragraph blockquotes and tables together.
  if (QUOTE_START.test(prevNonBlank) && QUOTE_START.test(nextNonBlank)) return true;
  if (prevNonBlank.includes("|") && nextNonBlank.includes("|")) return true;
  // Setext heading underline belongs to the line above it.
  if (SETEXT_UNDERLINE.test(nextNonBlank)) return true;
  return false;
}

export interface StreamingBlocks {
  /** Completed top-level blocks whose strings never change as more text streams in. */
  readonly stable: readonly string[];
  /** The trailing block currently receiving tokens. */
  readonly tail: string;
}

/**
 * Split `text` at safe top-level blank-line boundaries outside open code
 * fences. Returns `{ stable: [], tail: text }` when `text` is short or uses
 * reference-style links/footnotes that depend on the whole document.
 */
export function splitStreamingMarkdown(text: string, threshold = SPLIT_THRESHOLD): StreamingBlocks {
  if (text.length < threshold) return { stable: [], tail: text };
  const lines = text.split("\n");
  for (const line of lines) {
    if (REF_DEF.test(line)) return { stable: [], tail: text };
  }

  const stable: string[] = [];
  let blockStart = 0;
  let fence: Fence | null = null;
  let prevNonBlank = "";

  for (let i = 0; i < lines.length; i++) {
    const line = lines[i]!;
    fence = updateFence(line, fence);
    if (fence !== null) {
      if (line.trim() !== "") prevNonBlank = line;
      continue;
    }
    if (line.trim() !== "") {
      prevNonBlank = line;
      continue;
    }
    // Blank line outside any code fence: look ahead to the next non-blank line.
    if (prevNonBlank === "") continue;
    let next = i + 1;
    while (next < lines.length && lines[next]!.trim() === "") next++;
    if (next >= lines.length) break;
    const nextLine = lines[next]!;
    if (isContinuation(prevNonBlank, nextLine)) {
      i = next - 1;
      continue;
    }
    const chunk = lines.slice(blockStart, i).join("\n").trim();
    if (chunk !== "") stable.push(chunk);
    blockStart = next;
    prevNonBlank = "";
    i = next - 1;
  }

  const tail = lines.slice(blockStart).join("\n");
  if (stable.length === 0) return { stable: [], tail: text };
  return { stable, tail };
}
