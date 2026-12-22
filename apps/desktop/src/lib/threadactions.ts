// What the thread menu's entries (lib/threadmenu.ts) find out and do, for a
// thread by its id: from its page, and from a right-click on its card. The
// questions before a delete are T3 Code's words (MIT, see
// THIRD-PARTY-NOTICES.md).

import { destinations } from "./adopt";
import { ALERT_CONTROLS } from "./alertcontrols";
import { copyText } from "./clipboard";
import type { Answer, Check, Question } from "./confirm";
import { offeredFor, readsCopy } from "./machines";
import type { MenuEntry } from "./menu";
import { PROJECT_PAGES } from "./projectpages";
import { canMoveThread, PROJECT_RELOCATE } from "./projectrelocate";
import { isNarrow } from "./narrow";
import { atTheComputer } from "./phone";
import {
  archivedEntryOf,
  archiveThread,
  askOnPage,
  askQuestion,
  askToClear,
  canIn,
  CLEAR,
  compactThread,
  deleteThread,
  forkThread,
  lookBeforeDelete,
  markNotLookedAt,
  openFolder,
  openHit,
  openLink,
  openMoveThread,
  openProject,
  pinThread,
  setThreadMuted,
  saveConversation,
  selectThread,
  standInName,
  THREAD_DELETE,
  unarchiveThread,
  updateQuestion,
  type State,
} from "./store";
import { threadMenu, type ThreadAction, type ThreadFacts, type ThreadMenuId } from "./threadmenu";

/** Where the thread's conversation can be continued from here (as the "Continue on" dialog lists them). */
export function destinationsOf(from: State, thread: string): number {
  const machines = from.machines;
  return destinations(
    from.connect,
    machines,
    from.home[thread] ?? null,
    (machine) =>
      machine === null
        ? (from.capabilities ?? []).includes("adopt")
        : machines[machine]?.capabilities.includes("adopt") === true,
    standInName(from),
  ).length;
}

/** The branch a thread works on, as far as Octet knows it. */
function branchOf(from: State, thread: string): string | null {
  return from.threadGit[thread]?.branch ?? from.threads[thread]?.meta.workspace?.branch ?? null;
}

/** Find a thread in the live list or loaded archived lists, along with its computer (`null`: this one). */
function lookupThread(from: State, thread: string) {
  const live = from.threads[thread];
  if (live !== undefined) return { snapshot: live, machine: from.home[thread] ?? null, inList: true };
  const archived = archivedEntryOf(from, thread);
  if (archived !== null) return { snapshot: archived.snapshot, machine: archived.machine, inList: false };
  return null;
}

/** What decides a thread's menu, as the store has it now; `null` for a thread it does not have. */
export function threadFactsOf(from: State, thread: string): ThreadFacts | null {
  const found = lookupThread(from, thread);
  if (found === null) return null;
  const { meta } = found.snapshot;
  const machine = found.machine === null ? undefined : from.machines[found.machine];
  const offered = offeredFor(machine, from.connect?.rights ?? null);
  const copyRead = readsCopy(machine);
  const hasCap = (cap: string) =>
    found.inList
      ? canIn(from, thread, cap)
      : found.machine === null
        ? (from.capabilities ?? []).includes(cap)
        : (from.machines[found.machine]?.capabilities.includes(cap) ?? false);
  return {
    archived: meta.archived,
    topLevel: meta.parent === null,
    pinned: meta.pinned === true,
    muted: meta.muted === true,
    alertControls: hasCap(ALERT_CONTROLS),
    busy: meta.status === "running" || meta.status === "waiting_approval",
    change: offered.change,
    copyRead,
    opens: offered.here && atTheComputer(),
    atComputer: atTheComputer(),
    saving: from.saving[thread] === true,
    // From a computer that is on, only as one more thing in the menu; never by a device that may only look.
    canContinue: destinationsOf(from, thread) > 0 && !meta.archived && (copyRead || offered.change),
    clears: hasCap(CLEAR),
    noProject: meta.no_project === true,
    pullRequest: from.threadGit[thread]?.pull_request != null,
    branch: branchOf(from, thread) !== null,
    deletes: hasCap(THREAD_DELETE),
    // (The Projects page is at the computer, in a wide window: not offered elsewhere.)
    projectPages: hasCap(PROJECT_PAGES) && atTheComputer() && !isNarrow(),
    canMove: offered.change && canMoveThread(found.snapshot, hasCap(PROJECT_RELOCATE)),
  };
}

// ───────────────────────── deleting a thread ─────────────────────────

/** What deleting a thread takes with it, as its engine says (`lookBeforeDelete`). */
export interface DeleteLook {
  files: number;
  worktreeAlone: boolean;
}

/** The question before a thread is deleted (T3 Code's words), as it opens: before the engine has said what goes with it. */
export function deleteQuestion(title: string): Question {
  return {
    title: `Delete thread "${title}"?`,
    body: "This permanently clears conversation history for this thread.",
    yes: "Delete",
    destroys: true,
  };
}

/** The line about a thread's own folder (a thread without a project); `null` when it holds nothing. */
export function filesDetail(files: number): string | null {
  if (files <= 0) return null;
  return files === 1 ? "The file in its own folder is deleted too." : `The ${files} files in its own folder are deleted too.`;
}

/**
 * The second question of before (T3 Code's words), now a box to tick under
 * the first, for a thread whose own copy of the project no other thread
 * uses. Unticked, the copy stays.
 */
export function worktreeCheck(path: string | null): Check {
  return {
    label: "Delete the worktree too",
    note: [
      path !== null ? `This thread is the only one linked to this worktree: ${path}` : "This thread is the only one linked to this worktree.",
      "Changes in it that were not committed are lost.",
    ].join("\n"),
  };
}

/** What the engine's answer adds to the question, in place (`null`: it could not say; nothing is added). */
export function deleteDetail(look: DeleteLook | null, path: string | null): Partial<Question> {
  return { detail: filesDetail(look?.files ?? 0), check: look?.worktreeAlone === true ? worktreeCheck(path) : null };
}

/** The question as it is asked, and what is done with the answer (for the tests). */
export interface DeleteAsking {
  look: (thread: string) => Promise<DeleteLook | null>;
  ask: (question: Question) => { id: number; answer: Promise<Answer> };
  update: (id: number, change: Partial<Question>) => void;
  remove: (thread: string, worktree: boolean) => Promise<boolean>;
}

const ASKING: DeleteAsking = { look: lookBeforeDelete, ask: askQuestion, update: updateQuestion, remove: deleteThread };

/**
 * Delete a thread, as T3 Code does, in Octet's own dialog: it opens at once
 * with the question; what goes with the thread (the files of its own folder,
 * its own copy of the project) is filled in when its engine has said, the
 * copy as a box to tick. No deletes nothing. A yes takes the thread out of
 * the list at once (`deleteThread`). Resolves with whether it was deleted.
 */
export async function askToDelete(from: State, thread: string, asking: DeleteAsking = ASKING): Promise<boolean> {
  const meta = lookupThread(from, thread)?.snapshot.meta;
  if (meta === undefined) return false;
  const asked = asking.ask(deleteQuestion(meta.title));
  // When the engine cannot say, or has not said by the answer, the question stays as it is, and the copy stays.
  void asking.look(thread).then(
    (look) => asking.update(asked.id, deleteDetail(look, meta.workspace?.root ?? null)),
    () => undefined,
  );
  const answer = await asked.answer;
  if (!answer.yes) return false;
  return asking.remove(thread, answer.checked);
}

/** A thread's menu as the store has it now (`[]` for a thread it does not have). */
export function threadEntriesOf(from: State, thread: string): MenuEntry<ThreadMenuId>[] {
  const facts = threadFactsOf(from, thread);
  return facts === null ? [] : threadMenu(facts);
}

/**
 * Do what an entry says. One that needs the thread's page opens the thread
 * and asks its page (`askOnPage`); the page does those itself when it is
 * where the entry was chosen.
 */
export function runThreadAction(from: State, thread: string, action: ThreadAction): void {
  const found = lookupThread(from, thread);
  if (found === null) return;
  const { meta } = found.snapshot;
  switch (action) {
    case "open":
      if (found.inList) selectThread(thread);
      else openHit({ thread, machine: found.machine });
      return;
    case "rename":
    case "remember":
    case "continue":
      askOnPage(thread, action);
      return;
    case "pin":
      void pinThread(thread, meta.pinned !== true);
      return;
    case "mute":
      void setThreadMuted(thread, meta.muted !== true);
      return;
    case "unread":
      void markNotLookedAt(thread);
      return;
    case "copy-path":
      // The folder the thread works in: its own copy of the project, when it has one.
      void copyText(meta.workspace?.path ?? meta.project_dir);
      return;
    case "copy-branch": {
      const branch = branchOf(from, thread);
      if (branch !== null) void copyText(branch);
      return;
    }
    case "copy-id":
      void copyText(meta.id);
      return;
    case "folder":
      void openFolder(meta.project_dir);
      return;
    case "pull-request":
    case "copy-pull-request": {
      const url = from.threadGit[thread]?.pull_request?.url;
      if (url === undefined) return;
      void (action === "pull-request" ? openLink(url) : copyText(url));
      return;
    }
    case "fork":
      void forkThread(thread, null);
      return;
    case "move-project":
      openMoveThread(thread);
      return;
    case "save":
      void saveConversation(thread);
      return;
    case "compact":
      void compactThread(thread);
      return;
    case "clear":
      // The question is asked on the thread's page.
      if (from.selected !== thread) selectThread(thread);
      askToClear(thread);
      return;
    case "project-settings":
      openProject(meta.project_dir, found.machine);
      return;
    case "archive":
      archiveThread(thread);
      return;
    case "unarchive":
      unarchiveThread(thread);
      return;
    case "delete":
      void askToDelete(from, thread);
      return;
  }
}
