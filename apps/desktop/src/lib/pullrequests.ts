// The branch a thread works on and its pull request on GitHub, as the
// engine of the thread's computer tells them (capability `pull_requests`):
// which threads are asked about, how often, and the words the marks say.
// What the marks look like is the components' business (Sidebar, ThreadView).

import type { PullRequestInfo, PullRequestState, ThreadGit, ThreadSnapshot } from "./types";

/** The engine can tell a thread's branch and pull request. */
export const PULL_REQUESTS = "pull_requests";
/** At most this many threads in one question. */
export const LOT = 100;
/** Every listed thread is asked about again this often, while the window can be seen. */
export const ASK_EVERY_MS = 5 * 60 * 1000;

/** `threads` in lots of at most `size`, in order. */
export function lots<T>(threads: readonly T[], size = LOT): T[][] {
  const out: T[][] = [];
  for (let at = 0; at < threads.length; at += size) out.push(threads.slice(at, at + size));
  return out;
}

/**
 * The listed threads of one computer (`machine`; `null`: this one), to ask
 * its engine about. Archived threads are not listed, and are not asked about.
 */
export function threadsOn(
  threads: Readonly<Record<string, ThreadSnapshot>>,
  home: Readonly<Record<string, string>>,
  machine: string | null,
): string[] {
  return Object.values(threads)
    .filter((thread) => !thread.meta.archived && (home[thread.meta.id] ?? null) === machine)
    .map((thread) => thread.meta.id);
}

/** Whether every thread is to be asked about again: the window can be seen and the last time was long enough ago. */
export function askAgainNow(last: number, now: number, hidden: boolean): boolean {
  return !hidden && now - last >= ASK_EVERY_MS;
}

/** What is known after an answer or a notification: `found` taken in, the others as they were. */
export function withThreadGit(
  known: Readonly<Record<string, ThreadGit>>,
  found: readonly ThreadGit[],
): Readonly<Record<string, ThreadGit>> {
  if (found.length === 0) return known;
  const next = { ...known };
  for (const entry of found) next[entry.thread] = entry;
  return next;
}

/** A thread's pull request, as known (`null`: none, or nothing known). */
export function pullRequestOf(known: ThreadGit | undefined): PullRequestInfo | null {
  return known?.pull_request ?? null;
}

/** A state in a sentence ("— open"); `null` for one this build does not know. */
const STATE_WORD: Record<PullRequestState, string | null> = {
  open: "open",
  draft: "draft",
  merged: "merged",
  closed: "closed",
  other: null,
};

/** The state as the header says it, after the number ("#123 Open"). */
const STATE_SHOWN: Record<PullRequestState, string | null> = {
  open: "Open",
  draft: "Draft",
  merged: "Merged",
  closed: "Closed",
  other: null,
};

/** The mark's own text: "#123". */
export function prNumber(pr: PullRequestInfo): string {
  return `#${pr.number}`;
}

/** The mark's title text: "Pull request #123: Fix the total — open". */
export function prTitle(pr: PullRequestInfo): string {
  const word = STATE_WORD[pr.state];
  const title = pr.title.trim();
  return `Pull request ${prNumber(pr)}${title !== "" ? `: ${title}` : ""}${word !== null ? ` — ${word}` : ""}`;
}

/** What a screen reader says of the mark, which opens the pull request. */
export function prLabel(pr: PullRequestInfo): string {
  return `${prTitle(pr)}. Opens it in the browser.`;
}

/** The header's words: "#123 Open". */
export function prShown(pr: PullRequestInfo): string {
  const word = STATE_SHOWN[pr.state];
  return word !== null ? `${prNumber(pr)} ${word}` : prNumber(pr);
}

/** The state in a word, as the details card says it beside "Pull request #123" ("Open"); `null` for one this build does not know. */
export function prStateWord(pr: PullRequestInfo): string | null {
  return STATE_SHOWN[pr.state] ?? null;
}

/** Which colour and icon the mark has: one of the four states, else `other`. */
export function prTone(pr: PullRequestInfo): PullRequestState {
  return pr.state in STATE_WORD ? pr.state : "other";
}

/** At most this many characters of a branch's name are shown in the header. */
export const BRANCH_SHOWN = 28;

/** A long name cut in the middle ("feature/dark-…product-page"), so that both ends stay. */
export function cutMiddle(text: string, most = BRANCH_SHOWN): string {
  const chars = [...text];
  if (chars.length <= most) return text;
  const keep = Math.max(2, most - 1);
  const head = Math.ceil(keep / 2);
  const tail = keep - head;
  return `${chars.slice(0, head).join("")}…${tail > 0 ? chars.slice(chars.length - tail).join("") : ""}`;
}

/**
 * The header's title text of a branch, with its whole name. `copy`: the
 * folder of the thread's own copy, as shown; `opens`: a click opens it.
 */
export function branchTitle(branch: string, copy: string | null, opens: boolean): string {
  if (copy === null) return `This thread works on the branch ${branch}`;
  return `This thread works in its own copy, on the branch ${branch}: ${copy}${opens ? " — click to open the folder" : ""}`;
}
