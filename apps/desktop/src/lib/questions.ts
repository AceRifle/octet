// The AI's questions with choices (capability `questions`): the words of the
// panel above the message box, and the logic behind it, without a screen.
// The panel is T3 Code's pending-question panel (MIT, see
// THIRD-PARTY-NOTICES.md): `ComposerPendingUserInputPanel.tsx`, the answer
// rules of `client-runtime/src/state/pendingUserInput.ts`, the button's words
// of `ComposerPrimaryActions.tsx` and the placeholders of `ChatComposer.tsx`.
// Where the contract of the questions says otherwise (typed text beside
// chosen options for `multiple`, no empty answer), the contract wins.

import type { AskedQuestion, OctetEvent, QuestionAnswer, QuestionOption, Request } from "./types";

// ───────────────────────── the words ─────────────────────────

/** The × in the panel's header row. */
export const DISMISS = "Dismiss question without answering";
/** The header row's title, folded and unfolded. */
export const SHOW_QUESTION = "Show the question and its options";
export const HIDE_QUESTION = "Hide the question and its options";
/** The send button while a question is open. */
export const NEXT_QUESTION = "Next question";
export const SUBMIT_ANSWER = "Submit answer";
export const SUBMIT_ANSWERS = "Submit answers";
export const SUBMITTING = "Submitting...";
/** The button back to the question before (from the second question on). */
export const PREVIOUS = "Previous";
export const PREVIOUS_QUESTION = "Previous question";
/** The message box's placeholder: options only; typing only; options and typing. */
export const CHOOSE_ABOVE = "Choose an option above";
export const TYPE_ANSWER = "Type your answer";
export const TYPE_OR_CHOOSE = "Type your own answer, or leave this blank to use the selected option";
/** For a device that may only look: the sentence the approval cards use. */
export const ANSWER_ELSEWHERE = "It has to be answered on a device that may do more than look.";
/** The panel's own name, for a screen reader. */
export const PANEL_LABEL = "The AI's question";
/** The thread's mark in the list while a question is open (T3 Code's "Input"). */
export const INPUT_MARK = "Input";
/** The thread's row for a question once it is closed. */
export const ANSWERED_QUESTIONS = "Answered questions";
export const CLOSED_UNANSWERED = "Closed without an answer";
/** A file pasted or dropped while a question is open. */
export const NO_FILES_IN_ANSWER = "Files can't be added to a question answer. Answer or dismiss the question first, then add them to the message.";

/** How long a single choice stays in sight before the panel moves on (T3 Code's 200 ms). */
export const ADVANCE_MS = 200;

// ───────────────────────── reading the events ─────────────────────────

const text = (value: unknown): string => (typeof value === "string" ? value : "");

/** One option as the event has it; `null`: no label. Fields it does not know are left out. */
function optionOf(raw: unknown): QuestionOption | null {
  if (raw === null || typeof raw !== "object") return null;
  const fields = raw as Record<string, unknown>;
  const label = text(fields.label);
  if (label.trim() === "") return null;
  const description = text(fields.description);
  const preview = text(fields.preview);
  return {
    label,
    ...(description.trim() !== "" ? { description } : {}),
    ...(preview.trim() !== "" ? { preview } : {}),
  };
}

/**
 * The questions of a `question_request` as the page uses them: only the fields
 * the contract names (a field from a newer engine is left out), `header` ""
 * when missing, `other` always true when there are no options. A question
 * without an id or a text is left out.
 */
export function questionsOf(raw: unknown): AskedQuestion[] {
  if (!Array.isArray(raw)) return [];
  const read: AskedQuestion[] = [];
  for (const entry of raw) {
    if (entry === null || typeof entry !== "object") continue;
    const fields = entry as Record<string, unknown>;
    const id = text(fields.id);
    const question = text(fields.question);
    if (id === "" || question.trim() === "") continue;
    const options = Array.isArray(fields.options)
      ? fields.options.map(optionOf).filter((option): option is QuestionOption => option !== null)
      : [];
    read.push({
      id,
      header: text(fields.header),
      question,
      options,
      multiple: fields.multiple === true && options.length > 0,
      other: options.length === 0 || fields.other !== false,
    });
  }
  return read;
}

/**
 * Whether a tool is Octet's own `ask`, by any of the AI programs' namings
 * (`mcp__octet__ask`, `ask (octet MCP Server)`, `Run mcp_octet_ask`, …). Its
 * question is the question's own row, so its call is not drawn as a tool too.
 */
export function isAskTool(name: string): boolean {
  const bare = name.trim();
  if (bare.endsWith("(octet MCP Server)")) return bare.slice(0, -"(octet MCP Server)".length).trimEnd() === "ask";
  if (bare.startsWith("Run mcp_octet_")) return /^Run mcp_octet_ask\??$/.test(bare);
  for (const prefix of ["mcp__octet__", "octet__", "octet.", "octet/", "octet:", "octet_"]) {
    if (bare.startsWith(prefix)) return bare.slice(prefix.length) === "ask";
  }
  return false;
}

/** The answers of a `question_resolved`, as the contract shapes them. */
export function answersOf(raw: unknown): QuestionAnswer[] {
  if (!Array.isArray(raw)) return [];
  return raw.flatMap((entry): QuestionAnswer[] => {
    if (entry === null || typeof entry !== "object") return [];
    const fields = entry as Record<string, unknown>;
    const id = text(fields.id);
    if (id === "") return [];
    const labels = Array.isArray(fields.labels) ? fields.labels.filter((label): label is string => typeof label === "string") : [];
    return [{ id, labels, text: text(fields.text) }];
  });
}

// ───────────────────────── answering ─────────────────────────

/** What has been chosen and typed for one question so far. */
export interface Draft {
  /** The chosen options' labels, in the order they were chosen. */
  labels: readonly string[];
  /** What was typed in the message box for it. */
  text: string;
}

export const NO_DRAFT: Draft = { labels: [], text: "" };

/** One open request's answers being made: which question is shown, and what each has so far. */
export interface QuestionDraft {
  /** The request these answers are for (a newer one starts afresh). */
  request: string;
  /** The question shown, 0 first. */
  index: number;
  answers: Readonly<Record<string, Draft>>;
  /** The question whose options are folded away (T3 Code folds one question at a time). */
  collapsed: string | null;
  /** The answer (or the ×) went to the engine and has not been taken yet. */
  sending: boolean;
  /** The engine refused the last answer or ×: its own sentence. */
  refusal: string | null;
}

/** A fresh start for `request`. */
export function freshDraft(request: string): QuestionDraft {
  return { request, index: 0, answers: {}, collapsed: null, sending: false, refusal: null };
}

/**
 * The answers being made, once these events of `thread` are taken in: the
 * thread's go when its request is resolved, so a later request with the same
 * id (an AI program started again counts its requests afresh) starts with a
 * fresh panel, not one still "Submitting...".
 */
export function settledDrafts(
  drafts: Readonly<Record<string, QuestionDraft>>,
  thread: string,
  events: readonly OctetEvent[],
): Readonly<Record<string, QuestionDraft>> {
  const kept = drafts[thread];
  if (kept === undefined || !events.some(({ kind }) => kind.type === "question_resolved" && kind.id === kept.request)) return drafts;
  const rest = { ...drafts };
  delete rest[thread];
  return rest;
}

/** Typed text in the box counts for this question: it may be typed, and something is. */
function typedFor(question: AskedQuestion, draft: Draft): string {
  return question.other ? draft.text.trim() : "";
}

/**
 * Whether an option shows as chosen. For a single choice a typed answer
 * un-chooses it (T3 Code's `isPendingUserInputOptionSelected`); for
 * `multiple` both may stand (the contract).
 */
export function isChosen(question: AskedQuestion, draft: Draft | undefined, label: string): boolean {
  const now = draft ?? NO_DRAFT;
  if (!question.multiple && typedFor(question, now) !== "") return false;
  return now.labels.includes(label);
}

/**
 * Choose an option, or un-choose it (`multiple`). A single choice replaces
 * what was chosen and clears what was typed (T3 Code's
 * `togglePendingUserInputOptionSelection`); with `multiple`, what was typed
 * stays (the contract lets both stand). An option the question does not have
 * changes nothing.
 */
export function toggled(question: AskedQuestion, draft: Draft | undefined, label: string): Draft {
  const now = draft ?? NO_DRAFT;
  if (!question.options.some((option) => option.label === label)) return now;
  if (!question.multiple) return { labels: [label], text: "" };
  const labels = now.labels.includes(label) ? now.labels.filter((kept) => kept !== label) : [...now.labels, label];
  return { labels, text: now.text };
}

/**
 * What typing in the message box makes of the draft: for a single choice,
 * anything typed un-chooses the option (T3 Code's
 * `setPendingUserInputCustomAnswer`); a question that takes no typed answer
 * is left as it was.
 */
export function typed(question: AskedQuestion, draft: Draft | undefined, value: string): Draft {
  const now = draft ?? NO_DRAFT;
  if (!question.other) return now;
  if (!question.multiple && value.trim() !== "") return { labels: [], text: value };
  return { labels: now.labels, text: value };
}

/**
 * The answer to one question as the request carries it, or `null` while it
 * has none: the chosen labels in the options' order, and what was typed
 * (trimmed; "" when nothing). An empty answer is no answer (the engine
 * refuses one), also for `multiple` (where T3 Code would send "none of these").
 */
export function answerOf(question: AskedQuestion, draft: Draft | undefined): QuestionAnswer | null {
  const now = draft ?? NO_DRAFT;
  const typedText = typedFor(question, now);
  const labels =
    !question.multiple && typedText !== ""
      ? []
      : question.options.filter((option) => now.labels.includes(option.label)).map((option) => option.label);
  const kept = question.multiple ? labels : labels.slice(0, 1);
  if (kept.length === 0 && typedText === "") return null;
  return { id: question.id, labels: kept, text: typedText };
}

/** Every question's answer, in the questions' order, or `null` while one still has none. */
export function allAnswers(questions: readonly AskedQuestion[], answers: Readonly<Record<string, Draft>>): QuestionAnswer[] | null {
  const made: QuestionAnswer[] = [];
  for (const question of questions) {
    const answer = answerOf(question, answers[question.id]);
    if (answer === null) return null;
    made.push(answer);
  }
  return made;
}

/** Where the panel stands (T3 Code's `derivePendingUserInputProgress`). */
export interface Progress {
  /** The question shown, 0 first (kept inside the list). */
  index: number;
  question: AskedQuestion;
  draft: Draft;
  /** How many questions the request has. */
  count: number;
  isLast: boolean;
  /** The question shown has an answer: the next one may be shown. */
  canAdvance: boolean;
  /** Every question has an answer: they may be sent. */
  complete: boolean;
}

export function progressOf(questions: readonly AskedQuestion[], draft: QuestionDraft | undefined): Progress | null {
  if (questions.length === 0) return null;
  const index = Math.max(0, Math.min(draft?.index ?? 0, questions.length - 1));
  const question = questions[index]!;
  const answers = draft?.answers ?? {};
  const now = answers[question.id] ?? NO_DRAFT;
  return {
    index,
    question,
    draft: now,
    count: questions.length,
    isLast: index >= questions.length - 1,
    canAdvance: answerOf(question, now) !== null,
    complete: allAnswers(questions, answers) !== null,
  };
}

/** The send button's words (T3 Code's `formatPendingPrimaryActionLabel`, the full ones). */
export function buttonWords(progress: Pick<Progress, "index" | "isLast">, sending: boolean): string {
  if (sending) return SUBMITTING;
  if (!progress.isLast) return NEXT_QUESTION;
  return progress.index > 0 ? SUBMIT_ANSWERS : SUBMIT_ANSWER;
}

/** Whether the send button can be pressed: the next question needs this one answered; the last, all of them. */
export function canPress(progress: Pick<Progress, "isLast" | "canAdvance" | "complete">, sending: boolean): boolean {
  if (sending) return false;
  return progress.isLast ? progress.complete : progress.canAdvance;
}

/** The message box's placeholder for the question shown (T3 Code's three, in `ChatComposer.tsx`). */
export function placeholderFor(question: AskedQuestion): string {
  if (!question.other) return CHOOSE_ABOVE;
  if (question.options.length === 0) return TYPE_ANSWER;
  return TYPE_OR_CHOOSE;
}

/** "2/3" in the header row, when there are several questions. */
export function countWords(progress: Pick<Progress, "index" | "count">): string | null {
  return progress.count > 1 ? `${progress.index + 1}/${progress.count}` : null;
}

/** The number key that chooses an option: 1 to 9 (T3 Code shows one for the first nine only). */
export function keyOf(index: number): string | null {
  return index < 9 ? String(index + 1) : null;
}

/** A key press the panel takes as a digit, as T3 Code's panel listens for them. */
export interface KeyPress {
  key: string;
  ctrlKey?: boolean;
  metaKey?: boolean;
  altKey?: boolean;
  repeat?: boolean;
  defaultPrevented?: boolean;
  /** The key went to a field where text is typed. */
  inField?: boolean;
  /** The key went to a dialog, a menu or a list that has its own keys. */
  inPopup?: boolean;
}

/** Which option a key chooses (0 first), or `null` when the panel leaves the key alone. */
export function optionForKey(press: KeyPress, question: AskedQuestion): number | null {
  if (press.defaultPrevented || press.repeat) return null;
  if (press.ctrlKey || press.metaKey || press.altKey) return null;
  if (press.inField || press.inPopup) return null;
  if (!/^[1-9]$/.test(press.key)) return null;
  const index = Number(press.key) - 1;
  return index < question.options.length ? index : null;
}

// ───────────────────────── the request ─────────────────────────

/** The `answer` request that sends the answers. */
export function answerRequest(thread: string, request: string, answers: QuestionAnswer[]): Request {
  return { answer: { thread, question_id: request, answers, dismissed: false } };
}

/** The `answer` request of the ×: closed without an answer. */
export function dismissRequest(thread: string, request: string): Request {
  return { answer: { thread, question_id: request, answers: [], dismissed: true } };
}

// ───────────────────────── in the thread afterwards ─────────────────────────

/** The question's first line that says something, as plain as it can be (for a row's head). */
export function firstLineOf(markdown: string): string {
  const line = markdown.split("\n").find((entry) => entry.trim() !== "") ?? "";
  return line
    .replace(/^\s*(#{1,6}\s+|[-*+]\s+|>\s*)/, "")
    .replace(/[*_`]/g, "")
    .trim();
}

/** What one answer says: "SQLite"; several: "SQLite, Postgres"; typed text as it is (after the labels for `multiple`). */
export function answerWords(answer: Pick<QuestionAnswer, "labels" | "text">): string {
  return [...answer.labels, ...(answer.text.trim() !== "" ? [answer.text.trim()] : [])].join(", ");
}

/** The row of a closed question: its head, and the answers (or that there was none). */
export interface ResolvedRow {
  /** The first question's header, else its first line; "Answered questions" when there is neither. */
  head: string;
  /** The answers in one line ("SQLite · Yes"), or "Closed without an answer". */
  said: string;
  answered: boolean;
  /** Unfolded: each question with its answer ("" for one that has none). */
  each: { id: string; question: string; answer: string }[];
}

export function resolvedRow(
  questions: readonly AskedQuestion[],
  resolved: { answers: readonly QuestionAnswer[]; dismissed: boolean } | null,
): ResolvedRow {
  const first = questions[0];
  const head = first === undefined ? ANSWERED_QUESTIONS : first.header.trim() !== "" ? first.header.trim() : firstLineOf(first.question) || ANSWERED_QUESTIONS;
  const answers = resolved === null || resolved.dismissed ? [] : resolved.answers;
  const words = answers.map(answerWords).filter((said) => said !== "");
  const answered = words.length > 0;
  return {
    head,
    said: answered ? words.join(" · ") : CLOSED_UNANSWERED,
    answered,
    each: questions.map((question) => {
      const answer = answers.find((entry) => entry.id === question.id);
      return { id: question.id, question: question.question, answer: answer !== undefined ? answerWords(answer) : "" };
    }),
  };
}
