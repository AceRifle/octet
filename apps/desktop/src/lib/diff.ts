// Reads the changes a thread made (git's diff format, as the engine sends
// it in `DiffView.patch`) into files, blocks of changed lines and lines with
// their numbers, for the review pane.
//
// It never throws: text it does not understand is skipped, and a patch that
// was cut short gives what could be read, with the last file marked.

export type LineKind = "context" | "added" | "removed";

export interface DiffLine {
  kind: LineKind;
  text: string;
  /** The line's number before the change; `null` for an added line. */
  oldLine: number | null;
  /** The line's number after the change; `null` for a removed line. */
  newLine: number | null;
  /** The file does not end with a line break after this line. */
  noNewline?: boolean;
}

/** One block of changed lines with the unchanged lines around it. */
export interface Hunk {
  oldStart: number;
  oldCount: number;
  newStart: number;
  newCount: number;
  /** What git prints after the line numbers, usually the enclosing function. */
  section: string;
  lines: DiffLine[];
}

export type FileStatus = "added" | "modified" | "deleted" | "renamed";

export interface FileDiff {
  /** The file's path now (for a deleted file: the path it had). */
  path: string;
  /** The path before, when the file was renamed. */
  oldPath: string | null;
  status: FileStatus;
  /** Not text: there are no lines to show. */
  binary: boolean;
  hunks: Hunk[];
  added: number;
  removed: number;
  /** The patch ended in the middle of this file. */
  truncated: boolean;
}

const HUNK = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@ ?(.*)$/;

/** A path as git writes it: quoted, with escapes, when it has unusual characters. */
function unquote(path: string): string {
  const text = path.replace(/\t.*$/, "");
  if (!(text.startsWith('"') && text.endsWith('"') && text.length >= 2)) return text;
  const bytes: number[] = [];
  const inner = text.slice(1, -1);
  for (let at = 0; at < inner.length; at++) {
    const char = inner[at]!;
    if (char !== "\\") {
      for (const byte of new TextEncoder().encode(char)) bytes.push(byte);
      continue;
    }
    const octal = /^[0-7]{3}/.exec(inner.slice(at + 1));
    if (octal) {
      bytes.push(parseInt(octal[0], 8));
      at += 3;
      continue;
    }
    const next = inner[++at] ?? "\\";
    const plain: Record<string, string> = { n: "\n", t: "\t", r: "\r" };
    bytes.push((plain[next] ?? next).charCodeAt(0));
  }
  return new TextDecoder().decode(new Uint8Array(bytes));
}

/** `a/src/x.ts` → `src/x.ts`; `/dev/null` → `null`. */
function sidePath(text: string, prefix: "a/" | "b/"): string | null {
  const path = unquote(text);
  if (path === "/dev/null") return null;
  return path.startsWith(prefix) ? path.slice(prefix.length) : path;
}

/** The path from `diff --git a/x b/x`, for files with no other line naming them. */
function headerPath(rest: string): string {
  if (rest.startsWith('"')) {
    const end = rest.indexOf('" ');
    return sidePath(end === -1 ? rest : rest.slice(0, end + 1), "a/") ?? "";
  }
  // Both halves are the same path unless the file was renamed, and a rename
  // names both paths on lines of their own.
  const half = (rest.length - 1) / 2;
  if (Number.isInteger(half) && rest[half] === " " && rest.slice(2, half) === rest.slice(half + 3)) {
    return rest.slice(2, half);
  }
  const split = rest.indexOf(" b/");
  return sidePath(split === -1 ? rest : rest.slice(0, split), "a/") ?? "";
}

/**
 * Read a patch. `cutShort` says the engine cut the patch off (`DiffView.truncated`),
 * which marks the last file when the cut fell where it cannot be seen.
 */
export function parsePatch(patch: string, cutShort = false): FileDiff[] {
  const lines = patch.split("\n");
  if (lines[lines.length - 1] === "") lines.pop();
  const files: FileDiff[] = [];
  let file: FileDiff | null = null;
  let at = 0;

  const begin = (path: string): FileDiff => {
    const next: FileDiff = {
      path,
      oldPath: null,
      status: "modified",
      binary: false,
      hunks: [],
      added: 0,
      removed: 0,
      truncated: false,
    };
    files.push(next);
    return next;
  };

  while (at < lines.length) {
    const line = lines[at]!;

    if (line.startsWith("diff --git ")) {
      file = begin(headerPath(line.slice("diff --git ".length)));
      at++;
      continue;
    }
    // A patch without git's first line still names its files.
    const named = line.startsWith("--- ") && (lines[at + 1] ?? "").startsWith("+++ ");
    if (named && (file === null || file.hunks.length > 0)) file = begin("");
    if (file === null) {
      at++;
      continue;
    }

    const hunk = HUNK.exec(line);
    if (hunk) {
      at = readHunk(lines, at + 1, file, hunk);
      continue;
    }

    if (line.startsWith("new file mode")) file.status = "added";
    else if (line.startsWith("deleted file mode")) file.status = "deleted";
    else if (line.startsWith("rename from ")) {
      file.status = "renamed";
      file.oldPath = unquote(line.slice("rename from ".length));
    } else if (line.startsWith("rename to ")) {
      file.status = "renamed";
      file.path = unquote(line.slice("rename to ".length));
    } else if (line.startsWith("Binary files ") || line.startsWith("GIT binary patch")) {
      file.binary = true;
    } else if (line.startsWith("--- ")) {
      const before = sidePath(line.slice(4), "a/");
      if (before === null) file.status = "added";
      else if (file.path === "") file.path = before;
    } else if (line.startsWith("+++ ")) {
      const after = sidePath(line.slice(4), "b/");
      if (after === null) file.status = "deleted";
      else if (file.status !== "renamed") file.path = after;
    }
    at++;
  }

  const last = files[files.length - 1];
  if (cutShort && last !== undefined) last.truncated = true;
  return files;
}

/** Read one block's lines, starting after its `@@` line. Returns where it ended. */
function readHunk(lines: string[], start: number, file: FileDiff, head: RegExpExecArray): number {
  const hunk: Hunk = {
    oldStart: Number(head[1]),
    oldCount: head[2] === undefined ? 1 : Number(head[2]),
    newStart: Number(head[3]),
    newCount: head[4] === undefined ? 1 : Number(head[4]),
    section: head[5] ?? "",
    lines: [],
  };
  file.hunks.push(hunk);
  let oldLine = hunk.oldStart;
  let newLine = hunk.newStart;
  let oldLeft = hunk.oldCount;
  let newLeft = hunk.newCount;
  let at = start;

  while (at < lines.length) {
    const line = lines[at]!;
    const mark = line[0];
    if (mark === "\\") {
      // "\ No newline at end of file" is about the line before it.
      const before = hunk.lines[hunk.lines.length - 1];
      if (before) before.noNewline = true;
      at++;
      continue;
    }
    if (oldLeft <= 0 && newLeft <= 0) break;
    const text = line.slice(1);
    if (mark === "+" && newLeft > 0) {
      hunk.lines.push({ kind: "added", text, oldLine: null, newLine: newLine++ });
      newLeft--;
      file.added++;
    } else if (mark === "-" && oldLeft > 0) {
      hunk.lines.push({ kind: "removed", text, oldLine: oldLine++, newLine: null });
      oldLeft--;
      file.removed++;
    } else if ((mark === " " || mark === undefined) && oldLeft > 0 && newLeft > 0) {
      // Some programs drop the single space of an empty unchanged line.
      hunk.lines.push({ kind: "context", text, oldLine: oldLine++, newLine: newLine++ });
      oldLeft--;
      newLeft--;
    } else {
      // Not a line of this block: the patch is damaged here. Stop the block.
      file.truncated = true;
      return at;
    }
    at++;
  }
  // The patch ended before the block was complete.
  if (oldLeft > 0 || newLeft > 0) file.truncated = true;
  return at;
}

/** How many lines of changes a file has to show. */
export function lineCount(file: FileDiff): number {
  return file.hunks.reduce((sum, hunk) => sum + hunk.lines.length, 0);
}

/** One row of the side-by-side view: the line before, and the line after. */
export interface SideRow {
  left: DiffLine | null;
  right: DiffLine | null;
}

/** Pair a block's removed lines with the added lines that replace them. */
export function sideBySide(hunk: Hunk): SideRow[] {
  const rows: SideRow[] = [];
  const lines = hunk.lines;
  let at = 0;
  while (at < lines.length) {
    const line = lines[at]!;
    if (line.kind === "context") {
      rows.push({ left: line, right: line });
      at++;
      continue;
    }
    const removed: DiffLine[] = [];
    const added: DiffLine[] = [];
    while (at < lines.length && lines[at]!.kind === "removed") removed.push(lines[at++]!);
    while (at < lines.length && lines[at]!.kind === "added") added.push(lines[at++]!);
    for (let index = 0; index < Math.max(removed.length, added.length); index++) {
      rows.push({ left: removed[index] ?? null, right: added[index] ?? null });
    }
  }
  return rows;
}

/** The text a comment on a line adds to the message box: `` `path:line` — comment ``. */
export function commentText(path: string, line: number, comment: string): string {
  return `\`${path}:${line}\` — ${comment.trim()}`;
}

/** One changed file as the review pane lists it. */
export interface ReviewFile {
  path: string;
  oldPath: string | null;
  /** `added`, `modified`, `deleted`, `renamed`, or a word a newer engine uses. */
  status: string;
  /** The file's changes; `null` when the patch does not have them (cut short). */
  diff: FileDiff | null;
}

/**
 * The engine's list of changed files, each with its part of the patch. The
 * list is complete even when the patch was cut short; a file only the patch
 * knows is added at the end.
 */
export function reviewFiles(view: {
  files?: { path: string; status: string }[];
  patch?: string;
  truncated?: boolean;
}): ReviewFile[] {
  const parsed = parsePatch(view.patch ?? "", view.truncated === true);
  const left = new Map(parsed.map((file) => [file.path, file]));
  const files: ReviewFile[] = [];
  for (const listed of view.files ?? []) {
    const diff = left.get(listed.path) ?? null;
    left.delete(listed.path);
    files.push({ path: listed.path, oldPath: diff?.oldPath ?? null, status: listed.status, diff });
  }
  for (const diff of left.values()) {
    files.push({ path: diff.path, oldPath: diff.oldPath, status: diff.status, diff });
  }
  return files;
}
