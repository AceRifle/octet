// The message box, as T3 Code's composer has it (MIT, see THIRD-PARTY-NOTICES.md):
// one rounded card with the notes that apply at its top, the text, and a
// footer with "Attach files" at the left and, at the right, the model, a
// permission chip when the mode is not the usual one and the strip does not have it,
// the "…" menu, dictation and Send. The strip under it (RunStrip.tsx) has a new
// thread's choices, the branch and the permission mode.
// lib/composerbar.ts says what the footer holds in each state.

import {
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ClipboardEvent,
  type KeyboardEvent,
  type MouseEvent,
  type ReactNode,
} from "react";

import {
  appCommand,
  complete,
  completeAt,
  enterCompletes,
  KIND_WORD,
  matching,
  menuEntries,
  menuEntriesFor,
  menuMatch,
  step,
  type MenuEntry,
} from "../lib/commands";
import { contextPercent, WAIT_FOR_AI } from "../lib/format";
import { formatTokenCount, isClaudeCacheExpired } from "../lib/idlecompact";
import { useImeGuard } from "../lib/ime";
import { detectPastedSecrets, normalizeSecretName, replaceSecretsWithPlaceholders } from "../lib/secretpaste";
import { clearSendId } from "../lib/sendid";
import {
  ATTACH,
  footerParts,
  MORE_CONTROLS,
  OPEN_SETTINGS,
  overflowEntries,
  placeholderFor,
  STOP_LABEL,
  STOP_TITLE,
} from "../lib/composerbar";
import { uploadsProblem, type Pending } from "../lib/attachments";
import { ASIDE_CHIP, ASIDE_CHIP_ABOUT, asideStep, hasSomething, SWAP, SWAP_TEXT, SWAP_TITLE } from "../lib/aside";
import { bytesOf, pastedLine, pastesAsFile, undoInto } from "../lib/paste";
import { enterDoes, HELD, QUEUE_EDIT, queuedSinceWords, RESUME_ABOUT } from "../lib/queue";
import { nextThreadAfterSend } from "../lib/recentthreads";
import { parseBtwCommand } from "../lib/sidequestion";
import { matchesShortcut, shortcutHint, useShortcutsVersion } from "../lib/shortcuts";
import { boxAt, caretIn, slashMarks, spoken, type Box } from "../lib/slashmark";
import { SlashCard, TextLayer, useSlashCard } from "./SlashMark";
import { BY_OCTET } from "../lib/carryon";
import {
  boxes,
  cancelDictation,
  clearDictationCleanup,
  clearFailedDictation,
  finishDictationNow,
  retryFailedDictation,
  setVoice,
  showBox,
  toggleDictation,
  undoCleanedWords,
  unsent,
} from "../lib/dictation";
import { addToUnsent, deleteUnsent, setUnsent } from "../lib/unsent";
import { awayInThread, awayKind, readsCopy } from "../lib/machines";
import { focusesOnOpen, isNarrow, useKeyHints, useNarrow } from "../lib/narrow";
import {
  buttonWords,
  canPress,
  NO_FILES_IN_ANSWER,
  placeholderFor as answerPlaceholder,
  PREVIOUS,
  PREVIOUS_QUESTION,
  progressOf,
} from "../lib/questions";
import { stripContents } from "../lib/runstrip";
import { atTheComputer, dictationOffered, onPhone } from "../lib/phone";
import { GETTING_COPY_READY } from "../lib/projects";
import {
  accountsOf,
  addSecret,
  advanceQuestion,
  attachData,
  attachPastedText,
  bringBack,
  can,
  canForceStop,
  canIn,
  cancelDraftSync,
  CLEAR,
  clearAttachments,
  canSideQuestion,
  clearConversation,
  compactThread,
  sendSideQuestion,
  dequeue,
  dismissQueueRefusal,
  draftOf,
  editQueued,
  forceStopThread,
  forgetPaste,
  forkThread,
  getState,
  interrupt,
  loadCommands,
  machineOf,
  NEW_THREAD,
  openSettings,
  pastedNow,
  pickAttachments,
  previousQuestion,
  projectKey,
  putAside,
  questionDraftOf,
  questionOf,
  queueHeld,
  rememberFor,
  resumeQueue,
  runsOnNow,
  selectThread,
  send,
  steer,
  syncThreadDraft,
  takesFilesIn,
  toast,
  typeAnswer,
  undoPaste,
  useStore,
} from "../lib/store";
import type { CommandInfo, QueuedMessage, ThreadSnapshot } from "../lib/types";
import {
  clock,
  dictationLanguage,
  insertWords,
  languageName,
  languageSwitchLabel,
  micLabel,
  quickLanguages,
  throwAwayLabel,
} from "../lib/voice";
import { PendingAttachments } from "./Attachments";
import { LocalProjectOnRemoteBanner, SetupLine } from "./ProjectsThere";
import { QuestionPanel } from "./QuestionPanel";
import { ComposerModelPicker, PermissionChip } from "./ComposerModelPicker";
import { FoldersNeedUpdate } from "./Pickers";
import { RunStrip } from "./RunStrip";
import { Button, Dialog, Icon, IconButton, Popover, Spinner } from "./ui";

/**
 * Add a line to what is typed in a thread's message box, after whatever is
 * already there. Nothing is sent: the user sends it when they are ready.
 */
export function addToMessage(thread: string, line: string): void {
  addToUnsent(thread, line);
}

const NO_COMMANDS: readonly CommandInfo[] = [];
const NOTHING_ATTACHED: readonly Pending[] = [];

/**
 * A credential detected on paste and held strictly in ephemeral component
 * state until saved to Secrets, pasted as plain text, or dismissed.
 * Never persisted to localStorage, synced drafts, or logs.
 */
interface PendingPastedSecret {
  id: string;
  placeholder: string;
  name: string;
  masked: string;
  rawValue: string;
  saving: boolean;
  error: string | null;
}
/** What the copy of the text behind the box takes from the box, so that each line and letter lies where the box has it. */
const LAYER_FOLLOWS = [
  "font-family",
  "font-size",
  "font-weight",
  "font-style",
  "font-stretch",
  "font-variant",
  "font-kerning",
  "font-feature-settings",
  "font-variation-settings",
  // (Not the line height: the box has it as a ratio, and a copy in pixels rounds differently
  // after many lines. styles.css gives the layer the same ratio.)
  "letter-spacing",
  "word-spacing",
  "tab-size",
  "text-indent",
  "text-transform",
  "text-rendering",
  "padding-top",
  "padding-right",
  "padding-bottom",
  "padding-left",
] as const;

/** How many bars the loudness meter has: the last moments, the newest on the right. */
const BARS = 16;
const QUIET: readonly number[] = Array.from({ length: BARS }, () => 0);

function LevelBars() {
  const level = useStore((state) => state.voice.level);
  const [bars, setBars] = useState(QUIET);
  useEffect(() => setBars((before) => [...before.slice(1), level]), [level]);
  return (
    <span className="dictation-meter" aria-hidden="true">
      {bars.map((height, index) => (
        <span key={index} className="dictation-bar" style={{ height: `${Math.round(12 + height * 88)}%` }} />
      ))}
    </span>
  );
}

/** How long it has been listening, counted on a few times a second. */
function Listened({ since }: { since: number }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 250);
    return () => clearInterval(timer);
  }, []);
  return (
    <span className="dictation-clock" role="timer" aria-label="Time listened">
      {clock(now - since)}
    </span>
  );
}

/**
 * What a dictation is doing, above the message box's buttons. `at`: the box
 * this is. Settings → Voice shows the same strip for "Try it".
 */
export function DictationStrip({ at }: { at: string }) {
  const dictation = useStore((state) => state.voice.dictation);
  const failed = useStore((state) => state.voice.failedDictation);
  const keyHints = useKeyHints();
  // The message box keeps the keyboard: a click on the strip must not take it away.
  const keep = (event: MouseEvent) => event.preventDefault();
  if (dictation.phase === "idle") {
    if (failed === null || failed.key !== at) return null;
    return (
      <div className="dictation dictation-retry-bar" role="status">
        <span className="dictation-words">Dictation failed: {failed.message}</span>
        <span className="dictation-buttons">
          <Button size="small" onMouseDown={keep} onClick={() => void retryFailedDictation(at)}>
            Retry
          </Button>
          <Button kind="quiet" size="small" onMouseDown={keep} onClick={clearFailedDictation}>
            Dismiss
          </Button>
        </span>
      </div>
    );
  }
  if (dictation.phase !== "listening" && dictation.phase !== "transcribing") return null;
  const discard = (
    <Button kind="quiet" size="small" title={throwAwayLabel(keyHints)} onMouseDown={keep} onClick={cancelDictation}>
      Throw away
    </Button>
  );
  return (
    <div className="dictation" role="status">
      {dictation.phase === "listening" ? (
        <>
          <span className="dictation-dot" aria-hidden="true" />
          <LevelBars />
          <Listened since={dictation.since} />
          <span className="dictation-words">
            {dictation.key === at ? "Listening…" : "Listening for the message in another thread…"}
          </span>
          <span className="dictation-buttons">
            <Button size="small" onMouseDown={keep} onClick={() => toggleDictation(at)}>
              Done
            </Button>
            {discard}
          </span>
        </>
      ) : (
        <>
          <Spinner size={12} />
          <span className="dictation-words">Writing down what you said…</span>
          <span className="dictation-buttons">{discard}</span>
        </>
      )}
    </div>
  );
}

/** The language of dictation as it is said in the menu. */
function spokenName(code: string | null): string {
  return code === null ? "Different languages" : languageName(code);
}

/**
 * The footer's "…" menu (T3 Code's overflow): putting the message aside,
 * freeing up the AI's memory, and the language dictation listens for.
 */
function ComposerMenu({
  thread,
  busy,
  boxHas,
  aside,
  percent,
  canVoice,
  canSendAndNext,
  onAside,
  onSendAndNext,
}: {
  thread: string | null;
  busy: boolean;
  boxHas: boolean;
  aside: boolean;
  percent: number | null;
  canVoice: boolean;
  canSendAndNext: boolean;
  onAside: () => void;
  onSendAndNext: () => void;
}) {
  useShortcutsVersion();
  const chosen = useStore((state) => state.settings?.voice?.language ?? null);
  const spoken = useStore((state) => state.voice.spoken);
  // With one language spoken and none chosen, that one is what a dictation is in.
  const language = dictationLanguage(chosen, spoken);
  const dictating = useStore((state) => state.voice.dictation.phase !== "idle");
  const keyHints = useKeyHints();
  const entries = overflowEntries({
    thread: thread !== null,
    busy,
    boxHas,
    aside,
    percent,
    canVoice,
    languages: quickLanguages(spoken, chosen).map((code) => ({ code, label: spokenName(code) })),
    language,
    keyHints,
    asideShortcut: shortcutHint("stash_draft"),
    canSendAndNext,
    sendAndNextShortcut: shortcutHint("send_and_next"),
  });
  // The message box keeps the keyboard when a row is clicked.
  const keep = (event: MouseEvent) => event.preventDefault();
  return (
    <Popover
      width={256}
      align="end"
      side="top"
      sheet
      label={MORE_CONTROLS}
      button={({ open, toggle }) => (
        <button
          type="button"
          className={`cc cc-sm cc-icon ${open ? "cc-open" : ""}`}
          title={MORE_CONTROLS}
          aria-label={MORE_CONTROLS}
          aria-expanded={open}
          onClick={toggle}
        >
          <Icon name="ellipsis" size={16} />
        </button>
      )}
    >
      {(close) => (
        <div className="menu" role="menu" aria-label={MORE_CONTROLS}>
          {entries.map((entry, index) => {
            const separator = index > 0 && <div className="menu-separator" role="separator" />;
            switch (entry.kind) {
              case "send_and_next":
                return (
                  <div key="send_and_next">
                    {separator}
                    <button
                      type="button"
                      role="menuitem"
                      className="menu-item"
                      title={entry.title}
                      disabled={entry.disabled}
                      onMouseDown={keep}
                      onClick={() => {
                        close();
                        onSendAndNext();
                      }}
                    >
                      <Icon name="send" size={14} className="menu-item-icon" />
                      <span className="menu-item-text">{entry.label}</span>
                      {entry.shortcut !== "" && <kbd className="menu-shortcut">{entry.shortcut}</kbd>}
                    </button>
                  </div>
                );
              case "aside":
                return (
                  <div key="aside">
                    {separator}
                    <button
                      type="button"
                      role="menuitem"
                      className="menu-item"
                      title={entry.title}
                      disabled={entry.disabled}
                      onMouseDown={keep}
                      onClick={() => {
                        close();
                        onAside();
                      }}
                    >
                      <Icon name="tray" size={14} className="menu-item-icon" />
                      <span className="menu-item-text">{entry.label}</span>
                      {entry.shortcut !== "" && <kbd className="menu-shortcut">{entry.shortcut}</kbd>}
                    </button>
                  </div>
                );
              case "compact":
                return (
                  <div key="compact">
                    {separator}
                    <button
                      type="button"
                      role="menuitem"
                      className="menu-item"
                      title={entry.title}
                      disabled={entry.disabled}
                      onClick={() => {
                        close();
                        if (thread !== null) void compactThread(thread);
                      }}
                    >
                      <Icon name="layers" size={14} className="menu-item-icon" />
                      <span className="menu-item-text">{entry.label}</span>
                      {entry.detail !== null && <span className="menu-shortcut">{entry.detail}</span>}
                    </button>
                  </div>
                );
              case "languages":
                return (
                  <div key="languages" role="group" aria-label={entry.label}>
                    {separator}
                    <p className="menu-group-label" title={languageSwitchLabel(spokenName(language), onPhone())}>
                      {entry.label}
                    </p>
                    {entry.choices.map((choice) => (
                      <button
                        key={choice.code ?? "none"}
                        type="button"
                        role="menuitemradio"
                        aria-checked={choice.selected}
                        className={`menu-item menu-radio ${choice.selected ? "menu-radio-on" : ""}`}
                        disabled={dictating}
                        title={choice.code === null ? "Octet works it out each time" : undefined}
                        onClick={() => {
                          if (!choice.selected) setVoice({ language: choice.code });
                          close();
                        }}
                      >
                        <span className="menu-item-text">{choice.label}</span>
                        {choice.selected && <Icon name="check" size={14} className="menu-check" />}
                      </button>
                    ))}
                    <button
                      type="button"
                      role="menuitem"
                      className="menu-item"
                      onClick={() => {
                        close();
                        openSettings("voice");
                      }}
                    >
                      <span className="menu-item-text">{entry.more}</span>
                    </button>
                  </div>
                );
            }
          })}
        </div>
      )}
    </Popover>
  );
}

/** One queued message changed in place: Enter or the tick saves it, Escape leaves it as it was. */
function QueuedField({
  message,
  saving,
  onSave,
  onCancel,
}: {
  message: QueuedMessage;
  saving: boolean;
  onSave: (text: string) => void;
  onCancel: () => void;
}) {
  const [text, setText] = useState(message.text);
  const ime = useImeGuard();
  const field = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    const element = field.current;
    if (!element) return;
    element.focus();
    element.setSelectionRange(element.value.length, element.value.length);
  }, []);
  return (
    <>
      <textarea
        ref={field}
        className="text-input queued-field"
        rows={Math.min(4, Math.max(1, text.split("\n").length))}
        value={text}
        disabled={saving}
        spellCheck={false}
        aria-label="Change the queued message"
        onChange={(event) => setText(event.target.value)}
        onCompositionStart={ime.onCompositionStart}
        onCompositionEnd={ime.onCompositionEnd}
        onKeyDown={(event) => {
          if (ime.isComposing(event)) return;
          if (event.key === "Escape") {
            // Escape leaves the change, not the thread.
            event.preventDefault();
            event.stopPropagation();
            onCancel();
          } else if (event.key === "Enter" && !event.shiftKey) {
            event.preventDefault();
            onSave(text);
          }
        }}
      />
      <IconButton icon="check" size={14} label="Save the change (Enter)" disabled={saving} onClick={() => onSave(text)} />
      <IconButton icon="x" size={14} label="Leave it as it was (Esc)" disabled={saving} onClick={onCancel} />
    </>
  );
}

/**
 * The messages waiting for the current step to end: each can be changed
 * (capability `queue_edit`), steered in now or removed. A held queue
 * (capability `queue_held`) says so, with Resume.
 */
function QueueList({ thread }: { thread: ThreadSnapshot }) {
  const id = thread.meta.id;
  const held = useStore((state) => queueHeld(state, id));
  const editable = useStore((state) => canIn(state, id, QUEUE_EDIT));
  const refusal = useStore((state) => state.queueRefusals[id] ?? null);
  const [editing, setEditing] = useState<number | null>(null);
  const [saving, setSaving] = useState(false);
  const [now, setNow] = useState(() => Date.now());
  const queue = thread.queue;
  useEffect(() => {
    if (queue.length === 0) return;
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), 30_000);
    return () => clearInterval(timer);
  }, [queue.length]);
  useEffect(() => setEditing(null), [id]);
  // A message that went meanwhile is not being changed any more.
  useEffect(() => {
    if (editing !== null && !queue.some((message) => message.id === editing)) setEditing(null);
  }, [queue, editing]);

  const save = async (message: QueuedMessage, text: string) => {
    if (saving) return;
    const wanted = text.trim();
    if (wanted === message.text.trim()) return setEditing(null);
    setSaving(true);
    // A refusal is kept to be shown at the message, and the message stays as it was.
    await editQueued(id, message.id, wanted);
    setSaving(false);
    setEditing(null);
  };
  /** The refusal is about a message no longer in the queue: it is shown over the list. */
  const gone = refusal !== null && !queue.some((message) => message.id === refusal.id);
  const refused = (text: string) => (
    <li className="queued-refusal" role="status">
      <span>{text}</span>
      <IconButton icon="x" size={12} label="Dismiss" onClick={() => dismissQueueRefusal(id)} />
    </li>
  );

  return (
    <ul className="queue" aria-label="Queued messages">
      {held && (
        <li className="queue-held" role="status">
          <span className="queue-held-text">
            {thread.meta.waiting?.reason === "signed_out" ? "Waiting for sign-in" : HELD}
          </span>
          {thread.meta.waiting?.reason !== "signed_out" && (
            <Button kind="quiet" size="small" icon="play" title={RESUME_ABOUT} onClick={() => resumeQueue(id)}>
              Resume
            </Button>
          )}
        </li>
      )}
      {gone && refused(refusal.text)}
      {queue.map((message) => (
        <QueuedRow
          key={message.id}
          message={message}
          now={now}
          thread={id}
          editable={editable}
          editing={editing === message.id}
          saving={saving}
          onEdit={() => {
            dismissQueueRefusal(id);
            setEditing(message.id);
          }}
          onSave={(text) => void save(message, text)}
          onCancel={() => setEditing(null)}
          refusal={refusal !== null && refusal.id === message.id ? refused(refusal.text) : null}
        />
      ))}
    </ul>
  );
}

function QueuedRow({
  message,
  now,
  thread,
  editable,
  editing,
  saving,
  onEdit,
  onSave,
  onCancel,
  refusal,
}: {
  message: QueuedMessage;
  now: number;
  thread: string;
  editable: boolean;
  editing: boolean;
  saving: boolean;
  onEdit: () => void;
  onSave: (text: string) => void;
  onCancel: () => void;
  refusal: ReactNode;
}) {
  const files = message.attachments ?? [];
  const waitLabel = queuedSinceWords(message.queued_at, now);
  return (
    <>
      <li className={["queued", message.by_octet === true ? "queued-octet" : "", editing ? "queued-editing" : ""].filter(Boolean).join(" ")}>
        <span className="queued-tag">queued</span>
        {message.wait_for_helpers === true && <span className="queued-tag queued-helpers">waits for sub-agents</span>}
        {/* Octet's own message, carrying on by itself: not the person's. */}
        {message.by_octet === true && <span className="octet-said">{BY_OCTET}</span>}
        {editing ? (
          <QueuedField message={message} saving={saving} onSave={onSave} onCancel={onCancel} />
        ) : (
          <span className="queued-text">{message.text}</span>
        )}
        {!editing && waitLabel !== null && <span className="queued-since">{waitLabel}</span>}
        {files.length > 0 && (
          <span
            className="queued-files"
            title={files.map((entry) => entry.name).join(", ")}
            aria-label={`${files.length} ${files.length === 1 ? "file" : "files"} attached`}
          >
            <Icon name="clip" size={12} />
            {files.length}
          </span>
        )}
        {!editing && editable && <IconButton icon="pencil" size={14} label="Change this message before it is sent" onClick={onEdit} />}
        {!editing && (
          <Button
            kind="quiet"
            size="small"
            icon="bolt"
            title="Send it into the running work now"
            onClick={() => void steer(thread, { queueId: message.id })}
          >
            Steer
          </Button>
        )}
        {!editing && <IconButton icon="x" size={14} label="Remove from the queue" onClick={() => dequeue(thread, message.id)} />}
      </li>
      {refusal}
    </>
  );
}

/**
 * The footer's buttons while the AI's question is open (T3 Code's pending
 * actions in `ComposerPrimaryActions.tsx`): "Previous" from the second
 * question on, and the pill that says what sending does: "Next question",
 * "Submit answer", "Submit answers", "Submitting...".
 */
export function AnswerActions({
  thread,
  index,
  words,
  enabled,
  sending,
}: {
  thread: string;
  index: number;
  words: string;
  enabled: boolean;
  sending: boolean;
}) {
  // The message box keeps the keyboard when one is pressed.
  const keep = (event: MouseEvent) => event.preventDefault();
  return (
    <span className="answer-actions">
      {index > 0 && (
        <Button size="small" className="answer-previous" title={PREVIOUS_QUESTION} disabled={sending} onMouseDown={keep} onClick={() => previousQuestion(thread)}>
          {PREVIOUS}
        </Button>
      )}
      <button
        type="button"
        className="answer-send"
        disabled={!enabled}
        aria-busy={sending || undefined}
        onMouseDown={keep}
        onClick={() => void advanceQuestion(thread)}
      >
        {words}
      </button>
    </span>
  );
}

export function Composer({ thread }: { thread: ThreadSnapshot | null }) {
  const key = thread?.meta.id ?? NEW_THREAD;
  /** The engine that is running has dictation; else there is no button for it. */
  // (On a phone only where the machine that stands in can write it down: `dictationOffered`.)
  useShortcutsVersion();
  const canVoice = useStore((state) => can(state, "voice") && dictationOffered(can(state, "dictation")));
  const dictating = useStore((state) => state.voice.dictation.phase);
  /** On a phone files are chosen in the browser's own field, and go as data. */
  const fileField = useRef<HTMLInputElement>(null);
  // The next thread's choices are those of the computer it will run on.
  const draft = useStore(draftOf);
  /** The other computer this message box talks to; `undefined`: this one. */
  const machine = useStore((state) =>
    thread !== null ? machineOf(state, thread.meta.id) : state.machines[runsOnNow(state) ?? ""],
  );
  const there = machine?.id ?? null;
  const canFolders = useStore((state) => there === null || can(state, "folders", there));
  const localReady = useStore((state) => state.phase === "ready");
  // A computer that is off or out of reach is not sent anything: the line above the box says why.
  const connected = machine === undefined ? localReady : awayKind(machine) === null && (thread !== null || canFolders);
  const away = machine !== undefined ? awayInThread(machine) : null;
  /**
   * Connect's copy of the thread's computer is read (it is off or closed):
   * the box is there, but nothing in it changes the thread.
   */
  const reading = readsCopy(machine);
  /** Files can be attached here: on this computer, or sent to the thread's computer. */
  const takesFiles = useStore((state) => !reading && takesFilesIn(state, key));
  /** The first message is waiting for the thread's own copy to be made. */
  const preparing = useStore((state) => thread !== null && state.preparing[thread.meta.id] === true);
  const [text, setText] = useState(() => unsent.get(key) ?? "");
  const [stopRequested, setStopRequested] = useState(false);
  const currentKeyRef = useRef(key);
  currentKeyRef.current = key;
  const [sending, setSending] = useState(false);
  /** The files that go with the message being written. */
  const attached = useStore((state) => state.attached[key]) ?? NOTHING_ATTACHED;
  const box = useRef<HTMLTextAreaElement>(null);
  const narrow = useNarrow();
  const keyHints = useKeyHints();
  /** The project whose skills and commands can be typed as `/name` here. */
  // (A thread without a project has a folder of its own, but no project's skills.)
  const project = thread ? (thread.meta.no_project === true ? null : thread.meta.project_dir) : draft.project;
  /**
   * No account anywhere to send with (this computer's, the thread's computer's, or
   * another computer that is reached): the box says so, with the way to Settings.
   */
  const noAccount = useStore(
    (state) =>
      state.phase !== "starting" &&
      accountsOf(state, there).length === 0 &&
      state.accounts.length === 0 &&
      !Object.values(state.machines).some((entry) => entry.reach === "up" && entry.accounts.length > 0),
  );
  const listed = useStore((state) => state.commands[projectKey(project, there)]);
  const [caret, setCaret] = useState(0);
  const [focused, setFocused] = useState(false);
  /** The entry of the `/` menu the arrow keys are on. */
  const [active, setActive] = useState(0);
  /** The user moved to that entry with the arrow keys, so it is the one they mean. */
  const [moved, setMoved] = useState(false);
  /** The text for which Escape closed the `/` menu; typing on opens it again. */
  const [closedFor, setClosedFor] = useState<string | null>(null);
  /** Where the caret goes once the text chosen from the `/` menu is in the box. */
  const caretAfter = useRef<number | null>(null);
  const menuId = useId();
  /** "Enter steers" (Settings → General, this device). */
  const enterSteers = useStore((state) => state.enterSteers);
  /** The thread's engine starts new conversations (`/clear`). */
  const clears = useStore((state) => thread !== null && canIn(state, thread.meta.id, CLEAR));
  /** The thread's engine supports Hard Queue (`wait_for_helpers`). */
  const canHardQueue = useStore((state) => thread !== null && canIn(state, thread.meta.id, "hard_queue"));
  /** Whether any child sub-agent of the active thread is currently busy. */
  const hasBusyHelpers = useStore(
    (state) =>
      thread !== null &&
      Object.values(state.threads).some(
        (child) =>
          child.meta.parent === thread.meta.id &&
          (child.meta.status === "running" || child.meta.status === "waiting_approval"),
      ),
  );
  const [waitForHelpers, setWaitForHelpers] = useState(false);
  /** Prompt-cache expiry clock and per-thread/turn dismissal. */
  const [cacheNow, setCacheNow] = useState(() => Date.now());
  const [dismissedCacheFor, setDismissedCacheFor] = useState<string | null>(null);
  /** Pasted credentials held strictly in ephemeral React state (never persisted or synced). */
  const [pendingSecrets, setPendingSecrets] = useState<PendingPastedSecret[]>([]);
  const bypassSecretPasteRef = useRef(0);
  /** The message put aside in this box, if one is. */
  const aside = useStore((state) => state.asides[key] ?? null);
  /** Asking whether the message put aside and the one in the box swap. */
  const [swapping, setSwapping] = useState(false);
  /** The large paste that went as a file and can still be undone. */
  const pasted = useStore((state) => pastedNow(state, key));
  /** Most recent grammar/spelling cleanup undo chip for this box, if any. */
  const lastCleanup = useStore((state) => (state.voice.lastCleanup?.key === key ? state.voice.lastCleanup : null));
  /** The engine's refusal of a change to a queued message that has left the queue since. */
  const lostRefusal = useStore((state) =>
    thread !== null && thread.queue.length === 0 ? (state.queueRefusals[thread.meta.id] ?? null) : null,
  );
  /**
   * The AI's question with choices that waits (capability `questions`): the panel
   * above the box shows it, and the box takes the typed answer to the question
   * shown; sending answers it instead of sending a message (T3 Code's composer).
   */
  const question = useStore((state) => (thread !== null ? questionOf(state, thread.meta.id) : null));
  const mayForceStop = useStore((state) => (thread !== null ? canForceStop(state, thread.meta.id) : false));
  const questionDraft = useStore((state) => (thread !== null ? questionDraftOf(state, thread.meta.id) : undefined));
  const progress = question !== null ? progressOf(question.questions, questionDraft) : null;
  const answering = progress !== null;
  const answerSending = questionDraft?.sending === true;
  /** What the box holds: the typed answer while a question is open (the message waits meanwhile), else the message. */
  const boxText = progress !== null ? progress.draft.text : text;

  // The list is fetched when the thread (or the next thread's project) is
  // shown, and again when the window comes back to the front: a command file
  // may have been added meanwhile.
  useEffect(() => {
    const load = () => void loadCommands(project, there);
    load();
    window.addEventListener("focus", load);
    return () => window.removeEventListener("focus", load);
  }, [project, there]);

  const isThreadBusy = thread?.meta.status === "running" || thread?.meta.status === "waiting_approval";
  useEffect(() => {
    setStopRequested(false);
  }, [key, isThreadBusy]);

  useEffect(() => {
    setWaitForHelpers(false);
    setPendingSecrets([]);
  }, [key]);

  const cacheDismissKey = thread !== null ? `${thread.meta.id}:${thread.meta.last_turn_completed_at ?? ""}` : null;
  const cacheInfo = thread !== null ? isClaudeCacheExpired(thread, cacheNow) : null;
  const cacheQualifies = cacheInfo !== null;
  const cacheExpired = cacheInfo?.expired === true;

  useEffect(() => {
    setCacheNow(Date.now());
  }, [thread?.meta.id, thread?.meta.last_turn_completed_at]);

  useEffect(() => {
    if (!cacheQualifies || cacheExpired) return;
    const timer = setInterval(() => setCacheNow(Date.now()), 60_000);
    return () => clearInterval(timer);
  }, [cacheQualifies, cacheExpired, thread?.meta.id, thread?.meta.last_turn_completed_at]);

  useEffect(() => {
    const kept = unsent.get(key) ?? "";
    setText(kept);
    const element = box.current;
    if (!element) return;
    // In the phone layout a thread that is opened (or come back to) is read first: the
    // keyboard would cover half of it. It comes when the box is tapped. A new thread is
    // there to be written, so its box is ready at once.
    if (focusesOnOpen(key === NEW_THREAD, isNarrow())) element.focus();
    else return;
    // The cursor goes after what was typed before, where typing (or dictating) carries on.
    setCaret(kept.length);
    if (element.value === kept) element.setSelectionRange(kept.length, kept.length);
    else caretAfter.current = kept.length;
  }, [key]);

  useEffect(() => {
    const tell = (changed: string) => {
      if (changed === key) setText(unsent.get(key) ?? "");
    };
    boxes.add(tell);
    return () => void boxes.delete(tell);
  }, [key]);

  useLayoutEffect(() => {
    const element = box.current;
    if (!element) return;
    element.style.height = "auto";
    element.style.height = `${Math.min(element.scrollHeight, window.innerHeight * 0.4)}px`;
    if (caretAfter.current !== null) {
      element.setSelectionRange(caretAfter.current, caretAfter.current);
      caretAfter.current = null;
    }
  }, [boxText]);

  const change = (value: string) => {
    clearSendId(key);
    setText(value);
    const now = Date.now();
    if (value === "") deleteUnsent(key);
    else setUnsent(key, value, now);
    if (thread !== null) syncThreadDraft(thread.meta.id, value, now);
  };
  /** What is typed (or dictated, or chosen from the `/` menu) into the box: the answer while a question is open, else the message. */
  const changeBox = (value: string) => {
    if (answering && thread !== null) typeAnswer(thread.meta.id, value);
    else change(value);
  };
  const changeBoxNow = useRef(changeBox);
  changeBoxNow.current = changeBox;

  // Dictated words go in where the cursor is when they arrive, beside
  // whatever was typed meanwhile. Nothing is replaced and nothing is sent.
  useEffect(
    () =>
      showBox(key, (words) => {
        const element = box.current;
        if (!element) return;
        const done = insertWords(element.value, element.selectionStart, words);
        caretAfter.current = done.caret;
        setCaret(done.caret);
        // (Into the answer while a question is open: the box shows it.)
        changeBoxNow.current(done.text);
        element.focus();
      }),
    [key],
  );

  // (A thread read from Connect's copy is not stopped or steered from here.)
  const busy =
    !reading && thread !== null && (thread.meta.status === "running" || thread.meta.status === "waiting_approval");
  const target = thread?.meta.target ?? draft.target;
  const profile = thread ? thread.meta.profile : draft.profile;
  const account = thread ? thread.meta.account : draft.account;
  const permission = thread?.meta.permission ?? draft.permission;
  const hasText = text.trim() !== "";
  const queue = thread?.queue ?? [];
  const percent = thread ? contextPercent(thread.usage) : null;
  /** Files sent to another computer that are not all there yet: the message waits for them. */
  const notThere = machine !== undefined ? uploadsProblem(attached, machine.name) : null;

  const entries = useMemo(
    () =>
      menuEntries(listed ?? NO_COMMANDS, {
        compact: thread !== null && !busy,
        remember: project !== null,
        clear: thread !== null && !busy && clears,
        fork: thread !== null,
      }),
    [listed, thread !== null, busy, project, clears],
  );
  // (While a question is open the `/` menu works on the answer, as T3 Code's box does: what it chooses is text in it.)
  const match = focused && closedFor !== boxText ? menuMatch(boxText, Math.min(caret, boxText.length)) : null;
  const query = match?.query ?? null;
  const matches = useMemo(
    () => (match === null ? [] : matching(menuEntriesFor(entries, match.atStart), match.query)),
    [entries, match?.atStart, match?.query],
  );
  const menuOpen = matches.length > 0;
  const at = Math.min(active, matches.length - 1);
  const optionId = (index: number) => `${menuId}-${index}`;

  useEffect(() => {
    setActive(0);
    setMoved(false);
  }, [match?.start, match?.query]);

  // The `/name` mentions that sending would really use as a skill or command, drawn in
  // the link colour by the layer behind the box (lib/slashmark.ts says when). While a
  // token is still being typed and its menu is open, only that token stays plain so
  // earlier completed mentions stay highlighted.
  const steersNow = enterDoes(busy, enterSteers, false) === "steer";
  // (Not in an answer: it is sent as text, never used as a skill or command.)
  const marks = useMemo(() => {
    if (noAccount || reading || answering) return [];
    const all = slashMarks(text, listed, {
      thread: thread !== null,
      busy,
      clears,
      project: project !== null,
      steers: steersNow,
    });
    if (!menuOpen || match === null) return all;
    return all.filter((mark) => !(mark.start < match.end && mark.end > match.start));
  }, [
    menuOpen,
    match?.start,
    match?.end,
    noAccount,
    reading,
    answering,
    text,
    listed,
    thread !== null,
    busy,
    clears,
    project,
    steersNow,
  ]);
  const marked = marks.length > 0;
  const layer = useRef<HTMLDivElement>(null);
  const layerText = useRef<HTMLDivElement>(null);
  const card = useSlashCard();
  /** The caret is in the marked name: a screen reader is told what it is. */
  const caretMark = focused ? caretIn(marks, Math.min(caret, boxText.length)) : null;

  /**
   * The layer follows the box: its text settings as the box has them (whatever rule set
   * them: the phone layout's are larger), its width without a scroll bar, and where it is
   * scrolled to.
   */
  const followBox = () => {
    const element = box.current;
    const inner = layerText.current;
    if (!element || !inner) return;
    const style = getComputedStyle(element);
    for (const name of LAYER_FOLLOWS) inner.style.setProperty(name, style.getPropertyValue(name));
    inner.style.width = `${element.clientWidth}px`;
    inner.style.transform = `translate(${-element.scrollLeft}px, ${-element.scrollTop}px)`;
  };
  useLayoutEffect(followBox, [marked, boxText, marks]);
  useEffect(() => {
    const element = box.current;
    if (!marked || !element || typeof ResizeObserver === "undefined") return;
    let rafId = 0;
    const watch = new ResizeObserver(() => {
      if (rafId !== 0) return;
      rafId = requestAnimationFrame(() => {
        rafId = 0;
        followBox();
      });
    });
    watch.observe(element);
    return () => {
      if (rafId !== 0) cancelAnimationFrame(rafId);
      watch.disconnect();
    };
  }, [marked]);
  // What is typed or dictated takes the card away.
  useEffect(() => card.away(), [text]);

  /** The pointer over the box: on the marked name's rectangles, its card shows after a moment. */
  const onPointer = (event: MouseEvent<HTMLTextAreaElement>) => {
    if (!marked || !layer.current) return card.away();
    for (const span of layer.current.querySelectorAll<HTMLElement>(".slash-mark")) {
      const mark = marks.find((item) => String(item.start) === span.dataset.mark);
      const boxes: Box[] = [...span.getClientRects()].map((rect) => ({
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
      }));
      const hit = boxAt(boxes, event.clientX, event.clientY);
      if (mark && hit) return card.over(mark, hit);
    }
    card.away();
  };

  useEffect(() => {
    if (menuOpen) document.getElementById(optionId(at))?.scrollIntoView({ block: "nearest" });
  }, [menuOpen, at]);

  /** Put `/name ` in the box at the current `/` token, ready for the rest of the message. */
  const choose = (entry: MenuEntry) => {
    const done = match !== null ? completeAt(boxText, match, entry.name) : complete(entry.name);
    caretAfter.current = done.caret;
    setCaret(done.caret);
    changeBox(done.text);
    box.current?.focus();
  };

  const clear = (targetKey = key) => {
    // A new thread now has its own id; what was typed under "new" is done.
    cancelDraftSync(targetKey);
    deleteUnsent(targetKey);
    clearDictationCleanup(targetKey);
    if (currentKeyRef.current === targetKey) {
      setText("");
      setPendingSecrets([]);
    }
  };
  /** The message went: what was typed and what was attached are done with. */
  const sentAll = (targetKey = key) => {
    clear(targetKey);
    clearAttachments(targetKey);
    forgetPaste(targetKey);
  };

  /** The box has something to put aside: text, or files. */
  const boxHas = hasSomething(text, attached);
  /** Bring back the message put aside: what the box has now goes aside in its place. */
  const takeBack = () => {
    setSwapping(false);
    const back = bringBack(key, text);
    if (back === null) return;
    caretAfter.current = back.text.length;
    setCaret(back.text.length);
    change(back.text);
    box.current?.focus();
  };
  /** The key, the button and the chip: put the message aside, or bring it back (asking first when the box has something). */
  const toggleAside = () => {
    switch (asideStep(boxHas, aside !== null)) {
      case "put":
        if (putAside(key, text)) clear();
        box.current?.focus();
        return;
      case "bring":
        return takeBack();
      case "ask":
        return setSwapping(true);
      case "nothing":
        return;
    }
  };

  /** Undo the large paste: its file goes, and its text comes into the box where the cursor is. */
  const undoPasted = () => {
    const pastedText = undoPaste(key);
    if (pastedText === null) return;
    const done = undoInto(text, box.current?.selectionStart ?? text.length, pastedText);
    caretAfter.current = done.caret;
    setCaret(done.caret);
    change(done.text);
    box.current?.focus();
  };

  /** Undo the dictation grammar/spelling cleanup back to the raw transcribed words. */
  const undoDictationCleanup = () => {
    if (lastCleanup === null) return;
    const reverted = undoCleanedWords(boxText, lastCleanup);
    if (reverted !== null) {
      changeBox(reverted);
      box.current?.focus();
    }
    clearDictationCleanup(key);
  };

  const submit = async (how: "send" | "steer"): Promise<boolean> => {
    if (!hasText || sending || preparing || !connected) return false;
    if (notThere !== null) {
      toast("info", notThere);
      return false;
    }
    const sendingKey = key;
    const message = text.trim();
    // `/btw <question>` routes to the read-only side question pane without touching the main thread.
    if (thread !== null && canSideQuestion(getState(), thread)) {
      const btw = parseBtwCommand(message);
      if (btw !== null) {
        setSending(true);
        const done = await sendSideQuestion(thread.meta.id, btw);
        setSending(false);
        if (done) clear(sendingKey);
        return done;
      }
    }
    // Octet's own commands act here; nothing is sent to the AI.
    const own = appCommand(message, thread !== null && clears);
    if (own?.kind === "compact" && thread) {
      if (busy) {
        toast("info", WAIT_FOR_AI);
        return false;
      }
      setSending(true);
      const done = await compactThread(thread.meta.id);
      setSending(false);
      if (done) clear(sendingKey);
      return done;
    }
    if (own?.kind === "clear" && thread) {
      if (busy) {
        toast("info", WAIT_FOR_AI);
        return false;
      }
      setSending(true);
      const done = await clearConversation(thread.meta.id);
      setSending(false);
      if (done) clear(sendingKey);
      return done;
    }
    if (own?.kind === "fork" && thread) {
      setSending(true);
      const done = await forkThread(thread.meta.id, null);
      setSending(false);
      if (done) clear(sendingKey);
      return done;
    }
    if (own?.kind === "remember" && project !== null) {
      if (own.text === "") {
        toast("info", "Write what Octet should remember after /remember, for example: /remember we use pnpm");
        return false;
      }
      setSending(true);
      const done = await rememberFor(project, own.text, there);
      setSending(false);
      if (done) clear(sendingKey);
      return done;
    }
    setSending(true);
    // When it does not go, the text and the files stay, to be tried again.
    const sent =
      how === "steer" && thread
        ? await steer(thread.meta.id, { text: message, attachments: attached })
        : await send(message, attached, canHardQueue && waitForHelpers);
    setSending(false);
    if (sent) {
      setWaitForHelpers(false);
      sentAll(sendingKey);
    }
    return sent;
  };

  const submitAndNext = async () => {
    if (reading || answering || !hasText || sending || preparing || !connected) return;
    const nextId = nextThreadAfterSend(getState(), thread?.meta.id ?? null);
    const sent = await submit(enterDoes(busy, enterSteers, false));
    if (sent && nextId !== null) selectThread(nextId);
  };

  const compactNow = async () => {
    if (!thread || sending || preparing || !connected) return;
    setSending(true);
    const ok = await compactThread(thread.meta.id);
    setSending(false);
    if (ok && cacheDismissKey !== null) setDismissedCacheFor(cacheDismissKey);
  };

  const compactAndSend = async () => {
    if (!thread || !hasText || sending || preparing || !connected) return;
    if (notThere !== null) {
      toast("info", notThere);
      return;
    }
    const sendingKey = key;
    const message = text.trim();
    setSending(true);
    const ok = await compactThread(thread.meta.id);
    if (!ok) {
      setSending(false);
      return;
    }
    if (cacheDismissKey !== null) setDismissedCacheFor(cacheDismissKey);
    const sent = await send(message, attached, canHardQueue && waitForHelpers);
    setSending(false);
    if (sent) {
      setWaitForHelpers(false);
      sentAll(sendingKey);
    }
  };

  const renamePendingSecret = (id: string, nextRawName: string) => {
    const normalized = normalizeSecretName(nextRawName);
    const nextPlaceholder = `$secret(${normalized})`;
    const current = pendingSecrets.find((item) => item.id === id);
    if (!current) return;
    if (current.placeholder !== nextPlaceholder && text.includes(current.placeholder)) {
      change(text.replace(current.placeholder, nextPlaceholder));
    }
    setPendingSecrets((prev) =>
      prev.map((item) =>
        item.id === id ? { ...item, name: nextRawName, placeholder: nextPlaceholder, error: null } : item,
      ),
    );
  };

  const savePendingSecret = async (id: string) => {
    const item = pendingSecrets.find((entry) => entry.id === id);
    if (!item || item.saving) return;
    const finalName = normalizeSecretName(item.name);
    const finalPlaceholder = `$secret(${finalName})`;
    setPendingSecrets((prev) =>
      prev.map((entry) => (entry.id === id ? { ...entry, saving: true, error: null } : entry)),
    );
    const err = await addSecret({ name: finalName, rule: "ask", value: item.rawValue });
    if (err !== null) {
      setPendingSecrets((prev) =>
        prev.map((entry) => (entry.id === id ? { ...entry, saving: false, error: err } : entry)),
      );
      return;
    }
    if (item.placeholder !== finalPlaceholder && text.includes(item.placeholder)) {
      change(text.replace(item.placeholder, finalPlaceholder));
    }
    setPendingSecrets((prev) => prev.filter((entry) => entry.id !== id));
  };

  const pasteSecretPlain = (id: string) => {
    const item = pendingSecrets.find((entry) => entry.id === id);
    if (!item) return;
    if (text.includes(item.placeholder)) {
      change(text.replace(item.placeholder, item.rawValue));
    }
    setPendingSecrets((prev) => prev.filter((entry) => entry.id !== id));
    box.current?.focus();
  };

  const dismissPendingSecret = (id: string) => {
    setPendingSecrets((prev) => prev.filter((entry) => entry.id !== id));
  };

  /** A picture (or file) on the clipboard is attached instead of pasted as text. */
  const onPaste = (event: ClipboardEvent<HTMLTextAreaElement>) => {
    const bypassSecret = Date.now() <= bypassSecretPasteRef.current;
    bypassSecretPasteRef.current = 0;
    const files = [...event.clipboardData.files];
    // An answer is text only: a file waits until the question is answered or dismissed (T3 Code says so too).
    if (answering && files.length > 0) {
      event.preventDefault();
      toast("info", NO_FILES_IN_ANSWER);
      return;
    }
    if (files.length === 0) {
      // Very large text goes with the message as a file, where files can be attached; anything smaller is pasted.
      const pastedText = event.clipboardData.getData("text/plain");
      if (reading || answering) return;
      if (takesFiles && pastesAsFile(pastedText)) {
        event.preventDefault();
        void attachPastedText(key, pastedText, bytesOf(pastedText));
        return;
      }
      if (!bypassSecret && pastedText !== "") {
        const detected = detectPastedSecrets(pastedText);
        if (detected.length > 0) {
          event.preventDefault();
          const sanitized = replaceSecretsWithPlaceholders(pastedText, detected);
          const element = box.current;
          const selStart = element?.selectionStart ?? text.length;
          const selEnd = element?.selectionEnd ?? text.length;
          const nextText = text.slice(0, selStart) + sanitized + text.slice(selEnd);
          const nextCaret = selStart + sanitized.length;
          caretAfter.current = nextCaret;
          setCaret(nextCaret);
          change(nextText);
          const stamp = Date.now();
          setPendingSecrets((prev) => [
            ...prev,
            ...detected.map((match, idx) => ({
              id: `${stamp}-${idx}-${match.suggestedName}`,
              placeholder: `$secret(${match.suggestedName})`,
              name: match.suggestedName,
              masked: match.masked,
              rawValue: match.rawValue,
              saving: false,
              error: null,
            })),
          ]);
        }
      }
      return;
    }
    event.preventDefault();
    if (reading) return;
    void attachData(key, files);
  };

  const ime = useImeGuard();
  const onKey = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (ime.isComposing(event)) return;
    // Ctrl+Shift+V / Cmd+Shift+V explicitly bypasses inline secret detection on the following paste.
    if ((event.ctrlKey || event.metaKey) && event.shiftKey && event.key.toLowerCase() === "v") {
      bypassSecretPasteRef.current = Date.now() + 1500;
    }
    // A key takes the card of a marked name away; Escape does only that while it shows.
    if (card.shown !== null && event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      card.away();
      return;
    }
    card.away();
    // Put the message aside, and bring it back (customizable shortcut).
    if (matchesShortcut(event, "stash_draft")) {
      event.preventDefault();
      // (Not while a question is open: the box holds the answer, not the message.)
      if (!reading && !answering && !event.repeat) toggleAside();
      return;
    }
    // Send and go to next thread (customizable shortcut, default Mod+Shift+Enter).
    if (matchesShortcut(event, "send_and_next")) {
      if (!reading && !answering && hasText && !event.repeat) {
        event.preventDefault();
        void submitAndNext();
        return;
      }
    }
    if (menuOpen) {
      const plain = !event.shiftKey && !event.ctrlKey && !event.metaKey && !event.altKey;
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        setActive(step(at, event.key === "ArrowDown" ? 1 : -1, matches.length));
        setMoved(true);
        return;
      }
      // Tab always completes. Enter sends a name that is typed in full already.
      const completes = event.key === "Tab" || (event.key === "Enter" && enterCompletes(matches, query ?? "", at, moved));
      if (completes && plain) {
        event.preventDefault();
        choose(matches[at]!);
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        setClosedFor(boxText);
        return;
      }
    }
    if (event.key !== "Enter" || event.shiftKey) return;
    // Pressing Enter while dictation is recording stops recording and transcribes immediately.
    if (dictating === "listening" && finishDictationNow()) {
      event.preventDefault();
      return;
    }
    event.preventDefault();
    // While a question is open Enter does what the send button says: the next question, or the answers sent.
    if (answering && thread !== null) {
      if (!reading) void advanceQuestion(thread.meta.id);
      return;
    }
    void submit(enterDoes(busy, enterSteers, event.ctrlKey || event.metaKey));
  };

  /** What the strip under the box holds (lib/runstrip.ts): the permission mode is there, not in the footer. */
  const strip = stripContents({
    started: thread !== null,
    noAccount,
    reading,
    readOnly: thread?.meta.read_only === true,
    narrow,
  });
  const parts = footerParts({
    thread: thread !== null,
    busy,
    hasText,
    attachments: attached.length,
    reading,
    noAccount,
    takesFiles,
    canVoice,
    away,
    notThere,
    sending,
    preparing,
    connected,
    enterSteers,
    permission,
    readOnly: thread?.meta.read_only === true,
    permissionInStrip: strip.permission !== null,
  });
  const sendButton = parts.send;
  /** A note above the text, in the card (T3 Code's context strip): only while it applies. */
  /** The message put aside and the large paste act on the message: not shown while the box holds an answer. */
  const messageNotes = !reading && !answering;
  const showCacheChip =
    messageNotes && !noAccount && connected && thread !== null && cacheExpired && dismissedCacheFor !== cacheDismissKey;
  const notes =
    !noAccount &&
    ((lostRefusal !== null && thread !== null && !reading) ||
      showCacheChip ||
      (lastCleanup !== null && messageNotes) ||
      (pendingSecrets.length > 0 && messageNotes) ||
      (aside !== null && messageNotes) ||
      (pasted !== null && messageNotes) ||
      preparing ||
      away !== null);
  /** While a question is open: what the box does for it (T3 Code's: no files, no "…" menu, no dictation where nothing is typed). */
  const takesTyping = progress === null || progress.question.other;
  const boxDisabled = noAccount || (progress !== null && (!progress.question.other || answerSending || reading));
  const placeholder =
    progress !== null ? answerPlaceholder(progress.question) : placeholderFor({ newThread: thread === null, busy, noAccount });

  return (
    <div className="composer-wrap">
      {queue.length > 0 && thread && !reading && <QueueList thread={thread} />}
      {thread === null && machine !== undefined && away === null && <FoldersNeedUpdate machine={machine} />}
      {thread === null && machine !== undefined && away === null && !noAccount && (
        <LocalProjectOnRemoteBanner machine={machine} />
      )}
      {/* A new thread of this computer that may get its own copy: the project's set-up command, if it has one. */}
      {thread === null && machine === undefined && draft.project !== null && draft.isolation !== "folder" && !noAccount && (
        <SetupLine project={draft.project} />
      )}
      {/* The AI's question with choices, in the drawer over the box (T3 Code's top drawer). Connect's copy only reads. */}
      {answering && thread !== null && <QuestionPanel thread={thread.meta.id} answerable={!reading} />}

      <div className={`composer ${noAccount ? "composer-none" : ""} ${answering ? "composer-answering" : ""}`}>
        {notes && (
          <div className="composer-notes">
            {/* The engine refused a change to a queued message that has gone since. */}
            {lostRefusal !== null && thread && !reading && (
              <p className="composer-note composer-quiet" role="status">
                <span>{lostRefusal.text}</span>
                <IconButton icon="x" size={12} label="Dismiss" onClick={() => dismissQueueRefusal(thread.meta.id)} />
              </p>
            )}
            {showCacheChip && cacheInfo !== null && (
              <p className="composer-note composer-cache-chip" role="status">
                <Icon name="layers" size={13} />
                <span>Prompt cache expired ({formatTokenCount(cacheInfo.contextUsed)} tokens) ·</span>
                <Button
                  kind="quiet"
                  size="small"
                  disabled={sending || preparing}
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={() => void compactNow()}
                >
                  Compact now
                </Button>
                {hasText && notThere === null && (
                  <Button
                    kind="quiet"
                    size="small"
                    disabled={sending || preparing}
                    onMouseDown={(event) => event.preventDefault()}
                    onClick={() => void compactAndSend()}
                  >
                    Compact &amp; send
                  </Button>
                )}
                <IconButton
                  icon="x"
                  size={12}
                  label="Dismiss"
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={() => setDismissedCacheFor(cacheDismissKey)}
                />
              </p>
            )}
            {pendingSecrets.length > 0 && messageNotes && (
              <div className="composer-secret-card" role="region" aria-label="Detected pasted secrets">
                {pendingSecrets.map((item) => (
                  <div key={item.id} className="composer-secret-row">
                    <Icon name="key-round" size={13} />
                    <code className="composer-secret-masked">{item.masked}</code>
                    <input
                      type="text"
                      className="text-input composer-secret-name"
                      value={item.name}
                      disabled={item.saving}
                      aria-label="Secret name"
                      spellCheck={false}
                      onChange={(event) => renamePendingSecret(item.id, event.target.value)}
                    />
                    <Button
                      kind="primary"
                      size="small"
                      disabled={item.saving}
                      onClick={() => void savePendingSecret(item.id)}
                    >
                      {item.saving ? "Saving…" : "Save to Secrets"}
                    </Button>
                    <Button
                      kind="quiet"
                      size="small"
                      disabled={item.saving}
                      onClick={() => pasteSecretPlain(item.id)}
                    >
                      Paste as plain text
                    </Button>
                    <IconButton
                      icon="x"
                      size={12}
                      label="Dismiss"
                      disabled={item.saving}
                      onClick={() => dismissPendingSecret(item.id)}
                    />
                    {item.error !== null && (
                      <span className="composer-secret-error" role="alert">
                        {item.error}
                      </span>
                    )}
                  </div>
                ))}
              </div>
            )}
            {aside !== null && messageNotes && (
              <button
                type="button"
                className="chip aside-chip composer-aside"
                title={keyHints && shortcutHint("stash_draft") !== "" ? `${ASIDE_CHIP_ABOUT} (${shortcutHint("stash_draft")})` : ASIDE_CHIP_ABOUT}
                onMouseDown={(event) => event.preventDefault()}
                onClick={() => (boxHas ? setSwapping(true) : takeBack())}
              >
                <Icon name="tray" size={13} />
                <span className="chip-label">{ASIDE_CHIP}</span>
              </button>
            )}
            {pasted !== null && messageNotes && (
              <p className="composer-note composer-quiet" role="status">
                <Icon name="file" size={13} />
                <span>{pastedLine(pasted.name, pasted.bytes)}</span>
                <Button kind="quiet" size="small" onMouseDown={(event) => event.preventDefault()} onClick={undoPasted}>
                  Undo
                </Button>
              </p>
            )}
            {lastCleanup !== null && messageNotes && (
              <p className="composer-note composer-quiet composer-cleanup-chip" role="status">
                <Icon name="check" size={13} />
                <span>Dictation tidied</span>
                <Button
                  kind="quiet"
                  size="small"
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={undoDictationCleanup}
                >
                  Use raw words
                </Button>
                <IconButton
                  icon="x"
                  size={12}
                  label="Dismiss"
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={() => clearDictationCleanup(key)}
                />
              </p>
            )}
            {preparing && (
              <p className="composer-note" role="status">
                <Spinner size={12} /> {GETTING_COPY_READY}
              </p>
            )}
            {away !== null && (
              <p className="composer-note composer-away" role="status">
                <span className="dot dot-away" aria-hidden="true" />
                <span>{away}</span>
              </p>
            )}
          </div>
        )}
        {menuOpen && (
          <ul className="slash-menu" id={menuId} role="listbox" aria-label="Skills and commands">
            {matches.map((entry, index) => (
              <li
                key={`${index}-${entry.name}`}
                id={optionId(index)}
                role="option"
                aria-selected={index === at}
                className={`slash-item ${index === at ? "slash-item-active" : ""}`}
                // The text box keeps the keyboard: a click must not take it away.
                onMouseDown={(event) => event.preventDefault()}
                onMouseMove={() => index !== at && setActive(index)}
                onClick={() => choose(entry)}
              >
                <span className="slash-name">/{entry.name}</span>
                <span className="slash-about">{entry.description}</span>
                <span className="slash-kind">{KIND_WORD[entry.kind]}</span>
              </li>
            ))}
          </ul>
        )}
        <div className="composer-body">
          {/* (The message's files wait while the box holds an answer.) */}
          {!answering && <PendingAttachments at={key} list={attached} />}
          <div className="composer-field">
            {marked && <TextLayer text={text} marks={marks} layerRef={layer} innerRef={layerText} />}
            <textarea
              ref={box}
              className={marked ? "composer-text-marked" : undefined}
              rows={1}
              value={boxText}
              disabled={boxDisabled}
              placeholder={placeholder}
              onChange={(event) => {
                setCaret(event.target.selectionStart);
                setActive(0);
                setMoved(false);
                changeBox(event.target.value);
              }}
              onSelect={(event) => setCaret(event.currentTarget.selectionStart)}
              onFocus={() => setFocused(true)}
              onBlur={() => {
                setFocused(false);
                card.away();
              }}
              onCompositionStart={ime.onCompositionStart}
              onCompositionEnd={ime.onCompositionEnd}
              onKeyDown={onKey}
              onPaste={onPaste}
              onScroll={followBox}
              onMouseMove={onPointer}
              onMouseLeave={card.away}
              spellCheck={false}
              enterKeyHint={narrow ? "send" : undefined}
              aria-label="Message"
              aria-description={caretMark ? spoken(caretMark.entry) : undefined}
              role="combobox"
              aria-haspopup="listbox"
              aria-autocomplete="list"
              aria-expanded={menuOpen}
              aria-controls={menuOpen ? menuId : undefined}
              aria-activedescendant={menuOpen ? optionId(at) : undefined}
            />
          </div>
          {card.shown && <SlashCard mark={card.shown.mark} anchor={card.shown.anchor} />}
          {canVoice && !reading && <DictationStrip at={key} />}
        </div>
        <div className="composer-foot">
          {/* Where no file can be attached, nothing takes the button's place (nor while the box holds an answer). */}
          {parts.attach && !answering && (
            <span className="composer-foot-left">
              <IconButton
                icon="paperclip"
                label={ATTACH}
                className="composer-attach"
                onClick={() => (atTheComputer() ? void pickAttachments(key) : fileField.current?.click())}
              />
              {!atTheComputer() && (
                <input
                  ref={fileField}
                  type="file"
                  multiple
                  hidden
                  aria-hidden="true"
                  tabIndex={-1}
                  onChange={(event) => {
                    const files = [...(event.target.files ?? [])];
                    // The same file can be chosen again next time.
                    event.target.value = "";
                    void attachData(key, files);
                  }}
                />
              )}
            </span>
          )}
          <div className="composer-foot-right">
            <div className="composer-controls">
              {parts.openSettings && (
                <button type="button" className="cc cc-sm" onClick={() => openSettings("accounts")}>
                  <Icon name="circle-alert" size={16} />
                  <span className="cc-text">{OPEN_SETTINGS}</span>
                </button>
              )}
              {parts.model && (
                <ComposerModelPicker
                  target={target}
                  profile={profile}
                  account={account}
                  permission={permission}
                  readOnly={thread?.meta.read_only === true}
                  machine={there}
                />
              )}
              {parts.permission && <PermissionChip mode={permission} readOnly={thread?.meta.read_only === true} />}
              {parts.overflow && !answering && (
                <ComposerMenu
                  thread={thread?.meta.id ?? null}
                  busy={busy}
                  boxHas={boxHas}
                  aside={aside !== null}
                  percent={percent}
                  canVoice={canVoice}
                  canSendAndNext={
                    !reading &&
                    hasText &&
                    connected &&
                    !sending &&
                    !preparing &&
                    notThere === null &&
                    nextThreadAfterSend(getState(), thread?.meta.id ?? null) !== null
                  }
                  onAside={toggleAside}
                  onSendAndNext={() => void submitAndNext()}
                />
              )}
              {parts.mic && takesTyping && (
                <button
                  type="button"
                  className={`cc cc-sm cc-icon composer-mic ${dictating === "listening" ? "composer-mic-on" : ""}`}
                  title={micLabel(dictating === "listening", keyHints)}
                  aria-label={micLabel(dictating === "listening", keyHints)}
                  aria-pressed={dictating === "listening"}
                  disabled={dictating === "transcribing"}
                  // The message box keeps the keyboard.
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={() => toggleDictation(key)}
                >
                  {dictating === "starting" ? <Spinner size={14} /> : <Icon name="mic" size={16} />}
                </button>
              )}
            </div>
            <div className="composer-actions">
              {/* While a question is open: back to the one before, and the button that answers (T3 Code's pending actions). */}
              {progress !== null && thread !== null && !reading && (
                <AnswerActions
                  thread={thread.meta.id}
                  index={progress.index}
                  words={buttonWords(progress, answerSending)}
                  enabled={canPress(progress, answerSending) && connected}
                  sending={answerSending}
                />
              )}
              {parts.stop && thread && stopRequested && mayForceStop && (
                <button
                  type="button"
                  className="btn btn-sm btn-danger composer-force-stop"
                  title="Force stop immediately without waiting"
                  onClick={() => forceStopThread(thread.meta.id)}
                >
                  Force stop
                </button>
              )}
              {parts.stop && thread && (
                <button
                  type="button"
                  className="round round-stop"
                  title={STOP_TITLE}
                  aria-label={STOP_LABEL}
                  onClick={() => {
                    setStopRequested(true);
                    interrupt(thread.meta.id);
                  }}
                >
                  <svg width="12" height="12" viewBox="0 0 12 12" fill="currentColor" aria-hidden="true">
                    <rect x="2" y="2" width="8" height="8" rx="1.5" />
                  </svg>
                </button>
              )}
              {thread !== null && canHardQueue && !answering && (sendButton?.does === "queue" || hasBusyHelpers) && (
                <label
                  className="composer-hard-queue"
                  title="Hold this queued message until both the main thread and all active child sub-agents finish"
                  style={{
                    display: "inline-flex",
                    alignItems: "center",
                    gap: "4px",
                    fontSize: "12px",
                    color: "var(--muted)",
                    cursor: "pointer",
                    userSelect: "none",
                    marginRight: "4px",
                  }}
                >
                  <input
                    type="checkbox"
                    checked={waitForHelpers}
                    onChange={(event) => setWaitForHelpers(event.target.checked)}
                  />
                  <span>Wait for sub-agents</span>
                </label>
              )}
              {sendButton !== null && !answering && (
                <button
                  type="button"
                  className="round round-send"
                  title={sendButton.title}
                  aria-label={sendButton.label}
                  disabled={sendButton.disabled}
                  // A Ctrl-click does the other of queueing and steering, as Ctrl+Enter does.
                  onClick={(event) => void submit(enterDoes(busy, enterSteers, event.ctrlKey || event.metaKey))}
                >
                  {sendButton.does === "queue" ? (
                    <Icon name="list-plus" size={14} />
                  ) : sendButton.does === "steer" ? (
                    <Icon name="corner-up-right" size={14} />
                  ) : (
                    <svg width="14" height="14" viewBox="0 0 14 14" fill="none" aria-hidden="true">
                      <path d="M7 11.5V2.5M7 2.5L3 6.5M7 2.5L11 6.5" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
                    </svg>
                  )}
                </button>
              )}
            </div>
          </div>
        </div>
      </div>
      {/* T3 Code's strip under the box: a new thread's where it will run; the branch and the permission mode. */}
      {strip.shown && (
        <RunStrip machine={machine} canFolders={canFolders} contents={strip} mode={permission} thread={thread?.meta ?? null} />
      )}
      {swapping && (
        <Dialog
          title={SWAP_TITLE}
          onClose={() => setSwapping(false)}
          actions={
            <>
              <Button onClick={() => setSwapping(false)}>Cancel</Button>
              <Button kind="primary" onClick={takeBack}>
                {SWAP}
              </Button>
            </>
          }
        >
          {SWAP_TEXT}
        </Dialog>
      )}
    </div>
  );
}
