// What can be attached to a message, and the limits on it. Kept apart from
// the screens so it can be tested. The rules are the engine's
// (`octet_core::model::Attachment` and the checks on `send`): the page checks
// what it can see first, so that the user hears it before anything is sent.

import type { Attachment } from "./types";

/** At most this many files go with one message. */
export const MAX_ATTACHMENTS = 20;
/** A picture can be this large at most (10 MiB). */
export const MAX_IMAGE_BYTES = 10 * 1024 * 1024;
/** Data that has no file yet (pasted, or dropped from a web page) can be this large at most. */
export const MAX_SAVED_BYTES = 10 * 1024 * 1024;

const IMAGE_EXTENSIONS = ["png", "jpg", "jpeg", "gif", "webp"];
/** What the program saves for data that has no file of its own. */
const SAVABLE_EXTENSIONS = [...IMAGE_EXTENSIONS, "txt", "md", "pdf", "json", "csv", "log"];

/** Said when the engine or the program around the page is from before attachments. */
export const ATTACH_NEEDS_NEWER = "Attaching files needs a newer version of Octet.";

/** A file waiting to go with the next message. */
export interface Pending extends Attachment {
  /** Its size in bytes, when the page knows it (data it was handed itself). */
  size?: number;
  /** Number of lines for a large pasted text attachment chip (`pasted-1.txt (412 lines)`). */
  lines?: number;
  /**
   * For a message to a thread on another computer: the file is being sent
   * there, or has arrived, or was refused. (`path` is then where it is on
   * this computer, or, for data that has no file, the upload's own name.)
   */
  upload?: Upload;
}

/** A file on its way to another computer. */
export interface Upload {
  /** What the program calls it while it reports how far it is. */
  id: string;
  /** How many bytes have arrived there, of `size` (`null` until the program has said). */
  sent: number;
  size: number | null;
  /** Where it is on that computer, once all of it is there. */
  there: string | null;
  /** Why it was refused; the file can only be removed then. */
  why: string | null;
}

/** The path a message carries for an attached file: where it is on the computer the thread is on. */
export function carriedPath(entry: Pending): string {
  return entry.upload?.there ?? entry.path;
}

/** How far a file on its way is, in whole percent (0 until the program has said). */
export function uploadPercent(upload: Upload): number {
  if (upload.there !== null) return 100;
  if (upload.size === null || upload.size <= 0) return 0;
  return Math.min(99, Math.floor((upload.sent / upload.size) * 100));
}

/**
 * Whether the files can go with a message to another computer: `null` when
 * they can, else what to do first. Never a message without its files.
 */
export function uploadsProblem(list: readonly Pending[], name: string): string | null {
  if (list.some((entry) => entry.upload?.why != null)) return "Remove the files that could not be sent first.";
  if (list.some((entry) => entry.upload === undefined || entry.upload.there === null)) {
    return `Wait until the files have arrived on ${name}.`;
  }
  return null;
}

/** The last part of a path, whichever way its slashes lean. */
export function fileName(path: string): string {
  const parts = path.split(/[\\/]+/).filter((part) => part !== "");
  return parts[parts.length - 1] ?? path;
}

/** The part after the last dot of the file's name, lower case; "" when there is none. */
export function extensionOf(path: string): string {
  const name = fileName(path);
  const dot = name.lastIndexOf(".");
  // A name that only starts with a dot (`.env`) has no extension.
  return dot <= 0 ? "" : name.slice(dot + 1).toLowerCase();
}

/** A picture or another file: decided from the extension, as the engine does. */
export function attachmentKind(path: string): Attachment["kind"] {
  return IMAGE_EXTENSIONS.includes(extensionOf(path)) ? "image" : "file";
}

export function pendingOf(path: string, size?: number): Pending {
  const pending: Pending = { path, name: fileName(path), kind: attachmentKind(path) };
  if (size !== undefined) pending.size = size;
  return pending;
}

/** The type a picture is shown as, for a `data:` address. */
export function imageMime(path: string): string {
  const extension = extensionOf(path);
  return extension === "jpg" ? "image/jpeg" : `image/${extension}`;
}

/**
 * Add files to what is attached already. A file that is attached already is
 * not added twice; what does not fit under the limit is left out and counted.
 */
export function addPending(
  before: readonly Pending[],
  adding: readonly Pending[],
): { list: Pending[]; left: number } {
  const list = before.slice();
  let left = 0;
  for (const entry of adding) {
    if (list.some((have) => have.path === entry.path)) continue;
    if (list.length >= MAX_ATTACHMENTS) left += 1;
    else list.push(entry);
  }
  return { list, left };
}

export const TOO_MANY = `A message can have at most ${MAX_ATTACHMENTS} files attached.`;

/** What is wrong with what is attached, as a sentence; `null` when it can be sent. */
export function attachmentsProblem(list: readonly Pending[]): string | null {
  if (list.length > MAX_ATTACHMENTS) return TOO_MANY;
  const big = list.find((entry) => entry.kind === "image" && (entry.size ?? 0) > MAX_IMAGE_BYTES);
  if (big) return `The picture ${big.name} is larger than 10 MB, which is the most a picture can be.`;
  return null;
}

/**
 * Whether data that has no file of its own (pasted, or dropped without a
 * path) can be saved to be attached. `null` when it can, else the sentence.
 */
export function savableProblem(name: string, size: number): string | null {
  if (!SAVABLE_EXTENSIONS.includes(extensionOf(name))) {
    return `${name} cannot be attached this way. Use the paperclip button to choose it.`;
  }
  if (size > MAX_SAVED_BYTES) {
    return `${name} is larger than 10 MB. Use the paperclip button to attach it from where it is.`;
  }
  return null;
}

/**
 * The name data from the clipboard is saved under. A pasted picture often
 * has no name, or one without an extension: its type says what it is.
 */
export function pastedName(name: string, type: string): string {
  const trimmed = name.trim();
  if (trimmed !== "" && extensionOf(trimmed) !== "") return trimmed;
  const fromType: Record<string, string> = {
    "image/png": "png",
    "image/jpeg": "jpg",
    "image/gif": "gif",
    "image/webp": "webp",
    "text/plain": "txt",
  };
  const extension = fromType[type.toLowerCase()];
  const base = trimmed === "" ? "pasted" : trimmed;
  return extension === undefined ? base : `${base}.${extension}`;
}

/** The data of a `data:` address in base64, as the program takes it; `null` when it is not one. */
export function base64Of(dataUrl: string): string | null {
  const match = /^data:[^,]*;base64,(.*)$/s.exec(dataUrl);
  return match ? match[1]! : null;
}

/** What the engine sent as a message's attachments, with anything malformed left out. */
export function attachmentsOf(value: unknown): Attachment[] {
  if (!Array.isArray(value)) return [];
  return value.flatMap((entry: unknown): Attachment[] => {
    if (entry === null || typeof entry !== "object") return [];
    const { path, name, kind } = entry as Record<string, unknown>;
    if (typeof path !== "string" || path === "") return [];
    return [
      {
        path,
        name: typeof name === "string" && name !== "" ? name : fileName(path),
        kind: kind === "image" ? "image" : "file",
      },
    ];
  });
}
