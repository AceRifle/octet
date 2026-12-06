// A thread without a project folder: just a conversation. Its engine gives
// it an empty folder of its own (`<octet home>/chats/<thread id>`), which is
// never offered as a project anywhere.

import type { Draft } from "./machines";
import type { ThreadMeta } from "./types";

/** The engine can start a thread without a project folder. */
export const NO_PROJECT_CAPABILITY = "no_project";

/** Where the window remembers that the last choice was "No project folder" (`.<machine>` for another computer's). */
export const NO_PROJECT_KEY = "octet.noProject";

/** How such a thread's folder is named: in the pill, the list and its heading. */
export const NO_PROJECT = "No project";
/** The entry of the folder picker that chooses none. */
export const NO_PROJECT_CHOICE = "No project folder";
export const NO_PROJECT_DETAIL = "Just a conversation. Octet gives it an empty folder of its own.";
/** "Open project folder", for a thread whose folder is its own. */
export const OPEN_OWN_FOLDER = "Open this thread's folder";

/** Where the next new thread will work, as far as the user has said. */
export type DraftFolder =
  | { kind: "folder"; path: string }
  /** Just a conversation, in an empty folder of its own. */
  | { kind: "none" }
  /** Nothing chosen yet: the thread cannot be started. */
  | { kind: "unchosen" };

/** What the computer the next thread runs on has seen so far. */
export interface FolderStart {
  /** The folders used there lately. */
  recent: readonly string[];
  /** How many threads it has. */
  threads: number;
  /** Its engine can start a thread without a project folder. */
  can: boolean;
}

/**
 * Which of the three it is. A computer that has no folder remembered and no
 * thread yet starts with "No project": somebody who only wants to talk need
 * not choose a folder first. An engine that cannot do it is never offered it.
 */
export function draftFolder(draft: Pick<Draft, "project" | "noProject">, start: FolderStart): DraftFolder {
  // (An empty one is what an old window wrote down for "none remembered".)
  if (draft.project !== null && draft.project !== "") return { kind: "folder", path: draft.project };
  if (!start.can) return { kind: "unchosen" };
  if (draft.noProject === true) return { kind: "none" };
  if (start.recent.length === 0 && start.threads === 0) return { kind: "none" };
  return { kind: "unchosen" };
}

/**
 * Whether `folder` is the folder of its own of the thread `thread` (made by
 * its engine as `<octet home>/chats/<thread id>`). For what names only the
 * folder, as a search result does.
 */
export function isOwnFolder(folder: string, thread: string): boolean {
  const parts = folder.split(/[\\/]+/).filter((part) => part !== "");
  return parts.length >= 2 && parts[parts.length - 1] === thread && parts[parts.length - 2]!.toLowerCase() === "chats";
}

/** A thread that works in a folder of its own: its folder is never one to offer as a project. */
export function hasNoProject(meta: Pick<ThreadMeta, "no_project">): boolean {
  return meta.no_project === true;
}
