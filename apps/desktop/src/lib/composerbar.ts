// What the message box's footer holds in each state, as T3 Code's composer
// footer has it (MIT, see THIRD-PARTY-NOTICES.md): "Attach files" at the
// left; at the right the model control, a permission chip only when the mode
// is not the usual one and the strip under the box does not have it, the "…" menu of what is rarely needed, dictation, and
// the round Send (or, while the AI works, Stop and "Queue message"). No
// screen in here, so it is tested on its own (composerbar.test.ts).

import { PUT_ASIDE } from "./aside";
import { PERMISSIONS, WAIT_FOR_AI } from "./format";
import { ASIDE_KEY, enterDoes, keyFor } from "./queue";
import type { PermissionMode } from "./types";

/** The mode a thread has unless someone chose another: no chip is shown for it. */
export const USUAL_PERMISSION: PermissionMode = "ask";

/** The placeholders (T3 Code's "Ask anything. @ files, $ skills, / commands", with what Octet's box takes). */
export const PLACEHOLDER_THREAD = "Ask anything. / skills and commands";
export const PLACEHOLDER_NEW = "Ask anything to start a thread. / skills and commands";
export const PLACEHOLDER_QUEUE = "Queue a follow-up…";
export const PLACEHOLDER_NO_ACCOUNT = "Connect an account in Settings to send a message";

export const OPEN_SETTINGS = "Open Settings";
export const ATTACH = "Attach files";
export const MORE_CONTROLS = "More composer controls";
export const STOP_LABEL = "Stop generation";
export const STOP_TITLE = "Interrupt";
export const BRING_BACK = "Bring back the message put aside";
export const PUT_MESSAGE_ASIDE = "Put message aside";
export const FREE_MEMORY = "Free up memory";
export const FREE_MEMORY_ABOUT = "Summarise the conversation so far to free up memory.";
export const DICTATION_LANGUAGE = "Dictation language";
export const MORE_LANGUAGES = "More languages…";

/** What the box's placeholder says. */
export function placeholderFor(state: { newThread: boolean; busy: boolean; noAccount: boolean }): string {
  if (state.noAccount) return PLACEHOLDER_NO_ACCOUNT;
  if (state.busy) return PLACEHOLDER_QUEUE;
  return state.newThread ? PLACEHOLDER_NEW : PLACEHOLDER_THREAD;
}

/** What a click on the round button does. */
export type SendDoes = "send" | "queue" | "steer";

export interface SendButton {
  does: SendDoes;
  /** Said by a screen reader (T3 Code's: "Submit message", "Queue message", "Steer message"). */
  label: string;
  /** The tooltip: why it cannot go, or what a click and a modifier-click do. */
  title: string;
  disabled: boolean;
}

export interface FooterState {
  /** A thread that exists; `false`: the next new thread. */
  thread: boolean;
  /** The AI is working in it. */
  busy: boolean;
  hasText: boolean;
  attachments: number;
  /** Connect's copy of the thread's computer is read: nothing in it can be changed from here. */
  reading: boolean;
  /** No account anywhere to send a message with. */
  noAccount: boolean;
  /** Files can be attached here. */
  takesFiles: boolean;
  /** Dictation is offered. */
  canVoice: boolean;
  /** Why the thread's computer is not reached; `null`: it is (or it is this one). */
  away: string | null;
  /** Files still on their way to the thread's computer. */
  notThere: string | null;
  sending: boolean;
  preparing: boolean;
  connected: boolean;
  /** "Enter steers" (Settings → General). */
  enterSteers: boolean;
  permission: PermissionMode;
  readOnly: boolean;
  /** The strip under the box has the permission control (T3 Code's `permissionsShownInStrip`): no chip here. */
  permissionInStrip: boolean;
}

export interface FooterParts {
  attach: boolean;
  model: boolean;
  /** The permission chip (only for a mode that is not the usual one). */
  permission: boolean;
  overflow: boolean;
  mic: boolean;
  stop: boolean;
  /** The round Send; `null`: none (no account, or working with nothing typed). */
  send: SendButton | null;
  /** "Open Settings" in the place of everything else. */
  openSettings: boolean;
}

/** The modifier that steers (or queues) on a click, as T3 Code names it. */
const MODIFIER = "Ctrl";

/** What the round button does on a click (`withCtrl`: a Ctrl-click), as Enter does (lib/queue.ts). */
export function sendDoes(busy: boolean, enterSteers: boolean, withCtrl: boolean): SendDoes {
  if (!busy) return "send";
  return enterDoes(busy, enterSteers, withCtrl) === "steer" ? "steer" : "queue";
}

/** The round button's words while the AI works: a click queues (or steers) and the other way is a Ctrl-click. */
export function sendTitle(busy: boolean, enterSteers: boolean): string {
  if (!busy) return "Send (Enter)";
  // (The other way is always the key with Ctrl: lib/queue.ts.)
  const other = keyFor(enterSteers ? "send" : "steer", enterSteers);
  return enterSteers
    ? `Click to steer, ${MODIFIER}-click or ${other} to queue`
    : `Click to queue, ${MODIFIER}-click or ${other} to steer`;
}

const SEND_LABEL: Record<SendDoes, string> = {
  send: "Submit message",
  queue: "Queue message",
  steer: "Steer message",
};

/** The footer's controls in a state. */
export function footerParts(state: FooterState): FooterParts {
  if (state.noAccount) {
    // T3 Code's form: the model control gives way to the way to Settings; Send stays, and cannot be used.
    return {
      attach: false,
      model: false,
      permission: false,
      overflow: false,
      mic: false,
      stop: false,
      send: { does: "send", label: SEND_LABEL.send, title: PLACEHOLDER_NO_ACCOUNT, disabled: true },
      openSettings: true,
    };
  }
  const reading = state.reading;
  const does = sendDoes(state.busy, state.enterSteers, false);
  const why =
    state.away !== null
      ? state.away
      : state.notThere !== null
        ? state.notThere
        : !state.hasText && state.attachments > 0
          ? "Write a message to go with the files"
          : sendTitle(state.busy, state.enterSteers);
  // While the AI works and nothing is typed there is nothing to queue: Stop alone, as T3 Code has it.
  const send: SendButton | null =
    state.busy && !state.hasText && state.attachments === 0
      ? null
      : {
          does,
          label: SEND_LABEL[does],
          title: why,
          disabled: !state.hasText || state.sending || state.preparing || !state.connected || state.notThere !== null,
        };
  return {
    attach: !reading && state.takesFiles,
    model: !reading,
    permission: !reading && !state.permissionInStrip && (state.readOnly || state.permission !== USUAL_PERMISSION),
    overflow: !reading,
    mic: !reading && state.canVoice,
    stop: state.busy,
    send,
    openSettings: false,
  };
}

/** The permission chip: the mode's name and what it means (T3 Code's "Permissions: {mode}. {about}"). */
export function permissionChip(mode: PermissionMode, readOnly: boolean): { label: string; title: string } {
  if (readOnly) return { label: "Read-only", title: "Permissions: Read-only. This agent can only read; it cannot change files." };
  const entry = PERMISSIONS.find((candidate) => candidate.mode === mode);
  const label = entry?.label ?? mode;
  return { label, title: `Permissions: ${label}. ${entry?.about ?? ""}`.trim() };
}

/** One entry of the "…" menu. */
export type OverflowEntry =
  | { kind: "send_and_next"; label: string; shortcut: string; disabled: boolean; title: string }
  | { kind: "aside"; label: string; shortcut: string; disabled: boolean; title: string }
  | { kind: "compact"; label: string; detail: string | null; disabled: boolean; title: string }
  | { kind: "languages"; label: string; choices: { code: string | null; label: string; selected: boolean }[]; more: string };

export interface OverflowState {
  thread: boolean;
  busy: boolean;
  /** The box has something to put aside (text, or files). */
  boxHas: boolean;
  /** A message is put aside in this box. */
  aside: boolean;
  /** How full the AI's memory is; `null`: not said. */
  percent: number | null;
  /** Dictation is offered: its language is chosen here. */
  canVoice: boolean;
  /** The languages offered first, and the one in use. */
  languages: readonly { code: string | null; label: string }[];
  language: string | null;
  /** A shortcut can be said (a keyboard is there). */
  keyHints: boolean;
  /** Optional custom shortcut text for putting a message aside. */
  asideShortcut?: string;
  /** Whether "Send and go to next thread" is available right now. */
  canSendAndNext?: boolean;
  /** Optional custom shortcut text for "Send and go to next thread". */
  sendAndNextShortcut?: string;
}

/** The "…" menu: send & go next, putting the message aside, freeing up memory, the dictation language. */
export function overflowEntries(state: OverflowState): OverflowEntry[] {
  const entries: OverflowEntry[] = [];
  if (state.canSendAndNext === true) {
    entries.push({
      kind: "send_and_next",
      label: "Send and go to next thread",
      shortcut: state.keyHints ? (state.sendAndNextShortcut ?? "") : "",
      disabled: false,
      title: "Send this message and switch to the next thread",
    });
  }
  entries.push({
    kind: "aside",
    label: state.aside ? BRING_BACK : PUT_MESSAGE_ASIDE,
    shortcut: state.keyHints ? (state.asideShortcut ?? ASIDE_KEY) : "",
    disabled: !state.aside && !state.boxHas,
    title: state.aside ? BRING_BACK : PUT_ASIDE,
  });
  if (state.thread) {
    entries.push({
      kind: "compact",
      label: FREE_MEMORY,
      detail: state.percent !== null ? `${state.percent}% full` : null,
      disabled: state.busy,
      title: state.busy ? WAIT_FOR_AI : FREE_MEMORY_ABOUT,
    });
  }
  if (state.canVoice) {
    entries.push({
      kind: "languages",
      label: DICTATION_LANGUAGE,
      choices: state.languages.map((choice) => ({ ...choice, selected: choice.code === state.language })),
      more: MORE_LANGUAGES,
    });
  }
  return entries;
}
