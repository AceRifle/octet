// A thread's conversation, turned from the engine's events into the things
// shown on screen. The same rules as the terminal window
// (`crates/octet-cli/src/tui/transcript.rs`), so both show the same chat.

import { attachmentsOf } from "./attachments";
import { answersOf, isAskTool, questionsOf } from "./questions";
import { secretUse, type SecretUse } from "./secrets";
import { serverUse, type ServerUse } from "./servers";
import {
  CLEARED_TEXT,
  COMPACTED_TEXT,
  type ApprovalDecision,
  type AskedQuestion,
  type Attachment,
  type ErrorKind,
  type OctetEvent,
  type QuestionAnswer,
  type Target,
} from "./types";

interface Placed {
  key: number;
  /** The stored event that put it here (`null`: one that was shown live only). */
  seq: number | null;
}

export type Item = Placed &
  (
    | {
        type: "user";
        text: string;
        steer: boolean;
        /** The files were recorded before this message, so they can be put back. */
        checkpoint: boolean;
        /** The files that went with the message. */
        attachments: readonly Attachment[];
        /** Octet's own message, carrying on by itself (not the person's). Missing: the person's. */
        byOctet?: true;
        /** Thread ID that sent this message via `thread_send`, if another thread sent it. */
        fromThread?: string | null;
        /** Title of the sending thread at the time it sent the message. */
        fromTitle?: string | null;
      }
    | { type: "assistant"; text: string }
    | { type: "thinking"; text: string }
    | {
        type: "tool";
        id: string;
        name: string;
        summary: string;
        result: { isError: boolean; output: string } | null;
        /** Human-readable description extracted from the call's input, when available. */
        label?: string;
        /** Full, untruncated command string extracted from the call's input (preserving internal newlines). */
        command?: string;
        /** Full, untruncated primary input text for non-command tools when multi-line or longer than `summary`. */
        inputText?: string;
        /** Raw structured tool input preserved for callers that inspect tool payloads (e.g. task lists). */
        input?: unknown;
        /** A use of one of the project's servers (Octet's server tools): which, where, and its line. Missing: another tool. */
        server?: ServerUse;
        /** A use of this computer's secrets (Octet's secret tools): which, the secrets its command names, and its line. Missing: another tool. */
        secret?: SecretUse;
      }
    | {
        type: "approval";
        id: string;
        summary: string;
        decision: ApprovalDecision | null;
        /** The tool that asks, and what it is about in full (an address, a script), as the event says. */
        tool?: string;
        detail?: unknown;
      }
    /**
     * The AI's questions with choices (capability `questions`). While open it
     * is drawn as the panel above the message box, not here; once closed, as
     * one row with the answers (`resolved`; `null` when it went without an
     * answer being recorded: the turn ended, the thread went back).
     */
    | {
        type: "question";
        id: string;
        questions: readonly AskedQuestion[];
        resolved: { answers: readonly QuestionAnswer[]; dismissed: boolean } | null;
      }
    | { type: "error"; message: string; kind: ErrorKind }
    | { type: "info"; text: string }
    | { type: "switch"; target: Target; account: string | null }
    | { type: "stopped" }
    /**
     * The thread went back to before a message; what came after it is no
     * longer shown. `message` is the start of that message, `files` whether
     * the files were put back too.
     */
    | { type: "rewound"; message: string; files: boolean }
    /** A new conversation starts here (`/clear`): drawn as a divider. */
    | { type: "cleared" }
    /** The conversation was compacted (`/compact`): drawn as a divider, with an optional expandable summary. */
    | { type: "compacted"; summary: string }
    /** A delegated sub-agent never started or stayed silent for the watchdog limit. */
    | { type: "helper_silent"; child: string; title: string; silentSecs: number; started: boolean }
    /** A non-blocking mid-turn notice sent by the AI (`notify_user`). */
    | { type: "agent_notice"; title: string; text: string; urgent: boolean }
  );

/** The divider where a new conversation starts in a thread (`CLEARED_DIVIDER` in event.rs). */
export const CLEARED_DIVIDER = "New conversation from here";
/** The divider where a conversation was compacted (`COMPACTED_DIVIDER` in event.rs). */
export const COMPACTED_DIVIDER = "Conversation compacted";

/** `Item` without its place; a helper because `Omit` does not spread over a union. */
type NewItem = Item extends infer I ? (I extends Item ? Omit<I, keyof Placed> : never) : never;

type Turn = { target: Target; account: string | null };

export interface Transcript {
  readonly items: readonly Item[];
  /** The answer being written right now. */
  readonly streaming: string;
  readonly thinking: string;
  readonly lastSeq: number | null;
  readonly lastTurn: Turn | null;
  /**
   * Every model and account the thread was on, with the event that put it
   * there, so that going back also goes back to who was working then.
   */
  readonly workers: readonly { seq: number; turn: Turn }[];
  /** Ids of the questions the AI is waiting on. */
  readonly pending: readonly string[];
  /**
   * The AI's questions with choices that wait for an answer, oldest first
   * (`question_request` without its `question_resolved`): the panel above the
   * message box shows the first.
   */
  readonly asking: readonly OpenQuestion[];
  /** The key the next item gets. Keys are never used twice, also after going back. */
  readonly nextKey: number;
  /**
   * Standing facts about how the thread runs here (`note` events, and the
   * same texts stored as `info` by older engines), oldest first: shown
   * aside, never as rows of the conversation. Read them with `threadNotes`.
   */
  readonly notes: readonly string[];
  /**
   * When each turn of the AI started and ended (`turn_started` and
   * `turn_completed`), oldest first, for the line "Worked for 2m 14s" over a
   * turn's work (lib/timeline.ts). The page's own: the terminal does not draw it.
   */
  readonly times: readonly TurnTime[];
}

/** A request of the AI's questions that waits for an answer: its id, and its questions as the page reads them. */
export interface OpenQuestion {
  id: string;
  questions: readonly AskedQuestion[];
}

/** One turn of the AI: where it began among the items, and when it started and ended. */
export interface TurnTime {
  /** How many items there were when it started: its items are this index and after. */
  at: number;
  started: string;
  /** `null` while it runs (or when its end was never stored). */
  ended: string | null;
}

export const EMPTY: Transcript = {
  items: [],
  streaming: "",
  thinking: "",
  lastSeq: null,
  lastTurn: null,
  workers: [],
  pending: [],
  asking: [],
  nextKey: 1,
  notes: [],
  times: [],
};

/** The question the panel above a thread's message box shows: the oldest that waits; `null` when none does. */
export function openQuestion(transcript: Transcript | undefined): OpenQuestion | null {
  return transcript?.asking[0] ?? null;
}

/** The position after the newest stored event seen, for catching up. */
export function nextSeq(transcript: Transcript): number {
  return transcript.lastSeq === null ? 0 : transcript.lastSeq + 1;
}

/** The `key` of the last message sent by the user (skipping Octet's own carry-on messages), or `null`. */
export function lastUserMessageKey(items: readonly Item[]): number | null {
  for (let i = items.length - 1; i >= 0; i--) {
    const item = items[i]!;
    if (item.type === "user" && item.byOctet !== true) return item.key;
  }
  return null;
}

/** Apply events in order. The transcript passed in is left untouched. */
export function applyEvents(before: Transcript, events: readonly OctetEvent[]): Transcript {
  if (events.length === 0) return before;
  let items = before.items;
  let itemsCopied = false;
  let workers = before.workers;
  let workersCopied = false;
  let pending = before.pending;
  let pendingCopied = false;
  let changed = false;

  const mutItems = (): Item[] => {
    if (!itemsCopied) {
      items = items.slice();
      itemsCopied = true;
    }
    return items as Item[];
  };
  const mutWorkers = (): { seq: number; turn: Turn }[] => {
    if (!workersCopied) {
      workers = workers.slice();
      workersCopied = true;
    }
    return workers as { seq: number; turn: Turn }[];
  };
  const mutPending = (): string[] => {
    if (!pendingCopied) {
      pending = pending.slice();
      pendingCopied = true;
    }
    return pending as string[];
  };
  const clearPending = (): void => {
    if (pending.length > 0) {
      pending = EMPTY.pending;
      pendingCopied = false;
    }
  };

  let streaming = before.streaming;
  let thinking = before.thinking;
  let lastSeq = before.lastSeq;
  let lastTurn = before.lastTurn;
  // (Copied only when it changes: the panel watching it is not drawn again for nothing.)
  let asking = before.asking;
  let nextKey = before.nextKey;
  let notes = before.notes;
  let times = before.times;

  /** Change the newest turn's time that has not ended yet (copied, never changed in place). */
  const endTurn = (ts: string) => {
    for (let at = times.length - 1; at >= 0; at--) {
      if (times[at]!.ended !== null) continue;
      times = times.map((time, index) => (index === at ? { ...time, ended: ts } : time));
      return;
    }
  };
  /** The number of the event being taken in (`null`: one that is not stored). */
  let applying: number | null = null;
  const push = (item: NewItem) => {
    mutItems().push({ ...item, key: nextKey++, seq: applying } as Item);
  };
  const noteWorker = () => {
    if (applying !== null && lastTurn !== null) mutWorkers().push({ seq: applying, turn: lastTurn });
  };
  const flush = () => {
    if (streaming.trim() !== "") push({ type: "assistant", text: streaming });
    streaming = "";
  };
  /** Replace the newest item that matches, keeping its place and key. */
  const replaceLast = (matches: (item: Item) => boolean, change: (item: Item) => Item) => {
    for (let at = items.length - 1; at >= 0; at--) {
      const item = items[at]!;
      if (matches(item)) {
        mutItems()[at] = change(item);
        return;
      }
    }
  };

  for (const event of events) {
    if (event.seq !== undefined && event.seq !== null) {
      // Around a (re)subscription the same event can arrive twice.
      if (lastSeq !== null && event.seq <= lastSeq) continue;
      lastSeq = event.seq;
      changed = true;
    }
    applying = event.seq ?? null;
    const kind = event.kind;
    switch (kind.type) {
      case "user_message":
        changed = true;
        push({
          type: "user",
          text: kind.text,
          steer: kind.steer ?? false,
          checkpoint: false,
          attachments: attachmentsOf(kind.attachments),
          ...(kind.by_octet === true ? { byOctet: true as const } : {}),
          ...(typeof kind.from_thread === "string" && kind.from_thread !== ""
            ? {
                fromThread: kind.from_thread,
                fromTitle: typeof kind.from_title === "string" && kind.from_title !== "" ? kind.from_title : null,
              }
            : {}),
        });
        break;
      case "assistant_delta":
        if (kind.text !== "") {
          streaming += kind.text;
          changed = true;
        }
        break;
      case "assistant_message":
        changed = true;
        streaming = "";
        push({ type: "assistant", text: kind.text });
        break;
      case "reasoning_delta":
        if (kind.text !== "") {
          thinking += kind.text;
          changed = true;
        }
        break;
      case "reasoning":
        changed = true;
        thinking = "";
        if (kind.text.trim() !== "") push({ type: "thinking", text: kind.text });
        break;
      case "tool_call": {
        changed = true;
        flush();
        const unwrapped = unwrapToolCall(kind.name, kind.input);
        const toolName = unwrapped.name;
        const toolInput = unwrapped.input;
        // Octet's own question: its row is the question's (question_request), not a tool's too.
        if (isAskTool(toolName)) break;
        // (The page's own: a server's use says the server and the command whole; the terminal says the tool.
        // A secret's use likewise says the secrets and the command whole.)
        const server = serverUse(toolName, toolInput);
        const secret = server === null ? secretUse(toolName, toolInput) : null;
        const said = server !== null ? server.summary : secret !== null ? secret.command : "";
        const summary = said !== "" ? said : toolSummary(toolName, toolInput);
        const label = toolLabel(toolName, toolInput);
        const command = server === null && secret === null ? toolCommand(toolInput) : undefined;
        const inputText =
          server === null && secret === null && command === undefined ? toolInputText(toolInput, summary) : undefined;
        push({
          type: "tool",
          id: kind.id,
          name: toolName,
          summary,
          result: null,
          ...(label !== undefined ? { label } : {}),
          ...(command !== undefined ? { command } : {}),
          ...(inputText !== undefined ? { inputText } : {}),
          ...(toolInput !== undefined ? { input: toolInput } : {}),
          ...(server !== null ? { server } : {}),
          ...(secret !== null ? { secret } : {}),
        });
        break;
      }
      case "tool_result":
        changed = true;
        replaceLast(
          (item) => item.type === "tool" && item.id === kind.id && item.result === null,
          (item) => ({ ...item, result: { isError: kind.is_error ?? false, output: kind.output ?? "" } }) as Item,
        );
        break;
      case "approval_request":
        changed = true;
        flush();
        mutPending().push(kind.id);
        push({ type: "approval", id: kind.id, summary: kind.summary, decision: null, tool: kind.tool, detail: kind.detail });
        break;
      case "approval_resolved":
        changed = true;
        if (pending.includes(kind.id)) {
          pending = pending.filter((id) => id !== kind.id);
          pendingCopied = true;
        }
        replaceLast(
          (item) => item.type === "approval" && item.id === kind.id,
          (item) => ({ ...item, decision: kind.decision }) as Item,
        );
        break;
      case "question_request": {
        // (Only what the contract names is read: a field from a newer engine is left out.)
        const questions = questionsOf(kind.questions);
        if (typeof kind.id !== "string" || kind.id === "" || questions.length === 0) break;
        if (asking.some((open) => open.id === kind.id)) break;
        changed = true;
        flush();
        asking = [...asking, { id: kind.id, questions }];
        push({ type: "question", id: kind.id, questions, resolved: null });
        break;
      }
      case "question_resolved": {
        changed = true;
        if (asking.some((open) => open.id === kind.id)) asking = asking.filter((open) => open.id !== kind.id);
        const dismissed = kind.dismissed === true;
        const resolved = { answers: dismissed ? [] : answersOf(kind.answers), dismissed };
        replaceLast(
          (item) => item.type === "question" && item.id === kind.id,
          (item) => ({ ...item, resolved }) as Item,
        );
        break;
      }
      case "turn_started": {
        changed = true;
        streaming = "";
        thinking = "";
        const now = { target: kind.target, account: kind.account ?? null };
        if (lastTurn !== null && !sameTurn(lastTurn, now)) {
          push({ type: "switch", target: now.target, account: now.account });
        }
        lastTurn = now;
        noteWorker();
        times = [...times, { at: items.length, started: event.ts, ended: null }];
        break;
      }
      case "turn_completed":
        changed = true;
        // Text that was streamed but never arrived as a finished block (the
        // AI was cut off) stays on screen.
        flush();
        endTurn(event.ts);
        thinking = "";
        clearPending();
        if (asking.length > 0) asking = EMPTY.asking;
        if (kind.stop === "interrupted") push({ type: "stopped" });
        break;
      case "error":
        changed = true;
        flush();
        push({ type: "error", message: kind.message, kind: kind.kind ?? "other" });
        break;
      case "info": {
        // The lines written for windows that do not draw dividers.
        if (kind.text === CLEARED_TEXT || kind.text === COMPACTED_TEXT) break;
        const last = items[items.length - 1];
        if (
          last?.type === "compacted" &&
          (kind.text === "Claude Code summarised the earlier conversation to make room." ||
            kind.text === "The conversation was compacted to free up memory.")
        ) {
          break;
        }
        changed = true;
        // (An older engine stored a standing fact as an ordinary line.)
        if (isNoteText(kind.text)) notes = withNote(notes, kind.text);
        else push({ type: "info", text: kind.text });
        break;
      }
      case "note":
        changed = true;
        notes = withNote(notes, kind.text);
        break;
      case "cleared":
        changed = true;
        flush();
        push({ type: "cleared" });
        break;
      case "compacted":
        changed = true;
        flush();
        push({ type: "compacted", summary: (kind.summary ?? "").trim() });
        break;
      case "helper_silent":
        changed = true;
        flush();
        push({
          type: "helper_silent",
          child: kind.child,
          title: kind.title,
          silentSecs: kind.silent_secs,
          started: kind.started,
        });
        break;
      case "agent_notice":
        changed = true;
        flush();
        push({
          type: "agent_notice",
          title: kind.title,
          text: kind.text,
          urgent: kind.urgent === true,
        });
        break;
      // Another model or account took over in the middle of the work (the
      // line saying so comes as its own event). Questions the earlier one
      // asked went away with it.
      case "target_changed":
        changed = true;
        clearPending();
        if (asking.length > 0) asking = EMPTY.asking;
        if (lastTurn) lastTurn = { ...lastTurn, target: kind.target };
        noteWorker();
        break;
      case "account_changed":
        changed = true;
        clearPending();
        if (asking.length > 0) asking = EMPTY.asking;
        if (lastTurn) lastTurn = { ...lastTurn, account: kind.account ?? null };
        noteWorker();
        break;
      // The files were recorded for a message: it can be gone back to with
      // its files. (A message that was undone meanwhile is simply not found.)
      case "checkpoint":
        changed = true;
        replaceLast(
          (item) => item.type === "user" && item.seq === kind.message_seq,
          (item) => ({ ...item, checkpoint: true }) as Item,
        );
        break;
      // The thread went back to before the event `to_seq`: drop what that
      // undid and leave one quiet line in its place.
      case "rewound": {
        changed = true;
        streaming = "";
        thinking = "";
        clearPending();
        if (asking.length > 0) asking = EMPTY.asking;
        workers = workers.filter((worker) => worker.seq < kind.to_seq);
        workersCopied = true;
        lastTurn = workers[workers.length - 1]?.turn ?? null;
        // Everything from the first undone item on goes, also what was only
        // shown live in between.
        const first = items.findIndex((item) => item.seq !== null && item.seq >= kind.to_seq);
        let message = "";
        if (first !== -1) {
          const said = items.slice(first).find((item) => item.type === "user");
          if (said?.type === "user") message = said.text;
          mutItems().length = first;
          times = times.filter((time) => time.at < first);
        }
        push({ type: "rewound", message: startOf(message), files: kind.files ?? false });
        break;
      }
      default:
        // Rate limits, vendor session ids, and anything from a newer engine.
        break;
    }
  }
  if (!changed) return before;
  return {
    items,
    streaming,
    thinking,
    lastSeq,
    lastTurn,
    workers,
    pending,
    asking,
    nextKey,
    notes,
    times,
  };
}

/**
 * The beginnings of the two standing facts Antigravity's old way states
 * (`antigravity.rs`: `old_way`, `NO_QUESTIONS`). Engines before the `note`
 * event stored them as ordinary `info` lines, so older threads have them
 * that way; this lets the pages keep them out of the conversation all the
 * same. Nothing else is taken for a note.
 */
const OLD_NOTES = ["Antigravity runs the old way here:", "Antigravity cannot ask for your OK through Octet."];

/** Whether an `info` line is one of the standing facts older engines stored as `info` (see `OLD_NOTES`). */
export function isNoteText(text: string): boolean {
  return OLD_NOTES.some((start) => text.startsWith(start));
}

/** The notes with `text` as the newest; the same fact said again is listed once. */
function withNote(notes: readonly string[], text: string): readonly string[] {
  return [...notes.filter((known) => known !== text), text];
}

/** A thread's notes, oldest first (newest last): what "About this thread" shows. Empty: no mark. */
export function threadNotes(transcript: Transcript | undefined): readonly string[] {
  // (The same list every time there is none: a page that watches it is not drawn again for nothing.)
  return transcript?.notes ?? EMPTY.notes;
}

/** The first line of a message, cut to about sixty characters. */
function startOf(message: string): string {
  const line = (message.split("\n").find((entry) => entry.trim() !== "") ?? "").trim();
  const chars = Array.from(line);
  return chars.length > 60 ? chars.slice(0, 59).join("").trimEnd() + "…" : line;
}

/** The line shown where a thread went back. */
export function rewoundText(item: { message: string; files: boolean }): string {
  const what = item.message === "" ? "Went back to an earlier message" : `Went back to before “${item.message}”`;
  return `${what} ${item.files ? "(files were put back too)" : "(files left as they are)"}`;
}

/** Plain-language summary for a silent-helper watchdog notice. */
export function helperSilentText(item: { title: string; silentSecs: number; started: boolean }): string {
  const name = item.title.trim() || "sub-agent";
  if (!item.started) {
    return `Helper “${name}” never started.`;
  }
  const mins = Math.round(item.silentSecs / 60);
  const span = mins >= 2 ? `${mins} minutes` : mins === 1 ? "1 minute" : `${item.silentSecs} seconds`;
  return `Helper “${name}” hasn't answered for ${span}.`;
}

function sameTurn(a: Turn, b: Turn): boolean {
  return a.account === b.account && sameTarget(a.target, b.target);
}

export function sameTarget(a: Target, b: Target): boolean {
  return (
    a.provider === b.provider &&
    a.model === b.model &&
    (a.effort ?? null) === (b.effort ?? null) &&
    canonical(a.options ?? {}) === canonical(b.options ?? {})
  );
}

function canonical(options: Record<string, unknown>): string {
  return JSON.stringify(Object.keys(options).sort().map((key) => [key, options[key]]));
}

const BROWSER_TOOLS = [
  "browser_open",
  "browser_snapshot",
  "browser_act",
  "browser_wait_for",
  "browser_evaluate",
  "browser_console",
  "browser_set",
  "browser_tabs",
  "browser_close",
];

const THREAD_TOOLS = [
  "thread_list",
  "thread_read",
  "thread_diff",
  "thread_create",
  "thread_send",
  "thread_stop",
];

const DIRECT_OCTET_TOOLS = new Set([
  "skill",
  "delegate",
  "ask",
  "notify_user",
  ...BROWSER_TOOLS,
  ...THREAD_TOOLS,
  "server_list",
  "server_run",
  "server_upload",
  "server_download",
  "server_sync",
  "secret_list",
  "secret_run",
  "computer_windows",
  "computer_snapshot",
  "computer_act",
  "computer_screenshot",
  "computer_wait",
  "computer_launch",
  "computer_release",
]);

function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

/**
 * Unwrap legacy Antigravity `call_mcp_tool` events (`name: "shell"` with
 * `ServerName`/`ToolName`/`Arguments`) and deferred gateway wrappers
 * (`tool_call`, `octet_call_tool`, `mcp_call`) so old and new transcripts
 * show the real tool name, category, and arguments.
 */
export function unwrapToolCall(name: string, input: unknown): { name: string; input: unknown } {
  let currentName = name;
  let currentInput = input;

  if ((currentName === "shell" || currentName === "tool") && isRecord(currentInput)) {
    const hasCommand =
      currentInput.command !== undefined ||
      currentInput.cmd !== undefined ||
      currentInput.CommandLine !== undefined ||
      currentInput.command_line !== undefined ||
      currentInput.commandLine !== undefined;
    const server = typeof currentInput.ServerName === "string" ? currentInput.ServerName.trim() : "";
    const tool = typeof currentInput.ToolName === "string" ? currentInput.ToolName.trim() : "";
    if (!hasCommand && server !== "" && tool !== "") {
      currentName = `mcp__${server}__${tool}`;
      currentInput = isRecord(currentInput.Arguments) ? currentInput.Arguments : {};
    }
  }

  const trimmed = currentName.trim();
  const bareOctet = bareOctetTool(trimmed);
  if ((bareOctet === "tool_call" || trimmed === "octet_call_tool") && isRecord(currentInput)) {
    const innerName = typeof currentInput.name === "string" ? currentInput.name.trim() : "";
    if (innerName !== "") {
      if (trimmed === "octet_call_tool") {
        currentName = innerName;
        currentInput = isRecord(currentInput.arguments) ? currentInput.arguments : {};
      } else if (DIRECT_OCTET_TOOLS.has(innerName)) {
        currentName = `mcp__octet__${innerName}`;
        currentInput = isRecord(currentInput.arguments) ? currentInput.arguments : {};
      }
    }
  }

  const mcpCallBare = bareGatewayTool(currentName);
  if (mcpCallBare === "mcp_call" && isRecord(currentInput)) {
    const innerServer = typeof currentInput.server === "string" ? currentInput.server.trim() : "";
    const innerTool = typeof currentInput.tool === "string" ? currentInput.tool.trim() : "";
    if (innerServer !== "" && innerTool !== "") {
      currentName = `mcp__${innerServer}__${innerTool}`;
      currentInput = isRecord(currentInput.arguments) ? currentInput.arguments : {};
    }
  }

  return { name: currentName, input: currentInput };
}

function bareGatewayTool(name: string): string {
  let bare = name.trim();
  if (bare.endsWith("(octet-mcp MCP Server)")) bare = bare.slice(0, -"(octet-mcp MCP Server)".length).trimEnd();
  if (bare.startsWith("Run mcp_octet-mcp_")) {
    bare = bare.slice("Run mcp_octet-mcp_".length);
    if (bare.endsWith("?")) bare = bare.slice(0, -1);
    return bare;
  }
  for (const prefix of ["mcp__octet-mcp__", "octet-mcp__", "octet-mcp.", "octet-mcp/"]) {
    if (bare.startsWith(prefix)) {
      bare = bare.slice(prefix.length);
      break;
    }
  }
  return bare;
}

/** Octet's on-demand tool-search meta-tools (`tool_search`, `mcp_search`, `octet_find_tools`). */
export function toolSearchName(name: string): string | null {
  const trimmed = name.trim();
  if (trimmed === "octet_find_tools") return "octet_find_tools";
  const bareOctet = bareOctetTool(trimmed);
  if (bareOctet === "tool_search") return bareOctet;
  const bareGw = bareGatewayTool(trimmed);
  if (bareGw === "mcp_search") return bareGw;
  return null;
}

function bareOctetTool(name: string): string {
  let bare = name.trim();
  if (bare.endsWith("(octet MCP Server)")) bare = bare.slice(0, -"(octet MCP Server)".length).trimEnd();
  if (bare.startsWith("Run mcp_octet_")) {
    bare = bare.slice("Run mcp_octet_".length);
    if (bare.endsWith("?")) bare = bare.slice(0, -1);
    return bare;
  }
  for (const prefix of ["mcp__octet__", "octet__", "octet.", "octet/", "octet_"]) {
    if (bare.startsWith(prefix)) {
      bare = bare.slice(prefix.length);
      break;
    }
  }
  return bare;
}

/** The browser tool a tool's name is, by any of the AI programs' namings (`browser_tool_name` in event.rs). */
export function browserToolName(name: string): string | null {
  const bare = bareOctetTool(name);
  return BROWSER_TOOLS.includes(bare) ? bare : null;
}

/** The Computer Use tool a tool's name is, by any of the AI programs' namings. */
export function computerToolName(name: string): string | null {
  const bare = bareOctetTool(name);
  return /^computer_[a-z_]+$/i.test(bare) ? bare.toLowerCase() : null;
}

/** The cross-thread tool a tool's name is, by any of the AI programs' namings. */
export function threadToolName(name: string): string | null {
  const bare = bareOctetTool(name);
  return THREAD_TOOLS.includes(bare) ? bare : null;
}

function shortThreadId(raw: string): string {
  let id = raw.trim();
  for (const prefix of ["t3-context://v1/thread/", "octet://thread/", "thread:", "mcp:"]) {
    if (id.toLowerCase().startsWith(prefix)) id = id.slice(prefix.length).trim();
  }
  if (id.toLowerCase().startsWith("thread_")) id = id.slice("thread_".length).trim();
  const clean = id.replace(CONTROL, "").replace(/\s+/g, "");
  if (/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(clean)) {
    return clean.slice(0, 8);
  }
  return clipText(clean, 16);
}

/** The folded line of a cross-thread tool's call. */
function threadSummary(tool: string, fields: Record<string, unknown>): string {
  const text = (name: string): string | null => {
    const value = fields[name];
    if (typeof value !== "string") return null;
    const trimmed = value.trim();
    return trimmed === "" ? null : trimmed;
  };
  const target = text("thread");
  const short = target !== null ? shortThreadId(target) : "";
  switch (tool) {
    case "thread_list": {
      const query = text("query");
      return query !== null ? `Searched threads for “${clipText(query.replace(/\s+/g, " "), 60)}”` : "Listed threads";
    }
    case "thread_read":
      return short !== "" ? `Read thread ${short}` : "Read a thread";
    case "thread_diff":
      return short !== "" ? `Checked diff of thread ${short}` : "Checked a thread's diff";
    case "thread_create": {
      const title = text("title");
      if (title !== null) return `Created thread “${clipText(title.replace(/\s+/g, " "), 60)}”`;
      return text("prompt") !== null ? "Started a thread" : "Created a thread";
    }
    case "thread_send":
      return short !== "" ? `Messaged thread ${short}` : "Messaged another thread";
    case "thread_stop":
      return short !== "" ? `Stopped thread ${short}` : "Stopped a thread";
    default:
      return tool;
  }
}

const CONTROL = /[\u0000-\u001f\u007f-\u009f]/g;

/** The host (and port) of an address: never a path or a query string. */
function hostOf(address: string): string {
  const trimmed = address.trim();
  if (trimmed === "" || trimmed.toLowerCase() === "about:blank") return "";
  const scheme = trimmed.indexOf("://");
  const rest = scheme >= 0 ? trimmed.slice(scheme + 3) : trimmed;
  let host = rest.split(/[/?#]/)[0] ?? "";
  const at = host.lastIndexOf("@");
  if (at >= 0) host = host.slice(at + 1);
  if (host.startsWith("www.")) host = host.slice(4);
  return Array.from(host.replace(CONTROL, "").replace(/\s/g, "")).slice(0, 80).join("");
}

/** The folded line of a browser tool's call (`browser_summary` in event.rs). */
function browserSummary(tool: string, fields: Record<string, unknown>): string {
  const text = (name: string): string | null => {
    const value = fields[name];
    if (typeof value !== "string") return null;
    const trimmed = value.trim();
    return trimmed === "" ? null : trimmed;
  };
  const named = text("element");
  let element: string | null = null;
  if (named !== null) {
    let short = named.replace(CONTROL, "").split(/\s+/).filter(Boolean).join(" ");
    const chars = Array.from(short);
    if (chars.length > 60) short = chars.slice(0, 59).join("") + "…";
    element = `“${short}”`;
  }
  const on = (verb: string, thing: string) => `${verb} ${element ?? thing}`;
  switch (tool) {
    case "browser_open": {
      const url = text("url");
      const port = fields.port;
      const host =
        url !== null ? hostOf(url) : typeof port === "number" && Number.isInteger(port) && port >= 0 ? `localhost:${port}` : "";
      return host === "" ? "Opened a page" : `Opened ${host}`;
    }
    case "browser_snapshot":
      return fields.screenshot === true ? "Read the page and took a picture of it" : "Read the page";
    case "browser_act": {
      if (Array.isArray(fields.steps) && fields.steps.length > 0) {
        if (fields.steps.length > 1) return `Ran ${fields.steps.length} actions on the page`;
        return browserSummary("browser_act", fields.steps[0]);
      }
      switch (text("action")?.toLowerCase()) {
        case "click": {
          const button = text("button")?.toLowerCase();
          if (button === "right") return on("Right-clicked", "on the page");
          if (button === "middle") return on("Middle-clicked", "on the page");
          if (fields.double === true) return on("Double-clicked", "on the page");
          return on("Clicked", "on the page");
        }
        case "double_click":
          return on("Double-clicked", "on the page");
        case "right_click":
          return on("Right-clicked", "on the page");
        case "middle_click":
          return on("Middle-clicked", "on the page");
        case "drag":
          return on("Dragged", "on the page");
        case "type":
        case "fill":
          return on("Typed into", "the page");
        case "press": {
          const key = text("key");
          return key !== null && key.length <= 30 && !/\s/.test(key) ? `Pressed ${key}` : "Pressed a key";
        }
        case "choose":
        case "select":
          return on("Chose an option in", "the page");
        case "check":
          return on("Checked", "a box");
        case "uncheck":
          return on("Unchecked", "a box");
        case "hover":
          return on("Pointed at", "the page");
        case "scroll":
          return "Scrolled the page";
        case "dialog":
          return "Answered the page's dialog";
        default:
          return "Acted on the page";
      }
    }
    case "browser_wait_for":
      return "Waited for the page";
    case "browser_evaluate":
      return "Ran script in the page";
    case "browser_console":
      return "Read the page's console";
    case "browser_set": {
      const parts: string[] = [];
      const size = fields.size;
      if (typeof size === "string" && ["phone", "tablet", "desktop"].includes(size)) parts.push(`${size} size`);
      else if (size !== null && typeof size === "object" && !Array.isArray(size)) {
        const { width, height } = size as Record<string, unknown>;
        const whole = (n: unknown) => typeof n === "number" && Number.isInteger(n) && n >= 0;
        parts.push(whole(width) && whole(height) ? `${width} × ${height}` : "another size");
      }
      const scheme = text("scheme");
      if (scheme === "dark" || scheme === "light") parts.push(`${scheme} mode`);
      return parts.length === 0 ? "Changed the browser's settings" : `Set the browser to ${parts.join(", ")}`;
    }
    case "browser_tabs":
      return "Listed the browser's tabs";
    case "browser_close": {
      if (fields.all === true) return "Closed all tabs";
      const tab = text("tab");
      return tab !== null && tab.length <= 8 && /^[A-Za-z0-9]+$/.test(tab) ? `Closed tab ${tab}` : "Closed the current tab";
    }
    default:
      return "Used the browser";
  }
}

function formatKeyCombo(fields: Record<string, unknown>): string | null {
  const rawKey = typeof fields.key === "string" ? fields.key.trim() : "";
  if (rawKey === "" || rawKey.length > 30 || /\s/.test(rawKey) || CONTROL.test(rawKey)) return null;
  const parts: string[] = [];
  if (Array.isArray(fields.modifiers)) {
    for (const mod of fields.modifiers) {
      if (typeof mod !== "string") continue;
      const trimmed = mod.trim();
      if (trimmed === "") continue;
      const lower = trimmed.toLowerCase();
      if (lower === "ctrl" || lower === "control") parts.push("Ctrl");
      else if (lower === "alt" || lower === "option") parts.push("Alt");
      else if (lower === "shift") parts.push("Shift");
      else if (lower === "cmd" || lower === "command" || lower === "meta") parts.push("Cmd");
      else if (lower === "win" || lower === "super") parts.push("Win");
      else parts.push(lower[0]!.toUpperCase() + lower.slice(1));
    }
  }
  const displayKey = Array.from(rawKey).length === 1 ? rawKey.toUpperCase() : rawKey;
  parts.push(displayKey);
  return parts.join("+");
}

/** The folded line of a Computer Use tool's call (`computer_summary` in event.rs). */
function computerSummary(tool: string, fields: Record<string, unknown>): string {
  const text = (name: string): string | null => {
    const value = fields[name];
    if (typeof value !== "string") return null;
    const trimmed = value.trim();
    return trimmed === "" ? null : trimmed;
  };
  const cleanClip = (raw: string, limit = 60) =>
    clipText(raw.replace(CONTROL, "").split(/\s+/).filter(Boolean).join(" "), limit);
  switch (tool) {
    case "computer_windows":
      return "Listed desktop windows";
    case "computer_snapshot":
      return fields.screenshot === true ? "Read desktop window and took a screenshot" : "Read desktop window";
    case "computer_screenshot":
      return "Took a screenshot of desktop window";
    case "computer_release":
      return "Released desktop control";
    case "computer_wait": {
      const contains = text("contains");
      return contains !== null ? `Waited for “${cleanClip(contains)}”` : "Waited for desktop window";
    }
    case "computer_launch": {
      const app = text("app");
      if (app === null) return "Launched an application";
      const parts = app.split(/[/\\]/);
      const base = (parts[parts.length - 1] ?? "").trim();
      return `Launched ${cleanClip(base !== "" ? base : app)}`;
    }
    case "computer_act":
      switch (text("action")?.toLowerCase()) {
        case "focus":
          return "Focused desktop window";
        case "click":
        case "click_ref":
          return "Clicked in desktop window";
        case "double_click":
          return "Double-clicked in desktop window";
        case "right_click":
          return "Right-clicked in desktop window";
        case "type":
        case "set_value":
          return "Typed in desktop window";
        case "key": {
          const combo = formatKeyCombo(fields);
          return combo !== null ? `Pressed ${combo}` : "Pressed a key";
        }
        case "toggle_ref":
          return "Toggled a control";
        case "select_ref":
          return "Selected an option";
        case "scroll":
          return "Scrolled desktop window";
        case "drag":
          return "Dragged in desktop window";
        case "move":
          return "Moved pointer in desktop window";
        default:
          return "Acted on desktop window";
      }
    default:
      return "Used Computer Use";
  }
}

/** The folded line of an on-demand tool-search call (`tool_search`, `mcp_search`, `octet_find_tools`). */
function toolSearchSummary(fields: Record<string, unknown>): string {
  const query = typeof fields.query === "string" ? fields.query.trim() : "";
  if (query !== "" && query !== "*") {
    const clean = clipText(query.replace(CONTROL, "").split(/\s+/).filter(Boolean).join(" "), 60);
    return `Searched tools for “${clean}”`;
  }
  return "Listed available tools";
}

/** What a tool call is about, in one line (`tool_summary` in event.rs). */
export function toolSummary(tool: string, input: unknown): string {
  const unwrapped = unwrapToolCall(tool, input);
  tool = unwrapped.name;
  input = unwrapped.input;
  const fields = input !== null && typeof input === "object" && !Array.isArray(input) ? (input as Record<string, unknown>) : {};
  // The browser tools by any naming (an ACP program may name it only in the call's title:
  // then only for a call that is no command nor anything else of a known sort, since a
  // command's title can read like anything, and the line must show the command).
  const title = fields.title;
  const untyped = tool === "tool" && !("command" in fields) && !("cmd" in fields);
  const browser = browserToolName(tool) ?? (untyped && typeof title === "string" ? browserToolName(title) : null);
  if (browser !== null) return browserSummary(browser, fields);
  const computer = computerToolName(tool) ?? (untyped && typeof title === "string" ? computerToolName(title) : null);
  if (computer !== null) return computerSummary(computer, fields);
  if (toolSearchName(tool) !== null) return toolSearchSummary(fields);
  const threadTool = threadToolName(tool) ?? (untyped && typeof title === "string" ? threadToolName(title) : null);
  if (threadTool !== null) return threadSummary(threadTool, fields);
  const field = (names: string[]): string | null => {
    for (const name of names) {
      const value = fields[name];
      if (typeof value === "string") return value;
      if (Array.isArray(value)) return value.filter((part) => typeof part === "string").join(" ");
    }
    return null;
  };
  const summary =
    field(["command", "cmd"]) ??
    field(["file_path", "path", "notebook_path"]) ??
    field(["pattern", "query", "url", "description", "prompt"]) ??
    (input === null || input === undefined || (typeof input === "object" && Object.keys(input).length === 0)
      ? ""
      : JSON.stringify(input));
  const lines = summary.split("\n");
  let line = (lines[0] ?? "").trim();
  if (lines.length > 1) line += " …";
  const chars = Array.from(line);
  if (chars.length > 200) line = chars.slice(0, 199).join("") + "…";
  return line === "" ? tool : line;
}

const GENERIC_LABELS = new Set(["shell", "bash", "execute", "tool", "run_command", "command"]);

const COMMAND_TOOLS = new Set(["shell", "bash", "run_command", "powershell", "exec", "terminal", "command"]);
const READ_TOOLS = new Set(["read", "read_file", "view_file", "list_files", "list_dir", "glob", "ls", "notebookread"]);
const EDIT_TOOLS = new Set([
  "edit",
  "edit_file",
  "write",
  "write_file",
  "multiedit",
  "replace_file_content",
  "multi_replace_file_content",
  "notebookedit",
  "delete",
  "move",
  "apply_patch",
]);
const SEARCH_TOOLS = new Set([
  "search",
  "grep",
  "grep_search",
  "find_by_name",
  "ripgrep",
  "websearch",
  "search_web",
  "fetch",
  "webfetch",
]);
const AGENT_TOOLS = new Set(["delegate", "agent", "task", "invoke_subagent"]);

function asFields(input: unknown): Record<string, unknown> {
  return input !== null && typeof input === "object" && !Array.isArray(input) ? (input as Record<string, unknown>) : {};
}

function clipText(text: string, limit: number): string {
  const chars = Array.from(text);
  return chars.length > limit ? chars.slice(0, limit - 1).join("").trimEnd() + "…" : text;
}

/** Human-readable description from a tool call's input (`toolSummary`, `description`, `title`), skipping generic names. */
function toolLabel(tool: string, input: unknown): string | undefined {
  if (threadToolName(tool) !== null || computerToolName(tool) !== null || toolSearchName(tool) !== null) return undefined;
  const fields = asFields(input);
  const toolLower = tool.trim().toLowerCase();
  for (const key of ["toolSummary", "description", "title"]) {
    const value = fields[key];
    if (typeof value !== "string") continue;
    const clean = value.trim().replace(/\s+/g, " ");
    if (clean === "") continue;
    const lower = clean.toLowerCase();
    if (
      lower === toolLower ||
      GENERIC_LABELS.has(lower) ||
      browserToolName(clean) !== null ||
      computerToolName(clean) !== null ||
      threadToolName(clean) !== null ||
      toolSearchName(clean) !== null
    ) {
      continue;
    }
    return clipText(clean, 160);
  }
  return undefined;
}

/** Full, untruncated command string from a tool call's input, trimming only outer edges so internal newlines remain. */
function toolCommand(input: unknown): string | undefined {
  const fields = asFields(input);
  for (const key of ["command", "cmd", "CommandLine"]) {
    const value = fields[key];
    let raw: string | null = null;
    if (typeof value === "string") raw = value;
    else if (Array.isArray(value)) raw = value.filter((part): part is string => typeof part === "string").join(" ");
    if (raw === null) continue;
    const trimmed = raw.trim();
    if (trimmed !== "") return trimmed;
  }
  return undefined;
}

/** Full, untruncated primary text for non-command tools when multi-line or longer than `summary`. */
function toolInputText(input: unknown, summary: string): string | undefined {
  const fields = asFields(input);
  const field = (names: string[]): string | null => {
    for (const name of names) {
      const value = fields[name];
      if (typeof value === "string") return value;
      if (Array.isArray(value)) return value.filter((part): part is string => typeof part === "string").join(" ");
    }
    return null;
  };
  const raw =
    field(["file_path", "path", "notebook_path"]) ??
    field(["pattern", "query", "url", "prompt"]) ??
    (input === null || input === undefined || (typeof input === "object" && Object.keys(input).length === 0)
      ? ""
      : JSON.stringify(input));
  const text = raw.trim();
  if (text === "") return undefined;
  if (text.includes("\n") || text.length > summary.length) return text;
  return undefined;
}

export type ToolCategory = "command" | "read" | "edit" | "search" | "browser" | "computer" | "agent" | "other";

/** Broad category of a tool call, used for headlines and work-group summaries. */
export function toolCategory(item: Pick<Extract<Item, { type: "tool" }>, "name" | "command" | "server" | "secret">): ToolCategory {
  const lower = item.name.trim().toLowerCase();
  if (item.command !== undefined || item.server?.kind === "run" || item.secret?.kind === "run" || COMMAND_TOOLS.has(lower)) {
    return "command";
  }
  if (READ_TOOLS.has(lower)) return "read";
  if (EDIT_TOOLS.has(lower)) return "edit";
  if (SEARCH_TOOLS.has(lower)) return "search";
  if (browserToolName(item.name) !== null) return "browser";
  if (computerToolName(item.name) !== null) return "computer";
  if (toolSearchName(item.name) !== null) return "search";
  const threadTool = threadToolName(item.name);
  if (threadTool === "thread_list") return "search";
  if (threadTool === "thread_read" || threadTool === "thread_diff") return "read";
  if (threadTool !== null) return "agent";
  if (AGENT_TOOLS.has(lower) || lower.endsWith("__delegate")) return "agent";
  return "other";
}

/**
 * Extract the final path segment (filename) from a tool summary or path string,
 * returning `null` if empty, too long, contains spaces/newlines, or doesn't look
 * like a filename/path segment.
 */
export function shortFileName(raw: string | undefined): string | null {
  if (raw === undefined || typeof raw !== "string") return null;
  let text = raw.trim();
  if (text === "" || /[\r\n]/.test(text)) return null;
  if (/^https?:\/\//i.test(text)) return null;
  if (text.startsWith("{") || text.startsWith("[")) return null;
  text = text.replace(/\s*(?:…|\.{3})$/, "");
  text = text.replace(/^["'`]+/, "").replace(/["'`,;)\]}]+$/, "");
  text = text.replace(/:\d+(?:-\d+)?(?::\d+)?$/, "");
  if (text === "" || text.endsWith("/") || text.endsWith("\\")) return null;
  const parts = text.split(/[/\\]/);
  let segment = (parts[parts.length - 1] ?? "").trim();
  segment = segment.replace(/^["'`(\[{]+/, "").replace(/["'`,;)\]}…]+$/, "");
  segment = segment.replace(/:\d+(?:-\d+)?(?::\d+)?$/, "");
  if (segment === "" || segment === "." || segment === "..") return null;
  if (segment.length > 48) return null;
  if (/\s/.test(segment)) return null;
  if (/[<>:"|?*{}()=]/.test(segment)) return null;
  if (!/[A-Za-z0-9]/.test(segment)) return null;
  return segment;
}

/** Human-readable headline (primary label + optional secondary detail) for a tool row. */
export function toolHeadline(
  item: Extract<Item, { type: "tool" }>,
  running = false,
): { primary: string; secondary: string | null } {
  if (item.server !== undefined || item.secret !== undefined) {
    return { primary: item.name, secondary: null };
  }
  if (item.label !== undefined && item.label.trim() !== "") {
    return { primary: item.label.trim(), secondary: null };
  }
  if (
    browserToolName(item.name) !== null ||
    computerToolName(item.name) !== null ||
    threadToolName(item.name) !== null ||
    toolSearchName(item.name) !== null
  ) {
    return { primary: item.summary, secondary: null };
  }
  if (item.command !== undefined) {
    const collapsed = clipText(item.command.trim().replace(/\s+/g, " "), 120);
    return { primary: running ? "Running" : "Ran", secondary: collapsed === "" ? null : collapsed };
  }
  const category = toolCategory(item);
  const detail = item.summary !== item.name ? item.summary : null;
  if (category === "read" && detail !== null) {
    return { primary: running ? "Reading" : "Read", secondary: detail };
  }
  if (category === "edit" && detail !== null) {
    return { primary: running ? "Editing" : "Edited", secondary: detail };
  }
  if (category === "search" && detail !== null) {
    return { primary: running ? "Searching" : "Searched", secondary: detail };
  }
  if (category === "agent") {
    return { primary: running ? "Running sub-agent" : "Ran sub-agent", secondary: detail };
  }
  return { primary: item.name, secondary: detail };
}

/**
 * Very long output is cut in the middle: its start and its end matter most.
 * Snaps head/tail indices away from splitting a UTF-16 surrogate pair.
 */
export function clipOutput(output: string, limit = 20_000): string {
  if (output.length <= limit) return output;
  const half = Math.floor(limit / 2);
  let headEnd = half;
  if (headEnd > 0) {
    const code = output.charCodeAt(headEnd - 1);
    if (code >= 0xd800 && code <= 0xdbff) headEnd -= 1;
  }
  let tailStart = output.length - half;
  if (tailStart < output.length) {
    const code = output.charCodeAt(tailStart);
    if (code >= 0xdc00 && code <= 0xdfff) tailStart += 1;
  }
  if (headEnd >= tailStart) return output;
  const hidden = tailStart - headEnd;
  return `${output.slice(0, headEnd)}\n\n… ${hidden.toLocaleString()} characters not shown …\n\n${output.slice(tailStart)}`;
}

/** Fast first non-empty line scan without splitting the entire string. */
export function firstNonEmptyLine(text: string, maxLen = 200): string {
  const len = text.length;
  let i = 0;
  // Skip leading whitespace (spaces, tabs, CR, LF).
  while (i < len) {
    const c = text.charCodeAt(i);
    if (c === 32 || c === 9 || c === 10 || c === 13) {
      i++;
    } else {
      break;
    }
  }
  if (i >= len) return "";
  // Find end of this line (cap scan window to avoid scanning megabytes on a single line).
  const scanLimit = Math.min(len, i + maxLen + 64);
  let lineEnd = scanLimit;
  let hitNewline = false;
  for (let j = i; j < scanLimit; j++) {
    const c = text.charCodeAt(j);
    if (c === 10 || c === 13) {
      lineEnd = j;
      hitNewline = true;
      break;
    }
  }
  // Trim trailing spaces/tabs if we found the actual end of the line.
  let end = lineEnd;
  if (hitNewline || lineEnd === len) {
    while (end > i) {
      const c = text.charCodeAt(end - 1);
      if (c === 32 || c === 9) {
        end--;
      } else {
        break;
      }
    }
  }
  const truncated = end - i > maxLen || (!hitNewline && lineEnd < len);
  if (!truncated) return text.slice(i, end);
  let cut = Math.min(end, i + maxLen);
  if (cut > i) {
    const code = text.charCodeAt(cut - 1);
    if (code >= 0xd800 && code <= 0xdbff) cut -= 1;
  }
  return `${text.slice(i, cut)}…`;
}
