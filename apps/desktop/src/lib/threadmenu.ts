// What can be done with a thread, in one place: the menu a click on its
// title in the header opens and the one a right-click on its card opens are
// the same, under the same conditions. Its order and words are T3 Code's
// thread menu, with Octet's own actions fitted in (the ones T3 Code has no
// place for under "More"). An entry that needs the thread's page (a field
// or a dialog of it) opens the thread first (`needsPage`).

import { CLEAR_CHOICE } from "./commands";
import type { MenuEntry } from "./menu";

export type ThreadAction =
  | "open"
  | "pin"
  | "mute"
  | "rename"
  | "unread"
  | "fork"
  | "move-project"
  | "continue"
  | "copy-path"
  | "copy-branch"
  | "copy-pull-request"
  | "copy-id"
  | "folder"
  | "pull-request"
  | "save"
  | "remember"
  | "compact"
  | "clear"
  | "project-settings"
  | "archive"
  | "unarchive"
  | "delete";

/** A thread's menu: its actions, and the sub-menus that hold some of them. */
export type ThreadMenuId = ThreadAction | "copy" | "open-in" | "more";

/** What decides the entries: about the thread, and what can be done with it from here. */
export interface ThreadFacts {
  archived: boolean;
  /** A thread of its own (not a sub-agent's, which stays with the thread that started it). */
  topLevel: boolean;
  pinned: boolean;
  /** Alerts for this thread are muted. */
  muted?: boolean;
  /** Its engine supports muting a single thread (capability `alert_controls`). */
  alertControls?: boolean;
  /** The AI is at work (or waits for an OK). */
  busy: boolean;
  /** It can be changed from here (`Offered.change`). */
  change: boolean;
  /** Connect's copy of its computer is read: only reading works. */
  copyRead: boolean;
  /** Its folder is one this computer can open (never so on a phone). */
  opens: boolean;
  /** This is a computer (not a phone): a file can be saved here. */
  atComputer: boolean;
  /** Its conversation is being saved as a file right now. */
  saving: boolean;
  /** It can be continued on another computer from here. */
  canContinue: boolean;
  /** Its engine can start a new conversation in it (capability `clear`). */
  clears: boolean;
  /** It is just a conversation, in a folder of its own. */
  noProject: boolean;
  /** Its branch has a pull request on GitHub, as its engine knows (capability `pull_requests`). */
  pullRequest: boolean;
  /** It works on a branch Octet knows the name of. */
  branch: boolean;
  /** Its engine can delete a thread for good (capability `thread_delete`). */
  deletes: boolean;
  /** Its engine keeps projects (capability `project_pages`): its project's page is offered. */
  projectPages?: boolean;
  /** The thread can be moved to another project (capability `project_relocate`, idle, no worktree). */
  canMove?: boolean;
}

/** What needs the thread's page: from its card, the thread is opened first. */
const ON_PAGE: ReadonlySet<ThreadAction> = new Set(["rename", "continue", "remember", "clear"]);

export function needsPage(action: ThreadAction): boolean {
  return ON_PAGE.has(action);
}

/** What waits for the AI says so in its own words: a native entry has no tooltip. */
export const WAIT_WORDS = "(wait for the AI)";

type Entry = MenuEntry<ThreadMenuId>;

/** The menu, in order: its parts, each after a line. */
export function threadMenu(facts: ThreadFacts): Entry[] {
  const { busy, change, copyRead } = facts;
  const waits = (label: string): Entry["label"] => (busy ? `${label} ${WAIT_WORDS}` : label);

  const top: Entry[] = [];
  if (facts.topLevel && !facts.archived && change) {
    top.push({ id: "pin", label: facts.pinned ? "Unpin thread" : "Pin thread" });
    if (facts.alertControls === true) {
      top.push({ id: "mute", label: facts.muted === true ? "Unmute alerts" : "Mute alerts" });
    }
  }

  const work: Entry[] = [];
  if (change) work.push({ id: "rename", label: "Rename thread" });
  if (facts.topLevel && !facts.archived && !copyRead) work.push({ id: "unread", label: "Mark unread" });
  if (change) work.push({ id: "fork", label: waits("Fork thread"), disabled: busy });
  if (facts.canMove === true) work.push({ id: "move-project", label: "Move to project…" });
  if (facts.canContinue) work.push({ id: "continue", label: "Continue on…" });

  const copy: Entry[] = [
    { id: "copy-path", label: "Path" },
    ...(facts.branch ? [{ id: "copy-branch" as const, label: "Branch" }] : []),
    ...(facts.pullRequest ? [{ id: "copy-pull-request" as const, label: "Pull request link" }] : []),
    { id: "copy-id", label: "Thread ID" },
  ];
  const open: Entry[] = [
    // (A folder of another computer is not one this computer can open.)
    ...(facts.opens ? [{ id: "folder" as const, label: "Folder" }] : []),
    ...(facts.pullRequest ? [{ id: "pull-request" as const, label: "Pull request" }] : []),
  ];
  const more: Entry[] = [];
  if (!copyRead && facts.atComputer) {
    more.push({ id: "save", label: facts.saving ? "Saving conversation…" : "Save conversation as a file", disabled: facts.saving });
  }
  if (change) {
    // (A thread without a project has no project's notes to keep.)
    if (!facts.noProject) more.push({ id: "remember", label: "Project notes" });
    more.push({ id: "compact", label: waits("Free up memory"), disabled: busy });
    if (facts.clears) more.push({ id: "clear", label: waits(CLEAR_CHOICE), disabled: busy });
  }
  const things: Entry[] = [
    { id: "copy", label: "Copy", children: copy },
    { id: "open-in", label: "Open", children: open },
    { id: "more", label: "More", children: more },
    // (T3 Code's place for the project's settings: after More, before Archive.)
    ...(facts.projectPages === true && !facts.noProject ? [{ id: "project-settings" as const, label: "Project settings" }] : []),
  ];

  const end: Entry[] = change
    ? facts.archived
      ? [{ id: "unarchive", label: "Unarchive thread" }]
      : [{ id: "archive", label: waits("Archive thread"), disabled: busy }]
    : [];
  // Last, as T3 Code's: also while the AI works (the engine stops it first), and for an archived thread.
  if (change && facts.deletes) end.push({ id: "delete", label: "Delete", destructive: true });

  return [top, work, things, end].flatMap((part) =>
    part.map((entry, index) => (index === 0 ? { ...entry, separatorBefore: true } : entry)),
  );
}
