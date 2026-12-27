// Pure data model for the live Helpers / swarm overview pane: collects all
// non-archived descendant sub-agents of a thread, orders them active-first,
// extracts each helper's live status and latest 1-line activity snippet, and
// computes aggregate counts. Kept separate from React so it can be unit-tested.

import { ago } from "./format";
import { helperDescendants } from "./threadlist";
import { firstNonEmptyLine, toolHeadline, type Transcript } from "./transcript";
import type { StopReason, ThreadSnapshot, ThreadStatus } from "./types";

export interface HelperRow {
  id: string;
  parentId: string;
  /** 1 for direct children, 2 for grandchildren, etc. */
  depth: number;
  title: string;
  role: string;
  provider: string;
  model: string;
  status: ThreadStatus;
  compacting: boolean;
  asksQuestion: boolean;
  lastStop: StopReason | null;
  readOnly: boolean;
  branch: string | null;
  createdAt: string;
  updatedAt: string;
  /** Plain-language relative time since `updatedAt` (e.g. "2m ago", "just now"). */
  updatedAgo: string;
  /** Start timestamp for the live elapsed timer (compacting start, open turn start, or `updatedAt`). */
  startedAt: string | null;
  /** Concise 1-line activity snippet extracted from the loaded transcript, or `null`. */
  latestActivity: string | null;
  /** Number of tool/thinking items in the loaded transcript (0 when unloaded). */
  stepCount: number;
  /** Name of the remote computer when this helper runs on another Connect machine; `null` for local helpers. */
  machineName: string | null;
  /** True for a linked remote helper whose computer is currently offline / not loaded in `threads`. */
  offline: boolean;
}

export interface HelpersCounts {
  total: number;
  working: number;
  needsYou: number;
  done: number;
  failed: number;
}

export interface HelpersOverview {
  rows: readonly HelperRow[];
  counts: HelpersCounts;
  summaryLine: string;
}

const ACTIVITY_MAX_LEN = 140;

function statusRank(status: ThreadStatus): number {
  switch (status) {
    case "waiting_approval":
      return 0;
    case "running":
      return 1;
    case "error":
      return 2;
    case "idle":
      return 3;
  }
}

/** Clip text to `maxLen` characters without splitting a UTF-16 surrogate pair. */
function clipLine(text: string, maxLen = ACTIVITY_MAX_LEN): string {
  const clean = text.trim();
  if (clean.length <= maxLen) return clean;
  let cut = maxLen;
  const code = clean.charCodeAt(cut - 1);
  if (code >= 0xd800 && code <= 0xdbff) cut -= 1;
  return `${clean.slice(0, cut).trimEnd()}…`;
}

/** Last non-empty line from streaming or thinking text, clipped for 1-line display. */
function lastNonEmptyLine(text: string, maxLen = ACTIVITY_MAX_LEN): string {
  if (text.trim() === "") return "";
  const lines = text.split(/\r?\n/);
  for (let i = lines.length - 1; i >= 0; i--) {
    const trimmed = lines[i]!.trim();
    if (trimmed !== "") return clipLine(trimmed, maxLen);
  }
  return "";
}

function resolveStartedAt(meta: ThreadSnapshot["meta"], transcript: Transcript | undefined): string | null {
  if (meta.status === "running" && meta.compacting_since != null) {
    return meta.compacting_since;
  }
  if (transcript !== undefined) {
    for (let i = transcript.times.length - 1; i >= 0; i--) {
      const turn = transcript.times[i]!;
      if (turn.ended === null) return turn.started;
    }
  }
  return meta.compacting_since ?? meta.updated_at ?? null;
}

function extractLatestActivity(transcript: Transcript | undefined, isRunning: boolean): string | null {
  if (transcript === undefined) return null;

  const liveStream = lastNonEmptyLine(transcript.streaming, ACTIVITY_MAX_LEN);
  if (liveStream !== "") return liveStream;

  const liveThinking = lastNonEmptyLine(transcript.thinking, ACTIVITY_MAX_LEN);
  if (liveThinking !== "") return liveThinking;

  for (let i = transcript.items.length - 1; i >= 0; i--) {
    const item = transcript.items[i]!;
    if (item.type === "tool") {
      const headline = toolHeadline(item, item.result === null && isRunning);
      const combined =
        headline.secondary !== null && headline.secondary.trim() !== ""
          ? `${headline.primary} ${headline.secondary}`
          : headline.primary;
      const line = firstNonEmptyLine(combined.trim() !== "" ? combined : item.summary, ACTIVITY_MAX_LEN);
      if (line !== "") return line;
    } else if (item.type === "assistant") {
      const line = firstNonEmptyLine(item.text, ACTIVITY_MAX_LEN);
      if (line !== "") return line;
    } else if (item.type === "approval" && item.decision === null) {
      const line = firstNonEmptyLine(item.summary, ACTIVITY_MAX_LEN);
      if (line !== "") return line;
    } else if (item.type === "question" && item.resolved === null && item.questions.length > 0) {
      const firstQ = item.questions[0]!;
      const line = firstNonEmptyLine(firstQ.question || firstQ.header, ACTIVITY_MAX_LEN);
      if (line !== "") return line;
    } else if (item.type === "error") {
      const line = firstNonEmptyLine(item.message, ACTIVITY_MAX_LEN);
      if (line !== "") return line;
    }
  }

  return null;
}

function countSteps(transcript: Transcript | undefined): number {
  if (transcript === undefined) return 0;
  let steps = 0;
  for (const item of transcript.items) {
    if (item.type === "tool" || item.type === "thinking") steps += 1;
  }
  return steps;
}

function formatSummaryLine(counts: HelpersCounts): string {
  if (counts.total === 0) return "No helpers";
  const parts: string[] = [];
  if (counts.working > 0) parts.push(`${counts.working} working`);
  if (counts.needsYou > 0) parts.push(`${counts.needsYou} needs you`);
  if (counts.failed > 0) parts.push(`${counts.failed} failed`);
  if (counts.done > 0) parts.push(`${counts.done} done`);
  const offline = counts.total - counts.working - counts.needsYou - counts.failed - counts.done;
  if (offline > 0) parts.push(`${offline} offline`);
  return parts.join(" · ");
}

/**
 * Build the live Helpers / swarm overview for `threadId`: all non-archived
 * local descendants plus linked remote helpers (`meta.remote_helpers`), ordered
 * active-first (`waiting_approval`, `running`, `error`, `idle`, offline
 * placeholders last; newest `updated_at` first within each bucket) plus
 * aggregate counts.
 */
export function buildHelpersOverview(
  threads: Readonly<Record<string, ThreadSnapshot>>,
  transcripts: Readonly<Record<string, Transcript>>,
  threadId: string,
  now = Date.now(),
  machineNames?: Readonly<Record<string, string>>,
): HelpersOverview {
  const descendants = helperDescendants(threads, threadId);
  const rows: HelperRow[] = [];
  const seen = new Set<string>([threadId]);
  let working = 0;
  let needsYou = 0;
  let done = 0;
  let failed = 0;

  const pushOnlineRow = (
    thread: ThreadSnapshot,
    parentId: string,
    depth: number,
    fallbackRole: string | null,
    machineName: string | null,
  ) => {
    const { meta } = thread;
    const transcript = transcripts[meta.id];
    const isRunning = meta.status === "running";
    const compacting = isRunning && meta.compacting_since != null;
    const asksQuestion =
      meta.asks_question === true ||
      (meta.status === "waiting_approval" && (transcript?.asking.length ?? 0) > 0);
    const chosenRole =
      meta.agent !== null && meta.agent.trim() !== ""
        ? meta.agent.trim()
        : fallbackRole !== null && fallbackRole.trim() !== ""
          ? fallbackRole.trim()
          : "sub-agent";
    const updatedAgo = !Number.isNaN(Date.parse(meta.updated_at)) ? ago(meta.updated_at, now) : "";

    if (meta.status === "running") working += 1;
    else if (meta.status === "waiting_approval") needsYou += 1;
    else if (meta.status === "error") failed += 1;
    else done += 1;

    rows.push({
      id: meta.id,
      parentId,
      depth,
      title: meta.title,
      role: chosenRole,
      provider: meta.target.provider,
      model: meta.target.model,
      status: meta.status,
      compacting,
      asksQuestion,
      lastStop: meta.last_stop ?? null,
      readOnly: meta.read_only,
      branch: meta.workspace?.branch ?? null,
      createdAt: meta.created_at,
      updatedAt: meta.updated_at,
      updatedAgo,
      startedAt: resolveStartedAt(meta, transcript),
      latestActivity: extractLatestActivity(transcript, isRunning),
      stepCount: countSteps(transcript),
      machineName,
      offline: false,
    });
  };

  for (const { thread, depth } of descendants) {
    if (seen.has(thread.meta.id)) continue;
    seen.add(thread.meta.id);
    pushOnlineRow(thread, thread.meta.parent!, depth, null, machineNames?.[thread.meta.id] ?? null);
  }

  const parent = threads[threadId];
  const remoteHelpers = parent?.meta.remote_helpers;
  if (remoteHelpers !== undefined) {
    for (const helper of remoteHelpers) {
      if (seen.has(helper.thread_id)) continue;
      seen.add(helper.thread_id);
      const remoteThread = threads[helper.thread_id];
      const displayMachine = machineNames?.[helper.thread_id] ?? helper.machine_name;
      if (remoteThread !== undefined) {
        if (remoteThread.meta.archived) continue;
        pushOnlineRow(remoteThread, threadId, 1, helper.agent ?? null, displayMachine);
      } else {
        const role =
          helper.agent !== undefined && helper.agent !== null && helper.agent.trim() !== ""
            ? helper.agent.trim()
            : "sub-agent";
        const title =
          helper.title !== undefined && helper.title.trim() !== "" ? helper.title.trim() : helper.thread_id;
        rows.push({
          id: helper.thread_id,
          parentId: threadId,
          depth: 1,
          title,
          role,
          provider: "",
          model: "",
          status: "idle",
          compacting: false,
          asksQuestion: false,
          lastStop: null,
          readOnly: false,
          branch: null,
          createdAt: parent?.meta.updated_at ?? "",
          updatedAt: "",
          updatedAgo: "",
          startedAt: null,
          latestActivity: `On ${displayMachine}`,
          stepCount: 0,
          machineName: displayMachine,
          offline: true,
        });
      }
    }
  }

  rows.sort((a, b) => {
    const rankA = a.offline ? 4 : statusRank(a.status);
    const rankB = b.offline ? 4 : statusRank(b.status);
    if (rankA !== rankB) return rankA - rankB;
    const timeDiff = (Date.parse(b.updatedAt) || 0) - (Date.parse(a.updatedAt) || 0);
    if (timeDiff !== 0) return timeDiff;
    return a.id.localeCompare(b.id);
  });

  const counts: HelpersCounts = {
    total: rows.length,
    working,
    needsYou,
    done,
    failed,
  };

  return {
    rows,
    counts,
    summaryLine: formatSummaryLine(counts),
  };
}
