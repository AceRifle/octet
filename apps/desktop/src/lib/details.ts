// The details card of a thread (at the top right of its page): which rows it
// has and what each says, from the store's state; whether it is open, kept
// for this window; and which notes have been seen. DetailsCard.tsx draws it.
// Kept apart from the screen so that it can be tested.

import { rowMark } from "./carryon";
import { pathShown, STATUS_WORD } from "./format";
import { awayShort, offeredFor, readsCopy, type Offered } from "./machines";
import { NO_PROJECT, OPEN_OWN_FOLDER } from "./noproject";
import { atTheComputer } from "./phone";
import { asksQuestion, hereName, isUnread, machineOf, say, standInOf, threadGitOf, waitingShown, type State } from "./store";
import { cardState, keptValue, readKept, writeKept, type CardState } from "./threadlist";
import { extractTasks, type AiTask } from "./tasks";
import { threadNotes } from "./transcript";
import type { PullRequestInfo, ThreadSnapshot } from "./types";

/** One row of the card, top to bottom. A row with nothing to say is left out. */
export type DetailRow =
  /** The computer the thread is on, with the button that opens its folder (where that works). */
  | { kind: "computer"; name: string; label: string; title: string; folder: string | null; folderTitle: string }
  /** Where it makes its changes: its own copy, or the project folder. */
  | { kind: "works_in"; words: string; title: string }
  /** An automation started it. */
  | { kind: "origin"; words: string }
  /** A thin line between groups. */
  | { kind: "line" }
  /** The branch it works on; `folder`: its own copy's folder, which a click opens. */
  | { kind: "branch"; branch: string; folder: string | null }
  /** Commit, push, pull request, merge: the Changes pane's actions (lib/gitactions.ts). */
  | { kind: "git" }
  | { kind: "pull_request"; pr: PullRequestInfo }
  /** What it changed: the number of files and lines, once known. */
  | { kind: "changes"; files: number | null; added: number; removed: number }
  /** The AI's own task list (Claude's TodoWrite, Codex's update_plan, etc.). */
  | { kind: "tasks"; items: readonly AiTask[]; done: number }
  /** The threads it started. */
  | { kind: "sub_agents"; working: number; threads: readonly SubAgent[] }
  /** The standing facts about how it runs here (`note` events). */
  | { kind: "about"; notes: readonly string[] };

export interface SubAgent {
  id: string;
  title: string;
  /** Its state in words ("Working", "Failed", "Done"…), else its status. */
  state: CardState | null;
  status: string;
  /** When it last changed (for "how long ago"). */
  updated: string;
  /** Running, waiting for approval/input, or waiting to retry; false when finished (idle or error). */
  active: boolean;
}

/** What the card needs besides the store: what the thread changed, as the Changes pane last heard it. */
export interface ChangesKnown {
  files: number | null;
  added: number;
  removed: number;
}

export const NOTHING_KNOWN: ChangesKnown = { files: null, added: 0, removed: 0 };

/** The words of the "Works in" row, as the control of a new thread says them. */
export const ITS_OWN_COPY = "Its own copy";
export const THE_PROJECT_FOLDER = "The project folder";
export const DECIDE_FOR_ME = "Decide for me";

/** The rows of a thread's card, top to bottom, without lines at either end or two in a row. */
export function detailRows(state: State, thread: string, changes: ChangesKnown = NOTHING_KNOWN, now = Date.now()): DetailRow[] {
  const snapshot = state.threads[thread];
  if (snapshot === undefined) return [];
  const { meta } = snapshot;
  const machine = machineOf(state, thread);
  const offered: Offered = offeredFor(machine, state.connect?.rights ?? null);
  const copyRead = readsCopy(machine);
  const where = machine ?? standInOf(state) ?? undefined;
  const opens = offered.here && atTheComputer();
  const home = state.info?.home ?? null;
  const noProject = meta.no_project === true;
  const workDir = meta.workspace?.path ?? meta.project_dir;
  const rows: DetailRow[] = [];

  const name = where?.name ?? hereName(state);
  // (Said to a screen reader as the header said it before: "On Server"; the title adds why it cannot be reached.)
  const label = where !== undefined ? `On ${where.name}` : say(state, "This thread runs on this PC.");
  rows.push({
    kind: "computer",
    name,
    label,
    title: where !== undefined ? (awayShort(where) ?? label) : label,
    folder: opens ? workDir : null,
    folderTitle: noProject ? OPEN_OWN_FOLDER : `Open the folder: ${pathShown(workDir, home, machine === undefined)}`,
  });
  if (!noProject) {
    const words = meta.workspace ? ITS_OWN_COPY : (meta.isolation ?? "auto") === "folder" ? THE_PROJECT_FOLDER : DECIDE_FOR_ME;
    rows.push({ kind: "works_in", words, title: pathShown(workDir, home, machine === undefined) });
  }
  if (typeof meta.automation === "string" && meta.automation !== "") {
    const automation = state.automations?.find((entry) => entry.id === meta.automation)?.name ?? null;
    rows.push({
      kind: "origin",
      words: automation !== null && automation !== "" ? `Started by the automation ${automation}` : "Started by an automation",
    });
  }

  rows.push({ kind: "line" });
  const git = threadGitOf(state, thread);
  const branch = git?.branch ?? meta.workspace?.branch ?? null;
  if (branch !== null) rows.push({ kind: "branch", branch, folder: meta.workspace && opens ? meta.workspace.path : null });
  // Committing and the rest change something: not for a device that may only look, nor a copy that is read.
  if (branch !== null && offered.change && !copyRead) rows.push({ kind: "git" });
  const pr = git?.pull_request ?? null;
  if (pr !== null) rows.push({ kind: "pull_request", pr });
  // (Connect's copy keeps the conversation only: what the thread changed is on its computer.)
  if (!copyRead) rows.push({ kind: "changes", ...changes });

  rows.push({ kind: "line" });
  const tasks = extractTasks(state.transcripts[thread]?.items ?? []);
  if (tasks.length > 0) {
    rows.push({
      kind: "tasks",
      items: tasks,
      done: tasks.filter((task) => task.status === "completed").length,
    });
  }
  const children = Object.values(state.threads)
    .filter((child) => child.meta.parent === thread)
    .sort((a, b) => a.meta.created_at.localeCompare(b.meta.created_at));
  if (children.length > 0) {
    rows.push({
      kind: "sub_agents",
      working: children.filter((child) => busy(child)).length,
      threads: children.map((child) => {
        const waiting = waitingShown(state, child.meta.id);
        const compacting = child.meta.status === "running" && child.meta.compacting_since != null;
        return {
          id: child.meta.id,
          title: child.meta.agent ?? child.meta.title,
          state: cardState(
            rowMark(child.meta, waiting, isUnread(state, child.meta.id), asksQuestion(state, child.meta.id, child.meta)),
            waiting,
            now,
            child.meta.last_stop,
            compacting,
          ),
          status: compacting ? "compacting" : STATUS_WORD[child.meta.status],
          updated: child.meta.updated_at,
          active: busy(child) || waiting !== null,
        };
      }),
    });
  }
  const notes = threadNotes(state.transcripts[thread]);
  if (notes.length > 0) rows.push({ kind: "about", notes });
  return tidy(rows);
}

function busy(thread: ThreadSnapshot): boolean {
  return thread.meta.status === "running" || thread.meta.status === "waiting_approval";
}

/** No line first or last, and never two lines in a row. */
function tidy(rows: DetailRow[]): DetailRow[] {
  const kept: DetailRow[] = [];
  for (const row of rows) {
    if (row.kind === "line" && (kept.length === 0 || kept[kept.length - 1]!.kind === "line")) continue;
    kept.push(row);
  }
  while (kept.length > 0 && kept[kept.length - 1]!.kind === "line") kept.pop();
  return kept;
}

/** "Sub-agents · 2 working", or just "Sub-agents" when none is. */
export function subAgentsLine(working: number): string {
  return working > 0 ? `Sub-agents · ${working} working` : "Sub-agents";
}

export const FINISHED_SUB_AGENTS = "Finished";

export function finishedSubAgentsCount(count: number): string {
  return count === 1 ? "1 finished sub-agent" : `${count} finished sub-agents`;
}

/** Split a thread's sub-agents into active ones (shown directly) and finished ones (grouped in a folded list). */
export function splitSubAgents(threads: readonly SubAgent[]): { active: SubAgent[]; finished: SubAgent[] } {
  const active: SubAgent[] = [];
  const finished: SubAgent[] = [];
  for (const child of threads) {
    if (child.active) active.push(child);
    else finished.push(child);
  }
  return { active, finished };
}

/** The project part of the header's breadcrumb: the folder's name, or "No project". */
export function projectWords(meta: Pick<ThreadSnapshot["meta"], "project_dir" | "no_project">, folderName: (path: string) => string): string {
  return meta.no_project === true ? NO_PROJECT : folderName(meta.project_dir);
}

// ───────────────────────── open or closed ─────────────────────────

/**
 * How wide the conversation's room must be (in CSS pixels) for the card to
 * stand beside the conversation: the card (300) and its margins, and a
 * column that is still comfortable to read. Narrower, it opens over the
 * conversation, and only when asked.
 */
export const DOCK_AT = 900;

const DETAILS_KEY = "octet.details";

/** Whether the card is open beside the conversation (where there is room): open unless closed in this window. */
export const detailsOpen = keptValue(() => readKept(DETAILS_KEY) !== "closed");

/** Open or close the card beside the conversation, kept for this window. */
export function keepDetails(open: boolean): void {
  writeKept(DETAILS_KEY, open ? null : "closed");
  detailsOpen.set(open);
}

/** Whether the card stands beside the conversation (rather than over it) in a room this wide. */
export function docks(width: number, narrow: boolean): boolean {
  return !narrow && width >= DOCK_AT;
}

// ───────────────────────── notes seen ─────────────────────────

/** The notes of each thread the person has unfolded in the card, by their number (for this window's life). */
const seen = new Map<string, number>();
let seenChanges = 0;
const seenListeners = new Set<() => void>();

/** For the screen to follow: a number that changes each time notes are seen. */
export const notesSeen = {
  get: (): number => seenChanges,
  subscribe(listener: () => void): () => void {
    seenListeners.add(listener);
    return () => void seenListeners.delete(listener);
  },
};

/** Whether a thread has notes not yet unfolded in the card: the Details button gets a small dot. */
export function notesUnseen(thread: string, notes: number): boolean {
  return notes > (seen.get(thread) ?? 0);
}

/** "About this thread" was unfolded on the thread while it had this many notes. */
export function sawNotes(thread: string, notes: number): void {
  if (notes <= (seen.get(thread) ?? 0)) return;
  seen.set(thread, notes);
  seenChanges++;
  for (const listener of seenListeners) listener();
}

/**
 * "About this thread" is clicked: folded becomes unfolded and back. It is
 * folded each time the thread is opened; unfolding it is what counts as
 * having seen the notes (not merely the card being open).
 */
export function toggleAbout(thread: string, notes: number, unfolded: boolean): boolean {
  if (!unfolded) sawNotes(thread, notes);
  return !unfolded;
}

/** The words of the row, and what a screen reader hears of its number. */
export const ABOUT_THIS_THREAD = "About this thread";
export function notesCount(notes: number): string {
  return notes === 1 ? "1 note" : `${notes} notes`;
}
